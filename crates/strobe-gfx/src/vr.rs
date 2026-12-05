// ============================================================================
// Module:       strobe_gfx::vr
// Description:  Showing the finished picture in a headset: the eye a runtime
//               reports, the surface the picture is hung on (a curved
//               screen, a dome, a sphere), and the one-pass program that
//               draws an eye's view of it.
//
// Dependencies: crate::gl, crate::caps; strobe-scene (assemble)
// ============================================================================

//! Screen and dome modes for VR output (D760; experimental, backlog M-08).
//!
//! A scene renders as it always does, to a flat picture. This module draws
//! what each eye of a headset sees when that picture hangs in front of it:
//! every pixel of the eye's view is a ray from the eye, the ray meets a
//! surface, and the point it meets picks a texel of the picture. One
//! full-screen pass per eye and no geometry, so it costs about the same at
//! any surface size, and both eyes are right in stereo for free: each casts
//! from its own position.
//!
//! The surfaces ([`Shape`]):
//!
//! - **Screen**: a cylindrical screen around the viewer, centred straight
//!   ahead. Its arc (degrees of the cylinder it covers) sets its width, and
//!   the picture's aspect its height.
//! - **Dome**: the hemisphere above, tilted towards the front, mapped as a
//!   180° fisheye domemaster. The picture's central square is the master,
//!   with the front of the dome at its bottom edge, the planetarium
//!   convention, so a scene made for a dome shows as it would there.
//! - **Sphere**: the picture wrapped round the viewer: its width spans the
//!   front half-turn and mirrors across the back half, so there is no seam,
//!   and its height follows its aspect.
//!
//! The space is OpenXR's `LOCAL` space: metres, `-z` ahead and `+y` up, with
//! the origin where the viewer's head was when the session began.
//! [`surface_uv`] is the shader's mapping on the CPU, so the geometry is
//! tested without a GPU; the program is tested headless in both dialects by
//! `tests/vr.rs`.
//!
//! Nothing here talks to a headset: `gl::xr` (the `xr` feature) owns the
//! OpenXR session and calls [`Surround::draw`] once per eye.

use crate::caps::Caps;
use crate::gl::{Gl, Program, Stage, Texture, VertexArray};
use strobe_scene::assemble::{self, Dialect};

/// The surface the picture hangs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// A cylindrical screen straight ahead.
    #[default]
    Screen,
    /// The hemisphere above, as a fisheye domemaster.
    Dome,
    /// The whole sphere, mirrored across the back.
    Sphere,
}

impl Shape {
    /// The word for it on the command line and in the log.
    pub fn name(self) -> &'static str {
        match self {
            Self::Screen => "screen",
            Self::Dome => "dome",
            Self::Sphere => "sphere",
        }
    }

    /// The shape named `word`, as [`Self::name`] writes it.
    pub fn from_name(word: &str) -> Option<Self> {
        match word {
            "screen" => Some(Self::Screen),
            "dome" => Some(Self::Dome),
            "sphere" => Some(Self::Sphere),
            _ => None,
        }
    }

    /// The number the shader branches on.
    fn code(self) -> f32 {
        match self {
            Self::Screen => 0.0,
            Self::Dome => 1.0,
            Self::Sphere => 2.0,
        }
    }
}

/// Where and how big the surface is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Which surface.
    pub shape: Shape,
    /// The surface's distance from the origin, in metres: the screen's
    /// radius, or the dome's and sphere's.
    pub distance: f32,
    /// The screen's width as the degrees of the cylinder it covers.
    pub arc_degrees: f32,
    /// How far the dome's zenith leans towards the front, in degrees.
    pub tilt_degrees: f32,
    /// The screen's centre above (or below) eye level, in metres.
    pub lift: f32,
}

impl Placement {
    /// Where a shape sits unless told otherwise: a screen 4 m away covering
    /// 90° (about a 6 m wide 16:9 screen), a dome and a sphere 10 m away,
    /// the dome leaning 30° forward like a tilted planetarium.
    pub fn of(shape: Shape) -> Self {
        let distance = match shape {
            Shape::Screen => 4.0,
            Shape::Dome | Shape::Sphere => 10.0,
        };
        Self {
            shape,
            distance,
            arc_degrees: 90.0,
            tilt_degrees: 30.0,
            lift: 0.0,
        }
    }
}

impl Default for Placement {
    fn default() -> Self {
        Self::of(Shape::Screen)
    }
}

/// Half the vertical view of [`Eye::screen_camera`]: 30°, so 60° high.
const SCREEN_HALF_HEIGHT: f32 = std::f32::consts::FRAC_PI_6;

/// What `--vr` asks for (D760, D761).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The flat picture hung on a surface.
    Surface(Shape),
    /// A scene that asks for the eye's rays is drawn per eye, around the
    /// viewer; any other scene, and a playlist, fall back to the screen.
    Immersive,
}

impl Mode {
    /// The word for it on the command line and in the log.
    pub fn name(self) -> &'static str {
        match self {
            Self::Surface(shape) => shape.name(),
            Self::Immersive => "immersive",
        }
    }

    /// The mode named `word`, as [`Self::name`] writes it.
    pub fn from_name(word: &str) -> Option<Self> {
        if word == "immersive" {
            return Some(Self::Immersive);
        }
        Shape::from_name(word).map(Self::Surface)
    }

    /// The surface the flat picture hangs on: the shape itself, or the
    /// screen for immersive mode's fallback.
    pub fn shape(self) -> Shape {
        match self {
            Self::Surface(shape) => shape,
            Self::Immersive => Shape::Screen,
        }
    }
}

/// Whether a scene's shader asks for the headset eye's rays, so immersive
/// mode draws it per eye (D761). `text` is a pass's GLSL.
pub fn asks_for_rays(text: &str) -> bool {
    text.contains("strobe_VrDir") || text.contains("strobe_VrOrigin")
}

/// One eye as the runtime reports it for a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eye {
    /// Its position, in metres.
    pub position: [f32; 3],
    /// Its orientation, a unit quaternion `[x, y, z, w]`.
    pub orientation: [f32; 4],
    /// The tangents of its field of view's four edges: left, right, down,
    /// up. Left and down are negative.
    pub tangents: [f32; 4],
}

impl Eye {
    /// An eye from OpenXR's angles (radians): `left` and `down` negative.
    pub fn from_angles(
        position: [f32; 3],
        orientation: [f32; 4],
        [left, right, up, down]: [f32; 4],
    ) -> Self {
        Self {
            position,
            orientation,
            tangents: [left.tan(), right.tan(), down.tan(), up.tan()],
        }
    }

    /// The camera a scene written for VR sees on a screen (D761): at the
    /// origin, looking down `-z`, 60° high and as wide as `size`'s aspect.
    pub fn screen_camera(size: [i32; 2]) -> Self {
        let up = SCREEN_HALF_HEIGHT.tan();
        let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
        Self {
            position: [0.0; 3],
            orientation: [0.0, 0.0, 0.0, 1.0],
            tangents: [-up * aspect, up * aspect, -up, up],
        }
    }

    /// The orientation as a rotation matrix, nine numbers in column-major
    /// order (what `uniform mat3` reads). A quaternion that is not unit
    /// length is normalised first; a zero one is the identity.
    pub fn basis(&self) -> [f32; 9] {
        let [x, y, z, w] = self.orientation;
        let length = (x * x + y * y + z * z + w * w).sqrt();
        let [x, y, z, w] = if length > f32::EPSILON {
            [x / length, y / length, z / length, w / length]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let (xx, yy, zz) = (x * x, y * y, z * z);
        let (xy, xz, yz) = (x * y, x * z, y * z);
        let (wx, wy, wz) = (w * x, w * y, w * z);
        [
            1.0 - 2.0 * (yy + zz),
            2.0 * (xy + wz),
            2.0 * (xz - wy),
            2.0 * (xy - wz),
            1.0 - 2.0 * (xx + zz),
            2.0 * (yz + wx),
            2.0 * (xz + wy),
            2.0 * (yz - wx),
            1.0 - 2.0 * (xx + yy),
        ]
    }

    /// The unit ray through `at`, a point of the view from `[0, 0]` (bottom
    /// left) to `[1, 1]` (top right): what the shader computes per pixel.
    pub fn ray(&self, [u, v]: [f32; 2]) -> [f32; 3] {
        let [left, right, down, up] = self.tangents;
        let local = [left + (right - left) * u, down + (up - down) * v, -1.0];
        let m = self.basis();
        let world = [
            m[0] * local[0] + m[3] * local[1] + m[6] * local[2],
            m[1] * local[0] + m[4] * local[1] + m[7] * local[2],
            m[2] * local[0] + m[5] * local[1] + m[8] * local[2],
        ];
        normalize(world)
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let length = dot(a, a).sqrt();
    if length > f32::EPSILON {
        [a[0] / length, a[1] / length, a[2] / length]
    } else {
        [0.0, 0.0, -1.0]
    }
}

/// Where the ray from `origin` along unit `dir` meets the surface, as a
/// texel coordinate of a picture `aspect` wide per unit of height (`[0, 0]`
/// bottom left, `[1, 1]` top right), or `None` where it misses the picture.
/// The fragment shader does the same sums; this is them on the CPU, for
/// tests.
pub fn surface_uv(
    placement: &Placement,
    aspect: f32,
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<[f32; 2]> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let radius = placement.distance;
    let aspect = aspect.max(f32::EPSILON);
    let uv = match placement.shape {
        Shape::Screen => {
            // |o.xz + t d.xz| = R, the far root (the eye is inside).
            let a = dir[0] * dir[0] + dir[2] * dir[2];
            let b = origin[0] * dir[0] + origin[2] * dir[2];
            let c = origin[0] * origin[0] + origin[2] * origin[2] - radius * radius;
            let disc = b * b - a * c;
            if a < 1.0e-6 || disc < 0.0 {
                return None;
            }
            let t = (-b + disc.sqrt()) / a;
            if t <= 0.0 {
                return None;
            }
            let p = [
                origin[0] + t * dir[0],
                origin[1] + t * dir[1],
                origin[2] + t * dir[2],
            ];
            let arc = placement.arc_degrees.to_radians().max(1.0e-3);
            let height = arc * radius / aspect;
            let theta = p[0].atan2(-p[2]);
            [theta / arc + 0.5, (p[1] - placement.lift) / height + 0.5]
        }
        Shape::Dome | Shape::Sphere => {
            let b = dot(origin, dir);
            let c = dot(origin, origin) - radius * radius;
            let disc = b * b - c;
            if disc < 0.0 {
                return None;
            }
            let t = -b + disc.sqrt();
            let n = normalize([
                origin[0] + t * dir[0],
                origin[1] + t * dir[1],
                origin[2] + t * dir[2],
            ]);
            if placement.shape == Shape::Dome {
                let tilt = placement.tilt_degrees.to_radians();
                let zenith = [0.0, tilt.cos(), -tilt.sin()];
                // Ahead, square to the zenith: zenith x right.
                let ahead = [0.0, -tilt.sin(), -tilt.cos()];
                let polar = dot(n, zenith).clamp(-1.0, 1.0).acos();
                if polar > FRAC_PI_2 {
                    return None;
                }
                let (x, y) = (n[0], dot(n, ahead));
                let planar = (x * x + y * y).sqrt();
                let r = polar / FRAC_PI_2;
                let (px, py) = if planar > 1.0e-6 {
                    (x / planar, y / planar)
                } else {
                    (0.0, 0.0)
                };
                // The front is the master's bottom edge.
                let square = [0.5 + 0.5 * r * px, 0.5 - 0.5 * r * py];
                [0.5 + (square[0] - 0.5) / aspect, square[1]]
            } else {
                let longitude = n[0].atan2(-n[2]);
                let latitude = n[1].clamp(-1.0, 1.0).asin();
                let across = longitude / PI + 0.5;
                let u = ((across + 1.0).rem_euclid(2.0) - 1.0).abs();
                [u, latitude / (PI / aspect) + 0.5]
            }
        }
    };
    ((0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1])).then_some(uv)
}

/// The locations a draw sets.
#[derive(Debug)]
struct Locations {
    view: Option<glow::UniformLocation>,
    tangents: Option<glow::UniformLocation>,
    basis: Option<glow::UniformLocation>,
    eye: Option<glow::UniformLocation>,
    shape: Option<glow::UniformLocation>,
    extra: Option<glow::UniformLocation>,
    label_centre: Option<glow::UniformLocation>,
    label_right: Option<glow::UniformLocation>,
    label_up: Option<glow::UniformLocation>,
}

/// A label hung in the headset's space (D762): a texture on a flat
/// rectangle, faded by `alpha`. `right` and `up` are half the rectangle's
/// width and height, as vectors in metres.
#[derive(Debug, Clone, Copy)]
pub struct Overlay<'a> {
    /// What the rectangle shows.
    pub texture: &'a Texture,
    /// Its middle.
    pub centre: [f32; 3],
    /// Half its width, pointing right.
    pub right: [f32; 3],
    /// Half its height, pointing up.
    pub up: [f32; 3],
    /// 0 (gone) to 1.
    pub alpha: f32,
}

impl<'a> Overlay<'a> {
    /// A label `width` metres wide, of `aspect` (width over height), hung
    /// `distance` metres ahead of where `head` looks and a little below its
    /// eye line, upright and facing it.
    pub fn ahead_of(
        texture: &'a Texture,
        head: &Origin,
        distance: f32,
        width: f32,
        alpha: f32,
    ) -> Self {
        let aspect = texture.width().max(1) as f32 / texture.height().max(1) as f32;
        let (sin, cos) = head.yaw.sin_cos();
        // The head's yaw turns -z (ahead) to (-sin, 0, -cos), +x to (cos, 0, -sin).
        let ahead = [-sin, 0.0, -cos];
        let right = [cos, 0.0, -sin];
        let half = width * 0.5;
        let [x, y, z] = head.position;
        Self {
            texture,
            centre: [
                x + ahead[0] * distance,
                y - 0.22 * distance,
                z + ahead[2] * distance,
            ],
            right: right.map(|v| v * half),
            up: [0.0, half / aspect, 0.0],
            alpha,
        }
    }
}

/// Where the viewer stood and faced when they last recentred (D762): only
/// the turn about the vertical counts, so the floor stays level.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Origin {
    /// The position, in metres.
    pub position: [f32; 3],
    /// The turn about `+y`, radians: 0 faces `-z`, positive turns left.
    pub yaw: f32,
}

impl Origin {
    /// The origin of a head at `position` facing as `orientation` (a unit
    /// quaternion `[x, y, z, w]`) does.
    pub fn of_head(position: [f32; 3], orientation: [f32; 4]) -> Self {
        let eye = Eye {
            position,
            orientation,
            tangents: [-1.0, 1.0, -1.0, 1.0],
        };
        let m = eye.basis();
        // The third column is +z; ahead is its negation.
        let ahead = [-m[6], -m[7], -m[8]];
        Self {
            position,
            yaw: (-ahead[0]).atan2(-ahead[2]),
        }
    }
}

impl Eye {
    /// This eye as seen from `origin`: moved and turned so that the origin's
    /// place and facing become the space's origin and `-z`.
    pub fn relative_to(&self, origin: &Origin) -> Self {
        let (sin, cos) = (-origin.yaw).sin_cos();
        let p = [
            self.position[0] - origin.position[0],
            self.position[1] - origin.position[1],
            self.position[2] - origin.position[2],
        ];
        let position = [cos * p[0] + sin * p[2], p[1], -sin * p[0] + cos * p[2]];
        // Rotate by -yaw about +y, then the eye's own orientation.
        let (hs, hc) = (-origin.yaw * 0.5).sin_cos();
        let [x, y, z, w] = self.orientation;
        let orientation = [
            hc * x + hs * z,
            hc * y + hs * w,
            hc * z - hs * x,
            hc * w - hs * y,
        ];
        Self {
            position,
            orientation,
            tangents: self.tangents,
        }
    }
}

/// The program that draws an eye's view of the picture. Built once per
/// context; a draw is a handful of uniforms and one triangle.
#[derive(Debug)]
pub struct Surround {
    gl: Gl,
    vao: VertexArray,
    program: Program,
    at: Locations,
}

impl Surround {
    /// Compiles the program. Call with the context current, once.
    pub fn new(gl: &Gl, caps: &Caps) -> Result<Self, String> {
        let vertex = gl
            .compile(Stage::Vertex, &assemble::vertex(caps.dialect))
            .map_err(|log| format!("VR vertex shader: {log}"))?;
        let fragment = gl
            .compile(Stage::Fragment, &fragment_source(caps.dialect))
            .map_err(|log| format!("VR fragment shader: {}", log.trim()))?;
        let program = gl
            .link(&vertex, &fragment)
            .map_err(|log| format!("VR program link: {log}"))?;
        gl.use_program(&program);
        if let Some(loc) = gl.uniform_location(&program, "u_src") {
            gl.uniform_i32(&loc, 0);
        }
        if let Some(loc) = gl.uniform_location(&program, "u_label") {
            gl.uniform_i32(&loc, 1);
        }
        let at = Locations {
            view: gl.uniform_location(&program, "u_view"),
            tangents: gl.uniform_location(&program, "u_tan"),
            basis: gl.uniform_location(&program, "u_basis"),
            eye: gl.uniform_location(&program, "u_eye"),
            shape: gl.uniform_location(&program, "u_shape"),
            extra: gl.uniform_location(&program, "u_extra"),
            label_centre: gl.uniform_location(&program, "u_label_c"),
            label_right: gl.uniform_location(&program, "u_label_r"),
            label_up: gl.uniform_location(&program, "u_label_u"),
        };
        let vao = gl.vertex_array()?;
        Ok(Self {
            gl: gl.clone(),
            vao,
            program,
            at,
        })
    }

    /// The state and uniforms every draw shares: the eye, the view and the
    /// label.
    fn begin(&self, picture: &Texture, eye: &Eye, view: [i32; 2], overlay: Option<&Overlay<'_>>) {
        let gl = &self.gl;
        let [width, height] = [view[0].max(1), view[1].max(1)];
        gl.plain_state();
        gl.bind_vertex_array(&self.vao);
        gl.viewport(width, height);
        gl.use_program(&self.program);
        gl.bind_unit(0, picture);
        if let Some(loc) = &self.at.view {
            gl.uniform_vec2(loc, [width as f32, height as f32]);
        }
        if let Some(loc) = &self.at.tangents {
            gl.uniform_vec4(loc, eye.tangents);
        }
        if let Some(loc) = &self.at.basis {
            gl.uniform_mat3(loc, &eye.basis());
        }
        if let Some(loc) = &self.at.eye {
            gl.uniform_vec3(loc, eye.position);
        }
        let alpha = overlay.map_or(0.0, |label| label.alpha.clamp(0.0, 1.0));
        if let Some(label) = overlay.filter(|_| alpha > 0.0) {
            gl.bind_unit(1, label.texture);
            if let Some(loc) = &self.at.label_right {
                gl.uniform_vec3(loc, label.right);
            }
            if let Some(loc) = &self.at.label_up {
                gl.uniform_vec3(loc, label.up);
            }
        }
        if let Some(loc) = &self.at.label_centre {
            let [x, y, z] = overlay.map_or([0.0; 3], |label| label.centre);
            gl.uniform_vec4(loc, [x, y, z, alpha]);
        }
    }

    /// Draws `eye`'s view of `picture` on `placement`'s surface into the
    /// framebuffer the caller has bound, `view` pixels in size, with
    /// `overlay` over it. `black` draws the surface black: the show is
    /// blacked out (the label still shows).
    pub fn draw(
        &self,
        picture: &Texture,
        eye: &Eye,
        view: [i32; 2],
        placement: &Placement,
        black: bool,
        overlay: Option<&Overlay<'_>>,
    ) {
        let gl = &self.gl;
        self.begin(picture, eye, view, overlay);
        let aspect = picture.width().max(1) as f32 / picture.height().max(1) as f32;
        let angle = match placement.shape {
            Shape::Screen => placement.arc_degrees,
            Shape::Dome | Shape::Sphere => placement.tilt_degrees,
        };
        if let Some(loc) = &self.at.shape {
            gl.uniform_vec4(
                loc,
                [
                    placement.shape.code(),
                    placement.distance.max(0.01),
                    angle.to_radians(),
                    aspect,
                ],
            );
        }
        if let Some(loc) = &self.at.extra {
            gl.uniform_vec2(loc, [placement.lift, f32::from(u8::from(black))]);
        }
        gl.draw_fullscreen_triangle();
    }

    /// Fills the framebuffer the caller has bound, `view` pixels in size,
    /// with `picture` as it is, scaled: an eye that immersive mode already
    /// rendered for itself (D761), with `overlay` over it as `eye` sees it.
    pub fn present(
        &self,
        picture: &Texture,
        eye: &Eye,
        view: [i32; 2],
        overlay: Option<&Overlay<'_>>,
    ) {
        let gl = &self.gl;
        self.begin(picture, eye, view, overlay);
        if let Some(loc) = &self.at.shape {
            gl.uniform_vec4(loc, [FLAT, 1.0, 0.0, 1.0]);
        }
        if let Some(loc) = &self.at.extra {
            gl.uniform_vec2(loc, [0.0, 0.0]);
        }
        gl.draw_fullscreen_triangle();
    }
}

/// The shader's code for [`Surround::present`]'s straight copy.
const FLAT: f32 = 3.0;

/// The fragment shader: [`surface_uv`] per pixel.
fn fragment_source(dialect: Dialect) -> String {
    format!(
        "{}\n{}\
         uniform sampler2D u_src;\n\
         uniform vec2 u_view;\n\
         uniform vec4 u_tan;\n\
         uniform mat3 u_basis;\n\
         uniform vec3 u_eye;\n\
         uniform vec4 u_shape;\n\
         uniform vec2 u_extra;\n\
         uniform sampler2D u_label;\n\
         uniform vec4 u_label_c;\n\
         uniform vec3 u_label_r;\n\
         uniform vec3 u_label_u;\n\
         out vec4 frag;\n\
         const float PI = 3.14159265;\n\
         void main() {{\n\
         \x20   vec2 f = gl_FragCoord.xy / u_view;\n\
         \x20   vec3 d = normalize(u_basis * vec3(mix(u_tan.x, u_tan.y, f.x), mix(u_tan.z, u_tan.w, f.y), -1.0));\n\
         \x20   vec3 o = u_eye;\n\
         \x20   float r = u_shape.y;\n\
         \x20   float aspect = max(u_shape.w, 1e-6);\n\
         \x20   vec2 uv = vec2(-1.0);\n\
         \x20   if (u_shape.x > 2.5) {{\n\
         \x20       uv = f;\n\
         \x20   }} else if (u_shape.x < 0.5) {{\n\
         \x20       float a = dot(d.xz, d.xz);\n\
         \x20       float b = dot(o.xz, d.xz);\n\
         \x20       float c = dot(o.xz, o.xz) - r * r;\n\
         \x20       float disc = b * b - a * c;\n\
         \x20       if (a > 1e-6 && disc >= 0.0) {{\n\
         \x20           float t = (-b + sqrt(disc)) / a;\n\
         \x20           vec3 p = o + t * d;\n\
         \x20           float arc = max(u_shape.z, 1e-3);\n\
         \x20           float h = arc * r / aspect;\n\
         \x20           if (t > 0.0) uv = vec2(atan(p.x, -p.z) / arc + 0.5, (p.y - u_extra.x) / h + 0.5);\n\
         \x20       }}\n\
         \x20   }} else {{\n\
         \x20       float b = dot(o, d);\n\
         \x20       float disc = b * b - (dot(o, o) - r * r);\n\
         \x20       if (disc >= 0.0) {{\n\
         \x20           vec3 n = normalize(o + (-b + sqrt(disc)) * d);\n\
         \x20           if (u_shape.x < 1.5) {{\n\
         \x20               float s = sin(u_shape.z);\n\
         \x20               float k = cos(u_shape.z);\n\
         \x20               vec3 zenith = vec3(0.0, k, -s);\n\
         \x20               vec3 ahead = vec3(0.0, -s, -k);\n\
         \x20               float polar = acos(clamp(dot(n, zenith), -1.0, 1.0));\n\
         \x20               vec2 q = vec2(n.x, dot(n, ahead));\n\
         \x20               float len = length(q);\n\
         \x20               vec2 dir = len > 1e-6 ? q / len : vec2(0.0);\n\
         \x20               float rr = polar / (0.5 * PI);\n\
         \x20               vec2 sq = vec2(0.5 + 0.5 * rr * dir.x, 0.5 - 0.5 * rr * dir.y);\n\
         \x20               if (polar <= 0.5 * PI) uv = vec2(0.5 + (sq.x - 0.5) / aspect, sq.y);\n\
         \x20           }} else {{\n\
         \x20               float across = atan(n.x, -n.z) / PI + 0.5;\n\
         \x20               float u = abs(mod(across + 1.0, 2.0) - 1.0);\n\
         \x20               uv = vec2(u, asin(clamp(n.y, -1.0, 1.0)) / (PI / aspect) + 0.5);\n\
         \x20           }}\n\
         \x20       }}\n\
         \x20   }}\n\
         \x20   bool hit = all(greaterThanEqual(uv, vec2(0.0))) && all(lessThanEqual(uv, vec2(1.0)));\n\
         \x20   vec3 c = hit ? texture(u_src, uv).rgb : vec3(0.0);\n\
         \x20   if (u_extra.y > 0.5) c = vec3(0.0);\n\
         \x20   if (u_label_c.w > 0.0) {{\n\
         \x20       vec3 n = cross(u_label_r, u_label_u);\n\
         \x20       float dn = dot(d, n);\n\
         \x20       if (abs(dn) > 1e-6) {{\n\
         \x20           float t = dot(u_label_c.xyz - o, n) / dn;\n\
         \x20           vec3 q = o + t * d - u_label_c.xyz;\n\
         \x20           vec2 l = vec2(dot(q, u_label_r) / dot(u_label_r, u_label_r), dot(q, u_label_u) / dot(u_label_u, u_label_u));\n\
         \x20           if (t > 0.0 && abs(l.x) <= 1.0 && abs(l.y) <= 1.0) {{\n\
         \x20               vec4 s = texture(u_label, l * 0.5 + 0.5);\n\
         \x20               c = mix(c, s.rgb, s.a * u_label_c.w);\n\
         \x20           }}\n\
         \x20       }}\n\
         \x20   }}\n\
         \x20   frag = vec4(c, 1.0);\n\
         }}\n",
        dialect.version_line(),
        dialect.precision()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_4;

    /// An eye at the origin looking straight ahead with a 90° square view.
    fn ahead() -> Eye {
        Eye::from_angles(
            [0.0; 3],
            [0.0, 0.0, 0.0, 1.0],
            [-FRAC_PI_4, FRAC_PI_4, FRAC_PI_4, -FRAC_PI_4],
        )
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1.0e-3 && (a[1] - b[1]).abs() < 1.0e-3
    }

    #[test]
    fn the_identity_quaternion_is_the_identity_basis() {
        assert_eq!(
            ahead().basis(),
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            "no rotation"
        );
    }

    #[test]
    fn the_middle_of_the_view_looks_straight_ahead() {
        let ray = ahead().ray([0.5, 0.5]);
        assert!(
            ray[0].abs() < 1.0e-6 && ray[1].abs() < 1.0e-6 && (ray[2] + 1.0).abs() < 1.0e-6,
            "{ray:?}"
        );
    }

    #[test]
    fn a_quarter_turn_left_looks_down_minus_x() {
        // 90° about +y turns -z (ahead) into -x (left).
        let half = FRAC_PI_4;
        let eye = Eye {
            orientation: [0.0, half.sin(), 0.0, half.cos()],
            ..ahead()
        };
        let ray = eye.ray([0.5, 0.5]);
        assert!((ray[0] + 1.0).abs() < 1.0e-5, "looks left: {ray:?}");
    }

    #[test]
    fn straight_ahead_meets_the_middle_of_every_shape_but_the_dome() {
        for shape in [Shape::Screen, Shape::Sphere] {
            let uv = surface_uv(
                &Placement::of(shape),
                16.0 / 9.0,
                [0.0; 3],
                [0.0, 0.0, -1.0],
            );
            assert!(
                uv.is_some_and(|uv| close(uv, [0.5, 0.5])),
                "{shape:?}: {uv:?}"
            );
        }
    }

    #[test]
    fn the_screen_spans_its_arc_and_misses_beyond_it() {
        let placement = Placement::of(Shape::Screen);
        let edge = 44.0_f32.to_radians();
        let right = [edge.sin(), 0.0, -edge.cos()];
        let uv = surface_uv(&placement, 16.0 / 9.0, [0.0; 3], right);
        assert!(
            uv.is_some_and(|uv| uv[0] > 0.98 && (uv[1] - 0.5).abs() < 1.0e-3),
            "near the right edge: {uv:?}"
        );
        let past = 50.0_f32.to_radians();
        let beyond = [past.sin(), 0.0, -past.cos()];
        assert_eq!(
            surface_uv(&placement, 16.0 / 9.0, [0.0; 3], beyond),
            None,
            "off the screen"
        );
        assert_eq!(
            surface_uv(&placement, 16.0 / 9.0, [0.0; 3], [0.0, 0.0, 1.0]),
            None,
            "behind"
        );
    }

    #[test]
    fn moving_the_head_right_moves_the_screen_point_left() {
        let placement = Placement::of(Shape::Screen);
        let still = surface_uv(&placement, 1.0, [0.0; 3], [0.0, 0.0, -1.0]);
        let moved = surface_uv(&placement, 1.0, [0.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
        assert!(
            matches!((still, moved), (Some(a), Some(b)) if b[0] > a[0]),
            "the ray from further right meets the screen further right: {still:?} {moved:?}"
        );
    }

    #[test]
    fn the_dome_zenith_is_the_masters_middle_and_its_front_the_bottom() {
        let placement = Placement::of(Shape::Dome);
        let tilt = placement.tilt_degrees.to_radians();
        let zenith = [0.0, tilt.cos(), -tilt.sin()];
        let uv = surface_uv(&placement, 1.0, [0.0; 3], zenith);
        assert!(uv.is_some_and(|uv| close(uv, [0.5, 0.5])), "zenith: {uv:?}");
        let front = [0.0, -tilt.sin() + 0.01, -tilt.cos()];
        let uv = surface_uv(&placement, 1.0, [0.0; 3], normalize(front));
        assert!(
            uv.is_some_and(|uv| uv[1] < 0.02 && (uv[0] - 0.5).abs() < 1.0e-3),
            "the dome's front edge is the bottom middle: {uv:?}"
        );
        assert_eq!(
            surface_uv(&placement, 1.0, [0.0; 3], [0.0, -1.0, 0.0]),
            None,
            "below the dome"
        );
    }

    #[test]
    fn the_sphere_mirrors_across_the_back_without_a_seam() {
        let placement = Placement::of(Shape::Sphere);
        let left = surface_uv(&placement, 2.0, [0.0; 3], [-1.0, 0.0, 0.0]);
        let right = surface_uv(&placement, 2.0, [0.0; 3], [1.0, 0.0, 0.0]);
        let back = surface_uv(&placement, 2.0, [0.0; 3], [0.0, 0.0, 1.0]);
        assert!(left.is_some_and(|uv| uv[0] < 1.0e-3), "left edge: {left:?}");
        assert!(
            right.is_some_and(|uv| uv[0] > 0.999),
            "right edge: {right:?}"
        );
        assert!(
            back.is_some_and(|uv| (uv[0] - 0.5).abs() < 1.0e-3),
            "behind is the middle again, mirrored: {back:?}"
        );
    }

    #[test]
    fn shape_names_round_trip() {
        for shape in [Shape::Screen, Shape::Dome, Shape::Sphere] {
            assert_eq!(Shape::from_name(shape.name()), Some(shape), "{shape:?}");
        }
        assert_eq!(Shape::from_name("cube"), None, "unknown");
    }

    #[test]
    fn modes_name_a_shape_or_immersive_and_immersive_falls_back_to_the_screen() {
        for mode in [
            Mode::Surface(Shape::Dome),
            Mode::Surface(Shape::Sphere),
            Mode::Immersive,
        ] {
            assert_eq!(Mode::from_name(mode.name()), Some(mode), "{mode:?}");
        }
        assert_eq!(Mode::Immersive.shape(), Shape::Screen, "the fallback");
    }

    #[test]
    fn a_scene_asks_for_rays_by_calling_the_ray_functions() {
        assert!(asks_for_rays("vec3 rd = strobe_VrDir();"), "the direction");
        assert!(asks_for_rays("vec3 ro = strobe_VrOrigin();"), "the origin");
        assert!(
            !asks_for_rays("vec3 rd = normalize(vec3(_uvc, -1.0));"),
            "a flat scene"
        );
    }

    #[test]
    fn recentring_on_a_head_turned_left_makes_its_view_ahead() {
        let half = FRAC_PI_4;
        let turned = [0.0, half.sin(), 0.0, half.cos()];
        let origin = Origin::of_head([1.0, 0.2, -0.5], turned);
        assert!(
            (origin.yaw - std::f32::consts::FRAC_PI_2).abs() < 1.0e-5,
            "a quarter turn left: {}",
            origin.yaw
        );
        let eye = Eye {
            position: [1.0, 0.2, -0.5],
            orientation: turned,
            tangents: [-1.0, 1.0, -1.0, 1.0],
        };
        let moved = eye.relative_to(&origin);
        let ray = moved.ray([0.5, 0.5]);
        assert!(
            ray[0].abs() < 1.0e-5 && (ray[2] + 1.0).abs() < 1.0e-5,
            "now looks down -z: {ray:?}"
        );
        assert!(
            moved.position.iter().all(|v| v.abs() < 1.0e-5),
            "and stands at the origin: {:?}",
            moved.position
        );
    }

    #[test]
    fn after_recentring_a_step_forward_is_a_step_down_minus_z() {
        let half = FRAC_PI_4;
        let origin = Origin {
            position: [0.0; 3],
            yaw: std::f32::consts::FRAC_PI_2,
        };
        // Facing -x, a step forward is a step to -x in the room.
        let eye = Eye {
            position: [-1.0, 0.0, 0.0],
            orientation: [0.0, half.sin(), 0.0, half.cos()],
            tangents: [-1.0, 1.0, -1.0, 1.0],
        };
        let moved = eye.relative_to(&origin);
        assert!(
            (moved.position[2] + 1.0).abs() < 1.0e-5 && moved.position[0].abs() < 1.0e-5,
            "one metre ahead: {:?}",
            moved.position
        );
    }

    #[test]
    fn the_screen_camera_looks_ahead_with_the_pictures_aspect() {
        let eye = Eye::screen_camera([1920, 1080]);
        let middle = eye.ray([0.5, 0.5]);
        assert!(
            middle[0].abs() < 1.0e-6 && (middle[2] + 1.0).abs() < 1.0e-6,
            "ahead: {middle:?}"
        );
        let [left, right, down, up] = eye.tangents;
        assert!(
            (up - 30.0_f32.to_radians().tan()).abs() < 1.0e-6 && (down + up).abs() < 1.0e-6,
            "60° high: {up} {down}"
        );
        assert!(
            ((right - left) / (up - down) - 1920.0 / 1080.0).abs() < 1.0e-4,
            "as wide as the picture"
        );
    }
}
