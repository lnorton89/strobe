// ============================================================================
// Module:       strobe_gfx::gl::window
// Description:  The windowed context provider: one GL context drawing to
//               several window surfaces, on native GL or on ANGLE.
//
// Dependencies: glutin (display, config, context, surface), glutin-winit
//               (window finalisation), winit (windows), glow (loading)
// ============================================================================

//! The windowed context.
//!
//! The app has two windows, a control window (egui) and an output window
//! (the show), and they share **one** GL context. Textures and render
//! targets the scene player owns are therefore visible to the egui painter
//! without any sharing set-up, and a frame is "make the context current on
//! this window's surface, draw, swap". [`WindowedContext`] is the context
//! and the display it came from; [`SwapWindow`] is a window and its
//! surface. Neither is `Send`, because the [`Gl`] inside is not.
//!
//! ## Two backends, one type
//!
//! - [`Backend::Native`] asks glutin for the platform's own GL: WGL on
//!   Windows, GLX (then EGL) on Linux, CGL on macOS, and requests an
//!   OpenGL **3.3 core** context. This is the fast path and speaks GLSL
//!   330.
//! - [`Backend::Angle`] asks for EGL and an OpenGL **ES 3.0** context. On
//!   Windows glutin loads `libEGL.dll`, which is ANGLE (GLES on Direct3D
//!   11) when ANGLE's DLLs sit next to the executable; this is the answer
//!   for laptops whose OpenGL driver is broken or missing. The identical
//!   code compiles everywhere: elsewhere it resolves to the system's EGL
//!   and a GLES 3.0 context, which is how the ES dialect is exercised on a
//!   Linux machine.
//!
//! [`GlChoice::Auto`] tries native first and falls back to ANGLE, and the
//! error says what each attempt reported. [`GlChoice::Only`] forces one.
//!
//! ## Why the display is built here and not with `DisplayBuilder`
//!
//! glutin-winit's `DisplayBuilder` takes a config *picker* that must return
//! a config, so "no config matched" can only be expressed as a panic, and
//! its API preference cannot say "EGL only" next to WGL. Building the
//! display directly costs about twenty lines and keeps both properties:
//! failures are values, and the Native and Angle backends stay distinct.
//! The one thing `DisplayBuilder` knows that matters is that WGL needs a
//! window *before* the display, which is handled below.
//!
//! ## One context, many surfaces
//!
//! A context can be made current on any surface made from the same config.
//! Every extra window is therefore created with [`finalize_window`] against
//! the first window's config (which on X11 sets the matching visual), and
//! its surface comes from that same config.
//!
//! ## Robust contexts
//!
//! Both backends first ask for `Robustness::RobustLoseContextOnReset`.
//! With it a driver that resets the GPU reports so
//! ([`super::Gl::reset_status`]) and the context then refuses further
//! work, instead of carrying on with undefined results or hanging; the
//! app's recovery (D66) rebuilds the context on that signal. If the driver
//! refuses the request (no `*_create_context_robustness`), the context is
//! created again with the default attributes, the refusal is logged, and
//! [`WindowedContext::robust`] says `false`.
//!
//! ## Vsync
//!
//! The swap interval belongs to the surface. The output window waits for
//! vertical blank; the control window does not, because two vsynced swaps
//! in one loop would halve the frame rate.

use super::Gl;
use crate::caps::Caps;
use glutin::config::{Api, Config, ConfigTemplate, ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributes, ContextAttributesBuilder, GlProfile, NotCurrentContext,
    NotCurrentGlContext, PossiblyCurrentContext, PossiblyCurrentGlContext, Robustness, Version,
};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glutin_winit::finalize_window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::ffi::CStr;
use std::fmt;
use std::num::NonZeroU32;
use std::path::Path;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

/// Which GL stack a context runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The platform's own OpenGL 3.3 core (WGL, GLX/EGL, CGL).
    Native,
    /// EGL with an OpenGL ES 3.0 context: ANGLE on Windows.
    Angle,
}

impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Native => "native (OpenGL 3.3 core)",
            Self::Angle => "ANGLE/EGL (OpenGL ES 3.0)",
        })
    }
}

impl Backend {
    fn config_api(self) -> Api {
        match self {
            Self::Native => Api::OPENGL,
            Self::Angle => Api::GLES3,
        }
    }

    fn context_attributes(
        self,
        window: RawWindowHandle,
        robustness: Robustness,
    ) -> ContextAttributes {
        match self {
            Self::Native => ContextAttributesBuilder::new()
                .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
                .with_profile(GlProfile::Core)
                .with_robustness(robustness)
                .build(Some(window)),
            Self::Angle => ContextAttributesBuilder::new()
                .with_context_api(ContextApi::Gles(Some(Version::new(3, 0))))
                .with_robustness(robustness)
                .build(Some(window)),
        }
    }

    /// The attributes of the link worker's context: this backend's API and
    /// version, the main context's robustness (a sharing pair must agree),
    /// and its share list (G-15, D996).
    fn worker_attributes(
        self,
        robustness: Robustness,
        share: &impl glutin::context::AsRawContext,
    ) -> ContextAttributes {
        match self {
            Self::Native => ContextAttributesBuilder::new()
                .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
                .with_profile(GlProfile::Core)
                .with_robustness(robustness)
                .with_sharing(share)
                .build(None),
            Self::Angle => ContextAttributesBuilder::new()
                .with_context_api(ContextApi::Gles(Some(Version::new(3, 0))))
                .with_robustness(robustness)
                .with_sharing(share)
                .build(None),
        }
    }

    fn preference(self, window: Option<RawWindowHandle>) -> DisplayApiPreference {
        match self {
            Self::Native => native_preference(window),
            Self::Angle => DisplayApiPreference::Egl,
        }
    }

    /// Whether this backend needs its first window to exist before the
    /// display does (WGL reads the pixel format from a real window).
    fn window_first(self) -> bool {
        self == Self::Native && cfg!(target_os = "windows")
    }
}

#[cfg(target_os = "windows")]
fn native_preference(window: Option<RawWindowHandle>) -> DisplayApiPreference {
    DisplayApiPreference::Wgl(window)
}

#[cfg(target_os = "macos")]
fn native_preference(window: Option<RawWindowHandle>) -> DisplayApiPreference {
    // Only WGL takes the window here; the parameter is shared across
    // platforms.
    let _ = window;
    DisplayApiPreference::Cgl
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn native_preference(window: Option<RawWindowHandle>) -> DisplayApiPreference {
    // Only WGL takes the window here; the parameter is shared across
    // platforms.
    let _ = window;
    DisplayApiPreference::GlxThenEgl(Box::new(winit::platform::x11::register_xlib_error_hook))
}

/// Gives a window its icons: `small` for the title bar and `big` for the
/// taskbar and Alt-Tab.
///
/// The split exists because of Windows. winit's `with_window_icon` sets only
/// `ICON_SMALL` there, and the taskbar and Alt-Tab read `ICON_BIG`. Without
/// that they fall back to the executable's icon, which is the generic one
/// until the release embeds a resource (T480 Task 15, D190). Setting the big
/// icon needs a Windows-only extension trait, so it lives here, in a crate
/// the Linux cross-check covers, rather than as `#[cfg(windows)]` in the
/// app. Elsewhere one icon serves every place, and the larger is used.
#[must_use]
pub fn with_icons(
    attributes: WindowAttributes,
    small: Option<winit::window::Icon>,
    big: Option<winit::window::Icon>,
) -> WindowAttributes {
    set_icons(attributes, small, big)
}

#[cfg(target_os = "windows")]
fn set_icons(
    attributes: WindowAttributes,
    small: Option<winit::window::Icon>,
    big: Option<winit::window::Icon>,
) -> WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows as _;
    attributes.with_window_icon(small).with_taskbar_icon(big)
}

#[cfg(not(target_os = "windows"))]
fn set_icons(
    attributes: WindowAttributes,
    small: Option<winit::window::Icon>,
    big: Option<winit::window::Icon>,
) -> WindowAttributes {
    attributes.with_window_icon(big.or(small))
}

/// Which backend(s) to try.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlChoice {
    /// Native first; ANGLE if native fails.
    #[default]
    Auto,
    /// Exactly this backend, failing if it cannot start.
    Only(Backend),
}

impl GlChoice {
    fn attempts(self) -> &'static [Backend] {
        match self {
            Self::Auto => &[Backend::Native, Backend::Angle],
            Self::Only(Backend::Native) => &[Backend::Native],
            Self::Only(Backend::Angle) => &[Backend::Angle],
        }
    }
}

/// Why a windowed context could not be created.
#[derive(Debug, thiserror::Error)]
#[error("{}", .attempts.join("; "))]
pub struct WindowError {
    /// One line per backend tried: which, and what it reported.
    pub attempts: Vec<String>,
}

/// ANGLE's two DLLs, which must sit beside the executable on Windows.
const ANGLE_DLLS: [&str; 2] = ["libEGL.dll", "libGLESv2.dll"];

/// The Vulkan loader ANGLE's Vulkan backend needs beside it: this ANGLE
/// fails to start Vulkan on the loader a driver installs in System32
/// (D485).
const VULKAN_LOADER: &str = "vulkan-1.dll";

/// On Windows, why ANGLE may have failed: its DLLs are not beside the
/// executable, nor the Vulkan loader when `--gl angle-vulkan` asked for
/// Vulkan. A worktree or a fresh build has none, and EGL's own error
/// ("could not open one", "initialization failed") does not say so.
fn missing_angle_dlls() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let vulkan = super::angle::chosen() == Some(super::angle::AnglePlatform::Vulkan);
    angle_hint(exe.parent()?, vulkan)
}

/// Names the ANGLE DLLs missing from `dir`, if any, with the Vulkan loader
/// when `vulkan`.
fn angle_hint(dir: &Path, vulkan: bool) -> Option<String> {
    let missing: Vec<&str> = ANGLE_DLLS
        .into_iter()
        .chain(vulkan.then_some(VULKAN_LOADER))
        .filter(|name| !dir.join(name).is_file())
        .collect();
    (!missing.is_empty()).then(|| {
        format!(
            "{} not found beside {} (the release zip ships them; \
             scripts/fetch-angle.ps1 fetches them into target\\release)",
            missing.join(" and "),
            dir.display()
        )
    })
}

/// A window and the GL surface drawing to it.
///
/// Field order is drop order: the surface goes before the window it was
/// made from.
#[derive(Debug)]
pub struct SwapWindow {
    surface: Surface<WindowSurface>,
    window: Window,
}

impl SwapWindow {
    /// The winit window.
    pub fn window(&self) -> &Window {
        &self.window
    }
}

/// One GL context, current on one window at a time.
///
/// Field order is drop order: the context goes before the config and the
/// display it was made from.
#[derive(Debug)]
pub struct WindowedContext {
    gl: Gl,
    backend: Backend,
    caps: Caps,
    robust: bool,
    context: PossiblyCurrentContext,
    config: Config,
    display: Display,
}

impl WindowedContext {
    /// Opens the context and its first window, trying backends per
    /// `choice`. The context is current on the returned window.
    pub fn open(
        event_loop: &ActiveEventLoop,
        choice: GlChoice,
        first: &WindowAttributes,
    ) -> Result<(Self, SwapWindow), WindowError> {
        let mut attempts = Vec::new();
        for &backend in choice.attempts() {
            // An ANGLE backend asked for by `--gl angle-*` that ANGLE did
            // not start on is a failure, not a quiet run on its default
            // (D485).
            let opened =
                Self::open_backend(event_loop, backend, first).and_then(|opened| match backend {
                    Backend::Angle => {
                        super::angle::check_renderer(&opened.0.caps.info.renderer).map(|()| opened)
                    }
                    Backend::Native => Ok(opened),
                });
            match opened {
                Ok(opened) => {
                    log::info!(
                        "GL backend {backend}: {} | {}",
                        opened.0.caps.info.renderer,
                        opened.0.caps.info.version
                    );
                    return Ok(opened);
                }
                Err(message) => {
                    let hint = match backend {
                        Backend::Angle => missing_angle_dlls(),
                        Backend::Native => None,
                    };
                    let message = match hint {
                        Some(hint) => format!("{message}; {hint}"),
                        None => message,
                    };
                    log::warn!("GL backend {backend} unavailable: {message}");
                    attempts.push(format!("{backend}: {message}"));
                }
            }
        }
        Err(WindowError { attempts })
    }

    fn open_backend(
        event_loop: &ActiveEventLoop,
        backend: Backend,
        first: &WindowAttributes,
    ) -> Result<(Self, SwapWindow), String> {
        let early = if backend.window_first() {
            Some(
                event_loop
                    .create_window(first.clone())
                    .map_err(|e| format!("window: {e}"))?,
            )
        } else {
            None
        };
        let early_handle = early
            .as_ref()
            .and_then(|window| window.window_handle().ok())
            .map(|handle| handle.as_raw());

        let display_handle = event_loop
            .display_handle()
            .map_err(|e| format!("display handle: {e}"))?
            .as_raw();
        let display = new_display(display_handle, backend.preference(early_handle))?;
        let opened = Self::open_on(event_loop, backend, first, early, early_handle, &display);
        if opened.is_err()
            && backend == Backend::Angle
            && let Display::Egl(egl) = &display
        {
            // ANGLE hands the same display to every attempt, and one whose
            // Direct3D device was removed stays dead until it is terminated
            // (D984): leave it ready for the next try.
            terminate_egl(egl.clone());
        }
        opened
    }

    fn open_on(
        event_loop: &ActiveEventLoop,
        backend: Backend,
        first: &WindowAttributes,
        early: Option<Window>,
        early_handle: Option<RawWindowHandle>,
        display: &Display,
    ) -> Result<(Self, SwapWindow), String> {
        let config = pick_config(display, template(backend, early_handle))?;

        let window = match early {
            Some(window) => window,
            None => finalize_window(event_loop, first.clone(), &config)
                .map_err(|e| format!("window: {e}"))?,
        };
        let handle = window
            .window_handle()
            .map_err(|e| format!("window handle: {e}"))?
            .as_raw();
        let (not_current, robust) = create_robust_context(display, &config, backend, handle)?;
        let surface = create_surface(display, &config, &window)?;
        let context = not_current
            .make_current(&surface)
            .map_err(|e| format!("make current: {e}"))?;
        let gl = Gl::from_loader(proc_loader(display));
        let caps = Caps::from_info(gl.info());
        Ok((
            Self {
                gl,
                backend,
                caps,
                robust,
                context,
                config,
                display: display.clone(),
            },
            SwapWindow { surface, window },
        ))
    }

    /// Creates another window drawing with this context.
    pub fn add_window(
        &self,
        event_loop: &ActiveEventLoop,
        attributes: WindowAttributes,
    ) -> Result<SwapWindow, String> {
        let window = finalize_window(event_loop, attributes, &self.config)
            .map_err(|e| format!("window: {e}"))?;
        let surface = create_surface(&self.display, &self.config, &window)?;
        Ok(SwapWindow { surface, window })
    }

    /// Opens a second context that shares this one's objects and starts a
    /// thread that compiles and links on it (G-15, D996), for a driver that
    /// does not compile in the background. Give the result to
    /// [`Gl::attach_link_worker`]. Fails, and the caller goes without, when
    /// the driver will not share or will not make the context current.
    ///
    /// The worker draws nothing, so it needs no surface where the platform
    /// lets a context be current without one (EGL, GLX, CGL). WGL does not,
    /// in practice: `wglMakeCurrent` with no device context failed with
    /// "the handle is invalid" on the RX 580's driver. There the worker gets
    /// a hidden 1x1 window of its own, made against the same config so its
    /// pixel format matches the main context's, and keeps it for as long as
    /// it lives.
    pub fn open_link_worker(
        &self,
        event_loop: &ActiveEventLoop,
    ) -> Result<super::worker::LinkWorker, String> {
        let robustness = if self.robust {
            Robustness::RobustLoseContextOnReset
        } else {
            Robustness::NotRobust
        };
        let attributes = self.backend.worker_attributes(robustness, &self.context);
        let not_current = create_context(&self.display, &self.config, &attributes)?;
        let display = self.display.clone();
        if self.backend.window_first() {
            let attributes = Window::default_attributes()
                .with_title("Strobe link worker")
                .with_visible(false)
                .with_decorations(false)
                .with_inner_size(winit::dpi::PhysicalSize::new(1_u32, 1_u32));
            let window = finalize_window(event_loop, attributes, &self.config)
                .map_err(|e| format!("link worker window: {e}"))?;
            let surface = create_surface(&self.display, &self.config, &window)?;
            return super::worker::LinkWorker::spawn(move || {
                let current = not_current
                    .make_current(&surface)
                    .map_err(|e| format!("make current on the worker's window: {e}"))?;
                let gl = Gl::from_loader_for_worker(|name| display.get_proc_address(name));
                Ok((
                    gl,
                    Box::new(OwnWindow {
                        _context: current,
                        _surface: surface,
                        _window: window,
                    }) as Box<dyn std::any::Any>,
                ))
            });
        }
        super::worker::LinkWorker::spawn(move || {
            let current = current_without_surface(not_current)?;
            let gl = Gl::from_loader_for_worker(|name| display.get_proc_address(name));
            Ok((gl, current))
        })
    }

    /// The context's GL functions.
    pub fn gl(&self) -> &Gl {
        &self.gl
    }

    /// The context's GL functions, mutably. Exists for one purpose:
    /// [`super::debug::enable_debug_output`] needs the unshared `Gl`, so
    /// call it right after [`Self::open`], before adding windows or giving
    /// [`Gl::glow`] to egui.
    pub fn gl_mut(&mut self) -> &mut Gl {
        &mut self.gl
    }

    /// Which backend is running.
    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// What the context can do, decided once at creation.
    pub fn caps(&self) -> &Caps {
        &self.caps
    }

    /// Whether the context was created with
    /// [`Robustness::RobustLoseContextOnReset`], so that the driver reports
    /// a reset through [`Gl::reset_status`] and then refuses further work
    /// instead of carrying on with undefined results. `false` when the
    /// driver refused the request and the context uses default attributes.
    pub fn robust(&self) -> bool {
        self.robust
    }

    /// Makes the context current on `target`'s surface.
    pub fn make_current(&self, target: &SwapWindow) -> Result<(), String> {
        self.context
            .make_current(&target.surface)
            .map_err(|e| format!("make current: {e}"))
    }

    /// Makes the context not current on this thread. Call it before
    /// dropping a context that is to be replaced by one on another backend:
    /// with a vendor-neutral GL dispatcher (glvnd on Linux) an EGL context
    /// cannot be made current while a GLX one still is, and destroying a
    /// context that is current only defers its destruction.
    pub fn release_current(&self) -> Result<(), String> {
        self.context
            .make_not_current_in_place()
            .map_err(|e| format!("release context: {e}"))
    }

    /// The EGL display this context was made on, to be ended once the
    /// context and its windows are gone ([`RetiredDisplay::terminate`]).
    /// `None` for a native WGL/GLX display, which has nothing to end.
    pub fn retired_display(&self) -> Option<RetiredDisplay> {
        if let Display::Egl(display) = &self.display {
            Some(RetiredDisplay(display.clone()))
        } else {
            None
        }
    }

    /// Presents `target`'s back buffer. The context must be current on it.
    pub fn swap_buffers(&self, target: &SwapWindow) -> Result<(), String> {
        target
            .surface
            .swap_buffers(&self.context)
            .map_err(|e| format!("swap buffers: {e}"))
    }

    /// Sets vsync for `target`'s surface, making the context current on it
    /// first (the swap interval applies to the current surface on EGL).
    pub fn set_vsync(&self, target: &SwapWindow, vsync: bool) -> Result<(), String> {
        self.make_current(target)?;
        let interval = if vsync {
            SwapInterval::Wait(NonZeroU32::MIN)
        } else {
            SwapInterval::DontWait
        };
        target
            .surface
            .set_swap_interval(&self.context, interval)
            .map_err(|e| format!("swap interval: {e}"))
    }

    /// Resizes `target`'s surface to the window's current size. A
    /// minimised window (zero area) is left alone.
    pub fn resize(&self, target: &SwapWindow) {
        let size = target.window.inner_size();
        if let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        {
            target.surface.resize(&self.context, width, height);
        }
    }
}

impl Drop for WindowedContext {
    /// Marks the context lost before it is destroyed (the fields drop after
    /// this), so a GL object that outlives it skips its delete rather than
    /// calling into a dead context, as after a reset (see
    /// [`Gl::mark_lost`]). The app drops every GL owner first (its `Stack`
    /// declares the context last); this makes that order a guarantee rather
    /// than a convention.
    fn drop(&mut self) {
        // The link worker's context shares this one's objects; it stops
        // first, while the share group is whole (G-15).
        self.gl.detach_link_worker();
        self.gl.mark_lost();
    }
}

/// An EGL display whose context is gone, kept to be terminated (R-07, D984).
///
/// ANGLE keeps one `EGLDisplay` per platform and hands the same one back to
/// every `eglGetPlatformDisplay`; it holds the Direct3D 11 device. After a
/// device removal (a driver reset) that display is dead, and a new context
/// asked of it fails at once with `EGL_BAD_CONFIG`. `eglTerminate` followed
/// by the `eglInitialize` that a new [`WindowedContext`] makes creates a new
/// device. glutin does not terminate on drop (another user of the same
/// display would lose it), so the rebuild does it, here, once its own
/// context and windows are gone: nothing else in the process uses it.
#[derive(Debug)]
pub struct RetiredDisplay(glutin::api::egl::display::Display);

impl RetiredDisplay {
    /// Terminates the display. Call after every context, surface and
    /// window made on it has been dropped.
    pub fn terminate(self) {
        terminate_egl(self.0);
    }
}

fn terminate_egl(display: glutin::api::egl::display::Display) {
    // SAFETY: the display belongs to the context that was just dropped, and
    // the caller (`RetiredDisplay::terminate`) is documented to run after
    // every object made on it is gone. The app opens one display per backend
    // and no other library in the process shares ANGLE's, so terminating it
    // cannot pull the display out from under another user; the next
    // `WindowedContext::open` initialises it again.
    unsafe { display.terminate() }
}

/// Creates the context asking for lose-context-on-reset robustness first,
/// then, if the driver refuses that, with the default attributes. Returns
/// whether the robust request was honoured. Both outcomes are logged: a
/// support report needs to say which context a machine got.
fn create_robust_context(
    display: &Display,
    config: &Config,
    backend: Backend,
    window: RawWindowHandle,
) -> Result<(NotCurrentContext, bool), String> {
    let robust = backend.context_attributes(window, Robustness::RobustLoseContextOnReset);
    match create_context(display, config, &robust) {
        Ok(context) => {
            log::info!("GL context: robust (lose context on reset), {backend}");
            Ok((context, true))
        }
        Err(refusal) => {
            log::warn!(
                "GL context: robustness refused on {backend} ({refusal}); using default attributes, so a driver reset will not be reported"
            );
            let plain = backend.context_attributes(window, Robustness::NotRobust);
            create_context(display, config, &plain).map(|context| (context, false))
        }
    }
}

/// The link worker's context and the hidden window it is current on, for a
/// platform that will not make a context current without one. Field order is
/// drop order: the context, then the surface, then the window.
struct OwnWindow {
    _context: PossiblyCurrentContext,
    _surface: Surface<WindowSurface>,
    _window: Window,
}

/// Makes `context` current on this thread with no surface, which is how the
/// link worker holds its context: it draws nothing. Returns the guard that
/// keeps the context current. The match is per platform because glutin's
/// enum has the variants its backends build for.
fn current_without_surface(context: NotCurrentContext) -> Result<Box<dyn std::any::Any>, String> {
    let made = |e: glutin::error::Error| format!("make current without a surface: {e}");
    match context {
        #[cfg(not(target_os = "macos"))]
        NotCurrentContext::Egl(context) => context
            .make_current_surfaceless()
            .map(|c| Box::new(c) as Box<dyn std::any::Any>)
            .map_err(made),
        #[cfg(windows)]
        NotCurrentContext::Wgl(context) => context
            .make_current_surfaceless()
            .map(|c| Box::new(c) as Box<dyn std::any::Any>)
            .map_err(made),
        #[cfg(all(unix, not(target_os = "macos")))]
        NotCurrentContext::Glx(context) => context
            .make_current_surfaceless()
            .map(|c| Box::new(c) as Box<dyn std::any::Any>)
            .map_err(made),
        #[cfg(target_os = "macos")]
        NotCurrentContext::Cgl(context) => context
            .make_current_surfaceless()
            .map(|c| Box::new(c) as Box<dyn std::any::Any>)
            .map_err(made),
    }
}

fn template(backend: Backend, window: Option<RawWindowHandle>) -> ConfigTemplate {
    let mut builder = ConfigTemplateBuilder::new()
        .with_api(backend.config_api())
        .with_alpha_size(0)
        .with_depth_size(0)
        .with_stencil_size(0)
        .with_transparency(false)
        .prefer_hardware_accelerated(None);
    if let Some(window) = window {
        builder = builder.compatible_with_native_window(window);
    }
    builder.build()
}

/// The best config: hardware accelerated, then the fewest samples (every
/// scene renders into its own targets, so multisampling the window's
/// back buffer only costs bandwidth).
fn pick_config(display: &Display, template: ConfigTemplate) -> Result<Config, String> {
    let configs = find_configs(display, template)?;
    configs
        .min_by_key(|config| (!config.hardware_accelerated(), config.num_samples()))
        .ok_or_else(|| "no matching framebuffer configuration".to_string())
}

fn proc_loader(display: &Display) -> impl FnMut(&CStr) -> *const std::ffi::c_void + '_ {
    |name| display.get_proc_address(name)
}

fn create_surface(
    display: &Display,
    config: &Config,
    window: &Window,
) -> Result<Surface<WindowSurface>, String> {
    let handle = window
        .window_handle()
        .map_err(|e| format!("window handle: {e}"))?
        .as_raw();
    let size = window.inner_size();
    let attributes = SurfaceAttributesBuilder::<WindowSurface>::new().build(
        handle,
        NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
        NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
    );
    new_window_surface(display, config, &attributes)
}

fn new_display(
    handle: RawDisplayHandle,
    preference: DisplayApiPreference,
) -> Result<Display, String> {
    // SAFETY: `handle` comes from the live event loop. Every
    // `WindowedContext` is created inside an event-loop callback and
    // dropped (in the app's `exiting`) before the loop returns, so the
    // display connection outlives the `Display` built on it.
    unsafe { Display::new(handle, preference) }.map_err(|e| format!("display: {e}"))
}

fn find_configs(
    display: &Display,
    template: ConfigTemplate,
) -> Result<Box<dyn Iterator<Item = Config> + '_>, String> {
    // SAFETY: the template's only native-window reference is the handle of
    // a window created just before this call and still alive during it.
    unsafe { display.find_configs(template) }.map_err(|e| format!("configs: {e}"))
}

fn create_context(
    display: &Display,
    config: &Config,
    attributes: &ContextAttributes,
) -> Result<NotCurrentContext, String> {
    // SAFETY: `config` came from `display`, and the window handle in
    // `attributes` belongs to a window that is alive for this call and is
    // kept by the returned `SwapWindow` for as long as the context lives.
    unsafe { display.create_context(config, attributes) }.map_err(|e| format!("context: {e}"))
}

fn new_window_surface(
    display: &Display,
    config: &Config,
    attributes: &glutin::surface::SurfaceAttributes<WindowSurface>,
) -> Result<Surface<WindowSurface>, String> {
    // SAFETY: the handle in `attributes` is of a live window, and the
    // surface is stored in `SwapWindow` ahead of that window, so it is
    // dropped before the window is.
    unsafe { display.create_window_surface(config, attributes) }
        .map_err(|e| format!("surface: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_tries_native_before_angle() {
        assert_eq!(
            GlChoice::Auto.attempts(),
            &[Backend::Native, Backend::Angle],
            "native first"
        );
    }

    #[test]
    fn a_forced_backend_is_the_only_attempt() {
        assert_eq!(
            GlChoice::Only(Backend::Angle).attempts(),
            &[Backend::Angle],
            "angle only"
        );
        assert_eq!(
            GlChoice::Only(Backend::Native).attempts(),
            &[Backend::Native],
            "native only"
        );
    }

    #[test]
    fn the_backends_ask_for_different_apis() {
        assert_ne!(
            Backend::Native.config_api(),
            Backend::Angle.config_api(),
            "desktop GL versus GLES"
        );
    }

    #[test]
    fn a_missing_angle_dll_is_named() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-angle-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("libEGL.dll"), b"")?;
        let hint = angle_hint(&dir, false);
        assert!(
            hint.as_deref()
                .is_some_and(|h| h.starts_with("libGLESv2.dll not found")),
            "names the one missing: {hint:?}"
        );
        std::fs::write(dir.join("libGLESv2.dll"), b"")?;
        assert_eq!(angle_hint(&dir, false), None, "both there: no hint");
        let vulkan = angle_hint(&dir, true);
        assert!(
            vulkan
                .as_deref()
                .is_some_and(|h| h.starts_with("vulkan-1.dll not found")),
            "--gl angle-vulkan also wants the loader: {vulkan:?}"
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
