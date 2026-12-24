// ============================================================================
// Module:       strobe_app::ui::fonts
// Description:  The control window's typefaces: the bundled Google Sans Flex
//               for text, Roboto and Material Symbols behind it everywhere,
//               and Segoe UI and Consolas from the system where Windows has
//               them.
//
// Dependencies: egui (FontDefinitions), egui-material3 (its family names);
//               std::fs at start-up only
// ============================================================================

//! Typefaces (D465, D1250).
//!
//! egui ships one proportional face, Ubuntu Light: a single thin weight, so
//! a heading could only ever be bigger than the text under it, never
//! heavier. [`install`] replaces it.
//!
//! Text is set in Google Sans Flex (D1250, SIL OFL 1.1), two static cuts
//! made from the variable font by `assets/fonts/make_fonts.py`: Regular,
//! and Medium for headings. Their digits are the tabular ones, because a
//! frame rate or a clock must not move as it counts and egui has no way to
//! ask a font for `tnum`; their line box is Roboto's, so rows are the
//! height they were.
//!
//! Behind them, in order: Roboto (bundled by egui-material3, D710), which
//! has the arrows and dots Google Sans lacks; on Windows Segoe UI, read
//! from the system's font folder once at start-up (D465); and egui's own
//! faces. Code is set in Consolas where there is one. The Material Symbols
//! the icons are drawn in are installed everywhere (D830). Before
//! [`install`] runs (tests), [`strong`] names the proportional family, so a
//! caller never names a family the context does not have.
//!
//! The choice is per thread, as the theme's is (`theme::palette`): egui is
//! single-threaded per context, and the control window's is the only one
//! that installs anything. Tests do not install, so their text metrics are
//! egui's on every machine.

use egui::{FontData, FontDefinitions, FontFamily, FontId};
use egui_material3::tokens::typography::weight_family_name;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

/// The family name semibold text is drawn in once [`install`] has run.
const STRONG: &str = "strong";

/// The UI's text face.
const REGULAR: (&str, &[u8]) = (
    "google-sans-flex",
    include_bytes!("../../assets/fonts/GoogleSansFlex-Regular.ttf"),
);

/// The UI's face for headings and for the library's medium and bold labels.
const MEDIUM: (&str, &[u8]) = (
    "google-sans-flex-medium",
    include_bytes!("../../assets/fonts/GoogleSansFlex-Medium.ttf"),
);

thread_local! {
    /// The family [`strong`] returns: [`STRONG`] after a successful
    /// [`install`], the proportional family before. Kept built so a frame
    /// clones an `Arc` rather than allocating a name.
    static STRONG_FAMILY: RefCell<FontFamily> = const { RefCell::new(FontFamily::Proportional) };
}

/// Installs the control window's faces on `ctx`. Call once, at start-up:
/// on Windows it reads about a megabyte from disk.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let system = system_faces(&mut fonts);
    bundled_faces(&mut fonts, system);
    ctx.set_fonts(fonts);
    STRONG_FAMILY.with(|family| family.replace(FontFamily::Name(STRONG.into())));
}

/// Adds the faces the program carries to `fonts`, in front of whatever is
/// there, and builds the `strong` family. `system` says whether the system's
/// semibold face is in `fonts` to stand behind it.
fn bundled_faces(fonts: &mut FontDefinitions, system: bool) {
    // Roboto and the Material Symbols. These are bundled, so they are
    // installed whether or not the system faces were found: without them
    // every icon is a missing-glyph box (D830).
    super::m3::add_fonts(fonts);
    for (name, bytes) in [REGULAR, MEDIUM] {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    // In front of Roboto in every family text is drawn in: egui's own, and
    // the one per weight the library's widgets name.
    let families = [
        (FontFamily::Proportional, REGULAR.0),
        (FontFamily::Name(weight_family_name(400).into()), REGULAR.0),
        (FontFamily::Name(weight_family_name(500).into()), MEDIUM.0),
        (FontFamily::Name(weight_family_name(700).into()), MEDIUM.0),
    ];
    for (family, face) in families {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, face.to_owned());
    }
    let mut strong = vec![MEDIUM.0.to_owned(), "Roboto-Medium".to_owned()];
    if system {
        strong.push("segoe-ui-semibold".to_owned());
    }
    strong.extend(
        fonts
            .families
            .get(&FontFamily::Proportional)
            .into_iter()
            .flatten()
            .cloned(),
    );
    fonts
        .families
        .insert(FontFamily::Name(STRONG.into()), strong);
}

/// Adds Segoe UI (regular and semibold) and Consolas from the system's
/// font folder to `fonts`, in front of egui's faces. Returns whether Segoe
/// UI was found; `false` off Windows or where its files are missing.
fn system_faces(fonts: &mut FontDefinitions) -> bool {
    let Some(dir) = system_fonts() else {
        return false;
    };
    let read = |name: &str| std::fs::read(dir.join(name)).ok();
    let (Some(regular), Some(semibold)) = (read("segoeui.ttf"), read("seguisb.ttf")) else {
        log::info!(
            "UI fonts: Segoe UI not found in {}; using the bundled faces",
            dir.display()
        );
        return false;
    };
    fonts.font_data.insert(
        "segoe-ui".to_owned(),
        Arc::new(FontData::from_owned(regular)),
    );
    fonts.font_data.insert(
        "segoe-ui-semibold".to_owned(),
        Arc::new(FontData::from_owned(semibold)),
    );
    // egui's faces stay behind Segoe in each list, for the glyphs it lacks.
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "segoe-ui".to_owned());
    if let Some(mono) = read("consola.ttf") {
        fonts
            .font_data
            .insert("consolas".to_owned(), Arc::new(FontData::from_owned(mono)));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consolas".to_owned());
    }
    log::info!("UI fonts: Segoe UI from {}", dir.display());
    true
}

/// The system's font folder on Windows; `None` elsewhere.
fn system_fonts() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let root = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot"))?;
    Some(PathBuf::from(root).join("Fonts"))
}

/// A semibold font of `size`: a heading, a title. The regular proportional
/// face where no semibold one was installed.
#[must_use]
pub fn strong(size: f32) -> FontId {
    FontId::new(size, STRONG_FAMILY.with(|family| family.borrow().clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    /// A context holding the bundled faces, after the pass that loads them.
    fn bundled() -> egui::Context {
        let ctx = egui::Context::default();
        let mut fonts = FontDefinitions::default();
        bundled_faces(&mut fonts, false);
        ctx.set_fonts(fonts);
        crate::ui::testing::run(
            &ctx,
            crate::ui::testing::input(egui::vec2(64.0, 64.0), Vec::new()),
            |_| {},
        );
        ctx
    }

    fn width(ctx: &egui::Context, family: &FontFamily, text: &str) -> f32 {
        ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    text.to_owned(),
                    FontId::new(20.0, family.clone()),
                    egui::Color32::WHITE,
                )
                .size()
                .x
        })
    }

    #[test]
    fn every_digit_is_as_wide_as_every_other() -> Result<()> {
        let ctx = bundled();
        for family in [FontFamily::Proportional, FontFamily::Name(STRONG.into())] {
            let zeros = width(&ctx, &family, "00000000");
            for digit in '1'..='9' {
                let other = width(&ctx, &family, &digit.to_string().repeat(8));
                assert!(
                    (zeros - other).abs() < 0.5,
                    "{family:?}: a counter would move: {zeros} for 0, {other} for {digit}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn the_new_face_leads_and_roboto_covers_what_it_lacks() -> Result<()> {
        let mut fonts = FontDefinitions::default();
        bundled_faces(&mut fonts, false);
        let proportional = fonts
            .families
            .get(&FontFamily::Proportional)
            .context("no proportional family")?;
        assert_eq!(
            proportional.first().map(String::as_str),
            Some(REGULAR.0),
            "text is set in the new face: {proportional:?}"
        );
        assert!(
            proportional.iter().any(|name| name == "Roboto-Regular"),
            "arrows and dots still have a face: {proportional:?}"
        );
        Ok(())
    }

    #[test]
    fn without_an_install_strong_text_uses_a_family_every_context_has() {
        let font = strong(15.0);
        assert_eq!(
            font.family,
            FontFamily::Proportional,
            "a context with egui's faces only has no `strong` family"
        );
        assert!(
            (font.size - 15.0).abs() < f32::EPSILON,
            "the size passes through: {font:?}"
        );
    }
}
