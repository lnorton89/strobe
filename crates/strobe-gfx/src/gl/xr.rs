// ============================================================================
// Module:       strobe_gfx::gl::xr
// Description:  VR output through OpenXR (experimental, the `xr` feature):
//               the runtime's loader, a session on the current WGL context,
//               one swapchain per eye wrapped in framebuffers, and the frame
//               loop that draws each eye and hands the frame back.
//
// Dependencies: openxr (the loader at run time); windows-sys (the current
//               WGL context's handles); crate::vr (the eye it reports)
// ============================================================================

//! OpenXR output (D760; experimental, backlog M-08).
//!
//! Off unless strobe-gfx is built with its `xr` feature, which strobe-app's
//! `vr` feature turns on; a release never carries it. OpenXR is the standard
//! VR API, and SteamVR (a Vive Pro's runtime) implements its OpenGL binding,
//! `XR_KHR_opengl_enable`, on Windows. That binding takes the WGL context the
//! app already renders with, so the headset is fed by the same context as
//! the windows and nothing is copied between APIs.
//!
//! - **The loader** is Khronos's `openxr_loader.dll`, found beside the
//!   executable or on `PATH` at run time ([`XrOutput::open`]). No import
//!   library and nothing compiled at build time.
//! - **The session** is made on the context current on this thread, which a
//!   [`Gl`] proves. ANGLE has no OpenXR binding, so a GLES context is
//!   refused, and so is every platform but Windows for now.
//! - **The swapchains** are one per eye, each image a texture the runtime
//!   owns. Each gets a [`Framebuffer`] of ours, made once; the texture name
//!   itself is never kept.
//! - **A frame** ([`XrOutput::frame`]) polls the runtime's events, waits for
//!   the headset's next display slot (`xrWaitFrame` blocks: it is what paces
//!   a headset), finds both eyes for that moment, lets the caller draw each
//!   into its image, and ends the frame with one projection layer.
//!
//! Only the loader, the two WGL handle reads and the session creation are
//! `unsafe`, each in its own leaf below. Everything else is the `openxr`
//! crate's safe API.

use super::{Framebuffer, Gl};
use crate::vr::{Eye, Origin};
use openxr as xr;
use std::num::NonZeroU32;

/// `GL_SRGB8_ALPHA8`. Preferred: Strobe's pictures hold display values, and
/// with `GL_FRAMEBUFFER_SRGB` off they are stored as they are and the runtime
/// reads them as sRGB, which they are.
const SRGB8_ALPHA8: u32 = 0x8C43;
/// `GL_RGBA8`, if the runtime offers no sRGB format.
const RGBA8: u32 = 0x8058;

/// How long `xrWaitSwapchainImage` may take, in nanoseconds: a runtime that
/// never frees the image fails the frame, and the app drops the output
/// (D857), instead of freezing the render thread for good.
const IMAGE_WAIT_NANOS: i64 = 100_000_000;

/// The headset's view configuration: two eyes.
const STEREO: xr::ViewConfigurationType = xr::ViewConfigurationType::PRIMARY_STEREO;

/// Which half of an eye's turn [`XrOutput::frame`] is calling for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Before the eye's image is taken: render anything the eye needs.
    Render,
    /// The eye's framebuffer is bound: fill it.
    Present,
}

/// What a frame came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// The session is not running yet (the runtime has not said it is
    /// ready, or the headset is idle): nothing was waited for or drawn.
    Idle,
    /// The runtime asked for no pixels this frame (the app is not in view):
    /// the frame was waited for and ended empty.
    Hidden,
    /// Both eyes were drawn and handed to the runtime.
    Shown,
    /// The runtime ended the session (SteamVR closed, the headset lost):
    /// drop this output.
    Ended,
}

/// One eye's swapchain and a framebuffer for each of its images.
///
/// Field order is drop order: the framebuffers go before the swapchain that
/// owns their textures.
struct EyeChain {
    fbos: Vec<Framebuffer>,
    swapchain: xr::Swapchain<xr::OpenGL>,
    size: [i32; 2],
}

/// A running OpenXR output on this thread's GL context.
///
/// Field order is drop order: the swapchains, the space and the frame
/// stream before the session, the session before the instance, and the
/// loader last.
pub struct XrOutput {
    eyes: Vec<EyeChain>,
    input: Option<Input>,
    space: xr::Space,
    stream: xr::FrameStream<xr::OpenGL>,
    waiter: xr::FrameWaiter,
    session: xr::Session<xr::OpenGL>,
    instance: xr::Instance,
    _entry: xr::Entry,
    blend: xr::EnvironmentBlendMode,
    events: xr::EventDataBuffer,
    running: bool,
    ended: bool,
    /// Both controllers as the last frame read them.
    hands: [Hand; 2],
    /// Where the viewer last recentred, if they have (D762).
    origin: Option<Origin>,
    /// The head this frame, after the recentre: between the eyes.
    head: Option<Origin>,
    gl: Gl,
    summary: String,
}

/// One controller's buttons and axes, as the last frame read them (D762).
/// Index 0 of [`XrOutput::hands`] is the left hand, 1 the right.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Hand {
    /// A controller is bound and tracked for this hand.
    pub active: bool,
    /// The trigger, 0 to 1.
    pub trigger: f32,
    /// The trackpad (or thumbstick), -1 to 1 each way, `+y` up.
    pub pad: [f32; 2],
    /// A thumb rests on the trackpad.
    pub pad_touch: bool,
    /// The trackpad is clicked down.
    pub pad_click: bool,
    /// The grip is squeezed.
    pub grip: bool,
    /// The menu button is down.
    pub menu: bool,
}

/// The controllers' actions, bound for the Vive wand, the Index controller
/// and Oculus Touch.
struct Input {
    trigger: xr::Action<f32>,
    pad: xr::Action<xr::Vector2f>,
    pad_touch: xr::Action<bool>,
    pad_click: xr::Action<bool>,
    grip: xr::Action<bool>,
    menu: xr::Action<bool>,
    haptic: xr::Action<xr::Haptic>,
    /// `/user/hand/left` and `/user/hand/right`.
    hands: [xr::Path; 2],
    set: xr::ActionSet,
}

/// Each supported controller: its interaction profile, and its inputs for
/// trigger, pad, pad touch, pad click, grip, and the menu on the left and
/// on the right hand.
const PROFILES: [(&str, [&str; 7]); 3] = [
    (
        "/interaction_profiles/htc/vive_controller",
        [
            "input/trigger/value",
            "input/trackpad",
            "input/trackpad/touch",
            "input/trackpad/click",
            "input/squeeze/click",
            "input/menu/click",
            "input/menu/click",
        ],
    ),
    (
        "/interaction_profiles/valve/index_controller",
        [
            "input/trigger/value",
            "input/thumbstick",
            "input/thumbstick/touch",
            "input/thumbstick/click",
            "input/squeeze/value",
            "input/b/click",
            "input/b/click",
        ],
    ),
    (
        "/interaction_profiles/oculus/touch_controller",
        [
            "input/trigger/value",
            "input/thumbstick",
            "input/thumbstick/touch",
            "input/thumbstick/click",
            "input/squeeze/value",
            "input/menu/click",
            "input/b/click",
        ],
    ),
];

impl Input {
    /// The action set and its actions, with bindings suggested for every
    /// profile in [`PROFILES`] the runtime knows. A profile it refuses is
    /// skipped with a line in the log.
    fn new(instance: &xr::Instance) -> Result<Self, String> {
        let path = |text: &str| {
            instance
                .string_to_path(text)
                .map_err(|e| said(&format!("naming {text}"), e))
        };
        let hands = [path("/user/hand/left")?, path("/user/hand/right")?];
        let set = instance
            .create_action_set("strobe", "Strobe", 0)
            .map_err(|e| said("making the controller actions", e))?;
        let make = |e| said("making a controller action", e);
        let trigger = set
            .create_action("trigger", "Trigger", &hands)
            .map_err(make)?;
        let pad = set.create_action("pad", "Trackpad", &hands).map_err(make)?;
        let pad_touch = set
            .create_action("pad_touch", "Trackpad touch", &hands)
            .map_err(make)?;
        let pad_click = set
            .create_action("pad_click", "Trackpad click", &hands)
            .map_err(make)?;
        let grip = set.create_action("grip", "Grip", &hands).map_err(make)?;
        let menu = set.create_action("menu", "Menu", &hands).map_err(make)?;
        let haptic = set
            .create_action("haptic", "Vibration", &hands)
            .map_err(make)?;
        let input = Self {
            trigger,
            pad,
            pad_touch,
            pad_click,
            grip,
            menu,
            haptic,
            hands,
            set,
        };
        for (profile, inputs) in PROFILES {
            if let Err(error) = input.suggest(instance, profile, inputs) {
                log::info!("VR: controller bindings for {profile} not taken: {error}");
            }
        }
        Ok(input)
    }

    /// Suggests this set's bindings for one controller profile.
    fn suggest(
        &self,
        instance: &xr::Instance,
        profile: &str,
        [trigger, pad, touch, click, grip, menu_left, menu_right]: [&str; 7],
    ) -> Result<(), String> {
        let path = |text: String| {
            instance
                .string_to_path(&text)
                .map_err(|e| said(&format!("naming {text}"), e))
        };
        let mut bindings = Vec::with_capacity(14);
        for (side, menu) in [("left", menu_left), ("right", menu_right)] {
            let at = |input: &str| path(format!("/user/hand/{side}/{input}"));
            bindings.push(xr::Binding::new(&self.trigger, at(trigger)?));
            bindings.push(xr::Binding::new(&self.pad, at(pad)?));
            bindings.push(xr::Binding::new(&self.pad_touch, at(touch)?));
            bindings.push(xr::Binding::new(&self.pad_click, at(click)?));
            bindings.push(xr::Binding::new(&self.grip, at(grip)?));
            bindings.push(xr::Binding::new(&self.menu, at(menu)?));
            bindings.push(xr::Binding::new(&self.haptic, at("output/haptic")?));
        }
        instance
            .suggest_interaction_profile_bindings(path(profile.to_string())?, &bindings)
            .map_err(|e| said("suggesting bindings", e))
    }

    /// Reads both hands after a sync.
    fn read(&self, session: &xr::Session<xr::OpenGL>) -> Result<[Hand; 2], xr::sys::Result> {
        let mut hands = [Hand::default(); 2];
        for (hand, path) in hands.iter_mut().zip(self.hands) {
            let trigger = self.trigger.state(session, path)?;
            let pad = self.pad.state(session, path)?;
            let touch = self.pad_touch.state(session, path)?;
            let click = self.pad_click.state(session, path)?;
            let grip = self.grip.state(session, path)?;
            let menu = self.menu.state(session, path)?;
            *hand = Hand {
                active: trigger.is_active || pad.is_active || click.is_active,
                trigger: trigger.current_state,
                pad: [pad.current_state.x, pad.current_state.y],
                pad_touch: touch.current_state,
                pad_click: click.current_state,
                grip: grip.current_state,
                menu: menu.current_state,
            };
        }
        Ok(hands)
    }
}

impl std::fmt::Debug for XrOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XrOutput")
            .field("summary", &self.summary)
            .field("running", &self.running)
            .finish_non_exhaustive()
    }
}

/// A runtime's error as text.
fn said(what: &str, error: xr::sys::Result) -> String {
    format!("OpenXR {what}: {error}")
}

/// Everything about opening a headset that needs no GL context: the loader,
/// the runtime's instance, the headset's system and its views. Made by
/// [`prepare`], which can take seconds (`xrCreateInstance` starts SteamVR when
/// it is not running), on a thread of its own; [`XrOutput::open`] then makes
/// the session on the render thread, where the context is current.
///
/// What the OpenXR specification says about threads (section 2.8,
/// "Multi-Threading"): every OpenXR function may be called from any thread,
/// and the runtime must cope, except that a handle passed as an
/// *externally synchronized* parameter (a handle being destroyed, the
/// instance in `xrPollEvent`, a session in `xrBeginSession`) must not be
/// used by two threads at once. Nothing here is shared: this value is built
/// on one thread, moved whole to the render thread, and used by it alone. The
/// `openxr` crate's `Entry` (a loaded library), `Instance` (a reference-
/// counted handle) and the view descriptions are `Send`, which
/// `prepared_can_cross_threads` checks at compile time.
pub struct Prepared {
    entry: xr::Entry,
    instance: xr::Instance,
    system: xr::SystemId,
    runtime: String,
    headset: String,
    views: Vec<xr::ViewConfigurationView>,
    blend: xr::EnvironmentBlendMode,
}

/// Compile-time proof that [`Prepared`] may move between threads.
#[cfg(test)]
#[test]
fn prepared_can_cross_threads() {
    fn is_send<T: Send>() {}
    is_send::<Prepared>();
}

/// Whether `gl` is a context a headset can use, which only the thread that
/// owns it can answer: native OpenGL, not ANGLE's GLES.
pub fn context_check(gl: &Gl) -> Result<(), String> {
    if gl.is_embedded() {
        return Err(
            "VR needs native OpenGL: ANGLE's GLES has no OpenXR binding. \
                    Start with --gl native."
                .to_string(),
        );
    }
    Ok(())
}

/// Loads the OpenXR loader and asks the runtime for an instance and a
/// headset. Blocks, possibly for seconds, and uses no GL: call it from a
/// thread that is not the render thread.
pub fn prepare() -> Result<Prepared, String> {
    let entry = load_entry()?;
    let available = entry
        .enumerate_extensions()
        .map_err(|e| said("listing the runtime's extensions", e))?;
    if !available.khr_opengl_enable {
        return Err(
            "the OpenXR runtime has no OpenGL support (XR_KHR_opengl_enable); \
                    SteamVR has it"
                .to_string(),
        );
    }
    let mut wanted = xr::ExtensionSet::default();
    wanted.khr_opengl_enable = true;
    let instance = entry
        .create_instance(
            &xr::ApplicationInfo {
                application_name: "Strobe",
                application_version: 0,
                engine_name: "Strobe",
                engine_version: 0,
                api_version: xr::Version::new(1, 0, 0),
            },
            &wanted,
            &[],
            &(),
        )
        .map_err(|e| said("starting", e))?;
    let runtime = instance
        .properties()
        .map(|p| format!("{} {}", p.runtime_name, p.runtime_version))
        .unwrap_or_else(|_| "an unnamed runtime".to_string());
    let system = instance
        .system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)
        .map_err(|e| {
            format!(
                "no headset found through {runtime} ({e}): is it connected, and is \
                 SteamVR running?"
            )
        })?;
    let headset = instance
        .system_properties(system)
        .map(|p| p.system_name)
        .unwrap_or_else(|_| "a headset".to_string());
    // The binding requires this call before a session is made.
    let requirements = instance
        .graphics_requirements::<xr::OpenGL>(system)
        .map_err(|e| said("asking the OpenGL requirements", e))?;
    log::info!(
        "VR: {runtime}, {headset}; it takes OpenGL {} to {}",
        requirements.min_api_version_supported,
        requirements.max_api_version_supported
    );
    let views = instance
        .enumerate_view_configuration_views(system, STEREO)
        .map_err(|e| said("listing the eyes", e))?;
    if views.len() != 2 {
        return Err(format!(
            "{headset} reports {} views; Strobe draws two eyes",
            views.len()
        ));
    }
    let blend = instance
        .enumerate_environment_blend_modes(system, STEREO)
        .map_err(|e| said("listing blend modes", e))?
        .into_iter()
        .min_by_key(|mode| u8::from(*mode != xr::EnvironmentBlendMode::OPAQUE))
        .unwrap_or(xr::EnvironmentBlendMode::OPAQUE);
    Ok(Prepared {
        entry,
        instance,
        system,
        runtime,
        headset,
        views,
        blend,
    })
}

impl XrOutput {
    /// Opens a session on `gl`'s context, which must be native (WGL) OpenGL,
    /// current on this thread, with what [`prepare`] found.
    pub fn open(gl: &Gl, prepared: Prepared) -> Result<Self, String> {
        context_check(gl)?;
        let Prepared {
            entry,
            instance,
            system,
            runtime,
            headset,
            views,
            blend,
        } = prepared;
        let (dc, glrc) = (current_dc(), current_glrc());
        if dc.is_null() || glrc.is_null() {
            return Err("no WGL context is current, so OpenXR has none to use".to_string());
        }
        // The controllers' actions and bindings come before the session;
        // without them VR still shows, it only cannot be steered (D762).
        let input = Input::new(&instance)
            .map_err(|error| log::warn!("VR: no controller input: {error}"))
            .ok();
        let (session, waiter, stream) = create_session(&instance, system, dc, glrc)?;
        let input = input.and_then(|input| match session.attach_action_sets(&[&input.set]) {
            Ok(()) => Some(input),
            Err(error) => {
                log::warn!(
                    "VR: no controller input: {}",
                    said("attaching the actions", error)
                );
                None
            }
        });
        let space = session
            .create_reference_space(xr::ReferenceSpaceType::LOCAL, xr::Posef::IDENTITY)
            .map_err(|e| said("making the local space", e))?;
        let formats = session
            .enumerate_swapchain_formats()
            .map_err(|e| said("listing swapchain formats", e))?;
        let format = [SRGB8_ALPHA8, RGBA8]
            .into_iter()
            .find(|wanted| formats.contains(wanted))
            .or_else(|| formats.first().copied())
            .ok_or("the OpenXR runtime offers no swapchain format")?;
        let mut eyes = Vec::with_capacity(2);
        for view in &views {
            eyes.push(eye_chain(gl, &session, view, format)?);
        }
        let size = eyes.first().map_or([0, 0], |eye| eye.size);
        let summary = format!(
            "{headset} through {runtime}, {}x{} per eye{}",
            size[0],
            size[1],
            if format == SRGB8_ALPHA8 {
                ""
            } else {
                " (no sRGB swapchain)"
            }
        );
        Ok(Self {
            eyes,
            input,
            space,
            stream,
            waiter,
            session,
            instance,
            _entry: entry,
            blend,
            events: xr::EventDataBuffer::new(),
            running: false,
            ended: false,
            hands: [Hand::default(); 2],
            origin: None,
            head: None,
            gl: gl.clone(),
            summary,
        })
    }

    /// Both controllers as the last frame read them: left, then right. Both
    /// read as idle while the app is not focused (SteamVR's dashboard is up).
    pub fn hands(&self) -> [Hand; 2] {
        self.hands
    }

    /// The head, after any recentre, as of the last frame drawn.
    pub fn head(&self) -> Option<Origin> {
        self.head
    }

    /// Makes where the head is now, and the way it faces, the space's origin
    /// and `-z` from the next frame on (D762). The floor stays level: only
    /// the turn about the vertical is taken.
    pub fn recentre(&mut self) {
        if let Some(head) = self.raw_head() {
            self.origin = Some(head);
        }
    }

    /// Syncs the controller actions and reads both hands; idle hands when
    /// there is no input or the sync fails.
    fn sync_hands(&self) -> [Hand; 2] {
        let Some(input) = self.input.as_ref() else {
            return [Hand::default(); 2];
        };
        let synced = self
            .session
            .sync_actions(&[xr::ActiveActionSet::new(&input.set)])
            .and_then(|()| input.read(&self.session));
        synced.unwrap_or_else(|error| {
            log::debug!("VR: {}", said("reading the controllers", error));
            [Hand::default(); 2]
        })
    }

    /// The head as the runtime last located it, before any recentre.
    fn raw_head(&self) -> Option<Origin> {
        let head = self.head?;
        // `head` is relative to the current origin: undo that.
        let Some(origin) = self.origin else {
            return Some(head);
        };
        let (sin, cos) = origin.yaw.sin_cos();
        let [x, y, z] = head.position;
        Some(Origin {
            position: [
                origin.position[0] + cos * x + sin * z,
                origin.position[1] + y,
                origin.position[2] - sin * x + cos * z,
            ],
            yaw: origin.yaw + head.yaw,
        })
    }

    /// A short vibration on hand `hand` (0 left, 1 right): `strength` 0 to
    /// 1, for `seconds`. Nothing happens without controller input.
    pub fn pulse(&self, hand: usize, strength: f32, seconds: f32) {
        let Some(input) = self.input.as_ref() else {
            return;
        };
        let Some(path) = input.hands.get(hand) else {
            return;
        };
        let vibration = xr::HapticVibration::new()
            .amplitude(strength.clamp(0.0, 1.0))
            .duration(xr::Duration::from_nanos((seconds.max(0.0) * 1.0e9) as i64))
            .frequency(xr::FREQUENCY_UNSPECIFIED);
        if let Err(error) = input
            .haptic
            .apply_feedback(&self.session, *path, &vibration)
        {
            log::debug!("VR: {}", said("vibrating a controller", error));
        }
    }

    /// The size of each eye's image, as the runtime recommends it.
    pub fn eye_size(&self) -> [i32; 2] {
        self.eyes.first().map_or([1, 1], |eye| eye.size)
    }

    /// The headset, the runtime and the size each eye is drawn at.
    pub fn summary(&self) -> &str {
        &self.summary
    }

    /// Whether the session is running, so [`Self::frame`] waits on the
    /// headset and paces whatever calls it.
    pub fn running(&self) -> bool {
        self.running && !self.ended
    }

    /// Takes the runtime's events: a session that became ready begins, one
    /// that is stopping ends, one that is exiting or lost ends this output.
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "OpenXR's event enum has dozens of vendor events Strobe never enables; only the \
                  session's and the instance's matter"
    )]
    fn poll(&mut self) -> Result<(), String> {
        loop {
            let event = self
                .instance
                .poll_event(&mut self.events)
                .map_err(|e| said("reading events", e))?;
            let Some(event) = event else {
                return Ok(());
            };
            match event {
                xr::Event::SessionStateChanged(change) => {
                    let state = change.state();
                    log::info!("VR: session {state:?}");
                    match state {
                        xr::SessionState::READY => {
                            self.session
                                .begin(STEREO)
                                .map_err(|e| said("beginning the session", e))?;
                            self.running = true;
                        }
                        xr::SessionState::STOPPING => {
                            self.session
                                .end()
                                .map_err(|e| said("ending the session", e))?;
                            self.running = false;
                        }
                        xr::SessionState::EXITING | xr::SessionState::LOSS_PENDING => {
                            self.ended = true;
                        }
                        _ => {}
                    }
                }
                xr::Event::InstanceLossPending(_) => self.ended = true,
                xr::Event::EventsLost(lost) => {
                    log::warn!("VR: the runtime dropped {} events", lost.lost_event_count());
                }
                _ => {}
            }
        }
    }

    /// One headset frame: waits for its display slot, then for each eye calls
    /// `draw` twice with the eye's index, where it is and its image's size:
    /// [`Step::Render`] first, with nothing bound, for an eye that renders a
    /// picture of its own (immersive mode, D761), then [`Step::Present`] with
    /// the eye's framebuffer bound, to fill it. The default framebuffer is
    /// bound again afterwards.
    ///
    /// # Errors
    ///
    /// An `Err` can leave the frame half open (after `xrBeginFrame`, or with
    /// an eye's image acquired and not released), which the runtime does not
    /// let this output recover from: the caller must drop the output and
    /// open a new one, as the app does.
    pub fn frame(
        &mut self,
        mut draw: impl FnMut(Step, usize, &Eye, [i32; 2]),
    ) -> Result<Frame, String> {
        self.poll()?;
        if self.ended {
            return Ok(Frame::Ended);
        }
        if !self.running {
            self.hands = [Hand::default(); 2];
            return Ok(Frame::Idle);
        }
        self.hands = self.sync_hands();
        let state = self
            .waiter
            .wait()
            .map_err(|e| said("waiting for the frame", e))?;
        self.stream
            .begin()
            .map_err(|e| said("beginning the frame", e))?;
        let time = state.predicted_display_time;
        if !state.should_render {
            self.stream
                .end(time, self.blend, &[])
                .map_err(|e| said("ending an empty frame", e))?;
            return Ok(Frame::Hidden);
        }
        let (_, views) = self
            .session
            .locate_views(STEREO, time, &self.space)
            .map_err(|e| said("finding the eyes", e))?;
        // The eyes as drawn: relative to where the viewer last recentred.
        let origin = self.origin;
        let place = |view: &xr::View| {
            let eye = eye_of(view);
            origin.map_or(eye, |origin| eye.relative_to(&origin))
        };
        if let (Some(left), Some(right)) = (views.first(), views.get(1)) {
            let (left, right) = (place(left), place(right));
            let between = [0, 1, 2].map(|i| 0.5 * (left.position[i] + right.position[i]));
            self.head = Some(Origin::of_head(between, left.orientation));
        }
        for (index, (chain, view)) in self.eyes.iter_mut().zip(&views).enumerate() {
            let eye = place(view);
            draw(Step::Render, index, &eye, chain.size);
            let image = chain
                .swapchain
                .acquire_image()
                .map_err(|e| said("taking an eye's image", e))?;
            chain
                .swapchain
                .wait_image(xr::Duration::from_nanos(IMAGE_WAIT_NANOS))
                .map_err(|e| said("waiting for an eye's image", e))?;
            if let Some(fbo) = usize::try_from(image)
                .ok()
                .and_then(|image| chain.fbos.get(image))
            {
                self.gl.bind_framebuffer(Some(fbo));
                draw(Step::Present, index, &eye, chain.size);
            }
            chain
                .swapchain
                .release_image()
                .map_err(|e| said("handing back an eye's image", e))?;
        }
        self.gl.bind_framebuffer(None);
        // Two eyes, checked at open: a fixed array, so the frame allocates
        // nothing of ours (`locate_views` itself returns the crate's `Vec`).
        let (Some(left), Some(right), Some(left_view), Some(right_view)) = (
            self.eyes.first(),
            self.eyes.get(1),
            views.first(),
            views.get(1),
        ) else {
            self.stream
                .end(time, self.blend, &[])
                .map_err(|e| said("ending an empty frame", e))?;
            return Ok(Frame::Hidden);
        };
        let projections = [projection(left, left_view), projection(right, right_view)];
        let layer = xr::CompositionLayerProjection::new()
            .space(&self.space)
            .views(&projections);
        self.stream
            .end(time, self.blend, &[&layer])
            .map_err(|e| said("ending the frame", e))?;
        Ok(Frame::Shown)
    }
}

/// One eye's view in the frame's projection layer: where it was and its
/// whole image.
fn projection<'a>(
    chain: &'a EyeChain,
    view: &xr::View,
) -> xr::CompositionLayerProjectionView<'a, xr::OpenGL> {
    xr::CompositionLayerProjectionView::new()
        .pose(view.pose)
        .fov(view.fov)
        .sub_image(
            xr::SwapchainSubImage::new()
                .swapchain(&chain.swapchain)
                .image_array_index(0)
                .image_rect(xr::Rect2Di {
                    offset: xr::Offset2Di { x: 0, y: 0 },
                    extent: xr::Extent2Di {
                        width: chain.size[0],
                        height: chain.size[1],
                    },
                }),
        )
}

/// The eye OpenXR located, as [`crate::vr`] draws it.
fn eye_of(view: &xr::View) -> Eye {
    let p = view.pose.position;
    let q = view.pose.orientation;
    let fov = view.fov;
    Eye::from_angles(
        [p.x, p.y, p.z],
        [q.x, q.y, q.z, q.w],
        [
            fov.angle_left,
            fov.angle_right,
            fov.angle_up,
            fov.angle_down,
        ],
    )
}

/// One eye's swapchain at the runtime's recommended size, and a framebuffer
/// on each of its images.
fn eye_chain(
    gl: &Gl,
    session: &xr::Session<xr::OpenGL>,
    view: &xr::ViewConfigurationView,
    format: u32,
) -> Result<EyeChain, String> {
    let width = view.recommended_image_rect_width;
    let height = view.recommended_image_rect_height;
    let swapchain = session
        .create_swapchain(&xr::SwapchainCreateInfo {
            create_flags: xr::SwapchainCreateFlags::EMPTY,
            usage_flags: xr::SwapchainUsageFlags::COLOR_ATTACHMENT
                | xr::SwapchainUsageFlags::SAMPLED,
            format,
            sample_count: 1,
            width,
            height,
            face_count: 1,
            array_size: 1,
            mip_count: 1,
        })
        .map_err(|e| said("making an eye's swapchain", e))?;
    let images = swapchain
        .enumerate_images()
        .map_err(|e| said("listing an eye's images", e))?;
    let mut fbos = Vec::with_capacity(images.len());
    for name in images {
        fbos.push(image_framebuffer(gl, name)?);
    }
    let size = [
        i32::try_from(width).unwrap_or(i32::MAX),
        i32::try_from(height).unwrap_or(i32::MAX),
    ];
    Ok(EyeChain {
        fbos,
        swapchain,
        size,
    })
}

/// A framebuffer of ours on a swapchain image, the texture the runtime owns
/// and names. The name is used here once and not kept.
fn image_framebuffer(gl: &Gl, name: u32) -> Result<Framebuffer, String> {
    let texture = NonZeroU32::new(name)
        .map(glow::NativeTexture)
        .ok_or("the OpenXR runtime gave an eye image with no texture")?;
    let raw = gl.create_framebuffer()?;
    let fbo = Framebuffer {
        gl: gl.clone(),
        raw,
    };
    gl.bind_raw_framebuffer(glow::FRAMEBUFFER, Some(raw));
    gl.attach_color(texture);
    let status = gl.framebuffer_status();
    gl.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
    if status == glow::FRAMEBUFFER_COMPLETE {
        Ok(fbo)
    } else {
        Err(format!(
            "an eye image's framebuffer is incomplete (status 0x{status:x})"
        ))
    }
}

/// Whether the OpenXR loader loads, and if not, why in words an operator can
/// act on. Loading the library starts no runtime and no SteamVR: it is the
/// first step of [`XrOutput::open`], asked alone so Settings can say whether
/// the loader is there before anything is tried (M-08).
pub fn loader_check() -> Result<(), String> {
    load_entry().map(drop)
}

/// The OpenXR loader, from `openxr_loader.dll` beside the executable or on
/// `PATH`.
fn load_entry() -> Result<xr::Entry, String> {
    // SAFETY: the library loaded is Khronos's OpenXR loader, found by its
    // fixed name; it exports the core entry points the specification
    // requires, which is the obligation `Entry::load` states. A library
    // under that name that is not the loader fails to resolve them and is
    // reported, not called.
    let loaded = unsafe { xr::Entry::load(&()) };
    loaded.map_err(|e| {
        format!(
            "could not load the OpenXR loader ({e}). Put Khronos's openxr_loader.dll \
             (OpenXR-SDK's release, the win64 build) beside strobe.exe"
        )
    })
}

/// The device context of the WGL context current on this thread, or null.
#[cfg(windows)]
fn current_dc() -> *mut std::ffi::c_void {
    // SAFETY: wglGetCurrentDC takes nothing and only reads this thread's
    // current context; it returns null when none is current.
    unsafe { windows_sys::Win32::Graphics::OpenGL::wglGetCurrentDC() }
}

/// The WGL context current on this thread, or null.
#[cfg(windows)]
fn current_glrc() -> *mut std::ffi::c_void {
    // SAFETY: wglGetCurrentContext takes nothing and only reads this
    // thread's current context; it returns null when none is current.
    unsafe { windows_sys::Win32::Graphics::OpenGL::wglGetCurrentContext() }
}

#[cfg(not(windows))]
fn current_dc() -> *mut std::ffi::c_void {
    std::ptr::null_mut()
}

#[cfg(not(windows))]
fn current_glrc() -> *mut std::ffi::c_void {
    std::ptr::null_mut()
}

/// The session, its frame waiter and its frame stream, on the WGL context
/// `dc` and `glrc` name.
#[cfg(windows)]
fn create_session(
    instance: &xr::Instance,
    system: xr::SystemId,
    dc: *mut std::ffi::c_void,
    glrc: *mut std::ffi::c_void,
) -> Result<
    (
        xr::Session<xr::OpenGL>,
        xr::FrameWaiter,
        xr::FrameStream<xr::OpenGL>,
    ),
    String,
> {
    let info = xr::opengl::SessionCreateInfo::Windows {
        h_dc: dc as isize,
        h_glrc: glrc as isize,
    };
    // SAFETY: `dc` and `glrc` are the device context and the WGL context
    // current on this thread, read just now and checked non-null by the
    // caller, which holds a `Gl` for that context (so it stays current and
    // alive while the session lives: the session is dropped before the
    // context, by `XrOutput`'s field order and the app's stack). The
    // graphics requirements were asked for first, as the binding requires.
    let made = unsafe { instance.create_session::<xr::OpenGL>(system, &info) };
    made.map_err(|e| said("making the session", e))
}

#[cfg(not(windows))]
fn create_session(
    _instance: &xr::Instance,
    _system: xr::SystemId,
    _dc: *mut std::ffi::c_void,
    _glrc: *mut std::ffi::c_void,
) -> Result<
    (
        xr::Session<xr::OpenGL>,
        xr::FrameWaiter,
        xr::FrameStream<xr::OpenGL>,
    ),
    String,
> {
    Err("VR output is built for Windows' OpenGL (WGL) only so far".to_string())
}
