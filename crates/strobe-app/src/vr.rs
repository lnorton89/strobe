// ============================================================================
// Module:       strobe_app::vr
// Description:  Experimental VR output (the `vr` feature): opens the headset
//               through OpenXR when `--vr` asks, draws the show's picture on
//               a screen, dome or sphere in it each frame, and says when the
//               headset paces the frame loop.
//
// Dependencies: strobe-gfx (gl::xr, vr); strobe-diag (failure); crate::cli
// ============================================================================

//! VR output (D577; experimental, backlog M-08).
//!
//! Built only with `cargo build -p strobe-app --features vr`; a release never
//! carries it. `--vr screen|dome|sphere` turns it on for one run: the show's
//! finished picture, the one Spout and NDI share, hangs on that surface in a
//! headset, and each eye sees it from where it is.
//!
//! - **Opening** happens on the render thread with the context current,
//!   after the program is compiled. A headset that is not there yet (SteamVR
//!   not started, the headset asleep) is tried again every
//!   [`RETRY`], so starting SteamVR after Strobe works; the first failure is
//!   reported, the rest only logged.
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

use crate::cli::Cli;
use std::time::{Duration, Instant};
use strobe_diag::failure::{self, Failure, Subsystem};
use strobe_gfx::caps::Caps;
use strobe_gfx::gl::xr::{Frame, XrOutput};
use strobe_gfx::gl::{Gl, Texture};
use strobe_gfx::vr::{Placement, Shape, Surround};

/// How long after a failed open the headset is tried again.
const RETRY: Duration = Duration::from_secs(10);

/// The VR pieces bound to one GL context: the eye program, compiled once,
/// and the session while there is one.
///
/// Field order is drop order: the session ends before the program goes.
#[derive(Default)]
pub(crate) struct VrGpu {
    output: Option<XrOutput>,
    surround: Option<Surround>,
}

impl VrGpu {
    /// Lets go after the context was lost: the program's objects are skipped
    /// by their owners on a lost context, and the session is leaked, since
    /// ending it calls into the runtime's use of that context.
    pub(crate) fn abandon(self) {
        let Self { output, surround } = self;
        drop(surround);
        std::mem::forget(output);
    }
}

/// What `--vr` asked for, and what has happened since.
pub(crate) struct Vr {
    placement: Placement,
    /// When an open last failed, so it is not tried every frame.
    failed_at: Option<Instant>,
    /// Whether a failure has been reported; later ones are only logged.
    reported: bool,
    /// The session runs and paces the frame loop.
    pacing: bool,
}

impl Vr {
    /// The VR output `--vr` and its options ask for, if any.
    pub(crate) fn from_cli(cli: &Cli) -> Option<Self> {
        let shape = cli.vr?;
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
        log::info!(
            "VR (experimental): {} at {:.1} m{}",
            shape.name(),
            placement.distance,
            match shape {
                Shape::Screen => format!(", {:.0}° wide", placement.arc_degrees),
                Shape::Dome => format!(", leaning {:.0}°", placement.tilt_degrees),
                Shape::Sphere => String::new(),
            }
        );
        Some(Self {
            placement,
            failed_at: None,
            reported: false,
            pacing: false,
        })
    }

    /// The context was rebuilt: open VR again on the new one at once.
    pub(crate) fn context_changed(&mut self) {
        self.failed_at = None;
        self.pacing = false;
    }

    /// Whether the headset paces the frame loop now.
    pub(crate) fn paces(&self) -> bool {
        self.pacing
    }

    /// One headset frame of `picture` (`black` while the show is blacked
    /// out), opening the session first if there is none. Returns whether
    /// [`Self::paces`] changed, so the app can set the output's vsync.
    pub(crate) fn frame(
        &mut self,
        gpu: &mut VrGpu,
        gl: &Gl,
        caps: &Caps,
        picture: &Texture,
        black: bool,
        now: Instant,
    ) -> bool {
        let before = self.pacing;
        if gpu.output.is_none()
            && self
                .failed_at
                .is_none_or(|at| now.duration_since(at) >= RETRY)
        {
            match open(gpu, gl, caps) {
                Ok(()) => self.failed_at = None,
                Err(error) => self.failed(&error, now),
            }
        }
        let placement = self.placement;
        if let (Some(output), Some(surround)) = (gpu.output.as_mut(), gpu.surround.as_ref()) {
            match output.frame(|_, eye, size| surround.draw(picture, eye, size, &placement, black))
            {
                Ok(Frame::Ended) => {
                    log::info!(
                        "VR: the runtime ended the session; trying again in {} s",
                        RETRY.as_secs()
                    );
                    gpu.output = None;
                    self.failed_at = Some(now);
                }
                Ok(Frame::Idle | Frame::Hidden | Frame::Shown) => {}
                Err(error) => {
                    gpu.output = None;
                    self.failed(&error, now);
                }
            }
        }
        self.pacing = gpu.output.as_ref().is_some_and(XrOutput::running);
        self.pacing != before
    }

    /// Says an open or a frame failed, once loudly and then quietly.
    fn failed(&mut self, error: &str, now: Instant) {
        self.failed_at = Some(now);
        if self.reported {
            log::debug!("VR: {error}");
            return;
        }
        self.reported = true;
        failure::report(
            Failure::new(Subsystem::Context, "vr")
                .message(error)
                .action(format!(
                    "the show goes on without the headset; trying again every {} s",
                    RETRY.as_secs()
                )),
        );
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
