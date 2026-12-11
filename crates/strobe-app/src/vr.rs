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
//! - **Opening** happens on the render thread with the context current,
//!   after the program is compiled. A headset that is not there yet (SteamVR
//!   not started, the headset asleep) is tried again after [`RETRY`], then
//!   twice as long each time up to [`RETRY_CAP`], so starting SteamVR after
//!   Strobe works. An open blocks the render thread (`xrCreateInstance` can
//!   take seconds with SteamVR installed and no headset), so after
//!   [`MAX_FAILURES`] failures in a row it is not tried again until the
//!   context is rebuilt or Strobe restarted (D857). The first failure of an
//!   outage is reported and the rest only logged. Once the runtime ends a session
//!   (SteamVR closed, the headset lost), VR stays off: opening again would
//!   start SteamVR again behind the operator's back.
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
use crate::cli::Cli;
use crate::session::{PendingSession, Session};
use crate::vr_remote::Remote;
use std::time::{Duration, Instant};
use strobe_diag::failure::{self, Failure, Subsystem};
use strobe_gfx::caps::Caps;
use strobe_gfx::gl::xr::{Frame, Step, XrOutput};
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

/// Immersive mode's eye size against the runtime's recommendation, unless
/// `--vr-scale` says otherwise. SteamVR's recommendation already follows
/// its own resolution slider, which on a fast GPU is well above the panel.
const DEFAULT_SCALE: f32 = 0.8;

/// How far ahead the controllers' label hangs, and how wide it is, in metres.
const LABEL_DISTANCE: f32 = 1.3;
const LABEL_WIDTH: f32 = 0.62;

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
}

impl Vr {
    /// The VR output `--vr` and its options ask for, if any.
    pub(crate) fn from_cli(cli: &Cli) -> Option<Self> {
        let mode = cli.vr?;
        let shape = mode.shape();
        let mut placement = Placement::of(shape);
        if let Some(distance) = cli.vr_distance {
            placement.distance = distance.max(0.5);
        }
        if let Some(arc) = cli.vr_arc {
            placement.arc_degrees = arc.clamp(10.0, 359.0);
        }
        if let Some(tilt) = cli.vr_tilt {
            placement.tilt_degrees = tilt.clamp(-90.0, 90.0);
        }
        if let Some(lift) = cli.vr_lift {
            placement.lift = lift;
        }
        let scale = cli.vr_scale.unwrap_or(DEFAULT_SCALE).clamp(0.25, 2.0);
        log::info!(
            "VR (experimental): {}{} at {:.1} m{}",
            mode.name(),
            match mode {
                Mode::Immersive => format!(" (eyes at {scale:.2}x), else a screen"),
                Mode::Surface(_) => String::new(),
            },
            placement.distance,
            match shape {
                Shape::Screen => format!(", {:.0}° wide", placement.arc_degrees),
                Shape::Dome => format!(", leaning {:.0}°", placement.tilt_degrees),
                Shape::Sphere => String::new(),
            }
        );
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
        })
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
        self.failed_at = None;
        self.failures = 0;
        self.pacing = false;
        // The new context starts with its own vsync.
        self.vsync_before = None;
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
        if gpu.output.is_none()
            && !self.ended
            && self.failures < MAX_FAILURES
            && self
                .failed_at
                .is_none_or(|at| now.duration_since(at) >= retry_after(self.failures))
        {
            match open(gpu, gl, caps) {
                Ok(()) => {
                    self.failed_at = None;
                    self.failures = 0;
                    // A new outage is said again.
                    self.reported = false;
                }
                Err(error) => self.failed(&error, now),
            }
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
                }
                Ok(Frame::Idle | Frame::Hidden | Frame::Shown) => {}
                Err(error) => {
                    *output = None;
                    self.failed(&error, now);
                }
            }
        }
        self.pacing = output.as_ref().is_some_and(XrOutput::running);
        self.pacing != before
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
    let building = match gpu.building.take() {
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
    if !building.players.iter().all(|pending| pending.ready(gl)) {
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

/// Compiles the eye program if this context has none yet, then opens a
/// session on the current context.
fn open(gpu: &mut VrGpu, gl: &Gl, caps: &Caps) -> Result<(), String> {
    // The program first, once per context: it is ours and testable, and a
    // failure here says so without the runtime in the way.
    if gpu.surround.is_none() {
        gpu.surround = Some(Surround::new(gl, caps)?);
    }
    let output = XrOutput::open(gl)?;
    log::info!("VR: opened {}", output.summary());
    gpu.output = Some(output);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_eye_scales_from_the_runtimes_size_and_never_vanishes() {
        assert_eq!(scaled([2016, 2240], 0.5), [1008, 1120], "half");
        assert_eq!(scaled([3, 3], 0.01), [1, 1], "at least a pixel");
    }
}
