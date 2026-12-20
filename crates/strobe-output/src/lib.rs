// ============================================================================
// Module:       strobe_output (library crate root)
// Description:  The seam a finished picture leaves the engine through: a
//               frame, the pixel layouts a sender wants (BGRA, UYVY), one
//               destination with the show's failure policy, and a probe for
//               the optional NDI and Spout runtimes. No GL.
//
// Dependencies: log
// ============================================================================

//! Sharing the picture: NDI and Spout output (backlog M-06, D570).
//!
//! Strobe draws one finished picture a frame: after the output post stage,
//! at the scene's or the compositor's size, never letterboxed into a window.
//! This crate is what carries it to another program. It knows nothing about
//! GL (the renderer hands it pixels, or lends it a texture) and nothing about
//! the app's state; the host decides when an output is on.
//!
//! Three pieces, deliberately apart:
//!
//! - [`Frame`] is one picture, RGBA8 top row first, in a buffer the host
//!   reuses; [`Pixels`] lends one, RGBA or UYVY, for the length of a send.
//! - [`pixel`] packs it for a sender that wants bytes: BGRA for NDI's
//!   lossless path and for anything that takes a DIB, UYVY 4:2:2 (BT.709,
//!   limited range) for NDI's default, at half the bandwidth. Spout needs
//!   neither: it shares the GL texture itself, which is why it costs no
//!   readback (D570).
//! - [`sink`] is the destination seam. One [`Sink`] per stream, and
//!   [`Output`] around it with the rules a show needs: a failure is said
//!   once, takes the sink down, and never waits in the frame.
//!
//! [`probe`] answers whether the optional runtime is even installed, so the
//! app can tell a person what to install instead of surfacing an SDK error
//! mid-show. Neither output needs an SDK at build time (D570): the NDI
//! runtime is loaded when an output is turned on, and Spout's library is
//! found beside the program or on `PATH`, so this crate compiles everywhere and does nothing
//! until asked.
//!
//! The two senders are [`SpoutSender`] (Windows, the GL texture through the
//! Spout library's vtable) and [`NdiSender`] (the `ndi` feature, UYVY or
//! RGBA submitted asynchronously). The GPU side, which scales the picture
//! and packs it to UYVY before it is read back, is `strobe_gfx::share`; the
//! app joins the two (D573).
//!
//! The same libraries receive, too: [`SpoutReceiver`] and [`NdiReceiver`]
//! read another program's picture into a reused buffer, on a capture thread,
//! for `syn_Media` (D575). The app drives them through `strobe-capture`'s
//! supervisor, as it does a webcam.

pub mod audio;
pub mod backoff;
pub mod frame;
pub mod ndi;
pub mod ndi_receive;
pub mod pixel;
pub mod probe;
pub mod receive;
pub mod sink;
pub mod spout;
pub mod spout_receive;
pub mod texture;

pub use audio::{AudioChunk, deinterleave, timecode};
pub use backoff::Backoff;
pub use frame::{Frame, Layout, Pixels};
pub use ndi::{NdiOptions, NdiSender};
pub use ndi_receive::{NdiFinder, NdiReceiver};
pub use receive::{Order, Received};
pub use sink::{Outcome, Output, Problem, Sink, Status};
pub use spout::SpoutSender;
pub use spout_receive::{SpoutReceiver, spout_senders};
pub use texture::SharedTexture;
