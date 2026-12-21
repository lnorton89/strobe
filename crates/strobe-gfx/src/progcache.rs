// ============================================================================
// Module:       strobe_gfx::progcache
// Description:  The on-disk cache of linked program binaries (G-14): keys,
//               a checked file format, a size cap and pruning. No GL.
//
// Dependencies: std only (the GL calls live in crate::gl)
// ============================================================================

//! Program binaries kept between runs (G-14, D938).
//!
//! A driver that compiles GLSL from source on every launch makes a library
//! of 22 scenes cost 5 seconds on a 2018 laptop. After a good link the
//! driver can hand back its own binary (`glGetProgramBinary`); the next run
//! gives it back (`glProgramBinary`) and skips the compile. This module is
//! only the disk half, so it is tested without a context:
//!
//! - A **key** names one program: the driver's vendor, renderer and version
//!   strings, the dialect, and the exact vertex and fragment source. A new
//!   driver, a new GPU or an edited shader is a different key, so a stale
//!   binary is never offered to a driver that did not make it.
//! - A **file** is a header (magic, binary format, length, a checksum of
//!   the payload and of the key) and the driver's bytes. A short, damaged
//!   or foreign file reads as a miss and is deleted: a truncated binary can
//!   crash some drivers, so nothing unchecked reaches `glProgramBinary`.
//! - A **cap** bounds the folder; storing past it removes the oldest files
//!   first.
//!
//! Every failure is a miss, never an error: the caller compiles from source.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Opens every cache file.
const MAGIC: [u8; 4] = *b"SPB1";

/// Header: magic, format, payload length, payload checksum, key checksum.
const HEADER: usize = 4 + 4 + 8 + 8 + 8;

/// The file extension, so pruning touches nothing else in the folder.
const EXTENSION: &str = "spb";

/// The extension of a file still being written.
const TEMPORARY: &str = "tmp";

/// A temporary untouched this long was left by a process that died: a store
/// writes a few megabytes at most.
const ABANDONED: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// How much the folder may hold before the oldest files go.
pub const DEFAULT_CAP_BYTES: u64 = 256 * 1024 * 1024;

/// A cache folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramCache {
    dir: PathBuf,
    cap_bytes: u64,
    /// The driver's identity (vendor, renderer, version) and dialect: the
    /// part of every key that does not change while this context lives.
    driver: String,
    /// The same driver's identity under the plain dialect, when this cache
    /// is the helper's tagged one: the keys the presenting context's binaries
    /// were stored under before the tag (D1058).
    legacy_driver: Option<String>,
    /// The folder's file names, listed once on a thread of its own when the
    /// cache is tagged (D1123): [`Self::retire_legacy`] then asks the list
    /// and not the disk, which costs 0.2 to 0.4 ms a program for a file that
    /// is not there (T480).
    listing: Listing,
}

/// The names in the cache folder, once listed. Equal whatever it holds: it
/// is a memo of the disk, not part of what a cache is.
#[derive(Debug, Clone, Default)]
struct Listing(std::sync::Arc<std::sync::Mutex<Option<std::collections::HashSet<String>>>>);

impl PartialEq for Listing {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Listing {}

/// What a lookup of a program's binary found on a thread that is not the
/// one that draws (G-15, D1131): the frame thread then neither opens the
/// file nor looks for one that is not there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preread {
    /// The stored binary.
    Found(Binary),
    /// No usable file when it was looked for.
    Absent,
}

/// A program's binary as the driver gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binary {
    /// The driver's binary format token.
    pub format: u32,
    /// The bytes.
    pub bytes: Vec<u8>,
}

/// FNV-1a over `data`, from `basis`.
fn fnv(basis: u64, data: &[u8]) -> u64 {
    data.iter().fold(basis, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Two independent 64-bit hashes of `parts`, each part length-prefixed so
/// `("ab", "c")` and `("a", "bc")` differ.
fn hash_parts(parts: &[&str]) -> (u64, u64) {
    let mut a = 0xcbf2_9ce4_8422_2325_u64;
    let mut b = 0x8422_2325_cbf2_9ce4_u64;
    for part in parts {
        let length = (part.len() as u64).to_le_bytes();
        a = fnv(fnv(a, &length), part.as_bytes());
        b = fnv(fnv(b, part.as_bytes()), &length);
    }
    (a, b)
}

impl ProgramCache {
    /// A cache in `dir` (made on the first store) for the driver named by
    /// `vendor`, `renderer`, `version` and `dialect`.
    pub fn new(dir: PathBuf, vendor: &str, renderer: &str, version: &str, dialect: &str) -> Self {
        Self {
            dir,
            cap_bytes: DEFAULT_CAP_BYTES,
            driver: format!("{vendor}\u{1f}{renderer}\u{1f}{version}\u{1f}{dialect}"),
            legacy_driver: None,
            listing: Listing::default(),
        }
    }

    /// Marks this cache as the tagged form of the one for `plain`'s
    /// dialect: [`Self::retire_legacy`] then deletes what the plain one
    /// stored for the same sources. Only this driver's own plain entries
    /// are ever named, so another driver's files in the folder are safe.
    #[must_use]
    pub fn retiring(mut self, plain: &ProgramCache) -> Self {
        self.legacy_driver = Some(plain.driver.clone());
        let listing = Arc::clone(&self.listing.0);
        let dir = self.dir.clone();
        let spawned = std::thread::Builder::new()
            .name("cache-listing".to_string())
            .spawn(move || {
                let names: std::collections::HashSet<String> = fs::read_dir(&dir)
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .collect();
                if let Ok(mut slot) = listing.lock() {
                    *slot = Some(names);
                }
            });
        if spawned.is_err() {
            // Nothing is retired without a list; the size cap prunes them.
            log::debug!("program cache: no thread to list the folder on");
        }
        self
    }

    /// Deletes the file the untagged cache would have stored for these
    /// sources (a binary the presenting context made, the wrong origin on a
    /// helper driver). A no-op for a cache that is not tagged, and when
    /// there is no such file.
    pub fn retire_legacy(&self, vertex: &str, fragment: &str) {
        let Some(driver) = &self.legacy_driver else {
            return;
        };
        let (a, b) = hash_parts(&[driver, vertex, fragment]);
        let key = format!("{a:016x}{b:016x}");
        // Only a file the listing saw is deleted; before the listing is in
        // (or when it could not be made) nothing is, which loses nothing:
        // the tagged key is a different file, and the size cap prunes the
        // old one in the end.
        let listed = self
            .listing
            .0
            .try_lock()
            .ok()
            .and_then(|mut names| {
                names
                    .as_mut()
                    .map(|names| names.remove(&format!("{key}.{EXTENSION}")))
            })
            .unwrap_or(false);
        if listed {
            // A file that will not delete is left as it is.
            let _ = fs::remove_file(self.path(&key));
        }
    }

    /// Replaces the size cap.
    #[must_use]
    pub fn with_cap(mut self, cap_bytes: u64) -> Self {
        self.cap_bytes = cap_bytes;
        self
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The key of the program made from `vertex` and `fragment` on this
    /// driver: 32 hex digits, which is also the file's name.
    pub fn key(&self, vertex: &str, fragment: &str) -> String {
        let (a, b) = hash_parts(&[&self.driver, vertex, fragment]);
        format!("{a:016x}{b:016x}")
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.{EXTENSION}"))
    }

    /// The stored binary for `key`, or `None` for no file, a damaged one
    /// (which is deleted) or one made for another key.
    pub fn load(&self, key: &str) -> Option<Binary> {
        let path = self.path(key);
        let data = fs::read(&path).ok()?;
        let parsed = parse(&data, key);
        if parsed.is_none() {
            // A damaged file is a miss; failing to delete it just means the
            // next run finds it damaged again.
            let _ = fs::remove_file(&path);
        }
        parsed
    }

    /// Stores `binary` under `key`, then prunes to the cap. The file is
    /// written whole under a temporary name and renamed, so a reader never
    /// sees half of one. Returns whether it was stored; the caller ignores
    /// a failure (a read-only folder just means no cache).
    pub fn store(&self, key: &str, binary: &Binary) -> bool {
        if binary.bytes.is_empty() || fs::create_dir_all(&self.dir).is_err() {
            return false;
        }
        let path = self.path(key);
        // A name of this store's own: a second Strobe, or the app beside its
        // link helper, may be storing the same key now, and one shared name
        // let each truncate or rename away what the other was writing.
        static STORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let temporary = self.dir.join(format!(
            "{key}.{}-{}.{TEMPORARY}",
            std::process::id(),
            STORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let written = fs::File::create(&temporary)
            .and_then(|mut file| {
                file.write_all(&encode(binary, key))?;
                file.flush()
            })
            .and_then(|()| fs::rename(&temporary, &path));
        if written.is_err() {
            // Nothing to do if the temporary is already gone.
            let _ = fs::remove_file(&temporary);
            return false;
        }
        self.prune(&path);
        true
    }

    /// Removes the file for `key`: a binary the driver refused.
    pub fn remove(&self, key: &str) {
        // A file that will not delete is refused again next time, harmlessly.
        let _ = fs::remove_file(self.path(key));
    }

    /// Removes every cache file, as a bench's cold run starts.
    pub fn clear(&self) {
        for (path, _, _) in self.files() {
            // A file that will not delete stays; the cap prunes it later.
            let _ = fs::remove_file(path);
        }
    }

    /// How many bytes the cache files hold.
    pub fn size(&self) -> u64 {
        self.files().iter().map(|(_, size, _)| size).sum()
    }

    /// The cache files.
    fn files(&self) -> Vec<Listed> {
        self.scan().0
    }

    /// The cache files, and the temporaries of stores under way or cut off,
    /// in one listing of the folder.
    fn scan(&self) -> (Vec<Listed>, Vec<Listed>) {
        let (mut files, mut temporaries) = (Vec::new(), Vec::new());
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return (files, temporaries);
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let list = if path.extension().is_some_and(|e| e == EXTENSION) {
                &mut files
            } else if is_temporary(&path) {
                &mut temporaries
            } else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let when = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            list.push((path, meta.len(), when));
        }
        (files, temporaries)
    }

    /// Deletes the oldest files until the folder is within the cap, never
    /// the one just written, and the temporaries a crash left behind, which
    /// the cap does not count.
    fn prune(&self, keep: &Path) {
        let (mut files, temporaries) = self.scan();
        for (path, _, when) in temporaries {
            // A time in the future is not old: it is left for a later run.
            if when.elapsed().is_ok_and(|age| age >= ABANDONED) {
                // One that will not delete is tried again by the next store.
                let _ = fs::remove_file(path);
            }
        }
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        if total <= self.cap_bytes {
            return;
        }
        files.sort_by_key(|(_, _, when)| *when);
        for (path, size, _) in files {
            if total <= self.cap_bytes {
                break;
            }
            if path == keep {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

/// A file in the folder: path, size, last change.
type Listed = (PathBuf, u64, std::time::SystemTime);

/// Whether `path` is named as a store names its temporary: a key, then
/// anything (nothing before each store had a name of its own), then
/// [`TEMPORARY`].
fn is_temporary(path: &Path) -> bool {
    const KEY_DIGITS: usize = 32;
    path.extension().is_some_and(|e| e == TEMPORARY)
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.split('.').next())
            .is_some_and(|key| {
                key.len() == KEY_DIGITS && key.bytes().all(|b| b.is_ascii_hexdigit())
            })
}

/// The file's bytes for `binary` under `key`.
fn encode(binary: &Binary, key: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + binary.bytes.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&binary.format.to_le_bytes());
    out.extend_from_slice(&(binary.bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&fnv(0xcbf2_9ce4_8422_2325, &binary.bytes).to_le_bytes());
    out.extend_from_slice(&fnv(0xcbf2_9ce4_8422_2325, key.as_bytes()).to_le_bytes());
    out.extend_from_slice(&binary.bytes);
    out
}

/// Reads a file's bytes back, or `None` if anything about them is off.
fn parse(data: &[u8], key: &str) -> Option<Binary> {
    let header = data.get(..HEADER)?;
    let payload = data.get(HEADER..)?;
    if header.get(..4)? != MAGIC {
        return None;
    }
    let word = |from: usize, len: usize| header.get(from..from + len);
    let format = u32::from_le_bytes(word(4, 4)?.try_into().ok()?);
    let length = u64::from_le_bytes(word(8, 8)?.try_into().ok()?);
    let payload_sum = u64::from_le_bytes(word(16, 8)?.try_into().ok()?);
    let key_sum = u64::from_le_bytes(word(24, 8)?.try_into().ok()?);
    if length != payload.len() as u64
        || payload.is_empty()
        || payload_sum != fnv(0xcbf2_9ce4_8422_2325, payload)
        || key_sum != fnv(0xcbf2_9ce4_8422_2325, key.as_bytes())
    {
        return None;
    }
    Some(Binary {
        format,
        bytes: payload.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    /// A folder of this test's own, removed at the end.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("strobe-progcache-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn cache(scratch: &Scratch) -> ProgramCache {
        ProgramCache::new(scratch.0.clone(), "V", "R", "4.6", "glsl330")
    }

    fn binary(fill: u8, len: usize) -> Binary {
        Binary {
            format: 0x1234,
            bytes: vec![fill; len],
        }
    }

    #[test]
    fn a_tagged_cache_retires_its_own_drivers_plain_entries_and_no_others() -> Result<()> {
        let scratch = Scratch::new("legacy");
        let make = |renderer: &str, dialect: &str| {
            ProgramCache::new(scratch.0.clone(), "v", renderer, "1", dialect)
        };
        let binary = Binary {
            format: 1,
            bytes: vec![1, 2, 3],
        };
        let plain = make("gpu", "Core33");
        let other = make("other gpu", "Core33+helper");
        let other_plain = make("other gpu", "Core33");
        let untagged = make("gpu", "Core33+helper");
        let (old, theirs, ours) = (
            plain.key("v", "f"),
            other_plain.key("v", "f"),
            untagged.key("v", "f"),
        );
        assert!(plain.store(&old, &binary), "old entry stored");
        assert!(
            other_plain.store(&theirs, &binary),
            "another driver's stored"
        );
        assert!(untagged.store(&ours, &binary), "the tagged entry stored");
        // The folder is listed when the cache is tagged, once (D1123).
        let tagged = untagged.retiring(&plain);
        let began = std::time::Instant::now();
        while tagged.listing.0.lock().is_ok_and(|names| names.is_none())
            && began.elapsed() < std::time::Duration::from_secs(10)
        {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            other.load(&other.key("v", "f")).is_none(),
            "nothing for other"
        );
        tagged.retire_legacy("v", "f");
        assert!(
            plain.load(&old).is_none(),
            "this driver's plain entry is gone"
        );
        assert!(
            other_plain.load(&theirs).is_some(),
            "another driver's entry, even for the same sources, stays"
        );
        assert!(tagged.load(&ours).is_some(), "the tagged entry stays");
        Ok(())
    }

    #[test]
    fn a_stored_binary_comes_back_for_its_key() -> Result<()> {
        let scratch = Scratch::new("round");
        let cache = cache(&scratch);
        let key = cache.key("vert", "frag");
        assert!(cache.load(&key).is_none(), "nothing stored yet");
        assert!(cache.store(&key, &binary(7, 100)), "stored");
        assert_eq!(cache.load(&key), Some(binary(7, 100)), "round trip");
        Ok(())
    }

    #[test]
    fn the_key_follows_the_driver_the_dialect_and_every_source_byte() -> Result<()> {
        let base = ProgramCache::new(PathBuf::new(), "V", "R", "4.6", "glsl330");
        let key = base.key("v", "f");
        assert_eq!(key, base.key("v", "f"), "stable");
        assert_ne!(key, base.key("v", "f "), "an edited shader");
        assert_ne!(key, base.key("vf", ""), "the split between the stages");
        for other in [
            ProgramCache::new(PathBuf::new(), "V2", "R", "4.6", "glsl330"),
            ProgramCache::new(PathBuf::new(), "V", "R2", "4.6", "glsl330"),
            ProgramCache::new(PathBuf::new(), "V", "R", "4.7", "glsl330"),
            ProgramCache::new(PathBuf::new(), "V", "R", "4.6", "es300"),
        ] {
            assert_ne!(key, other.key("v", "f"), "a different driver or dialect");
        }
        Ok(())
    }

    #[test]
    fn a_damaged_file_is_a_miss_and_is_deleted() -> Result<()> {
        let scratch = Scratch::new("damaged");
        let cache = cache(&scratch);
        let key = cache.key("v", "f");
        assert!(cache.store(&key, &binary(9, 64)), "stored");
        let path = cache.path(&key);
        let mut bytes = fs::read(&path)?;
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(&path, &bytes)?;
        assert!(cache.load(&key).is_none(), "a flipped byte is a miss");
        assert!(!path.exists(), "and the file is gone");

        assert!(cache.store(&key, &binary(9, 64)), "stored again");
        let whole = fs::read(&path)?;
        fs::write(&path, &whole[..whole.len() - 5])?;
        assert!(cache.load(&key).is_none(), "a truncated file is a miss");
        fs::write(&path, b"nonsense")?;
        assert!(cache.load(&key).is_none(), "a foreign file is a miss");
        Ok(())
    }

    #[test]
    fn a_file_stored_under_another_key_is_not_offered() -> Result<()> {
        let scratch = Scratch::new("renamed");
        let cache = cache(&scratch);
        let one = cache.key("v", "one");
        let two = cache.key("v", "two");
        assert!(cache.store(&one, &binary(1, 32)), "stored");
        fs::copy(cache.path(&one), cache.path(&two))?;
        assert!(cache.load(&two).is_none(), "a copy under a new name");
        Ok(())
    }

    #[test]
    fn storing_past_the_cap_removes_the_oldest_files_first() -> Result<()> {
        let scratch = Scratch::new("prune");
        let cache = cache(&scratch).with_cap(3 * (HEADER as u64 + 100) + 10);
        let keys: Vec<String> = (0..5).map(|i| cache.key("v", &format!("f{i}"))).collect();
        for (i, key) in keys.iter().enumerate() {
            assert!(cache.store(key, &binary(i as u8 + 1, 100)), "stored {i}");
            // File times can tie on a coarse clock; space them out.
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(
            cache.size() <= 3 * (HEADER as u64 + 100) + 10,
            "within the cap"
        );
        assert!(cache.load(&keys[4]).is_some(), "the newest stays");
        assert!(cache.load(&keys[0]).is_none(), "the oldest went");
        Ok(())
    }

    #[test]
    fn clear_removes_cache_files_and_nothing_else() -> Result<()> {
        let scratch = Scratch::new("clear");
        let cache = cache(&scratch);
        let key = cache.key("v", "f");
        assert!(cache.store(&key, &binary(2, 16)), "stored");
        let other = scratch.0.join("notes.txt");
        fs::write(&other, "keep")?;
        cache.clear();
        assert!(cache.load(&key).is_none(), "cache file cleared");
        assert!(other.exists(), "a stranger's file left alone");
        Ok(())
    }

    /// Two processes (a second Strobe, or the app and its link helper) that
    /// store one program at once both succeed, and a reader never finds half
    /// a file: each writes under a temporary name of its own.
    #[test]
    fn stores_of_one_key_at_once_all_succeed_and_never_tear() -> Result<()> {
        const ROUNDS: usize = 60;
        const WRITERS: usize = 4;
        let scratch = Scratch::new("at-once");
        let cache = cache(&scratch);
        let key = cache.key("v", "f");
        let whole = binary(3, 200_000);
        assert!(cache.store(&key, &whole), "stored once");
        let start = std::sync::Barrier::new(WRITERS);
        let (refused, torn) = std::thread::scope(|scope| {
            let writers: Vec<_> = (0..WRITERS)
                .map(|_| {
                    scope.spawn(|| {
                        let (mut refused, mut torn) = (0, 0);
                        for _ in 0..ROUNDS {
                            start.wait();
                            refused += usize::from(!cache.store(&key, &whole));
                            // Read without `load`, which deletes a torn file.
                            torn += usize::from(
                                fs::read(cache.path(&key))
                                    .is_ok_and(|data| parse(&data, &key).is_none()),
                            );
                        }
                        (refused, torn)
                    })
                })
                .collect();
            writers
                .into_iter()
                .filter_map(|writer| writer.join().ok())
                .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1))
        });
        assert_eq!((refused, torn), (0, 0), "stores refused, files torn");
        Ok(())
    }

    /// A temporary left by a process that died is removed by a later store,
    /// one still being written is not, and neither is anybody else's file.
    #[test]
    fn a_store_removes_temporaries_a_crash_left_and_no_others() -> Result<()> {
        let scratch = Scratch::new("stale");
        let cache = cache(&scratch);
        let key = cache.key("v", "f");
        assert!(cache.store(&key, &binary(1, 16)), "stored");
        let other = cache.key("v", "other");
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
        let leave = |name: &str, old: bool| -> Result<PathBuf> {
            let path = scratch.0.join(name);
            let file = fs::File::create(&path)?;
            if old {
                file.set_modified(long_ago)?;
            }
            Ok(path)
        };
        let before_names = leave(&format!("{other}.tmp"), true)?;
        let crashed = leave(&format!("{other}.7-3.tmp"), true)?;
        let writing = leave(&format!("{other}.8-1.tmp"), false)?;
        let theirs = leave("notes.tmp", true)?;
        assert!(cache.store(&key, &binary(2, 16)), "stored again");
        assert!(!before_names.exists(), "an older Strobe's leftover is gone");
        assert!(!crashed.exists(), "a crashed store's leftover is gone");
        assert!(writing.exists(), "one being written now stays");
        assert!(theirs.exists(), "a stranger's file stays");
        Ok(())
    }
}
