// ============================================================================
// Module:       strobe_gfx::post
// Description:  The output post stage: Synesthesia's meta pass (mirrors,
//               Limit Colors, invert, hue, saturation, contrast, gamma,
//               brightness, master) and Strobe's palettes, applied once to
//               the finished frame.
//
// Dependencies: crate::gl, crate::caps; strobe-scene (meta values, assemble)
// ============================================================================

//! The output post stage (D180).
//!
//! Synesthesia's meta controls apply to the whole output rather than to one
//! scene. Strobe applies them here, to the frame that is about to be shown:
//! the final pass of the live scene, or the compositor's mix while a
//! playlist transition runs. See `docs/ARCHITECTURE.md` for where it sits.
//!
//! # One program, compiled once
//!
//! [`Post::new`] compiles the stage's single program when the context
//! opens, on the same terms as the compositor (D154, D152): a show never
//! compiles it again, and a change of values is only a handful of uniforms.
//!
//! # Zero cost at rest
//!
//! The stage costs one full-screen pass, and an old laptop notices that.
//! [`Post::apply`] therefore does nothing at all when every value is
//! neutral ([`MetaValues::post_is_neutral`]): no draw, no target touched,
//! and the caller keeps presenting the frame it already had. A pass is spent
//! only while the operator or a script is actually changing the picture.
//! [`Post::render`] always runs the program and exists so tests can prove
//! that neutral values through the shader are bit-for-bit the input.
//!
//! # What each control does
//!
//! Per pixel, in Synesthesia's order (R16, D578), on the 8-bit frame as
//! drawn. The numbers are [`MetaValues`]'s, already through
//! `strobe_scene::meta::curve`:
//!
//! 1. **Mirrors**, where the frame is sampled. *Vert Mirror* shows the left
//!    half mirrored on the right; *Hor Mirror* the top half mirrored on the
//!    bottom. Texels are fetched exactly, so a mirror is a pixel-perfect
//!    flip, not a resample.
//! 2. **Limit Colors**, when on: the square root of the luminance
//!    (Rec. 709 weights) runs over black, Low Color, High Color and white in
//!    three equal steps.
//! 3. **Palette**, when one is chosen (Strobe's own, D1271): the same root
//!    luminance runs over black and the palette's colours, darkest first, in
//!    equal steps, so the brightest the picture gets is the palette's last
//!    colour. The result is mixed over the picture by the amount.
//! 4. **Invert**: `1 - c`.
//! 5. **Hue and saturation**, in HSV on the colour clamped to `0..1`: the
//!    hue's turns added to H, S multiplied by the saturation factor. Skipped
//!    when both are neutral, so a neutral pass stays exact.
//! 6. **Contrast**: `(c - 0.5) * k + 0.5`.
//! 7. **Gamma**: `c ^ (1 / g)`.
//! 8. **Brightness**: `c * b`, then a clamp to `0..1`.
//! 9. **Master**: `c * m`, last, so `0` is black whatever else is set. Alpha
//!    passes through untouched.
//!
//! Which luminance weights Limit Colors uses is not in R16; Rec. 709 is
//! Strobe's guess, to be checked side by side with Synesthesia (S9).
//!
//! # Blackout and master
//!
//! Master is part of the picture: the preview, a screenshot and any future
//! capture output see it. The blackout key (D135) still only clears what
//! the shown output window presents. They compose; see D181.

use crate::caps::Caps;
use crate::gl::{Format, Framebuffer, Gl, Program, Sampling, Stage, Texture, VertexArray};
use strobe_scene::assemble::{self, Dialect};
use strobe_scene::meta::MetaValues;
use strobe_scene::palette::MAX_STOPS;

/// Why the post stage could not be built or resized.
#[derive(Debug, thiserror::Error)]
pub enum PostError {
    /// The shader would not compile or link; the driver's log follows.
    #[error("post shader: {0}")]
    Shader(String),
    /// GL refused to allocate a resource.
    #[error("GL resource: {0}")]
    Resource(String),
}

/// Smallest gamma the stage accepts, so `1 / gamma` stays finite.
const MIN_GAMMA: f32 = 0.05;

/// The locations a draw sets.
#[derive(Debug)]
struct Locations {
    size: Option<glow::UniformLocation>,
    mirror: Option<glow::UniformLocation>,
    hue_saturation: Option<glow::UniformLocation>,
    tone: Option<glow::UniformLocation>,
    invert: Option<glow::UniformLocation>,
    limit_low: Option<glow::UniformLocation>,
    limit_high: Option<glow::UniformLocation>,
    palette: Option<glow::UniformLocation>,
    stops: [Option<glow::UniformLocation>; MAX_STOPS],
}

/// The post program and the target it renders into.
#[derive(Debug)]
pub struct Post {
    gl: Gl,
    vao: VertexArray,
    program: Program,
    at: Locations,
    target: Texture,
    fbo: Framebuffer,
}

impl Post {
    /// Compiles the program and allocates a `size` target. Call once, right
    /// after the context is made current; this is the only place the
    /// program is compiled.
    pub fn new(gl: &Gl, caps: &Caps, size: [i32; 2]) -> Result<Self, PostError> {
        let shader = PostError::Shader;
        let vertex = gl
            .compile(Stage::Vertex, &assemble::vertex(caps.dialect))
            .map_err(|log| shader(format!("vertex: {log}")))?;
        let fragment = gl
            .compile(Stage::Fragment, &fragment_source(caps.dialect))
            .map_err(|log| shader(log.trim().to_string()))?;
        let program = gl
            .link(&vertex, &fragment)
            .map_err(|log| shader(format!("link: {log}")))?;
        gl.use_program(&program);
        if let Some(loc) = gl.uniform_location(&program, "u_src") {
            gl.uniform_i32(&loc, 0);
        }
        let at = Locations {
            size: gl.uniform_location(&program, "u_size"),
            mirror: gl.uniform_location(&program, "u_mirror"),
            hue_saturation: gl.uniform_location(&program, "u_hs"),
            tone: gl.uniform_location(&program, "u_tone"),
            invert: gl.uniform_location(&program, "u_invert"),
            limit_low: gl.uniform_location(&program, "u_limit_low"),
            limit_high: gl.uniform_location(&program, "u_limit_high"),
            palette: gl.uniform_location(&program, "u_palette"),
            stops: std::array::from_fn(|index| {
                gl.uniform_location(&program, &format!("u_stops[{index}]"))
            }),
        };
        let vao = gl.vertex_array().map_err(PostError::Resource)?;
        let (target, fbo) = new_target(gl, size)?;
        Ok(Self {
            gl: gl.clone(),
            vao,
            program,
            at,
            target,
            fbo,
        })
    }

    /// The size of the processed frame.
    pub fn size(&self) -> [i32; 2] {
        [self.target.width(), self.target.height()]
    }

    /// Applies `values` to `src` when they change the picture.
    ///
    /// Returns `Ok(false)` having done **nothing** when every value is
    /// neutral (the caller keeps using `src`), and `Ok(true)` after
    /// rendering into [`Self::output_texture`]. If `src` is a different
    /// size from the target the target is reallocated first (a resize; it
    /// does not happen in steady state).
    pub fn apply(&mut self, src: &Texture, values: &MetaValues) -> Result<bool, PostError> {
        if values.post_is_neutral() {
            return Ok(false);
        }
        self.render(src, values)?;
        Ok(true)
    }

    /// Runs the program whatever the values are. [`Self::apply`] is what the
    /// app calls; this is for tests that compare a neutral pass to a bypass.
    pub fn render(&mut self, src: &Texture, values: &MetaValues) -> Result<(), PostError> {
        let size = [src.width(), src.height()];
        if size != self.size() {
            let (target, fbo) = new_target(&self.gl, size)?;
            self.target = target;
            self.fbo = fbo;
        }
        let gl = &self.gl;
        let [width, height] = size;
        gl.plain_state();
        gl.bind_vertex_array(&self.vao);
        gl.bind_framebuffer(Some(&self.fbo));
        gl.viewport(width, height);
        gl.use_program(&self.program);
        gl.bind_unit(0, src);
        if let Some(loc) = &self.at.size {
            gl.uniform_vec2(loc, [width as f32, height as f32]);
        }
        if let Some(loc) = &self.at.mirror {
            gl.uniform_vec2(
                loc,
                [
                    f32::from(u8::from(values.vert_mirror)),
                    f32::from(u8::from(values.hor_mirror)),
                ],
            );
        }
        if let Some(loc) = &self.at.hue_saturation {
            gl.uniform_vec2(loc, [values.hue, values.saturation.max(0.0)]);
        }
        if let Some(loc) = &self.at.tone {
            gl.uniform_vec4(
                loc,
                [
                    values.contrast,
                    1.0 / values.gamma.max(MIN_GAMMA),
                    values.brightness.max(0.0),
                    values.master.clamp(0.0, 1.0),
                ],
            );
        }
        if let Some(loc) = &self.at.invert {
            gl.uniform_f32(loc, f32::from(u8::from(values.invert)));
        }
        if let Some(loc) = &self.at.limit_low {
            let [r, g, b] = values.low_color;
            gl.uniform_vec4(loc, [r, g, b, f32::from(u8::from(values.limit_colors))]);
        }
        if let Some(loc) = &self.at.limit_high {
            let [r, g, b] = values.high_color;
            gl.uniform_vec4(loc, [r, g, b, 0.0]);
        }
        let palette = values.drawn_palette();
        if let Some(loc) = &self.at.palette {
            let (amount, count) =
                palette.map_or((0.0, 0.0), |(ramp, amount)| (amount, ramp.count() as f32));
            gl.uniform_vec2(loc, [amount, count]);
        }
        if let Some((ramp, _)) = palette {
            // Five at most, but for a mix of two palettes (D1345).
            let stops = ramp.stops().iter().take(ramp.count());
            for (loc, stop) in self.at.stops.iter().zip(stops) {
                if let Some(loc) = loc {
                    gl.uniform_vec3(loc, *stop);
                }
            }
        }
        gl.draw_fullscreen_triangle();
        gl.bind_framebuffer(None);
        Ok(())
    }

    /// The processed frame, e.g. for a UI preview. Only meaningful after
    /// [`Self::apply`] returned `true` this frame.
    pub fn output_texture(&self) -> &Texture {
        &self.target
    }

    /// Draws the processed frame into the default framebuffer, letterboxed
    /// to `window` pixels (as `ScenePlayer::present` does for a scene).
    pub fn present(&self, window: [i32; 2]) {
        let [w, h] = self.size();
        let scale = (window[0] as f32 / w as f32).min(window[1] as f32 / h as f32);
        let (dw, dh) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
        let (x, y) = ((window[0] - dw) / 2, (window[1] - dh) / 2);
        self.gl.bind_framebuffer(None);
        self.gl.viewport(window[0], window[1]);
        self.gl.clear([0.0, 0.0, 0.0, 1.0]);
        self.gl
            .blit_to_default(&self.fbo, [w, h], [x, y, x + dw, y + dh]);
    }

    /// Reads the processed frame back as RGBA8, top row first.
    pub fn read_output(&self) -> Vec<u8> {
        let [w, h] = self.size();
        let bottom_up = self.gl.read_rgba8(&self.fbo, w, h);
        let row = (w.max(0) as usize) * 4;
        let mut top_down = Vec::with_capacity(bottom_up.len());
        for chunk in bottom_up.chunks_exact(row.max(1)).rev() {
            top_down.extend_from_slice(chunk);
        }
        top_down
    }
}

/// An RGBA8 target of `size`, cleared to black.
fn new_target(gl: &Gl, size: [i32; 2]) -> Result<(Texture, Framebuffer), PostError> {
    let size = [size[0].max(1), size[1].max(1)];
    let texture = gl
        .texture_2d(
            size[0],
            size[1],
            Format::Rgba8,
            Sampling::LINEAR_CLAMP,
            None,
        )
        .map_err(PostError::Resource)?;
    let fbo = gl.framebuffer(&texture).map_err(PostError::Resource)?;
    gl.bind_framebuffer(Some(&fbo));
    gl.viewport(size[0], size[1]);
    gl.clear([0.0, 0.0, 0.0, 1.0]);
    gl.bind_framebuffer(None);
    Ok((texture, fbo))
}

/// The fragment shader's body, after the version line and precision.
///
/// `texelFetch` reads the source exactly, and the HSV step is skipped at
/// neutral hue and saturation, so a stage whose values are neutral
/// reproduces the input bit for bit. The HSV conversions are the usual
/// branch-free pair.
const FRAGMENT_BODY: &str = "\
uniform sampler2D u_src;
uniform vec2 u_size;
uniform vec2 u_mirror;
uniform vec2 u_hs;
uniform vec4 u_tone;
uniform float u_invert;
uniform vec4 u_limit_low;
uniform vec4 u_limit_high;
uniform vec2 u_palette;
uniform vec3 u_stops[60];
out vec4 frag;
vec3 rgb_to_hsv(vec3 c) {
    vec4 k = vec4(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    vec4 p = mix(vec4(c.bg, k.wz), vec4(c.gb, k.xy), step(c.b, c.g));
    vec4 q = mix(vec4(p.xyw, c.r), vec4(c.r, p.yzx), step(p.x, c.r));
    float d = q.x - min(q.w, q.y);
    float e = 1.0e-10;
    return vec3(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}
vec3 hsv_to_rgb(vec3 c) {
    vec3 p = abs(fract(c.xxx + vec3(1.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0);
    return c.z * mix(vec3(1.0), clamp(p - 1.0, 0.0, 1.0), c.y);
}
void main() {
    ivec2 size = ivec2(u_size);
    ivec2 p = ivec2(gl_FragCoord.xy);
    if (u_mirror.x > 0.5 && p.x * 2 > size.x - 1) p.x = size.x - 1 - p.x;
    if (u_mirror.y > 0.5 && p.y * 2 < size.y - 1) p.y = size.y - 1 - p.y;
    vec4 texel = texelFetch(u_src, p, 0);
    vec3 c = texel.rgb;
    if (u_limit_low.w > 0.5) {
        float t = 3.0 * sqrt(max(dot(c, vec3(0.2126, 0.7152, 0.0722)), 0.0));
        if (t < 1.0) c = mix(vec3(0.0), u_limit_low.rgb, t);
        else if (t < 2.0) c = mix(u_limit_low.rgb, u_limit_high.rgb, t - 1.0);
        else c = mix(u_limit_high.rgb, vec3(1.0), min(t - 2.0, 1.0));
    }
    if (u_palette.x > 0.0) {
        float t = u_palette.y * sqrt(clamp(dot(c, vec3(0.2126, 0.7152, 0.0722)), 0.0, 1.0));
        int i = int(min(floor(t), u_palette.y - 1.0));
        vec3 from = i == 0 ? vec3(0.0) : u_stops[max(i - 1, 0)];
        c = mix(c, mix(from, u_stops[i], t - float(i)), u_palette.x);
    }
    if (u_invert > 0.5) c = 1.0 - c;
    if (u_hs.x != 0.0 || u_hs.y != 1.0) {
        vec3 hsv = rgb_to_hsv(clamp(c, 0.0, 1.0));
        hsv.x = fract(hsv.x + u_hs.x);
        hsv.y = clamp(hsv.y * u_hs.y, 0.0, 1.0);
        c = hsv_to_rgb(hsv);
    }
    c = (c - 0.5) * u_tone.x + 0.5;
    c = pow(max(c, vec3(0.0)), vec3(u_tone.y));
    c = clamp(c * u_tone.z, 0.0, 1.0);
    frag = vec4(c * u_tone.w, texel.a);
}
";

/// The fragment shader for `dialect`.
fn fragment_source(dialect: Dialect) -> String {
    format!(
        "{}\n{}{FRAGMENT_BODY}",
        dialect.version_line(),
        dialect.precision()
    )
}
