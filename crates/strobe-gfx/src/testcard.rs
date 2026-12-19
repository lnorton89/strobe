// ============================================================================
// Module:       strobe_gfx::testcard
// Description:  The output test card: a grid, corner marks, 16:9 and 4:3
//               frames, a grey ramp and a moving bar, for setting up a
//               projector.
//
// Dependencies: crate::gl, crate::caps; strobe-scene (assemble)
// ============================================================================

//! The output test card (backlog M-11).
//!
//! Focus, corners, aspect and overscan are set up on whatever scene happens
//! to be playing today. [`TestCard`] draws a picture made for the job into a
//! target of its own, at the size of the picture it stands in for:
//!
//! - a **grid**, one line every ninth of the height, square cells;
//! - **corner marks**, a small square in each corner, a different colour in
//!   each (red top left, green top right, blue bottom left, white bottom
//!   right), so a flip or a swap shows at once;
//! - the largest **16:9** frame (yellow) and **4:3** frame (cyan) that fit,
//!   centred, two pixels thick: where an aspect ratio lands on the screen;
//! - a **grey ramp** of sixteen steps from black to white (the 80 to 90 per
//!   cent band of the height, across the middle 80 per cent of the width),
//!   for contrast and for a projector that crushes shadows;
//! - a **moving bar** in the band below it, crossing in four seconds, so
//!   a frozen feed or a dropped frame shows.
//!
//! The card is opaque and never touches the picture it replaces: the host
//! hands it, in place of the show's picture, to what should carry it (Spout
//! and NDI), and leaves the clean feed's picture alone. It is one program,
//! compiled when the context opens, and one pass a frame while it is up.

use crate::caps::Caps;
use crate::gl::{Format, Framebuffer, Gl, Program, Sampling, Stage, Texture, VertexArray};
use strobe_scene::assemble::{self, Dialect};

/// Why the card could not be built or resized.
#[derive(Debug, thiserror::Error)]
pub enum TestCardError {
    /// The shader would not compile or link; the driver's log follows.
    #[error("test card shader: {0}")]
    Shader(String),
    /// GL refused to allocate a resource.
    #[error("GL resource: {0}")]
    Resource(String),
}

/// Seconds the moving bar takes to cross the picture.
pub const BAR_PERIOD: f32 = 4.0;

/// The program and the target it draws into.
#[derive(Debug)]
pub struct TestCard {
    gl: Gl,
    vao: VertexArray,
    program: Program,
    size: Option<glow::UniformLocation>,
    time: Option<glow::UniformLocation>,
    target: Texture,
    fbo: Framebuffer,
}

impl TestCard {
    /// Compiles the program and allocates a `size` target.
    pub fn new(gl: &Gl, caps: &Caps, size: [i32; 2]) -> Result<Self, TestCardError> {
        let shader = TestCardError::Shader;
        let vertex = gl
            .compile(Stage::Vertex, &assemble::vertex(caps.dialect))
            .map_err(|log| shader(format!("vertex: {log}")))?;
        let fragment = gl
            .compile(Stage::Fragment, &fragment_source(caps.dialect))
            .map_err(|log| shader(log.trim().to_string()))?;
        let program = gl
            .link(&vertex, &fragment)
            .map_err(|log| shader(format!("link: {log}")))?;
        let size_at = gl.uniform_location(&program, "u_size");
        let time_at = gl.uniform_location(&program, "u_time");
        let vao = gl.vertex_array().map_err(TestCardError::Resource)?;
        let (target, fbo) = new_target(gl, size)?;
        Ok(Self {
            gl: gl.clone(),
            vao,
            program,
            size: size_at,
            time: time_at,
            target,
            fbo,
        })
    }

    /// Draws the card at `size` with the bar where `seconds` puts it. A
    /// different `size` reallocates the target first (a resize, not steady
    /// state).
    pub fn render(&mut self, size: [i32; 2], seconds: f32) -> Result<(), TestCardError> {
        let size = [size[0].max(1), size[1].max(1)];
        if size != [self.target.width(), self.target.height()] {
            let (target, fbo) = new_target(&self.gl, size)?;
            self.target = target;
            self.fbo = fbo;
        }
        let gl = &self.gl;
        gl.plain_state();
        gl.bind_vertex_array(&self.vao);
        gl.bind_framebuffer(Some(&self.fbo));
        gl.viewport(size[0], size[1]);
        gl.use_program(&self.program);
        if let Some(loc) = &self.size {
            gl.uniform_vec2(loc, [size[0] as f32, size[1] as f32]);
        }
        if let Some(loc) = &self.time {
            gl.uniform_f32(loc, seconds);
        }
        gl.draw_fullscreen_triangle();
        gl.bind_framebuffer(None);
        Ok(())
    }

    /// Draws the card into the default framebuffer, letterboxed to `window`
    /// pixels, as [`crate::Post::present`] does for a frame.
    pub fn present(&self, window: [i32; 2]) {
        let (w, h) = (self.target.width(), self.target.height());
        let scale = (window[0] as f32 / w as f32).min(window[1] as f32 / h as f32);
        let (dw, dh) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
        let (x, y) = ((window[0] - dw) / 2, (window[1] - dh) / 2);
        self.gl.bind_framebuffer(None);
        self.gl.viewport(window[0], window[1]);
        self.gl.clear([0.0, 0.0, 0.0, 1.0]);
        self.gl
            .blit_to_default(&self.fbo, [w, h], [x, y, x + dw, y + dh]);
    }

    /// The card as last drawn.
    pub fn output_texture(&self) -> &Texture {
        &self.target
    }

    /// Reads the card back as RGBA8, top row first.
    pub fn read_output(&self) -> Vec<u8> {
        let (w, h) = (self.target.width(), self.target.height());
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
fn new_target(gl: &Gl, size: [i32; 2]) -> Result<(Texture, Framebuffer), TestCardError> {
    let size = [size[0].max(1), size[1].max(1)];
    let texture = gl
        .texture_2d(
            size[0],
            size[1],
            Format::Rgba8,
            Sampling::LINEAR_CLAMP,
            None,
        )
        .map_err(TestCardError::Resource)?;
    let fbo = gl.framebuffer(&texture).map_err(TestCardError::Resource)?;
    gl.bind_framebuffer(Some(&fbo));
    gl.viewport(size[0], size[1]);
    gl.clear([0.0, 0.0, 0.0, 1.0]);
    gl.bind_framebuffer(None);
    Ok((texture, fbo))
}

/// The fragment shader's body, after the version line and precision. Every
/// shape is worked out in whole pixels from the top left, so a probe at a
/// known pixel is arithmetic.
const FRAGMENT_BODY: &str = "\
uniform vec2 u_size;
uniform float u_time;
out vec4 frag;
// The outline, two pixels thick, of the largest rectangle of `aspect`
// that fits and is centred.
bool on_frame(vec2 p, float aspect) {
    vec2 s = u_size;
    vec2 r = s.x / s.y > aspect
        ? vec2(floor(s.y * aspect), s.y)
        : vec2(s.x, floor(s.x / aspect));
    vec2 o = floor((s - r) * 0.5);
    vec2 q = p - o;
    bool outer = q.x >= 0.0 && q.y >= 0.0 && q.x < r.x && q.y < r.y;
    bool inner = q.x >= 2.0 && q.y >= 2.0 && q.x < r.x - 2.0 && q.y < r.y - 2.0;
    return outer && !inner;
}
void main() {
    vec2 p = vec2(floor(gl_FragCoord.x), u_size.y - 1.0 - floor(gl_FragCoord.y));
    float cell = max(floor(u_size.y / 9.0), 1.0);
    vec3 c = vec3(0.1);
    if (mod(p.x, cell) < 1.0 || mod(p.y, cell) < 1.0) c = vec3(0.35);
    if (on_frame(p, 16.0 / 9.0)) c = vec3(1.0, 0.9, 0.2);
    if (on_frame(p, 4.0 / 3.0)) c = vec3(0.1, 0.9, 0.9);
    // The grey ramp: sixteen steps across the middle 80 per cent.
    float u = p.x / u_size.x;
    float v = p.y / u_size.y;
    if (v >= 0.8 && v < 0.9 && u >= 0.1 && u < 0.9) {
        c = vec3(floor((u - 0.1) / 0.8 * 16.0) / 15.0);
    }
    // The moving bar, in the band below the ramp.
    if (v >= 0.9 && v < 0.95) {
        float width = max(floor(u_size.x / 64.0), 2.0);
        float at = floor(fract(u_time / 4.0) * u_size.x);
        c = (p.x >= at && p.x < at + width) ? vec3(1.0) : vec3(0.2);
    }
    // The corner marks, over everything.
    float mark = max(floor(cell * 0.5), 2.0);
    bool left = p.x < mark;
    bool right = p.x >= u_size.x - mark;
    bool top = p.y < mark;
    bool bottom = p.y >= u_size.y - mark;
    if (top && left) c = vec3(1.0, 0.0, 0.0);
    if (top && right) c = vec3(0.0, 1.0, 0.0);
    if (bottom && left) c = vec3(0.0, 0.0, 1.0);
    if (bottom && right) c = vec3(1.0);
    frag = vec4(c, 1.0);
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
