// ============================================================================
// Module:       strobe_app::watch
// Description:  The watched drop folder: polled at a low rate from the app's
//               housekeeping, it reports each new Shadertoy export or scene
//               folder once, after it has stopped changing.
//
// Dependencies: std (collections, fs, time); crate::intake
// ============================================================================

//! The watched drop folder (backlog I-02, D712).
//!
//! Off by default, set in Settings > Library. A Shadertoy export (`.json`)
//! or a scene folder that appears in the folder is reported once as an
//! [`Arrival`]; the app imports the export (a batch, nothing played) and
//! lists the scene where it is, as the library's other scene folders are
//! (D538), so nothing is copied into the library folder.
//!
//! - **Polled, not watched.** [`Watch::due`] says when [`POLL`] has passed;
//!   the app asks from its housekeeping (`schedule`), never from a scene
//!   frame. A poll is one `read_dir` of at most [`MAX_ENTRIES`] entries,
//!   plus a bounded walk ([`MAX_WALK`] files) of each folder still being
//!   watched for change. No watcher crate or thread: the playlist watch
//!   polls for the same reasons (D158).
//! - **Only what is new.** What is in the folder when watching starts is
//!   taken as seen, and each entry is reported once a run, by its path.
//! - **Settled before taken.** An entry is reported when its fingerprint
//!   (file count, bytes, newest modification) is the same on two polls in a
//!   row **and** its newest modification is at least [`SETTLE_AGE`] old, so
//!   a file still downloading, or a copy that paused, waits. An empty file
//!   never settles. An entry that settles as neither an export nor a scene
//!   folder is remembered as seen and left alone. Names starting with `.`
//!   are skipped (partial copies and system files).
//! - **Taken again when it changes.** A file already taken is reported
//!   again once it has changed and settled again, so an export that was
//!   refused half-written is retried when its copy completes.
//! - **Bounded per poll.** The listing is read whole, but at most
//!   [`MAX_LOOKS`] new entries are examined on one poll; the rest wait for
//!   the next, so a large folder never stalls the frame loop and nothing is
//!   skipped for good. What the app cannot take yet it gives back
//!   ([`Watch::release`]) and is offered again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// How often the folder is read.
pub const POLL: Duration = Duration::from_secs(2);

/// How old an entry's newest modification must be before it is taken: a
/// copy that pauses for longer than a poll is not mistaken for a finished
/// one.
pub const SETTLE_AGE: Duration = Duration::from_secs(5);

/// The most new entries examined on one poll; the rest are examined on the
/// following polls.
pub const MAX_LOOKS: usize = 64;

/// The most files counted in one folder entry's fingerprint. A folder that
/// large is still copying or is not a scene; past the cap its fingerprint
/// stops changing with its size, but its newest modification still moves
/// while files arrive, and [`SETTLE_AGE`] holds it until that stops.
pub const MAX_WALK: usize = 2_000;

/// What an entry looks like on one poll: settled when two in a row agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    /// Files in it (1 for a file).
    pub files: usize,
    /// Their total length.
    pub bytes: u64,
    /// The newest modification among them.
    pub newest: Option<SystemTime>,
}

/// Something new in the folder, settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrival {
    /// A Shadertoy export to import.
    Export(PathBuf),
    /// A scene folder to list.
    Scene(PathBuf),
}

/// One entry as read on a poll: its path, its fingerprint, and what it is
/// if it settles now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    /// The entry.
    pub path: PathBuf,
    /// What it looks like now.
    pub fingerprint: Fingerprint,
    /// What it would be reported as, or `None` for neither.
    pub arrival: Option<Arrival>,
}

/// The watched folder and what is known of it (see the module docs).
#[derive(Debug)]
pub struct Watch {
    dir: PathBuf,
    /// Entries reported or left alone, with a file's fingerprint when it
    /// was taken: a file whose fingerprint later changes waits afresh. A
    /// folder's is `None`; folders are not looked at again this run.
    seen: HashMap<PathBuf, Option<Fingerprint>>,
    /// Entries waiting to settle, with their fingerprint on the last poll.
    settling: HashMap<PathBuf, Fingerprint>,
    /// When the next poll is due.
    next: Instant,
}

impl Watch {
    /// Starts watching `dir`, taking everything in it now as seen, except
    /// what was modified in the last [`SETTLE_AGE`]: that may be arriving
    /// still, and waits to settle like anything new.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    pub fn start(dir: &Path, now: Instant) -> std::io::Result<Self> {
        let wall = SystemTime::now();
        let seen = std::fs::read_dir(dir)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                let recent = meta
                    .modified()
                    .ok()
                    .and_then(|at| wall.duration_since(at).ok())
                    .is_some_and(|age| age < SETTLE_AGE);
                if recent {
                    return None;
                }
                let print = meta.is_file().then(|| Fingerprint {
                    files: 1,
                    bytes: meta.len(),
                    newest: meta.modified().ok(),
                });
                Some((entry.path(), print))
            })
            .collect();
        Ok(Self {
            dir: dir.to_path_buf(),
            seen,
            settling: HashMap::new(),
            next: now + POLL,
        })
    }

    /// The folder watched.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether a poll is due at `now`.
    pub fn due(&self, now: Instant) -> bool {
        now >= self.next
    }

    /// Gives back arrivals the app could not take now (a batch already
    /// full): they are forgotten as seen, so they settle and are offered
    /// again on later polls.
    pub fn release(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.seen.remove(path);
        }
    }

    /// Reads the folder and returns what has arrived and settled since the
    /// last poll. The next poll is due [`POLL`] after `now`. A folder that
    /// cannot be read (a drive unplugged) reports nothing and is read again
    /// next time.
    pub fn poll(&mut self, now: Instant) -> Vec<Arrival> {
        self.next = now + POLL;
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                !path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with('.'))
            })
            .filter(|path| match self.seen.get(path) {
                None => true,
                // A taken file is looked at again only if it may have
                // changed: one stat, no walk.
                Some(Some(_)) => true,
                Some(None) => false,
            })
            .collect();
        // Waiting entries first, so a settle is never starved by new ones.
        paths.sort_by_key(|path| (!self.settling.contains_key(path), path.clone()));
        let current: Vec<Seen> = paths
            .into_iter()
            .filter_map(|path| {
                if let Some(Some(taken)) = self.seen.get(&path) {
                    let now = file_print(&path)?;
                    if now == *taken {
                        return None;
                    }
                }
                Some(path)
            })
            .take(MAX_LOOKS)
            .filter_map(|path| {
                look(&path).map(|(fingerprint, arrival)| Seen {
                    path,
                    fingerprint,
                    arrival,
                })
            })
            .collect();
        self.observe(current, SystemTime::now())
    }

    /// [`Self::poll`]'s rules on entries already read at wall time `wall`:
    /// each one not seen, or a taken file whose fingerprint changed, is
    /// reported when its fingerprint matches the last poll's, is not empty
    /// and is at least [`SETTLE_AGE`] old; entries that have gone stop
    /// waiting. Sorted by path, so a burst arrives in name order.
    pub fn observe(&mut self, current: Vec<Seen>, wall: SystemTime) -> Vec<Arrival> {
        let mut arrived = Vec::new();
        let mut still = HashMap::new();
        for entry in current {
            match self.seen.get(&entry.path) {
                Some(None) => continue,
                Some(Some(taken)) if *taken == entry.fingerprint => continue,
                Some(Some(_)) | None => {}
            }
            let old_enough = entry
                .fingerprint
                .newest
                .and_then(|at| wall.duration_since(at).ok())
                .is_none_or(|age| age >= SETTLE_AGE);
            let settled = self.settling.get(&entry.path) == Some(&entry.fingerprint)
                && entry.fingerprint.bytes > 0
                && old_enough;
            if settled {
                // A file keeps its fingerprint, to be taken again if it
                // changes; a folder is done with. A path that is gone by
                // now counts as a file.
                let is_file = std::fs::symlink_metadata(&entry.path).map_or(true, |m| m.is_file());
                self.seen
                    .insert(entry.path.clone(), is_file.then_some(entry.fingerprint));
                match entry.arrival {
                    Some(arrival) => arrived.push(arrival),
                    None => log::info!(
                        "drop folder: {} is neither a Shadertoy export nor a scene; left alone",
                        entry.path.display()
                    ),
                }
            } else {
                still.insert(entry.path, entry.fingerprint);
            }
        }
        self.settling = still;
        arrived.sort_by(|a, b| arrival_path(a).cmp(arrival_path(b)));
        arrived
    }
}

fn arrival_path(arrival: &Arrival) -> &Path {
    match arrival {
        Arrival::Export(path) | Arrival::Scene(path) => path,
    }
}

/// The fingerprint of `path` and what it would arrive as, or `None` when
/// it cannot be read (it went between the listing and now).
fn look(path: &Path) -> Option<(Fingerprint, Option<Arrival>)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.is_dir() {
        let mut fingerprint = Fingerprint {
            files: 0,
            bytes: 0,
            newest: None,
        };
        walk(path, &mut fingerprint);
        let arrival = crate::intake::is_scene(path).then(|| Arrival::Scene(path.to_path_buf()));
        return Some((fingerprint, arrival));
    }
    let fingerprint = Fingerprint {
        files: 1,
        bytes: meta.len(),
        newest: meta.modified().ok(),
    };
    let arrival = (meta.is_file() && crate::intake::is_export(path))
        .then(|| Arrival::Export(path.to_path_buf()));
    Some((fingerprint, arrival))
}

/// A file's fingerprint, one stat; `None` when it cannot be read or is not
/// a file.
fn file_print(path: &Path) -> Option<Fingerprint> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.is_file().then(|| Fingerprint {
        files: 1,
        bytes: meta.len(),
        newest: meta.modified().ok(),
    })
}

/// Adds the files under `dir` to `fingerprint`, not following links, up
/// to [`MAX_WALK`] files.
fn walk(dir: &Path, fingerprint: &mut Fingerprint) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if fingerprint.files >= MAX_WALK {
            return;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            walk(&entry.path(), fingerprint);
        } else if kind.is_file() {
            fingerprint.files += 1;
            fingerprint.bytes += meta.len();
            fingerprint.newest = fingerprint.newest.max(meta.modified().ok());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn print(files: usize, bytes: u64) -> Fingerprint {
        Fingerprint {
            files,
            bytes,
            newest: None,
        }
    }

    fn export(name: &str, bytes: u64) -> Seen {
        Seen {
            path: PathBuf::from(name),
            fingerprint: print(1, bytes),
            arrival: Some(Arrival::Export(PathBuf::from(name))),
        }
    }

    impl Watch {
        /// [`Watch::observe`] at the present wall time.
        fn observe_now(&mut self, current: Vec<Seen>) -> Vec<Arrival> {
            self.observe(current, SystemTime::now())
        }
    }

    /// Sets `path`'s modification time a minute back, past [`SETTLE_AGE`].
    fn age(path: &Path) -> Result<()> {
        let back = SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(path)?
            .set_modified(back)?;
        Ok(())
    }

    fn empty_watch() -> Watch {
        Watch {
            dir: PathBuf::from("drop"),
            seen: HashMap::new(),
            settling: HashMap::new(),
            next: Instant::now(),
        }
    }

    #[test]
    fn an_entry_is_taken_once_it_stops_changing() {
        let mut watch = empty_watch();
        assert!(
            watch.observe_now(vec![export("a.json", 10)]).is_empty(),
            "the first sighting only starts the wait"
        );
        assert!(
            watch.observe_now(vec![export("a.json", 20)]).is_empty(),
            "still growing: it waits"
        );
        assert_eq!(
            watch.observe_now(vec![export("a.json", 20)]),
            [Arrival::Export(PathBuf::from("a.json"))],
            "the same on two polls in a row: taken"
        );
    }

    #[test]
    fn an_entry_is_taken_once_a_run_and_one_that_goes_stops_waiting() {
        let mut watch = empty_watch();
        watch.observe_now(vec![export("a.json", 5), export("b.json", 5)]);
        let taken = watch.observe_now(vec![export("b.json", 5), export("a.json", 5)]);
        assert_eq!(
            taken,
            [
                Arrival::Export(PathBuf::from("a.json")),
                Arrival::Export(PathBuf::from("b.json"))
            ],
            "both, in name order"
        );
        assert!(
            watch.observe_now(vec![export("a.json", 5)]).is_empty()
                && watch.observe_now(vec![export("a.json", 5)]).is_empty(),
            "never reported again, even unchanged"
        );
        watch.observe_now(vec![export("c.json", 5)]);
        watch.observe_now(Vec::new());
        assert!(
            watch.observe_now(vec![export("c.json", 5)]).is_empty(),
            "one that went away and came back waits afresh"
        );
        let other = Seen {
            path: PathBuf::from("notes.txt"),
            fingerprint: print(1, 3),
            arrival: None,
        };
        watch.observe_now(vec![other.clone()]);
        assert!(
            watch.observe_now(vec![other.clone()]).is_empty(),
            "something else settles and is left alone"
        );
        assert!(
            watch.seen.contains_key(Path::new("notes.txt")),
            "and is not looked at again"
        );
    }

    #[test]
    fn a_fresh_or_empty_file_waits_and_a_changed_one_is_taken_again() {
        let mut watch = empty_watch();
        let wall = SystemTime::now();
        let fresh = Seen {
            path: PathBuf::from("paused.json"),
            fingerprint: Fingerprint {
                files: 1,
                bytes: 40,
                newest: Some(wall),
            },
            arrival: Some(Arrival::Export(PathBuf::from("paused.json"))),
        };
        watch.observe(vec![fresh.clone()], wall);
        assert!(
            watch.observe(vec![fresh.clone()], wall + POLL).is_empty(),
            "unchanged for a poll but modified 2 s ago: a paused copy, still waiting"
        );
        assert_eq!(
            watch.observe(vec![fresh.clone()], wall + SETTLE_AGE),
            [Arrival::Export(PathBuf::from("paused.json"))],
            "taken once it is old enough"
        );
        let grown = Seen {
            fingerprint: Fingerprint {
                bytes: 900,
                ..fresh.fingerprint
            },
            ..fresh.clone()
        };
        watch.observe(vec![grown.clone()], wall + SETTLE_AGE * 2);
        assert_eq!(
            watch.observe(vec![grown], wall + SETTLE_AGE * 2),
            [Arrival::Export(PathBuf::from("paused.json"))],
            "a taken file that changed is taken again, so a refused half-copy is retried"
        );
        let empty = export("empty.json", 0);
        watch.observe_now(vec![empty.clone()]);
        assert!(
            watch.observe_now(vec![empty]).is_empty(),
            "an empty file never settles"
        );
    }

    #[test]
    fn a_released_arrival_is_offered_again() {
        let mut watch = empty_watch();
        watch.observe_now(vec![export("a.json", 5)]);
        assert_eq!(
            watch.observe_now(vec![export("a.json", 5)]).len(),
            1,
            "taken"
        );
        watch.release(&[PathBuf::from("a.json")]);
        watch.observe_now(vec![export("a.json", 5)]);
        assert_eq!(
            watch.observe_now(vec![export("a.json", 5)]),
            [Arrival::Export(PathBuf::from("a.json"))],
            "given back, it settles and is offered again"
        );
    }

    /// A scratch folder removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Result<Self> {
            let dir =
                std::env::temp_dir().join(format!("strobe-watch-{}-{tag}", std::process::id()));
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_folder_reports_new_exports_and_scenes_but_not_what_was_there() -> Result<()> {
        let scratch = Scratch::new("poll")?;
        let dir = &scratch.0;
        std::fs::write(dir.join("old.json"), "{}")?;
        age(&dir.join("old.json"))?;
        let start = Instant::now();
        let mut watch = Watch::start(dir, start)?;
        assert!(!watch.due(start), "not due at once");
        assert!(watch.due(start + POLL), "due after the poll period");

        std::fs::write(dir.join("new.json"), "{}")?;
        std::fs::write(dir.join(".partial.json"), "{")?;
        std::fs::write(dir.join("scene.json"), "{}")?;
        let scene = dir.join("ink.synScene");
        std::fs::create_dir_all(&scene)?;
        std::fs::write(
            scene.join("main.glsl"),
            "vec4 renderMain() { return vec4(1.0); }",
        )?;
        for file in ["new.json", ".partial.json", "scene.json"] {
            age(&dir.join(file))?;
        }
        age(&scene.join("main.glsl"))?;
        assert!(watch.poll(start).is_empty(), "first sighting: waiting");
        let arrived = watch.poll(start + POLL);
        assert_eq!(
            arrived,
            [
                Arrival::Scene(scene.clone()),
                Arrival::Export(dir.join("new.json"))
            ],
            "the new export and scene, not the old file, a hidden one or a stray scene.json"
        );
        assert!(
            watch.poll(start + POLL * 2).is_empty(),
            "nothing is reported twice"
        );
        Ok(())
    }
}
