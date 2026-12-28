// ============================================================================
// Module:       strobe_app::theme_tweak
// Description:  The operator's changes to a theme: its accent, tint,
//               brightness, contrast and corners, laid over the theme's own
//               colours so that the result is still readable.
//
// Dependencies: serde; crate::color; crate::palette (ThemeSpec, Palette)
// ============================================================================

//! Changing a theme without writing a theme file (D1366).
//!
//! A tweak is five numbers and choices saved under the theme's id, so each
//! theme keeps its own. It works on what the theme file states
//! ([`ThemeSpec`]) and not on the derived palette, so everything derived
//! (the selection, faint text, the scrollbar) follows as it would for a
//! theme written that way.
//!
//! ## It cannot make the window unreadable
//!
//! The shipped themes are checked for contrast when Strobe is built
//! (`palette`'s tests). A tweak is made at a venue, so the same rules are
//! applied while it is made: surfaces are pushed apart until each is told
//! from the next, and text, the accent and the status colours are moved
//! lighter or darker until they read. A change that would leave no room for
//! that (the brightest surfaces, say) is taken only as far as it goes.

use crate::color::{Oklab, Oklch, Rgb};
use crate::palette::{Corners, Mode, Palette, ThemeSpec};
use serde::{Deserialize, Serialize};

/// The accents offered beside the picker.
pub const ACCENTS: [Rgb; 8] = [
    Rgb::new(0x00, 0xe5, 0xff),
    Rgb::new(0x5b, 0x9c, 0xf8),
    Rgb::new(0xa7, 0x8b, 0xfa),
    Rgb::new(0xff, 0x6e, 0xc7),
    Rgb::new(0xff, 0x6b, 0x5e),
    Rgb::new(0xff, 0x9d, 0x3c),
    Rgb::new(0xff, 0xd4, 0x3b),
    Rgb::new(0x5f, 0xe0, 0x8a),
];

/// Text on every surface (WCAG AAA), and the margin that rounding to eight
/// bits needs.
const TEXT: f32 = 7.05;
/// Muted text and status words on every surface (WCAG AA), likewise.
const SECONDARY: f32 = 4.55;
/// A focus ring on every surface, likewise.
const RING: f32 = 3.05;
/// Two surfaces told apart, likewise.
const LAYERS: f32 = 1.065;
/// How much of a status colour its chip's plate is (`widgets::chip_over`).
const CHIP: f32 = 38.0 / 255.0;
/// The chroma of a surface tinted all the way.
const TINT_CHROMA: f32 = 0.07;
/// One step of lightness when a colour is moved until it reads.
const STEP: f32 = 0.004;

/// What the operator changed about one theme.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeTweak {
    /// The accent as `#rrggbb`; `None` for the theme's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// How far the surfaces take the accent's hue, 0 to 1.
    pub tint: f32,
    /// Darker (to -1) or brighter (to 1) surfaces.
    pub brightness: f32,
    /// Stronger text and borders, 0 to 1.
    pub contrast: f32,
    /// The corners; `None` for the theme's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corners: Option<Corners>,
}

/// `value` in `least..=most`; 0 when it is no number, as a file can say.
fn within(value: f32, least: f32, most: f32) -> f32 {
    if value.is_finite() {
        value.clamp(least, most)
    } else {
        0.0
    }
}

/// `colour` moved in `step`s of lightness until `reads`, or as far as it goes.
fn moved(colour: Rgb, step: f32, reads: impl Fn(Rgb) -> bool) -> Rgb {
    let mut lch = Oklch::from_rgb(colour);
    let mut now = colour;
    while !reads(now) {
        let next = lch.l + step;
        if !(0.0..=1.0).contains(&next) {
            return if step > 0.0 {
                Rgb::new(255, 255, 255)
            } else {
                Rgb::new(0, 0, 0)
            };
        }
        lch.l = next;
        now = lch.to_rgb();
    }
    now
}

impl ThemeTweak {
    /// Whether nothing is changed.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// `spec` with this tweak laid over it. `None` when a colour does not
    /// parse, as [`Palette::derive`] says of a theme file.
    #[must_use]
    pub fn over(&self, spec: &ThemeSpec) -> Option<ThemeSpec> {
        /// How often the tint and the brightness are taken back a tenth
        /// before the theme's own surfaces are kept.
        const TRIES: u8 = 10;
        let mut made = None;
        for taken_back in 0..=TRIES {
            let strength = f32::from(TRIES - taken_back) / f32::from(TRIES);
            let candidate = self.at_strength(spec, strength)?;
            let reads = reads(&candidate);
            made = Some(candidate);
            if reads {
                break;
            }
        }
        made
    }

    /// The tweak with its tint and brightness at `strength` of what they are.
    fn at_strength(&self, spec: &ThemeSpec, strength: f32) -> Option<ThemeSpec> {
        let dark = match spec.mode {
            Mode::Dark => true,
            Mode::Light => false,
        };
        // Towards the text: lighter in a dark theme, darker in a light one.
        let forward = if dark { STEP } else { -STEP };
        let accent = match self.accent.as_deref().and_then(Rgb::parse) {
            Some(accent) => accent,
            None => Rgb::parse(&spec.accent)?,
        };
        let tint = within(self.tint, 0.0, 1.0) * strength;
        let brightness = within(self.brightness, -1.0, 1.0) * strength;
        let contrast = within(self.contrast, 0.0, 1.0);
        let surface = |text: &str| Some(lit(Rgb::parse(text)?, accent, tint, brightness, dark));
        let mut layers = [
            surface(&spec.app)?,
            surface(&spec.panel)?,
            surface(&spec.raised)?,
            surface(&spec.hover)?,
        ];
        let own = [
            Rgb::parse(&spec.app)?,
            Rgb::parse(&spec.panel)?,
            Rgb::parse(&spec.raised)?,
            Rgb::parse(&spec.hover)?,
        ];
        separate(&mut layers, own);
        let [app, panel, raised, hover] = layers;

        // A status word is read on a plate of its own colour, on the app
        // and on a panel.
        let on_chip = |colour: Rgb| {
            [app, panel]
                .iter()
                .all(|surface| colour.contrast(surface.lerp(colour, CHIP)) >= SECONDARY)
        };
        let on_all = |colour: Rgb, least: f32| layers.iter().all(|s| colour.contrast(*s) >= least);
        let accent = moved(accent, forward, |c| on_chip(c) && on_all(c, RING));
        let status = |text: &str| {
            Some(moved(Rgb::parse(text)?, forward, |c| {
                on_chip(c) && on_all(c, SECONDARY)
            }))
        };

        let selection = Palette::selection_fill(accent, panel, spec.mode);
        let extreme = if dark {
            Rgb::new(255, 255, 255)
        } else {
            Rgb::new(0, 0, 0)
        };
        let words = |colour: Rgb, least: f32| {
            moved(colour, forward, |c| {
                on_all(c, least) && c.contrast(selection) >= least
            })
        };
        let text = words(Rgb::parse(&spec.text)?.lerp(extreme, contrast), TEXT);
        let muted = Rgb::parse(&spec.text_muted)?.lerp(text, contrast * 0.6);
        let border = surface(&spec.border)?.lerp(muted, contrast * 0.6);
        Some(ThemeSpec {
            app: app.to_hex(),
            panel: panel.to_hex(),
            raised: raised.to_hex(),
            hover: hover.to_hex(),
            border: border.to_hex(),
            accent: accent.to_hex(),
            text: text.to_hex(),
            text_muted: words(muted, SECONDARY).to_hex(),
            danger: status(&spec.danger)?.to_hex(),
            warning: status(&spec.warning)?.to_hex(),
            success: status(&spec.success)?.to_hex(),
            info: match &spec.info {
                Some(info) => Some(status(info)?.to_hex()),
                None => None,
            },
            corners: self.corners.unwrap_or(spec.corners),
            ..spec.clone()
        })
    }
}

/// A surface tinted with `accent`'s hue and made brighter or darker.
fn lit(surface: Rgb, accent: Rgb, tint: f32, brightness: f32, dark: bool) -> Rgb {
    let hue = Oklch::from_rgb(accent);
    let lab = Oklab::from_rgb(surface);
    // A grey accent has no hue to give.
    let chroma = TINT_CHROMA.min(hue.c);
    let (sin, cos) = hue.h.to_radians().sin_cos();
    let a = lab.a + (chroma * cos - lab.a) * tint;
    let b = lab.b + (chroma * sin - lab.b) * tint;
    let l = match (dark, brightness >= 0.0) {
        (true, true) => lab.l + 0.20 * brightness,
        (true, false) => lab.l * (1.0 + 0.7 * brightness),
        (false, true) => lab.l + (1.0 - lab.l) * 0.7 * brightness,
        (false, false) => lab.l + 0.16 * brightness,
    };
    Oklch::new(l, a.hypot(b), b.atan2(a).to_degrees()).to_rgb()
}

/// Moves each surface away from the one behind it, the way the theme's own
/// (`own`) go, until the two are told apart. One already at black or white
/// stays, and the one behind it moves the other way.
fn separate(layers: &mut [Rgb; 4], own: [Rgb; 4]) {
    for front in 1..layers.len() {
        let back = front - 1;
        let (Some(&behind), Some(&here)) = (layers.get(back), layers.get(front)) else {
            continue;
        };
        let lighter = match (own.get(back), own.get(front)) {
            (Some(back), Some(front)) => front.luminance() > back.luminance(),
            (None, _) | (_, None) => true,
        };
        let step = if lighter { STEP } else { -STEP };
        let apart =
            |a: Rgb, b: Rgb| a.contrast(b) >= LAYERS && (a.luminance() > b.luminance()) == lighter;
        let moved_front = moved(here, step, |c| apart(c, behind));
        if let Some(slot) = layers.get_mut(front) {
            *slot = moved_front;
        }
        // The front one ran out of room: the ones behind make it, as far
        // back as each move closes on the next.
        for back in (0..front).rev() {
            let (Some(&behind), Some(&here)) = (layers.get(back), layers.get(back + 1)) else {
                break;
            };
            let lighter = match (own.get(back), own.get(back + 1)) {
                (Some(back), Some(front)) => front.luminance() > back.luminance(),
                (None, _) | (_, None) => true,
            };
            let apart = |c: Rgb| {
                here.contrast(c) >= LAYERS && (here.luminance() > c.luminance()) == lighter
            };
            if apart(behind) {
                break;
            }
            let step = if lighter { -STEP } else { STEP };
            if let Some(slot) = layers.get_mut(back) {
                *slot = moved(behind, step, apart);
            }
        }
    }
}

/// Whether what `spec` derives to can be read: text and muted text on every
/// surface and on a selection, and each surface told from the next.
fn reads(spec: &ThemeSpec) -> bool {
    let Some(palette) = Palette::derive(spec) else {
        return false;
    };
    let surfaces = palette.surfaces();
    let on = |colour: Rgb, least: f32| {
        surfaces
            .iter()
            .chain(std::iter::once(&palette.selection))
            .all(|surface| colour.contrast(*surface) >= least)
    };
    on(palette.text, 7.0)
        && on(palette.text_muted, 4.5)
        && on(palette.text_faint, 4.5)
        && surfaces
            .windows(2)
            .all(|pair| matches!(pair, [a, b] if a.contrast(*b) >= 1.06))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tweak(tint: f32, brightness: f32, contrast: f32) -> ThemeTweak {
        ThemeTweak {
            tint,
            brightness,
            contrast,
            ..ThemeTweak::default()
        }
    }

    #[test]
    fn a_damaged_file_changes_nothing_it_cannot_read() {
        assert_eq!(within(f32::NAN, -1.0, 1.0), 0.0, "no number");
        assert_eq!(within(9.0, -1.0, 1.0), 1.0, "too much");
        assert!(ThemeTweak::default().is_default(), "nothing changed");
        assert!(!tweak(0.1, 0.0, 0.0).is_default(), "something changed");
    }

    #[test]
    fn black_and_white_surfaces_still_come_apart() {
        for flat in [Rgb::new(0, 0, 0), Rgb::new(255, 255, 255)] {
            let own = [
                Rgb::new(238, 241, 246),
                Rgb::new(247, 249, 252),
                Rgb::new(234, 238, 245),
                Rgb::new(221, 227, 238),
            ];
            let mut layers = [flat; 4];
            separate(&mut layers, own);
            for pair in layers.windows(2) {
                assert!(
                    matches!(pair, [a, b] if a.contrast(*b) >= 1.06),
                    "{flat:?} gives {layers:?}"
                );
            }
        }
    }
}
