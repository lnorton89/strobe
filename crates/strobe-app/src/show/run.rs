// ============================================================================
// Module:       strobe_app::show::run
// Description:  Show: a loaded playlist being played. Precompiles every
//               scene, ticks the clock, warms the next scene, composites
//               transitions, saves the resume point.
//
// Dependencies: strobe-playlist; strobe-gfx (Compositor, Gl); crate::{audio,
//               session, library, failures}; super::{beat, cache, ...}
// ============================================================================

//! The show.
//!
//! A [`Show`] owns the playlist's [`PlaylistClock`] and every compiled scene
//! and decides, each frame, which scenes render and what the output shows.
//! It does not own the window, the context or the live scene's slot: the app
//! lends those for the length of a call as an [`Env`], so the app's existing
//! machinery (the preview, the resize logic, screenshots, context recovery)
//! keeps treating "the live scene" as one `Option<Session>`.
//!
//! # Where a scene is
//!
//! At any moment each scene of the playlist is in exactly one place:
//!
//! | Place | What it holds | Render size |
//! |---|---|---|
//! | the cache | a compiled, **parked** session | 1x1 |
//! | `Env::active` | the session of the clock's current cue | full |
//! | `Show::outgoing` | the session of the cue being left, during a transition | full |
//! | `Show::warming` | the next cue's session, from `WarmUp` to its start | half each edge |
//!
//! Parking is what keeps video memory bounded (D151): every distinct scene
//! is compiled once at load, because a compile is the only thing that costs
//! frames, but its render targets exist only while it is active, outgoing
//! or warming. Compiling needs no targets and a 4-hour, 80-scene show would
//! otherwise ask a 2012 laptop for gigabytes it does not have. Allocating
//! targets is a few textures, not a compile.
//!
//! # A frame
//!
//! 1. Read the beat from the audio frame and tick the clock.
//! 2. Drain its events into a buffer kept between frames, and act on each:
//!    `CueStarted` swaps the incoming session in, `WarmUp` starts the next
//!    scene rendering small, `TransitionStarted` picks the blend, failures
//!    are logged, blackout is passed to the app.
//! 3. Advance and render the active scene, the outgoing one and the warming
//!    one.
//! 4. During a transition, mix the active and outgoing frames with the
//!    compositor at the clock's `progress`.
//!
//! None of it compiles a shader. [`Show::runtime_compiles`] counts, from
//! the context's own counter, any compile that happens after the load.

use super::beat::BeatReader;
use super::cache::{Progress, SceneCache};
use super::moves::{Moves, Position, Recorded};
use super::resolve::{self, Resolved};
use super::resume::{EndGrace, ResumeWriter, SaveTimer};
use super::start::{self, Start};
use super::view::{self, CueRow};
use super::watch::{self, Watch};
use crate::arriving::{Arrival, Arriving};
use crate::audio::AudioInput;
use crate::fade;
use crate::library::Library;
use crate::prerender::{Reading, Stamp, stamp};
use crate::session::{PendingSession, SceneClock, Session, Targets};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use strobe_audio::events::{Event, EventDetector};
use strobe_audio::frame::Heard;
use strobe_diag::failure::{self, Failure, Subsystem};
use strobe_gfx::gl::Gl;
use strobe_gfx::{Blend, Caps, Compositor, MediaRequest, Mouse, Settle};
use strobe_playlist::{
    AudioEventKind, BeatInfo, ClockConfig, ClockEvent, ClockState, Command, Cue, CueMoves,
    LoopMode, Placement, Playlist, PlaylistClock, ResolvedCue, ResumePoint, SceneRef, SkipReason,
    Timeline, TimelineConfig, TransitionKind,
};
use strobe_scene::palette::Choice;

/// Whether `new` has the same look as `old`, the cue that was live before a
/// replace: what [`Show::prepare`] would apply is unchanged. Its position
/// may differ, since an edit above it moves it (D432).
fn same_cue(old: &ResolvedCue, new: &ResolvedCue) -> bool {
    old.scene == new.scene
        && old.preset == new.preset
        && old.media == new.media
        && old.overrides == new.overrides
        && old.meta == new.meta
        && old.palette == new.palette
}

/// A session's two control banks.
fn banks(session: &Session) -> [&strobe_scene::control::runtime::ControlBank; 2] {
    [&session.controls, &session.meta]
}

/// The recorded moves of the timeline's cue `index`.
fn moves_of(clock: &PlaylistClock, index: usize) -> Option<&CueMoves> {
    clock.timeline().cues().get(index)?.resolved.moves.as_ref()
}

/// The cue authored at `section` and `cue`.
fn cue_mut(playlist: &mut Playlist, section: usize, cue: usize) -> Option<&mut Cue> {
    playlist.sections.get_mut(section)?.cues.get_mut(cue)
}

/// Adds what was recorded to what `cue` has.
fn put_moves(cue: &mut Cue, made: CueMoves) {
    match cue.moves.as_mut().filter(|moves| moves.base == made.base) {
        Some(moves) => moves.absorb(made),
        None => cue.moves = Some(made),
    }
}

/// The longest real-time step one frame gives the playlist clock (D300).
pub const MAX_WALL_STEP: f32 = 1.0;

/// The longest a frame may take before the show has missed time rather than
/// had a slow frame: a laptop that slept, an output minimised (D1165). A
/// compile or a window drag is well under it.
pub const MISSED_AFTER: f32 = 30.0;

/// The size a parked scene's targets are cut down to.
pub const PARKED: [i32; 2] = [1, 1];

/// The row revision the next show starts from. Shared by every show, so a
/// revision names one version of one playlist's rows: the LIST pane keys its
/// cue card on it, and a playlist opened over another must not match.
static NEXT_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A row revision no show has used.
/// Which pending slot the precompile takes next, from `(slot, deferred)`
/// pairs in order: the first not deferred; a deferred one (blamed once while
/// being prepared, D1061) only when none else is pending and nothing else is
/// `in_flight`, so a loss while it compiles can name nothing else.
fn pick_slot(candidates: &[(usize, bool)], others_in_flight: bool) -> Option<usize> {
    candidates
        .iter()
        .find(|(_, deferred)| !deferred)
        .or_else(|| candidates.first().filter(|_| !others_in_flight))
        .map(|(slot, _)| *slot)
}

fn fresh_rev() -> u64 {
    NEXT_REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The smallest edge a warm-up renders at.
const MIN_WARM_EDGE: i32 = 16;

/// The render size for a warming scene: half of each edge (a quarter of the
/// pixels), the spec's "quarter resolution".
pub fn warm_size(full: [i32; 2]) -> [i32; 2] {
    [
        (full[0] / 2).max(MIN_WARM_EDGE).min(full[0].max(1)),
        (full[1] / 2).max(MIN_WARM_EDGE).min(full[1].max(1)),
    ]
}

/// What the app lends the show for one call.
pub struct Env<'a> {
    /// The context's GL functions.
    pub gl: &'a Gl,
    /// What the context can do.
    pub caps: &'a Caps,
    /// The live scene's slot (the app's `Stack::session`).
    pub active: &'a mut Option<Session>,
    /// The transition mixer.
    pub compositor: &'a mut Compositor,
    /// The audio input.
    pub audio: &'a mut AudioInput,
    /// The full render size.
    pub full_size: [i32; 2],
    /// The render scale already in it, for a scene's own frame (D1240).
    pub scale: f32,
    /// Where a scene's clock starts (nonzero in screenshot mode).
    pub start_time: f32,
    /// The pointer.
    pub mouse: Mouse,
    /// `strobe_Date` in local time; its fourth element is seconds since
    /// local midnight.
    pub date: [f32; 4],
    /// The media the operator chose for `syn_Media` (D217), shown in a cue
    /// that names none of its own; `None` leaves each scene its own.
    pub media: Option<&'a Path>,
}

/// How far loading has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Compiling scenes (and transitions); not yet playing.
    Compiling,
    /// The clock is running.
    Ready,
}

/// What one compile step did, for the app to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepReport {
    /// The scene's name.
    pub scene: String,
    /// Its folder, by which the app finds its library entry: a rescan while
    /// it compiled can have moved the row (D1165).
    pub dir: Option<PathBuf>,
    /// Why it failed, in one line, if it did.
    pub failure: Option<String>,
}

/// What one call of [`Show::compile_step`] came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A scene or transition was settled.
    Finished(StepReport),
    /// Scenes are with the driver and none is done yet (D859); ask again
    /// next frame. The output was not held.
    Waiting,
    /// There is nothing left to compile.
    Done,
}

/// A message for the operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Whether it is a warning rather than information.
    pub warning: bool,
    /// What to say.
    pub text: String,
}

/// What a frame decided that the app must act on.
#[derive(Debug, Default)]
pub struct FrameReport {
    /// Blackout was switched (by a command or the clock).
    pub blackout: Option<bool>,
    /// A message for the banner.
    pub notice: Option<Notice>,
    /// A recording of control moves went into the playlist, which is an
    /// edit nobody has saved (D1300).
    pub recorded: bool,
}

/// "Resumed at cue N" (U-24, D968): the show picked up where it was.
fn resumed_notice(name: &str, cue: Option<usize>, offset: f64) -> Notice {
    let place = cue.map_or_else(String::new, |index| format!(" at cue {}", index + 1));
    Notice {
        warning: false,
        text: format!(
            "Resumed \"{name}\"{place}, {} into it.",
            view::clock(offset.max(0.0))
        ),
    }
}

/// A saved position that was not taken: the playlist is not the one that
/// wrote it, so the show starts at the top (U-24, D968).
fn refused_notice(name: &str, reason: &str) -> Notice {
    Notice {
        warning: true,
        text: format!(
            "\"{name}\" has changed since it last ran, so it starts at the top ({reason})."
        ),
    }
}

/// A cue the clock passed over (U-24, D968).
fn skipped_notice(index: usize, scene: Option<&str>, why: &str) -> Notice {
    Notice {
        warning: true,
        text: format!(
            "Cue {} ({}) was skipped: {why}.",
            index + 1,
            scene.unwrap_or("?")
        ),
    }
}

/// How the scenes of a playlist came out of the precompile, which is not
/// only "compiled" and "failed": a scene the graphics context was lost around
/// compiled, and is set aside, which is another thing to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    /// Scenes in the playlist.
    pub total: usize,
    /// Scenes whose shader did not compile.
    pub failed: usize,
    /// Scenes set aside after the graphics context was lost while they were
    /// prepared (D1113, D1060).
    pub lost_context: usize,
    /// Scenes an earlier Strobe froze on (R-07).
    pub hung: usize,
}

impl Tally {
    /// Scenes that can play.
    pub fn compiled(self) -> usize {
        self.total
            .saturating_sub(self.failed + self.lost_context + self.hung)
    }

    /// Scenes that cannot play, for whatever reason.
    fn unplayable(self) -> usize {
        self.failed + self.lost_context + self.hung
    }

    /// What the scenes that cannot play have in common, in words: each
    /// reason with its own count, none of it mislabelled as a compile error.
    pub fn unplayable_words(self) -> String {
        let mut parts = Vec::new();
        if self.failed > 0 {
            parts.push(format!("{} failed to compile", self.failed));
        }
        if self.lost_context > 0 {
            parts.push(format!(
                "{} set aside after a lost graphics context",
                self.lost_context
            ));
        }
        if self.hung > 0 {
            parts.push(format!("{} hung the GPU in an earlier run", self.hung));
        }
        parts.join(", ")
    }

    /// The precompile's one log line.
    pub fn summary(self, name: &str, compiles: u64) -> String {
        let mut line = format!(
            "playlist \"{name}\": {} scene(s) compiled, {} failed to compile",
            self.compiled(),
            self.failed
        );
        if self.lost_context > 0 {
            line.push_str(&format!(
                ", {} set aside after a lost context",
                self.lost_context
            ));
        }
        if self.hung > 0 {
            line.push_str(&format!(
                ", {} skipped for hanging the GPU in an earlier run",
                self.hung
            ));
        }
        line.push_str(&format!(
            "; shader compiles from here on are counted ({compiles} so far)"
        ));
        line
    }
}

/// No scene of the playlist can play (U-24, D968); `None` when anything can.
fn unplayable_notice(name: &str, tally: Tally) -> Option<Notice> {
    (tally.total > 0 && tally.unplayable() >= tally.total).then(|| Notice {
        warning: true,
        text: if tally.lost_context == 0 && tally.hung == 0 {
            format!(
                "Nothing in \"{name}\" can play: all {} scene(s) failed to compile. \
                 Check the library for the reasons.",
                tally.total
            )
        } else {
            format!(
                "Nothing in \"{name}\" can play: {}. Check the library for the reasons.",
                tally.unplayable_words()
            )
        },
    })
}

/// Why a cue was skipped, from the failure text of its scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipKind {
    /// The scene's shader did not compile.
    Compile,
    /// The graphics context was lost while the scene was prepared; it
    /// compiled, and is set aside for the run.
    LostContext,
    /// The graphics context was lost while the scene was playing (D1125).
    LostWhilePlaying,
    /// An earlier Strobe froze on the scene.
    Hung,
}

impl SkipKind {
    /// Classifies a cue's failure text (`Show::cue_failure`).
    pub fn of(reason: &str) -> Self {
        if reason.ends_with(SET_ASIDE_PLAYING_WHY) {
            Self::LostWhilePlaying
        } else if reason.ends_with(LEFT_OUT_WHY) || reason.ends_with(SET_ASIDE_WHY) {
            Self::LostContext
        } else if reason.ends_with(HUNG_WHY) {
            Self::Hung
        } else {
            Self::Compile
        }
    }

    /// The sentence a skipped cue's notice and log carry after the colon.
    pub fn why(self) -> &'static str {
        match self {
            Self::Compile => "its scene failed to compile",
            Self::LostContext => {
                "its scene was set aside after the graphics context was lost while it was \
                 being prepared"
            }
            Self::LostWhilePlaying => {
                "its scene was set aside after the graphics context was lost while it was \
                 playing"
            }
            Self::Hung => "its scene hung the GPU in an earlier run",
        }
    }
}

/// What a set-aside scene's cue says, after the scene's name (D1060).
const SET_ASIDE_WHY: &str = "set aside after the graphics context was lost while it was being prepared; the show goes on with the next cue";

/// What a scene set aside after the context was lost while it was playing
/// says, after its name (D1125).
const SET_ASIDE_PLAYING_WHY: &str = "set aside after the graphics context was lost while it was playing; the show goes on with the next cue";

/// What a scene an earlier Strobe froze on says, after its name (R-07).
const HUNG_WHY: &str =
    "hung the GPU in an earlier run and was skipped; the show goes on with the next cue";

/// Why a cue is skipped when its scene was left out for the run (D1113). It
/// says what the driver said and does not say that the scene is at fault or
/// that it failed to compile.
fn left_out_reason(scene: &str) -> String {
    format!("{scene} is skipped for this run: {LEFT_OUT_WHY}")
}

/// What a left-out scene's cue says, after the scene's name.
const LEFT_OUT_WHY: &str = "the graphics context was lost twice while it was being prepared, with nothing proving it was this scene, so it is left out without blame";

/// Whether a cue's failure text (`Show::cue_failure`) is the one of a scene
/// left out for the run (D1113) and not of a scene that failed.
pub fn is_left_out_reason(reason: &str) -> bool {
    reason.ends_with(LEFT_OUT_WHY)
}

/// Whether a cue's failure text is a compile failure and nothing else: a
/// set-aside, left-out or hung scene is not one.
pub fn is_compile_failure(reason: &str) -> bool {
    SkipKind::of(reason) == SkipKind::Compile
}

/// The beat the playlist clock hears at `time` on the show's clock.
fn beat_now(reader: &BeatReader, audio: &mut AudioInput, time: f32) -> BeatInfo {
    let frame = audio.frame_at(time);
    reader.read(&frame.scalars, frame.grid_beats, frame.downbeat)
}

/// The session being warmed.
struct Warm {
    scene: SceneRef,
    /// The cue whose settings it was prepared with.
    index: usize,
    session: Session,
}

/// The session being left.
struct Outgoing {
    scene: SceneRef,
    session: Session,
}

/// A scene of the playlist whose shaders are with the driver (D859).
struct InFlight {
    scene: SceneRef,
    /// Where it was found, for its report.
    found: Resolved,
    started: std::time::Instant,
    pending: Arriving,
}

/// How many scenes of a playlist the driver compiles side by side. Each
/// holds the driver's compiler threads, so a long playlist is not handed
/// over all at once; begun one per call, so no frame pays for more than
/// one scene's read and hand-over.
const MAX_IN_FLIGHT: usize = 3;

/// How many while scenes are prepared one at a time (D1115).
const SERIAL_IN_FLIGHT: usize = 1;

/// A custom transition file and what became of it.
struct Custom {
    path: PathBuf,
    handle: Option<usize>,
    /// Keeps the compositor's program for `handle` while the show wants it.
    lease: Option<strobe_gfx::CustomLease>,
    /// The file as it was when it was read.
    seen: Option<watch::Stamp>,
    done: bool,
    /// Its file, being read on a worker: when it was, and its text (D1211).
    reading: Option<Reading<(Option<watch::Stamp>, std::io::Result<String>)>>,
    /// With the link helper (G-15, D996), the transition while it builds.
    pending: Option<strobe_gfx::PendingCustom>,
}

/// What is said when `playlist` ends; `again` is when it starts the next day.
pub(crate) fn ended_text(playlist: &str, again: Option<&str>) -> String {
    match again {
        Some(at) => format!(
            "\"{playlist}\" has ended. It starts again at {at}; the last scene stays up until then."
        ),
        None => format!("\"{playlist}\" has ended. The last scene stays up."),
    }
}

/// What is said when a show is opened after its time. A small window shows one
/// line of a notice, so the time comes within it.
pub(crate) fn finished_text(again: Option<&str>) -> String {
    match again {
        Some(at) => format!("Over for today. The show starts again at {at}."),
        None => "The schedule says this show already finished today.".to_string(),
    }
}

/// Where a show stands in its daily schedule ([`Show::daily_run`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DailyRun {
    /// The day of the run it plays or last played, if it followed one.
    day: Option<i64>,
    ended_by_hand: bool,
}

/// A playlist being played. See the module docs.
pub struct Show {
    source: Option<PathBuf>,
    base: PathBuf,
    playlist: Playlist,
    clock: PlaylistClock,
    rows: Vec<CueRow>,
    rev: u64,
    /// One resolution per cache slot.
    resolved: Vec<Result<Resolved, String>>,
    cache: SceneCache<Session>,
    /// Scenes the driver is compiling in the background (D859). Empty
    /// where the driver cannot.
    in_flight: Vec<InFlight>,
    /// Scenes no longer wanted while the driver was at them, for the app to
    /// let go of ([`Show::take_unwanted`]).
    unwanted: Vec<PendingSession>,
    /// Scenes are prepared one at a time (D1115).
    serial: bool,
    customs: Vec<Custom>,
    phase: Phase,
    total_steps: usize,
    warming: Option<Warm>,
    outgoing: Option<Outgoing>,
    active_scene: Option<SceneRef>,
    blend: Option<Blend>,
    composited: bool,
    /// The compositor's target holds the mix of the last frame of a
    /// transition (D943).
    mixed: bool,
    /// The transition now running leaves the mix a cut-short one had
    /// reached, kept in the compositor, instead of the outgoing scene's
    /// own picture (D943).
    from_kept: bool,
    reader: BeatReader,
    /// Breakdowns and drops heard in the audio, for cues that advance on
    /// them (D226).
    structure: EventDetector,
    /// The show's own clock, which the audio the playlist hears is
    /// evaluated at: summed in `f64`, as a scene's is (D392).
    show_time: SceneClock,
    events: Vec<ClockEvent>,
    waiting: Option<f64>,
    resume_in: Option<ResumePoint>,
    /// The cue that was live when the playlist was replaced, so the restore
    /// can leave the live scene alone if the save did not change that cue.
    carried: Option<(ResolvedCue, Position)>,
    /// The live cue's recorded control moves, played and recorded (D1300).
    moves: Moves,
    /// A recording went into the playlist since the app last heard.
    recorded: bool,
    /// The frame loop stood still long enough that an anchored show has to
    /// look at the wall clock again (D1165).
    missed: bool,
    /// How long the scene has been left standing while an edit compiled: the
    /// clock is given it when it runs again (D1184).
    compiling_for: f64,
    /// The day of the daily run an anchored show is playing, while it follows
    /// its schedule (`Timeline::last_run`). `None` once someone moves it by
    /// hand (D1179).
    run: Option<i64>,
    /// The run that was over when the show ended: the next one starts it
    /// again (D1179). `None` while it has not ended.
    ended_run: Option<i64>,
    /// Someone ended the show with a command, so an edit does not put it back
    /// on its schedule the same day (D1179).
    ended_by_hand: bool,
    /// The folder of each scene that failed to compile, as it was then, so an
    /// edit tries it again once it has changed (D1165).
    failed_at: HashMap<SceneRef, Option<Stamp>>,
    /// The point to restore is from an earlier version of this playlist.
    lenient: bool,
    /// The playlist was replaced after it had ended, so the new version
    /// starts ended too rather than from its first cue (D670).
    stay_ended: bool,
    /// The cue that was last on in the playlist that had ended (D1141).
    ended_at: Option<ResumePoint>,
    /// The cue chosen to play next when the playlist was replaced, as a
    /// position in the new one (D1141).
    queued: Option<ResumePoint>,
    /// Blackout was switched by hand since the point to restore was saved,
    /// so what it says about blackout is old (D1141).
    blackout_touched: bool,
    /// The show was put back where a saved or carried point says, rather than
    /// started ([`Self::resumed`]).
    resumed: bool,
    /// [`strobe_playlist::file_key`] of `source`, saved with every point.
    file_key: Option<u64>,
    writer: Option<ResumeWriter>,
    /// Compile everything but do not start: the show is staged behind the
    /// one still playing and begins at [`Show::start_now`] (U-17).
    hold_start: bool,
    save: SaveTimer,
    watch: Option<Watch>,
    /// Looks at the file for `watch`, off the frame loop.
    looker: Option<watch::Looker>,
    compiles_baseline: u64,
    runtime_compiles: u64,
    /// The precompile has ended for the run (D1113): what is not compiled
    /// yet loads when its cue's turn comes.
    precompile_stopped: bool,
    /// Scenes compiled when a cue needed them, for the app to hand to its
    /// preparation tracking ([`Show::take_on_demand`]).
    on_demand: Vec<String>,
    ended_noted: bool,
    /// Counts down to deleting the resume file after the playlist ended:
    /// it is kept a while so a stray Next on the last cue can be taken
    /// back, and a restart in that time still resumes there (P-14).
    end_grace: EndGrace,
    /// Scenes that are cut between and not mixed (D1175).
    apart: Vec<(String, String)>,
    notice: Option<Notice>,
}

impl std::fmt::Debug for Show {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Show")
            .field("name", &self.playlist.name)
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

impl Show {
    /// Prepares to play `playlist`: lays out its timeline, builds the clock,
    /// resolves every scene reference against `library` and marks the ones
    /// that cannot be found as failed. Compiles nothing: that is
    /// [`Self::compile_step`], one scene at a time.
    ///
    /// `source` is the file it came from (relative scene paths and custom
    /// transitions are looked for beside it). `resume` is the saved point to
    /// try (see [`super::start`]); `writer` saves new ones.
    pub fn new(
        source: Option<PathBuf>,
        playlist: Playlist,
        library: &Library,
        resume: Option<ResumePoint>,
        writer: Option<ResumeWriter>,
    ) -> Self {
        let base = source
            .as_deref()
            .and_then(Path::parent)
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let timeline = Timeline::from_playlist(&playlist, &TimelineConfig::default());
        let clock = PlaylistClock::new(timeline, ClockConfig::default());
        let watch = source.as_deref().map(|path| Watch::new(watch::stamp(path)));
        let looker = source.clone().map(watch::Looker::start);
        let file_key = source.as_deref().map(strobe_playlist::file_key);
        let mut show = Self {
            source,
            base,
            playlist,
            clock,
            rows: Vec::new(),
            rev: 0,
            resolved: Vec::new(),
            cache: SceneCache::new(Vec::new()),
            in_flight: Vec::new(),
            unwanted: Vec::new(),
            serial: false,
            customs: Vec::new(),
            phase: Phase::Compiling,
            total_steps: 0,
            warming: None,
            outgoing: None,
            active_scene: None,
            blend: None,
            composited: false,
            mixed: false,
            from_kept: false,
            reader: BeatReader::new(),
            structure: EventDetector::default(),
            show_time: SceneClock::at(0.0),
            events: Vec::with_capacity(64),
            waiting: None,
            resume_in: resume,
            carried: None,
            moves: Moves::default(),
            recorded: false,
            missed: false,
            compiling_for: 0.0,
            run: None,
            ended_run: None,
            ended_by_hand: false,
            failed_at: HashMap::new(),
            lenient: false,
            stay_ended: false,
            ended_at: None,
            queued: None,
            blackout_touched: false,
            resumed: false,
            file_key,
            writer,
            hold_start: false,
            save: SaveTimer::new(),
            watch,
            looker,
            compiles_baseline: 0,
            runtime_compiles: 0,
            precompile_stopped: false,
            on_demand: Vec::new(),
            ended_noted: false,
            end_grace: EndGrace::default(),
            apart: Vec::new(),
            notice: None,
        };
        show.rebuild_tables(library, None);
        show
    }

    /// Resolves scenes and custom transitions for the current playlist and
    /// clock, reusing `old`'s compiled scenes where the playlist still has
    /// them.
    fn rebuild_tables(&mut self, library: &Library, old: Option<&mut SceneCache<Session>>) {
        let scenes = strobe_playlist::distinct_scenes(&self.playlist);
        let mut cache = SceneCache::new(scenes);
        if let Some(old) = old {
            cache.adopt_from(old);
        }
        // A failure is not for good: a scene mended since, or a folder that
        // is there now, is compiled again (D1165). One that has not changed
        // is not, so an edit does not pay for every broken scene.
        for slot in 0..cache.len() {
            if let Some(scene) = cache.scene(slot).cloned()
                && cache.failure(&scene).is_some()
                && let Ok(found) = resolve::scene_dir(library, &self.base, &scene)
                && self.failed_at.get(&scene) != Some(&stamp(&found.dir))
            {
                self.failed_at.remove(&scene);
                cache.retry(slot);
            }
        }
        self.resolved = (0..cache.len())
            .map(|slot| match cache.scene(slot) {
                Some(scene) => resolve::scene_dir(library, &self.base, scene),
                None => Err("no scene".to_string()),
            })
            .map(|resolved| match resolved {
                // A scene an earlier Strobe froze on is skipped, so the show
                // goes on with the next cue (R-07, D983).
                // After a lost context while it was prepared (D1060) it did not
                // hang anything, so it does not say it did.
                Ok(found) if strobe_diag::restart::is_set_aside_while_playing(&found.name) => {
                    Err(format!("{} was {SET_ASIDE_PLAYING_WHY}", found.name))
                }
                Ok(found) if strobe_diag::restart::is_set_aside(&found.name) => {
                    Err(format!("{} was {SET_ASIDE_WHY}", found.name))
                }
                Ok(found) if strobe_diag::restart::is_quarantined(&found.name) => {
                    Err(format!("{} {HUNG_WHY}", found.name))
                }
                // A scene the context was lost around twice, with the driver
                // saying another program caused it (D1113): nobody's fault,
                // so the wording blames neither the scene nor its compile.
                Ok(found) if strobe_diag::restart::is_left_out(&found.name) => {
                    Err(left_out_reason(&found.name))
                }
                other => other,
            })
            .collect();
        // A scene that cannot be found is failed now, without a compile. One
        // compiled already needs nothing from the disk any more: a folder
        // renamed, or a drive pulled, since the load does not take it off a
        // show that is playing it (D1141).
        for slot in (0..cache.len())
            .filter(|slot| cache.is_pending(*slot))
            .collect::<Vec<_>>()
        {
            let (Some(scene), Some(Err(reason))) =
                (cache.scene(slot).cloned(), self.resolved.get(slot))
            else {
                continue;
            };
            let reason = reason.clone();
            cache.fill(slot, Err(reason.clone()));
            self.note_unplayable(&scene, &reason);
        }
        // Scenes the cache learned are failed (from an earlier load) are
        // failed on the new clock too.
        for slot in 0..cache.len() {
            if let Some(scene) = cache.scene(slot).cloned()
                && cache.failure(&scene).is_some()
            {
                self.clock.mark_scene_failed(&scene);
            }
        }
        let mut customs: Vec<Custom> = Vec::new();
        for cue in self.clock.timeline().cues() {
            if let TransitionKind::Shader(path) = &cue.resolved.transition.kind
                && !customs.iter().any(|c| c.path == *path)
            {
                customs.push(Custom {
                    path: path.clone(),
                    handle: None,
                    lease: None,
                    seen: None,
                    done: false,
                    reading: None,
                    pending: None,
                });
            }
        }
        // Custom transitions already compiled for this compositor stay, unless
        // the file was written since: a mended one is tried again (D1165).
        for custom in &mut customs {
            if let Some(previous) = self.customs.iter().find(|c| c.path == custom.path)
                && previous.done
                && previous.seen == watch::stamp(&self.base.join(&custom.path))
            {
                custom.handle = previous.handle;
                custom.lease.clone_from(&previous.lease);
                custom.seen = previous.seen;
                custom.done = true;
            }
        }
        self.customs = customs;
        self.cache = cache;
        self.rows = view::rows(self.clock.timeline());
        self.rev = fresh_rev();
        self.total_steps = self.cache.len() + self.customs.len();
        self.phase = Phase::Compiling;
    }

    /// Records that a scene cannot play: its cues are skipped, with a
    /// console entry.
    fn note_unplayable(&mut self, scene: &SceneRef, reason: &str) {
        let cues = self.clock.mark_scene_failed(scene);
        failure::report(
            Failure::new(Subsystem::Playlist, "precompile")
                .scene(scene)
                .message(reason)
                .action(format!("{cues} cue(s) using this scene will be skipped")),
        );
    }

    // ---- queries -----------------------------------------------------------

    /// The playlist's name.
    pub fn name(&self) -> &str {
        &self.playlist.name
    }

    /// The file it was loaded from.
    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }

    /// The authored playlist.
    pub fn playlist(&self) -> &Playlist {
        &self.playlist
    }

    /// Whether the show has no picture of its own yet: it is compiling and no
    /// cue has started. An edit to a playlist that is playing compiles too,
    /// with its scene still on the output, and is not waiting (D1141).
    pub fn waiting_to_begin(&self) -> bool {
        self.phase != Phase::Ready && self.active_scene.is_none()
    }

    /// Whether the show picked up from a saved position rather than starting
    /// at its first cue or on its schedule.
    pub fn resumed(&self) -> bool {
        self.resumed
    }

    /// The clock, for the transport and the LIST pane to read.
    pub fn clock(&self) -> &PlaylistClock {
        &self.clock
    }

    /// The timeline rows, rebuilt when the playlist changes.
    pub fn rows(&self) -> &[CueRow] {
        &self.rows
    }

    /// Bumped whenever the rows change.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Loading or playing.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Precompile progress, counting custom transitions as steps.
    pub fn progress(&self) -> Progress {
        let scenes = self.cache.progress();
        let customs_done = self.customs.iter().filter(|c| c.done).count();
        Progress {
            done: scenes.done + customs_done,
            total: self.total_steps,
            failed: scenes.failed,
        }
    }

    /// How the playlist's scenes came out: compiled, failed to compile, set
    /// aside after a lost context, or skipped for an earlier hang.
    pub fn tally(&self) -> Tally {
        let mut tally = Tally {
            total: self.cache.len(),
            ..Tally::default()
        };
        for slot in 0..self.cache.len() {
            let Some(reason) = self
                .cache
                .scene(slot)
                .and_then(|scene| self.cache.failure(scene))
            else {
                continue;
            };
            match SkipKind::of(reason) {
                SkipKind::Compile => tally.failed += 1,
                SkipKind::LostContext | SkipKind::LostWhilePlaying => tally.lost_context += 1,
                SkipKind::Hung => tally.hung += 1,
            }
        }
        tally
    }

    /// Why cue `index` cannot play, if its scene failed.
    pub fn cue_failure(&self, index: usize) -> Option<&str> {
        let cue = self.clock.timeline().cues().get(index)?;
        self.cache.failure(&cue.resolved.scene)
    }

    /// Whether the output should show the compositor's frame rather than the
    /// live scene's.
    pub fn composited(&self) -> bool {
        self.composited
    }

    /// Seconds until the anchored start, while the show waits for it.
    pub fn waiting_for_anchor(&self) -> Option<f64> {
        self.waiting
    }

    /// Shader compiles seen since the load finished. Always 0 in a healthy
    /// show (D152).
    pub fn runtime_compiles(&self) -> u64 {
        self.runtime_compiles
    }

    /// Whether the cue playing names its own `media` (D217), which the
    /// operator's choice does not replace.
    pub fn live_cue_has_media(&self) -> bool {
        self.clock
            .current_cue()
            .is_some_and(|cue| cue.resolved.media.is_some())
    }

    /// The warming scene's cue, while one is warming.
    pub fn warming_cue(&self) -> Option<usize> {
        self.clock.warming().filter(|_| self.warming.is_some())
    }

    /// Takes the pending message for the operator.
    pub fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take()
    }

    /// The transition on the output, while one is: its number, and how much of
    /// the picture is the incoming scene's.
    pub fn crossing(&self) -> Option<(u64, f32)> {
        let progress = self.clock.transition().filter(|_| self.composited)?;
        let share = fade::share(self.blend?, progress.progress as f32);
        Some((progress.id, share))
    }

    /// The scene fading out, while one is: its name and its own clock. It is
    /// on the GPU as much as the live one (D1175).
    pub fn fading_out(&self) -> Option<(&str, f32)> {
        self.outgoing
            .as_ref()
            .map(|out| (out.session.name.as_str(), out.session.time()))
    }

    /// Cuts between these pairs of scenes instead of mixing them (D1175).
    pub fn keep_apart(&mut self, pairs: &[(String, String)]) {
        self.apart = pairs.to_vec();
    }

    /// The name of cue `index`'s scene.
    pub fn cue_scene(&self, index: usize) -> Option<&str> {
        self.rows.get(index).map(|row| row.scene.as_str())
    }

    /// The note on cue `index`, if the playlist gave it one (P-15).
    pub fn cue_note(&self, index: usize) -> Option<&str> {
        let row = self.rows.get(index)?;
        self.playlist
            .sections
            .get(row.section)?
            .cues
            .get(row.cue)?
            .note
            .as_deref()
            .filter(|note| !note.trim().is_empty())
    }

    // ---- loading -----------------------------------------------------------

    /// Does one step of the precompile. Where the driver compiles in the
    /// background (D555) it hands scenes over a few at a time and returns
    /// [`Step::Waiting`] until one is done, so the output is never held
    /// for a compile (D859). Elsewhere one call compiles one scene or one
    /// custom transition, as before (D151).
    ///
    /// The app calls this once per control-window frame, after painting, so
    /// the frame that shows the progress is never the one that blocks.
    pub fn compile_step(&mut self, env: &mut Env<'_>) -> Step {
        if env.gl.links_off_thread() {
            if let Some(step) = self.step_in_flight(env) {
                return step;
            }
        } else if let Some(slot) = self.next_to_compile(false) {
            return Step::Finished(self.compile_scene(slot, env));
        }
        if let Some(position) = self.customs.iter().position(|c| !c.done) {
            return self.compile_custom(position, env);
        }
        if self.phase == Phase::Compiling && !self.hold_start {
            self.finish_compile(env);
        }
        Step::Done
    }

    /// Prepares one scene at a time from now on, or lifts that (D1115): a
    /// loss that several scenes could have caused says to, so the next names
    /// one. Safe to call every frame.
    pub fn set_serial(&mut self, serial: bool) {
        self.serial = serial;
    }

    /// How many scenes may be with the driver at once.
    fn in_flight_limit(&self) -> usize {
        if self.serial {
            SERIAL_IN_FLIGHT
        } else {
            MAX_IN_FLIGHT
        }
    }

    /// The scenes the driver has built for this show and that wait for their
    /// first draw: nothing of them is at the GPU meanwhile.
    pub fn settling_names(&self) -> Vec<String> {
        self.in_flight
            .iter()
            .filter(|flight| flight.pending.is_settling())
            .map(|flight| flight.found.name.clone())
            .collect()
    }

    /// How long the scenes of this playlist settle behind a live picture before
    /// their first draw. A playlist opened behind a scene is in no hurry; one
    /// whose schedule has begun, or begins in a moment, is, and so is an edit to
    /// one that plays, whose clock stands meanwhile (D1210).
    fn settle_for(&self, env: &Env<'_>) -> Settle {
        /// What the long settle may take from a start that is due.
        const SOON: f64 = 15.0;
        let timeline = self.clock.timeline();
        let due = timeline.anchor().is_some_and(|anchor| {
            match timeline.place(timeline.elapsed_at(anchor, f64::from(env.date[3]))) {
                Placement::Waiting {
                    seconds_until_start,
                } => seconds_until_start < SOON,
                Placement::Playing { .. } => true,
                Placement::Finished { .. } => false,
            }
        });
        if due || self.serial || self.active_scene.is_some() {
            Settle::Asked
        } else {
            Settle::Ahead
        }
    }

    /// The scenes the driver is compiling for this show now, oldest first
    /// (D1060): what a lost context is blamed on while they are.
    pub fn in_flight_names(&self) -> Vec<String> {
        self.in_flight
            .iter()
            .filter(|flight| !flight.pending.is_settling())
            .map(|flight| flight.found.name.clone())
            .collect()
    }

    /// What an edit left unwanted while the driver was at it; with `all`, for
    /// a show that is closed, everything it is at. Deleting one of them may
    /// wait for the driver, so the app decides when (D1183, D1205).
    pub fn take_unwanted(&mut self, all: bool) -> Vec<PendingSession> {
        if all {
            self.unwanted.extend(
                self.in_flight
                    .drain(..)
                    .filter_map(|f| f.pending.into_pending()),
            );
        }
        std::mem::take(&mut self.unwanted)
    }

    /// Ends the precompile for the run (D1113): no more scenes are handed to
    /// the driver, what is in flight is finished, and the show starts with
    /// what it has. A scene not compiled yet is compiled when a cue needs it,
    /// as in a playlist with no precompile. Safe to call every frame.
    pub fn end_precompile(&mut self) {
        if !self.precompile_stopped {
            self.precompile_stopped = true;
            log::warn!(
                "playlist \"{}\": the precompile ends here, because the graphics driver keeps \
                 resetting while scenes are prepared; {} scene(s) are compiled when their cue comes",
                self.playlist.name,
                (0..self.cache.len())
                    .filter(|slot| self.cache.is_pending(*slot))
                    .count()
            );
        }
    }

    /// Whether the precompile has ended early ([`Self::end_precompile`]).
    pub fn precompile_ended(&self) -> bool {
        self.precompile_stopped
    }

    /// The scenes compiled since the last call because a cue needed them
    /// before the precompile had reached them.
    pub fn take_on_demand(&mut self) -> Vec<String> {
        std::mem::take(&mut self.on_demand)
    }

    /// Makes this show compile everything and then wait, not start: it is
    /// staged behind another that keeps playing until it is ready (U-17,
    /// D968). [`Self::compiled`] says when, [`Self::start_now`] begins it.
    pub fn hold_start(&mut self) {
        self.hold_start = true;
    }

    /// Whether every scene and transition has been compiled, for a show
    /// held with [`Self::hold_start`].
    pub fn compiled(&self) -> bool {
        self.phase == Phase::Compiling
            && (self.precompile_stopped || self.cache.next_pending().is_none())
            && self.in_flight.is_empty()
            && self.customs.iter().all(|custom| custom.done)
    }

    /// This is the show that was playing, loaded again after a lost context
    /// and not another run of it (D1141): it goes back to its position even
    /// if it has an anchor, and blackout and hold are what the operator last
    /// made them, also while it compiles.
    pub fn carry_on(&mut self) {
        if let Some(point) = self.resume_in {
            self.lenient = true;
            self.clock.set_blackout(point.blackout);
            if point.held {
                self.clock.hold();
            }
        }
    }

    /// The daily run this show played or is playing, for the show a lost
    /// context makes of it ([`Self::follow_run`]).
    pub fn daily_run(&self) -> DailyRun {
        DailyRun {
            day: self.ended_run.or(self.run),
            ended_by_hand: self.ended_by_hand,
        }
    }

    /// This show is that run of its schedule, not a new one (D1179): without
    /// it, a show that ended last night and lost its context over a sleep
    /// would take today's run for the one that is over.
    pub fn follow_run(&mut self, run: DailyRun) {
        self.run = run.day;
        self.ended_by_hand = run.ended_by_hand;
    }

    /// Starts a held show: it takes the resume point the old one left and
    /// the writer that saves new ones, and begins where the point says.
    pub fn start_now(
        &mut self,
        resume: Option<ResumePoint>,
        writer: Option<ResumeWriter>,
        env: &mut Env<'_>,
    ) {
        self.hold_start = false;
        self.resume_in = resume;
        self.writer = writer;
        if self.phase == Phase::Compiling {
            self.finish_compile(env);
        }
    }

    /// One call's worth of the background precompile: lets go of scenes the
    /// playlist no longer wants, hands over one more if there is room,
    /// and settles the first the driver has finished. `None` when no scene
    /// is pending or in flight.
    fn step_in_flight(&mut self, env: &mut Env<'_>) -> Option<Step> {
        // A replaced playlist may no longer want what was handed over.
        let cache = &self.cache;
        self.unwanted.extend(
            self.in_flight
                .extract_if(.., |f| {
                    !cache
                        .slot_of(&f.scene)
                        .is_some_and(|slot| cache.is_pending(slot))
                })
                .filter_map(|f| f.pending.into_pending()),
        );
        // One that only settles has nothing more to do at the driver, so the
        // next goes on beside it.
        let settle = self.settle_for(env);
        let at_the_driver = self
            .in_flight
            .iter()
            .filter(|f| self.serial || !f.pending.is_settling())
            .count();
        if at_the_driver < self.in_flight_limit()
            && let Some(step) = self.begin_next(env)
        {
            return Some(step);
        }
        if self.in_flight.is_empty() {
            return None;
        }
        let mut done = None;
        for (at, flight) in self.in_flight.iter_mut().enumerate() {
            match flight.pending.poll(env.gl, env.caps, env.audio, settle) {
                Ok(Arrival::Waiting | Arrival::Parked) => {}
                Ok(Arrival::Ready) => done = Some((at, None)),
                Err(error) => done = Some((at, Some(error))),
            }
            if done.is_some() {
                break;
            }
        }
        let Some((at, failed)) = done else {
            // One the driver never finishes would keep the show from
            // starting for good: its cues are passed over instead (D1164).
            let late = self
                .in_flight
                .iter_mut()
                .position(|f| f.pending.overdue(env.gl));
            let Some(at) = late else {
                return Some(Step::Waiting);
            };
            let InFlight {
                scene,
                found,
                started,
                pending,
            } = self.in_flight.remove(at);
            drop(pending);
            let slot = self.cache.slot_of(&scene)?;
            let error = crate::session::LoadError::Player(strobe_gfx::PlayerError::Deferred(
                strobe_gfx::helper::TIMED_OUT.to_string(),
            ));
            log::warn!(
                "playlist: {} is passed over: {error}, and the driver does not say it will finish",
                found.name
            );
            return Some(Step::Finished(self.settle(
                slot,
                scene,
                found,
                started,
                Err(error),
                None,
                env,
            )));
        };
        let InFlight {
            scene,
            found,
            started,
            pending,
        } = self.in_flight.remove(at);
        let slot = self.cache.slot_of(&scene)?;
        let read = pending.stamp();
        let loaded = match (failed, pending.into_pending()) {
            (Some(error), _) => Err(error),
            (None, Some(pending)) => pending.finish(env.gl, env.caps),
            (None, None) => return Some(Step::Waiting),
        };
        Some(Step::Finished(
            self.settle(slot, scene, found, started, loaded, read, env),
        ))
    }

    /// The next scene to compile: the first pending one, except that a
    /// scene background preparation leaves alone (the GPU context was lost
    /// once while it was being prepared, D1061) goes last, and where the
    /// driver compiles in the background, only when nothing else is in
    /// flight, so a loss names it alone. It is still compiled before the
    /// show starts, and so still plays when its cue comes.
    fn next_to_compile(&self, skip_in_flight: bool) -> Option<usize> {
        if self.precompile_stopped {
            return None;
        }
        let candidates: Vec<(usize, bool)> = (0..self.cache.len())
            .filter(|slot| {
                self.cache.is_pending(*slot)
                    && !(skip_in_flight
                        && self
                            .in_flight
                            .iter()
                            .any(|f| self.cache.slot_of(&f.scene) == Some(*slot)))
            })
            .map(|slot| {
                let deferred = matches!(
                    self.resolved.get(slot),
                    Some(Ok(found)) if strobe_diag::restart::is_deferred_preparing(&found.name)
                );
                (slot, deferred)
            })
            .collect();
        pick_slot(&candidates, !self.in_flight.is_empty() && skip_in_flight)
    }

    /// Hands the next pending scene that is not in flight to the driver.
    /// `Some` only when that failed outright, which settles the scene.
    fn begin_next(&mut self, env: &mut Env<'_>) -> Option<Step> {
        let slot = self.next_to_compile(true)?;
        let scene = self.cache.scene(slot).cloned()?;
        let Some(Ok(found)) = self.resolved.get(slot).cloned() else {
            return Some(Step::Finished(StepReport {
                scene: "?".to_string(),
                dir: None,
                failure: Some("unresolved".to_string()),
            }));
        };
        // Its folder is read on a worker (D1211).
        let pending = Arriving::ask(
            env.gl,
            env.caps,
            &found.dir,
            &found.name,
            PARKED,
            env.start_time,
            None,
        );
        self.in_flight.push(InFlight {
            scene,
            found,
            started: std::time::Instant::now(),
            pending,
        });
        None
    }

    fn compile_scene(&mut self, slot: usize, env: &mut Env<'_>) -> StepReport {
        let scene = self.cache.scene(slot).cloned();
        let resolved = self.resolved.get(slot).cloned();
        let (Some(scene), Some(Ok(found))) = (scene, resolved) else {
            return StepReport {
                scene: "?".to_string(),
                dir: None,
                failure: Some("unresolved".to_string()),
            };
        };
        let started = std::time::Instant::now();
        let read = stamp(&found.dir);
        let loaded = Session::load(
            env.gl,
            env.caps,
            &found.dir,
            &found.name,
            PARKED,
            env.start_time,
            env.audio,
        );
        self.settle(slot, scene, found, started, loaded, read, env)
    }

    /// Records how scene `slot`'s load went: parks it, primed, or fails it.
    /// `read` is its folder's stamp from before it was read.
    #[expect(
        clippy::too_many_arguments,
        reason = "a scene in flight, taken apart, and how it went"
    )]
    fn settle(
        &mut self,
        slot: usize,
        scene: SceneRef,
        found: Resolved,
        started: std::time::Instant,
        loaded: Result<Session, crate::session::LoadError>,
        read: Option<Stamp>,
        env: &mut Env<'_>,
    ) -> StepReport {
        let failure_text = match loaded {
            Ok(mut session) => {
                // One draw makes the driver do its deferred work (Mesa's
                // llvmpipe and several Windows drivers finish a program on
                // its first draw), so it is not left for the first cue. One
                // pixel a pass: a playlist is also opened behind one that is
                // playing, and a pass of a literal size draws at that size
                // even here (D1097, D1177). `unpark` starts every pass from
                // black.
                session.prime_background(env.audio, env.start_time);
                self.check_cue_presets(&scene, &session);
                log::info!(
                    "playlist: compiled {} ({}/{}) in {:.0} ms",
                    found.name,
                    self.cache.progress().done + 1,
                    self.cache.len(),
                    started.elapsed().as_secs_f64() * 1000.0
                );
                self.cache.fill(slot, Ok(session));
                None
            }
            Err(error) => {
                let summary = error.to_string();
                self.cache.fill(slot, Err(summary.clone()));
                self.failed_at.insert(scene.clone(), read);
                self.note_unplayable(&scene, &summary);
                Some(summary)
            }
        };
        StepReport {
            scene: found.name,
            dir: Some(found.dir),
            failure: failure_text,
        }
    }

    /// Warns, once and early, about a cue that names a preset its scene does
    /// not have, instead of at the cue's warm-up in the middle of a show.
    fn check_cue_presets(&self, scene: &SceneRef, session: &Session) {
        for (index, cue) in self.clock.timeline().cues().iter().enumerate() {
            if cue.resolved.scene != *scene {
                continue;
            }
            if let Some(name) = cue.resolved.preset.as_deref()
                && !session.has_preset(name)
            {
                log::warn!(
                    "playlist: cue {} names preset \"{name}\", which {} does not have; the cue will play with the scene's defaults",
                    index + 1,
                    session.name
                );
            }
        }
    }

    fn compile_custom(&mut self, position: usize, env: &mut Env<'_>) -> Step {
        let Some(custom) = self.customs.get(position) else {
            return Step::Finished(StepReport {
                scene: "?".to_string(),
                dir: None,
                failure: None,
            });
        };
        let path = custom.path.clone();
        let full = if path.is_absolute() {
            path.clone()
        } else {
            self.base.join(&path)
        };
        // With a link worker the transition is handed over and polled, so
        // the frame thread never links it; without one it is built here.
        let pending = self
            .customs
            .get_mut(position)
            .and_then(|custom| custom.pending.take());
        let result = match pending {
            Some(pending) if !pending.ready() => {
                if let Some(custom) = self.customs.get_mut(position) {
                    custom.pending = Some(pending);
                }
                return Step::Waiting;
            }
            Some(pending) => env
                .compositor
                .finish_custom(pending)
                .map_err(|e| format!("{}: {e}", full.display())),
            None => {
                let read = |path: &Path| {
                    crate::prerender::slow_disk(path);
                    (watch::stamp(path), std::fs::read_to_string(path))
                };
                let reading = self
                    .customs
                    .get_mut(position)
                    .and_then(|custom| custom.reading.take())
                    .unwrap_or_else(|| Reading::spawn(0, full.clone(), read));
                if env.gl.a_picture_is_live() && !reading.finished() {
                    if let Some(custom) = self.customs.get_mut(position) {
                        custom.reading = Some(reading);
                    }
                    return Step::Waiting;
                }
                let (seen, text) = reading.take().map_or_else(|| read(&full), |(_, read)| read);
                if let Some(custom) = self.customs.get_mut(position) {
                    custom.seen = seen;
                }
                match text {
                    Err(e) => Err(format!("{}: {e}", full.display())),
                    Ok(source) => {
                        let handed = if env.gl.has_link_helper() {
                            env.compositor.start_custom(&source)
                        } else {
                            None
                        };
                        if let Some(pending) = handed {
                            if let Some(custom) = self.customs.get_mut(position) {
                                custom.pending = Some(pending);
                            }
                            return Step::Waiting;
                        }
                        env.compositor
                            .add_custom(&source)
                            .map_err(|e| format!("{}: {e}", full.display()))
                    }
                }
            }
        };
        let label = format!("transition {}", path.display());
        let failure_text = match result {
            Ok(handle) => {
                if let Some(custom) = self.customs.get_mut(position) {
                    custom.handle = Some(handle);
                    custom.lease = env.compositor.lease(handle);
                    custom.done = true;
                }
                None
            }
            Err(reason) => {
                if let Some(custom) = self.customs.get_mut(position) {
                    custom.done = true;
                }
                failure::report(
                    Failure::new(Subsystem::Playlist, "transition")
                        .asset(path.display())
                        .message(&reason)
                        .action("cues using it crossfade instead"),
                );
                Some(reason)
            }
        };
        Step::Finished(StepReport {
            scene: label,
            dir: None,
            failure: failure_text,
        })
    }

    /// Everything is compiled: remember the compile counter, then decide
    /// where the show starts.
    fn finish_compile(&mut self, env: &mut Env<'_>) {
        self.compiles_baseline = env.gl.shader_compiles();
        self.phase = Phase::Ready;
        if let Err(error) = env.compositor.resize(env.full_size) {
            log::warn!("playlist: could not size the compositor: {error}");
        }
        let tally = self.tally();
        self.notice = unplayable_notice(&self.playlist.name, tally);
        log::info!(
            "{}",
            tally.summary(&self.playlist.name, self.compiles_baseline)
        );
        let resume = self.pending_point();
        self.resume_in = None;
        self.blackout_touched = false;
        // Where a cue counted in bars is put back depends on how long a bar
        // is now, not at the fallback tempo (D1141).
        self.clock
            .hear(&beat_now(&self.reader, env.audio, self.show_time.seconds()));
        // An operator who ended the show and then mends a cue has not asked
        // for it back: the next day's run starts it (D1179).
        let closed = self.stay_ended && self.ended_by_hand && {
            let run = self.last_run(env.date);
            run.is_some()
                && self
                    .ended_run
                    .or(self.run)
                    .is_none_or(|over| run == Some(over))
        };
        let outcome = if closed {
            Start::Fresh
        } else {
            start::plan(
                &mut self.clock,
                resume.as_ref(),
                f64::from(env.date[3]),
                self.lenient,
                self.file_key,
            )
        };
        self.lenient = false;
        match outcome {
            Start::OnSchedule { .. } => {
                self.run = self.last_run(env.date);
                self.ended_by_hand = false;
            }
            Start::Finished => self.run = None,
            Start::Fresh
            | Start::Resumed { .. }
            | Start::ResumeRefused(_)
            | Start::WaitingForAnchor { .. }
            | Start::Ended => {}
        }
        self.resumed = matches!(outcome, Start::Resumed { .. });
        self.requeue();
        let ended_at = self.ended_at.take();
        // An edit made after the show ended (the last scene stays up) is not
        // a restart: a fresh clock would cut to the first cue. The schedule
        // of an anchored playlist still decides, and a jump still brings the
        // show back (D670).
        if std::mem::take(&mut self.stay_ended) && outcome == Start::Fresh {
            match ended_at {
                Some(point) => self.clock.end_after(&point),
                None => self
                    .clock
                    .apply_placement(&Placement::Finished { seconds_over: 0.0 }),
            }
            // It was said when it ended, and the resume point cleared then.
            self.ended_noted = true;
            log::info!("playlist: it had ended before the edit, and stays ended");
            return;
        }
        match outcome {
            Start::Fresh => log::info!("playlist: starting at the first cue"),
            Start::Resumed { offset } => {
                log::info!(
                    "playlist: resumed the saved position ({:.1} s into the cue)",
                    offset
                );
                self.notice = Some(resumed_notice(
                    &self.playlist.name,
                    self.clock.current(),
                    offset,
                ));
            }
            Start::ResumeRefused(reason) => {
                log::info!("playlist: not resuming: {reason}; starting at the first cue");
                self.notice = Some(refused_notice(&self.playlist.name, &reason.to_string()));
            }
            Start::OnSchedule { offset } => log::info!(
                "playlist: anchored: the schedule says {offset:.1} s into the cue that should be playing, and the clock is there (or on the next playable cue)"
            ),
            Start::WaitingForAnchor { seconds } => {
                self.waiting = Some(seconds);
                self.notice = Some(Notice {
                    warning: false,
                    text: format!(
                        "Waiting for the anchor: the show starts in {}.",
                        view::clock(seconds)
                    ),
                });
            }
            // The cue that played is gone and it was the last. An edit leaves
            // its picture up; after a lost context there is none, so the cue
            // before it is put up, at its end (D1165).
            Start::Ended => {
                log::info!("playlist: the cue that was playing is gone and none follows it");
                if env.active.is_none()
                    && let Some(last) = self.clock.last_point()
                    && let Err(why) = self.clock.restore_lenient(&last)
                {
                    log::warn!("playlist: nothing to leave on the output: {why}");
                }
            }
            Start::Finished => {
                self.notice = Some(Notice {
                    warning: true,
                    text: finished_text(self.starts_again_at().as_deref()),
                });
            }
        }
    }

    /// The point to restore, saying what blackout and hold are now: the
    /// operator can switch both while the scenes compile, and a restore that
    /// went by the point alone would light a room that was just blacked out
    /// (D1141).
    fn pending_point(&self) -> Option<ResumePoint> {
        self.resume_in.map(|mut point| {
            if self.lenient || self.blackout_touched {
                point.blackout = self.clock.is_blackout();
            }
            if self.lenient {
                point.held = self.clock.is_held();
            }
            point
        })
    }

    /// The cue chosen to play next is chosen on the new clock too (D1141).
    fn requeue(&mut self) {
        if let Some(index) = self
            .queued
            .take()
            .and_then(|point| self.clock.authored(point.section, point.cue))
        {
            self.clock.play_next(index);
        }
    }

    /// Swaps in a new version of the playlist (a file reload, or a
    /// generated section). Compiled scenes are kept and only new ones are
    /// compiled; the show returns to where it was (leniently: the playlist
    /// is meant to be the same show, D158). The old clock's position is
    /// restored once the new scenes are compiled.
    pub fn replace_playlist(&mut self, mut playlist: Playlist, library: &Library) {
        self.record_into(&mut playlist);
        // A save that changed nothing the show plays (Ctrl+S out of habit, a
        // comment, a sync tool touching the file) is not a reload: one would
        // cut a crossfade short and throw away the next scene's warm-up for
        // nothing (D435).
        if playlist == self.playlist {
            log::info!(
                "playlist \"{}\": the new version plays the same as the old; nothing to reload",
                self.playlist.name
            );
            return;
        }
        // An edit above the live cue shifts its authored position, so the
        // point is carried to where that cue now is (D432).
        let follow = |point: ResumePoint| point.follow(&self.playlist, &playlist);
        let point = self.clock.resume_point().or_else(|| self.pending_point());
        // Blackout and hold belong to the operator, not to the version of
        // the playlist (D433, D1141).
        let (blackout, held) = point
            .map_or((self.clock.is_blackout(), self.clock.is_held()), |point| {
                (point.blackout, point.held)
            });
        let point = point.map(follow);
        self.ended_at = self.clock.last_point().or(self.ended_at).map(follow);
        let queued = self
            .clock
            .queued_cue()
            .and_then(|index| self.clock.timeline().cues().get(index))
            .map(|cue| ResumePoint {
                section: cue.resolved.section,
                cue: cue.resolved.cue,
                ..ResumePoint::default()
            });
        self.queued = queued.or(self.queued).map(follow);
        // An edit that sets another start time asks for the schedule; any
        // other leaves the show where it is.
        let rescheduled = playlist.anchor.is_some() && playlist.anchor != self.playlist.anchor;
        self.ended_by_hand &= !rescheduled;
        if let Some(live) = self.clock.current_cue() {
            self.carried = Some((live.resolved.clone(), self.position()));
        }
        // Scenes in flight go back to the cache so they can be kept.
        if let Some(out) = self.outgoing.take() {
            self.park(out.scene, out.session);
        }
        self.mixed = false;
        self.from_kept = false;
        if let Some(warm) = self.warming.take() {
            self.park(warm.scene, warm.session);
        }
        self.blend = None;
        self.composited = false;
        let mut old = std::mem::replace(&mut self.cache, SceneCache::new(Vec::new()));
        let timeline = Timeline::from_playlist(&playlist, &TimelineConfig::default());
        // `|=`: a second edit made while the first is still compiling has a
        // fresh, idle clock to look at.
        self.stay_ended |= self.ended();
        self.clock = PlaylistClock::new(timeline, ClockConfig::default());
        if held {
            self.clock.hold();
        }
        self.clock.set_blackout(blackout);
        self.playlist = playlist;
        self.rebuild_tables(library, Some(&mut old));
        self.waiting = None;
        self.resume_in = point.filter(|_| !rescheduled);
        self.lenient = true;
        self.ended_noted = false;
        self.end_grace.cancel();
        self.save.reset();
        // Anything the old cache still holds belongs to scenes the new
        // playlist dropped; it is freed with `old`.
        drop(old);
    }

    // ---- the frame ---------------------------------------------------------

    /// Runs one frame of the show: tick, react, render. Does nothing until
    /// the precompile is finished.
    ///
    /// `dt` is the scenes' step, which the app clamps so a stall does not
    /// fling their smoothed controls (`stats::MAX_DT`); `wall_dt` is the
    /// real time since the last frame, which the playlist clock, the audio
    /// listeners and the resume timer follow, so a scene drawing at 2 fps
    /// does not stretch a 2-minute cue to 8 (D300). It is capped at
    /// [`MAX_WALL_STEP`]: a frame that waited on a compile or a window drag
    /// does not eat that much of the cue.
    pub fn frame(&mut self, env: &mut Env<'_>, dt: f32, wall_dt: f32) -> FrameReport {
        let mut report = FrameReport::default();
        self.composited = false;
        if self.phase != Phase::Ready {
            return report;
        }
        // What was compiled between two frames is not this show's: another
        // playlist behind it, a scene being staged (D1165).
        self.compiles_baseline = env.gl.shader_compiles();
        let mut wall = if wall_dt.is_finite() && wall_dt > 0.0 {
            wall_dt.min(MAX_WALL_STEP)
        } else {
            dt
        };
        // Before the clock moves: what the operator did since the last frame
        // was done at the position they saw (D1304).
        if self.clock.current().is_some()
            && let Some(session) = env.active.as_ref()
        {
            self.moves.observe(banks(session), self.position());
        }
        self.show_time.advance(wall);
        let frame = env.audio.frame_at(self.show_time.seconds());
        let beat = self
            .reader
            .read(&frame.scalars, frame.grid_beats, frame.downbeat);
        let heard = frame.heard();
        // Before the anchor starts a cue whose length may be in bars.
        self.clock.hear(&beat);
        let mut compiled_for = std::mem::take(&mut self.compiling_for);
        if self.catch_up(env.date) {
            wall = 0.0;
            compiled_for = 0.0;
        }
        if !self.pace_anchor(env) {
            self.start_again(env);
            self.clock.tick(f64::from(wall) + compiled_for, &beat);
            self.structure.set_sensitivity(env.audio.drop_sensitivity());
            self.hear(wall, heard);
        }

        self.events.clear();
        self.events.extend(self.clock.drain_events());
        let mut next = 0;
        while let Some(event) = self.events.get(next).copied() {
            next += 1;
            self.handle(event, env, &mut report);
        }
        if self.clock.transition().is_none()
            && let Some(out) = self.outgoing.take()
        {
            self.park(out.scene, out.session);
            self.blend = None;
            self.mixed = false;
            self.from_kept = false;
        }
        // A scene warmed for a cue the clock no longer goes to next (a jump,
        // a step back or a skip in the last seconds of a cue, or +30 s) would
        // otherwise render beside the live one for the whole of the cue the
        // show went to (D434).
        let stale = self
            .warming
            .as_ref()
            .is_some_and(|warm| self.clock.warming() != Some(warm.index));
        if stale && let Some(warm) = self.warming.take() {
            log::info!(
                "playlist: cue {} is no longer next; {} stops warming",
                warm.index + 1,
                warm.session.name
            );
            self.park(warm.scene, warm.session);
        }

        if let Some(session) = env.active.as_mut() {
            if self.clock.current().is_some() {
                let at = self.position();
                self.moves
                    .play([&mut session.controls, &mut session.meta], at);
            }
            session.advance(dt, env.audio, env.mouse, env.date);
            self.moves.settle(banks(session));
        }
        if let Some(out) = self.outgoing.as_mut() {
            out.session.advance(dt, env.audio, env.mouse, env.date);
        }
        if let Some(warm) = self.warming.as_mut() {
            warm.session.advance(dt, env.audio, env.mouse, env.date);
        }
        self.composite(env);
        self.account(env, wall);
        if report.notice.is_none() {
            report.notice = self.notice.take();
        }
        report.recorded = self.take_recorded();
        report
    }

    /// Hears how long the last frame took in real time, playing or not: one
    /// longer than [`MISSED_AFTER`] is time the show did not see. A context
    /// is often lost over a sleep, so this is heard while it reloads too.
    ///
    /// Nor does the clock run while an edit's new scenes compile, with the live
    /// one still on the output: seconds each on a driver that is given time
    /// to finish them (D1178). They are the cue's all the same (D1184).
    pub fn note_gap(&mut self, wall_dt: f32) {
        if self.phase == Phase::Compiling && self.active_scene.is_some() && wall_dt > 0.0 {
            self.compiling_for += f64::from(wall_dt.min(MAX_WALL_STEP));
        }
        if wall_dt >= MISSED_AFTER && self.clock.timeline().anchor().is_some() {
            log::info!("playlist: {wall_dt:.0} s went by without a frame");
            self.missed = true;
        }
    }

    /// Puts an anchored show that missed time back on its schedule. Returns
    /// whether it moved. A show with no anchor carries on where it was; so
    /// does a held one, since hold keeps the cue on until it is released, and
    /// one that has ended stays ended (D1165).
    ///
    /// So does one that is playing at a time its schedule has nothing for: a
    /// loop more than half a day after its anchor, a cue put on by hand
    /// before the hour. There is no place to go back to, and waiting for the
    /// anchor stopped the clock under a picture that was playing, for up to
    /// twelve hours, with no way out but loading the playlist again (D1201).
    fn catch_up(&mut self, date: [f32; 4]) -> bool {
        if !std::mem::take(&mut self.missed) || self.waiting.is_some() || self.clock.is_held() {
            return false;
        }
        let Some(placement) = self.clock.catch_up(f64::from(date[3])) else {
            return false;
        };
        if let Placement::Waiting {
            seconds_until_start,
        } = placement
        {
            log::info!(
                "playlist: a gap, and the schedule starts in {seconds_until_start:.0} s; the show plays on where it was"
            );
            return false;
        }
        log::info!("playlist: back on schedule after a gap ({placement:?})");
        self.run = self.last_run(date);
        let text = match placement {
            // Returned above.
            Placement::Waiting { .. } => return false,
            Placement::Playing { index, .. } => {
                format!("The show is back on schedule, at cue {}.", index + 1)
            }
            Placement::Finished { .. } => {
                "By its schedule the show has finished for today.".to_string()
            }
        };
        self.notice = Some(Notice {
            warning: false,
            text,
        });
        true
    }

    /// Says so when cue `index` can end only on an audio event and there is
    /// no live audio to hear it in: it would wait until a person moves on.
    fn warn_if_deaf(&mut self, index: usize, env: &Env<'_>) {
        if env.audio.source() == crate::audio::Source::Live {
            return;
        }
        let Some(advance) = self
            .clock
            .timeline()
            .cues()
            .get(index)
            .map(|cue| &cue.resolved.advance)
        else {
            return;
        };
        let audio_only = !advance.has_timer()
            && (advance.listens_for(AudioEventKind::Drop)
                || advance.listens_for(AudioEventKind::Breakdown)
                || advance.listens_for(AudioEventKind::SongChange));
        if audio_only {
            self.notice = Some(Notice {
                warning: true,
                text: format!(
                    "Cue {} waits for a drop, a breakdown or a new song, but no audio input \
                     is open. Press Next to move on.",
                    index + 1
                ),
            });
        }
    }

    /// Listens for a breakdown or a drop and hands it to the clock, which
    /// moves on only if the playing cue advances on that event (D226).
    fn hear(&mut self, dt: f32, heard: Heard) {
        let Some(event) = self.structure.hear(dt, heard) else {
            return;
        };
        let kind = match event {
            Event::Breakdown => AudioEventKind::Breakdown,
            Event::Drop => AudioEventKind::Drop,
        };
        let moved = self.clock.apply(Command::AudioEvent(kind));
        log::info!(
            "audio: {} heard{}",
            match event {
                Event::Breakdown => "a breakdown",
                Event::Drop => "a drop",
            },
            if moved { "; the cue moves on" } else { "" }
        );
    }

    /// A new song started, heard or said ([`crate::song`]): the live scene
    /// changes its transitions (D489), and the clock ends a cue that waits
    /// for a new song (D237). A show still loading, or waiting for its
    /// anchor, has no cue to end.
    pub fn song_changed(&mut self, env: &mut Env<'_>) {
        if let Some(session) = env.active.as_mut() {
            session.song_change();
        }
        if self.phase != Phase::Ready || self.waiting.is_some() {
            return;
        }
        if self
            .clock
            .apply(Command::AudioEvent(AudioEventKind::SongChange))
        {
            log::info!("the cue moves on for the new song");
        }
    }

    /// While the show waits for its anchor, asks the wall clock each frame
    /// how long is left and starts the schedule when it says so. Returns
    /// whether the clock is held back.
    ///
    /// The wait is not a countdown of frame time: a system clock corrected
    /// while the show waits (a wrong time zone fixed, a drifted clock
    /// synced, a daylight-saving change) would otherwise start the show as
    /// late or as early as the correction (D437). Asking is arithmetic on
    /// the timeline, no allocation.
    fn pace_anchor(&mut self, env: &Env<'_>) -> bool {
        if self.waiting.is_none() {
            return false;
        }
        let now = f64::from(env.date[3]);
        let timeline = self.clock.timeline();
        let placement = timeline
            .anchor()
            .map(|anchor| timeline.place(timeline.elapsed_at(anchor, now)));
        if let Some(Placement::Waiting {
            seconds_until_start,
        }) = placement
        {
            self.waiting = Some(seconds_until_start);
            return true;
        }
        self.waiting = None;
        if let Some(placement) = self.clock.sync_to_wall_clock(now) {
            log::info!("playlist: the anchor has arrived ({placement:?})");
            self.run = self.last_run(env.date);
        }
        false
    }

    /// The day of the last run of the schedule at `date`, for an anchored
    /// playlist that plays once.
    fn last_run(&self, date: [f32; 4]) -> Option<i64> {
        let timeline = self.clock.timeline();
        let anchor = timeline
            .anchor()
            .filter(|_| timeline.loop_mode() == LoopMode::Stop)?;
        let day = strobe_scene::date::day_number(date);
        Some(timeline.last_run(anchor, day, f64::from(date[3])))
    }

    /// The time of day the show starts at, every day, if it is anchored and
    /// plays once.
    fn starts_again_at(&self) -> Option<String> {
        let timeline = self.clock.timeline();
        if timeline.loop_mode() != LoopMode::Stop {
            return None;
        }
        let text = timeline.wall_time(0)?.to_string();
        Some(text.strip_suffix(":00").unwrap_or(&text).to_string())
    }

    /// Whether the show has something left to do: it has not ended, or it
    /// starts again at its anchor tomorrow (D1179), which a computer that
    /// went to sleep would miss.
    pub fn is_on(&self) -> bool {
        let timeline = self.clock.timeline();
        !self.ended() || (timeline.anchor().is_some() && timeline.loop_mode() == LoopMode::Stop)
    }

    /// Starts an anchored show that has ended when the next day's run of its
    /// schedule is on (D1179). The run it ended in is over whatever the
    /// schedule says of it, so a show ended early by hand stays ended.
    /// Arithmetic on the timeline, like [`Self::pace_anchor`].
    fn start_again(&mut self, env: &Env<'_>) {
        if !self.ended() {
            self.ended_run = None;
            return;
        }
        let Some(run) = self.last_run(env.date) else {
            return;
        };
        let over = *self.ended_run.get_or_insert(self.run.unwrap_or(run));
        // The day before is a clock put back over midnight. Further back is a
        // date that was wrong when the show ended and has been put right.
        if run == over || run == over - 1 {
            return;
        }
        let now = f64::from(env.date[3]);
        let timeline = self.clock.timeline();
        let on = timeline.anchor().is_some_and(|anchor| {
            matches!(
                timeline.place(timeline.elapsed_at(anchor, now)),
                Placement::Playing { .. }
            )
        });
        if !on {
            return;
        }
        // Hold left on by the last run would freeze the first cue (D436).
        self.clock.unhold();
        if let Some(placement) = self.clock.sync_to_wall_clock(now) {
            log::info!("playlist: the anchor has come round again ({placement:?})");
        }
        self.run = Some(run);
        self.ended_run = None;
        self.ended_by_hand = false;
    }

    fn handle(&mut self, event: ClockEvent, env: &mut Env<'_>, report: &mut FrameReport) {
        match event {
            ClockEvent::CueStarted { index, pass } => {
                log::info!(
                    "playlist: cue {} started: {} (loop pass {pass})",
                    index + 1,
                    self.cue_scene(index).unwrap_or("?")
                );
                // A jump can bring an ended show back; its next end is
                // noted (and its resume point cleared) again.
                self.ended_noted = false;
                self.end_grace.cancel();
                self.begin_cue(index, env);
                self.warn_if_deaf(index, env);
            }
            ClockEvent::TransitionStarted { id, from, to } => {
                let blend = self.blend_for(to);
                log::info!(
                    "playlist: transition {id} started: cue {} to cue {} ({blend:?})",
                    from + 1,
                    to + 1
                );
                self.blend = Some(blend);
                if let Err(error) = env.compositor.resize(env.full_size) {
                    log::warn!("playlist: could not size the compositor: {error}");
                }
            }
            ClockEvent::TransitionFinished { id, completed } => {
                log::info!(
                    "playlist: transition {id} {}",
                    if completed { "finished" } else { "cut short" }
                );
            }
            ClockEvent::WarmUp { index } => self.warm_up(index, env),
            ClockEvent::CueSkipped { index, reason } => {
                let why = match reason {
                    SkipReason::SceneFailed => self
                        .cue_failure(index)
                        .map_or(SkipKind::Compile, SkipKind::of)
                        .why(),
                };
                log::warn!(
                    "playlist: cue {} ({}) skipped: {why}",
                    index + 1,
                    self.cue_scene(index).unwrap_or("?")
                );
                report.notice = Some(skipped_notice(index, self.cue_scene(index), why));
            }
            ClockEvent::HoldChanged(held) => {
                log::info!("playlist: {}", if held { "held" } else { "released" });
            }
            ClockEvent::BlackoutChanged(on) => report.blackout = Some(on),
            ClockEvent::PlaylistEnded => {
                if !self.ended_noted {
                    self.ended_noted = true;
                    self.stop_recording();
                    log::info!("playlist: ended");
                    // The file stays a few seconds, so Previous after a
                    // stray Next can take it back (P-14).
                    self.end_grace.arm();
                    let tally = self.tally();
                    report.notice = Some(
                        unplayable_notice(&self.playlist.name, tally).unwrap_or_else(|| Notice {
                            warning: false,
                            text: ended_text(
                                &self.playlist.name,
                                self.starts_again_at().as_deref(),
                            ),
                        }),
                    );
                }
            }
        }
    }

    /// The compositor blend for the transition into cue `to`.
    fn blend_for(&self, to: usize) -> Blend {
        let kind = self
            .clock
            .timeline()
            .cues()
            .get(to)
            .map(|cue| &cue.resolved.transition.kind);
        match kind {
            Some(TransitionKind::FadeThroughBlack) => Blend::FadeThroughBlack,
            Some(TransitionKind::Shader(path)) => self
                .customs
                .iter()
                .find(|c| c.path == *path)
                .and_then(|c| c.handle)
                .map_or(Blend::Crossfade, Blend::Custom),
            Some(TransitionKind::Crossfade | TransitionKind::Cut) | None => Blend::Crossfade,
        }
    }

    /// Starts the next scene rendering small, so a feedback scene is not
    /// black when its cue starts.
    fn warm_up(&mut self, index: usize, env: &mut Env<'_>) {
        let Some(scene) = self
            .clock
            .timeline()
            .cues()
            .get(index)
            .map(|cue| cue.resolved.scene.clone())
        else {
            return;
        };
        if self.active_scene.as_ref() == Some(&scene) {
            return;
        }
        // Already warming for another cue of the same scene (a jump): it
        // takes this cue's settings.
        if let Some(mut warm) = self.warming.take_if(|w| w.scene == scene) {
            if warm.index != index {
                self.prepare(&mut warm.session, index, env.start_time, env.media);
                warm.index = index;
            }
            self.warming = Some(warm);
            return;
        }
        if let Some(old) = self.warming.take() {
            self.park(old.scene, old.session);
        }
        let Some(mut session) = self.unpark(&scene, env) else {
            return;
        };
        self.prepare(&mut session, index, env.start_time, env.media);
        let size = warm_size(env.full_size);
        if let Err(error) = session.player.resize_at(size, env.scale) {
            log::warn!("playlist: could not warm up {scene}: {error}");
            self.park(scene, session);
            return;
        }
        log::info!(
            "playlist: warming up cue {} ({}) at {}x{}",
            index + 1,
            session.name,
            size[0],
            size[1]
        );
        self.warming = Some(Warm {
            scene,
            index,
            session,
        });
    }

    /// Restarts a session's clock and applies a cue's control settings and
    /// media.
    fn prepare(&self, session: &mut Session, index: usize, start_time: f32, media: Option<&Path>) {
        session.restart_clock(start_time);
        resolve::reset_controls(&mut session.controls);
        resolve::reset_controls(&mut session.meta);
        session.palette = Choice::default();
        let Some(cue) = self.clock.timeline().cues().get(index) else {
            return;
        };
        // Settings layer, later over earlier: the scene's defaults, then its
        // `default` preset (or the cue's own preset, which replaces it), then
        // the cue's explicit overrides. Presets were read when the scene was
        // compiled, so this touches no disk (D176).
        match cue.resolved.preset.as_deref() {
            Some(name) => match session.apply_preset(name) {
                Ok(problems) => {
                    for problem in problems {
                        log::warn!("playlist: cue {}: preset \"{name}\": {problem}", index + 1);
                    }
                }
                Err(problem) => {
                    // The cue was warned about at compile time; it still
                    // gets the scene's own starting look, not bare defaults.
                    log::warn!("playlist: cue {}: {problem}", index + 1);
                    session.apply_startup_preset();
                }
            },
            None => session.apply_startup_preset(),
        }
        // The cue's own media, then the operator's, then the preset's, then
        // the scene's (D217, D223). Asking for what already shows starts
        // nothing, so a cue that restarts its scene does not reload its
        // pictures.
        let preset_media = match cue.resolved.preset.as_deref() {
            Some(name) => session.preset_media(name),
            None => session.startup_media(),
        };
        let chosen = match &cue.resolved.media {
            // A camera is the same camera wherever the playlist lives.
            Some(path) => Some(strobe_scene::camera::resolve(&self.base, path)),
            None => media.map(Path::to_path_buf).or(preset_media),
        };
        session
            .player
            .choose_media(chosen.map(MediaRequest::for_path));
        for problem in resolve::apply_overrides(&mut session.controls, &cue.resolved.overrides) {
            log::warn!("playlist: cue {}: {problem}", index + 1);
        }
        // Meta values go to the session's meta bank (D160), which the post
        // stage draws (D180). They are Synesthesia's stored values, 0..1 with
        // 0.5 neutral, under its names or the old ones (D578).
        for problem in resolve::apply_overrides(&mut session.meta, &cue.resolved.meta.values) {
            log::warn!("playlist: cue {} meta: {problem}", index + 1);
        }
        if let Some(name) = cue.resolved.palette.as_deref() {
            session.palette.set_by_cue(name);
        }
    }

    /// Makes cue `index`'s scene the live one.
    fn begin_cue(&mut self, index: usize, env: &mut Env<'_>) {
        let Some(scene) = self
            .clock
            .timeline()
            .cues()
            .get(index)
            .map(|cue| cue.resolved.scene.clone())
        else {
            return;
        };
        // A recording ends with its cue, restarts included.
        self.stop_recording();
        let carried = self.carried.take();
        // The same scene again (a restart, or two cues in a row): keep the
        // session, give it the cue's settings. Unless this is a reload
        // putting the clock back on the cue that was live, which the save
        // did not change: then the live scene carries on as it was, its
        // clock and the operator's changes included (D158).
        let media = env.media;
        if self.active_scene.as_ref() == Some(&scene)
            && let Some(session) = env.active.as_mut()
        {
            let untouched = carried.filter(|(old, _)| {
                let cue = self.clock.timeline().cues().get(index);
                cue.is_some_and(|cue| same_cue(old, &cue.resolved))
            });
            if let Some((_, at)) = untouched {
                self.clock.carry_beats(at.beats, at.seconds);
                let at = self.position();
                let moves = moves_of(&self.clock, index);
                self.moves.carry_on(banks(session), moves, at);
            } else {
                if let Some(meta) = self.moves.given_back(&session.meta) {
                    session.meta = meta;
                }
                self.prepare_active(session, index, env.start_time, media);
                self.begin_moves(index, session);
            }
            return;
        }
        // A transition that was still running is over. Its last mix is kept
        // and the new transition leaves that, so a Next at 40% of a fade
        // goes on from the picture on screen instead of popping to the
        // half-faded scene at full strength (D943).
        if let Some(out) = self.outgoing.take() {
            if self.mixed {
                match env.compositor.keep_mix() {
                    Ok(()) => self.from_kept = true,
                    Err(error) => {
                        log::warn!("playlist: could not keep the mix of a cut-short fade: {error}");
                        self.from_kept = false;
                    }
                }
            }
            self.park(out.scene, out.session);
        }
        // A warmed session was prepared for the cue it was warmed for; a
        // jump or a step back can start another cue of the same scene.
        let warmed = self
            .warming
            .take_if(|warm| warm.scene == scene)
            .map(|mut warm| {
                if warm.index != index {
                    self.prepare(&mut warm.session, index, env.start_time, media);
                }
                warm.session
            });
        let incoming = match warmed {
            Some(mut session) => match session.player.resize_keeping_at(env.full_size, env.scale) {
                Ok(()) => Some(session),
                Err(error) => {
                    log::warn!("playlist: could not grow the warmed-up scene: {error}");
                    Some(session)
                }
            },
            None => self.unpark(&scene, env).and_then(|mut session| {
                self.prepare(&mut session, index, env.start_time, media);
                match session.player.resize_at(env.full_size, env.scale) {
                    Ok(()) => Some(session),
                    Err(error) => {
                        log::error!("playlist: could not allocate {}: {error}", session.name);
                        self.park(scene.clone(), session);
                        None
                    }
                }
            }),
        };
        let Some(mut session) = incoming else {
            log::error!(
                "playlist: cue {} has no scene to play; skipping it",
                index + 1
            );
            self.clock.mark_failed(index);
            return;
        };
        // The operator's output settings carry over, under whatever the
        // cue, its preset or the scene's script set (D207).
        if let Some(live) = env.active.as_ref() {
            // What the last cue's recording did to them goes with that cue
            // (D1307).
            let back = self.moves.given_back(&live.meta);
            let meta = back.as_ref().unwrap_or(&live.meta);
            session.meta.carry_unchanged_from(meta);
            session.palette.carry_from(&live.palette);
        }
        self.begin_moves(index, &session);
        let previous = env.active.replace(session);
        let previous_scene = self.active_scene.replace(scene);
        if let (Some(session), Some(scene)) = (previous, previous_scene) {
            let apart = env.active.as_ref().is_some_and(|live| {
                self.apart.iter().any(|(a, b)| {
                    (*a == live.name && *b == session.name)
                        || (*b == live.name && *a == session.name)
                })
            });
            if apart {
                log::info!(
                    "playlist: a cut from {} instead of a fade: the graphics context was lost \
                     twice with both on the output (D1175)",
                    session.name
                );
                self.park(scene, session);
            } else {
                self.outgoing = Some(Outgoing { scene, session });
            }
        }
    }

    fn prepare_active(
        &self,
        session: &mut Session,
        index: usize,
        start_time: f32,
        media: Option<&Path>,
    ) {
        // Keep the picture (a restart should not flash black), start the
        // clock over and apply the cue's settings. The output settings carry
        // over as they do between scenes (D207); one copy per cue, not per
        // frame.
        let before = session.meta.clone();
        let palette = session.palette.clone();
        self.prepare(session, index, start_time, media);
        session.meta.carry_unchanged_from(&before);
        session.palette.carry_from(&palette);
    }

    /// Takes `scene` out of the cache for a new cue, every pass cleared and
    /// its script started over. Parking keeps what a resize does not touch:
    /// a literal-size or `FIXED_SIZE` pass (D287), and all of a scene that
    /// pins its final pass (D280). A cue starts its scene's clock at the
    /// beginning, so its buffers start there too, as they did before D287
    /// (D297), and so does its script's state (D323).
    fn unpark(&mut self, scene: &SceneRef, env: &mut Env<'_>) -> Option<Session> {
        // Not reached by the precompile, which ended early (D1113): it
        // compiles now, on this thread, as a playlist with no precompile
        // would.
        if let Some(slot) = self
            .cache
            .slot_of(scene)
            .filter(|slot| self.cache.is_pending(*slot))
        {
            let report = self.compile_scene(slot, env);
            self.compiles_baseline = env.gl.shader_compiles();
            self.on_demand.push(report.scene);
        }
        let mut session = self.cache.take(scene)?;
        if let Err(error) = session.player.restart() {
            failure::report(
                Failure::new(Subsystem::Playlist, "restart")
                    .scene(&session.name)
                    .message(&error)
                    .action(
                        "the scene is tried again as its cue starts; if it stays black, lower \
                         the render scale or unload other scenes",
                    ),
            );
        }
        session.restart_script(env.audio, env.start_time);
        Some(session)
    }

    /// Returns a session to the cache, its targets cut down to nothing.
    fn park(&mut self, scene: SceneRef, mut session: Session) {
        if let Err(error) = session.player.resize(PARKED) {
            log::warn!("playlist: could not park {}: {error}", session.name);
        }
        self.cache.put_back(&scene, session);
    }

    /// Mixes the live and outgoing frames while a transition runs.
    fn composite(&mut self, env: &mut Env<'_>) {
        let (Some(progress), Some(out), Some(active), Some(blend)) = (
            self.clock.transition(),
            self.outgoing.as_ref(),
            env.active.as_ref(),
            self.blend,
        ) else {
            return;
        };
        let from = self
            .from_kept
            .then(|| env.compositor.kept_mix())
            .flatten()
            .unwrap_or_else(|| out.session.player.output_texture());
        env.compositor.render(
            from,
            active.player.output_texture(),
            blend,
            progress.progress as f32,
        );
        self.composited = true;
        self.mixed = true;
    }

    /// Per-frame bookkeeping that is not rendering: the compile counter and
    /// the resume point.
    fn account(&mut self, env: &Env<'_>, dt: f32) {
        let compiles = env.gl.shader_compiles();
        if compiles != self.compiles_baseline {
            let extra = compiles - self.compiles_baseline;
            self.runtime_compiles += extra;
            self.compiles_baseline = compiles;
            log::warn!(
                "playlist: {extra} shader compile(s) happened during playback ({} in all); a scene's script created a uniform after load",
                self.runtime_compiles
            );
        }
        if self.end_grace.tick(f64::from(dt))
            && let Some(writer) = &self.writer
        {
            writer.clear();
        }
        if let Some(point) = self.save.tick(f64::from(dt), self.point_to_save())
            && let Some(writer) = &self.writer
        {
            writer.save(point);
        }
    }

    /// Where playback is, with the file it is in.
    fn point_to_save(&self) -> Option<ResumePoint> {
        self.clock.resume_point().map(|point| ResumePoint {
            file: self.file_key,
            ..point
        })
    }

    /// Resizes what the show renders at the full size: the active scene is
    /// the app's, so this is the outgoing scene, the warming one and the
    /// compositor.
    ///
    /// The outgoing and warming scenes keep what they have drawn
    /// (`resize_keeping`): a warm-up exists to build that history (D153)
    /// and the outgoing picture is still on screen in the mix, so a render
    /// scale change must not wipe either to black (D440).
    pub fn resize(&mut self, full: [i32; 2], scale: f32, compositor: &mut Compositor) {
        if let Some(out) = self.outgoing.as_mut()
            && let Err(error) = out.session.player.resize_keeping_at(full, scale)
        {
            log::warn!("playlist: resizing the outgoing scene failed: {error}");
        }
        if let Some(warm) = self.warming.as_mut()
            && let Err(error) = warm
                .session
                .player
                .resize_keeping_at(warm_size(full), scale)
        {
            log::warn!("playlist: resizing the warming scene failed: {error}");
        }
        if let Err(error) = compositor.resize(full) {
            log::warn!("playlist: resizing the compositor failed: {error}");
        }
    }

    // ---- recorded control moves (D1300) ------------------------------------

    /// Where in the active cue playback is.
    fn position(&self) -> Position {
        Position {
            seconds: self.clock.elapsed(),
            beats: self.clock.beats(),
        }
    }

    /// Cue `index` has begun in `session`: its moves are matched to the
    /// scene's controls now, so that no frame has to.
    fn begin_moves(&mut self, index: usize, session: &Session) {
        let [seconds, beats] = self.clock.began_at();
        let moves = moves_of(&self.clock, index);
        self.moves
            .begin(banks(session), moves, Position { seconds, beats });
    }

    /// The live cue's moves, played and recorded.
    pub fn moves(&self) -> &Moves {
        &self.moves
    }

    /// Records the operator's control moves into the cue that is playing,
    /// from here until [`Self::stop_recording`] or the cue's end. Returns
    /// whether a recording is on; without a cue there is nothing to record
    /// into.
    pub fn start_recording(&mut self) -> bool {
        if self.phase == Phase::Ready
            && !self.moves.is_recording()
            && let Some(cue) = self.clock.current_cue()
        {
            let (section, cue) = (cue.resolved.section, cue.resolved.cue);
            self.moves.record(section, cue, self.clock.on_the_beat());
            log::info!("playlist: recording control moves");
        }
        self.moves.is_recording()
    }

    /// Ends the recording, if one is on, and puts it into its cue: the lanes
    /// it has replace the cue's own of the same controls. Nothing that plays
    /// is disturbed, so a crossfade runs on.
    pub fn stop_recording(&mut self) {
        self.keep_recording();
    }

    /// Whether a recording went into the playlist since this was last asked:
    /// an edit to save.
    pub fn take_recorded(&mut self) -> bool {
        std::mem::take(&mut self.recorded)
    }

    /// A recording under way without a scene, for a picture of the pane.
    #[cfg(test)]
    pub(crate) fn pretend_recording(&mut self) {
        self.moves.record(0, 0, true);
    }

    /// Ends the recording, if one is on, and forgets it.
    pub fn discard_recording(&mut self) {
        self.moves.discard();
    }

    fn keep_recording(&mut self) -> Option<Recorded> {
        let made = self.moves.finish()?;
        let index = self.clock.authored(made.section, made.cue);
        let name = index.unwrap_or(made.cue) + 1;
        if made.moves.is_empty() {
            log::info!("playlist: nothing was recorded");
            self.notice = Some(Notice {
                warning: false,
                text: format!("Nothing recorded: no control moved during cue {name}."),
            });
            return None;
        }
        let cue = cue_mut(&mut self.playlist, made.section, made.cue)?;
        put_moves(cue, made.moves.clone());
        let now = cue.moves.clone();
        let lanes = made.moves.lanes();
        log::info!("playlist: recorded {lanes} control(s) into cue {name}");
        self.notice = Some(Notice {
            warning: false,
            text: format!(
                "Recorded {lanes} control{} into cue {name}. Save the playlist to keep it.",
                if lanes == 1 { "" } else { "s" }
            ),
        });
        self.moves.set(now.as_ref());
        if let Some(index) = index {
            self.clock.set_moves(index, now);
        }
        self.rows = view::rows(self.clock.timeline());
        self.rev = fresh_rev();
        self.recorded = true;
        Some(made)
    }

    /// Ends a recording under way because `next` is about to replace the
    /// playlist, and puts it into the same cue there.
    fn record_into(&mut self, next: &mut Playlist) {
        let Some((section, cue, _)) = self.moves.recording() else {
            return;
        };
        let there = ResumePoint {
            section,
            cue,
            ..ResumePoint::default()
        }
        .follow(&self.playlist, next);
        if let Some(made) = self.keep_recording()
            && let Some(cue) = cue_mut(next, there.section, there.cue)
        {
            put_moves(cue, made.moves);
        }
    }

    /// `session`'s control targets as the operator has them, for the resume
    /// file and a lost context: not where the replay is just now (D1307).
    pub fn operators_targets(&self, session: &Session) -> Targets {
        let mut targets = session.control_targets();
        self.moves.operators(&mut targets);
        targets
    }

    /// Targets saved by [`Self::operators_targets`] were put back into the
    /// live scene.
    pub fn targets_restored(&mut self, session: &Session, targets: &Targets) {
        self.moves.restored(banks(session), targets);
    }

    // ---- commands ----------------------------------------------------------

    /// Runs a transport command on the clock. Its effects arrive as events
    /// on the next frame.
    ///
    /// Hold needs a cue that is playing. Pressed while the show compiles,
    /// waits for its anchor or has ended, it would latch a hold nothing
    /// shows (the transport and the remote have no cue to mark `HELD`) and
    /// freeze the first cue the show starts, all night (D436). Releasing a
    /// hold is always allowed.
    pub fn command(&mut self, command: Command) -> bool {
        let holds = match command {
            Command::Hold => true,
            Command::ToggleHold => !self.clock.is_held(),
            Command::Next
            | Command::Previous
            | Command::Unhold
            | Command::Extend(_)
            | Command::RestartCue
            | Command::JumpTo(_)
            | Command::PlayNext(_)
            | Command::SkipSection
            | Command::ToggleBlackout
            | Command::AudioEvent(_) => false,
        };
        if holds && self.clock.current().is_none() {
            log::info!("playlist: hold ignored; no cue is playing yet");
            return false;
        }
        if self.phase == Phase::Compiling && command == Command::ToggleBlackout {
            self.blackout_touched = true;
        }
        let moves = match command {
            Command::Next
            | Command::Previous
            | Command::Hold
            | Command::ToggleHold
            | Command::Extend(_)
            | Command::RestartCue
            | Command::JumpTo(_)
            | Command::SkipSection => true,
            Command::Unhold
            | Command::PlayNext(_)
            | Command::ToggleBlackout
            | Command::AudioEvent(_) => false,
        };
        if moves {
            self.run = None;
        }
        let done = self.clock.apply(command);
        if moves {
            self.ended_by_hand = self.ended();
        }
        done
    }

    /// Whether the clock has nothing left to play.
    pub fn ended(&self) -> bool {
        matches!(self.clock.state(), ClockState::Ended)
    }

    // ---- the file ----------------------------------------------------------

    /// Counts `dt` and, once a second, has the playlist file looked at. Returns
    /// its path when it has been saved and has settled (D158).
    pub fn poll_file(&mut self, dt: f64) -> Option<PathBuf> {
        // Called every output frame: the path is cloned only when the file
        // has changed, not to find out whether it is time to look.
        let source = self.source.as_deref()?;
        let watch = self.watch.as_mut()?;
        let looker = self.looker.as_mut()?;
        if watch.due(dt) {
            looker.ask();
        }
        let found = looker.answer()?;
        watch.check(found).then(|| source.to_path_buf())
    }

    /// Records the file's current version as the one the show has.
    pub fn accept_file(&mut self) {
        if let (Some(source), Some(watch)) = (self.source.as_deref(), self.watch.as_mut()) {
            watch.accept(watch::stamp(source));
        }
    }

    /// Sets the file the playlist is saved to (after a save-as).
    pub fn set_source(&mut self, path: PathBuf) {
        self.base = path
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        self.watch = Some(Watch::new(watch::stamp(&path)));
        self.looker = Some(watch::Looker::start(path.clone()));
        self.file_key = Some(strobe_playlist::file_key(&path));
        self.source = Some(path);
    }

    // ---- ending ------------------------------------------------------------

    /// What a reload after a lost context needs: the playlist, where it was
    /// loaded from and where playback was. For a playlist that has ended that
    /// is the end of its last cue, whose scene was still on the output:
    /// with no position the reload would play the show from the top (D1141).
    pub fn reload_spec(&self) -> (Option<PathBuf>, Playlist, Option<ResumePoint>) {
        (
            self.source.clone(),
            self.playlist.clone(),
            self.clock
                .resume_point()
                .or_else(|| self.clock.last_point())
                .or_else(|| self.pending_point())
                .or(self.ended_at),
        )
    }

    /// Hands the resume thread the active scene's control targets (P-12).
    pub fn save_controls(&self, text: String) {
        if let Some(writer) = &self.writer {
            writer.save_controls(text);
        }
    }

    /// Writes the last position and stops the resume thread. Call with the
    /// context still current, then drop the show: its sessions free their
    /// GL objects when they drop.
    pub fn finish(&mut self) {
        if let Some(writer) = self.writer.take() {
            if !self.ended()
                && let Some(point) = self.point_to_save()
            {
                writer.save(point);
            }
            writer.finish();
        }
        let progress = self.progress();
        log::info!(
            "playlist \"{}\": closed with {} runtime shader compile(s) ({} scene(s) compiled at load)",
            self.playlist.name,
            self.runtime_compiles,
            progress.done - progress.failed.min(progress.done)
        );
    }

    /// The parked-and-active bookkeeping, for tests: scenes the cache holds
    /// parked.
    pub fn parked_count(&self) -> usize {
        (0..self.cache.len())
            .filter_map(|slot| self.cache.scene(slot))
            .filter(|scene| self.cache.is_parked(scene))
            .count()
    }
}

#[cfg(test)]
mod pick_tests {
    use super::pick_slot;

    #[test]
    fn a_scene_blamed_once_compiles_last_but_still_compiles() {
        let pending = [(0, false), (1, true), (2, false)];
        assert_eq!(pick_slot(&pending, false), Some(0), "in order");
        assert_eq!(
            pick_slot(&[(1, true), (2, false)], false),
            Some(2),
            "the deferred one waits for the others"
        );
        assert_eq!(
            pick_slot(&[(1, true)], false),
            Some(1),
            "alone, it is compiled: the show needs it for its cue"
        );
        assert_eq!(
            pick_slot(&[(1, true)], true),
            None,
            "but not while another scene is with the driver"
        );
        assert_eq!(pick_slot(&[], false), None, "nothing pending");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use strobe_playlist::{Cue, Section, WallClockAnchor};

    /// An anchored show over a library with no scenes in it: loading needs
    /// no GL, and the clock is idle as it is while compiling or waiting.
    fn waiting_show() -> Show {
        let mut playlist = Playlist::new("tonight");
        playlist.anchor = WallClockAnchor::from_hm(22, 0);
        let mut section = Section::new("all");
        section.cues.push(Cue::new(SceneRef::Library("red".into())));
        playlist.sections.push(section);
        let library = Library {
            dir: PathBuf::from("no-library"),
            folders: Vec::new(),
            entries: Vec::new(),
        };
        Show::new(None, playlist, &library, None, None)
    }

    #[test]
    fn a_loop_playing_far_from_its_anchor_is_not_made_to_wait_after_a_sleep() {
        // A loop from 22:00, left running: by 11:00 the next anchor is
        // nearer than the last, and a start at that hour would wait (D430).
        let mut playlist = Playlist::new("lobby");
        playlist.anchor = WallClockAnchor::from_hm(22, 0);
        playlist.loop_mode = strobe_playlist::LoopMode::Loop;
        let names = ["sleep-loop-unit-test-a", "sleep-loop-unit-test-b"];
        let mut section = Section::new("all");
        for name in names {
            section.cues.push(Cue::new(SceneRef::Library(name.into())));
        }
        playlist.sections.push(section);
        let library = Library {
            dir: PathBuf::from("no-library"),
            folders: Vec::new(),
            entries: names
                .iter()
                .map(|name| crate::library::Entry::new((*name).to_string(), PathBuf::from(*name)))
                .collect(),
        };
        let mut show = Show::new(None, playlist, &library, None, None);
        show.clock.tick(1.0, &strobe_playlist::BeatInfo::default());
        assert_eq!(show.clock().current(), Some(0), "it is playing");
        // The machine sleeps for ten minutes of the morning.
        show.note_gap(600.0);
        let moved = show.catch_up([2026.0, 9.0, 11.0, 11.0 * 3600.0]);
        assert!(!moved, "there is no place on the schedule to go to");
        assert_eq!(
            show.waiting_for_anchor(),
            None,
            "and a show that is playing is not stopped for eleven hours"
        );
        // One still on its schedule goes back to it, as before.
        show.note_gap(600.0);
        assert!(
            show.catch_up([2026.0, 9.0, 10.0, 22.5 * 3600.0]),
            "half an hour after the anchor it has a place"
        );
    }

    #[test]
    fn hold_before_the_show_starts_is_refused_and_leaves_nothing_latched() {
        let mut show = waiting_show();
        assert_eq!(show.clock().current(), None, "no cue is playing yet");
        assert!(
            !show.command(Command::ToggleHold),
            "the remote's Hold, before the anchor"
        );
        assert!(!show.command(Command::Hold), "the Hold command too");
        assert!(
            !show.clock().is_held(),
            "nothing is held for the first cue to inherit"
        );
        assert!(
            show.command(Command::ToggleBlackout),
            "other commands are untouched"
        );
    }

    #[test]
    fn a_show_compiling_an_edit_is_not_waiting_to_begin() {
        // The staged deck lets go of the output while a show waits (D975).
        let mut show = show_of(&["edited-unit-test-a"]);
        assert!(show.waiting_to_begin(), "its first compile: no picture yet");
        // As it is once a cue has started.
        show.active_scene = Some(SceneRef::Library("edited-unit-test-a".into()));
        show.phase = Phase::Ready;
        let mut edited = show.playlist().clone();
        if let Some(section) = edited.sections.first_mut() {
            section
                .cues
                .push(Cue::new(SceneRef::Library("edited-unit-test-b".into())));
        }
        let library = Library {
            dir: PathBuf::from("no-library"),
            folders: Vec::new(),
            entries: ["edited-unit-test-a", "edited-unit-test-b"]
                .iter()
                .map(|name| crate::library::Entry::new((*name).to_string(), PathBuf::from(*name)))
                .collect(),
        };
        show.replace_playlist(edited, &library);
        assert_eq!(show.phase(), Phase::Compiling, "it compiles the new scene");
        assert!(
            !show.waiting_to_begin(),
            "with its scene still on the output: a staged scene stays over it"
        );
    }

    #[test]
    fn the_playlists_own_notices_say_what_happened() {
        let resumed = resumed_notice("tonight", Some(3), 65.0);
        assert!(!resumed.warning, "a resume is good news");
        assert!(
            resumed.text.contains("cue 4") && resumed.text.contains("tonight"),
            "names the show and the cue: {}",
            resumed.text
        );
        let refused = refused_notice("tonight", "a different playlist");
        assert!(refused.warning, "a refused resume is a warning");
        assert!(
            refused.text.contains("starts at the top"),
            "says where it starts: {}",
            refused.text
        );
        let skipped = skipped_notice(1, Some("red"), "its scene failed to compile");
        assert!(
            skipped.warning && skipped.text.contains("Cue 2") && skipped.text.contains("red"),
            "names the cue and the scene: {}",
            skipped.text
        );
        assert!(
            unplayable_notice("tonight", tally(3, 2, 0, 0)).is_none(),
            "one good scene is a show"
        );
        assert!(
            unplayable_notice("tonight", tally(0, 0, 0, 0)).is_none(),
            "an empty playlist is not a failure"
        );
        let none = unplayable_notice("tonight", tally(3, 3, 0, 0));
        assert!(
            none.is_some_and(|n| n.warning && n.text.contains("Nothing in")),
            "every scene failed"
        );
    }

    fn tally(total: usize, failed: usize, lost_context: usize, hung: usize) -> Tally {
        Tally {
            total,
            failed,
            lost_context,
            hung,
        }
    }

    #[test]
    fn a_scene_set_aside_after_a_lost_context_says_it_compiled_and_is_counted_apart() {
        const ASIDE: &str = "show-set-aside-unit-test-a";
        const HUNG: &str = "show-set-aside-unit-test-b";
        const OTHER: &str = "show-set-aside-unit-test-c";
        strobe_diag::restart::quarantine_after_lost_context(ASIDE);
        strobe_diag::restart::quarantine(HUNG);
        let show = show_of(&[ASIDE, HUNG, OTHER]);
        let aside = show.cue_failure(0).unwrap_or_default();
        assert!(
            aside.contains(ASIDE) && aside.contains("set aside") && aside.contains("lost"),
            "the set-aside cue says what happened: {aside}"
        );
        assert!(
            !aside.contains("hung") && !aside.contains("failed to compile"),
            "and neither blames a hang nor a compile: {aside}"
        );
        assert_eq!(SkipKind::of(aside), SkipKind::LostContext, "classified");
        assert!(!is_compile_failure(aside), "not a compile failure");
        let hung = show.cue_failure(1).unwrap_or_default();
        assert!(
            hung.contains("hung the GPU in an earlier run"),
            "a real hang from an earlier run keeps its wording: {hung}"
        );
        assert_eq!(SkipKind::of(hung), SkipKind::Hung, "classified");
        assert_eq!(
            SkipKind::of("main.glsl:3: unknown identifier"),
            SkipKind::Compile,
            "a compile error stays one"
        );
        assert!(
            SkipKind::LostContext.why().contains("set aside")
                && !SkipKind::LostContext.why().contains("compile"),
            "the cue notice: {}",
            SkipKind::LostContext.why()
        );
        let counted = show.tally();
        assert_eq!(
            (counted.lost_context, counted.hung, counted.failed),
            (1, 1, 0),
            "each reason is counted on its own"
        );
        assert_eq!(counted.compiled(), 1, "the other scene compiled and plays");
    }

    #[test]
    fn a_scene_set_aside_while_it_played_says_it_played_and_not_that_it_was_prepared() {
        const PLAYED: &str = "show-set-aside-playing-unit-test";
        strobe_diag::restart::quarantine_while_playing(PLAYED);
        let show = show_of(&[PLAYED]);
        let reason = show.cue_failure(0).unwrap_or_default();
        assert!(
            reason.contains("while it was playing") && !reason.contains("prepared"),
            "the cue says it was playing: {reason}"
        );
        assert_eq!(
            SkipKind::of(reason),
            SkipKind::LostWhilePlaying,
            "classified"
        );
        assert!(
            SkipKind::LostWhilePlaying
                .why()
                .contains("while it was playing")
                && !SkipKind::LostWhilePlaying.why().contains("prepared"),
            "and the notice: {}",
            SkipKind::LostWhilePlaying.why()
        );
        assert_eq!(
            show.tally().lost_context,
            1,
            "it is counted as set aside after a lost context"
        );
    }

    #[test]
    fn the_summary_counts_a_set_aside_scene_apart_from_a_failed_one() {
        let line = tally(4, 0, 1, 0).summary("tonight", 7);
        assert!(
            line.contains("3 scene(s) compiled")
                && line.contains("0 failed to compile")
                && line.contains("1 set aside after a lost context"),
            "the log line: {line}"
        );
        let all = unplayable_notice("tonight", tally(2, 0, 2, 0)).map(|n| n.text);
        assert!(
            all.as_deref().is_some_and(
                |text| text.contains("set aside") && !text.contains("failed to compile")
            ),
            "every scene set aside is not a compile failure: {all:?}"
        );
        let mixed = unplayable_notice("tonight", tally(3, 1, 1, 1)).map(|n| n.text);
        assert!(
            mixed
                .as_deref()
                .is_some_and(|text| text.contains("1 failed to compile")
                    && text.contains("set aside")
                    && text.contains("hung")),
            "each reason has its count: {mixed:?}"
        );
    }

    #[test]
    fn a_show_held_for_a_changeover_compiles_and_waits() {
        // U-17: the staged show never starts by itself, so the one playing
        // stays on the output until the swap.
        let mut show = waiting_show();
        show.hold_start();
        assert_eq!(show.phase(), Phase::Compiling, "still compiling");
        assert_eq!(
            show.compiled(),
            show.progress().done >= show.progress().total,
            "compiled means every step is done, and does not start it"
        );
        assert_eq!(show.phase(), Phase::Compiling, "asking does not start it");
    }

    /// A show of cues over the named library scenes (their folders need not
    /// exist: nothing is compiled without a context).
    fn show_of(names: &[&str]) -> Show {
        let mut playlist = Playlist::new("tonight");
        let mut section = Section::new("all");
        for name in names {
            section
                .cues
                .push(Cue::new(SceneRef::Library((*name).to_string())));
        }
        playlist.sections.push(section);
        let library = Library {
            dir: PathBuf::from("no-library"),
            folders: Vec::new(),
            entries: names
                .iter()
                .map(|name| crate::library::Entry::new((*name).to_string(), PathBuf::from(*name)))
                .collect(),
        };
        Show::new(None, playlist, &library, None, None)
    }

    #[test]
    fn a_scene_left_out_for_the_run_has_its_cue_skipped_without_blaming_it() {
        const OUT: &str = "show-left-out-unit-test-a";
        const OTHER: &str = "show-left-out-unit-test-b";
        strobe_diag::restart::leave_out(OUT);
        let show = show_of(&[OUT, OTHER]);
        let reason = show.cue_failure(0).unwrap_or_default();
        assert!(
            reason.contains(OUT) && reason.contains("without blame"),
            "the cue says why: {reason}"
        );
        assert!(
            !reason.contains("compile") && !reason.contains("hung") && !reason.contains("failed"),
            "and does not blame the scene or its compile: {reason}"
        );
        assert!(
            is_left_out_reason(reason),
            "the UI can tell it from a failed scene"
        );
        assert!(
            !is_left_out_reason("main.glsl:3: unknown identifier"),
            "and a real failure is not mistaken for it"
        );
        assert_eq!(show.cue_failure(1), None, "the other cue is untouched");
        assert!(
            !strobe_diag::restart::is_quarantined(OUT),
            "it is not quarantined"
        );
    }

    #[test]
    fn a_held_show_whose_precompile_ended_counts_as_compiled_with_scenes_left() {
        let mut show = show_of(&["show-ended-unit-test-a", "show-ended-unit-test-b"]);
        show.hold_start();
        assert!(!show.compiled(), "two scenes are waiting");
        assert!(!show.precompile_ended(), "not ended yet");
        show.end_precompile();
        show.end_precompile();
        assert!(show.precompile_ended(), "ended");
        assert!(
            show.compiled(),
            "it can take over with what it has, and loads the rest when due"
        );
        assert_eq!(show.phase(), Phase::Compiling, "asking does not start it");
        assert!(show.take_on_demand().is_empty(), "nothing loaded yet");
    }

    #[test]
    fn two_shows_never_share_a_row_revision() {
        // The LIST pane's cue card keys its draft on (cue, revision). Every
        // show used to start at the same revision, so a playlist opened over
        // another matched the old card and Set wrote the old cue's values.
        let first = waiting_show();
        let second = waiting_show();
        assert_ne!(
            first.rev(),
            second.rev(),
            "a new playlist's rows are never mistaken for the last one's"
        );
    }

    #[test]
    fn warm_up_renders_half_of_each_edge_but_never_below_the_floor() {
        assert_eq!(
            warm_size([1920, 1080]),
            [960, 540],
            "a quarter of the pixels"
        );
        assert_eq!(warm_size([1280, 720]), [640, 360], "720p");
        assert_eq!(warm_size([20, 20]), [16, 16], "the floor");
        assert_eq!(warm_size([8, 8]), [8, 8], "never larger than the full size");
    }
}
