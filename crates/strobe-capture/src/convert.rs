// ============================================================================
// Module:       strobe_capture::convert
// Description:  A camera picture (YUY2, NV12, MJPEG, grey, RGB, BGR; top row
//               first), or a Spout or NDI one (RGBA, BGRA), to RGBA8 bottom
//               row first, into a reused buffer.
//
// Dependencies: image (MJPEG); crate::format, crate::backend
// ============================================================================

//! Pixel conversion, on the capture thread (M-04 proposal, step 2).
//!
//! Every converter writes RGBA8 with the **bottom row first**, GL's order,
//! so the picture is upright in `syn_Media` without another pass, and
//! writes into the caller's buffer, which is reused from picture to
//! picture. YUV is BT.601 limited range in integer arithmetic, as USB
//! cameras send it. MJPEG decodes through `image` (pure Rust, already
//! linked), never nokhwa's mozjpeg.
//!
//! The spike measured 1.75 ms for a 720p YUY2 or NV12 picture on a Ryzen 5
//! 5600X, and 5.6-6.3 ms for MJPEG (`docs/research/m04-webcam.md`).

use crate::backend::RawFrame;
use crate::format::PixelFormat;
use std::fmt;

/// A picture that could not be converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    /// Fewer bytes than the size and format need.
    Short {
        /// Bytes needed.
        needed: usize,
        /// Bytes there.
        got: usize,
    },
    /// A size the format cannot have: no pixels at all, an odd width for
    /// YUY2 or NV12, or an odd height for NV12.
    Size {
        /// Width.
        width: u32,
        /// Height.
        height: u32,
    },
    /// The JPEG did not decode, or decoded to another size.
    Jpeg(String),
}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Short { needed, got } => {
                write!(f, "a picture of {got} bytes, {needed} needed")
            }
            Self::Size { width, height } => write!(f, "a {width}x{height} picture"),
            Self::Jpeg(why) => write!(f, "a JPEG that did not decode: {why}"),
        }
    }
}

/// Converts `frame` into `out`, resizing `out` to `width * height * 4`.
///
/// # Errors
///
/// The bytes do not fit the size and format, or the picture has no pixels;
/// `out` is left as it was sized.
pub fn to_rgba(frame: &RawFrame<'_>, out: &mut Vec<u8>) -> Result<(), ConvertError> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 {
        // `chunks_exact` panics on a zero chunk size, and a release build
        // aborts on the panic: a source that says 0x0 is refused like any
        // other size it cannot have (D610).
        return Err(size(frame));
    }
    match frame.format {
        PixelFormat::Yuy2 => {
            if !w.is_multiple_of(2) {
                return Err(size(frame));
            }
            check(frame.data, w * h * 2)?;
            out.resize(w * h * 4, 255);
            yuy2(frame.data, w, h, out);
        }
        PixelFormat::Nv12 => {
            if !w.is_multiple_of(2) || !h.is_multiple_of(2) {
                return Err(size(frame));
            }
            check(frame.data, w * h * 3 / 2)?;
            out.resize(w * h * 4, 255);
            let rows = nv12_rows(frame.data.len(), w, h);
            nv12(frame.data, w, h, rows, out);
        }
        PixelFormat::Gray => {
            check(frame.data, w * h)?;
            out.resize(w * h * 4, 255);
            packed(frame.data, w, h, 1, out, |p, o| {
                if let (&[y], [r, g, b, _]) = (p, o) {
                    (*r, *g, *b) = (y, y, y);
                }
            });
        }
        PixelFormat::Rgb => {
            check(frame.data, w * h * 3)?;
            out.resize(w * h * 4, 255);
            packed(frame.data, w, h, 3, out, |p, o| {
                if let (&[pr, pg, pb], [r, g, b, _]) = (p, o) {
                    (*r, *g, *b) = (pr, pg, pb);
                }
            });
        }
        PixelFormat::Bgr => {
            check(frame.data, w * h * 3)?;
            out.resize(w * h * 4, 255);
            packed(frame.data, w, h, 3, out, |p, o| {
                if let (&[pb, pg, pr], [r, g, b, _]) = (p, o) {
                    (*r, *g, *b) = (pr, pg, pb);
                }
            });
        }
        PixelFormat::Rgba => {
            check(frame.data, w * h * 4)?;
            out.resize(w * h * 4, 255);
            // Already the layout: only the rows turn over, a copy each.
            for (row, line) in frame.data.chunks_exact(w * 4).take(h).enumerate() {
                if let Some(dst) = out.get_mut(row_range(h - 1 - row, w)) {
                    dst.copy_from_slice(line);
                }
            }
        }
        PixelFormat::Bgra => {
            check(frame.data, w * h * 4)?;
            out.resize(w * h * 4, 255);
            packed(frame.data, w, h, 4, out, |p, o| {
                if let (&[pb, pg, pr, pa], [r, g, b, a]) = (p, o) {
                    (*r, *g, *b, *a) = (pr, pg, pb, pa);
                }
            });
        }
        PixelFormat::Mjpeg => mjpeg(frame, out)?,
    }
    Ok(())
}

fn size(frame: &RawFrame<'_>) -> ConvertError {
    ConvertError::Size {
        width: frame.width,
        height: frame.height,
    }
}

fn check(data: &[u8], needed: usize) -> Result<(), ConvertError> {
    if data.len() < needed {
        return Err(ConvertError::Short {
            needed,
            got: data.len(),
        });
    }
    Ok(())
}

/// Rows of `w` pixels of `bytes` each, top first, to RGBA bottom first.
fn packed(
    src: &[u8],
    w: usize,
    h: usize,
    bytes: usize,
    out: &mut [u8],
    pixel: impl Fn(&[u8], &mut [u8]),
) {
    for (row, line) in src.chunks_exact(w * bytes).take(h).enumerate() {
        let Some(dst) = out.get_mut(row_range(h - 1 - row, w)) else {
            return;
        };
        for (p, o) in line.chunks_exact(bytes).zip(dst.as_chunks_mut::<4>().0) {
            pixel(p, o);
        }
    }
}

fn row_range(row: usize, w: usize) -> std::ops::Range<usize> {
    row * w * 4..(row + 1) * w * 4
}

fn yuy2(src: &[u8], w: usize, h: usize, out: &mut [u8]) {
    for (row, line) in src.chunks_exact(w * 2).take(h).enumerate() {
        let Some(dst) = out.get_mut(row_range(h - 1 - row, w)) else {
            return;
        };
        for (&[y0, u, y1, v], pair) in line
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<8>().0)
        {
            let (left, right) = pair.split_at_mut(4);
            yuv_pixel(y0, u, v, left);
            yuv_pixel(y1, u, v, right);
        }
    }
}

/// The rows an NV12 buffer of `len` bytes holds for a `w` x `h` picture:
/// `h`, or more when the buffer is exactly a picture padded to more rows.
/// A driver that aligns the height (1080 to 1088, a multiple of 16 or 32)
/// puts the chroma plane after the padded luma, so reading it from `w * h`
/// would take padding for colour.
fn nv12_rows(len: usize, w: usize, h: usize) -> usize {
    /// The most padding rows an alignment adds: up to a multiple of 32.
    const MAX_PAD: usize = 31;
    let twice = len * 2;
    let row = w * 3;
    if row == 0 || !twice.is_multiple_of(row) {
        return h;
    }
    let rows = twice / row;
    if rows > h && rows <= h + MAX_PAD && rows.is_multiple_of(2) {
        rows
    } else {
        h
    }
}

fn nv12(src: &[u8], w: usize, h: usize, rows: usize, out: &mut [u8]) {
    let (luma, chroma) = src.split_at((w * rows).min(src.len()));
    for row in 0..h {
        let (Some(ys), Some(uvs), Some(dst)) = (
            luma.get(row * w..(row + 1) * w),
            chroma.get((row / 2) * w..(row / 2 + 1) * w),
            out.get_mut(row_range(h - 1 - row, w)),
        ) else {
            return;
        };
        for ((&[y0, y1], &[u, v]), pair) in ys
            .as_chunks::<2>()
            .0
            .iter()
            .zip(uvs.as_chunks::<2>().0)
            .zip(dst.as_chunks_mut::<8>().0)
        {
            let (left, right) = pair.split_at_mut(4);
            yuv_pixel(y0, u, v, left);
            yuv_pixel(y1, u, v, right);
        }
    }
}

/// BT.601 limited range to RGB, 8.8 fixed point.
fn yuv_pixel(y: u8, u: u8, v: u8, out: &mut [u8]) {
    let c = (i32::from(y) - 16) * 298;
    let d = i32::from(u) - 128;
    let e = i32::from(v) - 128;
    let clamp = |x: i32| u8::try_from(((x + 128) >> 8).clamp(0, 255)).unwrap_or(u8::MAX);
    if let [r, g, b, _] = out {
        *r = clamp(c + 409 * e);
        *g = clamp(c - 100 * d - 208 * e);
        *b = clamp(c + 516 * d);
    }
}

/// The DHT segment of JPEG's standard Huffman tables (T.81 Annex K.3), the
/// tables a UVC camera's MJPEG frame uses when it leaves its own out, as
/// the UVC MJPEG payload allows.
const STANDARD_TABLES: [u8; 420] = [
    // DHT, 418 bytes after the marker.
    0xFF, 0xC4, 0x01, 0xA2,
    // Table K.3, luminance DC: class and id, code counts by length, values.
    0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B,
    // Table K.4, chrominance DC: class and id, code counts by length, values.
    0x01, 0x00, 0x03, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B,
    // Table K.5, luminance AC: class and id, code counts by length, values.
    0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05, 0x04, 0x04, 0x00, 0x00, 0x01,
    0x7D, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61,
    0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1,
    0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27,
    0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88,
    0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6,
    0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4,
    0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1,
    0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7,
    0xF8, 0xF9, 0xFA,
    // Table K.6, chrominance AC: class and id, code counts by length, values.
    0x11, 0x00, 0x02, 0x01, 0x02, 0x04, 0x04, 0x03, 0x04, 0x07, 0x05, 0x04, 0x04, 0x00, 0x01, 0x02,
    0x77, 0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61,
    0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52,
    0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19, 0x1A,
    0x26, 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47,
    0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67,
    0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x82, 0x83, 0x84, 0x85, 0x86,
    0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4,
    0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2,
    0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9,
    0xDA, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7,
    0xF8, 0xF9, 0xFA,
];

/// Whether the JPEG `data` defines Huffman tables before its scan, reading
/// only the segment headers. Anything it cannot follow counts as yes, so a
/// frame it does not understand reaches the decoder untouched.
fn has_tables(data: &[u8]) -> bool {
    /// The markers whose segment carries no length.
    const STANDALONE: std::ops::RangeInclusive<u8> = 0xD0..=0xD8;
    if data.get(..2) != Some(&[0xFF, 0xD8]) {
        return true;
    }
    let mut at = 2;
    loop {
        let Some(&[0xFF, marker]) = data.get(at..at + 2) else {
            return true;
        };
        match marker {
            0xC4 => return true,
            0xDA => return false,
            // A fill byte before a marker.
            0xFF => at += 1,
            _ if STANDALONE.contains(&marker) || marker == 0x01 => at += 2,
            _ => {
                let Some(&[high, low]) = data.get(at + 2..at + 4) else {
                    return true;
                };
                at += 2 + usize::from(u16::from_be_bytes([high, low]));
            }
        }
    }
}

fn mjpeg(frame: &RawFrame<'_>, out: &mut Vec<u8>) -> Result<(), ConvertError> {
    // A frame without tables gets the standard ones after its SOI: `image`
    // supplies them only when an `AVI1` marker says the frame is MJPEG, and
    // a UVC camera need not send one. This copies the frame, which the
    // decode's own allocation dwarfs.
    let patched: Vec<u8>;
    let data = if has_tables(frame.data) {
        frame.data
    } else {
        let (soi, rest) = frame.data.split_at(2);
        patched = [soi, STANDARD_TABLES.as_slice(), rest].concat();
        &patched
    };
    let decoded = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg)
        .map_err(|error| ConvertError::Jpeg(error.to_string()))?
        .into_rgba8();
    let (w, h) = (decoded.width() as usize, decoded.height() as usize);
    if (decoded.width(), decoded.height()) != (frame.width, frame.height) {
        return Err(ConvertError::Jpeg(format!(
            "{w}x{h}, not the {}x{} the camera said",
            frame.width, frame.height
        )));
    }
    out.resize(w * h * 4, 255);
    for (row, line) in decoded.as_raw().chunks_exact(w * 4).enumerate() {
        if let Some(dst) = out.get_mut(row_range(h - 1 - row, w)) {
            dst.copy_from_slice(line);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn frame(format: PixelFormat, width: u32, height: u32, data: &[u8]) -> RawFrame<'_> {
        RawFrame {
            format,
            width,
            height,
            data,
        }
    }

    fn pixel(out: &[u8], i: usize) -> [u8; 4] {
        let mut p = [0; 4];
        if let Some(src) = out.get(i * 4..i * 4 + 4) {
            p.copy_from_slice(src);
        }
        p
    }

    #[test]
    fn yuy2_is_flipped_and_full_range() -> Result<()> {
        // 2x2: top row white, bottom row black.
        let data = [235, 128, 235, 128, 16, 128, 16, 128];
        let mut out = Vec::new();
        to_rgba(&frame(PixelFormat::Yuy2, 2, 2, &data), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        assert_eq!(out.len(), 16, "RGBA for 4 pixels");
        assert_eq!(pixel(&out, 0), [0, 0, 0, 255], "bottom row first: black");
        assert_eq!(pixel(&out, 2), [255, 255, 255, 255], "then the top: white");
        Ok(())
    }

    #[test]
    fn nv12_reads_its_chroma_plane() -> Result<()> {
        // 2x2 of Y 81, U 90, V 240: BT.601 red.
        let data = [81, 81, 81, 81, 90, 240];
        let mut out = Vec::new();
        to_rgba(&frame(PixelFormat::Nv12, 2, 2, &data), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let [r, g, b, a] = pixel(&out, 3);
        assert!(
            r > 240 && g < 20 && b < 20 && a == 255,
            "red: {r} {g} {b} {a}"
        );
        Ok(())
    }

    #[test]
    fn nv12_padded_to_more_rows_finds_its_chroma_plane() -> Result<()> {
        // 2x2 red in a buffer padded to 4 rows, as a driver that aligns
        // 1080 to 1088 hands it over: the chroma plane starts after the
        // padded luma, not after the picture's own rows.
        let data = [81, 81, 81, 81, 0, 0, 0, 0, 90, 240, 0, 0];
        let mut out = Vec::new();
        to_rgba(&frame(PixelFormat::Nv12, 2, 2, &data), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        for i in 0..4 {
            let [r, g, b, a] = pixel(&out, i);
            assert!(
                r > 240 && g < 20 && b < 20 && a == 255,
                "pixel {i} is red: {r} {g} {b} {a}"
            );
        }
        Ok(())
    }

    #[test]
    fn packed_formats_keep_their_channels() -> Result<()> {
        let mut out = Vec::new();
        to_rgba(&frame(PixelFormat::Bgr, 1, 1, &[1, 2, 3]), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        assert_eq!(pixel(&out, 0), [3, 2, 1, 255], "BGR swapped");
        to_rgba(&frame(PixelFormat::Rgb, 1, 1, &[1, 2, 3]), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        assert_eq!(pixel(&out, 0), [1, 2, 3, 255], "RGB as is");
        to_rgba(&frame(PixelFormat::Gray, 1, 2, &[10, 20]), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        assert_eq!(pixel(&out, 0), [20, 20, 20, 255], "grey, flipped");
        Ok(())
    }

    #[test]
    fn four_byte_pictures_turn_over_and_keep_alpha() -> Result<()> {
        // 1x2: top pixel first, as Spout and NDI send them.
        let mut out = Vec::new();
        let top_then_bottom = [1, 2, 3, 4, 5, 6, 7, 8];
        to_rgba(&frame(PixelFormat::Rgba, 1, 2, &top_then_bottom), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        assert_eq!(pixel(&out, 0), [5, 6, 7, 8], "RGBA: bottom row first");
        assert_eq!(pixel(&out, 1), [1, 2, 3, 4], "then the top");
        to_rgba(&frame(PixelFormat::Bgra, 1, 2, &top_then_bottom), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        assert_eq!(pixel(&out, 0), [7, 6, 5, 8], "BGRA swapped, flipped");
        assert_eq!(
            to_rgba(&frame(PixelFormat::Rgba, 2, 1, &[0; 7]), &mut out),
            Err(ConvertError::Short { needed: 8, got: 7 }),
            "one byte short"
        );
        Ok(())
    }

    #[test]
    fn short_or_odd_pictures_are_refused() {
        let mut out = Vec::new();
        assert_eq!(
            to_rgba(&frame(PixelFormat::Yuy2, 2, 2, &[0; 7]), &mut out),
            Err(ConvertError::Short { needed: 8, got: 7 }),
            "one byte short"
        );
        assert_eq!(
            to_rgba(&frame(PixelFormat::Nv12, 3, 2, &[0; 9]), &mut out),
            Err(ConvertError::Size {
                width: 3,
                height: 2
            }),
            "odd width"
        );
        assert!(out.is_empty(), "nothing written on refusal");
    }

    #[test]
    fn a_picture_with_no_pixels_is_refused_not_a_panic() {
        let formats = [
            PixelFormat::Yuy2,
            PixelFormat::Nv12,
            PixelFormat::Gray,
            PixelFormat::Rgb,
            PixelFormat::Bgr,
            PixelFormat::Rgba,
            PixelFormat::Bgra,
            PixelFormat::Mjpeg,
        ];
        for format in formats {
            for (width, height) in [(0, 0), (0, 2), (2, 0)] {
                let mut out = Vec::new();
                assert_eq!(
                    to_rgba(&frame(format, width, height, &[]), &mut out),
                    Err(ConvertError::Size { width, height }),
                    "{format} {width}x{height}"
                );
            }
        }
    }

    #[test]
    fn mjpeg_decodes_upright() -> Result<()> {
        // 16x16: top half white, bottom half black.
        let mut picture = image::RgbImage::new(16, 16);
        for (_, y, p) in picture.enumerate_pixels_mut() {
            *p = if y < 8 {
                image::Rgb([255, 255, 255])
            } else {
                image::Rgb([0, 0, 0])
            };
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95).encode_image(&picture)?;
        let mut out = Vec::new();
        to_rgba(&frame(PixelFormat::Mjpeg, 16, 16, &jpeg), &mut out)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        assert_eq!(out.len(), 16 * 16 * 4, "RGBA");
        assert!(pixel(&out, 0)[0] < 30, "bottom row first: black");
        assert!(pixel(&out, 16 * 15)[0] > 225, "top row last: white");
        let wrong = to_rgba(&frame(PixelFormat::Mjpeg, 8, 8, &jpeg), &mut out);
        assert!(
            matches!(wrong, Err(ConvertError::Jpeg(_))),
            "a size the camera did not say"
        );
        Ok(())
    }

    /// `jpeg` without its DHT segments, as a UVC camera may send it.
    fn without_tables(jpeg: &[u8]) -> Result<Vec<u8>> {
        let mut out = jpeg.get(..2).unwrap_or_default().to_vec();
        let mut at = 2;
        loop {
            let Some(&[0xFF, marker, high, low]) = jpeg.get(at..at + 4) else {
                anyhow::bail!("no start of scan at byte {at}");
            };
            if marker == 0xDA {
                out.extend_from_slice(jpeg.get(at..).unwrap_or_default());
                return Ok(out);
            }
            let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
            if marker != 0xC4 {
                out.extend_from_slice(jpeg.get(at..end).unwrap_or_default());
            }
            at = end;
        }
    }

    #[test]
    fn mjpeg_without_huffman_tables_decodes_with_the_standard_ones() -> Result<()> {
        // A UVC camera may leave the DHT segment out of every frame and
        // expect the decoder to use JPEG's standard tables (UVC MJPEG
        // payload; T.81 Annex K.3), which is what the encoder used.
        let mut picture = image::RgbImage::new(16, 16);
        for (x, y, p) in picture.enumerate_pixels_mut() {
            *p = image::Rgb([(x * 16) as u8, (y * 16) as u8, 128]);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95).encode_image(&picture)?;
        let bare = without_tables(&jpeg)?;
        assert!(bare.len() < jpeg.len(), "the tables were taken out");
        let mut whole = Vec::new();
        to_rgba(&frame(PixelFormat::Mjpeg, 16, 16, &jpeg), &mut whole)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut out = Vec::new();
        to_rgba(&frame(PixelFormat::Mjpeg, 16, 16, &bare), &mut out)
            .map_err(|e| anyhow::anyhow!("a frame without tables: {e}"))?;
        assert_eq!(out, whole, "the same picture as with its tables");
        Ok(())
    }
}
