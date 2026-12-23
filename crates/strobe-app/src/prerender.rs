// ============================================================================
// Module:       strobe_app::prerender
// Description:  The library's prerendered scenes: which are still to do,
//               which are parked ready, and whether a parked one still
//               matches its folder.
//
// Dependencies: std (collections, fs, thread, time)
// ============================================================================

//! Prerendered library scenes (D542).
//!
//! A scene's first load compiles its shaders, starts its script and reads
//! its images on the thread that draws the output, which shows as a stall
//! of tens to hundreds of milliseconds. Prerendering does that work ahead:
//! at launch and whenever the library is listed again, every scene is
//! loaded at 1x1, drawn once so the driver finishes what it defers to the
//! first draw, and parked here. Loading a parked scene is then a resize and
//! a restart, which costs about a frame.
//!
//! [`Prerender`] is the bookkeeping, generic over what it parks so the
//! tests can park numbers; the app parks a
//! [`Session`](crate::session::Session) and does one scene per step (a
//! step blocks for that scene's compile, as a playlist's precompile does,
//! D151).
//!
//! - **Planned from the library.** [`Prerender::plan`] queues every scene
//!   folder not parked already, and drops parked scenes the library no
//!   longer lists. A rescan therefore prerenders only what is new.
//! - **Checked before use.** A parked scene carries a [`Stamp`] of its
//!   folder (file count, bytes, newest change) taken before it was read.
//!   [`Prerender::take`] hands it out only while the folder still matches,
//!   so an edit made in the Editor or outside Strobe is never hidden by a
//!   stale copy: the caller loads it fresh instead.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use strobe_gfx::gl::FirstDraw;

/// What a scene folder holds, enough to tell that it changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    files: u64,
    bytes: u64,
    newest: Option<SystemTime>,
}

/// The most files walked to stamp one folder; past it the folder is not
/// stamped, and a scene that cannot be stamped is never handed out parked.
const MAX_WALK: u64 = 4000;

/// A disk made slow on purpose: how long each read of a scene folder takes, and
/// text the folder's path has to hold.
static SLOW: std::sync::Mutex<Option<(Duration, String)>> = std::sync::Mutex::new(None);

/// Makes every read of a scene folder whose path holds `within` take `each`
/// longer (`STROBE_FAULT=slow-disk@<ms>`, and the tests), as a busy computer, a
/// spinning disk or a network drive does.
pub fn make_disk_slow(each: Duration, within: &str) {
    *SLOW
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((each, within.to_string()));
}

/// Where a scene's folder is read: waits when [`make_disk_slow`] says so.
pub(crate) fn slow_disk(path: &Path) {
    let slow = SLOW
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some((each, within)) = slow
        && path.to_string_lossy().contains(&within)
    {
        std::thread::sleep(each);
    }
}

/// The stamp of the scene folder `dir`: every file under it, counted,
/// summed and dated. `None` when it cannot be read or holds too much.
pub fn stamp(dir: &Path) -> Option<Stamp> {
    slow_disk(dir);
    let mut total = Stamp {
        files: 0,
        bytes: 0,
        newest: None,
    };
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let meta = std::fs::symlink_metadata(&next).ok()?;
        total.newest = total.newest.max(meta.modified().ok());
        if meta.is_dir() {
            stack.extend(
                std::fs::read_dir(&next)
                    .ok()?
                    .filter_map(Result::ok)
                    .map(|entry| entry.path()),
            );
            continue;
        }
        total.files += 1;
        total.bytes += meta.len();
        if total.files > MAX_WALK {
            return None;
        }
    }
    Some(total)
}

/// One parked scene and the stamp its folder had when it was read.
#[derive(Debug)]
struct Parked<T> {
    item: T,
    stamp: Stamp,
}

/// The library's prerendered scenes (D542).
#[derive(Debug)]
pub struct Prerender<T> {
    /// Scene folders still to prerender, in library order.
    queue: VecDeque<PathBuf>,
    /// Prerendered scenes, by folder.
    parked: HashMap<PathBuf, Parked<T>>,
    /// Scenes in the last plan.
    total: usize,
}

impl<T> Default for Prerender<T> {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            parked: HashMap::new(),
            total: 0,
        }
    }
}

impl<T> Prerender<T> {
    /// Plans a prerender of `dirs` (the library's scene folders, in order):
    /// parked scenes the list no longer names are dropped, and every folder
    /// not parked is queued, except `live`, the scene playing now, which is
    /// parked when it is replaced instead.
    pub fn plan(&mut self, dirs: &[PathBuf], live: Option<&Path>) {
        self.parked.retain(|dir, _| dirs.contains(dir));
        self.queue = dirs
            .iter()
            .filter(|dir| !self.parked.contains_key(*dir) && live != Some(dir.as_path()))
            .cloned()
            .collect();
        self.total = dirs.len();
    }

    /// The next folder to prerender, taken off the queue.
    pub fn next_queued(&mut self) -> Option<PathBuf> {
        self.queue.pop_front()
    }

    /// Parks `item`, the scene in `dir`, read when the folder was `stamp`.
    /// A scene parked again replaces the one parked before.
    pub fn park(&mut self, dir: PathBuf, item: T, stamp: Stamp) {
        self.queue.retain(|queued| *queued != dir);
        self.parked.insert(dir, Parked { item, stamp });
    }

    /// Takes the parked scene in `dir` when its folder still matches
    /// `now`, the folder's stamp as it is; a parked scene whose folder has
    /// changed (or that cannot be stamped) is dropped and `None` returned,
    /// so the caller reads the folder afresh.
    pub fn take(&mut self, dir: &Path, now: Option<Stamp>) -> Option<T> {
        let parked = self.parked.remove(dir)?;
        (Some(parked.stamp) == now).then_some(parked.item)
    }

    /// The stamp of the scene parked for `dir`.
    pub fn parked_stamp(&self, dir: &Path) -> Option<Stamp> {
        self.parked.get(dir).map(|parked| parked.stamp)
    }

    /// Takes the parked scene in `dir` with its stamp, to park it again: the
    /// folder is not looked at, and [`Self::take`] still is the check.
    pub fn take_to_park(&mut self, dir: &Path) -> Option<(T, Stamp)> {
        let parked = self.parked.remove(dir)?;
        Some((parked.item, parked.stamp))
    }

    /// Whether a scene is parked for `dir`, without taking it or checking
    /// its stamp: a load asks this to know there is no compile to wait for
    /// (D555), and [`Self::take`] still decides.
    pub fn is_parked(&self, dir: &Path) -> bool {
        self.parked.contains_key(dir)
    }

    /// Whether the scene parked for `dir` is what its folder holds `now`, so
    /// [`Self::take`] will hand it out. One that is not costs a whole load,
    /// which must not be mistaken for a parked scene's (D1183).
    pub fn is_fresh(&self, dir: &Path, now: Option<Stamp>) -> bool {
        self.parked
            .get(dir)
            .is_some_and(|parked| Some(parked.stamp) == now)
    }

    /// Drops every parked scene and the queue.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.parked.clear();
        self.total = 0;
    }

    /// How many scenes are parked.
    pub fn parked(&self) -> usize {
        self.parked.len()
    }

    /// How many scenes are still queued.
    pub fn remaining(&self) -> usize {
        self.queue.len()
    }

    /// Scenes in the last plan.
    pub fn total(&self) -> usize {
        self.total
    }
}

/// When a scene may be drawn for the first time (D1178).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstTime {
    /// Now: the driver is done with it, or there is no picture to hold.
    Now,
    /// After this long, which the driver takes to finish it by itself.
    Settled(Duration),
    /// Once no picture is live.
    Quiet,
}

/// The least a scene prepared behind a show is left to settle. The longest
/// a driver was seen to need is 0.9 s, but it has the programs of the scenes
/// before it to finish too.
pub const SETTLE: Duration = Duration::from_secs(5);

/// When a scene with a program that is `new` to this machine may be drawn,
/// with a picture `live` that a stall would hold, after a build of `took`.
///
/// ANGLE's driver finishes a program by itself after the link and says
/// nothing ([`FirstDraw::Settles`]), so it gets as long again as the build
/// took. One that finishes it at the draw ([`FirstDraw::OwnProcess`]) holds
/// every frame of the show for it, up to 1.4 s on an RX 580.
pub fn first_time(first_draw: FirstDraw, new: bool, live: bool, took: Duration) -> FirstTime {
    if !(new && live) {
        return FirstTime::Now;
    }
    match first_draw {
        FirstDraw::Ready => FirstTime::Now,
        FirstDraw::Settles => FirstTime::Settled(took.max(SETTLE)),
        FirstDraw::OwnProcess => FirstTime::Quiet,
    }
}

/// The longest a scene somebody asks for waits for its first draw, from when
/// its programs were taken: the most a scene built for them does
/// (`strobe_gfx::Settle::Asked`).
pub const ASKED_SETTLE: Duration = Duration::from_secs(2);

/// A scene that waits for its first draw.
#[derive(Debug, Clone, Copy)]
struct Held {
    since: Instant,
    /// When it has settled; `None` waits for a quiet moment.
    at: Option<Instant>,
}

/// The scenes prepared in this run with a program that was new to the
/// machine and that this process has not drawn yet, each with the moment it
/// has settled, or `None` when it waits for a quiet one (D1178).
#[derive(Debug, Default)]
pub struct Undrawn(std::collections::BTreeMap<PathBuf, Held>);

impl Undrawn {
    /// `dir`'s scene waits for its first draw, from `since` until `at` or a
    /// quiet moment.
    pub fn hold(&mut self, dir: &Path, since: Instant, at: Option<Instant>) {
        self.0.insert(dir.to_path_buf(), Held { since, at });
    }

    /// Whether `dir`'s scene, which somebody asks for at `now`, would be drawn
    /// while the driver is still at its programs, and is better left a moment
    /// longer ([`ASKED_SETTLE`]). The T480 held the show for 300 ms for one shown
    /// 0.2 s into its wait. One that waits for a quiet moment is not: waiting
    /// does nothing for it (D1210).
    pub fn settling(&self, dir: &Path, now: Instant) -> bool {
        self.0.get(dir).is_some_and(|held| {
            held.at.is_some_and(|at| now < at)
                && now.saturating_duration_since(held.since) < ASKED_SETTLE
        })
    }

    /// `dir`'s scene is drawn.
    pub fn drawn(&mut self, dir: &Path) {
        self.0.remove(dir);
    }

    /// Whether `dir`'s scene waits.
    pub fn holds(&self, dir: &Path) -> bool {
        self.0.contains_key(dir)
    }

    /// The next to draw at `now`, no longer waiting: any with no picture
    /// `live`, else one that has settled.
    pub fn take_next(&mut self, now: Instant, live: bool) -> Option<PathBuf> {
        let dir = self
            .0
            .iter()
            .find(|(_, held)| !live || held.at.is_some_and(|at| at <= now))
            .map(|(dir, _)| dir.clone())?;
        self.0.remove(&dir);
        Some(dir)
    }
}

/// The least time between two steps that compile a scene (D542).
pub const MIN_GAP: Duration = Duration::from_millis(50);

/// For each moment a step held the frame loop, the output gets this many
/// to draw before the next step (D550). So it keeps at least four fifths of
/// the time on a machine of any speed. A fixed gap did not: on the mini
/// PC's Vega 3, compiles of up to 4.3 s with 50 ms between them left the
/// output at 7 fps for the minute the library took.
pub const DRAW_PER_STEP: u32 = 4;

/// Whether the next scene may be compiled now (G-15, D994, D1095).
/// `unthrottled` is true for a driver that compiles in the background
/// itself, a link helper that is working (`Gl::links_off_thread`: the T480
/// prepared 115 scenes behind a playing one in 45 to 48 s with no late frame
/// in the second minute), or when [`gate_lifted`]. Otherwise the library
/// waits until no scene is playing: a driver that links on the frame thread
/// holds it for the whole link, and a hidden output does not help, the
/// control window draws on the same thread. A helper that turns off during
/// the run brings the gate back, since `links_off_thread` is false then.
pub fn may_step(unthrottled: bool, scene_playing: bool) -> bool {
    unthrottled || !scene_playing
}

/// How the next queued scene is prepared (D1131).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Not now: a scene is playing and this driver links on the frame thread.
    Wait,
    /// Read on a worker, then handed to the link helper or the driver a few
    /// milliseconds a frame (D859, D1117, D1122).
    Handover,
    /// Loaded whole on the frame thread, holding it for the compile
    /// (`prerender_one`). Only while no scene plays, or when the gate was
    /// lifted by `STROBE_BACKGROUND_LINKS` on purpose.
    Blocking,
}

/// Which way the next scene goes. The blocking path is reachable only on a
/// driver that links on the frame thread, and then only with nothing playing
/// (or the gate lifted by name): a hidden output does not count, the control
/// window draws on the same thread.
pub fn route(links_off_thread: bool, gate_lifted: bool, scene_playing: bool) -> Route {
    if links_off_thread {
        Route::Handover
    } else if may_step(gate_lifted, scene_playing) {
        Route::Blocking
    } else {
        Route::Wait
    }
}

/// A scene's folder being read on a worker thread (G-15, D1122): the
/// stamp and the files, taken in that order as D542 asks. A cold read costs
/// up to 51 ms on the T480's disk, a frame thread's whole budget three
/// times over, so the frame that begins a prerendered scene polls
/// [`Reading::finished`] and takes the bytes when they are in.
#[derive(Debug)]
pub struct Reading<T> {
    /// Its library row when the read began.
    pub index: usize,
    /// Its folder.
    pub dir: PathBuf,
    source: Source<T>,
}

#[derive(Debug)]
enum Source<T> {
    Running(std::thread::JoinHandle<Option<(Option<Stamp>, T)>>),
    /// A platform or process that gave no thread: read on the caller's.
    Done(Option<(Option<Stamp>, T)>),
}

impl<T: Send + 'static> Reading<T> {
    /// Starts reading `dir` with `read` on a worker thread. When no thread
    /// can be had, `read` runs here instead, so a scene is never lost for it.
    pub fn spawn(
        index: usize,
        dir: PathBuf,
        read: impl FnOnce(&Path) -> T + Send + 'static,
    ) -> Self {
        Self::spawn_with(index, dir, |dir, _| read(dir))
    }

    /// [`Self::spawn`] for a read that depends on the folder's stamp.
    pub fn spawn_with(
        index: usize,
        dir: PathBuf,
        read: impl FnOnce(&Path, Option<Stamp>) -> T + Send + 'static,
    ) -> Self {
        let work = {
            let dir = dir.clone();
            move || {
                let stamp = stamp(&dir);
                (stamp, read(&dir, stamp))
            }
        };
        let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(work)));
        let theirs = std::sync::Arc::clone(&slot);
        let spawned = std::thread::Builder::new()
            .name("scene-read".to_string())
            .spawn(move || {
                let work = theirs.lock().ok().and_then(|mut slot| slot.take());
                work.map(|work| work())
            });
        let source = match spawned {
            Ok(handle) => Source::Running(handle),
            Err(error) => {
                log::warn!("prerender: no thread to read a scene on, reading here: {error}");
                let work = slot.lock().ok().and_then(|mut slot| slot.take());
                Source::Done(work.map(|work| work()))
            }
        };
        Self { index, dir, source }
    }

    /// Whether the files are in, so [`Self::take`] will not wait.
    pub fn finished(&self) -> bool {
        match &self.source {
            Source::Running(handle) => handle.is_finished(),
            Source::Done(_) => true,
        }
    }

    /// The folder's stamp and what the read made; `None` if the reader
    /// died, which the caller treats as the scene not loading.
    pub fn take(self) -> Option<(Option<Stamp>, T)> {
        match self.source {
            Source::Running(handle) => handle.join().ok().flatten(),
            Source::Done(done) => done,
        }
    }
}

/// Whether a scene prepared now gets one-texel targets (D1119): while a
/// scene plays on a visible output, where a big allocation waits for the
/// show's GPU work. Its real targets are built when it is shown, as an
/// unprepared scene's are at load. With nothing playing nothing waits, so
/// they are built whole.
pub fn probe_sizes(scene_playing_visible: bool) -> bool {
    scene_playing_visible
}

/// Makes the prerender wait for the GPU after each prime and say how long
/// it took, to tell the driver's work at a program's first draw from
/// the frame thread's own (`STROBE_PRIME_FINISH=1`, a diagnostic: the wait
/// is itself a stall).
pub const PRIME_FINISH_ENV: &str = "STROBE_PRIME_FINISH";

/// Whether [`PRIME_FINISH_ENV`] is set to `1`.
pub fn prime_finish() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var(PRIME_FINISH_ENV).is_ok_and(|value| value == "1"))
}

/// The variable that lifts the gate on preparing the library behind a
/// playing scene whatever the driver and the helper, for measurements.
pub const BACKGROUND_LINKS_ENV: &str = "STROBE_BACKGROUND_LINKS";

/// Whether [`BACKGROUND_LINKS_ENV`] is set to `1`.
pub fn gate_lifted() -> bool {
    static LIFTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LIFTED.get_or_init(|| std::env::var(BACKGROUND_LINKS_ENV).is_ok_and(|value| value == "1"))
}

/// When the step after one that ran from `began` to `ended` may start:
/// [`DRAW_PER_STEP`] times its cost later, and never sooner than
/// [`MIN_GAP`].
pub fn next_step(began: Instant, ended: Instant) -> Instant {
    let cost = ended.saturating_duration_since(began);
    let gap = MIN_GAP.max(cost.saturating_mul(DRAW_PER_STEP));
    ended.checked_add(gap).unwrap_or(ended)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_new_to_the_machine_is_not_drawn_at_once_behind_a_show() -> anyhow::Result<()> {
        use FirstDraw::{OwnProcess, Ready, Settles};
        let secs = Duration::from_secs;
        assert_eq!(
            first_time(OwnProcess, true, true, secs(1)),
            FirstTime::Quiet,
            "it would hold the show whenever it comes"
        );
        assert_eq!(
            first_time(Settles, true, true, secs(1)),
            FirstTime::Settled(SETTLE),
            "the driver gets a while"
        );
        assert_eq!(
            first_time(Settles, true, true, secs(9)),
            FirstTime::Settled(secs(9)),
            "and longer for a long build"
        );
        assert_eq!(
            first_time(Ready, true, true, secs(1)),
            FirstTime::Now,
            "done with the link"
        );
        for driver in [OwnProcess, Settles, Ready] {
            for (new, live) in [(true, false), (false, true), (false, false)] {
                assert_eq!(
                    first_time(driver, new, live, secs(1)),
                    FirstTime::Now,
                    "{driver:?}: nothing to hold, or the driver has it"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_held_scene_is_drawn_when_it_has_settled_or_no_picture_is_live() -> anyhow::Result<()> {
        let now = Instant::now();
        let later = now + Duration::from_secs(5);
        let (a, b) = (Path::new("a"), Path::new("b"));
        let mut undrawn = Undrawn::default();
        undrawn.hold(a, now, None);
        undrawn.hold(b, now, Some(later));
        assert_eq!(undrawn.take_next(now, true), None, "neither yet");
        assert_eq!(
            undrawn.take_next(later, true),
            Some(b.to_path_buf()),
            "settled"
        );
        assert_eq!(
            undrawn.take_next(later, true),
            None,
            "the other never, live"
        );
        assert!(undrawn.holds(a) && !undrawn.holds(b), "one waits on");
        assert_eq!(
            undrawn.take_next(now, false),
            Some(a.to_path_buf()),
            "quiet now"
        );
        undrawn.hold(b, now, None);
        undrawn.drawn(b);
        assert_eq!(undrawn.take_next(now, false), None, "shown meanwhile");
        Ok(())
    }

    #[test]
    fn a_scene_asked_for_right_after_it_was_prepared_is_left_a_moment() {
        let start = Instant::now();
        let after = |ms: u64| start + Duration::from_millis(ms);
        let (settles, quiet) = (Path::new("settles"), Path::new("quiet"));
        let mut undrawn = Undrawn::default();
        undrawn.hold(settles, start, Some(after(6387)));
        undrawn.hold(quiet, start, None);
        assert!(undrawn.settling(settles, after(217)), "the T480's case");
        assert!(
            !undrawn.settling(settles, start + ASKED_SETTLE),
            "somebody waits: no longer than for a scene built for them"
        );
        assert!(
            !undrawn.settling(quiet, after(217)),
            "waiting does nothing for a driver that finishes it at the draw"
        );
        undrawn.drawn(settles);
        assert!(!undrawn.settling(settles, after(217)), "drawn meanwhile");
    }

    #[test]
    fn a_parked_scene_whose_folder_changed_is_not_taken_for_a_ready_one() -> Result<()> {
        let scratch = crate::library::fake::Scratch::new("parked-stale")?;
        std::fs::write(scratch.0.join("main.glsl"), b"one")?;
        let was = stamp(&scratch.0);
        let mut parked = Prerender::default();
        parked.park(
            scratch.0.clone(),
            1,
            was.ok_or_else(|| anyhow::anyhow!("no stamp"))?,
        );
        assert!(parked.is_fresh(&scratch.0, was), "as it was read");
        std::fs::write(scratch.0.join("thumbnail.jpg"), b"picture")?;
        let now = stamp(&scratch.0);
        assert!(parked.is_parked(&scratch.0), "it is still parked");
        assert!(
            !parked.is_fresh(&scratch.0, now) && !parked.is_fresh(&scratch.0, None),
            "and its load is a whole one"
        );
        Ok(())
    }
    use anyhow::Result;

    /// The blocking prerender (`prerender_one`) holds the frame thread for a
    /// whole compile, so the route to it is closed while a scene plays unless
    /// the gate was lifted by name; a driver that links off the thread never
    /// takes it (G-15, D1131).
    #[test]
    fn the_blocking_prerender_runs_only_with_nothing_playing() -> Result<()> {
        for off_thread in [false, true] {
            for lifted in [false, true] {
                for playing in [false, true] {
                    let route = route(off_thread, lifted, playing);
                    assert_eq!(
                        route == Route::Handover,
                        off_thread,
                        "off the thread {off_thread}, lifted {lifted}, playing {playing}: the handover is the off-thread route"
                    );
                    if route == Route::Blocking {
                        assert!(
                            !off_thread && (!playing || lifted),
                            "blocking with off_thread {off_thread}, lifted {lifted}, playing {playing}"
                        );
                    }
                }
            }
        }
        assert_eq!(
            route(false, false, true),
            Route::Wait,
            "a show on a driver that links here: the library waits"
        );
        assert_eq!(
            route(false, false, false),
            Route::Blocking,
            "nothing playing: it may hold the frame thread"
        );
        Ok(())
    }

    /// A scene's files are read on the worker, never on the thread that
    /// asked: the reader is slowed to a cold disk's 60 ms and the asking
    /// thread is back at once, still free, with the read not yet done
    /// (G-15, D1122).
    #[test]
    fn a_scene_is_read_on_a_worker_and_the_caller_is_not_held() -> Result<()> {
        let caller = std::thread::current().id();
        let began = Instant::now();
        let reading = Reading::spawn(3, PathBuf::from("no-such-folder"), move |_| {
            std::thread::sleep(Duration::from_millis(60));
            std::thread::current().id()
        });
        assert!(
            began.elapsed() < Duration::from_millis(30),
            "starting the read must not wait for it, took {:?}",
            began.elapsed()
        );
        assert!(
            !reading.finished(),
            "a 60 ms read cannot be done the moment it starts"
        );
        assert_eq!(reading.index, 3, "the library row travels with the read");
        let mut polls = 0;
        while !reading.finished() {
            polls += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(polls > 3, "the caller kept polling meanwhile ({polls})");
        let (stamp, reader) = reading
            .take()
            .ok_or_else(|| anyhow::anyhow!("reader died"))?;
        assert_ne!(reader, caller, "the read ran on another thread");
        assert!(stamp.is_none(), "a folder that does not exist has no stamp");
        Ok(())
    }

    /// The stamp is taken before the files are read (D542): an edit between
    /// the two shows as a changed folder, not a stale copy.
    #[test]
    fn the_stamp_is_taken_before_the_read() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("a.txt"), "one")?;
        let reading = Reading::spawn(0, dir.clone(), |dir| {
            std::fs::read_to_string(dir.join("a.txt")).unwrap_or_default()
        });
        let (before, text) = reading
            .take()
            .ok_or_else(|| anyhow::anyhow!("reader died"))?;
        let now = stamp(&dir);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(text, "one", "the worker read the folder's file");
        assert_eq!(before, now, "an untouched folder stamps the same after");
        assert!(before.is_some(), "a folder that exists is stamped");
        Ok(())
    }

    /// A blocking driver's prerender never compiles while a show is live:
    /// a fake compile costing 700 ms (12-silicon-atlas on the T480) is run
    /// by the same step rule the app uses, and no step starts while the
    /// output is visible and playing; once idle the library drains.
    #[test]
    fn a_blocking_driver_never_compiles_under_a_live_output() -> Result<()> {
        const COMPILE: Duration = Duration::from_millis(700);
        let start = Instant::now();
        let mut queue: Prerender<u32> = Prerender::default();
        let dirs: Vec<PathBuf> = (0..5).map(|n| PathBuf::from(format!("scene{n}"))).collect();
        queue.plan(&dirs, None);
        // 60 s of 60 Hz frames, a scene playing: nothing steps.
        let mut next = start;
        let mut stalled = Duration::ZERO;
        for frame in 0..3600u32 {
            let now = start + Duration::from_millis(u64::from(frame) * 16);
            if now >= next && may_step(false, true) && queue.next_queued().is_some() {
                stalled = stalled.max(COMPILE);
                next = next_step(now, now + COMPILE);
            }
        }
        assert_eq!(stalled, Duration::ZERO, "no frame held by a compile");
        assert_eq!(queue.remaining(), 5, "the library waits");
        // Nothing plays: each step is spaced four costs apart.
        let mut now = start;
        let mut steps = 0;
        let mut earliest = now;
        while queue.remaining() > 0 {
            if now >= earliest && may_step(false, false) && queue.next_queued().is_some() {
                steps += 1;
                earliest = next_step(now, now + COMPILE);
            }
            now += Duration::from_millis(16);
        }
        assert_eq!(steps, 5, "idle, every scene is compiled");
        assert!(may_step(true, true), "a background compile may go");
        Ok(())
    }

    /// A scratch folder removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Result<Self> {
            let dir =
                std::env::temp_dir().join(format!("strobe-prerender-{}-{tag}", std::process::id()));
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

    fn dirs(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_output_keeps_four_fifths_of_the_time_however_slow_a_step_is() -> Result<()> {
        let began = Instant::now();
        for cost_ms in [0_u64, 5, 12, 100, 400, 4300] {
            let ended = began + Duration::from_millis(cost_ms);
            let next = next_step(began, ended);
            let gap = next.duration_since(ended);
            assert!(gap >= MIN_GAP, "{cost_ms} ms: never sooner than the floor");
            let cost = ended.duration_since(began);
            assert!(
                gap >= cost * DRAW_PER_STEP,
                "{cost_ms} ms: the output draws {DRAW_PER_STEP} times as long as the step held it"
            );
            let share = gap.as_secs_f64() / (gap + cost).as_secs_f64();
            // At exactly four times the cost the share is 0.8, which f64
            // may hold a hair under.
            assert!(
                share >= 0.8 - 1e-9,
                "{cost_ms} ms: the output's share is {share:.2}"
            );
        }
        // A cheap step keeps the old pace: the floor, not a multiple.
        let quick = began + Duration::from_millis(2);
        assert_eq!(
            next_step(began, quick).duration_since(quick),
            MIN_GAP,
            "a 2 ms step waits the 50 ms floor"
        );
        Ok(())
    }

    #[test]
    fn a_plan_queues_what_is_not_parked_or_live_and_drops_what_is_gone() -> Result<()> {
        let scratch = Scratch::new("plan")?;
        let Some(stamp) = stamp(&scratch.0) else {
            anyhow::bail!("an empty folder is stamped");
        };
        let mut prerender = Prerender::default();
        prerender.plan(&dirs(&["a", "b", "c"]), Some(Path::new("b")));
        assert_eq!(
            (prerender.total(), prerender.remaining()),
            (3, 2),
            "everything but the live scene is queued"
        );
        assert_eq!(
            prerender.next_queued(),
            Some(PathBuf::from("a")),
            "in order"
        );
        prerender.park(PathBuf::from("a"), 1, stamp);
        prerender.park(PathBuf::from("b"), 2, stamp);
        assert_eq!(
            (prerender.parked(), prerender.remaining()),
            (2, 1),
            "the live scene parked when replaced; c still to do"
        );

        prerender.plan(&dirs(&["a", "c", "d"]), None);
        assert_eq!(
            prerender.parked(),
            1,
            "b left the library, so it is dropped"
        );
        assert_eq!(
            (
                prerender.next_queued(),
                prerender.next_queued(),
                prerender.next_queued()
            ),
            (Some(PathBuf::from("c")), Some(PathBuf::from("d")), None),
            "a rescan queues only what is not parked"
        );
        prerender.clear();
        assert_eq!(
            (prerender.parked(), prerender.remaining(), prerender.total()),
            (0, 0, 0),
            "cleared"
        );
        Ok(())
    }

    #[test]
    fn a_parked_scene_is_handed_out_only_while_its_folder_is_unchanged() -> Result<()> {
        let scratch = Scratch::new("stamp")?;
        let scene = scratch.0.join("ink");
        std::fs::create_dir_all(scene.join("images"))?;
        std::fs::write(
            scene.join("main.glsl"),
            "vec4 renderMain() { return vec4(1.0); }",
        )?;
        std::fs::write(scene.join("images/a.png"), b"x")?;
        let before = stamp(&scene);
        assert!(before.is_some(), "a scene folder is stamped");

        let mut prerender = Prerender::default();
        if let Some(before) = before {
            prerender.park(scene.clone(), 7, before);
        }
        assert_eq!(
            prerender.take(&scene, stamp(&scene)),
            Some(7),
            "unchanged: handed out"
        );
        assert_eq!(prerender.take(&scene, stamp(&scene)), None, "and only once");

        if let Some(before) = before {
            prerender.park(scene.clone(), 8, before);
        }
        std::fs::write(
            scene.join("main.glsl"),
            "vec4 renderMain() { return vec4(0.5, 0.5, 0.5, 1.0); }",
        )?;
        assert_eq!(
            prerender.take(&scene, stamp(&scene)),
            None,
            "an edited scene is not handed out stale"
        );
        assert_eq!(prerender.parked(), 0, "and the stale copy is dropped");
        assert_eq!(
            stamp(&scratch.0.join("missing")),
            None,
            "a folder that is not there has no stamp"
        );
        Ok(())
    }

    #[test]
    fn one_texel_targets_only_while_a_scene_plays_on_a_visible_output() -> Result<()> {
        assert!(probe_sizes(true), "behind a show the targets wait small");
        assert!(
            !probe_sizes(false),
            "with nothing playing they are built whole"
        );
        Ok(())
    }
}
