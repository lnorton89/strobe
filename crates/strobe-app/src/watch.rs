// ============================================================================
// Module:       strobe_app::watch
// Description:  The watched drop folder: read at a low rate on a thread of
//               its own, it reports each new Shadertoy export or scene
//               folder once, after it has stopped changing.
//
// Dependencies: std (collections, fs, sync, thread, time); crate::intake
// ============================================================================

//! The watched drop folder (backlog I-02, D712).
//!
//! Off by default, set in Settings > Library. A Shadertoy export (`.json`)
//! or a scene folder that appears in the folder is reported once as an
//! [`Arrival`]; the app imports the export (a batch, nothing played) and
//! lists the scene where it is, as the library's other scene folders are
//! (D538), so nothing is copied into the library folder.
//!
//! - **Polled, on a thread of its own (D781).** The folder is read every
//!   [`POLL`] on the watch's thread, which finds what has settled; the app
//!   collects that from its housekeeping (`schedule`, [`Watch::due`],
//!   [`Watch::poll`]) without touching the disk, so a big Downloads folder
//!   or a network share that stops answering never holds up a frame. A
//!   scan is one `read_dir`, a stat of at most [`MAX_LOOKS`] entries, and a
//!   bounded walk ([`MAX_WALK`] files) of each folder among them. No
//!   watcher crate: the playlist watch polls for the same reasons (D158).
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
//!   [`MAX_LOOKS`] entries are statted on one poll, chosen before any is:
//!   those waiting to settle, then new ones, then taken files in turn
//!   (D781). The rest wait for the next poll, and nothing is skipped for
//!   good. What the app cannot take yet it gives back
//!   ([`Watch::release`]) and is offered again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

/// How often the folder is read.
pub const POLL: Duration = Duration::from_secs(2);

/// How old an entry's newest modification must be before it is taken: a
/// copy that pauses for longer than a poll is not mistaken for a finished
/// one.
pub const SETTLE_AGE: Duration = Duration::from_secs(5);

/// The most entries examined (statted, or walked for a folder) on one
/// poll; the rest are examined on the following polls.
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

/// How the folder's entries are listed: [`list_dir`], or a stand-in in the
/// tests.
type Lister = fn(&Path) -> std::io::Result<Vec<PathBuf>>;

/// How a folder is checked before it is watched: [`Watch::begin`] runs it
/// on the watch's thread, so a path on a share that does not answer never
/// holds up the app's.
pub type Checker = Box<dyn FnOnce(&Path) -> Result<PathBuf, String> + Send>;

/// The watched folder, read on a thread of its own (D781): the app's
/// thread only collects what has arrived and hands back what it could not
/// take, so a large folder or a network share that stops answering never
/// holds up a frame. The folder is checked and first listed there too
/// (D857); [`Self::started`] says when that is done.
#[derive(Debug)]
pub struct Watch {
    /// The folder as asked for, compared as written (no file system).
    requested: PathBuf,
    /// The folder watched: `requested` until the check answers.
    dir: PathBuf,
    /// Paths given back ([`Self::release`]) on their way to the scanner.
    releases: Sender<Vec<PathBuf>>,
    /// What the scanner found settled, a poll's worth at a time.
    arrivals: Receiver<Vec<Arrival>>,
    /// The check's and first listing's answer, once.
    answer: Receiver<Result<PathBuf, String>>,
    /// The answer has been given by [`Self::started`].
    answered: bool,
    /// When the next collection is due.
    next: Instant,
}

impl Watch {
    /// Starts watching `requested`, taking everything in it now as seen,
    /// except what was modified in the last [`SETTLE_AGE`]: that may be
    /// arriving still, and waits to settle like anything new. Nothing
    /// touches the folder here: `check` (which may refuse the folder or
    /// name it differently), the first `read_dir` and every later read
    /// run on the watch's thread, and [`Self::started`] reports the
    /// outcome.
    ///
    /// # Errors
    ///
    /// The thread cannot be started.
    pub fn begin(requested: &Path, now: Instant, check: Checker) -> std::io::Result<Self> {
        Self::begin_with(requested, now, POLL, list_dir, check)
    }

    /// [`Self::begin`] with no check beyond the first listing, reading
    /// every `period` with `list`.
    #[cfg(test)]
    fn start_with(
        dir: &Path,
        now: Instant,
        period: Duration,
        list: Lister,
    ) -> std::io::Result<Self> {
        Self::begin_with(
            dir,
            now,
            period,
            list,
            Box::new(|dir| Ok(dir.to_path_buf())),
        )
    }

    /// [`Self::begin`], reading every `period` with `list`.
    fn begin_with(
        requested: &Path,
        now: Instant,
        period: Duration,
        list: Lister,
        check: Checker,
    ) -> std::io::Result<Self> {
        let (releases, released) = channel::<Vec<PathBuf>>();
        let (found, arrivals) = channel();
        let (told, answer) = channel();
        let folder = requested.to_path_buf();
        std::thread::Builder::new()
            .name("drop-folder".to_string())
            .spawn(move || {
                let dir = match check(&folder) {
                    Ok(dir) => dir,
                    Err(why) => {
                        // The watch was dropped meanwhile: nobody to tell.
                        let _ = told.send(Err(why));
                        return;
                    }
                };
                let first = match list(&dir) {
                    Ok(first) => first,
                    Err(error) => {
                        let _ =
                            told.send(Err(format!("{} cannot be read: {error}.", dir.display())));
                        return;
                    }
                };
                let mut scanner = Scanner::starting_from(dir.clone(), list, first);
                if told.send(Ok(dir)).is_err() {
                    return;
                }
                let mut next = Instant::now() + period;
                loop {
                    match released.recv_timeout(next.saturating_duration_since(Instant::now())) {
                        Ok(paths) => scanner.release(&paths),
                        Err(RecvTimeoutError::Timeout) => {
                            let arrived = scanner.scan();
                            next = Instant::now() + period;
                            if !arrived.is_empty() && found.send(arrived).is_err() {
                                return;
                            }
                        }
                        // The watch was dropped: switched off, or the app
                        // is closing.
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })?;
        // The thread is not joined: one stuck on a share that stopped
        // answering ends when the system gives up on the read, and the app
        // must not wait for that.
        Ok(Self {
            requested: requested.to_path_buf(),
            dir: requested.to_path_buf(),
            releases,
            arrivals,
            answer,
            answered: false,
            next: now + POLL,
        })
    }

    /// The folder as it was asked for, to compare with what is typed
    /// without asking the file system.
    pub fn requested(&self) -> &Path {
        &self.requested
    }

    /// The check's answer, once it has come: the folder watched (now
    /// [`Self::dir`]), or why it is not watched. `None` while still
    /// checking, and after the answer has been given.
    pub fn started(&mut self) -> Option<Result<PathBuf, String>> {
        if self.answered {
            return None;
        }
        let answer = match self.answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Err("the check of the folder stopped unexpectedly.".to_string())
            }
        };
        self.answered = true;
        if let Ok(dir) = &answer {
            self.dir.clone_from(dir);
        }
        Some(answer)
    }

    /// The folder watched.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether collecting arrivals is due at `now`.
    pub fn due(&self, now: Instant) -> bool {
        now >= self.next
    }

    /// Gives back arrivals the app could not take now (a batch already
    /// full): they are forgotten as seen, so they settle and are offered
    /// again on later polls.
    pub fn release(&self, paths: &[PathBuf]) {
        if !paths.is_empty() {
            // A scanner that has stopped has nothing to offer again.
            let _ = self.releases.send(paths.to_vec());
        }
    }

    /// What has arrived and settled since the last call, without touching
    /// the folder. The next call is due [`POLL`] after `now`.
    pub fn poll(&mut self, now: Instant) -> Vec<Arrival> {
        self.next = now + POLL;
        let mut arrived: Vec<Arrival> = self.arrivals.try_iter().flatten().collect();
        arrived.sort_by(|a, b| arrival_path(a).cmp(arrival_path(b)));
        arrived.dedup();
        arrived
    }
}

/// What is known of the folder, kept on the watch's thread (see the module
/// docs).
#[derive(Debug)]
struct Scanner {
    dir: PathBuf,
    list: Lister,
    /// Entries reported or left alone, with a file's fingerprint when it
    /// was taken: a file whose fingerprint later changes waits afresh. A
    /// folder's is `None`; folders are not looked at again this run.
    seen: HashMap<PathBuf, Option<Fingerprint>>,
    /// Entries waiting to settle, with their fingerprint on the last poll.
    settling: HashMap<PathBuf, Fingerprint>,
    /// The last taken file looked at again, so the next poll goes on from
    /// there and every taken file is looked at in turn.
    rechecked: Option<PathBuf>,
    /// Entries statted or walked on the last scan, for the tests.
    looked: usize,
}

impl Scanner {
    /// [`Self::starting_from`] on a fresh listing of `dir`.
    #[cfg(test)]
    fn starting(dir: PathBuf, list: Lister) -> Self {
        let first = list(&dir).unwrap_or_default();
        Self::starting_from(dir, list, first)
    }

    /// Takes the entries already listed from `dir` as seen, except what
    /// was modified in the last [`SETTLE_AGE`]. A folder that could not be
    /// read starts with nothing seen: what is in it when it comes back
    /// waits to settle and is taken.
    fn starting_from(dir: PathBuf, list: Lister, first: Vec<PathBuf>) -> Self {
        let wall = SystemTime::now();
        let seen = first
            .into_iter()
            .filter_map(|path| {
                let meta = std::fs::symlink_metadata(&path).ok()?;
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
                Some((path, print))
            })
            .collect();
        Self {
            dir,
            list,
            seen,
            settling: HashMap::new(),
            rechecked: None,
            looked: 0,
        }
    }

    /// Forgets `paths` as seen (see [`Watch::release`]).
    fn release(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.seen.remove(path);
        }
    }

    /// Reads the folder and returns what has arrived and settled since the
    /// last scan. The listing is read whole, but at most [`MAX_LOOKS`]
    /// entries are statted: those waiting to settle first, then new ones,
    /// then taken files in turn, each chosen before any is statted. A
    /// folder that cannot be read reports nothing and is read again next
    /// time.
    fn scan(&mut self) -> Vec<Arrival> {
        self.looked = 0;
        let Ok(entries) = (self.list)(&self.dir) else {
            return Vec::new();
        };
        let (mut waiting, mut fresh, mut taken) = (Vec::new(), Vec::new(), Vec::new());
        for path in entries {
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            match self.seen.get(&path) {
                Some(None) => {}
                // A taken file that changed waits to settle again, first.
                Some(Some(_)) | None if self.settling.contains_key(&path) => waiting.push(path),
                Some(Some(_)) => taken.push(path),
                None => fresh.push(path),
            }
        }
        waiting.sort();
        fresh.sort();
        taken.sort();
        // Taken files go on from the one looked at last, round to the start.
        let from = self
            .rechecked
            .as_ref()
            .map_or(0, |last| taken.partition_point(|path| path <= last));
        taken.rotate_left(from);
        let chosen: Vec<PathBuf> = waiting
            .into_iter()
            .chain(fresh)
            .chain(taken)
            .take(MAX_LOOKS)
            .collect();
        let mut current = Vec::with_capacity(chosen.len());
        for path in chosen {
            self.looked += 1;
            if let Some(Some(taken)) = self.seen.get(&path) {
                self.rechecked = Some(path.clone());
                // A taken file is looked at again only if it changed: one
                // stat, no walk.
                if file_print(&path).is_none_or(|now| now == *taken) {
                    continue;
                }
            }
            if let Some((fingerprint, arrival)) = look(&path) {
                current.push(Seen {
                    path,
                    fingerprint,
                    arrival,
                });
            }
        }
        self.observe(current, SystemTime::now())
    }

    /// [`Self::scan`]'s rules on entries already read at wall time `wall`:
    /// each one not seen, or a taken file whose fingerprint changed, is
    /// reported when its fingerprint matches the last poll's, is not empty
    /// and is at least [`SETTLE_AGE`] old; entries that have gone stop
    /// waiting. Sorted by path, so a burst arrives in name order.
    fn observe(&mut self, current: Vec<Seen>, wall: SystemTime) -> Vec<Arrival> {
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
                    None => log::debug!(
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

/// The folder's entries, unsorted. One `read_dir`, no stat.
fn list_dir(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect())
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
    // Named like an export is not enough here: a watched folder such as
    // Downloads gets unrelated JSON too, which is skipped quietly (D857).
    let arrival =
        (meta.is_file() && crate::intake::is_export(path) && crate::intake::sniff_export(path))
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

    /// The start of a Shadertoy export.
    const EXPORT: &str = "{\"Shader\": {\"renderpass\": []}}";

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

    impl Scanner {
        /// [`Scanner::observe`] at the present wall time.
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

    fn empty_watch() -> Scanner {
        Scanner {
            dir: PathBuf::from("drop"),
            list: list_dir,
            seen: HashMap::new(),
            settling: HashMap::new(),
            rechecked: None,
            looked: 0,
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
        let mut scanner = Scanner::starting(dir.clone(), list_dir);

        std::fs::write(dir.join("new.json"), EXPORT)?;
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
        assert!(scanner.scan().is_empty(), "first sighting: waiting");
        let arrived = scanner.scan();
        assert_eq!(
            arrived,
            [
                Arrival::Scene(scene.clone()),
                Arrival::Export(dir.join("new.json"))
            ],
            "the new export and scene, not the old file, a hidden one or a stray scene.json"
        );
        assert!(scanner.scan().is_empty(), "nothing is reported twice");
        Ok(())
    }

    #[test]
    fn a_scan_of_a_big_folder_stats_at_most_the_cap_and_rechecks_every_file_in_turn() -> Result<()>
    {
        let scratch = Scratch::new("cap")?;
        let dir = &scratch.0;
        let count = MAX_LOOKS * 2 + 5;
        for n in 0..count {
            let file = dir.join(format!("{n:04}.json"));
            std::fs::write(&file, "{}")?;
            age(&file)?;
        }
        let mut scanner = Scanner::starting(dir.clone(), list_dir);
        assert_eq!(scanner.seen.len(), count, "all taken as seen at the start");
        // The last file by name changes, as a re-taken export does.
        let last = dir.join(format!("{:04}.json", count - 1));
        std::fs::write(&last, "{\"Shader\": {\"fixed\": true}}")?;
        age(&last)?;
        let mut found = Vec::new();
        for _ in 0..(count / MAX_LOOKS + 3) {
            found.extend(scanner.scan());
            assert!(
                scanner.looked <= MAX_LOOKS,
                "{} entries statted on one scan; the cap is {MAX_LOOKS}",
                scanner.looked
            );
        }
        assert_eq!(
            found,
            [Arrival::Export(last)],
            "a changed file past the cap is still looked at again in turn"
        );
        Ok(())
    }

    /// A listing that takes three seconds, as a share that stopped
    /// answering does.
    fn stuck(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        std::thread::sleep(Duration::from_secs(3));
        list_dir(dir)
    }

    #[test]
    fn a_folder_that_stops_answering_never_holds_up_the_caller() -> Result<()> {
        let scratch = Scratch::new("stuck")?;
        let dir = &scratch.0;
        let start = Instant::now();
        let mut watch = Watch::start_with(dir, start, Duration::from_millis(10), stuck)?;
        let asked = Instant::now();
        for _ in 0..5 {
            assert!(watch.poll(Instant::now()).is_empty(), "nothing yet");
            watch.release(&[dir.join("a.json")]);
        }
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "polling took {:?}: the folder is read on the watch's own thread",
            asked.elapsed()
        );
        Ok(())
    }

    /// How many times [`counting_list`] has listed a folder.
    static LISTINGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// [`list_dir`], counted, so a test can wait for the thread's first
    /// listing instead of guessing how long it takes.
    fn counting_list(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        let listed = list_dir(dir);
        LISTINGS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        listed
    }

    #[test]
    fn the_watch_thread_delivers_what_settles() -> Result<()> {
        let scratch = Scratch::new("thread")?;
        let dir = &scratch.0;
        // Written before the watch starts, so it is fresh when the thread
        // first lists the folder however slow that is, and not taken as
        // already there; aged only once that listing has happened, so it
        // settles. A fixed sleep here lost the race on a loaded machine.
        let file = dir.join("new.json");
        std::fs::write(&file, EXPORT)?;
        let before = LISTINGS.load(std::sync::atomic::Ordering::SeqCst);
        let mut watch = Watch::start_with(
            dir,
            Instant::now(),
            Duration::from_millis(20),
            counting_list,
        )?;
        let listed_by = Instant::now() + Duration::from_secs(10);
        // Two listings: the starting one, then the first scan, which only
        // begins once the starting pass has read every entry's age.
        while LISTINGS.load(std::sync::atomic::Ordering::SeqCst) < before + 2
            && Instant::now() < listed_by
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        age(&file)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut arrived = Vec::new();
        while arrived.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            arrived = watch.poll(Instant::now());
        }
        assert_eq!(
            arrived,
            [Arrival::Export(file)],
            "found and settled off-thread"
        );
        Ok(())
    }

    #[test]
    fn unrelated_json_in_the_folder_is_left_alone() -> Result<()> {
        let scratch = Scratch::new("unrelated")?;
        let dir = &scratch.0;
        let mut scanner = Scanner::starting(dir.clone(), list_dir);
        std::fs::write(
            dir.join("package.json"),
            "{\"name\": \"x\", \"version\": 1}",
        )?;
        std::fs::write(dir.join("export.json"), EXPORT)?;
        for file in ["package.json", "export.json"] {
            age(&dir.join(file))?;
        }
        assert!(scanner.scan().is_empty(), "first sighting: waiting");
        assert_eq!(
            scanner.scan(),
            [Arrival::Export(dir.join("export.json"))],
            "the Shadertoy export is taken, the other JSON is not"
        );
        Ok(())
    }

    /// A check that answers after a while, as a share that is slow to
    /// refuse does.
    fn slow_check() -> Checker {
        Box::new(|_| {
            std::thread::sleep(Duration::from_secs(3));
            Err("no such share.".to_string())
        })
    }

    #[test]
    fn a_folder_that_is_slow_to_check_never_holds_up_the_caller() -> Result<()> {
        let asked = Instant::now();
        let mut watch = Watch::begin_with(
            Path::new("//dead/share"),
            Instant::now(),
            Duration::from_millis(10),
            list_dir,
            slow_check(),
        )?;
        assert!(watch.started().is_none(), "still checking");
        assert!(watch.poll(Instant::now()).is_empty(), "nothing yet");
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "starting took {:?}: the check runs on the watch's own thread",
            asked.elapsed()
        );
        Ok(())
    }

    /// Waits up to ten seconds for the watch's answer.
    fn answer_of(watch: &mut Watch) -> Option<Result<PathBuf, String>> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(answer) = watch.started() {
                return Some(answer);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_refused_or_unreadable_folder_is_reported_back() -> Result<()> {
        let refuse: Checker = Box::new(|_| Err("not a folder.".to_string()));
        let mut watch = Watch::begin_with(
            Path::new("nowhere"),
            Instant::now(),
            Duration::from_millis(10),
            list_dir,
            refuse,
        )?;
        assert_eq!(
            answer_of(&mut watch),
            Some(Err("not a folder.".to_string())),
            "the check's refusal comes back"
        );
        assert!(watch.started().is_none(), "the answer is given once");

        let scratch = Scratch::new("unreadable")?;
        let missing = scratch.0.join("gone");
        let mut watch = Watch::start_with(
            &missing,
            Instant::now(),
            Duration::from_millis(10),
            list_dir,
        )?;
        let answer = answer_of(&mut watch);
        assert!(
            matches!(&answer, Some(Err(why)) if why.contains("cannot be read")),
            "a folder that cannot be listed is reported: {answer:?}"
        );

        let mut watch = Watch::start_with(
            &scratch.0,
            Instant::now(),
            Duration::from_millis(10),
            list_dir,
        )?;
        assert_eq!(
            answer_of(&mut watch),
            Some(Ok(scratch.0.clone())),
            "a readable folder is reported as watched"
        );
        assert_eq!(watch.dir(), scratch.0, "and its folder is the one named");
        Ok(())
    }
}
