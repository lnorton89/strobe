// ============================================================================
// Module:       strobe_gfx::gl
// Description:  The only unsafe code in the workspace: safe one-call wrappers
//               over glow, and owning handles that free GL objects on drop.
//
// Dependencies: glow; submodules context, window (glutin context creation),
//               xr (OpenXR, the `xr` feature)
// ============================================================================

//! The GL boundary.
//!
//! Every `glow` method is `unsafe`, because a GL call is only defined when
//! a context is current on the calling thread and every handle passed in
//! came from that context. This module is where those two facts are
//! established once, so nothing above it needs the keyword:
//!
//! - A [`Gl`] is only ever built by [`context`], from a context it has
//!   just made current on this thread, and `Gl` is `!Send` — it cannot
//!   reach a thread where the context is not current. That is the
//!   invariant every `// SAFETY:` comment below leans on.
//! - Every object GL allocates (program, texture, framebuffer, vertex
//!   array, buffer, fence) is held by an owning type here whose `Drop` releases it
//!   through the same `Gl`, so an early return cannot leak GPU memory.
//!
//! - **The frame loop asks the driver nothing (D497).** A state query
//!   (`glGet*`, `glIsEnabled`, `glGetError`, a compile status or log, a
//!   uniform location, a framebuffer's completeness) is a round trip that
//!   can stall the pipeline, so
//!   each one goes through a leaf that counts it, and [`Gl::state_queries`]
//!   lets a test prove the count stops moving once a scene plays. The
//!   asynchronous polls a timer or a fence is built on (a query object's
//!   result once it is available, `GL_GPU_DISJOINT_EXT`, a zero-timeout
//!   `glClientWaitSync`) and the at-most-once-a-second reset poll are not
//!   counted: they are how the frame avoids waiting.
//!
//! - **Every context is primed once (D311).** [`Gl::from_loader`], the one
//!   place a `Gl` is built, runs [`prime`] before returning: one tiny draw
//!   into a 16x16 target, because AMD's WGL driver drops draws into large
//!   targets until a context has drawn into a small one. Nothing else has to
//!   remember to do it.
//!
//! - **A lost context is never touched again.** [`Gl::mark_lost`] sets a flag
//!   shared by every clone of the `Gl`, and every owning type's `Drop` then
//!   skips its delete call. Once a context has been reset or destroyed, a
//!   GL call can fault inside the driver (on Windows the ICD may be gone
//!   entirely), and the driver frees a destroyed context's objects anyway.
//!   See [`Gl::reset_status`] for how a loss is detected.
//!
//! Each wrapper holds exactly one unsafe call and nothing else; argument
//! checking and conversions happen outside the block. GL itself validates
//! enums and handles and reports misuse through `glGetError` rather than
//! undefined behaviour, so the remaining obligation for each call is the
//! current-context invariant plus, for the few calls that take a pointer,
//! the length of the slice behind it — stated where it applies.

#[cfg(feature = "native")]
pub mod angle;
#[cfg(feature = "native")]
pub mod context;
pub mod debug;
pub mod prime;
pub mod trace;
#[cfg(feature = "native")]
pub mod window;
#[cfg(feature = "xr")]
pub mod xr;

use crate::helper::{LinkHelper, Request, Ticket};
use crate::progcache::{Binary, ProgramCache};
use glow::HasContext;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
#[cfg(feature = "native")]
use std::ffi::{CStr, CString};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

/// What [`Gl::withhold_completion`] was told.
#[derive(Debug, Clone)]
struct Withheld {
    marker: String,
    limit: std::time::Duration,
}

/// A current GL context, usable from the thread it is current on.
#[derive(Clone)]
pub struct Gl {
    raw: Arc<glow::Context>,
    /// `glGetGraphicsResetStatus` (or its `ARB`/`KHR`/`EXT` form), when the
    /// driver has one. glow 0.17 does not wrap it.
    reset: Option<ResetAddress>,
    /// `glTexSubImage1D`, which glow does not wrap, so the 1D audio textures
    /// are updated in place (G-12). `None` on GLES and the browser, which
    /// have no 1D textures, or when the loader has no such entry point.
    sub_image_1d: Option<SubImage1dAddress>,
    /// Set once the context is known to be lost; shared by every clone, so
    /// every owning type sees it. `Rc` because `Gl` is `!Send` anyway.
    lost: Rc<Cell<bool>>,
    /// How many shader stages this context has been asked to compile; shared
    /// by every clone. A plain counter (no driver query), so a test can
    /// prove that nothing compiles while a scene plays.
    compiles: Rc<Cell<u64>>,
    /// How many driver state queries this context has made; shared by every
    /// clone. Counted by the query leaves themselves, so a test can prove
    /// that a playing scene asks the driver nothing (D497).
    queries: Rc<Cell<u64>>,
    /// How many GL objects this context holds; shared by every clone. A
    /// plain counter (no driver query), so a test can prove that cancelled
    /// work left nothing behind (D558).
    objects: Rc<Cell<i64>>,
    /// How many framebuffers this context has created, ever; shared by every
    /// clone. A plain counter (no driver query), so a test can prove that a
    /// recovery allocates each render target once (G-12).
    framebuffers: Rc<Cell<u64>>,
    /// The opt-in record of framebuffer traffic (`STROBE_GL_TRACE`); shared
    /// by every clone. See [`trace`].
    trace: Rc<trace::Trace>,
    /// Whether the driver compiles and links on threads of its own, so a
    /// program's completion can be polled instead of waited for (D555).
    /// Decided once, when the context is built.
    parallel: bool,
    /// A stand-in for a driver that never finishes a compile
    /// ([`Self::withhold_completion`]); shared by every clone.
    withheld: Rc<RefCell<Option<Withheld>>>,
    /// `GL_MAX_TEXTURE_SIZE`, read once when the context is built
    /// (`i32::MAX` when the driver reports no positive limit). Every texture
    /// leaf refuses a side past it before calling the driver: GL is meant to
    /// answer `GL_INVALID_VALUE`, but Mesa 24 aborts the process (stack
    /// smashing) for a side of 2^30, and below that the "texture" comes back
    /// with no storage and only a pending error to say so.
    max_texture_side: i32,
    /// Set by a test that needs every new texture refused, as a full card
    /// refuses them ([`Self::refuse_textures`]); shared by every clone.
    textures_refused: Rc<Cell<bool>>,
    /// Whether the driver hands out and takes back program binaries
    /// (`glGetProgramBinary`; at least one binary format), asked once when
    /// the context is built (G-14). Never true on the browser's WebGL.
    program_binary: bool,
    /// The on-disk program cache, when the host turned it on
    /// ([`Self::enable_program_cache`]); shared by every clone.
    cache: Rc<RefCell<Option<ProgramCache>>>,
    /// Cache hits, misses and stores so far; shared by every clone.
    cache_counts: Rc<Cell<[u64; 3]>>,
    /// Programs linked on this context, ever; shared by every clone. A
    /// plain counter, so a test can prove the frame thread linked nothing
    /// while a helper did (G-15).
    links: Rc<Cell<u64>>,
    /// The link helper, when the host started one (G-15, D996).
    helper: Rc<RefCell<Option<Rc<dyn LinkHelper>>>>,
    /// Whether the helper decides where binaries come from on this driver:
    /// a binary this presenting context made is not stored (D996).
    helper_mode: Rc<Cell<bool>>,
    /// The helper is only given the library's preparation (D1178).
    helper_for_library: Rc<Cell<bool>>,
    /// A picture is live ([`Gl::picture_is_live`]).
    live: Rc<Cell<bool>>,
    /// Whether programs submitted from now on are the library's preparation
    /// rather than a scene somebody asked for.
    background_links: Rc<Cell<bool>>,
    /// `!Send` and `!Sync`: the context is current on one thread only.
    _thread: PhantomData<*const ()>,
}

/// The address of the driver's reset-status function.
#[derive(Debug, Clone, Copy)]
struct ResetAddress(*const c_void);

/// The address of the driver's `glTexSubImage1D`.
#[derive(Debug, Clone, Copy)]
struct SubImage1dAddress(*const c_void);

/// What `glGetGraphicsResetStatus` said about the context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetStatus {
    /// `GL_NO_ERROR`: no reset has happened since the last query.
    NoError,
    /// `GL_GUILTY_CONTEXT_RESET`: this context's own work caused a reset
    /// (a shader that ran too long, a bad access).
    Guilty,
    /// `GL_INNOCENT_CONTEXT_RESET`: the GPU was reset by something else
    /// (another process, a power event) and this context lost its state.
    Innocent,
    /// `GL_UNKNOWN_CONTEXT_RESET`: reset, with no blame assigned. Also what
    /// [`Gl::reset_status`] returns without asking the driver once the
    /// context has been marked lost.
    Unknown,
    /// The driver offers no way to ask (no robustness extension), or
    /// answered with a value the specification does not define.
    Unsupported,
}

impl ResetStatus {
    const GUILTY: u32 = 0x8253;
    const INNOCENT: u32 = 0x8254;
    const UNKNOWN: u32 = 0x8255;

    /// Maps the `GLenum` a driver returned.
    pub fn from_raw(raw: u32) -> Self {
        match raw {
            glow::NO_ERROR => Self::NoError,
            Self::GUILTY => Self::Guilty,
            Self::INNOCENT => Self::Innocent,
            Self::UNKNOWN => Self::Unknown,
            _ => Self::Unsupported,
        }
    }

    /// Whether the driver reported that the context was reset: the three
    /// of [`Self::Guilty`], [`Self::Innocent`] and [`Self::Unknown`].
    pub fn is_reset(self) -> bool {
        matches!(self, Self::Guilty | Self::Innocent | Self::Unknown)
    }
}

impl std::fmt::Display for ResetStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoError => "no error",
            Self::Guilty => "guilty context reset",
            Self::Innocent => "innocent context reset",
            Self::Unknown => "unknown context reset",
            Self::Unsupported => "reset status unsupported",
        })
    }
}

/// The entry-point names to try for `glGetGraphicsResetStatus`, in order,
/// for a context of this `version` (major, minor, is ES) offering these
/// extensions. A name is tried only when the context should have it,
/// because some loaders (Mesa's `glXGetProcAddress`) hand back a stub for
/// any name they know.
#[cfg_attr(
    not(feature = "native"),
    expect(dead_code, reason = "only native contexts load entry points by name")
)]
fn reset_status_names(
    (major, minor, embedded): (u32, u32, bool),
    has_extension: impl Fn(&str) -> bool,
) -> Vec<&'static str> {
    let mut names = Vec::new();
    let core = if embedded {
        (major, minor) >= (3, 2)
    } else {
        (major, minor) >= (4, 5)
    };
    // KHR_robustness on desktop GL uses the unsuffixed name.
    if core || (!embedded && has_extension("GL_KHR_robustness")) {
        names.push("glGetGraphicsResetStatus");
    }
    if has_extension("GL_ARB_robustness") {
        names.push("glGetGraphicsResetStatusARB");
    }
    if embedded && has_extension("GL_KHR_robustness") {
        names.push("glGetGraphicsResetStatusKHR");
    }
    if has_extension("GL_EXT_robustness") {
        names.push("glGetGraphicsResetStatusEXT");
    }
    names
}

/// A framebuffer's GL name, for the trace.
#[cfg(not(target_arch = "wasm32"))]
fn framebuffer_name(fbo: glow::Framebuffer) -> u32 {
    fbo.0.get()
}

/// WebGL framebuffers are objects with no name to show; the trace (off in a
/// browser, which has no `STROBE_GL_TRACE`) records them all as 1.
#[cfg(target_arch = "wasm32")]
fn framebuffer_name(_fbo: glow::Framebuffer) -> u32 {
    1
}

/// Calls the driver's reset-status function.
fn call_reset_status(address: ResetAddress) -> u32 {
    // SAFETY: `address` was returned by the display's proc loader for an
    // entry point named `glGetGraphicsResetStatus*`, which is the C function
    // `GLenum f(void)`; the transmute only gives that address its type, and
    // function and data pointers are the same size on every platform this
    // builds for. The fn-pointer type is written without the unsafe
    // qualifier so this block holds the one operation; the call itself
    // relies on the current-context invariant (callers document that the
    // context must be current).
    let function =
        unsafe { std::mem::transmute::<*const c_void, extern "system" fn() -> u32>(address.0) };
    function()
}

/// Calls the driver's `glTexSubImage1D` for level 0 from offset 0.
fn call_sub_image_1d(address: SubImage1dAddress, width: i32, fmt: u32, ty: u32, data: &[u8]) {
    // SAFETY: `address` was returned by the display's proc loader for the
    // entry point named `glTexSubImage1D`, which is the C function
    // `void f(GLenum, GLint, GLint, GLsizei, GLenum, GLenum, const void*)`;
    // the transmute only gives that address its type. The caller checked
    // that `data` covers `width` texels of this format, and that the 1D
    // texture is bound; the current-context invariant covers the call.
    let function = unsafe {
        std::mem::transmute::<
            *const c_void,
            extern "system" fn(u32, i32, i32, i32, u32, u32, *const c_void),
        >(address.0)
    };
    function(
        glow::TEXTURE_1D,
        0,
        0,
        width,
        fmt,
        ty,
        data.as_ptr().cast::<c_void>(),
    );
}

impl std::fmt::Debug for Gl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gl").finish_non_exhaustive()
    }
}

/// A shader stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Vertex shader.
    Vertex,
    /// Fragment shader.
    Fragment,
}

impl Stage {
    fn raw(self) -> u32 {
        match self {
            Self::Vertex => glow::VERTEX_SHADER,
            Self::Fragment => glow::FRAGMENT_SHADER,
        }
    }
}

/// Why a program from [`Gl::start_link`] did not link, with the driver's
/// log for the stage at fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkFailure {
    /// The fragment shader did not compile.
    Fragment(String),
    /// The vertex shader did not compile.
    Vertex(String),
    /// Both compiled, and the link failed.
    Link(String),
}

/// When a driver finishes a program, and who finds the result (D1178).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstDraw {
    /// At the link, on the calling thread: the T480's native driver.
    Ready,
    /// On a thread of its own after the link, without saying when: ANGLE.
    /// A first draw waits for it, up to 0.9 s, and one made later does not.
    Settles,
    /// At the first draw into a target. A process reads what others finished
    /// once, when it first needs something: the RX 580's native driver.
    /// Assumed of every native driver that compiles in the background, since
    /// being wrong costs only the library's preparation some patience.
    OwnProcess,
}

/// A texture's storage format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// 8 bits per channel.
    Rgba8,
    /// 16-bit float per channel.
    Rgba16f,
    /// 32-bit float per channel.
    Rgba32f,
    /// One 8-bit channel.
    R8,
}

impl Format {
    /// `(internal format, format, type)`.
    fn raw(self) -> (i32, u32, u32) {
        match self {
            Self::Rgba8 => (glow::RGBA8 as i32, glow::RGBA, glow::UNSIGNED_BYTE),
            Self::Rgba16f => (glow::RGBA16F as i32, glow::RGBA, glow::HALF_FLOAT),
            Self::Rgba32f => (glow::RGBA32F as i32, glow::RGBA, glow::FLOAT),
            Self::R8 => (glow::R8 as i32, glow::RED, glow::UNSIGNED_BYTE),
        }
    }

    /// The format's name, for the trace and for reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Rgba8 => "RGBA8",
            Self::Rgba16f => "RGBA16F",
            Self::Rgba32f => "RGBA32F",
            Self::R8 => "R8",
        }
    }

    /// Bytes per texel of the upload/readback type.
    pub fn bytes_per_texel(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Rgba16f => 8,
            Self::Rgba32f => 16,
            Self::R8 => 1,
        }
    }
}

/// Texture sampling state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sampling {
    /// Wrap mode: `glow::REPEAT`, `CLAMP_TO_EDGE` or `MIRRORED_REPEAT`.
    pub wrap: u32,
    /// Minification filter.
    pub min: u32,
    /// Magnification filter.
    pub mag: u32,
}

impl Sampling {
    /// Linear filtering, edge clamped.
    pub const LINEAR_CLAMP: Self = Self {
        wrap: glow::CLAMP_TO_EDGE,
        min: glow::LINEAR,
        mag: glow::LINEAR,
    };
}

/// What GL reports about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// `GL_VERSION`.
    pub version: String,
    /// `GL_RENDERER`.
    pub renderer: String,
    /// `GL_VENDOR`.
    pub vendor: String,
    /// Major, minor, and whether this is OpenGL ES.
    pub parsed: (u32, u32, bool),
    /// Whether float color attachments are renderable on an ES context.
    pub es_float_render: bool,
    /// Whether 32-bit float textures filter linearly on an ES context
    /// (`OES_texture_float_linear`); GLES 3.0 filters only 16-bit floats.
    pub es_float_linear: bool,
    /// `GL_MAX_TEXTURE_SIZE`.
    pub max_texture_size: i32,
    /// `GL_MAX_TEXTURE_IMAGE_UNITS`: how many textures one fragment shader
    /// may sample.
    pub max_texture_units: i32,
    /// Whether `GL_TIME_ELAPSED` queries work: core in desktop GL 3.3 (or
    /// `ARB_timer_query`), and `EXT_disjoint_timer_query` on ES.
    pub gpu_timer: bool,
    /// Whether the driver can compile and link in the background
    /// (`KHR_parallel_shader_compile` or `ARB_parallel_shader_compile`), so
    /// a program's completion can be polled rather than waited for (G-08).
    pub parallel_compile: bool,
    /// Whether the driver gives out and takes back program binaries, so a
    /// compiled program can be kept on disk (G-14).
    pub program_binary: bool,
}

/// What a context has bound, as [`Gl::bindings`] reads it. Object names are
/// GL's raw integers (0 is "none" / the default framebuffer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bindings {
    /// `GL_DRAW_FRAMEBUFFER_BINDING`.
    pub draw_framebuffer: i32,
    /// `GL_READ_FRAMEBUFFER_BINDING`.
    pub read_framebuffer: i32,
    /// `GL_CURRENT_PROGRAM`.
    pub program: i32,
    /// `GL_VERTEX_ARRAY_BINDING`.
    pub vertex_array: i32,
    /// `GL_ACTIVE_TEXTURE` (an enum: `GL_TEXTURE0` + unit).
    pub active_texture: i32,
    /// `GL_TEXTURE_BINDING_2D` on the active unit.
    pub texture_2d: i32,
    /// `GL_UNPACK_ALIGNMENT`.
    pub unpack_alignment: i32,
}

impl Bindings {
    /// What a context holds when it is first made current: nothing bound,
    /// unit 0 active, the unpack alignment GL starts with (4).
    pub const FRESH: Self = Self {
        draw_framebuffer: 0,
        read_framebuffer: 0,
        program: 0,
        vertex_array: 0,
        active_texture: glow::TEXTURE0 as i32,
        texture_2d: 0,
        unpack_alignment: 4,
    };
}

/// The bytes a `width` x `height` image of `bytes_per_texel` occupies,
/// tightly packed (a negative side counts as zero), or `None` when that does
/// not fit in a `usize`.
///
/// Every length check a pointer-taking leaf's `SAFETY` comment leans on is
/// made with this. Plain multiplication wraps in a release build (and
/// panics in a debug one): a 2^30 x 2^30 `RGBA32F` texture "needs" 2^64
/// bytes, which wraps to 0, so an empty slice would have passed the check
/// for a call that reads far more. On wasm32, where `usize` is 32 bits, an
/// RGBA8 picture of 32768 x 32768 wraps the same way.
fn byte_len(width: i32, height: i32, bytes_per_texel: usize) -> Option<usize> {
    let side = |n: i32| usize::try_from(n.max(0)).ok();
    side(width)?
        .checked_mul(side(height)?)?
        .checked_mul(bytes_per_texel)
}

/// `GL_GPU_DISJOINT_EXT`: set when a timer result may be garbage because
/// the GPU was reset or throttled (the ES extension's one extra query).
const GPU_DISJOINT_EXT: u32 = 0x8FBB;

impl Gl {
    /// Builds a `Gl` from a proc-address loader. Only [`context`] and
    /// [`window`] call this, immediately after making the context current on
    /// this thread. The same loader that builds the glow context also looks
    /// up the reset-status function glow does not wrap.
    ///
    /// Every context in the process is built here, so this is where it is
    /// primed ([`prime::on_new_context`], D311): one draw into a small
    /// target before anyone else draws, with the GL state left as it was.
    #[cfg(feature = "native")]
    fn from_loader(mut loader: impl FnMut(&CStr) -> *const c_void) -> Self {
        let raw = context::glow_from_loader(&mut loader);
        let version = raw.version();
        let extensions = raw.supported_extensions();
        let names = reset_status_names(
            (version.major, version.minor, version.is_embedded),
            |name| extensions.contains(name),
        );
        let reset = names.iter().find_map(|name| {
            let name = CString::new(*name).ok()?;
            let address = loader(&name);
            (!address.is_null()).then_some(ResetAddress(address))
        });
        let sub_image_1d = (!version.is_embedded)
            .then(|| {
                let address = loader(c"glTexSubImage1D");
                (!address.is_null()).then_some(SubImage1dAddress(address))
            })
            .flatten();
        Self::from_glow(raw, reset, sub_image_1d)
    }

    /// Wraps a browser canvas's WebGL2 context (D524). WebGL is GLSL ES 3.00,
    /// the dialect the ANGLE path already speaks, so the player runs on it
    /// unchanged. The browser owns the context: there is no reset-status
    /// entry point (a lost canvas raises `webglcontextlost` instead), and the
    /// context is current on the page's one thread for its whole life, which
    /// is the invariant every leaf below relies on.
    #[cfg(target_arch = "wasm32")]
    pub fn from_webgl2(context: web_sys::WebGl2RenderingContext) -> Self {
        Self::from_glow(glow::Context::from_webgl2_context(context), None, None)
    }

    /// The fields every constructor shares, then the prime (D311).
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            clippy::arc_with_non_send_sync,
            reason = "glow's WebGL context is not Send; `Gl` is !Send anyway and the Arc is \
                      only how `glow()` shares it with a painter"
        )
    )]
    fn from_glow(
        raw: glow::Context,
        reset: Option<ResetAddress>,
        sub_image_1d: Option<SubImage1dAddress>,
    ) -> Self {
        // WebGL names its extensions without the `GL_` prefix, and glow
        // enables the extension as it wraps the context (D558).
        let parallel = {
            let extensions = raw.supported_extensions();
            extensions.contains("GL_KHR_parallel_shader_compile")
                || extensions.contains("GL_ARB_parallel_shader_compile")
                || extensions.contains("KHR_parallel_shader_compile")
        } && std::env::var_os("STROBE_NO_PARALLEL_COMPILE").is_none();
        let mut gl = Self {
            raw: Arc::new(raw),
            reset,
            sub_image_1d,
            lost: Rc::new(Cell::new(false)),
            compiles: Rc::new(Cell::new(0)),
            queries: Rc::new(Cell::new(0)),
            objects: Rc::new(Cell::new(0)),
            framebuffers: Rc::new(Cell::new(0)),
            trace: Rc::new(trace::Trace::from_env()),
            parallel,
            withheld: Rc::new(RefCell::new(None)),
            max_texture_side: i32::MAX,
            textures_refused: Rc::new(Cell::new(false)),
            program_binary: false,
            cache: Rc::new(RefCell::new(None)),
            cache_counts: Rc::new(Cell::new([0; 3])),
            links: Rc::new(Cell::new(0)),
            helper: Rc::new(RefCell::new(None)),
            helper_mode: Rc::new(Cell::new(false)),
            helper_for_library: Rc::new(Cell::new(false)),
            live: Rc::new(Cell::new(false)),
            background_links: Rc::new(Cell::new(false)),
            _thread: PhantomData,
        };
        gl.max_texture_side = match gl.get_i32(glow::MAX_TEXTURE_SIZE) {
            limit if limit > 0 => limit,
            _ => i32::MAX,
        };
        // The browser's glow has no program binaries to give.
        // Asked only where the enum exists, so no stray error is left for
        // the next `glGetError`: core since GL 4.1 and ES 3.0, or the ARB
        // extension.
        let has_binaries = {
            let version = gl.raw.version();
            let extensions = gl.raw.supported_extensions();
            version.is_embedded
                || (version.major, version.minor) >= (4, 1)
                || extensions.contains("GL_ARB_get_program_binary")
        };
        gl.program_binary = !cfg!(target_arch = "wasm32")
            && has_binaries
            && gl.get_i32(glow::NUM_PROGRAM_BINARY_FORMATS) > 0;
        if parallel {
            // As many compiler threads as the driver will give. Its default
            // is its own choice, and may be none.
            gl.max_shader_compiler_threads(u32::MAX);
        }
        prime::on_new_context(&gl);
        gl
    }

    fn max_shader_compiler_threads(&self, count: u32) {
        // SAFETY: current-context invariant; called only when the context
        // reported KHR_ or ARB_parallel_shader_compile, whose entry point
        // glow loaded with the context.
        unsafe { self.raw.max_shader_compiler_threads(count) }
    }

    /// Whether this context compiles and links in the background (D555):
    /// [`Self::start_link`] then returns before the driver is done, and
    /// [`Self::link_finished`] says when it is.
    pub fn compiles_in_parallel(&self) -> bool {
        self.parallel
    }

    /// Treats this context as one that links on the calling thread, as the
    /// T480's native driver does (G-15, D994): the same effect as starting
    /// with `STROBE_NO_PARALLEL_COMPILE` set, for a test or a bench that
    /// must measure the blocking path on a driver that has the extension.
    pub fn force_blocking_compile(&mut self) {
        self.parallel = false;
    }

    /// Refuses every new texture from now on, or stops refusing: what a card
    /// with no memory left does, for a test of what happens then.
    pub fn refuse_textures(&self, refuse: bool) {
        self.textures_refused.set(refuse);
    }

    /// Whether this is an OpenGL ES context (ANGLE, or the headless GLES
    /// context). glow parsed the version once when the context was loaded,
    /// so this asks the driver nothing.
    pub fn is_embedded(&self) -> bool {
        self.raw.version().is_embedded
    }

    /// Records that this context is lost (reset, destroyed, or no longer
    /// current anywhere). From now on no owning type calls into GL when it
    /// is dropped: the driver releases a destroyed context's objects, and
    /// a delete against a dead context can fault in the ICD. Shared by
    /// every clone of this `Gl`.
    pub fn mark_lost(&self) {
        self.lost.set(true);
    }

    /// Whether [`Self::mark_lost`] was called.
    pub fn is_lost(&self) -> bool {
        self.lost.get()
    }

    /// How many shader stages [`Self::compile`] has been asked to build on
    /// this context (all clones together). A show should see this number
    /// stop moving once the scene is loaded (D161).
    pub fn shader_compiles(&self) -> u64 {
        self.compiles.get()
    }

    /// How many programs this context has linked, ever (all clones
    /// together). Stands still while a link helper does the linking.
    pub fn program_links(&self) -> u64 {
        self.links.get()
    }

    /// Whether a scene's programs are linked off this thread: the driver
    /// compiles in the background (D555), or a link helper does (G-15).
    pub fn links_off_thread(&self) -> bool {
        self.parallel || self.has_link_helper()
    }

    /// Hands the context a link helper (G-15, D996).
    pub fn attach_link_helper(&self, helper: Rc<dyn LinkHelper>) {
        *self.helper.borrow_mut() = Some(helper);
    }

    /// Lets the helper go (the host does this before the context is
    /// destroyed, and when the helper is off for good).
    pub fn detach_link_helper(&self) {
        self.helper.borrow_mut().take();
    }

    /// Whether an attached helper can still take work.
    fn helper_available(&self) -> bool {
        self.helper
            .borrow()
            .as_ref()
            .is_some_and(|helper| helper.available())
    }

    /// Whether a link helper is attached for the programs submitted now, and
    /// the cache it stores into is on.
    pub fn has_link_helper(&self) -> bool {
        if self.helper_for_library.get() && !self.background_links.get() {
            return false;
        }
        self.helper
            .borrow()
            .as_ref()
            .is_some_and(|helper| helper.available())
            && self.cache.borrow().is_some()
    }

    /// Marks this driver as one where the link helper decides where binaries
    /// come from: a binary made by this presenting context is never stored,
    /// so the next load asks the helper (D996). Set by the host when the
    /// helper path applies, whether or not the helper is running.
    pub fn set_helper_mode(&self, on: bool) {
        self.helper_mode.set(on);
    }

    /// What this driver does with a program at its first draw, as far as a
    /// link helper can know it (D1178).
    pub fn first_draw(&self) -> FirstDraw {
        match (self.parallel, self.is_embedded()) {
            (false, _) => FirstDraw::Ready,
            (true, true) => FirstDraw::Settles,
            (true, false) => FirstDraw::OwnProcess,
        }
    }

    /// Tells the context whether a picture is live that a stall would hold:
    /// a scene somebody asks for then settles before it is ready
    /// ([`FirstDraw::Settles`]).
    pub fn picture_is_live(&self, live: bool) {
        self.live.set(live);
    }

    /// Whether a program should be left to settle before its first draw.
    pub(crate) fn settles(&self) -> bool {
        self.live.get() && self.first_draw() == FirstDraw::Settles
    }

    /// Asks how `program`'s link went, which is when ANGLE hands what it
    /// compiled to the driver. Only once it is finished.
    pub(crate) fn settle_link(&self, program: &Program) {
        // Read again, with its log, when the build is finished.
        let _ = self.program_linked(program.raw);
    }

    /// Gives the helper only the library's preparation, and builds what
    /// somebody asked for here, in the driver's own background: for a driver
    /// whose finished programs a running process does not find
    /// ([`FirstDraw::OwnProcess`]), the helper would only add its time.
    pub fn helper_for_library_only(&self, only: bool) {
        self.helper_for_library.set(only);
    }

    /// Marks the programs submitted from now on as the library's
    /// preparation (the prerender, the thumbnails) rather than a scene
    /// somebody asked for, so the helper links them after any that was
    /// asked for. The host sets it around the `begin` of such a scene.
    pub fn link_in_background(&self, background: bool) {
        self.background_links.set(background);
    }

    /// Whether the programs submitted now are the library's preparation
    /// ([`Self::link_in_background`]).
    pub fn linking_in_background(&self) -> bool {
        self.background_links.get()
    }

    /// Queues a link for the helper: the program for `vertex` and `fragment`
    /// under cache key `key`. A ticket that is lost at once when there is no
    /// helper.
    /// `target` is the format of what the program will draw into.
    pub fn submit_link(&self, key: &str, vertex: &str, fragment: &str, target: Format) -> Ticket {
        let helper = self.helper.borrow().clone();
        match helper {
            Some(helper) => helper.submit(Request {
                key: key.to_string(),
                vertex: vertex.to_string(),
                fragment: fragment.to_string(),
                background: self.background_links.get(),
                // A driver that links on the calling thread finishes the
                // program there, and D996 found that drawing with one in
                // the helper has its own dangers on it.
                first_draw: (self.first_draw() == FirstDraw::OwnProcess).then_some(target),
                cache: self.cache.borrow().clone(),
            }),
            None => Ticket::lost(),
        }
    }

    /// The driver's identity (vendor, renderer, version) and whether it
    /// links on the calling thread, as one line: the helper reports it, and
    /// the app uses the helper only if it equals its own.
    pub fn driver_identity(&self) -> String {
        format!(
            "{}|{}|{}|parallel={}",
            self.get_string(glow::VENDOR),
            self.get_string(glow::RENDERER),
            self.get_string(glow::VERSION),
            self.parallel
        )
    }

    /// The link helper's whole job on its own context: compiles and links
    /// the program, fetches its binary and stores it under `key` in the
    /// cache. Blocks until the driver is done. `Err` says why nothing was
    /// stored (a compile or link error, no binary, no cache); the caller
    /// answers the request as failed.
    ///
    /// With `first_draw` the program first draws into a target of that
    /// format, under a scissor box with no pixel in it (D1178). A driver may
    /// put off finishing a program until it knows what it draws into, up to
    /// 1.4 s on an RX 580, and it keeps the result where every process finds
    /// it: made here, the show's own first draw does not wait for it. No
    /// fragment is shaded, so a shader that would never end without its
    /// uniforms cannot hang the GPU, as a one-pixel draw once did (D996).
    pub fn link_for_cache(
        &self,
        key: &str,
        vertex: &str,
        fragment: &str,
        first_draw: Option<Format>,
    ) -> Result<(), String> {
        if self.cache.borrow().is_none() {
            return Err("the program cache is off".to_string());
        }
        let vertex_stage = self.compile(Stage::Vertex, vertex)?;
        let fragment_stage = self.compile(Stage::Fragment, fragment)?;
        let program = self.start_link(&vertex_stage, &fragment_stage)?;
        let program = self
            .finish_link(program, &vertex_stage, &fragment_stage)
            .map_err(|failure| format!("{failure:?}"))?;
        let Some(binary) = self.fetch_program_binary(program.raw) else {
            return Err("the driver gave no program binary".to_string());
        };
        let stored = self.cache.borrow().as_ref().is_some_and(|cache| {
            cache.store(
                key,
                &Binary {
                    format: binary.format,
                    bytes: binary.buffer,
                },
            )
        });
        if !stored {
            return Err("the cache would not take the binary".to_string());
        }
        // With the program loaded back from what was stored, as the show will
        // load it: the RX 580's driver keeps what it finished apart for a
        // program linked from source and for the same one loaded from a
        // binary, and a draw with the first left the second to be finished
        // again.
        if let Some(format) = first_draw
            && let CacheLookup::Hit(loaded) = self.cached_program(vertex, fragment)
            && let Err(why) = self.draw_nothing_with(&loaded, format)
        {
            // The program is stored all the same; its first draw is the
            // show's then.
            log::warn!("no first draw made for {key}: {why}");
        }
        Ok(())
    }

    /// How many driver state queries this context has made (all clones
    /// together): `glGet*`, `glIsEnabled`, `glGetError`, compile and link
    /// status and logs, uniform locations, framebuffer completeness. A
    /// playing scene should see this number stop moving once it is loaded
    /// (D497); a resize makes and checks framebuffers, so it moves then. The
    /// asynchronous timer, fence and reset polls are not counted; see the
    /// module docs.
    pub fn state_queries(&self) -> u64 {
        self.queries.get()
    }

    /// How many GL objects this context holds right now, counted by the
    /// leaves that create and delete them: every kind an owning type here
    /// holds. A test's way to see that dropped work left nothing behind.
    pub fn live_objects(&self) -> i64 {
        self.objects.get()
    }

    /// How many framebuffers this context has created since it opened (all
    /// clones together), deleted ones included. A test reads the difference
    /// across an operation to see how much it allocated (G-12).
    pub fn framebuffers_created(&self) -> u64 {
        self.framebuffers.get()
    }

    /// Counts one driver state query. Every leaf that makes one calls this
    /// first; `strobe_conventions::driver_queries` fails the build for one
    /// that does not.
    fn count_query(&self) {
        self.queries.set(self.queries.get() + 1);
    }

    /// Starts recording every framebuffer bind, viewport, clear, draw,
    /// blit, read-back and texture allocation, in order, whatever
    /// `STROBE_GL_TRACE` says. [`Self::trace_take`] returns them. For tests
    /// of where the renderer draws (D296).
    pub fn trace_capture(&self) {
        self.trace.capture();
    }

    /// The events recorded since [`Self::trace_capture`] (or since the last
    /// call), in order. Empty when tracing is off.
    pub fn trace_take(&self) -> Vec<trace::Event> {
        self.trace.take()
    }

    /// The distinct events `STROBE_GL_TRACE` recorded, each with how many
    /// times it happened, one per line. Empty when tracing is off.
    pub fn trace_summary(&self) -> String {
        self.trace.summary()
    }

    /// Whether the driver exposes a reset-status query at all.
    pub fn has_reset_status(&self) -> bool {
        self.reset.is_some()
    }

    /// Asks the driver whether the context has been reset
    /// (`glGetGraphicsResetStatus`).
    ///
    /// This is a driver round trip, so it is **not** a per-frame call: make
    /// it after a failed swap, or at most once a second as a health check.
    /// The context must be current. A reset is reported once, then the query
    /// reads [`ResetStatus::NoError`] again, and a context that was not
    /// created robust may always answer `NoError`. Returns
    /// [`ResetStatus::Unknown`] without asking if the context was already
    /// marked lost, and [`ResetStatus::Unsupported`] if the driver has no
    /// such function.
    pub fn reset_status(&self) -> ResetStatus {
        if self.is_lost() {
            return ResetStatus::Unknown;
        }
        match self.reset {
            Some(address) => ResetStatus::from_raw(call_reset_status(address)),
            None => ResetStatus::Unsupported,
        }
    }

    /// The glow context, for libraries (egui's painter) that drive GL
    /// themselves.
    pub fn glow(&self) -> Arc<glow::Context> {
        Arc::clone(&self.raw)
    }

    /// Version, renderer and capability facts.
    pub fn info(&self) -> Info {
        let version = self.raw.version();
        let extensions = self.raw.supported_extensions();
        let gpu_timer = if version.is_embedded {
            extensions.contains("GL_EXT_disjoint_timer_query")
        } else {
            (version.major, version.minor) >= (3, 3) || extensions.contains("GL_ARB_timer_query")
        };
        Info {
            version: self.get_string(glow::VERSION),
            renderer: self.get_string(glow::RENDERER),
            vendor: self.get_string(glow::VENDOR),
            parsed: (version.major, version.minor, version.is_embedded),
            // WebGL names its extensions without the `GL_` prefix.
            es_float_render: extensions.contains("GL_EXT_color_buffer_float")
                || extensions.contains("EXT_color_buffer_float"),
            es_float_linear: extensions.contains("GL_OES_texture_float_linear")
                || extensions.contains("OES_texture_float_linear"),
            max_texture_size: self.get_i32(glow::MAX_TEXTURE_SIZE),
            max_texture_units: self.get_i32(glow::MAX_TEXTURE_IMAGE_UNITS),
            gpu_timer,
            program_binary: self.program_binary,
            // Compiles and links that the driver finishes on its own
            // threads, polled with `COMPLETION_STATUS_KHR` instead of
            // waited on (G-08, D555). ANGLE exposes the KHR name.
            parallel_compile: self.parallel,
        }
    }

    fn get_string(&self, name: u32) -> String {
        self.count_query();
        // SAFETY: current-context invariant (module docs); `name` is a GL
        // string enum, and glow copies the returned C string.
        unsafe { self.raw.get_parameter_string(name) }
    }

    fn get_i32(&self, name: u32) -> i32 {
        self.count_query();
        // SAFETY: current-context invariant; glow passes a stack slot of the
        // right size for a single-valued integer query.
        unsafe { self.raw.get_parameter_i32(name) }
    }

    /// The oldest pending GL error, or `None`.
    pub fn error(&self) -> Option<u32> {
        self.count_query();
        // SAFETY: current-context invariant.
        let code = unsafe { self.raw.get_error() };
        (code != glow::NO_ERROR).then_some(code)
    }

    /// Clears every pending GL error and returns how many there were. A
    /// driver may hold several error flags at once and `glGetError` returns
    /// one per call, so one call is not enough to start clean. Bounded, so a
    /// lost context that keeps reporting cannot spin.
    pub fn clear_errors(&self) -> usize {
        const MOST: usize = 16;
        (0..MOST).take_while(|_| self.error().is_some()).count()
    }

    /// Blocks until all submitted GL work has completed. Benchmarks, and the
    /// app's opt-in `STROBE_FINISH_AFTER_SWAP` experiment (D216).
    pub fn finish(&self) {
        // SAFETY: current-context invariant.
        unsafe { self.raw.finish() }
    }

    /// Submits the commands recorded so far to the driver, without waiting
    /// for them to finish. ANGLE over Vulkan needs it between passes
    /// (D1065); everything else never calls it.
    pub fn flush(&self) {
        // SAFETY: current-context invariant; takes no pointers.
        unsafe { self.raw.flush() }
    }

    /// Sets the viewport.
    pub fn viewport(&self, width: i32, height: i32) {
        let first_time = self.trace.on() && self.trace.viewport([width, height]);
        // SAFETY: current-context invariant; negative sizes are a GL error,
        // not undefined behaviour.
        unsafe { self.raw.viewport(0, 0, width, height) }
        if first_time {
            // Tracing only, and only the first time this viewport is seen:
            // a driver that clamps the viewport to the window shows here.
            let actual = self.viewport_box();
            if actual != [0, 0, width, height] {
                log::warn!(
                    target: "gl_trace",
                    "glViewport(0, 0, {width}, {height}) reads back as {actual:?}: \
                     the driver changed it"
                );
            }
        }
    }

    /// The viewport the driver holds (`GL_VIEWPORT`): `[x, y, w, h]`. A
    /// driver round trip, for diagnostics (`strobe-bench --probe`, the
    /// trace), never the frame loop.
    pub fn viewport_box(&self) -> [i32; 4] {
        self.get_i32_quad(glow::VIEWPORT)
    }

    /// The scissor box the driver holds (`GL_SCISSOR_BOX`): `[x, y, w, h]`.
    /// A context starts with a box the size of its first window. For
    /// diagnostics only.
    pub fn scissor_box(&self) -> [i32; 4] {
        self.get_i32_quad(glow::SCISSOR_BOX)
    }

    /// Whether the scissor test is on. For diagnostics only.
    pub fn scissor_enabled(&self) -> bool {
        self.count_query();
        // SAFETY: current-context invariant.
        unsafe { self.raw.is_enabled(glow::SCISSOR_TEST) }
    }

    /// Puts back a viewport read with [`Self::viewport_box`], origin
    /// included. For [`prime`], which restores what the context had.
    fn restore_viewport(&self, [x, y, width, height]: [i32; 4]) {
        if self.trace.on() {
            self.trace.viewport([width, height]);
        }
        // SAFETY: current-context invariant; the values came from the
        // driver's own GL_VIEWPORT.
        unsafe { self.raw.viewport(x, y, width, height) }
    }

    /// What the context has bound: framebuffers, program, vertex array, the
    /// active unit's 2D texture, and the unpack alignment. Seven driver
    /// round trips, for tests and diagnostics, never the frame loop.
    pub fn bindings(&self) -> Bindings {
        Bindings {
            draw_framebuffer: self.get_i32(glow::DRAW_FRAMEBUFFER_BINDING),
            read_framebuffer: self.get_i32(glow::READ_FRAMEBUFFER_BINDING),
            program: self.get_i32(glow::CURRENT_PROGRAM),
            vertex_array: self.get_i32(glow::VERTEX_ARRAY_BINDING),
            active_texture: self.get_i32(glow::ACTIVE_TEXTURE),
            texture_2d: self.get_i32(glow::TEXTURE_BINDING_2D),
            unpack_alignment: self.get_i32(glow::UNPACK_ALIGNMENT),
        }
    }

    /// The largest viewport the driver allows (`GL_MAX_VIEWPORT_DIMS`).
    /// For diagnostics only.
    pub fn max_viewport_dims(&self) -> [i32; 2] {
        let [w, h, ..] = self.get_i32_quad(glow::MAX_VIEWPORT_DIMS);
        [w, h]
    }

    fn get_i32_quad(&self, name: u32) -> [i32; 4] {
        self.count_query();
        let mut values = [0_i32; 4];
        // SAFETY: current-context invariant; `values` holds the four
        // integers the largest query used here (`GL_VIEWPORT`) writes.
        unsafe { self.raw.get_parameter_i32_slice(name, &mut values) };
        values
    }

    /// Disables blending, depth, scissor and culling: every pass writes
    /// every pixel it covers exactly once.
    pub fn plain_state(&self) {
        for cap in [
            glow::BLEND,
            glow::DEPTH_TEST,
            glow::SCISSOR_TEST,
            glow::CULL_FACE,
        ] {
            self.disable(cap);
        }
    }

    /// Limits every draw from now on to the one pixel at the origin, until
    /// [`Self::plain_state`] turns the scissor test off again. A program is
    /// still specialised for its target but shades one pixel, so priming a
    /// scene behind a show costs the driver its compile, not a frame (D1097).
    pub fn scissor_to_one_pixel(&self) {
        // SAFETY: current-context invariant; constant, valid arguments.
        unsafe {
            self.raw.enable(glow::SCISSOR_TEST);
            self.raw.scissor(0, 0, 1, 1);
        }
    }

    /// Draws with `program` into a new target of `format` with every pixel
    /// scissored away, and waits until the driver is done with it. For the
    /// link helper, which has nothing on a screen to hold up.
    fn draw_nothing_with(&self, program: &Program, format: Format) -> Result<(), String> {
        const SIDE: i32 = 8;
        let target = self.texture_2d(SIDE, SIDE, format, Sampling::LINEAR_CLAMP, None)?;
        let fbo = self.framebuffer(&target)?;
        let vao = self.vertex_array()?;
        self.plain_state();
        self.scissor_to([0, 0, 0, 0]);
        self.bind_vertex_array(&vao);
        self.bind_framebuffer(Some(&fbo));
        self.viewport(SIDE, SIDE);
        self.use_program(program);
        self.draw_fullscreen_triangle();
        self.finish();
        self.bind_framebuffer(None);
        self.plain_state();
        Ok(())
    }

    /// Limits every draw from now on to the box `[x, y, width, height]`, until
    /// [`Self::plain_state`] turns the scissor test off again: a slice of a
    /// full-screen pass (D1177).
    pub fn scissor_to(&self, [x, y, width, height]: [i32; 4]) {
        // SAFETY: current-context invariant; a negative size is a GL error,
        // not undefined behaviour, and the values are plain integers.
        unsafe {
            self.raw.enable(glow::SCISSOR_TEST);
            self.raw.scissor(x, y, width, height);
        }
    }

    fn disable(&self, cap: u32) {
        // SAFETY: current-context invariant.
        unsafe { self.raw.disable(cap) }
    }

    /// Clears the bound framebuffer's color to `rgba`.
    pub fn clear(&self, rgba: [f32; 4]) {
        self.clear_color(rgba);
        self.clear_color_bit();
    }

    fn clear_color(&self, [r, g, b, a]: [f32; 4]) {
        // SAFETY: current-context invariant.
        unsafe { self.raw.clear_color(r, g, b, a) }
    }

    fn clear_color_bit(&self) {
        if self.trace.on() {
            self.trace.clear();
        }
        // SAFETY: current-context invariant.
        unsafe { self.raw.clear(glow::COLOR_BUFFER_BIT) }
    }

    /// Draws one full-screen triangle with the bound program and VAO.
    pub fn draw_fullscreen_triangle(&self) {
        if self.trace.on() {
            self.trace.draw();
        }
        // SAFETY: current-context invariant; no vertex buffer is read, the
        // vertex shader derives positions from gl_VertexID.
        unsafe { self.raw.draw_arrays(glow::TRIANGLES, 0, 3) }
    }

    // ------------------------------------------------------------ shaders

    /// Compiles one shader stage, returning the driver's log on failure.
    pub fn compile(&self, stage: Stage, source: &str) -> Result<Shader, String> {
        self.compiles.set(self.compiles.get() + 1);
        let raw = self.create_shader(stage)?;
        let shader = Shader {
            gl: self.clone(),
            raw,
        };
        self.shader_source(raw, source);
        self.compile_shader(raw);
        if self.shader_compiled(raw) {
            Ok(shader)
        } else {
            Err(self.shader_log(raw))
        }
    }

    /// Starts compiling one shader stage and returns without asking how it
    /// went (D555). On a driver that compiles in the background the work
    /// continues on its threads. [`Self::finish_link`] reads the outcome
    /// once the program it went into is linked.
    pub fn start_compile(&self, stage: Stage, source: &str) -> Result<Shader, String> {
        self.compiles.set(self.compiles.get() + 1);
        let raw = self.create_shader(stage)?;
        let shader = Shader {
            gl: self.clone(),
            raw,
        };
        self.shader_source(raw, source);
        self.compile_shader(raw);
        Ok(shader)
    }

    /// Starts linking `vertex` and `fragment` (both from
    /// [`Self::start_compile`] or [`Self::compile`]) and returns without
    /// waiting (D555). The shaders stay attached until [`Self::finish_link`].
    pub fn start_link(&self, vertex: &Shader, fragment: &Shader) -> Result<Program, String> {
        self.links.set(self.links.get() + 1);
        let raw = self.create_program()?;
        let program = Program {
            gl: self.clone(),
            raw,
        };
        if self.program_binary && self.cache.borrow().is_some() {
            // Must come before the link for the driver to keep a binary.
            self.retrievable_hint(raw);
        }
        self.attach(raw, vertex.raw);
        self.attach(raw, fragment.raw);
        self.link_program(raw);
        Ok(program)
    }

    // ------------------------------------------------------ program cache

    /// Turns on the on-disk program cache in `dir` (G-14, D938), for this
    /// context's driver and `dialect`. Returns whether it is on: false where
    /// the driver has no program binaries, which then compile from source
    /// as before.
    pub fn enable_program_cache(&self, dir: std::path::PathBuf, dialect: &str) -> bool {
        self.open_program_cache(dir, dialect, false)
    }

    /// [`Self::enable_program_cache`] for a run that uses the link helper
    /// (and for the helper itself): the keys carry `+helper`, so the
    /// binaries the presenting context made before are never found, and the
    /// helper rebuilds them (D1058). The tag means "the helper is in use":
    /// the app and the helper both call this, and a run without the helper
    /// calls the plain one, so it neither reads nor writes these entries.
    pub fn enable_helper_program_cache(&self, dir: std::path::PathBuf, dialect: &str) -> bool {
        self.open_program_cache(dir, dialect, true)
    }

    fn open_program_cache(&self, dir: std::path::PathBuf, dialect: &str, helper: bool) -> bool {
        if !self.program_binary {
            return false;
        }
        let (vendor, renderer, version) = (
            self.get_string(glow::VENDOR),
            self.get_string(glow::RENDERER),
            self.get_string(glow::VERSION),
        );
        let cache = if helper {
            // The entries an older Strobe (or a run without the helper)
            // stored for this driver under the plain keys are retired as
            // their scenes are looked up (D1058).
            let plain = ProgramCache::new(dir.clone(), &vendor, &renderer, &version, dialect);
            ProgramCache::new(
                dir,
                &vendor,
                &renderer,
                &version,
                &format!("{dialect}+helper"),
            )
            .retiring(&plain)
        } else {
            ProgramCache::new(dir, &vendor, &renderer, &version, dialect)
        };
        *self.cache.borrow_mut() = Some(cache);
        true
    }

    /// Turns the program cache off.
    pub fn disable_program_cache(&self) {
        *self.cache.borrow_mut() = None;
    }

    /// The cache folder, when the cache is on.
    pub fn program_cache_dir(&self) -> Option<std::path::PathBuf> {
        self.cache
            .borrow()
            .as_ref()
            .map(|cache| cache.dir().to_path_buf())
    }

    /// Removes every file in the cache folder (a cold run).
    pub fn clear_program_cache(&self) {
        if let Some(cache) = self.cache.borrow().as_ref() {
            cache.clear();
        }
    }

    /// Hits, misses and stores of the program cache so far.
    pub fn program_cache_counts(&self) -> (u64, u64, u64) {
        let [hits, misses, stores] = self.cache_counts.get();
        (hits, misses, stores)
    }

    fn count_cache(&self, slot: usize) {
        let mut counts = self.cache_counts.get();
        if let Some(count) = counts.get_mut(slot) {
            *count += 1;
        }
        self.cache_counts.set(counts);
    }

    /// Looks `vertex` and `fragment` up in the program cache. A hit is a
    /// linked program built from the stored binary with no compile. Any
    /// failure (no file, a damaged one, a driver that refuses the binary) is
    /// a miss: the file is deleted and the caller compiles from source, then
    /// hands the program to [`Self::store_program`] under the returned key.
    pub fn cached_program(&self, vertex: &str, fragment: &str) -> CacheLookup {
        self.cached_program_with(vertex, fragment, None)
    }

    /// The program cache, to look binaries up on another thread (D1131).
    pub fn program_cache(&self) -> Option<crate::progcache::ProgramCache> {
        self.cache.borrow().clone()
    }

    /// [`Self::cached_program`] with the binary already in hand (the link
    /// helper's host read it when the helper stored it, D1123): the file is
    /// not read here.
    pub fn cached_program_with(
        &self,
        vertex: &str,
        fragment: &str,
        supplied: Option<crate::progcache::Preread>,
    ) -> CacheLookup {
        let watch = prime::now();
        let ms = |since: Option<std::time::Instant>| {
            since.map_or(0.0, |at| at.elapsed().as_secs_f64() * 1000.0)
        };
        let (key, binary, retire_ms, hash_ms) = {
            let guard = self.cache.borrow();
            let Some(cache) = guard.as_ref() else {
                return CacheLookup::Off;
            };
            cache.retire_legacy(vertex, fragment);
            let retire_ms = ms(watch);
            let key = cache.key(vertex, fragment);
            let hash_ms = ms(watch) - retire_ms;
            let binary = match supplied {
                Some(crate::progcache::Preread::Found(binary)) => Some(binary),
                Some(crate::progcache::Preread::Absent) => None,
                None => cache.load(&key),
            };
            (key, binary, retire_ms, hash_ms)
        };
        let read_ms = ms(watch) - retire_ms - hash_ms;
        let Some(binary) = binary else {
            self.count_cache(1);
            log::debug!(
                "program cache {key}: miss in {:.1} ms (retire legacy {retire_ms:.1}, hash {hash_ms:.1}, read {read_ms:.1})",
                ms(watch)
            );
            return CacheLookup::Miss(key);
        };
        let bytes = binary.bytes.len();
        if let Ok(raw) = self.create_program() {
            let program = Program {
                gl: self.clone(),
                raw,
            };
            let before_driver = ms(watch);
            self.give_program_binary(
                raw,
                &glow::ProgramBinary {
                    buffer: binary.bytes,
                    format: binary.format,
                },
            );
            let driver_ms = ms(watch) - before_driver;
            if self.program_linked(raw) {
                self.count_cache(0);
                log::debug!(
                    "program cache {key}: hit, {bytes} bytes, in {:.1} ms (file read {read_ms:.1}, the driver took the binary {driver_ms:.1})",
                    ms(watch)
                );
                return CacheLookup::Hit(program);
            }
        }
        // A refused binary leaves GL_INVALID_ENUM or _VALUE behind; it is
        // ours, so it is cleared before anyone else reads the flag.
        self.clear_errors();
        if let Some(cache) = self.cache.borrow().as_ref() {
            cache.remove(&key);
        }
        self.count_cache(1);
        CacheLookup::Miss(key)
    }

    /// Keeps `program`'s binary under `key` from [`Self::cached_program`].
    /// Does nothing if the driver gives none; a failed write is ignored.
    pub fn store_program(&self, key: &str, program: &Program) {
        // On a driver where the helper decides (D996), a binary made by this
        // presenting context is the kind that stalls ~200 ms at its first
        // draw on every later hit (seen on one GPU, cause unknown), so it
        // is not kept; the next load asks the helper.
        // Once the helper is off for the run (it could not start, was on
        // another driver, or was given up on) nothing else will make the
        // binary, and a stall at the first draw beats a full build at every
        // load (D1057).
        if self.helper_mode.get() && self.helper_available() {
            return;
        }
        let Some(binary) = self.fetch_program_binary(program.raw) else {
            return;
        };
        let stored = self.cache.borrow().as_ref().is_some_and(|cache| {
            cache.store(
                key,
                &Binary {
                    format: binary.format,
                    bytes: binary.buffer,
                },
            )
        });
        if stored {
            self.count_cache(2);
        }
    }

    fn retrievable_hint(&self, program: glow::Program) {
        // SAFETY: current-context invariant; only called when the driver
        // reported program binary formats.
        unsafe { self.raw.program_binary_retrievable_hint(program, true) }
    }

    fn fetch_program_binary(&self, program: glow::Program) -> Option<glow::ProgramBinary> {
        self.count_query();
        // SAFETY: current-context invariant; glow sizes the buffer from
        // GL_PROGRAM_BINARY_LENGTH before reading into it.
        unsafe { self.raw.get_program_binary(program) }
    }

    fn give_program_binary(&self, program: glow::Program, binary: &glow::ProgramBinary) {
        // SAFETY: current-context invariant; glow passes the buffer's
        // pointer and exact length, and the bytes passed a checksum.
        unsafe { self.raw.program_binary(program, binary) }
    }

    /// Makes every program whose source holds `marker` look unfinished for
    /// good, as a driver that never reports its completion would, and `limit`
    /// the time without progress before a build is overdue (D1164). For tests
    /// and `STROBE_FAULT=never-compiles:`; an empty marker withholds nothing.
    pub fn withhold_completion(&self, marker: &str, limit: std::time::Duration) {
        *self.withheld.borrow_mut() = (!marker.is_empty()).then(|| Withheld {
            marker: marker.to_string(),
            limit,
        });
    }

    /// Whether the completion of a program of `source` is withheld.
    pub(crate) fn withholds(&self, source: &str) -> bool {
        self.withheld
            .borrow()
            .as_ref()
            .is_some_and(|withheld| source.contains(&withheld.marker))
    }

    /// The limit [`Self::withhold_completion`] set, if it did.
    pub(crate) fn withheld_limit(&self) -> Option<std::time::Duration> {
        self.withheld
            .borrow()
            .as_ref()
            .map(|withheld| withheld.limit)
    }

    /// Whether the driver has finished `program`'s compile and link, so
    /// [`Self::finish_link`] will not wait. Always true on a driver that
    /// does not compile in the background, which did the work in
    /// [`Self::start_link`] already.
    ///
    /// Not counted by [`Self::state_queries`]. Like a fence's zero-timeout
    /// wait, it is how a frame avoids waiting: polled only while a scene
    /// is loading, never while one just plays (D497, D555).
    pub fn link_finished(&self, program: &Program) -> bool {
        !self.parallel || self.program_completion(program.raw)
    }

    /// Whether the driver has finished compiling `shader` (always true off a
    /// parallel-compile driver). Not counted, like [`Self::link_finished`].
    pub fn shader_finished(&self, shader: &Shader) -> bool {
        !self.parallel || self.shader_completion(shader.raw)
    }

    fn shader_completion(&self, shader: glow::Shader) -> bool {
        // SAFETY: current-context invariant; only called when the context
        // reported parallel shader compile, which defines
        // GL_COMPLETION_STATUS_KHR for shaders.
        unsafe { self.raw.get_shader_completion_status(shader) }
    }

    fn program_completion(&self, program: glow::Program) -> bool {
        // SAFETY: current-context invariant; only called when the context
        // reported parallel shader compile, which defines
        // GL_COMPLETION_STATUS_KHR for programs.
        unsafe { self.raw.get_program_completion_status(program) }
    }

    /// Reads how [`Self::start_link`] went: the linked program, or which
    /// stage failed with the driver's log. Waits for the driver if it is not
    /// done ([`Self::link_finished`] says whether it is), then detaches the
    /// shaders.
    pub fn finish_link(
        &self,
        program: Program,
        vertex: &Shader,
        fragment: &Shader,
    ) -> Result<Program, LinkFailure> {
        let linked = self.program_linked(program.raw);
        self.detach(program.raw, vertex.raw);
        self.detach(program.raw, fragment.raw);
        if linked {
            return Ok(program);
        }
        if !self.shader_compiled(fragment.raw) {
            return Err(LinkFailure::Fragment(self.shader_log(fragment.raw)));
        }
        if !self.shader_compiled(vertex.raw) {
            return Err(LinkFailure::Vertex(self.shader_log(vertex.raw)));
        }
        Err(LinkFailure::Link(self.program_log(program.raw)))
    }

    fn create_shader(&self, stage: Stage) -> Result<glow::Shader, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_shader(stage.raw()) };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    fn shader_source(&self, shader: glow::Shader, source: &str) {
        // SAFETY: current-context invariant; glow passes the &str's pointer
        // and exact length, so no terminator is read past its end.
        unsafe { self.raw.shader_source(shader, source) }
    }

    fn compile_shader(&self, shader: glow::Shader) {
        // SAFETY: current-context invariant; `shader` was created above.
        unsafe { self.raw.compile_shader(shader) }
    }

    fn shader_compiled(&self, shader: glow::Shader) -> bool {
        self.count_query();
        // SAFETY: current-context invariant.
        unsafe { self.raw.get_shader_compile_status(shader) }
    }

    fn shader_log(&self, shader: glow::Shader) -> String {
        self.count_query();
        // SAFETY: current-context invariant; glow sizes the buffer from
        // GL_INFO_LOG_LENGTH before reading.
        unsafe { self.raw.get_shader_info_log(shader) }
    }

    fn delete_shader(&self, shader: glow::Shader) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from Shader::drop.
        unsafe { self.raw.delete_shader(shader) }
    }

    /// Links a vertex and fragment shader into a program.
    pub fn link(&self, vertex: &Shader, fragment: &Shader) -> Result<Program, String> {
        self.links.set(self.links.get() + 1);
        let raw = self.create_program()?;
        let program = Program {
            gl: self.clone(),
            raw,
        };
        self.attach(raw, vertex.raw);
        self.attach(raw, fragment.raw);
        self.link_program(raw);
        let linked = self.program_linked(raw);
        self.detach(raw, vertex.raw);
        self.detach(raw, fragment.raw);
        if linked {
            Ok(program)
        } else {
            Err(self.program_log(raw))
        }
    }

    fn create_program(&self) -> Result<glow::Program, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_program() };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    fn attach(&self, program: glow::Program, shader: glow::Shader) {
        // SAFETY: current-context invariant; both objects are live.
        unsafe { self.raw.attach_shader(program, shader) }
    }

    fn detach(&self, program: glow::Program, shader: glow::Shader) {
        // SAFETY: current-context invariant; both objects are live.
        unsafe { self.raw.detach_shader(program, shader) }
    }

    fn link_program(&self, program: glow::Program) {
        // SAFETY: current-context invariant.
        unsafe { self.raw.link_program(program) }
    }

    fn program_linked(&self, program: glow::Program) -> bool {
        self.count_query();
        // SAFETY: current-context invariant.
        unsafe { self.raw.get_program_link_status(program) }
    }

    fn program_log(&self, program: glow::Program) -> String {
        self.count_query();
        // SAFETY: current-context invariant; glow sizes the buffer first.
        unsafe { self.raw.get_program_info_log(program) }
    }

    fn delete_program(&self, program: glow::Program) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from Program::drop.
        unsafe { self.raw.delete_program(program) }
    }

    /// Makes `program` current.
    pub fn use_program(&self, program: &Program) {
        self.use_raw_program(Some(program.raw));
    }

    fn use_raw_program(&self, program: Option<glow::Program>) {
        // SAFETY: current-context invariant; the handle is owned by a live
        // Program, or None for no program.
        unsafe { self.raw.use_program(program) }
    }

    /// The location of uniform `name` in `program`, if it is active.
    pub fn uniform_location(&self, program: &Program, name: &str) -> Option<glow::UniformLocation> {
        self.count_query();
        // SAFETY: current-context invariant; glow passes a NUL-terminated
        // copy of `name`.
        unsafe { self.raw.get_uniform_location(program.raw, name) }
    }

    /// Sets a float uniform on the current program.
    pub fn uniform_f32(&self, location: &glow::UniformLocation, value: f32) {
        // SAFETY: current-context invariant; the location came from the
        // program currently in use.
        unsafe { self.raw.uniform_1_f32(Some(location), value) }
    }

    /// Sets a vec2 uniform on the current program.
    pub fn uniform_vec2(&self, location: &glow::UniformLocation, [x, y]: [f32; 2]) {
        // SAFETY: as uniform_f32.
        unsafe { self.raw.uniform_2_f32(Some(location), x, y) }
    }

    /// Sets a vec3 uniform on the current program.
    pub fn uniform_vec3(&self, location: &glow::UniformLocation, [x, y, z]: [f32; 3]) {
        // SAFETY: as uniform_f32.
        unsafe { self.raw.uniform_3_f32(Some(location), x, y, z) }
    }

    /// Sets a vec4 uniform on the current program.
    pub fn uniform_vec4(&self, location: &glow::UniformLocation, [x, y, z, w]: [f32; 4]) {
        // SAFETY: as uniform_f32.
        unsafe { self.raw.uniform_4_f32(Some(location), x, y, z, w) }
    }

    /// Sets a mat3 uniform on the current program, `columns` being the nine
    /// numbers in column-major order (GL's native layout, no transpose).
    pub fn uniform_mat3(&self, location: &glow::UniformLocation, columns: &[f32; 9]) {
        // SAFETY: as uniform_f32; the array is exactly the nine floats one
        // mat3 reads.
        unsafe {
            self.raw
                .uniform_matrix_3_f32_slice(Some(location), false, columns)
        }
    }

    /// Sets an int (or sampler unit) uniform on the current program.
    pub fn uniform_i32(&self, location: &glow::UniformLocation, value: i32) {
        // SAFETY: as uniform_f32.
        unsafe { self.raw.uniform_1_i32(Some(location), value) }
    }

    // ------------------------------------------------------------ textures

    /// Allocates a 2D texture, optionally uploading `data` (tightly packed
    /// rows of `format`'s upload type).
    pub fn texture_2d(
        &self,
        width: i32,
        height: i32,
        format: Format,
        sampling: Sampling,
        data: Option<&[u8]>,
    ) -> Result<Texture, String> {
        self.check_sides(width, height)?;
        let Some(expected) = byte_len(width, height, format.bytes_per_texel()) else {
            return Err(format!(
                "a {width}x{height} {} texture is too large to address",
                format.name()
            ));
        };
        let data = match data {
            Some(bytes) if bytes.len() != expected => {
                return Err(format!(
                    "texture upload of {} bytes for a {width}x{height} texture needing {expected}",
                    bytes.len()
                ));
            }
            other => other,
        };
        if self.trace.on() {
            self.trace.texture([width, height], format.name());
        }
        let raw = self.create_texture()?;
        let texture = Texture {
            gl: self.clone(),
            raw,
            serial: next_texture_serial(),
            target: glow::TEXTURE_2D,
            width,
            height,
            format,
        };
        self.bind_texture(glow::TEXTURE_2D, Some(raw));
        let (internal, fmt, ty) = format.raw();
        self.unpack_tightly();
        self.tex_image_2d(0, [width, height], (internal, fmt, ty), data);
        self.apply_sampling(glow::TEXTURE_2D, sampling);
        Ok(texture)
    }

    /// Allocates a 1D texture (desktop GL only).
    pub fn texture_1d(
        &self,
        width: i32,
        format: Format,
        data: Option<&[u8]>,
    ) -> Result<Texture, String> {
        self.check_sides(width, 1)?;
        let Some(expected) = byte_len(width, 1, format.bytes_per_texel()) else {
            return Err(format!(
                "a 1D texture {width} texels wide is too large to address"
            ));
        };
        if data.is_some_and(|bytes| bytes.len() != expected) {
            return Err(format!("1D texture upload is not {expected} bytes"));
        }
        let raw = self.create_texture()?;
        let texture = Texture {
            gl: self.clone(),
            raw,
            serial: next_texture_serial(),
            target: glow::TEXTURE_1D,
            width,
            height: 1,
            format,
        };
        self.bind_texture(glow::TEXTURE_1D, Some(raw));
        let (internal, fmt, ty) = format.raw();
        self.unpack_tightly();
        self.tex_image_1d(width, internal, fmt, ty, data);
        self.apply_sampling(glow::TEXTURE_1D, Sampling::LINEAR_CLAMP);
        Ok(texture)
    }

    /// Allocates a cube map from six `size` x `size` RGBA8 faces, in GL's
    /// order: +X, -X, +Y, -Y, +Z, -Z. Each face is tightly packed rows,
    /// first row as GL's `TEXTURE_CUBE_MAP_*` targets read it (the top row of
    /// an ordinary image file). Sampling is linear, clamped on all three
    /// axes, with a mip chain when `mipmaps` is set.
    ///
    /// The returned [`Texture`] owns the cube map and frees it on drop (as
    /// for every texture, not at all once the context is lost). It is meant
    /// to be bound with [`Self::bind_unit`] for a `samplerCube`; uploading
    /// into it with [`Self::upload`] is not supported.
    pub fn texture_cube(
        &self,
        size: i32,
        faces: [&[u8]; 6],
        mipmaps: bool,
    ) -> Result<Texture, String> {
        self.check_sides(size, size)?;
        let expected = byte_len(size, size, Format::Rgba8.bytes_per_texel());
        let Some(expected) = expected.filter(|_| size >= 1) else {
            return Err(format!(
                "a {size}x{size} cube map is not a size GL can hold"
            ));
        };
        if faces.iter().any(|face| face.len() != expected) {
            return Err(format!(
                "a {size}x{size} cube map needs six faces of {expected} bytes"
            ));
        }
        let raw = self.create_texture()?;
        let texture = Texture {
            gl: self.clone(),
            raw,
            serial: next_texture_serial(),
            target: glow::TEXTURE_CUBE_MAP,
            width: size,
            height: size,
            format: Format::Rgba8,
        };
        self.bind_texture(glow::TEXTURE_CUBE_MAP, Some(raw));
        let (internal, fmt, ty) = Format::Rgba8.raw();
        self.unpack_tightly();
        for (index, face) in faces.iter().enumerate() {
            self.tex_image_cube_face(index as u32, size, internal, fmt, ty, face);
        }
        let min = if mipmaps {
            glow::LINEAR_MIPMAP_LINEAR
        } else {
            glow::LINEAR
        };
        let target = glow::TEXTURE_CUBE_MAP;
        self.tex_parameter(target, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        self.tex_parameter(target, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        self.tex_parameter(target, glow::TEXTURE_WRAP_R, glow::CLAMP_TO_EDGE as i32);
        self.tex_parameter(target, glow::TEXTURE_MIN_FILTER, min as i32);
        self.tex_parameter(target, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        if mipmaps {
            self.generate_mipmap(target);
        }
        Ok(texture)
    }

    fn tex_image_cube_face(
        &self,
        face: u32,
        size: i32,
        internal: i32,
        fmt: u32,
        ty: u32,
        data: &[u8],
    ) {
        // SAFETY: current-context invariant; the caller checked that `data`
        // is exactly size * size RGBA8 texels, which is all GL reads.
        unsafe {
            self.raw.tex_image_2d(
                glow::TEXTURE_CUBE_MAP_POSITIVE_X + face,
                0,
                internal,
                size,
                size,
                0,
                fmt,
                ty,
                glow::PixelUnpackData::Slice(Some(data)),
            )
        }
    }

    /// Makes linear filtering blend across cube-map face edges. Desktop GL
    /// only (GLES 3.0 always does, and rejects the enum): a per-context
    /// state, set once.
    pub fn enable_seamless_cube_maps(&self) {
        // SAFETY: current-context invariant; an unsupported capability is a
        // GL error, not undefined behaviour.
        unsafe { self.raw.enable(glow::TEXTURE_CUBE_MAP_SEAMLESS) }
    }

    /// Replaces the whole contents of a texture.
    pub fn upload(&self, texture: &Texture, data: &[u8]) -> Result<(), String> {
        if texture.target == glow::TEXTURE_CUBE_MAP {
            // The cube map's six faces are not one 2D image: the 2D upload
            // below would name a target nothing is bound to.
            return Err("a cube map's faces are set when it is made, not uploaded".to_string());
        }
        let expected = byte_len(
            texture.width,
            texture.height,
            texture.format.bytes_per_texel(),
        );
        if expected != Some(data.len()) {
            return Err(format!(
                "upload of {} bytes, texture holds {}",
                data.len(),
                expected.map_or_else(
                    || "more than can be addressed".to_owned(),
                    |n| n.to_string()
                )
            ));
        }
        self.bind_texture(texture.target, Some(texture.raw));
        let (_, fmt, ty) = texture.format.raw();
        self.unpack_tightly();
        if texture.target == glow::TEXTURE_1D {
            // glow has no `glTexSubImage1D`; the loader's own entry point
            // updates in place (G-12), and a driver without one respecifies.
            match self.sub_image_1d {
                Some(address) => call_sub_image_1d(address, texture.width, fmt, ty, data),
                None => {
                    self.tex_image_1d(texture.width, texture.format.raw().0, fmt, ty, Some(data));
                }
            }
        } else {
            self.tex_sub_image_2d((0, 0), [texture.width, texture.height], (fmt, ty), data);
        }
        Ok(())
    }

    /// Replaces `rows` whole rows of a 2D texture from row `first`, with
    /// `data` tightly packed: a picture goes up in bands, so one frame's
    /// upload is bounded (G-10).
    pub fn upload_rows(
        &self,
        texture: &Texture,
        first: i32,
        rows: i32,
        data: &[u8],
    ) -> Result<(), String> {
        if texture.target != glow::TEXTURE_2D {
            return Err("only a 2D texture takes a band of rows".to_string());
        }
        let in_range = first >= 0 && rows > 0 && first.checked_add(rows) <= Some(texture.height);
        let expected = byte_len(texture.width, rows, texture.format.bytes_per_texel());
        if !in_range || expected != Some(data.len()) {
            return Err(format!(
                "a band of {rows} rows from {first} with {} bytes does not fit a {}x{} texture",
                data.len(),
                texture.width,
                texture.height
            ));
        }
        self.bind_texture(texture.target, Some(texture.raw));
        let (_, fmt, ty) = texture.format.raw();
        self.unpack_tightly();
        self.tex_sub_image_2d((0, first), [texture.width, rows], (fmt, ty), data);
        Ok(())
    }

    /// How many mip levels a `width` x `height` texture has, down to 1x1.
    pub fn mip_level_count(width: i32, height: i32) -> u32 {
        width.max(height).max(1).ilog2() + 1
    }

    /// Allocates a 2D texture with storage for its whole mip chain and no
    /// pixels, for a picture that will send each level in bands (G-10): a
    /// texture whose levels all hold data is complete without
    /// `glGenerateMipmap`, whose one call costs a frame.
    pub fn texture_2d_mipped(
        &self,
        width: i32,
        height: i32,
        format: Format,
        sampling: Sampling,
    ) -> Result<Texture, String> {
        let texture = self.texture_2d(width, height, format, sampling, None)?;
        let (internal, fmt, ty) = format.raw();
        self.bind_texture(glow::TEXTURE_2D, Some(texture.raw));
        self.unpack_tightly();
        for level in 1..Self::mip_level_count(width, height) {
            let (w, h) = ((width >> level).max(1), (height >> level).max(1));
            self.tex_image_2d(level as i32, [w, h], (internal, fmt, ty), None);
        }
        Ok(texture)
    }

    /// A render target with a mip chain that is all zero, made without
    /// `glGenerateMipmap`: every level is allocated and sent zeros, which is
    /// what generating the chain of a target just cleared to zero would
    /// make. The generate call cost 34 to 46 ms for an empty 1920x1080
    /// target on the T480 (UHD 620), on the frame thread (D1118). The caller
    /// clears level 0 as for any target.
    pub fn texture_2d_zero_mipped(
        &self,
        width: i32,
        height: i32,
        format: Format,
        sampling: Sampling,
    ) -> Result<Texture, String> {
        let texture = self.texture_2d(width, height, format, sampling, None)?;
        let (internal, fmt, ty) = format.raw();
        self.bind_texture(glow::TEXTURE_2D, Some(texture.raw));
        self.unpack_tightly();
        let largest = byte_len(
            (width >> 1).max(1),
            (height >> 1).max(1),
            format.bytes_per_texel(),
        )
        .ok_or_else(|| "a mip level is too large to address".to_string())?;
        // Zeroed pages the allocator hands out lazily, sliced for each level.
        let zeros = vec![0_u8; largest];
        for level in 1..Self::mip_level_count(width, height) {
            let (w, h) = ((width >> level).max(1), (height >> level).max(1));
            let len = byte_len(w, h, format.bytes_per_texel())
                .ok_or_else(|| "a mip level is too large to address".to_string())?;
            self.tex_image_2d(level as i32, [w, h], (internal, fmt, ty), zeros.get(..len));
        }
        Ok(texture)
    }

    /// Sends `rows` rows of mip `level` of a texture made by
    /// [`Self::texture_2d_mipped`], from row `first`.
    pub fn upload_level_rows(
        &self,
        texture: &Texture,
        level: u32,
        first: i32,
        rows: i32,
        data: &[u8],
    ) -> Result<(), String> {
        if texture.target != glow::TEXTURE_2D {
            return Err("only a 2D texture takes a band of rows".to_string());
        }
        let width = (texture.width >> level).max(1);
        let height = (texture.height >> level).max(1);
        let in_range = first >= 0 && rows > 0 && first.checked_add(rows) <= Some(height);
        let expected = byte_len(width, rows, texture.format.bytes_per_texel());
        if !in_range || expected != Some(data.len()) {
            return Err(format!(
                "a band of {rows} rows from {first} with {} bytes does not fit level {level} \
                 ({width}x{height}) of a {}x{} texture",
                data.len(),
                texture.width,
                texture.height
            ));
        }
        self.bind_texture(texture.target, Some(texture.raw));
        let (_, fmt, ty) = texture.format.raw();
        self.unpack_tightly();
        self.tex_sub_image_2d((level as i32, first), [width, rows], (fmt, ty), data);
        Ok(())
    }

    /// Refuses a texture side GL cannot hold, negative or past
    /// `GL_MAX_TEXTURE_SIZE`, without calling the driver (see
    /// `max_texture_side`).
    fn check_sides(&self, width: i32, height: i32) -> Result<(), String> {
        if self.textures_refused.get() {
            return Err(format!("no memory for a {width}x{height} texture"));
        }
        let limit = self.max_texture_side;
        if width < 0 || height < 0 || width > limit || height > limit {
            return Err(format!(
                "a {width}x{height} texture is past this GPU's limit of {limit} pixels a side"
            ));
        }
        Ok(())
    }

    /// Makes GL read uploaded rows tightly packed, as every caller here
    /// passes them and as the length checks assume. GL's default unpack
    /// alignment is 4, which pads a row whose byte length is not a multiple
    /// of 4 (an R8 texture of odd width) and so reads past the slice. Set
    /// before each upload, not once per context, because the context is
    /// shared with egui's painter, which sets pixel-store state of its own.
    fn unpack_tightly(&self) {
        self.unpack_alignment(1);
    }

    fn unpack_alignment(&self, bytes: i32) {
        // SAFETY: current-context invariant; a pixel-store parameter is
        // plain state and reads no memory.
        unsafe { self.raw.pixel_store_i32(glow::UNPACK_ALIGNMENT, bytes) }
    }

    fn create_texture(&self) -> Result<glow::Texture, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_texture() };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    fn bind_texture(&self, target: u32, texture: Option<glow::Texture>) {
        // SAFETY: current-context invariant; the handle is owned by a live
        // Texture, or None to unbind.
        unsafe { self.raw.bind_texture(target, texture) }
    }

    fn tex_image_2d(
        &self,
        level: i32,
        [width, height]: [i32; 2],
        (internal, fmt, ty): (i32, u32, u32),
        data: Option<&[u8]>,
    ) {
        // SAFETY: current-context invariant; when `data` is Some its length
        // was checked by the caller against width * height * texel size for
        // exactly this format/type pair, computed without overflow
        // (`byte_len`), and the caller set an unpack
        // alignment of 1 (`unpack_tightly`), so rows carry no padding and GL
        // reads only inside the slice.
        unsafe {
            self.raw.tex_image_2d(
                glow::TEXTURE_2D,
                level,
                internal,
                width,
                height,
                0,
                fmt,
                ty,
                glow::PixelUnpackData::Slice(data),
            )
        }
    }

    fn tex_image_1d(&self, width: i32, internal: i32, fmt: u32, ty: u32, data: Option<&[u8]>) {
        // SAFETY: as tex_image_2d, with height 1.
        unsafe {
            self.raw.tex_image_1d(
                glow::TEXTURE_1D,
                0,
                internal,
                width,
                0,
                fmt,
                ty,
                glow::PixelUnpackData::Slice(data),
            )
        }
    }

    fn tex_sub_image_2d(
        &self,
        (level, y): (i32, i32),
        [width, height]: [i32; 2],
        (fmt, ty): (u32, u32),
        data: &[u8],
    ) {
        // SAFETY: as tex_image_2d; the caller checked the slice covers the
        // whole width * height region of this format, and that the region
        // lies inside the texture from row `y`.
        unsafe {
            self.raw.tex_sub_image_2d(
                glow::TEXTURE_2D,
                level,
                0,
                y,
                width,
                height,
                fmt,
                ty,
                glow::PixelUnpackData::Slice(Some(data)),
            )
        }
    }

    fn apply_sampling(&self, target: u32, sampling: Sampling) {
        self.tex_parameter(target, glow::TEXTURE_WRAP_S, sampling.wrap as i32);
        self.tex_parameter(target, glow::TEXTURE_WRAP_T, sampling.wrap as i32);
        self.tex_parameter(target, glow::TEXTURE_MIN_FILTER, sampling.min as i32);
        self.tex_parameter(target, glow::TEXTURE_MAG_FILTER, sampling.mag as i32);
    }

    fn tex_parameter(&self, target: u32, name: u32, value: i32) {
        // SAFETY: current-context invariant; a texture is bound to `target`.
        unsafe { self.raw.tex_parameter_i32(target, name, value) }
    }

    /// Regenerates a texture's mip chain from level 0.
    pub fn generate_mipmaps(&self, texture: &Texture) {
        self.bind_texture(texture.target, Some(texture.raw));
        self.generate_mipmap(texture.target);
    }

    fn generate_mipmap(&self, target: u32) {
        // SAFETY: current-context invariant; a texture is bound to `target`.
        unsafe { self.raw.generate_mipmap(target) }
    }

    /// Binds `texture` to texture unit `unit`.
    pub fn bind_unit(&self, unit: u32, texture: &Texture) {
        self.active_texture(unit);
        self.bind_texture(texture.target, Some(texture.raw));
    }

    fn active_texture(&self, unit: u32) {
        // SAFETY: current-context invariant; an out-of-range unit is a GL
        // error, not undefined behaviour.
        unsafe { self.raw.active_texture(glow::TEXTURE0 + unit) }
    }

    fn delete_texture(&self, texture: glow::Texture) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from Texture::drop.
        unsafe { self.raw.delete_texture(texture) }
    }

    // ------------------------------------------------------------ samplers

    /// A sampler object holding `sampling`'s wrap and filter (I-15). Bound
    /// to a unit with [`Self::bind_sampler`], it overrides the settings of
    /// whichever texture is on that unit, so one texture can be read in more
    /// than one way. GL 3.3 and ES 3.0 both have them.
    pub fn new_sampler(&self, sampling: Sampling) -> Result<Sampler, String> {
        let raw = self.create_sampler()?;
        let sampler = Sampler {
            gl: self.clone(),
            raw,
        };
        for (name, value) in [
            (glow::TEXTURE_WRAP_S, sampling.wrap),
            (glow::TEXTURE_WRAP_T, sampling.wrap),
            (glow::TEXTURE_MIN_FILTER, sampling.min),
            (glow::TEXTURE_MAG_FILTER, sampling.mag),
        ] {
            self.sampler_parameter(raw, name, value as i32);
        }
        Ok(sampler)
    }

    /// Makes `sampler` the sampler of texture unit `unit`.
    pub fn bind_sampler(&self, unit: u32, sampler: &Sampler) {
        self.bind_raw_sampler(unit, Some(sampler.raw));
    }

    /// Takes any sampler off texture unit `unit`, so the texture's own
    /// settings apply again.
    pub fn unbind_sampler(&self, unit: u32) {
        self.bind_raw_sampler(unit, None);
    }

    fn create_sampler(&self) -> Result<glow::Sampler, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_sampler() };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    fn sampler_parameter(&self, sampler: glow::Sampler, name: u32, value: i32) {
        // SAFETY: current-context invariant; `sampler` is live and an
        // invalid enum is a GL error, not undefined behaviour.
        unsafe { self.raw.sampler_parameter_i32(sampler, name, value) }
    }

    fn bind_raw_sampler(&self, unit: u32, sampler: Option<glow::Sampler>) {
        // SAFETY: current-context invariant; the handle is owned by a live
        // Sampler, or None for no sampler. A unit past the driver's limit is
        // a GL error, not undefined behaviour.
        unsafe { self.raw.bind_sampler(unit, sampler) }
    }

    fn delete_sampler(&self, sampler: glow::Sampler) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from Sampler::drop.
        unsafe { self.raw.delete_sampler(sampler) }
    }

    // ------------------------------------------------------------ framebuffers

    /// A framebuffer rendering into `texture`'s level 0.
    pub fn framebuffer(&self, texture: &Texture) -> Result<Framebuffer, String> {
        let raw = self.create_framebuffer()?;
        let fbo = Framebuffer {
            gl: self.clone(),
            raw,
        };
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, Some(raw));
        self.attach_color(texture.raw);
        let status = self.framebuffer_status();
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
        if status == glow::FRAMEBUFFER_COMPLETE {
            Ok(fbo)
        } else {
            Err(format!("framebuffer incomplete (status 0x{status:x})"))
        }
    }

    fn create_framebuffer(&self) -> Result<glow::Framebuffer, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_framebuffer() };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
            self.framebuffers.set(self.framebuffers.get() + 1);
        }
        made
    }

    fn bind_raw_framebuffer(&self, target: u32, fbo: Option<glow::Framebuffer>) {
        if self.trace.on() {
            let binding = match target {
                glow::DRAW_FRAMEBUFFER => trace::Binding::Draw,
                glow::READ_FRAMEBUFFER => trace::Binding::Read,
                _ => trace::Binding::Both,
            };
            self.trace.bind(binding, fbo.map_or(0, framebuffer_name));
        }
        // SAFETY: current-context invariant; the handle is owned by a live
        // Framebuffer, or None for the default framebuffer.
        unsafe { self.raw.bind_framebuffer(target, fbo) }
    }

    fn attach_color(&self, texture: glow::Texture) {
        // SAFETY: current-context invariant; a framebuffer is bound and the
        // texture is live.
        unsafe {
            self.raw.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            )
        }
    }

    fn framebuffer_status(&self) -> u32 {
        self.count_query();
        // SAFETY: current-context invariant.
        unsafe { self.raw.check_framebuffer_status(glow::FRAMEBUFFER) }
    }

    /// Binds `fbo` for drawing, or the default framebuffer for `None`.
    pub fn bind_framebuffer(&self, fbo: Option<&Framebuffer>) {
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, fbo.map(|f| f.raw));
    }

    /// Copies `src` (a `src_size` image) into the default framebuffer at
    /// `dst` = `[x0, y0, x1, y1]`, filtered.
    pub fn blit_to_default(&self, src: &Framebuffer, src_size: [i32; 2], dst: [i32; 4]) {
        self.bind_raw_framebuffer(glow::READ_FRAMEBUFFER, Some(src.raw));
        self.bind_raw_framebuffer(glow::DRAW_FRAMEBUFFER, None);
        self.blit(src_size, dst);
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
    }

    fn blit(&self, [w, h]: [i32; 2], [x0, y0, x1, y1]: [i32; 4]) {
        if self.trace.on() {
            self.trace.blit([w, h], [x0, y0, x1, y1]);
        }
        // SAFETY: current-context invariant; read and draw framebuffers are
        // bound by the caller.
        unsafe {
            self.raw.blit_framebuffer(
                0,
                0,
                w,
                h,
                x0,
                y0,
                x1,
                y1,
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            )
        }
    }

    /// Copies the whole of `src` (a `src_size` image) over the whole of
    /// `dst` (a `dst_size` image), scaling. `linear` filters; otherwise the
    /// nearest texel is taken, which is the only filter GL allows between
    /// 32-bit float attachments. Both framebuffers must have a colour
    /// attachment of the same kind (a float one for a float one).
    pub fn blit_between_filtered(
        &self,
        src: &Framebuffer,
        src_size: [i32; 2],
        dst: &Framebuffer,
        dst_size: [i32; 2],
        linear: bool,
    ) {
        self.bind_raw_framebuffer(glow::READ_FRAMEBUFFER, Some(src.raw));
        self.bind_raw_framebuffer(glow::DRAW_FRAMEBUFFER, Some(dst.raw));
        self.blit_scaled(src_size, dst_size, linear);
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
    }

    fn blit_scaled(&self, [sw, sh]: [i32; 2], [dw, dh]: [i32; 2], linear: bool) {
        if self.trace.on() {
            self.trace.blit([sw, sh], [0, 0, dw, dh]);
        }
        let filter = if linear { glow::LINEAR } else { glow::NEAREST };
        // SAFETY: current-context invariant; read and draw framebuffers are
        // bound by the caller.
        unsafe {
            self.raw
                .blit_framebuffer(0, 0, sw, sh, 0, 0, dw, dh, glow::COLOR_BUFFER_BIT, filter)
        }
    }

    /// Reads back `width * height` RGBA8 pixels from `fbo`, bottom row first.
    /// Empty, with nothing read, when the size is too large to address.
    pub fn read_rgba8(&self, fbo: &Framebuffer, width: i32, height: i32) -> Vec<u8> {
        let Some(bytes) = byte_len(width, height, 4) else {
            return Vec::new();
        };
        let mut pixels = vec![0_u8; bytes];
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, Some(fbo.raw));
        self.read_pixels(width, height, &mut pixels);
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
        pixels
    }

    /// Reads back `width * height` RGBA8 pixels from the default
    /// framebuffer's back buffer, bottom row first. For screenshots; call
    /// it after drawing and before the swap.
    /// Empty, with nothing read, when the size is too large to address.
    pub fn read_default_rgba8(&self, width: i32, height: i32) -> Vec<u8> {
        let Some(bytes) = byte_len(width, height, 4) else {
            return Vec::new();
        };
        let mut pixels = vec![0_u8; bytes];
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
        self.read_pixels(width, height, &mut pixels);
        pixels
    }

    fn read_pixels(&self, width: i32, height: i32, out: &mut [u8]) {
        if self.trace.on() {
            self.trace.read_pixels([width, height]);
        }
        // SAFETY: current-context invariant; `out` holds exactly
        // width * height * 4 bytes, the size GL writes for RGBA /
        // UNSIGNED_BYTE with the default pack alignment of 4.
        unsafe {
            self.raw.read_pixels(
                0,
                0,
                width,
                height,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(out)),
            )
        }
    }

    fn delete_framebuffer(&self, fbo: glow::Framebuffer) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from
        // Framebuffer::drop.
        unsafe { self.raw.delete_framebuffer(fbo) }
    }

    // ------------------------------------------------------------ timer queries

    /// A timer query object. Check [`Info::gpu_timer`] first: without it,
    /// beginning one is a GL error.
    pub fn timer_query(&self) -> Result<TimerQuery, String> {
        let raw = self.create_query()?;
        Ok(TimerQuery {
            gl: self.clone(),
            raw,
        })
    }

    fn create_query(&self) -> Result<glow::Query, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_query() };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    /// Starts timing GPU work with `query`; only one may be active.
    pub fn begin_timer(&self, query: &TimerQuery) {
        self.begin_query(glow::TIME_ELAPSED, query.raw);
    }

    fn begin_query(&self, target: u32, query: glow::Query) {
        // SAFETY: current-context invariant; the handle is owned by a live
        // TimerQuery and no other query of this target is active (the
        // caller, `GpuTimer`, begins at most one at a time).
        unsafe { self.raw.begin_query(target, query) }
    }

    /// Stops the active timer query.
    pub fn end_timer(&self) {
        self.end_query(glow::TIME_ELAPSED);
    }

    fn end_query(&self, target: u32) {
        // SAFETY: current-context invariant; ending with none active is a
        // GL error, not undefined behaviour.
        unsafe { self.raw.end_query(target) }
    }

    /// Whether `query`'s result is ready. Never waits.
    pub fn timer_ready(&self, query: &TimerQuery) -> bool {
        self.query_u32(query.raw, glow::QUERY_RESULT_AVAILABLE) != 0
    }

    /// The elapsed GPU time `query` measured, in nanoseconds, saturating at
    /// about 4.29 s. Only call after [`Self::timer_ready`] says so: this
    /// otherwise waits for the GPU.
    pub fn timer_nanoseconds(&self, query: &TimerQuery) -> u32 {
        self.query_u32(query.raw, glow::QUERY_RESULT)
    }

    fn query_u32(&self, query: glow::Query, parameter: u32) -> u32 {
        // SAFETY: current-context invariant; the handle is owned by a live
        // TimerQuery and the parameter is a query-object enum.
        unsafe { self.raw.get_query_parameter_u32(query, parameter) }
    }

    /// Whether the GPU was disturbed since the last call, so recent timer
    /// results may be garbage. Meaningful on ES (`EXT_disjoint_timer_query`);
    /// the one `glGet` a timer needs, made only when reading results.
    pub fn gpu_disjoint(&self) -> bool {
        self.disjoint_flag() != 0
    }

    /// Reads `GL_GPU_DISJOINT_EXT`. Not counted by [`Self::state_queries`]:
    /// it is part of the asynchronous timer protocol, read only alongside a
    /// result that is already available, and it never waits (D497).
    fn disjoint_flag(&self) -> i32 {
        // SAFETY: current-context invariant; glow passes a stack slot of the
        // right size for a single-valued integer query.
        unsafe { self.raw.get_parameter_i32(GPU_DISJOINT_EXT) }
    }

    fn delete_query(&self, query: glow::Query) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from
        // TimerQuery::drop.
        unsafe { self.raw.delete_query(query) }
    }

    // ------------------------------------------------------------ asynchronous readback

    /// Copies `src` (a `src_size` image) into `dst` (a `dst_size` image),
    /// filtered. Halving in steps gives an exact 2x2 box average per step.
    pub fn blit_between(
        &self,
        src: &Framebuffer,
        src_size: [i32; 2],
        dst: &Framebuffer,
        dst_size: [i32; 2],
    ) {
        self.bind_raw_framebuffer(glow::READ_FRAMEBUFFER, Some(src.raw));
        self.bind_raw_framebuffer(glow::DRAW_FRAMEBUFFER, Some(dst.raw));
        self.blit(src_size, [0, 0, dst_size[0], dst_size[1]]);
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
    }

    /// A pixel-pack buffer of `size` bytes, to receive a readback without
    /// stalling the pipeline (core in desktop GL 2.1 and in GLES 3.0).
    pub fn pack_buffer(&self, size: usize) -> Result<Buffer, String> {
        let bytes = i32::try_from(size).map_err(|e| e.to_string())?;
        let raw = self.create_buffer()?;
        let buffer = Buffer {
            gl: self.clone(),
            raw,
            size,
        };
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, Some(raw));
        self.buffer_storage(glow::PIXEL_PACK_BUFFER, bytes);
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, None);
        Ok(buffer)
    }

    fn create_buffer(&self) -> Result<glow::Buffer, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_buffer() };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    fn bind_raw_buffer(&self, target: u32, buffer: Option<glow::Buffer>) {
        // SAFETY: current-context invariant; the handle is owned by a live
        // Buffer, or None to unbind.
        unsafe { self.raw.bind_buffer(target, buffer) }
    }

    fn buffer_storage(&self, target: u32, size: i32) {
        // SAFETY: current-context invariant; a buffer is bound to `target`
        // and no client memory is read (glow's size-only variant).
        unsafe { self.raw.buffer_data_size(target, size, glow::STREAM_READ) }
    }

    fn delete_buffer(&self, buffer: glow::Buffer) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from Buffer::drop.
        unsafe { self.raw.delete_buffer(buffer) }
    }

    /// Starts reading `width * height` RGBA8 pixels of `src` into `buffer`,
    /// bottom row first. Returns at once: the copy is queued on the GPU and
    /// lands in the buffer later, so nothing here waits for it. Pair it
    /// with [`Self::fence`] and [`Self::fence_status`] to learn when it is
    /// safe to [`Self::read_buffer`].
    pub fn read_pixels_into(
        &self,
        src: &Framebuffer,
        buffer: &Buffer,
        width: i32,
        height: i32,
    ) -> Result<(), String> {
        let needed = byte_len(width, height, 4).unwrap_or(usize::MAX);
        if needed > buffer.size {
            return Err(format!(
                "readback of {width}x{height} RGBA8 pixels into a {} byte buffer",
                buffer.size
            ));
        }
        self.bind_raw_framebuffer(glow::READ_FRAMEBUFFER, Some(src.raw));
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer.raw));
        self.read_pixels_to_bound_buffer(width, height);
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, None);
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
        Ok(())
    }

    /// [`Self::read_pixels_into`] for the default framebuffer's back
    /// buffer: queues the copy and returns at once (the remote desktop's
    /// capture of the control window, D275). Call it after drawing and
    /// before the swap.
    pub fn read_default_pixels_into(
        &self,
        buffer: &Buffer,
        width: i32,
        height: i32,
    ) -> Result<(), String> {
        let needed = byte_len(width, height, 4).unwrap_or(usize::MAX);
        if needed > buffer.size {
            return Err(format!(
                "readback of {width}x{height} RGBA8 pixels into a {} byte buffer",
                buffer.size
            ));
        }
        self.bind_raw_framebuffer(glow::READ_FRAMEBUFFER, None);
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer.raw));
        self.read_pixels_to_bound_buffer(width, height);
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, None);
        self.bind_raw_framebuffer(glow::FRAMEBUFFER, None);
        Ok(())
    }

    fn read_pixels_to_bound_buffer(&self, width: i32, height: i32) {
        if self.trace.on() {
            self.trace.read_pixels([width, height]);
        }
        // SAFETY: current-context invariant; a pixel-pack buffer is bound,
        // so the pointer argument is an offset (0) into it rather than
        // client memory, and the caller checked that the buffer holds
        // width * height * 4 bytes, what GL writes for RGBA / UNSIGNED_BYTE
        // at the default pack alignment of 4.
        unsafe {
            self.raw.read_pixels(
                0,
                0,
                width,
                height,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::BufferOffset(0),
            )
        }
    }

    /// A fence that signals when the GPU has finished the work submitted
    /// before it.
    pub fn fence(&self) -> Result<Fence, String> {
        let raw = self.create_fence()?;
        // Submitted now, on the context that made it: some drivers (the
        // T480's Intel one) leave the commands before a fence unsubmitted
        // until the next swap, and a zero-timeout poll that asks for a flush
        // does not always get one (D1125).
        self.flush();
        Ok(Fence {
            gl: self.clone(),
            raw,
        })
    }

    fn create_fence(&self) -> Result<glow::Fence, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    /// Whether `fence` has signalled. A zero-timeout poll: it never waits.
    /// (It asks the driver to flush the queue first, so a fence cannot sit
    /// unsubmitted forever.)
    pub fn fence_status(&self, fence: &Fence) -> FenceStatus {
        match self.client_wait(fence.raw) {
            glow::ALREADY_SIGNALED | glow::CONDITION_SATISFIED => FenceStatus::Signaled,
            glow::TIMEOUT_EXPIRED => FenceStatus::Pending,
            _ => FenceStatus::Failed,
        }
    }

    fn client_wait(&self, fence: glow::Fence) -> u32 {
        // SAFETY: current-context invariant; the handle is owned by a live
        // Fence and the timeout is zero, so the call returns immediately.
        unsafe {
            self.raw
                .client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, 0)
        }
    }

    fn delete_fence(&self, fence: glow::Fence) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from Fence::drop.
        unsafe { self.raw.delete_sync(fence) }
    }

    /// Copies the first `out.len()` bytes of `buffer` into `out`. Returns
    /// false (leaving `out` alone) if the buffer is smaller or the driver
    /// refused to map it. **Only call after the matching fence signalled**:
    /// mapping a buffer the GPU is still writing waits for it.
    pub fn read_buffer(&self, buffer: &Buffer, out: &mut [u8]) -> bool {
        if out.len() > buffer.size {
            return false;
        }
        let Ok(length) = i32::try_from(out.len()) else {
            return false;
        };
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer.raw));
        let copied = self.copy_pack_buffer(length, out);
        self.bind_raw_buffer(glow::PIXEL_PACK_BUFFER, None);
        copied
    }

    /// Copies the bound pack buffer's first `out.len()` (= `length`) bytes
    /// by mapping it.
    #[cfg(not(target_arch = "wasm32"))]
    fn copy_pack_buffer(&self, length: i32, out: &mut [u8]) -> bool {
        let mapped = self.map_pack_buffer(length);
        let copied = !mapped.is_null();
        if copied {
            copy_from_mapped(mapped, out);
            self.unmap_pack_buffer();
        }
        copied
    }

    /// WebGL2 cannot map a buffer; `getBufferSubData` is its read of one,
    /// and after the fence has signalled it does not wait (D554).
    #[cfg(target_arch = "wasm32")]
    fn copy_pack_buffer(&self, _length: i32, out: &mut [u8]) -> bool {
        self.read_pack_buffer(out);
        true
    }

    #[cfg(target_arch = "wasm32")]
    fn read_pack_buffer(&self, out: &mut [u8]) {
        // SAFETY: current-context invariant; the buffer is bound to the
        // pack target and `read_buffer` checked `out` against its size, so
        // the copy stays inside both.
        unsafe {
            self.raw
                .get_buffer_sub_data(glow::PIXEL_PACK_BUFFER, 0, out)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn map_pack_buffer(&self, length: i32) -> *const u8 {
        // SAFETY: current-context invariant; the buffer is bound to the
        // pack target and `length` was checked against its size. The
        // returned pointer is only a value here; copy_from_mapped is the one
        // place it is read, before the buffer is unmapped.
        unsafe {
            self.raw
                .map_buffer_range(glow::PIXEL_PACK_BUFFER, 0, length, glow::MAP_READ_BIT)
                .cast_const()
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn unmap_pack_buffer(&self) {
        // SAFETY: current-context invariant; the buffer is mapped, and no
        // pointer into it is used afterwards.
        unsafe { self.raw.unmap_buffer(glow::PIXEL_PACK_BUFFER) }
    }

    // ------------------------------------------------------------ vertex arrays

    /// An empty vertex array, which core profiles require to draw at all.
    pub fn vertex_array(&self) -> Result<VertexArray, String> {
        let raw = self.create_vertex_array()?;
        Ok(VertexArray {
            gl: self.clone(),
            raw,
        })
    }

    fn create_vertex_array(&self) -> Result<glow::VertexArray, String> {
        // SAFETY: current-context invariant.
        let made = unsafe { self.raw.create_vertex_array() };
        if made.is_ok() {
            self.objects.set(self.objects.get() + 1);
        }
        made
    }

    /// Binds `vao`.
    pub fn bind_vertex_array(&self, vao: &VertexArray) {
        self.bind_raw_vertex_array(Some(vao.raw));
    }

    fn bind_raw_vertex_array(&self, vao: Option<glow::VertexArray>) {
        // SAFETY: current-context invariant; the handle is owned by a live
        // VertexArray, or None to unbind.
        unsafe { self.raw.bind_vertex_array(vao) }
    }

    fn delete_vertex_array(&self, vao: glow::VertexArray) {
        self.objects.set(self.objects.get() - 1);
        // SAFETY: current-context invariant; called once, from
        // VertexArray::drop.
        unsafe { self.raw.delete_vertex_array(vao) }
    }
}

/// A compiled shader stage. Deleted on drop (GL keeps it alive while a
/// program it is attached to exists).
#[derive(Debug)]
pub struct Shader {
    gl: Gl,
    raw: glow::Shader,
}

impl Drop for Shader {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_shader(self.raw);
        }
    }
}

/// The outcome of [`Gl::cached_program`].
#[derive(Debug)]
pub enum CacheLookup {
    /// The cache is off, or the driver keeps no binaries.
    Off,
    /// No usable binary: compile from source, then store under this key.
    Miss(String),
    /// A program linked from a stored binary.
    Hit(Program),
}

/// A linked program.
#[derive(Debug)]
pub struct Program {
    gl: Gl,
    raw: glow::Program,
}

impl Drop for Program {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_program(self.raw);
        }
    }
}

/// A texture.
#[derive(Debug)]
pub struct Texture {
    gl: Gl,
    raw: glow::Texture,
    serial: u64,
    target: u32,
    width: i32,
    height: i32,
    format: Format,
}

/// A number no other texture of this process has had. GL reuses names after
/// a delete, so a cache keyed by [`Texture::raw`] can mistake a new texture
/// for a dead one; this does not repeat.
fn next_texture_serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Texture {
    /// This texture's serial: unique for the life of the process, unlike
    /// [`Self::raw`], whose name GL may give to a later texture.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Width in texels.
    pub fn width(&self) -> i32 {
        self.width
    }

    /// Height in texels.
    pub fn height(&self) -> i32 {
        self.height
    }

    /// Storage format.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The raw handle, for egui's painter to draw as a user texture.
    pub fn raw(&self) -> glow::Texture {
        self.raw
    }

    /// This texture as a sender may share it (D570): its GL name, its target
    /// and its size.
    ///
    /// Valid only while this texture lives and the calling thread has its
    /// context current. A texture-sharing library takes it for the duration
    /// of one call and stores nothing, so the description is made and used
    /// inside a frame and never kept. Native only: a browser has no Spout
    /// or NDI to share with, and WebGL's names are not numbers.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn share(&self) -> TextureShare {
        TextureShare {
            id: self.raw.0.get(),
            target: self.target,
            width: self.width,
            height: self.height,
        }
    }
}

/// A texture described to a sender that shares GPU memory (Spout, D570).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureShare {
    /// The GL name, valid while the renderer's target lives and the frame's
    /// context is current.
    pub id: u32,
    /// The GL target: `GL_TEXTURE_2D`.
    pub target: u32,
    /// Width in texels.
    pub width: i32,
    /// Height in texels.
    pub height: i32,
}

impl Drop for Texture {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_texture(self.raw);
        }
    }
}

/// A framebuffer object.
#[derive(Debug)]
pub struct Framebuffer {
    gl: Gl,
    raw: glow::Framebuffer,
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_framebuffer(self.raw);
        }
    }
}

/// A GPU timer query object.
#[derive(Debug)]
pub struct TimerQuery {
    gl: Gl,
    raw: glow::Query,
}

impl Drop for TimerQuery {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_query(self.raw);
        }
    }
}

/// Copies `out.len()` bytes from a mapped buffer pointer.
#[cfg(not(target_arch = "wasm32"))]
fn copy_from_mapped(mapped: *const u8, out: &mut [u8]) {
    // SAFETY: the caller mapped at least `out.len()` readable bytes starting
    // at `mapped` (`Gl::read_buffer` maps exactly that many and has not yet
    // unmapped), and `out` is a distinct Rust allocation, so the ranges
    // cannot overlap.
    unsafe { std::ptr::copy_nonoverlapping(mapped, out.as_mut_ptr(), out.len()) }
}

/// A buffer object used to receive pixel readbacks.
#[derive(Debug)]
pub struct Buffer {
    gl: Gl,
    raw: glow::Buffer,
    size: usize,
}

impl Buffer {
    /// Size in bytes.
    pub fn size(&self) -> usize {
        self.size
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_buffer(self.raw);
        }
    }
}

/// A GPU fence (sync object).
#[derive(Debug)]
pub struct Fence {
    gl: Gl,
    raw: glow::Fence,
}

impl Drop for Fence {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_fence(self.raw);
        }
    }
}

/// What a zero-timeout poll of a [`Fence`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FenceStatus {
    /// The GPU has finished the work before the fence.
    Signaled,
    /// Not yet; poll again later.
    Pending,
    /// The driver could not answer (a lost context, say).
    Failed,
}

/// A sampler object: wrap and filter settings that override a bound
/// texture's own (I-15).
#[derive(Debug)]
pub struct Sampler {
    gl: Gl,
    raw: glow::Sampler,
}

impl Drop for Sampler {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_sampler(self.raw);
        }
    }
}

/// A vertex array object.
#[derive(Debug)]
pub struct VertexArray {
    gl: Gl,
    raw: glow::VertexArray,
}

impl Drop for VertexArray {
    fn drop(&mut self) {
        if !self.gl.is_lost() {
            self.gl.delete_vertex_array(self.raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(version: (u32, u32, bool), extensions: &[&str]) -> Vec<&'static str> {
        reset_status_names(version, |name| extensions.contains(&name))
    }

    #[test]
    fn the_enum_values_map_to_the_four_defined_statuses() {
        assert_eq!(ResetStatus::from_raw(0), ResetStatus::NoError, "no error");
        assert_eq!(ResetStatus::from_raw(0x8253), ResetStatus::Guilty, "guilty");
        assert_eq!(
            ResetStatus::from_raw(0x8254),
            ResetStatus::Innocent,
            "innocent"
        );
        assert_eq!(
            ResetStatus::from_raw(0x8255),
            ResetStatus::Unknown,
            "unknown"
        );
        assert_eq!(
            ResetStatus::from_raw(0x0500),
            ResetStatus::Unsupported,
            "an undefined value says nothing"
        );
    }

    #[test]
    fn only_the_three_reset_answers_count_as_a_reset() {
        for (status, reset) in [
            (ResetStatus::NoError, false),
            (ResetStatus::Guilty, true),
            (ResetStatus::Innocent, true),
            (ResetStatus::Unknown, true),
            (ResetStatus::Unsupported, false),
        ] {
            assert_eq!(status.is_reset(), reset, "{status}");
        }
    }

    #[test]
    fn desktop_gl_45_has_the_plain_name_and_an_old_driver_has_the_arb_one() {
        assert_eq!(
            names((4, 6, false), &["GL_ARB_robustness"]),
            ["glGetGraphicsResetStatus", "glGetGraphicsResetStatusARB"],
            "plain first, then ARB"
        );
        assert_eq!(
            names((3, 3, false), &["GL_ARB_robustness"]),
            ["glGetGraphicsResetStatusARB"],
            "a 3.3 core context relies on the extension"
        );
        assert!(
            names((3, 3, false), &[]).is_empty(),
            "no extension, no function"
        );
    }

    #[test]
    fn desktop_khr_robustness_uses_the_plain_name() {
        assert_eq!(
            names((3, 3, false), &["GL_KHR_robustness"]),
            ["glGetGraphicsResetStatus"],
            "KHR on desktop is unsuffixed"
        );
    }

    #[test]
    fn es_contexts_use_the_khr_or_ext_names_until_es_32() {
        assert_eq!(
            names((3, 0, true), &["GL_EXT_robustness"]),
            ["glGetGraphicsResetStatusEXT"],
            "ANGLE exposes the EXT form"
        );
        assert_eq!(
            names((3, 0, true), &["GL_KHR_robustness", "GL_EXT_robustness"]),
            ["glGetGraphicsResetStatusKHR", "glGetGraphicsResetStatusEXT"],
            "KHR before EXT"
        );
        assert_eq!(
            names((3, 2, true), &[]),
            ["glGetGraphicsResetStatus"],
            "core in ES 3.2"
        );
    }
}
