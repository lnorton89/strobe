// ============================================================================
// Module:       strobe_app::ui::cache
// Description:  What the control window derives from data that rarely
//               changes, kept between frames: display names, the mapping
//               marks on a bank's rows, and the spacing styles the panes
//               set.
//
// Dependencies: egui; strobe-io (Engine, MacroSet, Mapping); strobe-scene
//               (ControlBank, ControlDef); super::controls
// ============================================================================

//! Caches for the control window's paint path (D800).
//!
//! The control window competes with the output for the CPU of a 2012
//! laptop, and a heap allocation is the costliest thing a frame of UI does
//! that nobody sees. Each function here returns what a pane draws from,
//! worked out once and kept until what it depends on changes, so a frame
//! in which nothing changed allocates nothing for it.
//!
//! The caches are per thread (the UI runs on one) and bounded: one that
//! fills is emptied and refilled, which costs one frame's allocations, not
//! a leak. What each is keyed on:
//!
//! - [`display_name`] and [`uppercase`]: the text itself.
//! - [`mapping_marks`]: the bank's shared definitions
//!   (`ControlBank::shared_defs`), compared by pointer while the cache holds
//!   a strong handle, so a pointer is never reused under it; the marks also
//!   on a copy of the mappings and macros, compared each frame.
//! - [`spacing`]: the style the spacing is set on (again by pointer, held
//!   strongly) and the spacing itself.
//! - [`small_text`]: the style it is set on, the same way.

use super::controls::{self, Mark};
use egui::{Style, Ui, Vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use strobe_io::Engine;
use strobe_io::target::BankId;
use strobe_scene::control::{ControlBank, ControlDef};

/// The most strings [`display_name`] and [`uppercase`] each keep: every
/// control of a few scenes, and their group titles.
const MAX_TEXTS: usize = 1024;

/// The most derived styles [`spacing`] and [`small_text`] each keep.
const MAX_STYLES: usize = 64;

/// A style with its spacing set, by the style it was derived from.
struct Derived {
    base: Arc<Style>,
    key: [u32; 4],
    style: Arc<Style>,
}

/// One bank's marks and what they were worked out from.
struct Marks {
    which: BankId,
    defs: Arc<[ControlDef]>,
    mappings: Vec<strobe_io::Mapping>,
    macros: strobe_io::MacroSet,
    marks: Rc<[Vec<Mark>]>,
}

/// The names of the controls with a pinned macro, scene's and output's.
pub type PinnedNames = (Vec<String>, Vec<String>);

thread_local! {
    static PINNED: RefCell<Option<(strobe_io::MacroSet, Rc<PinnedNames>)>> = const { RefCell::new(None) };
    static NAMES: RefCell<HashMap<String, Rc<str>>> = RefCell::new(HashMap::new());
    static UPPER: RefCell<HashMap<String, Rc<str>>> = RefCell::new(HashMap::new());
    static MARKS: RefCell<Vec<Marks>> = const { RefCell::new(Vec::new()) };
    static STYLES: RefCell<Vec<Derived>> = const { RefCell::new(Vec::new()) };
    static SMALL: RefCell<Vec<(Arc<Style>, Arc<Style>)>> = const { RefCell::new(Vec::new()) };
}

/// `text` through `make`, from `cache` once it has been made.
fn interned(
    cache: &'static std::thread::LocalKey<RefCell<HashMap<String, Rc<str>>>>,
    text: &str,
    make: impl FnOnce(&str) -> String,
) -> Rc<str> {
    cache.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(kept) = cache.get(text) {
            return Rc::clone(kept);
        }
        // Full: start again rather than track which strings are in use. A
        // refill costs one frame its names; a show uses a few hundred, so it
        // fills only across many scenes, and never grows without bound.
        if cache.len() >= MAX_TEXTS {
            cache.clear();
        }
        let made: Rc<str> = make(text).into();
        cache.insert(text.to_owned(), Rc::clone(&made));
        made
    })
}

/// [`controls::display_name`], made once per name.
pub fn display_name(name: &str) -> Rc<str> {
    interned(&NAMES, name, controls::display_name)
}

/// `text` in capitals, made once per text.
pub fn uppercase(text: &str) -> Rc<str> {
    interned(&UPPER, text, str::to_uppercase)
}

/// The marks of the mappings that drive each control of `bank` (D563), from
/// `make` the first time and again only when the mappings, the macros or
/// the bank's definitions change. Empty with no bank.
pub fn mapping_marks(
    engine: &Engine,
    which: BankId,
    bank: Option<&ControlBank>,
    make: impl FnOnce(&ControlBank) -> Vec<Vec<Mark>>,
) -> Rc<[Vec<Mark>]> {
    let Some(bank) = bank else {
        return Rc::from(Vec::new());
    };
    let defs = bank.shared_defs();
    MARKS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(kept) = cache.iter().find(|kept| kept.which == which)
            && Arc::ptr_eq(&kept.defs, &defs)
            && kept.mappings == engine.mappings
            && kept.macros == engine.macros
        {
            return Rc::clone(&kept.marks);
        }
        let marks: Rc<[Vec<Mark>]> = make(bank).into();
        cache.retain(|kept| kept.which != which);
        cache.push(Marks {
            which,
            defs,
            mappings: engine.mappings.clone(),
            macros: engine.macros.clone(),
            marks: Rc::clone(&marks),
        });
        marks
    })
}

/// The names of the controls that have a pinned macro, from `make` the
/// first time and again only when the macros change (compared each frame,
/// as [`mapping_marks`] does).
pub fn pinned_names(
    macros: &strobe_io::MacroSet,
    make: impl FnOnce(&strobe_io::MacroSet) -> PinnedNames,
) -> Rc<PinnedNames> {
    PINNED.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((kept, names)) = cache.as_ref()
            && kept == macros
        {
            return Rc::clone(names);
        }
        let names = Rc::new(make(macros));
        *cache = Some((macros.clone(), Rc::clone(&names)));
        names
    })
}

/// Sets `ui`'s item spacing to `item` and, given one, its interact size to
/// `interact`.
///
/// `ui.spacing_mut()` copies the whole `Style` (its text styles are a map)
/// the first time a `Ui` changes it, every frame, for every row that does.
/// The style derived here is made once per base style and spacing and
/// handed out as a shared handle, which costs no allocation. The base is
/// the style `ui` has now: a theme or density change makes a new one, and
/// the next frame derives from that.
pub fn spacing(ui: &mut Ui, item: Vec2, interact: Option<Vec2>) {
    let base = Arc::clone(ui.style());
    let interact_or = interact.unwrap_or(base.spacing.interact_size);
    let key = [
        item.x.to_bits(),
        item.y.to_bits(),
        interact_or.x.to_bits(),
        interact_or.y.to_bits(),
    ];
    let derived = STYLES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(kept) = cache
            .iter()
            .find(|kept| kept.key == key && Arc::ptr_eq(&kept.base, &base))
        {
            return Arc::clone(&kept.style);
        }
        if cache.len() >= MAX_STYLES {
            cache.clear();
        }
        let mut style = (*base).clone();
        style.spacing.item_spacing = item;
        style.spacing.interact_size = interact_or;
        let style = Arc::new(style);
        cache.push(Derived {
            base,
            key,
            style: Arc::clone(&style),
        });
        style
    });
    ui.set_style(derived);
}

/// Sets `ui`'s text to the small face (`TextStyle::Small`) for what it
/// draws next: a display chip's label (D830). As with [`spacing`], the
/// derived style is made once per base style and shared, rather than the
/// whole `Style` copied every frame by `style_mut`.
pub fn small_text(ui: &mut Ui) {
    let base = Arc::clone(ui.style());
    let derived = SMALL.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, kept)) = cache.iter().find(|(from, _)| Arc::ptr_eq(from, &base)) {
            return Arc::clone(kept);
        }
        if cache.len() >= MAX_STYLES {
            cache.clear();
        }
        let mut style = (*base).clone();
        style.override_text_style = Some(egui::TextStyle::Small);
        let style = Arc::new(style);
        cache.push((base, Arc::clone(&style)));
        style
    });
    ui.set_style(derived);
}

/// [`spacing`] with only the horizontal item spacing changed.
pub fn spacing_x(ui: &mut Ui, x: f32) {
    let item = Vec2::new(x, ui.spacing().item_spacing.y);
    spacing(ui, item, None);
}

/// [`spacing`] with only the vertical item spacing changed.
pub fn spacing_y(ui: &mut Ui, y: f32) {
    let item = Vec2::new(ui.spacing().item_spacing.x, y);
    spacing(ui, item, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_name_is_made_once_and_handed_out_again() -> Result<()> {
        let first = display_name("vertical_mirror");
        let again = display_name("vertical_mirror");
        assert_eq!(&*first, "Vertical mirror", "the display form");
        assert!(Rc::ptr_eq(&first, &again), "the same string, not a copy");
        assert_eq!(&*uppercase("Feedback"), "FEEDBACK", "capitals");
        Ok(())
    }

    #[test]
    fn the_marks_are_kept_until_a_mapping_changes() -> Result<()> {
        let raw: strobe_scene::json::RawControl =
            serde_json::from_str(r#"{ "NAME": "speed", "TYPE": "slider" }"#)?;
        let bank = ControlBank::new(vec![ControlDef::from_raw(&raw)?])?;
        let mut engine = Engine::default();
        let mut made = 0;
        let mut marks = |engine: &Engine| {
            mapping_marks(engine, BankId::Scene, Some(&bank), |bank| {
                made += 1;
                vec![Vec::new(); bank.defs().len()]
            })
        };
        let first = marks(&engine);
        let again = marks(&engine);
        assert!(
            Rc::ptr_eq(&first, &again),
            "nothing changed: the same marks"
        );
        engine.mappings.push(strobe_io::Mapping::new(
            strobe_io::Source::MidiCc {
                device: None,
                channel: 1,
                controller: 21,
            },
            strobe_io::Target::control("speed"),
        ));
        let mapped = marks(&engine);
        assert!(
            !Rc::ptr_eq(&first, &mapped),
            "a new mapping makes them again"
        );
        if let Some(mapping) = engine.mappings.first_mut() {
            mapping.enabled = false;
        }
        let switched_off = marks(&engine);
        assert!(
            !Rc::ptr_eq(&mapped, &switched_off),
            "switching a mapping off makes them again"
        );
        assert_eq!(made, 3, "made three times, for three different engines");
        Ok(())
    }

    #[test]
    fn a_spacing_style_is_derived_once_per_base() -> Result<()> {
        let ctx = egui::Context::default();
        let mut styles = Vec::new();
        for _ in 0..2 {
            let mut textures = egui::TexturesDelta::default();
            crate::ui::testing::run_keeping(
                &ctx,
                crate::ui::testing::input(Vec2::new(200.0, 100.0), Vec::new()),
                |ui| {
                    spacing(ui, Vec2::new(3.0, 1.0), Some(Vec2::new(10.0, 14.0)));
                    assert_eq!(
                        ui.spacing().item_spacing,
                        Vec2::new(3.0, 1.0),
                        "the spacing is set"
                    );
                    assert_eq!(
                        ui.spacing().interact_size,
                        Vec2::new(10.0, 14.0),
                        "and the interact size"
                    );
                    styles.push(Arc::clone(ui.style()));
                },
                &mut textures,
            );
            textures.clear();
        }
        let [first, second] = styles.as_slice() else {
            anyhow::bail!("two frames, two styles");
        };
        assert!(
            Arc::ptr_eq(first, second),
            "the second frame reuses the first frame's style"
        );
        Ok(())
    }
}
