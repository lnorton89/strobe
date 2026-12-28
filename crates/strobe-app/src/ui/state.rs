// ============================================================================
// Module:       strobe_app::ui::state
// Description:  The control window's presentation state: pane layout, the
//               browser's query and selection, the theme, and the machinery
//               that saves them when they change.
//
// Dependencies: crate::{workspace, prefs, palette, library, motion}
// ============================================================================

//! Presentation state, owned by the app and kept out of egui's memory
//! (UI_IMPLEMENTATION_PLAN section 3, layer B).
//!
//! egui can persist its own `Memory`, but product state hidden there cannot
//! be tested, restored in a known order, or changed by a keyboard command,
//! so none of this lives there. The panes, the browser's query and filter
//! and the theme are plain fields; [`UiState::tick`] notices when they
//! change and hands the debounced [`crate::prefs`] writer the new text.
//!
//! ## Cost per frame
//!
//! [`UiState::tick`] hashes a few fields (no allocation) and compares the
//! result with last frame's. Only when something changed does it start the
//! debounce, and only when the debounce fires does it build and serialise a
//! [`Prefs`]; the write itself happens on the writer thread. The browser's
//! filtered list is rebuilt when the query, the filter or the library
//! changes, never per frame.

use crate::library::{Health, HealthFilter, Library, SortKey, matches};
use crate::palette::{Catalog, Palette};
use crate::prefs::{BrowserPref, Debounce, Prefs, Saver};
use crate::senders::{MAX_SENDERS, SenderError, SenderKind, SenderSource};
use crate::workspace::{Pane, Panes};
use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

/// The scene browser's workflow state.
#[derive(Debug, Default)]
pub struct BrowserState {
    /// The search text.
    pub query: String,
    /// The health filter.
    pub filter: HealthFilter,
    /// Set by a command (Ctrl+F) to focus the search field on the next
    /// frame the field is drawn.
    pub focus_search: bool,
    /// The scene highlighted in the list (not necessarily playing).
    pub selected: Option<usize>,
    /// Scenes picked together with Ctrl or Shift and a click, in the order
    /// picked, for "Add to playlist" and "New playlist from these" (U-31).
    /// Library indices; let go whenever the library is listed again.
    pub picked: Vec<usize>,
    /// A modified click this frame: the scene, and whether it asked for a
    /// range (Shift) rather than one more (Ctrl). The grid cannot apply it
    /// itself, since it draws a taken copy of the visible list.
    pub pending_pick: Option<(usize, bool)>,
    /// A row (position in the visible list) to scroll into view on the next
    /// frame, set when the keyboard moves the selection.
    pub scroll_to: Option<usize>,
    /// Favourite scenes, by library name, sorted (D211).
    pub favourites: Vec<String>,
    /// How large the library grid's cards are (D282). Saved.
    pub cards: super::browser::CardSize,
    /// What the grid is ordered by (D282). Saved.
    pub sort: SortKey,
    /// Whether the order is reversed (D282). Saved.
    pub descending: bool,
    visible: Vec<usize>,
    cached: Option<Cached>,
}

/// What the visible list was computed from.
#[derive(Debug)]
struct Cached {
    library_rev: u64,
    query: String,
    filter: HealthFilter,
    favourites: usize,
    sort: SortKey,
    descending: bool,
}

impl BrowserState {
    /// Applies the click recorded in `pending_pick` against `visible`, the
    /// order the cards are drawn in. Ctrl toggles one scene; Shift picks
    /// every scene from the selected one to the clicked one.
    pub fn apply_pick(&mut self, visible: &[usize]) {
        let Some((index, range)) = self.pending_pick.take() else {
            return;
        };
        if self.picked.is_empty()
            && let Some(first) = self.selected
        {
            self.picked.push(first);
        }
        if range {
            let anchor = self.selected.unwrap_or(index);
            let from = visible.iter().position(|v| *v == anchor);
            let to = visible.iter().position(|v| *v == index);
            if let (Some(a), Some(b)) = (from, to) {
                let (lo, hi) = (a.min(b), a.max(b));
                self.picked.clear();
                self.picked
                    .extend(visible.get(lo..=hi).unwrap_or(&[]).iter().copied());
            }
        } else if let Some(at) = self.picked.iter().position(|p| *p == index) {
            self.picked.remove(at);
        } else {
            self.picked.push(index);
        }
        if self.picked.len() < 2 {
            self.picked.clear();
        }
    }

    /// Whether the list is searched, filtered or ordered, so that stepping
    /// through it is not stepping through the library (U-22).
    pub fn is_narrowed(&self) -> bool {
        !self.query.trim().is_empty()
            || self.filter != HealthFilter::All
            || self.sort != SortKey::Scan
            || self.descending
    }

    /// Whether `index` is one of the scenes picked together.
    pub fn is_picked(&self, index: usize) -> bool {
        self.picked.contains(&index)
    }

    /// The library indices that pass the query and filter, in library
    /// order. Recomputed only when the query, filter or library changed.
    pub fn visible(&mut self, library: &Library, health: &[Health], rev: u64) -> &[usize] {
        let fresh = self.cached.as_ref().is_some_and(|cached| {
            cached.library_rev == rev
                && cached.filter == self.filter
                && cached.query == self.query
                && cached.favourites == self.favourites.len()
                && cached.sort == self.sort
                && cached.descending == self.descending
        });
        if !fresh {
            let query = self.query.trim().to_lowercase();
            self.visible.clear();
            let unknown = Health::Unknown;
            for (index, entry) in library.entries.iter().enumerate() {
                let health = health.get(index).unwrap_or(&unknown);
                let favourite = self.is_favourite(&entry.name);
                if matches(entry, health, favourite, &query, self.filter) {
                    self.visible.push(index);
                }
            }
            self.order(library);
            self.cached = Some(Cached {
                library_rev: rev,
                query: self.query.clone(),
                filter: self.filter,
                favourites: self.favourites.len(),
                sort: self.sort,
                descending: self.descending,
            });
        }
        &self.visible
    }

    /// Puts the visible list in the order the sort asks for (D282). The
    /// sort is stable, so equal entries keep the scan's order.
    fn order(&mut self, library: &Library) {
        if self.sort != SortKey::Scan {
            let favourites = &self.favourites;
            let favourite = |index: usize| {
                library
                    .entries
                    .get(index)
                    .is_some_and(|entry| favourites.binary_search(&entry.name).is_ok())
            };
            self.visible.sort_by(
                |a, b| match (library.entries.get(*a), library.entries.get(*b)) {
                    (Some(x), Some(y)) => self.sort.compare((x, favourite(*a)), (y, favourite(*b))),
                    (Some(_), None) | (None, Some(_)) | (None, None) => std::cmp::Ordering::Equal,
                },
            );
        }
        if self.descending {
            self.visible.reverse();
        }
    }
}

impl UiState {
    /// Saves the panes as they are now under `name` (D215), replacing a
    /// layout of that name. A blank name is refused.
    pub fn save_layout(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        self.layouts
            .insert(name.to_string(), crate::prefs::Layout::capture(&self.panes));
        true
    }

    /// Puts the panes as layout `name` had them. Returns whether there was
    /// one.
    pub fn apply_layout(&mut self, name: &str) -> bool {
        match self.layouts.get(name) {
            Some(layout) => {
                self.panes = layout.to_panes();
                true
            }
            None => false,
        }
    }

    /// Forgets layout `name`.
    pub fn delete_layout(&mut self, name: &str) {
        self.layouts.remove(name);
    }
}

impl BrowserState {
    /// Whether the scene called `name` is a favourite.
    pub fn is_favourite(&self, name: &str) -> bool {
        self.favourites
            .binary_search_by(|f| f.as_str().cmp(name))
            .is_ok()
    }

    /// Makes `name` a favourite, or not. Saved with the layout.
    pub fn toggle_favourite(&mut self, name: &str) {
        match self.favourites.binary_search_by(|f| f.as_str().cmp(name)) {
            Ok(at) => {
                self.favourites.remove(at);
            }
            Err(at) => self.favourites.insert(at, name.to_string()),
        }
    }

    /// Moves the (fresh) visible list out so a caller can iterate it while
    /// mutating the rest of the state without copying it. Hand it back with
    /// [`Self::put_visible`].
    pub fn take_visible(&mut self, library: &Library, health: &[Health], rev: u64) -> Vec<usize> {
        // Called to refresh the cache; the list is taken from it below.
        let _ = self.visible(library, health, rev);
        std::mem::take(&mut self.visible)
    }

    /// Returns the list taken by [`Self::take_visible`].
    pub fn put_visible(&mut self, visible: Vec<usize>) {
        self.visible = visible;
    }
}

/// The library's other scene folders, in Settings (D538).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SceneFoldersState {
    /// The folders, as added, in listing order: saved.
    pub folders: Vec<String>,
    /// One line per folder: how many scenes it lists, or why none. Set by
    /// the app; not saved.
    pub status: Vec<String>,
    /// The Add field, as typed. Not saved.
    pub draft: String,
    /// Why the last folder typed was not added; empty when it was. Set by
    /// the app; not saved.
    pub refusal: String,
}

/// The watched drop folder, in Settings (D712).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DropFolderState {
    /// The folder the app accepted: saved.
    pub folder: String,
    /// Whether it is watched: saved.
    pub enabled: bool,
    /// The field, as typed. Not saved.
    pub draft: String,
    /// One line from the app: what is watched, or why not. Not saved.
    pub note: String,
    /// The line is a refusal. Not saved.
    pub refused: bool,
}

/// Prerendering the library's scenes, in Settings (D542).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrerenderState {
    /// The switch. Saved.
    pub enabled: bool,
    /// One line: how far the prerender has got, or that it is off. Set by
    /// the app; not saved.
    pub note: String,
}

/// Synesthesia's scenes in the library, in Settings (D271).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynesthesiaState {
    /// The switch: list them where Synesthesia is installed. Saved.
    pub show: bool,
    /// One line: what is listed, or why nothing is. Set by the app; not
    /// saved.
    pub note: String,
}

impl Default for SynesthesiaState {
    fn default() -> Self {
        Self {
            show: crate::prefs::SynesthesiaPref::default().show,
            note: String::new(),
        }
    }
}

/// How many recent playlists are kept (D481).
pub const RECENT_PLAYLISTS: usize = 5;

/// Sharing the output through Spout and NDI (D570, D573, D1075).
///
/// `saved` is what Settings chose and what is written to the preferences;
/// `live` is what this run shares, which is `saved` with `--spout`, `--ndi`
/// and friends laid over it, so a launcher's flags never overwrite the
/// operator's choice. A change in Settings sets both, for the sender it
/// names: a sender only a flag made is in `live` alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharingUi {
    /// What Settings chose: saved.
    pub saved: crate::prefs::SharingPref,
    /// What this run shares: `saved` and the command line.
    pub live: crate::prefs::SharingPref,
    /// Each sender's name as it is being typed, until Enter or a click away.
    pub name_drafts: BTreeMap<u32, String>,
    /// Each NDI sender's groups as they are being typed.
    pub groups_drafts: BTreeMap<u32, String>,
    /// What each running sender says: a note when something is wrong, else
    /// its status. Refreshed by the app. Not saved.
    pub lines: Vec<crate::senders::SenderLine>,
    /// Why the last edit was refused, and for which sender (`None` for the
    /// list as a whole): shown until the next edit that is not.
    pub refusal: Option<(Option<u32>, String)>,
}

/// One change Settings made to the list of senders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharingEdit {
    /// Add a sender of this protocol and source, on, under a free name.
    Add(SenderKind, SenderSource),
    /// Take a sender out of the list.
    Remove(u32),
    /// A sender on or off.
    Enable(u32, bool),
    /// A sender's name.
    Name(u32, String),
    /// A sender's source.
    Source(u32, SenderSource),
    /// An NDI sender's groups.
    NdiGroups(u32, String),
    /// An NDI sender's frame-rate cap; 0 for every frame.
    NdiFps(u32, u32),
    /// Whether an NDI sender carries the sound Strobe hears (D1100).
    Sound(u32, bool),
    /// The shared size, or `None` for the picture's own.
    Size(Option<[u32; 2]>),
}

impl SharingUi {
    /// The state for `saved`, with the text fields showing it.
    pub fn from_saved(saved: crate::prefs::SharingPref) -> Self {
        Self {
            live: saved.clone(),
            saved,
            ..Self::default()
        }
    }

    /// Settings changed the list: it is saved, and shared from now on. Only
    /// the sender it names moves in what is shared, so a sender a
    /// command-line flag turned on (and never saved, D573) stays on.
    ///
    /// # Errors
    ///
    /// The list is full, or a name is blank or another sender's of the same
    /// protocol. Nothing changes, and the reason is kept in
    /// [`Self::refusal`] for Settings to show.
    pub fn choose(&mut self, edit: SharingEdit) -> Result<(), SenderError> {
        let which = match &edit {
            SharingEdit::Add(..) | SharingEdit::Size(_) => None,
            SharingEdit::Remove(id)
            | SharingEdit::Enable(id, _)
            | SharingEdit::Name(id, _)
            | SharingEdit::Source(id, _)
            | SharingEdit::NdiGroups(id, _)
            | SharingEdit::NdiFps(id, _)
            | SharingEdit::Sound(id, _) => Some(*id),
        };
        let done = self.apply_edit(edit);
        self.refusal = done.as_ref().err().map(|why| (which, why.to_string()));
        // The fields show what is live again, whatever happened.
        self.reset_drafts();
        done
    }

    fn apply_edit(&mut self, edit: SharingEdit) -> Result<(), SenderError> {
        let (live, saved) = (&mut self.live, &mut self.saved);
        match edit {
            SharingEdit::Add(kind, source) => {
                let id = live.free_id(saved).ok_or(SenderError::Full)?;
                live.add(id, kind, source)?;
                // A name free in this run's list may be taken in the saved
                // one (a flag renamed a sender): take one free in both.
                let mut name = live.get(id).map(|s| s.name.clone()).unwrap_or_default();
                let base = name.clone();
                let mut n = 2;
                while saved.name_taken(kind, &name, None) || live_taken(live, kind, &name, id) {
                    name = format!("{base} {n}");
                    n += 1;
                }
                live.rename(id, &name)?;
                if saved.senders.len() < MAX_SENDERS
                    && let Some(sender) = live.get(id)
                {
                    saved.senders.push(sender.clone());
                }
            }
            SharingEdit::Remove(id) => {
                let in_live = live.remove(id);
                let in_saved = saved.remove(id);
                if !(in_live || in_saved) {
                    return Err(SenderError::Unknown);
                }
            }
            SharingEdit::Enable(id, on) => each(live, saved, id, |s| s.enabled = on)?,
            SharingEdit::Name(id, name) => {
                live.rename(id, &name)?;
                // The saved list may not have it, or may have another
                // sender by the name a flag took away; that is its own.
                let _ = saved.rename(id, &name);
            }
            SharingEdit::Source(id, source) => each(live, saved, id, |s| s.source = source)?,
            SharingEdit::NdiGroups(id, groups) => {
                each(live, saved, id, |s| groups.clone_into(&mut s.ndi_groups))?;
            }
            SharingEdit::NdiFps(id, fps) => each(live, saved, id, |s| s.ndi_fps = fps)?,
            SharingEdit::Sound(id, on) => each(live, saved, id, |s| s.sound = on)?,
            SharingEdit::Size(size) => {
                live.size = size;
                saved.size = size;
            }
        }
        Ok(())
    }

    /// `--spout NAME`, `--spout-clean NAME` and `--ndi NAME` (D1077): the
    /// list's first sender of this protocol and source is turned on under the
    /// name for this run, or one is added if there is none. Only `live`
    /// changes. A flag the full list has no room for is said in the log.
    pub fn flag_sender(&mut self, kind: SenderKind, source: SenderSource, name: &str) {
        if let Some(sender) = self
            .live
            .senders
            .iter_mut()
            .find(|sender| sender.kind == kind && sender.source == source)
        {
            sender.enabled = true;
            name.clone_into(&mut sender.name);
            return;
        }
        let Some(id) = self.live.free_id(&self.saved) else {
            log::warn!(
                "sharing: the list has no room for the sender the command line asks for, so remove one in Settings"
            );
            return;
        };
        if self.live.add(id, kind, source).is_err() {
            log::warn!(
                "sharing: the list has no room for the sender the command line asks for, so remove one in Settings"
            );
            return;
        }
        if let Some(sender) = self.live.get_mut(id) {
            name.clone_into(&mut sender.name);
        }
    }

    /// The text fields show what is live again.
    pub fn reset_drafts(&mut self) {
        self.name_drafts.clear();
        self.groups_drafts.clear();
    }

    /// What the running sender `id` says, if it is on.
    #[must_use]
    pub fn line(&self, id: u32) -> Option<&crate::senders::SenderLine> {
        self.lines.iter().find(|line| line.id == id)
    }
}

/// Whether another sender in `list` than `id` has `name` for `kind`.
fn live_taken(list: &crate::prefs::SharingPref, kind: SenderKind, name: &str, id: u32) -> bool {
    list.name_taken(kind, name, Some(id))
}

/// Applies `change` to sender `id` in both lists; it must be in `live`.
fn each(
    live: &mut crate::prefs::SharingPref,
    saved: &mut crate::prefs::SharingPref,
    id: u32,
    change: impl Fn(&mut crate::senders::SenderPref),
) -> Result<(), SenderError> {
    change(live.get_mut(id).ok_or(SenderError::Unknown)?);
    if let Some(sender) = saved.get_mut(id) {
        change(sender);
    }
    Ok(())
}

/// Everything about the control window's presentation that is the
/// operator's to keep.
pub struct UiState {
    /// Which panes are open, and how wide.
    pub panes: Panes,
    /// The scene browser.
    pub browser: BrowserState,
    /// Inspector groups the operator collapsed.
    pub collapsed_groups: Vec<String>,
    /// Draw Strobe's own title bar.
    pub custom_title_bar: bool,
    /// A hand load over a playlist asks first (U-16, D968).
    pub hand_load_asks: bool,
    /// The older version's folder last offered for copying and not taken
    /// (D1202).
    pub carry_over_offered: String,
    /// The diagnostics console shows only warnings and errors. Not saved:
    /// an operator who left it on would miss the info lines next time.
    pub console_problems_only: bool,
    /// A cue key a focused widget kept, and when its hint ends (U-13). Not
    /// saved.
    pub swallowed_key: Option<(crate::commands::CommandId, f64)>,
    /// The widget the hint was shown for: it is said once per focus, not on
    /// every press while someone nudges a slider with the arrows (D1090).
    pub swallowed_for: Option<egui::Id>,
    /// A widget or text field had the keyboard at the end of the last
    /// frame: an Esc that finds it gone this frame was the one that took it,
    /// and is not also "close the pane" (D1090). Not saved.
    pub widget_had_focus: bool,
    /// The library folder name of the scene last loaded, reopened at the
    /// next launch (T480 Task 21).
    pub last_scene: String,
    /// The playlists opened last, newest first, at most
    /// [`RECENT_PLAYLISTS`] (D481): the empty Playlist page lists them.
    pub recent_playlists: Vec<String>,
    /// What the audio page remembers per device (P-20, P-22).
    pub audio: crate::prefs::AudioPref,
    /// The sidebar, the help and how Strobe starts (D1367). Saved.
    pub interface: crate::prefs::InterfacePref,
    /// The command palette. Not saved: it always starts closed.
    pub command_palette: super::command_palette::PaletteUi,
    /// The question waiting for an answer before a click discards a show
    /// (R-20, U-16, U-17). Not saved.
    pub asking: Option<super::guard::Ask>,
    /// The Editor's presentation state (go-to line, highlight cache).
    pub editor: super::editor::EditorUi,
    /// The Inspector's tag field while it is open. Not saved.
    pub tag_draft: Option<super::tags::TagDraft>,
    /// The Import pane's tag field for the scene just imported (D264). Not
    /// saved.
    pub import_tag_draft: Option<super::tags::TagDraft>,
    /// The browser's tag field for its selected scene (D264). Not saved.
    pub browser_tag_draft: Option<super::tags::TagDraft>,
    /// The Inspector's media path field while it is open (D217). Not saved.
    pub media_draft: Option<String>,
    /// The Inspector's list of cameras, Spout senders or NDI sources while
    /// it is open (D528, D575). Not saved.
    pub live_list: Option<crate::live::Listing>,
    /// The generated-controls review's edits, one per proposed control
    /// (D219). Not saved.
    pub generate_review: Vec<crate::generate::Review>,
    /// Macro keys held down, by key and macro id, so a release reaches the
    /// macro its press drove whatever modifiers changed meanwhile (D228).
    /// Not saved.
    pub macro_keys_held: Vec<(crate::commands::Key, u32)>,
    /// The Settings pane's shortcut editor. Not saved.
    pub hotkeys: super::keys::HotkeyEditor,
    /// The browser's scene thumbnails (D212). Not saved.
    pub thumbs: super::thumbs::Thumbs,
    /// Named pane layouts (D215), saved.
    pub layouts: std::collections::BTreeMap<String, crate::prefs::Layout>,
    /// The library's other scene folders (D538): the list is saved.
    pub scene_folders: SceneFoldersState,
    /// The watched drop folder (D712): the folder and switch are saved.
    pub drop_folder: DropFolderState,
    /// The side panel's tab (D283). Saved.
    pub side_tab: super::side::SideTab,
    /// The library view's page: the scene grid or the live scene's
    /// controls (D291). Saved.
    /// Synesthesia's scenes in the library (D271): the switch is saved.
    pub synesthesia: SynesthesiaState,
    /// Prerendering the library's scenes (D542): the switch is saved.
    pub prerender: PrerenderState,
    /// Import precision (I-10): feedback buffers of a Shadertoy import at
    /// half floats, for a slow machine. Saved.
    pub import_half_precision: bool,
    /// Take shaders from the browser userscript (D1262). Saved: what was
    /// asked for, which is not in effect while the port is taken.
    pub import_listen: bool,
    /// The output's monitor, and its rendering settings (D1261). Saved: what
    /// was asked for; the app holds what is in effect.
    pub output: crate::prefs::OutputPref,
    /// Where the LAN remote listens once switched on (D1263). Saved.
    pub lan: crate::prefs::LanPref,
    /// Sharing the output through Spout and NDI (D570).
    pub sharing: SharingUi,
    /// The AI provider's settings, and what is being asked of it (D1354).
    pub llm: super::ai::LlmUi,
    /// The Editor assistant's conversation (D1360). Not saved.
    pub chat: super::assistant::ChatUi,
    /// The VR output's choices and state (M-08).
    pub vr: crate::vr_settings::VrUi,
    /// What the "Control another Strobe" form remembers (D294). Saved.
    pub remote: crate::prefs::RemotePref,
    /// The Settings pane's layout name field. Not saved.
    pub layout_name: String,
    /// The Settings pane's page and search. Not saved: it opens on Output.
    pub settings: super::settings::SettingsUi,
    /// The sections and columns of the controls, built once per scene and
    /// width (D820). Not saved.
    pub control_layouts: super::control_layout::Layouts,
    /// The Controls view's filter field (U-21). Not saved.
    pub control_filter: String,
    /// Show only the controls that are off their default (U-21). Not saved.
    pub control_changed_only: bool,
    /// Ctrl+F asked for the filter field to take the keyboard.
    pub focus_control_filter: bool,
    /// The last few states of the playing scene's controls, for Undo
    /// (U-20). Not saved.
    pub control_undo: super::control_undo::ControlUndo,
    /// The count of changed controls and the words for it, rebuilt when the
    /// count moves (U-20). Not saved.
    pub control_changed: (Option<(usize, usize)>, String),
    /// Which control's reaction is being set, under its row (D1224). Not
    /// saved.
    pub reacting: Option<super::reactions::Editing>,
    /// The controls as the active preset left them, for its "modified" dot
    /// and Revert (U-20, D968): the preset's name and the state. Set when a
    /// preset is recalled or saved, dropped with the scene. Not saved.
    pub preset_baseline: Option<(String, super::control_undo::Snapshot)>,
    theme_id: String,
    /// The operator's reduced-motion switch; `None` follows the system.
    reduced_motion: Option<bool>,
    /// What the system asks for (D715), read once at start-up.
    system_reduced: bool,
    catalog: Catalog,
    /// What the operator changed about each theme, by its id (D1366). Saved.
    theme_tweaks: std::collections::BTreeMap<String, crate::theme_tweak::ThemeTweak>,
    /// The theme the pointer is on in the picker, shown until it leaves
    /// (D1366). Not saved.
    theme_preview: Option<String>,
    theme_changed: bool,
    density: super::theme::Density,
    /// The interface size in percent (U-25), mirrored to egui's zoom factor
    /// by [`UiState::sync_zoom`].
    interface_size: u32,
    /// How a hand load replaces the playing scene, and how long (U-18).
    pub manual_change: crate::fade::ManualChange,
    /// How a staged scene is laid over the live one (D1325), saved.
    pub deck_mode: crate::deck::DeckMode,
    /// The length of that change, in seconds.
    pub manual_seconds: f32,
    /// How long blackout takes, in seconds; 0 is a cut.
    pub blackout_seconds: f32,
    /// The size was set here and egui's zoom is yet to follow.
    zoom_pending: bool,
    saver: Option<Saver>,
    debounce: Debounce,
    last_fingerprint: u64,
    /// What the command line changed for this run, which is not saved
    /// (D1260).
    run_only: Option<crate::prefs::RunOnly>,
    rng: u64,
    /// The preference keys this build did not know, written back as read
    /// (D780).
    unknown_prefs: toml::Table,
    /// Panes in the file that this build does not have, written back as
    /// they were (D1203).
    unknown_panes: std::collections::BTreeMap<String, crate::prefs::PanePref>,
    /// The format version the file read at start-up had. A newer Strobe's is
    /// written back as it was, so that Strobe does not migrate its own
    /// settings a second time after a rollback (D1185).
    prefs_version: u32,
}

impl UiState {
    /// The state saved in the preferences file, with the writer running.
    /// Reads the file (blocking), so it belongs at start-up only.
    pub fn load() -> Self {
        let mut state = Self::load_from(crate::prefs::path());
        // Only the app reaches the real credential store: every other way of
        // making this state keeps keys in memory.
        state.llm.use_store(std::sync::Arc::new(
            crate::llm_settings::SystemKeys::default(),
        ));
        state
    }

    /// [`Self::load`] from the file at `path`.
    fn load_from(path: std::path::PathBuf) -> Self {
        let (prefs, problem) = Prefs::load(&path);
        // A file that could not be read and could not be kept is not
        // written over this run (D750).
        let kept = match problem {
            Some(problem) => {
                log::warn!("UI preferences: {problem}");
                // The log is not where an operator looks: say it plainly (D992).
                strobe_diag::failure::report(
                    strobe_diag::failure::Failure::new(
                        strobe_diag::failure::Subsystem::Io,
                        "preferences",
                    )
                    .path(&path)
                    .message(format!("some saved settings were not used: {problem}"))
                    .action("the original file is kept as a .bak beside it; fix it there"),
                );
                crate::prefs::keep_a_copy(&path)
            }
            None => true,
        };
        let mut state = Self::from_prefs(&prefs);
        if kept {
            match state.to_prefs().to_text() {
                Ok(base) => {
                    state.saver = Some(Saver::start(path, crate::prefs::Format::Preferences, base));
                }
                Err(error) => log::warn!("settings are not saved this run: {error}"),
            }
        }
        state
    }

    /// Lays the command line over the saved settings (D1260): `apply` makes
    /// the flags' changes, and none of them is written to the file until a
    /// person changes that setting. Called once, at start-up.
    pub fn for_this_run(&mut self, apply: impl FnOnce(&mut Self)) {
        let before = self.to_prefs().to_table();
        let settled = self.fingerprint() == self.last_fingerprint;
        apply(self);
        if settled {
            self.last_fingerprint = self.fingerprint();
        }
        match (before, self.to_prefs().to_table()) {
            (Ok(before), Ok(after)) => {
                self.run_only = Some(crate::prefs::RunOnly { before, after });
            }
            (Err(error), _) | (_, Err(error)) => log::warn!("{error}"),
        }
    }

    /// The GL context was made again, and with it egui's: the pictures
    /// uploaded to the old one are gone (D550), and the new one has neither
    /// the theme's density nor the interface size (D1267).
    pub fn context_changed(&mut self) {
        self.thumbs.forget_textures();
        self.theme_changed = true;
        self.zoom_pending = true;
    }

    /// The defaults, with nothing read and nothing ever written: screenshot
    /// mode, so a capture never depends on, or changes, the operator's
    /// layout, nor on the machine's own motion setting.
    pub fn ephemeral() -> Self {
        Self::from_prefs_forcing(&Prefs::default(), env_wants_reduced_motion(), false)
    }

    /// State built from `prefs`, with no writer. Asks the system whether it
    /// wants reduced motion (D715).
    pub fn from_prefs(prefs: &Prefs) -> Self {
        let system = strobe_diag::accessibility::reduced_motion();
        if let Some(reduce) = system {
            log::info!(
                "the system asks for {} motion",
                if reduce { "reduced" } else { "full" }
            );
        }
        Self::from_prefs_forcing(prefs, env_wants_reduced_motion(), system.unwrap_or(false))
    }

    /// [`Self::from_prefs`], with `STROBE_REDUCED_MOTION`'s answer and the
    /// system's passed in.
    fn from_prefs_forcing(prefs: &Prefs, env_reduced: bool, system_reduced: bool) -> Self {
        let mut catalog = Catalog::load();
        for (source, reason) in catalog.problems() {
            log::warn!("theme {source} not used: {reason}");
        }
        for (id, tweak) in &prefs.theme_tweaks {
            catalog.customise(id, tweak);
        }
        // The environment can force reduced motion on (an accessibility
        // switch that does not need the settings pane to reach), for this
        // run: the saved switch stays the operator's own.
        crate::motion::set_reduced(prefs.reduced_motion.unwrap_or(system_reduced) || env_reduced);
        let mut state = Self {
            panes: prefs.to_panes(),
            sharing: SharingUi::from_saved(prefs.sharing.clone()),
            llm: super::ai::LlmUi::new(prefs.llm.clone()),
            chat: super::assistant::ChatUi::default(),
            vr: crate::vr_settings::VrUi::from_saved(prefs.vr.clone(), crate::vr_settings::BUILT),
            browser: BrowserState {
                query: prefs.browser.query.clone(),
                filter: HealthFilter::from_key(&prefs.browser.filter),
                favourites: {
                    // A hand-edited file may be unsorted or repeat a name.
                    let mut names = prefs.browser.favourites.clone();
                    names.sort();
                    names.dedup();
                    names
                },
                sort: SortKey::from_key(&prefs.browser.sort),
                descending: prefs.browser.descending,
                cards: super::browser::CardSize::from_key(&prefs.browser.cards).unwrap_or_default(),
                ..BrowserState::default()
            },
            collapsed_groups: prefs.collapsed_groups.clone(),
            custom_title_bar: prefs.custom_title_bar,
            hand_load_asks: prefs.hand_load_asks,
            carry_over_offered: prefs.carry_over_offered.clone(),
            console_problems_only: false,
            swallowed_key: None,
            swallowed_for: None,
            widget_had_focus: false,
            command_palette: super::command_palette::PaletteUi::default(),
            editor: super::editor::EditorUi::default(),
            tag_draft: None,
            import_tag_draft: None,
            browser_tag_draft: None,
            media_draft: None,
            live_list: None,
            generate_review: Vec::new(),
            macro_keys_held: Vec::new(),
            hotkeys: super::keys::HotkeyEditor::default(),
            thumbs: super::thumbs::Thumbs::default(),
            layouts: prefs.layouts.clone(),
            scene_folders: SceneFoldersState {
                folders: prefs.scene_folders.folders.clone(),
                ..SceneFoldersState::default()
            },
            drop_folder: DropFolderState {
                folder: prefs.drop_folder.folder.clone(),
                enabled: prefs.drop_folder.enabled,
                draft: prefs.drop_folder.folder.clone(),
                ..DropFolderState::default()
            },
            side_tab: super::side::SideTab::from_key(&prefs.side_tab).unwrap_or_default(),
            synesthesia: SynesthesiaState {
                show: prefs.synesthesia.show,
                note: String::new(),
            },
            import_half_precision: prefs.import.half_precision,
            import_listen: prefs.import.listen,
            output: crate::prefs::OutputPref {
                render_scale: crate::session::clamp_scale(prefs.output.render_scale),
                ..prefs.output.clone()
            },
            lan: prefs.lan.clone(),
            prerender: PrerenderState {
                enabled: prefs.prerender.enabled,
                note: String::new(),
            },
            remote: prefs.remote.clone(),
            unknown_prefs: prefs.unknown.clone(),
            unknown_panes: prefs
                .panes
                .iter()
                .filter(|(key, _)| Pane::from_key(key).is_none())
                .map(|(key, pane)| (key.clone(), pane.clone()))
                .collect(),
            prefs_version: prefs.version,
            layout_name: String::new(),
            settings: super::settings::SettingsUi::default(),
            control_layouts: super::control_layout::Layouts::default(),
            control_filter: String::new(),
            control_changed_only: false,
            focus_control_filter: false,
            control_undo: super::control_undo::ControlUndo::default(),
            control_changed: (None, String::new()),
            reacting: None,
            preset_baseline: None,
            last_scene: prefs.last_scene.clone(),
            asking: None,
            recent_playlists: prefs.recent_playlists.clone(),
            audio: prefs.audio.clone(),
            interface: prefs.interface.clone(),
            theme_tweaks: prefs.theme_tweaks.clone(),
            theme_preview: None,
            theme_id: prefs.theme.clone(),
            reduced_motion: prefs.reduced_motion,
            system_reduced,
            catalog,
            theme_changed: true,
            density: super::theme::Density::from_key(&prefs.density).unwrap_or_default(),
            interface_size: prefs.interface_size.clamp(
                crate::prefs::MIN_INTERFACE_SIZE,
                crate::prefs::MAX_INTERFACE_SIZE,
            ),
            zoom_pending: true,
            deck_mode: crate::deck::DeckMode::from_key(&prefs.fades.staged).unwrap_or_default(),
            manual_change: crate::fade::ManualChange::from_key(&prefs.fades.manual)
                .unwrap_or_default(),
            manual_seconds: crate::fade::clean_seconds(prefs.fades.manual_seconds),
            blackout_seconds: crate::fade::clean_blackout_seconds(prefs.fades.blackout_seconds),
            saver: None,
            debounce: Debounce::default(),
            last_fingerprint: 0,
            run_only: None,
            rng: 0x9e37_79b9_7f4a_7c15,
        };
        state.last_fingerprint = state.fingerprint();
        state
    }

    /// The saved form of this state.
    pub fn to_prefs(&self) -> Prefs {
        let mut prefs = Prefs::from_parts(
            &self.panes,
            &self.theme_id,
            self.custom_title_bar,
            self.reduced_motion,
            BrowserPref {
                query: self.browser.query.clone(),
                filter: self.browser.filter.key().to_string(),
                favourites: self.browser.favourites.clone(),
                cards: self.browser.cards.key().to_string(),
                sort: self.browser.sort.key().to_string(),
                descending: self.browser.descending,
            },
            self.collapsed_groups.clone(),
        );
        prefs.side_tab = self.side_tab.key().to_string();
        prefs.last_scene.clone_from(&self.last_scene);
        prefs.recent_playlists.clone_from(&self.recent_playlists);
        prefs.density = self.density.key().to_string();
        prefs.interface_size = self.interface_size;
        prefs.fades = crate::prefs::FadePref {
            manual: self.manual_change.key().to_string(),
            manual_seconds: self.manual_seconds,
            blackout_seconds: self.blackout_seconds,
            staged: self.deck_mode.key().to_string(),
        };
        prefs.hand_load_asks = self.hand_load_asks;
        prefs
            .carry_over_offered
            .clone_from(&self.carry_over_offered);
        prefs.layouts.clone_from(&self.layouts);
        prefs.scene_folders = crate::prefs::SceneFoldersPref {
            folders: self.scene_folders.folders.clone(),
        };
        prefs.drop_folder = crate::prefs::DropFolderPref {
            folder: self.drop_folder.folder.clone(),
            enabled: self.drop_folder.enabled,
        };
        prefs.synesthesia = crate::prefs::SynesthesiaPref {
            show: self.synesthesia.show,
        };
        prefs.import = crate::prefs::ImportPref {
            half_precision: self.import_half_precision,
            listen: self.import_listen,
        };
        prefs.output.clone_from(&self.output);
        prefs.lan.clone_from(&self.lan);
        prefs.llm.clone_from(&self.llm.pref);
        prefs.prerender = crate::prefs::PrerenderPref {
            enabled: self.prerender.enabled,
        };
        prefs.sharing.clone_from(&self.sharing.saved);
        prefs.vr.clone_from(&self.vr.saved);
        prefs.audio.clone_from(&self.audio);
        prefs.interface.clone_from(&self.interface);
        prefs.theme_tweaks.clone_from(&self.theme_tweaks);
        prefs.remote.clone_from(&self.remote);
        prefs.unknown.clone_from(&self.unknown_prefs);
        for (key, pane) in &self.unknown_panes {
            prefs
                .panes
                .entry(key.clone())
                .or_insert_with(|| pane.clone());
        }
        // `from_parts` stamps this build's version; a newer file keeps its own.
        prefs.version = prefs.version.max(self.prefs_version);
        prefs
    }

    /// Opens the named panes, for `--open-pane`. `settings:<page>` opens
    /// Settings on that page (`settings:audio`). Unknown names are returned
    /// so the caller can say so.
    pub fn open_named(&mut self, names: &[String]) -> Vec<String> {
        let mut unknown = Vec::new();
        for name in names {
            if let Some(page) = name.strip_prefix("settings:") {
                match super::settings::SettingsPage::from_key(page) {
                    Some(page) => self.open_settings(page),
                    None => unknown.push(name.clone()),
                }
                continue;
            }
            match Pane::from_key(name) {
                Some(pane) => self.panes.open(pane),
                None => unknown.push(name.clone()),
            }
        }
        unknown
    }

    /// Opens Settings on `page`: a title-bar readout opens the page that
    /// answers it, not whichever page was up last.
    pub fn open_settings(&mut self, page: super::settings::SettingsPage) {
        self.settings.page = page;
        self.settings.query.clear();
        self.panes.open(Pane::Settings);
    }

    /// The theme catalog.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The active theme's id.
    pub fn theme_id(&self) -> &str {
        &self.theme_id
    }

    /// The palette the window is drawn in: the active theme's, or that of
    /// the one the pointer is on in the picker (D1366).
    pub fn palette(&self) -> &Palette {
        self.catalog
            .get(Some(self.theme_preview.as_ref().unwrap_or(&self.theme_id)))
    }

    /// Shows the theme `id` without choosing it; `None` shows the chosen
    /// one again (D1366).
    pub fn preview_theme(&mut self, id: Option<&str>) {
        let id = id.filter(|id| *id != self.theme_id);
        if self.theme_preview.as_deref() != id {
            self.theme_preview = id.map(str::to_owned);
            self.theme_changed = true;
        }
    }

    /// Whether a theme is shown that is not the chosen one.
    pub fn previewing_theme(&self) -> bool {
        self.theme_preview.is_some()
    }

    /// What the operator changed about the active theme (D1366).
    pub fn theme_tweak(&self) -> crate::theme_tweak::ThemeTweak {
        self.theme_tweaks
            .get(&self.theme_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Changes the active theme, or with the default puts it back as it
    /// ships (D1366).
    pub fn set_theme_tweak(&mut self, tweak: crate::theme_tweak::ThemeTweak) {
        if tweak == self.theme_tweak() {
            return;
        }
        // A saved theme that is gone falls back to the default one, which
        // is then the one on screen.
        let id = self.catalog.get(Some(&self.theme_id)).id.clone();
        self.catalog.customise(&id, &tweak);
        if tweak.is_default() {
            self.theme_tweaks.remove(&id);
        } else {
            self.theme_tweaks.insert(id.clone(), tweak);
        }
        self.theme_id = id;
        self.theme_changed = true;
    }

    /// Chooses how soon tooltips show; the style follows with the theme's.
    pub fn set_tooltips(&mut self, tooltips: crate::prefs::Tooltips) {
        if self.interface.tooltips != tooltips {
            self.interface.tooltips = tooltips;
            self.theme_changed = true;
        }
    }

    /// Chooses a theme by id.
    pub fn set_theme(&mut self, id: &str) {
        self.theme_preview = None;
        if self.theme_id != id {
            self.theme_id = id.to_string();
            self.theme_changed = true;
        }
    }

    /// How tightly the window is packed (D220).
    pub fn density(&self) -> super::theme::Density {
        self.density
    }

    /// The interface size in percent (U-25).
    pub fn interface_size(&self) -> u32 {
        self.interface_size
    }

    /// Sets the interface size in percent, kept inside the range the
    /// setting offers; egui's zoom follows on the next pass.
    pub fn set_interface_size(&mut self, percent: u32) {
        let percent = percent.clamp(
            crate::prefs::MIN_INTERFACE_SIZE,
            crate::prefs::MAX_INTERFACE_SIZE,
        );
        if percent != self.interface_size {
            self.interface_size = percent;
            self.zoom_pending = true;
        }
    }

    /// Keeps egui's zoom factor and the saved interface size as one: a size
    /// set here is pushed to egui; a zoom egui changed itself (Ctrl+= and
    /// Ctrl+- are egui's own) is read back, kept inside the range, and saved.
    pub fn sync_zoom(&mut self, ctx: &egui::Context) {
        let factor = ctx.zoom_factor();
        let wanted = self.interface_size as f32 / 100.0;
        if self.zoom_pending {
            self.zoom_pending = false;
            ctx.set_zoom_factor(wanted);
            return;
        }
        if (factor - wanted).abs() < 0.005 {
            return;
        }
        let percent = (factor * 100.0).round().clamp(
            crate::prefs::MIN_INTERFACE_SIZE as f32,
            crate::prefs::MAX_INTERFACE_SIZE as f32,
        ) as u32;
        self.interface_size = percent;
        let clamped = percent as f32 / 100.0;
        if (clamped - factor).abs() >= 0.005 {
            ctx.set_zoom_factor(clamped);
        }
    }

    /// Chooses a density; the style is derived again with the theme.
    pub fn set_density(&mut self, density: super::theme::Density) {
        if self.density != density {
            self.density = density;
            self.theme_changed = true;
        }
    }

    /// Whether the theme changed since the last call (the host then
    /// re-derives egui's style).
    pub fn take_theme_change(&mut self) -> bool {
        std::mem::take(&mut self.theme_changed)
    }

    /// Whether reduced motion is on: the operator's Settings switch, or the
    /// system's setting until the switch is flipped (D715).
    /// `STROBE_REDUCED_MOTION` may force it on besides, unsaved.
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion.unwrap_or(self.system_reduced)
    }

    /// Whether the switch still follows the system's setting.
    pub fn reduced_motion_follows_system(&self) -> bool {
        self.reduced_motion.is_none()
    }

    /// Turns reduced motion on or off: the operator's choice from now on.
    /// egui's own style is derived again, since its animation and scroll
    /// times follow the switch.
    pub fn set_reduced_motion(&mut self, on: bool) {
        self.reduced_motion = Some(on);
        crate::motion::set_reduced(on || env_wants_reduced_motion());
        self.theme_changed = true;
    }

    /// A pseudo-random number in `0..1`, for the inspector's Random button.
    /// xorshift64*: the operator wants variety, not cryptography, and the
    /// bank owns no generator by design.
    pub fn random_unit(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        let scrambled = x.wrapping_mul(0x2545_f491_4f6c_dd1d);
        (scrambled >> 40) as f32 / (1_u64 << 24) as f32
    }

    /// Whether the main view is the Controls view (D291, D479), so the side
    /// panel need not draw the same controls again.
    pub fn controls_in_main(&self) -> bool {
        self.panes.shown_in(crate::workspace::Dock::Main) == Some(Pane::Controls)
    }

    /// Puts `path` first among the recent playlists (D481), once, keeping
    /// at most [`RECENT_PLAYLISTS`].
    pub fn remember_playlist(&mut self, path: &str) {
        self.drop_recent(path);
        self.recent_playlists.insert(0, path.to_string());
        self.recent_playlists.truncate(RECENT_PLAYLISTS);
    }

    /// Drops `path`, which did not load, from the recent playlists if it is
    /// gone: its folder is there and it is not. A drive that is not plugged
    /// in and a typo made in Notepad both pass, and the list is the way back
    /// (D1293).
    pub fn forget_playlist(&mut self, path: &str) {
        let file = std::path::Path::new(path);
        let gone = matches!(file.try_exists(), Ok(false))
            && file.parent().is_some_and(std::path::Path::is_dir);
        if gone {
            self.drop_recent(path);
        }
    }

    /// Takes `path` off the list, also where an older Strobe saved it
    /// relative.
    fn drop_recent(&mut self, path: &str) {
        let whole = crate::trusted::whole_path(path);
        self.recent_playlists
            .retain(|known| crate::trusted::whole_path(known) != whole);
    }

    /// Whether the inspector group `name` is collapsed. A scene's sections
    /// are keyed by the scene and the section's title (D820).
    pub fn is_collapsed(&self, name: &str) -> bool {
        self.collapsed_groups.iter().any(|group| group == name)
    }

    /// Collapses or expands the inspector group `name`.
    pub fn set_collapsed(&mut self, name: &str, collapsed: bool) {
        let at = self.collapsed_groups.iter().position(|group| group == name);
        match (collapsed, at) {
            (true, None) => {
                // Each scene keeps its own (D820), so the list would grow
                // with the library: past the cap the oldest scene's key
                // goes, never a window-wide one such as "Output (meta)".
                const KEPT: usize = 512;
                if self.collapsed_groups.len() >= KEPT
                    && let Some(oldest) = self
                        .collapsed_groups
                        .iter()
                        .position(|group| group.contains(super::control_layout::KEY_SEPARATOR))
                {
                    self.collapsed_groups.remove(oldest);
                }
                self.collapsed_groups.push(name.to_string());
            }
            (false, Some(at)) => {
                self.collapsed_groups.remove(at);
            }
            (true, Some(_)) | (false, None) => {}
        }
    }

    fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.panes.hash_into(&mut hasher);
        self.browser.query.hash(&mut hasher);
        self.browser.filter.key().hash(&mut hasher);
        self.browser.favourites.hash(&mut hasher);
        self.browser.cards.key().hash(&mut hasher);
        self.browser.sort.key().hash(&mut hasher);
        self.browser.descending.hash(&mut hasher);
        self.side_tab.key().hash(&mut hasher);
        self.collapsed_groups.hash(&mut hasher);
        self.theme_id.hash(&mut hasher);
        self.custom_title_bar.hash(&mut hasher);
        self.hand_load_asks.hash(&mut hasher);
        self.carry_over_offered.hash(&mut hasher);
        self.reduced_motion.hash(&mut hasher);
        self.density.key().hash(&mut hasher);
        self.interface_size.hash(&mut hasher);
        self.manual_change.key().hash(&mut hasher);
        self.deck_mode.key().hash(&mut hasher);
        self.manual_seconds.to_bits().hash(&mut hasher);
        self.blackout_seconds.to_bits().hash(&mut hasher);
        self.last_scene.hash(&mut hasher);
        self.recent_playlists.hash(&mut hasher);
        self.scene_folders.folders.hash(&mut hasher);
        self.drop_folder.folder.hash(&mut hasher);
        self.drop_folder.enabled.hash(&mut hasher);
        self.synesthesia.show.hash(&mut hasher);
        self.prerender.enabled.hash(&mut hasher);
        self.import_half_precision.hash(&mut hasher);
        self.import_listen.hash(&mut hasher);
        self.output.render_scale.to_bits().hash(&mut hasher);
        self.output.adaptive.hash(&mut hasher);
        self.output.monitor.hash(&mut hasher);
        hash_shown(&self.output.on_top, &mut hasher);
        self.lan.hash(&mut hasher);
        self.llm.pref.hash(&mut hasher);
        self.sharing.saved.hash(&mut hasher);
        self.vr.saved.hash_into(&mut hasher);
        hash_shown(&self.audio, &mut hasher);
        hash_shown(&self.interface, &mut hasher);
        hash_shown(&self.theme_tweaks, &mut hasher);
        self.remote.trust_file.hash(&mut hasher);
        self.remote.use_trust.hash(&mut hasher);
        self.remote.host.hash(&mut hasher);
        self.remote.controller_id.hash(&mut hasher);
        for (name, layout) in &self.layouts {
            name.hash(&mut hasher);
            layout.order.hash(&mut hasher);
            for (key, pane) in &layout.panes {
                key.hash(&mut hasher);
                pane.open.hash(&mut hasher);
                pane.width.to_bits().hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// Called once per control-window frame: notices a change and, when it
    /// has settled, queues a save. Cheap when nothing changed.
    pub fn tick(&mut self, now: Instant) {
        let fingerprint = self.fingerprint();
        let changed = fingerprint != self.last_fingerprint;
        self.last_fingerprint = fingerprint;
        if self.debounce.note(changed, now) {
            self.save_now();
        }
    }

    /// Queues the preferences to be written now, changed or not.
    pub fn save_now(&mut self) {
        if self.saver.is_none() {
            return;
        }
        let text = self.saved_text();
        match (&self.saver, text) {
            (Some(saver), Ok(text)) => saver.save(text),
            (None, _) => {}
            (Some(_), Err(error)) => log::warn!("{error}"),
        }
    }

    /// What a save writes: this state, but for what only the command line
    /// changed (D1260).
    fn saved_text(&mut self) -> Result<String, String> {
        let mut table = self.to_prefs().to_table()?;
        if let Some(run) = &mut self.run_only {
            run.withhold(&mut table);
        }
        crate::prefs::table_text(&table)
    }

    /// Writes any change not written yet and stops the writer, waiting
    /// briefly for it. Called at shutdown. The last frame's actions are
    /// carried out after its [`Self::tick`], so the state is looked at once
    /// more: a setting changed just before Strobe closes is kept (D1264).
    pub fn finish(mut self) {
        if self.debounce.pending() || self.fingerprint() != self.last_fingerprint {
            self.save_now();
        }
        if let Some(saver) = self.saver.take() {
            saver.finish(Duration::from_secs(2));
        }
    }
}

/// Feeds all of `value` to `hasher` as its debug text, without building the
/// text: a field added to it later is noticed with nothing to remember here
/// (D1268).
fn hash_shown(value: &impl std::fmt::Debug, hasher: &mut impl Hasher) {
    struct Into<'a, H>(&'a mut H);
    impl<H: Hasher> std::fmt::Write for Into<'_, H> {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.write(text.as_bytes());
            Ok(())
        }
    }
    // Writing to a hasher cannot fail.
    let _ = std::fmt::Write::write_fmt(&mut Into(hasher), format_args!("{value:?}"));
}

/// Whether `STROBE_REDUCED_MOTION` asks for reduced motion.
fn env_wants_reduced_motion() -> bool {
    std::env::var("STROBE_REDUCED_MOTION").is_ok_and(|v| !v.is_empty() && v != "0")
}

#[cfg(test)]
pub(in crate::ui) mod tests {
    use super::*;
    use crate::library::Entry;
    use anyhow::Result;
    use std::path::PathBuf;

    #[test]
    fn ctrl_and_shift_clicks_pick_scenes_together() {
        let visible = [5, 3, 8, 1];
        let mut browser = BrowserState {
            selected: Some(3),
            ..BrowserState::default()
        };
        browser.pending_pick = Some((1, true));
        browser.apply_pick(&visible);
        assert_eq!(browser.picked, [3, 8, 1], "Shift takes the range as drawn");
        browser.pending_pick = Some((8, false));
        browser.apply_pick(&visible);
        assert_eq!(browser.picked, [3, 1], "Ctrl drops one");
        browser.pending_pick = Some((5, false));
        browser.apply_pick(&visible);
        assert_eq!(browser.picked, [3, 1, 5], "and adds one");
        let mut single = BrowserState {
            selected: Some(3),
            ..BrowserState::default()
        };
        single.pending_pick = Some((8, false));
        single.apply_pick(&visible);
        assert_eq!(single.picked, [3, 8], "Ctrl from the selection makes two");
        single.pending_pick = Some((8, false));
        single.apply_pick(&visible);
        assert!(single.picked.is_empty(), "one is no multi-selection");
    }

    fn library(names: &[&str]) -> Library {
        Library {
            dir: PathBuf::from("scenes"),
            folders: Vec::new(),
            entries: names
                .iter()
                .map(|n| Entry::new((*n).to_string(), PathBuf::from(n)))
                .collect(),
        }
    }

    /// Every saved setting at a value that is not its default. The literals
    /// name every field and take nothing from `Default`, so a new setting
    /// does not compile until it has a value here, and then
    /// [`every_saved_setting_is_noticed_kept_and_read_back`] checks it
    /// (D1268).
    pub(in crate::ui) fn nothing_default() -> Result<Prefs> {
        use crate::prefs;
        let sender = crate::senders::SenderPref {
            id: 3,
            enabled: false,
            kind: SenderKind::Ndi,
            name: "Wall".to_string(),
            source: SenderSource::Clean,
            ndi_groups: "stage".to_string(),
            ndi_fps: 30,
            sound: true,
        };
        let mut panes = Panes::default();
        panes.open(Pane::Settings);
        panes.set_width(Pane::Inspector, 411.0);
        let layout = prefs::Layout::capture(&panes);
        Ok(Prefs {
            version: Prefs::default().version,
            theme: "void".to_string(),
            custom_title_bar: !prefs::default_custom_title_bar(),
            reduced_motion: Some(true),
            density: "compact".to_string(),
            interface_size: 120,
            hand_load_asks: false,
            carry_over_offered: "C:/old".to_string(),
            panes: layout.panes.clone(),
            order: layout.order.clone(),
            browser: BrowserPref {
                query: "tunnel".to_string(),
                filter: "failed".to_string(),
                favourites: vec!["a".to_string()],
                cards: "large".to_string(),
                sort: SortKey::ALL
                    .into_iter()
                    .find(|sort| *sort != SortKey::default())
                    .map(|sort| sort.key().to_string())
                    .unwrap_or_default(),
                descending: true,
            },
            collapsed_groups: vec!["Colour".to_string()],
            last_scene: "05-domain-warp".to_string(),
            recent_playlists: vec!["shows/a.toml".to_string()],
            layouts: std::iter::once(("Show".to_string(), layout)).collect(),
            scene_folders: prefs::SceneFoldersPref {
                folders: vec!["D:/friends".to_string()],
            },
            drop_folder: prefs::DropFolderPref {
                folder: "D:/Downloads".to_string(),
                enabled: true,
            },
            side_tab: "playlist".to_string(),
            // Read from an older file only, and never written.
            library_page: String::new(),
            synesthesia: prefs::SynesthesiaPref { show: false },
            prerender: prefs::PrerenderPref { enabled: false },
            import: prefs::ImportPref {
                half_precision: true,
                listen: true,
            },
            output: prefs::OutputPref {
                render_scale: 0.5,
                adaptive: false,
                monitor: Some(crate::output_monitor::Identity {
                    name: Some("DISPLAY2".to_string()),
                    position: [1920, 10],
                    size: [1280, 720],
                }),
                on_top: prefs::OnTop::Controls,
            },
            sharing: prefs::SharingPref {
                senders: vec![sender],
                size: Some([1280, 720]),
            },
            llm: prefs::LlmPref {
                provider: "custom".to_string(),
                model: "a-model".to_string(),
                base_url: "https://llm.example/v1".to_string(),
                max_tokens: Some(4096),
            },
            vr: prefs::VrPref {
                mode: prefs::VrChoice::Dome,
                scale: 1.25,
                distance: Some(4.0),
                arc: Some(100.0),
                tilt: Some(20.0),
                lift: Some(1.0),
            },
            fades: prefs::FadePref {
                manual: "crossfade".to_string(),
                manual_seconds: 2.5,
                blackout_seconds: 1.5,
                staged: "multiply".to_string(),
            },
            interface: prefs::InterfacePref {
                sidebar_labels: false,
                sidebar_reveal: false,
                help_bar: false,
                tooltips: prefs::Tooltips::Slow,
                clock: prefs::Clock::Hours12,
                start_view: prefs::StartView::Last,
                start_maximised: false,
            },
            theme_tweaks: std::iter::once((
                "graphite".to_string(),
                crate::theme_tweak::ThemeTweak {
                    accent: Some("#ff6ec7".to_string()),
                    tint: 0.5,
                    brightness: -0.25,
                    contrast: 0.75,
                    corners: Some(crate::palette::Corners::Round),
                },
            ))
            .collect(),
            audio: prefs::AudioPref {
                tempo_source: "midi-clock".to_string(),
                manual_bpm: 128.0,
                round_taps: true,
                tempo_reading: "slower".to_string(),
                device: "mic".to_string(),
                reactivity: 1.5,
                speed: 0.5,
                room_noise: "heard".to_string(),
                bands: [0.5, 1.5, 0.75, 1.25],
                rise: 0.2,
                fall: 0.6,
                hit_fade: 0.4,
                contrast: 0.25,
                window: [300.0, 900.0],
                drops: "high".to_string(),
                songs: "low".to_string(),
                devices: std::iter::once((
                    "mic".to_string(),
                    prefs::DevicePref {
                        channels: "1".to_string(),
                        delay_ms: 40,
                    },
                ))
                .collect(),
            },
            remote: prefs::RemotePref {
                trust_file: "C:/venue.trust".to_string(),
                use_trust: true,
                host: "192.168.1.60".to_string(),
                controller_id: "laptop-1a2b3c4d".to_string(),
            },
            lan: prefs::LanPref {
                address: "192.168.1.7".to_string(),
                port: Some(4_790),
            },
            unknown: toml::Table::new(),
        })
    }

    /// Each setting in `table`, as the path to it, and its value. What is
    /// one choice in several keys (the panes and their order, a layout, a
    /// device) is one setting.
    fn settings(table: &toml::Table) -> Vec<(Vec<String>, toml::Value)> {
        const WHOLE: [&str; 4] = ["panes", "layouts", "devices", "monitor"];
        let mut found = Vec::new();
        for (key, value) in table {
            match value {
                toml::Value::Table(inner) if !WHOLE.contains(&key.as_str()) => {
                    for (mut path, value) in settings(inner) {
                        path.insert(0, key.clone());
                        found.push((path, value));
                    }
                }
                toml::Value::Table(_)
                | toml::Value::Array(_)
                | toml::Value::String(_)
                | toml::Value::Integer(_)
                | toml::Value::Float(_)
                | toml::Value::Boolean(_)
                | toml::Value::Datetime(_) => {
                    found.push((vec![key.clone()], value.clone()));
                }
            }
        }
        found
    }

    /// Any setting the preferences file holds, changed from its default, must
    /// be noticed (or it is never written), written, and there in the state
    /// the next start makes. This is the net for the whole class of "it was
    /// back at its default after a restart" (D1268).
    #[test]
    fn every_saved_setting_is_noticed_kept_and_read_back() -> Result<()> {
        let table = |prefs: &Prefs| prefs.to_table().map_err(anyhow::Error::msg);
        let state = |prefs: &Prefs| UiState::from_prefs_forcing(prefs, false, false);
        let all = nothing_default()?;
        let (full, plain) = (table(&all)?, table(&Prefs::default())?);
        assert_eq!(
            table(&state(&all).to_prefs())?,
            full,
            "every setting read into the state is written back"
        );
        let untouched = state(&Prefs::default()).fingerprint();
        let at = |table: &toml::Table, path: &[String]| {
            let mut value = Some(toml::Value::Table(table.clone()));
            for key in path {
                value = value.and_then(|value| value.get(key).cloned());
            }
            value
        };
        for (path, value) in settings(&full) {
            // The version is not a setting, and the order says which of the
            // open panes is on top: nothing without them.
            if path == ["version"] || path == ["order"] {
                continue;
            }
            let name = path.join(".");
            assert_ne!(
                at(&plain, &path).as_ref(),
                Some(&value),
                "{name} needs a value here that is not its default"
            );
            let mut one = value.clone();
            for key in path.iter().rev() {
                let mut around = toml::Table::new();
                around.insert(key.clone(), one);
                one = toml::Value::Table(around);
            }
            let prefs = Prefs::from_text(&toml::to_string(&one)?).map_err(anyhow::Error::msg)?;
            let state = state(&prefs);
            assert_eq!(
                at(&table(&state.to_prefs())?, &path),
                Some(value),
                "{name} alone is kept"
            );
            assert_ne!(
                state.fingerprint(),
                untouched,
                "a change of {name} is noticed, or it would never be saved"
            );
        }
        Ok(())
    }

    /// A folder of its own for a test's settings file.
    fn folder(tag: &str) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("strobe-state-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn what_the_command_line_sets_is_not_saved_until_a_person_changes_it() -> Result<()> {
        let dir = folder("flags")?;
        let file = dir.join("ui.toml");
        let mut state = UiState::load_from(file.clone());
        let saved = state.to_prefs();
        state.for_this_run(|state| {
            state.set_theme("high-contrast");
            state.set_density(super::super::theme::Density::Compact);
            state.custom_title_bar = !state.custom_title_bar;
            state.output.render_scale = 0.5;
            state.output.adaptive = false;
            state.browser.query = "warp".to_string();
            state.deck_mode = crate::deck::DeckMode::Add;
            state.panes.close_all();
        });
        assert_eq!(state.theme_id(), "high-contrast", "in effect");
        state.hand_load_asks = false;
        state.finish();
        let (after, _) = Prefs::load(&file);
        assert_eq!(
            after,
            Prefs {
                hand_load_asks: false,
                ..saved.clone()
            },
            "a run with flags saves what the person changed and no flag (D1260)"
        );

        let mut state = UiState::load_from(file.clone());
        state.for_this_run(|state| {
            state.output.render_scale = 0.5;
            state.output.adaptive = false;
            state.audio.speed = 0.5;
            state.audio.reactivity = 0.5;
        });
        state.output.render_scale = 0.75;
        state.audio.reactivity = 1.5;
        state.finish();
        let (after, _) = Prefs::load(&file);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            (after.output.render_scale, after.output.adaptive),
            (0.75, true),
            "a flag's setting the person then changed is theirs; the other is not"
        );
        assert_eq!(
            (after.audio.reactivity, after.audio.speed),
            (1.5, 1.0),
            "the audio page's too"
        );
        Ok(())
    }

    #[test]
    fn a_setting_changed_in_the_last_frame_is_kept() -> Result<()> {
        let dir = folder("last-frame")?;
        let file = dir.join("ui.toml");
        let mut state = UiState::load_from(file.clone());
        state.tick(Instant::now());
        // An action is carried out after the frame's tick; then Strobe closes.
        state.prerender.enabled = false;
        state.finish();
        let (prefs, _) = Prefs::load(&file);
        std::fs::remove_dir_all(&dir)?;
        assert!(!prefs.prerender.enabled, "saved though no tick saw it");
        Ok(())
    }

    #[test]
    fn a_new_graphics_context_keeps_the_interface_size_and_the_density() {
        let mut state = UiState::ephemeral();
        state.set_interface_size(130);
        let zoomed = |state: &mut UiState, ctx: &egui::Context| {
            for _ in 0..3 {
                let _ = crate::ui::testing::run(
                    ctx,
                    crate::ui::testing::input(egui::Vec2::new(200.0, 100.0), Vec::new()),
                    |_| {},
                );
                state.sync_zoom(ctx);
            }
            ctx.zoom_factor()
        };
        assert!(
            (zoomed(&mut state, &egui::Context::default()) - 1.3).abs() < 0.001,
            "the first window"
        );
        let _ = state.take_theme_change();
        // Recovery makes a new window with a new egui context, at 100%.
        state.context_changed();
        let factor = zoomed(&mut state, &egui::Context::default());
        assert_eq!(state.interface_size(), 130, "the size is not read back");
        assert!((factor - 1.3).abs() < 0.001, "and is in effect: {factor}");
        assert!(state.take_theme_change(), "the style is derived again");
    }

    #[test]
    fn a_newer_builds_preferences_survive_this_builds_save() -> anyhow::Result<()> {
        let prefs = Prefs::from_text("theme = \"void\"\nhologram = 3\n[sharing]\nlaser = true\n")
            .map_err(anyhow::Error::msg)?;
        let state = UiState::from_prefs_forcing(&prefs, false, false);
        let saved = state.to_prefs().to_text().map_err(anyhow::Error::msg)?;
        assert!(
            saved.contains("hologram = 3") && saved.contains("laser = true"),
            "the keys this build does not know are written back: {saved}"
        );
        Ok(())
    }

    #[test]
    fn a_settings_change_keeps_a_sender_a_flag_turned_on() -> Result<()> {
        let mut sharing = SharingUi::from_saved(crate::prefs::SharingPref::default());
        // `--spout Mix`: a sender for this run, never saved (D573, D1077).
        sharing.flag_sender(SenderKind::Spout, SenderSource::Show, "Mix");
        sharing.choose(SharingEdit::Add(SenderKind::Ndi, SenderSource::Clean))?;
        assert_eq!(sharing.live.senders.len(), 2, "the flag's sender stays");
        assert_eq!(
            sharing.live.senders.first().map(|s| s.name.as_str()),
            Some("Mix"),
            "under the flag's name"
        );
        assert_eq!(
            sharing.saved.senders.len(),
            1,
            "only the added one is saved"
        );
        let added = sharing
            .saved
            .senders
            .first()
            .ok_or_else(|| anyhow::anyhow!("none"))?;
        assert!(
            added.kind == SenderKind::Ndi && added.id != 0,
            "it has its own number, not the flag's: {added:?}"
        );
        sharing.choose(SharingEdit::NdiFps(added.id, 30))?;
        assert_eq!(
            sharing.saved.senders.first().map(|s| s.ndi_fps),
            Some(30),
            "an edit of a saved sender is saved"
        );
        sharing.choose(SharingEdit::Name(0, "Booth".to_owned()))?;
        assert_eq!(
            sharing.live.senders.first().map(|s| s.name.as_str()),
            Some("Booth"),
            "a flag's sender can be renamed for this run"
        );
        assert_eq!(sharing.saved.senders.len(), 1, "and is still not saved");
        Ok(())
    }

    #[test]
    fn the_sound_switch_is_an_edit_that_is_live_and_saved_and_starts_off() -> Result<()> {
        let mut sharing = SharingUi::from_saved(crate::prefs::SharingPref::default());
        sharing.choose(SharingEdit::Add(SenderKind::Ndi, SenderSource::Show))?;
        assert!(
            sharing.live.senders.iter().all(|s| !s.sound),
            "a new NDI sender does not carry the sound"
        );
        sharing.choose(SharingEdit::Sound(0, true))?;
        assert!(
            sharing.live.senders.iter().all(|s| s.sound)
                && sharing.saved.senders.iter().all(|s| s.sound),
            "on in what is shared and in what is saved"
        );
        sharing.choose(SharingEdit::Sound(0, false))?;
        assert!(
            sharing.saved.senders.iter().all(|s| !s.sound),
            "and off again"
        );
        assert!(
            sharing.choose(SharingEdit::Sound(9, true)).is_err(),
            "a sender that is gone is refused"
        );
        Ok(())
    }

    #[test]
    fn a_refused_edit_changes_nothing_and_says_why() -> Result<()> {
        let mut sharing = SharingUi::from_saved(crate::prefs::SharingPref::default());
        sharing.choose(SharingEdit::Add(SenderKind::Spout, SenderSource::Show))?;
        sharing.choose(SharingEdit::Add(SenderKind::Spout, SenderSource::Clean))?;
        let before = sharing.clone();
        let refused = sharing.choose(SharingEdit::Name(1, "strobe".to_owned()));
        assert!(refused.is_err(), "a name another Spout sender has");
        assert_eq!(sharing.live, before.live, "the list is as it was");
        assert!(
            sharing
                .refusal
                .as_ref()
                .is_some_and(|(id, why)| *id == Some(1) && why.contains("already called")),
            "the row says why: {:?}",
            sharing.refusal
        );
        sharing.choose(SharingEdit::Name(1, "Other".to_owned()))?;
        assert!(sharing.refusal.is_none(), "the next good edit clears it");
        for _ in 0..MAX_SENDERS {
            let _ = sharing.choose(SharingEdit::Add(SenderKind::Ndi, SenderSource::Show));
        }
        assert_eq!(
            sharing.live.senders.len(),
            MAX_SENDERS,
            "stopped at the limit"
        );
        assert!(
            sharing
                .refusal
                .as_ref()
                .is_some_and(|(id, why)| id.is_none() && why.contains("Remove one")),
            "the list says it is full: {:?}",
            sharing.refusal
        );
        Ok(())
    }

    #[test]
    fn recent_playlists_are_newest_first_once_each_and_bounded() {
        let mut state = UiState::ephemeral();
        for n in 0..RECENT_PLAYLISTS + 2 {
            state.remember_playlist(&format!("shows/{n}.toml"));
        }
        state.remember_playlist("shows/3.toml");
        assert_eq!(
            state.recent_playlists.len(),
            RECENT_PLAYLISTS,
            "bounded: {:?}",
            state.recent_playlists
        );
        assert_eq!(
            state.recent_playlists.first().map(String::as_str),
            Some("shows/3.toml"),
            "opened again, it moves to the front"
        );
        assert_eq!(
            state
                .recent_playlists
                .iter()
                .filter(|path| *path == "shows/3.toml")
                .count(),
            1,
            "once"
        );
        let back = UiState::from_prefs(&state.to_prefs());
        assert_eq!(back.recent_playlists, state.recent_playlists, "saved");
    }

    #[test]
    fn recent_playlists_forget_only_what_is_gone() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-recent {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let broken = dir.join("half typed.toml");
        std::fs::write(&broken, "name = ")?;
        let deleted = dir.join("deleted.toml");
        let unplugged = dir.join("usb stick").join("show.toml");
        let mut state = UiState::ephemeral();
        for path in [&broken, &deleted, &unplugged] {
            let path = path.display().to_string();
            state.remember_playlist(&path);
            state.forget_playlist(&path);
        }
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            state.recent_playlists,
            [
                unplugged.display().to_string(),
                broken.display().to_string()
            ],
            "a drive that is away and a typing error both pass; a deleted file does not"
        );
        Ok(())
    }

    #[test]
    fn the_visible_list_follows_the_query_and_only_recomputes_on_change() {
        let lib = library(&["aurora", "plasma", "tunnel"]);
        let health = vec![Health::Unknown; 3];
        let mut browser = BrowserState::default();
        assert_eq!(browser.visible(&lib, &health, 1), &[0, 1, 2], "all");
        browser.query = "AUR".to_string();
        assert_eq!(browser.visible(&lib, &health, 1), &[0], "filtered");
        // Poison the cache's output: an unchanged key must not recompute.
        browser.visible.clear();
        assert!(
            browser.visible(&lib, &health, 1).is_empty(),
            "unchanged inputs were recomputed"
        );
        assert_eq!(
            browser.visible(&lib, &health, 2),
            &[0],
            "new revision recomputes"
        );
    }

    #[test]
    fn the_health_filter_narrows_the_list() {
        let lib = library(&["a", "b", "c"]);
        let health = vec![
            Health::Ready,
            Health::Failed("boom".to_string()),
            Health::Unknown,
        ];
        let mut browser = BrowserState {
            filter: HealthFilter::Failed,
            ..BrowserState::default()
        };
        assert_eq!(browser.visible(&lib, &health, 1), &[1], "needs work");
    }

    #[test]
    fn a_star_filters_saves_and_is_noticed() {
        let lib = library(&["a", "b", "c"]);
        let health = vec![Health::Unknown; 3];
        let mut state = UiState::ephemeral();
        let start = Instant::now();
        state.tick(start);
        state.browser.toggle_favourite("c");
        state.browser.toggle_favourite("a");
        state.browser.filter = HealthFilter::Favourites;
        assert_eq!(
            state.browser.visible(&lib, &health, 1),
            &[0, 2],
            "only the starred, in library order"
        );
        state.browser.toggle_favourite("a");
        assert_eq!(
            state.browser.visible(&lib, &health, 1),
            &[2],
            "unstarring refilters without a library change"
        );
        state.tick(start + Duration::from_millis(33));
        assert!(state.debounce.pending(), "a star is saved");
        assert_eq!(
            state.to_prefs().browser.favourites,
            ["c"],
            "written to the preferences"
        );
    }

    #[test]
    fn the_scene_folders_are_saved_and_reread_but_the_add_field_is_not() {
        let mut state = UiState::ephemeral();
        let start = Instant::now();
        state.tick(start);
        state.scene_folders.draft = "half typed".to_string();
        state.tick(start + Duration::from_millis(33));
        assert!(
            !state.debounce.pending(),
            "typing in the field saves nothing"
        );
        state
            .scene_folders
            .folders
            .push("D:/VJ/friends".to_string());
        state.tick(start + Duration::from_millis(66));
        assert!(state.debounce.pending(), "an added folder is saved");
        let prefs = state.to_prefs();
        assert_eq!(
            prefs.scene_folders.folders.last().map(String::as_str),
            Some("D:/VJ/friends"),
            "written to the preferences"
        );
        let again = UiState::from_prefs(&prefs);
        assert_eq!(
            (
                again.scene_folders.folders.clone(),
                again.scene_folders.draft.as_str()
            ),
            (prefs.scene_folders.folders.clone(), ""),
            "read back with the field empty"
        );
    }

    #[test]
    fn the_drop_folder_is_saved_and_reread_but_its_field_is_not() {
        let mut state = UiState::ephemeral();
        let start = Instant::now();
        state.tick(start);
        state.drop_folder.draft = "half typed".to_string();
        state.tick(start + Duration::from_millis(33));
        assert!(
            !state.debounce.pending(),
            "typing in the field saves nothing"
        );
        state.drop_folder.folder = "D:/Downloads/shaders".to_string();
        state.drop_folder.enabled = true;
        state.tick(start + Duration::from_millis(66));
        assert!(state.debounce.pending(), "an accepted folder is saved");
        let again = UiState::from_prefs(&state.to_prefs());
        assert_eq!(
            (
                again.drop_folder.folder.as_str(),
                again.drop_folder.enabled,
                again.drop_folder.draft.as_str()
            ),
            ("D:/Downloads/shaders", true, "D:/Downloads/shaders"),
            "read back, with the field showing the saved folder"
        );
    }

    #[test]
    fn the_grid_sorts_by_the_key_and_reverses_and_recomputes_when_either_changes() {
        let mut lib = library(&["b-tunnel", "A-aurora", "c-grid"]);
        if let Some(entry) = lib.entries.get_mut(0) {
            entry.set_author("Zed");
        }
        if let Some(entry) = lib.entries.get_mut(2) {
            entry.set_author("Ada");
        }
        let health = vec![Health::Unknown; 3];
        let mut browser = BrowserState::default();
        assert_eq!(browser.visible(&lib, &health, 1), &[0, 1, 2], "scan order");
        browser.sort = SortKey::Name;
        assert_eq!(
            browser.visible(&lib, &health, 1),
            &[1, 0, 2],
            "by name, ignoring case"
        );
        browser.sort = SortKey::Author;
        assert_eq!(
            browser.visible(&lib, &health, 1),
            &[2, 0, 1],
            "by author, the unsigned last"
        );
        browser.descending = true;
        assert_eq!(browser.visible(&lib, &health, 1), &[1, 0, 2], "reversed");
        browser.descending = false;
        browser.sort = SortKey::Favourites;
        browser.toggle_favourite("c-grid");
        assert_eq!(
            browser.visible(&lib, &health, 1),
            &[2, 1, 0],
            "favourites first, then by name"
        );
    }

    #[test]
    fn the_prerender_switch_is_on_by_default_saved_and_reread_but_its_note_is_not() {
        let mut state = UiState::ephemeral();
        assert!(state.prerender.enabled, "on by default");
        let start = Instant::now();
        state.tick(start);
        state.prerender.note = "12 of 108 scenes prerendered".to_string();
        state.tick(start + Duration::from_millis(33));
        assert!(!state.debounce.pending(), "the note saves nothing");
        state.prerender.enabled = false;
        state.tick(start + Duration::from_millis(66));
        assert!(state.debounce.pending(), "the switch is saved");
        let prefs = state.to_prefs();
        assert!(!prefs.prerender.enabled, "written to the preferences");
        let again = UiState::from_prefs(&prefs);
        assert_eq!(
            (again.prerender.enabled, again.prerender.note.as_str()),
            (false, ""),
            "read back off, with no note"
        );
    }

    #[test]
    fn the_interface_size_is_clamped_saved_and_follows_the_zoom_keys() {
        let mut state = UiState::ephemeral();
        assert_eq!(state.interface_size(), 100, "100% by default");
        state.set_interface_size(400);
        assert_eq!(state.interface_size(), 150, "kept inside the range");
        state.set_interface_size(10);
        assert_eq!(state.interface_size(), 80, "at both ends");
        state.set_interface_size(125);
        let again = UiState::from_prefs(&state.to_prefs());
        assert_eq!(again.interface_size(), 125, "saved and read back");

        let ctx = egui::Context::default();
        let pass = |ctx: &egui::Context| {
            crate::ui::testing::run(
                ctx,
                crate::ui::testing::input(egui::vec2(100.0, 100.0), Vec::new()),
                |_| {},
            );
        };
        state.sync_zoom(&ctx);
        pass(&ctx);
        assert!(
            (ctx.zoom_factor() - 1.25).abs() < 0.001,
            "a size set here reaches egui: {}",
            ctx.zoom_factor()
        );
        // egui's own Ctrl+= steps the factor; the setting follows, in range.
        ctx.set_zoom_factor(1.6);
        pass(&ctx);
        state.sync_zoom(&ctx);
        pass(&ctx);
        assert_eq!(
            state.interface_size(),
            150,
            "a zoom past the end is clamped"
        );
        assert!(
            (ctx.zoom_factor() - 1.5).abs() < 0.001,
            "and egui is brought back inside it: {}",
            ctx.zoom_factor()
        );
        ctx.set_zoom_factor(1.1);
        pass(&ctx);
        state.sync_zoom(&ctx);
        assert_eq!(state.interface_size(), 110, "a key step is the setting");
    }

    #[test]
    fn the_synesthesia_switch_is_on_by_default_saved_and_reread_but_its_note_is_not() {
        let mut state = UiState::ephemeral();
        assert!(state.synesthesia.show, "on by default");
        let start = Instant::now();
        state.tick(start);
        state.synesthesia.note = "88 scenes from C:\\Program Files (x86)\\Synesthesia".to_string();
        state.tick(start + Duration::from_millis(33));
        assert!(!state.debounce.pending(), "the app's line saves nothing");
        state.synesthesia.show = false;
        state.tick(start + Duration::from_millis(66));
        assert!(state.debounce.pending(), "the switch is saved");
        let prefs = state.to_prefs();
        assert!(!prefs.synesthesia.show, "written to the preferences");
        let again = UiState::from_prefs(&prefs);
        assert_eq!(
            (again.synesthesia.show, again.synesthesia.note.as_str()),
            (false, ""),
            "read back off, with the line left for the app to fill"
        );
    }

    #[test]
    fn a_layout_is_saved_applied_and_written_to_the_preferences() {
        let mut state = UiState::ephemeral();
        state.panes.close_all();
        state.panes.open(Pane::Browser);
        state.panes.open(Pane::Inspector);
        assert!(!state.save_layout("  "), "a blank name is refused");
        assert!(state.save_layout("Prep"), "saved");
        state.panes.close_all();
        state.panes.open(Pane::Diagnostics);
        assert!(state.apply_layout("Prep"), "applied");
        assert!(
            state.panes.is_open(Pane::Browser) && state.panes.is_open(Pane::Inspector),
            "the saved panes are back"
        );
        assert!(!state.panes.is_open(Pane::Diagnostics), "and only those");
        assert_eq!(
            state.panes.open_order(),
            vec![Pane::Browser, Pane::Inspector],
            "in their order"
        );
        let prefs = state.to_prefs();
        assert!(prefs.layouts.contains_key("Prep"), "written to ui.toml");
        assert!(
            !state.apply_layout("Nope"),
            "an unknown name changes nothing"
        );
        state.delete_layout("Prep");
        assert!(state.layouts.is_empty(), "deleted");
    }

    #[test]
    fn a_new_state_has_nothing_to_save() {
        let mut state = UiState::ephemeral();
        let start = Instant::now();
        for frame in 0..60_u32 {
            state.tick(start + Duration::from_millis(33) * frame);
        }
        assert!(!state.debounce.pending(), "an idle UI scheduled a write");
    }

    #[test]
    fn opening_a_pane_is_noticed_and_settles() {
        let mut state = UiState::ephemeral();
        let start = Instant::now();
        state.tick(start);
        state.panes.open(Pane::Browser);
        state.tick(start + Duration::from_millis(33));
        assert!(state.debounce.pending(), "the change was not noticed");
        state.tick(start + Duration::from_millis(33) + crate::prefs::QUIET);
        assert!(!state.debounce.pending(), "and it was not flushed");
    }

    #[test]
    fn the_query_and_filter_survive_a_round_trip_through_prefs() {
        let mut state = UiState::ephemeral();
        state.browser.query = "tunnel".to_string();
        state.browser.filter = HealthFilter::Failed;
        state.set_collapsed("Motion", true);
        state.set_theme("graphite");
        state.set_density(crate::ui::theme::Density::Compact);
        state.browser.cards = crate::ui::browser::CardSize::Large;
        state.browser.sort = SortKey::Author;
        state.browser.descending = true;
        state.side_tab = crate::ui::side::SideTab::Presets;
        let back = UiState::from_prefs(&state.to_prefs());
        assert_eq!(
            (back.browser.sort, back.browser.descending),
            (SortKey::Author, true),
            "sort and direction"
        );
        assert_eq!(back.browser.query, "tunnel", "query");
        assert_eq!(back.browser.filter, HealthFilter::Failed, "filter");
        assert_eq!(
            back.browser.cards,
            crate::ui::browser::CardSize::Large,
            "card size"
        );
        assert_eq!(back.side_tab, crate::ui::side::SideTab::Presets, "side tab");
        assert!(back.is_collapsed("Motion"), "collapsed group");
        assert_eq!(back.theme_id(), "graphite", "theme");
        assert_eq!(
            back.density(),
            crate::ui::theme::Density::Compact,
            "density"
        );
        let mut prefs = state.to_prefs();
        prefs.density = "roomy".to_string();
        assert_eq!(
            UiState::from_prefs(&prefs).density(),
            crate::ui::theme::Density::Comfortable,
            "a density this build does not know falls back to the default"
        );
    }

    #[test]
    fn an_unreadable_file_is_kept_before_the_defaults_are_written_over_it() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-ui-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(crate::prefs::FILE);
        // A hand edit with one typo: the favourites and the layouts in it
        // are the operator's, and none of them can be read.
        let original = "[browser]\nfavourites = [\"05-domain-warp\", \"tunnel\"\n\
                        [layouts.show]\norder = [\"browser\"]\n";
        std::fs::write(&file, original)?;
        let mut state = UiState::load_from(file.clone());
        let start = Instant::now();
        state.tick(start);
        state.panes.open(Pane::Settings);
        state.tick(start + Duration::from_millis(33));
        state.finish();
        let mut kept = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if std::fs::read_to_string(&path).is_ok_and(|text| text == original) {
                kept.push(path);
            }
        }
        let written = std::fs::read_to_string(&file)?;
        std::fs::remove_dir_all(&dir)?;
        assert!(
            Prefs::from_text(&written)
                .is_ok_and(|prefs| prefs.panes.get("settings").is_some_and(|pane| pane.open)),
            "the new state was written: {written}"
        );
        assert!(
            !kept.is_empty(),
            "the unreadable file was written over and nothing kept it"
        );
        Ok(())
    }

    #[test]
    fn the_staged_decks_blend_mode_is_saved_and_an_unknown_one_is_mix() {
        use crate::deck::DeckMode;
        let mut state = UiState::from_prefs(&Prefs::default());
        assert_eq!(state.deck_mode, DeckMode::Mix, "the start is a crossfade");
        let before = state.fingerprint();
        state.deck_mode = DeckMode::Multiply;
        assert_ne!(state.fingerprint(), before, "a change is worth a save");
        let mut prefs = state.to_prefs();
        assert_eq!(
            UiState::from_prefs(&prefs).deck_mode,
            DeckMode::Multiply,
            "and it comes back"
        );
        prefs.fades.staged = "dissolve".to_string();
        assert_eq!(
            UiState::from_prefs(&prefs).deck_mode,
            DeckMode::Mix,
            "a word this version does not know"
        );
    }

    #[test]
    fn a_newer_strobes_file_keeps_its_version_and_keys_through_a_save() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-ui-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(crate::prefs::FILE);
        // What a later Strobe left before the operator went back to this one.
        std::fs::write(
            &file,
            "version = 9\ntheme = \"graphite\"\nhologram = 3\n[fades]\nmanual = \"crossfade\"\n[panes.holodeck]\nopen = true\nwidth = 321.0\n",
        )?;
        let mut state = UiState::load_from(file.clone());
        let start = Instant::now();
        state.tick(start);
        state.panes.open(Pane::Settings);
        state.tick(start + Duration::from_millis(33));
        state.finish();
        let written = std::fs::read_to_string(&file)?;
        std::fs::remove_dir_all(&dir)?;
        let table: toml::Table = toml::from_str(&written)?;
        assert_eq!(
            table.get("version").and_then(toml::Value::as_integer),
            Some(9),
            "the later Strobe's version is written back, not this build's: {written}"
        );
        assert_eq!(
            table.get("hologram").and_then(toml::Value::as_integer),
            Some(3),
            "with the key this build does not know: {written}"
        );
        assert!(
            written.contains("crossfade"),
            "and the settings it does know: {written}"
        );
        let holodeck = table
            .get("panes")
            .and_then(|panes| panes.get("holodeck"))
            .and_then(|pane| pane.get("width"))
            .and_then(toml::Value::as_float);
        assert_eq!(
            holodeck,
            Some(321.0),
            "and a pane this build does not have: {written}"
        );
        Ok(())
    }

    /// The app's own save, not only `Prefs::to_text`: v0.6.0's file is
    /// loaded as at start-up, something is changed so the file is written,
    /// and what is written holds every setting the file had (D1185).
    #[test]
    fn v0_6_0s_settings_survive_the_first_save_of_this_build() -> anyhow::Result<()> {
        let old = include_str!("../../tests/fixtures/v0.6.0/ui.toml");
        for (tag, text) in [
            ("plain", old.to_string()),
            ("mark", format!("\u{feff}{old}")),
        ] {
            let dir =
                std::env::temp_dir().join(format!("strobe-ui-v060-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            let file = dir.join(crate::prefs::FILE);
            std::fs::write(&file, &text)?;
            let mut state = UiState::load_from(file.clone());
            let start = Instant::now();
            state.tick(start);
            state.panes.open(Pane::Settings);
            state.tick(start + Duration::from_millis(33));
            state.finish();
            let written = std::fs::read_to_string(&file)?;
            let kept = !dir.join(format!("{}.bak", crate::prefs::FILE)).exists();
            std::fs::remove_dir_all(&dir)?;
            assert!(kept, "{tag}: nothing was refused, so no .bak was made");
            let (mut now, dropped) = Prefs::parse(&written).map_err(anyhow::Error::msg)?;
            let (was, _) = Prefs::parse(old).map_err(anyhow::Error::msg)?;
            assert!(dropped.is_empty(), "{tag}: {dropped:?}");
            assert!(
                now.panes.get("settings").is_some_and(|pane| pane.open),
                "{tag}: the file was written after the change"
            );
            // The one thing this test changed.
            now.panes.clone_from(&was.panes);
            now.order.clone_from(&was.order);
            assert_eq!(now, was, "{tag}: every other setting is as v0.6.0 left it");
        }
        Ok(())
    }

    /// Every file in `dir` whose text is `text`.
    fn holding(dir: &std::path::Path, text: &str) -> anyhow::Result<Vec<std::path::PathBuf>> {
        let mut kept = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if std::fs::read_to_string(&path).is_ok_and(|held| held == text) {
                kept.push(path);
            }
        }
        Ok(kept)
    }

    #[test]
    fn a_second_unreadable_file_is_kept_beside_the_first_ones_backup() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-ui-bad2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(crate::prefs::FILE);
        // The backup from trouble months ago, and since then a whole new
        // set of favourites that a second typo has made unreadable.
        let first = "[browser]\nfavourites = [\"old\"\n";
        let second = "[browser]\nfavourites = [\"tunnel\", \"warp\"\n";
        std::fs::write(dir.join(format!("{}.bak", crate::prefs::FILE)), first)?;
        std::fs::write(&file, second)?;
        let mut state = UiState::load_from(file.clone());
        let start = Instant::now();
        state.tick(start);
        state.panes.open(Pane::Settings);
        state.tick(start + Duration::from_millis(33));
        state.finish();
        let kept_first = holding(&dir, first)?;
        let kept_second = holding(&dir, second)?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(kept_first.len(), 1, "the first backup is left as it was");
        assert!(
            !kept_second.is_empty(),
            "the second unreadable file was written over and nothing kept it"
        );
        Ok(())
    }

    #[test]
    fn a_file_that_cannot_be_copied_is_not_written_over() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-ui-locked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        // Something that exists and cannot be read, as a file another
        // program holds open on Windows: a folder in its place here.
        let file = dir.join(crate::prefs::FILE);
        std::fs::create_dir_all(&file)?;
        let state = UiState::load_from(file);
        let saving = state.saver.is_some();
        state.finish();
        std::fs::remove_dir_all(&dir)?;
        assert!(
            !saving,
            "a file that could not be kept must not be written over this run"
        );
        Ok(())
    }

    #[test]
    fn reduced_motion_forced_by_the_environment_is_not_saved_as_the_operators_choice() {
        let state = UiState::from_prefs_forcing(&Prefs::default(), true, false);
        assert_eq!(
            state.to_prefs().reduced_motion,
            None,
            "STROBE_REDUCED_MOTION is for this run; the file keeps the operator's own switch"
        );
        let prefs = Prefs {
            reduced_motion: Some(true),
            ..Prefs::default()
        };
        let state = UiState::from_prefs_forcing(&prefs, false, false);
        assert_eq!(
            state.to_prefs().reduced_motion,
            Some(true),
            "the operator's own choice is kept"
        );
        assert!(state.reduced_motion(), "and shown");
    }

    #[test]
    fn reduced_motion_follows_the_system_until_the_operator_chooses() {
        let mut state = UiState::from_prefs_forcing(&Prefs::default(), false, true);
        assert!(
            state.reduced_motion() && state.reduced_motion_follows_system(),
            "a system that asks for less motion turns the switch on by default"
        );
        assert_eq!(
            state.to_prefs().reduced_motion,
            None,
            "following the system is not saved as a choice"
        );
        state.set_reduced_motion(false);
        assert!(
            !state.reduced_motion() && !state.reduced_motion_follows_system(),
            "the operator's choice wins over the system's"
        );
        assert_eq!(state.to_prefs().reduced_motion, Some(false), "and is saved");
        assert!(state.take_theme_change(), "the style is derived again");
        let prefs = Prefs {
            reduced_motion: Some(false),
            ..Prefs::default()
        };
        let state = UiState::from_prefs_forcing(&prefs, false, true);
        assert!(
            !state.reduced_motion(),
            "a saved choice still wins at the next start"
        );
    }

    #[test]
    fn the_cap_drops_the_oldest_scene_key_and_never_the_output_key() {
        let mut state = UiState::ephemeral();
        state.set_collapsed("Output (meta)", true);
        let key = |n: usize| format!("scene-{n}\u{1f}Sliders");
        for n in 0..600 {
            state.set_collapsed(&key(n), true);
        }
        assert!(
            state.is_collapsed("Output (meta)"),
            "the window-wide key is kept"
        );
        assert!(state.collapsed_groups.len() <= 512, "capped");
        assert!(!state.is_collapsed(&key(0)), "the oldest scene key went");
        assert!(state.is_collapsed(&key(599)), "the newest is kept");
    }

    #[test]
    fn collapsing_twice_does_not_duplicate() {
        let mut state = UiState::ephemeral();
        state.set_collapsed("A", true);
        state.set_collapsed("A", true);
        assert_eq!(state.collapsed_groups.len(), 1, "one entry");
        state.set_collapsed("A", false);
        assert!(state.collapsed_groups.is_empty(), "removed");
    }

    #[test]
    fn the_random_stream_stays_in_range_and_moves() {
        let mut state = UiState::ephemeral();
        let values: Vec<f32> = (0..200).map(|_| state.random_unit()).collect();
        assert!(
            values.iter().all(|v| (0.0..1.0).contains(v)),
            "out of range: {values:?}"
        );
        let first = values.first().copied().unwrap_or(0.0);
        assert!(values.iter().any(|v| (*v - first).abs() > 0.01), "stuck");
    }

    #[test]
    fn unknown_pane_names_are_reported_and_known_ones_open() {
        let mut state = UiState::ephemeral();
        let unknown = state.open_named(&["browser".to_string(), "nope".to_string()]);
        assert_eq!(unknown, vec!["nope".to_string()], "unknown reported");
        assert!(state.panes.is_open(Pane::Browser), "known opened");
    }
}
