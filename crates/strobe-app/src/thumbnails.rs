// ============================================================================
// Module:       strobe_app::thumbnails
// Description:  Thumbnails made by rendering scenes offscreen: which scenes
//               want one, the queue of them, and how long each is rendered
//               before its frame is taken.
//
// Dependencies: std (collections, path); crate::library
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
//! works the [`Queue`] one scene at a time, [`FRAMES_PER_STEP`] frames a
//! step, so the output keeps drawing in between; a scene's compile still
//! blocks for its step, as a prerender's does (D542).

use crate::library::{Entry, Source};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

/// The scene time rendered before the frame is taken, in seconds.
pub const RENDER_SECONDS: f32 = 3.0;

/// The time step of a thumbnail render: 30 frames a second of scene time.
pub const DT: f32 = 1.0 / 30.0;

/// The most frames rendered in one step of the app's loop.
pub const FRAMES_PER_STEP: u32 = 15;

/// What one step may spend while a scene is live on a visible output
/// (G-15, D939): a quarter of a 60 fps frame, so the output's own frame
/// still fits in the other three quarters on a machine that has the time.
pub const LIVE_STEP_BUDGET: Duration = Duration::from_millis(4);

/// What one step may spend while the output is hidden or shows nothing.
pub const IDLE_STEP_BUDGET: Duration = Duration::from_millis(30);

/// Frames a scene needs after its first when it reads no earlier frame:
/// two, so the driver has finished what it defers to the first draw.
pub const STATELESS_FRAMES: u32 = 2;

/// How many frames to render in one step: as many as fit in `budget` at
/// `frame_cost` (what the step's first frame took), at least one so a slow
/// machine still gets there, never more than [`FRAMES_PER_STEP`] or `left`.
pub fn frames_in_step(budget: Duration, frame_cost: Duration, left: u32) -> u32 {
    let fit = if frame_cost.is_zero() {
        FRAMES_PER_STEP
    } else {
        let whole = budget.as_nanos() / frame_cost.as_nanos();
        u32::try_from(whole).unwrap_or(FRAMES_PER_STEP)
    };
    fit.clamp(1, FRAMES_PER_STEP).min(left)
}

/// Renders one step of the run-up: calls `draw` for a frame, then for as
/// many more as fit in `budget` by `spent`, the time since the step began,
/// asked again after every frame (D1096). The count from the first frame's
/// cost ([`frames_in_step`]) is only the most it will try: a scene whose
/// first frame is cheap and whose later ones are not would otherwise run all
/// of them in one go. (This was thought to be the T480's 400 ms gap; it was
/// not, that was the prime, D1097.) At least one frame is drawn, so a slow machine still gets there.
/// Returns how many frames were drawn; it allocates nothing.
pub fn run_step(
    budget: Duration,
    left: u32,
    mut spent: impl FnMut() -> Duration,
    mut draw: impl FnMut(),
) -> u32 {
    let mut drawn = 0;
    let mut cap = left.min(1);
    while drawn < cap {
        draw();
        drawn += 1;
        if drawn == 1 {
            cap = frames_in_step(budget, spent(), left);
        } else if spent() >= budget {
            break;
        }
    }
    drawn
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

/// The frames to render after the scene loads, and whether the clock first
/// jumps to [`RENDER_SECONDS`]: the full run-up for a scene that builds on
/// earlier frames (or a script that does), two frames at the end time for
/// one that does not.
pub fn run_up(reads_history: bool, scripted: bool) -> (u32, bool) {
    if reads_history || scripted {
        (frames(), false)
    } else {
        (STATELESS_FRAMES, true)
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

    #[test]
    fn a_step_renders_what_fits_the_budget_and_at_least_one_frame() -> anyhow::Result<()> {
        let ms = Duration::from_millis;
        assert_eq!(frames_in_step(ms(4), ms(1), 90), 4, "four 1 ms frames");
        assert_eq!(
            frames_in_step(ms(4), ms(40), 90),
            1,
            "a slow frame still goes"
        );
        assert_eq!(frames_in_step(ms(30), ms(1), 90), FRAMES_PER_STEP, "capped");
        assert_eq!(
            frames_in_step(ms(4), ms(1), 2),
            2,
            "never past what is left"
        );
        assert_eq!(
            frames_in_step(ms(4), Duration::ZERO, 90),
            FRAMES_PER_STEP,
            "free"
        );
        assert_eq!(frames_in_step(ms(4), ms(1), 0), 0, "nothing left");
        Ok(())
    }

    /// A clock that moves by what each frame costs.
    fn stepped(costs: &[u64], budget_ms: u64, left: u32) -> (u32, u64, u64) {
        use std::cell::Cell;
        let (now, index, hash) = (Cell::new(0_u64), Cell::new(0_usize), Cell::new(0_u64));
        let drawn = run_step(
            Duration::from_millis(budget_ms),
            left,
            || Duration::from_millis(now.get()),
            || {
                let cost = costs.get(index.get()).copied().unwrap_or(1);
                now.set(now.get() + cost);
                // The picture: each frame folds in its own number.
                hash.set(
                    hash.get()
                        .wrapping_mul(31)
                        .wrapping_add(index.get() as u64 + 1),
                );
                index.set(index.get() + 1);
            },
        );
        (drawn, now.get(), hash.get())
    }

    #[test]
    fn a_step_stops_when_later_frames_cost_more_than_the_first() -> anyhow::Result<()> {
        // A cheap first frame, then 40 ms ones: the first-frame estimate
        // alone would run all fifteen (600 ms).
        let mut costs = vec![1];
        costs.extend(std::iter::repeat_n(40, 80));
        let (drawn, spent, _) = stepped(&costs, 4, 90);
        assert!(
            drawn <= 2 && spent <= 41,
            "at most the first and one slow frame, drew {drawn} in {spent} ms"
        );
        let (drawn, _, _) = stepped(&[100], 4, 90);
        assert_eq!(drawn, 1, "a slow machine still draws one");
        let (drawn, _, _) = stepped(&[], 4, 0);
        assert_eq!(drawn, 0, "nothing left");
        Ok(())
    }

    /// The whole run-up in steps of `budget_ms`: a hash of the frames drawn,
    /// in order (what the picture is a function of), and how many steps.
    fn whole_run_up(costs: &[u64], budget_ms: u64) -> anyhow::Result<(u64, u32)> {
        let (mut left, mut index, mut steps, mut hash) = (frames(), 0_usize, 0, 0_u64);
        while left > 0 {
            let rest = costs.get(index..).unwrap_or_default();
            let (drawn, _, _) = stepped(rest, budget_ms, left);
            anyhow::ensure!(drawn > 0, "a step made no progress");
            for i in 0..drawn as usize {
                hash = hash.wrapping_mul(31).wrapping_add((index + i) as u64 + 1);
            }
            index += drawn as usize;
            left -= drawn;
            steps += 1;
        }
        Ok((hash, steps))
    }

    #[test]
    fn the_run_up_in_steps_draws_the_same_frames_as_in_one_go() -> anyhow::Result<()> {
        let costs: Vec<u64> = (0..90).map(|i| 1 + (i % 7) * 6).collect();
        // A budget no step reaches: only the per-step frame cap splits it.
        let (whole, few) = whole_run_up(&costs, 1_000_000)?;
        let (stepped_hash, many) = whole_run_up(&costs, 4)?;
        assert_eq!(
            stepped_hash, whole,
            "the same frames in the same order, so the same picture"
        );
        assert!(
            many > few,
            "the live budget took more steps, {many} against {few}"
        );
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
        assert_eq!(run_up(true, false), (90, false), "feedback: three seconds");
        assert_eq!(run_up(false, true), (90, false), "a script: three seconds");
        assert_eq!(
            run_up(false, false),
            (STATELESS_FRAMES, true),
            "stateless: a jump"
        );
        Ok(())
    }
}
