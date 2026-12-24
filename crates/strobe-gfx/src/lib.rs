// ============================================================================
// Module:       strobe_gfx (library crate root)
// Description:  The GL renderer: context providers, the safe GL boundary, and
//               the scene player that runs a scene's passes each frame.
//
// Dependencies: glow, glutin; strobe-scene (what to render)
// ============================================================================

//! The renderer.
//!
//! [`gl`] is the GL boundary — the only `unsafe` in the workspace — and
//! the context providers. Everything else here is safe code over it:
//! [`caps`] decides the dialect and formats a context supports,
//! [`player`] compiles a scene and renders its passes, [`compositor`] mixes
//! two scenes' frames for a playlist transition, [`timing`] measures the
//! GPU without waiting for it, and [`adaptive`] turns that into a render
//! scale.
//!
//! The `native` feature (on by default) adds the context providers and the
//! [`offscreen`] worker. Without it the crate builds for `wasm32`, where
//! `gl::Gl::from_webgl2` wraps a browser canvas's context (D524).
//!
//! The `xr` feature (off by default, experimental) adds `gl::xr`, VR output
//! through OpenXR; [`vr`] draws what each eye sees and is always built, so
//! its geometry and program are tested everywhere (D760).

pub mod adaptive;
pub mod assets;
pub mod caps;
pub mod compositor;
#[expect(
    unsafe_code,
    reason = "the GL boundary: one safe leaf per unsafe glow call (D41, D541)"
)]
pub mod gl;
pub mod helper;
pub mod live;
mod media;
#[cfg(feature = "native")]
pub mod offscreen;
pub mod player;
pub mod post;
pub mod progcache;
pub mod readback;
#[cfg(not(target_arch = "wasm32"))]
pub mod share;
mod silence;
pub mod skip;
pub mod slices;
pub mod testcard;
pub mod timing;
pub mod vr;
pub mod vr_label;

pub use assets::{AssetProblem, MediaRequest};
pub use caps::{Caps, FloatPrecision};
pub use compositor::{
    Blend, Compositor, CompositorError, CustomLease, Layer, PendingCustom, weights,
};
#[cfg(feature = "native")]
pub use gl::context::{Api, Headless};
#[cfg(feature = "native")]
pub use gl::window::{
    Backend, GlChoice, RetiredDisplay, SwapWindow, WindowError, WindowedContext, with_icons,
};
pub use media::MEDIA_TYPE_IMAGE;
pub use player::{
    AudioTextures, FrameInputs, Handover, Mouse, Options, PICTURE_UPLOAD_BUDGET, PendingPlayer,
    PlayerError, ScenePlayer, Settle, StageEvent, set_picture_decode_delay,
    set_picture_decode_hook,
};
pub use post::{Post, PostError};
pub use silence::COMPLETION_LIMIT;
pub use testcard::{TestCard, TestCardError};
pub use timing::GpuTimer;
