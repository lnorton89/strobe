// ============================================================================
// Module:       strobe_app::vr
// Description:  Experimental VR output (the `vr` feature): opens the headset
//               through OpenXR when `--vr` asks, draws the show's picture on
//               a screen, dome or sphere in it each frame, or, in immersive
//               mode, renders a scene that asks for the eye's rays once per
//               eye, and says when the headset paces the frame loop.
//
// Dependencies: strobe-gfx (gl::xr, vr, ScenePlayer); strobe-diag (failure);
//               crate::{cli, session, audio}
// ============================================================================

//! VR output (D760, D761; experimental, backlog M-08).
//!
//! Built only with `cargo build -p strobe-app --features vr`; a release never
//! carries it. `--vr` turns it on for one run:
//!
//! - **`screen`, `dome`, `sphere`** (D760): the show's finished picture, the
//!   one Spout and NDI share, hangs on that surface, and each eye sees it
//!   from where it is.
//! - **`immersive`** (D761): a scene that asks for the eye's rays
//!   (`strobe_VrOrigin()` and `strobe_VrDir()`, or a Shadertoy import with
//!   `mainVR`) is rendered once per eye from that eye's pose, so it surrounds
//!   the viewer. Each eye has its own copy of the scene ([`Eyes`]: its own
//!   targets and feedback), compiled when the scene goes live and fed the
//!   live scene's clock, audio, controls and script values each frame. A
//!   scene that does not ask, and a playlist's transition, fall back to the
//!   screen. The eyes compile beside the scene's own load (D860, D555): a
//!   hand load hands them to the driver with its own shaders
//!   ([`Vr::begin_eyes`]), and any other scene's are handed over the frame it
//!   goes live. The headset shows the scene on the screen until the driver
//!   is done, so nothing waits on a compile; where the driver has no
//!   background compile, finishing them waits as it always did. The eyes
//!   show the media the output shows ([`ScenePlayer::follow_media`]).
//!
//! - **Opening** is two steps (D1073). Asking the runtime for an instance
//!   and a headset (`xrCreateInstance` can take seconds, and starts SteamVR
//!   if it is not running) needs no GL, so it runs on a thread of its own
//!   ([`Pending`], `xr::prepare`) and the frame loop polls for the answer;
//!   the picture does not wait. The session and the eyes' swapchains are made
//!   on the render thread, with the context current, as soon as the answer
//!   is in; that step is timed, logged, and said on the page when it is
//!   slow. A headset that is not there yet (SteamVR not started, the headset
//!   asleep) is tried again after [`RETRY`], then twice as long each time up
//!   to [`RETRY_CAP`], so starting SteamVR after Strobe works. After
//!   [`MAX_FAILURES`] failures in a row it is not tried again until the
//!   context is rebuilt, Strobe restarted or the operator asks (D857; the
//!   limit stays although an attempt no longer blocks the show, because each
//!   attempt can start SteamVR behind the operator's back). Only one attempt
//!   is ever out ([`OPENING`]): turning VR off, a rebuilt context or quitting
//!   abandons it, its late answer is dropped on its own thread, and a new
//!   attempt waits until it is done. Quitting never waits for it. The first
//!   failure of an outage is reported and the rest only logged. Once the
//!   runtime ends a session (SteamVR closed, the headset lost), VR stays
//!   off: opening again would start SteamVR again behind the operator's
//!   back.
//! - **The output's look.** Immersive eyes go through a post stage each, so
//!   master, colour and mirrors reach the headset as they reach every other
//!   output. A minimised output window still gets headset frames, the scene
//!   holding its last frame.
//! - **Pacing.** `xrWaitFrame` blocks until the headset's next display slot,
//!   so while the session runs the headset sets the frame rate.
//!   [`Vr::paces`] tells the app, which then turns the output window's vsync
//!   off (two clocks blocking in one loop would halve the rate) and runs a
//!   hidden output's frames back to back rather than on the monitor's
//!   period.
//! - **The context.** The GPU half ([`VrGpu`]) lives in the context stack
//!   and goes with it; a rebuilt context opens VR again on the new one. On a
//!   lost context the session is leaked rather than ended, because ending it
//!   lets the runtime call into a context that no longer exists.

use crate::audio::AudioInput;
use crate::prefs::VrPref;
use crate::session::{PendingSession, Session};
use crate::vr_remote::Remote;
use crate::vr_settings::{Loader, SLOW_OPEN_MS, Showing, VrState, VrStatus};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use strobe_diag::failure::{self, Failure, Subsystem};
use strobe_gfx::caps::Caps;
use strobe_gfx::gl::xr::{self, Frame, Prepared, Step, XrOutput};
use strobe_gfx::gl::{Gl, Texture};
use strobe_gfx::vr::{Mode, Origin, Overlay, Placement, Shape, Surround};
use strobe_gfx::vr_label::Label;
use strobe_gfx::{PendingPlayer, Post, ScenePlayer};
use strobe_scene::meta::MetaValues;

/// How long after the first failed open the headset is tried again; each
/// further failure doubles it (D857).
const RETRY: Duration = Duration::from_secs(10);

/// The longest wait between tries.
const RETRY_CAP: Duration = Duration::from_secs(300);

/// Failed opens in a row after which VR is not opened again, so a machine
/// with SteamVR installed and no headset stops stalling the projector.
const MAX_FAILURES: u32 = 5;

/// How long to wait after the `failures`th failure in a row (at least 1)
/// before opening again: [`RETRY`] doubled for each failure after the
/// first, up to [`RETRY_CAP`].
fn retry_after(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    RETRY
        .checked_mul(1_u32 << doublings)
        .map_or(RETRY_CAP, |wait| wait.min(RETRY_CAP))
}

/// How far ahead the controllers' label hangs, and how wide it is, in metres.
const LABEL_DISTANCE: f32 = 1.3;
const LABEL_WIDTH: f32 = 0.62;

/// Whether an opening thread is running: one attempt is ever out, even after
/// the [`Vr`] that began it was dropped, so a new one never starts a second
/// instance beside it.
static OPENING: AtomicBool = AtomicBool::new(false);

/// The answer of work running on a thread of its own, polled by the frame
/// loop. Dropping it abandons the work: the answer, when it comes, is
/// dropped on the work's own thread.
struct Pending<T> {
    answer: Receiver<Result<T, String>>,
}

/// What polling a [`Pending`] found.
enum Poll<T> {
    /// Not finished.
    Waiting,
    /// Finished.
    Ready(Result<T, String>),
    /// The thread ended without an answer.
    Lost,
}

impl<T: Send + 'static> Pending<T> {
    /// Starts `work` on a new thread, unless `running` says one already is
    /// (then `None`). `running` is set until the work and the dropping of an
    /// unwanted answer are done.
    fn start(
        running: &'static AtomicBool,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Option<Self> {
        if running.swap(true, Ordering::AcqRel) {
            return None;
        }
        let (sender, answer) = channel();
        let spawned = std::thread::Builder::new()
            .name("strobe-vr-open".to_string())
            .spawn(move || {
                // A send to a dropped receiver gives the answer back, and
                // it is dropped here, not on the frame thread.
                let _ = sender.send(work());
                running.store(false, Ordering::Release);
            });
        if let Err(error) = spawned {
            log::warn!("VR: the opening thread would not start: {error}");
            running.store(false, Ordering::Release);
        }
        Some(Self { answer })
    }

    /// The answer, if it is in.
    fn poll(&self) -> Poll<T> {
        match self.answer.try_recv() {
            Ok(result) => Poll::Ready(result),
            Err(TryRecvError::Empty) => Poll::Waiting,
            Err(TryRecvError::Disconnected) => Poll::Lost,
        }
    }
}

/// Immersive mode's per-eye copies of the live scene.
struct Eyes {
    /// The [`Session::id`] they copy.
    session: u64,
    /// One player per eye; empty when the scene does not ask for rays.
    players: Vec<ScenePlayer>,
    /// One post stage per eye, so the eyes get the output's look (master,
    /// colour, mirrors) like every other output (D180); idle at neutral.
    posts: Vec<Post>,
}

/// Immersive mode's eyes with the driver, not yet playable (D860).
struct Building {
    /// The scene folder they copy, to know the scene when it goes live.
    dir: std::path::PathBuf,
    /// The eye size they were made for.
    size: [i32; 2],
    /// One per eye.
    players: Vec<PendingPlayer>,
    /// When they were handed to the driver, for the log.
    started: Instant,
}

/// The VR pieces bound to one GL context: the eye program, compiled once,
/// immersive mode's eye players, and the session while there is one.
///
/// Field order is drop order: the session ends before the programs go.
#[derive(Default)]
pub(crate) struct VrGpu {
    output: Option<XrOutput>,
    eyes: Option<Eyes>,
    /// Eyes still compiling.
    building: Option<Building>,
    /// The label the controllers write to (D762), made on first use.
    label: Option<Label>,
    surround: Option<Surround>,
}

impl VrGpu {
    /// Lets go after the context was lost: the programs' objects are skipped
    /// by their owners on a lost context, and the session is leaked, since
    /// ending it calls into the runtime's use of that context.
    pub(crate) fn abandon(self) {
        let Self {
            output,
            eyes,
            building,
            label,
            surround,
        } = self;
        drop(eyes);
        drop(building);
        drop(label);
        drop(surround);
        std::mem::forget(output);
    }
}

/// This frame's picture as VR draws it.
pub(crate) struct Picture<'a> {
    /// The show's finished picture.
    pub(crate) flat: &'a Texture,
    /// The show is blacked out, or nothing plays.
    pub(crate) black: bool,
    /// The live scene, when immersive mode may draw it per eye: one is
    /// playing and no transition is mixing it with another.
    pub(crate) live: Option<&'a Session>,
    /// The live scene's meta controls, for the eyes' post stages.
    pub(crate) meta: Option<MetaValues>,
}

/// What `--vr` asked for, and what has happened since.
pub(crate) struct Vr {
    mode: Mode,
    placement: Placement,
    /// Immersive mode's eye size against the runtime's recommendation.
    scale: f32,
    /// When an open last failed, so it is not tried every frame.
    failed_at: Option<Instant>,
    /// Opens that failed in a row; it sets how long the next try waits, and
    /// at [`MAX_FAILURES`] they stop (D857).
    failures: u32,
    /// Whether this outage has been reported; until the next open succeeds,
    /// later failures are only logged.
    reported: bool,
    /// The runtime ended the session (SteamVR closed, the headset lost).
    /// VR stays off from then on: opening again would start SteamVR again.
    ended: bool,
    /// The session runs and paces the frame loop.
    pacing: bool,
    /// The output's vsync before the headset took over pacing.
    vsync_before: Option<bool>,
    /// The controllers as a remote for the scene's settings (D762).
    remote: Remote,
    /// Where the head looked when the label last changed: it hangs there.
    anchor: Option<Origin>,
    /// The connection and what it carries, for Settings (M-08).
    status: VrStatus,
    /// Which change of [`Self::status`] this is: a number nothing else has
    /// held, so the app copies the status only when it moved.
    revision: u64,
    /// The runtime's answer, on its way from the opening thread.
    pending: Option<Pending<Prepared>>,
    /// Settings turned VR off: the next frame ends the session on the
    /// render thread, with the context current, and [`Self::stopped`] says
    /// when it is done.
    stopping: bool,
    /// The session is closed after [`Self::stopping`]: the app lets go.
    stopped: bool,
}

/// The number the next status change takes, across every [`Vr`] this run
/// makes, so a new one never repeats an old one's.
static REVISIONS: AtomicU64 = AtomicU64::new(1);

/// Says what VR was set to, in the log.
fn log_choice(mode: Mode, placement: &Placement, scale: f32) {
    log::info!(
        "VR (experimental): {}{} at {:.1} m{}",
        mode.name(),
        match mode {
            Mode::Immersive => format!(" (eyes at {scale:.2}x), else a screen"),
            Mode::Surface(_) => String::new(),
        },
        placement.distance,
        match mode.shape() {
            Shape::Screen => format!(", {:.0}° wide", placement.arc_degrees),
            Shape::Dome => format!(", leaning {:.0}°", placement.tilt_degrees),
            Shape::Sphere => String::new(),
        }
    );
}

/// Whether Khronos's OpenXR loader loads, for Settings (M-08). Loading it
/// starts no runtime.
pub(crate) fn loader() -> Loader {
    match strobe_gfx::gl::xr::loader_check() {
        Ok(()) => Loader::Found,
        Err(why) => Loader::Missing(why),
    }
}

impl Vr {
    /// The VR output `live` asks for (the saved choice with the command
    /// line over it), if any.
    pub(crate) fn from_live(live: &VrPref) -> Option<Self> {
        let mode = live.mode.mode()?;
        let placement = live.placement();
        let scale = live.scale;
        log_choice(mode, &placement, scale);
        Some(Self {
            mode,
            placement,
            scale,
            failed_at: None,
            failures: 0,
            reported: false,
            ended: false,
            pacing: false,
            vsync_before: None,
            remote: Remote::default(),
            anchor: None,
            status: VrStatus {
                state: VrState::Looking,
                showing: Showing::Nothing,
            },
            revision: REVISIONS.fetch_add(1, Ordering::Relaxed),
            pending: None,
            stopping: false,
            stopped: false,
        })
    }

    /// Adopts a change Settings made, at once: another surface, its
    /// placement, the eye scale, or off. Nothing here needs a restart. Off
    /// is carried out by the next [`Self::frame`], which ends the session
    /// where the context is current.
    pub(crate) fn apply(&mut self, live: &VrPref) {
        let Some(mode) = live.mode.mode() else {
            self.stopping = true;
            // Abandon an attempt still out.
            self.pending = None;
            return;
        };
        self.stopping = false;
        let placement = live.placement();
        // A slider drags through many values: only a new mode is said.
        if mode != self.mode {
            log_choice(mode, &placement, live.scale);
        }
        self.mode = mode;
        self.placement = placement;
        self.scale = live.scale;
    }

    /// Tries the headset again now: the operator asked, which is the
    /// consent a session the runtime ended did not have. Does nothing while
    /// a session is open.
    pub(crate) fn retry(&mut self, gpu: &VrGpu) {
        if gpu.output.is_some() {
            return;
        }
        self.failed_at = None;
        self.failures = 0;
        self.reported = false;
        self.ended = false;
        self.stopping = false;
        self.set_state(VrState::Looking);
        log::info!("VR: trying the headset again, as asked");
    }

    /// The connection and what it carries.
    pub(crate) fn status(&self) -> &VrStatus {
        &self.status
    }

    /// Which change of [`Self::status`] this is.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether Settings turned VR off and the session is closed: the app
    /// drops this and says nothing more.
    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    /// Whether to begin asking the runtime for a headset now: none is open
    /// or being asked for (here, or by an attempt this `Vr` abandoned), the
    /// runtime has not ended a session, the failures are under the limit and
    /// the wait since the last one is over.
    fn attempt_due(&self, has_output: bool, now: Instant) -> bool {
        !has_output
            && self.pending.is_none()
            && !OPENING.load(Ordering::Acquire)
            && !self.ended
            && self.failures < MAX_FAILURES
            && self
                .failed_at
                .is_none_or(|at| now.duration_since(at) >= retry_after(self.failures))
    }

    /// Records a new connection state, if it is one.
    fn set_state(&mut self, state: VrState) {
        if self.status.state != state {
            self.status.state = state;
            self.revision = REVISIONS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Records what is being sent, if it changed.
    fn set_showing(&mut self, showing: Showing) {
        if self.status.showing != showing {
            self.status.showing = showing;
            self.revision = REVISIONS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// One frame of the controllers against the playing scene (D762), after
    /// the headset frame that read them: settings changed, the view
    /// recentred, vibrations sent, the label drawn again if its words
    /// changed. Returns how many scenes to step the library, if any.
    pub(crate) fn steer(
        &mut self,
        gpu: &mut VrGpu,
        gl: &Gl,
        live: Option<&mut Session>,
        now: Instant,
    ) -> Option<isize> {
        let xr = gpu.output.as_mut().filter(|xr| xr.running())?;
        let live = live.map(|session| {
            let id = session.id();
            (
                id,
                session.title.as_str(),
                &mut session.controls,
                &mut session.meta,
            )
        });
        let out = self.remote.update(xr.hands(), live, now);
        if out.recentre {
            xr.recentre();
            log::info!("VR: recentred on the head");
        }
        for pulse in out.pulses.into_iter().flatten() {
            xr.pulse(pulse.hand, pulse.strength, pulse.seconds);
        }
        if out.label_changed {
            self.anchor = xr.head();
            if gpu.label.is_none() {
                match Label::new(gl) {
                    Ok(label) => gpu.label = Some(label),
                    Err(error) => log::warn!("VR: the controllers' label would not build: {error}"),
                }
            }
            if let (Some((text, _)), Some(label)) = (self.remote.label(now), gpu.label.as_mut())
                && let Err(error) = label.show(&text.title, &text.detail, text.fill)
            {
                log::debug!("VR: the label would not upload: {error}");
            }
        }
        out.step_scene
    }

    /// Notes the output's vsync as the headset takes over pacing.
    pub(crate) fn remember_vsync(&mut self, vsync: bool) {
        self.vsync_before = Some(vsync);
    }

    /// The output's vsync from before the headset paced, once.
    pub(crate) fn take_vsync(&mut self) -> Option<bool> {
        self.vsync_before.take()
    }

    /// Whether immersive mode was asked for, so the app hands the live scene
    /// over.
    pub(crate) fn immersive(&self) -> bool {
        self.mode == Mode::Immersive
    }

    /// The context was rebuilt: open VR again on the new one at once.
    pub(crate) fn context_changed(&mut self) {
        // An attempt for the old context is abandoned; the new one waits
        // until it is done.
        self.pending = None;
        self.failed_at = None;
        self.failures = 0;
        self.pacing = false;
        // The new context starts with its own vsync.
        self.vsync_before = None;
        if !self.ended && !self.stopping {
            self.set_state(VrState::Looking);
        }
    }

    /// Whether the headset paces the frame loop now.
    pub(crate) fn paces(&self) -> bool {
        self.pacing
    }

    /// One headset frame of `picture`, opening the session first if there is
    /// none. Returns whether [`Self::paces`] changed, so the app can set the
    /// output's vsync.
    pub(crate) fn frame(
        &mut self,
        gpu: &mut VrGpu,
        gl: &Gl,
        caps: &Caps,
        picture: Picture<'_>,
        audio: &mut AudioInput,
        now: Instant,
    ) -> bool {
        let before = self.pacing;
        if self.stopping {
            // Settings turned VR off. Dropping the output ends the session
            // here, where the context is current, the way a lost headset's
            // does; the eyes and the label go with it.
            gpu.building = None;
            gpu.eyes = None;
            gpu.output = None;
            self.pacing = false;
            self.stopped = true;
            log::info!("VR: turned off in Settings; the session is closed");
            return before;
        }
        if self.attempt_due(gpu.output.is_some(), now) {
            match start(gpu, gl, caps) {
                Ok(pending) => {
                    self.pending = Some(pending);
                    self.set_state(VrState::Looking);
                }
                Err(error) => self.failed(&error, now),
            }
        }
        if let Some(pending) = self.pending.as_ref() {
            let answer = match pending.poll() {
                Poll::Waiting => None,
                Poll::Ready(result) => Some(result),
                Poll::Lost => Some(Err("the thread opening the headset ended".to_string())),
            };
            if let Some(result) = answer {
                self.pending = None;
                match result.and_then(|prepared| finish(gpu, gl, prepared)) {
                    Ok(took) => {
                        self.failed_at = None;
                        self.failures = 0;
                        // A new outage is said again.
                        self.reported = false;
                        if let Some(output) = gpu.output.as_ref() {
                            self.set_state(VrState::Open {
                                headset: output.summary().to_string(),
                                running: false,
                                took_ms: u32::try_from(took.as_millis()).unwrap_or(u32::MAX),
                            });
                        }
                    }
                    Err(error) => self.failed(&error, now),
                }
            }
        }
        if !self.immersive() || gpu.output.is_none() {
            // Nothing shows the eyes: their targets, and a camera they may
            // hold open (D1145), go now rather than when Strobe closes.
            gpu.eyes = None;
            gpu.building = None;
        }
        let live = picture.live.filter(|_| self.immersive());
        if let (Some(live), Some(output)) = (live, gpu.output.as_ref()) {
            let size = scaled(output.eye_size(), self.scale);
            prepare_eyes(gpu, live, gl, caps, size);
        }
        let placement = self.placement;
        let VrGpu {
            output,
            eyes,
            label,
            surround,
            ..
        } = gpu;
        // The controllers' label, where the head looked when it last changed.
        let overlay = match (self.remote.label(now), label.as_ref(), self.anchor) {
            (Some((_, alpha)), Some(label), Some(anchor)) => Some(Overlay::ahead_of(
                label.texture(),
                &anchor,
                LABEL_DISTANCE,
                LABEL_WIDTH,
                alpha,
            )),
            _ => None,
        };
        let overlay = overlay.as_ref();
        let (players, posts): (&mut [ScenePlayer], &mut [Post]) = match (live, eyes.as_mut()) {
            (Some(live), Some(eyes)) if eyes.session == live.id() => {
                (eyes.players.as_mut_slice(), eyes.posts.as_mut_slice())
            }
            _ => (&mut [], &mut []),
        };
        if let (Some(xr), Some(surround)) = (output.as_mut(), surround.as_ref()) {
            let result = xr.frame(|step, index, eye, size| {
                let player = players.get_mut(index).filter(|_| !picture.black);
                match (step, player, live) {
                    (Step::Render, Some(player), Some(live)) => {
                        player.set_view(Some(*eye));
                        live.render_view(player, audio);
                    }
                    (Step::Present, Some(player), _) => {
                        let raw = player.output_texture();
                        let shown = match (picture.meta.as_ref(), posts.get_mut(index)) {
                            (Some(values), Some(post)) => match post.apply(raw, values) {
                                Ok(true) => post.output_texture(),
                                Ok(false) => raw,
                                Err(error) => {
                                    log::debug!("VR: an eye's post stage failed: {error}");
                                    raw
                                }
                            },
                            _ => raw,
                        };
                        surround.present(shown, eye, size, overlay);
                    }
                    (Step::Present, None, _) => {
                        surround.draw(picture.flat, eye, size, &placement, picture.black, overlay);
                    }
                    (Step::Render, _, _) => {}
                }
            });
            match result {
                Ok(Frame::Ended) => {
                    // Not opened again: making an instance would start SteamVR
                    // again after the operator closed it.
                    log::info!(
                        "VR: the runtime ended the session (SteamVR closed, or the headset was \
                         lost); VR stays off until Strobe is restarted"
                    );
                    *output = None;
                    self.ended = true;
                    self.set_state(VrState::Ended);
                }
                Ok(Frame::Idle | Frame::Hidden | Frame::Shown) => {}
                Err(error) => {
                    *output = None;
                    self.failed(&error, now);
                }
            }
        }
        self.pacing = output.as_ref().is_some_and(XrOutput::running);
        let rerun = if let VrState::Open {
            headset,
            running,
            took_ms,
        } = &self.status.state
            && *running != self.pacing
        {
            Some((headset.clone(), *took_ms))
        } else {
            None
        };
        if let Some((headset, took_ms)) = rerun {
            self.set_state(VrState::Open {
                headset,
                running: self.pacing,
                took_ms,
            });
        }
        let showing = self.showing_now(gpu, &picture, live.map(Session::id));
        self.set_showing(showing);
        self.pacing != before
    }

    /// What this frame sent to the headset, for Settings.
    fn showing_now(&self, gpu: &VrGpu, picture: &Picture<'_>, live: Option<u64>) -> Showing {
        let Some(output) = gpu.output.as_ref() else {
            return Showing::Nothing;
        };
        if picture.black {
            return Showing::Black;
        }
        if !self.immersive() {
            return Showing::Surface(self.mode.shape());
        }
        let Some(live) = live else {
            return Showing::Mixing;
        };
        match gpu.eyes.as_ref() {
            Some(eyes) if eyes.session == live && !eyes.players.is_empty() => Showing::Eyes {
                size: scaled(output.eye_size(), self.scale),
            },
            Some(eyes) if eyes.session == live => Showing::Flat,
            _ => Showing::Compiling,
        }
    }

    /// Hands the eyes of a scene still loading to the driver, so they
    /// compile beside its own shaders (D860, D555). Does nothing outside
    /// immersive mode or while no headset session is open; the eyes are then
    /// started when the scene goes live. [`prepare_eyes`] takes them up
    /// when that scene is live.
    pub(crate) fn begin_eyes(
        &self,
        gpu: &mut VrGpu,
        gl: &Gl,
        caps: &Caps,
        loading: &PendingSession,
    ) {
        if !self.immersive() {
            return;
        }
        let Some(output) = gpu.output.as_ref() else {
            return;
        };
        let size = scaled(output.eye_size(), self.scale);
        gpu.building = None;
        match loading.begin_view_players(gl, caps, size) {
            Ok(Some(players)) => {
                gpu.building = Some(Building {
                    dir: loading.dir().to_path_buf(),
                    size,
                    players,
                    started: Instant::now(),
                });
            }
            Ok(None) => {}
            Err(error) => log::debug!("VR: the eyes of a loading scene would not start: {error}"),
        }
    }

    /// Says an open or a frame failed, once loudly and then quietly.
    fn failed(&mut self, error: &str, now: Instant) {
        self.failed_at = Some(now);
        self.failures = self.failures.saturating_add(1);
        let error_text = error.to_string();
        self.set_state(if self.failures >= MAX_FAILURES {
            VrState::GaveUp {
                error: error_text,
                failures: self.failures,
            }
        } else {
            VrState::Waiting {
                error: error_text,
                failures: self.failures,
            }
        });
        if self.failures >= MAX_FAILURES {
            log::warn!(
                "VR: {} failures in a row; not trying again until the context is rebuilt or \
                 Strobe is restarted",
                self.failures
            );
        }
        if self.reported {
            log::debug!("VR: {error}");
            return;
        }
        self.reported = true;
        failure::report(
            Failure::new(Subsystem::Context, "vr")
                .message(error)
                .action(format!(
                    "the show goes on without the headset; trying again in {} s, then less often",
                    RETRY.as_secs()
                )),
        );
    }
}

/// `size` times `scale`, at least one pixel each way.
fn scaled(size: [i32; 2], scale: f32) -> [i32; 2] {
    size.map(|edge| ((edge as f32 * scale).round() as i32).max(1))
}

/// Makes `gpu`'s eyes copy `live` at `size` (D860). While the live scene is
/// the one they copy, a resize if only the size changed and the media
/// following the output's. When the live scene changed, the old eyes go and
/// the new ones are taken from what [`Vr::begin_eyes`] started for this
/// scene, or started now; they are finished on the first frame the driver
/// says they are done, and until then the scene shows on the screen. A scene
/// that does not ask for rays, or whose eyes fail to build, stays flat, said
/// once.
fn prepare_eyes(gpu: &mut VrGpu, live: &Session, gl: &Gl, caps: &Caps, size: [i32; 2]) {
    if let Some(current) = gpu.eyes.as_mut()
        && current.session == live.id()
    {
        for player in &mut current.players {
            if player.render_size() != size
                && let Err(error) = player.resize(size)
            {
                log::warn!("VR: an eye of {} would not resize: {error}", live.name);
                current.players.clear();
                return;
            }
            player.follow_media(&live.player);
        }
        return;
    }
    // The old players go before the new ones are finished.
    gpu.eyes = None;
    let mut building = match gpu.building.take() {
        Some(building) if building.dir == live.dir && building.size == size => building,
        stale => {
            drop(stale);
            match live.begin_view_players(gl, caps, size) {
                Ok(Some(players)) => Building {
                    dir: live.dir.clone(),
                    size,
                    players,
                    started: Instant::now(),
                },
                Ok(None) => {
                    log::info!(
                        "VR: {} does not ask for the eye's rays; it shows on the screen",
                        live.name
                    );
                    gpu.eyes = Some(flat(live));
                    return;
                }
                Err(error) => {
                    log::warn!(
                        "VR: {} stays flat: its eyes would not build: {error}",
                        live.name
                    );
                    gpu.eyes = Some(flat(live));
                    return;
                }
            }
        }
    };
    if !building
        .players
        .iter_mut()
        .all(|pending| pending.ready_to_draw(gl, caps, strobe_gfx::Settle::Asked))
    {
        gpu.building = Some(building);
        return;
    }
    let Building {
        players: pending,
        started,
        ..
    } = building;
    let mut players = Vec::with_capacity(pending.len());
    for eye in pending {
        match eye.finish(gl, caps) {
            Ok(player) => players.push(player),
            Err(error) => {
                log::warn!(
                    "VR: {} stays flat: its eyes would not build: {error}",
                    live.name
                );
                players.clear();
                break;
            }
        }
    }
    if players.is_empty() {
        gpu.eyes = Some(flat(live));
        return;
    }
    log::info!(
        "VR: {} is immersive, {}x{} per eye, ready {} ms after it was handed to the driver",
        live.name,
        size[0],
        size[1],
        started.elapsed().as_millis()
    );
    for player in &mut players {
        player.follow_media(&live.player);
    }
    // A post stage per eye; if one will not build, the eyes go without the
    // output's look rather than without the scene.
    let posts = players
        .iter()
        .map(|_| Post::new(gl, caps, size))
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|error| {
            log::warn!("VR: the eyes' post stage would not build: {error}");
            Vec::new()
        });
    gpu.eyes = Some(Eyes {
        session: live.id(),
        players,
        posts,
    });
}

/// Eyes for `live` with no players: the scene shows on the screen.
fn flat(live: &Session) -> Eyes {
    Eyes {
        session: live.id(),
        players: Vec::new(),
        posts: Vec::new(),
    }
}

/// Compiles the eye program if this context has none yet, then starts
/// asking the runtime for a headset on a thread of its own. Only the checks
/// that need the context are made here; nothing blocks.
fn start(gpu: &mut VrGpu, gl: &Gl, caps: &Caps) -> Result<Pending<Prepared>, String> {
    xr::context_check(gl)?;
    // The program first, once per context: it is ours and testable, and a
    // failure here says so without the runtime in the way.
    if gpu.surround.is_none() {
        gpu.surround = Some(Surround::new(gl, caps)?);
    }
    Pending::start(&OPENING, xr::prepare)
        .ok_or_else(|| "an earlier try at the headset is still running".to_string())
}

/// Makes the session and the eyes' swapchains from what the runtime said,
/// on the render thread with the context current. Timed: it is the part
/// that still holds the picture still, and it is logged and shown when slow.
fn finish(gpu: &mut VrGpu, gl: &Gl, prepared: Prepared) -> Result<Duration, String> {
    let began = Instant::now();
    let output = XrOutput::open(gl, prepared)?;
    let took = began.elapsed();
    if took.as_millis() >= u128::from(SLOW_OPEN_MS) {
        log::warn!(
            "VR: opened {} in {} ms on the render thread; the picture paused that long",
            output.summary(),
            took.as_millis()
        );
    } else {
        log::info!("VR: opened {} in {} ms", output.summary(), took.as_millis());
    }
    gpu.output = Some(output);
    Ok(took)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::prefs::VrChoice;

    use std::sync::atomic::AtomicUsize;
    use std::thread::ThreadId;

    /// Waits up to two seconds for `flag` to clear.
    fn cleared(flag: &AtomicBool) -> bool {
        let until = Instant::now() + Duration::from_secs(2);
        while flag.load(Ordering::Acquire) {
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    #[test]
    fn a_slow_open_never_holds_the_frame_loop_and_then_answers() -> Result<(), String> {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        let pending = Pending::start(&RUNNING, || {
            std::thread::sleep(Duration::from_millis(300));
            Ok(7_u32)
        })
        .ok_or("the first start is refused")?;
        let began = Instant::now();
        let mut frames = 0_u32;
        let answer = loop {
            let frame = Instant::now();
            match pending.poll() {
                Poll::Waiting => frames += 1,
                Poll::Ready(result) => break result,
                Poll::Lost => return Err("the thread was lost".to_string()),
            }
            if frame.elapsed() > Duration::from_millis(50) {
                return Err("a poll held the frame".to_string());
            }
            std::thread::sleep(Duration::from_millis(5));
            if began.elapsed() > Duration::from_secs(5) {
                return Err("no answer in 5 s".to_string());
            }
        };
        assert!(frames >= 10, "frames kept going while it ran: {frames}");
        assert_eq!(answer, Ok(7), "then the answer came");
        assert!(cleared(&RUNNING), "and the attempt is no longer out");
        Ok(())
    }

    #[test]
    fn a_failed_open_answers_with_its_reason_and_one_attempt_is_out_at_a_time() -> Result<(), String>
    {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        let pending = Pending::<u32>::start(&RUNNING, || {
            std::thread::sleep(Duration::from_millis(150));
            Err("no headset found".to_string())
        })
        .ok_or("the first start is refused")?;
        assert!(
            Pending::<u32>::start(&RUNNING, || Ok(1)).is_none(),
            "a second attempt is refused while one is out"
        );
        let until = Instant::now() + Duration::from_secs(5);
        let result = loop {
            match pending.poll() {
                Poll::Waiting if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Poll::Waiting => return Err("no answer".to_string()),
                Poll::Ready(result) => break result,
                Poll::Lost => return Err("lost".to_string()),
            }
        };
        assert_eq!(result, Err("no headset found".to_string()), "the reason");
        assert!(cleared(&RUNNING), "free again");
        Ok(())
    }

    /// An answer that notes the thread it is dropped on.
    struct Noting {
        dropped_on: &'static std::sync::Mutex<Option<ThreadId>>,
        drops: &'static AtomicUsize,
    }

    impl Drop for Noting {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut slot) = self.dropped_on.lock() {
                *slot = Some(std::thread::current().id());
            }
        }
    }

    #[test]
    fn an_abandoned_attempt_is_dropped_off_the_frame_thread_and_blocks_a_new_one()
    -> Result<(), String> {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        static DROPPED_ON: std::sync::Mutex<Option<ThreadId>> = std::sync::Mutex::new(None);
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        let pending = Pending::start(&RUNNING, || {
            std::thread::sleep(Duration::from_millis(200));
            Ok(Noting {
                dropped_on: &DROPPED_ON,
                drops: &DROPS,
            })
        })
        .ok_or("the first start is refused")?;
        // Turned off (or the context rebuilt, or Strobe quit) meanwhile.
        drop(pending);
        assert!(
            Pending::<u32>::start(&RUNNING, || Ok(1)).is_none(),
            "no second attempt while the abandoned one is out"
        );
        assert!(
            cleared(&RUNNING),
            "the abandoned attempt finishes by itself"
        );
        assert_eq!(DROPS.load(Ordering::SeqCst), 1, "its answer was dropped");
        let on = DROPPED_ON.lock().map_err(|e| e.to_string())?;
        assert!(
            on.is_some_and(|id| id != std::thread::current().id()),
            "and not on the thread that abandoned it: {on:?}"
        );
        Ok(())
    }

    #[test]
    fn turning_off_or_a_rebuilt_context_abandons_the_attempt_and_one_out_blocks_another()
    -> Result<(), String> {
        static OUT_A: AtomicBool = AtomicBool::new(false);
        static OUT_B: AtomicBool = AtomicBool::new(false);
        let slow = |flag: &'static AtomicBool| {
            Pending::<Prepared>::start(flag, || {
                std::thread::sleep(Duration::from_millis(100));
                Err("no headset".to_string())
            })
        };
        let mut vr = on(VrChoice::Screen)?;
        let now = Instant::now();
        assert!(vr.attempt_due(false, now), "a fresh Vr is due to try");
        assert!(!vr.attempt_due(true, now), "not with a session open");
        vr.pending = slow(&OUT_A);
        assert!(vr.pending.is_some(), "an attempt is out");
        assert!(!vr.attempt_due(false, now), "none starts while one is out");
        vr.apply(&VrPref::default());
        assert!(vr.pending.is_none(), "off abandons it");
        assert!(vr.stopping, "and stops");
        let mut vr = on(VrChoice::Screen)?;
        vr.pending = slow(&OUT_B);
        vr.context_changed();
        assert!(vr.pending.is_none(), "a rebuilt context abandons it");
        assert!(cleared(&OUT_A) && cleared(&OUT_B), "both finish alone");
        Ok(())
    }

    #[test]
    fn looking_while_an_attempt_runs_and_the_retry_rules_still_hold() -> Result<(), String> {
        let mut vr = on(VrChoice::Screen)?;
        let now = Instant::now();
        vr.failed("no headset found", now);
        assert!(
            !vr.attempt_due(false, now + Duration::from_secs(5)),
            "not before the wait is over"
        );
        assert!(vr.attempt_due(false, now + RETRY), "after the first wait");
        for _ in 0..4 {
            vr.failed("no headset found", now);
        }
        assert!(
            !vr.attempt_due(false, now + RETRY_CAP * 2),
            "never after the limit"
        );
        vr.ended = true;
        vr.failures = 0;
        assert!(
            !vr.attempt_due(false, now + RETRY_CAP),
            "never after an end"
        );
        Ok(())
    }

    #[test]
    fn the_opening_state_crosses_threads() {
        fn is_send<T: Send>() {}
        is_send::<Pending<Prepared>>();
    }

    fn on(mode: VrChoice) -> Result<Vr, String> {
        Vr::from_live(&VrPref {
            mode,
            ..VrPref::default()
        })
        .ok_or_else(|| "VR should be on".to_string())
    }

    #[test]
    fn off_makes_no_vr_and_a_mode_makes_one_that_is_looking() -> Result<(), String> {
        assert!(
            Vr::from_live(&VrPref::default()).is_none(),
            "off is no output at all"
        );
        let vr = on(VrChoice::Dome)?;
        assert_eq!(vr.status().state, VrState::Looking, "not tried yet");
        assert_eq!(vr.status().showing, Showing::Nothing, "nothing sent");
        assert!(!vr.immersive(), "a dome is a surface");
        assert!(on(VrChoice::Immersive)?.immersive(), "immersive is");
        Ok(())
    }

    #[test]
    fn a_change_in_settings_moves_the_surface_and_placement_without_a_restart() -> Result<(), String>
    {
        let mut vr = on(VrChoice::Screen)?;
        assert_eq!(vr.placement.distance, 4.0, "the screen's own distance");
        vr.apply(&VrPref {
            mode: VrChoice::Dome,
            scale: 0.5,
            tilt: Some(10.0),
            ..VrPref::default()
        });
        assert_eq!(vr.mode, Mode::Surface(Shape::Dome), "the surface moved");
        assert_eq!(vr.placement.distance, 10.0, "and took the dome's distance");
        assert_eq!(vr.placement.tilt_degrees, 10.0, "with its own tilt");
        assert_eq!(vr.scale, 0.5, "the eye scale moved");
        assert!(!vr.stopping, "still on");
        vr.apply(&VrPref::default());
        assert!(vr.stopping, "off is carried out by the next frame");
        vr.apply(&VrPref {
            mode: VrChoice::Sphere,
            ..VrPref::default()
        });
        assert!(!vr.stopping, "turned on again before that frame");
        Ok(())
    }

    #[test]
    fn failures_are_said_then_given_up_and_trying_again_starts_over() -> Result<(), String> {
        let mut vr = on(VrChoice::Screen)?;
        let gpu = VrGpu::default();
        let now = Instant::now();
        let first = vr.revision();
        vr.failed("no headset found", now);
        assert_eq!(
            vr.status().state,
            VrState::Waiting {
                error: "no headset found".to_string(),
                failures: 1
            },
            "the first failure waits"
        );
        assert_ne!(vr.revision(), first, "a change is a new revision");
        let seen = vr.revision();
        vr.failed("no headset found", now);
        vr.failed("no headset found", now);
        vr.failed("no headset found", now);
        vr.failed("no headset found", now);
        assert!(
            matches!(vr.status().state, VrState::GaveUp { failures: 5, .. }),
            "five in a row give up: {:?}",
            vr.status().state
        );
        let after = vr.revision();
        vr.set_state(vr.status().state.clone());
        assert_eq!(vr.revision(), after, "no change, no new revision");
        assert!(after > seen, "the revisions only grow");
        vr.ended = true;
        vr.retry(&gpu);
        assert_eq!(vr.status().state, VrState::Looking, "looking again");
        assert!(!vr.ended && vr.failures == 0, "by hand, even after an end");
        assert!(vr.failed_at.is_none(), "at once, not after the wait");
        Ok(())
    }

    #[test]
    fn a_rebuilt_context_looks_again_unless_the_runtime_ended_the_session() -> Result<(), String> {
        let mut vr = on(VrChoice::Screen)?;
        vr.failed("x", Instant::now());
        vr.context_changed();
        assert_eq!(vr.status().state, VrState::Looking, "on the new context");
        vr.ended = true;
        vr.set_state(VrState::Ended);
        vr.context_changed();
        assert_eq!(vr.status().state, VrState::Ended, "an end stays an end");
        Ok(())
    }

    #[test]
    fn each_revision_is_new_across_instances() -> Result<(), String> {
        let a = on(VrChoice::Screen)?;
        let b = on(VrChoice::Screen)?;
        assert_ne!(
            a.revision(),
            b.revision(),
            "a new Vr never repeats an old one's number, so Settings copies it"
        );
        Ok(())
    }

    #[test]
    fn an_eye_scales_from_the_runtimes_size_and_never_vanishes() {
        assert_eq!(scaled([2016, 2240], 0.5), [1008, 1120], "half");
        assert_eq!(scaled([3, 3], 0.01), [1, 1], "at least a pixel");
    }

    /// Eyes nothing shows are let go: after the headset went, and when
    /// Settings hangs the picture on a surface instead.
    #[test]
    fn eyes_no_headset_shows_are_let_go() -> anyhow::Result<()> {
        use strobe_gfx::gl::{Format, Sampling};
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => anyhow::bail!("headless context required: {error}"),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = strobe_scene::SceneFolder::from_files("eyes", |name| {
            (name == "main.glsl").then(|| "vec4 renderMain() { return vec4(1.0); }".to_string())
        })?;
        let flat = gl
            .texture_2d(1, 1, Format::Rgba8, Sampling::LINEAR_CLAMP, None)
            .map_err(anyhow::Error::msg)?;
        let mut audio = AudioInput::new(false);
        let before = gl.live_objects();
        for choice in [VrChoice::Immersive, VrChoice::Screen] {
            let live = VrPref {
                mode: choice,
                ..VrPref::default()
            };
            let mut vr = Vr::from_live(&live).ok_or_else(|| anyhow::anyhow!("VR is on"))?;
            // The runtime ended the session, so no headset is looked for.
            vr.ended = true;
            let eye =
                ScenePlayer::new(gl, &caps, &scene, [64, 64], strobe_gfx::Options::default())?;
            let mut gpu = VrGpu {
                eyes: Some(Eyes {
                    session: 1,
                    players: vec![eye],
                    posts: Vec::new(),
                }),
                ..VrGpu::default()
            };
            assert!(
                gl.live_objects() > before,
                "{choice:?}: the eye holds GL objects"
            );
            let picture = Picture {
                flat: &flat,
                black: false,
                live: None,
                meta: None,
            };
            vr.frame(&mut gpu, gl, &caps, picture, &mut audio, Instant::now());
            assert_eq!(gl.live_objects(), before, "{choice:?}: and they are freed");
        }
        Ok(())
    }
}
