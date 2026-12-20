// ============================================================================
// Module:       strobe_gfx::caps
// Description:  What the context can do, decided once: the GLSL dialect to
//               assemble for, and the storage format float passes get.
//
// Dependencies: strobe-scene (Dialect); crate::gl (Info, Format)
// ============================================================================

//! Context capabilities.
//!
//! Decided once per context from what GL reports, then passed down, so no
//! per-frame path asks the driver anything.
//!
//! ## `#version 330 core` on every desktop context
//!
//! A 4.x core context — including macOS's 4.1 — accepts `#version 330
//! core`, and SSF code needs nothing newer. One dialect for every desktop
//! machine means one set of compile results to reason about.
//!
//! ## Float passes and old GPUs
//!
//! SSF says `FLOAT` passes are RGBA32F. On an integrated GPU that is 16
//! bytes a texel of shared-memory bandwidth for every read and write;
//! RGBA16F halves it and is plenty for almost every feedback effect.
//! [`FloatPrecision`] is the switch, and the benchmark measures both.

use crate::gl::{Format, Info};
use strobe_scene::assemble::Dialect;

/// Storage chosen for passes marked `FLOAT`.
///
/// The default is [`FloatPrecision::Half`], decided on measurements from the
/// owner's ThinkPad T480 (Intel UHD 620, 2026-10-09, D13). RGBA16F made the
/// bandwidth-bound reaction-diffusion scene 2.8x faster (4.47 to 1.59 ms at
/// 720p), and no scene was meaningfully slower. `Full` stays available for
/// a scene that integrates values large enough to lose precision in 16 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FloatPrecision {
    /// RGBA32F, as SSF specifies.
    Full,
    /// RGBA16F: half the bandwidth.
    #[default]
    Half,
}

/// The facts the renderer needs about its context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps {
    /// What GL reported.
    pub info: Info,
    /// The dialect every program is assembled in.
    pub dialect: Dialect,
    /// Whether `sampler1D` exists (desktop GL only).
    pub has_1d_textures: bool,
    /// Whether float color attachments are renderable.
    pub float_render: bool,
    /// Whether RGBA32F textures filter linearly: always on desktop, on ES
    /// only with `OES_texture_float_linear` (G-09).
    pub full_float_filter: bool,
    /// Whether the renderer submits what it has drawn after every pass but
    /// the last: on ANGLE over Vulkan, where a pass that samples the
    /// previous pass's output can read it before it is written (D1065).
    pub flush_between_passes: bool,
}

impl Caps {
    /// Decides capabilities from what the context reported.
    pub fn from_info(info: Info) -> Self {
        let (_, _, es) = info.parsed;
        Self {
            dialect: if es { Dialect::Es300 } else { Dialect::Glsl330 },
            has_1d_textures: !es,
            // Desktop GL 3.0+ requires float color attachments; ES 3.0
            // needs EXT_color_buffer_float (ANGLE on D3D11 exposes it).
            float_render: !es || info.es_float_render,
            full_float_filter: !es || info.es_float_linear,
            flush_between_passes: es && runs_on_vulkan(&info.renderer),
            info,
        }
    }

    /// The storage format for a pass. `nearest` says the pass is sampled
    /// without filtering: a full-precision pass that is filtered falls to
    /// RGBA16F where the driver cannot filter RGBA32F, instead of sampling
    /// black (G-09).
    pub fn pass_format(&self, float: bool, precision: FloatPrecision, nearest: bool) -> Format {
        match (float && self.float_render, precision) {
            (false, _) => Format::Rgba8,
            (true, FloatPrecision::Full) if self.full_float_filter || nearest => Format::Rgba32f,
            (true, FloatPrecision::Full | FloatPrecision::Half) => Format::Rgba16f,
        }
    }
}

/// Whether an ANGLE renderer string names its Vulkan backend, as in
/// `ANGLE (AMD, Vulkan 1.3.260 (Radeon RX 580 Series ...), ...)`. The string
/// is read once, when the context is made (D485 checks it the same way).
fn runs_on_vulkan(renderer: &str) -> bool {
    renderer.starts_with("ANGLE") && renderer.contains("Vulkan")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(parsed: (u32, u32, bool), es_float_render: bool) -> Info {
        Info {
            es_float_linear: false,
            version: String::new(),
            renderer: String::new(),
            vendor: String::new(),
            parsed,
            es_float_render,
            max_texture_size: 4096,
            max_texture_units: 16,
            gpu_timer: true,
            parallel_compile: false,
            program_binary: false,
        }
    }

    fn on(renderer: &str, parsed: (u32, u32, bool)) -> Caps {
        Caps::from_info(Info {
            renderer: renderer.to_string(),
            ..info(parsed, true)
        })
    }

    #[test]
    fn only_angle_over_vulkan_flushes_between_passes() {
        let vulkan = "ANGLE (AMD, Vulkan 1.3.260 (Radeon RX 580 Series (0x000067DF)), AMD proprietary driver-2.0.279)";
        let d3d11 = "ANGLE (AMD, Radeon RX 580 Series (0x000067DF) Direct3D11 vs_5_0 ps_5_0, D3D11-31.0.21925.1001)";
        assert!(
            on(vulkan, (3, 0, true)).flush_between_passes,
            "ANGLE on Vulkan"
        );
        assert!(
            !on(d3d11, (3, 0, true)).flush_between_passes,
            "ANGLE on D3D11"
        );
        assert!(
            !on("Radeon RX 580 Series", (3, 3, false)).flush_between_passes,
            "native GL"
        );
        assert!(
            !on("NVIDIA GeForce Vulkan Interop", (3, 3, false)).flush_between_passes,
            "a desktop renderer that merely says Vulkan"
        );
        assert!(
            !on("llvmpipe (LLVM 15.0.6, 256 bits)", (3, 0, true)).flush_between_passes,
            "Mesa on a CI runner"
        );
    }

    #[test]
    fn desktop_contexts_assemble_glsl_330() {
        for parsed in [(3, 3, false), (4, 1, false), (4, 6, false)] {
            assert_eq!(
                Caps::from_info(info(parsed, false)).dialect,
                Dialect::Glsl330,
                "{parsed:?}"
            );
        }
    }

    #[test]
    fn es_contexts_assemble_es_300_without_1d_textures() {
        let caps = Caps::from_info(info((3, 0, true), true));
        assert_eq!(caps.dialect, Dialect::Es300, "ES dialect");
        assert!(!caps.has_1d_textures, "GLSL ES has no sampler1D");
    }

    #[test]
    fn float_passes_fall_back_to_8_bit_without_float_render() {
        let caps = Caps::from_info(info((3, 0, true), false));
        assert_eq!(
            caps.pass_format(true, FloatPrecision::Full, false),
            Format::Rgba8,
            "no float render"
        );
        let desktop = Caps::from_info(info((3, 3, false), false));
        assert_eq!(
            desktop.pass_format(true, FloatPrecision::Half, false),
            Format::Rgba16f,
            "half"
        );
        assert_eq!(
            desktop.pass_format(false, FloatPrecision::Full, false),
            Format::Rgba8,
            "not float"
        );
    }

    #[test]
    fn a_filtered_full_precision_pass_falls_to_half_where_the_driver_cannot_filter_32_bit() {
        // GLES 3.0 with EXT_color_buffer_float and no OES_texture_float_linear.
        let caps = Caps::from_info(info((3, 0, true), true));
        assert!(caps.float_render, "floats render");
        assert!(!caps.full_float_filter, "but RGBA32F does not filter");
        assert_eq!(
            caps.pass_format(true, FloatPrecision::Full, false),
            Format::Rgba16f,
            "filtered: half, not black"
        );
        assert_eq!(
            caps.pass_format(true, FloatPrecision::Full, true),
            Format::Rgba32f,
            "nearest-sampled: full is fine"
        );
        let desktop = Caps::from_info(info((3, 3, false), false));
        assert_eq!(
            desktop.pass_format(true, FloatPrecision::Full, false),
            Format::Rgba32f,
            "desktop filters 32-bit"
        );
    }
}
