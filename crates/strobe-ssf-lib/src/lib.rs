// ============================================================================
// Module:       strobe_ssf_lib (library crate root)
// Description:  The SSF GLSL function library, embedded as source text for the
//               shader assembler to place ahead of every scene's code.
//
// Dependencies: None; the GLSL lives in ssf.glsl beside this file.
// ============================================================================

//! The Synesthesia Shader Format function library.
//!
//! Every documented SSF helper — `_scale`, `_noise`, `_fbm`, `_rotate`,
//! `_hsv2rgb`, `_palette`, `_loadMedia`, `_edgeDetect` and the rest —
//! re-implemented from its documented signature and behaviour, and, since
//! D492, checked against what Synesthesia 1.25.4's engine computes. Where
//! the two disagree the engine wins, because real scenes are tuned against
//! it: `_rotate` takes radians and turns clockwise, `_pulse`'s size is a
//! half-width, `_toPolarTrue`'s angle is in turns. The contract is that
//! behaviour (units, ranges, shapes, argument order), the tilt-shift blur
//! included (D494, its taps capped for GLSL ES), and the renderer's tests
//! lock Strobe's output.
//!
//! ## One source, two dialects
//!
//! The same text must compile as desktop GLSL 3.30 core *and* as GLSL ES
//! 3.00, because the ANGLE fallback speaks ES. That rules out the
//! conveniences desktop GLSL allows and ES does not, and the file is
//! written to that discipline throughout:
//!
//! - every float literal has a decimal point (`1.0`, not `1`) — ES has no
//!   implicit int-to-float conversion;
//! - no built-in function is overloaded or redeclared;
//! - loop bounds are constant expressions, and nothing indexes an array
//!   with a non-constant where ES 3.00 would refuse it.
//!
//! The renderer's tests compile this library under both dialects on every
//! run, so a slip in either direction is a failing build.
//!
//! The library depends on uniforms the assembler declares before it
//! (`RENDERSIZE`, `syn_Media`, `syn_MediaType`, `_uv`, `_xy`), and every
//! private helper is prefixed `strobe_` so it cannot collide with a name a
//! scene defines.

/// The library's GLSL source.
pub const LIBRARY: &str = include_str!("ssf.glsl");

#[cfg(test)]
mod tests {
    use super::LIBRARY;

    /// Every documented SSF function name, which the library must define.
    const DOCUMENTED: &[&str] = &[
        "_scale",
        "_map",
        "_smin",
        "_rand",
        "_pulse",
        "_sqPulse",
        "_inRange",
        "_triWave",
        "_pixelate",
        "_mix3",
        "_mix4",
        "_mix5",
        "_nsin",
        "_ncos",
        "_nclamp",
        "_noise",
        "_fbm",
        "_statelessContinuousChaotic",
        "_hash11",
        "_hash12",
        "_hash13",
        "_hash21",
        "_hash22",
        "_hash23",
        "_hash31",
        "_hash32",
        "_hash33",
        "_hash41",
        "_hash42",
        "_hash43",
        "_hash44",
        "_uv2uvc",
        "_uvc2uv",
        "_rotate",
        "_mirror",
        "_toPolar",
        "_toPolarTrue",
        "_toRect",
        "_rgb2hsv",
        "_hsv2rgb",
        "_normalizeRGB",
        "_palette",
        "_brightness",
        "_gamma",
        "_contrast",
        "_saturation",
        "_hueRotate",
        "_invert",
        "_luminance",
        "_grayscale",
        "_dichrome",
        "_loadMedia",
        "_textureMedia",
        "_loadMediaAsMask",
        "_textureMediaAsMask",
        "_correctMediaCoords",
        "_isMediaActive",
        "_edgeDetectMedia",
        "_edgeDetectSobelMedia",
        "_edgeDetect",
        "_edgeDetectSobel",
        "_hBlurTiltShift",
        "_vBlurTiltShift",
    ];

    #[test]
    fn every_documented_function_is_defined() {
        let missing: Vec<&&str> = DOCUMENTED
            .iter()
            .filter(|name| !LIBRARY.contains(&format!(" {name}(")))
            .collect();
        assert!(
            missing.is_empty(),
            "the library does not define {missing:?}"
        );
    }

    #[test]
    fn no_float_literal_lacks_a_decimal_point_in_a_float_context() {
        // A cheap guard for the most common ES break: `* 2)` or `+ 1;` where
        // a float is meant. Integer contexts (loop counters, array sizes)
        // are written with `int` on the same line and are exempt.
        let offenders: Vec<(usize, &str)> = LIBRARY
            .lines()
            .enumerate()
            .filter(|(_, line)| {
                let code = line.split("//").next().unwrap_or_default();
                !code.contains("int ")
                    && !code.contains("for (")
                    && [
                        "* 2)", "+ 1)", "- 1)", "/ 2)", "* 2;", "+ 1;", "- 1;", "/ 2;",
                    ]
                    .iter()
                    .any(|pattern| code.contains(pattern))
            })
            .map(|(index, line)| (index + 1, line))
            .collect();
        assert!(
            offenders.is_empty(),
            "integer literal in a float context: {offenders:?}"
        );
    }

    #[test]
    fn no_ternary_arm_reads_a_texture_or_takes_a_derivative() {
        // Only one arm of `?:` runs, so a quad that straddles the condition
        // (a picture's edge) takes a derivative, or the implicit one a
        // `texture()` read takes for its mip level, in divergent flow, where
        // GLSL leaves it undefined and FXC (ANGLE's D3D11 path) may refuse or
        // flatten it. Read first, then choose.
        const GRADIENT: &[&str] = &[
            "texture(",
            "dFdx(",
            "dFdy(",
            "fwidth(",
            "_edgeDetect",
            "strobe_tap(",
            "strobe_mediaAt(",
            "_loadMedia(",
            "_loadImage(",
            "_textureMedia(",
            "_textureImage(",
        ];
        let offenders = ternary_arm_offenders(LIBRARY, GRADIENT);
        assert!(
            offenders.is_empty(),
            "a texture read or derivative inside a ternary arm: {offenders:?}"
        );
    }

    /// The statements of `source` (comments dropped, split at `;`, `{` and
    /// `}`) that read one of `tokens` after a `?`. By statement, not by line,
    /// so a ternary whose arms run onto the next lines is still seen.
    fn ternary_arm_offenders(source: &str, tokens: &[&str]) -> Vec<String> {
        let code: String = source
            .lines()
            .map(|line| line.split("//").next().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n");
        code.split([';', '{', '}'])
            .filter(|statement| {
                statement
                    .split_once('?')
                    .is_some_and(|(_, arms)| tokens.iter().any(|token| arms.contains(token)))
            })
            .map(|statement| statement.trim().to_owned())
            .collect()
    }

    #[test]
    fn a_ternary_arm_on_the_next_line_is_still_seen() {
        let source =
            "float a = x > 0.5\n    ? 1.0\n    : texture(t, uv).r; // read\nfloat b = 2.0;";
        let offenders = ternary_arm_offenders(source, &["texture("]);
        assert_eq!(
            offenders.len(),
            1,
            "the split ternary is caught: {offenders:?}"
        );
        let clean = "vec4 c = texture(t, uv);\nfloat a = x > 0.5\n    ? c.r\n    : 0.0;";
        assert!(
            ternary_arm_offenders(clean, &["texture("]).is_empty(),
            "a read before the choice is fine"
        );
    }
}
