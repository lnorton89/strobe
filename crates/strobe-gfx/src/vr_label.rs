// ============================================================================
// Module:       strobe_gfx::vr_label
// Description:  The small label a headset shows while a controller changes
//               a setting: a 5x7 bitmap font, the label drawn into RGBA on
//               the CPU, and the texture it is uploaded to.
//
// Dependencies: crate::gl
// ============================================================================

//! The VR label (D762).
//!
//! With a headset on, the control window is out of sight, so a controller
//! that changes a setting needs to say which setting and where it is. The
//! label is two lines: a title (the setting's or scene's name) and either a
//! value bar with its number or a second line of text. [`rasterize`] draws
//! it into RGBA with a built-in 5x7 font at twice size, so nothing is loaded
//! and no font library is needed. [`Label`] uploads it only when its text
//! changes, which is when an operator moves a control, never once a frame.
//! `vr::Surround` then draws it on a plane in front of the viewer.
//!
//! The font covers what a setting needs: `A`-`Z` (lower case is shown in
//! upper case), `0`-`9`, space and `. - + : / % ( ) < > ?`. `_` shows as a
//! space; anything else shows as `?`.

use crate::gl::{Format, Gl, Sampling, Texture};

/// The label's size in texels.
pub const WIDTH: i32 = 320;
/// See [`WIDTH`].
pub const HEIGHT: i32 = 80;

/// Font pixels per texel edge: each glyph is drawn twice size.
const SCALE: i32 = 2;
/// A glyph's advance, in texels.
const ADVANCE: i32 = 6 * SCALE;
/// The margin round the text, in texels.
const MARGIN: i32 = 12;
/// The most characters a line holds.
pub const LINE_CHARS: usize = ((WIDTH - 2 * MARGIN) / ADVANCE) as usize;

const BACKGROUND: [u8; 4] = [10, 10, 18, 215];
const BORDER: [u8; 4] = [255, 70, 200, 255];
const TEXT: [u8; 4] = [255, 255, 255, 255];
const BAR: [u8; 4] = [70, 230, 255, 255];
const TRACK: [u8; 4] = [60, 60, 80, 255];

/// A glyph's seven rows, five bits each, the leftmost pixel the highest bit.
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        ' ' | '_' => [0; 7],
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '3' => [
            0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        ':' => [
            0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000,
        ],
        '/' => [
            0b00000, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b00000,
        ],
        '%' => [
            0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011,
        ],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
        '<' => [
            0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010,
        ],
        '>' => [
            0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000,
        ],
        _ => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100,
        ],
    }
}

/// Writes `colour` at `[x, y]`, counted from the top left, into a
/// [`WIDTH`] x [`HEIGHT`] RGBA buffer stored bottom row first (GL's order).
fn put(out: &mut [u8], [x, y]: [i32; 2], colour: [u8; 4]) {
    if !(0..WIDTH).contains(&x) || !(0..HEIGHT).contains(&y) {
        return;
    }
    let row = HEIGHT - 1 - y;
    let Ok(at) = usize::try_from((row * WIDTH + x) * 4) else {
        return;
    };
    if let Some(texel) = out.get_mut(at..at + 4) {
        texel.copy_from_slice(&colour);
    }
}

fn fill(out: &mut [u8], [x0, y0]: [i32; 2], [x1, y1]: [i32; 2], colour: [u8; 4]) {
    for y in y0..y1 {
        for x in x0..x1 {
            put(out, [x, y], colour);
        }
    }
}

/// Draws `text` from `[x, y]` (its top left), at most `limit` characters.
fn text(out: &mut [u8], [x, y]: [i32; 2], line: &str, limit: usize) {
    for (index, c) in line.chars().take(limit).enumerate() {
        let left = x + index as i32 * ADVANCE;
        for (row, bits) in glyph(c).iter().enumerate() {
            for column in 0..5 {
                if bits & (0b10000 >> column) != 0 {
                    let px = left + column * SCALE;
                    let py = y + row as i32 * SCALE;
                    fill(out, [px, py], [px + SCALE, py + SCALE], TEXT);
                }
            }
        }
    }
}

/// Draws the label into `out` ([`WIDTH`] x [`HEIGHT`] RGBA, bottom row
/// first): `title` on the first line, then either a bar filled to `fill`
/// (0 to 1) with `detail` beside it, or `detail` alone.
pub fn rasterize(out: &mut [u8], title: &str, detail: &str, fill_to: Option<f32>) {
    fill(out, [0, 0], [WIDTH, HEIGHT], BACKGROUND);
    fill(out, [0, 0], [WIDTH, 2], BORDER);
    fill(out, [0, HEIGHT - 2], [WIDTH, HEIGHT], BORDER);
    text(out, [MARGIN, MARGIN], title, LINE_CHARS);
    let second = HEIGHT - MARGIN - 7 * SCALE;
    match fill_to {
        Some(amount) => {
            let bar_end = WIDTH - MARGIN - 7 * ADVANCE;
            let width = bar_end - MARGIN;
            let filled = (width as f32 * amount.clamp(0.0, 1.0)).round() as i32;
            fill(out, [MARGIN, second], [bar_end, second + 7 * SCALE], TRACK);
            fill(
                out,
                [MARGIN, second],
                [MARGIN + filled, second + 7 * SCALE],
                BAR,
            );
            text(out, [bar_end + ADVANCE, second], detail, 6);
        }
        None => text(out, [MARGIN, second], detail, LINE_CHARS),
    }
}

/// The label's texture and what it last showed, so it is drawn and uploaded
/// only when that changes.
#[derive(Debug)]
pub struct Label {
    gl: Gl,
    texture: Texture,
    pixels: Vec<u8>,
    title: String,
    detail: String,
    fill: Option<f32>,
}

impl Label {
    /// An empty label. Call with the context current.
    pub fn new(gl: &Gl) -> Result<Self, String> {
        let pixels = vec![0_u8; (WIDTH * HEIGHT * 4) as usize];
        let texture = gl.texture_2d(
            WIDTH,
            HEIGHT,
            Format::Rgba8,
            Sampling::LINEAR_CLAMP,
            Some(&pixels),
        )?;
        Ok(Self {
            gl: gl.clone(),
            texture,
            pixels,
            title: String::new(),
            detail: String::new(),
            fill: None,
        })
    }

    /// Shows `title` over `detail` (and a bar filled to `fill`), drawing and
    /// uploading only if any of them changed.
    pub fn show(&mut self, title: &str, detail: &str, fill: Option<f32>) -> Result<(), String> {
        if self.title == title && self.detail == detail && self.fill == fill {
            return Ok(());
        }
        title.clone_into(&mut self.title);
        detail.clone_into(&mut self.detail);
        self.fill = fill;
        rasterize(&mut self.pixels, title, detail, fill);
        self.gl.upload(&self.texture, &self.pixels)
    }

    /// The texture to draw.
    pub fn texture(&self) -> &Texture {
        &self.texture
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(out: &[u8], [x, y]: [i32; 2]) -> [u8; 4] {
        let row = HEIGHT - 1 - y;
        let i = ((row * WIDTH + x) * 4) as usize;
        [out[i], out[i + 1], out[i + 2], out[i + 3]]
    }

    #[test]
    fn every_glyph_fits_in_five_columns() {
        for c in (' '..='~').chain(['\u{e9}']) {
            assert!(
                glyph(c).iter().all(|row| *row < 0b100000),
                "{c:?} is five pixels wide"
            );
        }
    }

    #[test]
    fn lower_case_shows_as_upper_and_unknowns_as_a_question_mark() {
        assert_eq!(glyph('a'), glyph('A'), "a is A");
        assert_eq!(glyph('_'), glyph(' '), "_ is a space");
        assert_eq!(glyph('~'), glyph('?'), "unknown is ?");
    }

    #[test]
    fn the_label_has_text_where_text_goes_and_a_bar_filled_to_its_amount() {
        let mut out = vec![0_u8; (WIDTH * HEIGHT * 4) as usize];
        rasterize(&mut out, "I", "0.50", Some(0.5));
        // I's top bar: row 0, columns 1-3, so texels from MARGIN + 2.
        assert_eq!(at(&out, [MARGIN + 3, MARGIN]), TEXT, "the title is drawn");
        assert_eq!(
            at(&out, [MARGIN, MARGIN]),
            BACKGROUND,
            "and nothing beside it"
        );
        let second = HEIGHT - MARGIN - 7 * SCALE;
        let bar_end = WIDTH - MARGIN - 7 * ADVANCE;
        let middle = MARGIN + (bar_end - MARGIN) / 2;
        assert_eq!(at(&out, [middle - 2, second + 3]), BAR, "filled to half");
        assert_eq!(
            at(&out, [middle + 2, second + 3]),
            TRACK,
            "the rest is track"
        );
        assert_eq!(at(&out, [0, 0]), BORDER, "the border");
    }

    #[test]
    fn a_long_title_is_cut_at_the_line() {
        let mut out = vec![0_u8; (WIDTH * HEIGHT * 4) as usize];
        let long = "W".repeat(LINE_CHARS + 10);
        rasterize(&mut out, &long, "", None);
        let past = MARGIN + LINE_CHARS as i32 * ADVANCE;
        assert!(
            (past..WIDTH).all(|x| at(&out, [x, MARGIN + 6]) != TEXT),
            "nothing drawn past the last character"
        );
    }
}
