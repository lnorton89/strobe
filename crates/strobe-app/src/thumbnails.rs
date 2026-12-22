// ============================================================================
// Module:       strobe_app::thumbnails
// Description:  Thumbnails made by rendering scenes offscreen: which scenes
//               want one, the queue of them, and how long each is rendered
//               before its frame is taken.
//
// Dependencies: std (collections, path); crate::library, crate::audio
// ============================================================================

//! Thumbnails rendered for scenes that have none (D547).
//!
//! The browser shows a scene's `IMAGE_PATH` (D212), and "Use frame as
//! picture" takes one from the live frame (D222). This makes one without
//! the operator: the scene is loaded at the thumbnail's size
//! ([`crate::snapshot::SIZE`]), run for [`RENDER_SECONDS`] of scene time so
//! feedback buffers and slow fades have filled in, and its last frame is
//! written by [`crate::snapshot::save`], as the live capture is.
//!
//! The Library's thumbnail button queues every scene that wants one
//! ([`wanting`]); a finished Shadertoy import queues the new scene. The app
//! works the [`Queue`] one scene at a time, in steps no longer than the
//! show has GPU time for ([`crate::behind`], D1177), so the output keeps
//! drawing in between.

use crate::audio::AudioInput;
use crate::library::{Entry, Source};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The scene time rendered before the frame is taken, in seconds.
pub const RENDER_SECONDS: f32 = 3.0;

/// The time step of a thumbnail render: 30 frames a second of scene time.
pub const DT: f32 = 1.0 / 30.0;

/// The most frames rendered in one step of the app's loop.
pub const FRAMES_PER_STEP: u32 = 15;

/// GPU time a scene's run-up may take in all before it is shortened: a scene
/// that costs more a frame than this allows for [`frames`] of them gets
/// fewer, further apart (D1177).
pub const RUN_UP_GPU: Duration = Duration::from_secs(4);

/// Where in the synthetic track a run-up begins, in seconds: its last frame
/// is just after the last beat of a four-bar phrase, with every level up.
const SOUND_FROM: f32 = 4.55;

/// The sound a thumbnail is made to: the synthetic track, moving on with
/// the scene's own frames. Not what plays in the room, which would give a
/// scene that counts beats one shape or eight, and a silent room a dark
/// picture, by the moment the frame happened to be drawn (D1177).
pub fn sound() -> AudioInput {
    let mut sound = AudioInput::new(false);
    sound.advance(SOUND_FROM);
    sound
}

/// How long a scene's media may take to show something before its run-up
/// starts without it: a camera nobody plugged in, a video on a slow disk.
pub const MEDIA_WAIT: Duration = Duration::from_secs(5);

/// How many scenes may be built ahead while a driver finishes their programs
/// behind a show (D1178). They hold no targets yet.
pub const SETTLING: usize = 4;

/// GPU time after which a scene is left without a picture (D1177).
pub const GIVE_UP_GPU: Duration = Duration::from_secs(12);

/// Frames a scene needs after its first when it reads no earlier frame:
/// two, so the driver has finished what it defers to the first draw.
pub const STATELESS_FRAMES: u32 = 2;

/// Draws one step of the run-up: calls `draw`, which draws on with a frame
/// and says whether it finished it, until the step may hold no more GPU work
/// (`draw` says no), `left` frames are drawn, or the calls themselves have
/// taken `budget` of this thread's time by `spent`, asked after every frame
/// (D1096). What `draw` queues is bounded by [`crate::behind`], not here: a
/// clock on this thread does not see what the GPU will take (D1177).
/// Returns how many frames were finished; it allocates nothing.
pub fn run_step(
    budget: Duration,
    left: u32,
    mut spent: impl FnMut() -> Duration,
    mut draw: impl FnMut() -> bool,
) -> u32 {
    let mut finished = 0;
    while finished < left.min(FRAMES_PER_STEP) && draw() {
        finished += 1;
        if spent() >= budget {
            break;
        }
    }
    finished
}

/// The rest of a scene's run-up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunUp {
    /// Frames still to draw.
    pub left: u32,
    /// Frames drawn.
    pub done: u32,
    /// Scene time from one to the next.
    pub dt: f32,
    /// Frames still to be taken through without being drawn, before the
    /// first.
    pub skipped: u32,
}

impl RunUp {
    /// Counts frames drawn.
    pub fn drew(&mut self, frames: u32) {
        self.left = self.left.saturating_sub(frames);
        self.done += frames;
    }

    /// Fits the rest to what the GPU has `spent` on the frames so far: a
    /// scene too dear for all of them within [`RUN_UP_GPU`] gets as many as
    /// fit, at least one more, with the same scene time over fewer steps.
    /// `false` when it has had [`GIVE_UP_GPU`] and is still not there.
    pub fn fit(&mut self, spent: Duration) -> bool {
        if self.left == 0 {
            return true;
        }
        if spent >= GIVE_UP_GPU {
            return false;
        }
        if self.done == 0 || spent.is_zero() {
            return true;
        }
        let frame = spent.as_secs_f32() / self.done as f32;
        let room = RUN_UP_GPU.saturating_sub(spent).as_secs_f32();
        let fit = ((room / frame) as u32).max(1);
        if fit < self.left {
            self.dt *= self.left as f32 / fit as f32;
            self.left = fit;
        }
        true
    }
}

/// Whether the next scene may be loaded now. A load on a driver that links
/// on the calling thread holds the output for its whole compile, so it waits
/// until the output shows nothing: no scene playing or the window hidden. A
/// driver that compiles in the background is handed the scene and polled
/// (`Session::begin`), which never stalls, so it may load any time
/// (`unthrottled`, also true while a link helper is working, and when
/// `prerender::gate_lifted`; G-15, D1095, see `prerender::may_step`).
pub fn may_load(unthrottled: bool, output_visible: bool, scene_playing: bool) -> bool {
    unthrottled || !output_visible || !scene_playing
}

/// The run-up of a scene that was just loaded: every frame drawn for one
/// that builds on earlier frames (or a script that may), and only the last
/// [`STATELESS_FRAMES`] of them for one that does not. The others are skipped
/// and not jumped over: a control that eases, a bang that dies away and an
/// import's clock have a past even where the picture has none, so they are
/// taken through every frame (`Session::skip_frame`, D1177).
pub fn run_up(draws_history: bool, scripted: bool) -> RunUp {
    let skipped = if draws_history || scripted {
        0
    } else {
        frames().saturating_sub(STATELESS_FRAMES)
    };
    RunUp {
        left: frames() - skipped,
        done: 0,
        skipped,
        dt: DT,
    }
}

/// Frames rendered before the frame is taken.
pub fn frames() -> u32 {
    (RENDER_SECONDS / DT).round() as u32
}

/// The scenes in `entries` that want a thumbnail: one Strobe may write
/// (not inside Synesthesia's install) whose `IMAGE_PATH` names no file.
pub fn wanting(entries: &[Entry]) -> Vec<PathBuf> {
    entries
        .iter()
        .filter(|entry| writable(entry.source))
        .filter(|entry| !entry.thumbnail.as_ref().is_some_and(|path| path.is_file()))
        .map(|entry| entry.dir.clone())
        .collect()
}

/// Whether Strobe may write a scene from `source`.
fn writable(source: Source) -> bool {
    match source {
        Source::Own | Source::Folder | Source::SynesthesiaFolder => true,
        Source::Synesthesia => false,
    }
}

/// Scene folders waiting for a thumbnail, and how far the run has got.
#[derive(Debug, Default)]
pub struct Queue {
    /// Folders still to render, in order.
    pending: VecDeque<PathBuf>,
    /// Folders handed out by [`Queue::take_next`] and finished since the queue
    /// was last empty.
    done: usize,
    /// The folder being rendered now.
    current: Option<PathBuf>,
}

impl Queue {
    /// Queues `dirs`, skipping any queued or being rendered already.
    /// Returns how many were added.
    pub fn add(&mut self, dirs: impl IntoIterator<Item = PathBuf>) -> usize {
        let mut added = 0;
        for dir in dirs {
            if self.current.as_ref() == Some(&dir) || self.pending.contains(&dir) {
                continue;
            }
            self.pending.push_back(dir);
            added += 1;
        }
        added
    }

    /// The next folder to render, now the current one.
    pub fn take_next(&mut self) -> Option<PathBuf> {
        let next = self.pending.pop_front();
        self.current.clone_from(&next);
        next
    }

    /// [`Self::take_next`], passing over the folders that have to wait
    /// (`waits`), which keep their place.
    pub fn take_next_but(&mut self, waits: impl Fn(&Path) -> bool) -> Option<PathBuf> {
        let at = self.pending.iter().position(|dir| !waits(dir))?;
        let next = self.pending.remove(at);
        self.current.clone_from(&next);
        next
    }

    /// Puts the current folder back to wait, behind the others.
    pub fn postpone(&mut self) {
        if let Some(dir) = self.current.take() {
            self.pending.push_back(dir);
        }
    }

    /// The current folder is finished, picture or not. When nothing is
    /// left, the count starts over for the next run.
    pub fn finish(&mut self) {
        self.current = None;
        self.done += 1;
        if self.pending.is_empty() {
            self.done = 0;
        }
    }

    /// Gives up the queue: nothing waits, and the count starts over. The
    /// folder being rendered, if any, is finished by its own step.
    pub fn cancel(&mut self) {
        self.pending.clear();
        if self.current.is_none() {
            self.done = 0;
        }
    }

    /// `(finished, total)` while a run is going, for the browser.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let busy = usize::from(self.current.is_some());
        let total = self.done + busy + self.pending.len();
        (total > 0).then_some((self.done, total))
    }

    /// Whether a folder has been handed out and not finished.
    pub fn is_rendering(&self) -> bool {
        self.current.is_some()
    }

    /// Whether a folder is being rendered or waits.
    pub fn is_busy(&self) -> bool {
        self.current.is_some() || !self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, source: Source, thumbnail: Option<PathBuf>) -> Entry {
        let mut entry = Entry::new(name.to_string(), PathBuf::from(name)).from_source(source);
        entry.thumbnail = thumbnail;
        entry
    }

    #[test]
    fn scenes_without_a_picture_that_strobe_may_write_want_one() -> anyhow::Result<()> {
        let scratch = crate::library::fake::Scratch::new("thumbs-wanting")?;
        let picture = scratch.0.join("thumbnail.jpg");
        std::fs::write(&picture, b"jpeg")?;
        let entries = [
            entry("none", Source::Own, None),
            entry("has", Source::Folder, Some(picture)),
            entry("gone", Source::Folder, Some(scratch.0.join("missing.jpg"))),
            entry("shipped", Source::Synesthesia, None),
            entry("theirs", Source::SynesthesiaFolder, None),
        ];
        assert_eq!(
            wanting(&entries),
            [
                PathBuf::from("none"),
                PathBuf::from("gone"),
                PathBuf::from("theirs")
            ],
            "no picture or a missing one, never inside Synesthesia's install"
        );
        Ok(())
    }

    #[test]
    fn the_queue_skips_repeats_and_counts_a_run() -> anyhow::Result<()> {
        let mut queue = Queue::default();
        assert_eq!(queue.progress(), None, "idle");
        let added = queue.add([PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("a")]);
        assert_eq!(added, 2, "a repeat is not queued twice");
        assert_eq!(queue.take_next(), Some(PathBuf::from("a")), "in order");
        assert_eq!(queue.add([PathBuf::from("a")]), 0, "nor the one rendering");
        assert_eq!(queue.progress(), Some((0, 2)), "one rendering, one waiting");
        queue.finish();
        assert_eq!(queue.progress(), Some((1, 2)), "one done");
        assert_eq!(queue.take_next(), Some(PathBuf::from("b")), "the next");
        queue.finish();
        assert!(!queue.is_busy() && queue.progress().is_none(), "done");
        queue.add([PathBuf::from("c")]);
        assert_eq!(queue.progress(), Some((0, 1)), "a new run counts afresh");
        assert_eq!(frames(), 90, "three seconds at 30 frames a second");
        Ok(())
    }

    /// A GPU that works through its queue after the calls that filled it have
    /// returned, and an output that puts a frame of `show` ms into it at each
    /// refresh. One turn of the loop is one refresh.
    struct LateGpu {
        now: f64,
        free_at: f64,
        show: f64,
        worst_gap: f64,
        turns: u32,
    }

    const REFRESH: f64 = 1000.0 / 60.0;

    impl LateGpu {
        fn new(show: f64) -> Self {
            Self {
                now: 0.0,
                free_at: 0.0,
                show,
                worst_gap: 0.0,
                turns: 0,
            }
        }

        fn queue(&mut self, ms: f64) {
            self.free_at = self.free_at.max(self.now) + ms;
        }

        /// The show's next frame: it is on the screen at the refresh after
        /// the GPU has worked through what is before it.
        fn refresh(&mut self) {
            self.queue(self.show);
            let shown = (self.free_at.max(self.now + REFRESH) / REFRESH).ceil() * REFRESH;
            // The swap holds the loop until then.
            self.worst_gap = self.worst_gap.max(shown - self.now);
            self.now = shown;
            self.turns += 1;
        }
    }

    /// A scene of three passes of 1920x1080 pixels at `ns` nanoseconds each,
    /// drawn for its whole run-up under the rule.
    fn paced(show: f64, ns: f64) -> anyhow::Result<LateGpu> {
        use strobe_gfx::slices::{Cost, Pacer};
        const PIXELS: u64 = 1920 * 1080;
        let mut gpu = LateGpu::new(show);
        let mut pacer = Pacer::new(3);
        let mut run = run_up(true, false);
        let (mut pass, mut from) = (0_usize, 0_u64);
        let mut in_flight: Option<(f64, f64)> = None;
        while run.left > 0 {
            anyhow::ensure!(gpu.turns < 100_000, "it never ends");
            if let Some((_, took)) = in_flight.take_if(|(done, _)| *done <= gpu.now) {
                pacer.took(Cost::Measured(Duration::from_secs_f64(took / 1000.0)));
                if !run.fit(pacer.spent()) {
                    break;
                }
            }
            if crate::behind::may_queue(in_flight.is_some(), None, None) {
                pacer.begin(crate::behind::step_budget(true, 16.6, Some(show as f32)));
                let mut step = 0.0;
                let finished = run_step(
                    Duration::MAX,
                    run.left,
                    || Duration::ZERO,
                    || {
                        while pass < 3 {
                            // A player's own units: a pass, then its mips.
                            let unit = pass * 2;
                            let area = pacer.grant(unit, PIXELS - from, PIXELS);
                            if area == 0 {
                                return false;
                            }
                            step += area as f64 * ns / 1.0e6;
                            from += area;
                            pacer.drew(unit, area, from == PIXELS);
                            if from == PIXELS {
                                from = 0;
                                pass += 1;
                            }
                        }
                        pass = 0;
                        true
                    },
                );
                run.drew(finished);
                gpu.queue(step);
                in_flight = Some((gpu.free_at, step));
            }
            gpu.refresh();
        }
        Ok(gpu)
    }

    /// The rule before D1177: as many frames as fit 4 ms of this thread's
    /// time, which queueing a frame takes next to none of.
    fn by_the_clock(show: f64, ns: f64) -> LateGpu {
        let mut gpu = LateGpu::new(show);
        let mut left = frames();
        while left > 0 {
            let drawn = run_step(Duration::from_millis(4), left, || Duration::ZERO, || true);
            gpu.queue(f64::from(drawn) * 3.0 * 1920.0 * 1080.0 * ns / 1.0e6);
            left -= drawn;
            gpu.refresh();
        }
        gpu
    }

    #[test]
    fn a_scene_that_has_to_wait_lets_the_others_go_first() -> anyhow::Result<()> {
        let mut queue = Queue::default();
        queue.add(["new", "seen", "other"].map(PathBuf::from));
        let waits = |dir: &Path| dir == Path::new("new");
        assert_eq!(
            queue.take_next_but(waits),
            Some(PathBuf::from("seen")),
            "passed over"
        );
        queue.postpone();
        assert_eq!(queue.progress(), Some((0, 3)), "put back, not counted done");
        assert_eq!(
            queue.take_next_but(waits),
            Some(PathBuf::from("other")),
            "on"
        );
        queue.finish();
        assert_eq!(
            queue.take_next_but(waits),
            Some(PathBuf::from("seen")),
            "again"
        );
        queue.finish();
        assert_eq!(
            queue.take_next_but(waits),
            None,
            "only the waiting one is left"
        );
        assert!(
            queue.is_busy() && !queue.is_rendering(),
            "and it still waits"
        );
        assert_eq!(
            queue.take_next_but(|_| false),
            Some(PathBuf::from("new")),
            "until it may"
        );
        Ok(())
    }

    #[test]
    fn a_scene_far_too_heavy_for_the_gpu_leaves_no_gap_over_two_refreshes() -> anyhow::Result<()> {
        // 400 ms a frame, behind scenes of 2, 6 and 12 ms a frame.
        for show in [2.0, 6.0, 12.0] {
            let before = by_the_clock(show, 64.0);
            assert!(
                before.worst_gap > 5000.0,
                "the old rule freezes the show for seconds, or this test shows nothing: {:.0} ms",
                before.worst_gap
            );
            let after = paced(show, 64.0)?;
            assert!(
                after.worst_gap < 2.0 * REFRESH + 0.01,
                "behind {show} ms: a gap of {:.1} ms",
                after.worst_gap
            );
        }
        Ok(())
    }

    #[test]
    fn a_scene_too_dear_for_its_run_up_gets_fewer_frames_over_the_same_time() -> anyhow::Result<()>
    {
        let mut cheap = run_up(true, false);
        cheap.drew(1);
        assert!(cheap.fit(Duration::from_millis(40)), "goes on");
        assert_eq!((cheap.left, cheap.dt), (89, DT), "40 ms a frame: all of it");

        let mut dear = run_up(true, false);
        dear.drew(1);
        assert!(dear.fit(Duration::from_millis(400)), "goes on");
        assert_eq!(dear.left, 9, "4 s at 400 ms a frame, one drawn");
        let reached = DT + dear.dt * dear.left as f32;
        assert!(
            (reached - RENDER_SECONDS).abs() < 0.01,
            "the picture is still of three seconds in: {reached}"
        );

        let mut still = run_up(false, false);
        still.drew(1);
        assert!(
            still.fit(Duration::from_secs(5)),
            "one more, whatever it costs"
        );
        assert_eq!(
            (still.left, still.dt),
            (1, DT),
            "its clock already stands there"
        );
        assert!(!still.fit(GIVE_UP_GPU), "until it has had its share");
        let mut never = run_up(true, false);
        assert!(never.fit(Duration::from_secs(1)), "not one frame yet");
        assert!(!never.fit(GIVE_UP_GPU), "and it is given up");
        Ok(())
    }

    #[test]
    fn a_step_stops_at_its_frames_its_time_or_when_no_more_fits() -> anyhow::Result<()> {
        let ms = Duration::from_millis;
        assert_eq!(
            run_step(ms(30), 90, || Duration::ZERO, || true),
            FRAMES_PER_STEP,
            "capped"
        );
        assert_eq!(
            run_step(ms(30), 2, || Duration::ZERO, || true),
            2,
            "what is left"
        );
        assert_eq!(run_step(ms(30), 0, || Duration::ZERO, || true), 0, "none");
        let mut calls = 0;
        let some = run_step(
            ms(30),
            90,
            || Duration::ZERO,
            || {
                calls += 1;
                calls < 4
            },
        );
        assert_eq!(some, 3, "the fourth did not fit");
        // Scripts and uploads are this thread's time (D1096).
        let clock = std::cell::Cell::new(0);
        let slow = run_step(
            ms(4),
            90,
            || ms(clock.get()),
            || {
                clock.set(clock.get() + 3);
                true
            },
        );
        assert_eq!(slow, 2, "3 ms a frame in 4 ms");
        Ok(())
    }

    #[test]
    fn a_blocking_load_waits_for_an_idle_output() -> anyhow::Result<()> {
        assert!(
            may_load(true, true, true),
            "a background compile never stalls"
        );
        assert!(
            !may_load(false, true, true),
            "a visible, playing output waits"
        );
        assert!(
            may_load(false, false, true),
            "a hidden output may be stalled"
        );
        assert!(may_load(false, true, false), "so may one showing nothing");
        Ok(())
    }

    #[test]
    fn only_a_scene_with_history_needs_the_full_run_up() -> anyhow::Result<()> {
        let drawn = |up: RunUp| (up.skipped, up.left);
        assert_eq!(drawn(run_up(true, false)), (0, 90), "feedback");
        assert_eq!(drawn(run_up(false, true)), (0, 90), "a script");
        assert_eq!(
            drawn(run_up(false, false)),
            (88, STATELESS_FRAMES),
            "stateless: taken through all but the last two"
        );
        Ok(())
    }
}
