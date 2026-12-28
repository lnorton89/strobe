// ============================================================================
// Module:       strobe_app::ui::m3
// Description:  The Material 3 adapter: Strobe's icons as Material Symbols,
//               its palette as M3 colour roles, its density as the theme's,
//               and the egui-material3 theme installed on the context.
//
// Dependencies: egui, egui_material3; crate::{color, icon, palette}, super::theme.
// ============================================================================

//! The seam between Strobe and `egui-material3` (D710).
//!
//! Three levers carry the whole control window, because every pane draws
//! through them:
//!
//! - **Colour.** [`scheme`] maps each M3 colour role a widget reads from the
//!   theme's own [`Palette`], so a theme keeps its look and the library's
//!   widgets agree with Strobe's hand-painted surfaces.
//! - **Size.** [`install`] gives the library Strobe's density as a theme-wide
//!   M3 density and type scale, so no pane passes sizes to a widget.
//! - **Icons.** [`symbol`] names the Material Symbol for each [`Icon`];
//!   `super::icon::paint` draws the glyph.

use super::theme::{self, Density};
use crate::color::Rgb;
use crate::icon::Icon;
use crate::palette::{Mode, Palette};
use egui::FontFamily;
use egui_material3::color::Variant;
use egui_material3::fonts::SymbolStyle;
use egui_material3::material_symbol as ms;
use egui_material3::{ColorRole, MaterialTheme};
use std::sync::OnceLock;

/// The Material Symbol name and code point for `icon`.
#[must_use]
pub fn symbol(icon: Icon) -> (&'static str, char) {
    match icon {
        Icon::Perform => ("play_circle", ms::ICON_PLAY_CIRCLE),
        Icon::Library => ("photo_library", ms::ICON_PHOTO_LIBRARY),
        Icon::Playlist => ("queue_music", ms::ICON_QUEUE_MUSIC),
        Icon::Editor => ("code", ms::ICON_CODE),
        Icon::Mapping => ("cable", ms::ICON_CABLE),
        Icon::Diagnostics => ("monitoring", ms::ICON_MONITORING),
        Icon::Settings => ("settings", ms::ICON_SETTINGS),
        Icon::Prev => ("skip_previous", ms::ICON_SKIP_PREVIOUS),
        Icon::Next => ("skip_next", ms::ICON_SKIP_NEXT),
        Icon::Play => ("play_arrow", ms::ICON_PLAY_ARROW),
        Icon::Pause => ("pause", ms::ICON_PAUSE),
        Icon::Blackout => ("power_settings_new", ms::ICON_POWER_SETTINGS_NEW),
        Icon::ChevronRight => ("chevron_right", ms::ICON_CHEVRON_RIGHT),
        Icon::ChevronDown => ("expand_more", ms::ICON_EXPAND_MORE),
        Icon::Search => ("search", ms::ICON_SEARCH),
        Icon::Close => ("close", ms::ICON_CLOSE),
        Icon::WindowMinimise => ("minimize", ms::ICON_MINIMIZE),
        Icon::WindowMaximise => ("crop_square", ms::ICON_CROP_SQUARE),
        Icon::WindowRestore => ("filter_none", ms::ICON_FILTER_NONE),
        Icon::Check => ("check_circle", ms::ICON_CHECK_CIRCLE),
        Icon::Warning => ("warning", ms::ICON_WARNING),
        Icon::Error => ("error", ms::ICON_ERROR),
        Icon::Info => ("info", ms::ICON_INFO),
        Icon::Refresh => ("refresh", ms::ICON_REFRESH),
        Icon::Reset => ("restart_alt", ms::ICON_RESTART_ALT),
        Icon::Copy => ("content_copy", ms::ICON_CONTENT_COPY),
        Icon::Folder => ("folder_open", ms::ICON_FOLDER_OPEN),
        Icon::Import => ("download", ms::ICON_DOWNLOAD),
        Icon::Output => ("desktop_windows", ms::ICON_DESKTOP_WINDOWS),
        Icon::Fullscreen => ("fullscreen", ms::ICON_FULLSCREEN),
        Icon::Audio => ("graphic_eq", ms::ICON_GRAPHIC_EQ),
        Icon::Controls => ("tune", ms::ICON_TUNE),
        Icon::Star => ("star", ms::ICON_STAR),
        Icon::Dice => ("casino", ms::ICON_CASINO),
        Icon::More => ("more_horiz", ms::ICON_MORE_HORIZ),
        Icon::Camera => ("photo_camera", ms::ICON_PHOTO_CAMERA),
        Icon::ArrowUp => ("arrow_upward", ms::ICON_ARROW_UPWARD),
        Icon::ArrowDown => ("arrow_downward", ms::ICON_ARROW_DOWNWARD),
        Icon::Plus => ("add", ms::ICON_ADD),
        Icon::Appearance => ("palette", ms::ICON_PALETTE),
        Icon::Keyboard => ("keyboard", ms::ICON_KEYBOARD),
        Icon::Hold => ("lock_clock", ms::ICON_LOCK_CLOCK),
        Icon::Chat => ("chat", ms::ICON_CHAT),
        Icon::Tap => ("touch_app", ms::ICON_TOUCH_APP),
        Icon::Sidebar => ("dock_to_right", ms::ICON_DOCK_TO_RIGHT),
        Icon::Pin => ("keep", ms::ICON_KEEP),
        Icon::Moon => ("dark_mode", ms::ICON_DARK_MODE),
        Icon::Sun => ("light_mode", ms::ICON_LIGHT_MODE),
        Icon::Edit => ("edit", ms::ICON_EDIT),
        Icon::Delete => ("delete", ms::ICON_DELETE),
        Icon::Save => ("save", ms::ICON_SAVE),
        Icon::Layout => ("dashboard", ms::ICON_DASHBOARD),
        Icon::Motion => ("animation", ms::ICON_ANIMATION),
        Icon::TextSize => ("format_size", ms::ICON_FORMAT_SIZE),
        Icon::Density => ("density_medium", ms::ICON_DENSITY_MEDIUM),
        Icon::Minus => ("remove", ms::ICON_REMOVE),
        Icon::Tempo => ("speed", ms::ICON_SPEED),
        Icon::BeatOne => ("looks_one", ms::ICON_LOOKS_ONE),
        Icon::Contrast => ("contrast", ms::ICON_CONTRAST),
    }
}

/// The font family the outlined symbols are drawn in, built once so a
/// frame clones an `Arc` rather than formatting a name.
#[must_use]
pub fn symbol_family() -> FontFamily {
    static FAMILY: OnceLock<FontFamily> = OnceLock::new();
    FAMILY
        .get_or_init(|| egui_material3::fonts::symbol_family(SymbolStyle::Outlined, false, 400))
        .clone()
}

/// Adds Roboto (in front of the proportional faces) and the outlined
/// Material Symbols to `defs`.
pub fn add_fonts(defs: &mut egui::FontDefinitions) {
    egui_material3::fonts::add_material_fonts_outlined(defs);
    centre_inline_symbols(defs);
}

/// How far, in ems, the symbols a library widget draws inline are moved
/// down. See [`centre_inline_symbols`].
const INLINE_SYMBOL_DROP: f32 = 0.12;

/// How the inline symbols are scaled: the library sets a button's icon in
/// the proportional font at the icon's size, where the symbol glyph's em
/// box is larger than a text line's.
const INLINE_SYMBOL_SCALE: f32 = 0.9;

/// Centres the symbols that the library's widgets draw inline with text.
///
/// A button with a leading icon sets the icon as a glyph of the symbol font
/// in the *proportional* family, which falls back to the symbols after
/// Roboto, so its row box (and where the glyph sits in it) is Roboto's. The
/// glyph then sits about 3 px above the label's centre in every pill button.
/// The library cannot be changed from here, so the symbols' place in that
/// fallback is: a copy of the same face with a tweak (a visual shift that
/// leaves the layout alone) stands in for the original in every family but
/// the symbols' own, which `icon::paint` centres by itself.
fn centre_inline_symbols(defs: &mut egui::FontDefinitions) {
    use egui_material3::fonts::{SymbolStyle, symbol_family_name};
    const INLINE: &str = "strobe-symbols-inline";
    let name = symbol_family_name(SymbolStyle::Outlined, false, 400);
    let Some(face) = defs.font_data.get(&name) else {
        return;
    };
    let tweaked = egui::FontData::clone(face).tweak(egui::FontTweak {
        scale: INLINE_SYMBOL_SCALE,
        y_offset_factor: INLINE_SYMBOL_DROP,
        y_offset: 0.0,
        ..egui::FontTweak::default()
    });
    defs.font_data.insert(INLINE.to_owned(), tweaked.into());
    let own = FontFamily::Name(name.clone().into());
    for (family, faces) in &mut defs.families {
        if *family == own {
            continue;
        }
        for face in faces.iter_mut().filter(|face| **face == name) {
            INLINE.clone_into(face);
        }
    }
}

/// The text colour that reads on `fill`: the theme's text or its
/// on-accent colour, whichever contrasts more.
fn on(palette: &Palette, fill: Rgb) -> Rgb {
    if fill.contrast(palette.text) >= fill.contrast(palette.text_on_accent) {
        palette.text
    } else {
        palette.text_on_accent
    }
}

/// The M3 colour scheme `palette` describes: every role the widgets read
/// mapped from the theme's own colours (D710), so a theme keeps its look
/// and Strobe's hand-painted surfaces and the library's widgets agree. The
/// fixed roles, shadow and scrim come from the tonal scheme of the accent,
/// which nothing in Strobe paints with.
#[must_use]
pub fn scheme(palette: &Palette) -> egui_material3::ColorScheme {
    let dark = match palette.mode {
        Mode::Dark => true,
        Mode::Light => false,
    };
    let mut colors = egui_material3::ColorScheme::from_seed(
        theme::rgb(palette.accent),
        Variant::TonalSpot,
        dark,
        0.0,
    );
    let error_container = palette.danger.lerp(palette.panel, 0.7);
    let tertiary_container = palette.info.lerp(palette.panel, 0.7);
    let roles = [
        (ColorRole::Primary, palette.accent),
        (ColorRole::SurfaceTint, palette.accent),
        (ColorRole::OnPrimary, palette.text_on_accent),
        (ColorRole::PrimaryContainer, palette.accent_soft),
        (
            ColorRole::OnPrimaryContainer,
            on(palette, palette.accent_soft),
        ),
        (ColorRole::Secondary, palette.accent_hover),
        (ColorRole::OnSecondary, on(palette, palette.accent_hover)),
        (ColorRole::SecondaryContainer, palette.selection),
        (ColorRole::OnSecondaryContainer, palette.selection_text),
        (ColorRole::Tertiary, palette.info),
        (ColorRole::OnTertiary, on(palette, palette.info)),
        (ColorRole::TertiaryContainer, tertiary_container),
        (
            ColorRole::OnTertiaryContainer,
            on(palette, tertiary_container),
        ),
        (ColorRole::Error, palette.danger),
        (ColorRole::OnError, on(palette, palette.danger)),
        (ColorRole::ErrorContainer, error_container),
        (ColorRole::OnErrorContainer, on(palette, error_container)),
        (ColorRole::Background, palette.app),
        (ColorRole::OnBackground, palette.text),
        (ColorRole::Surface, palette.app),
        (ColorRole::OnSurface, palette.text),
        (ColorRole::SurfaceVariant, palette.raised),
        (ColorRole::OnSurfaceVariant, palette.text_muted),
        (ColorRole::Outline, palette.border_strong),
        (ColorRole::OutlineVariant, palette.border),
        (ColorRole::InverseSurface, palette.text),
        (ColorRole::InverseOnSurface, palette.app),
        (
            ColorRole::InversePrimary,
            palette.accent.lerp(palette.app, 0.4),
        ),
        (ColorRole::SurfaceDim, palette.app),
        (ColorRole::SurfaceBright, palette.hover),
        (ColorRole::SurfaceContainerLowest, palette.app),
        (ColorRole::SurfaceContainerLow, palette.panel),
        (
            ColorRole::SurfaceContainer,
            palette.panel.lerp(palette.raised, 0.5),
        ),
        (ColorRole::SurfaceContainerHigh, palette.raised),
        (ColorRole::SurfaceContainerHighest, palette.hover),
    ];
    for (role, colour) in roles {
        colors.set(role, theme::rgb(colour));
    }
    colors
}

/// The library's density for Strobe's: the steps the panes used to pass to
/// each widget by hand, now theme-wide (D710).
const fn density_steps(density: Density) -> i8 {
    match density {
        Density::Comfortable => -3,
        Density::Compact => -4,
    }
}

/// The size of M3's label-large style, which buttons, tabs and segments
/// draw their labels in.
const M3_LABEL_SIZE: f32 = 14.0;

/// Installs the library's theme on `ctx` from `palette` at `density`. Its
/// type scale puts the widgets' labels at Strobe's body size.
pub fn install(ctx: &egui::Context, palette: &Palette, density: Density) {
    let dark = match palette.mode {
        Mode::Dark => true,
        Mode::Light => false,
    };
    let theme = MaterialTheme {
        colors: scheme(palette),
        ..MaterialTheme::baseline(dark)
    }
    .with_density(egui_material3::Density::new(density_steps(density)))
    .with_type_scale(density.body() / M3_LABEL_SIZE)
    // Fields, selects and sliders ring themselves when focused, as every
    // other control does (D243, D830).
    .with_focus_rings(true);
    MaterialTheme::set(ctx, theme);
    MaterialTheme::set_reduce_motion(ctx, crate::motion::reduced());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Catalog;

    /// WCAG 2.2 AA for body text (1.4.3): every label a widget draws is
    /// body-sized or smaller in this window, so none gets the 3:1 that
    /// large text is allowed.
    const AA_TEXT: f32 = 4.5;

    /// The text roles M3's widgets draw, each on the container roles it is
    /// drawn over (D715). Primary and Error are text too: a text button's
    /// label and a link are Primary, a field's error line is Error.
    fn text_pairs() -> Vec<(ColorRole, ColorRole)> {
        let surfaces = [
            ColorRole::Surface,
            ColorRole::SurfaceDim,
            ColorRole::SurfaceBright,
            ColorRole::SurfaceVariant,
            ColorRole::SurfaceContainerLowest,
            ColorRole::SurfaceContainerLow,
            ColorRole::SurfaceContainer,
            ColorRole::SurfaceContainerHigh,
            ColorRole::SurfaceContainerHighest,
        ];
        let mut pairs = vec![
            (ColorRole::OnBackground, ColorRole::Background),
            (ColorRole::OnPrimary, ColorRole::Primary),
            (ColorRole::OnPrimaryContainer, ColorRole::PrimaryContainer),
            (ColorRole::OnSecondary, ColorRole::Secondary),
            (
                ColorRole::OnSecondaryContainer,
                ColorRole::SecondaryContainer,
            ),
            (ColorRole::OnTertiary, ColorRole::Tertiary),
            (ColorRole::OnTertiaryContainer, ColorRole::TertiaryContainer),
            (ColorRole::OnError, ColorRole::Error),
            (ColorRole::OnErrorContainer, ColorRole::ErrorContainer),
            (ColorRole::InverseOnSurface, ColorRole::InverseSurface),
        ];
        for text in [
            ColorRole::OnSurface,
            ColorRole::OnSurfaceVariant,
            ColorRole::Primary,
            ColorRole::Error,
        ] {
            pairs.extend(surfaces.map(|surface| (text, surface)));
        }
        pairs
    }

    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        Rgb::new(a.r(), a.g(), a.b()).contrast(Rgb::new(b.r(), b.g(), b.b()))
    }

    #[test]
    fn every_text_role_reads_on_its_container_in_every_theme() {
        let mut failures = Vec::new();
        for palette in Catalog::load().themes() {
            let colors = scheme(palette);
            for (text, surface) in text_pairs() {
                let ratio = contrast(colors.get(text), colors.get(surface));
                if ratio < AA_TEXT {
                    failures.push(format!(
                        "{} ({:?}): {text:?} on {surface:?} is {ratio:.2}:1",
                        palette.name, palette.mode
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "below WCAG AA's {AA_TEXT}:1 for body text:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn the_library_focus_ring_stands_out_from_every_m3_surface() {
        // The library rings a focused field, select, number field and
        // slider in its Secondary role (`with_focus_rings`, D830), drawn
        // over whichever surface container the widget sits on. WCAG 2.2
        // asks 3:1 for a focus indicator, as Strobe's own ring does
        // (`the_focus_ring_stands_out_from_every_surface_it_can_sit_on`).
        const FOCUS: f32 = 3.0;
        let surfaces = [
            ColorRole::Background,
            ColorRole::Surface,
            ColorRole::SurfaceDim,
            ColorRole::SurfaceBright,
            ColorRole::SurfaceVariant,
            ColorRole::SurfaceContainerLowest,
            ColorRole::SurfaceContainerLow,
            ColorRole::SurfaceContainer,
            ColorRole::SurfaceContainerHigh,
            ColorRole::SurfaceContainerHighest,
        ];
        let mut failures = Vec::new();
        for palette in Catalog::load().themes() {
            let colors = scheme(palette);
            let ring = colors.get(ColorRole::Secondary);
            for surface in surfaces {
                let ratio = contrast(ring, colors.get(surface));
                if ratio < FOCUS {
                    failures.push(format!(
                        "{} ({:?}): the ring on {surface:?} is {ratio:.2}:1",
                        palette.name, palette.mode
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "the library's focus ring is below {FOCUS}:1:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn the_catalogue_has_light_and_dark_themes_for_the_contrast_check() {
        let themes = Catalog::load();
        let modes: Vec<Mode> = themes.themes().iter().map(|theme| theme.mode).collect();
        assert!(
            modes.contains(&Mode::Light) && modes.contains(&Mode::Dark),
            "the contrast check needs both modes to mean anything: {modes:?}"
        );
    }
}
