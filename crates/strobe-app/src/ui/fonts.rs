// ============================================================================
// Module:       strobe_app::ui::fonts
// Description:  The control window's typefaces: the bundled Roboto and
//               Material Symbols everywhere, and Segoe UI (regular and
//               semibold) and Consolas from the system where Windows has
//               them.
//
// Dependencies: egui (FontDefinitions); std::fs at start-up only
// ============================================================================

//! Typefaces (D465).
//!
//! egui ships one proportional face, Ubuntu Light: a single thin weight, so
//! a heading could only ever be bigger than the text under it, never
//! heavier, and the whole window read light and unfinished. Every Windows
//! install has Segoe UI in regular and semibold and Consolas, and Windows is
//! where the show runs, so [`install`] reads them from the system's font
//! folder once at start-up; those files are the operating system's.
//!
//! Since D710 the bundled Roboto is the first proportional face, placed in
//! front of Segoe UI, which stays behind it for the glyphs Roboto lacks and
//! as a second face for semibold text. Roboto and the Material Symbols the
//! icons are drawn in are installed everywhere (D830), so a machine without
//! Segoe UI (macOS, Linux, a stripped-down Windows image) looks the same.
//! Before [`install`] runs (tests), [`strong`] names the proportional
//! family, so a caller never names a family the context does not have.
//!
//! The choice is per thread, as the theme's is (`theme::palette`): egui is
//! single-threaded per context, and the control window's is the only one
//! that installs anything. Tests never install, so their text metrics are
//! egui's on every machine.

use egui::{FontData, FontDefinitions, FontFamily, FontId};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

/// The family name semibold text is drawn in once [`install`] has run.
const STRONG: &str = "strong";

thread_local! {
    /// The family [`strong`] returns: [`STRONG`] after a successful
    /// [`install`], the proportional family before. Kept built so a frame
    /// clones an `Arc` rather than allocating a name.
    static STRONG_FAMILY: RefCell<FontFamily> = const { RefCell::new(FontFamily::Proportional) };
}

/// Installs the control window's faces on `ctx`: the bundled Roboto and
/// Material Symbols everywhere (D710), and Segoe UI and Consolas from the
/// system where Windows has them. Call once, at start-up: it reads about a
/// megabyte from disk on Windows.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let system = system_faces(&mut fonts);
    // Roboto in front of the proportional faces, Roboto Medium for
    // headings, and the Material Symbols. These are bundled, so they are
    // installed whether or not the system faces were found: without them
    // every icon is a missing-glyph box (D830).
    super::m3::add_fonts(&mut fonts);
    let mut strong = vec!["Roboto-Medium".to_owned()];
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
    ctx.set_fonts(fonts);
    STRONG_FAMILY.with(|family| family.replace(FontFamily::Name(STRONG.into())));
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
