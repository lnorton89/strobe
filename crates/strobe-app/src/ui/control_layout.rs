// ============================================================================
// Module:       strobe_app::ui::control_layout
// Description:  How a scene's controls are laid out (D820): the sections they
//               fall into, the runs of small controls packed into a grid,
//               and which column each section goes in. Built once per scene
//               and column width, never per frame.
//
// Dependencies: strobe-scene (ControlDef, ControlKind); super::{controls,
//               theme}
// ============================================================================

//! The layout of a scene's controls (D820).
//!
//! **Sections.** A control with a `UI_GROUP` goes in that group's section,
//! as Synesthesia groups them. The controls with none are sorted by what
//! they are when there are many of them, or the scene has no groups at all
//! (community scenes rarely name any): *Sliders* (slider, knob), *Switches
//! and triggers* (toggle, bang), *Colours*, *Lists* (dropdown) and *XY
//! pads*, in that order and ahead of the named groups. A few ungrouped
//! controls in a scene that names its groups are one *General* section
//! instead, so a lone slider is not a section of its own. Inside a section
//! the controls keep the order the scene gives them.
//!
//! **Packing.** Toggles, bangs and colours are small: a run of them one
//! after another packs into a grid, as many to a line as
//! [`cell_min`] allows, where a slider, list or pad keeps its full row.
//!
//! **Columns.** The sections flow into columns ([`columns_for`]): one in a
//! narrow side panel, two in a wide one, up to three on the Controls page.
//! Each section goes to the column whose estimated height is least so far,
//! as if every section were open, so collapsing one never moves another
//! across the page under the operator's hand.
//!
//! **Caching.** [`Layout::refresh`] hashes what the layout depends on (the
//! scene, each control's name, kind and group) without allocating, and
//! rebuilds the sections only when that changes; [`Layout::place`] keeps the
//! column of each section until the column count, column width, scale or
//! density changes.

use super::controls::Scale;
use super::theme::{Density, SPACE_SM, SPACE_XS};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use strobe_scene::control::{ControlDef, ControlKind};

/// The least width of a column of sections in the side panel.
const PANEL_COLUMN: f32 = 270.0;

/// The most columns the side panel uses.
const PANEL_COLUMNS_MAX: usize = 2;

/// The least width of a column on the Controls page.
pub const PAGE_COLUMN: f32 = 340.0;

/// The most columns the Controls page uses.
pub const PAGE_COLUMNS_MAX: usize = 3;

/// The most columns either layout uses: the size of the fixed array the
/// placement fills.
const COLUMNS_MAX: usize = 3;

/// The gutter between two columns of sections.
pub const GUTTER: f32 = SPACE_SM;

/// More ungrouped controls than this, in a scene that names groups, are
/// sorted by kind rather than kept as one General section.
const GENERAL_MAX: usize = 6;

/// The height of a section's header.
pub const HEADER_HEIGHT: f32 = 26.0;

/// The space inside a section's card, around its header and rows.
pub const CARD_PAD: f32 = SPACE_SM;

/// The space between two sections in a column.
pub const SECTION_GAP: f32 = SPACE_SM;

/// How many columns of sections fit `width` at `scale`.
pub fn columns_for(scale: Scale, width: f32) -> usize {
    if !width.is_finite() || width <= 0.0 {
        return 1;
    }
    let (least, most) = match scale {
        Scale::Panel => (PANEL_COLUMN, PANEL_COLUMNS_MAX),
        Scale::Touch => (PAGE_COLUMN, PAGE_COLUMNS_MAX),
    };
    (((width + GUTTER) / (least + GUTTER)).floor() as usize).clamp(1, most)
}

/// The width of one of `columns` columns across `width`.
pub fn column_width(width: f32, columns: usize) -> f32 {
    let columns = columns.max(1) as f32;
    ((width - GUTTER * (columns - 1.0)) / columns).max(0.0)
}

/// The least width of a grid cell for a toggle, bang or colour.
pub const fn cell_min(scale: Scale) -> f32 {
    match scale {
        Scale::Panel => 124.0,
        Scale::Touch => 156.0,
    }
}

/// How many cells of a run of `run` small controls go on one line `width`
/// wide: as many as fit, never more than the run has, at least one.
pub fn cells_per_line(scale: Scale, width: f32, run: usize) -> usize {
    if !width.is_finite() || width <= 0.0 {
        return 1;
    }
    let fit = ((width + SPACE_XS) / (cell_min(scale) + SPACE_XS)).floor() as usize;
    fit.clamp(1, run.max(1))
}

/// What shape a control's row takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// A full-width row: a value bar or a list.
    Row,
    /// A full-width row with the pad under it.
    Pad,
    /// A grid cell: a toggle, a bang or a colour.
    Cell,
}

impl Shape {
    /// The shape of a control of `kind`.
    pub const fn of(kind: &ControlKind) -> Self {
        match kind {
            ControlKind::Slider(_) | ControlKind::Knob(_) | ControlKind::Dropdown { .. } => {
                Self::Row
            }
            ControlKind::Xy(_) => Self::Pad,
            ControlKind::Toggle { .. } | ControlKind::Bang(_) | ControlKind::Color { .. } => {
                Self::Cell
            }
        }
    }
}

/// What the controls with no `UI_GROUP` are sorted into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Sliders,
    Switches,
    Colours,
    Lists,
    Pads,
}

impl Family {
    const ALL: [Self; 5] = [
        Self::Sliders,
        Self::Switches,
        Self::Colours,
        Self::Lists,
        Self::Pads,
    ];

    const fn of(kind: &ControlKind) -> Self {
        match kind {
            ControlKind::Slider(_) | ControlKind::Knob(_) => Self::Sliders,
            ControlKind::Toggle { .. } | ControlKind::Bang(_) => Self::Switches,
            ControlKind::Color { .. } => Self::Colours,
            ControlKind::Dropdown { .. } => Self::Lists,
            ControlKind::Xy(_) => Self::Pads,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Sliders => "Sliders",
            Self::Switches => "Switches and triggers",
            Self::Colours => "Colours",
            Self::Lists => "Lists",
            Self::Pads => "XY pads",
        }
    }
}

/// One control in a section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    /// Its index in the bank.
    pub index: usize,
    /// The shape its row takes.
    pub shape: Shape,
}

/// One titled section of controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// Its title as drawn: the `UI_GROUP`, or a family's name.
    pub title: String,
    /// The key its collapsed state is saved under: the scene's key (its
    /// folder's full path) and the title, marked apart for a section Strobe
    /// made, so each scene remembers its own sections and no two sections
    /// share a key. Also the salt of the header's egui id.
    pub collapse_key: String,
    /// Its controls, in the scene's order.
    pub items: Vec<Item>,
    /// Whether the scene named this group (`UI_GROUP`): the script API's
    /// group calls reach it by that name.
    pub named: bool,
}

impl Section {
    /// The bank indices of its controls.
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.items.iter().map(|item| item.index)
    }

    /// Its estimated height, open, in a column `width` wide at `scale` and
    /// `density`: what the columns are balanced by.
    pub fn estimate(&self, scale: Scale, density: Density, width: f32) -> f32 {
        let bar = scale.bar_height(density) + SPACE_XS;
        let inner = (width - CARD_PAD * 2.0).max(0.0);
        let mut height = HEADER_HEIGHT + CARD_PAD * 2.0 + SECTION_GAP;
        let mut run = 0_usize;
        let flush = |run: &mut usize, height: &mut f32| {
            if *run > 0 {
                let per = cells_per_line(scale, inner, *run);
                *height += run.div_ceil(per) as f32 * bar;
                *run = 0;
            }
        };
        for item in &self.items {
            match item.shape {
                Shape::Cell => run += 1,
                Shape::Row => {
                    flush(&mut run, &mut height);
                    height += bar;
                }
                Shape::Pad => {
                    flush(&mut run, &mut height);
                    height += bar + scale.pad_height(inner) + SPACE_XS;
                }
            }
        }
        flush(&mut run, &mut height);
        height
    }
}

/// The runs of a section's items: a full-width item alone, or a run of
/// cells, as `(start, end)` into [`Section::items`].
pub fn runs(items: &[Item]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let first = items.get(at)?;
        let start = at;
        at += 1;
        if first.shape == Shape::Cell {
            while items.get(at).is_some_and(|item| item.shape == Shape::Cell) {
                at += 1;
            }
        }
        Some((start, at))
    })
}

/// What a placement was made for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlaceKey {
    columns: usize,
    width: f32,
    scale: Scale,
    density: Density,
}

/// A scene's sections and where they go, kept between frames.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    key: Option<u64>,
    sections: Vec<Section>,
    placed: Option<PlaceKey>,
    column: Vec<u8>,
}

impl Layout {
    /// The sections, in reading order.
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The column of each section, as the last [`Self::place`] decided.
    pub fn columns(&self) -> &[u8] {
        &self.column
    }

    /// Rebuilds the sections when the scene (`scene`, its folder's name) or
    /// its controls changed since the last call; otherwise does nothing and
    /// allocates nothing.
    pub fn refresh(&mut self, scene: &str, defs: &[ControlDef]) {
        let key = fingerprint(scene, defs);
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.sections = sections(scene, defs);
        self.placed = None;
    }

    /// Which column each section goes in, for `columns` columns `width`
    /// wide: kept from the last call unless one of those, `scale` or
    /// `density` changed.
    pub fn place(&mut self, columns: usize, width: f32, scale: Scale, density: Density) -> &[u8] {
        let want = PlaceKey {
            columns: columns.clamp(1, COLUMNS_MAX),
            // Whole points: a sub-point wobble of the panel's width is not
            // a new layout.
            width: width.round(),
            scale,
            density,
        };
        if self.placed != Some(want) || self.column.len() != self.sections.len() {
            self.column = place(&self.sections, want);
            self.placed = Some(want);
        }
        &self.column
    }
}

/// The layouts the window keeps: the playing scene's controls and the
/// output's, for each view. The side panel and the Controls page are both
/// on screen at once and place at different widths, columns and scales, so
/// each keeps its own, or the two would rebuild one placement twice a
/// frame. Not saved; rebuilt from the scene on the first frame.
#[derive(Clone, Debug, Default)]
pub struct Layouts {
    /// The playing scene's controls in the side panel.
    scene: Layout,
    /// The output controls (master, colour, mirror, audio) in the panel.
    meta: Layout,
    /// The playing scene's controls on the Controls page.
    scene_page: Layout,
    /// The output controls on the Controls page.
    meta_page: Layout,
}

impl Layouts {
    /// The scene's and the output's layouts for the view at `scale`.
    pub fn pair(&mut self, scale: Scale) -> (&mut Layout, &mut Layout) {
        match scale {
            Scale::Panel => (&mut self.scene, &mut self.meta),
            Scale::Touch => (&mut self.scene_page, &mut self.meta_page),
        }
    }
}

/// Each section's column: the column with the least estimated height so
/// far, in reading order, the leftmost on a tie.
fn place(sections: &[Section], key: PlaceKey) -> Vec<u8> {
    let mut heights = [0.0_f32; COLUMNS_MAX];
    let columns = key.columns.clamp(1, COLUMNS_MAX);
    sections
        .iter()
        .map(|section| {
            let mut best = 0;
            for column in 1..columns {
                if heights.get(column) < heights.get(best) {
                    best = column;
                }
            }
            if let Some(height) = heights.get_mut(best) {
                *height += section.estimate(key.scale, key.density, key.width);
            }
            best as u8
        })
        .collect()
}

/// What the sections depend on, hashed without allocating.
fn fingerprint(scene: &str, defs: &[ControlDef]) -> u64 {
    let mut hasher = DefaultHasher::new();
    scene.hash(&mut hasher);
    defs.len().hash(&mut hasher);
    for def in defs {
        def.name.hash(&mut hasher);
        def.group.hash(&mut hasher);
        std::mem::discriminant(&def.kind).hash(&mut hasher);
    }
    hasher.finish()
}

/// The separator between a collapse key's scene and its section: a
/// control character no folder path or group name holds.
pub const KEY_SEPARATOR: char = '\u{1f}';

/// The key a section's collapsed state is saved under: the scene's, then the
/// section's title, a named group's as it is and a section Strobe made with
/// a `*` before it, so a scene with a `UI_GROUP` called "Sliders" and
/// ungrouped sliders keeps the two apart.
fn collapse_key(scene: &str, title: &str, named: bool) -> String {
    let made = if named { "" } else { "*" };
    format!("{scene}{KEY_SEPARATOR}{made}{title}")
}

/// A section narrowed to what `query` matches (U-21): the whole section when
/// its title matches, else the controls whose name matches (underscores
/// read as spaces, case ignored), and `None` when nothing does. An empty
/// query keeps everything. Allocates, so it runs only while a filter is
/// typed.
///
/// With `changed`, only the controls it says are off their default stay,
/// whatever the query says of their section's title ("changed from
/// default", U-21).
pub fn filtered(
    section: &Section,
    defs: &[ControlDef],
    query: &str,
    changed: Option<&dyn Fn(usize) -> bool>,
) -> Option<Section> {
    let query = query.trim().to_lowercase();
    let whole = query.is_empty() || section.title.to_lowercase().contains(&query);
    if whole && changed.is_none() {
        return Some(section.clone());
    }
    let items: Vec<Item> = section
        .items
        .iter()
        .copied()
        .filter(|item| {
            changed.is_none_or(|changed| changed(item.index))
                && (whole
                    || defs.get(item.index).is_some_and(|def| {
                        def.name.to_lowercase().replace('_', " ").contains(&query)
                            || def.name.to_lowercase().contains(&query)
                    }))
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    Some(Section {
        items,
        ..section.clone()
    })
}

/// Builds the sections of a scene (see the module docs).
fn sections(scene: &str, defs: &[ControlDef]) -> Vec<Section> {
    let item = |(index, def): (usize, &ControlDef)| Item {
        index,
        shape: Shape::of(&def.kind),
    };
    let ungrouped: Vec<(usize, &ControlDef)> = defs
        .iter()
        .enumerate()
        .filter(|(_, def)| def.group.is_none())
        .collect();
    let named_any = defs.iter().any(|def| def.group.is_some());
    let mut out = Vec::new();
    if !ungrouped.is_empty() {
        if named_any && ungrouped.len() <= GENERAL_MAX {
            out.push(Section {
                title: "General".to_string(),
                collapse_key: collapse_key(scene, "General", false),
                items: ungrouped.iter().copied().map(item).collect(),
                named: false,
            });
        } else {
            for family in Family::ALL {
                let items: Vec<Item> = ungrouped
                    .iter()
                    .copied()
                    .filter(|(_, def)| Family::of(&def.kind) == family)
                    .map(item)
                    .collect();
                if !items.is_empty() {
                    out.push(Section {
                        title: family.title().to_string(),
                        collapse_key: collapse_key(scene, family.title(), false),
                        items,
                        named: false,
                    });
                }
            }
        }
    }
    for (index, def) in defs.iter().enumerate() {
        let Some(group) = &def.group else {
            continue;
        };
        match out
            .iter_mut()
            .find(|section| section.named && section.title == *group)
        {
            Some(section) => section.items.push(item((index, def))),
            None => out.push(Section {
                title: group.clone(),
                collapse_key: collapse_key(scene, group, true),
                items: vec![item((index, def))],
                named: true,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_scene::scene::SceneDef;

    fn defs(json: &str) -> Result<Vec<ControlDef>> {
        Ok(SceneDef::parse(json, "t")?.controls)
    }

    fn titles(layout: &Layout) -> Vec<&str> {
        layout.sections().iter().map(|s| s.title.as_str()).collect()
    }

    const UNGROUPED: &str = r#"{ "CONTROLS": [
        { "NAME": "speed", "TYPE": "slider" },
        { "NAME": "tint", "TYPE": "color" },
        { "NAME": "invert", "TYPE": "toggle" },
        { "NAME": "zoom", "TYPE": "slider" },
        { "NAME": "flash", "TYPE": "bang" },
        { "NAME": "centre", "TYPE": "xy" },
        { "NAME": "mode", "TYPE": "dropdown", "LABELS": ["a", "b"], "VALUES": [0, 1] }
    ] }"#;

    #[test]
    fn a_filter_keeps_only_matching_controls_and_their_sections() -> Result<()> {
        let defs = defs(UNGROUPED)?;
        let mut layout = Layout::default();
        layout.refresh("s", &defs);
        let all = layout.sections();
        let kept: Vec<Section> = all
            .iter()
            .filter_map(|section| filtered(section, &defs, "zo", None))
            .collect();
        assert_eq!(kept.len(), 1, "only the section holding zoom stays");
        let names: Vec<&str> = kept
            .iter()
            .flat_map(Section::indices)
            .filter_map(|i| defs.get(i).map(|d| d.name.as_str()))
            .collect();
        assert_eq!(names, vec!["zoom"], "and inside it only zoom");
        let everything = all
            .iter()
            .filter_map(|section| filtered(section, &defs, "  ", None))
            .count();
        assert_eq!(everything, all.len(), "a blank query keeps every section");
        let by_title = all
            .iter()
            .filter_map(|section| filtered(section, &defs, "sliders", None))
            .map(|section| section.items.len())
            .sum::<usize>();
        assert!(by_title >= 2, "a title match keeps the whole section");
        Ok(())
    }

    #[test]
    fn changed_only_keeps_the_controls_off_their_default_and_their_sections() -> Result<()> {
        let defs = defs(UNGROUPED)?;
        let mut layout = Layout::default();
        layout.refresh("s", &defs);
        let zoom = defs
            .iter()
            .position(|def| def.name == "zoom")
            .ok_or_else(|| anyhow::anyhow!("no zoom control"))?;
        let only_zoom = |index: usize| index == zoom;
        let kept: Vec<Section> = layout
            .sections()
            .iter()
            .filter_map(|section| filtered(section, &defs, "", Some(&only_zoom)))
            .collect();
        let names: Vec<&str> = kept
            .iter()
            .flat_map(Section::indices)
            .filter_map(|i| defs.get(i).map(|d| d.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec!["zoom"],
            "only the changed control, in its section"
        );
        let none = |_: usize| false;
        assert!(
            layout
                .sections()
                .iter()
                .all(|section| filtered(section, &defs, "", Some(&none)).is_none()),
            "nothing changed leaves no section"
        );
        let both = layout
            .sections()
            .iter()
            .filter_map(|section| filtered(section, &defs, "invert", Some(&only_zoom)))
            .count();
        assert_eq!(both, 0, "a query and the toggle must both hold");
        Ok(())
    }

    #[test]
    fn a_scene_with_no_groups_is_sorted_by_kind() -> Result<()> {
        let mut layout = Layout::default();
        layout.refresh("s", &defs(UNGROUPED)?);
        assert_eq!(
            titles(&layout),
            [
                "Sliders",
                "Switches and triggers",
                "Colours",
                "Lists",
                "XY pads"
            ],
            "families in their order"
        );
        let sliders: Vec<usize> = layout
            .sections()
            .first()
            .map(|s| s.indices().collect())
            .unwrap_or_default();
        assert_eq!(sliders, [0, 3], "the scene's order inside a family");
        Ok(())
    }

    #[test]
    fn named_groups_follow_and_a_few_ungrouped_are_one_general_section() -> Result<()> {
        let json = r#"{ "CONTROLS": [
            { "NAME": "a", "TYPE": "slider", "UI_GROUP": "Motion" },
            { "NAME": "b", "TYPE": "slider" },
            { "NAME": "c", "TYPE": "toggle", "UI_GROUP": "Colour" },
            { "NAME": "d", "TYPE": "slider", "UI_GROUP": "Motion" }
        ] }"#;
        let mut layout = Layout::default();
        layout.refresh("s", &defs(json)?);
        assert_eq!(titles(&layout), ["General", "Motion", "Colour"], "sections");
        let motion: Vec<usize> = layout
            .sections()
            .get(1)
            .map(|s| s.indices().collect())
            .unwrap_or_default();
        assert_eq!(motion, [0, 3], "a group gathers its members");
        assert!(
            layout.sections().get(1).is_some_and(|s| s.named),
            "a UI_GROUP is named"
        );
        Ok(())
    }

    #[test]
    fn each_scene_keeps_its_own_collapse_keys() -> Result<()> {
        let controls = defs(UNGROUPED)?;
        let mut one = Layout::default();
        one.refresh("one", &controls);
        let mut two = Layout::default();
        two.refresh("two", &controls);
        let key = |l: &Layout| l.sections().first().map(|s| s.collapse_key.clone());
        assert_ne!(key(&one), key(&two), "the scene is part of the key");
        Ok(())
    }

    #[test]
    fn a_group_named_like_a_made_section_keeps_its_own_key() -> Result<()> {
        // A group called "Sliders" beside seven ungrouped sliders, and one
        // called "General" beside two ungrouped controls.
        let sliders = r#"{ "CONTROLS": [
            { "NAME": "a", "TYPE": "slider" },
            { "NAME": "b", "TYPE": "slider" },
            { "NAME": "c", "TYPE": "slider" },
            { "NAME": "d", "TYPE": "slider" },
            { "NAME": "e", "TYPE": "slider" },
            { "NAME": "f", "TYPE": "slider" },
            { "NAME": "g", "TYPE": "slider" },
            { "NAME": "h", "TYPE": "slider", "UI_GROUP": "Sliders" }
        ] }"#;
        let general = r#"{ "CONTROLS": [
            { "NAME": "a", "TYPE": "slider" },
            { "NAME": "b", "TYPE": "toggle" },
            { "NAME": "c", "TYPE": "slider", "UI_GROUP": "General" }
        ] }"#;
        for (json, title) in [(sliders, "Sliders"), (general, "General")] {
            let mut layout = Layout::default();
            layout.refresh("s", &defs(json)?);
            let same: Vec<&Section> = layout
                .sections()
                .iter()
                .filter(|s| s.title == title)
                .collect();
            assert_eq!(same.len(), 2, "a made and a named {title} section");
            let keys: Vec<&str> = same.iter().map(|s| s.collapse_key.as_str()).collect();
            assert!(
                keys.first() != keys.get(1),
                "their collapse keys differ: {keys:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn runs_pack_neighbouring_cells_only() {
        let item = |shape| Item { index: 0, shape };
        let items = [
            item(Shape::Cell),
            item(Shape::Cell),
            item(Shape::Row),
            item(Shape::Cell),
            item(Shape::Pad),
        ];
        let found: Vec<(usize, usize)> = runs(&items).collect();
        assert_eq!(found, [(0, 2), (2, 3), (3, 4), (4, 5)], "runs");
    }

    #[test]
    fn columns_follow_the_width() {
        assert_eq!(columns_for(Scale::Panel, 400.0), 1, "a narrow panel");
        assert_eq!(columns_for(Scale::Panel, 595.0), 2, "a wide panel");
        assert_eq!(columns_for(Scale::Panel, 2000.0), 2, "the panel's most");
        assert_eq!(columns_for(Scale::Touch, 500.0), 1, "a narrow page");
        assert_eq!(columns_for(Scale::Touch, 900.0), 2, "a laptop page");
        assert_eq!(columns_for(Scale::Touch, 1300.0), 3, "a wide page");
        assert_eq!(columns_for(Scale::Touch, f32::NAN), 1, "nonsense");
    }

    #[test]
    fn small_controls_share_a_line_where_they_fit() {
        assert_eq!(cells_per_line(Scale::Panel, 400.0, 5), 3, "three fit");
        assert_eq!(
            cells_per_line(Scale::Panel, 400.0, 2),
            2,
            "never more than the run"
        );
        assert_eq!(cells_per_line(Scale::Panel, 100.0, 4), 1, "always one");
    }

    #[test]
    fn placement_balances_and_is_kept_until_the_width_changes() -> Result<()> {
        let mut layout = Layout::default();
        layout.refresh("s", &defs(UNGROUPED)?);
        let first = layout
            .place(2, 300.0, Scale::Touch, Density::Comfortable)
            .to_vec();
        assert!(
            first.contains(&0) && first.contains(&1),
            "both columns used: {first:?}"
        );
        let again = layout
            .place(2, 300.2, Scale::Touch, Density::Comfortable)
            .to_vec();
        assert_eq!(first, again, "a sub-point wobble keeps the placement");
        let one = layout
            .place(1, 300.0, Scale::Touch, Density::Comfortable)
            .to_vec();
        assert!(one.iter().all(|c| *c == 0), "one column: {one:?}");
        Ok(())
    }

    #[test]
    fn each_view_keeps_its_own_placement() -> Result<()> {
        let mut layouts = Layouts::default();
        let controls = defs(UNGROUPED)?;
        let (panel, _) = layouts.pair(Scale::Panel);
        panel.refresh("s", &controls);
        let first = panel
            .place(2, 300.0, Scale::Panel, Density::Comfortable)
            .to_vec();
        let (page, _) = layouts.pair(Scale::Touch);
        page.refresh("s", &controls);
        page.place(1, 900.0, Scale::Touch, Density::Comfortable);
        let (panel, _) = layouts.pair(Scale::Panel);
        let again = panel
            .place(2, 300.0, Scale::Panel, Density::Comfortable)
            .to_vec();
        assert_eq!(
            first, again,
            "the page's placement did not disturb the panel's"
        );
        let (page, _) = layouts.pair(Scale::Touch);
        assert!(
            page.columns().iter().all(|c| *c == 0),
            "the page kept its one column"
        );
        Ok(())
    }

    #[test]
    fn refresh_with_the_same_scene_keeps_the_sections() -> Result<()> {
        let controls = defs(UNGROUPED)?;
        let mut layout = Layout::default();
        layout.refresh("s", &controls);
        let before = layout.sections().as_ptr();
        layout.refresh("s", &controls);
        assert_eq!(before, layout.sections().as_ptr(), "not rebuilt");
        Ok(())
    }
}
