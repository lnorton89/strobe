// ============================================================================
// Module:       strobe_app::app
// Description:  The winit application: creates the two windows on one GL
//               context, paces the frame loop, carries out UI actions, and
//               rebuilds the context when it is lost.
//
// Dependencies: winit (event loop); strobe-gfx (WindowedContext);
//               crate::{ui, session, library, console, stats, screenshot,
//               recovery, fault}
// ============================================================================

//! The application.
//!
//! ## Frame loop
//!
//! `about_to_wait` decides what is due and either requests a redraw or does
//! the work itself; drawing happens one window at a time, with the shared
//! context made current on that window's surface first.
//!
//! - **The scene frame** (audio, control tick, `ScenePlayer::render`, the GPU
//!   timer, adaptive scale) runs on `next_output`'s schedule whether or not
//!   the output window can be seen (D96). The output window **starts hidden**
//!   (`--show-output` shows it), and a hidden window may never get a
//!   `RedrawRequested`, so the schedule decides who drives the frame:
//!   - *shown*: a redraw is requested up to [`OUTPUT_PERIOD`] apart (a
//!     144 Hz cap that only matters where vsync is not working). The redraw
//!     runs the scene frame on the output surface, then `present` (the
//!     letterboxed blit) and the swap. Vsync is on, so the swap paces this
//!     loop to the display.
//!   - *hidden*: `about_to_wait` runs the scene frame itself, on the
//!     control window's surface, one refresh period of the output monitor
//!     apart (60 Hz if unknown). There is no present and no swap, so no
//!     vsync pacing, and a frame is skipped while the GPU timer ring is
//!     full (`Performance::backlogged`) so the queue cannot grow.
//! - **Control window**, [`CONTROL_PERIOD`] apart (30 Hz): the preview
//!   texture, one egui pass, paint, swap. It has vsync off so two vsynced
//!   swaps cannot halve the output rate. The throttle matters on an old
//!   laptop, where egui's tessellation and the extra swap are a real cost
//!   and 30 Hz is plenty for sliders. While the fullscreen output covers
//!   it, it redraws at 2 Hz instead (`update_covered`, TORNADO T10), and a
//!   frame Windows did not paint is not swapped (`presents_control`, D508).
//!   While it shows another Strobe's window (the desktop viewer) it redraws
//!   for a new image, a change of stage or the person's input, and every
//!   [`VIEWER_PERIOD`] otherwise (D302). The frame normally runs on the control window's `RedrawRequested`,
//!   which winit delivers on Windows only from a `WM_PAINT`. Windows makes
//!   that message for the topmost dirty window first, so an output above
//!   the control window that is dirty again every pass takes every paint.
//!   When a request has gone unanswered for `stats::PAINT_PATIENCE`,
//!   `about_to_wait` runs the control frame itself, at the unseen rate,
//!   until a paint answers promptly again ([`ControlDrive`], D290). Actions,
//!   the remote passes, the desktop capture and the playlist compile all
//!   live in that frame, so a show with nobody at the console needs it.
//!   While the window is minimised the frame draws nothing and runs only
//!   those parts that do not draw (`control_chores`, D314), and so do the
//!   loop-driven frames of a window covered by the fullscreen output, but
//!   for a full draw every `COVERED_HEARTBEAT` (D315).
//! - **A perf line** is logged once a minute (`stats::PerfWindow`): frame
//!   rate, late frames, the worst gap, GPU time, the render scale and the
//!   control window's redraw cost, so a soak's log alone says where frames
//!   went.
//!
//! The scene is never rendered inside the control window's redraw, so a slow
//! control window cannot slow the show down. The control window's preview
//! paints the scene's output texture, so it works with the output hidden.
//!
//! ## GL state between the scene and egui
//!
//! egui changes blending, scissor, program, vertex array and texture
//! bindings. The player sets everything it needs at the start of each
//! `render`, and `present` is preceded by `plain_state`, so neither
//! depends on what egui left behind.
//!
//! ## Render resolution
//!
//! The target is the output window's size times the render scale. Window
//! resizes are applied once the size has been steady for
//! [`RESIZE_SETTLE`] (a resize reallocates every target and restarts
//! feedback scenes from black, which dragging a window edge must not do
//! sixty times a second). A render-scale change is applied immediately.
//!
//! ## Context loss (D66)
//!
//! A failed `make_current` or swap is not the end of the show. Each one is
//! an [`Event`] for the [`Recovery`] policy, which says retry, rebuild,
//! fail over to ANGLE or give up (see [`crate::recovery`] for the rules).
//! A rebuild is carried out in [`Running::recover`], from [`App::settle`],
//! where the `ActiveEventLoop` is at hand:
//!
//! 1. the old `Gl` is marked lost, so nothing calls into it again;
//! 2. the session, timers, egui and **both windows** and the context are
//!    dropped, in that order. The windows go too: WGL sets a window's pixel
//!    format once, so a window that has had a context cannot be given
//!    another safely;
//! 3. a new context and two new windows are built on the chosen backend;
//! 4. the output's monitor, fullscreen and shown/hidden state and the
//!    control window's maximized state come back, the render scale carries over, and the
//!    scene that was playing is reloaded at its clock with its controls.
//!
//! The reset status is queried only after a failed swap (the context is
//! current then) and at most once a second as a health check, never every
//! frame, and never after a failed `make_current` (the context may not be
//! current, and a GL call without one can fault in the driver).
//! A GPU that stops without a call failing or the driver reporting it is
//! noticed by [`Running::watch_gpu`], once a turn of the event loop and not
//! once a frame ([`crate::gpuwatch`], D1170).
//!
//! `STROBE_FAULT` ([`crate::fault`]) injects a loss to test all of this.
//!
//! ## Shutdown order
//!
//! GL objects must be released while the context is current and before
//! the windows and display they came from, so [`Running`] keeps them in a
//! [`Stack`] that declares its fields in that order and [`Stack::release`]
//! frees the scene and the egui painter explicitly first. A lost context
//! skips the explicit frees: the driver reclaims them.

use crate::arriving::{Arrival, Arriving};
use crate::audio::AudioInput;
use crate::behind::{self, Behind};
use crate::cli::{AudioArg, Cli};
use crate::colour_palettes::{Act, Palettes};
use crate::commands::{self, Bindings, CommandId, Focus};
use crate::console::Console;
use crate::editor;
use crate::fade;
use crate::failures;
use crate::fault::{self, Faults};
use crate::generate;
use crate::gldebug;
use crate::gpuwatch::{Ask, GpuWatch, Look, Verdict};
use crate::import::{self, Input, Outcome};
use crate::intake;
use crate::lan::{self, Lan, Situation};
use crate::library::{Health, Library, Listed, Synesthesia};
use crate::localtime::LocalDate;
use crate::mouse::{Button, MouseTracker};
use crate::onair::{OnAir, Told, recovered_text};
use crate::outwindow::{Change, OutWindow};
use crate::pause::{self, Pause};
use crate::perf::{self, Performance};
use crate::placement::{self, Arrange, MONITOR_INSET, Place, Screen, Seen};
use crate::prefs::OnTop;
use crate::prerender::FirstTime;
use crate::prerender::{self, Prerender, Stamp};
use crate::recovery::{
    Blame, Decision, Event, Job, OnAirBlame, Preparing, Rebuild, Recovery, Surface,
};
use crate::remote::{Overrides, Remote};
use crate::screenshot::{Screenshot, Target};
use crate::session::{self, Session};
use crate::show::{self, Env, Phase, Show, Step};
use crate::snapshot;
use crate::song::SongWatch;
use crate::stats::{
    ControlDrive, ControlPacer, ControlStep, ControlTimes, FinishMode, FrameStats, OUTPUT_PATIENCE,
    PaceChange, PerfWindow, SampleFacts, SwapPolicy,
};
use crate::thumbnails;
use crate::ui::UserEvent;
use crate::ui::control_undo;
use crate::ui::widgets::Tone;
use crate::ui::{
    Action, CueTransport, EditorPanel, FailurePanel, GeneratePanel, ImportPanel, LanPanel,
    ListenerPanel, MapUi, MediaFrom, MediaPanel, Model, NoticePanel, Offer, PerfPanel,
    PlaylistPanel, PlaylistUi, Preview, RemotePanel, ScenePreview, ShellState, TransportPanel,
    UiHost, UiState, shell,
};
use crate::workspace::Pane;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use strobe_diag::context;
use strobe_diag::failure::{self, Failure, Subsystem};
use strobe_gfx::gl::FirstDraw;
use strobe_gfx::slices::SliceTimer;
use strobe_gfx::{
    Backend, Blend, Compositor, GlChoice, GpuTimer, MediaRequest, Post, SwapWindow, TestCard,
    WindowedContext,
};
use strobe_io::{Banks, Output};
use strobe_playlist::{Command, Playlist, ResumePoint};
use strobe_remote::RemoteCommand;
use strobe_remote::bridge::{Answer, Order};
use strobe_scene::meta::MetaValues;
use strobe_scene::palette::{self, Crossing};
use strobe_shadertoy::listener::{Listener, ListenerConfig, Token};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowAttributes, WindowId, WindowLevel};

/// The longest the first frame of a scene waits for the GPU to finish what
/// was prepared before it, so that a hang in its draw is not blamed on those
/// (D1125). A GPU that is not done by then is really still at work.
const SETTLE_LIMIT: Duration = Duration::from_millis(4);

/// The longest the first cue of a show is held back for what was prepared
/// before it to settle (D1125). A scene still in the queue after that is
/// really in flight, and the playing scene is counted with it.
const SETTLE_HOLD: Duration = Duration::from_secs(5);

/// How long a prepared scene's fence may stay pending before the hold says
/// so: a 1x1 prime that long is not slow, it is stuck (D1125).
const SETTLE_WARN: Duration = Duration::from_millis(500);

/// Minimum time between output frames: a 144 Hz cap.
const OUTPUT_PERIOD: Duration = Duration::from_micros(6_944);
/// Time between control-window repaints: 30 Hz.
const CONTROL_PERIOD: Duration = Duration::from_millis(33);

/// How often the control window redraws while the fullscreen output covers
/// it (see [`Running::update_covered`]): enough to keep its state moving,
/// too seldom for its swap to cost the show a vertical blank.
const COVERED_PERIOD: Duration = Duration::from_millis(500);

/// How often a control window that is both covered by the fullscreen output
/// and starved of paints (D290) is still drawn in full (D315): its other
/// loop-driven frames only run `control_chores`. Often enough that egui's
/// state, and the picture shown the moment the output stops covering it,
/// are never more than five seconds old; a tenth of D290's 2 Hz, each of
/// which takes the shared context and on the mini PC cost the show
/// refreshes (M18: 4.2% missed covered and driven, 1.2% minimised).
const COVERED_HEARTBEAT: Duration = Duration::from_secs(5);
/// How often the control window redraws while it shows another Strobe's
/// window (the desktop viewer) and nothing has changed: enough for its
/// waiting card's clock. A new image from the host, a change of stage and
/// the person's input each bring the next redraw forward, to at most
/// [`CONTROL_PERIOD`] after the last (D302).
const VIEWER_PERIOD: Duration = Duration::from_millis(500);
/// How long a window size must hold still before the scene is resized.
const RESIZE_SETTLE: Duration = Duration::from_millis(150);
/// How often the monitor list is re-read.
const MONITOR_REFRESH: Duration = Duration::from_secs(2);
/// The frame step in screenshot mode, so captures are reproducible.
const SCREENSHOT_DT: f32 = 1.0 / 60.0;
/// Scene time at the first screenshot frame, so scenes are not at t = 0.
const SCREENSHOT_START: f32 = 2.0;
/// Seconds the extend command adds to a cue.
const EXTEND_SECONDS: f64 = 30.0;
/// What a `STROBE_FAULT` loss makes every `make_current` say.
const INJECTED_LOSS: &str =
    "make current: injected fault (STROBE_FAULT lose-context): the context is lost";

/// Whether a control frame swaps its back buffer (D508). Not when the
/// fullscreen output covers the window and Windows sent no paint for the
/// frame (D290): nobody can see the result, and on the mini PC's Vega 3 that
/// swap blocked 44-50 ms, about three output refreshes. A desktop lease
/// drives those frames at 5 Hz, which took the show from 58 fps to 25
/// (M31). Everything else in the frame still runs, the desktop capture
/// included: it reads the back buffer before the swap. A frame Windows
/// painted swaps, covered or not, since a paint says some of the window
/// may be on screen; uncovering redraws at once (`update_covered`).
fn presents_control(covered: bool, unpainted: bool) -> bool {
    !(covered && unpainted)
}

/// The application, before and after its windows exist.
pub struct App {
    cli: Cli,
    library: Option<Library>,
    scan_error: Option<String>,
    running: Option<Running>,
    failure: Option<String>,
    /// Whether the failure is a graphics context that was lost and could not
    /// be brought back, which a new process may do better (D1170).
    beyond_recovery: bool,
    /// Whether the windows ever opened, so a later failure is reported as
    /// the app stopping rather than as a failed start.
    started: bool,
    /// The event loop's mailbox, for the accessibility layer's events
    /// (U-10).
    proxy: EventLoopProxy<UserEvent>,
    /// Turns the loop while Windows holds it (D1350).
    pulse: Option<crate::pulse::Pulse>,
}

impl App {
    /// An app that will open its windows when the event loop resumes.
    pub fn new(
        cli: Cli,
        library: Library,
        scan_error: Option<String>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        Self {
            proxy,
            pulse: None,
            cli,
            library: Some(library),
            scan_error,
            running: None,
            failure: None,
            beyond_recovery: false,
            started: false,
        }
    }

    /// Why the app stopped early, if it did.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Whether the app stopped because a lost graphics context could not be
    /// rebuilt in this process.
    pub fn beyond_recovery(&self) -> bool {
        self.beyond_recovery
    }

    /// Whether the windows opened before any failure.
    pub fn started(&self) -> bool {
        self.started
    }

    /// Stops the loop if the running app asked to or failed, and carries
    /// out a context rebuild it asked for. Runs after every event, so a
    /// rebuild decided during a redraw happens before the next one.
    fn settle(&mut self, event_loop: &ActiveEventLoop) {
        let Some(running) = self.running.as_mut() else {
            return;
        };
        if let Some(failure) = running.failure.take() {
            self.beyond_recovery = running.beyond_recovery;
            if self.beyond_recovery {
                // Closing can hang in the driver too: the watchdog then
                // knows what it is looking at (D1170).
                strobe_diag::stall::enter(strobe_diag::stall::Phase::Recovery);
            }
            self.failure = Some(failure);
            event_loop.exit();
        } else if let Some(rebuild) = running.rebuild.take() {
            let Some(running) = self.running.take() else {
                return;
            };
            match running.recover(event_loop, rebuild) {
                Ok(running) => self.running = Some(running),
                Err(message) => {
                    self.beyond_recovery = true;
                    self.failure = Some(message);
                    event_loop.exit();
                }
            }
        } else if running.finished() {
            event_loop.exit();
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_some() || self.failure.is_some() {
            return;
        }
        let library = self.library.take().unwrap_or_default();
        match Running::new(
            event_loop,
            &self.cli,
            library,
            self.scan_error.take(),
            self.proxy.clone(),
        ) {
            Ok(mut running) => {
                running.apply_levels();
                running.place_output(event_loop, &self.cli);
                self.running = Some(running);
                self.started = true;
                let proxy = self.proxy.clone();
                self.pulse =
                    crate::pulse::Pulse::start(move || proxy.send_event(UserEvent::Turn).is_ok());
            }
            Err(message) => {
                self.failure = Some(message);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(running) = self.running.as_mut() {
            running.window_event(event_loop, id, event);
        }
        self.settle(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Access(event) => {
                if let Some(running) = self.running.as_mut() {
                    running.access_event(event);
                }
            }
            UserEvent::Turn => self.turn(event_loop, true),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.turn(event_loop, false);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.pulse = None;
        if let Some(running) = self.running.take() {
            running.shutdown();
        }
        // A preset saved a moment before quitting is on the disk (D1213).
        crate::preset_writer::settle();
    }
}

impl App {
    /// One turn of the frame loop: asks for what is due and says when to be
    /// woken. `held` when Windows holds the loop and [`crate::pulse`] asked.
    fn turn(&mut self, event_loop: &ActiveEventLoop, held: bool) {
        // The frame loop is alive: one counter bump for the stall watchdog
        // (R-13).
        strobe_diag::stall::beat(strobe_diag::stall::Phase::Housekeeping);
        if strobe_diag::session_end::requested() {
            // Windows waits a few seconds for the exit, and then does not.
            event_loop.exit();
            return;
        }
        if let Some(running) = self.running.as_mut() {
            let wake = running.schedule(event_loop);
            event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
            if let Some(pulse) = &self.pulse {
                pulse.back_at(wake, held);
            }
        }
        self.settle(event_loop);
    }
}

/// Where the two windows go, and how they start.
#[derive(Debug, Clone)]
struct Layout {
    output: WindowAttributes,
    control: WindowAttributes,
    /// The output's fullscreen state, applied after the window exists.
    fullscreen: Option<Fullscreen>,
}

impl Layout {
    /// The layout of a fresh launch. The output window is created hidden
    /// unless `show_output`: it must exist either way, because the shared GL
    /// context is made on it.
    ///
    /// `custom_title_bar` opens the control window undecorated, because the
    /// UI draws its own title bar (D132). `window_size` (`--window-size`)
    /// opens it at exactly that size and *not* maximized, which is what makes
    /// a screenshot reproducible.
    fn initial(
        show_output: bool,
        custom_title_bar: bool,
        window_size: Option<(u32, u32)>,
        maximised: bool,
    ) -> Self {
        let control = crate::brand::with_icons(Window::default_attributes())
            .with_title("Strobe")
            // Hidden until the egui host has made its AccessKit adapter,
            // which must see the window before it is first shown (U-10).
            .with_visible(false)
            .with_decorations(!custom_title_bar)
            // Half of a 1366-point screen, or of a 1920-pixel one at 150%,
            // is narrower than the 720 this was: a window snapped to one
            // half lay over the other (D1368).
            .with_min_inner_size(LogicalSize::new(640.0, 480.0));
        let control = match window_size {
            Some((width, height)) => {
                control.with_inner_size(LogicalSize::new(f64::from(width), f64::from(height)))
            }
            // Maximized on every launch (D65), unless the operator turned
            // that off (D1367): the control surface is the operator's
            // workspace. The size is what an un-maximized
            // window (or a window system with no concept of maximizing, such
            // as bare Xvfb) falls back to.
            None => control
                .with_inner_size(LogicalSize::new(1360.0, 820.0))
                .with_maximized(maximised),
        };
        Self {
            output: crate::brand::with_icons(Window::default_attributes())
                .with_title("Strobe Output")
                .with_visible(show_output)
                .with_inner_size(LogicalSize::new(960.0, 540.0)),
            control,
            fullscreen: None,
        }
    }

    /// The layout the live windows were last up in, so a rebuilt pair can be
    /// put back where the operator left them (D1295). `output_visible` is
    /// whether the output window is shown, which the window system may not
    /// report. A fullscreen output opens at the place it had as a window: it
    /// goes back there from fullscreen, and fullscreen "where it is" is then
    /// the same monitor.
    fn again(
        fullscreen: Option<Fullscreen>,
        output_visible: bool,
        custom_title_bar: bool,
        [output, control]: [Place; 2],
        screens: &[Screen],
    ) -> Self {
        let mut layout = Self::initial(output_visible, custom_title_bar, None, true);
        if let Some(opening) = output.opening(screens) {
            layout.output = open_at(layout.output, opening);
        }
        if let Some(opening) = control.opening(screens) {
            layout.control = open_at(layout.control, opening);
        }
        layout.fullscreen = fullscreen;
        layout
    }
}

/// `window` opening as `opening` says.
fn open_at(window: WindowAttributes, opening: placement::Opening) -> WindowAttributes {
    let mut window = window.with_maximized(opening.maximized);
    if let Some(size) = opening.size {
        window = window.with_inner_size(size);
    }
    if let Some([x, y]) = opening.position {
        window = window.with_position(PhysicalPosition::new(x, y));
    }
    window
}

/// Where `window` is now, for [`Place`].
fn seen(window: &Window) -> Seen {
    Seen {
        size: window.inner_size().into(),
        scale: window.scale_factor(),
        position: window.outer_position().ok().map(Into::into),
        monitor: window
            .current_monitor()
            .map(|monitor| monitor.position().into()),
        maximized: window.is_maximized(),
        minimised: window.is_minimized() == Some(true),
    }
}

/// Puts `window` in `slot`, its frame and all (D1368).
fn put(window: &Window, slot: Screen) {
    let fit = placement::fit(
        slot,
        window.outer_size().into(),
        window.inner_size().into(),
        cfg!(windows),
    );
    let _applied = window.request_inner_size(PhysicalSize::new(fit.size[0], fit.size[1]));
    window.set_outer_position(PhysicalPosition::new(fit.position[0], fit.position[1]));
}

/// Makes `window` fullscreen on `monitor`, or where it is when that is `None`
/// or has gone since the monitors were listed (D1295).
fn go_fullscreen(window: &Window, monitor: Option<MonitorHandle>) {
    let monitor = placement::still_there(monitor, window.available_monitors());
    window.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
}

/// The performance settings a context starts with.
#[derive(Debug, Clone, Copy)]
struct PerfStart {
    /// The render-scale ceiling.
    max: f32,
    /// Whether adaptive resolution is on.
    adaptive: bool,
}

/// Everything that is bound to one GL context: the scene, the timers, egui,
/// the two windows and the context itself.
///
/// Field order is drop order for the GL-owning fields: scene, timers, egui,
/// the windows, and last the context and display they share. A rebuild
/// replaces the whole stack; [`Stack::release`] takes one down.
struct Stack {
    /// The scene a hand load is fading out (U-18): it keeps rendering until
    /// the change is done. Owns GL objects, so it sits before the context.
    hand_fade: Option<HandFade>,
    session: Option<Session>,
    /// The browser's preview: a second, small player for a scene that is
    /// not live. Owns GL objects, so it sits before the context.
    preview: Option<Session>,
    /// The scene being built for the preview (D1178). Owns GL objects, so it
    /// sits before the context.
    preview_loading: Option<PreviewLoading>,
    /// How the preview is drawn without holding up the show, and which
    /// session that was measured on (D1177).
    preview_steps: Option<(u64, Behind)>,
    /// The library scene the driver is compiling for the prerender (D859).
    /// Owns GL objects, so it sits before the context.
    prerendering: Option<Prerendering>,
    /// The library's prerendered scenes, parked at 1x1 (D542). Their GL
    /// objects die with the context, so they sit before it.
    prerendered: Prerender<Session>,
    /// The scene being rendered for its thumbnail (D547). Owns GL objects,
    /// so it sits before the context.
    thumbnail: Option<Rendering>,
    /// The scene whose shaders the driver is compiling for its thumbnail
    /// (G-15), with its name. Owns GL objects, so it sits before the
    /// context.
    thumbnail_loading: Option<ThumbnailLoading>,
    /// Scenes built for theirs that wait for their first draw. They own GL
    /// objects too.
    thumbnails_settling: Vec<Settling>,
    /// Scenes no longer wanted whose programs the driver may still be at, and
    /// until when they are kept (D1178).
    resting: Vec<(Session, Instant)>,
    /// Loads and previews given up while the driver was at their programs
    /// (D1183).
    given_up: Vec<GivenUp>,
    /// Pictures the GPU is copying for the library (D1177). They own GL
    /// objects, so they sit before the context.
    shots: Vec<snapshot::Shot>,
    /// The playlist being played, if one is loaded. Its parked scenes own GL
    /// objects, so it sits before the context in drop order (D151).
    show: Option<Show>,
    /// A playlist compiling behind the one that is playing (U-17). Its scenes
    /// are the context's too, so it sits before it and goes with it (D1142).
    incoming: Option<Incoming>,
    /// The transition mixer, compiled once when the context opens (D154).
    compositor: Compositor,
    /// The staged deck's own mixer, for a fader over a running playlist
    /// (U-33, D975): the show's compositor holds the show's picture, so the
    /// deck's mix of that picture and the staged scene is drawn into this
    /// one. Made when a scene is staged over a show (not at the first fader move,
    /// so that move compiles nothing) and kept, shrunk while the fader is at
    /// 0; its program compiles once and nothing is made per frame.
    deck_mix: Option<Compositor>,
    /// This frame's output picture is in `deck_mix`, not `compositor`.
    deck_over: bool,
    /// The output post stage (the meta controls), compiled once when the
    /// context opens and idle unless a value is off neutral (D180).
    post: Post,
    /// The projector test card (M-11), made the first time it is asked for
    /// and kept; it is bound to this context.
    test_card: Option<TestCard>,
    /// The stage that dims the output window for a blackout fade (U-18):
    /// a second post stage, so the preview and the shared pictures, which
    /// read `post`'s target, are not dimmed with it.
    fade_post: Post,
    /// The share stage and the Spout sender (D573): bound to this context,
    /// so they sit before it and go with it.
    share: crate::output::GpuShare,
    /// The experimental VR output's program and session (D760): bound to
    /// this context, so they sit before it and go with it.
    #[cfg(feature = "vr")]
    vr: crate::vr::VrGpu,
    /// Owns GL timer queries, so it sits before the context in drop order.
    perf: Performance,
    ui: UiHost,
    control: SwapWindow,
    output: SwapWindow,
    gfx: WindowedContext,
}

impl Stack {
    /// Opens a context on `choice` with its two windows: the output window
    /// first (the context is made on it), then the control window, vsync,
    /// driver debug output, the session-context facts, egui and the GPU
    /// timer. The scene is loaded afterwards by the caller.
    fn open(
        event_loop: &ActiveEventLoop,
        choice: GlChoice,
        layout: &Layout,
        start: PerfStart,
        palette: &crate::palette::Palette,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<Self, String> {
        let opening = Instant::now();
        let (mut gfx, output) = WindowedContext::open(event_loop, choice, &layout.output)
            .map_err(|e| format!("Could not start OpenGL.\n{e}"))?;
        let context_made = opening.elapsed();
        // Before the Gl is shared with a second window or egui; see
        // `strobe_gfx::gl::debug`.
        gldebug::enable(gfx.gl_mut());
        record_gl_facts(&gfx);
        fault::withhold_completion(gfx.gl());
        enable_program_cache(&gfx);
        start_link_helper(&gfx);
        let control = gfx
            .add_window(event_loop, layout.control.clone())
            .map_err(|e| format!("Could not open the control window: {e}"))?;
        // Output waits for vertical blank; control must not, or two vsynced
        // swaps in one loop would halve the frame rate.
        let vsync = match gfx.set_vsync(&output, true) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("output vsync: {e}");
                false
            }
        };
        if let Err(e) = gfx.set_vsync(&control, false) {
            log::warn!("control vsync: {e}");
        }
        gfx.make_current(&control)?;
        // egui's painter checks the error flag before it builds anything,
        // and a fresh context can carry one it did not cause: on the T480
        // the native-to-ANGLE fail-over left GL_INVALID_OPERATION behind.
        // Drain it here, once per context, never in the frame loop.
        drain_gl_errors(gfx.gl());
        // The one place the transition program is compiled: a show never
        // compiles it again.
        let compositor = Compositor::new(gfx.gl(), gfx.caps(), [16, 16])
            .map_err(|e| format!("Could not start the transition compositor.\n{e}"))?;
        let post = Post::new(gfx.gl(), gfx.caps(), [16, 16])
            .map_err(|e| format!("Could not start the output post stage.\n{e}"))?;
        let fade_post = Post::new(gfx.gl(), gfx.caps(), [16, 16])
            .map_err(|e| format!("Could not start the blackout fade stage.\n{e}"))?;
        let stages_made = opening.elapsed();
        let ui = UiHost::new(
            event_loop,
            control.window(),
            proxy.clone(),
            gfx.gl(),
            palette,
        )?;
        let ui_made = opening.elapsed();
        // Shown only now: AccessKit's adapter has to see the window first.
        control.window().set_visible(true);
        let control_visible = opening.elapsed();
        if let Some(note) = slow_show_note(control_visible.saturating_sub(ui_made)) {
            log::warn!("{note}");
        }
        match layout.fullscreen.clone() {
            Some(Fullscreen::Borderless(monitor)) => go_fullscreen(output.window(), monitor),
            // Strobe asks for no other kind.
            Some(Fullscreen::Exclusive(_)) | None => {}
        }

        let windows_shown = opening.elapsed();
        let refresh = output
            .window()
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz());
        let mut perf = Performance::new(
            GpuTimer::new(gfx.gl(), gfx.caps()),
            start.max,
            start.adaptive,
            perf::budget_for(refresh),
        );
        // Missed refreshes lower the scale too, where there are refreshes
        // to miss (D314).
        perf.set_vsync(vsync);
        perf.set_refresh(refresh);
        // Where a context's opening goes, so a slow one (the T480 after a
        // hang: 470 ms between the fonts and the timer) can be told by the
        // log and not guessed at (D1125).
        log::info!(
            "opening the context took {} ms: {} ms the context and output window, {} ms the \
             control window, vsync and the transition and post stages, {} ms egui, {} ms showing \
             the control window, {} ms the output's fullscreen, {} ms the GPU timer",
            opening.elapsed().as_millis(),
            context_made.as_millis(),
            stages_made.saturating_sub(context_made).as_millis(),
            ui_made.saturating_sub(stages_made).as_millis(),
            control_visible.saturating_sub(ui_made).as_millis(),
            windows_shown.saturating_sub(control_visible).as_millis(),
            opening.elapsed().saturating_sub(windows_shown).as_millis(),
        );
        log::info!(
            "GPU timing {}; frame budget {:.2} ms ({}); adaptive resolution {}",
            if perf.has_timer() {
                "available"
            } else {
                "unavailable"
            },
            perf.budget_ms(),
            refresh.map_or_else(
                || "monitor refresh rate unknown, assuming 60 Hz".to_string(),
                |mhz| format!("{:.1} Hz", mhz as f32 / 1000.0)
            ),
            if perf.adapting() { "on" } else { "off" },
        );
        Ok(Self {
            hand_fade: None,
            session: None,
            preview: None,
            prerendering: None,
            prerendered: Prerender::default(),
            thumbnail: None,
            thumbnail_loading: None,
            thumbnails_settling: Vec::new(),
            resting: Vec::new(),
            given_up: Vec::new(),
            shots: Vec::new(),
            preview_steps: None,
            preview_loading: None,
            show: None,
            incoming: None,
            compositor,
            deck_mix: None,
            deck_over: false,
            post,
            test_card: None,
            fade_post,
            share: crate::output::GpuShare::default(),
            #[cfg(feature = "vr")]
            vr: crate::vr::VrGpu::default(),
            perf,
            ui,
            control,
            output,
            gfx,
        })
    }

    /// The previewed scene, while it is being drawn.
    fn previewing(&self, now: Instant) -> Option<&Session> {
        let (_, steps) = self.preview_steps.as_ref()?;
        self.preview.as_ref().filter(|_| steps.drawn_lately(now))
    }

    /// One line naming the backend, renderer and driver version.
    fn summary(&self) -> String {
        let info = &self.gfx.caps().info;
        format!(
            "{} | {} | {}",
            self.gfx.backend(),
            info.renderer,
            info.version
        )
    }

    /// Takes the stack down in dependency order. With a live context the
    /// scene, timers and egui painter free their GL objects first. With a
    /// lost one (or one that will not become current) the `Gl` is marked
    /// lost and nothing calls into it: the driver reclaims a destroyed
    /// context's objects, and a delete against a dead one can fault.
    fn release(self) {
        let Self {
            hand_fade,
            session,
            preview,
            prerendering,
            prerendered,
            thumbnail,
            thumbnail_loading,
            thumbnails_settling,
            resting,
            given_up,
            shots,
            preview_steps,
            preview_loading,
            show,
            incoming,
            compositor,
            deck_mix,
            deck_over: _,
            post,
            test_card,
            fade_post,
            share,
            #[cfg(feature = "vr")]
            vr,
            mut perf,
            mut ui,
            control,
            output,
            gfx,
        } = self;
        let releasing = Instant::now();
        if !gfx.gl().is_lost() && gfx.make_current(&control).is_err() {
            gfx.gl().mark_lost();
        }
        // The resume point is flushed and the thread joined in either case;
        // neither touches GL.
        let show = show.map(|mut show| {
            show.finish();
            show
        });
        let show_finished = releasing.elapsed();
        if gfx.gl().is_lost() {
            drop(show);
            drop(incoming);
            drop(hand_fade);
            drop(session);
            drop(preview);
            drop(prerendering);
            drop(prerendered);
            drop(thumbnail);
            drop(thumbnail_loading);
            drop(thumbnails_settling);
            drop(resting);
            drop(given_up);
            drop(shots);
            drop(preview_steps);
            drop(preview_loading);
            drop(compositor);
            drop(deck_mix);
            drop(post);
            drop(test_card);
            drop(fade_post);
            share.abandon();
            #[cfg(feature = "vr")]
            vr.abandon();
            drop(perf);
            ui.abandon();
        } else {
            drop(show);
            drop(incoming);
            drop(hand_fade);
            drop(session);
            drop(preview);
            drop(prerendering);
            drop(prerendered);
            drop(thumbnail);
            drop(thumbnail_loading);
            drop(thumbnails_settling);
            drop(resting);
            drop(given_up);
            drop(shots);
            drop(preview_steps);
            drop(preview_loading);
            drop(compositor);
            drop(deck_mix);
            drop(post);
            drop(test_card);
            drop(fade_post);
            drop(share);
            #[cfg(feature = "vr")]
            drop(vr);
            perf.release();
            drop(perf);
            ui.destroy();
            drop(ui);
        }
        // A destroyed context that is still current is only destroyed
        // later, and a context on another backend cannot become current
        // while it is (glvnd refuses with EGL_BAD_ACCESS). Not a GL call.
        let objects_dropped = releasing.elapsed();
        if let Err(error) = gfx.release_current() {
            log::warn!("{error}");
        }
        drop(control);
        let control_gone = releasing.elapsed();
        drop(output);
        let output_gone = releasing.elapsed();
        drop(gfx);
        // Where the time of letting the old context go is spent, so a slow
        // one is told by the log (D1125).
        log::info!(
            "released the old context in {} ms: {} ms the show's resume point, {} ms the GL \
             objects, {} ms the control window, {} ms the output window, {} ms the context",
            releasing.elapsed().as_millis(),
            show_finished.as_millis(),
            objects_dropped.saturating_sub(show_finished).as_millis(),
            control_gone.saturating_sub(objects_dropped).as_millis(),
            output_gone.saturating_sub(control_gone).as_millis(),
            releasing.elapsed().saturating_sub(output_gone).as_millis()
        );
    }
}

/// The scene a hand load is replacing, kept rendering while the compositor
/// mixes it with the new one (U-18, D948).
struct HandFade {
    /// The outgoing scene.
    old: Session,
    /// Its folder's stamp, for parking it afterwards.
    stamp: Option<Stamp>,
    /// How the two are mixed.
    blend: Blend,
    /// The length of the change, in seconds.
    seconds: f32,
    /// How long it has run.
    elapsed: f32,
    /// Whether the compositor has drawn a mixed frame yet.
    drawn: bool,
    /// Which hand load it is, counted over the run.
    number: u64,
}

/// A hand load whose shaders are with the driver (D555).
#[derive(Debug)]
struct Loading {
    /// The library scene being loaded.
    index: usize,
    /// When the load was asked for, for its log line.
    started: Instant,
    scene: Arriving,
    /// The driver has gone too long without finishing it (D1164).
    overdue: bool,
}

/// A library scene being prerendered whose shaders are with the driver
/// (D859): the prerender's version of [`Loading`].
#[derive(Debug)]
struct Prerendering {
    /// Its library row when it was handed over.
    index: usize,
    /// Its folder.
    dir: PathBuf,
    /// Its folder's stamp, taken before it was read (D542).
    stamp: Option<Stamp>,
    pending: session::PendingSession,
}

/// An injected loss waiting to be read (`STROBE_FAULT`, D1115).
struct PendingLoss {
    /// What the driver will say when it reports it.
    status: Option<strobe_gfx::gl::ResetStatus>,
    /// Preparations that must end before it is read.
    steps: u32,
}

/// An injected GPU hang (`STROBE_FAULT` `after<ms>`, D1116).
struct HungGpu {
    until: Instant,
    status: Option<strobe_gfx::gl::ResetStatus>,
}

/// An injected GPU that stopped without a word (`STROBE_FAULT` `stuck-gpu`
/// and `silent-loss`, D1170). It goes with the context.
struct Silenced {
    since: Instant,
    how: fault::Silence,
}

/// A fence behind a frame every second, on a context without timer queries,
/// so that something says whether the GPU finishes frames (D1170).
#[derive(Default)]
struct Pulse {
    fence: Option<strobe_gfx::gl::Fence>,
    sent: Option<Instant>,
    /// Fences that signalled.
    done: u64,
    /// Fences are no use on this context.
    off: bool,
}

/// The scene that was playing when the context was lost.
struct Resume {
    /// Its index in the library.
    index: usize,
    /// Its clock, in seconds.
    time: f32,
    /// The operator's control values, the scene's and the meta ones.
    controls: session::Targets,
}

/// What a rebuild carries over from the context it replaces.
struct Carried {
    layout: Layout,
    /// Whether the control window was minimised.
    control_minimised: bool,
    playing: Option<Resume>,
    scale: f32,
    start: PerfStart,
}

/// A scene being built for the preview.
struct PreviewLoading {
    /// Its library row when it was asked for.
    index: usize,
    scene: Arriving,
}

/// A scene given up while it was being built (D1183).
struct GivenUp {
    pending: session::PendingSession,
    /// When it may go: [`prerender::SETTLE`] after its last program was taken
    /// from the driver, `None` until that has happened.
    until: Option<Instant>,
}

/// A scene being built for its thumbnail (G-15).
struct ThumbnailLoading {
    pending: session::PendingSession,
    name: String,
    sound: AudioInput,
    /// Behind a show the next target is made once the GPU is done with the
    /// last one (D1177).
    made: SliceTimer,
    /// Its programs are taken, and it was asked whether it waits.
    settled: bool,
}

/// A thumbnail's scene whose programs the driver is finishing (D1178).
struct Settling {
    loading: ThumbnailLoading,
    until: Instant,
}

/// A scene being rendered for its thumbnail (D547).
struct Rendering {
    session: Session,
    /// Draws it without holding up the show (D1177).
    steps: Behind,
    run: thumbnails::RunUp,
    /// What it hears: not the room ([`thumbnails::sound`]).
    sound: AudioInput,
    /// Its media may still be on the way until then.
    media_by: Instant,
}

/// Everything that exists once the windows are open.
struct Running {
    stack: Stack,
    /// The event loop's mailbox, handed to each new context's egui host
    /// for the accessibility layer (U-10).
    proxy: EventLoopProxy<UserEvent>,

    library: Library,
    /// Synesthesia's install and scene folders, found at launch: listed
    /// after the library when Settings says so, and never written to
    /// (D271).
    synesthesia: Synesthesia,
    /// Whether the scene open in the Editor is one of Synesthesia's, for
    /// the folder it was worked out for, so the frame asks only when the
    /// Editor opens another.
    editor_read_only: Option<(PathBuf, bool)>,
    playing: Option<usize>,
    console: Console,
    stats: FrameStats,
    /// A minute of frame timings, logged as one line (T10).
    perf_log: PerfWindow,
    /// A second of the same timings, published to a watching controller
    /// (D567).
    perf_live: PerfWindow,
    /// Slows the control window when switching to it waits on the output
    /// (D216).
    control_pacer: ControlPacer,
    /// When the output waits for its own swap, so switching to the control
    /// window does not (D221).
    swap_policy: SwapPolicy,
    /// Runs the control frames from the event loop when Windows stops
    /// painting the control window (D290).
    control_drive: ControlDrive,
    /// What the file hovering over a window would do if dropped (D218).
    drop_hint: Option<String>,
    /// The palettes the output can be put into (D1270).
    palettes: Palettes,
    /// A Shadertoy import that becomes a cue after this one when it lands
    /// (D229, D752).
    pending_cue_import: CueImport,
    /// A dropped folder of scenes still being added (D235).
    pack: Option<intake::Pack>,
    /// Files dropped this frame, acted on together so several exports
    /// dropped at once are one batch (D712).
    pending_drops: Vec<PathBuf>,
    /// The watched drop folder, while it is watched (D712).
    watch: Option<crate::watch::Watch>,
    /// A drop folder being checked on its own thread (D857); it becomes
    /// [`Self::watch`] when the check passes.
    pending_watch: Option<PendingWatch>,
    /// The folder stamp of the live scene, taken before it was read, so it
    /// can be parked with the prerendered ones when it is replaced (D542).
    live_stamp: Option<Stamp>,
    /// When the next scene may be prerendered: after the output has drawn
    /// for a multiple of what the last one cost (D542, D550).
    prerender_next: Instant,
    /// When the thumbnail job may load its next scene, by the same rule
    /// (D547, D550).
    thumbnail_next: Instant,
    /// Scenes whose first draw waits (D1178).
    undrawn: prerender::Undrawn,
    /// Whether the thumbnail pass has said it is waiting for an idle
    /// output, so the log hears it once.
    thumbnail_waiting: bool,
    /// When the prerender in progress began, for its log line.
    prerender_began: Option<Instant>,
    /// The prerender is holding its next scene back until the output is
    /// idle, and has said so in the log (G-15, D994).
    prerender_waiting: bool,
    /// The scene whose files a worker is reading for the prerender, so the
    /// frame thread does not wait for the disk (G-15, D1122).
    reading: Option<prerender::Reading<Result<session::SceneRead, session::LoadError>>>,
    /// The same for the scene whose thumbnail is next, with its name
    /// (D1177).
    thumbnail_reading: Option<(
        prerender::Reading<Result<session::SceneRead, session::LoadError>>,
        String,
    )>,
    /// `--no-prerender`: off this run, whatever Settings says (D542).
    prerender_off_this_run: bool,
    /// `--make-thumbnails`: queue the thumbnail pass when the library is
    /// planned for the first time, then clear.
    make_thumbnails_at_start: bool,
    /// Scenes waiting for a rendered thumbnail (D547).
    thumbnails: thumbnails::Queue,
    /// Stores the library's pictures off this thread (D1177).
    pictures: snapshot::Writer,
    gl_summary: String,
    audio: AudioInput,
    /// Hears a new song for the scene's transitions and a playlist's
    /// `audio-song` cues, or takes the operator's word (D489).
    song: SongWatch,
    mouse: MouseTracker,
    /// Whether the pointer shows over the output (M-10).
    pointer: crate::pointer::Pointer,
    /// Local time for `strobe_Date`, with its UTC offset cached.
    local_date: LocalDate,

    /// The render scale in force: the adaptive controller's, or the
    /// slider's when adaptation is off.
    render_scale: f32,
    /// The slider's working value, which is the maximum scale.
    scale_edit: f32,
    pending_resize: Option<([i32; 2], Instant)>,
    resize_now: bool,
    /// A render size that failed to allocate, retried slowly.
    resize_backoff: ResizeBackoff,

    monitors: Vec<MonitorHandle>,
    monitor_labels: Vec<String>,
    /// What identifies each of `monitors`, in the same order (D400).
    monitor_ids: Vec<crate::output_monitor::Identity>,
    /// The output's monitor, followed across refreshes by what it is,
    /// never by its place in the list (D400).
    output_monitor: crate::output_monitor::Chosen,
    /// The command line chose the monitor, so the choice is not saved until
    /// a person makes one (D1260).
    monitor_for_run: bool,
    /// The `--output-monitor` that was not connected at launch, carried out
    /// when it appears (D451).
    awaited_monitor: crate::output_monitor::Awaited,
    /// The monitor a fullscreen output is on, or waits for (D1292).
    fullscreen_on: crate::output_monitor::Fullscreen,
    last_monitor_refresh: Instant,
    /// The focus winit last reported for each window, for the foreground
    /// watch (D453).
    output_focused: bool,
    control_focused: bool,
    /// Whether the fullscreen output over the control window has the focus
    /// (D453), checked with the monitor list.
    foreground: crate::foreground::Watch,

    /// Whether the output window is shown. Tracked here because winit cannot
    /// report visibility on X11 or Wayland.
    output_visible: bool,
    /// The output window's size and whether it is minimised (D1176).
    out_window: OutWindow,
    /// Where the two windows were when last up, for a rebuild (D1295).
    output_place: Place,
    control_place: Place,
    /// The modifiers held over the output window, so its keys are the
    /// same chords as the control window's (D351).
    output_modifiers: ModifiersState,
    /// When the next scene frame is due, shown or hidden.
    next_output: Instant,
    next_control: Instant,
    /// When the control window's last redraw was requested.
    control_asked: Instant,
    /// Input reached the control window since its last redraw request; a
    /// desktop viewer redraws for it (D302).
    control_input: bool,
    /// The control window has shown it is above the output (it gained focus
    /// or the pointer reached it) since the output last went fullscreen.
    control_on_top: bool,
    /// The fullscreen output covers the control window, so it redraws at
    /// [`COVERED_PERIOD`] (TORNADO T10).
    control_covered: bool,
    actions: Vec<Action>,

    screenshot: Option<Screenshot>,
    /// A live run's snapshot on request (`STROBE_SNAP_DIR`).
    snap: Option<crate::screenshot::Snap>,
    output_frames: u64,
    start_time: f32,
    failure: Option<String>,
    /// The failure is a lost context that could not be rebuilt.
    beyond_recovery: bool,
    /// Notices a GPU that stopped without a word (D1170).
    gpu_watch: GpuWatch,
    /// The scenes on the output lately, for a loss that finds two (D1175).
    on_air: OnAir,
    /// Every recovery of this run, when and in the operator's words (D1175).
    recoveries: Vec<(String, String)>,
    /// When the last recovery's banner went up: a playlist's own banners wait
    /// for it (D1175).
    recovered_at: Option<Instant>,
    /// `lose-context-fading:` has been asked about the fade that is running.
    fade_faulted: bool,
    /// The frame fence of a context without timer queries.
    pulse: Pulse,
    /// An injected silent loss in force.
    silenced: Option<Silenced>,
    /// Runs the shown output's frames when Windows stops painting it, as
    /// `control_drive` does the control window's (D1170).
    output_drive: ControlDrive,

    /// What to do about failed frames and resets.
    recovery: Recovery,
    /// `STROBE_FAULT`, read once.
    faults: Faults,
    /// A fault-injected loss is in force: every `make_current` fails until
    /// the context is rebuilt.
    context_dead: bool,
    /// Looks for the dead run's report to name in the start-up notice.
    report_watch: Option<crate::runmarker::ReportWatch>,
    /// The injected loss reports a guilty reset (`lose-context-guilty`).
    injected_status: Option<strobe_gfx::gl::ResetStatus>,
    /// A rebuild the policy decided on, for [`App::settle`] to carry out.
    rebuild: Option<Rebuild>,

    /// The Shadertoy import worker (D113).
    import: import::Service,
    /// Where Shadertoy imports are written (D547).
    imports_dir: PathBuf,
    /// The import panel's state.
    import_state: import::State,
    /// The library entry the Import pane last imported, for its tag row
    /// (D264), with the library revision and folder it was found for, so
    /// the folders are compared only when one of them changes.
    imported_entry: Option<(u64, PathBuf, Option<usize>)>,
    /// Whether the playing scene is the last import, for the pair of folders
    /// it was worked out for: comparing them asks the file system.
    imported_playing: FolderMatch,
    /// The browser listener, while it is switched on (D114).
    listener: Option<Listener>,
    /// The listener's token, once one has been made.
    import_token: Option<Token>,
    /// The listener row's one-line state, and whether it is an error.
    listener_note: String,
    listener_failed: bool,
    /// The listener's port (`--listen-port`).
    listen_port: u16,
    /// Strobe's data directory: the token, the API key, the texture cache.
    data_dir: std::path::PathBuf,
    /// The generate-controls worker, while one runs (D202).
    generate_job: Option<generate::Job>,
    /// Its result, until the operator opens, discards or dismisses it.
    generate_outcome: Option<generate::Outcome>,
    /// The reactions accepted in its review, until the scene plays with its
    /// new controls (D1348).
    generate_accepted: Option<generate::Accepted>,
    /// When the running or last worker started measuring: a scene file
    /// written after it is not overwritten by a save (D488).
    generate_since: std::time::SystemTime,
    /// The last worker's scene is one of Synesthesia's, so it can only be
    /// kept as a copy (D271, D488).
    generate_read_only: bool,
    /// The scene open in the Editor (D204).
    editor_doc: Option<editor::Doc>,
    /// The scene folder the Editor last opened by itself, so a folder that
    /// cannot be read is tried once, not every frame.
    editor_auto: Option<PathBuf>,

    /// Presentation state (panes, the browser query, the theme), persisted.
    ui_state: UiState,
    /// What the shell remembers between frames.
    shell: ShellState,
    /// What is known of each scene's health, parallel to `library.entries`.
    health: Vec<Health>,
    /// Bumped whenever the library or its health changes, so the browser
    /// refilters only then.
    library_rev: u64,
    /// Why the library scan failed, if it did.
    scan_error: Option<String>,
    /// The output is blacked out (the shown output stays dark).
    blackout: bool,
    /// The free-running scene is stopped on its last frame (D1342).
    pause: Pause,
    /// The test card is on the output and the senders (M-11), and when it
    /// came on, which moves its bar.
    test_card_since: Option<Instant>,
    /// How dark the output window is, 0 live to 1 dark: it follows
    /// `blackout` over the Blackout fade length (U-18, D948).
    blackout_ramp: fade::Ramp,
    /// The length of the fade a mapped fade command asked for, until the
    /// ramp arrives.
    blackout_once: Option<f32>,
    /// This frame's dimmed picture is in the fade stage (a blackout fade is
    /// between live and dark).
    fade_drawn: bool,
    /// Whether this frame went through the post stage, so the present, the
    /// preview and a screenshot read its target (D180).
    posted: bool,
    /// `--media`: a picture or folder shown behind `syn_Media` in scenes loaded
    /// by hand.
    media_override: Option<std::path::PathBuf>,
    /// Set after the first post-stage failure so the log gets one line.
    post_failed: bool,
    /// The palette on the output as scenes change (D1345).
    crossing: Crossing,
    /// How many hand loads have faded in this run.
    hand_fades: u64,
    /// The previewed scene as the session context and the run marker have it.
    previewed_said: Option<String>,
    /// The run marker (R-11): names the scene being loaded, removed at a
    /// clean exit.
    run_marker: crate::runmarker::RunMarker,
    /// An older version's folder beside this one with the operator's own
    /// scenes and presets in it, and the copy when asked (D1202).
    carry: crate::carryover::CarryOver,
    /// Times the shown output's swaps (R-21).
    swap_pacer: crate::pacing::SwapPacer,
    /// Scenes blamed for a lost GL context (R-11).
    culprits: crate::recovery::Culprits,
    /// Which scene is being prepared in the background, so a lost context
    /// is blamed on it and not on the scene playing (D1060).
    preparing: Preparing,
    /// A fault injected by `STROBE_FAULT` to land on the next frame, so the
    /// loss is noticed after the scene's preparation call returned.
    pending_loss: Option<PendingLoss>,
    /// A fence per finished preparation, polled until the GPU is done with
    /// its work (D1116). Dropped with the context.
    prep_fences: Vec<(String, strobe_gfx::gl::Fence)>,
    /// An injected GPU hang: no fence signals until then, and the loss is
    /// reported when it ends (`after<ms>`, D1116).
    hung_gpu: Option<HungGpu>,
    /// Where the library's prerender carries on after a recovery: the folder
    /// of the scene that was blamed, whose followers go first (D1060).
    prerender_resume: Option<PathBuf>,
    /// A scene the UI asked for, to be loaded *after* the frame that shows
    /// "preparing" has been painted, because loading blocks.
    ///
    /// Held as the scene's folder, not its library index: a rescan between
    /// the request and the load renumbers the library.
    pending_load: Option<std::path::PathBuf>,
    /// Holds off sleep and the screen saver while a show is up (D556,
    /// D1167). Kept across a context rebuild: the output stays up.
    awake: crate::awake::KeepAwake,
    /// Wakes a display that is off while `awake` is held (D1167).
    display: crate::display_wake::Display,
    /// When a phone last sent a command, which makes a windowed output a
    /// show for a while (D1167).
    phone_commanded: Option<Instant>,
    /// A hand load whose shaders the driver is still compiling (D555). The
    /// scene before it plays on until [`Self::poll_loading`] finds it ready.
    loading: Option<Loading>,
    /// The last scene that failed to load.
    load_failure: Option<LoadFailure>,
    /// A notice banner and when it appeared.
    notice: Option<Notice>,
    /// Warnings counted until acknowledged, and the history of notices
    /// (U-24).
    warnings: crate::warnings::Warnings,
    /// Which library entry the browser's preview holds.
    preview_index: Option<usize>,
    /// The folder's stamp from before that scene was read, for when it is
    /// taken live and later parked.
    preview_stamp: Option<Stamp>,
    /// A preview the UI asked for, prepared after the frame is painted
    /// (preparing compiles shaders, like a load).
    pending_preview: Option<usize>,
    /// When the preview was last advanced, for its own `dt`.
    preview_clock: Instant,
    /// How much of the staged scene (the preview) the output shows (U-32).
    deck: crate::deck::Deck,
    /// The controls pane shows the staged scene's controls (U-34, D976).
    controls_staged: bool,
    /// Whether the staged scene is at the live render size, which it is
    /// while any of it is on the output and not otherwise (D974).
    deck_sized: bool,
    /// Whether the compositor holds this frame's mix of live and staged.
    deck_drawn: bool,
    /// The staged scene is replacing the live one with its picture already
    /// on the output, so the install does not fade again.
    deck_commit: bool,
    /// `--stage-mix`, applied once a scene is live.
    stage_mix: Option<f32>,
    /// The operator asked to quit (the title bar's close button).
    quit: bool,
    /// `--request-load`: a scene to ask for just before the control capture.
    shot_load: Option<String>,
    /// The LIST pane's state.
    playlist_ui: PlaylistUi,
    /// MIDI, OSC, mappings, macros and the fav slots (D170 to D177).
    remote: Remote,
    /// The LAN remote: off until asked for (D250 to D254).
    lan: Lan,
    /// The controls as data for a controlling Strobe (D513).
    controls_sync: crate::remote_controls::Publisher,
    /// The phone's show lists, rebuilt only when they change (D763).
    show_feed: crate::lan_show::ShowFeed,
    /// The phone's output preview, while one watches (D765).
    preview_feed: crate::lan_preview::PreviewFeed,
    /// The scene preview a desktop controller asked for (D878).
    desktop_preview: crate::lan_preview::PreviewFeed,
    /// The phone's scene pictures (D767): a worker, started on first ask.
    thumb_feed: crate::lan_thumbs::ThumbFeed,
    /// Projector power and its web page (D502).
    projectors: crate::projectors::Projectors,
    desktop_controller: crate::desktop::Controller,
    /// Other Strobes on the LAN, looked for while Settings shows Remote
    /// (D468).
    lan_scan: LanScan,
    /// Which playlist the save dialog was opened for (D1172).
    save_asked: show::saving::Asked,
    /// The file or folder dialog a Browse button opened (D470).
    picker: crate::picker::Picker,
    /// The Spout and NDI senders this run has open (D570).
    share: crate::output::Sharing,
    /// The experimental VR output `--vr` asked for (D760).
    #[cfg(feature = "vr")]
    vr: Option<crate::vr::Vr>,
    desktop_capture: crate::desktop::Capture,
    /// The control window as drawing data for a desktop controller (D870).
    desktop_paint: crate::desktop::paint::Streamer,
    desktop_input: crate::desktop::HostInput,
    desktop_events: Vec<strobe_remote::desktop::Input>,
    /// The keyboard shortcuts in force: the defaults plus `hotkeys` (D178).
    bindings: Bindings,
    /// Outputs the mapper handed back this frame, kept to reuse its buffer.
    remote_out: Vec<Output>,
    /// The MAP pane's state.
    map_ui: MapUi,
    /// A preset to apply once the scene in this folder has loaded (a fav
    /// slot recalled a scene and a preset together). A folder, not an
    /// index, so a rescan cannot point it at another scene.
    pending_preset: Option<(std::path::PathBuf, String)>,
    /// The scene a hand load replaced and its controls, for Ctrl+Z when no
    /// control step is left (U-20, D968).
    undo_load: Option<UndoLoad>,
    /// The scene on the output before the one playing now in this run, with
    /// its controls: what a recovery puts back when it does not load the
    /// playing scene again (D1114). Kept through a recovery; used once.
    earlier: Option<UndoLoad>,
    /// Controls to put back on the scene in this folder when it has
    /// loaded: the undo of a hand load.
    pending_restore: Option<(std::path::PathBuf, control_undo::Snapshot)>,
    /// Whether the resume point is read and saved (`--no-resume`, and never
    /// in screenshot mode).
    resume_enabled: bool,
    /// When the playlist's unsaved edits are next copied to its autosave
    /// file (D943).
    autosave: show::autosave::Timer,
    /// The control targets saved with the resume point, put back once when
    /// the resumed cue's scene is the one they were saved for (P-12).
    pending_targets: Option<(String, session::Targets)>,
    /// Seconds to the next copy of the control targets to the resume thread,
    /// and the text last sent.
    targets_due: f32,
    targets_sent: String,
    /// The playlist cue that was current last frame, to notice a change.
    last_cue: Option<usize>,
    /// The scene a playlist's cue is playing and the output frame it began
    /// drawing at, so a loss after that is its own (D1125).
    playing_started: Option<(String, u64)>,
    /// When the first cue was held back to let what was prepared settle.
    settle_since: Option<Instant>,
    /// The hold has said a prime is stuck.
    settle_warned: bool,
    /// The output frame count when the show became ready, so a screenshot
    /// counts frames of playback, not of loading.
    ready_frames: Option<u64>,
    /// When the control window last ran a frame. A playlist compiles one
    /// scene per control frame, and Windows can stop painting a control
    /// window that a fullscreen output covers, so the output frame takes
    /// over the compiling when the control window has gone quiet.
    last_control_frame: Instant,
    /// When the control window last drew in full, for
    /// [`COVERED_HEARTBEAT`] (D315).
    last_control_draw: Instant,
}

/// The one Shadertoy import a cue card is waiting for (D229, D752): the
/// cue it goes after, and the text it was asked for by, which the finished
/// job is matched on.
#[derive(Debug, Default)]
struct CueImport {
    /// The cue to insert after, or `None` once the playlist it was asked
    /// for was closed, opened over or reloaded: its row number names
    /// another cue now, so the import only lands in the library.
    waiting: Option<(Option<crate::show::edit::At>, String)>,
}

impl CueImport {
    /// Whether an import for a cue is still on its way.
    fn busy(&self) -> bool {
        self.waiting.is_some()
    }

    /// Waits for `text` to become a cue after `at`.
    fn ask(&mut self, at: crate::show::edit::At, text: String) {
        self.waiting = Some((Some(at), text));
    }

    /// The worker refused the job, so nothing will finish: forget it.
    fn refused(&mut self) {
        self.waiting = None;
    }

    /// A hand edit was made to the cue at `edited` of the same playlist:
    /// the anchor follows its cue, not its row (D786). A deleted anchor
    /// leaves the import to land in the library, as no cue.
    fn cue_edited(&mut self, edited: crate::show::edit::At, edit: &crate::show::edit::CueEdit) {
        if let Some((at, _)) = self.waiting.as_mut() {
            *at = at.and_then(|anchor| crate::show::edit::follow(anchor, edited, edit));
        }
    }

    /// The playlist was replaced: the import still lands, as no cue.
    fn playlist_changed(&mut self) {
        if let Some((at, _)) = self.waiting.as_mut() {
            *at = None;
        }
    }

    /// For a finished job: `Some(Some(at))` to insert after `at`,
    /// `Some(None)` when it was for a playlist since replaced, `None` when
    /// it was not this one's.
    fn take_for(&mut self, input: &Input) -> Option<Option<crate::show::edit::At>> {
        match (&self.waiting, input) {
            (Some((_, wanted)), Input::Text(text)) if text == wanted => {
                self.waiting.take().map(|(at, _)| at)
            }
            (Some(_) | None, _) => None,
        }
    }
}

/// What the recovery's notice adds when the scene before the lost one came
/// back (D1114).
fn back_note(back: Option<&str>) -> String {
    back.map_or_else(String::new, |name| {
        format!(", so {name}, the scene before it, is on the output instead")
    })
}

/// Where the scene at `index` of `old` is in `new`: by its folder, since a
/// rescan can move every row. `None` when it is not listed any more.
fn same_entry(
    old: &[crate::library::Entry],
    index: Option<usize>,
    new: &[crate::library::Entry],
) -> Option<usize> {
    let dir = &old.get(index?)?.dir;
    new.iter().position(|entry| entry.dir == *dir)
}

/// Where the scene in `dir`, asked for at row `index`, is in `entries` now:
/// still at `index`, or moved by a rescan, or gone.
fn pending_entry(
    entries: &[crate::library::Entry],
    index: usize,
    dir: &Path,
) -> Option<(usize, crate::library::Entry)> {
    entries
        .get(index)
        .filter(|entry| entry.dir == dir)
        .map(|entry| (index, entry.clone()))
        .or_else(|| {
            let moved = entries.iter().position(|entry| entry.dir == dir)?;
            Some((moved, entries.get(moved)?.clone()))
        })
}

/// A scene that did not load, for the banner.
#[derive(Debug, Clone)]
struct LoadFailure {
    scene: String,
    summary: String,
}

/// A playlist opened over one that is playing: it compiles in the
/// background and takes over when it is ready (U-17, D968).
struct Incoming {
    /// The compiling show, held until its scenes are all ready.
    show: Show,
    /// Its file.
    path: PathBuf,
}

/// What belongs to the scene that just left: a learn armed for its control
/// must not bind silently to the new scene (U-19), and its undo states and
/// preset baseline would write into the wrong controls (U-20). Apart from
/// [`Running::install`] so a test can reach it without a window.
fn forget_the_old_scene(engine: &mut strobe_io::Engine, ui: &mut UiState) {
    engine.cancel_learn();
    ui.control_undo.clear();
    ui.preset_baseline = None;
}

/// The scene a hand load replaced, with its controls as they were.
#[derive(Debug, Clone)]
struct UndoLoad {
    /// Its folder, to find it again.
    dir: std::path::PathBuf,
    /// Its controls.
    snapshot: control_undo::Snapshot,
}

/// A banner that is not a failure.
#[derive(Debug, Clone)]
struct Notice {
    tone: Tone,
    text: String,
    since: Instant,
    /// A button beside Dismiss that does what the notice suggests: its
    /// label and action (D271's Copy to my library).
    offer: Option<(&'static str, Action)>,
}

/// How long a notice stays up on its own.
const NOTICE_SECONDS: u64 = 12;

/// The button on the offer to copy from an older version's folder (D1202).
const CARRY_OVER_LABEL: &str = "Copy them here";

/// Whether `notice` is that offer.
fn offers_carry_over(notice: &Notice) -> bool {
    matches!(notice.offer, Some((_, Action::CarryOver)))
}

/// The mixer whose target holds this frame's composited picture: the deck's
/// when its fader is over a running playlist (U-33, D975), else the
/// transition compositor. A macro, not a method, so the borrow is of those
/// two fields and the rest of the stack stays free to change beside it.
macro_rules! mixed {
    ($stack:expr) => {
        match $stack.deck_mix.as_ref() {
            Some(deck) if $stack.deck_over => deck,
            Some(_) | None => &$stack.compositor,
        }
    };
}

/// The size the deck's own mixer shrinks to while the fader is at 0 (U-33).
const DECK_IDLE_SIZE: [i32; 2] = [16, 16];

/// The size the browser's preview is rendered at: small, because it shares
/// the GPU with the show.
const PREVIEW_WIDTH: i32 = 384;

/// Why the scene asked for on the command line is not loaded: one an earlier
/// run froze on hung the GPU, but one the graphics context was lost around
/// while it was prepared compiled and only was set aside (R-07, D1060).
fn start_scene_skipped(name: &str, set_aside: bool) -> String {
    if set_aside {
        format!(
            "{name} was set aside after the graphics context was lost while it was being prepared; the show goes on with another scene"
        )
    } else {
        format!(
            "{name} hung the GPU in an earlier run and was skipped; the show goes on with another scene"
        )
    }
}

/// What a Strobe that replaces one the graphics card froze says: `told` are the
/// words of the report the frozen one left ([`strobe_diag::restart::judge`]).
fn restarted_text(told: &str) -> String {
    format!("The graphics card stopped, and Strobe started again: {told}.")
}

impl Running {
    fn new(
        event_loop: &ActiveEventLoop,
        cli: &Cli,
        mut library: Library,
        scan_error: Option<String>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Result<Self, String> {
        // Screenshot mode never reads or writes the saved layout, so a
        // capture depends on neither, and a capture never changes it.
        let mut ui_state = if cli.screenshot.is_some() {
            UiState::ephemeral()
        } else {
            UiState::load()
        };
        // Sharing the output (D573): flags lay this run's choice over the
        // saved one, and are never written back.
        crate::output::apply_flags(cli, &mut ui_state.sharing);
        // The same for VR (M-08): `--vr` and its options win for this run.
        ui_state
            .vr
            .apply_flags(&crate::vr_settings::VrFlags::of(cli));
        #[cfg(feature = "vr")]
        ui_state.vr.set_loader(crate::vr::loader());
        #[cfg(feature = "vr")]
        let vr = crate::vr::Vr::from_live(&ui_state.vr.live);
        // Launch opens on the view chosen in Settings: the library unless
        // changed, whatever view the last session ended on (D543, D1367).
        // The command line's panes come after, so they win.
        if let Some(pane) = ui_state.interface.start_view.pane() {
            ui_state.panes.open(pane);
        }
        // Everything else the command line sets is for this run too (D1260).
        ui_state.for_this_run(|ui_state| apply_ui_flags(cli, ui_state));
        let render_scale = ui_state.output.render_scale;
        if let Some(title) = &cli.reveal_setting {
            crate::ui::form::reveal(title);
        }
        if let Some(query) = &cli.palette {
            ui_state.command_palette.open_with(query);
        }
        // The other scene folders (D538), then Synesthesia's scenes, after
        // the library's own, before anything looks a scene up by name
        // (D271).
        let synesthesia = Synesthesia::detect(cli.no_synesthesia);
        let imports_dir = import::imports_dir(&library.dir);
        log::info!("Shadertoy imports go to {}", imports_dir.display());
        // The watched drop folder (D712): checked as Settings checks it, on
        // the watch's own thread (D857); a saved one that is gone is not
        // watched, and the setting stays. Its scenes are listed when the
        // check passes.
        let pending_watch =
            start_watch(&mut ui_state.drop_folder, &library.dir, &imports_dir, false);
        library.list_others(
            &scene_folder_dirs(&ui_state.scene_folders.folders, &imports_dir, None),
            synesthesia.shown(ui_state.synesthesia.show),
        );
        ui_state.scene_folders.status = library.folders.iter().map(Listed::note).collect();
        for listed in &library.folders {
            log::info!("scene folder {}: {}", listed.dir.display(), listed.note());
        }
        ui_state.synesthesia.note =
            synesthesia.note(ui_state.synesthesia.show, library.synesthesia_count());
        log::info!("Synesthesia's scenes: {}", ui_state.synesthesia.note);
        // Controlling another Strobe (D294): this laptop's id is made once
        // and kept, and `--control` decides the first thing the form does.
        if !strobe_remote::trust::valid_controller_id(&ui_state.remote.controller_id) {
            ui_state.remote.controller_id = crate::trusted::new_controller_id();
        }
        let (desktop_controller, launch_action) = crate::desktop::Controller::at_launch(
            &ui_state.remote,
            cli.control.filter(|_| cli.screenshot.is_none()),
            cli.remote_trust.as_deref(),
        );
        let stack = Stack::open(
            event_loop,
            cli.gl.choice(),
            &Layout::initial(
                cli.show_output,
                ui_state.custom_title_bar,
                cli.window_size,
                ui_state.interface.start_maximised,
            ),
            PerfStart {
                max: render_scale,
                adaptive: ui_state.output.adaptive,
            },
            ui_state.palette(),
            &proxy,
        )?;
        let gl_summary = stack.summary();
        let screenshot = cli
            .screenshot
            .clone()
            .map(|base| Screenshot::new(base, cli.frames));
        let now = Instant::now();
        let recovery = Recovery::new(cli.gl.choice(), stack.gfx.backend());
        let data_dir = strobe_diag::paths::base_dir();
        let palettes = Palettes::load(data_dir.join(crate::colour_palettes::FILE));
        let import = import::Service::start(import::WorkerConfig {
            library: imports_dir.clone(),
            data_dir: data_dir.clone(),
            download_textures: !cli.no_texture_download,
        })
        .map_err(|e| format!("Could not start the Shadertoy importer: {e}"))?;
        import.set_half_precision(ui_state.import_half_precision);
        // The channels and delay saved for the input, and the tempo source.
        let mut audio = AudioInput::new(cli.audio == AudioArg::Auto)
            .with_ambient(cli.audio == AudioArg::Ambient)
            .with_controller(cli.control.is_some());
        audio.restore_device(&ui_state.audio);
        audio.apply_pref(&ui_state.audio);
        let health = vec![Health::Unknown; library.entries.len()];
        // A screenshot or a bench run is not the operator's session.
        let carry = if cli.screenshot.is_some() {
            crate::carryover::CarryOver::off()
        } else {
            crate::carryover::CarryOver::start(&ui_state.carry_over_offered)
        };
        let (run_marker, mut previous) = if cli.screenshot.is_some() {
            (
                crate::runmarker::RunMarker::off(),
                crate::runmarker::Previous::default(),
            )
        } else {
            crate::runmarker::RunMarker::open(&data_dir)
        };
        // A replacement for a Strobe a driver reset froze is not a third
        // mystery crash: the scenes to avoid are named in `STROBE_QUARANTINE`
        // (D983), so the streak does not empty the show.
        if strobe_diag::restart::restarts() > 0 {
            previous.streak = previous.streak.min(1);
        }
        // Nor is the scene that played to be passed over for one that was
        // being prepared behind it (D1177): what to avoid is named, and it
        // is not among it.
        let replaces = strobe_diag::restart::restarts() > 0;
        // A start after one that died does not take up again by itself what
        // the command line asked for behind the show; what was in the preview
        // then may have been the cause (D1182).
        let after_a_death = replaces || previous.streak > 0;
        for name in &previous.beside {
            strobe_diag::restart::note_unproven(name);
        }
        let dark = strobe_diag::restart::was_dark().unwrap_or(cli.blackout);
        let spared = replaces
            && previous
                .scene
                .as_deref()
                .is_some_and(|name| !strobe_diag::restart::is_quarantined(name));
        if spared {
            previous = crate::runmarker::Previous::default();
        }
        let faults = Faults::from_env();
        if let Some(each) = faults.slow_disk() {
            prerender::make_disk_slow(each, "");
        }
        let opened = stack.output.window().inner_size();
        let opened_size = [opened.width, opened.height];
        let (mut output_place, mut control_place) = (Place::UNKNOWN, Place::UNKNOWN);
        output_place.look(seen(stack.output.window()));
        control_place.look(seen(stack.control.window()));
        let mut running = Self {
            proxy,
            stack,
            library,
            synesthesia,
            editor_read_only: None,
            health,
            library_rev: 1,
            scan_error: scan_error.clone(),
            blackout: dark,
            pause: Pause::default(),
            test_card_since: None,
            blackout_ramp: fade::Ramp::at(if dark { 1.0 } else { 0.0 }),
            blackout_once: None,
            fade_drawn: false,
            posted: false,
            media_override: cli.media.clone(),
            post_failed: false,
            crossing: Crossing::default(),
            hand_fades: 0,
            previewed_said: None,
            run_marker,
            carry,
            swap_pacer: crate::pacing::SwapPacer::default(),
            culprits: crate::recovery::Culprits::default(),
            preparing: Preparing::default(),
            pending_loss: None,
            prep_fences: Vec::new(),
            hung_gpu: None,
            prerender_resume: None,
            pending_load: None,
            awake: crate::awake::KeepAwake::default(),
            display: crate::display_wake::Display::new(faults.display_off()),
            phone_commanded: None,
            loading: None,
            load_failure: None,
            notice: None,
            warnings: crate::warnings::Warnings::default(),
            preview_index: None,
            preview_stamp: None,
            pending_preview: None,
            preview_clock: now,
            deck: crate::deck::Deck::default(),
            controls_staged: false,
            deck_sized: false,
            deck_drawn: false,
            deck_commit: false,
            stage_mix: cli.stage_mix.filter(|_| !after_a_death),
            quit: false,
            shot_load: cli.request_load.clone(),
            playlist_ui: PlaylistUi::default(),
            remote: Remote::new(
                &data_dir,
                &Overrides {
                    workers: cli.screenshot.is_none() || cli.osc,
                    osc: cli.osc,
                    osc_port: cli.osc_port,
                    osc_all_interfaces: cli.osc_all_interfaces,
                    no_midi: cli.no_midi || cli.screenshot.is_some(),
                    no_gamepad: cli.no_gamepad || cli.screenshot.is_some(),
                    file: cli.show_control.clone(),
                    read_only: cli.screenshot.is_some(),
                },
                now,
            ),
            remote_out: Vec::new(),
            controls_sync: crate::remote_controls::Publisher::default(),
            show_feed: crate::lan_show::ShowFeed::default(),
            preview_feed: crate::lan_preview::PreviewFeed::default(),
            desktop_preview: crate::lan_preview::PreviewFeed::for_desktop(),
            thumb_feed: crate::lan_thumbs::ThumbFeed::default(),
            lan: Lan::new(
                data_dir.clone(),
                match cli.remote_bind {
                    Some(ip) => ip.to_string(),
                    // A proxy reaches it on 127.0.0.1 unless the command
                    // line says otherwise (D258).
                    None if cli.remote_proxy.is_some() => String::new(),
                    None => ui_state.lan.address.clone(),
                },
                cli.remote_port
                    .or(ui_state.lan.port.filter(|port| *port != 0))
                    .unwrap_or(strobe_remote::server::DEFAULT_PORT),
                cli.screenshot.is_none(),
            )
            .behind_proxy(cli.remote_proxy.clone())
            .venue(
                // Only a host reads it; with `--control` it is the laptop's.
                cli.remote_trust
                    .as_deref()
                    .filter(|_| cli.remote)
                    .and_then(crate::venue::load),
                cli.allow_desktop_control,
            ),
            projectors: crate::projectors::Projectors::new(&data_dir, cli.screenshot.is_none()),
            desktop_controller,
            lan_scan: LanScan::default(),
            save_asked: show::saving::Asked::default(),
            picker: crate::picker::Picker::default(),
            share: crate::output::Sharing::new(),
            #[cfg(feature = "vr")]
            vr,
            desktop_capture: crate::desktop::Capture::default(),
            desktop_paint: crate::desktop::paint::Streamer::default(),
            desktop_input: crate::desktop::HostInput::default(),
            desktop_events: Vec::with_capacity(129),
            bindings: Bindings::default(),
            map_ui: MapUi::default(),
            pending_preset: None,
            undo_load: None,
            earlier: None,
            pending_restore: None,
            resume_enabled: !cli.no_resume && cli.screenshot.is_none(),
            autosave: show::autosave::Timer::default(),
            pending_targets: None,
            targets_due: 5.0,
            targets_sent: String::new(),
            last_cue: None,
            playing_started: None,
            settle_since: None,
            settle_warned: false,
            ready_frames: None,
            last_control_frame: Instant::now(),
            last_control_draw: Instant::now(),
            ui_state,
            shell: ShellState::default(),
            playing: None,
            console: Console::default(),
            stats: FrameStats::default(),
            perf_log: PerfWindow::default(),
            perf_live: PerfWindow::default(),
            control_pacer: ControlPacer::default(),
            swap_policy: SwapPolicy::new(finish_mode()),
            control_drive: ControlDrive::default(),
            drop_hint: None,
            palettes,
            pending_cue_import: CueImport::default(),
            pack: None,
            pending_drops: Vec::new(),
            watch: None,
            pending_watch,
            live_stamp: None,
            prerender_next: Instant::now(),
            thumbnail_next: Instant::now(),
            thumbnail_waiting: false,
            undrawn: prerender::Undrawn::default(),
            prerender_began: None,
            prerender_waiting: false,
            reading: None,
            thumbnail_reading: None,
            prerender_off_this_run: cli.no_prerender,
            make_thumbnails_at_start: cli.make_thumbnails && !after_a_death,
            thumbnails: thumbnails::Queue::default(),
            pictures: snapshot::Writer::default(),
            gl_summary,
            audio,
            mouse: MouseTracker::default(),
            pointer: crate::pointer::Pointer::default(),
            local_date: LocalDate::from_system(),
            song: SongWatch::new(),
            render_scale,
            scale_edit: render_scale,
            pending_resize: None,
            resize_now: false,
            resize_backoff: ResizeBackoff::default(),
            monitors: Vec::new(),
            monitor_labels: Vec::new(),
            monitor_ids: Vec::new(),
            output_monitor: crate::output_monitor::Chosen::default(),
            monitor_for_run: cli.output_monitor.is_some(),
            awaited_monitor: crate::output_monitor::Awaited::default(),
            fullscreen_on: crate::output_monitor::Fullscreen::default(),
            last_monitor_refresh: now,
            output_focused: false,
            control_focused: false,
            foreground: crate::foreground::Watch::default(),
            output_visible: cli.show_output,
            out_window: OutWindow::new(opened_size),
            output_place,
            control_place,
            output_modifiers: ModifiersState::empty(),
            control_on_top: true,
            control_covered: false,
            next_output: now,
            next_control: now,
            control_asked: now,
            control_input: false,
            actions: launch_action.into_iter().collect(),
            start_time: if screenshot.is_some() {
                SCREENSHOT_START
            } else {
                0.0
            },
            screenshot,
            snap: crate::screenshot::Snap::from_env(),
            output_frames: 0,
            failure: None,
            beyond_recovery: false,
            gpu_watch: GpuWatch::default(),
            on_air: OnAir::default(),
            recoveries: Vec::new(),
            recovered_at: None,
            fade_faulted: false,
            pulse: Pulse::default(),
            silenced: None,
            output_drive: ControlDrive::with_patience(OUTPUT_PATIENCE),
            recovery,
            faults,
            context_dead: false,
            report_watch: None,
            injected_status: None,
            rebuild: None,
            import,
            imports_dir,
            import_state: import::State::default(),
            imported_entry: None,
            imported_playing: FolderMatch::default(),
            listener: None,
            import_token: None,
            listener_note: "Off".to_string(),
            listener_failed: false,
            listen_port: cli.listen_port,
            data_dir,
            generate_job: None,
            generate_outcome: None,
            generate_accepted: None,
            generate_since: std::time::UNIX_EPOCH,
            generate_read_only: false,
            editor_doc: None,
            editor_auto: None,
        };
        let (bindings, problems) = Bindings::from_config(&running.remote.hotkeys);
        for problem in problems {
            log::warn!("{problem}");
        }
        running.bindings = bindings;
        running.note_blackout();
        running.output_monitor =
            crate::output_monitor::Chosen::remembered(running.ui_state.output.monitor.clone());
        running.refresh_monitors(event_loop);
        log::info!("GL: {}", running.gl_summary);
        if cli.listen || running.ui_state.import_listen {
            running.start_listener();
        }
        if cli.remote {
            running.lan.start_at_launch(Instant::now());
        }
        if let Some(error) = scan_error {
            if cli.library_is_optional() {
                log::info!("no scene library, which a controller does not need: {error}");
            } else {
                failure::report(
                    Failure::new(Subsystem::Io, "scan")
                        .path(&running.library.dir)
                        .message(error)
                        .action("the scene list is empty"),
                );
            }
        }
        // A scene the previous Strobe froze on (a driver reset) is not
        // loaded from the command line (R-07, D983); the launch picks
        // another as it would with no `--scene`. A replacement goes on with
        // the scene that was playing, which may not be the one the command
        // line began with (D1182).
        let wanted = strobe_diag::restart::was_playing()
            .filter(|name| cli.playlist.is_none() && !strobe_diag::restart::is_quarantined(name))
            .filter(|name| running.library.entries.iter().any(|e| e.name == *name))
            .or_else(|| cli.scene.clone());
        let skipped_scene = wanted
            .as_deref()
            .and_then(|query| running.library.find(query))
            .and_then(|index| running.library.entries.get(index))
            .map(|entry| entry.name.clone())
            .filter(|name| strobe_diag::restart::is_quarantined(name));
        if let Some(name) = &skipped_scene {
            let text = start_scene_skipped(name, strobe_diag::restart::is_set_aside(name));
            log::warn!("{text}");
            running.say(Tone::Warning, text);
        }
        if let Some(query) = wanted.as_deref().filter(|_| skipped_scene.is_none()) {
            match running.library.find(query) {
                Some(index) => running.load(index),
                None => failure::report(
                    Failure::new(Subsystem::Io, "find")
                        .asset(query)
                        .message(format!("no scene matching \"{query}\" in the library"))
                        .action("no scene loaded"),
                ),
            }
        }
        if after_a_death && (cli.preview.is_some() || cli.make_thumbnails) {
            log::warn!(
                "Strobe did not end cleanly last time: --preview, --stage-mix and \
                 --make-thumbnails are left out of this start (D1182)"
            );
        } else if let Some(query) = cli.preview.as_deref() {
            match running.library.find(query) {
                Some(index) => running.preview_load(index),
                None => log::warn!("--preview: no scene matching \"{query}\" in the library"),
            }
        }
        let playlist = match cli.playlist.as_deref() {
            Some(path) => {
                let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
                running.playlist_ui.path = path.display().to_string();
                running.load_playlist(&path);
                if running.stack.show.is_some() {
                    LaunchPlaylist::Loaded
                } else {
                    LaunchPlaylist::Failed
                }
            }
            None => LaunchPlaylist::None,
        };
        // Reopen the scene of the last session (T480 Task 21), unless the
        // command line chose one, a playlist plays, or this is a screenshot
        // (whose state is never the operator's). A playlist that would not
        // load leaves a scene playing rather than a black output (D452).
        let last = running.ui_state.last_scene.clone();
        let chosen = launch_scene(
            wanted.is_some() && skipped_scene.is_none(),
            playlist,
            cli.screenshot.is_some(),
            &last,
            &previous,
            running
                .library
                .entries
                .iter()
                .map(|entry| entry.name.as_str()),
        );
        let name = chosen
            .and_then(|index| running.library.entries.get(index))
            .map(|entry| entry.name.clone());
        if let Some(told) = strobe_diag::restart::told() {
            let text = restarted_text(&told);
            log::warn!("{text}");
            running.say(Tone::Warning, text);
        } else if previous.streak > 0 && cli.scene.is_none() && cli.screenshot.is_none() {
            running.say_unclean_start(&previous, name.as_deref());
        } else if cli.screenshot.is_none()
            && let Some(kept) = crate::session_end::told(&running.data_dir)
        {
            running.say(Tone::Warning, kept);
        }
        match chosen.zip(name) {
            Some((index, name)) => {
                if playlist == LaunchPlaylist::Failed {
                    log::warn!(
                        "the playlist did not load, so {name} plays instead of a black output \
                         (D452)"
                    );
                } else {
                    log::info!("{}", opening_line(&name, &last));
                }
                running.load(index);
            }
            // Only when the last session's scene was the one to reopen: a
            // `--scene` or a screenshot chose otherwise, and saying it is
            // missing then was false (mini PC, 2026-11-04).
            None if playlist != LaunchPlaylist::Loaded
                && cli.scene.is_none()
                && cli.screenshot.is_none()
                && !last.is_empty() =>
            {
                log::info!("the last session's scene {last} is not in the library");
            }
            None => {}
        }
        running.plan_prerender();
        Ok(running)
    }

    /// Says that the last run did not end cleanly, and what Strobe did
    /// about it (R-11).
    fn say_unclean_start(&mut self, previous: &crate::runmarker::Previous, opened: Option<&str>) {
        let died = match (&previous.scene, &previous.cue) {
            (Some(name), _) => format!(" while {name} was loading or playing"),
            (None, Some((number, scene))) => {
                format!(" during cue {number} of the playlist ({scene})")
            }
            (None, None) => String::new(),
        };
        let text = if !previous.beside.is_empty() && !previous.gives_up() {
            format!(
                "Strobe stopped unexpectedly last time{died}, with {} in the preview or being made \
                 ready. Any of them may have caused it, so none is skipped, and the preview is \
                 not opened again.",
                previous.beside.join(" and ")
            )
        } else if previous.gives_up() {
            format!(
                "Strobe stopped unexpectedly twice in a row{died}. It started with no scene: \
                 pick one, and see the crash report in Diagnostics."
            )
        } else {
            match opened {
                Some(name) => format!(
                    "Strobe stopped unexpectedly last time{died}, so that scene was skipped and \
                     {name} opened instead."
                ),
                None => format!(
                    "Strobe stopped unexpectedly last time{died}, so that scene was not reopened."
                ),
            }
        };
        // Point at what it left behind: a crash report, a stall, or the
        // "unexplained" one for an exit nothing saw (R-12, R-17). The crash
        // monitor may still be writing the dead run's report, so the notice
        // is updated if a new one appears in the next few seconds (D956).
        let crashes = strobe_diag::paths::crashes_dir();
        let seen = strobe_diag::report::newest_report(&crashes);
        self.report_watch = Some(crate::runmarker::ReportWatch::new(
            text.clone(),
            seen.clone(),
        ));
        let text = match seen {
            Some(report) => crate::runmarker::with_report(&text, &report),
            None => text,
        };
        log::warn!("{text}");
        self.say(Tone::Warning, text);
    }

    /// Names the dead run's report in the start-up notice once it appears.
    fn watch_for_report(&mut self, dt: f32) {
        let Some(watch) = self.report_watch.as_mut() else {
            return;
        };
        let updated = watch.poll(dt, || {
            strobe_diag::report::newest_report(&strobe_diag::paths::crashes_dir())
        });
        let base = watch.base().to_string();
        if watch.finished() {
            self.report_watch = None;
        }
        // Only while the operator still has that notice up.
        if let Some(text) = updated
            && self
                .notice
                .as_ref()
                .is_some_and(|notice| notice.text.starts_with(&base))
        {
            log::info!("{text}");
            self.say(Tone::Warning, text);
        }
    }

    fn finished(&self) -> bool {
        self.quit || self.screenshot.as_ref().is_some_and(Screenshot::finished)
    }

    fn shutdown(mut self) {
        self.keep_recording();
        // A half-loaded scene's programs go while their context is current.
        self.cancel_loading();
        // Windows ends the process a few seconds into a shutdown (D1291), so
        // what must reach the disk goes first.
        let session_ends = strobe_diag::session_end::requested();
        if let Some(show) = self.stack.show.as_ref() {
            show::autosave::keep(show, self.playlist_ui.dirty);
        }
        if session_ends {
            let kept = crate::session_end::keep(
                &self.data_dir,
                &editor::backup_root(),
                self.editor_doc.as_ref(),
                self.stack
                    .show
                    .as_ref()
                    .filter(|_| self.playlist_ui.dirty)
                    .map(|show| crate::session_end::Unsaved {
                        playlist: show.playlist(),
                        source: show.source(),
                    }),
            );
            if let Some(file) = kept {
                self.ui_state.remember_playlist(&file.display().to_string());
                self.ui_state.save_now();
            }
        }
        // Write the settings if a change is still waiting, off the UI thread.
        self.ui_state.finish();
        // Likewise the mappings and macros, and stop the MIDI and OSC workers.
        self.remote.finish();
        self.palettes.settle();
        if session_ends {
            // The rest may be cut short, and is no crash if it is.
            self.run_marker.clean_exit();
            strobe_diag::crash::say_goodbye();
            self.stack.release();
            return;
        }
        // Drop the phones and stop accepting browser requests before the
        // windows go.
        self.lan.stop_and_wait();
        drop(self.listener);
        self.stack.release();
        // Reaching here is a clean exit: the next start reopens the scene.
        self.run_marker.clean_exit();
    }

    // ------------------------------------------------------- context loss

    /// Makes the context current on `surface`'s window. On failure the
    /// recovery policy hears of it and the caller skips the frame.
    fn make_current(&mut self, surface: Surface) -> bool {
        let result = if self.context_dead {
            Err(INJECTED_LOSS.to_string())
        } else {
            let target = match surface {
                Surface::Output => &self.stack.output,
                Surface::Control => &self.stack.control,
            };
            self.stack.gfx.make_current(target)
        };
        match result {
            Ok(()) => true,
            // The context is not known to be current, so the reset status
            // is not asked for: a GL call without a current context can
            // fault inside the driver.
            Err(error) => {
                // An injected guilty loss stands in for the driver's own
                // answer, which a real one gives only when asked.
                let reset = self.injected_status.filter(|_| self.context_dead);
                self.context_failed(surface, &error, reset);
                false
            }
        }
    }

    /// Presents `surface`'s back buffer; the context must be current on it.
    /// A swap failure asks the driver for the reset status (the context is
    /// current, so it is safe to) and tells the policy.
    fn present(&mut self, surface: Surface, now: Instant) {
        // A frame loop stuck in the swap says so, not "rendering" (D1125).
        strobe_diag::stall::enter(strobe_diag::stall::Phase::Swap);
        let result = {
            let target = match surface {
                Surface::Output => &self.stack.output,
                Surface::Control => &self.stack.control,
            };
            self.stack.gfx.swap_buffers(target)
        };
        match result {
            Ok(()) => {
                self.recovery.handle(now, Event::Presented(surface));
                // A swap that returns at once is not pacing a shown output
                // (R-21): time it while vsync is assumed.
                if surface == Surface::Output
                    && self.output_shown()
                    && self.stack.perf.vsync()
                    && let Some(paced) = self.swap_pacer.swapped(now, self.stack.perf.budget_ms())
                {
                    if paced {
                        log::warn!(
                            "the output's swap does not wait for the display (vsync is off in the \
                             driver, or the compositor does not block): pacing the window to the \
                             display's {:.1} ms instead",
                            self.stack.perf.budget_ms()
                        );
                    } else {
                        log::debug!("the output's swap waits for the display");
                    }
                }
            }
            Err(error) => {
                let gl = self.stack.gfx.gl();
                let reset = gl.has_reset_status().then(|| gl.reset_status());
                self.context_failed(surface, &error, reset);
            }
        }
    }

    /// Reports a failed context call to the policy and acts on its answer.
    fn context_failed(
        &mut self,
        surface: Surface,
        error: &str,
        reset: Option<strobe_gfx::gl::ResetStatus>,
    ) {
        let decision = self.recovery.handle(
            Instant::now(),
            Event::Failed {
                window: surface,
                error,
                reset,
            },
        );
        match decision {
            Decision::RetryNextFrame => {
                log::warn!("{surface} window: {error}; skipping the frame and retrying");
            }
            Decision::Rebuild(rebuild) => self.begin_rebuild(rebuild),
            Decision::GiveUp(reason) => self.give_up(&reason),
            Decision::Continue => {}
        }
    }

    /// Health-checks the driver's reset status, at most once a second, on a
    /// robust context that can be asked. Returns whether a rebuild was
    /// decided (the frame should then be abandoned).
    fn check_reset(&mut self, now: Instant, surface: Surface) -> bool {
        let gl = self.stack.gfx.gl();
        if !self.stack.gfx.robust() || !gl.has_reset_status() || !self.recovery.poll_due(now) {
            return false;
        }
        let status = self.injected_word().unwrap_or_else(|| gl.reset_status());
        self.act_on_reset(now, surface, status)
    }

    /// What the driver of an injected silent loss answers when asked for the
    /// reset status: nothing yet, or the reset it reports late.
    fn injected_word(&self) -> Option<strobe_gfx::gl::ResetStatus> {
        let silenced = self.silenced.as_ref()?;
        let late = match silenced.how {
            fault::Silence::Stuck { late, .. } => late,
            fault::Silence::Lost => None,
        };
        Some(
            if late.is_some_and(|late| silenced.since.elapsed() >= late) {
                strobe_gfx::gl::ResetStatus::Unknown
            } else {
                strobe_gfx::gl::ResetStatus::NoError
            },
        )
    }

    /// `STROBE_FAULT` `stuck-gpu@N` and `silent-loss@N`: from here the GPU
    /// does nothing more for this context and nobody says so (D1170).
    fn silence(&mut self, how: fault::Silence) {
        log::warn!(
            "{}: the GPU stops without a word after {} output frames ({how:?})",
            fault::ENV,
            self.output_frames
        );
        match how {
            fault::Silence::Stuck { timers, .. } => {
                if !timers {
                    self.stack.perf.stop_timing();
                }
                self.stack.perf.stick();
            }
            fault::Silence::Lost => {
                strobe_diag::stall::enter(strobe_diag::stall::Phase::Swap);
                std::thread::sleep(fault::STUCK_SWAP);
            }
        }
        self.silenced = Some(Silenced {
            since: Instant::now(),
            how,
        });
    }

    /// Whether the GPU owes a frame's result, and how many have come.
    fn gpu_look(&self) -> Look {
        Look {
            waiting: self.stack.perf.waiting() || self.pulse.fence.is_some(),
            done: self.stack.perf.results() + self.pulse.done,
            fences: self.prep_fences.len(),
            showing: self.stack.session.is_some()
                || self
                    .stack
                    .show
                    .as_ref()
                    .is_some_and(|show| show.phase() == Phase::Ready),
            drawn: self.output_frames,
        }
    }

    /// Reads the frame fence of a context without timer queries.
    fn read_pulse(&mut self) {
        let stuck = matches!(
            self.silenced,
            Some(Silenced {
                how: fault::Silence::Stuck { .. },
                ..
            })
        );
        if stuck {
            return;
        }
        if let Some(fence) = self.pulse.fence.as_ref()
            && self.stack.gfx.gl().fence_status(fence) == strobe_gfx::gl::FenceStatus::Signaled
        {
            self.pulse.fence = None;
            self.pulse.done += 1;
        }
    }

    /// After a frame on a context without timer queries: reads the last
    /// fence, and queues another once a second.
    fn step_pulse(&mut self, now: Instant) {
        if self.stack.perf.has_timer() || self.pulse.off {
            return;
        }
        self.read_pulse();
        if self.pulse.fence.is_none()
            && self
                .pulse
                .sent
                .is_none_or(|sent| now.saturating_duration_since(sent) >= Duration::from_secs(1))
        {
            self.pulse.sent = Some(now);
            self.pulse.fence = self.stack.gfx.gl().fence().ok();
        }
    }

    /// Once a turn of the event loop, frame or no frame: has the GPU stopped
    /// without anyone saying so ([`crate::gpuwatch`], D1170)? Arithmetic
    /// until work has waited a second with none finished, or the loop was
    /// held for two.
    fn watch_gpu(&mut self, now: Instant) {
        let look = self.gpu_look();
        let Some(ask) = self.gpu_watch.turn(now, look) else {
            return;
        };
        let surface = if self.output_shown() {
            Surface::Output
        } else {
            Surface::Control
        };
        // A failure here is the policy's to count, like any other.
        if !self.make_current(surface) {
            return;
        }
        // An output that draws nothing reads no results either: they may
        // have been ready all along.
        if let Some(change) = self.stack.perf.poll(now) {
            self.scale_changed(&change);
        }
        self.read_pulse();
        let status = self.injected_word().or_else(|| {
            let gl = self.stack.gfx.gl();
            (self.stack.gfx.robust() && gl.has_reset_status()).then(|| gl.reset_status())
        });
        let look = self.gpu_look();
        let gl = self.stack.gfx.gl().clone();
        let silenced = self.silenced.is_some();
        let verdict = self.gpu_watch.judge(ask, look, status, || {
            // It waits for the GPU: a wait that never ends is a lost context
            // to the watchdog.
            strobe_diag::stall::enter(strobe_diag::stall::Phase::Recovery);
            let lands = !silenced && draws_land(&gl);
            strobe_diag::stall::enter(strobe_diag::stall::Phase::Housekeeping);
            lands
        });
        match verdict {
            Verdict::Fine => {
                if ask == Ask::Quiet && look.waiting {
                    log::debug!(
                        "the GPU has finished no frame for {:.1} s; the driver says {}",
                        self.gpu_watch.quiet_for().as_secs_f64(),
                        status.map_or_else(|| "nothing".to_string(), |status| status.to_string())
                    );
                }
            }
            Verdict::Reset(status) => {
                self.act_on_reset(now, surface, status);
            }
            Verdict::Silent(evidence) => {
                log::error!("{evidence}: taking the graphics context as lost (D1170)");
                match self.recovery.handle(
                    now,
                    Event::Silent {
                        window: surface,
                        evidence: &evidence,
                    },
                ) {
                    Decision::Rebuild(rebuild) => self.begin_rebuild(rebuild),
                    Decision::GiveUp(reason) => self.give_up(&reason),
                    Decision::Continue | Decision::RetryNextFrame => {}
                }
            }
            Verdict::ResultsUseless => {
                log::warn!(
                    "the GPU draws, and its frame timings never arrive on this driver: going on \
                     without them (D1170)"
                );
                self.stack.perf.stop_timing();
                self.pulse.off = self.pulse.fence.take().is_some();
            }
        }
    }

    /// Records the loss and asks [`App::settle`] to rebuild. The `Gl` is
    /// marked lost right away, so nothing touches it in the meantime.
    fn begin_rebuild(&mut self, rebuild: Rebuild) {
        if self.rebuild.is_some() {
            return;
        }
        let scene = self.stack.session.as_ref().map(|s| s.name.clone());
        let mut lost = failures::context_lost(&rebuild, self.stack.gfx.backend(), scene.as_deref());
        // A cue that has begun is playing, not being compiled, whatever its
        // precompile left behind (D1125).
        let (_, playing_cue) = self.live_playing_cue();
        let stuck = self.preparing.stuck();
        let (suspects, playing_began) = match stuck {
            Some(one) => (vec![one], false),
            None => self.preparing.suspects_while_playing(
                self.output_frames,
                Instant::now(),
                playing_cue
                    .as_ref()
                    .map(|(name, began)| (name.as_str(), *began)),
            ),
        };
        let text = crate::recovery::loss_cause_text(
            &suspects,
            playing_cue
                .as_ref()
                .filter(|_| playing_began)
                .map(|(name, _)| name.as_str()),
            stuck.is_some(),
        );
        if let Some(text) = text {
            lost = lost.detail("preparing", text);
        }
        failure::report(lost);
        self.stack.gfx.gl().mark_lost();
        self.rebuild = Some(rebuild);
    }

    /// The playlist's live cue, from the show's clock (a hang inside the
    /// cue's first frame stops the loop before [`Self::sync_playing`] has
    /// noted it), and with the frame it began at (D1125).
    fn live_playing_cue(&self) -> (Option<String>, Option<(String, u64)>) {
        let live = self
            .stack
            .show
            .as_ref()
            .filter(|_| self.ready_frames.is_some())
            .and_then(|show| show.clock().current().and_then(|cue| show.cue_scene(cue)))
            .map(str::to_string);
        let playing = crate::recovery::playing_cue(
            live.as_deref(),
            self.playing_started
                .as_ref()
                .map(|(name, frame)| (name.as_str(), *frame)),
            self.output_frames,
        );
        (live, playing)
    }

    /// Ends the run through the existing failure path (a log record and
    /// the startup-failure dialog).
    fn give_up(&mut self, reason: &str) {
        failure::report(
            Failure::new(Subsystem::Context, "recover")
                .detail("backend", failures::backend_label(self.stack.gfx.backend()))
                .message(reason)
                .action("giving up; the app stops"),
        );
        self.stack.gfx.gl().mark_lost();
        self.beyond_recovery = true;
        self.failure = Some(format!(
            "The graphics context was lost and could not be recovered.\n{reason}"
        ));
    }

    /// `scene` begins to be prepared for `job`: a lost context from here on
    /// is blamed on it first (D1060). The session context names it too, so
    /// the stall watchdog's restart skips it and not the scene playing.
    fn prep_begin(&mut self, job: Job, scene: &str) {
        self.preparing.begin(job, scene);
        self.publish_preparing();
        self.preparing_faults(scene);
    }

    /// `STROBE_FAULT`: what happens because `scene` begins to be prepared.
    fn preparing_faults(&mut self, scene: &str) {
        if self.pending_loss.is_none()
            && self.hung_gpu.is_none()
            && let Some(status) = self.faults.lose_while_preparing(scene)
        {
            if let Some(after) = self.faults.lose_hang(scene) {
                // The GPU hangs: nothing signals, and the driver reports the
                // reset only after `after`, with no frames needed (D1116).
                self.hung_gpu = Some(HungGpu {
                    until: Instant::now() + after,
                    status,
                });
            } else {
                // Read right after this scene's preparation, as a driver
                // does when its status is read after each one; later when
                // several are prepared before the next read (`late<N>`),
                // which is what serial preparation removes (D1115).
                let steps = if self.culprits.one_at_a_time() {
                    1
                } else {
                    self.faults.lose_after(scene)
                };
                self.pending_loss = Some(PendingLoss { status, steps });
            }
        }
        if strobe_diag::restart::restarts() == 0 && self.faults.freeze_while_preparing(scene) {
            log::error!(
                "{}: freezing the frame loop for good while {scene} is being prepared",
                fault::ENV
            );
            fault::freeze();
        }
    }

    /// `scene`'s preparation for `job` ends; its GPU work may still be in
    /// flight, so it stays the suspect for a few frames.
    fn prep_end(&mut self, job: Job, scene: &str) {
        self.preparing
            .end(job, scene, self.output_frames, Instant::now());
        self.publish_preparing();
        self.read_reset_status(scene);
        if job == Job::Load {
            // A scene loaded to play draws at full size next: what was
            // prepared before it is settled first (D1125).
            self.settle_preparation(Surface::Output, true);
            if self.stack.show.is_none() {
                self.playing_faults(scene);
            }
        }
    }

    /// After a scene's preparation: queues a fence behind its GPU work and
    /// reads the driver's reset status, where it can be read (a robust
    /// context with the function), so that a loss is seen at the scene that
    /// caused it (D1115). A scene stops being a suspect only when the GPU has
    /// finished its work and a healthy read followed (D1116), see
    /// [`Self::poll_preparation`]. Not in the playing frame path: this runs
    /// only where a scene was just prepared.
    fn read_reset_status(&mut self, scene: &str) {
        if self.rebuild.is_some() || self.context_dead || self.stack.gfx.gl().is_lost() {
            return;
        }
        // Behind the scene's work first, so a loss read late still has it
        // among the suspects, however many frames go by.
        let fenced = if self.status_readable() {
            self.stack.gfx.gl().fence().ok()
        } else {
            None
        };
        if let Some(fence) = fenced {
            // Whether the queue already held a playing scene's frames, which
            // the fence then waits for as well (D1156).
            let playing = self.stack.session.is_some()
                || (self.stack.show.is_some() && self.ready_frames.is_some());
            self.preparing.fenced(scene, playing);
            self.prep_fences.push((scene.to_string(), fence));
        }
        if let Some(pending) = self.pending_loss.as_mut() {
            // An injected loss the driver has not reported yet: nothing is
            // cleared meanwhile.
            pending.steps = pending.steps.saturating_sub(1);
            if pending.steps > 0 {
                return;
            }
            let status = pending.status;
            self.pending_loss = None;
            log::warn!(
                "{}: injected context loss read after a preparation ({} output frames)",
                fault::ENV,
                self.output_frames
            );
            self.realize_injected(status);
            return;
        }
        self.poll_preparation();
    }

    /// Whether the driver's reset status can be asked, or a fault stands in
    /// for a driver that can be.
    fn status_readable(&self) -> bool {
        (self.stack.gfx.robust() && self.stack.gfx.gl().has_reset_status())
            || self.faults.has_preparing_loss()
    }

    /// Ends the suspicion of prepared scenes the GPU has finished with:
    /// polls their fences (zero timeout, never a wait), and once some are
    /// done reads the status; a healthy one clears them (D1116). Called after
    /// each preparation and once a control frame, and does nothing when no
    /// preparation is waiting, so a playing scene asks the driver nothing.
    fn poll_preparation(&mut self) {
        if self.rebuild.is_some() || self.context_dead || self.stack.gfx.gl().is_lost() {
            return;
        }
        if self.pending_loss.is_some() {
            // An injected loss is still to be read: nothing is cleared.
            return;
        }
        let mut hung = false;
        // An injected hang that has ended: the driver now answers every
        // fence as done and reports the reset after, which is what the T480's
        // does (D1125).
        let mut injected_reset: Option<Option<strobe_gfx::gl::ResetStatus>> = None;
        if let Some(hang) = self.hung_gpu.as_ref() {
            if Instant::now() >= hang.until {
                injected_reset = Some(hang.status);
                self.hung_gpu = None;
                log::warn!(
                    "{}: the injected GPU hang ends in a reset ({} output frames)",
                    fault::ENV,
                    self.output_frames
                );
                if self.prep_fences.is_empty() {
                    if let Some(status) = injected_reset {
                        self.realize_injected(status);
                    }
                    return;
                }
            } else {
                hung = true;
            }
        }
        if self.prep_fences.is_empty() || !self.make_current(Surface::Output) {
            return;
        }
        // What the fences say is not believed until the driver's status has
        // been read: after a reset a fence reads signalled or failed whatever
        // it was waiting for, and acting on that first would clear the scene
        // the GPU was stuck on (D1125).
        let mut signalled: Vec<(String, strobe_gfx::gl::Fence)> = Vec::new();
        let mut failed: Vec<(String, strobe_gfx::gl::Fence)> = Vec::new();
        if !hung {
            let gl = self.stack.gfx.gl().clone();
            let fences = std::mem::take(&mut self.prep_fences);
            for (scene, fence) in fences {
                let status = if injected_reset.is_some() {
                    strobe_gfx::gl::FenceStatus::Signaled
                } else {
                    gl.fence_status(&fence)
                };
                match status {
                    strobe_gfx::gl::FenceStatus::Pending => self.prep_fences.push((scene, fence)),
                    strobe_gfx::gl::FenceStatus::Signaled => signalled.push((scene, fence)),
                    strobe_gfx::gl::FenceStatus::Failed => failed.push((scene, fence)),
                }
            }
        }
        if signalled.is_empty() && failed.is_empty() {
            return;
        }
        if let Some(status) = injected_reset {
            self.prep_fences.extend(signalled);
            self.prep_fences.extend(failed);
            self.realize_injected(status);
            return;
        }
        let gl = self.stack.gfx.gl();
        if self.stack.gfx.robust() && gl.has_reset_status() {
            let status = gl.reset_status();
            if status.is_reset() {
                // Kept, unread: the fences stay as the policy found them.
                self.prep_fences.extend(signalled);
                self.prep_fences.extend(failed);
                self.act_on_reset(Instant::now(), Surface::Output, status);
                return;
            }
        }
        for (scene, _) in &signalled {
            self.preparing.work_done(scene);
        }
        for (scene, _) in &failed {
            self.preparing.unfence(scene);
        }
        if signalled.is_empty() {
            return;
        }
        let cleared = self.preparing.healthy();
        if !cleared.is_empty() && log::log_enabled!(log::Level::Debug) {
            let names = cleared
                .iter()
                .map(|(name, took)| format!("{name} ({} ms)", took.as_millis()))
                .collect::<Vec<_>>()
                .join(", ");
            log::debug!(
                "prepare: the driver read the context healthy after the GPU finished {names}; \
                 they are no longer suspects"
            );
        }
    }

    /// Before a scene draws at full size: polls the fences of what was
    /// prepared before it and reads the status, so that the scenes whose GPU
    /// work is done stop being suspects and a hang in this scene's first
    /// draw is its own (D1125). With `wait` the first frame of a show or a
    /// hand load gives the GPU up to [`SETTLE_LIMIT`] to finish; a fence
    /// that is still pending after that is really in flight and stays a
    /// suspect. Never a `glFinish`, and nothing at all when no preparation
    /// left a fence, so a playing scene asks the driver nothing (D497).
    fn settle_preparation(&mut self, surface: Surface, wait: bool) {
        if self.prep_fences.is_empty() {
            return;
        }
        self.poll_preparation();
        if wait {
            let until = Instant::now() + SETTLE_LIMIT;
            while !self.prep_fences.is_empty()
                && self.pending_loss.is_none()
                && self.hung_gpu.is_none()
                && self.rebuild.is_none()
                && !self.context_dead
                && Instant::now() < until
            {
                std::thread::sleep(Duration::from_millis(1));
                self.poll_preparation();
            }
        }
        // The poll made the output's context current: this frame's own.
        self.make_current(surface);
    }

    /// `STROBE_FAULT=ask@N=`: what a person would have clicked (D1182).
    fn ask(&mut self, asked: fault::Asked) {
        log::warn!("{}: {asked:?} is asked for", fault::ENV);
        let (name, preview) = match asked {
            fault::Asked::Load(name) => (name, false),
            fault::Asked::Preview(name) => (name, true),
            fault::Asked::Playlist(file) => return self.load_playlist(Path::new(&file)),
            fault::Asked::Rescan => return self.rescan_library(),
        };
        match self.library.find(&name) {
            Some(index) if preview => self.pending_preview = Some(index),
            Some(index) => self.request_load(index),
            None => log::warn!("{}: no scene called {name}", fault::ENV),
        }
    }

    /// `STROBE_FAULT=lose-context-playing:<scene>`: the context dies at the
    /// first full-size frame of `scene`, as a hang of the playing scene does
    /// right after a precompile (D1125).
    fn playing_faults(&mut self, scene: &str) {
        if self.pending_loss.is_none()
            && self.hung_gpu.is_none()
            && let Some(status) = self.faults.lose_while_playing(scene)
        {
            log::warn!(
                "{}: the context is lost at the first frame of {scene} playing",
                fault::ENV
            );
            self.inject_loss(status);
        }
    }

    /// An injected loss is read: with a status the policy gets it as a
    /// driver's answer; with none the context just dies, as a hang that the
    /// driver gives no word on does (the status stays absent, D1061).
    fn realize_injected(&mut self, status: Option<strobe_gfx::gl::ResetStatus>) {
        match status {
            Some(status) => {
                self.act_on_reset(Instant::now(), Surface::Output, status);
            }
            None => self.inject_loss(None),
        }
    }

    /// Reports a read reset status to the policy and acts on its answer.
    /// Returns whether a rebuild was decided.
    fn act_on_reset(
        &mut self,
        now: Instant,
        surface: Surface,
        status: strobe_gfx::gl::ResetStatus,
    ) -> bool {
        match self.recovery.handle(
            now,
            Event::Reset {
                window: surface,
                status,
            },
        ) {
            Decision::Rebuild(rebuild) => {
                self.begin_rebuild(rebuild);
                true
            }
            Decision::GiveUp(reason) => {
                self.give_up(&reason);
                true
            }
            Decision::Continue | Decision::RetryNextFrame => false,
        }
    }

    /// Ends whatever `job` had under way.
    fn prep_end_job(&mut self, job: Job) {
        self.preparing
            .end_job(job, self.output_frames, Instant::now());
        self.publish_preparing();
    }

    /// `job` gives way to a playlist or a load: nothing of its scene is
    /// drawn or built until it goes on, which may be hours, so it is not being
    /// prepared meanwhile. It used to be blamed for whatever the show met, and
    /// a playlist that is prepared one scene at a time waited for it for ever
    /// (D1182). [`Preparing::begin`] says when it goes on.
    fn pause(&mut self, job: Job) {
        if self.rebuild.is_none() && self.preparing.works_on(job) {
            self.prep_end_job(job);
        }
    }

    /// Writes the scene being prepared into the session context when it
    /// changes, for the crash report and the watchdog.
    fn publish_preparing(&mut self) {
        let now = Instant::now();
        match self.preparing.publish(self.output_frames, now) {
            Some(Some(name)) => context::set(context::PREPARING, name),
            Some(None) => context::remove(context::PREPARING),
            None => {}
        }
        match self.preparing.publish_too(self.output_frames, now) {
            Some("") => context::remove(context::PREPARING_TOO),
            Some(names) => context::set(context::PREPARING_TOO, names),
            None => {}
        }
        // The scene in the preview, or mixed from it into the output, for as
        // long as it is drawn: one that hangs may do so after minutes (D1182).
        let live = self.stack.session.as_ref().map(|scene| scene.name.as_str());
        let previewed = self
            .stack
            .preview
            .as_ref()
            .filter(|_| self.deck_drawn || self.stack.previewing(now).is_some())
            .map(|scene| scene.name.as_str())
            .filter(|name| Some(*name) != live);
        if previewed != self.previewed_said.as_deref() {
            self.previewed_said = previewed.map(str::to_string);
            match self.previewed_said.as_deref() {
                Some(name) => context::set(context::PREVIEWED, name),
                None => context::remove(context::PREVIEWED),
            }
            self.run_marker.previewing(self.previewed_said.as_deref());
        }
    }

    /// Whether the output is dark, for a replacement to keep.
    fn note_blackout(&self) {
        if self.blackout {
            context::set(context::BLACKOUT, "on");
        } else {
            context::remove(context::BLACKOUT);
        }
    }

    /// `STROBE_FAULT`: the context dies as if the driver had reset it.
    fn inject_loss(&mut self, status: Option<strobe_gfx::gl::ResetStatus>) {
        log::warn!(
            "{}: injected context loss after {} output frames",
            fault::ENV,
            self.output_frames
        );
        self.stack.gfx.gl().mark_lost();
        self.context_dead = true;
        self.injected_status = status;
    }

    /// Replaces the lost context: drops everything bound to it, builds a
    /// new context and windows on `first.backend` (or, if that fails and the
    /// policy says so, the next backend), and puts the show back. See the
    /// module docs for the steps. An `Err` is the final failure message.
    fn recover(mut self, event_loop: &ActiveEventLoop, first: Rebuild) -> Result<Self, String> {
        strobe_diag::stall::beat(strobe_diag::stall::Phase::Recovery);
        let started = Instant::now();
        let before = self.stack.gfx.backend();
        let scene = self.stack.session.as_ref().map(|s| s.name.clone());
        self.keep_recording();
        // A playlist is reloaded from where it was; its single-scene
        // fallback below would only load a second copy.
        let reload = self.stack.show.as_ref().map(Show::reload_spec);
        let daily_run = self
            .stack
            .show
            .as_ref()
            .map(Show::daily_run)
            .unwrap_or_default();
        let reload_running = reload.is_some();
        // What the operator did to the live scene since its cue started goes
        // back on it, as it does after a crash (P-12, D1142).
        let live_targets = self
            .stack
            .session
            .as_ref()
            .zip(self.stack.show.as_ref())
            .filter(|_| reload_running)
            .map(|(session, show)| (session.name.clone(), show.operators_targets(session)));
        // A playlist opened over the one playing was compiling in the context
        // that is gone: it starts over in the new one.
        let staged = self
            .stack
            .incoming
            .as_ref()
            .map(|incoming| (incoming.path.clone(), incoming.show.playlist().clone()));
        let playlist_name = reload
            .as_ref()
            .map(|(_, playlist, _)| playlist.name.clone());
        // A scene the driver blames for the loss, or that has lost the
        // context twice, is not loaded into the new one (R-11): it would
        // only take the new context down too.
        // Whom to blame (D1060): the scene being prepared, or just prepared
        // with its GPU work maybe in flight, before the one playing.
        // The playing cue's scene is not one of them: its preparation ended
        // before its first draw, and a loss since is its own (D1125).
        let (live_cue, playing_cue) = self.live_playing_cue();
        let blame_scene = live_cue.clone().or_else(|| scene.clone());
        let (suspects_now, playing_began) = self.preparing.suspects_while_playing(
            self.output_frames,
            started,
            playing_cue
                .as_ref()
                .map(|(name, began)| (name.as_str(), *began)),
        );
        // A GPU runs one queue in order: the earliest fence that never
        // signalled is the work it was stuck on, and the scenes after it
        // only wait behind it (D1125).
        let stuck = self
            .preparing
            .stuck()
            .map(|(job, name)| (job, name.to_string()));
        let playing_began = playing_began && stuck.is_none();
        let suspects: Vec<(Job, String)> = match &stuck {
            Some(one) => vec![one.clone()],
            None => suspects_now
                .into_iter()
                .map(|(job, name)| (job, name.to_string()))
                .collect(),
        };
        // One suspect is blamed; several blame nobody (D1115).
        let suspect = match suspects.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        };
        let was_stopped = self.culprits.prepare_stopped();
        let suspect_refs: Vec<(Job, &str)> = suspects
            .iter()
            .map(|(job, name)| (*job, name.as_str()))
            .collect();
        // A fade has two scenes on the GPU, and a staged scene mixed in one
        // more: the playing one is not looked at alone then (D1175).
        let on_air = self.on_air.at_loss(blame_scene.as_deref());
        let fading = on_air.len() > 1 && stuck.is_none();
        // A playlist's live cue is the playing scene too: a loss with
        // nothing prepared before it is its own, and counts (D1125).
        let blame = match suspect_refs.as_slice() {
            [one] if stuck.is_some() => self.culprits.blame_stuck(
                *one,
                blame_scene.as_deref(),
                true,
                first.cause.reset_status(),
            ),
            // Several scenes on the output and nothing being prepared: they
            // are judged together below (D1175).
            [] if fading
                && first.cause.reset_status() != Some(strobe_gfx::gl::ResetStatus::Innocent) =>
            {
                Blame::Nobody
            }
            _ => self.culprits.blame_among(
                &suspect_refs,
                blame_scene.as_deref(),
                true,
                first.cause.reset_status(),
            ),
        };
        let mut culprit = matches!(blame, Blame::Playing { quarantined: true });
        let on_air_blame = if fading && (suspects.is_empty() || playing_began) {
            self.culprits
                .lost_on_air(&on_air, first.cause.reset_status())
        } else {
            OnAirBlame::Nobody
        };
        if !fading
            && playing_began
            && !suspects.is_empty()
            && let Some(name) = blame_scene.as_deref()
        {
            // Others are still unresolved, so nobody was blamed above; the
            // playing scene still lost the context with them, and counts.
            culprit |= self
                .culprits
                .lost_while_playing(name, first.cause.reset_status());
        }
        // Whoever is set aside for this loss: the playing scene, or one that
        // was on the output with it.
        let set_aside = match &on_air_blame {
            OnAirBlame::SetAside(name) => Some(name.clone()),
            OnAirBlame::Nobody | OnAirBlame::Several(_) => blame_scene.clone().filter(|_| culprit),
        };
        culprit = set_aside.is_some() && set_aside == blame_scene;
        // Not when it is mixed into the output, nor when it is the live one too.
        let in_preview = self
            .stack
            .preview
            .as_ref()
            .filter(|_| !self.deck_drawn)
            .map(|scene| scene.name.clone())
            .filter(|name| Some(name) != blame_scene.as_ref());
        if let OnAirBlame::Several(names) = &on_air_blame {
            log::warn!(
                "the context was lost with {}: it cannot be put down to one of them, and none is \
                 set aside ({})",
                crate::onair::places(names, in_preview.as_deref()),
                if in_preview.is_some() {
                    "D1182"
                } else {
                    "D1175"
                }
            );
        }
        if reload_running && let Some(name) = set_aside.as_deref() {
            // The show is loaded again below: the cue that took the context
            // down is passed over, with words that say it was playing.
            log::warn!(
                "{name} was {} when the context was lost, twice or by the driver's word: it is set aside and its cue is passed over",
                if in_preview.as_deref() == Some(name) {
                    "in the preview"
                } else {
                    "on the output"
                }
            );
            strobe_diag::restart::quarantine_while_playing(name);
        }
        if let Blame::Prepared {
            scene: name,
            quarantined,
            ..
        } = &blame
        {
            // Before anything is prepared again. A second loss or a guilty
            // one quarantines (a replacement inherits it, a cue is passed
            // over); the first only defers it (D1061).
            if *quarantined {
                strobe_diag::restart::quarantine_after_lost_context(name);
            } else {
                strobe_diag::restart::defer_preparing(name);
            }
        }
        // The scene in preparation at a second loss is left out for the run,
        // whatever the driver said (D1113): nothing blames it and nothing
        // is saved, so no path prepares or loads it again in this process.
        if let Some((_, name)) = suspect.as_ref()
            && self.culprits.left_out(name)
        {
            strobe_diag::restart::leave_out(name);
        }
        // A scene that was just loaded to play, and is now out, is not
        // loaded into the new context: it would only take that down too.
        let playing_out = scene.as_deref().is_some_and(|name| {
            strobe_diag::restart::is_left_out(name)
                || (suspect.as_ref().is_some_and(|(_, hit)| hit == name)
                    && strobe_diag::restart::is_quarantined(name))
        });
        // What the operator is told (D1175): whoever is set aside, before
        // whoever is only suspected.
        let told = match (&set_aside, &on_air_blame, &blame) {
            (Some(name), _, _) => Told::SetAside(name.clone()),
            (None, OnAirBlame::Several(names), _) => {
                Told::Several(crate::onair::places(names, in_preview.as_deref()))
            }
            (None, OnAirBlame::Nobody | OnAirBlame::SetAside(_), blame) => match blame {
                Blame::Playing { .. } => blame_scene.clone().map_or(Told::Nobody, Told::Once),
                Blame::Prepared { .. } | Blame::Several { .. }
                    if playing_began
                        && first.cause.reset_status()
                            != Some(strobe_gfx::gl::ResetStatus::Innocent) =>
                {
                    blame_scene.clone().map_or(Told::Nobody, Told::Once)
                }
                Blame::Prepared {
                    scene, quarantined, ..
                } => Told::MadeReady {
                    scene: scene.clone(),
                    set_aside: *quarantined || strobe_diag::restart::is_left_out(scene),
                },
                Blame::Innocent { .. } | Blame::Several { .. } | Blame::Nobody => Told::Nobody,
            },
        };
        // A scene somebody asked for that is not up yet is asked for again,
        // with the preset or the controls it was to get, unless it is the one
        // the loss is put down to (D1205).
        let asked = self
            .pending_load
            .take()
            .or_else(|| {
                self.loading
                    .as_ref()
                    .map(|loading| loading.scene.dir().to_path_buf())
            })
            .and_then(|dir| {
                let index = self.library_index_of(&dir)?;
                Some((dir, self.library.entries.get(index)?.name.clone()))
            });
        let asked_with = (self.pending_preset.take(), self.pending_restore.take());
        let asks_again = asked.as_ref().is_some_and(|(_, name)| {
            let out = strobe_diag::restart::is_left_out(name)
                || strobe_diag::restart::is_quarantined(name)
                || set_aside.as_ref() == Some(name);
            crate::recovery::ask_again(name, &blame, out)
        });
        // What was being prepared died with the context.
        self.preparing.clear();
        self.prep_fences.clear();
        self.pulse = Pulse::default();
        self.silenced = None;
        self.hung_gpu = None;
        self.pending_loss = None;
        self.publish_preparing();
        let carried = Carried {
            layout: Layout::again(
                self.stack.output.window().fullscreen(),
                self.output_visible,
                self.ui_state.custom_title_bar,
                [self.output_place, self.control_place],
                &event_loop
                    .available_monitors()
                    .map(|monitor| Screen {
                        position: monitor.position().into(),
                        size: monitor.size().into(),
                    })
                    .collect::<Vec<_>>(),
            ),
            control_minimised: self.stack.control.window().is_minimized() == Some(true),
            playing: self
                .playing
                .filter(|_| reload.is_none() && !culprit && !playing_out)
                .map(|index| {
                    let session = self.stack.session.as_ref();
                    Resume {
                        index,
                        time: session.map_or(self.start_time, Session::time),
                        controls: session.map(Session::control_targets).unwrap_or_default(),
                    }
                }),
            scale: self.render_scale,
            start: PerfStart {
                max: self.stack.perf.max(),
                adaptive: self.stack.perf.enabled(),
            },
        };

        self.stack.gfx.gl().mark_lost();
        let old = self.stack;
        // ANGLE's display holds the Direct3D device that a reset removed: it
        // is ended once the old context and windows are gone, so the new
        // context gets a fresh device (R-07, D984).
        let retired = old.gfx.retired_display();
        let before_release = started.elapsed();
        old.release();
        let released = started.elapsed();
        if let Some(display) = retired.filter(|_| before == Backend::Angle) {
            display.terminate();
        }

        let mut attempt = first;
        let (stack, done) = loop {
            // Each attempt has the watchdog's patience to itself; one that
            // never comes back is a lost context to it (D1170).
            strobe_diag::stall::beat(strobe_diag::stall::Phase::Recovery);
            let backend = attempt.backend;
            log::info!(
                "rebuilding the GL context on {}{}",
                failures::backend_label(backend),
                if attempt.failover { " (fail-over)" } else { "" }
            );
            if !attempt.wait.is_zero() {
                log::info!(
                    "waiting {} ms before the rebuild: the driver needs a moment after a reset",
                    attempt.wait.as_millis()
                );
                std::thread::sleep(attempt.wait);
            }
            let opened = if self.faults.rebuild_fails(backend) {
                Err(format!(
                    "injected fault ({}): rebuilding on {} fails",
                    fault::ENV,
                    failures::backend_label(backend)
                ))
            } else {
                Stack::open(
                    event_loop,
                    GlChoice::Only(backend),
                    &carried.layout,
                    carried.start,
                    self.ui_state.palette(),
                    &self.proxy,
                )
            };
            match opened {
                Ok(stack) => {
                    self.recovery.handle(
                        Instant::now(),
                        Event::Rebuilt {
                            backend,
                            error: None,
                        },
                    );
                    break (stack, attempt);
                }
                Err(error) => {
                    let decision = self.recovery.handle(
                        Instant::now(),
                        Event::Rebuilt {
                            backend,
                            error: Some(&error),
                        },
                    );
                    failure::report(failures::context_rebuild_failed(
                        backend, &error, before, &decision,
                    ));
                    match decision {
                        Decision::Rebuild(next) => attempt = next,
                        Decision::GiveUp(reason) => {
                            return Err(format!(
                                "The graphics context was lost and could not be recovered.\n{reason}"
                            ));
                        }
                        Decision::Continue | Decision::RetryNextFrame => {
                            return Err(format!(
                                "The graphics context was lost and could not be recovered.\n{error}"
                            ));
                        }
                    }
                }
            }
        };

        // The context is up; what follows may compile scenes for a while.
        strobe_diag::stall::beat(strobe_diag::stall::Phase::Load);
        let opened_at = started.elapsed();
        let now = Instant::now();
        let mut running = Self {
            proxy: self.proxy,
            gl_summary: stack.summary(),
            stack,
            context_dead: false,
            report_watch: None,
            injected_status: None,
            rebuild: None,
            pending_resize: None,
            resize_now: false,
            resize_backoff: ResizeBackoff::default(),
            next_output: now,
            next_control: now,
            // The old control window's unanswered request died with it.
            control_drive: ControlDrive::default(),
            output_drive: ControlDrive::with_patience(OUTPUT_PATIENCE),
            gpu_watch: GpuWatch::default(),
            on_air: OnAir::default(),
            fade_faulted: false,
            // So did both windows' focus; the new ones report their own.
            output_focused: false,
            control_focused: false,
            // The preview and a load that was waiting belonged to the lost
            // context; the scene that was playing is reloaded below.
            preview_index: None,
            preview_stamp: None,
            pending_preview: None,
            deck: crate::deck::Deck::default(),
            controls_staged: false,
            deck_sized: false,
            deck_drawn: false,
            deck_commit: false,
            // The frame it was stopped on went with the context (D1342).
            pause: Pause::default(),
            pending_load: None,
            // Its programs died with the lost context.
            loading: None,
            pending_targets: live_targets,
            targets_due: 5.0,
            targets_sent: String::new(),
            last_cue: None,
            playing_started: None,
            settle_since: None,
            settle_warned: false,
            ready_frames: None,
            live_stamp: None,
            ..self
        };
        // The new output window opened at the ordinary level.
        running.apply_levels();
        if running.output_visible && running.out_window.minimised() {
            // It goes back to where the operator had it, down in the taskbar.
            running.stack.output.window().set_minimized(true);
        }
        if carried.control_minimised {
            // So do the controls, which on a single screen would come up over
            // the output (D1295).
            running.stack.control.window().set_minimized(true);
        }
        log::info!("GL: {}", running.gl_summary);
        // The new control window has a new egui context and painter: the
        // thumbnails uploaded through the old one are not in it (D550).
        // Nor are the interface size and the density (D1267).
        running.ui_state.context_changed();
        // The Spout sender went with the old context (D573).
        running.share.context_changed();
        // So did the VR session (D760).
        #[cfg(feature = "vr")]
        if let Some(vr) = running.vr.as_mut() {
            vr.context_changed();
        }
        running.stack.perf.resume_scale(carried.scale);
        running.refresh_monitors(event_loop);
        let prepared_note = running.blame_preparation(&blame, was_stopped);
        if let Some((source, playlist, point)) = reload {
            // The show's scenes died with the context: compile them again
            // and carry on from the cue that was playing.
            running.start_show(source, playlist, point);
            if let Some(show) = running.stack.show.as_mut() {
                show.carry_on();
                show.follow_run(daily_run);
            }
        }
        if let Some((path, playlist)) = staged {
            running.stage_playlist(&path, playlist);
        }
        if culprit || playing_out {
            // Nothing plays until someone picks a scene: a blank output is
            // better than the scene that just took the context down.
            running.playing = None;
        }
        if let Some(name) = set_aside.as_deref()
            && let Some(index) = running
                .library
                .entries
                .iter()
                .position(|entry| entry.name == name)
        {
            running.set_health(
                index,
                Health::Failed(
                    "it made the graphics card stop, so it is set aside for this run".to_string(),
                ),
            );
        }
        let reloaded = match carried.playing {
            Some(resume) => {
                running.load_from(resume.index, resume.time);
                if let Some(session) = running.stack.session.as_mut() {
                    session.restore_control_targets(&resume.controls);
                }
                running.stack.session.is_some()
            }
            None => false,
        };
        // The playing scene is not loaded again: the one before it comes
        // back, one step (D1114).
        let back = if scene.is_some() {
            running.back_to_earlier(reloaded, reload_running)
        } else {
            None
        };
        let elapsed = started.elapsed();
        log::info!(
            "recovery took {} ms: {} ms before the old context was dropped, {} ms dropping it, \
             {} ms opening the new one, {} ms putting the show back",
            elapsed.as_millis(),
            before_release.as_millis(),
            released.saturating_sub(before_release).as_millis(),
            opened_at.saturating_sub(released).as_millis(),
            elapsed.saturating_sub(opened_at).as_millis()
        );
        failure::report(failures::context_rebuilt(
            &done,
            before,
            elapsed.as_millis(),
            scene.as_deref(),
            reloaded,
            back.as_deref(),
            playlist_name.as_deref(),
        ));
        if let Some(note) = prepared_note.as_deref() {
            log::info!("recovery:{note}");
        }
        let mut text = recovered_text(&told, elapsed.as_secs_f64(), reload_running);
        if !reloaded && !reload_running && scene.is_some() {
            text.push_str(&match back.as_deref() {
                Some(back) => format!(" {back}, the scene before it, is on the output again."),
                None => " The output is black: pick a scene.".to_string(),
            });
        }
        if let Some((dir, name)) = asked {
            if asks_again {
                log::info!("{name} was being loaded when the context was lost: asked for again");
                running.pending_load = Some(dir);
                (running.pending_preset, running.pending_restore) = asked_with;
            } else {
                text.push_str(&format!(
                    " {name} was being loaded and is not on the output: ask for it again to try it."
                ));
            }
        }
        running.told_of_recovery(text);
        log::info!(
            "Output recovered on {} in {} ms{}",
            failures::backend_label(running.stack.gfx.backend()),
            elapsed.as_millis(),
            match (&scene, reloaded) {
                (Some(name), true) => format!("; {name} reloaded"),
                (Some(_), false) if reload_running => format!(
                    "; playlist \"{}\" loads again from where it was",
                    playlist_name.as_deref().unwrap_or_default()
                ),
                (Some(name), false) => format!(
                    "; {name} could not be reloaded{}",
                    back_note(back.as_deref())
                ),
                (None, _) => String::new(),
            }
        );
        // The prerendered scenes died with the context too.
        running.plan_prerender();
        Ok(running)
    }

    /// Tells the operator of a recovery (D1175): on the banner, counted in the
    /// title bar until it is seen, and kept in Diagnostics for the run.
    fn told_of_recovery(&mut self, text: String) {
        /// A show that recovers more often than this has said enough.
        const KEPT: usize = 20;
        log::warn!("told the operator: {text}");
        let seconds = self.local_date.now()[3] as u32;
        if self.recoveries.len() >= KEPT {
            self.recoveries.remove(0);
        }
        self.recoveries.push((
            format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60),
            text.clone(),
        ));
        self.say(Tone::Warning, text);
        self.recovered_at = self.notice.as_ref().map(|notice| notice.since);
    }

    /// After a frame: which scenes it put on the output, for a loss that finds
    /// more than one (D1175), and who has got past the point of an earlier one.
    fn note_on_air(&mut self) {
        let frame = self.output_frames;
        let stack = &self.stack;
        let live = stack
            .session
            .as_ref()
            .map(|session| (session.name.as_str(), session.time()));
        let leaving = stack.show.as_ref().and_then(Show::fading_out).or_else(|| {
            stack
                .hand_fade
                .as_ref()
                .map(|fade| (fade.old.name.as_str(), fade.old.time()))
        });
        let staged = stack
            .preview
            .as_ref()
            .filter(|_| self.deck_drawn)
            .map(|staged| (staged.name.as_str(), staged.time()));
        // A preview is drawn on the same GPU, in the control window: one that
        // hangs there is not the live scene's doing (D1182).
        let previewed = stack
            .previewing(Instant::now())
            .map(|scene| (scene.name.as_str(), scene.time()));
        // Only a GPU that is finishing frames says that a scene got past.
        let clearing =
            self.culprits.suspects_on_air() && self.gpu_watch.quiet_for() < Duration::from_secs(1);
        for (name, clock) in [live, leaving, staged, previewed].into_iter().flatten() {
            self.on_air.drawn(name, clock, frame);
            if clearing {
                self.culprits.survived(name, clock);
            }
        }
        self.on_air.end_frame(frame);
        let fault = match leaving {
            Some((name, _)) if !std::mem::replace(&mut self.fade_faulted, true) => {
                self.faults.lose_while_fading(name)
            }
            Some(_) => None,
            None => {
                self.fade_faulted = false;
                None
            }
        };
        if let Some(status) = fault {
            log::warn!("{}: the context is lost during a fade", fault::ENV);
            self.realize_injected(status);
        }
    }

    /// Puts the scene that was on the output before the playing one back,
    /// when a recovery did not load the playing scene again (D1114): with
    /// its controls as they were, one step only (`earlier` is used up, so a
    /// loss of this scene too ends in black), never with a playlist (its
    /// clock decides), and never a scene that is left out, quarantined or
    /// failed. Returns its name.
    fn back_to_earlier(&mut self, playing_back: bool, playlist: bool) -> Option<String> {
        if playing_back || playlist {
            // Kept for a later recovery.
            return None;
        }
        let earlier = self.earlier.take();
        let found = earlier.as_ref().and_then(|earlier| {
            let index = self.library_index_of(&earlier.dir)?;
            let name = self.library.entries.get(index)?.name.clone();
            Some((index, name))
        });
        let unusable = |name: &str| {
            strobe_diag::restart::is_quarantined(name)
                || strobe_diag::restart::is_left_out(name)
                || found.as_ref().is_some_and(|(index, _)| {
                    matches!(self.health.get(*index), Some(Health::Failed(_)))
                })
        };
        let name = crate::recovery::back_to(
            playing_back,
            playlist,
            found.as_ref().map(|(_, name)| name.as_str()),
            unusable,
        )?
        .to_string();
        let (index, _) = found?;
        let earlier = earlier?;
        log::info!("{name}, the scene before it, goes back on the output");
        self.pending_restore = Some((earlier.dir, earlier.snapshot));
        self.load_from(index, self.start_time);
        self.pending_restore = None;
        self.stack.session.is_some().then_some(name)
    }

    /// Acts on a loss blamed on a scene being prepared (D1060): its row
    /// says so, the prerender carries on after it, and the log and the
    /// operator are told in words. Returns the sentence the notice adds.
    /// The scene is already in `strobe_diag::restart`'s quarantine, which is
    /// what keeps the prerender, the thumbnail pass and a playlist's
    /// precompile off it; a load by hand is not refused.
    ///
    /// `was_stopped` is whether background preparation had already stopped
    /// before this loss, so that it is said once.
    fn blame_preparation(&mut self, blame: &Blame, was_stopped: bool) -> Option<String> {
        let (scene, job, losses, driver, quarantined) = match blame {
            Blame::Prepared {
                scene,
                job,
                losses,
                driver,
                quarantined,
            } => (scene, job, losses, driver, *quarantined),
            Blame::Innocent { preparing } => {
                log::info!(
                    "the driver says another context caused the reset: no scene is blamed, \
                     and none is counted against"
                );
                let mut note = " The driver said another program caused it, so no scene is blamed."
                    .to_string();
                if let Some((job, scene)) = preparing {
                    if self.culprits.left_out(scene) {
                        let text = format!(
                            "{scene} was in preparation (being {}) at each of {} resets the driver said another program caused, so it is skipped for this run: not blamed, not quarantined, nothing saved",
                            job.doing(),
                            crate::recovery::SCENE_PREPARATION_LIMIT
                        );
                        log::warn!("prepare: {text}");
                        if let Some(index) = self
                            .library
                            .entries
                            .iter()
                            .position(|entry| entry.name == *scene)
                        {
                            self.set_health(
                                index,
                                Health::Skipped(format!(
                                    "the driver said another program caused the resets while it was being {}; it is skipped for this run",
                                    job.doing()
                                )),
                            );
                        }
                        note.push_str(&format!(
                            " {scene} was being {} each time, so it is skipped for this run (a playlist passes over its cue).",
                            job.doing()
                        ));
                    }
                    note.push_str(&self.prepare_limit_note(was_stopped).unwrap_or_default());
                }
                return Some(note);
            }
            Blame::Several { scenes } => {
                let names = scenes
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                log::warn!(
                    "prepare: the context was lost with {} scenes prepared since it was last \
                     known to be healthy ({names}); the loss cannot name one, so nobody is \
                     blamed, and preparing goes one scene at a time for the rest of this run",
                    scenes.len()
                );
                failure::report(failures::prepare_unclear(&names));
                let mut note = format!(
                    " The driver reported it only after {} scenes had been prepared ({names}), so none is blamed; scenes are prepared one at a time from here, so the next loss names one.",
                    scenes.len()
                );
                note.push_str(&self.prepare_limit_note(was_stopped).unwrap_or_default());
                return Some(note);
            }
            Blame::Playing { .. } | Blame::Nobody => return None,
        };
        let entry = self
            .library
            .entries
            .iter()
            .position(|entry| entry.name == *scene);
        if let Some(index) = entry {
            let dir = self.library.entries.get(index).map(|e| e.dir.clone());
            self.prerender_resume = dir;
            let health = if quarantined {
                Health::Failed(format!(
                    "it made the GPU context fail while it was being {}, twice or by the driver's word, so it is not prepared again; load it by hand if you must",
                    job.doing()
                ))
            } else {
                Health::Skipped(format!(
                    "the GPU context was lost while it was being {}; it is skipped when preparing ahead for the rest of this run, and plays when it is asked for",
                    job.doing()
                ))
            };
            self.set_health(index, health);
        }
        let stopped = self.culprits.prepare_stopped();
        failure::report(failures::prepare_blamed(
            scene,
            *job,
            *losses,
            *driver,
            quarantined,
            stopped,
        ));
        let mut note = if quarantined {
            format!(
                " It happened while {scene} was being {}, for the second time or by the driver's word: {scene} is not prepared again, and a playlist passes it over (you can still load it by hand).",
                job.doing()
            )
        } else {
            format!(
                " It happened while {scene} was being {}: {scene} is skipped when preparing ahead for the rest of this run, and still plays when it is asked for.",
                job.doing()
            )
        };
        note.push_str(&self.prepare_limit_note(was_stopped).unwrap_or_default());
        Some(note)
    }

    /// Says once, in the log and for the operator's notice, that preparing
    /// in the background stops: when the loss just counted reached a limit
    /// ([`crate::recovery::Culprits::prepare_stopped`], D1062).
    fn prepare_limit_note(&self, was_stopped: bool) -> Option<String> {
        if was_stopped || !self.culprits.prepare_stopped() {
            return None;
        }
        log::warn!(
            "prepare: the graphics driver keeps resetting while scenes are being prepared; \
             preparing in the background stops for this run (a scene still compiles when it is loaded)"
        );
        Some(
            " The graphics driver keeps resetting while scenes are prepared ahead, so Strobe stops doing it for this run; each scene compiles when you load it."
                .to_string(),
        )
    }

    // ----------------------------------------------------------- scheduling

    /// Requests redraws for whichever windows are due; returns when to wake.
    fn schedule(&mut self, event_loop: &ActiveEventLoop) -> Instant {
        let now = Instant::now();
        if self.rebuild.is_some() {
            // `App::settle` runs right after this and rebuilds.
            return now;
        }
        self.look_at_output();
        self.watch_gpu(now);
        if self.rebuild.is_some() || self.failure.is_some() {
            return now;
        }
        self.control_drive.pass();
        let windowed = self.output_windowed();
        self.control_drive.set_in_view(windowed);
        self.output_drive.pass();
        if let Some(shot) = self.screenshot.as_mut()
            && shot.give_up_control(now)
        {
            log::warn!(
                "screenshot: the control window drew nothing for {} s after the output \
                 capture (minimised, or not painted over Remote Desktop); ending with \
                 {} only",
                crate::screenshot::CONTROL_DEADLINE.as_secs(),
                shot.path(Target::Output).display()
            );
        }
        if now.duration_since(self.last_monitor_refresh) >= MONITOR_REFRESH {
            self.refresh_monitors(event_loop);
        }
        self.flush_drops();
        self.poll_watch(now);
        self.drain_imports();
        self.pump_batch();
        self.step_pack();
        self.stack.gfx.gl().picture_is_live(self.picture_is_live());
        self.step_prerender(now);
        self.draw_undrawn(now);
        self.end_rest(now);
        self.step_thumbnails();
        self.store_pictures();
        self.poll_generate();
        self.take_preset_outcomes();
        if let Some(problem) = self.palettes.poll() {
            log::warn!("{problem}");
            self.say(Tone::Warning, problem);
        }
        // A load goes on at the output's rate, not at that of a control window
        // nobody sees: twice a second behind a fullscreen output.
        if now >= self.next_output && self.loading.is_some() {
            self.poll_loading();
            if self.rebuild.is_some() {
                return Instant::now();
            }
        }
        if now >= self.next_output {
            // A minimised output gets no `RedrawRequested` and has nothing
            // to swap to: its frames run from here as if it were hidden, so
            // the show goes on (D1176), and a headset with it (D760).
            if self.output_shown() {
                self.stack.output.window().request_redraw();
                self.next_output = now
                    + if self.swap_pacer.paced() {
                        hidden_period(self.stack.perf.budget_ms())
                    } else {
                        OUTPUT_PERIOD
                    };
                // Windows can stop painting the output as it does the
                // control window (D290): its frames then run from here, so
                // that the show goes on and a lost context is noticed.
                match self.output_drive.due(now) {
                    ControlStep::Request => {}
                    ControlStep::TakeOver { waited, times } => {
                        if times == 1 {
                            log::warn!(
                                "output window: no paint from Windows for {} ms; the event \
                                 loop runs its frames until one comes (D1170)",
                                waited.as_millis()
                            );
                        }
                        self.redraw_output();
                    }
                    ControlStep::RunHere => self.redraw_output(),
                }
                if self.rebuild.is_some() {
                    return Instant::now();
                }
            } else {
                // A hidden window may never be sent `RedrawRequested`, and
                // there is no swap to pace on, so the scene frame runs from
                // here, on the schedule of the output monitor's refresh.
                self.scene_frame(Surface::Control);
                self.next_output = (self.next_output + hidden_period(self.stack.perf.budget_ms()))
                    .max(Instant::now());
                // A running headset paces the frame itself, in xrWaitFrame (D760).
                if self.vr_paces() {
                    self.next_output = Instant::now();
                }
                if self.rebuild.is_some() {
                    return Instant::now();
                }
            }
        }
        if self.desktop_controller.active()
            && !self.control_unseen()
            && (std::mem::take(&mut self.control_input) | self.desktop_controller.needs_redraw())
        {
            // The viewer redraws for something new, never faster than the
            // ordinary window (D302).
            self.next_control = self.next_control.min(self.control_asked + CONTROL_PERIOD);
        }
        if now >= self.next_control {
            self.control_asked = now;
            self.stack.control.window().request_redraw();
            // A minimised window has nothing to draw: its frame runs only
            // the parts that do not draw (D314), and a screenshot captures
            // only what was painted.
            let minimized = self.control_minimized();
            let step = if minimized || self.screenshot.is_some() {
                ControlStep::Request
            } else {
                self.control_drive.due(now)
            };
            let period = control_period(ControlFacts {
                unseen: self.control_unseen(),
                streaming: self.lan.desktop().is_some_and(|desktop| desktop.active()),
                painting: self
                    .lan
                    .desktop()
                    .is_some_and(|desktop| desktop.paint_generation().is_some()),
                slow: self.control_pacer.is_slow(),
                viewing: self.desktop_controller.active(),
            });
            self.next_control = now + period;
            if minimized && self.screenshot.is_none() {
                self.control_chores(now);
                if self.rebuild.is_some() {
                    return Instant::now();
                }
            }
            let run_here = match step {
                ControlStep::Request => false,
                ControlStep::TakeOver { waited, times } => {
                    let level = if times == 1 {
                        log::Level::Info
                    } else {
                        log::Level::Debug
                    };
                    log::log!(
                        level,
                        "control window: no paint from Windows for {} ms (takeover {times}); the \
                         event loop runs its frames every {} ms until one comes (D290)",
                        waited.as_millis(),
                        period.as_millis()
                    );
                    true
                }
                ControlStep::RunHere => true,
            };
            if run_here {
                if self.control_behind_output(now) {
                    self.control_chores(now);
                } else {
                    self.redraw_control(true);
                }
                if self.rebuild.is_some() {
                    return Instant::now();
                }
            }
        }
        next_wake(Instant::now(), self.next_output, self.next_control)
    }

    /// Whether the control window is minimised, so a frame of it would draw
    /// nothing anyone sees. The size alone does not say: on Windows an
    /// undecorated window (the custom title bar, D132) keeps a client area
    /// when minimised, and the mini PC ran about 116 full control frames a
    /// minute in that state (M16). `is_minimized` is a window-system query
    /// (`IsIconic` on Windows), made at the control window's rate, never
    /// per output frame. A window streamed to a desktop remote (D275) still
    /// draws, since the viewer sees it.
    fn control_minimized(&self) -> bool {
        let window = self.stack.control.window();
        let size = window.inner_size();
        let streaming = self.lan.desktop().is_some_and(|desktop| desktop.active());
        size.width == 0 || size.height == 0 || (window.is_minimized() == Some(true) && !streaming)
    }

    /// Whether a loop-driven control frame should skip drawing (D315): the
    /// window is covered by the fullscreen output on its monitor and Windows
    /// withholds its paints (D290), it is not streamed to a desktop remote
    /// (D275), no input has come to it, and it drew within
    /// [`COVERED_HEARTBEAT`]. Covered as well as starved, because starved
    /// alone does not mean unseen: a windowed or second-monitor output
    /// above it in z-order starves a control window the operator is looking
    /// at, and those loop-driven frames are the only ones it gets.
    fn control_behind_output(&mut self, now: Instant) -> bool {
        if !self.control_covered
            || !self.control_drive.driving()
            || self.lan.desktop().is_some_and(|desktop| desktop.active())
        {
            return false;
        }
        // A key pressed in the focused, covered window is egui's to handle
        // now, not at the next heartbeat.
        if std::mem::take(&mut self.control_input) {
            return false;
        }
        now.saturating_duration_since(self.last_control_draw) < COVERED_HEARTBEAT
    }

    /// The parts of a control frame that do not draw, for a minimised
    /// control window (D314) or one covered and starved of paints (D315):
    /// queued actions, a scene load asked for by a
    /// remote, MIDI or a cue, the playlist's compile step, and saving
    /// settings. Without them a show run from a phone or a MIDI controller
    /// with the console minimised would never load the next scene, since a
    /// load is asked for in one frame and done in the next control frame.
    /// The browser's preview waits for the window to come back. Counts as a
    /// control frame for `redraw_output`'s compile backstop, since it
    /// compiles too.
    fn control_chores(&mut self, now: Instant) {
        self.last_control_frame = now;
        self.lan.keep_edits(&mut self.ui_state.lan);
        self.desktop_controller
            .keep_edits(&mut self.ui_state.remote);
        self.ui_state.tick(now);
        self.remote.persist(now);
        if self.rebuild.is_some() {
            return;
        }
        let mut actions = std::mem::take(&mut self.actions);
        self.apply(&mut actions);
        self.actions = actions;
        // Nobody sees "preparing", so there is nothing to wait for.
        if let Some(index) = self
            .pending_load
            .take()
            .and_then(|dir| self.library_index_of(&dir))
        {
            self.begin_load(index);
        }
        // A scene clicked just before the console was minimised or covered
        // finishes here, not when the window is next painted (D555).
        self.poll_loading();
        self.poll_preview_loading();
        self.poll_preparation();
        // Fullscreen can change with the console unseen (F11 on the output,
        // a controller, a monitor arriving), and the request follows it.
        let fullscreen = self.stack.output.window().fullscreen().is_some();
        self.keep_awake(fullscreen, now);
        self.pointer
            .follow(self.stack.output.window(), fullscreen, Instant::now());
        let compiling = self
            .stack
            .show
            .as_ref()
            .is_some_and(|show| show.phase() == Phase::Compiling)
            || self.stack.incoming.is_some();
        // The surface the scene frame keeps current: no extra switch, so no
        // wait for the output's swap (D216).
        let surface = if self.output_shown() {
            Surface::Output
        } else {
            Surface::Control
        };
        if compiling && self.rebuild.is_none() && self.make_current(surface) {
            self.compile_show_step();
        }
    }

    /// Holds off sleep while a show is up, and wakes a display that is off
    /// for it (D556, D1167).
    fn keep_awake(&mut self, fullscreen: bool, now: Instant) {
        // A screenshot run is not a show: it sends no input to the machine.
        let live = self.screenshot.is_none();
        let shown = self.output_shown();
        let playlist = live && self.stack.show.as_ref().is_some_and(Show::is_on);
        let elsewhere = live
            && crate::awake::run_from_elsewhere(
                self.lan.desktop_controlled(),
                self.phone_commanded,
                now,
            );
        let uses = crate::awake::Uses {
            fullscreen,
            shown,
            sharing: self.share.active(),
            playlist,
            elsewhere,
        };
        self.awake.follow(uses);
        self.display.follow(
            now,
            uses.wakes_for().filter(|_| live && self.awake.holding()),
            crate::display_wake::Pace {
                shown: shown && live,
                fps: self.stats.fps(),
                period_ms: self.stack.perf.budget_ms(),
                gpu_ms: self.stack.perf.gpu_ms(),
                cpu_ms: self.stats.cpu_ms(),
            },
        );
    }

    /// Whether nobody can see the control window: the fullscreen output
    /// covers it, or Windows has stopped painting it (D290). Either way it
    /// redraws at [`COVERED_PERIOD`] (or the desktop stream's rate).
    ///
    /// A windowed output above it takes its paints too, but leaves it in
    /// view: the loop then runs its frames at the ordinary rate (D1357).
    fn control_unseen(&self) -> bool {
        control_unseen(
            self.control_covered,
            self.control_drive.driving(),
            self.output_windowed(),
        )
    }

    /// Whether the output is shown as an ordinary window.
    fn output_windowed(&self) -> bool {
        self.output_shown() && self.stack.output.window().fullscreen().is_none()
    }

    /// Decides whether the output covers the control window: it is shown,
    /// fullscreen, on the control window's monitor, and the control window
    /// has not come above it since. Focus alone does not say: the app hands
    /// focus back to the control window when the output is shown, and F11
    /// in the control window then puts the output over it with the focus
    /// left where it was. winit reports no occlusion on Windows.
    ///
    /// TORNADO T10 ran 48 to 56 fps in exactly that state with the GPU idle;
    /// the unsynced swap of a covered window is the suspect, and a covered
    /// window has nothing to show anyway.
    fn update_covered(&mut self) {
        let output = self.stack.output.window();
        let covered = self.output_shown()
            && !self.control_on_top
            && output.fullscreen().is_some()
            && output.current_monitor().is_some_and(|monitor| {
                self.stack.control.window().current_monitor().as_ref() == Some(&monitor)
            });
        if covered != self.control_covered {
            self.control_covered = covered;
            log::info!(
                "control window {}",
                if covered {
                    "covered by the fullscreen output: redrawing at 2 Hz"
                } else {
                    "in view: redrawing at 30 Hz"
                }
            );
            if !covered {
                self.next_control = Instant::now();
            }
        }
    }

    /// Says in the log when the fullscreen output over the control window
    /// has not had the focus for a while (D453): a window of another
    /// program, or the control window, holds it, and Windows may then
    /// compose the output instead of presenting it directly. Runs with the
    /// monitor list's refresh, never per frame.
    fn check_foreground(&mut self) {
        use crate::foreground::{Change, Focus};
        let covers = self.close_facts(false).output_fills_control_monitor;
        let focus = Focus::of(self.output_focused, self.control_focused);
        match self.foreground.check(covers, focus, Instant::now()) {
            Some(Change::Lost { focus, first: true }) => log::warn!(
                "output: the fullscreen output is not the foreground window ({} has the \
                 focus); Windows may compose it instead of presenting it directly, which cost \
                 5-11% of refreshes in a soak. Nothing should sit over the output (D453)",
                focus.holder()
            ),
            Some(Change::Lost {
                focus,
                first: false,
            }) => log::info!(
                "output: not the foreground window again ({} has the focus) (D453)",
                focus.holder()
            ),
            Some(Change::Back(after)) => log::info!(
                "output: in the foreground again, or no longer fullscreen over the control \
                 window, after {:.0} s (D453)",
                after.as_secs_f64()
            ),
            None => {}
        }
    }

    /// What a close request needs to know about the windows (D298).
    /// The question a close of the control window raises instead of
    /// quitting: only with unsaved work, and only the first time (D1204).
    fn close_question(&self) -> Option<crate::ui::guard::Ask> {
        use crate::ui::guard::{Ask, Pending, unsaved_on_close};
        let asked = matches!(
            self.ui_state.asking,
            Some(Ask {
                pending: Pending::Quit,
                ..
            })
        );
        let editor = self.editor_doc.as_ref().is_some_and(editor::Doc::is_dirty);
        // A recording under way is work nobody has saved yet either.
        let recorded = self
            .stack
            .show
            .as_ref()
            .and_then(|show| show.moves().recording())
            .is_some_and(|(_, _, controls)| controls > 0);
        close_asks(asked, self.rebuild.is_some())
            .then(|| unsaved_on_close(self.playlist_ui.dirty || recorded, editor))
            .flatten()
    }

    fn close_facts(&self, on_output: bool) -> CloseFacts {
        let output = self.stack.output.window();
        let control = self.stack.control.window();
        CloseFacts {
            on_output,
            rebuilding: self.rebuild.is_some(),
            control_minimized: control.is_minimized() == Some(true),
            output_fills_control_monitor: self.output_shown()
                && output.fullscreen().is_some()
                && output
                    .current_monitor()
                    .is_some_and(|monitor| control.current_monitor().as_ref() == Some(&monitor)),
        }
    }

    fn refresh_monitors(&mut self, event_loop: &ActiveEventLoop) {
        self.last_monitor_refresh = Instant::now();
        self.update_covered();
        self.check_foreground();
        // The time zone's offset can change (daylight saving); looking it
        // up may read the zone database, so it is done here, never per frame.
        self.local_date.refresh();
        // The output may have moved to a display with another refresh rate.
        let refresh = self
            .stack
            .output
            .window()
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz());
        if self.stack.perf.set_refresh(refresh) {
            log::info!(
                "frame budget now {:.2} ms for the output's monitor",
                self.stack.perf.budget_ms()
            );
        }
        self.monitors = event_loop.available_monitors().collect();
        self.monitor_labels = self
            .monitors
            .iter()
            .enumerate()
            .map(|(index, monitor)| {
                let size = monitor.size();
                format!(
                    "{}: {} ({}x{})",
                    index + 1,
                    monitor.name().unwrap_or_else(|| "Display".to_string()),
                    size.width,
                    size.height
                )
            })
            .collect();
        // The session log's `displays:` line, at start and on each change.
        let displays: Vec<strobe_diag::displays::Display> = self
            .monitors
            .iter()
            .map(|monitor| strobe_diag::displays::Display {
                name: monitor.name(),
                size: [monitor.size().width, monitor.size().height],
                position: [monitor.position().x, monitor.position().y],
                refresh_millihertz: monitor.refresh_rate_millihertz(),
                scale: monitor.scale_factor(),
            })
            .collect();
        strobe_diag::displays::log_changes(&displays);
        self.monitor_ids.clear();
        self.monitor_ids.extend(self.monitors.iter().map(|monitor| {
            crate::output_monitor::Identity {
                name: monitor.name(),
                position: [monitor.position().x, monitor.position().y],
                size: [monitor.size().width, monitor.size().height],
            }
        }));
        let followed = self.output_monitor.follow(&self.monitor_ids);
        let labels = &self.monitor_labels;
        let label = |index: usize| labels.get(index).map_or("?", String::as_str);
        match followed {
            crate::output_monitor::Followed::Same => {}
            crate::output_monitor::Followed::Moved { from, to } => log::info!(
                "output monitor: the list changed; it is {} now (was number {}) (D400)",
                label(to),
                from + 1
            ),
            crate::output_monitor::Followed::Lost => log::warn!(
                "output monitor: the chosen monitor is gone; F11 now goes fullscreen where \
                 the output is, until it comes back or another is chosen (D400)"
            ),
            crate::output_monitor::Followed::Found(at) => log::info!(
                "output monitor: the chosen monitor is connected as {} (D400)",
                label(at)
            ),
        }
        if let Some((index, fullscreen)) = self.awaited_monitor.arrived(self.monitors.len()) {
            log::info!(
                "--output-monitor {}: connected now as {}; the output goes there{} (D451)",
                index + 1,
                label(index),
                if fullscreen { ", fullscreen" } else { "" }
            );
            self.move_to_monitor(index);
            if fullscreen && self.stack.output.window().fullscreen().is_none() {
                self.toggle_fullscreen();
            }
        }
        // A hidden output waits on its monitor, so Show puts it where the
        // picker says (D1261).
        if let crate::output_monitor::Followed::Found(at) = followed
            && !self.output_visible
            && !self.monitor_for_run
        {
            self.park_output(at);
        }
        self.keep_monitor();
        self.follow_fullscreen();
    }

    /// Takes a fullscreen output off the operator's screen when its own
    /// monitor goes, and puts it back when that returns (D1292).
    fn follow_fullscreen(&mut self) {
        use crate::output_monitor::Step;
        let window = self.stack.output.window();
        let covers = if self.output_visible && window.fullscreen().is_some() {
            let on = window.current_monitor();
            let at = self.monitors.iter().position(|m| Some(m) == on.as_ref());
            if at.is_none() {
                // Its monitor went and Windows has not moved it yet: the
                // next refresh sees where it lands.
                return;
            }
            at
        } else {
            None
        };
        match self.fullscreen_on.follow(&self.monitor_ids, covers) {
            Step::Stay => {}
            Step::Leave => {
                window.set_fullscreen(None);
                // The size it had as a window may belong to the monitor that
                // went, so it is put where it can be seen.
                if let Some(corner) = covers
                    .and_then(|at| self.monitors.get(at))
                    .map(MonitorHandle::position)
                {
                    window.set_outer_position(PhysicalPosition::new(
                        corner.x + MONITOR_INSET,
                        corner.y + MONITOR_INSET,
                    ));
                }
                self.stack.control.window().focus_window();
                self.say(
                    Tone::Warning,
                    "The output's monitor is gone, so the output is in a window here. It goes \
                     back to fullscreen when the monitor does.",
                );
            }
            Step::Return(at) => {
                if let Some(monitor) = self.monitors.get(at).cloned() {
                    go_fullscreen(window, Some(monitor));
                    self.stack.control.window().focus_window();
                    self.say(
                        Tone::Info,
                        "The output's monitor is back: fullscreen on it again.",
                    );
                }
            }
        }
    }

    // --------------------------------------------------------------- events

    /// What the accessibility layer asked of the control window. The output
    /// window has no adapter, so nothing arrives for it.
    fn access_event(&mut self, event: egui_winit::accesskit_winit::Event) {
        if event.window_id == self.stack.control.window().id() {
            self.stack.ui.on_access_event(event.window_event);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            // The output's close button (or Alt+F4 on it) hides it: the
            // control window is the app, and closing it quits. Unless the
            // control window cannot be reached to quit from (D298).
            let on_output = id == self.stack.output.window().id();
            let facts = self.close_facts(on_output);
            if !closing_quits(facts) {
                log::info!("output window closed: hiding it (close the control window to quit)");
                self.fullscreen_on.forget();
                self.set_output_visible(false);
            } else {
                if on_output {
                    log::info!(
                        "output window closed with the control window out of reach ({facts:?}): quitting"
                    );
                } else if let Some(ask) = self.close_question() {
                    // Alt+F4, the taskbar or the system's title bar: the
                    // same question Strobe's own close button asks (D1204).
                    log::info!("the control window was closed with unsaved work: asking first");
                    self.ui_state.asking = Some(ask);
                    let control = self.stack.control.window();
                    control.set_minimized(false);
                    control.focus_window();
                    control.request_redraw();
                    return;
                }
                event_loop.exit();
            }
            return;
        }
        if self.rebuild.is_some() {
            // The windows are about to be replaced.
            return;
        }
        let is_control = id == self.stack.control.window().id();
        let is_output = id == self.stack.output.window().id();
        if let WindowEvent::Focused(focused) = event {
            if is_output {
                self.output_focused = focused;
            } else if is_control {
                self.control_focused = focused;
            }
        }
        if is_control && is_input(&event) {
            self.control_input = true;
        }
        if let WindowEvent::HoveredFile(path) = &event {
            self.import_state.drop_hover = true;
            self.drop_hint = Some(if self.drops_on_palettes(path) {
                "Drop to take a palette from this picture".to_string()
            } else {
                intake::hint(&intake::classify(path))
            });
        } else if matches!(event, WindowEvent::HoveredFileCancelled) {
            self.import_state.drop_hover = false;
            self.drop_hint = None;
        } else if let WindowEvent::DroppedFile(path) = &event {
            self.import_state.drop_hover = false;
            self.drop_hint = None;
            // Acted on in `schedule`, with the rest dropped with it (D712).
            self.pending_drops.push(path.clone());
        }
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::Moved(_)) {
            if is_control {
                self.control_place.look(seen(self.stack.control.window()));
            } else if is_output && self.stack.output.window().fullscreen().is_none() {
                self.output_place.look(seen(self.stack.output.window()));
            }
        }
        if let WindowEvent::Resized(size) = &event {
            if is_control {
                self.stack.gfx.resize(&self.stack.control);
            } else if is_output && {
                self.look_at_output();
                self.out_window.minimised()
            } {
                // Said by the look. The surface keeps the size it had: it is
                // the size the window comes back at (D1176).
            } else if is_output {
                // A soak run once saw GPU time and memory step down at
                // minute 6 with nothing logged (T480 Task 17); the likeliest
                // cause is the output leaving fullscreen, so say when it
                // changes.
                log::info!(
                    "output window resized to {}x{}, fullscreen {}",
                    size.width,
                    size.height,
                    self.stack.output.window().fullscreen().is_some()
                );
                self.stack.gfx.resize(&self.stack.output);
                if self.stack.output.window().fullscreen().is_some() {
                    // Going fullscreen puts the output on top.
                    self.control_on_top = false;
                }
                if self.ui_state.output.on_top != OnTop::Nothing {
                    // Into or out of fullscreen, by whichever way (D1356).
                    self.apply_levels();
                }
                self.update_covered();
            }
        } else if is_output && matches!(event, WindowEvent::Moved(_)) {
            self.look_at_output();
        } else if is_output && let WindowEvent::Occluded(occluded) = &event {
            log::info!("output window occluded: {occluded}");
        } else if matches!(event, WindowEvent::RedrawRequested) {
            if is_output {
                self.output_drive.painted(Instant::now());
                self.redraw_output();
            } else if is_control {
                if self.control_drive.painted(Instant::now()) {
                    log::debug!(
                        "control window: Windows paints it again; its frames follow the paints (D290)"
                    );
                    // Back from the unseen rate without waiting it out.
                    self.next_control = self.next_control.min(Instant::now() + CONTROL_PERIOD);
                }
                // The loop is drawing a starved window that is in view: a
                // stray paint before its next frame is due needs no frame of
                // its own, least of all while the pacer slows them (D221).
                let drawn = self.control_drive.driving()
                    && self.output_windowed()
                    && Instant::now() < self.next_control;
                if !drawn {
                    self.redraw_control(false);
                }
            }
        } else if is_output && let WindowEvent::CursorMoved { position, .. } = &event {
            self.mouse.moved([position.x as f32, position.y as f32]);
            self.pointer.moved(Instant::now());
        } else if is_output && let WindowEvent::MouseInput { state, button, .. } = &event {
            let button = match button {
                MouseButton::Left => Some(Button::Left),
                MouseButton::Right => Some(Button::Right),
                MouseButton::Middle => Some(Button::Middle),
                MouseButton::Back | MouseButton::Forward | MouseButton::Other(_) => None,
            };
            if let Some(button) = button {
                self.mouse.button(button, *state == ElementState::Pressed);
            }
        } else if is_output && let WindowEvent::ModifiersChanged(modifiers) = &event {
            self.output_modifiers = modifiers.state();
        } else if is_output && matches!(event, WindowEvent::Focused(false)) {
            // Keys let go in another window are never reported here.
            self.output_modifiers = ModifiersState::empty();
        } else if is_output && let WindowEvent::KeyboardInput { event: key, .. } = &event {
            // The control window's keys go through egui, where focus is
            // known (`ui::keys`); the output window has no UI, so its keys
            // are mapped here with the same command table.
            self.output_key(key);
        }
        if self.rebuild.is_none() {
            let raised = if matches!(event, WindowEvent::Focused(true)) {
                Some(is_control)
            } else if is_control
                && matches!(
                    event,
                    WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. }
                )
            {
                Some(true)
            } else {
                None
            };
            if let Some(on_top) = raised
                && on_top != self.control_on_top
            {
                self.control_on_top = on_top;
                self.update_covered();
            }
        }
        if is_control && self.rebuild.is_none() {
            let window = self.stack.control.window();
            // The response's repaint request needs no action: the control
            // window repaints on its own 30 Hz timer, and nothing else
            // reads whether egui consumed the event.
            // A screenshot has no pointer: the window opens under wherever
            // the real one happens to be, and a tooltip (or a hover state)
            // over the rail would be in every shot.
            let pointer = matches!(
                event,
                WindowEvent::CursorMoved { .. } | WindowEvent::CursorEntered { .. }
            );
            if !(pointer && self.screenshot.is_some()) {
                let _response = self.stack.ui.on_window_event(window, &event);
            }
        }
    }

    /// A key pressed in the output window: the same commands as the control
    /// window, with no text field to respect, and the same modifiers
    /// (D351). Esc leaves fullscreen first.
    fn output_key(&mut self, key: &KeyEvent) {
        if key.state != ElementState::Pressed || key.repeat {
            return;
        }
        if key.logical_key == Key::Named(NamedKey::Escape) {
            // A stray Esc must not drop the projector to a window (R-20):
            // only Shift+Esc leaves fullscreen here, and F11 as ever.
            if output_escape_leaves_fullscreen(
                self.output_modifiers.shift_key(),
                self.output_visible && self.stack.output.window().fullscreen().is_some(),
            ) {
                self.stack.output.window().set_fullscreen(None);
            }
            return;
        }
        let Some(chord) = chord_of(&key.logical_key, self.output_modifiers) else {
            return;
        };
        if let Some(command) = commands::dispatch_with(chord, Focus::default(), &self.bindings)
            && let Some(action) = command_action(command, self.blackout)
        {
            let mut actions = vec![action];
            self.apply(&mut actions);
        }
    }

    /// Whether the output window is on a screen: shown, and not minimised.
    /// Its frames are then paced by its own swap; else they run as a hidden
    /// output's do (D1176).
    fn output_shown(&self) -> bool {
        self.output_visible && !self.out_window.minimised()
    }

    /// The size the show is drawn at: the output window's, or the last real
    /// one while it is minimised (D1176).
    fn output_size(&self) -> PhysicalSize<u32> {
        let [width, height] = self.out_window.size();
        PhysicalSize::new(width, height)
    }

    /// Looks at whether the output window is minimised, and says so when that
    /// changes. Two window-system queries, no driver.
    fn look_at_output(&mut self) {
        let window = self.stack.output.window();
        let size = window.inner_size();
        let change = self
            .out_window
            .look([size.width, size.height], window.is_minimized());
        let [width, height] = self.out_window.size();
        match change {
            Change::None => return,
            Change::Minimised => log::info!(
                "output window minimised: the show runs on at {width}x{height}, as with a hidden \
                 output (D1176)"
            ),
            Change::Restored => log::info!("output window restored at {width}x{height}"),
        }
        self.output_drive = ControlDrive::with_patience(OUTPUT_PATIENCE);
        self.next_output = Instant::now();
        self.update_covered();
    }

    /// Shows or hides the output window. The scene keeps rendering either
    /// way, so the control window's preview does not change.
    fn set_output_visible(&mut self, visible: bool) {
        if self.output_visible == visible {
            if visible && self.out_window.minimised() {
                // "Show output" for a minimised one brings it back.
                self.stack.output.window().set_minimized(false);
                self.stack.control.window().focus_window();
            }
            return;
        }
        self.output_visible = visible;
        self.stack.output.window().set_visible(visible);
        if visible {
            // A freshly shown window takes focus; the operator is working in
            // the control window, so it gets it back.
            self.stack.control.window().focus_window();
        }
        log::info!("output window {}", if visible { "shown" } else { "hidden" });
    }

    /// Puts both windows at the level the operator chose (D1356, D1368).
    fn apply_levels(&self) {
        let on_top = self.ui_state.output.on_top;
        let output = self.stack.output.window();
        let fullscreen = output.fullscreen().is_some();
        output.set_window_level(level(on_top == OnTop::Output, fullscreen));
        self.stack
            .control
            .window()
            .set_window_level(level(on_top == OnTop::Controls, fullscreen));
    }

    /// Keeps `on_top` above every other window, and saves the choice.
    fn keep_on_top(&mut self, on_top: OnTop) {
        self.ui_state.output.on_top = on_top;
        self.apply_levels();
        log::info!("kept on top: {} (D1368)", on_top.label());
        match on_top {
            OnTop::Output => self.set_output_visible(true),
            OnTop::Nothing | OnTop::Controls => {}
        }
        if on_top != OnTop::Nothing && !self.may_place_windows() {
            self.say(
                Tone::Info,
                "This desktop does not let an app keep its windows on top. Try the window's own \
                 menu.",
            );
        }
    }

    /// Whether the window system lets an app say where its windows go.
    /// Wayland does not, and does not tell it either.
    fn may_place_windows(&self) -> bool {
        self.stack.control.window().outer_position().is_ok()
    }

    /// Puts the controls and the output on one screen, in view together
    /// (D1368): the screen the controls are on.
    fn arrange_windows(&mut self, arrange: Arrange) {
        let control = self.stack.control.window();
        let Some(monitor) = control
            .current_monitor()
            .filter(|_| self.may_place_windows())
        else {
            self.set_output_visible(true);
            self.say(
                Tone::Info,
                "This desktop places windows itself. Use its own tiling shortcuts.",
            );
            return;
        };
        let corner: [i32; 2] = monitor.position().into();
        let area = placement::free_area(
            Screen {
                position: corner,
                size: monitor.size().into(),
            },
            strobe_diag::work_area::near([
                corner[0].saturating_add(1),
                corner[1].saturating_add(1),
            ]),
        );
        let slots = placement::arrange(area, monitor.scale_factor(), arrange);
        // A late projector no longer takes the output (D451).
        self.awaited_monitor.cancel();
        self.fullscreen_on.forget();
        let output = self.stack.output.window();
        output.set_fullscreen(None);
        output.set_minimized(false);
        output.set_maximized(false);
        self.set_output_visible(true);
        put(self.stack.output.window(), slots.output);
        let control = self.stack.control.window();
        match slots.controls {
            Some(slot) => {
                control.set_maximized(false);
                put(control, slot);
            }
            None => control.set_maximized(true),
        }
        if arrange == Arrange::Corner {
            // Over the maximised controls it would go under them at a click.
            self.keep_on_top(OnTop::Output);
        }
        self.stack.control.window().focus_window();
        log::info!("windows arranged: {arrange:?} (D1368)");
    }

    /// Toggles fullscreen on the output. Asking for fullscreen means "put it
    /// on the projector", so a hidden output is shown (and made fullscreen).
    fn toggle_fullscreen(&mut self) {
        let window = self.stack.output.window();
        if self.out_window.minimised() && window.fullscreen().is_some() {
            // It is fullscreen and out of sight: put it back up.
            self.set_output_visible(true);
            return;
        }
        if self.output_visible && window.fullscreen().is_some() {
            window.set_fullscreen(None);
            return;
        }
        let monitor = self
            .output_monitor
            .index()
            .and_then(|index| self.monitors.get(index))
            .cloned();
        go_fullscreen(window, monitor);
        self.set_output_visible(true);
    }

    /// Applies `--output-monitor` and `--fullscreen` once the windows exist,
    /// so a venue autostart lands on the projector with nobody at the
    /// keyboard.
    fn place_output(&mut self, event_loop: &ActiveEventLoop, cli: &Cli) {
        if !cli.fullscreen && cli.output_monitor.is_none() {
            return;
        }
        self.refresh_monitors(event_loop);
        if let Some(number) = cli.output_monitor {
            let index = usize::try_from(number)
                .unwrap_or(usize::MAX)
                .saturating_sub(1);
            if index < self.monitors.len() {
                self.move_to_monitor(index);
            } else {
                // A projector switched on after the machine booted: wait
                // for it rather than leave the show where it opened (D451).
                self.awaited_monitor = crate::output_monitor::Awaited::new(index, cli.fullscreen);
                log::warn!(
                    "--output-monitor {number}: there are {} monitor(s); the output opens where \
                     it is, and moves to monitor {number} when it is connected (D451)",
                    self.monitors.len()
                );
            }
        }
        if cli.fullscreen {
            self.toggle_fullscreen();
        }
        log::info!(
            "output placed at launch: monitor {}, fullscreen {}",
            self.output_monitor
                .index()
                .map_or_else(|| "as opened".to_string(), |index| (index + 1).to_string()),
            cli.fullscreen
        );
    }

    fn move_to_monitor(&mut self, index: usize) {
        let now = self.stack.output.window().available_monitors();
        let Some(monitor) = placement::still_there(self.monitors.get(index).cloned(), now) else {
            self.say(Tone::Warning, "That monitor is no longer connected.");
            return;
        };
        if !self.output_monitor.choose(index, &self.monitor_ids) {
            return;
        }
        self.keep_monitor();
        let window = self.stack.output.window();
        if window.fullscreen().is_some() {
            go_fullscreen(window, Some(monitor));
        } else {
            self.park_output(index);
        }
        // Sending the output to a monitor means showing it there.
        self.set_output_visible(true);
    }

    /// Puts the output window, not fullscreen, in the corner of the monitor
    /// at `index`.
    fn park_output(&self, index: usize) {
        if let Some(monitor) = self.monitors.get(index) {
            let corner = monitor.position();
            self.stack
                .output
                .window()
                .set_outer_position(PhysicalPosition::new(
                    corner.x + MONITOR_INSET,
                    corner.y + MONITOR_INSET,
                ));
        }
    }

    /// Has the preferences keep the chosen monitor, as it is identified now
    /// (D1261), unless the command line chose it for this run.
    fn keep_monitor(&mut self) {
        if !self.monitor_for_run
            && self.output_monitor.identity() != self.ui_state.output.monitor.as_ref()
        {
            self.ui_state.output.monitor = self.output_monitor.identity().cloned();
        }
    }

    // ----------------------------------------------------------- scene load

    /// Loads scene `index` now, with its clock at the start. Used at
    /// start-up and for a context rebuild; the UI asks through
    /// [`Self::request_load`] so it can show "preparing" first.
    fn load(&mut self, index: usize) {
        self.load_from(index, self.start_time);
    }

    /// Asks for scene `index` to be loaded after the next control-window
    /// frame. Loading compiles shaders on this thread and blocks, so the
    /// frame that says "Preparing X..." must be painted first.
    fn request_load(&mut self, index: usize) {
        if let Some(entry) = self.library.entries.get(index) {
            self.pending_load = Some(entry.dir.clone());
        }
    }

    /// Where the scene in `dir` is in the library now, if it still is.
    fn library_index_of(&self, dir: &std::path::Path) -> Option<usize> {
        self.library
            .entries
            .iter()
            .position(|entry| entry.dir == dir)
    }

    /// Records what happened when scene `index` was tried.
    fn set_health(&mut self, index: usize, health: Health) {
        if let Some(slot) = self.health.get_mut(index)
            && *slot != health
        {
            *slot = health;
            self.library_rev += 1;
        }
    }

    /// Loads scene `index` with its clock starting at `start` seconds.
    fn load_from(&mut self, index: usize, start: f32) {
        // The folder as it is now, before it is read (D542).
        let stamp = self
            .library
            .entries
            .get(index)
            .and_then(|entry| prerender::stamp(&entry.dir));
        self.load_stamped(index, start, stamp);
    }

    /// [`Self::load_from`] for a folder that was just looked at.
    fn load_stamped(&mut self, index: usize, start: f32, stamp: Option<Stamp>) {
        let Some(entry) = self.library.entries.get(index).cloned() else {
            return;
        };
        // Named before it compiles: a scene that kills the process or the
        // driver is not reopened at the next start (R-11).
        self.run_marker.loading(&entry.name);
        // A scene still with the driver from an earlier click would finish
        // later and replace this one: the last request wins.
        self.cancel_loading();
        if !self.make_current(Surface::Output) {
            return;
        }
        if self.stack.show.is_some() {
            self.unload_show("a scene was loaded by hand");
        }
        let window = self.output_size();
        let size = session::render_size(
            [window.width, window.height],
            self.render_scale,
            self.stack.gfx.caps().info.max_texture_size,
        );
        let started = Instant::now();
        let parked = self
            .stack
            .prerendered
            .take(&entry.dir, stamp)
            .and_then(|session| self.revive(session, size, start));
        let prerendered = parked.is_some();
        // The scene being loaded is the one in preparation if the context
        // is lost from here until a few frames after (D1113).
        self.prep_begin(Job::Load, &entry.name);
        let loaded = match parked {
            Some(session) => Ok(session),
            None => Session::load(
                self.stack.gfx.gl(),
                self.stack.gfx.caps(),
                &entry.dir,
                &entry.name,
                size,
                start,
                &mut self.audio,
            ),
        };
        match loaded {
            Ok(session) => self.install(index, &entry, stamp, started, prerendered, session),
            Err(error) => self.load_failed(index, &entry, &error),
        }
        self.prep_end(Job::Load, &entry.name);
    }

    /// Asks for scene `index` the way the UI does (D555). A prerendered copy
    /// plays at once. Otherwise, on a driver that compiles in the
    /// background, the scene's shaders are handed to it and the scene that
    /// is playing keeps playing while "Preparing" shows. [`Self::poll_loading`]
    /// swaps it in when the driver is done. Without background compiles
    /// this is [`Self::load`].
    fn begin_load(&mut self, index: usize) {
        let Some(entry) = self.library.entries.get(index).cloned() else {
            return self.cancel_loading();
        };
        // Asked for again while it is on its way: a second click, a pad that
        // bounces. Beginning again would only make it later (D1183).
        if let Some(had) = self
            .loading
            .as_mut()
            .filter(|had| had.scene.dir() == entry.dir)
        {
            had.scene.ask_again();
            return;
        }
        self.cancel_loading();
        if !self.stack.gfx.gl().links_off_thread() {
            self.load(index);
            return;
        }
        if !self.make_current(Surface::Output) {
            return;
        }
        if self.stack.show.is_some() {
            self.unload_show("a scene was loaded by hand");
        }
        let window = self.output_size();
        let size = session::render_size(
            [window.width, window.height],
            self.render_scale,
            self.stack.gfx.caps().info.max_texture_size,
        );
        // In preparation until it is installed or gives up (D1113).
        self.prep_begin(Job::Load, &entry.name);
        self.run_marker.coming(Some(&entry.name));
        // Its folder is read, and compared with the copy that is parked, on a
        // worker (D1211).
        self.loading = Some(Loading {
            index,
            started: Instant::now(),
            scene: Arriving::ask(
                self.stack.gfx.gl(),
                self.stack.gfx.caps(),
                &entry.dir,
                &entry.name,
                size,
                self.start_time,
                self.stack.prerendered.parked_stamp(&entry.dir),
            ),
            overdue: false,
        });
        // With no picture to hold up the read is waited for, and a driver that
        // was already done needs no extra frame.
        self.poll_loading();
    }

    /// Swaps in the scene [`Self::begin_load`] started, once the driver has
    /// finished its programs: called once a control-window frame. The
    /// output keeps drawing the scene before it until then.
    fn poll_loading(&mut self) {
        if self.loading.is_none() || !self.make_current(Surface::Output) {
            return;
        }
        let gl = self.stack.gfx.gl().clone();
        gl.picture_is_live(self.picture_is_live());
        let Some(loading) = self.loading.as_mut() else {
            return;
        };
        if loading.scene.is_outdated() {
            // Edited, and asked for again since: from the start.
            let dir = loading.scene.dir().to_path_buf();
            self.cancel_loading();
            if let Some(index) = self.library_index_of(&dir) {
                self.begin_load(index);
            }
            return;
        }
        let polled = loading.scene.poll(
            &gl,
            self.stack.gfx.caps(),
            &mut self.audio,
            strobe_gfx::Settle::Asked,
        );
        // In a headset's immersive mode the scene's eyes compile beside its own
        // shaders (D860).
        #[cfg(feature = "vr")]
        if let Some(vr) = self.vr.as_ref()
            && let Some(pending) = loading.scene.just_begun()
        {
            vr.begin_eyes(&mut self.stack.vr, &gl, self.stack.gfx.caps(), pending);
        }
        match polled {
            Ok(Arrival::Waiting) => {
                // Asked for, so it is waited for; but the library behind it is
                // not kept waiting as well (D1164).
                if !loading.overdue && loading.scene.overdue(&gl) {
                    loading.overdue = true;
                    log::warn!(
                        "{}: {}; still waiting for it, and the library is prepared meanwhile",
                        loading.scene.name(),
                        strobe_gfx::helper::TIMED_OUT
                    );
                }
                return;
            }
            Ok(Arrival::Parked) => {
                let (dir, stamp) = (loading.scene.dir().to_path_buf(), loading.scene.stamp());
                if self.picture_is_live() && self.undrawn.settling(&dir, Instant::now()) {
                    // Prepared a moment ago, and the driver is not done with it:
                    // the scene there is plays on (D1210).
                    return;
                }
                self.loading = None;
                self.prep_end_job(Job::Load);
                let Some(index) = self.library_index_of(&dir) else {
                    self.run_marker.coming(None);
                    return;
                };
                if self.stack.prerendered.is_fresh(&dir, stamp) {
                    self.load_stamped(index, self.start_time, stamp);
                } else {
                    // Let go of meanwhile: it is read after all.
                    self.begin_load(index);
                }
                return;
            }
            // The pictures go up a frame's budget at a time (G-10).
            Ok(Arrival::Ready)
                if loading
                    .scene
                    .pending_mut()
                    .is_some_and(|pending| !pending.stage_pictures(&gl)) =>
            {
                return;
            }
            Ok(Arrival::Ready) | Err(_) => {}
        }
        let Some(Loading {
            index,
            started,
            scene,
            overdue: _,
        }) = self.loading.take()
        else {
            return;
        };
        // Found by folder: a rescan meanwhile (an import landing, the drop
        // folder) may have moved it to another row (D753).
        let Some((index, entry)) = pending_entry(&self.library.entries, index, scene.dir()) else {
            // The scene has left the library.
            self.run_marker.coming(None);
            self.prep_end_job(Job::Load);
            return;
        };
        let stamp = scene.stamp();
        let pending = match (polled, scene.into_pending()) {
            (Ok(_), Some(pending)) => pending,
            (Ok(_), None) => return self.prep_end(Job::Load, &entry.name),
            (Err(error), _) => {
                self.load_failed(index, &entry, &error);
                self.prep_end(Job::Load, &entry.name);
                return;
            }
        };
        // A copy that is out of date is let go of.
        drop(self.stack.prerendered.take(&entry.dir, None));
        let finishing = Instant::now();
        let finished = pending.finish(self.stack.gfx.gl(), self.stack.gfx.caps());
        log::debug!(
            "loading {}: the driver was done; finishing took {:.0} ms",
            entry.name,
            finishing.elapsed().as_secs_f64() * 1000.0
        );
        match finished {
            Ok(session) => self.install(index, &entry, stamp, started, false, session),
            Err(error) => self.load_failed(index, &entry, &error),
        }
        self.prep_end(Job::Load, &entry.name);
    }

    /// Blacks the output out or brings it back.
    fn set_blackout(&mut self, on: bool) {
        if self.blackout != on {
            self.blackout = on;
            self.note_blackout();
            log::info!("blackout {}", if on { "on" } else { "off" });
        }
        // The clock keeps its own blackout flag (it is a cue command too);
        // keep the two the same.
        if self
            .stack
            .show
            .as_ref()
            .is_some_and(|show| show.clock().is_blackout() != on)
        {
            self.playlist_command(Command::ToggleBlackout);
        }
    }

    /// Lets a paused scene run again, saying `why` in the log.
    fn resume(&mut self, why: &str) {
        if self.pause.is_paused() {
            self.pause.resume();
            log::info!("pause ended: {why}");
        }
    }

    /// What decides whether the scene may be paused, or stay so (D1342).
    fn pause_situation(&self) -> pause::Situation {
        pause::Situation {
            scene: self.stack.session.is_some(),
            playlist: self.stack.show.is_some(),
            changing: self.stack.hand_fade.is_some(),
            mixing: self.deck.mixing()
                || self.deck.taking()
                || self.stage_mix.is_some_and(|mix| mix > 0.0),
        }
    }

    /// Pauses the scene, or lets it run. Says why where it cannot pause.
    fn toggle_pause(&mut self) {
        if self.pause.is_paused() {
            self.resume("asked for");
            return;
        }
        match pause::refusal(self.pause_situation()) {
            Ok(()) => {
                self.pause.pause();
                log::info!("paused");
            }
            Err(why) => self.say(Tone::Info, why),
        }
    }

    /// Tells a show that just took over whether the output is blacked out, so
    /// its clock, and the position it saves, say so too (D1141).
    fn show_blackout(&mut self) {
        self.set_blackout(self.blackout);
    }

    /// Ends a hand-load fade now: the outgoing scene is parked or let go.
    /// The context must be current.
    fn end_hand_fade(&mut self) {
        if let Some(fade) = self.stack.hand_fade.take() {
            self.park_live(fade.old, fade.stamp);
        }
    }

    /// Draws the output dimmed to the blackout ramp's level into the fade
    /// stage's own target, which the window and the shared feeds present
    /// while the ramp is between live and dark; the preview's picture is left
    /// alone (U-18). False when there is no picture to dim.
    fn render_fade(&mut self, composited: bool) -> bool {
        let stack = &mut self.stack;
        let carded = self.test_card_since.is_some();
        let source = if let Some(card) = stack.test_card.as_ref().filter(|_| carded) {
            // The test card is dimmed with everything else (M-11, U-18).
            card.output_texture()
        } else if self.posted {
            stack.post.output_texture()
        } else if composited {
            mixed!(stack).output_texture()
        } else if let Some(session) = stack.session.as_ref() {
            session.player.output_texture()
        } else {
            return false;
        };
        let values = fade::dimmed(&MetaValues::default(), self.blackout_ramp.level());
        match stack.fade_post.render(source, &values) {
            Ok(()) => true,
            Err(error) => {
                log::warn!("blackout fade stage failed, cutting: {error}");
                false
            }
        }
    }

    /// Whether the compositor's mix is the picture this frame: a playlist's
    /// transition, or a hand load's fade.
    fn composited(&self) -> bool {
        self.stack.show.as_ref().is_some_and(Show::composited)
            || self.stack.hand_fade.as_ref().is_some_and(|fade| fade.drawn)
            || self.deck_drawn
    }

    /// Advances a hand load's fade by `dt` and draws its mixed frame into
    /// the compositor: the outgoing scene keeps rendering until the change
    /// is done (U-18). A playlist starting, a scene that went away or the
    /// end of the length ends it.
    fn step_hand_fade(&mut self, dt: f32, window: [u32; 2]) {
        let Some(mut fade) = self.stack.hand_fade.take() else {
            return;
        };
        fade.elapsed += dt.max(0.0);
        let progress = fade::progress(fade.elapsed, fade.seconds);
        let live = self.stack.show.is_none() && self.stack.session.is_some();
        if progress >= 1.0 || !live {
            self.park_live(fade.old, fade.stamp);
            return;
        }
        let Some(session) = self.stack.session.as_ref() else {
            return;
        };
        let render = session.player.render_size();
        let mouse = self.mouse.uniforms(window, fade.old.player.render_size());
        fade.old
            .advance(dt, &mut self.audio, mouse, self.local_date.now());
        if let Err(error) = self.stack.compositor.resize(render) {
            log::warn!("hand load fade: the mix could not be resized, cutting: {error}");
            self.park_live(fade.old, fade.stamp);
            return;
        }
        self.stack.compositor.render(
            fade.old.player.output_texture(),
            session.player.output_texture(),
            fade.blend,
            progress,
        );
        fade.drawn = true;
        self.stack.hand_fade = Some(fade);
    }

    /// What the staged deck's strip shows (U-32).
    fn deck_panel(&self) -> crate::ui::DeckPanel {
        let reason = crate::deck::availability(self.deck_situation())
            .err()
            .unwrap_or("");
        crate::ui::DeckPanel {
            mix: self.deck.mix(),
            mode: self.ui_state.deck_mode,
            taking: self.deck.taking(),
            held: self.deck.whole() && self.stack.show.is_some(),
            controls_staged: self.controls_staged,
            can_mix: self.deck_usable(),
            playlist: self.stack.show.is_some(),
            reason,
        }
    }

    /// What stands between the staged scene and the output (D974).
    fn deck_situation(&self) -> crate::deck::Situation {
        crate::deck::Situation {
            staged: self.stack.preview.is_some(),
            live: self.stack.session.is_some(),
            show_waiting: self.stack.show.as_ref().is_some_and(Show::waiting_to_begin),
            changing: self.stack.hand_fade.is_some() || self.loading.is_some(),
        }
    }

    /// Whether the fader can mix now (D974).
    fn deck_usable(&self) -> bool {
        crate::deck::availability(self.deck_situation()).is_ok()
    }

    /// Puts the staged scene back to the small size and the mix at 0, with
    /// the context current.
    fn deck_release(&mut self) {
        self.deck.reset();
        self.deck_drawn = false;
        self.stack.deck_over = false;
        // The deck's own target gives its memory back; its program stays.
        if let Some(mix) = self.stack.deck_mix.as_mut()
            && mix.size() != DECK_IDLE_SIZE
            && let Err(error) = mix.resize(DECK_IDLE_SIZE)
        {
            log::warn!("the deck's mixer could not shrink: {error}");
        }
        if !std::mem::take(&mut self.deck_sized) {
            return;
        }
        let size = self.preview_size();
        if let Some(staged) = self.stack.preview.as_mut()
            && let Err(error) = staged.player.resize(size)
        {
            log::warn!("the staged scene could not shrink back, dropping it: {error}");
            self.close_preview();
        }
    }

    /// Builds what the deck draws with as soon as a scene is staged, so the
    /// programs compile then and neither the first move of the fader nor a
    /// change of mode compiles anything: the layered modes' program (D1325),
    /// and over a playlist the deck's own mixer with its idle-size target
    /// (U-33, D975). Once each.
    fn prepare_deck_mix(&mut self) {
        let stack = &mut self.stack;
        if stack.preview.is_none() {
            return;
        }
        if stack.deck_mix.is_none() && stack.show.is_some() {
            match Compositor::new(stack.gfx.gl(), stack.gfx.caps(), DECK_IDLE_SIZE) {
                Ok(made) => stack.deck_mix = Some(made),
                Err(error) => log::warn!("the deck's mixer could not start: {error}"),
            }
        }
        for mixer in std::iter::once(&mut stack.compositor).chain(stack.deck_mix.as_mut()) {
            if let Err(error) = mixer.prepare_layers() {
                log::warn!("the deck's blend modes are off, it crossfades instead: {error}");
            }
        }
    }

    /// Changes how the staged scene is laid over the live one (D1325). Left
    /// alone, as the fader is, while nothing is staged or a Take runs.
    fn set_deck_mode(&mut self, mode: crate::deck::DeckMode) {
        if self.stack.preview.is_none() || self.deck.taking() || self.ui_state.deck_mode == mode {
            return;
        }
        self.ui_state.deck_mode = mode;
        self.deck.mode_changed();
    }

    /// Mixes the staged scene into the output by the deck's number (U-32,
    /// D974): at 0 it costs nothing here (the staged scene is a small
    /// picture advanced by the control window); above 0 it renders at the
    /// live size every output frame and a compositor mixes the two. With no
    /// playlist the transition compositor does, and at 1 the staged scene
    /// becomes the live one. Over a running playlist the deck's own mixer
    /// does, fed by whatever the show puts on the output (its scene, or its
    /// transition's mix), and at 1 the staged scene is held on the output
    /// with the show still loaded and running underneath (U-33, D975).
    fn step_deck(&mut self, dt: f32) {
        self.deck_drawn = false;
        self.stack.deck_over = false;
        self.prepare_deck_mix();
        if !self.deck_usable() {
            if self.deck.mixing() || self.deck_sized {
                self.deck_release();
            }
            return;
        }
        let mode = self.ui_state.deck_mode;
        if let Some(mix) = self.stage_mix.take() {
            self.deck.set(mix, mode);
        }
        let over_show = self.stack.show.is_some();
        let mut done = self.deck.step(dt, mode);
        if done && over_show {
            // Held at the staged scene: nothing is installed, the fader
            // stays at 1 and the hand can bring it back.
            self.deck.set(1.0, mode);
            done = false;
        }
        if !self.deck.mixing() {
            if self.deck_sized {
                self.deck_release();
            }
            return;
        }
        let Some(render) = self
            .stack
            .session
            .as_ref()
            .map(|session| session.player.render_size())
        else {
            return;
        };
        if !self.deck_sized {
            let Some(staged) = self.stack.preview.as_mut() else {
                return;
            };
            if let Err(error) = staged.player.resize_at(render, self.render_scale) {
                log::warn!("the staged scene could not take the live size: {error}");
                self.deck.reset();
                return;
            }
            self.deck_sized = true;
        }
        let date = self.local_date.now();
        let Some(staged) = self.stack.preview.as_mut() else {
            return;
        };
        staged.advance(dt, &mut self.audio, strobe_gfx::Mouse::default(), date);
        if done {
            self.commit_deck();
            return;
        }
        let blend = crate::deck::blend(self.ui_state.manual_change);
        let deck = self.deck;
        let draw = |mixer: &Compositor, live: &strobe_gfx::gl::Texture, staged: &Session| {
            let staged = staged.player.output_texture();
            match mode.layer() {
                None => mixer.render(live, staged, blend, deck.mix()),
                Some(layer) => mixer.render_layer(
                    live,
                    staged,
                    layer,
                    deck.amount(),
                    strobe_gfx::weights(blend, deck.taken()),
                ),
            }
        };
        let stack = &mut self.stack;
        let Some(staged) = stack.preview.as_ref() else {
            return;
        };
        if over_show {
            if stack.deck_mix.is_none() {
                match Compositor::new(stack.gfx.gl(), stack.gfx.caps(), render) {
                    Ok(made) => stack.deck_mix = Some(made),
                    Err(error) => {
                        log::warn!("the deck's mixer could not start: {error}");
                        self.deck_release();
                        return;
                    }
                }
            }
            let Some(target) = stack.deck_mix.as_mut() else {
                return;
            };
            if let Err(error) = target.resize(render) {
                log::warn!("the deck's mix could not be resized, leaving it: {error}");
                self.deck_release();
                return;
            }
            // What the output shows now: the show's mix while it
            // transitions, else its scene.
            let Some(live) = stack.session.as_ref() else {
                return;
            };
            let base = if stack.show.as_ref().is_some_and(Show::composited) {
                stack.compositor.output_texture()
            } else {
                live.player.output_texture()
            };
            draw(target, base, staged);
            stack.deck_over = true;
        } else {
            let Some(live) = stack.session.as_ref() else {
                return;
            };
            if let Err(error) = stack.compositor.resize(render) {
                log::warn!("the deck's mix could not be resized, leaving it: {error}");
                self.deck_release();
                return;
            }
            draw(&stack.compositor, live.player.output_texture(), staged);
        }
        self.deck_drawn = true;
    }

    /// The staged scene becomes the live one, with no further fade: its
    /// picture is already all of the output.
    fn commit_deck(&mut self) {
        let Some(index) = self.preview_index.take() else {
            return;
        };
        let Some(session) = self.stack.preview.take() else {
            return;
        };
        self.deck.reset();
        self.deck_sized = false;
        self.controls_staged = false;
        let Some(entry) = self.library.entries.get(index).cloned() else {
            return;
        };
        let stamp = self.preview_stamp.take();
        self.deck_commit = true;
        self.install(index, &entry, stamp, Instant::now(), false, session);
        self.deck_commit = false;
    }

    /// Takes the staged scene: it is mixed in over the manual change length
    /// (a cut when that is a cut). With no playlist it then becomes the live
    /// scene; over a running playlist it is held on the output and the
    /// playlist stays loaded, on its cue and running (U-33, D975). Only when
    /// the fader cannot mix (a playlist still compiling, a change under way)
    /// is it a hand load, which stops the playlist as it always did (D150).
    fn take_staged(&mut self) {
        let Some(index) = self.preview_index else {
            return;
        };
        if !self.deck_usable() {
            self.request_load(index);
            return;
        }
        let seconds =
            crate::deck::take_seconds(self.ui_state.manual_change, self.ui_state.manual_seconds);
        self.deck.take(seconds, self.ui_state.deck_mode);
    }

    /// Drops a load still with the driver, with the context current so its
    /// programs are freed through it.
    fn cancel_loading(&mut self) {
        if self.loading.is_some()
            && self.make_current(Surface::Output)
            && let Some(loading) = self.loading.take()
        {
            // Not by its row: a rescan may have given that to another (D1182).
            let name = loading.scene.name().to_string();
            if let Some(pending) = loading.scene.into_pending() {
                self.give_up_building(pending);
            }
            self.run_marker.coming(None);
            self.prep_end(Job::Load, &name);
        }
    }

    /// Lets go of a scene somebody no longer wants while it is being built. On
    /// ANGLE deleting a program the driver is still at waits for it, and the
    /// show with it: 0.8 s for each scene passed over on the way to the one
    /// wanted. There it is kept until the driver is done, which it is no sooner
    /// than some time after its programs are taken: deleting four that were
    /// linked and never taken held the T480 for 300 ms (D1183).
    fn give_up_building(&mut self, pending: session::PendingSession) {
        let gl = self.stack.gfx.gl();
        if gl.first_draw() == FirstDraw::Settles && self.picture_is_live() && pending.made_new() {
            self.stack.given_up.push(GivenUp {
                pending,
                until: None,
            });
        }
    }

    /// Makes `session`, loaded from library scene `index`, the live scene.
    fn install(
        &mut self,
        index: usize,
        entry: &crate::library::Entry,
        stamp: Option<Stamp>,
        started: Instant,
        prerendered: bool,
        mut session: Session,
    ) {
        // The operator's media, else the default preset's, else the
        // scene's own (D217, D223).
        session.choose_media(self.media_override.as_deref());
        // It is drawn from the next frame on.
        self.undrawn.drawn(&entry.dir);
        // Whichever way it came, a death from here on is its (R-11).
        self.run_marker.loading(&entry.name);
        // The operator's output settings carry over (D207).
        if let Some(old) = self.stack.session.as_ref() {
            let taken = session.meta.carry_unchanged_from(&old.meta);
            if taken > 0 {
                log::info!("meta: {taken} output setting(s) carried over");
            }
            session.palette.carry_from(&old.palette);
        }
        // A paused scene reloaded keeps its moment and stays paused; any
        // other scene runs (D1342, D1343).
        match self
            .stack
            .session
            .as_ref()
            .filter(|old| self.pause.is_paused() && old.dir == session.dir)
        {
            Some(old) => session.resume_moment(old, &mut self.audio),
            None => self.resume("another scene was loaded"),
        }
        let old_stamp = std::mem::replace(&mut self.live_stamp, stamp);
        // What this load replaces, for Ctrl+Z (U-20, D968).
        self.undo_load = self
            .stack
            .session
            .as_ref()
            .filter(|old| old.dir != session.dir)
            .map(|old| UndoLoad {
                dir: old.dir.clone(),
                snapshot: control_undo::Snapshot::take(&old.name, &old.controls),
            });
        // The same, kept through a recovery that reloads the new scene into
        // an empty stack, for the one that does not (D1114).
        if let Some(replaced) = self.undo_load.clone() {
            self.earlier = Some(replaced);
        }
        // A change already running gives way to this one (U-18).
        self.end_hand_fade();
        // A staged scene being taken is already on the output (U-32); any
        // other load ends a mix that was under way.
        let committed = std::mem::take(&mut self.deck_commit);
        if !committed && self.deck.mixing() {
            self.deck_release();
        }
        let blend = self
            .ui_state
            .manual_change
            .blend()
            .filter(|_| self.stack.show.is_none() && !committed)
            .filter(|_| {
                self.stack
                    .session
                    .as_ref()
                    .is_none_or(|old| !self.culprits.apart(&old.name, &session.name))
            });
        let outgoing = self.stack.session.replace(session);
        match (outgoing, blend) {
            (Some(old), Some(blend))
                if self
                    .stack
                    .session
                    .as_ref()
                    .is_some_and(|new| new.dir != old.dir) =>
            {
                self.hand_fades += 1;
                self.stack.hand_fade = Some(HandFade {
                    old,
                    stamp: old_stamp,
                    blend,
                    seconds: fade::clean_seconds(self.ui_state.manual_seconds),
                    elapsed: 0.0,
                    drawn: false,
                    number: self.hand_fades,
                });
            }
            (Some(old), _) => self.park_live(old, old_stamp),
            (None, _) => {}
        }
        self.playing = Some(index);
        forget_the_old_scene(&mut self.remote.engine, &mut self.ui_state);
        self.ui_state.last_scene.clone_from(&entry.name);
        self.pending_resize = None;
        self.load_failure = None;
        self.set_health(index, Health::Ready);
        self.scene_loaded_for_perf(Instant::now());
        // The size drawn, which a scene that pins its final pass
        // (D280) keeps whatever size was asked for.
        let size = self
            .stack
            .session
            .as_ref()
            .map_or([0, 0], |session| session.player.render_size());
        context::set(context::SCENE, &entry.name);
        context::set(context::RENDER_SIZE, format!("{}x{}", size[0], size[1]));
        log::info!(
            "Loaded {} ({}x{}) in {:.0} ms{}",
            entry.name,
            size[0],
            size[1],
            started.elapsed().as_secs_f64() * 1000.0,
            if prerendered { ", prerendered" } else { "" }
        );
        if let Some((target, name)) = self.pending_preset.take()
            && target == entry.dir
        {
            self.recall_preset(&name);
        }
        if let Some((target, snapshot)) = self.pending_restore.take()
            && target == entry.dir
            && let Some(session) = self.stack.session.as_mut()
        {
            snapshot.restore(&mut session.controls);
        }
    }

    /// Reports that library scene `index` did not load. The scene that was
    /// playing keeps playing.
    fn load_failed(
        &mut self,
        index: usize,
        entry: &crate::library::Entry,
        error: &session::LoadError,
    ) {
        self.run_marker.coming(None);
        self.pending_preset = None;
        self.pending_restore = None;
        failure::report(failures::scene_load(
            &entry.name,
            &entry.dir,
            error,
            self.stack.session.is_some(),
        ));
        self.scene_failed(index, &entry.name, &error.to_string());
    }

    /// Remembers that a scene failed: its row says so, and a banner names
    /// it. The scene that was playing keeps playing.
    fn scene_failed(&mut self, index: usize, name: &str, error: &str) {
        let summary = summarize(error);
        self.set_health(index, Health::Failed(summary.clone()));
        self.load_failure = Some(LoadFailure {
            scene: name.to_string(),
            summary,
        });
    }

    // ------------------------------------------------------------ prerender

    /// Plans a prerender of the library (D542): every scene not parked
    /// already, except the live one. Nothing is planned while the switch
    /// is off, and parked scenes are let go.
    fn plan_prerender(&mut self) {
        if !self.prerender_on() || self.culprits.prepare_stopped() {
            self.drop_prerendered();
            if std::mem::take(&mut self.make_thumbnails_at_start) {
                self.make_thumbnails();
            }
            return;
        }
        let mut dirs: Vec<PathBuf> = self
            .library
            .entries
            .iter()
            .map(|entry| entry.dir.clone())
            .collect();
        // After a recovery the prerender carries on with the scenes after
        // the one that was blamed; those before it were parked in the lost
        // context and are rebuilt last (D1060).
        if let Some(at) = self
            .prerender_resume
            .take()
            .and_then(|dir| dirs.iter().position(|d| *d == dir))
        {
            dirs.rotate_left(at + 1);
        }
        // Scenes blamed for a lost context are not prepared again (D1060),
        // nor those a frozen predecessor named (D983).
        let skipped: Vec<PathBuf> = self
            .library
            .entries
            .iter()
            .filter(|entry| strobe_diag::restart::skipped_when_preparing(&entry.name))
            .map(|entry| entry.dir.clone())
            .collect();
        dirs.retain(|dir| !skipped.contains(dir));
        let live = self
            .stack
            .session
            .as_ref()
            .map(|session| session.dir.clone());
        self.stack.prerendered.plan(&dirs, live.as_deref());
        if self.stack.prerendered.remaining() > 0 {
            self.prerender_began = Some(Instant::now());
            log::info!(
                "prerender: {} of {} scenes to prerender",
                self.stack.prerendered.remaining(),
                self.stack.prerendered.total()
            );
        }
        self.note_prerender();
        if std::mem::take(&mut self.make_thumbnails_at_start) {
            self.make_thumbnails();
        }
    }

    /// Lets every prerendered scene go, with the context current so their
    /// GL objects are freed.
    fn drop_prerendered(&mut self) {
        if (self.stack.prerendered.parked() > 0 || self.stack.prerendering.is_some())
            && !self.make_current(Surface::Output)
        {
            return;
        }
        self.stack.prerendering = None;
        self.reading = None;
        self.stack.prerendered.clear();
        self.prerender_began = None;
        self.note_prerender();
    }

    /// Prerenders the next queued scene (D542): loaded at 1x1, drawn once,
    /// parked. One scene per step, each after the output has drawn for four
    /// times what the last step cost (`prerender::next_step`, D550), and
    /// none while a playlist is loaded (its own precompile and its cues
    /// come first), a load is waiting, the context is being rebuilt or a
    /// screenshot is being taken.
    fn step_prerender(&mut self, now: Instant) {
        if !self.prerender_on()
            || self.stack.show.is_some()
            || self.pending_load.is_some()
            || self
                .loading
                .as_ref()
                .is_some_and(|loading| !loading.overdue)
            || self.rebuild.is_some()
            || self.screenshot.is_some()
        {
            return self.pause(Job::Prerender);
        }
        // A scene with the driver is looked at every frame, not on the
        // step's schedule: polling it costs nothing (D859).
        if let Some(work) = self.stack.prerendering.as_ref() {
            self.preparing.begin(Job::Prerender, work.pending.name());
            self.poll_prerendering();
            return;
        }
        // Its files are being read on a worker: the session begins in the
        // frame that finds them in, not before (G-15, D1122).
        if self.reading.is_some() {
            self.poll_reading();
            return;
        }
        if now < self.prerender_next || self.stack.prerendered.remaining() == 0 {
            return;
        }
        // A driver that links on this thread holds the frame loop for the
        // whole compile (761 ms for one scene on the T480), the control
        // window's too, so the library waits until no scene is playing
        // (G-15, D994).
        let route = prerender::route(
            self.stack.gfx.gl().links_off_thread(),
            prerender::gate_lifted(),
            self.stack.session.is_some(),
        );
        if route == prerender::Route::Wait {
            if !self.prerender_waiting {
                self.prerender_waiting = true;
                log::info!(
                    "prerender: waiting until no scene is playing (this driver links on the frame thread or serialises links, G-15, D996)"
                );
            }
            return;
        }
        self.prerender_waiting = false;
        // One scene at a time after a loss with several suspects (D1115).
        if self.culprits.one_at_a_time() && self.preparing.busy(self.output_frames, Instant::now())
        {
            return;
        }
        let Some(dir) = self.stack.prerendered.next_queued() else {
            return;
        };
        let live = self
            .stack
            .session
            .as_ref()
            .map(|session| session.dir.as_path());
        let found = self
            .library
            .entries
            .iter()
            .position(|entry| entry.dir == dir)
            .filter(|_| live != Some(dir.as_path()));
        let began = Instant::now();
        if let Some(index) = found
            && self.make_current(Surface::Output)
        {
            if route == prerender::Route::Handover {
                // Read on a worker, then handed over, not waited for: the
                // scene is parked by `poll_prerendering` when the driver
                // is done.
                let prepare = session::Prepare {
                    dialect: self.stack.gfx.caps().dialect,
                    cache: self.stack.gfx.gl().program_cache(),
                };
                self.reading = Some(prerender::Reading::spawn(index, dir, move |dir| {
                    session::SceneRead::read(dir, true, Some(prepare))
                }));
                return;
            }
            self.prerender_one(index, dir);
        }
        self.prerender_next = prerender::next_step(began, Instant::now());
        self.note_prerender_step();
    }

    /// Logs the prerender's end when its queue is empty, and refreshes
    /// Settings' line.
    fn note_prerender_step(&mut self) {
        if self.stack.prerendered.remaining() == 0
            && self.stack.prerendering.is_none()
            && let Some(began) = self.prerender_began.take()
        {
            log::info!(
                "prerender: {} scenes ready in {:.1} s",
                self.stack.prerendered.parked(),
                began.elapsed().as_secs_f64()
            );
        }
        self.note_prerender();
    }

    /// Begins the prerender of the scene a worker has read, once the files
    /// are in; until then it costs the frame a flag (G-15, D1122).
    fn poll_reading(&mut self) {
        if !self.reading.as_ref().is_some_and(|read| read.finished())
            || !self.make_current(Surface::Output)
        {
            return;
        }
        let Some(reading) = self.reading.take() else {
            return;
        };
        let dir = reading.dir.clone();
        let Some((stamp, read)) = reading.take() else {
            log::info!("prerender: {}: the reader stopped", dir.display());
            return;
        };
        self.begin_prerender(dir, stamp, read);
    }

    /// Hands the library scene in `dir`, whose files are `read`, to
    /// the driver to compile without waiting (D859). The step that follows
    /// is [`Self::poll_prerendering`].
    fn begin_prerender(
        &mut self,
        dir: PathBuf,
        stamp: Option<Stamp>,
        read: Result<session::SceneRead, session::LoadError>,
    ) {
        // Found by folder: a rescan while it was read may have moved the row.
        let found = self
            .library
            .entries
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.dir == dir)
            .map(|(at, entry)| (at, entry.name.clone()));
        let Some((index, name)) = found else {
            return;
        };
        let began = Instant::now();
        self.prep_begin(Job::Prerender, &name);
        // Built after any scene somebody asks for meanwhile (G-15).
        self.stack.gfx.gl().link_in_background(true);
        let begun = read.map(session::SceneRead::deferring).and_then(|read| {
            Session::begin_read(
                self.stack.gfx.gl(),
                self.stack.gfx.caps(),
                read,
                &dir,
                &name,
                crate::show::run::PARKED,
                self.start_time,
                &mut self.audio,
            )
        });
        self.stack.gfx.gl().link_in_background(false);
        match begun {
            Ok(mut pending) => {
                if prerender::probe_sizes(self.picture_is_live()) {
                    pending.probe_sizes();
                }
                log::debug!(
                    "prerender: {name}: shaders handed to the driver in {:.0} ms",
                    began.elapsed().as_secs_f64() * 1000.0
                );
                self.stack.prerendering = Some(Prerendering {
                    index,
                    dir,
                    stamp,
                    pending,
                });
                self.poll_prerendering();
            }
            Err(error) => {
                self.prep_end(Job::Prerender, &name);
                log::info!("prerender: {name} does not load: {error}");
                self.set_health(index, Health::Failed(summarize(&error.to_string())));
                self.prerender_next = prerender::next_step(began, Instant::now());
                self.note_prerender_step();
            }
        }
    }

    /// Parks the scene [`Self::begin_prerender`] handed over once the
    /// driver has finished it: called once a control-window frame while
    /// one is with the driver. What it costs the frame (the link's result,
    /// one draw) sets when the next scene is handed over, as a blocking
    /// step's cost does (D550).
    fn poll_prerendering(&mut self) {
        if self.stack.prerendering.is_none() || !self.make_current(Surface::Output) {
            return;
        }
        let gl = self.stack.gfx.gl();
        // The build goes on a few milliseconds a frame while a scene plays:
        // a 1080p target or a float one can cost a frame by itself (D1117).
        let budget = if self.picture_is_live() {
            behind::LIVE_BUILD
        } else {
            behind::IDLE_STEP
        };
        // The programs are looked up and handed to the helper a few at a
        // time, as background jobs like the rest of the preparation (D1123).
        gl.link_in_background(true);
        let resolving = Instant::now();
        let resolved = match self.stack.prerendering.as_mut() {
            Some(work) => work.pending.resolve(gl, budget),
            None => Ok(true),
        };
        gl.link_in_background(false);
        if log::log_enabled!(log::Level::Debug) && resolving.elapsed() > Duration::from_micros(50) {
            log::debug!(
                "prerender: programs looked up and handed over in {:.1} ms",
                resolving.elapsed().as_secs_f64() * 1000.0
            );
        }
        let mut early = None;
        match resolved {
            Ok(true) => {}
            Ok(false) => return self.give_up_prerendering_if_overdue(),
            Err(error) => early = Some(error),
        }
        if early.is_none() {
            if !self
                .stack
                .prerendering
                .as_ref()
                .is_some_and(|work| work.pending.ready(gl))
            {
                return self.give_up_prerendering_if_overdue();
            }
            if self
                .stack
                .prerendering
                .as_mut()
                .is_some_and(|work| !work.pending.stage_pictures(gl))
            {
                return;
            }
            early = match self.stack.prerendering.as_mut() {
                Some(work) => match work.pending.advance(gl, self.stack.gfx.caps(), budget) {
                    Ok(true) => None,
                    Ok(false) => return,
                    Err(error) => Some(session::LoadError::from(error)),
                },
                None => return,
            };
        }
        let Some(Prerendering {
            index,
            dir,
            stamp,
            pending,
        }) = self.stack.prerendering.take()
        else {
            return;
        };
        // Found by folder: a rescan meanwhile may have moved the row.
        let Some(index) = self
            .library
            .entries
            .get(index)
            .filter(|entry| entry.dir == dir)
            .map(|_| index)
            .or_else(|| self.library.entries.iter().position(|e| e.dir == dir))
        else {
            self.prep_end_job(Job::Prerender);
            return;
        };
        let name = self
            .library
            .entries
            .get(index)
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        let began = Instant::now();
        // Its first draw waits for a moment with no show to hold where that
        // is what it would do (D1178).
        let first = if early.is_none() {
            self.first_time(&dir, &pending)
        } else {
            FirstTime::Now
        };
        let finished = match early {
            Some(error) => Err(error),
            None => pending.finish(self.stack.gfx.gl(), self.stack.gfx.caps()),
        };
        match finished {
            Ok(mut session) => {
                let finished_ms = began.elapsed().as_secs_f64() * 1000.0;
                if first == FirstTime::Now {
                    session.prime_background(&mut self.audio, self.start_time);
                } else {
                    self.hold_first_draw(&dir, first);
                    log::debug!("prerender: {name}: its first draw waits, {first:?} (D1178)");
                }
                let primed_ms = began.elapsed().as_secs_f64() * 1000.0;
                if first == FirstTime::Now {
                    // One that waits keeps its one-texel targets (D1119) for
                    // that draw.
                    session.player.release_targets();
                }
                let released_ms = began.elapsed().as_secs_f64() * 1000.0;
                // What the GPU still had to do for the prime, when asked.
                let gpu = prerender::prime_finish().then(|| {
                    let at = Instant::now();
                    self.stack.gfx.gl().finish();
                    at.elapsed().as_secs_f64() * 1000.0
                });
                log::debug!(
                    "prerender: {name}: the driver was done; finishing took {finished_ms:.1} ms, prime {:.1} ms, release {:.1} ms{}",
                    primed_ms - finished_ms,
                    released_ms - primed_ms,
                    gpu.map_or(String::new(), |ms| format!(
                        ", then the GPU needed {ms:.1} ms"
                    ))
                );
                if let Some(stamp) = stamp {
                    self.stack.prerendered.park(dir, session, stamp);
                }
                self.set_health(index, Health::Ready);
            }
            Err(session::LoadError::Player(strobe_gfx::PlayerError::Deferred(why))) => {
                // Only slow, or the helper was not there: not a broken scene.
                // It is skipped this run and loads when somebody asks for it.
                log::info!("prerender: {name} is skipped this run: {why}");
            }
            Err(error) => {
                log::info!("prerender: {name} does not load: {error}");
                self.set_health(index, Health::Failed(summarize(&error.to_string())));
            }
        }
        self.prep_end(Job::Prerender, &name);
        self.prerender_next = prerender::next_step(began, Instant::now());
        self.note_prerender_step();
    }

    /// [`behind::picture_is_live`], now.
    fn picture_is_live(&self) -> bool {
        behind::picture_is_live(
            self.stack.session.is_some(),
            self.output_shown(),
            self.share.active(),
            self.vr_paces(),
        )
    }

    /// [`prerender::first_time`] for `pending`, the scene in `dir`, whose
    /// programs are taken.
    fn first_time(&self, dir: &Path, pending: &session::PendingSession) -> FirstTime {
        let gl = self.stack.gfx.gl();
        prerender::first_time(
            gl.first_draw(),
            pending.made_new() || self.undrawn.holds(dir),
            self.picture_is_live(),
            pending.build_time().unwrap_or_default(),
        )
    }

    /// The scene in `dir` waits for its first draw as `first` says.
    fn hold_first_draw(&mut self, dir: &Path, first: FirstTime) {
        let now = Instant::now();
        let at = match first {
            FirstTime::Settled(settle) => now.checked_add(settle),
            FirstTime::Now | FirstTime::Quiet => None,
        };
        self.undrawn.hold(dir, now, at);
    }

    /// Makes the first draws that waited, one a turn: those that have settled
    /// behind the show, and the others once no picture is live (D1178).
    fn draw_undrawn(&mut self, now: Instant) {
        let live = self.picture_is_live();
        if self.stack.show.is_some()
            || self.pending_load.is_some()
            || self.loading.is_some()
            || (!live && (now < self.prerender_next || self.stack.prerendering.is_some()))
            || self.rebuild.is_some()
            || self.screenshot.is_some()
        {
            return;
        }
        let Some(dir) = self.undrawn.take_next(now, live) else {
            return;
        };
        let Some((mut session, stamp)) = self.stack.prerendered.take_to_park(&dir) else {
            // Shown meanwhile: its load drew it.
            return;
        };
        if !self.make_current(Surface::Output) {
            return;
        }
        let name = session.name.clone();
        self.prep_begin(Job::Prerender, &name);
        session.prime_background(&mut self.audio, self.start_time);
        session.player.release_targets();
        log::debug!("prerender: {name}: its first draw is made (D1178)");
        self.stack.prerendered.park(dir, session, stamp);
        self.prep_end(Job::Prerender, &name);
        if !live {
            self.prerender_next = prerender::next_step(now, Instant::now());
        }
    }

    /// Lets go of the scene being prerendered when the driver has gone two
    /// minutes without finishing one more of its programs, so the scenes after
    /// it are still prepared (D1164). Preparation leaves it alone for the run;
    /// it loads when somebody asks for it, or a cue does.
    fn give_up_prerendering_if_overdue(&mut self) {
        let gl = self.stack.gfx.gl();
        if !self
            .stack
            .prerendering
            .as_mut()
            .is_some_and(|work| work.pending.overdue(gl))
        {
            return;
        }
        let Some(work) = self.stack.prerendering.take() else {
            return;
        };
        let name = self
            .library
            .entries
            .iter()
            .find(|entry| entry.dir == work.dir)
            .map(|entry| entry.name.clone());
        if let Some(name) = name {
            log::warn!(
                "prerender: {name} is set aside from preparation this run: {}, and the driver does not say it will finish; it still loads when asked for",
                strobe_gfx::helper::TIMED_OUT
            );
            strobe_diag::restart::defer_preparing(&name);
        }
        drop(work);
        self.prep_end_job(Job::Prerender);
        self.prerender_next = prerender::next_step(Instant::now(), Instant::now());
        self.note_prerender_step();
    }

    /// Loads library scene `index` (in `dir`) at 1x1, draws it once so the
    /// driver finishes its deferred work, and parks it; a scene that does
    /// not load is marked broken, as a load by hand would mark it.
    fn prerender_one(&mut self, index: usize, dir: PathBuf) {
        let Some(name) = self.library.entries.get(index).map(|e| e.name.clone()) else {
            return;
        };
        let stamp = prerender::stamp(&dir);
        let started = Instant::now();
        self.prep_begin(Job::Prerender, &name);
        let loaded = Session::load(
            self.stack.gfx.gl(),
            self.stack.gfx.caps(),
            &dir,
            &name,
            crate::show::run::PARKED,
            self.start_time,
            &mut self.audio,
        );
        match loaded {
            Ok(mut session) => {
                session.prime_background(&mut self.audio, self.start_time);
                // Drawn once; its buffers start from black when it plays,
                // so none is kept while it waits.
                session.player.release_targets();
                log::debug!(
                    "prerender: {name} in {:.0} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
                if let Some(stamp) = stamp {
                    self.stack.prerendered.park(dir, session, stamp);
                }
                self.set_health(index, Health::Ready);
            }
            Err(error) => {
                log::info!("prerender: {name} does not load: {error}");
                self.set_health(index, Health::Failed(summarize(&error.to_string())));
            }
        }
        self.prep_end(Job::Prerender, &name);
    }

    /// Readies a parked scene to play at `size` from `start`, as a fresh
    /// load would leave it: passes cleared, controls back to the scene's
    /// start, script started over (D542). `None`, with the reason logged,
    /// when it cannot be, and the caller loads the scene afresh.
    fn revive(&mut self, mut session: Session, size: [i32; 2], start: f32) -> Option<Session> {
        if let Err(error) = session.player.reallocate_at(size, self.render_scale) {
            log::warn!("prerender: could not size {}: {error}", session.name);
            return None;
        }
        session.reset_to_start();
        session.restart_script(&mut self.audio, start);
        session.apply_startup_preset();
        session.restart_clock(start);
        Some(session)
    }

    /// Parks the scene that was live, replaced by another, with the
    /// prerendered ones (D542), so going back to it costs no compile. A
    /// scene whose folder was not stamped, or with prerendering off, is let
    /// go.
    fn park_live(&mut self, mut old: Session, stamp: Option<Stamp>) {
        let Some(stamp) = stamp.filter(|_| self.prerender_on()) else {
            return;
        };
        if !self
            .library
            .entries
            .iter()
            .any(|entry| entry.dir == old.dir)
        {
            return;
        }
        if let Err(error) = old.player.resize(crate::show::run::PARKED) {
            log::warn!("prerender: could not park {}: {error}", old.name);
            return;
        }
        old.player.release_targets();
        let dir = old.dir.clone();
        self.stack.prerendered.park(dir, old, stamp);
    }

    /// Whether the library is prerendered: the Settings switch, unless
    /// `--no-prerender` turned it off for this run (D542).
    fn prerender_on(&self) -> bool {
        self.ui_state.prerender.enabled && !self.prerender_off_this_run
    }

    /// Settings' line for the prerender (D542).
    fn note_prerender(&mut self) {
        let prerendered = &self.stack.prerendered;
        self.ui_state.prerender.note = if self.prerender_off_this_run {
            "Off for this run (--no-prerender).".to_string()
        } else if self.culprits.prepare_stopped() {
            "Stopped for this run: preparing scenes ahead reset the graphics driver. A scene compiles when it is loaded.".to_string()
        } else if !self.ui_state.prerender.enabled {
            "Off: a scene compiles when it is first loaded.".to_string()
        } else if prerendered.remaining() > 0 {
            let paused = if self.stack.show.is_some() {
                " Paused while a playlist is loaded."
            } else {
                ""
            };
            format!(
                "{} of {} scenes prerendered.{paused}",
                prerendered.parked(),
                prerendered.total()
            )
        } else {
            format!("{} scenes prerendered.", prerendered.parked())
        };
    }

    /// Turns prerendering on (planned at once) or off (every parked scene
    /// let go), from Settings (D542). Saved with the other preferences.
    fn set_prerender(&mut self, on: bool) {
        self.ui_state.prerender.enabled = on;
        log::info!("prerender {}", if on { "on" } else { "off" });
        self.plan_prerender();
    }

    /// Steps to the next (`delta` 1) or previous (`delta` -1) scene in the
    /// library, skipping scenes known to be broken.
    fn step_scene(&mut self, delta: isize) {
        // With a playlist, previous and next are cue commands (D156).
        if let Some(show) = self.stack.show.as_ref() {
            if show.phase() == Phase::Ready {
                let command = if delta > 0 {
                    Command::Next
                } else {
                    Command::Previous
                };
                self.playlist_command(command);
            }
            return;
        }
        if let Some(index) = self.step_target(delta) {
            self.request_load(index);
        }
    }

    /// The scene a step of `delta` would land on, through what the browser
    /// shows: its sort, search and filter (U-22, D928).
    fn step_target(&mut self, delta: isize) -> Option<usize> {
        let health = &self.health;
        let failed = |index: usize| matches!(health.get(index), Some(Health::Failed(_)));
        let order = self
            .ui_state
            .browser
            .visible(&self.library, &self.health, self.library_rev);
        crate::library::step_in(order, self.playing, delta, failed)
    }

    /// Prepares scene `index` in the browser's preview, without touching
    /// the live scene.
    fn preview_load(&mut self, index: usize) {
        let Some(entry) = self.library.entries.get(index).cloned() else {
            return;
        };
        if !self.make_current(Surface::Control) {
            return;
        }
        let size = self.preview_size();
        // Asked for again while it is on its way (D1183).
        if let Some(had) = self
            .stack
            .preview_loading
            .as_mut()
            .filter(|had| had.scene.dir() == entry.dir)
        {
            had.scene.ask_again();
            return;
        }
        // The one being built was for an earlier click: the last one wins.
        self.cancel_preview_loading();
        self.prep_begin(Job::Load, &entry.name);
        self.stack.preview_loading = Some(PreviewLoading {
            index,
            scene: Arriving::ask(
                self.stack.gfx.gl(),
                self.stack.gfx.caps(),
                &entry.dir,
                &entry.name,
                size,
                self.start_time,
                None,
            ),
        });
        self.poll_preview_loading();
    }

    /// Lets go of a preview that is still being built.
    fn cancel_preview_loading(&mut self) {
        if let Some(loading) = self.stack.preview_loading.take() {
            let name = loading.scene.name().to_string();
            if let Some(pending) = loading.scene.into_pending() {
                self.give_up_building(pending);
            }
            self.prep_end(Job::Load, &name);
        }
    }

    /// Puts the scene being built for the preview in its place once the
    /// driver, or the link helper, is done with it: the show and the preview
    /// there was go on until then (D1178).
    fn poll_preview_loading(&mut self) {
        if self.stack.preview_loading.is_none() || !self.make_current(Surface::Control) {
            return;
        }
        let live = self.picture_is_live();
        let gl = self.stack.gfx.gl();
        gl.picture_is_live(live);
        let caps = self.stack.gfx.caps();
        let Some(PreviewLoading { index, scene }) = self.stack.preview_loading.as_mut() else {
            return;
        };
        let index = *index;
        if scene.is_outdated() {
            let dir = scene.dir().to_path_buf();
            self.cancel_preview_loading();
            if let Some(index) = self.library_index_of(&dir) {
                self.preview_load(index);
            }
            return;
        }
        let built = match scene.poll(gl, caps, &mut self.audio, strobe_gfx::Settle::Asked) {
            Ok(Arrival::Waiting | Arrival::Parked) => return,
            Err(error) => Err(error),
            Ok(Arrival::Ready) => match scene.pending_mut() {
                Some(pending) => {
                    if pending.stage_pictures(gl) {
                        let budget = if live {
                            behind::LIVE_BUILD
                        } else {
                            behind::IDLE_STEP
                        };
                        pending
                            .advance(gl, caps, budget)
                            .map_err(session::LoadError::from)
                    } else {
                        Ok(false)
                    }
                }
                None => Ok(false),
            },
        };
        if matches!(built, Ok(false)) {
            return;
        }
        let Some(PreviewLoading { scene, .. }) = self.stack.preview_loading.take() else {
            return;
        };
        let stamp = scene.stamp();
        let name = scene.name().to_string();
        let found = pending_entry(&self.library.entries, index, scene.dir());
        let finished = match (built, scene.into_pending()) {
            (Ok(_), Some(pending)) => pending.finish(gl, caps),
            (Ok(_), None) => return self.prep_end(Job::Load, &name),
            (Err(error), _) => Err(error),
        };
        self.prep_end(Job::Load, &name);
        // Found by folder: a rescan meanwhile may have moved it.
        let Some((index, entry)) = found else {
            return;
        };
        match finished {
            Ok(mut session) => {
                // What it will show on air, decoded while it is staged, so
                // a move of the fader brings no picture in late (D1157).
                session.choose_media(self.media_override.as_deref());
                // A new staged scene starts from the live one alone (U-32).
                self.deck.reset();
                self.deck_sized = false;
                self.deck_drawn = false;
                let [width, height] = session.player.requested_size();
                if let Some(old) = self.stack.preview.replace(session) {
                    self.rest(old);
                }
                self.preview_index = Some(index);
                self.preview_stamp = stamp;
                self.preview_clock = Instant::now();
                self.set_health(index, Health::Ready);
                log::info!("Previewing {} ({width}x{height})", entry.name);
            }
            Err(error) => self.preview_failed(index, &entry, &error),
        }
    }

    /// The scene asked for as a preview does not load.
    fn preview_failed(
        &mut self,
        index: usize,
        entry: &crate::library::Entry,
        error: &session::LoadError,
    ) {
        failure::report(failures::scene_load(
            &entry.name,
            &entry.dir,
            error,
            self.stack.session.is_some(),
        ));
        self.scene_failed(index, &entry.name, &error.to_string());
    }

    /// The size the staged scene renders at while it is only shown in the
    /// UI: the output's shape, `PREVIEW_WIDTH` wide.
    fn preview_size(&self) -> [i32; 2] {
        let output = self.output_size();
        let aspect = output.height.max(1) as f32 / output.width.max(1) as f32;
        let height = ((PREVIEW_WIDTH as f32 * aspect).round() as i32).max(16);
        [PREVIEW_WIDTH, height]
    }

    /// Throws the preview away.
    fn close_preview(&mut self) {
        self.cancel_preview_loading();
        if let Some(old) = self.stack.preview.take() {
            self.rest(old);
        }
        self.preview_index = None;
        self.controls_staged = false;
        self.deck.reset();
        self.deck_sized = false;
        self.deck_drawn = false;
    }

    /// Lists the library folder again, then the other scene folders
    /// (D538), then Synesthesia's scenes when they are shown (D271),
    /// keeping what is known of each scene.
    fn rescan_library(&mut self) {
        let shown = self.synesthesia.shown(self.ui_state.synesthesia.show);
        let folders = self.listed_folders();
        match Library::scan_with(&self.library.dir, &folders, shown) {
            Ok(library) => {
                self.replace_library(library);
                self.scan_error = None;
            }
            Err(error) => {
                failure::report(
                    Failure::new(Subsystem::Io, "scan")
                        .path(&self.library.dir)
                        .message(&error)
                        .action("the library list was not refreshed"),
                );
                self.scan_error = Some(error);
            }
        }
    }

    /// Puts `library` in place of the one listed, keeping what is known of
    /// each scene, the playing mark and the staged scene by folder. The
    /// selection is let go: its index may now name another scene.
    fn replace_library(&mut self, library: Library) {
        let playing = same_entry(&self.library.entries, self.playing, &library.entries);
        let had_staged = self.preview_index.is_some();
        let staged = same_entry(&self.library.entries, self.preview_index, &library.entries);
        let asked = same_entry(
            &self.library.entries,
            self.pending_preview,
            &library.entries,
        );
        let old: Vec<(std::path::PathBuf, Health)> = self
            .library
            .entries
            .iter()
            .zip(self.health.drain(..))
            .map(|(entry, health)| (entry.dir.clone(), health))
            .collect();
        self.health = library
            .entries
            .iter()
            .map(|entry| {
                old.iter()
                    .find(|(dir, _)| *dir == entry.dir)
                    .map_or(Health::Unknown, |(_, health)| health.clone())
            })
            .collect();
        self.library = library;
        self.library_rev += 1;
        self.ui_state.browser.picked.clear();
        self.playing = playing;
        self.pending_preview = asked;
        // The staged scene may be on the output by now, over a playlist or
        // half mixed in: a scene landing in the drop folder does not take it
        // off (D1141).
        if staged.is_some() {
            self.preview_index = staged;
        } else if had_staged {
            self.close_preview();
        }
        self.ui_state.browser.selected = None;
        self.ui_state.synesthesia.note = self.synesthesia.note(
            self.ui_state.synesthesia.show,
            self.library.synesthesia_count(),
        );
        self.ui_state.scene_folders.status =
            self.library.folders.iter().map(Listed::note).collect();
        self.plan_prerender();
    }

    /// Lists the library again after a source changed in Settings (D271,
    /// D538): everything, or, where the library folder itself cannot be
    /// read, every other source around the entries it had.
    fn relist_library(&mut self) {
        self.rescan_library();
        if self.scan_error.is_some() {
            let mut library = Library {
                dir: self.library.dir.clone(),
                entries: self.library.entries.clone(),
                folders: Vec::new(),
            };
            library.list_others(
                &self.listed_folders(),
                self.synesthesia.shown(self.ui_state.synesthesia.show),
            );
            self.replace_library(library);
        }
    }

    /// Settings' drop folder (D712): switching off stops the watch and
    /// keeps the folder; switching on, or Apply, checks `folder` and
    /// watches it in place of any watch running. A refusal changes nothing
    /// but the line, so a typo never stops a watch that works. What is
    /// accepted is saved, and the library is listed again with or without
    /// the folder's scenes.
    fn set_drop_folder(&mut self, folder: &str, enabled: bool) {
        if enabled {
            let folder = if folder.trim().is_empty() {
                String::new()
            } else {
                whole_folder(folder)
            };
            drop_folder_on(
                &mut self.ui_state.drop_folder,
                self.watch.as_ref(),
                &mut self.pending_watch,
                &folder,
                [&self.library.dir, &self.imports_dir],
            );
        } else if drop_folder_off(
            &mut self.ui_state.drop_folder,
            &mut self.watch,
            &mut self.pending_watch,
        ) {
            log::info!("drop folder: stopped watching");
            self.relist_library();
        }
    }

    /// Takes the answer of the drop folder's check when it has come
    /// (D857): a folder that passed replaces any watch running, is saved
    /// when it came from Settings, and has its scenes listed; one refused
    /// changes nothing but the line.
    fn poll_pending_watch(&mut self) {
        if take_checked_watch(
            &mut self.ui_state.drop_folder,
            &mut self.watch,
            &mut self.pending_watch,
        ) {
            self.relist_library();
        }
    }

    /// Lists Synesthesia's scenes after the library's own, or stops, as the
    /// Settings switch asks (D271), and saves the switch. Switching on looks
    /// for the install again, so one made since launch is found. The
    /// library's own scenes are listed again too; where its folder cannot
    /// be read, only Synesthesia's part changes.
    fn set_show_synesthesia(&mut self, show: bool) {
        self.ui_state.synesthesia.show = show;
        if show {
            self.synesthesia = Synesthesia::detect(self.synesthesia.off_this_run);
        }
        self.relist_library();
        log::info!(
            "Synesthesia's scenes {}: {}",
            if show { "on" } else { "off" },
            self.ui_state.synesthesia.note
        );
    }

    /// Copies the scene folder `dir` into the person's own library under a
    /// free name ([`intake::copy_as_own`], D271), lists the library again,
    /// and selects the copy. When the scene playing (by hand) is the one
    /// copied, the show carries on from the copy without a reload, since
    /// its files are the same: what Strobe writes for it from then on (tags,
    /// a picture, presets) lands in the copy. An Editor open on it moves to
    /// the copy with any unsaved edits.
    fn copy_to_library(&mut self, dir: &Path) {
        let name = strobe_scene::load::folder_title(dir);
        let landed = match intake::copy_as_own(dir, &self.library.dir) {
            Ok(landed) => landed,
            Err(why) => {
                failure::report(
                    Failure::new(Subsystem::Io, "copy to library")
                        .path(dir)
                        .message(&why)
                        .action("nothing was added to the library"),
                );
                self.say(Tone::Error, format!("Could not copy {name}: {why}."));
                return;
            }
        };
        let copy = strobe_scene::load::folder_title(&landed);
        log::info!("copied {} into the library as {copy}", dir.display());
        self.rescan_library();
        let index = self.library.entries.iter().position(|e| e.dir == landed);
        if self.stack.show.is_none()
            && let Some(session) = self.stack.session.as_mut()
            && session.dir == dir
        {
            session.dir.clone_from(&landed);
            session.name.clone_from(&copy);
            self.playing = index;
            self.ui_state.last_scene.clone_from(&copy);
            context::set(context::SCENE, &copy);
            if let Some(index) = index {
                self.set_health(index, Health::Ready);
            }
        }
        if let Some(doc) = self.editor_doc.as_mut()
            && doc.dir == dir
        {
            doc.dir.clone_from(&landed);
            doc.name.clone_from(&copy);
        }
        let row = index.and_then(|index| {
            self.ui_state
                .browser
                .visible(&self.library, &self.health, self.library_rev)
                .iter()
                .position(|visible| *visible == index)
        });
        self.ui_state.browser.selected = index;
        self.ui_state.browser.scroll_to = row;
        self.say(
            Tone::Info,
            format!("{name} is now in your library as {copy}, yours to change."),
        );
    }

    /// Whether the Editor's scene is one of Synesthesia's, worked out once
    /// per scene opened.
    fn editor_read_only(&mut self) -> bool {
        let Some(doc) = self.editor_doc.as_ref() else {
            return false;
        };
        if let Some((dir, read_only)) = &self.editor_read_only
            && *dir == doc.dir
        {
            return *read_only;
        }
        let read_only = self.synesthesia.owns(&doc.dir);
        self.editor_read_only = Some((doc.dir.clone(), read_only));
        read_only
    }

    // ------------------------------------------------------------ playlists

    /// The size the live scene renders at: the output window times the
    /// render scale.
    fn full_render_size(&self) -> [i32; 2] {
        let window = self.output_size();
        session::render_size(
            [window.width, window.height],
            self.render_scale,
            self.stack.gfx.caps().info.max_texture_size,
        )
    }

    /// Runs `f` on the show with an [`Env`] built from the context, the live
    /// scene's slot, the compositor and the audio. The show is taken out of
    /// the stack for the call, so the borrows are disjoint, and put back.
    fn run_show<R>(&mut self, f: impl FnOnce(&mut Show, &mut Env<'_>) -> R) -> Option<R> {
        let mut show = self.stack.show.take()?;
        let full = self.full_render_size();
        let window = self.output_size();
        let live = self
            .stack
            .session
            .as_ref()
            .map(|session| session.player.render_size());
        let mouse = self
            .mouse
            .uniforms([window.width, window.height], show_mouse_size(live, full));
        let date = self.local_date.now();
        let result = {
            let mut env = Env {
                gl: self.stack.gfx.gl(),
                caps: self.stack.gfx.caps(),
                active: &mut self.stack.session,
                compositor: &mut self.stack.compositor,
                audio: &mut self.audio,
                full_size: full,
                scale: self.render_scale,
                start_time: self.start_time,
                mouse,
                date,
                media: self.media_override.as_deref(),
            };
            f(&mut show, &mut env)
        };
        self.stack.show = Some(show);
        Some(result)
    }

    /// Acts on what a show frame decided.
    fn apply_show_report(&mut self, report: show::FrameReport) {
        self.playlist_ui.dirty |= report.recorded;
        if let Some(on) = report.blackout
            && self.blackout != on
        {
            self.blackout = on;
            self.note_blackout();
            log::info!("blackout {}", if on { "on" } else { "off" });
        }
        if let Some(notice) = report.notice {
            let tone = if notice.warning {
                Tone::Warning
            } else {
                Tone::Info
            };
            // "Resumed ..." and "Cue 1 was skipped" are how a playlist comes
            // back after a recovery: they must not take the banner that says
            // there was one (D1175).
            let recovered = self
                .notice
                .as_ref()
                .is_some_and(|notice| Some(notice.since) == self.recovered_at);
            if recovered {
                self.warnings.record(tone, &notice.text);
            } else {
                self.say(tone, notice.text);
            }
        }
    }

    /// Drops the host-only actions ([`crate::desktop::host_only`]) a UI
    /// pass that carried remote desktop input produced, from `from` on, and
    /// says so on the banner both screens show (D275).
    fn refuse_remote(&mut self, actions: &mut Vec<Action>, from: usize) {
        let mut position = 0;
        let mut refused = false;
        actions.retain(|action| {
            position += 1;
            let refuse = position > from && crate::desktop::host_only(action);
            if refuse {
                log::warn!("remote desktop: refused {action:?}; it is host-only");
            }
            refused |= refuse;
            !refuse
        });
        if refused {
            self.say(
                Tone::Warning,
                "A remote desktop cannot pair devices, start listeners or change OSC. Do that \
                 at this computer.",
            );
        }
    }

    /// Shows a banner.
    fn say(&mut self, tone: Tone, text: impl Into<String>) {
        let text = text.into();
        self.warnings.record(tone, &text);
        self.notice = Some(Notice {
            tone,
            text,
            since: Instant::now(),
            offer: None,
        });
    }

    /// Hears from the look for an older version's folder and from the copy
    /// (D1202). The offer is one notice with one button; it waits while
    /// another notice is up and comes back after it.
    fn poll_carry_over(&mut self) {
        match self.carry.poll() {
            Some(crate::carryover::Event::Found(found)) => {
                log::info!(
                    "an older version's folder has own scenes or presets: {}",
                    found.from.display()
                );
            }
            Some(crate::carryover::Event::Copied(found, report)) => {
                let tone = if report.failed > 0 {
                    Tone::Warning
                } else {
                    Tone::Info
                };
                self.say(tone, report.summary(&found));
                self.rescan_library();
            }
            None => {}
        }
        if self.notice.is_none()
            && let Some(found) = self.carry.found()
        {
            self.notice = Some(Notice {
                tone: Tone::Info,
                text: found.offer(),
                since: Instant::now(),
                offer: Some((CARRY_OVER_LABEL, Action::CarryOver)),
            });
        }
    }

    /// Dismissing the offer is a no: that folder is not offered again.
    fn decline_carry_over(&mut self) {
        if self.notice.as_ref().is_some_and(offers_carry_over)
            && let Some(found) = self.carry.decline()
        {
            self.ui_state.carry_over_offered = found.from.display().to_string();
        }
    }

    /// Whether `dir` is a scene folder of Synesthesia's, which Strobe never
    /// writes into (D271). When it is, the write is refused with a notice
    /// that says why and offers Copy to my library; `what` finishes "To
    /// ..., copy it into your library first" ("tag it", "save presets").
    fn refuse_read_only(&mut self, dir: &Path, name: &str, what: &str) -> bool {
        let Some(notice) = read_only_refusal(&self.synesthesia, dir, name, what) else {
            return false;
        };
        log::info!(
            "{name} is one of Synesthesia's scenes ({}); refused to {what}",
            dir.display()
        );
        self.notice = Some(notice);
        true
    }

    /// Notices a new current cue: the browser's "playing" mark follows it,
    /// the crash report names its scene, and the adaptive controller waits a
    /// second before judging the new load (D64).
    fn sync_playing(&mut self, now: Instant) {
        let cue = self
            .stack
            .show
            .as_ref()
            .and_then(|show| show.clock().current());
        if cue == self.last_cue {
            return;
        }
        self.last_cue = cue;
        let Some(live) = cue else {
            return;
        };
        if let Some(scene) = self
            .stack
            .show
            .as_ref()
            .and_then(|show| show.cue_scene(live))
            .map(str::to_string)
        {
            self.playing_started = Some((scene.clone(), self.output_frames));
            self.playing_faults(&scene);
        }
        // The death of a playlist is not any scene's fault, but the next
        // start can say which cue it was (D956).
        if let Some(scene) = self
            .stack
            .show
            .as_ref()
            .and_then(|show| show.cue_scene(live))
        {
            self.run_marker.cue(live + 1, scene);
        }
        if let Some(session) = self.stack.session.as_mut() {
            // The first cue after a resume gets the controls the operator
            // had left (P-12), if it is the scene they were saved for.
            // A show that started at its first cue instead is not that cue
            // again, whatever its scene (D1142).
            if let Some((scene, targets)) = self.pending_targets.take()
                && scene == session.name
                && self.stack.show.as_ref().is_some_and(Show::resumed)
            {
                session.restore_control_targets(&targets);
                if let Some(show) = self.stack.show.as_mut() {
                    show.targets_restored(session, &targets);
                }
            }
            self.playing = self
                .library
                .entries
                .iter()
                .position(|entry| entry.dir == session.dir);
            self.remote.engine.cancel_learn();
            context::set(context::SCENE, &session.name);
        }
        self.scene_loaded_for_perf(now);
    }

    /// Saves where the tempo comes from and the number held (D1364). A tapped
    /// tempo belongs to the song playing, so Tap is saved as Auto: the next
    /// start hears the music.
    fn keep_tempo(&mut self) {
        use crate::audio::TempoSource;
        let saved = match self.audio.tempo_source() {
            TempoSource::Tap => TempoSource::Auto,
            source @ (TempoSource::Auto | TempoSource::Manual | TempoSource::MidiClock) => source,
        };
        if self.ui_state.audio.tempo_source != saved.key() {
            self.ui_state.audio.tempo_source = saved.key().to_string();
        }
        self.ui_state.audio.manual_bpm = self.audio.manual_bpm();
    }

    /// The saved channels and delay of the chosen audio device, made if it
    /// has none yet (P-22).
    fn device_pref(&mut self) -> &mut crate::prefs::DevicePref {
        let key = crate::audio::choice_key(self.audio.choice());
        self.ui_state.audio.devices.entry(key).or_default()
    }

    /// Every five seconds, hands the resume thread the active scene's
    /// control targets if they changed (P-12). The text is built only then.
    fn save_targets(&mut self, dt: f32) {
        self.targets_due -= dt;
        if self.targets_due > 0.0 {
            return;
        }
        self.targets_due = 5.0;
        let (Some(show), Some(session)) = (self.stack.show.as_ref(), self.stack.session.as_ref())
        else {
            return;
        };
        if show.ended() || self.pending_targets.is_some() {
            return;
        }
        let Some(text) = show::controls::encode(&session.name, &show.operators_targets(session))
        else {
            return;
        };
        if text != self.targets_sent {
            self.targets_sent.clone_from(&text);
            show.save_controls(text);
        }
    }

    /// Tells the performance controller a scene went live. A scene that
    /// pins its final pass (D280) to a frame that counts on its own pixels
    /// (D1240) draws the same at every scale, so the scale goes back to the
    /// ceiling with it and the next resize is a no-op.
    fn scene_loaded_for_perf(&mut self, now: Instant) {
        let pinned = self
            .stack
            .session
            .as_ref()
            .and_then(|session| session.player.ignores_scale());
        self.stack.perf.scene_loaded(now, pinned);
        if pinned.is_some() {
            self.render_scale = self.stack.perf.scale();
        }
    }

    /// Frames of playback since the show became ready, for screenshot
    /// timing; `None` while it is still compiling.
    fn shot_frames(&self) -> Option<u64> {
        match self.stack.show.as_ref() {
            None => Some(self.output_frames),
            Some(show) if show.phase() == Phase::Ready => Some(
                self.output_frames
                    .saturating_sub(self.ready_frames.unwrap_or(0)),
            ),
            Some(_) => None,
        }
    }

    /// Runs a transport command on the playlist's clock.
    fn playlist_command(&mut self, command: Command) -> bool {
        self.stack
            .show
            .as_mut()
            .is_some_and(|show| show.command(command))
    }

    /// Loads a playlist file. A file that does not parse is refused with the
    /// precise error and the previous playlist (if any) keeps playing.
    fn load_playlist(&mut self, path: &Path) {
        match strobe_playlist::file::load(path) {
            Ok(playlist) => {
                if self.stack.show.is_some() {
                    // The show that is playing keeps playing until the new
                    // one has compiled every scene (U-17, D968).
                    self.stage_playlist(path, playlist);
                    return;
                }
                self.drop_show();
                let resume = self.resume_point();
                self.pending_targets = resume.as_ref().and_then(|_| {
                    show::controls::load(&show::resume::controls_path(&self.data_dir))
                });
                self.adopt_playlist_file(path);
                self.start_show(Some(path.to_path_buf()), playlist, resume);
            }
            Err(error) => {
                failure::report(
                    Failure::new(Subsystem::Playlist, "load")
                        .path(path)
                        .message(&error)
                        .action(if self.stack.show.is_some() {
                            "keeping the previous playlist"
                        } else {
                            "no playlist loaded"
                        }),
                );
                self.playlist_ui.status = Some((true, error.to_string()));
                self.ui_state.forget_playlist(&path.display().to_string());
                self.say(Tone::Error, format!("Playlist not loaded: {error}"));
            }
        }
    }

    /// The resume point of the last show, when resuming is on.
    fn resume_point(&self) -> Option<ResumePoint> {
        if self.resume_enabled {
            show::resume::load(&show::resume::path(&self.data_dir))
        } else {
            None
        }
    }

    /// Points the playlist pane at the file now playing.
    fn adopt_playlist_file(&mut self, path: &Path) {
        self.playlist_ui.path = path.display().to_string();
        self.ui_state.remember_playlist(&self.playlist_ui.path);
        self.playlist_ui.status = None;
        self.playlist_ui.dirty = false;
        self.playlist_ui.external_change = None;
        // Edits a crash left unsaved are offered back, not applied (D943).
        self.autosave.reset();
        self.playlist_ui.recovery =
            strobe_playlist::file::recoverable(path).map(|_| path.display().to_string());
    }

    /// Starts compiling `playlist` behind the show that is playing. A
    /// second request replaces the first. [`Self::compile_incoming_step`]
    /// does the work and [`Self::commit_incoming`] swaps it in.
    fn stage_playlist(&mut self, path: &Path, playlist: Playlist) {
        let name = playlist.name.clone();
        let mut show = Show::new(
            Some(path.to_path_buf()),
            playlist,
            &self.library,
            None,
            None,
        );
        show.hold_start();
        show.keep_apart(self.culprits.kept_apart());
        let steps = show.progress().total;
        log::info!("playlist \"{name}\" staged behind the one playing: {steps} step(s) to compile");
        self.drop_incoming();
        self.stack.incoming = Some(Incoming {
            show,
            path: path.to_path_buf(),
        });
        self.say(
            Tone::Info,
            format!(
                "Opening \"{name}\": compiling {steps} step(s). The playlist now playing carries on until it is ready."
            ),
        );
    }

    /// One compile step of the staged playlist, swapped in as the show for
    /// the duration so the ordinary step does the work.
    fn compile_incoming_step(&mut self) {
        let Some(incoming) = self.stack.incoming.take() else {
            return;
        };
        let Incoming { show, path } = incoming;
        let old = self.stack.show.replace(show);
        self.compile_current_show_step();
        let Some(show) = std::mem::replace(&mut self.stack.show, old) else {
            return;
        };
        if show.compiled() {
            self.commit_incoming(show, &path);
        } else {
            self.stack.incoming = Some(Incoming { show, path });
        }
    }

    /// The staged playlist is ready: the old show ends (saving where it
    /// was) and the new one starts. The order is
    /// [`show::changeover::commit`]'s, which a test drives.
    fn commit_incoming(&mut self, show: Show, path: &Path) {
        show::changeover::commit(self, show, path);
    }

    /// Starts compiling and playing `playlist`.
    fn start_show(
        &mut self,
        source: Option<PathBuf>,
        playlist: Playlist,
        resume: Option<ResumePoint>,
    ) {
        let writer = self
            .resume_enabled
            .then(|| show::resume::ResumeWriter::start(show::resume::path(&self.data_dir)));
        // No single scene is to blame for a death while a playlist plays.
        self.run_marker.no_scene();
        let (name, cues) = (playlist.name.clone(), playlist.cue_count());
        let show = Show::new(source, playlist, &self.library, resume, writer);
        log::info!(
            "playlist \"{name}\": {cues} cue(s), {} step(s) to compile before it plays",
            show.progress().total
        );
        let mut show = show;
        show.keep_apart(self.culprits.kept_apart());
        self.stack.show = Some(show);
        self.show_blackout();
        self.reset_show_state();
        // The playlist plays its own cues: a scene still loading by hand is
        // not wanted any more.
        self.cancel_loading();
    }

    /// Lets go of a playlist staged behind the one playing.
    fn drop_incoming(&mut self) {
        if let Some(mut incoming) = self.stack.incoming.take() {
            for pending in incoming.show.take_unwanted(true) {
                self.give_up_building(pending);
            }
        }
    }

    /// Closes the playlist, saving where it was. The live scene keeps
    /// playing.
    fn drop_show(&mut self) {
        // A playlist staged behind it was meant to replace it; it goes too.
        self.drop_incoming();
        self.keep_recording();
        if let Some(mut show) = self.stack.show.take() {
            for pending in show.take_unwanted(true) {
                self.give_up_building(pending);
            }
            // Edits made in the last half minute are in no file yet: whatever
            // ends the show, they are offered back with it (D1142).
            show::autosave::keep(&show, self.playlist_ui.dirty);
            show.finish();
        }
        self.reset_show_state();
    }

    /// Forgets what belonged to the show that was playing: its cue, its
    /// clock marks, its cue cards and a cue import in progress.
    fn reset_show_state(&mut self) {
        self.last_cue = None;
        self.playing_started = None;
        self.settle_since = None;
        self.settle_warned = false;
        self.ready_frames = None;
        self.playlist_ui.forget_cues();
        self.pending_cue_import.playlist_changed();
        self.save_asked.playlist_changed();
    }

    /// [`Self::drop_show`], saying why.
    fn unload_show(&mut self, why: &str) {
        if self.stack.show.is_none() {
            return;
        }
        self.drop_show();
        log::info!("playlist unloaded: {why}");
        self.say(
            Tone::Info,
            format!("Playlist stopped: {why}. The current scene keeps playing."),
        );
    }

    /// Compiles one more of the playlist's scenes, if it still has some.
    /// Called once per control-window frame, after the frame is painted, so
    /// no frame is blocked for more than one scene (D151), and where the
    /// driver compiles in the background, for none (D859).
    fn compile_show_step(&mut self) {
        if self.stack.incoming.is_some() {
            self.compile_incoming_step();
        }
        self.compile_current_show_step();
    }

    /// [`Self::compile_show_step`] for the show in `stack.show`.
    fn compile_current_show_step(&mut self) {
        // A playlist's precompile is not background work: every recovery
        // reloads the playlist and compiles it again. Once preparing has
        // stopped for the run (D1062), the precompile ends too, and the
        // show starts with what it has (D1113).
        if self.culprits.prepare_stopped()
            && let Some(show) = self.stack.show.as_mut()
        {
            show.end_precompile();
        }
        let compiling = self
            .stack
            .show
            .as_ref()
            .is_some_and(|show| show.phase() == Phase::Compiling);
        if !compiling {
            return;
        }
        // After a loss with several suspects scenes are prepared one at a
        // time, with a frame and a status read between them (D1115): the
        // show hands over one, and waits while anything else is being
        // prepared or has not been read healthy yet.
        let serial = self.culprits.one_at_a_time();
        if serial {
            let own_in_flight = self
                .stack
                .show
                .as_ref()
                .is_some_and(|show| !show.in_flight_names().is_empty());
            if self.preparing.busy_besides(Job::Playlist)
                || (!own_in_flight && self.preparing.busy(self.output_frames, Instant::now()))
            {
                return;
            }
        }
        let step = self.run_show(|show, env| {
            show.set_serial(serial);
            let settling = show.settling_names();
            let step = show.compile_step(env);
            let in_flight = show.in_flight_names();
            (step, in_flight, show.take_unwanted(false), settling)
        });
        let Some((step, in_flight, unwanted, settling)) = step else {
            return;
        };
        for pending in unwanted {
            self.give_up_building(pending);
        }
        // The fault fires once, when a scene begins, not at each frame it
        // is in flight.
        for name in &in_flight {
            if !self.preparing.is_under_way(Job::Playlist, name) {
                self.preparing_faults(name);
            }
        }
        let seen = match &step {
            // Seen when it began, and not under way since it settles.
            Step::Finished(done) => {
                settling.contains(&done.scene)
                    || self.preparing.is_under_way(Job::Playlist, &done.scene)
            }
            Step::Waiting | Step::Done => false,
        };
        let names: Vec<&str> = in_flight.iter().map(String::as_str).collect();
        self.preparing
            .sync(Job::Playlist, &names, self.output_frames, Instant::now());
        let Step::Finished(step) = step else {
            self.publish_preparing();
            return;
        };
        if !seen {
            self.preparing_faults(&step.scene);
        }
        self.prep_end(Job::Playlist, &step.scene);
        if let Some(index) = step
            .dir
            .as_deref()
            .and_then(|dir| self.library_index_of(dir))
        {
            let health = match step.failure {
                Some(reason) => Health::Failed(summarize(&reason)),
                None => Health::Ready,
            };
            self.set_health(index, health);
        }
    }

    /// The playlist file was saved: reload it, keeping the old playlist if
    /// the new one does not parse.
    fn reload_playlist_file(&mut self, path: PathBuf) {
        match strobe_playlist::file::load(&path) {
            Ok(playlist) => {
                if let Some(show) = self.stack.show.as_mut() {
                    log::info!("playlist file changed: reloading {}", path.display());
                    let rev = show.rev();
                    show.replace_playlist(playlist, &self.library);
                    // The file's cues may be in another order now, so the
                    // selection's row numbers name other cues (the edit
                    // path keeps it by following the edited cue instead).
                    if show.rev() != rev {
                        self.playlist_ui.forget_cues();
                        self.pending_cue_import.playlist_changed();
                    }
                    self.playlist_ui.status = Some((false, format!("Reloaded {}", path.display())));
                    self.playlist_ui.dirty = false;
                    self.playlist_ui.external_change = None;
                    show::autosave::clear(&path);
                }
            }
            Err(error) => {
                failure::report(
                    Failure::new(Subsystem::Playlist, "reload")
                        .path(&path)
                        .message(&error)
                        .action("keeping the playlist that is playing"),
                );
                self.playlist_ui.status = Some((true, error.to_string()));
                self.say(
                    Tone::Warning,
                    format!("The saved playlist has an error; the old one keeps playing. {error}"),
                );
            }
        }
    }

    /// Looks at the playlist file once a second.
    fn poll_playlist_file(&mut self, dt: f32) {
        let Some(path) = self
            .stack
            .show
            .as_mut()
            .and_then(|show| show.poll_file(f64::from(dt)))
        else {
            return;
        };
        if self.playlist_ui.dirty {
            // Unsaved edits are never thrown away by a change on disk
            // (D213): the pane asks which to keep.
            log::info!(
                "playlist file changed on disk with unsaved edits: keeping the edits ({})",
                path.display()
            );
            self.playlist_ui.external_change = Some(path.display().to_string());
            return;
        }
        self.reload_playlist_file(path);
    }

    /// Copies the playlist's unsaved edits to its autosave file thirty
    /// seconds after an edit (P-13, D943). The write is on a thread of its
    /// own; a playlist with no file yet is not copied.
    fn autosave_playlist(&mut self, dt: f32) {
        let Some(show) = self.stack.show.as_ref() else {
            return;
        };
        if !self
            .autosave
            .tick(f64::from(dt), self.playlist_ui.dirty, show.rev())
        {
            return;
        }
        if let Some(source) = show.source() {
            // The thread ends by itself; nothing waits for it.
            let _ = show::autosave::write(show.playlist().clone(), source.to_path_buf());
        }
    }

    /// Takes back the edits the autosave kept, as unsaved edits again.
    fn recover_playlist_edits(&mut self) {
        let Some(path) = self.playlist_ui.recovery.take() else {
            return;
        };
        let path = PathBuf::from(path);
        let Some(recovered) = strobe_playlist::file::recoverable(&path) else {
            self.say(Tone::Warning, "The autosave could not be read any more.");
            return;
        };
        let Some(show) = self.stack.show.as_mut() else {
            return;
        };
        show.replace_playlist(recovered, &self.library);
        self.playlist_ui.forget_cues();
        self.pending_cue_import.playlist_changed();
        self.playlist_ui.dirty = true;
        self.playlist_ui.status = Some((
            false,
            "Recovered the unsaved edits. Save to keep them.".to_string(),
        ));
        log::info!("playlist: recovered unsaved edits from {}", path.display());
    }

    /// Ends a recording of control moves, if one is on, and keeps it in the
    /// playlist: the show is about to go (D1304).
    fn keep_recording(&mut self) {
        if let Some(show) = self.stack.show.as_mut() {
            show.stop_recording();
            self.playlist_ui.dirty |= show.take_recorded();
        }
    }

    /// Records control moves into the cue that is playing, or stops.
    fn toggle_recording(&mut self) {
        let Some(show) = self.stack.show.as_mut() else {
            self.say(
                Tone::Info,
                "Recording control moves needs a playlist. Open one in Playlist.",
            );
            return;
        };
        if show.moves().is_recording() {
            show.stop_recording();
        } else if !show.start_recording() {
            self.say(Tone::Info, "No cue is playing, so nothing is recorded.");
        }
    }

    /// Forgets the control moves of the cue that is playing, a recording
    /// under way included. The selection in the pane stays where it is.
    fn clear_recorded_moves(&mut self) {
        let Some(show) = self.stack.show.as_mut() else {
            return;
        };
        let was_on = show.moves().is_recording();
        show.discard_recording();
        let cue = show
            .clock()
            .current_cue()
            .map(|cue| (&cue.resolved, cue.resolved.moves.is_some()));
        let Some((at, true)) = cue.map(|(cue, has)| {
            let at = crate::show::edit::At {
                section: cue.section,
                cue: cue.cue,
            };
            (at, has)
        }) else {
            self.say(
                Tone::Info,
                if was_on {
                    "The recording was thrown away."
                } else {
                    "The cue has no recorded moves."
                },
            );
            return;
        };
        let selected = self.playlist_ui.selected;
        let also = self.playlist_ui.also.clone();
        self.edit_cue(at, &crate::show::edit::CueEdit::ClearMoves);
        self.playlist_ui.selected = selected;
        self.playlist_ui.also = also;
        self.say(
            Tone::Info,
            "Cleared the cue's recorded moves. Save the playlist to keep that.",
        );
    }

    /// Makes one change to a cue of the loaded playlist (D213). The new
    /// playlist goes through the same replace a reload does, so only new
    /// scenes are compiled and the show keeps its place.
    fn edit_cue(&mut self, at: crate::show::edit::At, edit: &crate::show::edit::CueEdit) {
        let Some(show) = self.stack.show.as_mut() else {
            return;
        };
        match crate::show::edit::apply(show.playlist(), at, edit) {
            Ok((playlist, landed)) => {
                show.replace_playlist(playlist, &self.library);
                self.pending_cue_import.cue_edited(at, edit);
                self.playlist_ui.dirty = true;
                self.playlist_ui.status = None;
                // Rows may have moved; a multi-selection would point at
                // the wrong ones.
                self.playlist_ui.also.clear();
                self.playlist_ui.selected = landed.and_then(|landed| {
                    show.rows()
                        .iter()
                        .find(|row| row.section == landed.section && row.cue == landed.cue)
                        .map(|row| row.index)
                });
                log::info!(
                    "playlist: {edit:?} at section {} cue {}",
                    at.section + 1,
                    at.cue + 1
                );
            }
            Err(why) => {
                self.playlist_ui.status = Some((true, format!("Could not change the cue: {why}")));
            }
        }
    }

    /// Adds the picked library scenes to the loaded playlist, after the
    /// selected cue or at its end (U-31).
    fn add_scenes_to_playlist(&mut self, names: &[String]) {
        let Some(show) = self.stack.show.as_mut() else {
            return;
        };
        let after = self.playlist_ui.selected.and_then(|selected| {
            show.rows()
                .iter()
                .find(|row| row.index == selected)
                .map(|row| crate::show::edit::At {
                    section: row.section,
                    cue: row.cue,
                })
        });
        match crate::show::edit::insert_scenes(show.playlist(), after, names) {
            Ok((playlist, landed)) => {
                show.replace_playlist(playlist, &self.library);
                self.playlist_ui.dirty = true;
                self.playlist_ui.status = None;
                self.playlist_ui.also.clear();
                // The next scene goes after this one, not between it and
                // the cue that was selected (D1154).
                if after.is_some() {
                    self.playlist_ui.selected = landed.and_then(|landed| {
                        show.rows()
                            .iter()
                            .find(|row| row.section == landed.section && row.cue == landed.cue)
                            .map(|row| row.index)
                    });
                }
                self.ui_state.browser.picked.clear();
                log::info!("playlist: added {} scenes", names.len());
                self.say(Tone::Info, format!("Added {}.", scenes_named(names)));
            }
            Err(why) => {
                self.playlist_ui.status = Some((true, format!("Could not add the scenes: {why}")));
            }
        }
    }

    /// Starts a playlist of the picked library scenes, one cue each, in the
    /// order picked. A loaded playlist with unsaved edits is not replaced
    /// (U-31).
    fn new_playlist_from(&mut self, names: &[String]) {
        if self.stack.show.is_some() && self.playlist_ui.dirty {
            self.say(
                Tone::Warning,
                "The playlist has unsaved changes. Save it, or unload it, before starting another.",
            );
            return;
        }
        let playlist = Playlist::new("Picked scenes");
        let Ok((playlist, _)) = crate::show::edit::insert_scenes(&playlist, None, names) else {
            return;
        };
        self.drop_show();
        self.playlist_ui.path.clear();
        self.playlist_ui.dirty = true;
        self.ui_state.browser.picked.clear();
        self.start_show(None, playlist, None);
        self.say(
            Tone::Info,
            format!(
                "Started a playlist with {}. Save it from Playlist.",
                scenes_named(names)
            ),
        );
    }

    /// A new playlist of the favourites, or of what the browser shows
    /// (U-23, U-31, D968).
    fn new_playlist_from_view(&mut self, source: crate::ui::PlaylistSource) {
        let names: Vec<String> = match source {
            crate::ui::PlaylistSource::Favourites => self
                .library
                .entries
                .iter()
                .filter(|entry| self.ui_state.browser.is_favourite(&entry.name))
                .map(|entry| entry.name.clone())
                .collect(),
            crate::ui::PlaylistSource::Search => {
                let shown = self
                    .ui_state
                    .browser
                    .visible(&self.library, &self.health, self.library_rev)
                    .to_vec();
                shown
                    .into_iter()
                    .filter_map(|index| self.library.entries.get(index))
                    .map(|entry| entry.name.clone())
                    .collect()
            }
        };
        if names.is_empty() {
            self.say(
                Tone::Info,
                match source {
                    crate::ui::PlaylistSource::Favourites => {
                        "No favourites yet: star a scene in the library first."
                    }
                    crate::ui::PlaylistSource::Search => "The search shows no scenes.",
                },
            );
            return;
        }
        self.new_playlist_from(&names);
    }

    /// Makes one setting edit to several cues (D230). The selection stays.
    fn edit_cues(&mut self, ats: &[crate::show::edit::At], edit: &crate::show::edit::CueEdit) {
        let Some(show) = self.stack.show.as_mut() else {
            return;
        };
        match crate::show::edit::apply_many(show.playlist(), ats, edit) {
            Ok(playlist) => {
                show.replace_playlist(playlist, &self.library);
                self.playlist_ui.dirty = true;
                self.playlist_ui.status = None;
                if matches!(edit, crate::show::edit::CueEdit::SetEnabled(false)) {
                    // The disabled cues leave the timeline; so does the
                    // selection that named them.
                    self.playlist_ui.also.clear();
                    self.playlist_ui.selected = None;
                }
                log::info!("playlist: {edit:?} on {} cues", ats.len());
            }
            Err(why) => {
                self.playlist_ui.status = Some((true, format!("Could not change the cues: {why}")));
            }
        }
    }

    /// Runs the Generate form and keeps the result as a preview.
    fn generate_preview(&mut self) {
        let (result, excluded) = match self.playlist_ui.form.spec() {
            Ok(spec) => {
                let snapshot = show::generate::snapshot(&self.library);
                // Which scenes the exclude field left out, for the preview
                // to say (D264).
                let excluded = show::generate::excluded(&snapshot, &spec);
                let made = strobe_playlist::generate(&snapshot, &spec)
                    .map_err(|e| show::generate::explain(&e, &self.library, &excluded));
                (made, excluded)
            }
            Err(error) => (Err(error), Vec::new()),
        };
        self.playlist_ui.preview = Some(result);
        self.playlist_ui.excluded = excluded;
    }

    /// Adds the previewed section to the playlist (starting one if none is
    /// loaded).
    fn generate_commit(&mut self) {
        let Some(Ok(made)) = self.playlist_ui.preview.take() else {
            return;
        };
        let name = made.section.name.clone();
        let cues = made.section.cues.len();
        match self.stack.show.as_mut() {
            Some(show) => {
                let mut playlist = show.playlist().clone();
                playlist.sections.push(made.section);
                show.replace_playlist(playlist, &self.library);
            }
            None => {
                let mut playlist = Playlist::new("Generated");
                playlist.sections.push(made.section);
                self.start_show(None, playlist, None);
            }
        }
        self.playlist_ui.dirty = true;
        self.playlist_ui.generate_open = false;
        self.playlist_ui.status = Some((
            false,
            format!("Added section \"{name}\" with {cues} cue(s). Save to keep it."),
        ));
    }

    /// Writes the playlist to its own file. One without a file is saved
    /// through the dialog ([`Self::save_playlist_as`]).
    fn save_playlist(&mut self) {
        let Some(show) = self.stack.show.as_mut() else {
            return;
        };
        let Some(target) = show.source().map(Path::to_path_buf) else {
            self.playlist_ui.status = Some((
                true,
                "It has no file yet: press Save on the computer running the show and choose one."
                    .to_string(),
            ));
            return;
        };
        show::saving::write(show, &mut self.playlist_ui, &target);
    }

    /// Writes the playlist to the file chosen in the save dialog (D1154),
    /// if it is still the playlist that was asked about (D1172).
    fn save_playlist_as(&mut self, chosen: &Path) {
        let same = self.save_asked.answered();
        let Some(show) = self.stack.show.as_mut().filter(|_| same) else {
            self.playlist_ui.status = Some((
                true,
                "Not saved: another playlist was opened, or this one was unloaded, while the \
                 save dialog was up."
                    .to_string(),
            ));
            return;
        };
        match show::saving::target(chosen) {
            Ok(target) => {
                if show::saving::write(show, &mut self.playlist_ui, &target) {
                    let text = target.display().to_string();
                    self.ui_state.remember_playlist(&text);
                    self.playlist_ui.path = text;
                }
            }
            Err(why) => self.playlist_ui.status = Some((true, why)),
        }
    }

    // ------------------------------------------------------ Shadertoy import

    /// A file or folder dropped on a window, sent where it belongs
    /// (`intake::classify`, D218): the import worker, the playlist loader,
    /// `syn_Media`, or the library.
    fn dropped(&mut self, path: &std::path::Path) {
        let kind = intake::classify(path);
        log::info!("dropped {} ({kind:?})", path.display());
        match kind {
            intake::Dropped::Shadertoy => {
                self.submit_import(Input::Text(path.display().to_string()), false);
            }
            intake::Dropped::Playlist => {
                self.ui_state.panes.open(Pane::Playlist);
                self.load_playlist(path);
            }
            // The open picker's: its colours are wanted, not the picture.
            intake::Dropped::Media if self.drops_on_palettes(path) => {
                self.palettes.read_picture(path);
            }
            intake::Dropped::Media => self.set_media(Some(path.to_path_buf())),
            intake::Dropped::Scene(dir) => self.dropped_scene(&dir),
            intake::Dropped::Pack(scenes) => {
                log::info!("adding {} scenes to the library", scenes.len());
                match self.pack.as_mut() {
                    Some(pack) => pack.extend(scenes),
                    None => self.pack = Some(intake::Pack::new(scenes)),
                }
            }
            intake::Dropped::Exports(files) => {
                self.start_batch(files, true);
            }
            intake::Dropped::Unknown(why) => {
                log::warn!("dropped {}: {why}", path.display());
                self.say(Tone::Warning, why);
            }
        }
    }

    /// Whether a file dropped now is for the palette picker (D1273): it is a
    /// picture, and the picker's list is on screen.
    fn drops_on_palettes(&self, path: &Path) -> bool {
        self.palettes.on_screen && crate::colour_palettes::is_picture(path)
    }

    /// Acts on the files dropped since the last frame (D712): two or more
    /// Shadertoy exports, or a folder of them, are one batch; everything
    /// else goes where [`Self::dropped`] sends it, in the order dropped.
    fn flush_drops(&mut self) {
        if self.pending_drops.is_empty() {
            return;
        }
        let drops: Vec<(PathBuf, intake::Dropped)> = std::mem::take(&mut self.pending_drops)
            .into_iter()
            .map(|path| {
                let kind = intake::classify(&path);
                (path, kind)
            })
            .collect();
        let grouped = intake::group(drops);
        if !grouped.batch.is_empty() {
            self.start_batch(grouped.batch, true);
        }
        for (path, _) in grouped.single {
            self.dropped(&path);
        }
    }

    /// Imports `files` as one batch (D712), or adds them to the batch
    /// running. A drop opens the Import pane, where the results are
    /// listed; the watched folder opens nothing.
    /// Returns the exports a full batch left out.
    fn start_batch(&mut self, files: Vec<PathBuf>, open_pane: bool) -> Vec<PathBuf> {
        log::info!("batch import: {} Shadertoy export(s)", files.len());
        let batch = self
            .import_state
            .batch
            .get_or_insert_with(import::Batch::default);
        let cut_before = batch.cut();
        let left_out = batch.extend(files);
        let cut = batch.cut();
        if open_pane {
            self.ui_state.panes.open(Pane::Import);
        }
        // The cap, said when it is hit rather than only in the summary at
        // the end (D782); counted once per file, so a watched folder that
        // offers the same exports again says nothing new.
        if cut > cut_before {
            let rest = if open_pane {
                "the rest are left out"
            } else {
                "the watched folder offers the rest once this batch is done"
            };
            self.say(
                Tone::Warning,
                format!(
                    "A batch imports at most {} shaders at once: {cut} not taken; {rest}.",
                    import::MAX_BATCH
                ),
            );
        }
        self.pump_batch();
        left_out
    }

    /// Sends the batch's next exports to the worker, a few at a time; when
    /// the last has finished, lists the library again, queues the new
    /// scenes' thumbnails, and gives the one summary (D712).
    fn pump_batch(&mut self) {
        let Some(batch) = self.import_state.batch.as_mut() else {
            return;
        };
        while let Some(input) = batch.next_input() {
            match self.import.submit_batch(input.clone()) {
                Ok(()) => {}
                Err(import::SubmitError::Full) => {
                    batch.put_back(input);
                    break;
                }
                Err(error @ import::SubmitError::Stopped) => {
                    batch.finished(
                        &input,
                        &Err(strobe_shadertoy::import::ImportError::Input(
                            error.to_string(),
                        )),
                    );
                }
            }
        }
        if !batch.is_done() {
            // Rebuilt only when a shader finishes, not every frame.
            if batch.progress_changed().is_some() {
                self.import_state.status = import::Status::Working(batch.progress_line());
                self.import_state.results = batch.items().cloned().collect();
            }
            return;
        }
        let Some(batch) = self.import_state.batch.take() else {
            return;
        };
        for (label, why) in batch.refused() {
            failure::report(
                Failure::new(Subsystem::Import, "batch import")
                    .asset(label)
                    .message(why)
                    .action("nothing was added to the library"),
            );
        }
        let summary = batch.summary();
        let refused = batch.refused().next().is_some();
        let warned = batch.items().any(|item| {
            matches!(&item.outcome, import::ItemOutcome::Converted { diagnostics, .. } if !diagnostics.is_empty())
        });
        let written: Vec<PathBuf> = batch
            .items()
            .filter_map(|item| match &item.outcome {
                import::ItemOutcome::Converted { dir, .. } => Some(dir.clone()),
                import::ItemOutcome::Waiting
                | import::ItemOutcome::Already { .. }
                | import::ItemOutcome::Refused(_) => None,
            })
            .collect();
        let mut items = batch.into_items();
        if !written.is_empty() {
            self.rescan_library();
            self.thumbnails.add(written);
        }
        // A scene already in the library shows the picture it has.
        for item in &mut items {
            if let import::ItemOutcome::Already { dir, .. } = &item.outcome {
                item.thumbnail = self
                    .library
                    .entries
                    .iter()
                    .find(|entry| same_folder(&entry.dir, dir))
                    .and_then(|entry| entry.thumbnail.clone());
            }
        }
        self.import_state.results = items;
        log::info!("batch import: {summary}");
        self.import_state.status = if refused || warned {
            import::Status::Warned(summary.clone())
        } else {
            import::Status::Done(summary.clone())
        };
        self.say(if refused { Tone::Warning } else { Tone::Info }, summary);
    }

    /// Reads the watched drop folder when its poll is due (D712): a new
    /// export joins the batch import, and a new scene folder is listed
    /// where it is, with one banner.
    fn poll_watch(&mut self, now: Instant) {
        self.poll_pending_watch();
        let Some(watch) = self.watch.as_mut() else {
            return;
        };
        if !watch.due(now) {
            return;
        }
        let mut exports = Vec::new();
        let mut scenes = Vec::new();
        for arrival in watch.poll(now) {
            match arrival {
                crate::watch::Arrival::Export(file) => exports.push(file),
                crate::watch::Arrival::Scene(dir) => scenes.push(dir),
            }
        }
        if !exports.is_empty() {
            log::info!("drop folder: {} new export(s)", exports.len());
            let left_out = self.start_batch(exports, false);
            if let Some(watch) = self.watch.as_ref() {
                watch.release(&left_out);
            }
        }
        if !scenes.is_empty() {
            for dir in &scenes {
                log::info!("drop folder: new scene {}", dir.display());
            }
            self.rescan_library();
            let names: Vec<String> = scenes
                .iter()
                .map(|dir| strobe_scene::load::folder_title(dir))
                .collect();
            self.say(
                Tone::Info,
                format!("Listed {} from the drop folder.", names.join(", ")),
            );
        }
    }

    /// The scene folders listed after the library's own: Settings' list,
    /// the imports' folder, and the watched drop folder (D538, D547, D712).
    fn listed_folders(&self) -> Vec<PathBuf> {
        scene_folder_dirs(
            &self.ui_state.scene_folders.folders,
            &self.imports_dir,
            self.watch.as_ref().map(crate::watch::Watch::dir),
        )
    }

    /// Plays a dropped scene folder: from where it is if the library has
    /// it, else copied into the library first, the way an import lands.
    fn dropped_scene(&mut self, dir: &std::path::Path) {
        if let Some(index) = self
            .library
            .entries
            .iter()
            .position(|e| intake::same_dir(&e.dir, dir))
        {
            self.load(index);
            return;
        }
        match intake::copy_scene(dir, &self.library.dir) {
            Ok(landed) => {
                log::info!("copied {} into the library", landed.display());
                self.show_imported(&landed);
            }
            Err(why) => {
                failure::report(
                    Failure::new(Subsystem::Io, "drop")
                        .path(dir)
                        .message(&why)
                        .action("nothing was added to the library"),
                );
                self.say(Tone::Warning, format!("Could not add the scene: {why}."));
            }
        }
    }

    /// Adds the next scene of a dropped folder of scenes to the library,
    /// one a frame so the show keeps running; when the last is done,
    /// rescans and says how it went (D235).
    fn step_pack(&mut self) {
        let Some(pack) = self.pack.as_mut() else {
            return;
        };
        let entries = &self.library.entries;
        if pack.step(&self.library.dir, |dir| {
            entries.iter().any(|e| intake::same_dir(&e.dir, dir))
        }) {
            return;
        }
        let Some(pack) = self.pack.take() else {
            return;
        };
        for (dir, why) in pack.refused() {
            failure::report(
                Failure::new(Subsystem::Io, "drop")
                    .path(dir)
                    .message(why)
                    .action("the scene was not added to the library"),
            );
        }
        if pack.added() > 0 {
            self.rescan_library();
        }
        let tone = if pack.refused().is_empty() {
            Tone::Info
        } else {
            Tone::Warning
        };
        self.say(tone, pack.summary());
    }

    /// Queues an import on the worker. Never blocks.
    /// Hands `input` to the import worker; returns whether it took it.
    fn submit_import(&mut self, input: Input, replace: bool) -> bool {
        match self.import.submit(input.clone(), replace) {
            Ok(()) => {
                self.import_state.queued(&input);
                true
            }
            Err(error) => {
                self.import_state.refused(error);
                false
            }
        }
    }

    /// Takes the worker's finished jobs (non-blocking) and applies them.
    fn drain_imports(&mut self) {
        while let Some(done) = self.import.try_next() {
            if done.batch {
                if let Some(batch) = self.import_state.batch.as_mut() {
                    batch.finished(&done.input, &done.result);
                }
                continue;
            }
            let failed = done.result.as_ref().err().map(ToString::to_string);
            let label = done.input.label();
            // Only the import the cue card asked for becomes a cue.
            let for_cue = self.pending_cue_import.take_for(&done.input);
            match (self.import_state.finished(done), for_cue) {
                (Outcome::Imported(dir), Some(Some(at))) => {
                    self.cue_from_import(at, &dir);
                    // Its picture is rendered now (D547).
                    self.thumbnails.add([dir]);
                }
                (Outcome::Exists(dir), Some(Some(at))) => {
                    // Wanted for a cue: the copy already in the library
                    // will do, so there is nothing to ask.
                    self.import_state.prompt = None;
                    self.import_state.status = import::Status::Idle;
                    self.cue_from_import(at, &dir);
                }
                // Asked for a cue of a playlist that has since been closed,
                // opened over or reloaded: it stays in the library, and
                // neither becomes a cue of another playlist nor plays live.
                (Outcome::Imported(dir), Some(None)) => {
                    self.import_state.last = Some(dir.clone());
                    self.thumbnails.add([dir]);
                }
                (Outcome::Exists(_), Some(None)) => {
                    self.import_state.prompt = None;
                    self.import_state.status = import::Status::Idle;
                }
                (Outcome::Imported(dir), None) => {
                    self.import_state.last = Some(dir.clone());
                    self.show_imported(&dir);
                    // Its picture is rendered now (D547).
                    self.thumbnails.add([dir]);
                }
                (Outcome::Exists(_), None) => {}
                (Outcome::Unchanged, _) => {
                    // "Already in the library" is a question, not a failure.
                    if let Some(message) = failed.filter(|_| self.import_state.prompt.is_none()) {
                        failure::report(
                            Failure::new(Subsystem::Import, "import")
                                .asset(label)
                                .message(message)
                                .action("nothing was added to the library"),
                        );
                    }
                }
            }
        }
    }

    /// Adds the imported (or already present) scene at `dir` as a cue after
    /// `at` (D229). The library is rescanned so the cue's name resolves;
    /// nothing is loaded by hand, so the show keeps playing.
    fn cue_from_import(&mut self, at: crate::show::edit::At, dir: &Path) {
        self.rescan_library();
        let name = self
            .library
            .entries
            .iter()
            .find(|e| e.dir == dir)
            .map(|e| e.name.clone())
            .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()));
        let Some(name) = name else {
            return;
        };
        log::info!(
            "playlist: {name} imported and added after cue {}",
            at.cue + 1
        );
        self.edit_cue(
            at,
            &crate::show::edit::CueEdit::InsertAfter(strobe_playlist::SceneRef::Library(name)),
        );
    }

    /// Opens `name` (a library entry), or the playing scene, in the Editor
    /// (D204). An Editor holding unsaved edits to another scene keeps them
    /// and says so, rather than throwing them away.
    fn open_editor(&mut self, name: Option<&str>) {
        self.edit_scene(name, true);
    }

    /// Opens scene `name` (or the live scene) in the Editor; `raise` also
    /// brings the Editor to the front. The Editor's own fill of a pane that
    /// is open but empty does not raise it, so a layout that kept the
    /// Editor behind the Library opens on the Library (D543).
    fn edit_scene(&mut self, name: Option<&str>, raise: bool) {
        let target = match name {
            Some(name) => self
                .library
                .entries
                .iter()
                .find(|e| e.name == name)
                .map(|e| (e.dir.clone(), e.name.clone())),
            None => self
                .stack
                .session
                .as_ref()
                .map(|s| (s.dir.clone(), s.name.clone())),
        };
        let Some((dir, scene)) = target else {
            self.say(Tone::Warning, "There is no scene to open in the Editor.");
            return;
        };
        if raise {
            self.ui_state.panes.open(Pane::Editor);
        }
        if let Some(doc) = self.editor_doc.as_ref() {
            if doc.dir == dir {
                return;
            }
            if doc.is_dirty() {
                self.say(
                    Tone::Warning,
                    format!(
                        "{} has unsaved edits in the Editor: save or revert them before opening {scene}.",
                        doc.name
                    ),
                );
                return;
            }
        }
        match editor::Doc::open(&dir, &scene) {
            Ok(doc) => {
                log::info!("editor: opened {} ({} files)", scene, doc.tabs.len());
                self.editor_doc = Some(doc);
            }
            Err(error) => self.say(Tone::Error, format!("Could not open {scene}: {error}")),
        }
    }

    /// Shows `path` behind `syn_Media` in the live scene and in every one
    /// loaded after it, by hand or by a cue that names no media of its own;
    /// `None` gives each scene its own back (D217). Not saved: the choice
    /// lasts the run, like `--media`. A live source (`camera:<name>`, D528;
    /// `spout:<name>`, `ndi:<name>`, D575) is taken as it is: it may start
    /// later.
    fn set_media(&mut self, path: Option<std::path::PathBuf>) {
        let live = path
            .as_deref()
            .and_then(strobe_scene::live::source_of)
            .map(|source| strobe_scene::live::path_for(source.kind, source.name));
        let path = match live {
            Some(live) => Some(live),
            None => match path.map(std::path::absolute).transpose() {
                Ok(path) => path,
                Err(error) => {
                    self.say(
                        Tone::Warning,
                        format!("That media path cannot be used: {error}"),
                    );
                    return;
                }
            },
        };
        if let Some(path) = &path
            && strobe_scene::live::source_of(path).is_none()
            && !path.exists()
        {
            self.say(Tone::Warning, format!("{} was not found.", path.display()));
            return;
        }
        match &path {
            Some(path) => log::info!("media: {} chosen for syn_Media", path.display()),
            None => log::info!("media: each scene shows its own again"),
        }
        self.media_override = path;
        if self.stack.preview.is_some()
            && self.make_current(Surface::Output)
            && let Some(staged) = self.stack.preview.as_mut()
        {
            staged.choose_media(self.media_override.as_deref());
        }
        if self
            .stack
            .show
            .as_ref()
            .is_some_and(Show::live_cue_has_media)
        {
            self.say(
                Tone::Info,
                "This cue names its own media; your choice shows in cues that do not.",
            );
            return;
        }
        if !self.make_current(Surface::Output) {
            return;
        }
        if let Some(session) = self.stack.session.as_mut() {
            session
                .player
                .choose_media(self.media_override.as_ref().map(MediaRequest::for_path));
        }
    }

    /// A macro's key went down or up (D228): the mapper drives the macro
    /// as a momentary button would, and anything that asks for an action
    /// (a macro on a command or a preset) is carried out.
    fn macro_key(&mut self, id: u32, down: bool) {
        let mut outputs = Vec::new();
        let outcome = {
            let (scene, meta) = match self.stack.session.as_mut() {
                Some(session) => (Some(&mut session.controls), Some(&mut session.meta)),
                None => (None, None),
            };
            let mut banks = Banks { scene, meta };
            self.remote
                .engine
                .macro_key(id, down, &mut banks, &mut outputs)
        };
        if let strobe_io::Outcome::Unavailable(why) = outcome {
            log::debug!("macro key: {why}");
        }
        let mut actions = output_actions(&mut outputs);
        if !actions.is_empty() {
            self.apply(&mut actions);
        }
    }

    /// Saves the playing scene's live frame as its picture (D222): read back
    /// once, shrunk, written as `thumbnail.jpg` and named in `scene.json`.
    /// The scene's own output is used, before blackout and the post stage,
    /// so the picture is the scene and not tonight's settings.
    fn capture_thumbnail(&mut self) {
        let Some((dir, name)) = self
            .playing
            .and_then(|index| self.library.entries.get(index))
            .map(|e| (e.dir.clone(), e.name.clone()))
        else {
            self.say(Tone::Warning, "No scene is playing to take a picture of.");
            return;
        };
        if self.refuse_read_only(&dir, &name, "give it a picture") {
            return;
        }
        if self
            .editor_doc
            .as_ref()
            .is_some_and(|doc| doc.dir == dir && doc.is_dirty())
        {
            self.say(
                Tone::Warning,
                format!("{name} has unsaved edits in the Editor: save or revert them first."),
            );
            return;
        }
        if !self.make_current(Surface::Output) {
            return;
        }
        let Some(session) = self.stack.session.as_ref() else {
            return;
        };
        // Copied when the GPU gets there and stored on another thread: the
        // show does not wait for its own picture (D1177).
        let subject = snapshot::Subject {
            dir,
            name,
            by_hand: true,
        };
        match session.player.start_reading_output() {
            Ok(read) => self.stack.shots.push(snapshot::Shot { subject, read }),
            Err(why) => self.say(Tone::Error, format!("Could not save the picture: {why}")),
        }
    }

    /// Hands each picture the GPU has copied to the thread that stores them,
    /// and shows the ones it has stored. Once a turn; nothing here waits, and
    /// with none on the way it costs two looks.
    fn store_pictures(&mut self) {
        if !self.stack.shots.is_empty() && self.make_current(Surface::Output) {
            for shot in std::mem::take(&mut self.stack.shots) {
                let snapshot::Shot { subject, read } = shot;
                let [width, height] = read.size();
                let stored = match read.poll() {
                    None => {
                        self.stack.shots.push(snapshot::Shot { subject, read });
                        continue;
                    }
                    Some(Ok(pixels)) if !self.has_unsaved_edits(&subject.dir) => {
                        let size = [width.max(0) as u32, height.max(0) as u32];
                        self.pictures.store(subject.clone(), size, pixels)
                    }
                    Some(Ok(_)) => Err("it has unsaved edits in the Editor".to_string()),
                    Some(Err(why)) => Err(why),
                };
                if let Err(why) = stored {
                    self.picture_stored(snapshot::Saved {
                        subject,
                        result: Err(why),
                    });
                }
            }
        }
        while let Some(saved) = self.pictures.poll() {
            self.picture_stored(saved);
        }
    }

    /// Whether the Editor holds edits to the scene in `dir` that are not on
    /// disk.
    fn has_unsaved_edits(&self, dir: &Path) -> bool {
        self.editor_doc
            .as_ref()
            .is_some_and(|doc| doc.dir == dir && doc.is_dirty())
    }

    /// A scene's picture is on disk, or could not be put there: the library
    /// shows it, and whoever asked for it is told.
    fn picture_stored(&mut self, saved: snapshot::Saved) {
        let snapshot::Saved { subject, result } = saved;
        let snapshot::Subject { dir, name, by_hand } = subject;
        let path = match result {
            Ok(path) => path,
            Err(why) => {
                log::warn!("thumbnail: {name} could not be written: {why}");
                if by_hand {
                    self.say(Tone::Error, format!("Could not save the picture: {why}"));
                }
                return;
            }
        };
        log::info!(
            "thumbnail: {} {} for {name}",
            path.display(),
            if by_hand { "written" } else { "rendered" }
        );
        self.ui_state.thumbs.forget(&path);
        // The Import pane's results show it too (D712).
        for item in &mut self.import_state.results {
            if item
                .dir()
                .is_some_and(|item_dir| same_folder(item_dir, &dir))
            {
                item.thumbnail = Some(path.clone());
            }
        }
        self.refresh_tags(&dir);
        // Its scene.json may have changed under the Editor. Edits begun in
        // the moment it took are kept: the Editor then asks, as for any
        // change on disk.
        if self.editor_doc.as_ref().is_some_and(|doc| doc.dir == dir)
            && !self.has_unsaved_edits(&dir)
        {
            self.reopen_editor(&dir, &name);
        }
        if by_hand {
            self.say(Tone::Info, format!("{name} has a new picture."));
        }
    }

    /// Queues a rendered thumbnail for every scene that has no picture and
    /// that Strobe may write (D547), and says how many.
    fn make_thumbnails(&mut self) {
        if self.culprits.prepare_stopped() {
            self.say(
                Tone::Warning,
                "Thumbnails are not made for the rest of this run: preparing scenes reset the graphics driver.",
            );
            return;
        }
        let wanting = thumbnails::wanting(&self.library.entries);
        let added = self.thumbnails.add(wanting);
        match (added, self.thumbnails.is_busy()) {
            (0, false) => self.say(Tone::Info, "Every scene has a picture already."),
            (0, true) => self.say(Tone::Info, "Thumbnails are being made already."),
            (1, _) => self.say(Tone::Info, "Making 1 thumbnail."),
            (n, _) => self.say(Tone::Info, format!("Making {n} thumbnails.")),
        }
    }

    /// Works the thumbnail queue (D547, G-15, D939): starts the next scene,
    /// loaded at the thumbnail's size, or renders more frames of the one
    /// started, and saves its picture after the last. Waits while a
    /// playlist is loaded (its scenes come first), a load is waiting, the
    /// context is being rebuilt or a screenshot is being taken.
    ///
    /// Each step is bounded by GPU time ([`crate::behind`], D1177), a
    /// scene is handed to a driver that compiles in the background and
    /// polled, and on a driver that links on this thread a load waits until
    /// no picture is live ([`thumbnails::may_load`]).
    fn step_thumbnails(&mut self) {
        if self.culprits.prepare_stopped() && self.thumbnails.is_busy() {
            // Preparing has reset the driver too often this run (D1060).
            self.thumbnails.cancel();
            self.stack.thumbnails_settling.clear();
            return;
        }
        if !self.thumbnails.is_busy()
            || self.stack.show.is_some()
            || self.pending_load.is_some()
            || self
                .loading
                .as_ref()
                .is_some_and(|loading| !loading.overdue)
            || self.rebuild.is_some()
            || self.screenshot.is_some()
        {
            return self.pause(Job::Thumbnail);
        }
        if let Some(scene) = self.stack.thumbnail.as_ref() {
            self.preparing.begin(Job::Thumbnail, &scene.session.name);
        } else if let Some(scene) = self.stack.thumbnail_loading.as_ref() {
            self.preparing.begin(Job::Thumbnail, &scene.name);
        }
        if self.stack.thumbnail.is_none()
            && self.stack.thumbnail_loading.is_none()
            && self.thumbnail_reading.is_none()
            && self.thumbnails.is_rendering()
        {
            // Its scene died with a rebuilt context.
            self.prep_end_job(Job::Thumbnail);
            self.thumbnails.finish();
        }
        if !self.make_current(Surface::Output) {
            return;
        }
        if self.stack.thumbnail_loading.is_some() {
            self.poll_thumbnail_loading();
            return;
        }
        if self.thumbnail_reading.is_some() {
            self.begin_thumbnail();
            return;
        }
        let Some(rendering) = self.stack.thumbnail.take() else {
            // Loading the next scene may hold the frame loop: the output
            // draws for four times as long first (D550).
            let now = Instant::now();
            if now < self.thumbnail_next {
                return;
            }
            if !thumbnails::may_load(
                self.stack.gfx.gl().links_off_thread() || prerender::gate_lifted(),
                self.picture_is_live(),
            ) {
                if !self.thumbnail_waiting {
                    self.thumbnail_waiting = true;
                    log::info!(
                        "thumbnail: waiting until no picture is live, on the output or going out over Spout or NDI (this driver links on the frame thread or serialises links, G-15, D996)"
                    );
                }
                return;
            }
            if self.culprits.one_at_a_time()
                && self.preparing.busy(self.output_frames, Instant::now())
            {
                return;
            }
            self.start_thumbnail();
            self.thumbnail_next = prerender::next_step(now, Instant::now());
            return;
        };
        self.step_rendering(rendering);
    }

    /// The output frame work behind the show belongs to, while a picture is
    /// live; `None` when there is no show to hold up.
    fn live_frame(&self) -> Option<u64> {
        self.picture_is_live().then_some(self.output_frames)
    }

    /// One step of a thumbnail's run-up, when the GPU is done with the last
    /// (D1177), and its picture after the last one.
    fn step_rendering(&mut self, mut rendering: Rendering) {
        let live = self.live_frame();
        if !rendering.steps.ready(Instant::now(), live) {
            self.stack.thumbnail = Some(rendering);
            return;
        }
        // A picture of a scene without its media would be black where it is.
        if rendering.run.done == 0
            && !rendering.session.player.mid_frame()
            && !rendering.session.player.take_media()
            && Instant::now() < rendering.media_by
        {
            self.stack.thumbnail = Some(rendering);
            return;
        }
        // The frames nobody sees: this thread's time only.
        let began = Instant::now();
        while rendering.run.skipped > 0 {
            if began.elapsed() >= behind::LIVE_BUILD {
                self.stack.thumbnail = Some(rendering);
                return;
            }
            rendering.sound.advance(rendering.run.dt);
            rendering
                .session
                .skip_frame(rendering.run.dt, &mut rendering.sound);
            rendering.run.skipped -= 1;
        }
        let spent = rendering.steps.spent();
        let name = rendering.session.name.clone();
        if !rendering.run.fit(spent) {
            log::warn!(
                "thumbnail: {name} gets no picture: {} frames of it took the GPU {:.1} s (D1177)",
                rendering.run.done,
                spent.as_secs_f64()
            );
            self.say(
                Tone::Warning,
                format!(
                    "{name} is too heavy for this graphics card to make a picture of behind the \
                     show. While it plays, \"Use frame as picture\" takes one."
                ),
            );
            return self.end_rendering(rendering);
        }
        if rendering.run.left == 0 {
            log::debug!(
                "thumbnail: {name}: {} frames, {:.1} ms of GPU time",
                rendering.run.done,
                spent.as_secs_f64() * 1000.0
            );
            let asked = Instant::now();
            self.shoot_thumbnail(&rendering.session);
            let shot = asked.elapsed();
            self.end_rendering(rendering);
            log::debug!(
                "thumbnail: {name}: its picture was asked for in {:.1} ms, and the scene let go of in {:.1} ms",
                shot.as_secs_f64() * 1000.0,
                asked.elapsed().saturating_sub(shot).as_secs_f64() * 1000.0
            );
            return;
        }
        let perf = &self.stack.perf;
        let budget = behind::step_budget(live.is_some(), perf.budget_ms(), perf.gpu_ms());
        let Rendering {
            session,
            steps,
            run,
            sound,
            ..
        } = &mut rendering;
        steps.step(budget, live, |pacer| {
            let began = Instant::now();
            let frames = thumbnails::run_step(
                budget.gpu,
                run.left,
                || began.elapsed(),
                || {
                    if !session.player.mid_frame() {
                        sound.advance(run.dt);
                    }
                    session.advance_slices(run.dt, sound, Default::default(), [0.0; 4], pacer)
                },
            );
            run.drew(frames);
        });
        self.stack.thumbnail = Some(rendering);
    }

    /// A thumbnail's scene goes, picture or not.
    fn end_rendering(&mut self, rendering: Rendering) {
        let name = rendering.session.name.clone();
        self.rest(rendering.session);
        self.prep_end(Job::Thumbnail, &name);
        self.thumbnails.finish();
    }

    /// Lets go of a scene that may have been drawn for the first time a moment
    /// ago. On a driver that goes on with its programs by itself they are kept
    /// for [`prerender::SETTLE`] first: deleting one it is not done with may
    /// wait for it (D1178).
    fn rest(&mut self, mut session: Session) {
        if self.stack.gfx.gl().first_draw() == FirstDraw::Settles && self.picture_is_live() {
            session.player.release_targets();
            self.stack
                .resting
                .push((session, Instant::now() + prerender::SETTLE));
        }
    }

    /// One step of letting go of the scenes that were given up: a program
    /// taken from the driver, or a scene deleted that has rested since its last
    /// was. Says whether it did anything.
    fn step_given_up(&mut self, now: Instant) -> bool {
        if !self.make_current(Surface::Output) {
            return false;
        }
        let gl = self.stack.gfx.gl();
        let rested = |one: &GivenUp| one.until.is_some_and(|until| until <= now);
        if let Some(at) = self.stack.given_up.iter().position(rested) {
            let began = Instant::now();
            let GivenUp { pending, .. } = self.stack.given_up.remove(at);
            let name = pending.name().to_string();
            drop(pending);
            log::debug!(
                "{name}: given up, and let go of now that the driver is done, in {:.1} ms (D1183)",
                began.elapsed().as_secs_f64() * 1000.0
            );
            return true;
        }
        let Some(one) = self
            .stack
            .given_up
            .iter_mut()
            .find(|one| one.until.is_none() && one.pending.ready(gl))
        else {
            return false;
        };
        // One that turns out not to link has nothing more to wait for than the
        // others.
        let taken = one
            .pending
            .take_programs(gl, self.stack.gfx.caps(), Duration::ZERO);
        if !matches!(taken, Ok(None)) {
            one.until = now.checked_add(prerender::SETTLE);
        }
        true
    }

    /// Lets one scene a turn go that has rested, or that nobody's picture
    /// waits for any more.
    fn end_rest(&mut self, now: Instant) {
        if !self.stack.given_up.is_empty() && self.step_given_up(now) {
            return;
        }
        let live = self.picture_is_live();
        let Some(at) = self
            .stack
            .resting
            .iter()
            .position(|(_, until)| !live || *until <= now)
        else {
            return;
        };
        if !self.make_current(Surface::Output) {
            return;
        }
        let (session, _) = self.stack.resting.remove(at);
        let name = session.name.clone();
        let began = Instant::now();
        drop(session);
        log::debug!(
            "{name}: let go of after its rest in {:.1} ms (D1178)",
            began.elapsed().as_secs_f64() * 1000.0
        );
    }

    /// Loads the next queued scene at the thumbnail's size, to be rendered
    /// by the following steps; a scene that is gone or does not load is
    /// skipped and logged. On a driver that compiles in the background the
    /// shaders are handed over and [`Self::poll_thumbnail_loading`] takes
    /// it from there.
    fn start_thumbnail(&mut self) {
        let (now, picture) = (Instant::now(), self.picture_is_live());
        let (settling, undrawn) = (&self.stack.thumbnails_settling, &self.undrawn);
        let next = self.thumbnails.take_next_but(|dir| {
            if !picture {
                return false;
            }
            match settling
                .iter()
                .find(|held| held.loading.pending.dir() == dir)
            {
                Some(held) => now < held.until,
                None => undrawn.holds(dir) || settling.len() >= thumbnails::SETTLING,
            }
        });
        let Some(dir) = next else {
            // Only scenes that have to wait are left.
            if settling.is_empty() && !std::mem::replace(&mut self.thumbnail_waiting, true) {
                log::info!(
                    "thumbnail: waiting for the output to be hidden or idle: this graphics driver holds the picture while it finishes a scene it has not drawn before (D1178)"
                );
                self.say(
                    Tone::Info,
                    "The pictures of new scenes are made once the output is hidden: this graphics card would stop the show for them.",
                );
            }
            return;
        };
        if let Some(at) = self
            .stack
            .thumbnails_settling
            .iter()
            .position(|held| held.loading.pending.dir() == dir)
        {
            let loading = self.stack.thumbnails_settling.remove(at).loading;
            self.prep_begin(Job::Thumbnail, &loading.name);
            self.stack.thumbnail_loading = Some(loading);
            return;
        }
        self.thumbnail_waiting = false;
        let Some(name) = self
            .library
            .entries
            .iter()
            .find(|entry| entry.dir == dir)
            .map(|entry| entry.name.clone())
        else {
            log::info!("thumbnail: {} is not in the library", dir.display());
            self.thumbnails.finish();
            return;
        };
        if strobe_diag::restart::skipped_when_preparing(&name) {
            log::info!("thumbnail: {name} is skipped: it made the GPU context fail (D1060)");
            self.thumbnails.finish();
            return;
        }
        // Read on a worker, as a prerendered scene is (D1122, D1177).
        let prepare = session::Prepare {
            dialect: self.stack.gfx.caps().dialect,
            cache: self.stack.gfx.gl().program_cache(),
        };
        let reading = prerender::Reading::spawn(0, dir, move |dir| {
            session::SceneRead::read(dir, true, Some(prepare))
        });
        self.thumbnail_reading = Some((reading, name));
    }

    /// Begins the scene a worker has read for its thumbnail, once its files
    /// are in: its programs are handed to the driver by
    /// [`Self::poll_thumbnail_loading`], a few a frame.
    fn begin_thumbnail(&mut self) {
        let Some((reading, name)) = self
            .thumbnail_reading
            .take_if(|(reading, _)| reading.finished())
        else {
            return;
        };
        let dir = reading.dir.clone();
        let [w, h] = snapshot::SIZE;
        self.prep_begin(Job::Thumbnail, &name);
        let Some((_, read)) = reading.take() else {
            log::info!("thumbnail: {name} does not load: the reader stopped");
            self.prep_end(Job::Thumbnail, &name);
            self.thumbnails.finish();
            return;
        };
        // Built after any scene somebody asks for meanwhile (G-15).
        self.stack.gfx.gl().link_in_background(true);
        let mut sound = thumbnails::sound();
        let begun = read.map(session::SceneRead::deferring).and_then(|read| {
            Session::begin_read(
                self.stack.gfx.gl(),
                self.stack.gfx.caps(),
                read,
                &dir,
                &name,
                [w as i32, h as i32],
                0.0,
                &mut sound,
            )
        });
        self.stack.gfx.gl().link_in_background(false);
        match begun {
            Ok(pending) => {
                self.stack.thumbnail_loading = Some(ThumbnailLoading {
                    pending,
                    name,
                    sound,
                    made: SliceTimer::new(self.stack.gfx.gl(), self.stack.gfx.caps()),
                    settled: false,
                });
            }
            Err(error) => {
                log::info!("thumbnail: {name} does not load: {error}");
                self.prep_end(Job::Thumbnail, &name);
                self.thumbnails.finish();
            }
        }
    }

    /// The scene being built for its thumbnail waits for its first draw, and
    /// the next one goes on: with its programs while the driver finishes
    /// them, or from the start again in a quiet moment (D1178).
    fn hold_thumbnail(&mut self, first: FirstTime) {
        let Some(loading) = self.stack.thumbnail_loading.take() else {
            return;
        };
        let name = loading.name.clone();
        log::debug!("thumbnail: {name}: its first draw waits, {first:?} (D1178)");
        match first {
            FirstTime::Settled(settle) => self.stack.thumbnails_settling.push(Settling {
                loading,
                until: Instant::now() + settle,
            }),
            FirstTime::Now | FirstTime::Quiet => {
                let dir = loading.pending.dir().to_path_buf();
                drop(loading);
                self.hold_first_draw(&dir, first);
            }
        }
        self.prep_end(Job::Thumbnail, &name);
        self.thumbnails.postpone();
    }

    /// Builds the thumbnail's scene, a few milliseconds a frame: its programs
    /// handed over, then polled until the driver is done with them, then its
    /// pictures, programs and targets (D1117, D1123).
    fn poll_thumbnail_loading(&mut self) {
        let picture = self.picture_is_live();
        let live = self.live_frame().is_some();
        let budget = if live {
            behind::LIVE_BUILD
        } else {
            behind::IDLE_STEP
        };
        let gl = self.stack.gfx.gl();
        let Some(ThumbnailLoading {
            pending,
            made,
            settled,
            ..
        }) = self.stack.thumbnail_loading.as_mut()
        else {
            return;
        };
        // A pass of a literal size has its targets at that size, and what
        // making one costs is not all paid by the call: one unit at a time,
        // and none while the GPU has the last.
        let _ = made.poll(Instant::now());
        if made.waiting() {
            return;
        }
        gl.link_in_background(true);
        let resolved = pending.resolve(gl, budget);
        gl.link_in_background(false);
        let mut resolved = resolved;
        if matches!(resolved, Ok(true)) && pending.ready(gl) && !*settled {
            // Waited for from the moment the last program is taken and not
            // from its link: the T480's ANGLE goes on only then (D1178).
            match pending.take_programs(gl, self.stack.gfx.caps(), budget) {
                Ok(None) => return,
                Ok(Some(took)) => {
                    *settled = true;
                    let first = prerender::first_time(
                        gl.first_draw(),
                        pending.made_new() || self.undrawn.holds(pending.dir()),
                        picture,
                        took,
                    );
                    if first != FirstTime::Now {
                        self.hold_thumbnail(first);
                        return;
                    }
                }
                Err(error) => resolved = Err(error),
            }
        }
        let built = match resolved {
            Err(error) => Err(error),
            Ok(true) if pending.ready(gl) => {
                // The pictures too: a driver takes a band at once and pays
                // for it later.
                made.begin();
                let built = if pending.stage_pictures(gl) {
                    let unit = if live { Duration::ZERO } else { budget };
                    pending.advance(gl, self.stack.gfx.caps(), unit)
                } else {
                    Ok(false)
                };
                made.end(Instant::now());
                built.map_err(session::LoadError::from)
            }
            Ok(_) => {
                let overdue = pending.overdue(gl);
                if overdue
                    && let Some(ThumbnailLoading { name, .. }) = self.stack.thumbnail_loading.take()
                {
                    log::warn!(
                        "thumbnail: {name} is set aside from preparation this run: {}, and the driver does not say it will finish (D1164)",
                        strobe_gfx::helper::TIMED_OUT
                    );
                    strobe_diag::restart::defer_preparing(&name);
                    self.prep_end(Job::Thumbnail, &name);
                    self.thumbnails.finish();
                }
                return;
            }
        };
        if matches!(built, Ok(false)) {
            return;
        }
        let Some(ThumbnailLoading {
            pending,
            name,
            sound,
            ..
        }) = self.stack.thumbnail_loading.take()
        else {
            return;
        };
        let finished = match built {
            Ok(_) => pending.finish(gl, self.stack.gfx.caps()),
            Err(error) => Err(error),
        };
        match finished {
            Ok(session) => {
                let up = thumbnails::run_up(session.draws_history(), session.is_scripted());
                self.stack.thumbnail = Some(Rendering {
                    steps: Behind::new(self.stack.gfx.gl(), self.stack.gfx.caps(), &session.player),
                    run: up,
                    sound,
                    media_by: Instant::now() + thumbnails::MEDIA_WAIT,
                    session,
                });
            }
            Err(error) => {
                log::info!("thumbnail: {name} does not load: {error}");
                self.prep_end(Job::Thumbnail, &name);
                self.thumbnails.finish();
            }
        }
        self.thumbnail_next = prerender::next_step(Instant::now(), Instant::now());
    }

    /// Takes the last frame `session` drew as its scene's thumbnail, as "Use
    /// frame as picture" does (D222), unless the Editor holds unsaved edits
    /// to it.
    fn shoot_thumbnail(&mut self, session: &Session) {
        let name = &session.name;
        if self.has_unsaved_edits(&session.dir) {
            log::info!("thumbnail: {name} has unsaved edits in the Editor; not written");
            return;
        }
        match session.player.start_reading_output() {
            Ok(read) => self.stack.shots.push(snapshot::Shot {
                subject: snapshot::Subject {
                    dir: session.dir.clone(),
                    name: name.clone(),
                    by_hand: false,
                },
                read,
            }),
            Err(why) => log::warn!("thumbnail: {name} could not be read back: {why}"),
        }
    }

    /// The library entry the Import pane last imported. Its folder is
    /// looked for in the library only when the import or the library
    /// changed, because comparing folders asks the file system.
    fn imported_entry(&mut self) -> Option<usize> {
        let Some(last) = self.import_state.last.as_deref() else {
            self.imported_entry = None;
            return None;
        };
        if let Some((rev, dir, index)) = &self.imported_entry
            && *rev == self.library_rev
            && dir == last
        {
            return *index;
        }
        let index = self
            .library
            .entries
            .iter()
            .position(|entry| same_folder(&entry.dir, last));
        self.imported_entry = Some((self.library_rev, last.to_path_buf(), index));
        index
    }

    /// Writes `tags` into the `scene.json` of the library scene called
    /// `scene`, playing or not (D205, D264).
    fn set_scene_tags(&mut self, scene: &str, tags: &[String]) {
        let Some((dir, name)) = self
            .library
            .entries
            .iter()
            .find(|e| e.name == scene)
            .map(|e| (e.dir.clone(), e.name.clone()))
        else {
            self.say(
                Tone::Warning,
                format!("{scene} is no longer in the library, so it was not tagged."),
            );
            return;
        };
        // A name in both places is the person's own (found first); one only
        // Synesthesia has is refused (D271).
        if self.refuse_read_only(&dir, &name, "tag it") {
            return;
        }
        if self
            .editor_doc
            .as_ref()
            .is_some_and(|doc| doc.dir == dir && doc.is_dirty())
        {
            self.say(
                Tone::Warning,
                format!(
                    "{name} has unsaved edits in the Editor: save or revert them, then tag it."
                ),
            );
            return;
        }
        let path = dir.join("scene.json");
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{}\n".to_string(),
            Err(error) => {
                self.say(
                    Tone::Error,
                    format!("Could not read {name}'s scene.json: {error}"),
                );
                return;
            }
        };
        let written = match strobe_scene::tags::write(&text, tags)
            .map_err(|e| e.to_string())
            .and_then(|out| editor::write_atomically(&path, &out).map_err(|e| e.to_string()))
        {
            Ok(()) => true,
            Err(error) => {
                self.say(Tone::Error, format!("Could not tag {name}: {error}"));
                false
            }
        };
        if !written {
            return;
        }
        self.refresh_tags(&dir);
        if self.editor_doc.as_ref().is_some_and(|doc| doc.dir == dir) {
            // Not dirty (checked above): show what is now on disk.
            self.reopen_editor(&dir, &name);
        }
        log::info!("tags: {name} is now [{}]", tags.join(", "));
    }

    /// Applies a shortcut change at once (D208): the bindings are rebuilt
    /// from the table, which the remote's saver writes to
    /// `show-control.json`. A refusal (another command holds the key) is
    /// handed to the Settings pane to ask about.
    fn hotkey_changed(
        &mut self,
        command: CommandId,
        chord: Option<commands::Chord>,
        result: Result<(), CommandId>,
    ) {
        match result {
            Ok(()) => {
                let (bindings, problems) = Bindings::from_config(&self.remote.hotkeys);
                for problem in problems {
                    log::warn!("{problem}");
                }
                self.bindings = bindings;
                self.ui_state.hotkeys.clash = None;
                log::info!(
                    "hotkeys: {} is now {}",
                    command.id(),
                    self.bindings
                        .chord(command)
                        .map_or_else(|| commands::UNBOUND.to_owned(), commands::Chord::label)
                );
            }
            Err(holder) => {
                if let Some(chord) = chord {
                    self.ui_state.hotkeys.clash = Some((command, chord, holder));
                }
            }
        }
    }

    /// Reads the tags of the library entry in `dir` again, and tells the
    /// browser to refilter.
    fn refresh_tags(&mut self, dir: &Path) {
        if let Some(entry) = self.library.entries.iter_mut().find(|e| e.dir == dir) {
            entry.reread_tags();
            self.library_rev += 1;
        }
    }

    /// Re-reads the Editor's open scene from disk after Strobe itself wrote
    /// to it (a thumbnail, tags). If it cannot be read, the Editor keeps
    /// what it showed and says why, rather than going blank without a word.
    fn reopen_editor(&mut self, dir: &std::path::Path, name: &str) {
        match editor::Doc::open(dir, name) {
            Ok(mut doc) => {
                // The same scene's files again: the pins stay (D1328).
                if let Some(old) = self.editor_doc.as_mut().filter(|old| old.dir == doc.dir) {
                    doc.keep_pins(old);
                }
                self.editor_doc = Some(doc);
            }
            Err(error) => self.say(
                Tone::Warning,
                format!("The Editor could not re-read {name}; it shows the previous text: {error}"),
            ),
        }
    }

    /// Writes the Editor's unsaved files. Returns whether everything was
    /// written.
    fn editor_save(&mut self) -> bool {
        let Some((dir, name)) = self
            .editor_doc
            .as_ref()
            .map(|doc| (doc.dir.clone(), doc.name.clone()))
        else {
            return false;
        };
        // The edits stay in the Editor; Copy to my library carries them to
        // the copy, where Save then writes (D271).
        if self.refuse_read_only(&dir, &name, "save edits to it") {
            return false;
        }
        let Some(doc) = self.editor_doc.as_mut() else {
            return false;
        };
        match doc.save(&editor::backup_root()) {
            Ok(count) => {
                if count > 0 {
                    log::info!("editor: saved {count} file(s) of {}", doc.name);
                    let dir = doc.dir.clone();
                    self.refresh_tags(&dir);
                }
                true
            }
            Err(error) => {
                let name = doc.name.clone();
                self.say(Tone::Error, format!("Could not save {name}: {error}"));
                false
            }
        }
    }

    /// Checks the Editor's `scene.json` before a Save and reload (D263). A
    /// file the loader would refuse is kept in the Editor with the reason,
    /// and nothing is written or reloaded, so the scene playing is untouched
    /// and no failure is recorded against it.
    fn editor_check(&mut self) -> bool {
        let Some(doc) = self.editor_doc.as_mut() else {
            return false;
        };
        match doc.check() {
            Ok(()) => {
                doc.invalid = None;
                true
            }
            Err(invalid) => {
                log::warn!(
                    "editor: {}'s scene.json does not parse, so it was not saved or reloaded: {}",
                    doc.name,
                    invalid.message
                );
                if let Some(index) = doc.tab_index(editor::SCENE_JSON) {
                    doc.active = index;
                }
                if let Some(at) = &invalid.at {
                    self.ui_state.editor.goto = Some((at.line, at.column));
                }
                doc.invalid = Some(invalid);
                false
            }
        }
    }

    /// Loads the Editor's scene again, the way Reload does: a scene that
    /// does not compile leaves the last good one playing.
    fn editor_reload(&mut self) {
        let Some(dir) = self.editor_doc.as_ref().map(|doc| doc.dir.clone()) else {
            return;
        };
        match self.library.entries.iter().position(|e| e.dir == dir) {
            Some(index) => self.request_load(index),
            None => self.say(
                Tone::Warning,
                "Saved. The scene is not in the library, so it was not reloaded.",
            ),
        }
    }

    /// Puts the active file's newest backup in the Editor, unsaved.
    fn editor_restore_backup(&mut self) {
        let Some(doc) = self.editor_doc.as_mut() else {
            return;
        };
        let Some(tab) = doc.tabs.get_mut(doc.active) else {
            return;
        };
        match editor::latest_backup(&editor::backup_root(), &doc.dir, &tab.file) {
            Some(text) => tab.text = strobe_scene::load::clean(text),
            None => {
                let message = format!(
                    "{} has no backup yet: one is taken before its first save.",
                    tab.file
                );
                self.say(Tone::Info, message);
            }
        }
    }

    /// Starts a worker that generates controls for the playing scene (D202).
    /// The show keeps running: the worker has its own process and context.
    fn start_generate(&mut self) {
        if self.generate_job.is_some() {
            return;
        }
        let Some(session) = self.stack.session.as_ref() else {
            return;
        };
        let merge = session
            .controls
            .defs()
            .iter()
            .any(strobe_autocontrol::is_authored);
        let dir = session.dir.clone();
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                self.say(Tone::Error, format!("Cannot generate controls: {error}"));
                return;
            }
        };
        match generate::Job::spawn(&exe, &dir, &self.library.dir, merge) {
            Ok(job) => {
                log::info!(
                    "generate controls for {} started (merge {merge})",
                    dir.display()
                );
                self.generate_outcome = None;
                self.generate_since = std::time::SystemTime::now();
                self.generate_job = Some(job);
            }
            Err(error) => {
                self.say(Tone::Error, format!("Cannot generate controls: {error}"));
            }
        }
    }

    /// Takes the worker's result once it has one (non-blocking).
    fn poll_generate(&mut self) {
        let Some(job) = self.generate_job.as_mut() else {
            return;
        };
        let Some(outcome) = job.poll() else {
            return;
        };
        match &outcome {
            generate::Outcome::Done(summary) => log::info!(
                "generate controls for {}: {} control(s) from {} candidate(s), fidelity {:?}, {}",
                summary.scene,
                summary.kept.len(),
                summary.candidates,
                summary.fidelity,
                summary
                    .written
                    .as_ref()
                    .map_or_else(|| "nothing written".to_owned(), |p| p.display().to_string())
            ),
            generate::Outcome::Failed { message } => {
                log::warn!("generate controls for {}: {message}", job.scene);
            }
        }
        self.generate_job = None;
        self.ui_state.generate_review.clear();
        self.generate_read_only = match &outcome {
            generate::Outcome::Done(summary) => self
                .library
                .entries
                .iter()
                .any(|entry| entry.dir == summary.source && entry.read_only()),
            generate::Outcome::Failed { .. } => false,
        };
        self.generate_outcome = Some(outcome);
    }

    /// Saves the reviewed controls into the scene they were made for
    /// (D488): the review is applied to the copy, the files the generator
    /// rewrote are written over the scene's with backups, the copy is
    /// deleted, and the scene loads again with its new controls. Refused for
    /// one of Synesthesia's scenes, for one open in the Editor with unsaved
    /// edits, and for one changed since it was measured; the copy is then
    /// kept, so nothing is lost.
    fn save_generated(&mut self) {
        let Some(generate::Outcome::Done(summary)) = self.generate_outcome.take() else {
            return;
        };
        let Some(written) = summary.written.clone() else {
            return;
        };
        let source = summary.source.clone();
        let unsaved = self
            .editor_doc
            .as_ref()
            .is_some_and(|doc| doc.dir == source && doc.is_dirty());
        if self.generate_read_only || unsaved {
            self.say(
                Tone::Warning,
                if unsaved {
                    "The Editor has unsaved changes to this scene. Save or revert them, then save the controls."
                } else {
                    "This is one of Synesthesia's scenes, which Strobe never changes. Open the copy instead."
                },
            );
            self.generate_outcome = Some(generate::Outcome::Done(summary));
            return;
        }
        let reviews = std::mem::take(&mut self.ui_state.generate_review);
        match generate::review(&summary, &reviews, &self.library.dir) {
            Ok(generate::Reviewed::AsWritten | generate::Reviewed::Rewritten) => {}
            Ok(generate::Reviewed::Discarded) => {
                self.rescan_library();
                self.say(
                    Tone::Info,
                    "No control was kept, so nothing was saved and the copy was deleted.",
                );
                return;
            }
            Err(why) => {
                self.say(Tone::Error, format!("Could not apply the review: {why}"));
                self.ui_state.generate_review = reviews;
                self.generate_outcome = Some(generate::Outcome::Done(summary));
                return;
            }
        }
        let backups = editor::backup_root();
        match generate::save_into(&written, &source, &backups, self.generate_since) {
            Ok(files) => {
                log::info!(
                    "generated controls saved into {}: {}",
                    source.display(),
                    files.join(", ")
                );
                if let Err(error) = generate::discard(&self.library.dir, &written) {
                    log::warn!("the copy {} was not deleted: {error}", written.display());
                }
                if self
                    .editor_doc
                    .as_ref()
                    .is_some_and(|doc| doc.dir == source)
                {
                    self.reopen_editor(&source, &summary.scene);
                }
                self.generate_accepted = generate::Accepted::of(&summary, &reviews, &source);
                self.play_generated(&source);
                // No review edits means every proposed control was kept.
                let kept = if reviews.is_empty() {
                    summary.kept.len()
                } else {
                    reviews.iter().filter(|r| r.keep).count()
                };
                self.say(
                    Tone::Info,
                    format!(
                        "Saved {kept} control(s) into {}.{} What they replaced is backed up; the Editor's Restore backup undoes it.",
                        summary.scene,
                        if self.stack.show.is_some() {
                            " It has them the next time it is loaded."
                        } else {
                            ""
                        }
                    ),
                );
            }
            Err(why) => {
                log::warn!(
                    "generated controls not saved into {}: {why}",
                    source.display()
                );
                self.rescan_library();
                self.say(
                    Tone::Error,
                    format!("Nothing saved: {why}. The controls are still in the copy, which the library lists."),
                );
            }
        }
    }

    /// Loads the scene the worker wrote.
    fn open_generated(&mut self) {
        let Some(generate::Outcome::Done(summary)) = self.generate_outcome.take() else {
            return;
        };
        let Some(written) = summary.written.clone() else {
            return;
        };
        // The review's keep, drop and range edits (D219), applied before the
        // copy is opened.
        let reviews = std::mem::take(&mut self.ui_state.generate_review);
        match generate::review(&summary, &reviews, &self.library.dir) {
            Ok(generate::Reviewed::AsWritten) => {
                self.generate_accepted = generate::Accepted::of(&summary, &reviews, &written);
                self.play_generated(&written);
            }
            Ok(generate::Reviewed::Rewritten) => {
                log::info!(
                    "generated controls: {} rewritten with {} of {} kept",
                    written.display(),
                    reviews.iter().filter(|r| r.keep).count(),
                    summary.kept.len()
                );
                self.generate_accepted = generate::Accepted::of(&summary, &reviews, &written);
                self.play_generated(&written);
            }
            Ok(generate::Reviewed::Discarded) => {
                log::info!(
                    "generated controls: none kept, {} deleted",
                    written.display()
                );
                self.rescan_library();
                self.say(
                    Tone::Info,
                    "No control was kept, so the copy was deleted. The original is unchanged.",
                );
            }
            Err(why) => {
                self.say(Tone::Error, format!("Could not apply the review: {why}"));
                self.ui_state.generate_review = reviews;
                self.generate_outcome = Some(generate::Outcome::Done(summary));
            }
        }
    }

    /// Deletes the scene the worker wrote. Only a generated folder in the
    /// library can be deleted ([`generate::discard`]).
    fn discard_generated(&mut self) {
        let Some(generate::Outcome::Done(summary)) = self.generate_outcome.take() else {
            return;
        };
        let Some(written) = summary.written else {
            return;
        };
        match generate::discard(&self.library.dir, &written) {
            Ok(()) => {
                log::info!("discarded {}", written.display());
                self.rescan_library();
            }
            Err(error) => self.say(Tone::Error, format!("Could not discard it: {error}")),
        }
    }

    /// Rescans the library and loads the scene at `dir`, so a finished
    /// import is on screen without another click. Runs on the main thread:
    /// the scene's shaders are compiled here, never on the worker.
    fn show_imported(&mut self, dir: &std::path::Path) {
        self.rescan_library();
        if self.scan_error.is_some() {
            return;
        }
        match self.library.entries.iter().position(|e| e.dir == dir) {
            Some(index) => {
                if import_loads_scene(self.stack.show.is_some(), self.playing.is_some()) {
                    self.load(index);
                } else {
                    // A show or a live scene is not given up for an import
                    // that finished in the background (U-16): it is added to
                    // the library, and one click on its card plays it.
                    let name = self
                        .library
                        .entries
                        .get(index)
                        .map_or_else(String::new, |entry| entry.name.clone());
                    log::info!("imported {name}; not loaded, a show or a scene is live");
                    self.notice = Some(Notice {
                        tone: Tone::Info,
                        text: format!("Imported {name}. It is in the library."),
                        since: Instant::now(),
                        // Playing it would end a loaded show, so with one
                        // the offer is only a preview.
                        offer: Some(if self.stack.show.is_some() {
                            ("Preview", Action::Preview(index))
                        } else {
                            ("Play", Action::Load(index))
                        }),
                    });
                }
            }
            None => log::warn!(
                "imported scene {} is not in the rescanned library {}",
                dir.display(),
                self.library.dir.display()
            ),
        }
    }

    /// Plays a scene whose generated controls the operator just saved or
    /// opened. That is a click, so a scene playing by itself gives way to
    /// it, as to a card in the library (D1348); a loaded show does not.
    fn play_generated(&mut self, dir: &std::path::Path) {
        if self.stack.show.is_some() {
            self.show_imported(dir);
            return;
        }
        self.rescan_library();
        match self.library_index_of(dir) {
            Some(index) => self.request_load(index),
            None => log::warn!("{} is not in the rescanned library", dir.display()),
        }
    }

    /// Switches the browser listener on: makes or reads the token, binds
    /// `127.0.0.1:<port>` and starts accepting. A failure is shown in the
    /// panel and the log, and the listener stays off.
    fn start_listener(&mut self) {
        if self.listener.is_some() {
            return;
        }
        let token = match self.import_token.clone() {
            Some(token) => token,
            None => match Token::load_or_create(&self.data_dir) {
                Ok(token) => token,
                Err(error) => {
                    self.listener_failed(
                        format!("Could not make the import token: {error}"),
                        Failure::new(Subsystem::Io, "token")
                            .path(&self.data_dir)
                            .message(&error)
                            .action("the browser listener stays off"),
                    );
                    return;
                }
            },
        };
        let started = Listener::start(
            ListenerConfig::new(self.listen_port, token.clone()),
            self.import.listener_handler(),
        );
        match started {
            Ok(listener) => {
                self.listener_note = format!("Listening on {}", listener.addr());
                self.listener_failed = false;
                log::info!(
                    "browser listener on {} (token in {})",
                    listener.addr(),
                    self.data_dir
                        .join(strobe_shadertoy::listener::TOKEN_FILE)
                        .display()
                );
                self.import_token = Some(token);
                self.listener = Some(listener);
            }
            Err(error) => self.listener_failed(
                error.to_string(),
                Failure::new(Subsystem::Import, "listen")
                    .detail("port", self.listen_port)
                    .message(&error)
                    .action("the browser listener stays off"),
            ),
        }
    }

    fn listener_failed(&mut self, note: String, failure: Failure) {
        self.listener_note = note;
        self.listener_failed = true;
        failure::report(failure);
    }

    /// Switches the listener off and frees the port.
    fn stop_listener(&mut self) {
        if let Some(listener) = self.listener.take() {
            let addr = listener.addr();
            listener.stop();
            log::info!("browser listener on {addr} stopped");
        }
        self.listener_note = "Off".to_string();
        self.listener_failed = false;
    }

    fn apply(&mut self, actions: &mut Vec<Action>) {
        for action in actions.drain(..) {
            match action {
                Action::Load(index) => self.request_load(index),
                Action::SetSceneTags { scene, tags } => self.set_scene_tags(&scene, &tags),
                Action::SetMedia(path) => self.set_media(path),
                Action::CaptureThumbnail => self.capture_thumbnail(),
                Action::MakeThumbnails => self.make_thumbnails(),
                Action::CopyToLibrary(dir) => self.copy_to_library(&dir),
                Action::SetShowSynesthesia(show) => self.set_show_synesthesia(show),
                Action::SetImportHalfPrecision(half) => {
                    self.ui_state.import_half_precision = half;
                    self.import.set_half_precision(half);
                }
                Action::ImportCueAfter { at, text } => {
                    // One cue import at a time: a second would take the
                    // first's slot, and the first would then play live on
                    // the output instead of becoming a cue.
                    if self.pending_cue_import.busy() {
                        self.playlist_ui.status = Some((
                            true,
                            "A shader is still being imported for a cue; paste the next \
                             when it is added."
                                .to_string(),
                        ));
                    } else {
                        self.pending_cue_import.ask(at, text.clone());
                        // A refused job never finishes: the slot is free
                        // again, or every later paste would be refused.
                        if !self.submit_import(Input::Text(text), false) {
                            self.pending_cue_import.refused();
                        }
                    }
                }
                Action::MacroKey { id, down } => self.macro_key(id, down),
                Action::EditCue { at, edit } => self.edit_cue(at, &edit),
                Action::AddScenesToPlaylist(names) => self.add_scenes_to_playlist(&names),
                Action::NewPlaylistFrom(names) => self.new_playlist_from(&names),
                Action::NewPlaylistFromView(source) => self.new_playlist_from_view(source),
                Action::EditCues { ats, edit } => self.edit_cues(&ats, &edit),
                Action::RecoverPlaylistEdits => self.recover_playlist_edits(),
                Action::DiscardPlaylistRecovery => {
                    if let Some(path) = self.playlist_ui.recovery.take() {
                        show::autosave::clear(Path::new(&path));
                    }
                }
                Action::ReloadPlaylistFromDisk => {
                    if let Some(path) = self.playlist_ui.external_change.take() {
                        // `dirty` is cleared by a reload that worked: a file
                        // that does not parse leaves the edits, still unsaved.
                        self.reload_playlist_file(PathBuf::from(path));
                    }
                }
                Action::SetHotkey {
                    command,
                    chord,
                    steal,
                } => {
                    let result = Bindings::assign(&mut self.remote.hotkeys, command, chord, steal);
                    self.hotkey_changed(command, chord, result);
                }
                Action::PinMacro { name, meta, pin } => {
                    let target = if meta {
                        strobe_io::Target::meta(&name)
                    } else {
                        strobe_io::Target::control(&name)
                    };
                    let macros = &mut self.remote.engine.macros;
                    if pin {
                        macros.pin(&name, target);
                        log::info!("macros: pinned {name}");
                    } else if let Some(id) = macros.for_target(&target).map(|m| m.id) {
                        macros.set_pinned(id, false);
                        log::info!("macros: unpinned {name}");
                    }
                }
                Action::ResetHotkey(command) => {
                    let result = Bindings::reset(&mut self.remote.hotkeys, command);
                    self.hotkey_changed(command, command.chord(), result);
                }
                Action::Reload => {
                    if let Some(index) = self.playing {
                        self.request_load(index);
                    }
                }
                Action::RestartScript => {
                    if let Some(session) = self.stack.session.as_mut() {
                        session.restart_script_now(&mut self.audio);
                    }
                }
                Action::OpenEditor(name) => self.open_editor(name.as_deref()),
                Action::EditorSave => {
                    // `editor_save` reports its own failure; the result only
                    // gates a reload, and a plain Save has none.
                    self.editor_save();
                }
                Action::EditorSaveReload => {
                    if self.editor_check() && self.editor_save() {
                        self.editor_reload();
                    }
                }
                Action::EditorRevert => {
                    if let Some(doc) = self.editor_doc.as_mut() {
                        doc.revert();
                    }
                }
                Action::EditorRestoreBackup => self.editor_restore_backup(),
                Action::GenerateControls => self.start_generate(),
                Action::CancelGenerate => {
                    if let Some(mut job) = self.generate_job.take() {
                        job.stop();
                        log::info!("generate controls for {}: cancelled", job.scene);
                    }
                }
                Action::OpenGenerated => self.open_generated(),
                Action::SaveGeneratedToScene => self.save_generated(),
                Action::DiscardGenerated => self.discard_generated(),
                Action::DismissGenerated => self.generate_outcome = None,
                Action::Preview(index) => self.pending_preview = Some(index),
                Action::ClosePreview => self.close_preview(),
                Action::DeckMix(value) => {
                    if self.deck_usable() {
                        self.deck.set(value, self.ui_state.deck_mode);
                    }
                }
                Action::DeckMode(mode) => self.set_deck_mode(mode),
                Action::DeckModePick(pick) => {
                    self.set_deck_mode(self.ui_state.deck_mode.picked(pick));
                }
                Action::DeckControls(on) => {
                    self.controls_staged = on && self.stack.preview.is_some();
                }
                Action::DeckTake => {
                    if self.preview_index.is_some() {
                        self.take_staged();
                    } else {
                        self.say(
                            Tone::Info,
                            "Nothing is staged. Preview a scene in the library first.",
                        );
                    }
                }
                Action::StageNext => {
                    let from = self.preview_index.or(self.playing);
                    let health = &self.health;
                    let failed =
                        |index: usize| matches!(health.get(index), Some(Health::Failed(_)));
                    let order = self.ui_state.browser.visible(
                        &self.library,
                        &self.health,
                        self.library_rev,
                    );
                    if let Some(index) = crate::library::step_in(order, from, 1, failed) {
                        self.pending_preview = Some(index);
                    }
                }
                Action::RescanLibrary => self.rescan_library(),
                Action::NextScene => self.step_scene(1),
                Action::PrevScene => self.step_scene(-1),
                Action::ToggleHold => {
                    if self.stack.show.is_some() {
                        self.playlist_command(Command::ToggleHold);
                    } else {
                        log::info!("hold requested: there is no playlist, so nothing was held");
                        self.notice = Some(Notice {
                            tone: Tone::Info,
                            text: "Hold needs a playlist. Open one in Playlist or start with \
                                   --playlist <file>. Nothing was held."
                                .to_string(),
                            since: Instant::now(),
                            offer: None,
                        });
                    }
                }
                Action::SetHold(on) => {
                    if let Some(show) = self.stack.show.as_ref() {
                        // Idempotent: a second hold_on leaves it held (D941).
                        if show.clock().is_held() != on {
                            self.playlist_command(if on { Command::Hold } else { Command::Unhold });
                        }
                    } else if on {
                        log::info!("hold requested: there is no playlist, so nothing was held");
                    }
                }
                Action::ExtendCue => {
                    self.playlist_command(Command::Extend(EXTEND_SECONDS));
                }
                Action::RestartCue => {
                    self.playlist_command(Command::RestartCue);
                }
                Action::SkipSection => {
                    self.playlist_command(Command::SkipSection);
                }
                Action::RecordMoves => self.toggle_recording(),
                Action::ClearMoves => self.clear_recorded_moves(),
                Action::JumpToCue(index) => {
                    if !self.playlist_command(Command::JumpTo(index)) && self.stack.show.is_none() {
                        self.say(
                            Tone::Info,
                            "Jumping to a cue needs a playlist. Open one in Playlist.",
                        );
                    }
                }
                Action::PlayNextCue(index) => {
                    if self.playlist_command(Command::PlayNext(index)) {
                        self.say(Tone::Info, "That cue plays next. Nothing was cut.");
                    } else {
                        self.say(Tone::Info, "That cue cannot be queued: it is playing, failed, or no playlist is running.");
                    }
                }
                // Whole, for the Recent list: a relative one is another file,
                // or none, when Strobe starts in another folder (D1293).
                Action::LoadPlaylist(text) => {
                    self.load_playlist(Path::new(&crate::trusted::whole_path(&text)));
                }
                Action::UnloadPlaylist => self.unload_show("it was unloaded"),
                Action::GeneratePreview => self.generate_preview(),
                Action::GenerateCommit => self.generate_commit(),
                Action::SavePlaylist => self.save_playlist(),
                Action::SetBlackoutFade(on) => {
                    let seconds = self.ui_state.blackout_seconds;
                    self.blackout_once = Some(if seconds > 0.0 {
                        seconds
                    } else {
                        fade::COMMAND_SECONDS
                    });
                    self.set_blackout(on);
                }
                Action::ToggleTestCard => {
                    self.test_card_since = match self.test_card_since {
                        Some(_) => None,
                        None => Some(Instant::now()),
                    };
                    log::info!(
                        "test card {}",
                        if self.test_card_since.is_some() {
                            "on"
                        } else {
                            "off"
                        }
                    );
                }
                Action::SetBlackout(on) => self.set_blackout(on),
                Action::TogglePause => self.toggle_pause(),
                Action::StepFrame => self.pause.step(),
                Action::Quit => self.quit = true,
                Action::SetCustomTitleBar(on) => {
                    self.ui_state.custom_title_bar = on;
                    self.stack.control.window().set_decorations(!on);
                    log::info!(
                        "title bar: {}",
                        if on { "Strobe's own" } else { "the system's" }
                    );
                }
                Action::DismissFailure => self.load_failure = None,
                Action::DismissNotice => {
                    self.decline_carry_over();
                    self.notice = None;
                }
                Action::CloseNotice => self.notice = None,
                Action::CarryOver => {
                    if self.carry.copy() {
                        self.say(Tone::Info, "Copying your scenes and presets.");
                    }
                }
                Action::AckWarnings => self.warnings.acknowledge(),
                Action::SetRenderScale(scale) => {
                    let from = self.render_scale;
                    self.scale_edit = session::clamp_scale(scale);
                    self.ui_state.output.render_scale = self.scale_edit;
                    self.stack.perf.set_max(self.scale_edit);
                    self.render_scale = self.stack.perf.scale();
                    self.resize_now = true;
                    log::info!(
                        "{} set to {:.2} (was {:.2})",
                        if self.stack.perf.adapting() {
                            "maximum render scale"
                        } else {
                            "render scale"
                        },
                        self.render_scale,
                        from
                    );
                }
                Action::SetPrerender(on) => self.set_prerender(on),
                Action::SetVr(edit) => {
                    self.ui_state.vr.choose(&edit);
                    self.apply_vr();
                }
                Action::RetryVr => self.retry_vr(),
                Action::SetSharing(edit) => {
                    // A refusal is kept on the sharing state for Settings to
                    // show beside the sender, in words.
                    let _ = self.ui_state.sharing.choose(edit);
                    self.apply_sharing();
                }
                Action::SetAdaptive(on) => {
                    self.ui_state.output.adaptive = on;
                    self.stack.perf.set_enabled(on);
                    self.render_scale = self.stack.perf.scale();
                    self.resize_now = true;
                    log::info!(
                        "adaptive resolution {}{}",
                        if on { "on" } else { "off" },
                        if on && !self.stack.perf.has_timer() {
                            " (but this context has no GPU timer, so the scale stays manual)"
                        } else {
                            ""
                        }
                    );
                }
                Action::SetOutputVisible(visible) => {
                    self.fullscreen_on.forget();
                    self.set_output_visible(visible);
                }
                Action::KeepOnTop(on_top) => self.keep_on_top(on_top),
                Action::ArrangeWindows(arrange) => self.arrange_windows(arrange),
                Action::ToggleFullscreen => {
                    // The operator placed the output; a late projector
                    // no longer takes it (D451).
                    self.awaited_monitor.cancel();
                    self.fullscreen_on.forget();
                    let out_of_sight = !self.output_visible || self.out_window.minimised();
                    self.toggle_fullscreen();
                    if out_of_sight && self.close_facts(false).output_fills_control_monitor {
                        // Showing it gave the control window the focus, which
                        // on one monitor put that over the output (D1356).
                        self.stack.output.window().focus_window();
                    }
                }
                Action::MoveToMonitor(index) => {
                    self.awaited_monitor.cancel();
                    self.monitor_for_run = false;
                    self.fullscreen_on.forget();
                    self.move_to_monitor(index);
                }
                Action::ClearConsole => self.console.clear(),
                Action::SelectAudioInput(choice) => {
                    self.ui_state.audio.device = crate::audio::choice_key(&choice);
                    self.audio.select_device(choice);
                    // The new device has its own channels and delay.
                    self.audio.apply_pref(&self.ui_state.audio);
                }
                Action::SetAudioChannels(pick) => {
                    self.audio.set_channels(pick);
                    self.device_pref().channels = pick.key();
                }
                Action::SetAudioDelay(seconds) => {
                    self.audio.set_delay(seconds);
                    let millis = (self.audio.delay() * 1000.0).round() as u32;
                    self.device_pref().delay_ms = millis;
                }
                Action::SetTempoSource(source) => {
                    self.audio.choose_tempo_source(source);
                    self.keep_tempo();
                }
                Action::SetManualTempo(bpm) => {
                    self.audio.set_manual_bpm(bpm);
                    self.keep_tempo();
                }
                Action::StepTempo(step) => {
                    self.audio.step_tempo(step);
                    self.keep_tempo();
                }
                Action::SetRoundTaps(round) => {
                    self.audio.set_round_taps(round);
                    self.ui_state.audio.round_taps = round;
                }
                Action::SetTempoReading(reading) => {
                    self.audio.set_tempo_reading(reading);
                    self.ui_state.audio.tempo_reading = reading.key().to_string();
                }
                Action::RefreshAudioDevices => self.audio.refresh_devices(),
                Action::SetReactivity(gain) => {
                    self.audio.set_reactivity(gain);
                    self.ui_state.audio.reactivity = gain;
                }
                Action::SetAudioSpeed(gain) => {
                    self.audio.set_speed(gain);
                    self.ui_state.audio.speed = gain;
                }
                Action::SetAudioResponse(response) => {
                    self.audio.set_response(response);
                    self.ui_state.audio.set_response(response);
                }
                Action::SetAudioWindow(window) => self.set_audio_window(window),
                Action::SetAudioWindowEdge(edge, place) => {
                    self.set_audio_window(self.audio.window().with_edge(edge, place));
                }
                Action::SetDropSensitivity(level) => {
                    self.audio.set_drop_sensitivity(level);
                    self.ui_state.audio.drops = level.key().to_string();
                }
                Action::SetSongSensitivity(level) => {
                    self.audio.set_song_sensitivity(level);
                    self.ui_state.audio.songs = level.key().to_string();
                }
                Action::TapTempo => {
                    self.audio.tap();
                    self.keep_tempo();
                }
                Action::NewSong => self.song.ask(),
                Action::Palette(act) => {
                    let chosen = self.stack.session.as_mut().map(|s| &mut s.palette);
                    if let Some(problem) = self.palettes.act(act, chosen) {
                        self.say(Tone::Warning, problem);
                    }
                }
                Action::UndoControls => self.undo_controls(),
                Action::BackToScene => {
                    if !self.back_to_scene() {
                        self.say(Tone::Info, "There is no earlier scene to go back to.");
                    }
                }
                Action::Import(text) => {
                    self.submit_import(Input::Text(text), false);
                }
                Action::Browse(purpose) => {
                    let start = match purpose {
                        crate::picker::Purpose::Playlist | crate::picker::Purpose::SavePlaylist => {
                            // Where the open one is; none ships with Strobe.
                            self.stack
                                .show
                                .as_ref()
                                .and_then(|show| show.source()?.parent())
                                .map(Path::to_path_buf)
                                .or_else(|| {
                                    let last = self.ui_state.recent_playlists.first()?;
                                    Path::new(last).parent().map(Path::to_path_buf)
                                })
                                .filter(|dir| dir.is_dir())
                                .or_else(|| Some(PathBuf::from("playlists")))
                        }
                        crate::picker::Purpose::Shadertoy
                        | crate::picker::Purpose::SceneFolder
                        | crate::picker::Purpose::DropFolder
                        | crate::picker::Purpose::TrustFile
                        | crate::picker::Purpose::PalettePicture => None,
                    };
                    if purpose == crate::picker::Purpose::SavePlaylist && !self.picker.busy() {
                        self.save_asked.open();
                    }
                    self.picker.open(purpose, start);
                }
                Action::ConfirmReplace => {
                    if let Some(input) = self.import_state.confirm_replace() {
                        self.submit_import(input, true);
                    }
                }
                Action::CancelReplace => self.import_state.cancel_replace(),
                Action::AddSceneFolder(typed) => {
                    if add_scene_folder(&typed, &mut self.ui_state.scene_folders, &self.library.dir)
                    {
                        log::info!("scene folder added: {}", typed.trim());
                        self.relist_library();
                    } else {
                        log::warn!(
                            "scene folder not added: {}",
                            self.ui_state.scene_folders.refusal
                        );
                    }
                }
                Action::SetDropFolder { folder, enabled } => self.set_drop_folder(&folder, enabled),
                Action::RemoveSceneFolder(index) => {
                    if index < self.ui_state.scene_folders.folders.len() {
                        let gone = self.ui_state.scene_folders.folders.remove(index);
                        log::info!("scene folder removed: {gone}");
                        self.relist_library();
                    }
                }
                Action::SetImportListener(on) => {
                    if on {
                        self.start_listener();
                    } else {
                        self.stop_listener();
                    }
                    // As the switch shows it: one that could not start was
                    // not switched on (D1262).
                    self.ui_state.import_listen = self.listener.is_some();
                }
                Action::SetLanRemote(on) => {
                    if on {
                        self.lan.start();
                    } else {
                        self.lan.stop();
                    }
                }
                Action::SetDesktopAccess(enabled) => self.lan.set_desktop(enabled),
                Action::SetProjectorControl(on) => self.projectors.set_enabled(on),
                Action::SetProjectorWeb(on) => self.projectors.set_web(on),
                Action::ProjectorPower { target, on } => self.projectors.power(&target, on),
                Action::RefreshProjectors => self.projectors.refresh(),
                Action::SaveProjectors => self.projectors.save_form(),
                Action::RevertProjectors => self.projectors.revert_form(),
                Action::ConnectDesktop => {
                    self.lan.set_desktop(false);
                    self.desktop_controller.connect();
                    // The trust file's path (not its contents) and the
                    // choice survive a restart (D294).
                    self.desktop_controller
                        .remembered(&mut self.ui_state.remote);
                    // A trust file that cannot be read leaves no viewer, and
                    // after `--control` or the viewer's Reconnect the form
                    // holding the reason is not on screen: bring it up. The
                    // note names the path, never the file's contents.
                    if self.desktop_controller.use_trust && !self.desktop_controller.active() {
                        log::warn!(
                            "desktop controller: not connecting: {}",
                            self.desktop_controller.note()
                        );
                        self.desktop_controller.reveal_form();
                        self.ui_state
                            .open_settings(crate::ui::settings::SettingsPage::Remote);
                    }
                }
                Action::DisconnectDesktop => {
                    self.desktop_controller.disconnect();
                    // The local window is back: not the viewer's pace (D302).
                    self.next_control = Instant::now();
                }
                Action::ControlAnotherDesktop => {
                    self.desktop_controller.disconnect();
                    self.next_control = Instant::now();
                    self.desktop_controller.reveal_form();
                    self.ui_state
                        .open_settings(crate::ui::settings::SettingsPage::Remote);
                }
                Action::DecideRemotePairing { id, approve } => self.lan.decide(id, approve),
                Action::RevokeRemoteClient(id) => self.lan.revoke(&id),
                Action::RevokeAllRemoteClients => self.lan.revoke_all(),
                Action::SetOsc(settings) => self.remote.set_osc(settings),
                Action::SetMidiEnabled(enabled) => {
                    let mut settings = self.remote.midi_saved.clone();
                    settings.enabled = enabled;
                    self.remote.set_midi(settings);
                }
                Action::SetMidiFeedback(on) => {
                    let mut settings = self.remote.midi_saved.clone();
                    settings.feedback = on;
                    self.remote.set_midi(settings);
                }
                Action::SetMidiDevice(key, used) => self.remote.set_device_enabled(&key, used),
                Action::RescanMidi => self.remote.rescan_midi(),
                Action::SetPadsEnabled(enabled) => self.remote.set_pads_enabled(enabled),
                Action::SetPad(key, used) => self.remote.set_pad_enabled(&key, used),
                Action::SavePreset(name) => self.save_preset(&name),
                Action::RecallPreset(name) => self.recall_preset(&name),
                Action::DeletePreset(name) => self.delete_preset(&name),
                Action::RenamePreset { from, to } => self.rename_preset(&from, &to),
                Action::StoreFav(slot) => self.store_fav(slot),
                Action::ClearFav(slot) => self.remote.favs.clear(slot),
                Action::RestoreFav { slot, previous } => self.restore_fav(slot, previous),
                Action::RecallFav(slot) => self.recall_fav(slot),
                Action::RunCommand(id) => self.run_command(&id),
                Action::ControlAction(action) => self.control_action(&action),
            }
        }
    }

    /// Publishes a second of frame timings to the LAN remote's watchers
    /// (D567) when one is due, while the listener runs. The sample is built
    /// once a second and the bridge copies it into one slot, so nothing here
    /// allocates.
    fn publish_perf(&mut self, now: Instant) {
        if !self.lan.running() {
            // Started afresh when the listener next starts.
            self.perf_live = PerfWindow::default();
            return;
        }
        let period = Duration::from_millis(u64::from(strobe_remote::perf::PERIOD_MS));
        let Some(summary) = self.perf_live.take_after(now, period) else {
            return;
        };
        self.lan.publish_perf(summary.sample(SampleFacts {
            cpu_ms: self.stats.cpu_ms(),
            budget_ms: self.stack.perf.budget_ms(),
            adaptive: self.stack.perf.enabled(),
            control_slowed: self.control_pacer.is_slow(),
            output_not_foreground: self.foreground.away(),
        }));
    }

    // --------------------------------------------------------- show control

    /// Step 1 of the frame (docs/ARCHITECTURE.md): runs the MIDI and OSC
    /// events that arrived since the last frame through the mapper. Control
    /// writes land in the live scene's banks through `ControlBank`; commands,
    /// cues, fav slots and presets come back as outputs and are carried out
    /// by the same actions the buttons send.
    fn drain_remote(&mut self, now: Instant) {
        if !self.remote.workers_running() {
            return;
        }
        let mut outputs = std::mem::take(&mut self.remote_out);
        outputs.clear();
        let faders = self.faders();
        {
            let (scene, meta) = match self.stack.session.as_mut() {
                Some(session) => (Some(&mut session.controls), Some(&mut session.meta)),
                None => (None, None),
            };
            let mut banks = Banks { scene, meta };
            // A fader mapped to the staged deck picks it up from where the
            // mix is (D1191), and one mapped to an edge of the frequency
            // window from where the edge is.
            self.remote.engine.set_faders(faders);
            self.remote.drain(&mut banks, now, &mut outputs);
        }
        if !outputs.is_empty() {
            let mut actions = output_actions(&mut outputs);
            self.apply(&mut actions);
        }
        self.remote_out = outputs;
        let cue = self
            .stack
            .show
            .as_ref()
            .and_then(|show| show.clock().current())
            .and_then(|index| u32::try_from(index + 1).ok());
        let state = strobe_io::feedback::ShowState {
            blackout: self.blackout,
            cue,
        };
        let session = self.stack.session.as_ref();
        self.remote.feedback.frame(
            now,
            session.map(|s| &s.controls),
            session.map(|s| &s.meta),
            state,
        );
        self.remote.midi_feedback_frame(
            now,
            session.map(|s| &s.controls),
            session.map(|s| &s.meta),
            self.faders(),
        );
    }

    /// Step 1c of the frame: runs the LAN remote's commands and publishes
    /// what a phone shows (D254). Never waits: commands are taken with
    /// `try`, at most [`lan::MAX_PER_FRAME`] of them, each checked against
    /// what the app is doing now and run through the same action a key or
    /// an OSC message runs, then answered. Nothing happens while the remote
    /// is off.
    fn drain_lan(&mut self, now: Instant) {
        self.lan.maintain(now);
        // Pads the last phone holding let go (D852), and those a stopped or
        // moved listener left held (D856), ahead of the queue so a full
        // queue cannot leave one held. Before the running check: a remote
        // that is off still owes the release.
        for id in self.lan.take_pad_releases() {
            self.macro_key(id, false);
        }
        if !self.lan.running() {
            return;
        }
        let ready = self
            .stack
            .show
            .as_ref()
            .is_some_and(|show| show.phase() == Phase::Ready);
        let step = self
            .step_target(1)
            .filter(|next| Some(*next) != self.playing);
        let situation = Situation {
            playlist: self.stack.show.is_some(),
            ready,
            can_step: step.is_some(),
        };
        for _ in 0..lan::MAX_PER_FRAME {
            let Some(incoming) = self.lan.next_command() else {
                break;
            };
            self.phone_commanded = Some(now);
            let answer = match &incoming.order {
                Order::Command(command) => self.lan_command(*command, situation, incoming.at),
                Order::Act(act) => self.lan_act(act),
            };
            incoming.answer(answer);
        }
        // The controls as data for the desktop holding the lease (D513),
        // every frame: its edits first, then what it should now show.
        if let Some(desktop) = self.lan.desktop() {
            let live = self
                .stack
                .session
                .as_mut()
                .map(|session| crate::remote_controls::Live {
                    title: &session.title,
                    scene: &mut session.controls,
                    output: &mut session.meta,
                });
            self.controls_sync.tick(&desktop, live, now);
        }
        if !self.lan.publish_due(now) {
            return;
        }
        self.publish_show_surface(now);
        let entries = &self.library.entries;
        let playing_name = self
            .playing
            .and_then(|i| entries.get(i))
            .map(|e| e.name.as_str());
        let (current, next, note, remaining, held) = match self.stack.show.as_ref() {
            Some(show) => {
                let transport = show_transport(show, playing_name, 0.0, self.blackout);
                (
                    transport.now,
                    transport.next,
                    transport.next_note,
                    transport.cue.and_then(|cue| cue.remaining),
                    transport.cue.is_some_and(|cue| cue.held),
                )
            }
            None => (
                playing_name,
                step.and_then(|i| entries.get(i)).map(|e| e.name.as_str()),
                None,
                None,
                false,
            ),
        };
        self.lan.set_next_note(note);
        self.lan.publish(
            current,
            next,
            remaining,
            held,
            self.blackout,
            self.pause.is_paused(),
            self.output_shown(),
            lan::audio_status(self.audio.is_live(), self.audio.can_capture()),
        );
    }

    /// Runs a phone's version 1 command if [`lan::refusal`] allows it now.
    fn lan_command(
        &mut self,
        command: RemoteCommand,
        situation: Situation,
        at: Option<std::time::Instant>,
    ) -> Answer {
        let action = CommandId::from_id(command.id())
            .filter(|c| c.mappable())
            .and_then(|c| command_action(c, self.blackout));
        match (lan::refusal(command, situation), action) {
            (None, Some(action)) => {
                // A tap the phone timed is placed where it happened (L-18).
                match (command, at) {
                    (RemoteCommand::TapTempo, Some(at)) => {
                        self.audio.tap_at(at);
                        self.keep_tempo();
                    }
                    (_, _) => {
                        let mut actions = vec![action];
                        self.apply(&mut actions);
                    }
                }
                log::info!("remote: ran {}", command.id());
                Answer::Accepted
            }
            (Some(reason), _) => {
                log::info!("remote: refused {}: {reason}", command.id());
                Answer::Rejected(reason.to_string())
            }
            (None, None) => Answer::Rejected("not available here".to_string()),
        }
    }

    /// Runs a phone's action with an argument (D763) if
    /// [`crate::lan_show::act_check`] allows it now.
    fn lan_act(&mut self, act: &strobe_remote::show::Act) -> Answer {
        use crate::lan_show::{ActContext, ActPlan, act_check};
        let session = self.stack.session.as_ref();
        let context = ActContext {
            show: self
                .stack
                .show
                .as_ref()
                .map(|show| (show, show.phase() == Phase::Ready)),
            scenes: &self.library.entries,
            presets: session.map(|s| s.preset_names.as_slice()),
            favs: &self.remote.favs,
            macros: &self.remote.engine.macros,
            colours: self.palettes.library(),
            sections: self.lan.show_sections(),
        };
        match act_check(act, context) {
            ActPlan::Run(action) => {
                let mut actions = vec![action];
                self.apply(&mut actions);
                log::info!("remote: ran {}", act.name());
                Answer::Accepted
            }
            ActPlan::Meta(name, value) => {
                let set = self.stack.session.as_mut().and_then(|session| {
                    let index = session.meta.find(name)?;
                    session.meta.set(index, None, &[value]);
                    Some(())
                });
                if set.is_some() {
                    Answer::Accepted
                } else {
                    Answer::Rejected("no scene is playing".to_string())
                }
            }
            ActPlan::Refuse(reason) => {
                log::info!("remote: refused {}: {reason}", act.name());
                Answer::Rejected(reason.to_string())
            }
        }
    }

    /// Publishes the show surface (D763) while a phone has it open: the
    /// lists when they may have changed, the live numbers at the state rate.
    fn publish_show_surface(&mut self, now: Instant) {
        if !self.lan.show_wanted() {
            self.show_feed.reset();
            return;
        }
        let session = self.stack.session.as_ref();
        let sources = crate::lan_show::Sources {
            library: &self.library.entries,
            show: self.stack.show.as_ref(),
            presets: session.map_or(&[], |s| s.preset_names.as_slice()),
            favs: &self.remote.favs,
            macros: &self.remote.engine.macros,
            palette: self.ui_state.palette(),
            colours: self.palettes.library(),
        };
        if let Some(lists) = self.show_feed.lists(sources, now) {
            self.lan.publish_show(lists);
        }
        // Scene pictures a phone asked for, to the worker (D767). The lists
        // were built from this same library, so an index names the same
        // scene in both.
        if let Some((generation, wanted, sink)) = self.lan.thumbs_wanted() {
            self.thumb_feed
                .ask(generation, &wanted, &self.library.entries, &sink);
        } else if self.thumb_feed.has_backlog() {
            self.thumb_feed.flush();
        }
        let meta = |name: &str| {
            session
                .and_then(|s| s.meta.find(name).and_then(|i| s.meta.target(i)))
                .map_or(0.0, |values| values[0])
        };
        let cue = self.stack.show.as_ref().map(|show| {
            let playing = self
                .playing
                .and_then(|i| self.library.entries.get(i))
                .map(|e| e.name.as_str());
            show_transport(show, playing, 0.0, self.blackout).cue
        });
        let cue = cue.flatten();
        let bpm = self.audio.known_bpm();
        self.lan.publish_live(strobe_remote::show::LiveState {
            cue: cue.and_then(|c| u32::try_from(c.index).ok()),
            scene: self.playing.and_then(|i| u32::try_from(i).ok()),
            preset: session.and_then(|s| s.active_preset.clone()),
            palette: session.and_then(|s| s.palette.name().map(str::to_string)),
            progress: cue.and_then(|c| {
                let total = c.elapsed + c.remaining?;
                (total > 0.0).then(|| c.elapsed / total)
            }),
            bpm: (bpm > 0.0).then_some(bpm),
            level: self.audio.input_rms(),
            meta: strobe_remote::show::MetaLevels {
                master: meta("master"),
                brightness: meta("brightness"),
                reactivity: meta("reactivity"),
                speed: meta("audio_speed"),
            },
        });
    }

    /// Puts the frequency window somewhere and keeps it as the setting.
    fn set_audio_window(&mut self, window: strobe_audio::Window) {
        self.audio.set_window(window);
        self.ui_state.audio.set_window(window);
    }

    /// Where the continuous mapping targets that are no control are, for the
    /// mapper's pickup and the controllers' feedback.
    fn faders(&self) -> strobe_io::Faders {
        strobe_io::Faders {
            deck: Some(self.deck.mix()),
            deck_mode: Some(self.ui_state.deck_mode.position()),
            window: self.audio.window().places().map(Some),
        }
    }

    /// Runs a command from the command table by its id (a mapping, a macro
    /// or an OSC address named it).
    fn run_command(&mut self, id: &str) {
        let Some(command) = CommandId::from_id(id).filter(|c| c.mappable()) else {
            log::warn!("show control: there is no command \"{id}\"");
            return;
        };
        if let Some(action) = command_action(command, self.blackout) {
            let mut actions = vec![action];
            self.apply(&mut actions);
        }
    }

    /// Saves the playing scene's controls as preset `name` in its folder.
    fn save_preset(&mut self, name: &str) {
        let Some(session) = self.stack.session.as_mut() else {
            self.say(
                Tone::Info,
                "No scene is playing, so there is nothing to save.",
            );
            return;
        };
        let (dir, scene) = (session.dir.clone(), session.name.clone());
        if self.refuse_read_only(&dir, &scene, "save presets for it") {
            return;
        }
        let Some(session) = self.stack.session.as_mut() else {
            return;
        };
        // The session has it from here on; its file is written off the
        // frame, and how that went is said when it is known (D1213).
        let captured = session.capture_preset(name);
        let baseline = control_undo::Snapshot::take(&session.name, &session.controls);
        self.ui_state.preset_baseline = Some((name.to_string(), baseline));
        crate::preset_writer::save(dir, scene, captured);
    }

    /// Says how the preset files asked for turned out: a save that worked,
    /// and anything that did not (D1213).
    fn take_preset_outcomes(&mut self) {
        use crate::preset_writer::Done;
        while let Some(done) = crate::preset_writer::poll() {
            match done {
                Done::Saved {
                    scene,
                    name,
                    outcome: Ok(path),
                } => {
                    log::info!("preset \"{name}\" of {scene} saved to {}", path.display());
                    self.say(Tone::Info, format!("Preset \"{name}\" saved for {scene}."));
                }
                Done::Saved {
                    name,
                    outcome: Err(error),
                    ..
                } => {
                    failure::report(
                        Failure::new(Subsystem::Io, "save preset")
                            .asset(&name)
                            .message(error.clone())
                            .action("the preset is kept in memory until the scene is reloaded"),
                    );
                    self.say(Tone::Error, format!("Preset not saved: {error}"));
                }
                Done::Deleted {
                    name,
                    outcome: Ok(()),
                } => log::info!("preset \"{name}\" deleted"),
                Done::Deleted {
                    name,
                    outcome: Err(error),
                } => self.say(
                    Tone::Error,
                    format!(
                        "Preset \"{name}\" is gone from the list, but its file was not deleted: {error}. It is back when the scene is loaded again."
                    ),
                ),
                Done::Renamed {
                    outcome: Ok(()), ..
                } => {}
                Done::Renamed {
                    from,
                    to,
                    outcome: Err(error),
                } => self.say(
                    Tone::Error,
                    format!(
                        "Preset \"{from}\" is called \"{to}\" here, but its file was not renamed: {error}. It has its old name when the scene is loaded again."
                    ),
                ),
            }
        }
    }

    /// Carries out Synesthesia's default or random on a bank, a group or
    /// a control (D247), with the UI's randomness, as the Inspector's
    /// random button does.
    fn control_action(&mut self, action: &strobe_io::ControlAction) {
        let Some(session) = self.stack.session.as_mut() else {
            log::info!(
                "{}: no scene is playing",
                strobe_io::Target::Action(action.clone()).label()
            );
            return;
        };
        // Undo is for the scene's own controls (U-20).
        if matches!(action.bank, strobe_io::ActionBank::Scene) {
            self.ui_state
                .control_undo
                .push(&session.name, &session.controls);
        }
        let bank = match action.bank {
            strobe_io::ActionBank::Scene => &mut session.controls,
            strobe_io::ActionBank::Meta => &mut session.meta,
        };
        let state = &mut self.ui_state;
        let covered = action.apply(bank, || state.random_unit());
        if covered == 0 {
            log::info!(
                "{}: nothing here to act on",
                strobe_io::Target::Action(action.clone()).label()
            );
        }
    }

    /// Ctrl+Z and the notice's Undo (U-20, D968): the playing scene's
    /// controls go back one step. With none left, and no playlist to
    /// disturb, the scene a hand load replaced comes back with its
    /// controls.
    fn undo_controls(&mut self) {
        if let Some(session) = self.stack.session.as_mut()
            && self
                .ui_state
                .control_undo
                .undo(&session.name, &mut session.controls)
        {
            log::info!("controls of {} put back one step", session.name);
            self.say(Tone::Info, "Controls put back.");
            return;
        }
        if !self.back_to_scene() {
            self.say(Tone::Info, "Nothing to undo.");
        }
    }

    /// Loads the scene the last load by hand replaced, with its controls as
    /// they were: the transport's Back (D1153), and where Ctrl+Z ends once
    /// the controls are home. `false` when there is none, or a playlist is
    /// loaded.
    fn back_to_scene(&mut self) -> bool {
        if self.stack.show.is_some() {
            return false;
        }
        let Some(back) = self.undo_load.take() else {
            return false;
        };
        let Some(index) = self.library_index_of(&back.dir) else {
            return false;
        };
        let name = self
            .library
            .entries
            .get(index)
            .map_or_else(String::new, |entry| entry.name.clone());
        self.pending_restore = Some((back.dir, back.snapshot));
        self.request_load(index);
        self.say(Tone::Info, format!("Going back to {name}."));
        true
    }

    /// Recalls preset `name` of the playing scene.
    fn recall_preset(&mut self, name: &str) {
        let Some(session) = self.stack.session.as_mut() else {
            self.say(
                Tone::Info,
                "No scene is playing, so there is no preset to recall.",
            );
            return;
        };
        self.ui_state
            .control_undo
            .push(&session.name, &session.controls);
        match session.apply_preset(name) {
            Ok(problems) => {
                log::info!("preset \"{name}\" recalled on {}", session.name);
                // The look it left, for the modified dot and Revert (U-20).
                if let Some(active) = session.active_preset.clone() {
                    self.ui_state.preset_baseline = Some((
                        active,
                        control_undo::Snapshot::take(&session.name, &session.controls),
                    ));
                }
                for problem in problems {
                    log::warn!("preset \"{name}\": {problem}");
                }
                // Recalled by hand, its media shows whatever else was
                // chosen (D223).
                if let Some(path) = session.preset_media(name) {
                    session
                        .player
                        .choose_media(Some(MediaRequest::for_path(path)));
                }
            }
            Err(problem) => {
                log::warn!("{problem}");
                self.say(Tone::Warning, problem);
            }
        }
    }

    /// The playing scene's folder and name, from its session.
    fn playing_folder(&self) -> Option<(PathBuf, String)> {
        self.stack
            .session
            .as_ref()
            .map(|session| (session.dir.clone(), session.name.clone()))
    }

    /// Deletes preset `name`'s file.
    fn delete_preset(&mut self, name: &str) {
        let Some((dir, scene)) = self.playing_folder() else {
            return;
        };
        if self.refuse_read_only(&dir, &scene, "delete its presets") {
            return;
        }
        let Some(session) = self.stack.session.as_mut() else {
            return;
        };
        // What the file's delete would refuse is refused here, from the
        // names in memory; the file itself goes off the frame (D1213).
        use strobe_scene::preset::{PresetError, find_name, valid_name};
        let refused = if !valid_name(name) {
            Some(PresetError::BadName(name.to_string()))
        } else if find_name(&session.preset_names, name).is_none() {
            Some(PresetError::Missing(name.to_string()))
        } else {
            None
        };
        if let Some(error) = refused {
            self.say(Tone::Error, format!("Preset not deleted: {error}"));
            return;
        }
        session.forget_preset(name);
        crate::preset_writer::delete(dir, name.to_string());
    }

    /// Renames a preset of the playing scene, and the fav slots that recall
    /// it (P-07). A playlist cue that names the old preset is not rewritten;
    /// the notice says so.
    fn rename_preset(&mut self, from: &str, to: &str) {
        let Some((dir, scene)) = self.playing_folder() else {
            return;
        };
        if self.refuse_read_only(&dir, &scene, "rename its presets") {
            return;
        }
        let Some(session) = self.stack.session.as_mut() else {
            return;
        };
        // Checked against the names in memory, renamed there at once, and
        // the file follows off the frame (D1213).
        let to = to.trim();
        match strobe_scene::preset::check_rename(&session.preset_names, from, to) {
            Ok(_) => {
                session.rename_preset(from, to);
                crate::preset_writer::rename(dir, from.to_string(), to.to_string());
                let followed = self.remote.favs.rename_preset(&session.name, from, to);
                log::info!("preset \"{from}\" renamed to \"{to}\" ({followed} fav slot(s) follow)");
                self.say(
                    Tone::Info,
                    format!(
                        "Renamed \"{from}\" to \"{to}\". {followed} fav slot(s) follow it; a playlist cue that names the old preset does not."
                    ),
                );
            }
            Err(error) => self.say(Tone::Error, format!("Preset not renamed: {error}")),
        }
    }

    /// Stores the playing scene (and its active preset) in fav slot `slot`.
    fn store_fav(&mut self, slot: usize) {
        let Some(session) = self.stack.session.as_ref() else {
            self.say(
                Tone::Info,
                "No scene is playing, so there is nothing to store.",
            );
            return;
        };
        let fav = strobe_scene::preset::Fav {
            scene: session.name.clone(),
            preset: session.active_preset.clone(),
        };
        let previous = self.remote.favs.get(slot).cloned();
        if self.remote.favs.set(slot, fav.clone()) {
            log::info!("fav slot {} holds {} {:?}", slot + 1, fav.scene, fav.preset);
            let text = format!("Stored {} in fav slot {}.", fav.scene, slot + 1);
            self.say(Tone::Info, text);
            // Undo puts back what the slot held, even nothing (U-31, D929).
            if let Some(notice) = self.notice.as_mut() {
                notice.offer = Some(("Undo", Action::RestoreFav { slot, previous }));
            }
        }
    }

    /// Puts fav slot `slot` back as it was before a store.
    fn restore_fav(&mut self, slot: usize, previous: Option<strobe_scene::preset::Fav>) {
        match previous {
            Some(fav) => {
                self.remote.favs.set(slot, fav);
            }
            None => self.remote.favs.clear(slot),
        }
        self.say(Tone::Info, format!("Fav slot {} put back.", slot + 1));
    }

    /// Recalls fav slot `slot`: loads its scene if another is playing, then
    /// applies its preset.
    fn recall_fav(&mut self, slot: usize) {
        let Some(fav) = self.remote.favs.get(slot).cloned() else {
            log::info!("fav slot {} is empty: nothing recalled", slot + 1);
            self.say(Tone::Info, format!("Fav slot {} is empty.", slot + 1));
            return;
        };
        let playing = self.stack.session.as_ref().map(|s| s.name.as_str());
        if playing == Some(fav.scene.as_str()) {
            match fav.preset {
                Some(name) => self.recall_preset(&name),
                None => {
                    if let Some(session) = self.stack.session.as_mut() {
                        self.ui_state
                            .control_undo
                            .push(&session.name, &session.controls);
                        session.reset_to_start();
                        self.ui_state.preset_baseline = None;
                    }
                }
            }
            self.offer_undo(format!("Recalled fav slot {}.", slot + 1));
            return;
        }
        let Some(index) = self
            .library
            .entries
            .iter()
            .position(|entry| entry.name == fav.scene)
        else {
            self.say(
                Tone::Warning,
                format!(
                    "Fav slot {} names \"{}\", which is not in the library.",
                    slot + 1,
                    fav.scene
                ),
            );
            return;
        };
        self.pending_preset = fav.preset.and_then(|name| {
            let dir = self.library.entries.get(index)?.dir.clone();
            Some((dir, name))
        });
        self.request_load(index);
        self.offer_undo(format!("Loading {} from fav slot {}.", fav.scene, slot + 1));
    }

    /// Says `text` with an Undo button that does Ctrl+Z's work (U-20).
    fn offer_undo(&mut self, text: String) {
        self.say(Tone::Info, text);
        if let Some(notice) = self.notice.as_mut() {
            notice.offer = Some(("Undo", Action::UndoControls));
        }
    }

    // ------------------------------------------------------------- drawing

    /// Resizes the scene to the window times the render scale, once the
    /// size has settled (or at once after a scale change).
    fn settle_resize(&mut self, window: [u32; 2], now: Instant) {
        let want = session::render_size(
            window,
            self.render_scale,
            self.stack.gfx.caps().info.max_texture_size,
        );
        let Some(session) = self.stack.session.as_mut() else {
            return;
        };
        // The size asked for, not the size drawn: a scene that pins its
        // final pass (D280) draws at its own size whatever it is asked.
        // Nor the window's size alone: the scene's own frame follows the
        // render scale too (D1240), so a scale the player was not sized at
        // (a scene just loaded) is put right before its first frame.
        let scale = self.render_scale;
        if session.player.is_sized(want, scale) {
            self.pending_resize = None;
            return;
        }
        let rescale = session.player.requested_size() == want;
        let steady = matches!(
            self.pending_resize,
            Some((size, since)) if size == want && now.duration_since(since) >= RESIZE_SETTLE
        );
        if (steady || rescale || self.resize_now || self.screenshot.is_some())
            && self.resize_backoff.allows(want, now)
        {
            self.resize_now = false;
            self.pending_resize = None;
            match session.player.resize_at(want, scale) {
                Ok(()) => {
                    self.resize_backoff.succeeded();
                    context::set(context::RENDER_SIZE, format!("{}x{}", want[0], want[1]));
                    if let Some(show) = self.stack.show.as_mut() {
                        show.resize(want, scale, &mut self.stack.compositor);
                    }
                }
                Err(error) if self.resize_backoff.failed(want, now) => failure::report(
                    Failure::new(Subsystem::Context, "resize")
                        .scene(&session.name)
                        .message(error)
                        .action("keeping the previous render size; trying again every 5 s"),
                ),
                Err(error) => {
                    log::debug!("resize to {}x{} failed again: {error}", want[0], want[1])
                }
            }
        } else if !matches!(self.pending_resize, Some((size, _)) if size == want) {
            self.pending_resize = Some((want, now));
        }
    }

    /// The output window's redraw: the scene frame, then the present.
    fn redraw_output(&mut self) {
        self.look_at_output();
        // A redraw requested just before the window was hidden or minimised.
        if self.output_shown() {
            self.scene_frame(Surface::Output);
            // Windows can stop painting the control window under the
            // output, and a playlist that compiles only on control frames
            // would then never start (seen live on the JaJa mini PC: stuck
            // at 1 of 14 behind a black output). The event loop now runs
            // those frames itself (D290); this stays as the backstop.
            const CONTROL_QUIET: Duration = Duration::from_millis(500);
            if self.last_control_frame.elapsed() > CONTROL_QUIET
                && self.rebuild.is_none()
                && self.make_current(Surface::Output)
            {
                self.compile_show_step();
            }
        }
    }

    /// One scene frame: advance, render, time the GPU, adapt the scale. It
    /// runs on `surface`'s context: the output's when that window is shown
    /// (the present and swap follow), else the control window's, which is
    /// always there to be made current (D96). Either way the scene lands in
    /// the player's own targets, which is what the control preview paints.
    fn scene_frame(&mut self, surface: Surface) {
        let started = Instant::now();
        strobe_diag::stall::enter(strobe_diag::stall::Phase::Render);
        let shown = surface == Surface::Output;
        let size = self.output_size();
        if self.faults.lose_context_due(self.output_frames) {
            self.inject_loss(
                self.faults
                    .loss_is_guilty()
                    .then_some(strobe_gfx::gl::ResetStatus::Guilty),
            );
        }
        if self.faults.thumbnails_due(self.output_frames) {
            self.make_thumbnails();
        }
        while let Some(asked) = self.faults.asked_due(self.output_frames) {
            self.ask(asked);
        }
        self.publish_preparing();
        if self.faults.hang_due(self.output_frames) {
            log::error!(
                "{}: freezing the frame loop on purpose after {} output frames",
                fault::ENV,
                self.output_frames
            );
            fault::hang();
        }
        if let Some(how) = self.faults.silence_due(self.output_frames) {
            self.silence(how);
        }
        // The first process of a restart chain only: the replacement of a
        // frozen Strobe starts with the same environment and must not freeze
        // again at the same frame.
        if strobe_diag::restart::restarts() == 0 && self.faults.freeze_due(self.output_frames) {
            log::error!(
                "{}: freezing the frame loop for good after {} output frames",
                fault::ENV,
                self.output_frames
            );
            fault::freeze();
        }
        if self.faults.crash_due(self.output_frames) {
            log::error!(
                "{}: aborting on purpose after {} output frames",
                fault::ENV,
                self.output_frames
            );
            strobe_diag::logger::flush(Duration::from_secs(2));
            fault::crash();
        }
        if !self.make_current(surface) {
            return;
        }
        // A paused frame times nothing, so what the last frames measured is
        // read here too, or the GPU watch would see work that never ends.
        if !shown || self.pause.is_paused() {
            // Nothing is swapped, so nothing paces the CPU against the GPU:
            // read what has finished, and sit this frame out while the whole
            // timer ring is still waiting.
            if let Some(change) = self.stack.perf.poll(started) {
                self.scale_changed(&change);
            }
            if !shown && self.stack.perf.backlogged() {
                return;
            }
        }
        let measured = self.stats.begin(started);
        // A paused frame draws nothing to judge the scale by (D1342).
        if shown && !self.pause.is_paused() {
            // The interval since the last frame start, a CPU timestamp: not
            // quantised to the refresh, so the controller counts misses over
            // a window's span, where the jitter cancels (D314, D315).
            self.stack
                .perf
                .presented(self.stats.last_interval() * 1000.0, started);
        }
        self.perf_log.frame(
            started,
            self.stack.perf.budget_ms(),
            self.stack.perf.gpu_ms(),
            self.render_scale,
        );
        // The live feed's second (D567) is counted only while someone could
        // watch it.
        if self.lan.running() {
            self.perf_live.frame(
                started,
                self.stack.perf.budget_ms(),
                self.stack.perf.gpu_ms(),
                self.render_scale,
            );
        }
        if let Some(line) = self.perf_log.take_due(started) {
            log::info!("{line}");
        }
        self.publish_perf(started);
        let (dt, wall_dt) = if self.screenshot.is_some() {
            (SCREENSHOT_DT, SCREENSHOT_DT)
        } else {
            (measured, self.stats.last_interval())
        };
        if let Some(show) = self.stack.show.as_mut() {
            show.note_gap(wall_dt);
        }
        let window = [size.width as i32, size.height as i32];
        // A resize would clear the picture a paused scene stands on.
        if !self.pause.is_paused() {
            self.settle_resize([size.width, size.height], started);
        }
        self.drain_remote(started);
        self.drain_lan(started);
        self.projectors.maintain(started);

        let gl = self.stack.gfx.gl().clone();
        let mut change = None;
        let mut show_ready = self
            .stack
            .show
            .as_ref()
            .is_some_and(|show| show.phase() == Phase::Ready);
        if show_ready && self.ready_frames.is_none() {
            // The first cue is about to draw at full size. It does not
            // start while what was prepared just before it is still in the
            // GPU's queue: each frame polls (flushing) until the scenes are
            // settled, for at most `SETTLE_HOLD`, so a hang in this draw is
            // not shared out among scenes that were done long ago (D1125).
            let since = *self.settle_since.get_or_insert(started);
            self.settle_preparation(surface, false);
            let waited = started.saturating_duration_since(since);
            if self.prep_fences.is_empty() {
                log::debug!(
                    "the first cue starts: what was prepared before it settled in {} ms",
                    waited.as_millis()
                );
            } else if waited < SETTLE_HOLD {
                show_ready = false;
                if waited >= SETTLE_WARN && !self.settle_warned {
                    self.settle_warned = true;
                    // Remembered from here: what the fences say after a
                    // reset is not evidence (D1125).
                    self.preparing.latch_stuck();
                    let first = self.prep_fences.first().map_or("?", |(n, _)| n.as_str());
                    log::warn!(
                        "the GPU has not finished {first}'s 1x1 prime after {} ms, and the scenes behind it wait: the first cue is held until it does or the context is reset",
                        waited.as_millis()
                    );
                }
            } else {
                let names: Vec<&str> = self.prep_fences.iter().map(|(n, _)| n.as_str()).collect();
                log::warn!(
                    "the first cue starts with {} scene(s) still in the GPU's queue after {} ms ({}); a loss from here counts for the playing scene as well",
                    names.len(),
                    waited.as_millis(),
                    names.join(", ")
                );
            }
            if show_ready {
                self.settle_since = None;
                self.ready_frames = Some(self.output_frames);
            }
        } else if !self.prep_fences.is_empty() {
            self.settle_preparation(surface, false);
        }
        let begun = show_ready || self.stack.session.is_some();
        // Before anything is drawn: a playlist, a change or a mix since the
        // last frame ends a pause (D1342).
        if self.pause.is_paused()
            && let Err(why) = pause::refusal(self.pause_situation())
        {
            self.resume(why);
        }
        let advance = self.pause.frame_dt(dt);
        let timed = begun && !self.pause.is_paused();
        if timed {
            // The GPU timer brackets everything this frame renders: the live
            // scene, a playlist's outgoing and warming scenes, the mix, and
            // when the output is shown the blit to it. Its result arrives a
            // frame or two later. The budget is the same either way.
            self.stack.perf.begin();
        }
        // The live scene's meta reactivity and audio speed scale the
        // analyser (D184). Only the live session's: a playlist advances
        // two or three scenes a frame, and the analyser has one gain.
        if let Some(session) = self.stack.session.as_ref() {
            let meta = MetaValues::read(&session.meta);
            self.audio.set_meta_gains(meta.reactivity, meta.audio_speed);
        }
        // A stalled frame (a compile, a window drag) does not count as that
        // much listening, as the show's clock does not (D300).
        let heard_dt = if wall_dt.is_finite() && wall_dt > 0.0 {
            wall_dt.min(show::run::MAX_WALL_STEP)
        } else {
            dt
        };
        // One run clock for the synthetic track, whatever the scenes'
        // own clocks do (D701).
        self.audio.advance(heard_dt);
        self.audio.follow_midi_clock(self.remote.midi_clock_bpm());
        self.audio.sync_beat(self.remote.midi_clock_sync());
        self.audio.follow_midi_beat(self.remote.midi_clock_beat());
        let new_song = self.song.step(heard_dt, &mut self.audio);
        self.audio.listen(heard_dt, new_song);
        if new_song {
            if self.stack.show.is_some() {
                self.run_show(Show::song_changed);
            } else if let Some(session) = self.stack.session.as_mut()
                && advance.is_some()
            {
                session.song_change();
            }
        }
        self.watch_for_report(dt);
        if show_ready {
            if let Some(report) = self.run_show(|show, env| show.frame(env, dt, wall_dt)) {
                self.apply_show_report(report);
            }
            // A cue's scene that the precompile had not reached was compiled
            // just now: it is the scene in preparation if the context is lost
            // (D1113).
            let loaded = self
                .stack
                .show
                .as_mut()
                .map(Show::take_on_demand)
                .unwrap_or_default();
            for name in loaded {
                self.prep_begin(Job::Load, &name);
                self.prep_end(Job::Load, &name);
            }
            self.poll_playlist_file(dt);
            self.autosave_playlist(dt);
            self.sync_playing(started);
            self.save_targets(dt);
        } else if let Some(session) = self.stack.session.as_mut()
            && let Some(dt) = advance
        {
            let render = session.player.render_size();
            let mouse = self.mouse.uniforms([size.width, size.height], render);
            session.advance(dt, &mut self.audio, mouse, self.local_date.now());
        }
        if self.stack.hand_fade.is_some() {
            self.step_hand_fade(dt, [size.width, size.height]);
        }
        self.step_deck(dt);
        let seconds = self.blackout_once.unwrap_or(self.ui_state.blackout_seconds);
        self.blackout_ramp.step(self.blackout, heard_dt, seconds);
        if (self.blackout && self.blackout_ramp.is_dark())
            || (!self.blackout && !self.blackout_ramp.is_dimmed())
        {
            self.blackout_once = None;
        }
        let composited = self.composited();
        self.posted = self.apply_post(composited);
        self.draw_test_card();
        self.fade_drawn = self.blackout_ramp.is_dimmed()
            && !self.blackout_ramp.is_dark()
            && self.render_fade(composited);
        self.share_picture(composited);
        self.preview_picture(composited);
        self.desktop_preview_picture(composited);
        let carded = self.test_card_since.is_some() && self.stack.test_card.is_some();
        if self.stack.session.is_some() || composited || carded {
            if shown {
                gl.plain_state();
                if self.blackout_ramp.is_dark() {
                    // The scene keeps rendering (its clock runs, the
                    // preview shows it); only what the projector gets
                    // goes dark.
                    gl.bind_framebuffer(None);
                    gl.viewport(window[0], window[1]);
                    gl.clear([0.0, 0.0, 0.0, 1.0]);
                } else if self.fade_drawn {
                    // Fading toward black or back: the dimmed frame.
                    self.stack.fade_post.present(window);
                } else if let Some(card) = self.stack.test_card.as_ref().filter(|_| carded) {
                    card.present(window);
                } else if self.posted {
                    self.stack.post.present(window);
                } else if composited {
                    mixed!(self.stack).present(window);
                } else if let Some(session) = self.stack.session.as_ref() {
                    session.player.present(window);
                }
            }
        } else if shown {
            gl.plain_state();
            gl.bind_framebuffer(None);
            gl.viewport(window[0], window[1]);
            gl.clear([0.0, 0.0, 0.0, 1.0]);
        }
        if begun {
            if timed {
                change = self.stack.perf.end(started);
            }
            self.step_pulse(started);
        }
        if let Some(change) = change {
            self.scale_changed(&change);
        }
        self.note_on_air();
        self.output_frames += 1;
        context::note_frame(self.output_frames);
        let shot_frames = self.shot_frames();
        if let Some(shot) = self.screenshot.as_mut()
            && let Some(frames) = shot_frames
            && shot.output_due(frames)
        {
            // A shown output is read from its own back buffer, so the run
            // checks what the projector gets. A hidden one has no defined
            // back buffer; the scene's output texture is read instead.
            let saved = if shown {
                let pixels = gl.read_default_rgba8(window[0], window[1]);
                shot.save(Target::Output, [size.width, size.height], pixels)
            } else if self.posted {
                let [w, h] = self.stack.post.size();
                let pixels = self.stack.post.read_output();
                shot.save_top_down(Target::Output, [w as u32, h as u32], pixels)
            } else if composited {
                let [w, h] = mixed!(self.stack).size();
                let pixels = mixed!(self.stack).read_output();
                shot.save_top_down(Target::Output, [w as u32, h as u32], pixels)
            } else if let Some(session) = self.stack.session.as_ref() {
                let [w, h] = session.player.render_size();
                let pixels = session.player.read_output();
                shot.save_top_down(Target::Output, [w as u32, h as u32], pixels)
            } else {
                let black = vec![0_u8; (size.width as usize) * (size.height as usize) * 4];
                shot.save_top_down(Target::Output, [size.width, size.height], black)
            };
            match saved {
                Ok(path) => log::info!("wrote {}", path.display()),
                Err(e) => self.failure = Some(e),
            }
        }
        self.stats.finish(started.elapsed());
        // After the frame's timing: the headset's wait is not the frame's cost.
        #[cfg(feature = "vr")]
        self.vr_frame(composited);
        if self.check_reset(started, surface) {
            return;
        }
        if shown {
            self.present(Surface::Output, started);
            // Covered, not `control_unseen`: a window the loop drives because
            // Windows withholds its paints still makes the shared context
            // current twice a second, and on a machine where the wait is
            // engaged that switch would otherwise take the flip's wait back
            // and cost the show a frame each time (D221, D290).
            if self.swap_policy.finish_now(self.control_covered) {
                self.stack.gfx.gl().finish();
            }
        }
    }

    /// Draws the projector test card (M-11) at the output's size while it is
    /// on, making its program the first time. A card that will not build is
    /// reported once and switched off, and the show carries on.
    fn draw_test_card(&mut self) {
        let Some(since) = self.test_card_since else {
            return;
        };
        let size = self
            .stack
            .session
            .as_ref()
            .map_or([1280, 720], |session| session.player.render_size());
        let seconds = since.elapsed().as_secs_f32();
        let stack = &mut self.stack;
        let result = match stack.test_card.as_mut() {
            Some(card) => card.render(size, seconds),
            None => TestCard::new(stack.gfx.gl(), stack.gfx.caps(), size).and_then(|mut card| {
                let drawn = card.render(size, seconds);
                stack.test_card = Some(card);
                drawn
            }),
        };
        if let Err(error) = result {
            log::warn!("the test card could not be drawn: {error}");
            self.test_card_since = None;
            self.say(Tone::Warning, format!("The test card failed: {error}"));
        }
    }

    /// Runs the output post stage on the frame this tick produced (the
    /// compositor's mix while `composited`, else the live scene's output),
    /// reading the live session's meta controls. Returns whether it drew:
    /// at neutral it does nothing and the frame is used as it stands (D180).
    /// While one scene gives way to another the palettes are mixed as the
    /// pictures are (D1345).
    fn apply_post(&mut self, composited: bool) -> bool {
        let change = match (&self.stack.show, &self.stack.hand_fade) {
            (Some(show), _) => show.crossing(),
            (None, Some(fade)) if fade.drawn => {
                let progress = fade::progress(fade.elapsed, fade.seconds);
                Some((fade.number, fade::share(fade.blend, progress)))
            }
            (None, _) => None,
        };
        // The staged scene mixed in by the fader brings its own palette.
        // Laid over as a layer it does not: the frame is still the live
        // scene's (D1325).
        let staged = (self.deck_drawn && self.ui_state.deck_mode.layer().is_none())
            .then_some(self.stack.preview.as_mut())
            .flatten()
            .map(|staged| {
                staged.palette.resolve(self.palettes.library());
                let blend = crate::deck::blend(self.ui_state.manual_change);
                (&staged.palette, fade::share(blend, self.deck.mix()))
            });
        let Some(session) = self.stack.session.as_mut() else {
            return false;
        };
        if let Some(missing) = session.palette.resolve(self.palettes.library()) {
            log::warn!("there is no palette called \"{missing}\": the output is drawn without one");
        }
        let values = session.meta_values();
        // Colours being changed in the picker are seen on the output (D1347).
        let values = match self.palettes.tried() {
            Some(ramp) => values.with_palette(Some(ramp)),
            None => values,
        };
        let mut drawn = self.crossing.step(change, values.drawn_palette());
        if let Some((staged, share)) = staged {
            let ramp = staged.ramp_after(&session.palette);
            let to = values.with_palette(ramp).drawn_palette();
            drawn = palette::blend(drawn, to, share);
        }
        let values = values.with_drawn_palette(drawn);
        if values.post_is_neutral() {
            return false;
        }
        let source = if composited {
            mixed!(self.stack).output_texture()
        } else {
            session.player.output_texture()
        };
        match self.stack.post.apply(source, &values) {
            Ok(drew) => drew,
            Err(error) => {
                if !self.post_failed {
                    self.post_failed = true;
                    log::warn!("output post stage failed, showing the frame as drawn: {error}");
                }
                false
            }
        }
    }

    /// Takes the phone's preview of the output (D765) while one watches:
    /// the picture the senders get, meta controls included. With nothing
    /// playing there is nothing to show, and the feed keeps its last frame.
    fn preview_picture(&mut self, composited: bool) {
        let wanted = self.lan.preview_wanted();
        if !wanted {
            self.preview_feed.stop();
            return;
        }
        let stack = &self.stack;
        let texture = if self.posted {
            Some(stack.post.output_texture())
        } else if composited {
            Some(mixed!(stack).output_texture())
        } else {
            stack.session.as_ref().map(|s| s.player.output_texture())
        };
        let Some(texture) = texture else {
            return;
        };
        self.preview_feed.frame(
            stack.gfx.gl(),
            texture,
            self.lan.preview_sink(),
            wanted,
            Instant::now(),
        );
    }

    /// Takes a desktop controller's preview of the output (D878) while it
    /// wants one: the same picture the phone's preview gets, smaller and
    /// faster, read back without a stall and encoded on a worker. With no
    /// controller asking nothing here does anything, and the feed's GL
    /// objects and thread are let go.
    fn desktop_preview_picture(&mut self, composited: bool) {
        let Some(desktop) = self
            .lan
            .desktop()
            .filter(|desktop| desktop.preview_wanted())
        else {
            self.desktop_preview.stop();
            return;
        };
        let stack = &self.stack;
        let texture = if self.posted {
            Some(stack.post.output_texture())
        } else if composited {
            Some(mixed!(stack).output_texture())
        } else {
            stack.session.as_ref().map(|s| s.player.output_texture())
        };
        let Some(texture) = texture else {
            return;
        };
        self.desktop_preview
            .frame_for_desktop(stack.gfx.gl(), texture, &desktop, Instant::now());
    }

    /// Hands this frame's finished picture to the senders that are on
    /// (D573): the post stage's output when it ran, else the compositor's
    /// mix, else the scene's output, the same choice a hidden window's
    /// screenshot makes, and black while the show is blacked out. The clean
    /// feed gets the picture before the post stage (D574).
    fn share_picture(&mut self, composited: bool) {
        // The sound for the NDI senders that carry it goes first: with none
        // that does, this is one loop over the senders and the tap is off.
        if self.share.sound(self.audio.hearing()) {
            self.copy_sharing_lines();
        }
        let stack = &mut self.stack;
        if !self.share.active() {
            // A sender switched off while it opened is let go of here.
            self.share.discard_arrivals();
            return;
        }
        // With nothing playing, both senders go out black at the post
        // stage's size (its texture is only sized from, never read), so a
        // receiver that connects first shows black rather than nothing.
        let idle = !composited && stack.session.is_none();
        let clean = if composited {
            mixed!(stack).output_texture()
        } else if let Some(session) = stack.session.as_ref() {
            session.player.output_texture()
        } else {
            stack.post.output_texture()
        };
        let carded = self.test_card_since.is_some();
        let card = stack.test_card.as_ref().filter(|_| carded);
        // While the blackout fades, Spout and NDI get the same dimmed
        // picture as the window, the test card included (U-18).
        let show = if self.fade_drawn && !idle {
            stack.fade_post.output_texture()
        } else if let Some(card) = card {
            // The card goes over the final picture, to the window and the
            // senders; the clean feed keeps the scene (M-11).
            card.output_texture()
        } else if self.posted && !idle {
            stack.post.output_texture()
        } else {
            clean
        };
        let pictures = crate::output::Pictures {
            show,
            clean,
            black: self.blackout_ramp.is_dark() || (idle && card.is_none()),
            clean_black: idle,
        };
        let changed = self.share.frame(
            &mut stack.share,
            stack.gfx.gl(),
            stack.gfx.caps(),
            pictures,
            Instant::now(),
        );
        if changed {
            self.copy_sharing_lines();
        }
    }

    /// Draws this frame's picture in the headset when `--vr` asked for it
    /// (D760): the same picture the senders get, black while the show is
    /// blacked out or nothing plays. While the headset paces the loop the
    /// output window's vsync is off, so two clocks do not block one frame.
    /// Whether a headset paces the frame loop (D760).
    #[cfg(feature = "vr")]
    fn vr_paces(&self) -> bool {
        self.vr.as_ref().is_some_and(crate::vr::Vr::paces)
    }

    /// Whether a headset paces the frame loop: never, in a build without VR.
    #[cfg(not(feature = "vr"))]
    fn vr_paces(&self) -> bool {
        false
    }

    #[cfg(feature = "vr")]
    fn vr_frame(&mut self, composited: bool) {
        let Some(vr) = self.vr.as_mut() else {
            return;
        };
        let stack = &mut self.stack;
        let idle = !composited && stack.session.is_none();
        let picture = if self.posted && !idle {
            stack.post.output_texture()
        } else if composited {
            mixed!(stack).output_texture()
        } else if let Some(session) = stack.session.as_ref() {
            session.player.output_texture()
        } else {
            stack.post.output_texture()
        };
        // Immersive mode draws the live scene per eye, but not a transition's
        // mix of two (D761).
        let live = stack
            .session
            .as_ref()
            // Paused, the headset gets the frozen picture: the eyes would
            // be drawn again with the sound of now (D1342).
            .filter(|_| !composited && !self.pause.is_paused() && vr.immersive());
        // The eyes get the output's look too: master, colour, mirrors.
        let meta = live.map(Session::meta_values);
        let changed = vr.frame(
            &mut stack.vr,
            stack.gfx.gl(),
            stack.gfx.caps(),
            crate::vr::Picture {
                flat: picture,
                black: self.blackout || idle,
                live,
                meta,
            },
            &mut self.audio,
            Instant::now(),
        );
        if changed {
            let paced = vr.paces();
            // Off while the headset paces; afterwards, back to what the
            // context had, which is off where the driver refused it.
            let vsync = if paced {
                vr.remember_vsync(stack.perf.vsync());
                false
            } else {
                vr.take_vsync().unwrap_or(true)
            };
            log::info!(
                "VR: the headset {} the frame loop; output vsync {}",
                if paced { "paces" } else { "no longer paces" },
                if vsync { "on" } else { "off" }
            );
            if let Err(error) = stack.gfx.set_vsync(&stack.output, vsync) {
                log::warn!("output vsync: {error}");
            }
            stack.perf.set_vsync(vsync);
        }
        // Settings turned VR off and the session is closed: let go.
        if vr.stopped() {
            self.vr = None;
            self.sync_vr_status();
            return;
        }
        // The controllers steer the playing scene (D762). A scene step goes
        // through the same action as the transport's buttons.
        let step = vr.steer(
            &mut stack.vr,
            stack.gfx.gl(),
            stack.session.as_mut(),
            Instant::now(),
        );
        self.sync_vr_status();
        if let Some(delta) = step {
            let mut actions = vec![if delta > 0 {
                Action::NextScene
            } else {
                Action::PrevScene
            }];
            self.apply(&mut actions);
        }
    }

    /// Puts the VR choice Settings just changed to work: starts VR when it
    /// was off, changes the surface, its placement or the eye scale of one
    /// that runs, or ends it, all at once (M-08). The headset itself is
    /// opened, and closed, by the next frame, on the render thread.
    #[cfg(feature = "vr")]
    fn apply_vr(&mut self) {
        let live = &self.ui_state.vr.live;
        match self.vr.as_mut() {
            Some(vr) => vr.apply(live),
            None => self.vr = crate::vr::Vr::from_live(live),
        }
        self.ui_state.vr.set_loader(crate::vr::loader());
        self.sync_vr_status();
    }

    /// No VR in this build: Settings offers none of it, so nothing asks.
    #[cfg(not(feature = "vr"))]
    fn apply_vr(&mut self) {}

    /// Tries the headset again, as Settings' button asks.
    #[cfg(feature = "vr")]
    fn retry_vr(&mut self) {
        if let Some(vr) = self.vr.as_mut() {
            vr.retry(&self.stack.vr);
        }
        self.ui_state.vr.set_loader(crate::vr::loader());
        self.sync_vr_status();
    }

    /// No VR in this build.
    #[cfg(not(feature = "vr"))]
    fn retry_vr(&mut self) {}

    /// Copies the headset's state to the Settings page when it changed.
    #[cfg(feature = "vr")]
    fn sync_vr_status(&mut self) {
        let ui = &mut self.ui_state.vr;
        match self.vr.as_ref() {
            Some(vr) if vr.revision() != ui.seen => {
                ui.status.clone_from(vr.status());
                ui.seen = vr.revision();
            }
            Some(_) => {}
            None if ui.seen != 0 => {
                ui.status = crate::vr_settings::VrStatus::default();
                ui.seen = 0;
            }
            None => {}
        }
    }

    /// Opens or closes senders after Settings or a flag changed one, and
    /// copies what they said to the Settings row. Allocates only on a change.
    fn apply_sharing(&mut self) {
        // A screenshot run shows the list and publishes nothing.
        let changed = if self.screenshot.is_some() {
            self.share
                .apply_idle(&self.ui_state.sharing.live, &mut self.stack.share)
        } else {
            self.share
                .apply(&self.ui_state.sharing.live, &mut self.stack.share)
        };
        if changed {
            self.copy_sharing_lines();
        }
    }

    /// Copies the senders' notes and status line to the Settings rows.
    fn copy_sharing_lines(&mut self) {
        self.ui_state.sharing.lines = self.share.lines().to_vec();
    }

    /// Adopts the adaptive controller's new scale and says why.
    fn scale_changed(&mut self, change: &perf::ScaleChange) {
        if let Some(futile) = change.futile {
            let next = match futile.lock_frames {
                Some(frames) => {
                    format!("not lowering it again for {frames} frames or until the scene changes")
                }
                None => "trying once more before holding it there".to_string(),
            };
            log::info!(
                "adaptive resolution: lowering the render scale {:.2} -> {:.2} cut GPU time only \
                 {:.1} -> {:.1} ms, so this scene's cost is not its resolution; back to {:.2}, \
                 {next} (D280)",
                futile.scale,
                futile.tried,
                futile.before_ms,
                futile.after_ms,
                change.to
            );
            self.render_scale = change.to;
            self.resize_now = true;
            return;
        }
        if let Some(late) = change.late_futile {
            log::info!(
                "adaptive resolution: lowering the render scale {:.2} -> {:.2} cut too few missed \
                 refreshes ({:.1}% of frames before, {:.1}% after), so the rest are not this \
                 scene's resolution; back to {:.2}, and missed refreshes lower it no further \
                 for {} frames (about {} s at 60 Hz) or until the scene changes (D315, D316, \
                 D318)",
                late.scale,
                late.tried,
                late.share_before * 100.0,
                late.share_after * 100.0,
                change.to,
                late.lock_frames,
                late.lock_frames / 60
            );
            self.render_scale = change.to;
            self.resize_now = true;
            return;
        }
        if let Some(missed) = change.missed {
            log::info!(
                "adaptive resolution: render scale {:.2} -> {:.2}: missed {} refreshes over the \
                 last {} frames ({:.1}% of frames, {:.1} ms cadence) with GPU {:.1} ms against a \
                 {:.1} ms budget (D314)",
                change.from,
                change.to,
                missed.late,
                missed.frames,
                missed.late as f32 * 100.0 / missed.frames.max(1) as f32,
                missed.cadence_ms,
                change.gpu_ms,
                change.budget_ms
            );
            self.render_scale = change.to;
            self.resize_now = true;
            return;
        }
        log::info!(
            "adaptive resolution: render scale {:.2} -> {:.2} (GPU {:.1} ms against a {:.1} ms budget)",
            change.from,
            change.to,
            change.gpu_ms,
            change.budget_ms
        );
        self.render_scale = change.to;
        self.resize_now = true;
    }

    /// One control-window frame. `unpainted` says the event loop ran it
    /// because Windows sent no paint (D290); everything in it, the egui
    /// pass, the desktop capture, the actions, runs the same either way.
    fn redraw_control(&mut self, unpainted: bool) {
        // So a stall in the control window's frame is not reported as
        // "housekeeping" (D1125).
        strobe_diag::stall::enter(strobe_diag::stall::Phase::ControlRedraw);
        let began = Instant::now();
        self.last_control_frame = began;
        if self.control_minimized() {
            // A paint for a minimised window: nothing to draw (D314).
            if self.screenshot.is_none() {
                self.control_chores(began);
            }
            return;
        }
        self.last_control_draw = began;
        let size = self.stack.control.window().inner_size();
        let current_began = Instant::now();
        if !self.make_current(Surface::Control) {
            return;
        }
        let make_current = current_began.elapsed();
        // A covered window redraws a few times a minute and its waits say
        // nothing about the windowed case the pacer is for (TORNADO T16).
        let change = if self.control_unseen() {
            PaceChange::None
        } else {
            self.control_pacer.observe(make_current)
        };
        match change {
            PaceChange::None => {}
            PaceChange::Slowed if self.swap_policy.on_slowed() => {
                log::info!(
                    "control window: making it current waits {:.1} ms for the output's swap; the output now waits for its own swap instead (D221)",
                    self.control_pacer.smoothed_ms()
                );
                self.control_pacer.reset();
            }
            PaceChange::Slowed => log::info!(
                "control window: making it current waits {:.1} ms for the output's vertical blank; redrawing at 10 Hz so the show keeps its frames",
                self.control_pacer.smoothed_ms()
            ),
            PaceChange::Resumed => log::info!(
                "control window: making it current is cheap again ({:.1} ms); back to 30 Hz",
                self.control_pacer.smoothed_ms()
            ),
        }
        let now = Instant::now();
        self.console.refresh();
        let mut desktop_events = std::mem::take(&mut self.desktop_events);
        self.stack.ui.set_desktop_bridge(self.lan.desktop());
        if let Some(desktop) = self.lan.desktop() {
            desktop.drain(&mut desktop_events);
        }
        if !self.lan.desktop_enabled && self.desktop_input.held() {
            desktop_events.push(strobe_remote::desktop::Input::Reset {});
        }
        // A controller taking paint frames (D870) gets textures it can load.
        self.stack.ui.set_remote_painting(
            self.lan
                .desktop()
                .is_some_and(|desktop| desktop.paint_generation().is_some()),
        );
        if !desktop_events.is_empty() {
            let scale = self.stack.ui.pixels_per_point().max(f32::EPSILON);
            self.desktop_input.translate(
                &desktop_events,
                egui::vec2(size.width as f32 / scale, size.height as f32 / scale),
                self.stack.ui.desktop_events(),
            );
        }
        desktop_events.clear();
        self.desktop_events = desktop_events;
        self.audio.refresh_status(now);
        // Sleep and the screen saver wait while the show is up (D556).
        let fullscreen = self.stack.output.window().fullscreen().is_some();
        self.keep_awake(fullscreen, now);
        self.pointer
            .follow(self.stack.output.window(), fullscreen, Instant::now());
        // The offer to copy from an older version stays until it is answered.
        if self.notice.as_ref().is_some_and(|n| {
            now.duration_since(n.since).as_secs() >= NOTICE_SECONDS && !offers_carry_over(n)
        }) {
            self.notice = None;
        }
        self.poll_carry_over();
        // A load asked for last frame is shown as "preparing" in this one
        // and runs after it is painted, because it blocks.
        let loading = self
            .pending_load
            .take()
            .and_then(|dir| self.library_index_of(&dir));
        let preparing = self.pending_preview.take();

        self.advance_preview(now);
        let composited = self.composited();
        // Another Strobe controls this one (D514): the preview, the one part
        // of the window that changes every frame, would be most of every
        // picture sent and is not wanted there; the output shows the show.
        // A controller that draws the UI as data and asked for it (D878) is
        // sent a small picture of the output instead, and the preview stays
        // in this window, where the controller says it sits.
        let preview_wanted = self
            .lan
            .desktop()
            .is_some_and(|desktop| desktop.preview_wanted());
        let preview_paused = self.lan.desktop_controlled() && !preview_wanted;
        let preview = if preview_paused {
            None
        } else if self.posted {
            // The meta controls change the picture, so the preview shows
            // what the output shows.
            let texture = self.stack.post.output_texture();
            Some(Preview {
                texture: self.stack.ui.preview_texture(texture.raw()),
                aspect: texture.width() as f32 / texture.height().max(1) as f32,
                size: [texture.width(), texture.height()],
            })
        } else if composited {
            // The mixed frame of a running transition.
            let texture = mixed!(self.stack).output_texture();
            Some(Preview {
                texture: self.stack.ui.preview_texture(texture.raw()),
                aspect: texture.width() as f32 / texture.height().max(1) as f32,
                size: [texture.width(), texture.height()],
            })
        } else {
            self.stack.session.as_ref().map(|session| {
                let texture = session.player.output_texture();
                Preview {
                    texture: self.stack.ui.preview_texture(texture.raw()),
                    aspect: texture.width() as f32 / texture.height().max(1) as f32,
                    size: [texture.width(), texture.height()],
                }
            })
        };
        let preview_slot = preview
            .as_ref()
            .filter(|_| preview_wanted)
            .map(|preview| preview.texture);
        let deck_panel = self.deck_panel();
        let scene_preview_image = match (self.stack.preview.as_ref(), self.preview_index) {
            (Some(session), Some(index)) => {
                let texture = session.player.output_texture();
                Some((
                    index,
                    Preview {
                        texture: self.stack.ui.preview_texture(texture.raw()),
                        aspect: texture.width() as f32 / texture.height().max(1) as f32,
                        size: [texture.width(), texture.height()],
                    },
                ))
            }
            _ => None,
        };
        // An Editor shown with nothing in it opens the scene on screen.
        if self.editor_doc.is_none()
            && self.ui_state.panes.is_open(Pane::Editor)
            && let Some(dir) = self.stack.session.as_ref().map(|s| s.dir.clone())
            && self.editor_auto.as_ref() != Some(&dir)
        {
            self.editor_auto = Some(dir);
            self.edit_scene(None, false);
        }
        let next = self.step_target(1);
        let lan_view = self.lan.view();
        let projector_view = self.projectors.view();
        let scanning = !self.desktop_controller.active()
            && self.ui_state.panes.shown_in(crate::workspace::Dock::Main)
                == Some(crate::workspace::Pane::Settings)
            && self.ui_state.settings.page == crate::ui::settings::SettingsPage::Remote;
        self.lan_scan.update(scanning, Instant::now());
        if let Some((purpose, path)) = self.picker.poll() {
            self.picked(purpose, &path);
        }
        let playing_dir = self.stack.session.as_ref().map(|s| s.dir.clone());
        let editor_read_only = self.editor_read_only();
        let authored = self.stack.session.as_ref().is_some_and(|session| {
            session
                .controls
                .defs()
                .iter()
                .any(strobe_autocontrol::is_authored)
        });
        let cue_media = self
            .stack
            .show
            .as_ref()
            .is_some_and(Show::live_cue_has_media);
        let chosen_media = self.media_override.is_some();
        // Before the session is borrowed for the panels below.
        let imported_playing = match (
            self.stack.session.as_ref(),
            self.import_state.last.as_deref(),
        ) {
            (Some(session), Some(last)) => {
                self.imported_playing.same(&session.dir, last, same_folder)
            }
            (None, _) | (_, None) => false,
        };
        // Opens or closes a sender when Settings or a flag changed one.
        self.apply_sharing();
        let imported = self.imported_entry();
        let scene_transitions = self
            .stack
            .session
            .as_ref()
            .is_some_and(Session::has_transitions);
        let back = self
            .undo_load
            .as_ref()
            .and_then(|back| self.library_index_of(&back.dir));
        // The reactions accepted for this scene, now that it plays.
        if let Some(accepted) = &self.generate_accepted
            && let Some(session) = self.stack.session.as_mut()
            && session.dir == accepted.dir
            && accepted.apply(&mut session.controls)
        {
            self.generate_accepted = None;
        }
        let can_pause = pause::refusal(self.pause_situation()).is_ok();
        let (
            scene_title,
            controls,
            meta,
            chosen_palette,
            script,
            scene_time,
            presets,
            active_preset,
            scene_name,
            media,
        ) = match self.stack.session.as_mut() {
            Some(session) => {
                let time = session.time();
                let parts = session.panel_parts();
                let media = media_panel(parts.player, cue_media, chosen_media);
                (
                    parts.title,
                    Some(parts.controls),
                    Some(parts.meta),
                    parts.palette,
                    parts.script,
                    time,
                    parts.presets,
                    parts.active_preset,
                    Some(parts.name),
                    Some(media),
                )
            }
            None => ("", None, None, None, None, 0.0, &[][..], None, None, None),
        };
        let entries = &self.library.entries;
        let name_of =
            |index: Option<usize>| index.and_then(|i| entries.get(i)).map(|e| e.name.as_str());
        // "Preparing" stays up while the driver compiles (D555).
        let in_flight = self.loading.as_ref().map(|loading| loading.index);
        let loading_name = name_of(loading.or(in_flight).or(preparing));
        let playing_name = name_of(self.playing);
        let transport = match self.stack.show.as_ref() {
            Some(show) => show_transport(show, playing_name, scene_time, self.blackout),
            None => TransportPanel {
                now: playing_name,
                next: name_of(next).filter(|_| next != self.playing),
                next_note: None,
                cue: None,
                scene_time,
                blackout: self.blackout,
                paused: self.pause.is_paused(),
                can_pause,
                can_step: next.is_some() && next != self.playing,
                back: name_of(back),
                browsed: self.ui_state.browser.is_narrowed(),
            },
        };
        let kept = playing_name;
        if self.ui_state.take_theme_change() {
            self.stack
                .ui
                .apply_theme(self.ui_state.palette(), self.ui_state.density());
            self.stack
                .ui
                .set_tooltip_delay(self.ui_state.interface.tooltips.delay());
        }
        // A controller drawing the controls itself is told where this pass
        // put their rows, to draw its own copies over them (D515).
        let note_rows = self
            .lan
            .desktop()
            .is_some_and(|desktop| desktop.controls_wanted());
        // Set again by the picker if its list is drawn.
        self.palettes.on_screen = false;
        let mut model = Model {
            ui: &mut self.ui_state,
            library: &self.library,
            health: &self.health,
            library_rev: self.library_rev,
            thumbnails: self.thumbnails.progress(),
            scan_error: self.scan_error.as_deref(),
            playing: self.playing,
            scene_title,
            scene_transitions,
            controls,
            staged_controls: staged_controls_of(
                self.controls_staged,
                self.stack.preview.as_mut(),
                self.preview_index,
                &self.library.entries,
            ),
            media,
            meta,
            palettes: &mut self.palettes,
            palette: chosen_palette,
            preview,
            preview_paused,
            remote_controlled: self.lan.desktop_controlled(),
            scene_preview: scene_preview_image.and_then(|(index, image)| {
                name_of(Some(index)).map(|name| ScenePreview { index, name, image })
            }),
            deck: deck_panel,
            loading: loading_name,
            failure: self.load_failure.as_ref().map(|f| FailurePanel {
                scene: &f.scene,
                summary: &f.summary,
                kept,
            }),
            recoveries: &self.recoveries,
            warnings: crate::ui::model::WarningsPanel {
                unseen: self.warnings.unseen(),
                latest: self.warnings.latest(),
            },
            notice: self.notice.as_ref().map(|n| NoticePanel {
                tone: n.tone,
                text: &n.text,
                offer: n
                    .offer
                    .as_ref()
                    .map(|(label, action)| Offer { label, action }),
            }),
            drop_hint: self.drop_hint.as_deref(),
            transport,
            console: &self.console,
            stats: &self.stats,
            render_scale: &mut self.scale_edit,
            monitors: &self.monitor_labels,
            output_monitor: self.output_monitor.index(),
            output_visible: self.output_visible && !self.out_window.minimised(),
            output_minimised: self.output_visible && self.out_window.minimised(),
            fullscreen: self.stack.output.window().fullscreen().is_some(),
            maximized: self.stack.control.window().is_maximized(),
            gl_summary: &self.gl_summary,
            audio: self.audio.panel(),
            script,
            perf: PerfPanel {
                adaptive: self.stack.perf.enabled(),
                has_timer: self.stack.perf.has_timer(),
                gpu_ms: self.stack.perf.gpu_ms(),
                budget_ms: self.stack.perf.budget_ms(),
                scale: self.render_scale,
                display: self.display.reading(),
            },
            picking: self.picker.busy(),
            import: ImportPanel {
                text: &mut self.import_state.text,
                status: &self.import_state.status,
                replace_title: self
                    .import_state
                    .prompt
                    .as_ref()
                    .map(|prompt| prompt.title.as_str()),
                busy: self.import_state.in_flight > 0,
                drop_hover: self.import_state.drop_hover,
                imported_playing,
                imported,
                generating: self.generate_job.is_some(),
                results: &self.import_state.results,
                listener: ListenerPanel {
                    enabled: self.listener.is_some(),
                    state: &self.listener_note,
                    failed: self.listener_failed,
                    token: self.import_token.as_ref().map(Token::expose),
                },
            },
            playlist: PlaylistPanel {
                ui: &mut self.playlist_ui,
                show: self.stack.show.as_ref(),
            },
            remote: RemotePanel {
                ui: &mut self.map_ui,
                remote: &mut self.remote,
                presets,
                active_preset,
                scene_name,
                bindings: &self.bindings,
            },
            generate: GeneratePanel {
                running: self
                    .generate_job
                    .as_ref()
                    .map(|job| (job.scene.as_str(), job.elapsed().as_secs_f32())),
                outcome: self.generate_outcome.as_ref(),
                authored,
                read_only: self.generate_read_only,
            },
            editor: EditorPanel {
                doc: self.editor_doc.as_mut(),
                playing_dir: playing_dir.as_deref(),
                read_only: editor_read_only,
            },
            lan: LanPanel {
                desktop_enabled: self.lan.desktop_enabled,
                controller: &mut self.desktop_controller,
                view: &lan_view,
                address: &mut self.lan.address,
                port: &mut self.lan.port,
                found: &self.lan_scan.found,
            },
            projectors: crate::ui::model::ProjectorPanel {
                view: &projector_view,
                form: &mut self.projectors.form,
            },
        };
        let mut actions = std::mem::take(&mut self.actions);
        // Actions queued before this pass (keys, MIDI) are not the remote's.
        let queued = actions.len();
        let window = self.stack.control.window();
        let shell_state = &mut self.shell;
        let ui_started = Instant::now();
        let mut drawn = Vec::new();
        let mut screen = egui::Rect::NOTHING;
        self.stack.ui.run(window, |ui| {
            crate::remote_controls::note_rows(ui.ctx(), note_rows);
            if model.lan.controller.active() {
                model.lan.controller.show(ui, &mut actions);
            } else {
                shell::show(ui, shell_state, &mut model, &mut actions);
            }
            if note_rows {
                drawn = crate::remote_controls::drawn_rows(ui.ctx());
                screen = ui.ctx().content_rect();
            }
        });
        let ran = ui_started.elapsed();
        // Layout only: the paint that follows is the GL driver's (on
        // llvmpipe it is software rasterisation and dwarfs everything else,
        // so including it would make the number a measure of the CPU's
        // pixel throughput rather than of the UI).
        self.stats.record_ui(ran);
        let desktop = self.lan.desktop();
        let rows = if desktop.is_some() {
            let banks = self.stack.session.as_ref();
            self.controls_sync
                .layout(&drawn, banks.map(|s| (&s.controls, &s.meta)), screen)
        } else {
            strobe_remote::desktop::ControlLayout::default()
        };
        let painting = desktop
            .as_ref()
            .is_some_and(|desktop| desktop.paint_generation().is_some());
        let paint_began = Instant::now();
        let streamer = &mut self.desktop_paint;
        // The texture this pass draws the preview with goes to a controller
        // that asked for it as a slot in the drawing order, so what the host
        // draws over the preview is over it there too (D878).
        streamer.set_preview(preview_slot);
        streamer.set_cursor(self.stack.ui.cursor_icon());
        streamer.set_ime(self.stack.ui.ime_caret());
        let paint_rows = if painting {
            rows.clone()
        } else {
            Default::default()
        };
        self.stack
            .ui
            .paint_with(window, crate::ui::theme::clear_color(), |ctx, frame| {
                // Notes the textures always; encodes only for a controller
                // that asked (D870).
                streamer.offer(ctx, frame, desktop.as_ref(), paint_rows);
            });
        let paint = paint_began.elapsed();
        if let Some(desktop) = desktop.as_ref()
            && !painting
        {
            // Starts or collects an asynchronous readback; never waits.
            self.desktop_capture.frame(
                self.stack.gfx.gl(),
                now,
                desktop,
                [size.width, size.height],
                rows,
            );
        }
        if let Some(trouble) = self.stack.ui.clipboard_trouble() {
            self.say(Tone::Warning, trouble);
        }
        self.lan.keep_edits(&mut self.ui_state.lan);
        self.desktop_controller
            .keep_edits(&mut self.ui_state.remote);
        self.ui_state.tick(now);
        self.remote.persist(now);

        if let Some(shot) = self.screenshot.as_mut()
            && shot.control_due()
        {
            let pixels = self
                .stack
                .gfx
                .gl()
                .read_default_rgba8(size.width as i32, size.height as i32);
            match shot.save(Target::Control, [size.width, size.height], pixels) {
                Ok(path) => log::info!("wrote {}", path.display()),
                Err(e) => self.failure = Some(e),
            }
        }
        if let Some(snap) = self.snap.as_mut()
            && let Some(base) = snap.requested(now)
        {
            let pixels = self
                .stack
                .gfx
                .gl()
                .read_default_rgba8(size.width as i32, size.height as i32);
            match Screenshot::new(base, 0).save(Target::Control, [size.width, size.height], pixels)
            {
                Ok(path) => log::info!("wrote {}", path.display()),
                Err(e) => log::warn!("snapshot: {e}"),
            }
        }
        let swap_began = Instant::now();
        if presents_control(self.control_covered, unpainted) {
            self.present(Surface::Control, swap_began);
        }
        let times = ControlTimes {
            total: began.elapsed(),
            make_current,
            layout: ran,
            paint,
            swap: swap_began.elapsed(),
            unpainted,
        };
        self.perf_log.control(times);
        if self.lan.running() {
            self.perf_live.control(times);
        }
        if self
            .screenshot
            .as_ref()
            .is_some_and(Screenshot::control_capture_next)
            && let Some(query) = self.shot_load.take()
        {
            match self.library.find(&query) {
                Some(index) => self.request_load(index),
                None => log::warn!("--request-load: no scene matching \"{query}\""),
            }
        }
        if self.stack.ui.remote_pass() {
            self.refuse_remote(&mut actions, queued);
        }
        if self.rebuild.is_none() {
            self.apply(&mut actions);
            // A load the driver was compiling may be ready now (D555).
            self.poll_loading();
            self.poll_preview_loading();
            self.poll_preparation();
            // Now that "preparing" has been on screen, start the load. Where
            // the driver compiles in the background it finishes in a later
            // frame; elsewhere it is done here.
            if let Some(index) = loading {
                self.begin_load(index);
            }
            if let Some(index) = preparing {
                self.preview_load(index);
            }
            self.compile_show_step();
        }
        self.actions = actions;
    }

    /// Advances the browser's preview scene one control-window frame, if it
    /// has one. It renders into its own small targets and is painted by the
    /// control window only; it never touches the live scene or the output.
    fn advance_preview(&mut self, now: Instant) {
        // While it is on the output the frame loop advances it (U-32).
        if self.deck_sized {
            self.preview_clock = now;
            return;
        }
        let live = self.live_frame();
        let (gl, caps) = (self.stack.gfx.gl(), self.stack.gfx.caps());
        let Some(session) = self.stack.preview.as_mut() else {
            self.stack.preview_steps = None;
            return;
        };
        let steps = match self.stack.preview_steps.take() {
            Some((id, steps)) if id == session.id() => steps,
            Some(_) | None => Behind::new(gl, caps, &session.player),
        };
        let (_, steps) = self.stack.preview_steps.insert((session.id(), steps));
        // A literal pass draws at its full size however small the preview
        // is, so this too waits for the GPU and takes what the show leaves
        // (D1177). A preview that is too dear moves in fewer frames.
        if !steps.ready(now, live) {
            return;
        }
        let dt = now
            .duration_since(self.preview_clock)
            .as_secs_f32()
            .min(0.1);
        if !session.player.mid_frame() {
            self.preview_clock = now;
        }
        let perf = &self.stack.perf;
        let budget = behind::step_budget(live.is_some(), perf.budget_ms(), perf.gpu_ms());
        let (audio, date) = (&mut self.audio, self.local_date.now());
        steps.step(budget, live, |pacer| {
            session.advance_slices(dt, audio, strobe_gfx::Mouse::default(), date, pacer);
        });
        self.on_air
            .drawn(&session.name, session.time(), self.output_frames);
        if let Some(status) = self.faults.lose_while_previewing(&session.name) {
            log::warn!("{}: the context is lost in a preview", fault::ENV);
            self.realize_injected(status);
        }
    }
}

/// The staged scene's controls for the controls pane, while the deck
/// strip's toggle points it there (U-34, D976).
fn staged_controls_of<'a>(
    on: bool,
    staged: Option<&'a mut Session>,
    index: Option<usize>,
    entries: &'a [crate::library::Entry],
) -> Option<crate::ui::StagedControls<'a>> {
    if !on {
        return None;
    }
    let (session, index) = (staged?, index?);
    let name = entries.get(index).map_or("", |entry| entry.name.as_str());
    Some(crate::ui::StagedControls {
        index,
        name,
        bank: &mut session.controls,
    })
}

/// The actions the mapper's outputs ask for: commands, cues, fav slots and
/// presets, carried out by the same actions the buttons send. Drains
/// `outputs`.
fn output_actions(outputs: &mut Vec<Output>) -> Vec<Action> {
    let mut actions: Vec<Action> = Vec::with_capacity(outputs.len());
    for output in outputs.drain(..) {
        match output {
            Output::Command(id) => actions.push(Action::RunCommand(id)),
            Output::Cue(number) => {
                actions.push(Action::JumpToCue(number.saturating_sub(1) as usize));
            }
            Output::FavSlot(slot) => {
                actions.push(Action::RecallFav(usize::from(slot).saturating_sub(1)));
            }
            Output::Preset(name) => actions.push(Action::RecallPreset(name)),
            Output::Action(action) => actions.push(Action::ControlAction(action)),
            Output::DeckMix(position) => {
                actions.push(Action::DeckMix(f32::from(position) / f32::from(u16::MAX)));
            }
            Output::DeckMode(pick) => actions.push(Action::DeckModePick(pick)),
            Output::Window(edge, position) => {
                let edge = match edge {
                    strobe_io::WindowEdge::Low => strobe_audio::window::Edge::Low,
                    strobe_io::WindowEdge::High => strobe_audio::window::Edge::High,
                };
                let place = f32::from(position) / f32::from(u16::MAX);
                actions.push(Action::SetAudioWindowEdge(edge, place));
            }
        }
    }
    actions
}

/// What `STROBE_FINISH_AFTER_SWAP` asks for (D221). Logged unless unset.
fn finish_mode() -> FinishMode {
    const ENV: &str = "STROBE_FINISH_AFTER_SWAP";
    let value = std::env::var(ENV).ok();
    let mode = FinishMode::from_env(value.as_deref());
    match mode {
        FinishMode::On => log::info!("{ENV}=1: the output waits for each swap to complete"),
        FinishMode::Off => log::info!("{ENV}=0: the output never waits for its swap"),
        FinishMode::Auto => {}
    }
    mode
}

/// The Inspector's media row for `player` (D217). `cue_media` says the
/// playing cue names its own; `chosen` that the operator picked one.
fn media_panel(player: &strobe_gfx::ScenePlayer, cue_media: bool, chosen: bool) -> MediaPanel<'_> {
    let from = if player.media_is_scenes_own() {
        MediaFrom::Scene
    } else if cue_media {
        MediaFrom::Cue
    } else {
        MediaFrom::Chosen
    };
    MediaPanel {
        showing: player.media_request().map(|request| request.path.as_path()),
        from,
        loading: player.media_loading(),
        read: player.reads_media(),
        chosen,
    }
}

/// The transport strip's inputs when a playlist is loaded: the cue that is
/// playing, the cue a Next would go to, and the clock's times.
fn show_transport<'a>(
    show: &'a Show,
    playing_name: Option<&'a str>,
    scene_time: f32,
    blackout: bool,
) -> TransportPanel<'a> {
    let clock = show.clock();
    let ready = show.phase() == Phase::Ready;
    let current = clock.current().filter(|_| ready);
    let now = current
        .and_then(|index| show.cue_scene(index))
        .or(playing_name);
    let next = clock
        .peek_next()
        .filter(|_| ready)
        .and_then(|index| show.cue_scene(index));
    let section = |index: usize| {
        show.rows()
            .get(index)
            .map_or("", |row| row.section_name.as_str())
    };
    let waiting = show.waiting_for_anchor().map(|seconds| seconds as f32);
    let cue = if waiting.is_some() {
        Some(CueTransport {
            index: 0,
            total: show.rows().len(),
            section: section(0),
            elapsed: 0.0,
            remaining: None,
            held: false,
            recording: false,
            transition: None,
            waiting,
        })
    } else {
        current.map(|index| CueTransport {
            index,
            total: show.rows().len(),
            section: section(index),
            elapsed: clock.elapsed() as f32,
            remaining: clock.remaining().map(|seconds| seconds as f32),
            held: clock.is_held(),
            recording: show.moves().is_recording(),
            transition: clock.transition().map(|t| t.progress as f32),
            waiting: None,
        })
    };
    TransportPanel {
        now,
        next,
        next_note: clock
            .peek_next()
            .filter(|_| ready)
            .and_then(|index| show.cue_note(index)),
        cue,
        scene_time,
        blackout,
        paused: false,
        can_pause: false,
        can_step: ready,
        back: None,
        browsed: false,
    }
}

/// When the event loop wakes next if nothing happens: for the earlier of the
/// two windows' frames, and within a second whatever they say, so that
/// no state of theirs can put a show to sleep and [`Running::watch_gpu`]'s
/// clock runs on (D1170).
fn next_wake(now: Instant, output: Instant, control: Instant) -> Instant {
    /// Twice the slowest a covered control window redraws.
    const LONGEST_SLEEP: Duration = Duration::from_secs(1);
    output.min(control).min(now + LONGEST_SLEEP)
}

/// Whether the GPU still does what this context asks of it: a small draw read
/// back, twice before the answer is no. It waits for the GPU (D1170).
fn draws_land(gl: &strobe_gfx::gl::Gl) -> bool {
    (0..2).any(|_| strobe_gfx::gl::prime::run(gl).is_ok_and(|primed| primed.landed))
}

/// Time between scene frames while the output window is hidden: one refresh
/// period of the output's monitor (the adaptive budget), never faster than
/// the shown output's own cap.
fn hidden_period(budget_ms: f32) -> Duration {
    if !budget_ms.is_finite() || budget_ms <= 0.0 {
        return OUTPUT_PERIOD;
    }
    Duration::from_secs_f32(budget_ms / 1000.0).max(OUTPUT_PERIOD)
}

/// Whether `event` is the person acting on a window (or the window
/// changing under them), which a desktop viewer redraws for (D302).
fn is_input(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::CursorMoved { .. }
            | WindowEvent::CursorEntered { .. }
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::Ime(_)
            | WindowEvent::Touch(_)
            | WindowEvent::Focused(_)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. }
    )
}

/// Whether nobody can see the control window. `covered`: the fullscreen
/// output is over it. `starved`: Windows withholds its paints (D290), which
/// says only that the output is above it. `windowed`: the output is shown as
/// a window, so the controls beside it are in use (D1357).
fn control_unseen(covered: bool, starved: bool, windowed: bool) -> bool {
    covered || (starved && !windowed)
}

/// What decides how often the control window redraws.
#[derive(Debug, Clone, Copy)]
struct ControlFacts {
    /// Nobody can see it ([`control_unseen`]).
    unseen: bool,
    /// A desktop remote holds the lease on this window (D275).
    streaming: bool,
    /// It takes the window as drawing data (D870): no readback, so the
    /// window keeps its own rate even when nobody here can see it.
    painting: bool,
    /// Making it current waits for the output's swap (D221).
    slow: bool,
    /// It shows another Strobe's window (the desktop viewer, D275).
    viewing: bool,
}

/// The time between control-window redraws.
fn control_period(facts: ControlFacts) -> Duration {
    if facts.painting {
        // A slowed window (D221) still keeps the show's frames first.
        if facts.slow {
            crate::stats::SLOW_PERIOD
        } else {
            CONTROL_PERIOD
        }
    } else if facts.unseen {
        if facts.streaming {
            crate::desktop::STREAM_PERIOD
        } else {
            COVERED_PERIOD
        }
    } else if facts.viewing {
        VIEWER_PERIOD
    } else if facts.slow {
        crate::stats::SLOW_PERIOD
    } else {
        CONTROL_PERIOD
    }
}

/// A render size that could not be allocated, so the resize to it is tried
/// again every [`ResizeBackoff::RETRY`] instead of every settle period, and
/// reported once rather than several times a second.
#[derive(Debug, Default, Clone, Copy)]
struct ResizeBackoff {
    failed: Option<([i32; 2], Instant)>,
}

impl ResizeBackoff {
    /// How long a size that failed waits before it is tried again.
    const RETRY: Duration = Duration::from_secs(5);

    /// Whether a resize to `want` may be tried at `now`.
    fn allows(&self, want: [i32; 2], now: Instant) -> bool {
        match self.failed {
            Some((size, at)) if size == want => now.duration_since(at) >= Self::RETRY,
            Some(_) | None => true,
        }
    }

    /// Records that the resize to `want` failed at `now`. Returns whether
    /// this is the first failure at that size, which is worth reporting.
    fn failed(&mut self, want: [i32; 2], now: Instant) -> bool {
        let first = !matches!(self.failed, Some((size, _)) if size == want);
        self.failed = Some((want, now));
        first
    }

    /// A resize succeeded.
    fn succeeded(&mut self) {
        self.failed = None;
    }
}

/// The render size a show's mouse uniforms are mapped to: the live scene's
/// own, which a scene that pins its final pass keeps whatever it is asked
/// (D280), as the single-scene path does; the full render size when nothing
/// is live yet.
fn show_mouse_size(live: Option<[i32; 2]>, full: [i32; 2]) -> [i32; 2] {
    live.unwrap_or(full)
}

/// Where the windows are when a close request arrives.
#[derive(Debug, Clone, Copy)]
struct CloseFacts {
    /// It is for the output window.
    on_output: bool,
    /// The windows are about to be replaced.
    rebuilding: bool,
    /// The control window is minimised.
    control_minimized: bool,
    /// The output is shown fullscreen on the control window's monitor, so
    /// it is in front of the control window whatever focus says.
    output_fills_control_monitor: bool,
}

/// Turns on the on-disk program cache (G-14, D938) under the data folder's
/// `shader-cache`, unless `STROBE_NO_PROGRAM_CACHE` is set. A driver that
/// keeps no program binaries leaves it off. A damaged or refused file only
/// costs one compile from source.
fn enable_program_cache(gfx: &WindowedContext) {
    if std::env::var_os("STROBE_NO_PROGRAM_CACHE").is_some() {
        log::info!("program cache: off (STROBE_NO_PROGRAM_CACHE)");
        return;
    }
    let dir = strobe_diag::paths::base_dir().join("shader-cache");
    let dialect = format!("{:?}", gfx.caps().dialect);
    // The `+helper` tag on the keys means the link helper is in use (D1058),
    // so a run without it keeps the plain keys.
    let on = if link_helper_exe(gfx).is_some() {
        gfx.gl().enable_helper_program_cache(dir.clone(), &dialect)
    } else {
        gfx.gl().enable_program_cache(dir.clone(), &dialect)
    };
    if on {
        log::info!("program cache: {}", dir.display());
    } else {
        log::info!("program cache: this driver keeps no program binaries");
    }
}

/// The executable to start as the link helper, when this run uses one: not
/// on ANGLE with background compiles, where it only costs (D1178),
/// `STROBE_NO_LINK_HELPER` is not set and this process knows its own path. It decides the program cache's keys too
/// (D1058), so it must give the same answer when asked before the cache is
/// opened and after.
fn link_helper_exe(gfx: &WindowedContext) -> Option<PathBuf> {
    if gfx.gl().first_draw() == FirstDraw::Settles {
        return None;
    }
    if std::env::var_os("STROBE_NO_LINK_HELPER").is_some() {
        log::info!("link helper: off (STROBE_NO_LINK_HELPER)");
        return None;
    }
    match std::env::current_exe() {
        Ok(exe) => Some(exe),
        Err(error) => {
            log::warn!(
                "link helper: no executable to start ({error}); scenes link on the frame thread (G-15)"
            );
            None
        }
    }
}

/// Starts the link helper (G-15, D996) on a driver that keeps program
/// binaries: a child process of this executable that links scene programs on
/// a context of its own and stores their binaries in the program cache, so
/// the output and the control window keep drawing while a scene builds. On a
/// native driver that compiles in the background (D555) it prepares only the
/// library, and also makes each program's first draw, which is where such a
/// driver may finish it (D1178). None on ANGLE, which finishes by itself. A
/// cache that is off leaves nowhere to put the binaries.
/// The helper starts on its first job. `STROBE_NO_LINK_HELPER=1` turns it
/// off, and the binaries this context makes are stored as before.
fn start_link_helper(gfx: &WindowedContext) {
    let gl = gfx.gl();
    let Some(dir) = gl.program_cache_dir() else {
        if !gl.compiles_in_parallel() {
            log::info!(
                "link helper: off, because it hands its programs over through the program cache and that is off; scenes link on the frame thread (G-15)"
            );
        }
        return;
    };
    let Some(exe) = link_helper_exe(gfx) else {
        return;
    };
    let backend = match gfx.backend() {
        Backend::Native => "native",
        Backend::Angle => "angle",
    };
    let dialect = format!("{:?}", gfx.caps().dialect);
    let host = crate::link_helper::Host::with_limits(
        crate::link_helper::process_connector(exe, backend, dir),
        crate::link_helper::identity(&gl.driver_identity(), &dialect),
        crate::link_helper::Limits {
            // Where it takes every link (D1056) the next one must not wait
            // for it to start.
            idle: (gl.first_draw() != FirstDraw::Ready).then_some(crate::link_helper::IDLE),
            ..crate::link_helper::Limits::default()
        },
    );
    let library_only = gl.first_draw() == FirstDraw::OwnProcess;
    // A binary this presenting context made is not kept where the helper
    // makes them all (D996), whether or not it turns out to work.
    gl.set_helper_mode(!library_only);
    gl.helper_for_library_only(library_only);
    gl.attach_link_helper(std::rc::Rc::new(host));
    log::info!(
        "link helper: {} link in a helper process (G-15, D1178)",
        if library_only {
            "the programs of scenes prepared ahead"
        } else {
            "scene programs"
        }
    );
}

/// What became of `--playlist` at launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaunchPlaylist {
    /// None was named.
    None,
    /// It loaded and plays.
    Loaded,
    /// It was named but did not load (missing, unreadable, invalid).
    Failed,
}

/// What the log says of the scene a launch opens. It is not always the last
/// session's: one the last run died on is skipped for another.
fn opening_line(name: &str, last: &str) -> String {
    if name == last {
        format!("reopening {name}, the scene of the last session")
    } else {
        format!("opening {name} instead of {last}, the scene of the last session")
    }
}

/// The library scene to play at launch, if any: the last session's scene,
/// unless the command line chose a scene, a playlist plays, or this is a
/// screenshot run. When a named playlist did not load, a venue would
/// otherwise show black all night, so the last session's scene plays, or
/// failing that the library's first (D452). `names` are the library's, in
/// order.
fn launch_scene<'a>(
    asked_scene: bool,
    playlist: LaunchPlaylist,
    screenshot: bool,
    last: &str,
    previous: &crate::runmarker::Previous,
    names: impl Iterator<Item = &'a str> + Clone,
) -> Option<usize> {
    if asked_scene || screenshot {
        return None;
    }
    // Two unclean exits in a row: start with nothing rather than a third
    // try (R-11).
    if previous.gives_up() {
        return None;
    }
    // The scene the last run died on is not reopened; the library's first
    // other scene stands in for it.
    let last_at = (!last.is_empty() && !previous.died_on(last))
        .then(|| names.clone().position(|name| name == last))
        .flatten();
    let first_other = || names.clone().position(|name| !previous.died_on(name));
    match playlist {
        LaunchPlaylist::Loaded => None,
        LaunchPlaylist::None => last_at.or_else(|| {
            if previous.streak > 0 && !last.is_empty() {
                first_other()
            } else {
                None
            }
        }),
        LaunchPlaylist::Failed => last_at.or_else(first_other),
    }
}

/// The level of a window the operator keeps on top, or does not. While the
/// output is fullscreen both are ordinary windows whatever they chose: on the
/// only monitor, the output above everything would leave no way to bring the
/// controls up, and the controls above it would hide it (D1356).
fn level(on_top: bool, fullscreen: bool) -> WindowLevel {
    if on_top && !fullscreen {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    }
}

/// Whether a press of Esc in the output window leaves fullscreen (R-20):
/// only with Shift, and only while it is fullscreen. A plain Esc does
/// nothing, so a stray one cannot drop the projector to a window.
fn output_escape_leaves_fullscreen(shift: bool, fullscreen: bool) -> bool {
    shift && fullscreen
}

/// Whether a finished import is put on the output (U-16): only when nothing
/// is live, so a browser tab's "Send to Strobe" cannot end a show.
fn import_loads_scene(show_loaded: bool, scene_live: bool) -> bool {
    !show_loaded && !scene_live
}

/// Whether a close request quits the app (D298). Closing the output only
/// hides it while the operator can reach the control window to quit from
/// there. When nobody can (a fullscreen output over it, or a minimised
/// control window) the request is someone asking Strobe to stop, such as
/// `taskkill` at the end of a show, and it quits; the resume point is saved
/// on the way out. A control window Windows has stopped painting (D290) is
/// not reason enough: that happens beside a windowed output too, where the
/// operator can still see it and its close button.
fn closing_quits(facts: CloseFacts) -> bool {
    !facts.on_output
        || facts.rebuilding
        || facts.control_minimized
        || facts.output_fills_control_monitor
}

/// Whether a close of the control window may ask before it quits (D1204):
/// not when the question is already up, which makes a second close the
/// answer, and not while the windows are being rebuilt, when nothing could
/// show it.
fn close_asks(already_asked: bool, rebuilding: bool) -> bool {
    !already_asked && !rebuilding
}

/// The chord a key press in the output window stands for, with the
/// modifiers held (D351): `command` is Ctrl, or Cmd on macOS, as egui has
/// it in the control window.
fn chord_of(key: &Key, modifiers: ModifiersState) -> Option<commands::Chord> {
    let plain = plain_chord_of(key)?;
    Some(commands::Chord {
        command: if cfg!(target_os = "macos") {
            modifiers.super_key()
        } else {
            modifiers.control_key()
        },
        shift: modifiers.shift_key(),
        alt: modifiers.alt_key(),
        ..plain
    })
}

/// [`chord_of`]'s key, with no modifiers.
fn plain_chord_of(key: &Key) -> Option<commands::Chord> {
    use commands::{Chord, Key as K};
    const FUNCTION: [NamedKey; 12] = [
        NamedKey::F1,
        NamedKey::F2,
        NamedKey::F3,
        NamedKey::F4,
        NamedKey::F5,
        NamedKey::F6,
        NamedKey::F7,
        NamedKey::F8,
        NamedKey::F9,
        NamedKey::F10,
        NamedKey::F11,
        NamedKey::F12,
    ];
    match key {
        Key::Named(NamedKey::Space) => Some(Chord::plain(K::Space)),
        Key::Named(NamedKey::ArrowLeft) => Some(Chord::plain(K::Left)),
        Key::Named(NamedKey::ArrowRight) => Some(Chord::plain(K::Right)),
        Key::Named(NamedKey::Escape) => Some(Chord::plain(K::Escape)),
        Key::Named(named) => FUNCTION
            .iter()
            .position(|f| f == named)
            .and_then(|at| u8::try_from(at + 1).ok())
            .and_then(K::function)
            .map(Chord::plain),
        Key::Character(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_digit() => {
                    Some(Chord::plain(K::Digit(c as u8 - b'0')))
                }
                (Some(c), None) => K::letter(c).map(Chord::plain),
                _ => None,
            }
        }
        Key::Unidentified(_) | Key::Dead(_) => None,
    }
}

/// The action a command stands for when it is invoked from the output
/// window. Presentation commands (the browser's search, closing a pane)
/// belong to the control window's UI and have no action here.
fn command_action(command: CommandId, blackout: bool) -> Option<Action> {
    match command {
        CommandId::NextScene => Some(Action::NextScene),
        CommandId::PrevScene => Some(Action::PrevScene),
        CommandId::ToggleHold => Some(Action::ToggleHold),
        CommandId::HoldOn => Some(Action::SetHold(true)),
        CommandId::HoldOff => Some(Action::SetHold(false)),
        CommandId::ExtendCue => Some(Action::ExtendCue),
        CommandId::RestartCue => Some(Action::RestartCue),
        CommandId::SkipSection => Some(Action::SkipSection),
        CommandId::TogglePause => Some(Action::TogglePause),
        CommandId::StepFrame => Some(Action::StepFrame),
        CommandId::RecordMoves => Some(Action::RecordMoves),
        CommandId::ClearMoves => Some(Action::ClearMoves),
        CommandId::ToggleBlackout => Some(Action::SetBlackout(!blackout)),
        CommandId::BlackoutOn => Some(Action::SetBlackout(true)),
        CommandId::BlackoutOff => Some(Action::SetBlackout(false)),
        CommandId::BlackoutFadeOn => Some(Action::SetBlackoutFade(true)),
        CommandId::BlackoutFadeOff => Some(Action::SetBlackoutFade(false)),
        CommandId::ToggleFullscreen => Some(Action::ToggleFullscreen),
        CommandId::Arrange(arrange) => Some(Action::ArrangeWindows(arrange)),
        CommandId::TapTempo => Some(Action::TapTempo),
        CommandId::Tempo(step) => Some(Action::StepTempo(step)),
        CommandId::PickWindow(pick) => Some(Action::SetAudioWindow(pick.window())),
        CommandId::NewSong => Some(Action::NewSong),
        CommandId::NextPalette => Some(Action::Palette(Act::Next)),
        CommandId::ToggleTestCard => Some(Action::ToggleTestCard),
        CommandId::UndoControls => Some(Action::UndoControls),
        CommandId::BackToScene => Some(Action::BackToScene),
        CommandId::TakeStaged => Some(Action::DeckTake),
        CommandId::EjectStaged => Some(Action::ClosePreview),
        CommandId::StageNext => Some(Action::StageNext),
        CommandId::FocusBrowserSearch
        | CommandId::CloseTopmostPane
        | CommandId::OpenPalette
        | CommandId::GenerateControls
        | CommandId::ToggleControlsView
        | CommandId::ToggleSidebar => None,
    }
}

/// Scenes in a notice: the one by name, or how many.
fn scenes_named(names: &[String]) -> String {
    match names {
        [one] => one.clone(),
        many => format!("{} scenes", many.len()),
    }
}

/// The notice that refuses a write into `dir`, when it is one of
/// Synesthesia's scene folders (D271): whose it is, that Strobe only reads
/// it, and a Copy to my library button. `None` for a folder Strobe may
/// write.
fn read_only_refusal(
    synesthesia: &Synesthesia,
    dir: &Path,
    name: &str,
    what: &str,
) -> Option<Notice> {
    synesthesia.owns(dir).then(|| Notice {
        tone: Tone::Warning,
        text: format!(
            "{name} is Synesthesia's own and read-only. Copy it to your library to {what}."
        ),
        since: Instant::now(),
        offer: Some((
            crate::ui::tags::COPY_LABEL,
            Action::CopyToLibrary(dir.to_path_buf()),
        )),
    })
}

/// The first lines of a load error, for a banner and a row: enough to say
/// what broke (the compiler log already names `main.glsl:N`), not a page.
fn summarize(error: &str) -> String {
    /// Most characters kept.
    const LIMIT: usize = 220;
    let mut text = String::new();
    for line in error
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(2)
    {
        if !text.is_empty() {
            text.push_str(" / ");
        }
        text.push_str(line);
    }
    if text.chars().count() > LIMIT {
        text = text.chars().take(LIMIT).collect::<String>() + "...";
    }
    if text.is_empty() {
        text.push_str("unknown error");
    }
    text
}

/// Clears the GL error flag, logging what it held. GL keeps one flag per
/// error kind, so a handful of reads empties it; the bound only guards
/// against a driver that never reports `GL_NO_ERROR`.
fn drain_gl_errors(gl: &strobe_gfx::gl::Gl) {
    const MAX_FLAGS: usize = 8;
    for _ in 0..MAX_FLAGS {
        match gl.error() {
            Some(code) => log::debug!("cleared a stale GL error 0x{code:x} from context set-up"),
            None => return,
        }
    }
}

/// Writes the GL context's facts into the session context, so every crash
/// report and `--diagnose` run says which driver was in use.
fn record_gl_facts(gfx: &WindowedContext) {
    let info = &gfx.caps().info;
    context::set(context::GL_VENDOR, &info.vendor);
    context::set(context::GL_RENDERER, &info.renderer);
    context::set(context::GL_VERSION, &info.version);
    context::set(context::GL_BACKEND, failures::backend_label(gfx.backend()));
    context::set("gl.robust", gfx.robust());
}

/// The other scene folders Settings lists (D538), each found as the
/// library folder is ([`crate::library::resolve`]), then `imports`, the
/// Shadertoy imports' folder, when it exists and none of them holds it
/// (D547): `user-scenes` removed from the list does not hide the imports.
fn scene_folder_dirs(folders: &[String], imports: &Path, drop: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = folders
        .iter()
        .map(|folder| crate::library::resolve(Path::new(folder.trim())))
        .collect();
    if imports.is_dir() && !dirs.iter().any(|dir| imports.starts_with(dir)) {
        dirs.push(imports.to_path_buf());
    }
    // The watched drop folder's scenes are listed where they are (D712).
    if let Some(drop) = drop
        && !dirs.iter().any(|dir| intake::same_dir(dir, drop))
    {
        dirs.push(drop.to_path_buf());
    }
    dirs
}

/// A drop folder being checked on the watch's own thread (D857).
#[derive(Debug)]
struct PendingWatch {
    watch: crate::watch::Watch,
    /// The folder as typed, trimmed.
    folder: String,
    /// It came from Settings, so it is saved when accepted; a saved one
    /// read at launch is already.
    apply: bool,
}

/// Starts watching the drop folder `state` names when it is switched on,
/// and sets its line to "Checking". The folder is checked by
/// [`intake::check_drop_folder`] (D712) and first read on the watch's own
/// thread, so a share that does not answer never holds up the UI
/// (D857); `poll_pending_watch` takes the answer. A folder
/// refused is not watched, and the setting stays as it was, so a drive
/// plugged in later can be switched on again.
fn start_watch(
    state: &mut crate::ui::state::DropFolderState,
    library: &Path,
    imports: &Path,
    apply: bool,
) -> Option<PendingWatch> {
    state.refused = false;
    if !state.enabled {
        state.note = "Not watching.".to_string();
        return None;
    }
    let folder = state.folder.trim().to_string();
    let (library, imports) = (library.to_path_buf(), imports.to_path_buf());
    let check: crate::watch::Checker = Box::new(move |typed| {
        let dir = crate::library::resolve(typed);
        intake::check_drop_folder(&dir, &library, &imports)
    });
    match crate::watch::Watch::begin(Path::new(&folder), Instant::now(), check) {
        Ok(watch) => {
            state.note = format!("Checking {folder}...");
            Some(PendingWatch {
                watch,
                folder,
                apply,
            })
        }
        Err(error) => {
            log::warn!("drop folder: not watching: {error}");
            state.note = format!("Not watching: the watch could not be started: {error}.");
            state.refused = true;
            None
        }
    }
}

/// What the drop folder's line says while `watch` runs.
fn watching(watch: &crate::watch::Watch) -> String {
    format!(
        "Watching {}. New exports are imported and new scenes listed.",
        watch.dir().display()
    )
}

/// Switches the drop folder off: the folder stays, the watch stops, and a
/// folder still being checked is forgotten, or its answer would switch the
/// watch on again behind a switch that says off (D1267). Returns whether a
/// watch was running.
fn drop_folder_off(
    state: &mut crate::ui::state::DropFolderState,
    watch: &mut Option<crate::watch::Watch>,
    pending: &mut Option<PendingWatch>,
) -> bool {
    state.enabled = false;
    state.refused = false;
    state.note = "Not watching.".to_string();
    *pending = None;
    watch.take().is_some()
}

/// Switches the drop folder on at `folder`, or moves the watch there: the
/// check starts, and [`take_checked_watch`] takes its answer. `beside` is
/// the library folder and the imports' folder.
fn drop_folder_on(
    state: &mut crate::ui::state::DropFolderState,
    watch: Option<&crate::watch::Watch>,
    pending: &mut Option<PendingWatch>,
    folder: &str,
    beside: [&Path; 2],
) {
    // Apply on the folder already watched keeps the watch, and with it
    // whatever is arriving there now (a new watch takes all as seen).
    // Compared as typed: nothing here asks the file system (D857).
    let wanted = Path::new(folder.trim());
    if let Some(watch) = watch
        && (watch.requested() == wanted || watch.dir() == wanted)
    {
        *pending = None;
        state.enabled = true;
        state.refused = false;
        // The line may still be about another folder that was refused.
        state.note = watching(watch);
        return;
    }
    if pending
        .as_ref()
        .is_some_and(|pending| pending.watch.requested() == wanted)
    {
        return;
    }
    let mut trial = crate::ui::state::DropFolderState {
        folder: folder.trim().to_string(),
        enabled: true,
        ..crate::ui::state::DropFolderState::default()
    };
    let [library, imports] = beside;
    let begun = start_watch(&mut trial, library, imports, true);
    state.note = trial.note;
    state.refused = trial.refused;
    // A watch running goes on until the new one passes its check.
    *pending = begun;
}

/// Takes the answer of the drop folder's check when it has come. Returns
/// whether a folder passed and `watch` is now on it.
fn take_checked_watch(
    state: &mut crate::ui::state::DropFolderState,
    watch: &mut Option<crate::watch::Watch>,
    pending: &mut Option<PendingWatch>,
) -> bool {
    let Some(answer) = pending.as_mut().and_then(|p| p.watch.started()) else {
        return false;
    };
    let Some(checked) = pending.take() else {
        return false;
    };
    match answer {
        Ok(dir) => {
            log::info!("drop folder: watching {}", dir.display());
            state.refused = false;
            if checked.apply {
                state.folder.clone_from(&checked.folder);
                state.draft = checked.folder;
                state.enabled = true;
            }
            state.note = watching(&checked.watch);
            *watch = Some(checked.watch);
            true
        }
        Err(why) => {
            log::warn!("drop folder: not watching: {why}");
            state.note = match watch {
                // The one that works goes on, and the line says so.
                Some(watch) => format!(
                    "Not watching {}: {why} Still watching {}.",
                    checked.folder,
                    watch.dir().display()
                ),
                None => format!("Not watching: {why}"),
            };
            state.refused = true;
            false
        }
    }
}

/// Lays the command line's choices about the control window and the
/// rendering over the saved ones, inside [`UiState::for_this_run`].
fn apply_ui_flags(cli: &Cli, ui_state: &mut UiState) {
    if let Some(asked) = cli.render_scale {
        let scale = session::clamp_scale(asked);
        if scale != asked {
            log::warn!(
                "--render-scale {asked} is outside {:.2}..={:.2}; using {scale}",
                session::RENDER_SCALE.start(),
                session::RENDER_SCALE.end()
            );
        }
        ui_state.output.render_scale = scale;
    }
    if cli.no_adaptive {
        ui_state.output.adaptive = false;
    }
    if let Some(mode) = cli.stage_mode {
        ui_state.deck_mode = mode;
    }
    if let Some(percent) = cli.interface_size {
        ui_state.set_interface_size(percent);
    }
    if cli.system_title_bar {
        ui_state.custom_title_bar = false;
    }
    if let Some(theme) = &cli.theme {
        if ui_state.catalog().themes().iter().any(|t| t.id == *theme) {
            ui_state.set_theme(theme);
        } else {
            log::warn!("--theme: there is no theme called \"{theme}\"");
        }
    }
    if let Some(density) = &cli.density {
        match crate::ui::theme::Density::from_key(density) {
            Some(density) => ui_state.set_density(density),
            None => log::warn!("--density: \"{density}\" is not comfortable or compact"),
        }
    }
    if cli.no_panes {
        ui_state.panes.close_all();
    }
    for unknown in ui_state.open_named(&cli.open_pane) {
        log::warn!("--open-pane: there is no pane called \"{unknown}\"");
    }
    if let Some(query) = &cli.browser_query {
        ui_state.browser.query.clone_from(query);
    }
}

/// A folder typed or pasted in Settings, as it is saved: without the quotes
/// of Explorer's "Copy as path", and whole, so that it is the same folder
/// when Strobe is started from another one (D1293). Strobe's own
/// `user-scenes` keeps its bare name: it is wherever this Strobe is.
fn whole_folder(typed: &str) -> String {
    let clean = crate::trusted::clean_path(typed);
    if clean.is_empty() || clean == crate::prefs::SceneFoldersPref::DEFAULT {
        return clean.to_string();
    }
    let found = crate::library::resolve(Path::new(clean));
    std::path::absolute(&found)
        .unwrap_or(found)
        .display()
        .to_string()
}

/// Settings' Add (D538): adds `typed`, trimmed, to the scene folders when
/// it is a folder that is neither the library nor listed already, and
/// clears the field; otherwise says why in `state.refusal` and changes
/// nothing else. Returns whether it was added.
fn add_scene_folder(
    typed: &str,
    state: &mut crate::ui::state::SceneFoldersState,
    library: &Path,
) -> bool {
    let typed = &whole_folder(typed);
    let dir = crate::library::resolve(Path::new(typed));
    if let Err(why) = intake::check_scene_folder(&dir, library) {
        state.refusal = why;
        return false;
    }
    // The listed folders only: no imports' folder is added for this check.
    if scene_folder_dirs(&state.folders, Path::new(""), None)
        .iter()
        .any(|listed| intake::same_dir(listed, &dir))
    {
        state.refusal = format!("{typed} is listed already.");
        return false;
    }
    state.folders.push(typed.to_string());
    state.draft.clear();
    state.refusal.clear();
    true
}

/// Whether two paths name the same folder, resolving links and relative
/// parts when both exist, and comparing as written otherwise.
/// [`same_folder`]'s answer for the last pair of folders it was asked about,
/// so a control-window frame asks the file system only when one changes.
#[derive(Debug, Default)]
struct FolderMatch {
    last: Option<(PathBuf, PathBuf, bool)>,
}

impl FolderMatch {
    /// Whether `a` and `b` are one folder, by `compare` when they are not
    /// the pair asked about last.
    fn same(&mut self, a: &Path, b: &Path, compare: impl FnOnce(&Path, &Path) -> bool) -> bool {
        if let Some((last_a, last_b, same)) = &self.last
            && last_a == a
            && last_b == b
        {
            return *same;
        }
        let same = compare(a, b);
        self.last = Some((a.to_path_buf(), b.to_path_buf(), same));
        same
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

impl Running {
    /// Puts what a Browse dialog chose where it belongs (D470), and acts
    /// on it as the field's own button would: a playlist loads, an export
    /// imports, a scene folder is added, a trust file fills the connect form.
    fn picked(&mut self, purpose: crate::picker::Purpose, path: &std::path::Path) {
        let text = path.display().to_string();
        log::info!("picker: {purpose:?} chose {text}");
        match purpose {
            crate::picker::Purpose::Playlist => {
                self.playlist_ui.path.clone_from(&text);
                // The dialog is a way in like the Open button: it asks
                // before a running or edited playlist is replaced (U-17).
                match crate::ui::guard::open_question(
                    self.playlist_ui.dirty,
                    self.stack.show.is_some(),
                    &text,
                ) {
                    Some(ask) => self.ui_state.asking = Some(ask),
                    None => self.actions.push(Action::LoadPlaylist(text)),
                }
            }
            crate::picker::Purpose::SavePlaylist => self.save_playlist_as(path),
            crate::picker::Purpose::Shadertoy => {
                self.import_state.text.clone_from(&text);
                self.actions.push(Action::Import(text));
            }
            crate::picker::Purpose::SceneFolder => {
                self.ui_state.scene_folders.draft.clone_from(&text);
                self.actions.push(Action::AddSceneFolder(text));
            }
            crate::picker::Purpose::DropFolder => {
                self.ui_state.drop_folder.draft.clone_from(&text);
                self.actions.push(Action::SetDropFolder {
                    folder: text,
                    enabled: true,
                });
            }
            crate::picker::Purpose::TrustFile => {
                self.desktop_controller.trust_path = text;
                self.desktop_controller.use_trust = true;
            }
            crate::picker::Purpose::PalettePicture => self.palettes.read_picture(path),
        }
    }
}

/// Other Strobes on the LAN (D468): a scanner that runs only while it is
/// wanted, and what it found, read from it at most every [`LanScan::READ`]
/// so a frame copies the list a few times a second, not every frame.
#[derive(Default)]
struct LanScan {
    scanner: Option<strobe_remote::discovery::Scanner>,
    /// The scanner would not start (no network): not tried again until
    /// the Remote page is left and opened again.
    failed: bool,
    read: Option<Instant>,
    /// What the Remote page lists.
    found: Vec<strobe_remote::discovery::Found>,
}

impl LanScan {
    /// How often the list is copied out of the scanner.
    const READ: Duration = Duration::from_millis(500);

    /// Starts or stops the scanner for `wanted`, and refreshes the list.
    fn update(&mut self, wanted: bool, now: Instant) {
        use strobe_remote::discovery;
        if !wanted {
            self.scanner = None;
            self.failed = false;
            self.read = None;
            self.found.clear();
            return;
        }
        if self.scanner.is_none() && !self.failed {
            // Asked once per opening of the page: it takes a socket call.
            let lan: Vec<std::net::Ipv4Addr> = strobe_remote::server::net::lan_address()
                .and_then(|ip| match ip {
                    std::net::IpAddr::V4(v4) => Some(v4),
                    std::net::IpAddr::V6(_) => None,
                })
                .into_iter()
                .collect();
            let targets = discovery::broadcast_targets(&lan, discovery::PORT);
            match discovery::Scanner::start(targets, Some(discovery::instance_id().to_string())) {
                Ok(scanner) => self.scanner = Some(scanner),
                Err(error) => {
                    log::warn!("remote: not looking for other Strobes: {error}");
                    self.failed = true;
                }
            }
        }
        if let Some(scanner) = &self.scanner
            && self
                .read
                .is_none_or(|at| now.saturating_duration_since(at) >= Self::READ)
        {
            self.read = Some(now);
            self.found = scanner.found();
        }
    }
}

#[cfg(test)]
mod pending_entry_tests {
    use super::pending_entry;
    use crate::library::Entry;
    use std::path::PathBuf;

    fn entry(name: &str) -> Entry {
        Entry::new(
            name.to_string(),
            PathBuf::from(format!("/lib/{name}.synScene")),
        )
    }

    #[test]
    fn the_staged_scene_is_followed_through_a_rescan_and_let_go_when_it_is_gone() {
        // A scene landing in the drop folder lists the library again. The
        // staged scene can be on the output then, over a playlist.
        let before = [entry("a"), entry("b"), entry("c")];
        let landed = [entry("a"), entry("aa"), entry("b"), entry("c")];
        assert_eq!(
            super::same_entry(&before, Some(1), &landed),
            Some(2),
            "the row it moved to"
        );
        let gone = [entry("a"), entry("c")];
        assert_eq!(
            super::same_entry(&before, Some(1), &gone),
            None,
            "a scene no longer listed has no row to commit from"
        );
        assert_eq!(
            super::same_entry(&before, None, &landed),
            None,
            "nothing staged stays nothing"
        );
    }

    #[test]
    fn a_background_load_survives_a_rescan_that_moved_its_scene() {
        // Clicked at row 1; an import landing meanwhile put a scene before it.
        let entries = [entry("a"), entry("aa-new"), entry("b")];
        let dir = PathBuf::from("/lib/b.synScene");
        let found = pending_entry(&entries, 1, &dir).map(|(index, e)| (index, e.name));
        assert_eq!(
            found,
            Some((2, "b".to_string())),
            "the scene asked for is installed from its new row"
        );
        assert!(
            pending_entry(&entries, 1, &PathBuf::from("/lib/gone.synScene")).is_none(),
            "a scene that left the library is not installed"
        );
    }
}

#[cfg(test)]
mod cue_import_tests {
    use super::{CueImport, Input};
    use crate::show::edit::At;

    #[test]
    fn a_refused_cue_import_frees_the_slot_for_the_next_paste() {
        let mut slot = CueImport::default();
        slot.ask(At { section: 0, cue: 2 }, "abc123".to_string());
        // The worker's queue was full: no job, so nothing will finish.
        slot.refused();
        assert!(
            !slot.busy(),
            "a refused import must not hold the slot until the app restarts"
        );
    }

    #[test]
    fn a_cue_import_for_a_replaced_playlist_becomes_no_cue() {
        let mut slot = CueImport::default();
        slot.ask(At { section: 0, cue: 2 }, "abc123".to_string());
        slot.playlist_changed();
        assert_eq!(
            slot.take_for(&Input::Text("abc123".to_string())),
            Some(None),
            "it lands in the library, not after cue 3 of another playlist"
        );
        assert!(!slot.busy(), "and the slot is free again");
    }

    #[test]
    fn a_hand_edit_during_a_cue_import_keeps_its_anchor_on_the_same_cue() {
        use crate::show::edit::CueEdit;
        let text = || Input::Text("abc123".to_string());
        let mut slot = CueImport::default();
        slot.ask(At { section: 0, cue: 2 }, "abc123".to_string());
        // A cue above it deleted: it is the second cue now.
        slot.cue_edited(At { section: 0, cue: 0 }, &CueEdit::Delete);
        // Its neighbour above moved down past it: it is the first.
        slot.cue_edited(At { section: 0, cue: 0 }, &CueEdit::MoveDown);
        // A duplicate of it, and an edit in another section, move nothing.
        slot.cue_edited(At { section: 0, cue: 0 }, &CueEdit::Duplicate);
        slot.cue_edited(At { section: 1, cue: 0 }, &CueEdit::Delete);
        assert_eq!(
            slot.take_for(&text()),
            Some(Some(At { section: 0, cue: 0 })),
            "it goes after the cue it was asked after, wherever that is now"
        );
        slot.ask(At { section: 0, cue: 1 }, "abc123".to_string());
        slot.cue_edited(At { section: 0, cue: 1 }, &CueEdit::Delete);
        assert_eq!(
            slot.take_for(&text()),
            Some(None),
            "its cue deleted: it lands in the library, after no other cue"
        );
    }

    #[test]
    fn a_cue_import_lands_after_its_cue_and_others_pass_by() {
        let mut slot = CueImport::default();
        let at = At { section: 1, cue: 0 };
        slot.ask(at, "abc123".to_string());
        assert_eq!(
            slot.take_for(&Input::Text("other".to_string())),
            None,
            "another import is not this one"
        );
        assert_eq!(
            slot.take_for(&Input::Text("abc123".to_string())),
            Some(Some(at)),
            "its own job goes after its cue"
        );
    }
}

/// How long showing the control window may take before the log says so.
/// Normally 3 to 8 ms, on every machine measured.
const SLOW_SHOW: Duration = Duration::from_millis(100);

/// The line for a control window that took long to show, or `None`.
///
/// After a real GPU reset the T480's `set_visible(true)` took 487, 491 and
/// 500 ms, and never at start-up. Nothing of ours waits on that call: it is
/// winit's `SetWindowPos`, which on Windows sends the window its show, size
/// and paint messages before it returns, and the display driver and the
/// compositor answer them. The few 500 ms constants in this file belong to
/// other loops. So the cost is named for what it is and left alone: moving
/// the call would only move the same wait onto the first frame of the
/// recovered show (D1127).
fn slow_show_note(shown: Duration) -> Option<String> {
    (shown >= SLOW_SHOW).then(|| {
        format!(
            "Windows took {} ms to show the control window. Nothing of ours waits there: the \
             call is the operating system's, and the display driver and the compositor can \
             be slow to answer it right after a GPU reset (it is 3 to 8 ms at start-up).",
            shown.as_millis()
        )
    })
}

impl show::changeover::Host for Running {
    fn end_old_show(&mut self) {
        self.drop_show();
    }

    fn resume_point(&self) -> Option<ResumePoint> {
        Running::resume_point(self)
    }

    fn load_resume_controls(&mut self, resume: &Option<ResumePoint>) {
        self.pending_targets = resume
            .as_ref()
            .and_then(|_| show::controls::load(&show::resume::controls_path(&self.data_dir)));
    }

    fn resume_writer(&self) -> Option<show::resume::ResumeWriter> {
        self.resume_enabled
            .then(|| show::resume::ResumeWriter::start(show::resume::path(&self.data_dir)))
    }

    fn adopt_playlist_file(&mut self, path: &Path) {
        Running::adopt_playlist_file(self, path);
    }

    fn no_scene(&mut self) {
        self.run_marker.no_scene();
    }

    fn install(&mut self, show: Show) {
        self.stack.show = Some(show);
    }

    fn reset_show_state(&mut self) {
        Running::reset_show_state(self);
    }

    fn cancel_loading(&mut self) {
        Running::cancel_loading(self);
    }

    fn start_now(
        &mut self,
        resume: Option<ResumePoint>,
        writer: Option<show::resume::ResumeWriter>,
    ) {
        self.run_show(|show, env| show.start_now(resume, writer, env));
        self.show_blackout();
    }

    fn announce(&mut self, name: &str) {
        log::info!("playlist \"{name}\" took over");
        self.say(Tone::Info, format!("Playlist \"{name}\" is playing."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_control_window_that_took_500_ms_to_show_is_named_and_a_normal_one_is_not() -> Result<()> {
        assert!(
            slow_show_note(Duration::from_millis(8)).is_none(),
            "the usual 3 to 8 ms says nothing"
        );
        let note = slow_show_note(Duration::from_millis(500)).unwrap_or_default();
        assert!(
            note.contains("500 ms") && note.contains("GPU reset"),
            "the T480's 500 ms is named with its likely cause: {note}"
        );
        Ok(())
    }

    /// A drop folder, its watch and its check, with folders to put it in.
    struct Dropped {
        root: PathBuf,
        state: crate::ui::state::DropFolderState,
        watch: Option<crate::watch::Watch>,
        pending: Option<PendingWatch>,
    }

    impl Dropped {
        fn new(tag: &str) -> Result<Self> {
            let root =
                std::env::temp_dir().join(format!("strobe-dropped-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for folder in ["library", "imports", "in", "other"] {
                std::fs::create_dir_all(root.join(folder))?;
            }
            Ok(Self {
                root,
                state: crate::ui::state::DropFolderState::default(),
                watch: None,
                pending: None,
            })
        }

        fn on(&mut self, folder: &str) {
            let (library, imports) = (self.root.join("library"), self.root.join("imports"));
            drop_folder_on(
                &mut self.state,
                self.watch.as_ref(),
                &mut self.pending,
                &self.root.join(folder).display().to_string(),
                [&library, &imports],
            );
        }

        /// Waits for the check's answer, for up to `limit`.
        fn settle(&mut self, limit: Duration) {
            let deadline = Instant::now() + limit;
            while self.pending.is_some() && Instant::now() < deadline {
                take_checked_watch(&mut self.state, &mut self.watch, &mut self.pending);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl Drop for Dropped {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_drop_folder_switched_off_while_it_is_checked_stays_off() -> Result<()> {
        let mut dropped = Dropped::new("off")?;
        dropped.on("in");
        assert!(dropped.pending.is_some(), "being checked");
        let stopped = drop_folder_off(&mut dropped.state, &mut dropped.watch, &mut dropped.pending);
        assert!(!stopped, "nothing was watched yet");
        dropped.settle(Duration::from_secs(1));
        assert!(
            !dropped.state.enabled && dropped.watch.is_none() && dropped.pending.is_none(),
            "the check's answer does not switch it on again: {:?}",
            dropped.state
        );
        Ok(())
    }

    #[test]
    fn a_refused_drop_folder_leaves_the_line_saying_what_is_watched() -> Result<()> {
        let mut dropped = Dropped::new("refused")?;
        dropped.on("in");
        dropped.settle(Duration::from_secs(10));
        assert!(dropped.state.enabled, "watching: {:?}", dropped.state);
        dropped.on("library");
        dropped.settle(Duration::from_secs(10));
        assert!(
            dropped.watch.is_some()
                && dropped.state.refused
                && dropped.state.note.contains("Still watching"),
            "the watch that works goes on, and the line says so: {:?}",
            dropped.state
        );
        dropped.on("in");
        assert!(
            !dropped.state.refused && dropped.state.note.starts_with("Watching "),
            "Apply on the watched folder clears the refusal's words: {:?}",
            dropped.state
        );
        Ok(())
    }

    #[test]
    fn a_mapped_deck_position_becomes_the_decks_fader_action() -> Result<()> {
        let mut outputs = vec![Output::DeckMix(0), Output::DeckMix(u16::MAX)];
        let actions = output_actions(&mut outputs);
        assert_eq!(
            actions,
            vec![Action::DeckMix(0.0), Action::DeckMix(1.0)],
            "the ends of the controller's travel are the ends of the fader"
        );
        assert!(outputs.is_empty(), "they were taken");
        Ok(())
    }

    #[test]
    fn the_stage_mode_flag_is_one_of_those_laid_over_the_saved_settings() -> Result<()> {
        use clap::Parser as _;
        let cli = Cli::try_parse_from(["strobe", "--stage-mode", "add"])?;
        let mut state = UiState::ephemeral();
        apply_ui_flags(&cli, &mut state);
        assert_eq!(state.deck_mode, crate::deck::DeckMode::Add, "in effect");
        Ok(())
    }

    #[test]
    fn a_mapped_blend_mode_picks_from_the_mode_the_deck_is_in() -> Result<()> {
        use crate::deck::DeckMode;
        use strobe_io::Pick;
        let mut outputs = vec![
            Output::DeckMode(Pick::At(u16::MAX)),
            Output::DeckMode(Pick::Step(1)),
        ];
        let actions = output_actions(&mut outputs);
        assert_eq!(
            actions,
            vec![
                Action::DeckModePick(Pick::At(u16::MAX)),
                Action::DeckModePick(Pick::Step(1)),
            ],
            "the app resolves both, since the list of modes is its own"
        );
        assert_eq!(
            DeckMode::Screen.picked(Pick::At(u16::MAX)),
            DeckMode::Mask,
            "the top of a fader is the last mode"
        );
        assert_eq!(
            DeckMode::Mask.picked(Pick::Step(1)),
            DeckMode::Mix,
            "a press past the last is the first"
        );
        Ok(())
    }

    #[test]
    fn a_scene_change_ends_learn_and_lets_the_undo_states_go() -> Result<()> {
        let mut engine = strobe_io::Engine::default();
        let mut ui = UiState::from_prefs(&crate::prefs::Prefs::default());
        engine.arm_new(strobe_io::Target::control("speed"));
        assert!(engine.armed().is_some(), "set up: learn is armed");
        ui.preset_baseline = Some((
            "Peak".to_string(),
            control_undo::Snapshot::take(
                "red",
                &strobe_scene::control::ControlBank::new(Vec::new())?,
            ),
        ));
        forget_the_old_scene(&mut engine, &mut ui);
        assert!(
            engine.armed().is_none(),
            "the next controller touch must not bind to the new scene"
        );
        assert!(ui.preset_baseline.is_none(), "the preset's look is gone");
        assert!(ui.control_undo.is_empty(), "so are the undo states");
        Ok(())
    }

    #[test]
    fn the_imported_scene_check_asks_the_file_system_once_per_pair_of_folders() {
        let mut cache = FolderMatch::default();
        let mut asked = 0;
        let (scene, import) = (Path::new("a.synScene"), Path::new("b.synScene"));
        for _ in 0..30 {
            let same = cache.same(scene, import, |_, _| {
                asked += 1;
                false
            });
            assert!(!same, "the answer is kept");
        }
        assert_eq!(asked, 1, "a second of control frames compares once");
        assert!(
            cache.same(import, import, |_, _| {
                asked += 1;
                true
            }),
            "a new pair is compared"
        );
        assert_eq!(asked, 2, "and only it");
    }
    #[test]
    fn a_finished_import_only_loads_when_nothing_is_live() {
        assert!(import_loads_scene(false, false), "an empty output takes it");
        assert!(!import_loads_scene(true, true), "a show is not given up");
        assert!(
            !import_loads_scene(true, false),
            "a loaded show is not given up"
        );
        assert!(
            !import_loads_scene(false, true),
            "a live scene is not replaced"
        );
    }

    #[test]
    fn a_system_close_with_unsaved_work_asks_once_and_a_second_close_quits() {
        use crate::ui::guard::{Pending, unsaved_on_close};
        assert!(
            unsaved_on_close(false, false).is_none(),
            "nothing unsaved: closing quits, as a venue's taskkill needs"
        );
        for (playlist, editor, word) in [
            (true, false, "playlist"),
            (false, true, "Editor"),
            (true, true, "Editor"),
        ] {
            let ask = unsaved_on_close(playlist, editor);
            assert!(
                ask.as_ref().is_some_and(
                    |ask| ask.pending == Pending::Quit && ask.question.body.contains(word)
                ),
                "unsaved work asks and says what would be lost: {ask:?}"
            );
        }
        assert!(close_asks(false, false), "the first close asks");
        assert!(!close_asks(true, false), "the second is the answer");
        assert!(!close_asks(false, true), "nothing can ask mid-rebuild");
    }

    #[test]
    fn a_stray_escape_in_the_output_does_not_drop_the_projector_to_a_window() {
        assert!(
            !output_escape_leaves_fullscreen(false, true),
            "a plain Esc leaves the projector fullscreen"
        );
        assert!(
            output_escape_leaves_fullscreen(true, true),
            "Shift+Esc leaves it"
        );
        assert!(
            !output_escape_leaves_fullscreen(true, false),
            "nothing to leave when windowed"
        );
    }

    #[test]
    fn a_scene_opened_in_place_of_the_last_sessions_says_so() {
        assert_eq!(
            opening_line("02-tunnel", "02-tunnel"),
            "reopening 02-tunnel, the scene of the last session",
            "the last session's scene"
        );
        assert_eq!(
            opening_line("01-aurora-gradient", "05-domain-warp"),
            "opening 01-aurora-gradient instead of 05-domain-warp, the scene of the last session",
            "another scene, because the last one was skipped"
        );
    }

    #[test]
    fn the_scene_the_last_run_died_on_is_not_reopened() {
        use crate::runmarker::Previous;
        let names = ["01-aurora", "05-domain-warp", "13-chromatic-rise"];
        let died = |scene: &str, streak| Previous {
            scene: Some(scene.to_string()),
            streak,
            cue: None,
            beside: Vec::new(),
        };
        let pick = |last, previous: &Previous| {
            launch_scene(
                false,
                LaunchPlaylist::None,
                false,
                last,
                previous,
                names.iter().copied(),
            )
        };
        assert_eq!(
            pick("05-domain-warp", &Previous::default()),
            Some(1),
            "a clean last run reopens its scene"
        );
        let previous = died("05-domain-warp", 1);
        let chosen = pick("05-domain-warp", &previous);
        assert_ne!(chosen, Some(1), "the run died while playing it: not it");
        assert_eq!(chosen, Some(0), "the library's first scene stands in");
        assert_eq!(
            pick("13-chromatic-rise", &previous),
            Some(2),
            "a death on another scene leaves the last scene alone"
        );
        assert_eq!(
            pick("05-domain-warp", &died("05-domain-warp", 2)),
            None,
            "two unclean exits in a row start with no scene"
        );
    }

    #[test]
    fn a_playlist_that_does_not_load_at_launch_leaves_a_scene_playing_not_black() -> Result<()> {
        let names = ["01-aurora", "05-domain-warp", "13-chromatic-rise"];
        let pick = |asked, playlist, screenshot, last| {
            launch_scene(
                asked,
                playlist,
                screenshot,
                last,
                &crate::runmarker::Previous::default(),
                names.iter().copied(),
            )
        };
        // The venue: `--playlist` names a file that is gone (or locked, or
        // has a typo). Before D452 nothing was loaded: a black output.
        assert_eq!(
            pick(false, LaunchPlaylist::Failed, false, "05-domain-warp"),
            Some(1),
            "the last session's scene plays instead"
        );
        assert_eq!(
            pick(false, LaunchPlaylist::Failed, false, ""),
            Some(0),
            "a machine that only ever ran playlists has no last scene: the first one"
        );
        assert_eq!(
            pick(false, LaunchPlaylist::Failed, false, "gone"),
            Some(0),
            "nor one still in the library"
        );
        assert_eq!(
            launch_scene(
                false,
                LaunchPlaylist::Failed,
                false,
                "",
                &crate::runmarker::Previous::default(),
                std::iter::empty()
            ),
            None,
            "an empty library has nothing to play"
        );
        // Unchanged: a playlist that plays, a scene asked for, a screenshot.
        assert_eq!(
            pick(false, LaunchPlaylist::Loaded, false, "05-domain-warp"),
            None,
            "the playlist plays"
        );
        assert_eq!(
            pick(true, LaunchPlaylist::Failed, false, "05-domain-warp"),
            None,
            "--scene was loaded already"
        );
        assert_eq!(
            pick(false, LaunchPlaylist::Failed, true, "05-domain-warp"),
            None,
            "a screenshot never plays the operator's state"
        );
        assert_eq!(
            pick(false, LaunchPlaylist::None, false, "13-chromatic-rise"),
            Some(2),
            "no playlist: the last session's scene, as before"
        );
        assert_eq!(
            pick(false, LaunchPlaylist::None, false, ""),
            None,
            "and nothing on a first run, as before"
        );
        Ok(())
    }

    #[test]
    fn a_write_into_synesthesias_folder_is_refused_and_offers_a_copy() -> Result<()> {
        let scratch = crate::library::fake::Scratch::new("refused")?;
        let synesthesia = crate::library::fake::install(&scratch.0)?;
        let glow = scratch.0.join("install/release/glow.synScene");
        // Every write the app makes into a scene folder asks this first.
        for what in [
            "tag it",
            "give it a picture",
            "save edits to it",
            "save presets for it",
            "delete its presets",
            "rename its presets",
        ] {
            let Some(notice) = read_only_refusal(&synesthesia, &glow, "glow", what) else {
                anyhow::bail!("writing to {} was not refused ({what})", glow.display());
            };
            assert_eq!(notice.tone, Tone::Warning, "a warning, not an error");
            assert_eq!(
                notice.text,
                format!(
                    "glow is Synesthesia's own and read-only. Copy it to your library to {what}."
                ),
                "says whose it is and the way on"
            );
            assert_eq!(
                notice.offer,
                Some((
                    crate::ui::tags::COPY_LABEL,
                    Action::CopyToLibrary(glow.clone())
                )),
                "and offers the copy"
            );
        }
        let mine = scratch.0.join("mine/glow.synScene");
        assert!(
            read_only_refusal(&synesthesia, &mine, "glow", "tag it").is_none(),
            "the library's own scenes are written as before"
        );
        Ok(())
    }

    #[test]
    fn copy_to_my_library_makes_a_copy_strobe_may_write() -> Result<()> {
        let scratch = crate::library::fake::Scratch::new("copied")?;
        let synesthesia = crate::library::fake::install(&scratch.0)?;
        let mine = scratch.0.join("mine");
        crate::library::fake::scene(&mine.join("ink"), &[])?;
        let source = scratch.0.join("install/release/ink.synScene");
        let before = std::fs::read(source.join("scene.json"))?;

        let copy = intake::copy_as_own(&source, &mine).map_err(anyhow::Error::msg)?;
        assert_eq!(
            copy,
            mine.join("ink-2.synScene"),
            "the library has an ink already, so a free name"
        );
        let library =
            Library::scan_with(&mine, &[], synesthesia.shown(true)).map_err(anyhow::Error::msg)?;
        let Some(entry) = library.entries.iter().find(|entry| entry.dir == copy) else {
            anyhow::bail!("the copy is not listed: {:?}", library.entries);
        };
        assert_eq!(
            (entry.name.as_str(), entry.source, entry.read_only()),
            ("ink-2", crate::library::Source::Own, false),
            "listed as the person's own"
        );
        assert!(
            read_only_refusal(&synesthesia, &copy, "ink-2", "tag it").is_none(),
            "and not refused"
        );
        // The write the tag field makes, on the copy.
        let json = copy.join("scene.json");
        let text = std::fs::read_to_string(&json)?;
        let tagged = strobe_scene::tags::write(&text, &["mine".to_string()])?;
        editor::write_atomically(&json, &tagged)?;
        assert_eq!(
            strobe_scene::tags::read(&std::fs::read_to_string(&json)?),
            ["mine"],
            "the copy takes a tag"
        );
        assert_eq!(
            std::fs::read(source.join("scene.json"))?,
            before,
            "Synesthesia's own file is byte for byte unchanged"
        );
        Ok(())
    }

    #[test]
    fn a_pasted_folder_is_saved_whole_and_without_quotes() -> Result<()> {
        let scratch = crate::library::fake::Scratch::new("pasted folder, é & 100%")?;
        let library = scratch.0.join("scenes");
        let mine = scratch.0.join("my [scenes]");
        std::fs::create_dir_all(&library)?;
        std::fs::create_dir_all(&mine)?;
        let mut state = crate::ui::state::SceneFoldersState::default();
        state.folders.clear();
        assert!(
            add_scene_folder(&format!("\"{}\"", mine.display()), &mut state, &library),
            "as Explorer's Copy as path gives it: {}",
            state.refusal
        );
        assert_eq!(state.folders, [mine.display().to_string()], "no quotes");
        // The tests run in the crate's folder; the next start may not.
        assert!(
            add_scene_folder("src", &mut state, &library),
            "a relative folder: {}",
            state.refusal
        );
        assert!(
            state
                .folders
                .last()
                .is_some_and(|saved| Path::new(saved).is_absolute() && saved.ends_with("src")),
            "saved whole: {:?}",
            state.folders
        );
        assert_eq!(whole_folder(" user-scenes "), "user-scenes", "Strobe's own");
        Ok(())
    }

    #[test]
    fn settings_adds_a_scene_folder_once_and_refuses_the_library_and_typos() -> Result<()> {
        let scratch = crate::library::fake::Scratch::new("scene-folders")?;
        let library = scratch.0.join("scenes");
        let friends = scratch.0.join("friends");
        std::fs::create_dir_all(&library)?;
        crate::library::fake::scene(&friends.join("totem"), &[])?;
        let mut state = crate::ui::state::SceneFoldersState {
            draft: "typed".to_string(),
            ..crate::ui::state::SceneFoldersState::default()
        };
        let typed = format!("  {}  ", friends.display());
        assert!(
            add_scene_folder(&typed, &mut state, &library),
            "a folder beside the library is added"
        );
        assert_eq!(
            (
                state.folders.clone(),
                state.draft.as_str(),
                state.refusal.as_str()
            ),
            (vec![friends.display().to_string()], "", ""),
            "saved trimmed, and the field cleared: {state:?}"
        );
        assert!(
            !add_scene_folder(&typed, &mut state, &library)
                && state.refusal.contains("listed already"),
            "the same folder twice: {state:?}"
        );
        assert!(
            !add_scene_folder(&library.display().to_string(), &mut state, &library)
                && state.refusal.contains("library folder itself"),
            "the library itself: {state:?}"
        );
        assert!(
            !add_scene_folder("no/such/folder", &mut state, &library)
                && state.refusal.contains("not a folder"),
            "a folder that is not there: {state:?}"
        );
        assert_eq!(state.folders.len(), 1, "a refusal adds nothing");

        let listed = Library::scan_with(
            &library,
            &scene_folder_dirs(&state.folders, Path::new(""), None),
            &[],
        )
        .map_err(anyhow::Error::msg)?;
        let Some(entry) = listed.entries.iter().find(|entry| entry.name == "totem") else {
            anyhow::bail!("the folder's scene is not listed: {:?}", listed.entries);
        };
        assert_eq!(
            (entry.source, entry.read_only(), entry.dir.clone()),
            (crate::library::Source::Folder, false, friends.join("totem")),
            "listed where it is, and written like the library's"
        );
        Ok(())
    }

    #[test]
    fn the_imports_folder_is_listed_when_no_scene_folder_holds_it() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("strobe-imports-{}", std::process::id()));
        let user = root.join("user-scenes");
        let imports = user.join(import::IMPORTS_FOLDER);
        std::fs::create_dir_all(&imports)?;
        let listed = |folders: &[String]| scene_folder_dirs(folders, &imports, None);
        assert_eq!(
            listed(&[user.display().to_string()]),
            std::slice::from_ref(&user),
            "user-scenes listed holds it, so it is not listed twice"
        );
        assert_eq!(
            listed(&[]),
            std::slice::from_ref(&imports),
            "user-scenes removed: the imports still list"
        );
        assert!(
            scene_folder_dirs(&[], &root.join("none"), None).is_empty(),
            "no imports folder yet: nothing added"
        );
        assert_eq!(
            scene_folder_dirs(&[user.display().to_string()], &imports, Some(&root)),
            [user.clone(), root.clone()],
            "the watched drop folder is listed after the others (D712)"
        );
        assert_eq!(
            scene_folder_dirs(&[user.display().to_string()], &imports, Some(&user)),
            std::slice::from_ref(&user),
            "but not twice when it is listed already"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_restart_says_what_the_report_said() {
        let text = restarted_text("a on the output and b in the preview, so none is skipped");
        assert_eq!(
            text,
            "The graphics card stopped, and Strobe started again: a on the output and b in the \
             preview, so none is skipped.",
            "the report's words and no others"
        );
    }

    #[test]
    fn the_start_scene_skipped_for_a_lost_context_is_not_said_to_have_hung_the_gpu() {
        let aside = start_scene_skipped("03", true);
        assert!(
            aside.contains("set aside") && !aside.contains("hung"),
            "a lost context is not a hang: {aside}"
        );
        let hung = start_scene_skipped("03", false);
        assert!(
            hung.contains("hung the GPU in an earlier run"),
            "a real hang keeps its words: {hung}"
        );
    }

    #[test]
    fn a_render_size_that_failed_is_retried_slowly_and_reported_once() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut backoff = ResizeBackoff::default();
        assert!(backoff.allows([1920, 1080], at(0)), "nothing failed yet");
        assert!(
            backoff.failed([1920, 1080], at(0)),
            "the first failure at a size is reported"
        );
        // The settle period is 150 ms: without a backoff it was tried, and
        // reported, about seven times a second for as long as it failed.
        assert!(
            !backoff.allows([1920, 1080], at(150)),
            "the same size is not tried again at once"
        );
        assert!(
            backoff.allows([1280, 720], at(150)),
            "another size (the window or the scale changed) is tried at once"
        );
        assert!(
            backoff.allows([1920, 1080], at(5_000)),
            "the same size is tried again after a while"
        );
        assert!(
            !backoff.failed([1920, 1080], at(5_000)),
            "and failing again there is not reported again"
        );
        assert!(
            backoff.failed([1280, 720], at(5_100)),
            "a failure at a new size is"
        );
        backoff.succeeded();
        assert!(
            backoff.allows([1280, 720], at(5_200)),
            "a success clears it"
        );
    }

    #[test]
    fn a_pinned_scene_in_a_show_gets_the_mouse_in_its_own_pixels() {
        // A square scene pinned at 1024x1024 (D280), letterboxed into a
        // 1920x1080 output while the render scale makes the full size 720p.
        let mut tracker = crate::mouse::MouseTracker::default();
        tracker.moved([960.0, 0.0]);
        let size = show_mouse_size(Some([1024, 1024]), [1280, 720]);
        let mouse = tracker.uniforms([1920, 1080], size);
        assert!(
            (mouse.mouse[0] - 512.0).abs() < 1e-3 && (mouse.mouse[1] - 1024.0).abs() < 1e-3,
            "the top centre of the window is the top centre of the scene's 1024x1024: {mouse:?}"
        );
        assert_eq!(
            show_mouse_size(None, [1280, 720]),
            [1280, 720],
            "with nothing live, the full render size"
        );
    }

    #[test]
    fn closing_the_output_quits_when_the_control_window_is_out_of_reach() {
        let reachable = CloseFacts {
            on_output: true,
            rebuilding: false,
            control_minimized: false,
            output_fills_control_monitor: false,
        };
        assert!(
            !closing_quits(reachable),
            "a windowed output beside the control window only hides"
        );
        assert!(
            closing_quits(CloseFacts {
                on_output: false,
                ..reachable
            }),
            "closing the control window quits"
        );
        assert!(
            closing_quits(CloseFacts {
                rebuilding: true,
                ..reachable
            }),
            "a close during a rebuild quits, as before"
        );
        // The JaJa mini PC: the output fullscreen on the one desktop, the
        // control window maximised behind it, focus saying it is on top
        // (so not judged covered) and `taskkill` asking the output to close.
        assert!(
            closing_quits(CloseFacts {
                output_fills_control_monitor: true,
                ..reachable
            }),
            "a fullscreen output over the control window quits"
        );
        assert!(
            closing_quits(CloseFacts {
                control_minimized: true,
                ..reachable
            }),
            "nor can a minimised one"
        );
    }

    #[test]
    fn the_loop_never_sleeps_longer_than_a_second() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(
            next_wake(now, now + ms(16), now + ms(33)),
            now + ms(16),
            "the output's frame is next"
        );
        assert_eq!(
            next_wake(now, now + ms(3_600_000), now + ms(500)),
            now + ms(500),
            "the control window's"
        );
        assert_eq!(
            next_wake(now, now + ms(3_600_000), now + ms(3_600_000)),
            now + ms(1000),
            "neither is due for an hour: the loop turns all the same"
        );
    }

    #[test]
    fn hidden_frames_follow_the_monitor_refresh() -> Result<()> {
        let sixty = hidden_period(perf::budget_for(Some(60_000)));
        assert!(
            (sixty.as_secs_f32() - 1.0 / 60.0).abs() < 1e-4,
            "60 Hz: {sixty:?}"
        );
        let unknown = hidden_period(perf::budget_for(None));
        assert!(
            (unknown.as_secs_f32() - 1.0 / 60.0).abs() < 1e-4,
            "unknown refresh falls back to 60 Hz: {unknown:?}"
        );
        Ok(())
    }

    #[test]
    fn output_window_keys_map_to_the_same_commands() {
        let key = |text: &str| chord_of(&Key::Character(text.into()), ModifiersState::empty());
        assert_eq!(
            key("b"),
            Some(commands::Chord::plain(commands::Key::B)),
            "b"
        );
        assert_eq!(
            key("B"),
            Some(commands::Chord::plain(commands::Key::B)),
            "shifted B"
        );
        assert_eq!(
            key("x"),
            Some(commands::Chord::plain(commands::Key::Letter('X'))),
            "any letter is a key; whether it is bound is the table's business"
        );
        assert_eq!(
            commands::dispatch(
                key("x").unwrap_or(commands::Chord::plain(commands::Key::Space)),
                Focus::default()
            ),
            None,
            "and an unbound one runs nothing"
        );
        assert_eq!(
            chord_of(&Key::Named(NamedKey::F5), ModifiersState::empty()),
            Some(commands::Chord::plain(commands::Key::Function(5))),
            "F5"
        );
        assert_eq!(
            chord_of(&Key::Named(NamedKey::F11), ModifiersState::empty()),
            Some(commands::Chord::plain(commands::Key::F11)),
            "F11 keeps its variant"
        );
        assert_eq!(
            chord_of(&Key::Named(NamedKey::ArrowRight), ModifiersState::empty()),
            Some(commands::Chord::plain(commands::Key::Right)),
            "right"
        );
        assert_eq!(
            chord_of(&Key::Named(NamedKey::Tab), ModifiersState::empty()),
            None,
            "tab"
        );
    }

    #[test]
    fn output_window_keys_keep_their_modifiers() {
        let command = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        let run = |key: Key, modifiers: ModifiersState| {
            chord_of(&key, modifiers).and_then(|chord| commands::dispatch(chord, Focus::default()))
        };
        assert_eq!(
            run(Key::Named(NamedKey::ArrowRight), ModifiersState::SHIFT),
            Some(CommandId::SkipSection),
            "Shift+Right skips the section, as in the control window, not next cue"
        );
        assert_eq!(
            run(Key::Character("b".into()), command),
            None,
            "Ctrl+B is no command, so it does not black out the show"
        );
        assert_eq!(
            run(Key::Character("r".into()), ModifiersState::ALT),
            None,
            "Alt+R does not restart the cue"
        );
        assert_eq!(
            run(Key::Character("b".into()), ModifiersState::empty()),
            Some(CommandId::ToggleBlackout),
            "plain B still blacks out"
        );
        let (bindings, problems) = Bindings::from_config(
            &[("blackout_on".to_string(), "Shift+B".to_string())]
                .into_iter()
                .collect(),
        );
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            chord_of(&Key::Character("B".into()), ModifiersState::SHIFT)
                .and_then(|chord| commands::dispatch_with(chord, Focus::default(), &bindings)),
            Some(CommandId::BlackoutOn),
            "an operator's Shift+B reaches its command from the output window too"
        );
    }

    #[test]
    fn an_output_kept_on_top_lets_the_controls_over_it_when_fullscreen() {
        assert_eq!(level(true, false), WindowLevel::AlwaysOnTop);
        assert_eq!(level(true, true), WindowLevel::Normal, "fullscreen");
        assert_eq!(level(false, false), WindowLevel::Normal, "not asked");
        assert_eq!(level(false, true), WindowLevel::Normal, "neither");
    }

    #[test]
    fn the_test_card_command_has_a_key_an_id_and_an_action() {
        // M-11: Ctrl+T, `toggle_test_card` for a pad or the remote, and the
        // action that flips the card.
        let command = CommandId::ToggleTestCard;
        assert_eq!(
            CommandId::from_id("toggle_test_card"),
            Some(command),
            "its id finds it"
        );
        assert!(command.chord().is_some(), "it has a default key");
        assert_eq!(
            command_action(command, false),
            Some(Action::ToggleTestCard),
            "it flips the card"
        );
    }

    #[test]
    fn every_runtime_command_has_an_action_and_blackout_toggles() {
        for command in CommandId::ALL {
            let action = command_action(command, false);
            let presentation = matches!(
                command,
                CommandId::FocusBrowserSearch
                    | CommandId::CloseTopmostPane
                    | CommandId::OpenPalette
                    | CommandId::GenerateControls
                    | CommandId::ToggleControlsView
                    | CommandId::ToggleSidebar
            );
            assert_eq!(
                action.is_none(),
                presentation,
                "{} has the wrong kind of action",
                command.name()
            );
        }
        assert_eq!(
            command_action(CommandId::ToggleBlackout, false),
            Some(Action::SetBlackout(true)),
            "off to on"
        );
        assert_eq!(
            command_action(CommandId::ToggleBlackout, true),
            Some(Action::SetBlackout(false)),
            "on to off"
        );
        for blackout in [false, true] {
            assert_eq!(
                command_action(CommandId::BlackoutOn, blackout),
                Some(Action::SetBlackout(true)),
                "on stays on, whatever the state (blackout={blackout})"
            );
            assert_eq!(
                command_action(CommandId::BlackoutOff, blackout),
                Some(Action::SetBlackout(false)),
                "off stays off, whatever the state (blackout={blackout})"
            );
        }
    }

    #[test]
    fn a_load_error_is_summarised_in_two_lines_and_bounded() {
        assert_eq!(summarize(""), "unknown error", "empty");
        assert_eq!(
            summarize("main.glsl:3: unknown identifier\n\n  foo\nmore"),
            "main.glsl:3: unknown identifier / foo",
            "two non-empty lines"
        );
        let long = "x".repeat(1000);
        assert!(summarize(&long).chars().count() <= 223, "bounded");
    }

    #[test]
    fn hidden_frames_are_never_faster_than_the_shown_cap() {
        assert_eq!(hidden_period(2.0), OUTPUT_PERIOD, "a 500 Hz monitor");
        assert_eq!(hidden_period(0.0), OUTPUT_PERIOD, "zero budget");
        assert_eq!(hidden_period(f32::NAN), OUTPUT_PERIOD, "nan budget");
    }

    #[test]
    fn controls_beside_a_windowed_output_above_them_are_in_view() {
        // An output kept on top starved the controls of paints, and they
        // redrew at 2 Hz under the operator's hand (D1357).
        assert!(!control_unseen(false, true, true), "windowed and above");
        assert!(control_unseen(false, true, false), "fullscreen: D290");
        assert!(control_unseen(true, false, false), "covered: D206");
        assert!(control_unseen(true, true, false), "covered and starved");
        assert!(!control_unseen(false, false, false), "painted");
    }

    #[test]
    fn a_desktop_viewer_with_nothing_new_redraws_slower_than_the_host_streams() {
        // A controller on the same two-core laptop as its host redrew its
        // viewer at 30 Hz for images that change five times a second at
        // most, and cost the host's show 210 late frames a minute. A new
        // image or the person's input brings the next redraw forward
        // (`Running::schedule`); with neither there is nothing to draw.
        let viewing = ControlFacts {
            unseen: false,
            streaming: false,
            painting: false,
            slow: false,
            viewing: true,
        };
        assert!(
            control_period(viewing) > crate::desktop::STREAM_PERIOD,
            "idle viewer: {:?}",
            control_period(viewing)
        );
        assert_eq!(
            control_period(ControlFacts {
                viewing: false,
                ..viewing
            }),
            CONTROL_PERIOD,
            "the ordinary window in view keeps its 30 Hz"
        );
        assert_eq!(
            control_period(ControlFacts {
                unseen: true,
                streaming: true,
                painting: false,
                ..viewing
            }),
            crate::desktop::STREAM_PERIOD,
            "a covered host window with a lease keeps the stream's rate (D290)"
        );
        assert_eq!(
            control_period(ControlFacts {
                unseen: true,
                streaming: true,
                painting: true,
                ..viewing
            }),
            CONTROL_PERIOD,
            "a covered window sent as drawing data keeps its 30 Hz: no readback (D870)"
        );
        assert_eq!(
            control_period(ControlFacts {
                unseen: true,
                streaming: true,
                painting: true,
                slow: true,
                ..viewing
            }),
            crate::stats::SLOW_PERIOD,
            "and a slowed one still lets the show go first (D221)"
        );
    }

    #[test]
    fn a_covered_window_nobody_painted_does_not_swap() -> Result<()> {
        assert!(
            !presents_control(true, true),
            "covered and unpainted: the swap that cost the mini PC half its frames (D508)"
        );
        assert!(
            presents_control(true, false),
            "a paint says part of the window may be on screen"
        );
        assert!(
            presents_control(false, true),
            "a window in view the loop drove still shows its frame"
        );
        assert!(presents_control(false, false), "the ordinary frame");
        Ok(())
    }
}
