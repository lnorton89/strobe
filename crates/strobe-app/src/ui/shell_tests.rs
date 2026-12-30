// ============================================================================
// Module:       strobe_app::ui::shell_tests
// Description:  The whole shell drawn headless at the sizes the plan names and
//               in every state the audit lists. Test code only.
//
// Dependencies: egui (headless context); super::{shell, model, state},
//               crate::{library, console, stats, script}; strobe-gfx,
//               egui_glow and image for the opt-in screenshots
// ============================================================================

//! The shell, end to end, with no GPU.
//!
//! egui lays out and tessellates without a window, so the states STATUS_AUDIT
//! P1 lists (empty and loading, failure, missing audio, script fault, output
//! hidden, a narrow window) are drawn here at 1920x1080, 1440x900, 1366x768,
//! 1280x720, 900x600 and 640x480, and at the logical sizes the T480's small
//! windows have at 150% (U-09), and each must fit its window: the root
//! UI's used rectangle may not exceed the screen. That is the "no horizontal
//! scrolling" acceptance criterion (UI_IMPLEMENTATION_PLAN section 23) as an
//! assertion rather than a screenshot. Two more say what T480 Task 35 saw go
//! wrong cannot: nothing is painted over BLACKOUT, and no text is drawn over
//! other text unless an opaque pane covers the first.
//!
//! The screenshots in `docs/images/perform/` are the other half: they show
//! it looks right. `STROBE_UI_SHOTS=<dir> cargo test -p strobe-app --lib
//! screenshots_when_asked` paints every state at every size on a headless
//! GL context into that folder, for looking without a window.

use super::shell::{ShellState, show};
use super::{
    Action, AudioPanel, CueTransport, EditorPanel, FailurePanel, GeneratePanel, ImportPanel,
    LanPanel, ListenerPanel, MapUi, Model, NoticePanel, Offer, PerfPanel, PlaylistPanel,
    PlaylistUi, Preview, RemotePanel, ScenePreview, TransportPanel, UiState,
};
use crate::console::Console;
use crate::import::Status;
use crate::library::{Entry, Health, Library};
use crate::remote::{Overrides, Remote};
use crate::script::ScriptState;
use crate::stats::FrameStats;
use crate::ui::widgets::Tone;
use crate::workspace::Pane;
use anyhow::Result;
use egui::{Rect, Vec2};
use std::path::PathBuf;
use strobe_audio::capture::DeviceChoice;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

mod assistant;

/// The sizes UI_DESIGN section 22 and the plan name, plus two small ones.
const SIZES: [(f32, f32); 6] = [
    (1920.0, 1080.0),
    (1440.0, 900.0),
    (1366.0, 768.0),
    (1280.0, 720.0),
    (900.0, 600.0),
    (640.0, 480.0),
];

/// Windows the T480 measured (U-09, Task 35) in logical points: at its 150%
/// scale, 1024x640, 800x600, 640x480 and a 480x800 portrait window.
const SMALL_SIZES: [(f32, f32); 4] = [
    (683.0, 427.0),
    (533.0, 400.0),
    (427.0, 320.0),
    (320.0, 533.0),
];

/// The logical sizes of 1920x1080, 1366x768 and 1280x720 windows at an
/// interface size of 125% and 150% (U-25): the zoom divides the window's
/// points, so the layout sees these.
const ZOOMED_SIZES: [(f32, f32); 6] = [
    (1536.0, 864.0),
    (1093.0, 614.0),
    (1280.0, 720.0),
    (911.0, 512.0),
    (1024.0, 576.0),
    (853.0, 480.0),
];

/// One state of the app to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scenario {
    /// The scene is paused (D1342).
    paused: bool,
    /// A screen reader sets the value bar of this name to this value once
    /// the tree has been built (U-10, D999).
    screen_reader_sets: Option<(&'static str, f64)>,
    name: &'static str,
    scenes: usize,
    playing: bool,
    failed: bool,
    blackout: bool,
    output_visible: bool,
    /// Shown, and minimised (D1176).
    output_minimised: bool,
    audio_live: bool,
    audio_capture: bool,
    script: Option<&'static str>,
    loading: bool,
    notice: bool,
    /// The notice is several sentences long: it must wrap inside the main
    /// view and never push a panel over BLACKOUT.
    long_notice: bool,
    /// The notice says an anchored show ended (`Some(true)`), or was opened
    /// after its time (`Some(false)`), and when it starts again (D1179).
    starts_again: Option<bool>,
    /// A learned controller is half of a 14-bit fader: the fader is mapped
    /// (`Some(true)`), or it is what learns (`Some(false)`) (P-30).
    wide_conflict: Option<bool>,
    previewing: bool,
    /// How far the staged scene is mixed into the output.
    deck_mix: f32,
    /// The deck strip's toggle points the controls pane at the staged
    /// scene (U-34).
    staged_controls: bool,
    replace: bool,
    /// A playlist is loaded (its scenes `02-scene-1` and `ghost` cannot play).
    playlist: bool,
    /// Show control has mappings, macros and fav slots in every state.
    mapped: bool,
    /// Two NDI senders with groups, and a mapping driven by an endless
    /// encoder: the fields no other state draws.
    extra_fields: bool,
    /// A generate-controls worker is running.
    generating: bool,
    /// A generate-controls result is waiting for review.
    generated: bool,
    /// The waiting result is "not measured": the script could not run (D995).
    unmeasured: bool,
    /// The playing scene was just imported, so Import offers to generate
    /// controls for it (D246).
    imported: bool,
    /// The shortcut editor waits for a key for this command.
    capturing: Option<crate::commands::CommandId>,
    /// The MAP pane's key field waits for a key for this macro, which is
    /// not the macro selected there (D228).
    macro_capture: Option<u32>,
    /// The shortcut editor shows a clash (tap tempo wanted blackout's B).
    clash: bool,
    /// A cue is selected in the LIST pane, so its card shows (D213), and
    /// the file changed on disk under unsaved edits.
    cue_selected: bool,
    /// Rows Ctrl-clicked into the selection beside the selected cue
    /// (D230), so the card summarises them (D714).
    cues_also: &'static [usize],
    /// The selected cue carries a shader transition the card cannot edit.
    shader_cue: bool,
    /// The window's density (D220).
    density: crate::ui::theme::Density,
    /// The LAN remote is on, with a phone waiting for approval (D254).
    lan: bool,
    /// Full desktop access enabled on the host.
    desktop_access: bool,
    /// The command palette is open with this typed (D262).
    palette: Option<&'static str>,
    /// Something asked for the "Control another Strobe" form to be shown
    /// (the palette entry, or a failed connection's retry): Settings
    /// scrolls to it and focuses the address.
    reveal_connect: bool,
    /// The connect form has "Use a trust file" ticked, with a path in it
    /// (venue mode, D294).
    trust_form: bool,
    /// The Editor refused a Save and reload: its `scene.json` does not
    /// parse (D263).
    editor_invalid: bool,
    /// The Editor pane is open with nothing in it, while a scene plays.
    editor_empty: bool,
    /// The Editor's scene has code pinned in two of its files (D1328).
    pinned: bool,
    /// The assistant's reply is accepted into the Editor's scene.json before
    /// this frame (D1355).
    accept_at: Option<usize>,
    /// Tag fields are open: the Inspector's for the playing scene, the
    /// browser's for its selected scene (the third) and the Import pane's
    /// for the scene just imported (D264).
    tagging: bool,
    /// The LIST pane's Generate card is open with an exclusion, previewed
    /// (D264).
    generate: bool,
    /// The browser has its third scene selected, so its tags show (D264).
    browser_selected: bool,
    /// Settings' scene folders, two listed (one missing), with the app's
    /// refusal of the folder typed in the Add field, or none (D538).
    scene_folders: Option<&'static str>,
    /// The side panel's tab (D283).
    side_tab: crate::ui::side::SideTab,
    /// The library grid's card size (D282).
    cards: crate::ui::browser::CardSize,
    /// The grid is sorted by author, descending, with the favourites toggle
    /// on, and the scenes carry authors (D282).
    ordered: bool,
    /// Three scenes are picked together in the browser (U-31).
    picked: bool,
    /// Synesthesia's own scenes are listed after the library's (D271):
    /// `01-scene-0` (a name the library has too), `glow` and `ink` from the
    /// install, and `deep-sea` from a folder in Synesthesia's settings. With
    /// `browser_selected`, the browser selects the first of them.
    synesthesia: bool,
    /// The playing scene, the Editor's and a refused write are Synesthesia's
    /// `01-scene-0`: read-only rows, and a notice offering the copy.
    on_synesthesia: bool,
    /// The open panes: the newest main pane is the main view, and
    /// `Pane::Inspector` is the side panel (D281).
    panes: &'static [Pane],
    /// The library card with keyboard focus, by library index (D291).
    focus_card: Option<usize>,
    /// The palette picker's list is open: Ember is in force, one palette is
    /// the operator's own, and one from a picture waits for a name (D1270).
    palettes_open: bool,
    /// The graphics card has stopped twice and Strobe recovered (D1175).
    recovered: bool,
    /// Three recent playlists, one with a long path (D481).
    recent: bool,
    /// The Settings page, where the scenario's other state does not decide
    /// it.
    settings_page: Option<crate::ui::settings::SettingsPage>,
    /// The frequency window.
    window: strobe_audio::Window,
    /// The MAP pane has the first macro's options, the first mapping's
    /// options and the add form open (D467).
    map_open: bool,
    /// Two game controllers are connected and one has mappings, the first
    /// with its options open: a stick that pushes, a trigger that follows
    /// and a button.
    gamepads: bool,
    /// The About page's list of every crate is open (D491).
    credits_open: bool,
    /// Another Strobe controls this one, so the preview is off (D514).
    preview_paused: bool,
    /// The Import pane lists a batch's results: one converted with
    /// diagnostics, one already there, one refused with a long reason and
    /// one still waiting (D712).
    import_results: bool,
    /// The playing scene is a long one, as community scenes are: two dozen
    /// controls, most of them with no `UI_GROUP` (D820).
    long_scene: bool,
    /// The playlist's second cue has recorded control moves, and more are
    /// being recorded into its first (D1300).
    recording: bool,
    /// The loaded playlist has unsaved edits (R-20, U-17).
    playlist_dirty: bool,
    /// Another Strobe controls this one: no window buttons (R-20).
    controlled: bool,
    /// The output is fullscreen on a display.
    output_fullscreen: bool,
    /// The setting for the old hand-load rule is on: a load over a
    /// playlist goes through at once (U-16, D969).
    loads_at_once: bool,
    /// The controls are off the active preset's look (U-20).
    modified_preset: bool,
    /// A load by hand replaced `04-scene-3`, so Back leads there (D1153).
    back: bool,
}

const BASE: Scenario = Scenario {
    paused: false,
    screen_reader_sets: None,
    name: "playing",
    scenes: 6,
    playing: true,
    failed: false,
    blackout: false,
    output_visible: true,
    output_minimised: false,
    audio_live: true,
    audio_capture: true,
    script: None,
    loading: false,
    notice: false,
    long_notice: false,
    starts_again: None,
    wide_conflict: None,
    previewing: false,
    deck_mix: 0.0,
    staged_controls: false,
    replace: false,
    playlist: false,
    mapped: false,
    extra_fields: false,
    generating: false,
    generated: false,
    unmeasured: false,
    imported: false,
    capturing: None,
    macro_capture: None,
    clash: false,
    cue_selected: false,
    cues_also: &[],
    shader_cue: false,
    density: crate::ui::theme::Density::Comfortable,
    lan: false,
    desktop_access: false,
    palette: None,
    reveal_connect: false,
    trust_form: false,
    editor_invalid: false,
    editor_empty: false,
    pinned: false,
    accept_at: None,
    tagging: false,
    generate: false,
    browser_selected: false,
    scene_folders: None,
    ordered: false,
    picked: false,
    synesthesia: false,
    on_synesthesia: false,
    side_tab: crate::ui::side::SideTab::Controls,
    cards: crate::ui::browser::CardSize::Medium,
    panes: &[Pane::Inspector, Pane::Browser],
    focus_card: None,
    palettes_open: false,
    recovered: false,
    recent: false,
    settings_page: None,
    window: strobe_audio::window::Pick::Kick.window(),
    map_open: false,
    gamepads: false,
    credits_open: false,
    preview_paused: false,
    import_results: false,
    long_scene: false,
    recording: false,
    playlist_dirty: false,
    controlled: false,
    output_fullscreen: false,
    loads_at_once: false,
    modified_preset: false,
    back: false,
};

/// Settings at About, with the credits (D491).
const ABOUT: Scenario = Scenario {
    name: "about",
    settings_page: Some(crate::ui::settings::SettingsPage::About),
    panes: &[Pane::Settings],
    ..BASE
};

/// The Controls view over the library, with the side panel (D479).
const CONTROLS: &[Pane] = &[Pane::Inspector, Pane::Browser, Pane::Controls];

fn scenarios() -> Vec<Scenario> {
    vec![
        BASE,
        ABOUT,
        Scenario {
            name: "about with every crate listed",
            credits_open: true,
            ..ABOUT
        },
        Scenario {
            name: "about, compact, with every crate listed",
            credits_open: true,
            density: crate::ui::theme::Density::Compact,
            ..ABOUT
        },
        Scenario {
            name: "palette picker open",
            palettes_open: true,
            panes: CONTROLS,
            ..BASE
        },
        Scenario {
            name: "palette picker open in the side panel",
            palettes_open: true,
            ..BASE
        },
        Scenario {
            name: "full desktop access enabled",
            lan: true,
            desktop_access: true,
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "settings at the control another strobe form",
            lan: true,
            reveal_connect: true,
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "the connect form with a trust file",
            lan: true,
            reveal_connect: true,
            trust_form: true,
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "palette finds control another strobe",
            palette: Some("another strobe"),
            ..BASE
        },
        Scenario {
            name: "the playlist page with recent playlists",
            panes: &[Pane::Inspector, Pane::Playlist],
            recent: true,
            ..BASE
        },
        Scenario {
            name: "the controls view",
            panes: CONTROLS,
            ..BASE
        },
        Scenario {
            name: "a long scene in the side panel",
            long_scene: true,
            ..BASE
        },
        Scenario {
            name: "a long scene in the controls view",
            long_scene: true,
            panes: CONTROLS,
            ..BASE
        },
        Scenario {
            name: "the controls view, compact, playlist tab",
            panes: CONTROLS,
            density: crate::ui::theme::Density::Compact,
            side_tab: crate::ui::side::SideTab::Playlist,
            playlist: true,
            ..BASE
        },
        Scenario {
            name: "the controls view, no scene",
            panes: CONTROLS,
            playing: false,
            ..BASE
        },
        Scenario {
            name: "the controls view, side panel collapsed",
            panes: &[Pane::Browser, Pane::Controls],
            ..BASE
        },
        Scenario {
            name: "library with a focused card",
            focus_card: Some(2),
            ..BASE
        },
        Scenario {
            name: "compact, small cards",
            density: crate::ui::theme::Density::Compact,
            cards: crate::ui::browser::CardSize::Small,
            ..BASE
        },
        Scenario {
            name: "large cards, failed scene",
            cards: crate::ui::browser::CardSize::Large,
            failed: true,
            ..BASE
        },
        Scenario {
            name: "side panel on the playlist tab",
            playlist: true,
            side_tab: crate::ui::side::SideTab::Playlist,
            ..BASE
        },
        Scenario {
            name: "side panel on the playlist tab, no playlist",
            side_tab: crate::ui::side::SideTab::Playlist,
            ..BASE
        },
        Scenario {
            name: "side panel on the presets tab",
            side_tab: crate::ui::side::SideTab::Presets,
            ..BASE
        },
        Scenario {
            name: "side panel on the presets tab, no scene",
            side_tab: crate::ui::side::SideTab::Presets,
            playing: false,
            ..BASE
        },
        Scenario {
            name: "side panel on the edit tab",
            side_tab: crate::ui::side::SideTab::Edit,
            tagging: true,
            ..BASE
        },
        Scenario {
            name: "side panel on the edit tab, no scene",
            side_tab: crate::ui::side::SideTab::Edit,
            playing: false,
            ..BASE
        },
        Scenario {
            name: "library sorted by author, favourites only",
            ordered: true,
            browser_selected: true,
            ..BASE
        },
        Scenario {
            name: "library sorted by author, favourites only, compact",
            ordered: true,
            density: crate::ui::theme::Density::Compact,
            cards: crate::ui::browser::CardSize::Small,
            ..BASE
        },
        Scenario {
            name: "a long notice over the library",
            long_notice: true,
            ..BASE
        },
        Scenario {
            name: "a long notice over the play view",
            long_notice: true,
            panes: &[Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "side panel collapsed",
            panes: &[Pane::Browser],
            ..BASE
        },
        Scenario {
            name: "output minimised",
            output_minimised: true,
            panes: CONTROLS,
            ..BASE
        },
        Scenario {
            name: "side panel collapsed, blackout, output hidden",
            blackout: true,
            output_visible: false,
            panes: &[Pane::Browser],
            ..BASE
        },
        Scenario {
            name: "play view with the side panel",
            panes: &[Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "compact playlist",
            density: crate::ui::theme::Density::Compact,
            playlist: true,
            panes: &[Pane::Playlist],
            ..BASE
        },
        Scenario {
            name: "settings with the LAN remote on and a phone to approve",
            lan: true,
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "settings with scene folders",
            scene_folders: Some(""),
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "settings with a refused scene folder",
            scene_folders: Some(
                "D:\\VJ\\scenes is the library folder itself, which is listed already.",
            ),
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "settings with a shortcut clash",
            clash: true,
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "editor open, nothing in it, a scene playing",
            editor_empty: true,
            panes: &[Pane::Editor],
            ..BASE
        },
        Scenario {
            name: "the controls view, playlist tab, no playlist",
            panes: CONTROLS,
            side_tab: crate::ui::side::SideTab::Playlist,
            ..BASE
        },
        Scenario {
            name: "editor open with an unsaved edit",
            failed: true,
            panes: &[Pane::Editor, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "editor refused a reload, scene.json does not parse",
            editor_invalid: true,
            panes: &[Pane::Editor],
            ..BASE
        },
        Scenario {
            name: "editor with code pinned in two files",
            pinned: true,
            panes: &[Pane::Editor, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "editor alone, code pinned",
            pinned: true,
            panes: &[Pane::Editor],
            ..BASE
        },
        Scenario {
            name: "editor with the assistant, code pinned",
            pinned: true,
            failed: true,
            panes: &[Pane::Editor, Pane::Inspector],
            side_tab: crate::ui::side::SideTab::Assistant,
            ..BASE
        },
        Scenario {
            name: "editor with the assistant, nothing open",
            editor_empty: true,
            panes: &[Pane::Editor, Pane::Inspector],
            side_tab: crate::ui::side::SideTab::Assistant,
            ..BASE
        },
        Scenario {
            name: "tagging in the browser and the inspector",
            tagging: true,
            panes: &[Pane::Browser, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "browser with a scene selected",
            browser_selected: true,
            panes: &[Pane::Browser, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "tagging the scene just imported",
            imported: true,
            tagging: true,
            panes: &[Pane::Import, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "generate with an exclusion, previewed",
            generate: true,
            panes: &[Pane::Playlist],
            ..BASE
        },
        Scenario {
            name: "generating controls",
            generating: true,
            ..BASE
        },
        Scenario {
            name: "generated controls to review",
            generated: true,
            ..BASE
        },
        Scenario {
            name: "generated controls to review in the controls view",
            generated: true,
            panes: CONTROLS,
            ..BASE
        },
        Scenario {
            name: "empty library",
            scenes: 0,
            playing: false,
            panes: &[Pane::Browser, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "no scene yet",
            playing: false,
            ..BASE
        },
        Scenario {
            name: "loading",
            loading: true,
            ..BASE
        },
        Scenario {
            name: "scene failure",
            failed: true,
            panes: &[Pane::Browser],
            ..BASE
        },
        Scenario {
            name: "missing audio",
            audio_live: false,
            audio_capture: true,
            ..BASE
        },
        Scenario {
            name: "synthetic audio",
            audio_live: false,
            audio_capture: false,
            ..BASE
        },
        Scenario {
            name: "script fault",
            script: Some("fault"),
            ..BASE
        },
        Scenario {
            name: "script disabled",
            script: Some("disabled"),
            ..BASE
        },
        Scenario {
            name: "blackout",
            blackout: true,
            ..BASE
        },
        Scenario {
            name: "output hidden",
            output_visible: false,
            ..BASE
        },
        Scenario {
            name: "an anchored show ended",
            starts_again: Some(true),
            ..BASE
        },
        Scenario {
            name: "an anchored show opened after its time",
            starts_again: Some(false),
            ..BASE
        },
        Scenario {
            name: "mappings pane, a controller that is half of a fader",
            wide_conflict: Some(true),
            panes: &[Pane::Map],
            ..BASE
        },
        Scenario {
            name: "mappings pane, a fader whose half is mapped",
            wide_conflict: Some(false),
            panes: &[Pane::Map],
            ..BASE
        },
        Scenario {
            name: "notice",
            notice: true,
            ..BASE
        },
        Scenario {
            name: "a scene picked by hand, with the one before to go back to",
            back: true,
            ..BASE
        },
        Scenario {
            name: "settings with a staged scene half in",
            previewing: true,
            deck_mix: 0.5,
            panes: &[Pane::Settings, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "playlist with a staged scene",
            previewing: true,
            playlist: true,
            panes: &[Pane::Playlist],
            ..BASE
        },
        Scenario {
            name: "browser with a preview",
            previewing: true,
            panes: &[Pane::Browser, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "perform with a staged scene",
            previewing: true,
            panes: &[],
            ..BASE
        },
        Scenario {
            name: "perform with a staged scene half in",
            previewing: true,
            deck_mix: 0.5,
            panes: &[],
            ..BASE
        },
        Scenario {
            name: "controls pane pointed at the staged scene",
            previewing: true,
            staged_controls: true,
            panes: CONTROLS,
            ..BASE
        },
        Scenario {
            name: "replace question",
            replace: true,
            panes: &[Pane::Import],
            ..BASE
        },
        Scenario {
            name: "diagnostics",
            panes: &[Pane::Diagnostics],
            ..BASE
        },
        Scenario {
            name: "diagnostics after two recoveries",
            recovered: true,
            panes: &[Pane::Diagnostics],
            ..BASE
        },
        Scenario {
            name: "settings",
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "import",
            panes: &[Pane::Import, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "import with a batch's results",
            import_results: true,
            panes: &[Pane::Import, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "just imported, offering controls",
            imported: true,
            panes: &[Pane::Import, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "playlist pane, nothing loaded",
            panes: &[Pane::Playlist],
            ..BASE
        },
        Scenario {
            name: "playlist loaded",
            playlist: true,
            panes: &[Pane::Playlist],
            ..BASE
        },
        Scenario {
            name: "playlist with a cue selected and a changed file",
            playlist: true,
            cue_selected: true,
            panes: &[Pane::Playlist, Pane::Browser],
            ..BASE
        },
        Scenario {
            name: "playlist with two cues selected, one field mixed",
            playlist: true,
            cue_selected: true,
            cues_also: &[0],
            panes: &[Pane::Playlist],
            ..BASE
        },
        RECORDING,
        Scenario {
            name: "playlist loaded, narrow strip",
            playlist: true,
            panes: &[Pane::Playlist, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "mappings pane, nothing mapped",
            panes: &[Pane::Map],
            ..BASE
        },
        Scenario {
            name: "mappings pane with every state",
            mapped: true,
            panes: &[Pane::Map],
            ..BASE
        },
        Scenario {
            name: "mappings pane with a macro, a mapping and the add form open",
            mapped: true,
            map_open: true,
            panes: &[Pane::Map],
            ..BASE
        },
        Scenario {
            name: "mappings pane with game controllers",
            gamepads: true,
            panes: &[Pane::Map],
            ..BASE
        },
        Scenario {
            name: "mappings pane, no scene playing",
            mapped: true,
            playing: false,
            panes: &[Pane::Map],
            ..BASE
        },
        Scenario {
            name: "macro strip with unavailable macros and the presets row",
            mapped: true,
            panes: &[Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "palette listing scenes and presets",
            palette: Some("scene"),
            panes: &[Pane::Browser, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "palette with nothing typed",
            palette: Some(""),
            ..BASE
        },
        Scenario {
            name: "library with Synesthesia's scenes, one selected",
            synesthesia: true,
            browser_selected: true,
            panes: &[Pane::Browser, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "compact library with Synesthesia's scenes",
            synesthesia: true,
            density: crate::ui::theme::Density::Compact,
            panes: &[Pane::Browser],
            ..BASE
        },
        Scenario {
            name: "playing Synesthesia's scene, a write refused",
            synesthesia: true,
            on_synesthesia: true,
            browser_selected: true,
            panes: &[Pane::Browser, Pane::Inspector],
            ..BASE
        },
        Scenario {
            name: "editing Synesthesia's scene, read-only",
            synesthesia: true,
            on_synesthesia: true,
            panes: &[Pane::Inspector, Pane::Editor],
            ..BASE
        },
        Scenario {
            name: "settings with Synesthesia's scenes",
            synesthesia: true,
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "palette listing Synesthesia's scenes",
            synesthesia: true,
            palette: Some("scene-0"),
            panes: &[Pane::Browser],
            ..BASE
        },
        Scenario {
            name: "no panes",
            panes: &[],
            ..BASE
        },
        Scenario {
            name: "every pane",
            panes: &[
                Pane::Browser,
                Pane::Import,
                Pane::Inspector,
                Pane::Diagnostics,
                Pane::Settings,
                Pane::Playlist,
                Pane::Map,
            ],
            ..BASE
        },
        Scenario {
            name: "every pane, playlist tab, compact",
            playlist: true,
            side_tab: crate::ui::side::SideTab::Playlist,
            density: crate::ui::theme::Density::Compact,
            panes: &[
                Pane::Browser,
                Pane::Import,
                Pane::Diagnostics,
                Pane::Settings,
                Pane::Playlist,
                Pane::Map,
                Pane::Editor,
                Pane::Inspector,
            ],
            ..BASE
        },
    ]
}

/// Show control with the content the MAP pane and the macro strip need to
/// show every state: nothing, or one of each.
/// A scene open in the Editor, with an unsaved edit, built in memory (no
/// files are read).
/// The palettes, with the list open, one of the operator's own and one
/// waiting for a name when `open`.
fn sample_palettes(open: bool) -> crate::colour_palettes::Palettes {
    use crate::colour_palettes::{Act, Draft, Palettes};
    let mut palettes = Palettes::default();
    if open {
        palettes.draft = Some(Draft {
            name: "Back room".to_string(),
            colours: vec![[24, 28, 40], [178, 74, 52], [240, 214, 160]],
            tried: false,
        });
        palettes.act(Act::SaveDraft, None);
        palettes.draft = Some(Draft {
            name: "Poster wall".to_string(),
            colours: vec![[12, 40, 60], [40, 150, 130], [250, 200, 90]],
            tried: false,
        });
        palettes.open = true;
    }
    palettes
}

/// The LAN remote: off with one paired phone, or on with a code showing,
/// a phone waiting for approval and two paired. With `desktop`, a full
/// desktop is waiting instead and another holds the controls (D275).
fn sample_lan(on: bool, desktop: bool) -> crate::lan::LanView {
    use strobe_remote::clients::{Access, ClientInfo};
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    // A phone that asked as `name` from `platform` at `address` (D500).
    let phone = |id: &str, name: &str, platform: &str, address: [u8; 4]| ClientInfo {
        id: id.to_string(),
        label: format!("{name}, {platform} at {}", std::net::IpAddr::from(address)),
        name: Some(name.to_string()),
        platform: Some(platform.to_string()),
        address: Some(std::net::IpAddr::from(address)),
        access: Access::Phone,
        paired_at: now.saturating_sub(3 * 86_400),
        last_seen: now.saturating_sub(25 * 60),
    };
    if !on {
        return crate::lan::LanView {
            note: "Off".to_string(),
            clients: vec![(
                phone("c00000001", "Lighting desk", "iPhone", [192, 168, 1, 23]),
                false,
            )],
            name: "STAGE-PC".to_string(),
            ..crate::lan::LanView::default()
        };
    }
    crate::lan::LanView {
        running: true,
        url: Some("http://192.168.1.20:47812/".to_string()),
        warning: None,
        note: "On: http://192.168.1.20:47812/".to_string(),
        failed: false,
        requests: vec![strobe_remote::pairing::Request {
            id: 1,
            label: if desktop {
                format!(
                    "{}Strobe desktop at 192.168.1.40",
                    strobe_remote::desktop::LABEL_PREFIX
                )
            } else {
                "Android at 192.168.1.31".to_string()
            },
            since: std::time::Instant::now(),
            decision: strobe_remote::pairing::Decision::Waiting,
        }],
        clients: vec![
            (
                phone("c00000001", "Lighting desk", "iPhone", [192, 168, 1, 23]),
                true,
            ),
            (
                phone("c00000002", "Ana's iPad", "iPad", [192, 168, 1, 24]),
                false,
            ),
        ],
        connected: 2,
        desktop_controlled: desktop,
        venue: false,
        advertising: true,
        name: "STAGE-PC".to_string(),
    }
}

fn sample_doc() -> crate::editor::Doc {
    let shader = "// Aurora\n#define BANDS 4\nvec4 renderMain() {\n    float t = TIME * 0.5;\n    \
                  vec3 c = vec3(0.2, 0.5, 0.9) * (0.5 + 0.5 * sin(_uv.x * 6.0 + t));\n    \
                  return vec4(c, 1.0);\n}\n";
    let mut doc = crate::editor::Doc::in_memory(
        "scenes/02-scene-1",
        "02-scene-1",
        &[
            ("main.glsl", shader),
            ("scene.json", "{ \"TITLE\": \"Aurora\" }"),
        ],
    );
    if let Some(tab) = doc.tabs.first_mut() {
        tab.text.push_str("// edited\n");
    }
    doc
}

/// Pins two ranges of [`sample_doc`]: the lines that make the colour, and
/// the title in scene.json.
fn pin_sample(doc: &mut crate::editor::Doc) -> Result<()> {
    for (file, part) in [
        (
            "main.glsl",
            "    float t = TIME * 0.5;\n    vec3 c = vec3(0.2, 0.5, 0.9) * (0.5 + 0.5 * sin(_uv.x * 6.0 + t));\n",
        ),
        ("scene.json", "\"Aurora\""),
    ] {
        let at = doc
            .tab_index(file)
            .and_then(|index| doc.tabs.get(index))
            .and_then(|tab| tab.text.find(part))
            .ok_or_else(|| anyhow::anyhow!("the sample {file} holds what is pinned"))?;
        doc.pin(file, at..at + part.len())
            .ok_or_else(|| anyhow::anyhow!("{file} takes the pin"))?;
    }
    Ok(())
}

/// A worker's result for the review card.
fn sample_generated(unmeasured: bool) -> crate::generate::Outcome {
    use crate::generate::{Kept, Outcome, Summary};
    if unmeasured {
        return Outcome::Done(Summary {
            scene: "Molten".to_string(),
            source: PathBuf::from("scenes/02-scene-1.synScene"),
            written: None,
            context: "headless EGL device | llvmpipe".to_string(),
            candidates: 15,
            fidelity: None,
            kept: Vec::new(),
            suggestions: Vec::new(),
            not_measured: Some(
                "its script faulted, so the picture it drives did not respond".to_string(),
            ),
        });
    }
    Outcome::Done(Summary {
        scene: "Aurora Field".to_string(),
        source: PathBuf::from("scenes/01-scene-0.synScene"),
        written: Some(PathBuf::from("scenes/01-scene-0-auto.synScene")),
        context: "headless EGL device | llvmpipe".to_string(),
        candidates: 9,
        fidelity: Some(0.0),
        kept: vec![
            Kept {
                candidate: 0,
                name: "speed".to_string(),
                group: "Motion".to_string(),
                kind: "time scale".to_string(),
                default: vec![0.5],
                min: vec![0.0],
                max: vec![2.0],
                score: Some(0.21),
                context: "float t = TIME * 0.5;".to_string(),
            },
            Kept {
                candidate: 0,
                name: "tint".to_string(),
                group: "Colour".to_string(),
                kind: "colour".to_string(),
                default: vec![0.8, 0.3, 0.1],
                min: vec![0.0, 0.0, 0.0],
                max: vec![1.0, 1.0, 1.0],
                score: Some(0.08),
                context: "vec3 tint = vec3(0.8, 0.3, 0.1);".to_string(),
            },
        ],
        suggestions: vec![crate::generate::AudioSuggestion {
            control: "speed".to_string(),
            band: "syn_BassLevel".to_string(),
            amount: 0.5,
            reason: "Motion follows the low end.".to_string(),
            expressible: false,
        }],
        not_measured: None,
    })
}

/// Leaves `engine` with the question a learn asks when CC 39 and a 14-bit
/// CC 7 meet: the fader is there already, or the fader is what learns.
fn meet_a_wide_fader(engine: &mut strobe_io::Engine, fader_first: bool) {
    use strobe_io::{Banks, Mapping, Outcome, Signal, Source, Target};
    let cc = |controller: u8| Source::MidiCc {
        device: Some("nanoKONTROL2".into()),
        channel: 1,
        controller,
    };
    let (held, learned) = if fader_first { (7, 39) } else { (39, 7) };
    let mut first = Mapping::new(cc(held), Target::control("speed"));
    first.wide = fader_first;
    engine.mappings.push(first);
    if fader_first {
        engine.arm_new(Target::control("warp"));
    } else {
        let mut fader = Mapping::new(cc(1), Target::control("warp"));
        fader.wide = true;
        engine.mappings.push(fader);
        engine.arm_relearn(1);
    }
    let mut banks = Banks {
        scene: None,
        meta: None,
    };
    let outcome = engine.handle(
        &cc(learned),
        Signal::Analog(0.5),
        &mut banks,
        &mut Vec::new(),
    );
    assert_eq!(outcome, Outcome::Conflict, "the two share a controller");
}

/// Two pads, one switched off, and what one of them moves.
fn plug_in_gamepads(remote: &mut Remote) {
    use strobe_io::{Mapping, PadAxis, PadButton, Source, Target};
    let pad = |name: &str, enabled| strobe_io::DeviceInfo {
        key: name.to_string(),
        name: name.to_string(),
        connected: enabled,
        disabled: !enabled,
        error: None,
    };
    remote.pads = vec![
        pad("DualSense Wireless Controller", true),
        pad("Xbox Wireless Controller", false),
    ];
    let device = Some("DualSense Wireless Controller".to_string());
    let axis = |axis| Source::PadAxis {
        device: device.clone(),
        axis,
    };
    remote.engine.mappings.extend([
        Mapping::new(axis(PadAxis::LeftX), Target::control("speed")),
        Mapping::new(axis(PadAxis::RightTrigger), Target::control("warp")),
        Mapping::new(
            Source::PadButton {
                device: device.clone(),
                button: PadButton::South,
            },
            Target::command("next_scene"),
        ),
    ]);
}

fn sample_remote(mapped: bool) -> Result<Remote> {
    use strobe_io::{Mapping, Source, Target};
    let dir = std::env::temp_dir().join(format!("strobe-shell-tests-{}", std::process::id()));
    let overrides = Overrides {
        workers: false,
        read_only: true,
        ..Overrides::default()
    };
    let mut remote = Remote::new(&dir, &overrides, std::time::Instant::now());
    if !mapped {
        return Ok(remote);
    }
    let cc = |controller: u8| Source::MidiCc {
        device: Some("nanoKONTROL2".into()),
        channel: 1,
        controller,
    };
    let engine = &mut remote.engine;
    engine
        .mappings
        .push(Mapping::new(cc(0), Target::control("speed")));
    engine.mappings.push(Mapping::new(
        cc(1),
        Target::control("missing in this scene"),
    ));
    engine
        .mappings
        .push(Mapping::new(cc(2), Target::command("not_a_command")));
    engine
        .mappings
        .push(Mapping::new(cc(3), Target::meta("hue")));
    engine
        .mappings
        .push(Mapping::new(cc(3), Target::control("warp")));
    engine.mappings.push(Mapping::new(
        Source::Osc {
            address: "/1/fader1".into(),
        },
        Target::command("next_scene"),
    ));
    let mut off = Mapping::new(cc(5), Target::control("warp"));
    off.enabled = false;
    engine.mappings.push(off);
    engine
        .mappings
        .push(Mapping::new(cc(6), Target::control("tint")));
    let speed = engine.macros.pin("Speed", Target::control("speed"));
    // A colour and a reach, so the card's band is drawn at every size (D210).
    engine.macros.set_color(speed, Some(2));
    engine.macros.set_range(speed, Some([0.2, 0.8]));
    engine.macros.set_key(speed, Some("Q".to_string()));
    engine.macros.pin("Hue", Target::meta("hue"));
    engine.macros.pin("Glow", Target::control("glow"));
    engine.macros.pin("Next", Target::command("next_scene"));
    engine.macros.pin("Cue 2", Target::Cue { number: 2 });
    // A second writer of Speed, unpinned, so MAP shows a conflict, and one
    // this build cannot read, kept as written (D713).
    let rival = engine
        .macros
        .add(strobe_io::Macro::new("Rate", Target::control("speed")));
    engine.macros.set_pinned(rival, false);
    let mut wire = serde_json::to_value(&engine.macros)?;
    if let Some(list) = wire
        .get_mut("macros")
        .and_then(serde_json::Value::as_array_mut)
    {
        list.push(serde_json::json!({
            "id": 99, "name": "Laser", "target": { "kind": "laser" }
        }));
    }
    engine.macros = serde_json::from_value(wire)?;
    engine
        .mappings
        .push(Mapping::new(cc(7), Target::Macro { id: speed }));
    engine.arm_relearn(5);
    // What a real run puts in the monitor: the long lines are the ones that
    // once pushed the pane wider than its dock.
    remote.osc_state = crate::remote::OscState::Listening("127.0.0.1:9000".parse()?);
    remote.activity.note(
        1.5,
        "/strobe/control/hue_shift 0.800".into(),
        "applied".into(),
        None,
    );
    remote.activity.note(
        2.5,
        "/strobe/control/nope 0.500".into(),
        "unavailable: \"nope\" is not a control of the scene that is playing".into(),
        None,
    );
    remote.activity.note(
        3.5,
        "CC 21 = 64  ch 1  [Launchpad Mini MIDI 1]".into(),
        "waiting for pickup".into(),
        None,
    );
    remote.favs.set(
        0,
        strobe_scene::preset::Fav {
            scene: "01-aurora".into(),
            preset: Some("Slow burn".into()),
        },
    );
    Ok(remote)
}

/// A scene with one control of every kind, in two groups.
fn controls() -> Result<ControlBank> {
    let json = r#"{ "CONTROLS": [
        { "NAME": "speed", "TYPE": "slider", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 0.7, "UI_GROUP": "Motion" },
        { "NAME": "warp", "TYPE": "knob", "UI_GROUP": "Motion" },
        { "NAME": "invert", "TYPE": "toggle", "UI_GROUP": "Colour" },
        { "NAME": "flash", "TYPE": "bang", "UI_GROUP": "Colour" },
        { "NAME": "centre", "TYPE": "xy" },
        { "NAME": "tint", "TYPE": "color" },
        { "NAME": "mode", "TYPE": "dropdown", "LABELS": ["a", "b"], "VALUES": [0, 1] }
    ] }"#;
    Ok(ControlBank::new(SceneDef::parse(json, "t")?.controls)?)
}

/// A long scene in the shape community Synesthesia scenes have (D820): two
/// dozen controls of every kind, two named groups and the rest with no
/// `UI_GROUP`, in the order an author adds them.
fn long_controls() -> Result<ControlBank> {
    let json = r#"{ "CONTROLS": [
        { "NAME": "speed", "TYPE": "slider smooth", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 0.7 },
        { "NAME": "zoom", "TYPE": "slider smooth", "MIN": 0.5, "MAX": 4.0, "DEFAULT": 1.0 },
        { "NAME": "base_color", "TYPE": "color", "DEF_COLOR": [1.0, 0.2, 0.6] },
        { "NAME": "invert", "TYPE": "toggle" },
        { "NAME": "rotation", "TYPE": "slider speed", "MIN": -1.0, "MAX": 1.0, "DEFAULT": 0.1 },
        { "NAME": "flash", "TYPE": "bang" },
        { "NAME": "accent_color", "TYPE": "color", "DEF_COLOR": [0.1, 0.9, 1.0] },
        { "NAME": "warp", "TYPE": "knob" },
        { "NAME": "mirror", "TYPE": "toggle" },
        { "NAME": "centre", "TYPE": "xy" },
        { "NAME": "strobe", "TYPE": "bang counter" },
        { "NAME": "grain", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.2 },
        { "NAME": "palette", "TYPE": "dropdown", "LABELS": ["neon", "ember", "ice"], "VALUES": [0, 1, 2] },
        { "NAME": "glow_color", "TYPE": "color", "DEF_COLOR": [1.0, 0.8, 0.2] },
        { "NAME": "trails", "TYPE": "toggle" },
        { "NAME": "blur", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.0 },
        { "NAME": "jump", "TYPE": "bang" },
        { "NAME": "bass_kick", "TYPE": "slider smooth", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 1.0, "UI_GROUP": "Audio" },
        { "NAME": "mid_lift", "TYPE": "slider smooth", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 1.0, "UI_GROUP": "Audio" },
        { "NAME": "high_sparkle", "TYPE": "slider smooth", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 0.5, "UI_GROUP": "Audio" },
        { "NAME": "beat_sync", "TYPE": "toggle", "UI_GROUP": "Audio" },
        { "NAME": "feedback", "TYPE": "slider", "MIN": 0.0, "MAX": 0.99, "DEFAULT": 0.6, "UI_GROUP": "Feedback" },
        { "NAME": "feedback_zoom", "TYPE": "slider", "MIN": 0.9, "MAX": 1.1, "DEFAULT": 1.01, "UI_GROUP": "Feedback" },
        { "NAME": "feedback_spin", "TYPE": "slider", "MIN": -0.1, "MAX": 0.1, "DEFAULT": 0.0, "UI_GROUP": "Feedback" },
        { "NAME": "feedback_hue", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.0, "UI_GROUP": "Feedback" },
        { "NAME": "clear", "TYPE": "bang", "UI_GROUP": "Feedback" }
    ] }"#;
    Ok(ControlBank::new(SceneDef::parse(json, "long")?.controls)?)
}

/// A slider's sweep, two presses of a button and the output's brightness.
fn sample_moves() -> strobe_playlist::CueMoves {
    use strobe_playlist::{CueMoves, Lane, Move, MovesEnd, TimeBase};
    let lane = |values: usize, points: &[(f64, f32)]| Lane {
        values,
        points: points
            .iter()
            .map(|(at, value)| Move {
                at: *at,
                value: [*value, 0.0, 0.0],
            })
            .collect(),
    };
    CueMoves {
        base: TimeBase::Beats,
        length: 32.0,
        end: MovesEnd::Loop,
        controls: [
            ("flash".to_string(), lane(0, &[(4.0, 0.0), (12.0, 0.0)])),
            (
                "zoom".to_string(),
                lane(1, &[(0.0, 0.5), (8.0, 1.2), (28.5, 0.5)]),
            ),
        ]
        .into(),
        output: [("brightness".to_string(), lane(1, &[(16.0, 0.2)]))].into(),
    }
}

/// A three-cue show over `library`, never compiled: its second scene is in
/// the library, its third is not (so one row is drawn as skipped).
fn sample_show(library: &Library, shader_cue: bool, recording: bool) -> Result<crate::show::Show> {
    use strobe_playlist::{Cue, DurationSpec, Playlist, SceneRef, Section};
    let mut playlist = Playlist::new("Example show");
    let mut section = Section::new("Morning");
    for name in ["01-scene-0", "02-scene-1", "ghost"] {
        let mut cue = Cue::new(SceneRef::Library(name.to_string()));
        cue.settings.duration = Some(DurationSpec::Seconds(180.0));
        // One preset, so a selection with the first cue is mixed (D714).
        cue.preset = (name == "01-scene-0").then(|| "warm".to_string());
        cue.note = Some("Dim the house".to_string());
        if shader_cue && name == "02-scene-1" {
            cue.settings.transition = Some(strobe_playlist::TransitionSpec {
                kind: strobe_playlist::TransitionKind::Shader("wipe.glsl".into()),
                duration: DurationSpec::Seconds(4.0),
            });
        }
        if recording && name == "02-scene-1" {
            cue.moves = Some(sample_moves());
        }
        section.cues.push(cue);
    }
    playlist.sections.push(section);
    let mut show = crate::show::Show::new(None, playlist, library, None, None);
    if recording {
        show.pretend_recording();
    }
    Ok(show)
}

/// What an early pass of a longer draw left behind: what a draw that stopped
/// after that many passes would end on (a pass sees only the passes before
/// it, and the events are the same).
struct Early {
    shapes: Vec<egui::epaint::ClippedShape>,
    /// `Context::globally_used_rect` after that pass.
    used: Rect,
}

/// What a drawn scenario leaves behind.
struct Drawn {
    /// The pass `draw_sharing` was asked to keep.
    early: Option<Early>,
    ctx: egui::Context,
    actions: Vec<Action>,
    /// Every frame's actions, in order.
    all_actions: Vec<Action>,
    shapes: Vec<egui::epaint::ClippedShape>,
    /// The panes open after the last frame.
    open_panes: Vec<Pane>,
    /// The main view after the last frame.
    main: Option<Pane>,
    /// Every frame's texture changes, for [`shoot`]; cleared on drop.
    textures: egui::TexturesDelta,
    /// Each widget keyboard focus landed on, in order (U-10).
    stops: Vec<Stop>,
    /// The last pass's AccessKit tree, when it was on (U-10, D999).
    tree: Option<egui::accesskit::TreeUpdate>,
    /// The heap allocations each frame's pass made on this thread (D800).
    allocations: Vec<u64>,
    /// How many of the live scene's controls sit off their defaults.
    live_modified: usize,
    /// How many of the staged scene's controls do (U-34).
    staged_modified: usize,
    /// What the live scene's controls react to, by name (D1224).
    reactions: Vec<(String, strobe_scene::control::Reaction)>,
    /// Whether nothing was ever asked of the AI page's store or provider.
    llm_untouched: bool,
}

/// A widget that held keyboard focus at the end of a frame (U-10).
#[derive(Debug)]
struct Stop {
    /// Its name in the AccessKit tree (its label, the labels of what
    /// labels it, or its value); `None` when it has none.
    name: Option<String>,
    /// Its AccessKit role.
    role: Option<egui::Role>,
    /// Where it is.
    rect: Rect,
    /// Whether a ring in the accent was painted around it that frame.
    ringed: bool,
    /// The lines of text drawn to its left and level with it, give or take
    /// a row: the words of the row it sits in, when it sits in one.
    beside: Vec<String>,
}

impl Drop for Drawn {
    fn drop(&mut self) {
        self.textures.clear();
    }
}

/// Draws `scenario` at `size` for `frames` frames.
fn draw(scenario: Scenario, size: (f32, f32), frames: usize) -> Result<Drawn> {
    draw_events(scenario, size, vec![Vec::new(); frames])
}

/// Draws `scenario` at `size`, one frame per entry of `frames`, each with
/// its input events.
fn draw_events(
    scenario: Scenario,
    size: (f32, f32),
    frames: Vec<Vec<egui::Event>>,
) -> Result<Drawn> {
    draw_events_with(scenario, size, frames, false)
}

/// What a [`Script`] sees of the pass before the one it is asked for.
struct Seen<'a> {
    shapes: &'a [egui::epaint::ClippedShape],
    tree: Option<&'a egui::accesskit::TreeUpdate>,
    actions: &'a [Action],
}

/// A test that drives the frames itself, seeing the app's state: it gives the
/// next frame's events, or ends the run.
type Script<'a> = dyn FnMut(
        &mut UiState,
        Option<&mut crate::editor::Doc>,
        &Seen<'_>,
    ) -> Result<Option<Vec<egui::Event>>>
    + 'a;

/// [`draw_events`], with egui's AccessKit tree built when `accesskit` is
/// set, so [`Drawn::stops`] can say what each focused widget is called.
fn draw_events_with(
    scenario: Scenario,
    size: (f32, f32),
    frames: Vec<Vec<egui::Event>>,
    accesskit: bool,
) -> Result<Drawn> {
    draw_core(scenario, size, frames, accesskit, None, None)
}

/// [`draw`] for `frames` passes that also keeps what pass number `early`
/// (1 is the first) left behind, in [`Drawn::early`]. The layout sweeps
/// check a state after 3 passes and after 20 or 40, and one draw serves both
/// (D1136); `a_kept_pass_is_what_a_shorter_draw_ends_on` holds that to
/// account.
fn draw_sharing(
    scenario: Scenario,
    size: (f32, f32),
    frames: usize,
    early: usize,
) -> Result<Drawn> {
    draw_core(
        scenario,
        size,
        vec![Vec::new(); frames],
        false,
        Some(early),
        None,
    )
}

fn draw_core(
    scenario: Scenario,
    size: (f32, f32),
    frames: Vec<Vec<egui::Event>>,
    accesskit: bool,
    early_at: Option<usize>,
    mut driver: Option<&mut Script<'_>>,
) -> Result<Drawn> {
    let ctx = egui::Context::default();
    shot_fonts(&ctx);
    if accesskit {
        ctx.enable_accesskit();
    }
    crate::ui::theme::apply(&ctx, crate::palette::fallback(), scenario.density);
    if scenario.credits_open {
        crate::ui::credits::open_crates(&ctx);
    }
    let mut library = Library {
        dir: PathBuf::from("scenes"),
        folders: Vec::new(),
        entries: (0..scenario.scenes)
            .map(|i| {
                let entry = Entry::new(format!("{:02}-scene-{i}", i + 1), PathBuf::from("x"));
                // The playing scene carries tags, so the Inspector's chips
                // are measured at every size.
                match i {
                    0 => {
                        entry.with_tags(&["dark", "tunnel", "audio reactive", "3d", "raymarching"])
                    }
                    1 => entry.with_author("Ada Lovelace"),
                    2 => entry.with_author("An author credit long enough to be cut short"),
                    _ => entry,
                }
            })
            .collect(),
    };
    if scenario.synesthesia {
        let tags: [&[&str]; 3] = [&["dark", "feedback"], &["warm", "2d"], &[]];
        for (name, tags) in ["01-scene-0", "glow", "ink"].into_iter().zip(tags) {
            library.entries.push(
                Entry::new(
                    name.to_string(),
                    PathBuf::from(format!(
                        "C:/Program Files (x86)/Synesthesia/release/{name}.synScene"
                    )),
                )
                .with_tags(tags)
                .from_source(crate::library::Source::Synesthesia),
            );
        }
        // One from a scene folder in Synesthesia's own settings: the
        // person's, so writable, and labelled the same.
        library.entries.push(
            Entry::new(
                "deep-sea".to_string(),
                PathBuf::from("D:/VJ/Synesthesia scenes/packs/deep-sea.synScene"),
            )
            .from_source(crate::library::Source::SynesthesiaFolder),
        );
    }
    // Synesthesia's `01-scene-0` when the scenario is on it.
    let playing_index = if scenario.on_synesthesia {
        scenario.scenes
    } else {
        0
    };
    let copy_action = Action::CopyToLibrary(PathBuf::from(
        "C:/Program Files (x86)/Synesthesia/release/01-scene-0.synScene",
    ));
    let health: Vec<Health> = (0..library.entries.len())
        .map(|i| {
            if scenario.failed && i == 1 {
                Health::Failed("main.glsl:42: unknown identifier `foo`".to_string())
            } else if i == 0 {
                Health::Ready
            } else {
                Health::Unknown
            }
        })
        .collect();
    let mut bank = if scenario.long_scene {
        long_controls()?
    } else {
        controls()?
    };
    let mut meta_bank = strobe_scene::meta::bank()?;
    let mut staged_bank = controls()?;
    let console = Console::default();
    let stats = FrameStats::default();
    let mut ui_state = UiState::ephemeral();
    ui_state.panes.close_all();
    for pane in scenario.panes {
        ui_state.panes.open(*pane);
    }
    ui_state.hotkeys.capturing = scenario.capturing;
    // Settings shows one page: the one the scenario's state is on.
    ui_state.settings.page = if let Some(page) = scenario.settings_page {
        page
    } else if scenario.capturing.is_some() || scenario.clash {
        crate::ui::settings::SettingsPage::Shortcuts
    } else if scenario.scene_folders.is_some() {
        crate::ui::settings::SettingsPage::Library
    } else if scenario.lan {
        crate::ui::settings::SettingsPage::Remote
    } else {
        crate::ui::settings::SettingsPage::Output
    };
    ui_state.side_tab = scenario.side_tab;
    if scenario.recent {
        for path in [
            "playlists/friday.toml",
            "D:/shows/a very long folder name for the summer festival main stage/closing set.toml",
            "warmup.toml",
        ] {
            ui_state.remember_playlist(path);
        }
    }
    ui_state.browser.cards = scenario.cards;
    if let Some(query) = scenario.palette {
        ui_state.command_palette.open_with(query);
    }
    if scenario.clash {
        ui_state.hotkeys.clash = Some((
            crate::commands::CommandId::TapTempo,
            crate::commands::Chord::plain(crate::commands::Key::B),
            crate::commands::CommandId::ToggleBlackout,
        ));
    }
    let mut scale = 1.0_f32;
    let mut reactivity = 1.0_f32;
    let mut speed = 1.0_f32;
    let mut response = strobe_audio::response::Response::default();
    // A made-up sound: a loud bass, a voice, and a little air.
    let spectrum: Vec<[f32; 4]> = (0..1024)
        .map(|n| {
            let at = n as f32 / 1024.0;
            let hump = |centre: f32, wide: f32| (-((at - centre) / wide).powi(2)).exp();
            let height = 0.85 * hump(0.12, 0.06) + 0.55 * hump(0.5, 0.14) + 0.35 * hump(0.9, 0.1);
            [0.0, height * (0.85 + 0.15 * (at * 190.0).sin()), 0.0, 0.5]
        })
        .collect();
    let mut delay = 0.0_f32;
    let mut import_text = String::new();
    let choice = DeviceChoice::DefaultInput;
    let script = scenario.script.map(|kind| {
        if kind == "fault" {
            ScriptState::Faulted {
                consecutive: 2,
                message: "ReferenceError: nope is not defined (script.js:12)".to_string(),
            }
        } else {
            ScriptState::Disabled {
                message: "three faults in a row".to_string(),
            }
        }
    });
    let image = Preview {
        texture: egui::TextureId::default(),
        aspect: 16.0 / 9.0,
        size: [1280, 720],
    };
    let status = Status::Idle;
    let import_results = if scenario.import_results {
        results_sample()
    } else {
        Vec::new()
    };
    let monitors = vec!["1: Display (1920x1080)".to_string()];
    let mut playlist_ui = PlaylistUi {
        dirty: scenario.playlist_dirty,
        ..PlaylistUi::default()
    };
    if scenario.cue_selected {
        playlist_ui.selected = Some(1);
        playlist_ui.dirty = true;
        playlist_ui.external_change = Some("playlists/example.toml".to_string());
        ui_state.browser.selected = Some(2);
        playlist_ui.also = scenario.cues_also.to_vec();
    }
    if let Some(refusal) = scenario.scene_folders {
        ui_state.scene_folders.folders =
            vec!["user-scenes".to_string(), "D:\\VJ\\friends".to_string()];
        ui_state.scene_folders.status = vec![
            "3 scenes".to_string(),
            "Not found. Is the drive connected?".to_string(),
        ];
        if !refusal.is_empty() {
            ui_state.scene_folders.draft = "D:\\VJ\\scenes".to_string();
        }
        ui_state.scene_folders.refusal = refusal.to_string();
        // The drop folder below it (D712): watching, or refused.
        ui_state.drop_folder.enabled = refusal.is_empty();
        ui_state.drop_folder.draft = "D:\\Downloads\\shaders".to_string();
        ui_state.drop_folder.refused = !refusal.is_empty();
        ui_state.drop_folder.note = if refusal.is_empty() {
            "Watching D:\\Downloads\\shaders. New exports are imported and new scenes listed."
                .to_string()
        } else {
            "Not watching: D:\\Downloads\\shaders is not a folder.".to_string()
        };
    }
    if scenario.browser_selected || scenario.tagging {
        ui_state.browser.selected = Some(if scenario.synesthesia {
            scenario.scenes
        } else {
            2
        });
    }
    if scenario.ordered {
        ui_state.browser.sort = crate::library::SortKey::Author;
        ui_state.browser.descending = true;
        ui_state.browser.filter = crate::library::HealthFilter::Favourites;
        for name in ["02-scene-1", "03-scene-2", "04-scene-3"] {
            ui_state.browser.toggle_favourite(name);
        }
    }
    if scenario.loads_at_once {
        ui_state.hand_load_asks = false;
    }
    if scenario.modified_preset {
        let mut saved = controls()?;
        saved.set(0, None, &[1.9]);
        ui_state.preset_baseline = Some((
            "Slow burn".to_string(),
            crate::ui::control_undo::Snapshot::take("01-aurora", &saved),
        ));
    }
    if scenario.picked {
        ui_state.browser.picked = vec![0, 1, 2];
        ui_state.browser.selected = Some(0);
    }
    if scenario.synesthesia {
        ui_state.synesthesia.note = "4 scenes from C:\\Program Files (x86)\\Synesthesia and \
                                     your scene folder in its settings. Its own are read-only."
            .to_string();
    }
    if scenario.tagging {
        let draft = |scene: &str| {
            Some(crate::ui::tags::TagDraft {
                scene: scene.to_string(),
                text: "dark, tunnel, audio reactive, 3d".to_string(),
            })
        };
        ui_state.tag_draft = draft("01-scene-0");
        ui_state.import_tag_draft = draft("01-scene-0");
        ui_state.browser_tag_draft = draft("03-scene-2");
    }
    if scenario.generate {
        playlist_ui.generate_open = true;
        playlist_ui.form.exclude = "tunnel, heavy".to_string();
        let snapshot = crate::show::generate::snapshot(&library);
        let spec = playlist_ui.form.spec().map_err(anyhow::Error::msg)?;
        playlist_ui.excluded = crate::show::generate::excluded(&snapshot, &spec);
        playlist_ui.preview =
            Some(strobe_playlist::generate(&snapshot, &spec).map_err(|error| error.to_string()));
    }
    let mut map_ui = MapUi {
        key_capture: scenario.macro_capture,
        ..MapUi::default()
    };
    if scenario.map_open {
        map_ui.selected = Some(0);
        map_ui.selected_macro = Some(1);
        map_ui.add.open = true;
        map_ui.add.as_macro = true;
    }
    let bindings = crate::commands::Bindings::default();
    let mut remote = sample_remote(scenario.mapped)?;
    if scenario.gamepads {
        plug_in_gamepads(&mut remote);
        map_ui.selected = Some(0);
    }
    if let Some(fader_first) = scenario.wide_conflict {
        meet_a_wide_fader(&mut remote.engine, fader_first);
    }
    if scenario.extra_fields {
        use crate::senders::{SenderKind, SenderPref};
        ui_state.sharing.live.senders = [1, 2]
            .map(|id| SenderPref {
                id,
                kind: SenderKind::Ndi,
                ndi_groups: "Public".to_string(),
                ndi_fps: 24,
                ..SenderPref::default()
            })
            .to_vec();
        ui_state.sharing.live.size = Some([800, 600]);
        for mapping in &mut remote.engine.mappings {
            mapping.encoder = strobe_io::mapping::Encoder::SignBit;
        }
    }
    let starts_again = scenario.starts_again.map(|ended| {
        use crate::show::run::{ended_text, finished_text};
        if ended {
            ended_text("Friday at the Lantern", Some("22:00"))
        } else {
            finished_text(Some("22:00"))
        }
    });
    let presets = vec!["Slow burn".to_string(), "Peak".to_string()];
    let sample_show_state = scenario
        .playlist
        .then(|| sample_show(&library, scenario.shader_cue, scenario.recording))
        .transpose()?;
    let generated = scenario
        .generated
        .then(|| sample_generated(scenario.unmeasured));
    let mut editor_doc =
        (scenario.panes.contains(&Pane::Editor) && !scenario.editor_empty).then(sample_doc);
    if scenario.pinned
        && let Some(doc) = editor_doc.as_mut()
    {
        pin_sample(doc)?;
    }
    let playing_dir = std::path::PathBuf::from("scenes/01-aurora.synScene");
    if scenario.editor_invalid
        && let Some(doc) = editor_doc.as_mut()
    {
        if let Some(tab) = doc.tabs.get_mut(1) {
            tab.text = "{ \"TITLE\": \"Aurora\"\n  \"WIDTH\": 640 }".to_string();
        }
        doc.invalid = doc.check().err();
        assert!(
            doc.invalid.is_some(),
            "the sample scene.json must not parse"
        );
    }
    let generate_panel = GeneratePanel {
        running: scenario.generating.then_some(("01-scene-0", 12.0)),
        outcome: generated.as_ref(),
        authored: false,
        read_only: false,
    };
    let recoveries: Vec<(String, String)> = if scenario.recovered {
        use crate::onair::{Told, recovered_text};
        let scene = || "a-scene-with-a-long-name-for-a-narrow-pane".to_string();
        vec![
            (
                "21:04".to_string(),
                recovered_text(&Told::Once(scene()), 0.4, true),
            ),
            (
                "21:05".to_string(),
                recovered_text(&Told::SetAside(scene()), 0.3, true),
            ),
        ]
    } else {
        Vec::new()
    };
    let mut palettes = sample_palettes(scenario.palettes_open);
    let lan_view = sample_lan(scenario.lan, scenario.desktop_access);
    let mut lan_address = String::new();
    let projector_view = crate::projectors::ProjectorView::default();
    let mut projector_form = crate::projectors::Form::default();
    // Two Strobes on the LAN for the Remote page to list (D468).
    let found = if scenario.lan {
        vec![
            strobe_remote::discovery::Found {
                id: "a".into(),
                name: "FOH-LAPTOP".into(),
                addr: std::net::SocketAddr::from(([192, 168, 1, 31], 47812)),
                desktop: true,
                seen: std::time::Instant::now(),
            },
            strobe_remote::discovery::Found {
                id: "b".into(),
                name: "BOOTH-PC".into(),
                addr: std::net::SocketAddr::from(([192, 168, 1, 32], 47812)),
                desktop: false,
                seen: std::time::Instant::now(),
            },
        ]
    } else {
        Vec::new()
    };
    let mut lan_port = "47812".to_string();
    let mut desktop_controller = crate::desktop::Controller::default();
    if scenario.reveal_connect {
        desktop_controller.reveal_form();
    }
    if scenario.trust_form {
        desktop_controller.use_trust = true;
        desktop_controller.trust_path = "C:\\Users\\you\\venue.trust".to_string();
    }
    let mut shell_state = ShellState::default();
    let mut actions = Vec::new();
    let mut all_actions = Vec::new();
    let mut shapes = Vec::new();
    let mut textures = egui::TexturesDelta::default();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(size.0, size.1));
    let mut stops: Vec<(egui::Id, Stop)> = Vec::new();
    let mut tree = None;
    let mut last_focus = None;
    let mut allocations = Vec::with_capacity(frames.len());
    let mut set_sent = false;
    let mut early = None;
    let mut queued = frames.into_iter();
    let mut pass_number = 0;
    loop {
        let next = match driver.as_mut() {
            Some(driver) => driver(
                &mut ui_state,
                editor_doc.as_mut(),
                &Seen {
                    shapes: &shapes,
                    tree: tree.as_ref(),
                    actions: &actions,
                },
            ),
            None => Ok(queued.next()),
        };
        // A texture delta dropped on the way out panics over the failure.
        let next = next.inspect_err(|_| textures.clear())?;
        let Some(mut events) = next else {
            break;
        };
        actions.clear();
        if scenario.accept_at == Some(pass_number)
            && let Some(doc) = editor_doc.as_mut()
        {
            let reply = crate::assistant::reply::parse(
                "FILE: scene.json\n<<<<<<< SEARCH\n{ \"TITLE\": \"Aurora\" }\n=======\n\
                 { \"TITLE\": \"Sunrise\" }\n>>>>>>> REPLACE",
            );
            let accepted = crate::assistant::Proposal::new(doc, &reply).accept(doc);
            assert_eq!(accepted.written, ["scene.json"], "accepted");
        }
        if let Some((bar, to)) = scenario.screen_reader_sets
            && !set_sent
            && let Some((id, _)) = tree
                .as_ref()
                .and_then(|tree: &egui::accesskit::TreeUpdate| {
                    tree.nodes.iter().find(|(_, node)| {
                        node.role() == egui::Role::Slider
                            && node.label().is_some_and(|l| l.eq_ignore_ascii_case(bar))
                    })
                })
        {
            set_sent = true;
            events.push(egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::SetValue,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: *id,
                    data: Some(egui::accesskit::ActionData::NumericValue(to)),
                },
            ));
        }
        if let Some(entry) = scenario.focus_card.and_then(|i| library.entries.get(i)) {
            // The id the card registers (browser::card), so it holds the
            // keyboard focus as a Tab to it would leave it.
            let id = egui::Id::unique(("scene-card", &entry.name, entry.dir.as_path()));
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
        let mut model = Model {
            ui: &mut ui_state,
            library: &library,
            health: &health,
            library_rev: 1,
            thumbnails: None,
            scan_error: None,
            playing: scenario.playing.then_some(playing_index),
            scene_title: if scenario.playing { "Aurora Field" } else { "" },
            scene_transitions: scenario.playing,
            controls: scenario.playing.then_some(&mut bank),
            staged_controls: scenario
                .staged_controls
                .then_some(crate::ui::StagedControls {
                    index: 2,
                    name: "03-scene-2",
                    bank: &mut staged_bank,
                }),
            media: scenario.playing.then_some(crate::ui::MediaPanel {
                showing: Some(std::path::Path::new("loops/rain")),
                from: crate::ui::MediaFrom::Chosen,
                loading: false,
                read: true,
                chosen: true,
            }),
            meta: scenario.playing.then_some(&mut meta_bank),
            palettes: &mut palettes,
            palette: scenario.palettes_open.then_some("Ember"),
            preview: (scenario.playing && !scenario.preview_paused).then_some(image),
            preview_paused: scenario.preview_paused,
            remote_controlled: scenario.controlled,
            warnings: crate::ui::model::WarningsPanel::default(),
            recoveries: &recoveries,
            scene_preview: scenario.previewing.then_some(ScenePreview {
                index: 2,
                name: "03-scene-2",
                image,
            }),
            deck: crate::ui::DeckPanel {
                can_mix: scenario.playing,
                controls_staged: scenario.staged_controls,
                mix: scenario.deck_mix,
                ..crate::ui::DeckPanel::default()
            },
            loading: scenario.loading.then_some("02-scene-1"),
            failure: scenario.failed.then_some(FailurePanel {
                scene: "02-scene-1",
                summary: "main.glsl:42: unknown identifier `foo`",
                kept: scenario.playing.then_some("01-scene-0"),
            }),
            drop_hint: None,
            notice: if scenario.on_synesthesia {
                Some(NoticePanel {
                    tone: Tone::Warning,
                    text: "01-scene-0 is Synesthesia's own and read-only. Copy it to your \
                           library to tag it.",
                    offer: Some(Offer {
                        label: crate::ui::tags::COPY_LABEL,
                        action: &copy_action,
                    }),
                })
            } else if let Some(text) = starts_again.as_deref() {
                Some(NoticePanel {
                    tone: if scenario.starts_again == Some(true) {
                        Tone::Info
                    } else {
                        Tone::Warning
                    },
                    text,
                    offer: None,
                })
            } else {
                (scenario.notice || scenario.long_notice).then_some(NoticePanel {
                    tone: Tone::Info,
                    text: if scenario.long_notice {
                        "The graphics context was lost and rebuilt on ANGLE in 181 ms. Two \
                         frames were dropped, the scene was reloaded from its folder and its \
                         controls kept their values; the output window stayed where it was. If \
                         it happens again in the next minute the app stays on ANGLE until you \
                         restart it, which is slower on this machine but does not lose the \
                         context."
                    } else {
                        "The graphics context was lost and rebuilt on ANGLE in 181 ms."
                    },
                    offer: None,
                })
            },
            transport: TransportPanel {
                paused: scenario.paused,
                can_pause: scenario.playing && !scenario.playlist,
                now: scenario.playing.then_some("01-scene-0"),
                next: (scenario.scenes > 1).then_some("02-scene-1"),
                next_note: (scenario.scenes > 1 && scenario.playlist).then_some("Dim the house"),
                cue: scenario.playlist.then_some(CueTransport {
                    index: 1,
                    total: 3,
                    section: "Morning",
                    elapsed: 41.0,
                    remaining: Some(139.0),
                    held: !scenario.recording,
                    recording: scenario.recording,
                    transition: (!scenario.recording).then_some(0.4),
                    waiting: None,
                }),
                scene_time: 41.0,
                blackout: scenario.blackout,
                can_step: scenario.scenes > 1,
                back: scenario.back.then_some("04-scene-3"),
                browsed: scenario.ordered,
            },
            console: &console,
            stats: &stats,
            render_scale: &mut scale,
            monitors: &monitors,
            output_monitor: Some(0),
            output_visible: scenario.output_visible && !scenario.output_minimised,
            output_minimised: scenario.output_minimised,
            fullscreen: scenario.output_fullscreen,
            maximized: false,
            gl_summary: "native | llvmpipe | 4.5 Mesa",
            audio: AudioPanel {
                source: if scenario.audio_live {
                    "live: Default input"
                } else {
                    "no input device"
                },
                live: scenario.audio_live,
                playing: scenario.audio_live,
                response: &mut response,
                window: scenario.window,
                window_now: [0.7, 0.4],
                spectrum: &spectrum,
                sample_rate: 48_000.0,
                drops: strobe_audio::response::Sensitivity::Normal,
                songs: strobe_audio::response::Sensitivity::Normal,
                can_capture: scenario.audio_capture,
                devices: &[],
                choice: &choice,
                reactivity: &mut reactivity,
                speed: &mut speed,
                bpm: 128.0,
                input_rms: 0.05,
                channels: strobe_audio::capture::ChannelPick::All,
                delay: &mut delay,
                tempo_source: crate::audio::TempoSource::Auto,
                manual_bpm: 120.0,
                round_taps: false,
                tempo_reading: strobe_audio::TempoReading::Auto,
                midi_bpm: None,
            },
            script: script.as_ref(),
            perf: PerfPanel {
                adaptive: true,
                has_timer: true,
                gpu_ms: Some(2.1),
                budget_ms: 16.7,
                scale: 0.85,
                display: crate::display_wake::Reading::On,
            },
            picking: false,
            import: ImportPanel {
                text: &mut import_text,
                status: &status,
                replace_title: scenario.replace.then_some("fractal-tunnel"),
                busy: false,
                drop_hover: false,
                imported_playing: scenario.imported,
                imported: scenario.imported.then_some(0),
                generating: scenario.generating,
                results: &import_results,
                listener: ListenerPanel {
                    enabled: false,
                    state: "Off",
                    failed: false,
                    token: None,
                },
            },
            playlist: PlaylistPanel {
                ui: &mut playlist_ui,
                show: sample_show_state.as_ref(),
            },
            remote: RemotePanel {
                ui: &mut map_ui,
                remote: &mut remote,
                presets: if scenario.playing { &presets } else { &[] },
                active_preset: scenario.playing.then_some("Slow burn"),
                scene_name: scenario.playing.then_some("01-aurora"),
                bindings: &bindings,
            },
            generate: generate_panel,
            editor: EditorPanel {
                doc: editor_doc.as_mut(),
                playing_dir: scenario.editor_empty.then_some(playing_dir.as_path()),
                read_only: scenario.on_synesthesia,
            },
            lan: LanPanel {
                desktop_enabled: scenario.desktop_access,
                controller: &mut desktop_controller,
                view: &lan_view,
                address: &mut lan_address,
                port: &mut lan_port,
                found: &found,
            },
            projectors: crate::ui::model::ProjectorPanel {
                view: &projector_view,
                form: &mut projector_form,
            },
        };
        let input = crate::ui::testing::input(screen.size(), events);
        let mut ran = None;
        let counted = allocation_counter::measure(|| {
            ran = Some(crate::ui::testing::run_keeping(
                &ctx,
                input,
                |ui| show(ui, &mut shell_state, &mut model, &mut actions),
                &mut textures,
            ));
        });
        let Some(pass) = ran else {
            anyhow::bail!("the pass did not run");
        };
        allocations.push(counted.count_total);
        // A Tab moves the focus at the end of a pass, so the widget draws
        // itself focused (its ring) only in the passes after the focus
        // first shows here.
        let focus = ctx.memory(egui::Memory::focused);
        if let Some(id) = focus
            && Some(id) == last_focus
            && let Some(response) = ctx.read_response(id)
        {
            // Judged again each frame the focus stays, so a widget below a
            // scroll area's edge is judged once the area has brought it
            // into view.
            if stops.last().map(|(stop, _)| *stop) == Some(id) {
                stops.pop();
            }
            let (name, role) = pass
                .accesskit
                .as_ref()
                .map_or((None, None), |tree| accessible_name(tree, id));
            stops.push((
                id,
                Stop {
                    name,
                    role,
                    rect: response.rect,
                    ringed: ringed(&pass.shapes, response.rect),
                    beside: words_beside(&pass.shapes, response.rect),
                },
            ));
        }
        last_focus = focus;
        if early_at == Some(pass_number + 1) {
            early = Some(Early {
                shapes: pass.shapes.clone(),
                used: ctx.globally_used_rect(),
            });
        }
        tree = pass.accesskit.or(tree);
        shapes = pass.shapes;
        all_actions.extend(actions.iter().cloned());
        pass_number += 1;
    }
    let open_panes = Pane::ALL
        .into_iter()
        .filter(|pane| ui_state.panes.is_open(*pane))
        .collect();
    let live_modified = crate::ui::control_undo::modified(&bank);
    let staged_modified = crate::ui::control_undo::modified(&staged_bank);
    Ok(Drawn {
        llm_untouched: ui_state.llm.untouched(),
        early,
        live_modified,
        staged_modified,
        reactions: bank
            .reactions()
            .filter_map(|(index, reaction)| Some((bank.defs().get(index)?.name.clone(), *reaction)))
            .chain(meta_bank.reactions().filter_map(|(index, reaction)| {
                Some((meta_bank.defs().get(index)?.name.clone(), *reaction))
            }))
            .collect(),
        ctx,
        actions,
        all_actions,
        shapes,
        open_panes,
        main: ui_state.panes.shown_in(crate::workspace::Dock::Main),
        textures,
        stops: stops.into_iter().map(|(_, stop)| stop).collect(),
        tree,
        allocations,
    })
}

/// The control window's main states with a scene playing and macros on
/// the strip, and the most heap allocations a steady frame of each may make
/// on the UI thread (D800).
///
/// The ceilings are what the states measured once Strobe's own per-frame
/// allocations were gone, on the grouped sections of D820 (docs/BENCHMARKS.md,
/// 2026-12-10): the worst steady frame plus about 20. That is less than any
/// one cache costs when it stops hitting (a spacing style is about 14 a row
/// that sets one, the display names two a row, the strip's evaluation about
/// 70),
/// so a cache that misses every frame fails here. Nearly all of what is
/// left is egui's own: an owned string per label, a layout job per piece of
/// text, a child `Ui` per scope. A new `format!`, `collect` or cloned list
/// on the paint path shows up here first. A ceiling that an egui upgrade
/// breaks is re-measured with
/// `cargo test -p strobe-app --lib steady_frames -- --nocapture` and the
/// new numbers recorded in BENCHMARKS.md, not raised blindly.
const STEADY_STATES: [(&str, Scenario, u64); 5] = [
    (
        "Perform",
        Scenario {
            name: "perform, steady",
            panes: &[Pane::Inspector],
            mapped: true,
            ..BASE
        },
        1005,
    ),
    (
        "Library",
        Scenario {
            name: "library, steady",
            mapped: true,
            ..BASE
        },
        1340,
    ),
    (
        "Playlist",
        Scenario {
            name: "playlist, steady",
            panes: &[Pane::Inspector, Pane::Playlist],
            playlist: true,
            mapped: true,
            ..BASE
        },
        1315,
    ),
    (
        "Settings",
        Scenario {
            name: "settings, steady",
            panes: &[Pane::Settings],
            mapped: true,
            ..BASE
        },
        1220,
    ),
    (
        "Editor",
        Scenario {
            name: "editor, steady",
            panes: &[Pane::Inspector, Pane::Editor],
            pinned: true,
            mapped: true,
            ..BASE
        },
        1206,
    ),
];

/// Set in the child process that [`steady_frames_stay_under_their_allocation_ceilings`]
/// starts. Set it by hand to run the measurement in place, e.g. under
/// valgrind's DHAT (docs/BENCHMARKS.md).
const ISOLATED: &str = "STROBE_STEADY_FRAMES_ISOLATED";

/// Runs the test below alone in a child process and fails with its output
/// unless it passed.
///
/// egui, in a debug build, keeps one process-wide map from each `Id` to the
/// text that made it (`egui::id::id_source`). Every pass of any `Context`
/// in the process ticks its generation, and once the map holds over 10,000
/// entries it drops those not seen within the last two generations. With the
/// suite's tests drawing in parallel, a frame here would sometimes find its
/// ids dropped and make them again (a `format!` each): 230 to 1,200 extra
/// allocations in one steady frame, at no fixed frame, only under load
/// (D865). A process of its own has no other passes, so the count is the
/// same every run.
fn run_isolated(test: &str) -> Result<()> {
    let exe = std::env::current_exe()?;
    let out = std::process::Command::new(exe)
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(ISOLATED, "1")
        .output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    anyhow::ensure!(
        out.status.success() && stdout.contains("1 passed"),
        "{test} failed in its own process:\n{stdout}\n{stderr}"
    );
    // Show what the child measured, as running it in place would.
    eprint!("{stderr}");
    Ok(())
}

#[test]
fn steady_frames_stay_under_their_allocation_ceilings() -> Result<()> {
    if std::env::var_os(ISOLATED).is_none() {
        return run_isolated("ui::shell_tests::steady_frames_stay_under_their_allocation_ceilings");
    }
    // The first frames build fonts, caches and egui's memory; the ones
    // after the warm-up must all be alike.
    const FRAMES: usize = 40;
    const WARM: usize = 20;
    for (state, scenario, ceiling) in STEADY_STATES {
        let drawn = draw(scenario, (1366.0, 768.0), FRAMES)?;
        let steady = drawn.allocations.get(WARM..).unwrap_or_default();
        let most = steady.iter().copied().max().unwrap_or(0);
        let least = steady.iter().copied().min().unwrap_or(0);
        eprintln!("{state}: {least}..={most} allocations a steady frame (ceiling {ceiling})");
        assert_eq!(steady.len(), FRAMES - WARM, "{state}: every frame counted");
        assert!(
            most <= ceiling,
            "{state}: a steady frame made {most} heap allocations, over its ceiling of \
             {ceiling}. Something on the paint path allocates every frame again \
             (D800): find it with valgrind's DHAT (docs/BENCHMARKS.md)."
        );
        // Steady means steady: a frame that allocates more each time is a
        // list that grows. egui does some housekeeping every few frames (9
        // allocations when measured), so the spread has a fixed allowance,
        // not one that scales with the count.
        const SPREAD: u64 = 24;
        assert!(
            most - least <= SPREAD,
            "{state}: steady frames ranged {least} to {most} allocations, more \
             than {SPREAD} apart"
        );
    }
    Ok(())
}

#[test]
fn an_idle_frame_asks_for_no_actions() -> Result<()> {
    for scenario in scenarios() {
        let drawn = draw(scenario, (1440.0, 900.0), 3)?;
        assert!(
            drawn.actions.is_empty(),
            "{} produced actions with nobody touching it: {:?}",
            scenario.name,
            drawn.actions
        );
    }
    Ok(())
}

/// A key press, with modifiers.
fn press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Ctrl+K.
fn ctrl_k() -> egui::Event {
    press(egui::Key::K, egui::Modifiers::COMMAND)
}

/// Typing `text`.
fn typed(text: &str) -> egui::Event {
    egui::Event::Text(text.to_owned())
}

/// Ctrl+K, then (a frame later, once the field has focus) `text`, then
/// Enter, then a quiet frame.
fn palette_run(text: &str) -> Vec<Vec<egui::Event>> {
    vec![
        vec![ctrl_k()],
        Vec::new(),
        vec![typed(text)],
        vec![press(egui::Key::Enter, egui::Modifiers::NONE)],
        Vec::new(),
    ]
}

/// A key let go.
fn release(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn a_macro_key_drives_its_macro_while_held() -> Result<()> {
    let drawn = draw_events(
        Scenario {
            mapped: true,
            ..BASE
        },
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::Q, egui::Modifiers::NONE)],
            Vec::new(),
            vec![release(egui::Key::Q)],
        ],
    )?;
    let keys: Vec<&Action> = drawn
        .all_actions
        .iter()
        .filter(|a| matches!(a, Action::MacroKey { .. }))
        .collect();
    assert!(
        matches!(
            keys.as_slice(),
            [
                Action::MacroKey { down: true, .. },
                Action::MacroKey { down: false, .. }
            ]
        ),
        "down then up: {:?}",
        drawn.all_actions
    );
    Ok(())
}

/// The macro edges among `actions`, as `true` for down.
fn macro_edges(actions: &[Action]) -> Vec<bool> {
    actions
        .iter()
        .filter_map(|action| {
            if let Action::MacroKey { down, .. } = action {
                Some(*down)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn a_window_that_loses_focus_lets_its_held_macros_go() -> Result<()> {
    // Q is held and the window loses focus (Alt+Tab, a click on the
    // output). macOS and Wayland report no release for it, and egui only
    // forgets the key, so without this the macro stays up (D401).
    let drawn = draw_events(
        Scenario {
            mapped: true,
            ..BASE
        },
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::Q, egui::Modifiers::NONE)],
            Vec::new(),
            vec![egui::Event::WindowFocused(false)],
            Vec::new(),
        ],
    )?;
    assert_eq!(
        macro_edges(&drawn.all_actions),
        [true, false],
        "down, then up on focus loss: {:?}",
        drawn.all_actions
    );
    // Windows and X11 send the release as well: still one release.
    let drawn = draw_events(
        Scenario {
            mapped: true,
            ..BASE
        },
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::Q, egui::Modifiers::NONE)],
            vec![release(egui::Key::Q), egui::Event::WindowFocused(false)],
            Vec::new(),
        ],
    )?;
    assert_eq!(
        macro_edges(&drawn.all_actions),
        [true, false],
        "one release, not two: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn a_macro_release_is_never_dropped_in_a_crowded_frame() -> Result<()> {
    // Q is held; then one frame carries more key edges than a frame
    // handles (a stalled control frame, a remote batch) with Q's release
    // last. Presses past the cap may go; the release may not (D402).
    let crowd = [
        egui::Key::A,
        egui::Key::C,
        egui::Key::D,
        egui::Key::G,
        egui::Key::H,
        egui::Key::I,
        egui::Key::J,
        egui::Key::M,
        egui::Key::N,
    ];
    let mut busy: Vec<egui::Event> = crowd
        .iter()
        .map(|key| press(*key, egui::Modifiers::NONE))
        .collect();
    busy.push(release(egui::Key::Q));
    let drawn = draw_events(
        Scenario {
            mapped: true,
            ..BASE
        },
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::Q, egui::Modifiers::NONE)],
            busy,
            Vec::new(),
        ],
    )?;
    assert_eq!(
        macro_edges(&drawn.all_actions),
        [true, false],
        "the release past the cap still lets the macro go: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn a_macro_key_let_go_while_a_text_field_has_focus_still_lets_the_macro_go() -> Result<()> {
    // Q is held (the macro goes up), Ctrl+K opens the palette, whose field
    // takes focus, and Q is let go while the field has it.
    let drawn = draw_events(
        Scenario {
            mapped: true,
            ..BASE
        },
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::Q, egui::Modifiers::NONE)],
            Vec::new(),
            vec![ctrl_k()],
            Vec::new(),
            vec![release(egui::Key::Q)],
            Vec::new(),
        ],
    )?;
    let keys: Vec<&Action> = drawn
        .all_actions
        .iter()
        .filter(|a| matches!(a, Action::MacroKey { .. }))
        .collect();
    assert!(
        matches!(
            keys.as_slice(),
            [
                Action::MacroKey { down: true, .. },
                Action::MacroKey { down: false, .. }
            ]
        ),
        "the release reaches the macro, or it stays up: {:?}",
        drawn.all_actions
    );
    // A press into the field is typing, never a macro.
    let typing = draw_events(
        Scenario {
            mapped: true,
            ..BASE
        },
        (1440.0, 900.0),
        vec![
            vec![ctrl_k()],
            Vec::new(),
            vec![press(egui::Key::Q, egui::Modifiers::NONE), typed("q")],
            vec![release(egui::Key::Q)],
            Vec::new(),
        ],
    )?;
    assert!(
        !typing
            .all_actions
            .iter()
            .any(|a| matches!(a, Action::MacroKey { .. })),
        "Q typed into the palette drives no macro: {:?}",
        typing.all_actions
    );
    Ok(())
}

#[test]
fn a_key_pressed_while_capturing_rebinds_and_fires_nothing() -> Result<()> {
    let scenario = Scenario {
        capturing: Some(crate::commands::CommandId::TapTempo),
        panes: &[Pane::Settings],
        ..BASE
    };
    let drawn = draw_events(
        scenario,
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::B, egui::Modifiers::COMMAND)],
            Vec::new(),
        ],
    )?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetHotkey {
            command: crate::commands::CommandId::TapTempo,
            chord: Some(crate::commands::Chord::command(crate::commands::Key::B)),
            steal: false,
        }],
        "Ctrl+B becomes tap tempo's new key; nothing else runs"
    );
    let cancelled = draw_events(
        Scenario {
            capturing: Some(crate::commands::CommandId::TapTempo),
            panes: &[Pane::Settings],
            ..BASE
        },
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::Escape, egui::Modifiers::NONE)],
            vec![press(egui::Key::B, egui::Modifiers::NONE)],
        ],
    )?;
    assert_eq!(
        cancelled.all_actions,
        vec![Action::SetBlackout(true)],
        "Esc cancels without closing a pane; the next B is blackout again"
    );
    Ok(())
}

#[test]
fn a_capture_whose_field_is_gone_gives_the_keyboard_back() -> Result<()> {
    // Change was clicked for tap tempo, then the Settings pane was closed
    // with its own button before a key came: the field that waited for the
    // key is no longer drawn, so nothing can end the capture there.
    let settings_closed = Scenario {
        capturing: Some(crate::commands::CommandId::TapTempo),
        ..BASE
    };
    let drawn = draw_events(
        settings_closed,
        (1440.0, 900.0),
        vec![vec![press(egui::Key::B, egui::Modifiers::NONE)], Vec::new()],
    )?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetBlackout(true)],
        "B is blackout again, not a dead key"
    );
    // The same for a macro's key, Set and then the macro deselected (or
    // MAP closed).
    let macro_deselected = Scenario {
        macro_capture: Some(1),
        mapped: true,
        ..BASE
    };
    let drawn = draw_events(
        macro_deselected,
        (1440.0, 900.0),
        vec![vec![press(egui::Key::B, egui::Modifiers::NONE)], Vec::new()],
    )?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetBlackout(true)],
        "B is blackout again after a macro's key capture lost its field"
    );
    Ok(())
}

#[test]
fn the_palette_runs_a_command_by_name() -> Result<()> {
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("black"))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetBlackout(true)],
        "Ctrl+K, \"black\", Enter is the same as pressing B"
    );
    Ok(())
}

#[test]
fn typing_in_the_palette_never_fires_a_shortcut() -> Result<()> {
    // B is Blackout and T is Tap tempo; typed into the palette they are
    // letters, and the arrows move the highlight instead of the scene.
    let frames = vec![
        vec![ctrl_k()],
        Vec::new(),
        vec![
            press(egui::Key::B, egui::Modifiers::NONE),
            typed("b"),
            press(egui::Key::T, egui::Modifiers::NONE),
            typed("t"),
            press(egui::Key::ArrowRight, egui::Modifiers::NONE),
            press(egui::Key::ArrowDown, egui::Modifiers::NONE),
        ],
        Vec::new(),
    ];
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert!(
        drawn.all_actions.is_empty(),
        "nothing runs while typing; got {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn escape_closes_the_palette_and_gives_the_keyboard_back() -> Result<()> {
    let frames = vec![
        vec![ctrl_k()],
        Vec::new(),
        vec![typed("hold")],
        vec![press(egui::Key::Escape, egui::Modifiers::NONE)],
        Vec::new(),
        vec![press(egui::Key::B, egui::Modifiers::NONE)],
    ];
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetBlackout(true)],
        "Escape ran nothing, and B afterwards is a shortcut again"
    );
    assert_eq!(
        drawn.open_panes,
        vec![Pane::Browser, Pane::Inspector],
        "Escape closed the palette, not the panes behind it"
    );
    Ok(())
}

#[test]
fn ctrl_k_toggles_the_palette() -> Result<()> {
    let frames = vec![
        vec![ctrl_k()],
        Vec::new(),
        vec![ctrl_k()],
        Vec::new(),
        vec![press(egui::Key::B, egui::Modifiers::NONE)],
    ];
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetBlackout(true)],
        "the second Ctrl+K closed it, so B is Blackout again"
    );
    Ok(())
}

#[test]
fn an_unavailable_command_is_listed_but_does_not_run() -> Result<()> {
    // BASE has no playlist, so Hold needs one.
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("hold"))?;
    assert!(
        drawn.all_actions.is_empty(),
        "Hold without a playlist does nothing; got {:?}",
        drawn.all_actions
    );
    let with_playlist = Scenario {
        playlist: true,
        ..BASE
    };
    let drawn = draw_events(with_playlist, (1440.0, 900.0), palette_run("hold"))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::ToggleHold],
        "with a playlist it runs"
    );
    Ok(())
}

#[test]
fn the_palette_opens_panes_and_survives_an_empty_result() -> Result<()> {
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("show mappings"))?;
    assert!(
        drawn.open_panes.contains(&Pane::Map),
        "the Mappings pane opened; open: {:?}",
        drawn.open_panes
    );
    let drawn = draw_events(BASE, (640.0, 480.0), palette_run("qqqq"))?;
    assert!(
        drawn.all_actions.is_empty(),
        "no match, and Enter on nothing does nothing"
    );
    Ok(())
}

#[test]
fn the_palette_loads_previews_and_applies_presets_by_name() -> Result<()> {
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("03-scene-2"))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::Load(2)],
        "a scene's name, then Enter, loads it"
    );
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("preview 04"))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::Preview(3)],
        "Preview and part of the name previews it"
    );
    assert!(
        drawn.open_panes.contains(&Pane::Browser),
        "the browser opens to show the preview; open: {:?}",
        drawn.open_panes
    );
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("peak"))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::RecallPreset("Peak".to_string())],
        "a preset of the playing scene is applied"
    );
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("01-scene-0"))?;
    assert!(
        drawn.all_actions.is_empty(),
        "the playing scene is listed but not loaded again; got {:?}",
        drawn.all_actions
    );
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("black"))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetBlackout(true)],
        "an exact command still comes before every scene"
    );
    Ok(())
}

/// Paints `drawn` on a headless GL context and writes it to `path` as a PNG.
/// Returns false (after saying why) when there is no headless context.
fn shoot(drawn: &mut Drawn, size: (f32, f32), path: &std::path::Path) -> Result<bool> {
    let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
        Ok(headless) => headless,
        Err(error) => {
            strobe_gfx::skip::note(format_args!(
                "no headless context for a screenshot ({error})"
            ));
            return Ok(false);
        }
    };
    let gl = headless.gl();
    let (width, height) = (size.0.round() as i32, size.1.round() as i32);
    let target = gl
        .texture_2d(
            width,
            height,
            strobe_gfx::gl::Format::Rgba8,
            strobe_gfx::gl::Sampling::LINEAR_CLAMP,
            None,
        )
        .map_err(anyhow::Error::msg)?;
    let fbo = gl.framebuffer(&target).map_err(anyhow::Error::msg)?;
    let mut painter = egui_glow::Painter::new(gl.glow(), "", None, true)
        .map_err(|e| anyhow::anyhow!("egui painter: {e}"))?;
    let primitives = drawn.ctx.tessellate(drawn.shapes.clone(), 1.0);
    let screen = [width as u32, height as u32];
    gl.bind_framebuffer(Some(&fbo));
    painter.clear(screen, [0.0, 0.0, 0.0, 1.0]);
    painter.paint_and_update_textures(screen, 1.0, &primitives, &mut drawn.textures);
    let pixels = gl.read_rgba8(&fbo, width, height);
    painter.destroy();
    let row = width as usize * 4;
    let flipped: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    image::save_buffer(
        path,
        &flipped,
        width as u32,
        height as u32,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(true)
}

/// Installs the app's faces on `ctx` when the run is taking screenshots.
/// The app calls [`super::fonts::install`] at start-up; a bare context has
/// only egui's faces, which have none of the Material Symbols, so every
/// icon in a picture was a missing-glyph box. The assertions keep egui's
/// own metrics on every machine (the module header), so this is for
/// `STROBE_UI_SHOTS` runs only.
fn shot_fonts(ctx: &egui::Context) {
    if std::env::var_os("STROBE_UI_SHOTS").is_some() {
        super::fonts::install(ctx);
    }
}

/// Writes every scenario at every size, and at the logical sizes a 150%
/// display gives small windows, to the folder `STROBE_UI_SHOTS` names.
/// Without the variable it does nothing: it is for looking, and the
/// assertions above and below are the test.
#[test]
fn screenshots_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let sizes = SIZES.iter().copied().chain(SMALL_SIZES).chain(ZOOMED_SIZES);
    for size in sizes.clone() {
        for (name, how) in VIEWER_STATES {
            let mut drawn = draw_viewer(how, size, 8)?;
            let file = format!("{name}-{}x{}.png", size.0, size.1);
            if !shoot(&mut drawn, size, &dir.join(file))? {
                return Ok(());
            }
        }
    }
    for size in sizes {
        for scenario in scenarios() {
            // Enough frames for a drawer to finish fading in, so the picture
            // is the settled one.
            let mut drawn = draw(scenario, size, 20)?;
            let name = format!("{}-{}x{}.png", scenario.name, size.0, size.1);
            if !shoot(&mut drawn, size, &dir.join(name))? {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// The states the desktop viewer draws (D275), named for their pictures.
const VIEWER_STATES: [(&str, crate::desktop::Staged); 12] = [
    ("viewer live", crate::desktop::Staged::Live),
    (
        "viewer waiting for approval",
        crate::desktop::Staged::Waiting(12),
    ),
    (
        "viewer reconnecting",
        crate::desktop::Staged::Reconnecting(4),
    ),
    ("viewer host image paused", crate::desktop::Staged::Paused),
    (
        "viewer dropped by the host",
        crate::desktop::Staged::Dropped,
    ),
    (
        "viewer could not connect",
        crate::desktop::Staged::Unreachable,
    ),
    (
        "viewer approval timed out",
        crate::desktop::Staged::TimedOut,
    ),
    (
        "viewer reconnect timed out",
        crate::desktop::Staged::TimedOutReconnect,
    ),
    ("viewer pairing refused", crate::desktop::Staged::Refused),
    (
        "viewer trusted and live",
        crate::desktop::Staged::TrustedLive,
    ),
    (
        "viewer trusted and reconnecting",
        crate::desktop::Staged::Retrying(7),
    ),
    (
        "viewer trust file refused",
        crate::desktop::Staged::TrustRefused,
    ),
];

/// Draws the viewer in `how` at `size` for `frames` frames, as the app does
/// when a controller is active: it replaces the shell.
fn draw_viewer(how: crate::desktop::Staged, size: (f32, f32), frames: usize) -> Result<Drawn> {
    let ctx = egui::Context::default();
    shot_fonts(&ctx);
    crate::ui::theme::apply(
        &ctx,
        crate::palette::fallback(),
        crate::ui::theme::Density::Comfortable,
    );
    let mut controller = crate::desktop::Controller::staged("192.168.1.20:47812", how);
    let mut actions = Vec::new();
    let mut shapes = Vec::new();
    let mut textures = egui::TexturesDelta::default();
    for _ in 0..frames {
        actions.clear();
        let pass = crate::ui::testing::run_keeping(
            &ctx,
            crate::ui::testing::input(Vec2::new(size.0, size.1), Vec::new()),
            |ui| controller.show(ui, &mut actions),
            &mut textures,
        );
        shapes = pass.shapes;
    }
    Ok(Drawn {
        llm_untouched: true,
        early: None,
        live_modified: 0,
        reactions: Vec::new(),
        staged_modified: 0,
        ctx,
        all_actions: actions.clone(),
        actions,
        shapes,
        open_panes: Vec::new(),
        main: None,
        textures,
        stops: Vec::new(),
        tree: None,
        allocations: Vec::new(),
    })
}

#[test]
fn every_viewer_state_fits_every_size_without_text_over_text() -> Result<()> {
    let mut failures = Vec::new();
    for size in SIZES.iter().copied().chain(SMALL_SIZES) {
        for (name, how) in VIEWER_STATES {
            let drawn = draw_viewer(how, size, 4)?;
            assert!(!drawn.shapes.is_empty(), "{name} at {size:?} drew nothing");
            let used = drawn.ctx.globally_used_rect();
            assert!(
                used.max.x <= size.0 + 0.5 && used.max.y <= size.1 + 0.5,
                "{name} at {size:?} wants {used:?}: it overflows the window"
            );
            assert!(
                drawn.actions.is_empty(),
                "{name} at {size:?} asked for {:?} with nobody touching it",
                drawn.actions
            );
            let texts = texts(&drawn);
            for (i, (ia, a, ra)) in texts.iter().enumerate() {
                for (ib, b, rb) in texts.iter().skip(i + 1) {
                    let overlap = ra.intersect(*rb);
                    if !overlap.is_positive() || overlap.area() < 4.0 {
                        continue;
                    }
                    let covered = drawn
                        .shapes
                        .get(ia + 1..*ib)
                        .unwrap_or_default()
                        .iter()
                        .any(|between| opaque_over(between, overlap));
                    if !covered {
                        failures.push(format!(
                            "{name} at {size:?}: {a:?} {ra:?} overlaps {b:?} {rb:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} overlaps:\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

#[test]
fn the_palette_opens_the_connect_form_from_its_own_entry() -> Result<()> {
    let drawn = draw_events(BASE, (1440.0, 900.0), palette_run("control another"))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::ControlAnotherDesktop],
        "Ctrl+K, \"control another\", Enter"
    );
    Ok(())
}

#[test]
fn a_waiting_pairing_request_is_a_notice_in_perform_and_not_doubled_in_settings() -> Result<()> {
    let perform = Scenario {
        lan: true,
        panes: &[],
        ..BASE
    };
    let drawn = draw(perform, (1440.0, 900.0), 20)?;
    let rows: Vec<String> = texts(&drawn).into_iter().map(|(_, line, _)| line).collect();
    assert!(
        rows.iter()
            .any(|line| line.contains("Android at 192.168.1.31") && line.contains("New device")),
        "the request is named in Perform (L-17): {rows:?}"
    );
    assert!(
        rows.iter().any(|line| line == "Open") && rows.iter().any(|line| line == "Deny"),
        "with Open and Deny: {rows:?}"
    );
    let settings = Scenario {
        lan: true,
        panes: &[Pane::Settings],
        ..BASE
    };
    let drawn = draw(settings, (1440.0, 900.0), 20)?;
    let rows: Vec<String> = texts(&drawn).into_iter().map(|(_, line, _)| line).collect();
    let asking = rows
        .iter()
        .filter(|line| line.contains("Android at 192.168.1.31"))
        .count();
    assert_eq!(asking, 1, "the Remote page shows it once: {rows:?}");
    Ok(())
}

#[test]
fn the_connect_form_is_its_own_section_with_a_hint_not_a_value() -> Result<()> {
    let scenario = Scenario {
        lan: true,
        reveal_connect: true,
        panes: &[Pane::Settings],
        ..BASE
    };
    let drawn = draw(scenario, (1440.0, 900.0), 20)?;
    let rows: Vec<String> = texts(&drawn).into_iter().map(|(_, line, _)| line).collect();
    assert!(
        rows.iter()
            .any(|line| line.eq_ignore_ascii_case("Control another Strobe")),
        "its own Settings section: {rows:?}"
    );
    assert!(
        rows.iter().any(|line| line == "e.g. 192.168.1.20"),
        "the empty field hints at what to type: {rows:?}"
    );
    assert!(
        !rows.iter().any(|line| line == "192.168.1.20:47812"),
        "no address in the field that could be mistaken for a value: {rows:?}"
    );
    assert!(
        rows.iter().any(|line| line == "FOH-LAPTOP") && rows.iter().any(|line| line == "BOOTH-PC"),
        "the Strobes found on the network are listed (D468): {rows:?}"
    );
    Ok(())
}

#[test]
fn the_connect_form_asks_for_approval_or_proves_a_trust_file_and_never_wants_a_code() -> Result<()>
{
    let at = |trust_form| Scenario {
        lan: true,
        reveal_connect: true,
        trust_form,
        panes: &[Pane::Settings],
        ..BASE
    };
    let rows = |trust_form| -> Result<Vec<String>> {
        let drawn = draw(at(trust_form), (1440.0, 900.0), 20)?;
        Ok(texts(&drawn).into_iter().map(|(_, line, _)| line).collect())
    };
    let code = rows(false)?;
    assert!(
        code.iter().any(|line| line.contains("Use a trust file")),
        "the option is there, off: {code:?}"
    );
    assert!(
        !code.iter().any(|line| line.starts_with("Pairing code")),
        "a desktop needs no code (D468): {code:?}"
    );
    assert!(
        !code.iter().any(|line| line.starts_with("Trust file")),
        "off: no path field: {code:?}"
    );
    let trust = rows(true)?;
    assert!(
        trust.iter().any(|line| line.contains("venue.trust")),
        "on: the remembered path is in the field: {trust:?}"
    );
    assert!(
        !trust.iter().any(|line| line.starts_with("Pairing code")),
        "on: the code field is gone: {trust:?}"
    );
    assert!(
        trust
            .iter()
            .any(|line| line.contains("--remote-trust") || line.contains("never its contents")),
        "on: says what the host needs and what is remembered: {trust:?}"
    );
    Ok(())
}

#[test]
fn the_mappings_pane_opens_a_macros_and_a_mappings_options_under_their_rows() -> Result<()> {
    let scenario = Scenario {
        mapped: true,
        map_open: true,
        panes: &[Pane::Map],
        ..BASE
    };
    // Tall, so nothing is scrolled out of sight.
    let drawn = draw(scenario, (1440.0, 4000.0), 4)?;
    let lines: Vec<String> = texts(&drawn)
        .into_iter()
        .map(|(_, line, _)| line.trim().to_string())
        .collect();
    for wanted in [
        "Pin it as a macro too",
        "Also try",
        "Reach",
        "Glide",
        "Press at",
        "Curve",
        "Sources",
        "OSC input",
    ] {
        assert!(
            lines.iter().any(|line| line == wanted),
            "{wanted:?} is drawn: {lines:?}"
        );
    }
    Ok(())
}

#[test]
fn the_mappings_pane_lists_game_controllers_and_a_sticks_options() -> Result<()> {
    let scenario = Scenario {
        gamepads: true,
        panes: &[Pane::Map],
        ..BASE
    };
    let drawn = draw(scenario, (1440.0, 4000.0), 4)?;
    let lines: Vec<String> = texts(&drawn)
        .into_iter()
        .map(|(_, line, _)| line.trim().to_string())
        .collect();
    for wanted in [
        "Gamepads",
        "DualSense Wireless Controller",
        "Xbox Wireless Controller",
        "Push to move",
        "Speed",
        "Dead zone",
    ] {
        assert!(
            lines.iter().any(|line| line == wanted),
            "{wanted:?} is drawn: {lines:?}"
        );
    }
    // A stick that pushes never jumps, so there is no pickup to choose.
    assert!(
        !lines.iter().any(|line| line == "Takeover"),
        "no takeover for a stick that pushes: {lines:?}"
    );
    Ok(())
}

/// The Gamepads group and a stick's options, for the pull request. Writes
/// `gamepads.png` to the folder `STROBE_UI_SHOTS` names; without the
/// variable it does nothing.
#[test]
fn the_gamepads_picture_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let size = (1100.0, 1500.0);
    let scenario = Scenario {
        gamepads: true,
        panes: &[Pane::Map],
        ..BASE
    };
    let mut drawn = draw(scenario, size, 20)?;
    shoot(&mut drawn, size, &PathBuf::from(dir).join("gamepads.png"))?;
    Ok(())
}

#[test]
fn the_ai_settings_page_draws_its_rows_and_an_address_only_where_one_is_given() -> Result<()> {
    use crate::ui::settings::SettingsPage;
    crate::ui::form::ROWS.with_borrow_mut(Vec::clear);
    let scenario = Scenario {
        settings_page: Some(SettingsPage::Ai),
        panes: &[Pane::Settings],
        ..BASE
    };
    let drawn = draw(scenario, (1600.0, 2400.0), 4)?;
    let lines: Vec<String> = texts(&drawn)
        .into_iter()
        .map(|(_, line, _)| line.trim().to_string())
        .collect();
    for wanted in [
        "AI provider",
        "API key",
        "Model",
        "List models",
        "Test connection",
    ] {
        assert!(
            lines.iter().any(|line| line == wanted),
            "{wanted:?} is drawn: {lines:?}"
        );
    }
    let rows = crate::ui::form::ROWS.with_borrow_mut(std::mem::take);
    assert!(
        !rows.iter().any(|row| row == "Server address"),
        "Anthropic has one address: {rows:?}"
    );
    Ok(())
}

/// The AI page is the only thing that reads the key store, starts a thread or
/// looks for an answer: a frame without it on screen does none of that.
#[test]
fn the_ai_settings_do_no_work_while_their_page_is_not_shown() -> Result<()> {
    use crate::ui::settings::SettingsPage;
    for (page, panes) in [
        (None, &[] as &[Pane]),
        (Some(SettingsPage::Output), &[Pane::Settings]),
    ] {
        let scenario = Scenario {
            settings_page: page,
            panes,
            ..BASE
        };
        let drawn = draw(scenario, (1600.0, 900.0), 8)?;
        assert!(drawn.llm_untouched, "{page:?} left the AI settings alone");
    }
    let scenario = Scenario {
        settings_page: Some(SettingsPage::Ai),
        panes: &[Pane::Settings],
        ..BASE
    };
    let drawn = draw(scenario, (1600.0, 900.0), 4)?;
    assert!(!drawn.llm_untouched, "the page itself asks the store");
    Ok(())
}

#[test]
fn every_row_settings_search_finds_is_drawn_on_its_page() -> Result<()> {
    use crate::ui::settings::SettingsPage;
    for page in SettingsPage::ALL {
        // The remote on, so its pairing rows exist; tall, so no row is
        // scrolled out of sight.
        let scenario = Scenario {
            lan: true,
            settings_page: Some(page),
            panes: &[Pane::Settings],
            ..BASE
        };
        let drawn = draw(scenario, (1600.0, 5200.0), 4)?;
        let lines: Vec<String> = texts(&drawn)
            .into_iter()
            .map(|(_, line, _)| line.trim().to_string())
            .collect();
        for (_, title) in crate::ui::settings::tests::indexed().filter(|(on, _)| *on == page) {
            assert!(
                lines.iter().any(|line| line == title),
                "{page:?} lists {title:?} in search but does not draw it: {lines:?}"
            );
        }
    }
    Ok(())
}

/// The other way round: what a row says, typed into the search, leads to its
/// page. A row left out of the index is one a person cannot find (D1268).
#[test]
fn every_row_a_settings_page_draws_is_found_by_searching_for_it() -> Result<()> {
    use crate::ui::settings::SettingsPage;
    for page in SettingsPage::listed() {
        // The Shortcuts rows are the commands, matched by name, and the
        // About rows are credits, with nothing to set. A scene
        // folder's row is its path and a found Strobe's is its name.
        if page == SettingsPage::Shortcuts || page == SettingsPage::About {
            continue;
        }
        crate::ui::form::ROWS.with_borrow_mut(Vec::clear);
        let scenario = Scenario {
            settings_page: Some(page),
            panes: &[Pane::Settings],
            ..BASE
        };
        // Only the rows it recorded are wanted.
        drop(draw(scenario, (1600.0, 5200.0), 4)?);
        let mut rows = crate::ui::form::ROWS.with_borrow_mut(std::mem::take);
        rows.sort();
        rows.dedup();
        rows.retain(|row| row != crate::prefs::SceneFoldersPref::DEFAULT && row != "Lighting desk");
        assert!(!rows.is_empty(), "{page:?} draws rows");
        let lost: Vec<&String> = rows
            .iter()
            .filter(|row| !crate::ui::settings::tests::finds(row, page))
            .collect();
        assert!(
            lost.is_empty(),
            "{page:?} draws rows that searching for their own words does not find: {lost:?}"
        );
    }
    Ok(())
}

/// Every row of text drawn in a pass with its visible rectangle (the row's
/// ink, without the leading space a wrapped label starts with, cut by its
/// clip), in paint order. Rows, not galleys: a label wrapped in a
/// horizontal layout starts mid-line, and its galley's box covers whatever
/// sits before it on the first line.
///
/// Icons are not text. They are Material Symbols glyphs (D710), in the
/// Unicode private use area, and a glyph's row box is its advance and line
/// height, wider than the icon's ink: a chevron set beside its label would
/// count as overlapping it. Rows made only of icon glyphs are left out.
fn texts(drawn: &Drawn) -> Vec<(usize, String, Rect)> {
    texts_of(&drawn.shapes)
}

/// [`texts`] of some shapes.
#[test]
fn diagnostics_keeps_every_recovery_and_says_nothing_without_one() -> Result<()> {
    let said = |recovered| -> Result<Vec<String>> {
        let drawn = draw(
            Scenario {
                name: "recoveries",
                recovered,
                panes: &[Pane::Diagnostics],
                ..BASE
            },
            (1366.0, 768.0),
            3,
        )?;
        Ok(texts(&drawn).into_iter().map(|(_, text, _)| text).collect())
    };
    let with = said(true)?.join("\n");
    for needle in ["GRAPHICS CARD", "21:04", "21:05"] {
        assert!(with.contains(needle), "missing `{needle}` in:\n{with}");
    }
    let without = said(false)?.join("\n");
    assert!(
        !without.contains("GRAPHICS CARD"),
        "a run without one has no such card"
    );
    Ok(())
}

fn texts_of(shapes: &[egui::epaint::ClippedShape]) -> Vec<(usize, String, Rect)> {
    let icon = |c: char| ('\u{E000}'..='\u{F8FF}').contains(&c) || c >= '\u{F0000}';
    let mut out = Vec::new();
    for (index, clipped) in shapes.iter().enumerate() {
        let egui::Shape::Text(text) = &clipped.shape else {
            continue;
        };
        for row in &text.galley.rows {
            if row.glyphs.is_empty() || row.glyphs.iter().all(|g| icon(g.chr)) {
                continue;
            }
            let rect = row
                .rect_without_leading_space()
                .translate(text.pos.to_vec2())
                .intersect(clipped.clip_rect);
            if rect.is_positive() {
                let line: String = row.glyphs.iter().map(|g| g.chr).collect();
                out.push((index, line, rect));
            }
        }
    }
    out
}

/// The lines of text drawn wholly to the left of `control` and level with it,
/// give or take a line: a form row's words, in the column beside its control.
fn words_beside(shapes: &[egui::epaint::ClippedShape], control: Rect) -> Vec<String> {
    let band = control.expand2(Vec2::new(0.0, 30.0));
    texts_of(shapes)
        .into_iter()
        .filter(|(_, _, rect)| rect.right() <= control.left() && rect.intersects(band))
        .map(|(_, line, _)| line)
        .collect()
}

/// Whether `shape` is an opaque filled rectangle over all of `area`. A
/// framed area with a shadow paints its fill inside a `Shape::Vec`.
fn opaque_over(shape: &egui::epaint::ClippedShape, area: Rect) -> bool {
    fn covers(shape: &egui::Shape, clip: Rect, area: Rect) -> bool {
        if let egui::Shape::Rect(rect) = shape {
            return rect.fill.a() == 255 && rect.rect.intersect(clip).contains_rect(area);
        }
        if let egui::Shape::Vec(shapes) = shape {
            return shapes.iter().any(|inner| covers(inner, clip, area));
        }
        false
    }
    covers(&shape.shape, shape.clip_rect, area)
}

/// The macro strip's cards keep their text inside them: a card's sub-line
/// is one line, so the value bar and its readout are not pushed out of the
/// strip and cut by the panel's clip (UI review, 640x480).
#[test]
fn no_text_in_the_macro_strip_is_cut_off_at_any_size() -> Result<()> {
    let sizes = SIZES.iter().copied().chain(SMALL_SIZES).chain(ZOOMED_SIZES);
    let mut failures = Vec::new();
    for size in sizes {
        for scenario in scenarios()
            .into_iter()
            .filter(|s| s.name.starts_with("macro strip"))
        {
            let drawn = draw(scenario, size, 20)?;
            let strip_top = size.1 - crate::ui::transport::HEIGHT;
            for clipped in &drawn.shapes {
                let egui::Shape::Text(text) = &clipped.shape else {
                    continue;
                };
                for row in &text.galley.rows {
                    let whole = row
                        .rect_without_leading_space()
                        .translate(text.pos.to_vec2());
                    let line: String = row.glyphs.iter().map(|g| g.chr).collect();
                    let clip = clipped.clip_rect;
                    let in_strip = whole.top() >= strip_top + crate::ui::transport::HEIGHT / 2.0;
                    if in_strip
                        && whole.height() > 0.0
                        && clip.is_positive()
                        && clip.intersects(whole)
                        && (whole.bottom() > clip.bottom() + 0.5
                            || whole.right() > clip.right() + 0.5)
                    {
                        failures.push(format!(
                            "{} at {size:?}: {line:?} {whole:?} is cut by {clip:?}",
                            scenario.name
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} cut lines:\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

#[test]
fn blackout_shows_in_the_title_bar_and_dims_the_preview() -> Result<()> {
    let blackout = Scenario {
        name: "blackout",
        blackout: true,
        ..BASE
    };
    let live = texts(&draw(BASE, (1366.0, 768.0), 3)?);
    assert!(
        !live.iter().any(|(_, line, _)| line == "Blackout"),
        "the title bar shows no blackout chip while the output is live"
    );
    let chip = texts(&draw(blackout, (1366.0, 768.0), 3)?)
        .iter()
        .find(|(_, line, _)| line == "Blackout")
        .map(|(_, _, rect)| *rect);
    let chip = chip.ok_or_else(|| anyhow::anyhow!("no Blackout chip in the title bar"))?;
    assert!(
        chip.max.y <= 40.0,
        "the Blackout chip is in the title bar, not lower down ({chip:?})"
    );
    // The scenarios carry no picture, so the dimmed preview and its label
    // are checked in the screenshots, not here.
    Ok(())
}

/// Every size the sweeps below draw at: [`SIZES`], then [`SMALL_SIZES`], then
/// [`ZOOMED_SIZES`], in that order (1280x720 is in two of them and is drawn
/// twice, as the sweeps always did).
const ALL_SIZES: [(f32, f32); 16] = {
    let mut all = [(0.0, 0.0); 16];
    let mut at = 0;
    let mut i = 0;
    while i < SIZES.len() {
        all[at] = SIZES[i];
        at += 1;
        i += 1;
    }
    i = 0;
    while i < SMALL_SIZES.len() {
        all[at] = SMALL_SIZES[i];
        at += 1;
        i += 1;
    }
    i = 0;
    while i < ZOOMED_SIZES.len() {
        all[at] = ZOOMED_SIZES[i];
        at += 1;
        i += 1;
    }
    assert!(at == 16, "ALL_SIZES holds every size and no more");
    all
};

/// One test for each size of [`ALL_SIZES`], each running `$sweep` at it, so
/// the test runner spreads a sweep over the machine's cores instead of
/// holding one for all of it (D1134). The list must name every index in
/// order: the build fails when a size is added without its test.
macro_rules! tests_at_each_size {
    ($sweep:ident: $($name:ident => $index:literal),+ $(,)?) => {
        $(
            #[test]
            fn $name() -> Result<()> {
                let size = ALL_SIZES
                    .get($index)
                    .copied()
                    .ok_or_else(|| anyhow::anyhow!("no size {}", $index))?;
                $sweep(size)
            }
        )+
        const _: () = {
            let indices = [$($index),+];
            assert!(
                indices.len() == ALL_SIZES.len(),
                "a test at each size of ALL_SIZES, and no more"
            );
            let mut i = 0;
            while i < indices.len() {
                assert!(indices[i] == i, "the tests at each size are in order");
                i += 1;
            }
        };
    };
}

/// Every state, at `size`, draws something inside the window with no NaN
/// shape, paints nothing over BLACKOUT, and draws no two rows of text over
/// each other unless an opaque fill painted between them covers the first.
///
/// Three sweeps ran apart before (the window, BLACKOUT, the text), each
/// drawing the same 89 states at the same sizes, so each paid for the
/// fonts, the galleys and the 20 passes. One draw of 20 passes (40 where the
/// state replaces the window, for the confirmation's 400 ms arrival) now
/// serves all three: the window and BLACKOUT checks read what pass 3 left,
/// as their 3-pass draws did, and the text check reads the last pass (D1136).
/// One test for each size (see [`tests_at_each_size`]).
fn the_layout_holds_at(size: (f32, f32)) -> Result<()> {
    let mut overlaps = Vec::new();
    for scenario in scenarios() {
        let drawn = draw_sharing(scenario, size, if scenario.replace { 40 } else { 20 }, 3)?;
        let early = drawn.early.as_ref().ok_or_else(|| {
            anyhow::anyhow!("{} at {size:?}: no third pass was kept", scenario.name)
        })?;
        fits_the_window(scenario, size, &early.shapes, early.used);
        nothing_is_painted_over_blackout(scenario, size, &early.shapes);
        overlaps.extend(text_overlaps(scenario, size, &drawn));
    }
    assert!(
        overlaps.is_empty(),
        "{} overlaps:\n{}",
        overlaps.len(),
        overlaps.join("\n")
    );
    Ok(())
}

/// Something is drawn, inside the window, and no shape is NaN.
fn fits_the_window(
    scenario: Scenario,
    size: (f32, f32),
    shapes: &[egui::epaint::ClippedShape],
    used: Rect,
) {
    assert!(
        !shapes.is_empty(),
        "{} at {size:?} drew nothing",
        scenario.name
    );
    assert!(
        used.max.x <= size.0 + 0.5 && used.max.y <= size.1 + 0.5,
        "{} at {size:?} wants {used:?}: it overflows the window",
        scenario.name
    );
    for clipped in shapes {
        // An empty text (an unfilled search field) has no ink, and egui
        // reports its bounds as an inverted infinite box.
        if let egui::Shape::Text(text) = &clipped.shape
            && text.galley.rows.iter().all(|row| row.glyphs.is_empty())
        {
            continue;
        }
        let bounds = clipped.shape.visual_bounding_rect();
        let nan = [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y]
            .iter()
            .any(|v| v.is_nan());
        assert!(
            !nan,
            "{} at {size:?} painted a NaN shape: {:?}",
            scenario.name, clipped.shape
        );
    }
}

/// BLACKOUT is drawn inside the window, and nothing is painted over it.
fn nothing_is_painted_over_blackout(
    scenario: Scenario,
    size: (f32, f32),
    shapes: &[egui::epaint::ClippedShape],
) {
    let Some(index) = shapes.iter().position(|clipped| {
        matches!(&clipped.shape, egui::Shape::Text(t) if t.galley.text().starts_with("BLACKOUT"))
    }) else {
        // The modal question dims everything; nothing else hides it.
        assert!(
            scenario.replace,
            "{} at {size:?} draws no BLACKOUT button",
            scenario.name
        );
        return;
    };
    let Some(button) = shapes.get(index) else {
        return;
    };
    let blackout = button
        .shape
        .visual_bounding_rect()
        .intersect(button.clip_rect);
    assert!(
        blackout.is_positive() && blackout.max.x <= size.0 && blackout.max.y <= size.1,
        "{} at {size:?}: BLACKOUT is outside the window ({blackout:?})",
        scenario.name
    );
    if scenario.replace || scenario.palette.is_some() {
        // The modal's and the palette's scrims cover everything on purpose.
        return;
    }
    for later in shapes.iter().skip(index + 1) {
        let rect = later
            .shape
            .visual_bounding_rect()
            .intersect(later.clip_rect);
        assert!(
            !rect.intersects(blackout.shrink(1.0)),
            "{} at {size:?}: {:?} is painted over BLACKOUT at {blackout:?}",
            scenario.name,
            later.shape
        );
    }
}

/// The rows of text that overlap in the last pass of `drawn`, one line each.
fn text_overlaps(scenario: Scenario, size: (f32, f32), drawn: &Drawn) -> Vec<String> {
    let mut failures = Vec::new();
    let texts = texts(drawn);
    for (i, (ia, a, ra)) in texts.iter().enumerate() {
        for (ib, b, rb) in texts.iter().skip(i + 1) {
            let overlap = ra.intersect(*rb);
            if !overlap.is_positive() || overlap.area() < 4.0 {
                continue;
            }
            // A drawer over the preview hides the preview's own captions on
            // purpose: an opaque fill painted between the two texts, over
            // their overlap, covers the first.
            let covered = drawn
                .shapes
                .get(ia + 1..*ib)
                .unwrap_or_default()
                .iter()
                .any(|between| opaque_over(between, overlap));
            if !covered {
                failures.push(format!(
                    "{} at {size:?}: {a:?} {ra:?} overlaps {b:?} {rb:?}",
                    scenario.name
                ));
            }
        }
    }
    failures
}

tests_at_each_size! {
    the_layout_holds_at:
    the_layout_holds_at_size_00 => 0,
    the_layout_holds_at_size_01 => 1,
    the_layout_holds_at_size_02 => 2,
    the_layout_holds_at_size_03 => 3,
    the_layout_holds_at_size_04 => 4,
    the_layout_holds_at_size_05 => 5,
    the_layout_holds_at_size_06 => 6,
    the_layout_holds_at_size_07 => 7,
    the_layout_holds_at_size_08 => 8,
    the_layout_holds_at_size_09 => 9,
    the_layout_holds_at_size_10 => 10,
    the_layout_holds_at_size_11 => 11,
    the_layout_holds_at_size_12 => 12,
    the_layout_holds_at_size_13 => 13,
    the_layout_holds_at_size_14 => 14,
    the_layout_holds_at_size_15 => 15,
}

/// What [`draw_sharing`] keeps is what a draw of that many passes ends on, for
/// every state, in shapes and in the area used (D1136). The sweeps rest on it.
fn a_kept_pass_is_what_a_shorter_draw_ends_on_at(size: (f32, f32)) -> Result<()> {
    for scenario in scenarios() {
        let long = draw_sharing(scenario, size, if scenario.replace { 40 } else { 20 }, 3)?;
        let short = draw(scenario, size, 3)?;
        let Some(early) = long.early.as_ref() else {
            anyhow::bail!("{}: no third pass was kept", scenario.name);
        };
        assert_eq!(
            format!("{:?}", early.shapes),
            format!("{:?}", short.shapes),
            "{} at {size:?}: the kept pass draws what a 3-pass draw does",
            scenario.name
        );
        assert_eq!(
            early.used,
            short.ctx.globally_used_rect(),
            "{} at {size:?}: the kept pass uses the area a 3-pass draw does",
            scenario.name
        );
    }
    Ok(())
}

#[test]
fn a_kept_pass_is_what_a_shorter_draw_ends_on() -> Result<()> {
    a_kept_pass_is_what_a_shorter_draw_ends_on_at((1280.0, 720.0))
}

#[test]
fn a_shortcut_rows_key_chip_never_covers_its_buttons_at_any_size() -> Result<()> {
    // U-05: on the real 1280x720 window the Shortcuts page's rows stack,
    // and the chip, placed at the control column's left end, was drawn over
    // Change. Every row of the page, at every size, in the states the
    // editor has (idle, waiting for a key, and a custom binding).
    let sizes = SIZES.iter().copied().chain(SMALL_SIZES).chain(ZOOMED_SIZES);
    let mut failures = Vec::new();
    for size in sizes {
        for capturing in [None, Some(crate::commands::CommandId::TapTempo)] {
            let scenario = Scenario {
                settings_page: Some(crate::ui::settings::SettingsPage::Shortcuts),
                capturing,
                panes: &[Pane::Settings],
                ..BASE
            };
            let drawn = draw(scenario, size, 6)?;
            let texts = texts(&drawn);
            let buttons: Vec<&(usize, String, Rect)> = texts
                .iter()
                .filter(|(_, line, _)| matches!(line.as_str(), "Change" | "Clear" | "Cancel"))
                .collect();
            // A small window shows the page in a drawer that may not be up.
            assert!(
                size.0 < 900.0 || !buttons.is_empty(),
                "no Change button on the Shortcuts page at {size:?}"
            );
            for (i, (_, a, ra)) in texts.iter().enumerate() {
                for (_, b, rb) in texts.iter().skip(i + 1) {
                    let overlap = ra.intersect(*rb);
                    if overlap.is_positive() && overlap.area() >= 4.0 {
                        failures.push(format!(
                            "{size:?} capturing {capturing:?}: {a:?} {ra:?} overlaps {b:?} {rb:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} overlaps:\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

#[test]
fn the_fav_slots_are_in_reach_from_every_tab_where_the_panel_has_room() -> Result<()> {
    // Synesthesia keeps its fav slots on screen whatever the panel shows,
    // and a performer reaches for them mid-show (D176, D283). A laptop's
    // short panel gives the room to the Controls tab and keeps the slots at
    // the top of the Presets tab (U-26, D924).
    for (size, every_tab) in [
        ((1920.0, 1080.0), true),
        ((1280.0, 720.0), false),
        ((900.0, 600.0), false),
    ] {
        for tab in crate::ui::side::SideTab::ALL {
            if !every_tab && tab != crate::ui::side::SideTab::Presets {
                continue;
            }
            let scenario = Scenario {
                side_tab: tab,
                ..BASE
            };
            let drawn = draw(scenario, size, 3)?;
            assert!(
                texts(&drawn).iter().any(|(_, line, _)| line == "FAV"),
                "no fav slots on the {tab:?} tab at {size:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_short_drawer_keeps_room_for_the_controls() -> Result<()> {
    // At 427x320 the drawer is too short for the picture and the tab's
    // body both: the picture gives way, so the scene's controls are still
    // there to reach (U-09).
    let drawn = draw(BASE, (427.0, 320.0), 3)?;
    assert!(
        texts(&drawn)
            .iter()
            .any(|(_, line, _)| line == "Aurora Field"),
        "the Controls tab's body is not drawn in the drawer at 427x320"
    );
    Ok(())
}

/// The primary button at `at`, pressed or let go.
fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// A frame that moves the pointer to `at`, then a press and a release, a
/// frame each: one click.
fn click_at(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    vec![
        vec![egui::Event::PointerMoved(at)],
        vec![button(at, true)],
        vec![button(at, false)],
    ]
}

#[test]
fn the_top_right_pixel_is_close() -> Result<()> {
    // Fitts: with the window maximised, a pointer thrown into the screen's
    // corner lands on Close, as it does on any Windows window.
    if !crate::prefs::default_custom_title_bar() {
        return Ok(());
    }
    let size = (1280.0, 720.0);
    let corner = egui::pos2(size.0 - 0.5, 0.5);
    // With nothing to lose (no output shown, no playlist): R-20 asks first
    // otherwise.
    let idle = Scenario {
        output_visible: false,
        ..BASE
    };
    let drawn = draw_events(idle, size, click_at(corner))?;
    assert!(
        drawn
            .all_actions
            .iter()
            .any(|action| matches!(action, Action::Quit)),
        "a click at {corner:?} did not reach Close: {:?}",
        drawn.all_actions
    );
    Ok(())
}

/// Where the topmost row of text that reads `line` is drawn in `scenario`
/// at `size`: a card's title sits above the transport strip that may name
/// the same scene.
fn text_at(scenario: Scenario, size: (f32, f32), line: &str) -> Result<egui::Pos2> {
    let drawn = draw(scenario, size, 3)?;
    texts(&drawn)
        .into_iter()
        .filter(|(_, text, _)| text == line)
        .map(|(_, _, rect)| rect.center())
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .ok_or_else(|| anyhow::anyhow!("nothing reads {line:?} in {}", scenario.name))
}

#[test]
fn the_script_banners_restart_button_restarts_the_script() -> Result<()> {
    // The banner used to say "reload the scene" and hold no button (D911).
    for kind in ["fault", "disabled"] {
        let scenario = Scenario {
            name: "script banner",
            script: Some(kind),
            panes: CONTROLS,
            ..BASE
        };
        let size = (1440.0, 900.0);
        let at = text_at(scenario, size, "Restart script")?;
        let drawn = draw_events(scenario, size, click_at(at))?;
        assert!(
            drawn.all_actions.contains(&Action::RestartScript),
            "a {kind} banner's button restarts the script: {:?}",
            drawn.all_actions
        );
    }
    Ok(())
}

#[test]
fn an_empty_states_way_on_is_on_screen() -> Result<()> {
    // `empty_state` takes the rest of the pane, so a button added after it
    // was laid out below the pane and clipped away (D488).
    let size = (1440.0, 900.0);
    let cases = [
        (
            Scenario {
                name: "editor open, nothing in it, a scene playing",
                editor_empty: true,
                panes: &[Pane::Editor],
                ..BASE
            },
            "Open the playing scene",
        ),
        (
            Scenario {
                name: "the controls view, playlist tab, no playlist",
                panes: CONTROLS,
                side_tab: crate::ui::side::SideTab::Playlist,
                ..BASE
            },
            "Open Playlist",
        ),
    ];
    for (scenario, button) in cases {
        let at = text_at(scenario, size, button)?;
        assert!(
            at.y < size.1,
            "{}: \"{button}\" is inside the window: {at:?}",
            scenario.name
        );
    }
    Ok(())
}

#[test]
fn picked_scenes_become_a_playlist_or_join_the_loaded_one() -> Result<()> {
    // U-31, D930: the bar offers the playlist actions only while two or
    // more scenes are picked, and "Add" only with a playlist loaded.
    let size = (1440.0, 900.0);
    let names = vec![
        "01-scene-0".to_string(),
        "02-scene-1".to_string(),
        "03-scene-2".to_string(),
    ];
    let loose = Scenario {
        name: "picked, no playlist",
        panes: &[Pane::Browser],
        picked: true,
        ..BASE
    };
    let shown = texts(&draw(loose, size, 3)?);
    assert!(
        !shown
            .iter()
            .any(|(_, text, _)| text == "Add 3 scenes to playlist"),
        "no playlist, nothing to add to"
    );
    let at = text_at(loose, size, "New playlist from these")?;
    let drawn = draw_events(loose, size, click_at(at))?;
    assert!(
        drawn
            .all_actions
            .contains(&Action::NewPlaylistFrom(names.clone())),
        "a new playlist of the three: {:?}",
        drawn.all_actions
    );
    let loaded = Scenario {
        name: "picked, playlist loaded",
        panes: &[Pane::Browser],
        playlist: true,
        picked: true,
        ..BASE
    };
    let at = text_at(loaded, size, "Add 3 scenes to playlist")?;
    let drawn = draw_events(loaded, size, click_at(at))?;
    assert!(
        drawn
            .all_actions
            .contains(&Action::AddScenesToPlaylist(names)),
        "the three are added: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn the_controls_row_counts_changes_and_sweeps_them() -> Result<()> {
    // U-20, D931: Randomise all moves controls off their defaults, the row
    // says how many, and Undo (enabled by the sweep) puts them back.
    let size = (1440.0, 900.0);
    let scenario = Scenario {
        name: "controls row",
        panes: CONTROLS,
        ..BASE
    };
    let has = |drawn: &Drawn, wanted: &dyn Fn(&str) -> bool| {
        texts(drawn).iter().any(|(_, text, _)| wanted(text))
    };
    let quiet = draw(scenario, size, 3)?;
    assert!(
        has(&quiet, &|t| t == "Unchanged"),
        "a fresh scene is unchanged"
    );
    // Both sweeps are in the Sweep button's menu, which is built only while
    // it is open: open it, then find the entry where it is drawn.
    let sweep = text_at(scenario, size, "All controls")?;
    let opened = {
        let mut frames = click_at(sweep);
        frames.push(Vec::new());
        draw_events(scenario, size, frames)?
    };
    let find = |line: &str| {
        texts(&opened)
            .into_iter()
            .find(|(_, text, _)| text == line)
            .map(|(_, _, rect)| rect.center())
            .ok_or_else(|| anyhow::anyhow!("the Sweep menu has no {line:?}"))
    };
    let random = find("Randomise all")?;
    let reset = find("Reset all")?;
    let mut frames = click_at(sweep);
    frames.push(Vec::new());
    frames.extend(click_at(random));
    frames.push(Vec::new());
    let swept = draw_events(scenario, size, frames)?;
    assert!(
        has(&swept, &|t| t.ends_with(" changed")),
        "the row counts what moved"
    );
    let mut frames = click_at(sweep);
    frames.push(Vec::new());
    frames.extend(click_at(random));
    frames.push(Vec::new());
    frames.extend(click_at(sweep));
    frames.push(Vec::new());
    frames.extend(click_at(reset));
    frames.push(Vec::new());
    let back = draw_events(scenario, size, frames)?;
    assert!(
        has(&back, &|t| t == "Unchanged"),
        "Reset all brings them home"
    );
    Ok(())
}

#[test]
fn the_controls_pane_shows_the_staged_scenes_controls_and_writes_to_its_bank() -> Result<()> {
    // U-34, D976: with the deck strip's toggle on, the pane is the staged
    // scene's and a sweep moves its bank; the live scene's bank is
    // untouched. With the toggle off the same clicks move the live one.
    let size = (1440.0, 900.0);
    let sweep_frames = |scenario: Scenario| -> Result<Vec<Vec<egui::Event>>> {
        let sweep = text_at(scenario, size, "All controls")?;
        let opened = {
            let mut frames = click_at(sweep);
            frames.push(Vec::new());
            draw_events(scenario, size, frames)?
        };
        let random = texts(&opened)
            .into_iter()
            .find(|(_, text, _)| text == "Randomise all")
            .map(|(_, _, rect)| rect.center())
            .ok_or_else(|| anyhow::anyhow!("the Sweep menu has no Randomise all"))?;
        let mut frames = click_at(sweep);
        frames.push(Vec::new());
        frames.extend(click_at(random));
        frames.push(Vec::new());
        Ok(frames)
    };

    let live = Scenario {
        name: "controls, live",
        panes: CONTROLS,
        previewing: true,
        ..BASE
    };
    let drawn = draw_events(live, size, sweep_frames(live)?)?;
    assert!(
        drawn.live_modified > 0 && drawn.staged_modified == 0,
        "toggle off: the sweep moves the live bank only ({} live, {} staged)",
        drawn.live_modified,
        drawn.staged_modified
    );

    let staged = Scenario {
        name: "controls, staged",
        staged_controls: true,
        ..live
    };
    let quiet = draw(staged, size, 3)?;
    assert!(
        texts(&quiet).iter().any(|(_, text, _)| text == "STAGED"),
        "the pane says whose controls these are"
    );
    assert!(
        texts(&quiet)
            .iter()
            .any(|(_, text, _)| text == "03-scene-2"),
        "and names the staged scene"
    );
    let drawn = draw_events(staged, size, sweep_frames(staged)?)?;
    assert!(
        drawn.staged_modified > 0 && drawn.live_modified == 0,
        "toggle on: the sweep moves the staged bank only ({} live, {} staged)",
        drawn.live_modified,
        drawn.staged_modified
    );
    Ok(())
}

#[test]
fn each_browse_button_asks_for_its_own_dialog() -> Result<()> {
    use crate::picker::Purpose;
    use crate::ui::settings::SettingsPage;
    let cases = [
        (
            Scenario {
                name: "import pane",
                panes: &[Pane::Import],
                ..BASE
            },
            Purpose::Shadertoy,
        ),
        (
            Scenario {
                name: "playlist pane, empty",
                panes: &[Pane::Playlist],
                ..BASE
            },
            Purpose::Playlist,
        ),
        (
            Scenario {
                name: "settings library",
                settings_page: Some(SettingsPage::Library),
                panes: &[Pane::Settings],
                ..BASE
            },
            Purpose::SceneFolder,
        ),
        (
            Scenario {
                name: "settings remote with a trust file",
                lan: true,
                reveal_connect: true,
                trust_form: true,
                panes: &[Pane::Settings],
                ..BASE
            },
            Purpose::TrustFile,
        ),
    ];
    for (scenario, purpose) in cases {
        // Tall, so a row far down the Remote page is drawn.
        let size = (1440.0, 2400.0);
        let at = text_at(scenario, size, "Browse...")?;
        // Once the rows have their widths.
        let mut frames = vec![Vec::new(); 3];
        frames.extend(click_at(at));
        let drawn = draw_events(scenario, size, frames)?;
        assert!(
            drawn.all_actions.contains(&Action::Browse(purpose)),
            "{}: Browse asks for {purpose:?}: {:?}",
            scenario.name,
            drawn.all_actions
        );
    }
    Ok(())
}

/// The scene loads `drawn` asked for, over every frame.
fn loads(drawn: &Drawn) -> Vec<Action> {
    drawn
        .all_actions
        .iter()
        .filter(|action| matches!(action, Action::Load(_)))
        .cloned()
        .collect()
}

#[test]
fn one_click_on_a_card_makes_it_live_and_a_double_click_is_still_one_load() -> Result<()> {
    // As in Synesthesia, a click is the whole gesture (D291).
    let size = (1440.0, 900.0);
    let at = text_at(BASE, size, "03-scene-2")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    let drawn = draw_events(BASE, size, frames)?;
    assert_eq!(
        loads(&drawn),
        vec![Action::Load(2)],
        "one click is one load request"
    );

    let mut frames = click_at(at);
    frames.push(vec![button(at, true)]);
    frames.push(vec![button(at, false)]);
    frames.push(Vec::new());
    let drawn = draw_events(BASE, size, frames)?;
    assert_eq!(
        loads(&drawn),
        vec![Action::Load(2)],
        "the second click of a double-click is not a second load"
    );

    let live = text_at(BASE, size, "01-scene-0")?;
    let drawn = draw_events(BASE, size, click_at(live))?;
    assert!(
        loads(&drawn).is_empty(),
        "a click on the live scene asks for nothing: {:?}",
        drawn.all_actions
    );

    let preparing = Scenario {
        loading: true,
        ..BASE
    };
    let at = text_at(preparing, size, "02-scene-1")?;
    let drawn = draw_events(preparing, size, click_at(at))?;
    assert!(
        loads(&drawn).is_empty(),
        "a click on the scene already preparing asks for nothing: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn enter_on_a_focused_card_makes_it_live() -> Result<()> {
    let scenario = Scenario {
        focus_card: Some(2),
        ..BASE
    };
    let drawn = draw_events(
        scenario,
        (1440.0, 900.0),
        vec![
            Vec::new(),
            vec![press(egui::Key::Enter, egui::Modifiers::NONE)],
            Vec::new(),
        ],
    )?;
    assert_eq!(
        loads(&drawn),
        vec![Action::Load(2)],
        "Enter on the focused card loads it"
    );
    Ok(())
}

#[test]
fn controls_is_a_view_on_the_rail_reached_by_click_key_and_palette() -> Result<()> {
    let size = (1440.0, 900.0);

    let at = text_at(BASE, size, "Controls")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    let drawn = draw_events(BASE, size, frames)?;
    assert_eq!(
        drawn.main,
        Some(Pane::Controls),
        "the rail's Controls entry"
    );
    assert!(drawn.all_actions.is_empty(), "a presentation change only");

    let ctrl_l = || press(egui::Key::L, egui::Modifiers::COMMAND);
    let drawn = draw_events(BASE, size, vec![vec![ctrl_l()], Vec::new()])?;
    assert_eq!(drawn.main, Some(Pane::Controls), "Ctrl+L shows Controls");
    // Let go between the two presses: egui reads a second press of a key
    // still held as a repeat.
    let drawn = draw_events(
        BASE,
        size,
        vec![
            vec![ctrl_l()],
            vec![release(egui::Key::L)],
            vec![ctrl_l()],
            vec![release(egui::Key::L)],
        ],
    )?;
    assert_eq!(drawn.main, Some(Pane::Browser), "and back to the library");

    let mappings = Scenario {
        panes: &[Pane::Inspector, Pane::Map],
        ..BASE
    };
    let drawn = draw_events(mappings, size, vec![vec![ctrl_l()], Vec::new()])?;
    assert_eq!(
        drawn.main,
        Some(Pane::Controls),
        "from Mappings it shows Controls"
    );

    let drawn = draw_events(BASE, size, palette_run("switch library"))?;
    assert_eq!(
        drawn.main,
        Some(Pane::Controls),
        "Ctrl+K, \"switch library\", Enter"
    );
    assert!(drawn.all_actions.is_empty(), "and nothing else ran");
    Ok(())
}

#[test]
fn generated_controls_are_reviewed_and_saved_from_the_controls_view() -> Result<()> {
    let size = (1600.0, 1000.0);
    let review = Scenario {
        generated: true,
        panes: CONTROLS,
        ..BASE
    };
    let at = text_at(review, size, "Save to this scene")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    let drawn = draw_events(review, size, frames)?;
    assert!(
        drawn
            .all_actions
            .iter()
            .any(|a| matches!(a, Action::SaveGeneratedToScene)),
        "the review in the Controls view saves into the scene (D488): {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn a_suggested_reaction_is_accepted_and_taken_back_with_one_click() -> Result<()> {
    let mut window = Drive::new();
    window.scenario.generated = true;
    window.size = (1600.0, 1000.0);
    assert!(!window.has("Don't react")?, "nothing reacts unasked");
    window.click("Make it react")?;
    assert!(
        window.has("speed will follow the bass once the scene plays.")?,
        "and says when"
    );
    assert!(
        window.has("Open 01-scene-0-auto")?,
        "the copy needs no second writing for it"
    );
    window.click("Don't react")?;
    assert!(window.has("Make it react")?, "taken back");
    Ok(())
}

#[test]
fn a_scene_that_could_not_be_measured_says_why_and_offers_no_apply() -> Result<()> {
    let size = (1600.0, 1000.0);
    let review = Scenario {
        generated: true,
        unmeasured: true,
        panes: CONTROLS,
        ..BASE
    };
    let drawn = draw(review, size, 2)?;
    let lines: Vec<String> = texts(&drawn).into_iter().map(|(_, line, _)| line).collect();
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("Not measured: its script faulted")),
        "the reason is shown plainly: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("No useful controls")),
        "and it is not passed off as no controls found: {lines:?}"
    );
    for apply in ["Save to this scene", "Keep as a copy", "Apply"] {
        assert!(
            !lines.iter().any(|line| line == apply),
            "a scene that was not measured offers no {apply}: {lines:?}"
        );
    }
    assert!(
        lines.iter().any(|line| line == "Dismiss"),
        "it can be dismissed: {lines:?}"
    );
    Ok(())
}

#[test]
fn the_rail_names_no_play_and_a_click_on_the_shown_view_keeps_it() -> Result<()> {
    let size = (1440.0, 900.0);
    let drawn = draw(BASE, size, 2)?;
    assert!(
        !texts(&drawn).iter().any(|(_, line, _)| line == "Play"),
        "the rail has no Play entry (D479)"
    );
    let at = text_at(BASE, size, "Library")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    let drawn = draw_events(BASE, size, frames)?;
    assert_eq!(
        drawn.main,
        Some(Pane::Browser),
        "clicking the library while it shows leaves it shown"
    );
    let escape = press(egui::Key::Escape, egui::Modifiers::NONE);
    let only = Scenario {
        panes: &[Pane::Browser],
        ..BASE
    };
    let drawn = draw_events(only, size, vec![vec![escape], Vec::new()])?;
    assert_eq!(
        drawn.main,
        Some(Pane::Browser),
        "Esc keeps the last main view rather than leaving one the rail cannot name"
    );
    Ok(())
}

#[test]
fn the_rail_shows_every_word_or_none_at_every_size() -> Result<()> {
    // At 1024x640 the Diagnostics entry lost its word while Mappings and
    // Settings kept theirs.
    let words = [
        "Library",
        "Controls",
        "Import",
        "Playlist",
        "Editor",
        "Mappings",
        "Diagnostics",
        "Settings",
    ];
    for size in [
        (1920.0, 1080.0),
        (1280.0, 720.0),
        (1024.0, 640.0),
        (1024.0, 560.0),
        (900.0, 600.0),
        (720.0, 480.0),
    ] {
        let drawn = draw(BASE, size, 3)?;
        let shown = texts(&drawn)
            .iter()
            .filter(|(_, line, rect)| rect.center().x < 90.0 && words.contains(&line.as_str()))
            .count();
        assert!(
            shown == 0 || shown == words.len(),
            "the rail names {shown} of {} entries at {size:?}: all or none",
            words.len()
        );
    }
    Ok(())
}

#[test]
fn the_controls_page_draws_the_controls_once_with_the_preview_beside_them() -> Result<()> {
    let scenario = Scenario {
        panes: CONTROLS,
        ..BASE
    };
    for size in [(1920.0, 1080.0), (1280.0, 720.0)] {
        let drawn = draw(scenario, size, 3)?;
        let rows = texts(&drawn);
        // A group's header names it once per place the group is drawn; the
        // macro strip, which also names `speed`, has no headers.
        let headers = rows.iter().filter(|(_, line, _)| line == "MOTION").count();
        assert_eq!(
            headers, 1,
            "the main view has the controls and the side panel does not repeat them at {size:?}"
        );
        assert!(
            rows.iter().any(|(_, line, _)| line == "LIVE"),
            "the side panel's preview stays in view at {size:?}"
        );
        assert!(
            rows.iter().any(|(_, line, _)| line == "FAV"),
            "and the fav slots at {size:?}"
        );
    }
    Ok(())
}

#[test]
fn a_controlled_host_says_its_preview_is_off_instead_of_drawing_it() -> Result<()> {
    // An older controller never asks for the preview (D878), so the host
    // keeps D514's behaviour for it: `preview_paused` is set while controlled.
    let scenario = Scenario {
        name: "controlled from another Strobe",
        preview_paused: true,
        ..BASE
    };
    let drawn = draw(scenario, (1440.0, 900.0), 4)?;
    let rows: Vec<String> = texts(&drawn).into_iter().map(|(_, line, _)| line).collect();
    assert!(
        rows.iter()
            .any(|line| line == "Preview off while another Strobe controls this one"),
        "the preview's place says why it is empty (D514): {rows:?}"
    );
    assert!(
        !rows.iter().any(|line| line == "No scene playing"),
        "and does not claim nothing is playing: {rows:?}"
    );
    Ok(())
}

#[test]
fn a_controlled_host_keeps_drawing_its_preview_for_a_controller_that_asked() -> Result<()> {
    // D878 reopened D514: a controller that asked for the preview gets it, so
    // the host does not pause its own (`preview_paused` is false) and its
    // place does not say the preview is off.
    let scenario = Scenario {
        name: "controlled from another Strobe, preview asked",
        preview_paused: false,
        ..BASE
    };
    let drawn = draw(scenario, (1440.0, 900.0), 4)?;
    let rows: Vec<String> = texts(&drawn).into_iter().map(|(_, line, _)| line).collect();
    assert!(
        !rows
            .iter()
            .any(|line| line == "Preview off while another Strobe controls this one"),
        "the preview is drawn, not explained away: {rows:?}"
    );
    assert!(
        !rows.iter().any(|line| line == "No scene playing"),
        "and there is a picture in its place: {rows:?}"
    );
    Ok(())
}

/// Words in `text` with a run of six or more spaces between them.
fn spaced_words(text: &str) -> bool {
    let mut run = 0;
    let mut after_word = false;
    for c in text.chars() {
        if c == ' ' {
            run += 1;
        } else {
            if after_word && run >= 6 {
                return true;
            }
            after_word = !c.is_whitespace();
            run = 0;
        }
    }
    false
}

#[test]
fn no_string_carries_the_indent_of_a_line_it_was_joined_from() -> Result<()> {
    // A literal broken over two lines without a trailing `\` keeps the next
    // line's indent: the inspector's Song tooltip had fourteen spaces in
    // the middle of a sentence.
    fn visit(dir: &std::path::Path, found: &mut Vec<String>) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                visit(&path, found)?;
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path)?;
                for (number, line) in text.lines().enumerate() {
                    if line.contains("\\\"") {
                        continue;
                    }
                    // The odd pieces between quotes are inside a literal.
                    for literal in line.split('"').skip(1).step_by(2) {
                        if spaced_words(literal) {
                            found.push(format!("{}:{}", path.display(), number + 1));
                        }
                    }
                }
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    visit(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    )?;
    assert!(
        found.is_empty(),
        "strings with a joined line's indent: {found:?}"
    );
    let joined = format!("and{}some", " ".repeat(14));
    assert!(spaced_words(&joined), "the check finds one");
    assert!(
        !spaced_words("        indented"),
        "an indent alone is not one"
    );
    Ok(())
}

/// Whether `shapes` hold a ring around `rect`: strokes of 2 px or more in
/// the accent (D243) or M3's focus colour (the accent lifted, D710), near
/// `rect` and not much larger, that together enclose it (a rectangle, a
/// path, or an outline drawn as segments).
fn ringed(shapes: &[egui::epaint::ClippedShape], rect: Rect) -> bool {
    fn walk(shape: &egui::Shape, rect: Rect, colours: [egui::Color32; 2], union: &mut Rect) {
        let mut add = |outline: Rect, stroke: egui::Stroke| {
            if stroke.width >= 2.0
                && colours.contains(&stroke.color)
                && outline.intersects(rect.expand(4.0))
                // A field with a leading icon reports its text's rect, which
                // starts an icon's width inside the container that is ringed.
                && rect.expand2(Vec2::new(56.0, 20.0)).contains_rect(outline)
            {
                *union = union.union(outline);
            }
        };
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, rect, colours, union);
                }
            }
            egui::Shape::Rect(shape) => add(shape.rect, shape.stroke),
            egui::Shape::LineSegment { points, stroke } => {
                add(Rect::from_two_pos(points[0], points[1]), *stroke);
            }
            egui::Shape::Path(path) => match path.stroke.color {
                egui::epaint::ColorMode::Solid(color) => add(
                    path.visual_bounding_rect(),
                    egui::Stroke::new(path.stroke.width, color),
                ),
                egui::epaint::ColorMode::UV(_) => {}
            },
            egui::Shape::Noop
            | egui::Shape::Clear(_)
            | egui::Shape::Circle(_)
            | egui::Shape::Ellipse(_)
            | egui::Shape::Text(_)
            | egui::Shape::Mesh(_)
            | egui::Shape::QuadraticBezier(_)
            | egui::Shape::CubicBezier(_)
            | egui::Shape::Band(_)
            | egui::Shape::Callback(_) => {}
        }
    }
    let theme = crate::ui::theme::palette();
    let colours = [
        crate::ui::theme::rgb(theme.accent),
        crate::ui::theme::rgb(theme.accent_hover),
    ];
    let mut union = Rect::NOTHING;
    for clipped in shapes {
        walk(&clipped.shape, rect, colours, &mut union);
    }
    union.expand(4.0).contains_rect(rect.shrink(2.0))
}

/// What the AccessKit `tree` calls the widget `id`, and its role: its own
/// label, else the labels of the nodes that label it, else its value. A
/// text field's placeholder is not a name: UI Automation leaves Name empty.
fn accessible_name(
    tree: &egui::accesskit::TreeUpdate,
    id: egui::Id,
) -> (Option<String>, Option<egui::Role>) {
    let node = |id: egui::accesskit::NodeId| {
        tree.nodes
            .iter()
            .find(|(node_id, _)| *node_id == id)
            .map(|(_, node)| node)
    };
    let Some(found) = node(id.accesskit_id()) else {
        return (None, None);
    };
    let named = |text: Option<&str>| {
        text.map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let by = || {
        let words: Vec<String> = found
            .labelled_by()
            .iter()
            .filter_map(|id| node(*id))
            .filter_map(|node| named(node.label()).or_else(|| named(node.value())))
            .collect();
        (!words.is_empty()).then(|| words.join(" "))
    };
    let name = named(found.label())
        .or_else(by)
        .or_else(|| named(found.value()));
    (name, Some(found.role()))
}

/// Every control that takes input, in every scenario, has a name of its
/// own. A value does not count here: a filled box would pass with nothing to
/// say what it is for.
#[test]
fn every_input_control_has_a_name() -> Result<()> {
    use egui::Role;
    let mut failures = std::collections::BTreeSet::new();
    let mut met = std::collections::BTreeSet::new();
    let mut names = std::collections::BTreeSet::new();
    let extra = [
        Scenario {
            name: "two NDI senders",
            extra_fields: true,
            panes: &[Pane::Settings],
            ..BASE
        },
        Scenario {
            name: "an endless encoder",
            extra_fields: true,
            mapped: true,
            panes: &[Pane::Inspector, Pane::Map],
            map_open: true,
            ..BASE
        },
    ];
    for scenario in scenarios().into_iter().chain(extra) {
        let name = scenario.name;
        let drawn = draw_events_with(scenario, (1440.0, 1600.0), vec![Vec::new(); 3], true)?;
        let Some(tree) = &drawn.tree else {
            anyhow::bail!("{name}: no AccessKit tree");
        };
        for (_, node) in &tree.nodes {
            let role = node.role();
            let kind = if matches!(
                role,
                Role::TextInput | Role::MultilineTextInput | Role::PasswordInput
            ) {
                "text box"
            } else if role == Role::SpinButton {
                "spin button"
            } else if role == Role::Slider {
                "slider"
            } else if role == Role::ComboBox {
                "combo box"
            } else if matches!(role, Role::CheckBox | Role::Switch | Role::RadioButton) {
                "check box"
            } else {
                continue;
            };
            met.insert(kind);
            names.extend(node.label().map(str::to_owned));
            let labelled = node.label().is_some_and(|l| !l.trim().is_empty());
            if !labelled && node.labelled_by().is_empty() {
                failures.insert(format!(
                    "{role:?} at {:?}, placeholder {:?}, value {:?}/{:?} ({name})",
                    node.bounds(),
                    node.placeholder(),
                    node.value(),
                    node.numeric_value()
                ));
            }
        }
    }
    assert_eq!(met.len(), 5, "the sweep met every kind of control: {met:?}");
    for wanted in [
        "Range from",
        "Range to",
        "Glide seconds",
        "Press at",
        "Click size",
        "Name of sender 2",
        "Groups of sender 2",
    ] {
        assert!(
            names.contains(wanted),
            "the sweep met {wanted:?}: {names:?}"
        );
    }
    assert!(
        failures.is_empty(),
        "{}",
        failures.into_iter().collect::<Vec<_>>().join("\n")
    );
    Ok(())
}

/// One view of each workspace, for the keyboard-only pass (U-10).
fn keyboard_scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "perform",
            ..BASE
        },
        Scenario {
            name: "controls",
            panes: CONTROLS,
            ..BASE
        },
        Scenario {
            name: "playlist",
            panes: &[Pane::Inspector, Pane::Playlist],
            playlist: true,
            ..BASE
        },
        Scenario {
            name: "editor",
            panes: &[Pane::Inspector, Pane::Editor],
            ..BASE
        },
        Scenario {
            name: "editor with pins",
            pinned: true,
            panes: &[Pane::Inspector, Pane::Editor],
            ..BASE
        },
        Scenario {
            name: "mapping",
            panes: &[Pane::Inspector, Pane::Map],
            mapped: true,
            ..BASE
        },
        Scenario {
            name: "diagnostics",
            panes: &[Pane::Inspector, Pane::Diagnostics],
            ..BASE
        },
        Scenario {
            name: "settings",
            panes: &[Pane::Settings],
            ..BASE
        },
    ]
}

/// How many Tabs the keyboard pass presses in each view: enough to walk
/// the title bar, the rail, the transport and well into the pane.
const TABS: usize = 60;

/// Frames drawn after each Tab before its stop is judged: enough for a
/// scroll area to bring the stop into view at egui's scroll speed.
const SETTLE_FRAMES: usize = 15;

#[test]
fn tab_walks_every_view_and_each_stop_is_named_and_ringed() -> Result<()> {
    let mut failures = Vec::new();
    let mut selects = 0;
    for scenario in keyboard_scenarios() {
        let mut frames = vec![Vec::new(); 2];
        for _ in 0..TABS {
            frames.push(vec![press(egui::Key::Tab, egui::Modifiers::NONE)]);
            frames.extend(std::iter::repeat_n(Vec::new(), SETTLE_FRAMES));
        }
        let drawn = draw_events_with(scenario, (1440.0, 900.0), frames, true)?;
        if drawn.stops.len() < 8 {
            failures.push(format!(
                "{}: Tab reached only {} widgets",
                scenario.name,
                drawn.stops.len()
            ));
        }
        for stop in &drawn.stops {
            if stop.name.is_none() {
                failures.push(format!(
                    "{}: the {:?} at {:?} has no name",
                    scenario.name, stop.role, stop.rect
                ));
            }
            if !stop.ringed {
                failures.push(format!(
                    "{}: {:?} ({:?}) at {:?} shows no focus ring",
                    scenario.name, stop.name, stop.role, stop.rect
                ));
            }
            // A select is named by its row's title, not by its placeholder
            // (D861).
            if stop.role == Some(egui::Role::ComboBox) {
                selects += 1;
                let named = stop.name.as_deref().unwrap_or_default();
                if !stop.beside.is_empty() && !stop.beside.iter().any(|line| line == named) {
                    failures.push(format!(
                        "{}: the select at {:?} is named {:?}, and its row says {:?}",
                        scenario.name, stop.rect, stop.name, stop.beside
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(selects > 0, "the walk met no select, so named none");
    Ok(())
}

#[test]
fn focus_moves_in_reading_order_and_shift_tab_retraces_it() -> Result<()> {
    const STEPS: usize = 30;
    let mut frames = vec![Vec::new(); 2];
    for shift in [false, true] {
        let modifiers = if shift {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        };
        for _ in 0..STEPS {
            frames.push(vec![press(egui::Key::Tab, modifiers)]);
            frames.extend(std::iter::repeat_n(Vec::new(), SETTLE_FRAMES));
        }
    }
    let drawn = draw_events_with(BASE, (1440.0, 900.0), frames, true)?;
    let rects: Vec<Rect> = drawn.stops.iter().map(|stop| stop.rect).collect();
    assert!(
        rects.len() == STEPS * 2,
        "every Tab and Shift+Tab moved the focus: {} stops",
        rects.len()
    );
    let (forward, back) = rects.split_at(STEPS);
    let retraced: Vec<Rect> = forward.iter().rev().skip(1).copied().collect();
    assert_eq!(
        back.get(..retraced.len()),
        Some(retraced.as_slice()),
        "Shift+Tab goes back through the stops Tab came through"
    );
    // The rail's entries are met top to bottom, one after another.
    let rail: Vec<f32> = forward
        .iter()
        .filter(|rect| {
            rect.right() <= crate::ui::theme::RAIL_WIDTH
                && rect.height() >= crate::ui::widgets::nav_item_height(false)
        })
        .map(|rect| rect.top())
        .collect();
    assert!(
        rail.len() >= 3 && rail.windows(2).all(|pair| pair[0] < pair[1]),
        "the rail is walked top to bottom: {rail:?}"
    );
    Ok(())
}

/// A batch's results for the Import pane (D712).
fn results_sample() -> Vec<crate::import::ResultItem> {
    use crate::import::{ItemOutcome, ResultItem};
    use strobe_shadertoy::import::{Diagnostic, DiagnosticKind};
    vec![
        ResultItem {
            label: "tunnel-with-a-rather-long-export-name.json".to_string(),
            outcome: ItemOutcome::Converted {
                title: "Fractal tunnel".to_string(),
                dir: std::path::PathBuf::from("user-scenes/shadertoy-imports/tunnel.synScene"),
                replaced: false,
                textures_missing: 1,
                diagnostics: vec![
                    Diagnostic {
                        kind: DiagnosticKind::MissingTexture,
                        pass: Some("Buffer A".to_string()),
                        channel: Some(0),
                        message: "Buffer A channel 0: texture tex-abc.jpg was not available, so \
                                  the channel reads black (download https://www.shadertoy.com/\
                                  media/a/0123456789abcdef.jpg)"
                            .to_string(),
                    },
                    Diagnostic {
                        kind: DiagnosticKind::InputNotLive,
                        pass: Some("Image".to_string()),
                        channel: Some(1),
                        message: "Image channel 1: `keyboard` input reads black (no key arrives)"
                            .to_string(),
                    },
                ],
            },
            thumbnail: None,
        },
        ResultItem {
            label: "glow.json".to_string(),
            outcome: ItemOutcome::Already {
                title: "Glow".to_string(),
                dir: std::path::PathBuf::from("user-scenes/shadertoy-imports/glow.synScene"),
            },
            thumbnail: None,
        },
        ResultItem {
            label: "sound.json".to_string(),
            outcome: ItemOutcome::Refused(
                "pass Sound: `sound` passes synthesise audio, and Strobe plays no audio; it \
                 listens to the room and draws"
                    .to_string(),
            ),
            thumbnail: None,
        },
        ResultItem {
            label: "later.json".to_string(),
            outcome: ItemOutcome::Waiting,
            thumbnail: None,
        },
    ]
}

/// A cue with recorded moves on its card while others are recorded (D1300).
const RECORDING: Scenario = Scenario {
    name: "playlist recording control moves",
    playlist: true,
    cue_selected: true,
    recording: true,
    panes: &[Pane::Playlist],
    ..BASE
};

#[test]
fn recording_shows_in_the_pane_the_strip_and_the_cues_card() -> Result<()> {
    let size = (1440.0, 1600.0);
    let drawn = draw(RECORDING, size, 3)?;
    let lines: Vec<String> = texts(&drawn).into_iter().map(|(_, l, _)| l).collect();
    let says = |wanted: &str| lines.iter().any(|line| line.contains(wanted));
    for wanted in [
        "Stop recording",
        "Recording into cue 1",
        " REC",
        "Recorded moves",
        "3 controls over 8 bars",
        "zoom",
        "3 points, beats 0 to 28.5",
        "2 presses, beats 4 to 12",
        "brightness (output)",
        "1 point, beat 16",
    ] {
        assert!(says(wanted), "\"{wanted}\" is on screen: {lines:?}");
    }
    let at = text_at(RECORDING, size, "Stop recording")?;
    let drawn = draw_events(RECORDING, size, click_at(at))?;
    assert!(
        drawn.all_actions.contains(&Action::RecordMoves),
        "the button stops it: {:?}",
        drawn.all_actions
    );
    let idle = Scenario {
        name: "playlist, nothing recorded",
        recording: false,
        ..RECORDING
    };
    let lines: Vec<String> = texts(&draw(idle, size, 3)?)
        .into_iter()
        .map(|(_, l, _)| l)
        .collect();
    assert!(
        lines.iter().any(|line| line == "Record moves")
            && !lines.iter().any(|line| line.contains(" REC")),
        "off, it offers to record and claims nothing: {lines:?}"
    );
    Ok(())
}

#[test]
fn a_cues_card_clears_one_lane_or_all_and_sets_what_the_end_does() -> Result<()> {
    use crate::show::edit::{At, CueEdit};
    let size = (1440.0, 1600.0);
    let at = At { section: 0, cue: 1 };
    let first = draw(RECORDING, size, 3)?;
    let shown = texts(&first);
    let beside = |title: &str, button: &str| -> Result<egui::Pos2> {
        let (_, _, row) = shown
            .iter()
            .find(|(_, text, _)| text == title)
            .ok_or_else(|| anyhow::anyhow!("no row {title}"))?;
        shown
            .iter()
            .filter(|(_, text, _)| text == button)
            .map(|(_, _, rect)| rect.center())
            .min_by(|a, b| {
                (a.y - row.center().y)
                    .abs()
                    .total_cmp(&(b.y - row.center().y).abs())
            })
            .ok_or_else(|| anyhow::anyhow!("no {button} beside {title}"))
    };
    let bank = strobe_playlist::Bank::Scene;
    for (title, button, edit) in [
        (
            "zoom",
            "Clear",
            CueEdit::ClearLane(bank, "zoom".to_string()),
        ),
        ("Recorded moves", "Clear all", CueEdit::ClearMoves),
        (
            "Recorded moves",
            "Hold",
            CueEdit::SetMovesEnd(strobe_playlist::MovesEnd::Hold),
        ),
    ] {
        let drawn = draw_events(RECORDING, size, click_at(beside(title, button)?))?;
        let wanted = Action::EditCue {
            at,
            edit: edit.clone(),
        };
        assert!(
            drawn.all_actions.contains(&wanted),
            "{button} beside {title}: {:?}",
            drawn.all_actions
        );
    }
    Ok(())
}

/// The cue card with a second cue Ctrl-clicked in (D230, D714).
const TWO_CUES: Scenario = Scenario {
    playlist: true,
    cue_selected: true,
    cues_also: &[0],
    panes: &[Pane::Playlist],
    ..BASE
};

#[test]
fn the_cue_card_shows_inherited_overridden_and_mixed_fields() -> Result<()> {
    let drawn = draw(TWO_CUES, (1440.0, 1600.0), 3)?;
    let lines: Vec<String> = texts(&drawn).into_iter().map(|(_, l, _)| l).collect();
    let has = |want: &str| lines.iter().any(|line| line == want);
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("Mixed: the 2 cues differ")),
        "the preset differs across the two cues: {lines:?}"
    );
    assert!(has("Mixed"), "and its chip says so: {lines:?}");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("Now 3:00, set on each cue")),
        "both set 3 minutes themselves: {lines:?}"
    );
    assert!(
        has("Overridden"),
        "so the length reads overridden: {lines:?}"
    );
    assert!(has("Inherited"), "media is nobody's: inherited: {lines:?}");
    assert!(
        has("Inherit"),
        "an overridden field offers a reset: {lines:?}"
    );
    assert!(
        has("Unsaved"),
        "and the unsaved edits are marked: {lines:?}"
    );
    Ok(())
}

#[test]
fn opening_the_audio_page_refreshes_the_device_list_once() -> Result<()> {
    use crate::ui::settings::SettingsPage;
    let scenario = Scenario {
        settings_page: Some(SettingsPage::Audio),
        audio_capture: true,
        panes: &[Pane::Settings],
        ..BASE
    };
    let drawn = draw(scenario, (1440.0, 1000.0), 6)?;
    let refreshes = drawn
        .all_actions
        .iter()
        .filter(|action| matches!(action, Action::RefreshAudioDevices))
        .count();
    assert_eq!(
        refreshes, 1,
        "the page asks for the list when it opens, and not again while it stays open"
    );
    let lines: Vec<String> = texts(&drawn).into_iter().map(|(_, l, _)| l).collect();
    for wanted in [
        "Channels",
        "Audio sync",
        "Tempo source",
        "Half or double time",
    ] {
        assert!(
            lines.iter().any(|line| line == wanted),
            "{wanted:?} is drawn: {lines:?}"
        );
    }
    Ok(())
}

#[test]
fn a_cues_note_is_drawn_on_its_card_and_beside_next() -> Result<()> {
    let scenario = Scenario {
        playlist: true,
        cue_selected: true,
        panes: &[Pane::Playlist],
        ..BASE
    };
    let drawn = draw(scenario, (1440.0, 1600.0), 3)?;
    let lines: Vec<String> = texts(&drawn).into_iter().map(|(_, l, _)| l).collect();
    let notes = lines.iter().filter(|line| *line == "Dim the house").count();
    assert!(
        notes >= 2,
        "the note is drawn on the card and beside NEXT: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line == "Note"),
        "the card has a Note row: {lines:?}"
    );
    Ok(())
}

#[test]
fn set_with_only_the_length_changed_keeps_a_shader_transition() -> Result<()> {
    let scenario = Scenario {
        playlist: true,
        cue_selected: true,
        shader_cue: true,
        panes: &[Pane::Playlist],
        ..BASE
    };
    let first = draw(scenario, (1440.0, 1600.0), 3)?;
    let lines: Vec<String> = texts(&first).into_iter().map(|(_, l, _)| l).collect();
    assert!(
        lines.iter().any(|line| line == "Shader: wipe.glsl"),
        "the card names the shader it cannot edit: {lines:?}"
    );
    // The Set buttons run length, transition, preset, media.
    let sets: Vec<egui::Rect> = texts(&first)
        .into_iter()
        .filter(|(_, line, _)| line == "Set")
        .map(|(_, _, rect)| rect)
        .collect();
    let Some(rect) = sets.get(1) else {
        return Err(anyhow::anyhow!("no transition Set: {} buttons", sets.len()));
    };
    let at = rect.center();
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let drawn = draw_events(
        scenario,
        (1440.0, 1600.0),
        vec![
            Vec::new(),
            vec![egui::Event::PointerMoved(at)],
            vec![click(true)],
            vec![click(false)],
            Vec::new(),
        ],
    )?;
    let kept = drawn.all_actions.iter().any(|action| {
        matches!(
            action,
            Action::EditCue {
                edit: crate::show::edit::CueEdit::SetTransition(Some(spec)),
                ..
            } if matches!(&spec.kind, strobe_playlist::TransitionKind::Shader(path)
                if path.as_os_str() == "wipe.glsl")
        )
    });
    assert!(
        kept,
        "Set writes the shader back, not fade through black: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn a_reset_goes_to_every_selected_cue() -> Result<()> {
    let first = draw(TWO_CUES, (1440.0, 1600.0), 3)?;
    let Some((_, _, rect)) = texts(&first)
        .into_iter()
        .find(|(_, line, _)| line == "Inherit")
    else {
        return Err(anyhow::anyhow!("no Inherit button drawn"));
    };
    let at = rect.center();
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let drawn = draw_events(
        TWO_CUES,
        (1440.0, 1600.0),
        vec![
            Vec::new(),
            vec![egui::Event::PointerMoved(at)],
            vec![click(true)],
            vec![click(false)],
            Vec::new(),
        ],
    )?;
    let reset = drawn.all_actions.iter().any(|action| {
        matches!(
            action,
            Action::EditCues {
                ats,
                edit: crate::show::edit::CueEdit::SetDuration(None),
            } if ats.len() == 2
        )
    });
    assert!(
        reset,
        "the length is inherited again on both: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn set_on_a_mixed_field_left_blank_writes_nothing() -> Result<()> {
    let first = draw(TWO_CUES, (1440.0, 1600.0), 3)?;
    // The Set buttons run length, transition, preset, media: the preset's
    // is the third, and the two cues' presets differ.
    let sets: Vec<egui::Rect> = texts(&first)
        .into_iter()
        .filter(|(_, line, _)| line == "Set")
        .map(|(_, _, rect)| rect)
        .collect();
    let Some(rect) = sets.get(2) else {
        return Err(anyhow::anyhow!(
            "no preset Set button drawn: {} Set buttons",
            sets.len()
        ));
    };
    let at = rect.center();
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let drawn = draw_events(
        TWO_CUES,
        (1440.0, 1600.0),
        vec![
            Vec::new(),
            vec![egui::Event::PointerMoved(at)],
            vec![click(true)],
            vec![click(false)],
            Vec::new(),
        ],
    )?;
    let wrote = drawn.all_actions.iter().any(|action| {
        matches!(
            action,
            Action::EditCues {
                edit: crate::show::edit::CueEdit::SetPreset(_),
                ..
            } | Action::EditCue {
                edit: crate::show::edit::CueEdit::SetPreset(_),
                ..
            }
        )
    });
    assert!(
        !wrote,
        "a blank box over cues that differ is not a value: nothing is written: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn a_shadertoy_link_pasted_on_the_cue_list_is_imported_after_the_cue() -> Result<()> {
    let scenario = Scenario {
        playlist: true,
        cue_selected: true,
        panes: &[Pane::Playlist],
        ..BASE
    };
    let first = draw(scenario, (1440.0, 1600.0), 3)?;
    // The third cue's row, under the card.
    let Some((_, _, rect)) = texts(&first)
        .into_iter()
        .find(|(_, line, _)| line.trim_start() == "3  ghost")
    else {
        return Err(anyhow::anyhow!("no cue row drawn"));
    };
    let over = rect.center();
    let paste = |text: &str| {
        draw_events(
            scenario,
            (1440.0, 1600.0),
            vec![
                Vec::new(),
                vec![egui::Event::PointerMoved(over)],
                vec![egui::Event::Paste(text.to_string())],
                Vec::new(),
            ],
        )
    };
    let drawn = paste("https://www.shadertoy.com/view/XsXXDn?gui=true")?;
    let imports: Vec<&Action> = drawn
        .all_actions
        .iter()
        .filter(|a| matches!(a, Action::ImportCueAfter { .. }))
        .collect();
    assert!(
        matches!(
            imports.as_slice(),
            [Action::ImportCueAfter { at, text }]
                if text == "XsXXDn" && *at == crate::show::edit::At { section: 0, cue: 1 }
        ),
        "one import, after the selected cue: {:?}",
        drawn.all_actions
    );
    let drawn = paste("just some words")?;
    assert!(
        !drawn
            .all_actions
            .iter()
            .any(|a| matches!(a, Action::ImportCueAfter { .. })),
        "other text imports nothing"
    );
    Ok(())
}

/// A click at `at` with `modifiers` held, as a frame each: move, press,
/// release.
fn click_with(at: egui::Pos2, modifiers: egui::Modifiers) -> Vec<Vec<egui::Event>> {
    let event = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    vec![
        vec![egui::Event::PointerMoved(at)],
        vec![event(true)],
        vec![event(false)],
    ]
}

/// The cue card's title, which says how many more cues the settings reach.
fn card_title(drawn: &Drawn) -> Option<String> {
    texts(drawn)
        .into_iter()
        .map(|(_, line, _)| line)
        .find(|line| line.starts_with("Cue ") && line.contains("settings go to all"))
}

#[test]
fn shift_click_and_ctrl_a_select_cues_for_one_edit() -> Result<()> {
    // U-07: an 80-cue show is not Ctrl-clicked cue by cue.
    let scenario = Scenario {
        playlist: true,
        cue_selected: true,
        panes: &[Pane::Playlist],
        ..BASE
    };
    let size = (1440.0, 1600.0);
    let first = draw(scenario, size, 3)?;
    let Some((_, _, rect)) = texts(&first)
        .into_iter()
        .find(|(_, line, _)| line.trim_start() == "3  ghost")
    else {
        return Err(anyhow::anyhow!("no third cue row drawn"));
    };
    assert!(
        card_title(&first).is_none(),
        "one cue selected to begin with"
    );
    let mut frames = vec![Vec::new(); 2];
    frames.extend(click_with(rect.center(), egui::Modifiers::SHIFT));
    frames.push(Vec::new());
    let shifted = draw_events(scenario, size, frames)?;
    let title = card_title(&shifted);
    assert!(
        title.as_deref().is_some_and(|t| t.contains("and 1 more")),
        "Shift-click on cue 3 with cue 2 selected reaches both: {title:?}"
    );
    // The same click with no Shift selects the one cue.
    let mut plain = vec![Vec::new(); 2];
    plain.extend(click_with(rect.center(), egui::Modifiers::NONE));
    plain.push(Vec::new());
    let plain = draw_events(scenario, size, plain)?;
    assert!(
        card_title(&plain).is_none(),
        "a plain click is one cue: {:?}",
        card_title(&plain)
    );
    // Ctrl+A with the pointer over the list takes every cue.
    let all = draw_events(
        scenario,
        size,
        vec![
            Vec::new(),
            vec![egui::Event::PointerMoved(rect.center())],
            vec![press(egui::Key::A, egui::Modifiers::COMMAND)],
            Vec::new(),
            Vec::new(),
        ],
    )?;
    let title = card_title(&all);
    assert!(
        title.as_deref().is_some_and(|t| t.contains("and 2 more")),
        "Ctrl+A over the list selects all three cues: {title:?}"
    );
    Ok(())
}

#[test]
fn a_macro_another_macro_also_drives_keeps_its_fader_on_the_strip() -> Result<()> {
    // The fixture's pinned Speed and unpinned Rate both write `speed`
    // (D713): Speed's card says so and can still be played.
    let drawn = draw(
        Scenario {
            mapped: true,
            panes: &[Pane::Inspector],
            ..BASE
        },
        (1440.0, 900.0),
        2,
    )?;
    let lines: Vec<String> = texts(&drawn).into_iter().map(|(_, line, _)| line).collect();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("drives the same control")),
        "Speed's card names the macro it fights: {lines:?}"
    );
    let speed = lines.iter().position(|line| line == "Speed");
    let hue = lines.iter().position(|line| line == "Hue");
    let (Some(speed), Some(hue)) = (speed, hue) else {
        anyhow::bail!("both cards are drawn: {lines:?}");
    };
    assert!(
        hue > speed + 4,
        "Speed's card draws its fader under the warning, not only a sentence: {lines:?}"
    );
    Ok(())
}

/// The section headers [`long_controls`] gives, as drawn (D820).
const LONG_SECTIONS: [&str; 7] = [
    "SLIDERS",
    "SWITCHES AND TRIGGERS",
    "COLOURS",
    "LISTS",
    "XY PADS",
    "AUDIO",
    "FEEDBACK",
];

/// Text rows cut at the side by their clip rect: the part of a row that a
/// pane's edge hides, as opposed to a row scrolled out of view.
fn cut_at_the_side(drawn: &Drawn) -> Vec<String> {
    let icon = |c: char| ('\u{E000}'..='\u{F8FF}').contains(&c) || c >= '\u{F0000}';
    let mut out = Vec::new();
    for clipped in &drawn.shapes {
        let egui::Shape::Text(text) = &clipped.shape else {
            continue;
        };
        for row in &text.galley.rows {
            if row.glyphs.is_empty() || row.glyphs.iter().all(|g| icon(g.chr)) {
                continue;
            }
            let rect = row
                .rect_without_leading_space()
                .translate(text.pos.to_vec2());
            let shown = rect.intersect(clipped.clip_rect);
            // Only rows that are on screen at all, and wholly in their clip
            // from top to bottom: a row half scrolled out is not cut.
            if !shown.is_positive()
                || rect.top() < clipped.clip_rect.top()
                || rect.bottom() > clipped.clip_rect.bottom()
            {
                continue;
            }
            if shown.width() + 0.5 < rect.width() {
                out.push(row.glyphs.iter().map(|g| g.chr).collect());
            }
        }
    }
    out
}

#[test]
fn a_long_scene_is_sectioned_into_columns_that_fit_every_size() -> Result<()> {
    let view = Scenario {
        long_scene: true,
        panes: CONTROLS,
        ..BASE
    };
    let panel = Scenario {
        long_scene: true,
        ..BASE
    };
    for size in SIZES.iter().copied().chain(SMALL_SIZES).chain(ZOOMED_SIZES) {
        for scenario in [view, panel] {
            let drawn = draw(scenario, size, 3)?;
            let cut = cut_at_the_side(&drawn);
            assert!(
                cut.is_empty(),
                "{} at {size:?}: rows cut at the side: {cut:?}",
                scenario.name
            );
            for (_, line, rect) in texts(&drawn) {
                assert!(
                    rect.right() <= size.0 + 0.5 && rect.left() >= -0.5,
                    "{} at {size:?}: {line:?} leaves the window at {rect:?}",
                    scenario.name
                );
            }
        }
    }
    // On the page the sections spread into columns as the width allows.
    for (size, least) in [
        ((1920.0, 1080.0), 3),
        ((1366.0, 768.0), 2),
        ((1280.0, 720.0), 2),
    ] {
        let drawn = draw(view, size, 3)?;
        let mut lefts: Vec<f32> = texts(&drawn)
            .into_iter()
            .filter(|(_, line, _)| LONG_SECTIONS.contains(&line.as_str()))
            .map(|(_, _, rect)| rect.left().round())
            .collect();
        lefts.sort_by(f32::total_cmp);
        lefts.dedup();
        assert!(
            lefts.len() >= least,
            "{least} columns of sections at {size:?}, found headers at {lefts:?}"
        );
    }
    // A wide side panel takes two.
    let drawn = draw(panel, (1920.0, 1080.0), 3)?;
    let mut lefts: Vec<f32> = texts(&drawn)
        .into_iter()
        .filter(|(_, line, _)| LONG_SECTIONS.contains(&line.as_str()))
        .map(|(_, _, rect)| rect.left().round())
        .collect();
    lefts.sort_by(f32::total_cmp);
    lefts.dedup();
    assert!(
        lefts.len() == 2,
        "two columns in a 1920-wide window's panel, found headers at {lefts:?}"
    );
    Ok(())
}

#[test]
fn a_scene_with_no_groups_is_shown_in_sections_by_kind() -> Result<()> {
    let drawn = draw(
        Scenario {
            long_scene: true,
            panes: CONTROLS,
            ..BASE
        },
        (1920.0, 1080.0),
        3,
    )?;
    let rows = texts(&drawn);
    for section in LONG_SECTIONS {
        assert!(
            rows.iter().any(|(_, line, _)| line == section),
            "a {section} section on the page"
        );
    }
    // The three switches and three bangs share lines: two cells a line.
    // The topmost: the macro strip names Invert too.
    let at = |name: &str| {
        rows.iter()
            .filter(|(_, line, _)| line == name)
            .map(|(_, _, rect)| rect.center())
            .min_by(|a, b| a.y.total_cmp(&b.y))
    };
    let (Some(invert), Some(flash)) = (at("Invert"), at("FLASH")) else {
        anyhow::bail!("Invert and FLASH are drawn");
    };
    assert!(
        (invert.y - flash.y).abs() < 2.0 && flash.x > invert.x,
        "a toggle and a bang share a line: {invert:?} {flash:?}"
    );
    Ok(())
}

#[test]
fn the_perform_essentials_stay_in_view_beside_a_long_scene() -> Result<()> {
    for size in [(1366.0, 768.0), (1280.0, 720.0), (1920.0, 1080.0)] {
        let drawn = draw(
            Scenario {
                long_scene: true,
                ..BASE
            },
            size,
            3,
        )?;
        let rows = texts(&drawn);
        let shown = |want: &dyn Fn(&str) -> bool| {
            rows.iter().any(|(_, line, rect)| {
                want(line)
                    && rect.left() >= 0.0
                    && rect.right() <= size.0
                    && rect.top() >= 0.0
                    && rect.bottom() <= size.1
            })
        };
        assert!(
            shown(&|l| l == "BLACKOUT"),
            "transport's BLACKOUT at {size:?}"
        );
        assert!(shown(&|l| l == "NOW"), "the cue now at {size:?}");
        assert!(
            shown(&|l| l == "Speed") && shown(&|l| l == "Trigger"),
            "the macro strip at {size:?}"
        );
        assert!(
            shown(&|l| l.ends_with("BPM")),
            "the audio meter's tempo at {size:?}"
        );
        assert!(
            shown(&|l| l == "02-scene-1"),
            "the scene browser at {size:?}"
        );
        assert!(
            shown(&|l| l == "SLIDERS"),
            "and the first section of controls at {size:?}"
        );
    }
    Ok(())
}

#[test]
fn a_click_on_a_section_header_collapses_it() -> Result<()> {
    let scenario = Scenario {
        long_scene: true,
        panes: CONTROLS,
        ..BASE
    };
    let size = (1920.0, 1080.0);
    let header = text_at(scenario, size, "SLIDERS")?;
    let mut frames = vec![Vec::new(); 3];
    frames.extend(click_at(header));
    frames.extend(std::iter::repeat_n(Vec::new(), 3));
    let drawn = draw_events(scenario, size, frames)?;
    let rows = texts(&drawn);
    assert!(
        rows.iter().any(|(_, line, _)| line == "SLIDERS"),
        "the header stays"
    );
    assert!(
        !rows.iter().any(|(_, line, _)| line == "Blur"),
        "its rows go"
    );
    Ok(())
}

/// The narrow Settings layout (a page picker over the page) keeps its
/// search field: at the widths where it is drawn, "Search settings" is
/// there with room, not squeezed out by the picker (UI sweep 2).
#[test]
fn narrow_settings_keeps_its_search_field() -> Result<()> {
    for size in [(1024.0, 640.0), (900.0, 600.0), (683.0, 427.0)] {
        let scenario = Scenario {
            settings_page: Some(crate::ui::settings::SettingsPage::Output),
            panes: &[Pane::Settings],
            ..BASE
        };
        let drawn = draw(scenario, size, 6)?;
        let rows = texts(&drawn);
        assert!(
            rows.iter().any(|(_, line, _)| line == "Search settings"),
            "the search field is drawn at {size:?}: {rows:?}"
        );
    }
    Ok(())
}

/// A pane's header names it, so the page under it does not say the same
/// word again as a heading (UI sweep 2).
#[test]
fn a_pane_does_not_repeat_its_header_as_a_heading() -> Result<()> {
    const PANES: [(&[Pane], &str); 3] = [
        (&[Pane::Import], "import"),
        (&[Pane::Playlist], "playlist"),
        (&[Pane::Map], "mappings"),
    ];
    for (panes, word) in PANES {
        let scenario = Scenario { panes, ..BASE };
        let drawn = draw(scenario, (1366.0, 768.0), 6)?;
        // Where the page's own heading sat: in the main view, under the
        // pane's header. The rail's label and the pane's buttons are not it.
        let said = texts(&drawn)
            .into_iter()
            .filter(|(_, line, rect)| {
                line.trim().eq_ignore_ascii_case(word)
                    && rect.left() > 90.0
                    && (100.0..140.0).contains(&rect.top())
            })
            .count();
        assert!(
            said == 0,
            "{panes:?}: {word:?} is not repeated as a heading under the header ({said})"
        );
    }
    Ok(())
}

/// A row's description uses the width its card has, less its control's:
/// beside one button it stays on one line when it fits, instead of
/// wrapping in a column sized for the widest control (UI sweep 2).
#[test]
fn a_row_description_beside_a_button_uses_the_cards_width() -> Result<()> {
    let scenario = Scenario {
        panes: &[Pane::Map],
        ..BASE
    };
    let drawn = draw(scenario, (1366.0, 768.0), 8)?;
    let rows = texts(&drawn);
    assert!(
        rows.iter().any(|(_, line, _)| {
            line.starts_with("Choose what to control") && line.ends_with("OSC message.")
        }),
        "'Add a mapping' reads as one line: {rows:?}"
    );
    Ok(())
}

/// Import's source field has the row's width, under its description,
/// at 1024 (the 140 px field truncated its hint).
#[test]
fn import_gives_its_field_the_row_at_a_small_window() -> Result<()> {
    let scenario = Scenario {
        panes: &[Pane::Import],
        ..BASE
    };
    let drawn = draw(scenario, (1024.0, 640.0), 8)?;
    let rows = texts(&drawn);
    let (_, _, hint) = rows
        .iter()
        .find(|(_, line, _)| line == "file, shader id or URL")
        .ok_or_else(|| anyhow::anyhow!("the field's hint is drawn whole: {rows:?}"))?;
    let (_, _, words) = rows
        .iter()
        .find(|(_, line, _)| line.starts_with("An exported .json file"))
        .ok_or_else(|| anyhow::anyhow!("the description is drawn: {rows:?}"))?;
    assert!(
        hint.top() >= words.bottom(),
        "the field is under the description: {hint:?} vs {words:?}"
    );
    Ok(())
}

/// The Output page's Sharing group is a list of senders: with none saved it
/// still shows the row that adds one and the size they share (M-06).
#[test]
fn the_output_page_offers_to_add_a_sender_and_names_the_shared_size() -> Result<()> {
    let scenario = Scenario {
        settings_page: Some(crate::ui::settings::SettingsPage::Output),
        panes: &[Pane::Settings],
        ..BASE
    };
    let drawn = draw(scenario, (1600.0, 3200.0), 6)?;
    let rows = texts(&drawn);
    for title in ["Add a sender", "Add Spout", "Add NDI", "Shared size"] {
        assert!(
            rows.iter().any(|(_, line, _)| line.trim() == title),
            "{title:?} is drawn: {rows:?}"
        );
    }
    Ok(())
}

/// `--share-size 800x600` and `--ndi-fps 24` are none of the choices the
/// dropdowns offer, and each still shows what is in effect (D1267).
#[test]
fn a_shared_size_and_rate_from_the_command_line_are_shown() -> Result<()> {
    let scenario = Scenario {
        settings_page: Some(crate::ui::settings::SettingsPage::Output),
        panes: &[Pane::Settings],
        extra_fields: true,
        ..BASE
    };
    let drawn = draw(scenario, (1600.0, 3200.0), 6)?;
    let rows = texts(&drawn);
    for value in ["800 x 600", "24 fps"] {
        assert!(
            rows.iter().any(|(_, line, _)| line.contains(value)),
            "{value:?} is in effect and drawn: {rows:?}"
        );
    }
    Ok(())
}

/// The macro strip spans the bar: its last cell ends near the strip's
/// right edge at a wide window, as the empty strip does.
#[test]
fn the_macro_strip_spans_the_bar_at_a_wide_window() -> Result<()> {
    let size = (1600.0, 900.0);
    let drawn = draw(BASE, size, 20)?;
    let right = texts(&drawn)
        .into_iter()
        .filter(|(_, line, rect)| line == "SCENE" && rect.top() > size.1 - 120.0)
        .map(|(_, _, rect)| rect.left())
        .fold(0.0_f32, f32::max);
    assert!(
        right > size.0 * 0.5,
        "the last card starts past the middle of the bar: {right}"
    );
    Ok(())
}

/// Ctrl+F, a name, Enter: the search loads the scene and lets go of the
/// keyboard (U-12).
fn search_then_enter() -> Vec<Vec<egui::Event>> {
    vec![
        vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
        Vec::new(),
        vec![typed("scene-2")],
        Vec::new(),
        vec![press(egui::Key::Enter, egui::Modifiers::NONE)],
        Vec::new(),
    ]
}

#[test]
fn after_a_library_search_loads_a_scene_b_blacks_out() -> Result<()> {
    let mut frames = search_then_enter();
    frames.push(vec![press(egui::Key::B, egui::Modifiers::NONE)]);
    frames.push(Vec::new());
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert!(
        drawn
            .all_actions
            .iter()
            .any(|a| matches!(a, Action::Load(_))),
        "the Enter loaded a scene: {:?}",
        drawn.all_actions
    );
    assert!(
        drawn.all_actions.contains(&Action::SetBlackout(true)),
        "the next B blacks out, it is not typed into the search: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn after_a_library_search_space_the_arrows_and_ctrl_k_work() -> Result<()> {
    let mut frames = search_then_enter();
    frames.push(vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)]);
    frames.push(vec![release(egui::Key::ArrowRight)]);
    frames.push(vec![ctrl_k()]);
    frames.push(Vec::new());
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert!(
        drawn.all_actions.contains(&Action::NextScene),
        "Right is NextScene after the search: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn blackout_and_chords_work_from_inside_a_text_field() -> Result<()> {
    // Focus the search and type: a plain B is a letter, Ctrl+Shift+B is
    // the blackout.
    let drawn = draw_events(
        BASE,
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
            Vec::new(),
            vec![press(egui::Key::B, egui::Modifiers::NONE)],
            Vec::new(),
        ],
    )?;
    assert!(
        !drawn.all_actions.contains(&Action::SetBlackout(true)),
        "a plain B in the field is typing: {:?}",
        drawn.all_actions
    );
    let drawn = draw_events(
        BASE,
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
            Vec::new(),
            vec![press(
                egui::Key::B,
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            )],
            Vec::new(),
        ],
    )?;
    assert!(
        drawn.all_actions.contains(&Action::SetBlackout(true)),
        "the blackout chord fires with the search focused: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn ctrl_f_in_the_controls_view_types_into_the_filter_not_the_library_search() -> Result<()> {
    let scenario = Scenario {
        long_scene: true,
        panes: &[Pane::Inspector, Pane::Controls],
        ..BASE
    };
    let size = (1440.0, 900.0);
    let drawn = draw_events(
        scenario,
        size,
        vec![
            Vec::new(),
            Vec::new(),
            vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
            Vec::new(),
            vec![typed("sparkle")],
            Vec::new(),
            Vec::new(),
        ],
    )?;
    assert_eq!(
        drawn.main,
        Some(Pane::Controls),
        "Ctrl+F did not open the library"
    );
    let lines: Vec<String> = texts(&drawn)
        .into_iter()
        .map(|(_, line, _)| line.to_lowercase())
        .collect();
    assert!(
        lines.iter().any(|line| line.contains("sparkle")),
        "the control that matches stays: {lines:?}"
    );
    assert!(
        lines.iter().all(|line| !line.contains("grain")),
        "the ones that do not are filtered out: {lines:?}"
    );
    Ok(())
}

#[test]
fn the_card_the_next_slot_names_wears_a_next_badge() -> Result<()> {
    // Six scenes, the first playing: the transport's NEXT is the second.
    let drawn = draw(
        Scenario {
            panes: &[Pane::Browser],
            ..BASE
        },
        (1440.0, 900.0),
        4,
    )?;
    let chips = texts(&drawn)
        .into_iter()
        .filter(|(_, line, rect)| line == "NEXT" && rect.top() > 60.0)
        .count();
    assert!(chips >= 1, "a NEXT chip over a card: {:?}", texts(&drawn));
    assert_eq!(chips, 1, "one card is the next one: {:?}", texts(&drawn));
    Ok(())
}

#[test]
fn the_cue_keys_work_after_a_click_on_a_slider() -> Result<()> {
    let scenario = Scenario {
        long_scene: true,
        panes: CONTROLS,
        ..BASE
    };
    let size = (1920.0, 1080.0);
    let drawn = draw(scenario, size, 3)?;
    let Some(label) = texts(&drawn)
        .into_iter()
        .find(|(_, line, _)| line == "Blur")
        .map(|(_, _, rect)| rect)
    else {
        return Err(anyhow::anyhow!("no Blur row in the Controls view"));
    };
    // The slider is on the label's row, to its right.
    let at = egui::pos2(label.right() + 120.0, label.center().y);
    let mut frames = vec![Vec::new(); 3];
    frames.extend(click_at(at));
    frames.push(Vec::new());
    frames.push(vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)]);
    frames.push(Vec::new());
    let drawn = draw_events(scenario, size, frames)?;
    assert!(
        drawn.all_actions.contains(&Action::NextScene),
        "Right after a click on a slider is NextScene, not a nudge: {:?}",
        drawn.all_actions
    );
    Ok(())
}

const KEY_HINT: &str = "gives the show its keys back";

#[test]
fn a_cue_key_a_focused_widget_keeps_says_so_and_runs_nothing() -> Result<()> {
    // U-13: Tab onto a button or a slider, then Right: the widget keeps the
    // key, and the operator is told why Next did nothing.
    let frames = vec![
        Vec::new(),
        Vec::new(),
        vec![press(egui::Key::Tab, egui::Modifiers::NONE)],
        Vec::new(),
        vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)],
        Vec::new(),
    ];
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert!(
        !drawn.all_actions.contains(&Action::NextScene),
        "Right into a focused widget is not NextScene: {:?}",
        drawn.all_actions
    );
    assert!(
        texts(&drawn)
            .iter()
            .any(|(_, line, _)| line.contains(KEY_HINT)),
        "the hint says how to get the keys back: {:?}",
        texts(&drawn)
    );
    Ok(())
}

#[test]
fn the_arrows_in_a_text_field_show_no_hint() -> Result<()> {
    let frames = vec![
        vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
        Vec::new(),
        vec![press(egui::Key::ArrowLeft, egui::Modifiers::NONE)],
        vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)],
        Vec::new(),
    ];
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert!(
        !drawn.all_actions.contains(&Action::NextScene),
        "the arrows in a field are the cursor's: {:?}",
        drawn.all_actions
    );
    assert!(
        texts(&drawn)
            .iter()
            .all(|(_, line, _)| !line.contains(KEY_HINT)),
        "no hint while typing: {:?}",
        texts(&drawn)
    );
    Ok(())
}

#[test]
fn space_and_letters_typed_into_the_search_show_no_hint() -> Result<()> {
    // D1090: typing is not a swallowed show key.
    let frames = vec![
        vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
        Vec::new(),
        vec![press(egui::Key::Space, egui::Modifiers::NONE)],
        vec![press(egui::Key::A, egui::Modifiers::NONE)],
        vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)],
        Vec::new(),
    ];
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert!(
        texts(&drawn)
            .iter()
            .all(|(_, line, _)| !line.contains(KEY_HINT)),
        "no hint for a space or a letter in the search: {:?}",
        texts(&drawn)
    );
    Ok(())
}

#[test]
fn the_hint_ends_with_esc_and_never_moves_blackout() -> Result<()> {
    let size = (1440.0, 900.0);
    let tab = || vec![press(egui::Key::Tab, egui::Modifiers::NONE)];
    let right = || vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)];
    let quiet = draw_events(BASE, size, vec![Vec::new(), Vec::new(), tab(), Vec::new()])?;
    let said = draw_events(
        BASE,
        size,
        vec![
            Vec::new(),
            Vec::new(),
            tab(),
            Vec::new(),
            right(),
            Vec::new(),
        ],
    )?;
    assert!(
        texts(&said).iter().any(|(_, l, _)| l.contains(KEY_HINT)),
        "set up: the hint is up after Tab and Right"
    );
    let blackout = |drawn: &Drawn| {
        texts(drawn)
            .into_iter()
            .find(|(_, line, _)| line == "BLACKOUT")
            .map(|(_, _, rect)| rect)
    };
    assert_eq!(
        blackout(&said),
        blackout(&quiet),
        "BLACKOUT is where it was while the hint is up"
    );
    // Right again, then Esc: the focus goes and so does the hint.
    let mut frames = vec![
        Vec::new(),
        Vec::new(),
        tab(),
        Vec::new(),
        right(),
        Vec::new(),
    ];
    frames.push(right());
    frames.push(vec![press(egui::Key::Escape, egui::Modifiers::NONE)]);
    frames.push(Vec::new());
    frames.push(Vec::new());
    let ended = draw_events(BASE, size, frames)?;
    assert!(
        texts(&ended).iter().all(|(_, l, _)| !l.contains(KEY_HINT)),
        "Esc gives the keys back and the hint with them: {:?}",
        texts(&ended)
    );
    assert!(
        !said.all_actions.contains(&Action::NextScene)
            && !ended.all_actions.contains(&Action::NextScene),
        "a kept key ran nothing"
    );
    Ok(())
}

#[test]
fn esc_that_takes_a_widgets_focus_does_not_also_close_the_view() -> Result<()> {
    // D1090: Esc is the way the hint names to get the show's keys back, so it
    // must only do that. With nothing focused it still goes back.
    let scenario = Scenario {
        panes: CONTROLS,
        ..BASE
    };
    let size = (1440.0, 900.0);
    let esc = || vec![press(egui::Key::Escape, egui::Modifiers::NONE)];
    let tab = || vec![press(egui::Key::Tab, egui::Modifiers::NONE)];
    let plain = draw_events(
        scenario,
        size,
        vec![Vec::new(), Vec::new(), esc(), Vec::new()],
    )?;
    assert_ne!(
        plain.main,
        Some(Pane::Controls),
        "set up: Esc with nothing focused closes the Controls view"
    );
    let focused = draw_events(
        scenario,
        size,
        vec![
            Vec::new(),
            Vec::new(),
            tab(),
            Vec::new(),
            esc(),
            Vec::new(),
            Vec::new(),
        ],
    )?;
    assert_eq!(
        focused.main,
        Some(Pane::Controls),
        "Esc that let go of a focused widget leaves the view alone"
    );
    let again = draw_events(
        scenario,
        size,
        vec![
            Vec::new(),
            Vec::new(),
            tab(),
            Vec::new(),
            esc(),
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            esc(),
            Vec::new(),
        ],
    )?;
    assert_ne!(
        again.main,
        Some(Pane::Controls),
        "a second Esc, with nothing focused, goes back"
    );
    Ok(())
}

/// An Esc press, then its release a frame later.
fn esc_frames() -> Vec<Vec<egui::Event>> {
    vec![
        vec![press(egui::Key::Escape, egui::Modifiers::NONE)],
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    ]
}

#[test]
fn esc_out_of_a_number_entry_cancels_it_and_keeps_the_view() -> Result<()> {
    // D1090: one Esc does the innermost thing. A tap on a bar opens its
    // number for typing, which keeps the arrows; Esc ends that and nothing
    // else.
    let scenario = Scenario {
        long_scene: true,
        panes: CONTROLS,
        ..BASE
    };
    let size = (1920.0, 1080.0);
    let drawn = draw(scenario, size, 3)?;
    let Some(label) = texts(&drawn)
        .into_iter()
        .find(|(_, line, _)| line == "Blur")
        .map(|(_, _, rect)| rect)
    else {
        return Err(anyhow::anyhow!("no Blur row in the Controls view"));
    };
    let at = egui::pos2(label.right() + 120.0, label.center().y);
    let mut frames = vec![Vec::new(); 3];
    frames.extend(click_at(at));
    // Past the double-click window, so the entry has opened.
    frames.extend(vec![Vec::new(); 40]);
    frames.push(vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)]);
    frames.push(Vec::new());
    let open = draw_events(scenario, size, frames.clone())?;
    assert!(
        !open.all_actions.contains(&Action::NextScene),
        "set up: the number entry is open and keeps Right: {:?}",
        open.all_actions
    );
    assert!(
        open.ctx.text_edit_focused(),
        "and the entry itself still has the keyboard after Right"
    );
    frames.extend(esc_frames());
    frames.extend(vec![Vec::new(); 3]);
    let after = draw_events(scenario, size, frames.clone())?;
    assert_eq!(
        after.main,
        Some(Pane::Controls),
        "Esc out of the number entry leaves the Controls view up"
    );
    frames.push(vec![press(egui::Key::ArrowLeft, egui::Modifiers::NONE)]);
    let again = draw_events(scenario, size, frames)?;
    assert!(
        again.all_actions.contains(&Action::PrevScene),
        "and the show has its keys back: {:?}",
        again.all_actions
    );
    Ok(())
}

#[test]
fn esc_out_of_the_controls_filter_leaves_the_field_and_keeps_the_view() -> Result<()> {
    let scenario = Scenario {
        long_scene: true,
        panes: CONTROLS,
        ..BASE
    };
    let mut frames = vec![
        Vec::new(),
        Vec::new(),
        vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
        Vec::new(),
        vec![typed("bl")],
        Vec::new(),
    ];
    frames.extend(esc_frames());
    frames.extend(vec![Vec::new(); 2]);
    let drawn = draw_events(scenario, (1920.0, 1080.0), frames)?;
    assert_eq!(
        drawn.main,
        Some(Pane::Controls),
        "Esc out of the controls filter leaves the view up"
    );
    Ok(())
}

#[test]
fn esc_in_the_library_search_clears_first_then_leaves_and_never_closes_the_view() -> Result<()> {
    // The first Esc empties the field and stays in it (B is a letter); the
    // second leaves it (B is blackout again).
    let b = || vec![press(egui::Key::B, egui::Modifiers::NONE)];
    let mut frames = vec![
        vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
        Vec::new(),
        vec![typed("zz")],
        Vec::new(),
    ];
    frames.extend(esc_frames());
    frames.push(b());
    frames.extend(esc_frames());
    frames.push(Vec::new());
    frames.push(b());
    let drawn = draw_events(BASE, (1440.0, 900.0), frames)?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::SetBlackout(true)],
        "the B after the first Esc is typed, the B after the second is blackout"
    );
    assert_eq!(drawn.main, Some(Pane::Browser), "the view stays");
    Ok(())
}

#[test]
fn esc_out_of_any_other_text_field_gives_up_the_focus_and_keeps_the_view() -> Result<()> {
    // The Mappings search is a plain text field.
    let scenario = Scenario {
        panes: &[Pane::Browser, Pane::Map],
        mapped: true,
        ..BASE
    };
    let size = (1440.0, 900.0);
    let at = text_at(scenario, size, "Search mappings")?;
    let mut frames = click_at(at);
    frames.push(vec![typed("x")]);
    frames.push(Vec::new());
    frames.extend(esc_frames());
    frames.extend(vec![Vec::new(); 2]);
    let drawn = draw_events(scenario, size, frames.clone())?;
    assert_eq!(
        drawn.main,
        Some(Pane::Map),
        "Esc out of a text field leaves the view up"
    );
    frames.push(vec![press(egui::Key::B, egui::Modifiers::NONE)]);
    let again = draw_events(scenario, size, frames)?;
    assert!(
        again.all_actions.contains(&Action::SetBlackout(true)),
        "and the field let go of the keyboard: {:?}",
        again.all_actions
    );
    Ok(())
}

/// Whether any line of text drawn in the last frame reads `line`.
fn says(drawn: &Drawn, line: &str) -> bool {
    texts(drawn).iter().any(|(_, text, _)| text == line)
}

#[test]
fn a_card_click_with_a_playlist_loaded_asks_first_and_loads_nothing() -> Result<()> {
    // U-16: one click on a card must not end a running show.
    let size = (1440.0, 900.0);
    let show = Scenario {
        playlist: true,
        ..BASE
    };
    let at = text_at(show, size, "03-scene-2")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    frames.push(Vec::new());
    let drawn = draw_events(show, size, frames)?;
    assert!(
        loads(&drawn).is_empty(),
        "no Load before the answer: {:?}",
        drawn.all_actions
    );
    assert!(
        says(&drawn, "Preview"),
        "the question offers Preview in place of the load"
    );
    Ok(())
}

#[test]
fn closing_with_a_dirty_playlist_or_a_fullscreen_output_asks_before_quitting() -> Result<()> {
    // R-20: the title bar's Close is not a quit while a show is up.
    if !crate::prefs::default_custom_title_bar() {
        return Ok(());
    }
    let size = (1280.0, 720.0);
    let corner = egui::pos2(size.0 - 0.5, 0.5);
    for scenario in [
        Scenario {
            playlist: true,
            playlist_dirty: true,
            ..BASE
        },
        Scenario {
            output_fullscreen: true,
            ..BASE
        },
    ] {
        let mut frames = click_at(corner);
        frames.push(Vec::new());
        frames.push(Vec::new());
        let drawn = draw_events(scenario, size, frames)?;
        assert!(
            !drawn
                .all_actions
                .iter()
                .any(|action| matches!(action, Action::Quit)),
            "{}: Close asked to quit with no question: {:?}",
            scenario.name,
            drawn.all_actions
        );
        assert!(
            says(&drawn, "Keep running"),
            "{}: the question is drawn",
            scenario.name
        );
    }
    Ok(())
}

#[test]
fn closing_with_a_windowed_output_and_nothing_unsaved_quits_without_asking() -> Result<()> {
    if !crate::prefs::default_custom_title_bar() {
        return Ok(());
    }
    let size = (1280.0, 720.0);
    let corner = egui::pos2(size.0 - 0.5, 0.5);
    let drawn = draw_events(BASE, size, click_at(corner))?;
    assert!(
        drawn
            .all_actions
            .iter()
            .any(|action| matches!(action, Action::Quit)),
        "a windowed output is the normal editing state: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn another_strobe_controlling_this_one_leaves_the_title_bar_no_window_buttons() -> Result<()> {
    if !crate::prefs::default_custom_title_bar() {
        return Ok(());
    }
    let size = (1280.0, 720.0);
    let corner = egui::pos2(size.0 - 0.5, 0.5);
    let drawn = draw_events(
        Scenario {
            controlled: true,
            ..BASE
        },
        size,
        click_at(corner),
    )?;
    assert!(
        drawn.all_actions.is_empty()
            || !drawn
                .all_actions
                .iter()
                .any(|action| matches!(action, Action::Quit)),
        "a controller has no Close to press: {:?}",
        drawn.all_actions
    );
    assert!(
        !says(&drawn, "Keep running"),
        "and so no question about quitting"
    );
    Ok(())
}

#[test]
fn with_the_old_rule_set_a_card_click_over_a_playlist_loads_at_once() -> Result<()> {
    // U-16: the setting that brings back the load with no question.
    let size = (1440.0, 900.0);
    let show = Scenario {
        playlist: true,
        loads_at_once: true,
        ..BASE
    };
    let at = text_at(show, size, "03-scene-2")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    frames.push(Vec::new());
    let drawn = draw_events(show, size, frames)?;
    assert!(
        !loads(&drawn).is_empty(),
        "the load goes through: {:?}",
        drawn.all_actions
    );
    assert!(!says(&drawn, "Preview"), "and nothing was asked");
    Ok(())
}

#[test]
fn a_fav_slot_of_another_scene_asks_before_it_ends_a_playlist() -> Result<()> {
    // U-16: the fav slot is a hand load like a card.
    let size = (1440.0, 900.0);
    // Nothing plays by hand (the show does), so slot 1's "01-aurora" is
    // another scene.
    let show = Scenario {
        playlist: true,
        playing: false,
        mapped: true,
        side_tab: crate::ui::side::SideTab::Presets,
        ..BASE
    };
    let drawn = draw(show, size, 3)?;
    let Some(label) = texts(&drawn)
        .into_iter()
        .find(|(_, line, _)| line == "FAV")
        .map(|(_, _, rect)| rect)
    else {
        return Err(anyhow::anyhow!("no fav row"));
    };
    // Slot 1 is the first tile after the label.
    let at = egui::pos2(label.right() + 22.0, label.center().y);
    let mut frames = vec![Vec::new(); 3];
    frames.extend(click_at(at));
    frames.push(Vec::new());
    frames.push(Vec::new());
    let drawn = draw_events(show, size, frames)?;
    assert!(
        !drawn
            .all_actions
            .iter()
            .any(|action| matches!(action, Action::RecallFav(_))),
        "no recall before the answer: {:?}",
        drawn.all_actions
    );
    assert!(says(&drawn, "Preview"), "the question offers Preview");
    Ok(())
}

#[test]
fn ctrl_z_asks_the_app_to_undo_the_controls() -> Result<()> {
    let size = (1440.0, 900.0);
    let frames = vec![
        Vec::new(),
        Vec::new(),
        vec![press(egui::Key::Z, egui::Modifiers::COMMAND)],
        Vec::new(),
    ];
    let drawn = draw_events(BASE, size, frames)?;
    assert!(
        drawn.all_actions.contains(&Action::UndoControls),
        "Ctrl+Z is the undo: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn the_library_offers_a_playlist_from_the_favourites_and_from_a_search() -> Result<()> {
    let size = (1440.0, 900.0);
    let favourites = Scenario {
        ordered: true,
        ..BASE
    };
    let at = text_at(favourites, size, "New playlist from favourites")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    let drawn = draw_events(favourites, size, frames)?;
    assert!(
        drawn.all_actions.contains(&Action::NewPlaylistFromView(
            crate::ui::PlaylistSource::Favourites
        )),
        "the button starts a playlist of the favourites: {:?}",
        drawn.all_actions
    );
    Ok(())
}

#[test]
fn a_new_playlist_over_a_running_show_asks_first() -> Result<()> {
    let size = (1440.0, 900.0);
    let show = Scenario {
        ordered: true,
        playlist: true,
        ..BASE
    };
    let at = text_at(show, size, "New playlist from favourites")?;
    let mut frames = click_at(at);
    frames.push(Vec::new());
    frames.push(Vec::new());
    let drawn = draw_events(show, size, frames)?;
    assert!(
        !drawn
            .all_actions
            .iter()
            .any(|a| matches!(a, Action::NewPlaylistFromView(_))),
        "nothing before the answer: {:?}",
        drawn.all_actions
    );
    assert!(says(&drawn, "Start it"), "the question is asked");
    Ok(())
}

#[test]
fn a_preset_off_its_look_shows_revert_and_it_recalls_the_preset() -> Result<()> {
    let size = (1440.0, 900.0);
    let off = Scenario {
        side_tab: crate::ui::side::SideTab::Presets,
        modified_preset: true,
        ..BASE
    };
    let at = text_at(off, size, "Revert")?;
    let mut frames = vec![Vec::new(); 3];
    frames.extend(click_at(at));
    frames.push(Vec::new());
    let drawn = draw_events(off, size, frames)?;
    assert!(
        drawn
            .all_actions
            .contains(&Action::RecallPreset("Slow burn".to_string())),
        "Revert recalls the active preset: {:?}",
        drawn.all_actions
    );
    let steady = draw(
        Scenario {
            modified_preset: false,
            ..off
        },
        size,
        3,
    )?;
    assert!(!says(&steady, "Revert"), "no Revert while it matches");
    Ok(())
}

// ------------------------------------------------- screen readers (U-10)

/// Every node of `drawn`'s AccessKit tree as (role, name).
fn tree_nodes(drawn: &Drawn) -> Result<Vec<(egui::Role, String)>> {
    let tree = drawn
        .tree
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no AccessKit tree"))?;
    Ok(tree
        .nodes
        .iter()
        .map(|(_, node)| (node.role(), node.label().unwrap_or_default().to_string()))
        .collect())
}

fn has_node(nodes: &[(egui::Role, String)], role: egui::Role, name: &str) -> bool {
    nodes.iter().any(|(r, n)| *r == role && n == name)
}

#[test]
fn the_performance_controls_reach_a_screen_reader_with_names_and_roles() -> Result<()> {
    let drawn = draw_events_with(BASE, (1440.0, 900.0), vec![Vec::new(); 3], true)?;
    let nodes = tree_nodes(&drawn)?;
    for (role, name) in [
        (egui::Role::Button, "Blackout"),
        (egui::Role::Button, "Next scene in the library (Right)"),
        (egui::Role::Button, "Previous scene in the library (Left)"),
        (egui::Role::Button, "01-scene-0, playing"),
        (egui::Role::Button, "02-scene-1"),
        (egui::Role::Button, "More for 02-scene-1"),
        (egui::Role::Button, "Favourite 02-scene-1"),
        (egui::Role::ComboBox, "Sort by"),
        (egui::Role::TextInput, "Search the library"),
    ] {
        assert!(
            has_node(&nodes, role, name),
            "no {role:?} named {name:?} in {nodes:?}"
        );
    }
    Ok(())
}

#[test]
fn a_value_bar_carries_its_value_and_range_and_takes_a_value_from_a_screen_reader() -> Result<()> {
    let scenario = Scenario {
        name: "controls",
        panes: CONTROLS,
        ..BASE
    };
    let first = draw_events_with(scenario, (1440.0, 900.0), vec![Vec::new(); 3], true)?;
    let tree = first
        .tree
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no AccessKit tree"))?;
    let (_, bar) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == egui::Role::Slider
                && node
                    .label()
                    .is_some_and(|l| l.eq_ignore_ascii_case("speed"))
        })
        .ok_or_else(|| anyhow::anyhow!("no value bar named speed"))?;
    assert_eq!(bar.numeric_value(), Some(0.7_f32 as f64), "its value");
    assert_eq!(
        (bar.min_numeric_value(), bar.max_numeric_value()),
        (Some(0.0), Some(2.0)),
        "its range"
    );
    for action in [
        egui::accesskit::Action::SetValue,
        egui::accesskit::Action::Increment,
        egui::accesskit::Action::Decrement,
    ] {
        assert!(bar.supports_action(action), "the bar offers {action:?}");
    }
    let moved = draw_events_with(
        Scenario {
            screen_reader_sets: Some(("speed", 1.5)),
            ..scenario
        },
        (1440.0, 900.0),
        vec![Vec::new(); 4],
        true,
    )?;
    assert_eq!(
        moved.live_modified,
        first.live_modified + 1,
        "SetValue from a screen reader moved the control off its default"
    );
    let tree = moved
        .tree
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no AccessKit tree"))?;
    let value = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == egui::Role::Slider
                && node
                    .label()
                    .is_some_and(|l| l.eq_ignore_ascii_case("speed"))
        })
        .and_then(|(_, node)| node.numeric_value());
    assert_eq!(
        value,
        Some(1.5),
        "the bar now reads the value it was set to"
    );
    Ok(())
}

#[test]
fn the_deck_strip_is_named_for_a_screen_reader() -> Result<()> {
    let scenario = Scenario {
        name: "perform with a staged scene half in",
        previewing: true,
        deck_mix: 0.5,
        panes: &[],
        ..BASE
    };
    let drawn = draw_events_with(scenario, (1440.0, 900.0), vec![Vec::new(); 3], true)?;
    let nodes = tree_nodes(&drawn)?;
    for (role, name) in [
        (egui::Role::Slider, "Mix the next scene"),
        (egui::Role::ComboBox, "Blend mode"),
        (egui::Role::Button, "Take"),
        (egui::Role::Button, "Eject"),
    ] {
        assert!(
            has_node(&nodes, role, name),
            "no {role:?} named {name:?} in {nodes:?}"
        );
    }
    Ok(())
}

#[test]
fn the_deck_strips_picker_changes_the_blend_mode() -> Result<()> {
    // D1325: the strip says the mode it is in, and choosing another from the
    // list asks for it and moves nothing else.
    use crate::deck::DeckMode;
    let scenario = Scenario {
        name: "perform with a staged scene half in",
        previewing: true,
        deck_mix: 0.5,
        panes: &[],
        ..BASE
    };
    let size = (1440.0, 900.0);
    let picker = text_at(scenario, size, DeckMode::Mix.label())?;
    let mut events = click_at(picker);
    // The list takes a few frames to open.
    events.extend(vec![Vec::new(); 20]);
    let open = draw_events(scenario, size, events.clone())?;
    let choice = texts(&open)
        .into_iter()
        .find(|(_, text, _)| text == DeckMode::Screen.label())
        .map(|(_, _, rect)| rect.center())
        .ok_or_else(|| anyhow::anyhow!("the open list has no Screen"))?;
    for mode in DeckMode::ALL {
        assert!(says(&open, mode.label()), "the list offers {mode:?}");
    }
    events.extend(click_at(choice));
    let drawn = draw_events(scenario, size, events)?;
    let chosen: Vec<&Action> = drawn
        .all_actions
        .iter()
        .filter(|action| {
            matches!(
                action,
                Action::DeckMode(_) | Action::DeckMix(_) | Action::DeckTake
            )
        })
        .collect();
    assert!(
        chosen.contains(&&Action::DeckMode(DeckMode::Screen))
            && chosen
                .iter()
                .all(|action| matches!(action, Action::DeckMode(_))),
        "the pick asks for Screen alone: {chosen:?}"
    );
    Ok(())
}

#[test]
fn a_frame_with_no_screen_reader_builds_no_tree() -> Result<()> {
    let drawn = draw_events_with(BASE, (1440.0, 900.0), vec![Vec::new(); 3], false)?;
    assert!(
        drawn.tree.is_none(),
        "AccessKit off must mean no tree is built"
    );
    Ok(())
}

// ------------------------------------------- the library's toolbar and the rail

/// The interface sizes and window sizes (in pixels) the owner's layout
/// checks use: a small window at each size, where the toolbar and the rail
/// are tightest.
const INTERFACE_SIZES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];
const WINDOW_PIXELS: [(f32, f32); 2] = [(1100.0, 700.0), (1366.0, 768.0)];

/// The bounds of every AccessKit node named by one of `names`, as egui
/// rects, in the order of the nodes.
fn named_bounds(drawn: &Drawn, names: &[&str]) -> Vec<(String, Rect)> {
    let Some(tree) = drawn.tree.as_ref() else {
        return Vec::new();
    };
    tree.nodes
        .iter()
        .filter_map(|(_, node)| {
            let label = node.label()?;
            let bounds = node.bounds()?;
            names.contains(&label).then(|| {
                (
                    label.to_string(),
                    Rect::from_min_max(
                        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                    ),
                )
            })
        })
        .collect()
}

#[test]
fn the_librarys_toolbar_does_not_overlap_at_any_interface_size() -> Result<()> {
    const TOOLBAR: [&str; 6] = [
        "New scene",
        "List the scene folder again",
        "Make a thumbnail for every scene without a picture",
        "S",
        "M",
        "L",
    ];
    let mut failures = Vec::new();
    for zoom in INTERFACE_SIZES {
        for (width, height) in WINDOW_PIXELS {
            let size = (width / zoom, height / zoom);
            let drawn = draw_events_with(BASE, size, vec![Vec::new(); 4], true)?;
            let found = named_bounds(&drawn, &TOOLBAR);
            if found.len() < 6 {
                failures.push(format!(
                    "{zoom} at {width}x{height}: found {:?} of the toolbar",
                    found.iter().map(|(name, _)| name).collect::<Vec<_>>()
                ));
                continue;
            }
            for (i, (a, rect_a)) in found.iter().enumerate() {
                if rect_a.max.x > size.0 + 0.5 {
                    failures.push(format!(
                        "{zoom} at {width}x{height}: {a} runs off the right"
                    ));
                }
                for (b, rect_b) in found.iter().skip(i + 1) {
                    if rect_a.shrink(2.0).intersects(rect_b.shrink(2.0)) {
                        failures.push(format!(
                            "{zoom} at {width}x{height}: {a} {rect_a:?} overlaps {b} {rect_b:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn the_rail_shows_every_entry_whole_or_scrolls_whole_ones() -> Result<()> {
    let mut failures = Vec::new();
    for zoom in INTERFACE_SIZES {
        for (width, height) in WINDOW_PIXELS {
            let size = (width / zoom, height / zoom);
            let drawn = draw_events_with(BASE, size, vec![Vec::new(); 4], true)?;
            let found = named_bounds(&drawn, &["Library", "Settings"]);
            let rail: Vec<&(String, Rect)> = found
                .iter()
                .filter(|(_, rect)| rect.max.x <= crate::ui::theme::RAIL_WIDTH + 0.5)
                .collect();
            let Some((_, settings)) = rail.iter().find(|(name, _)| name == "Settings") else {
                failures.push(format!("{zoom} at {width}x{height}: no Settings entry"));
                continue;
            };
            if settings.max.y > size.1 + 0.5 {
                failures.push(format!(
                    "{zoom} at {width}x{height}: Settings {settings:?} is below the window"
                ));
            }
            // No entry is cut across by the edge of the rail's scroll area:
            // each is whole in view or wholly out of it.
            let labels = [
                "Library",
                "Controls",
                "Import",
                "Playlist",
                "Editor",
                "Mappings",
                "Diagnostics",
                "Settings",
            ];
            for (name, entry) in named_bounds(&drawn, &labels)
                .iter()
                .filter(|(_, rect)| rect.max.x <= crate::ui::theme::RAIL_WIDTH + 0.5)
            {
                for clipped in &drawn.shapes {
                    let ink = clipped.shape.visual_bounding_rect();
                    if !ink.is_finite() || !entry.expand(1.0).contains_rect(ink) {
                        continue;
                    }
                    let clip = clipped.clip_rect;
                    if clip.intersects(ink) && !clip.expand(0.5).contains_rect(ink) {
                        failures.push(format!(
                            "{zoom} at {width}x{height}: {name} {entry:?} is cut across by {clip:?}"
                        ));
                        break;
                    }
                }
            }
            if settings.height() < crate::ui::widgets::NAV_ITEM_COMPACT - 0.5 {
                failures.push(format!(
                    "{zoom} at {width}x{height}: Settings is only {} high",
                    settings.height()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Pictures of the library and of Settings > Remote (a pairing banner up) at
/// the interface sizes and window sizes the layout checks use, in the folder
/// `STROBE_UI_SHOTS` names. Drawn in points: a window of W by H pixels at
/// interface size Z is W/Z by H/Z points, which is all the layout sees.
#[test]
fn layout_pictures_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let remote = Scenario {
        name: "remote",
        lan: true,
        panes: &[Pane::Settings],
        ..BASE
    };
    let library = Scenario {
        name: "library",
        ..BASE
    };
    for scenario in [library, remote] {
        for zoom in INTERFACE_SIZES {
            for (width, height) in WINDOW_PIXELS {
                let size = (width / zoom, height / zoom);
                let mut drawn = draw(scenario, size, 20)?;
                let name = format!("{}-{zoom}-{width}x{height}.png", scenario.name);
                if !shoot(&mut drawn, size, &dir.join(name))? {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

/// The swallowed-key hint as it is drawn, for the pull request (U-13,
/// D1090): Tab onto a control, then Right. Writes `key-hint.png` to the
/// folder `STROBE_UI_SHOTS` names; without the variable it does nothing.
#[test]
fn the_swallowed_key_hint_picture_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let size = (1366.0, 768.0);
    let mut frames = vec![Vec::new(); 3];
    frames.push(vec![press(egui::Key::Tab, egui::Modifiers::NONE)]);
    frames.push(Vec::new());
    frames.push(vec![press(egui::Key::ArrowRight, egui::Modifiers::NONE)]);
    frames.extend(vec![Vec::new(); 12]);
    let scenario = Scenario {
        panes: CONTROLS,
        long_scene: true,
        ..BASE
    };
    let mut drawn = draw_events(scenario, size, frames)?;
    shoot(&mut drawn, size, &PathBuf::from(dir).join("key-hint.png"))?;
    Ok(())
}

/// The question a Shadertoy re-import asks, for the pull request (D1168).
/// Writes `replace.png` to the folder `STROBE_UI_SHOTS` names; without the
/// variable it does nothing.
#[test]
fn the_replace_question_picture_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let size = (1366.0, 768.0);
    let scenario = Scenario {
        replace: true,
        ..BASE
    };
    let mut drawn = draw(scenario, size, 40)?;
    shoot(&mut drawn, size, &PathBuf::from(dir).join("replace.png"))?;
    Ok(())
}

#[test]
fn a_pairing_banner_that_arrives_is_whole_in_its_scroll_area() -> Result<()> {
    let remote = Scenario {
        name: "remote",
        lan: true,
        panes: &[Pane::Settings],
        ..BASE
    };
    let mut failures = Vec::new();
    for zoom in INTERFACE_SIZES {
        // The owner's two windows, and the heights around them. Below about
        // 340 points of window the page's view is shorter than the 32-point
        // button, and nothing can show it whole.
        let heights = (500..=800).step_by(20).map(|h| (1100.0, h as f32));
        for (width, height) in WINDOW_PIXELS.into_iter().chain(heights) {
            let size = (width / zoom, height / zoom);
            if size.1 < 340.0 {
                continue;
            }
            let drawn = draw_events_with(remote, size, vec![Vec::new(); 40], true)?;
            let buttons = named_bounds(&drawn, &["Approve", "Deny"]);
            if buttons.len() != 2 {
                failures.push(format!("{zoom} at {width}x{height}: {buttons:?}"));
                continue;
            }
            for (name, rect) in buttons {
                // The clip the button's own text was painted in is the scroll
                // area's view.
                let clip = drawn.shapes.iter().find_map(|clipped| {
                    if let egui::Shape::Text(text) = &clipped.shape
                        && text.galley.text() == name
                    {
                        Some(clipped.clip_rect)
                    } else {
                        None
                    }
                });
                let Some(clip) = clip else {
                    failures.push(format!(
                        "{zoom} at {width}x{height}: {name} {rect:?} was not drawn; size {size:?}"
                    ));
                    continue;
                };
                if !clip.expand(0.5).contains_rect(rect) {
                    failures.push(format!(
                        "{zoom} at {width}x{height}: {name} {rect:?} is cut by its view {clip:?}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// A secondary (right) click: the pointer moves, then a press and a release.
fn right_click_at(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let event = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![
        vec![egui::Event::PointerMoved(at)],
        vec![event(true)],
        vec![event(false)],
    ]
}

/// The pane in front after `frames`, whether any egui popup is still open,
/// and how many lines of text are drawn (a select's list adds its options).
fn after_esc(
    scenario: Scenario,
    size: (f32, f32),
    mut frames: Vec<Vec<egui::Event>>,
    escapes: usize,
) -> Result<(Option<Pane>, bool, usize)> {
    frames.extend(vec![Vec::new(); 4]);
    for _ in 0..escapes {
        frames.extend(esc_frames());
        frames.extend(vec![Vec::new(); 2]);
    }
    let drawn = draw_events(scenario, size, frames)?;
    let lines = texts(&drawn).len();
    Ok((drawn.main, egui::Popup::is_any_open(&drawn.ctx), lines))
}

#[test]
fn esc_closes_an_open_select_list_and_keeps_the_view_then_a_second_esc_goes_back() -> Result<()> {
    // D1090: the popup's Esc is the innermost, whatever order the shell and
    // the popup read the key in.
    use crate::ui::settings::SettingsPage;
    let scenario = Scenario {
        settings_page: Some(SettingsPage::Audio),
        audio_capture: true,
        panes: &[Pane::Browser, Pane::Settings],
        ..BASE
    };
    let size = (1440.0, 1000.0);
    let drawn = draw(scenario, size, 6)?;
    let Some(select) = texts(&drawn)
        .into_iter()
        .find(|(_, line, rect)| line == "Default input" && rect.left() > 600.0)
        .map(|(_, _, rect)| rect.center())
    else {
        return Err(anyhow::anyhow!(
            "no audio input select: {:?}",
            texts(&drawn)
        ));
    };
    let open = click_at(select);
    // Settled: the first frames lay the page out without its scroll bar.
    let (_, _, closed_lines) = after_esc(scenario, size, vec![Vec::new(); 8], 0)?;
    let (main, _, lines) = after_esc(scenario, size, open.clone(), 0)?;
    assert!(
        lines > closed_lines,
        "set up: the click opened the select list ({lines} lines, {closed_lines} closed)"
    );
    assert_eq!(main, Some(Pane::Settings), "set up: Settings is in front");
    let (main, _, lines) = after_esc(scenario, size, open.clone(), 1)?;
    assert_eq!(lines, closed_lines, "Esc closes the list");
    assert_eq!(main, Some(Pane::Settings), "and the view stays");
    let (main, _, _) = after_esc(scenario, size, open, 2)?;
    assert_ne!(main, Some(Pane::Settings), "the second Esc goes back");
    Ok(())
}

#[test]
fn esc_closes_a_context_menu_and_keeps_the_view_then_a_second_esc_goes_back() -> Result<()> {
    let scenario = Scenario {
        panes: &[Pane::Controls, Pane::Browser],
        ..BASE
    };
    let size = (1440.0, 900.0);
    let at = text_at(scenario, size, "03-scene-2")?;
    let open = right_click_at(at);
    let (main, popup, _) = after_esc(scenario, size, open.clone(), 0)?;
    assert!(popup, "set up: the right click opened the card's menu");
    assert_eq!(main, Some(Pane::Browser), "set up: the library is in front");
    let (main, popup, _) = after_esc(scenario, size, open.clone(), 1)?;
    assert!(!popup, "Esc closes the menu");
    assert_eq!(main, Some(Pane::Browser), "and the view stays");
    let (main, _, _) = after_esc(scenario, size, open, 2)?;
    assert_ne!(main, Some(Pane::Browser), "the second Esc goes back");
    Ok(())
}

#[test]
fn a_tooltip_on_screen_does_not_swallow_esc_and_a_modal_keeps_its_own() -> Result<()> {
    let scenario = Scenario {
        panes: &[Pane::Controls, Pane::Browser],
        ..BASE
    };
    let size = (1440.0, 900.0);
    // Hover a card long enough for its tooltip, then Esc.
    let at = text_at(scenario, size, "03-scene-2")?;
    let mut frames = vec![vec![egui::Event::PointerMoved(at)]];
    frames.extend(vec![Vec::new(); 90]);
    let (main, _, _) = after_esc(scenario, size, frames, 1)?;
    assert_ne!(
        main,
        Some(Pane::Browser),
        "a tooltip is not an Esc to swallow"
    );
    // The question a card click asks while a show plays is a modal: Esc
    // answers it and the view stays.
    let show = Scenario {
        playlist: true,
        ..scenario
    };
    let at = text_at(show, size, "03-scene-2")?;
    let (main, _, _) = after_esc(show, size, click_at(at), 1)?;
    assert_eq!(
        main,
        Some(Pane::Browser),
        "Esc answers the modal, not the view"
    );
    Ok(())
}

/// A key press and its release, a frame each.
fn tap(key: egui::Key) -> Vec<Vec<egui::Event>> {
    vec![
        vec![press(key, egui::Modifiers::NONE)],
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    ]
}

/// What [`number_entry_open`] gives: the scenario, its size and the frames.
type OpenEntry = (Scenario, (f32, f32), Vec<Vec<egui::Event>>);

/// Frames that open the number entry of the Blur bar in the Controls view
/// (a click, then past the double-click window), and the size they are for.
fn number_entry_open() -> Result<OpenEntry> {
    let scenario = Scenario {
        long_scene: true,
        panes: CONTROLS,
        ..BASE
    };
    let size = (1920.0, 1080.0);
    let drawn = draw(scenario, size, 3)?;
    let Some(label) = texts(&drawn)
        .into_iter()
        .find(|(_, line, _)| line == "Blur")
        .map(|(_, _, rect)| rect)
    else {
        return Err(anyhow::anyhow!("no Blur row in the Controls view"));
    };
    let at = egui::pos2(label.right() + 120.0, label.center().y);
    let mut frames = vec![Vec::new(); 3];
    frames.extend(click_at(at));
    frames.extend(vec![Vec::new(); 40]);
    Ok((scenario, size, frames))
}

#[test]
fn the_arrows_in_a_number_entry_move_its_cursor_and_the_entry_stays_open() -> Result<()> {
    let (scenario, size, mut frames) = number_entry_open()?;
    let open = draw_events(scenario, size, frames.clone())?;
    assert!(
        open.ctx.text_edit_focused(),
        "set up: the entry has the keyboard"
    );
    // Right first, with the cursor at the end of the text: the one the real
    // window moved to the next control.
    let mut first = frames.clone();
    first.extend(tap(egui::Key::ArrowRight));
    first.push(Vec::new());
    let drawn = draw_events_with(scenario, size, first, true)?;
    assert!(
        drawn.ctx.text_edit_focused(),
        "Right at the end of the text keeps the entry"
    );
    frames.push(vec![press(egui::Key::A, egui::Modifiers::COMMAND)]);
    frames.push(vec![typed("12")]);
    frames.extend(tap(egui::Key::ArrowLeft));
    frames.push(vec![typed("3")]);
    frames.extend(vec![Vec::new(); 2]);
    let drawn = draw_events(scenario, size, frames.clone())?;
    assert!(
        drawn.ctx.text_edit_focused(),
        "Left inside the entry moves the cursor and keeps the entry"
    );
    assert!(
        says(&drawn, "132"),
        "12, Left, 3 reads 132: {:?}",
        texts(&drawn)
    );
    for key in [
        egui::Key::ArrowRight,
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::Home,
        egui::Key::End,
        egui::Key::ArrowLeft,
    ] {
        frames.extend(tap(key));
        frames.push(Vec::new());
        let drawn = draw_events(scenario, size, frames.clone())?;
        assert!(
            drawn.ctx.text_edit_focused(),
            "{key:?} inside the entry leaves it open and focused"
        );
        assert!(
            !drawn.all_actions.contains(&Action::NextScene)
                && !drawn.all_actions.contains(&Action::PrevScene),
            "{key:?} runs no cue: {:?}",
            drawn.all_actions
        );
    }
    Ok(())
}

#[test]
fn the_arrows_in_a_number_entry_stay_in_it_when_the_window_has_lost_the_os_focus() -> Result<()> {
    // The reported fault: Right, Up and Down in an open entry moved the
    // focus to the neighbouring control. The entry asked for the keyboard
    // on every frame its response did not report focus, and that response
    // also needs the window itself focused; the request wiped the text
    // field's own arrow-key filter each frame, so egui's focus navigation
    // took the arrows (D1091).
    let (scenario, size, open) = number_entry_open()?;
    for key in [
        egui::Key::ArrowRight,
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::ArrowLeft,
        egui::Key::Home,
        egui::Key::End,
    ] {
        let mut frames = open.clone();
        frames.extend(tap(key));
        frames.push(Vec::new());
        // Every frame is one the window is not focused in.
        for frame in &mut frames {
            frame.push(egui::Event::WindowFocused(false));
        }
        let drawn = draw_events(scenario, size, frames)?;
        assert!(
            drawn.ctx.text_edit_focused(),
            "{key:?} in the open entry keeps the entry, window unfocused"
        );
        assert!(
            !drawn.all_actions.contains(&Action::NextScene)
                && !drawn.all_actions.contains(&Action::PrevScene),
            "{key:?} runs no cue: {:?}",
            drawn.all_actions
        );
    }
    Ok(())
}

// --------------------------------------- the walk through a show (D1153, D1154)

/// The words of every line drawn within `area`.
fn lines_in(drawn: &Drawn, area: Rect) -> Vec<String> {
    texts(drawn)
        .into_iter()
        .filter(|(_, _, rect)| area.contains(rect.center()))
        .map(|(_, text, _)| text)
        .collect()
}

#[test]
fn a_staged_scene_keeps_its_strip_in_every_view() -> Result<()> {
    // The strip was drawn only with no pane open, which no click leads to.
    let mains = Pane::ALL
        .into_iter()
        .filter(|pane| pane.dock() == crate::workspace::Dock::Main);
    for pane in mains {
        let panes: &'static [Pane] = match pane {
            Pane::Browser => &[Pane::Inspector, Pane::Browser],
            Pane::Controls => &[Pane::Inspector, Pane::Controls],
            Pane::Import => &[Pane::Inspector, Pane::Import],
            Pane::Diagnostics => &[Pane::Inspector, Pane::Diagnostics],
            Pane::Settings => &[Pane::Inspector, Pane::Settings],
            Pane::Playlist => &[Pane::Inspector, Pane::Playlist],
            Pane::Map => &[Pane::Inspector, Pane::Map],
            Pane::Editor => &[Pane::Inspector, Pane::Editor],
            Pane::Inspector => continue,
        };
        let scenario = Scenario {
            name: "staged",
            previewing: true,
            deck_mix: 0.5,
            panes,
            ..BASE
        };
        for size in [(1366.0, 768.0), (900.0, 600.0)] {
            let drawn = draw(scenario, size, 5)?;
            for word in ["Take", "BLACKOUT"] {
                assert!(says(&drawn, word), "{pane:?} at {size:?}: no {word}");
            }
            assert!(
                says(&drawn, "STAGED"),
                "{pane:?} at {size:?} does not say a scene is staged"
            );
            // The last word of the strip is whole: it ran under the side
            // panel at 1366x768.
            let whole = drawn.shapes.iter().any(|clipped| {
                if let egui::Shape::Text(text) = &clipped.shape {
                    text.galley.text() == "Eject"
                        && clipped.clip_rect.contains_rect(text.visual_bounding_rect())
                } else {
                    false
                }
            });
            assert!(whole, "{pane:?} at {size:?}: Eject is cut");
        }
        let at = text_at(scenario, (1366.0, 768.0), "Take")?;
        let drawn = draw_events(scenario, (1366.0, 768.0), click_at(at))?;
        assert!(
            drawn.all_actions.contains(&Action::DeckTake),
            "{pane:?}: Take takes it: {:?}",
            drawn.all_actions
        );
    }
    Ok(())
}

#[test]
fn an_output_nobody_sees_is_not_called_live() -> Result<()> {
    for size in [(1366.0, 768.0), (900.0, 600.0)] {
        let hidden = draw(
            Scenario {
                output_visible: false,
                ..BASE
            },
            size,
            3,
        )?;
        assert!(says(&hidden, "OUTPUT HIDDEN"), "the badge at {size:?}");
        assert!(!says(&hidden, "LIVE"), "and not LIVE beside it at {size:?}");
        let minimised = draw(
            Scenario {
                output_minimised: true,
                ..BASE
            },
            size,
            3,
        )?;
        assert!(
            says(&minimised, "OUTPUT MINIMISED") && !says(&minimised, "LIVE"),
            "a minimised output is named as that at {size:?} (D1176)"
        );
        let shown = draw(BASE, size, 3)?;
        assert!(says(&shown, "LIVE"), "a shown output is live at {size:?}");
        assert!(!says(&shown, "OUTPUT HIDDEN"), "and not hidden at {size:?}");
        let dark = draw(
            Scenario {
                output_visible: false,
                blackout: true,
                ..BASE
            },
            size,
            3,
        )?;
        assert!(
            says(&dark, "BLACKOUT ON"),
            "blackout still says so at {size:?}"
        );
        assert!(
            !says(&dark, "OUTPUT HIDDEN"),
            "and keeps the preview's badge at {size:?}"
        );
    }
    Ok(())
}

#[test]
fn back_loads_the_scene_a_wrong_click_replaced() -> Result<()> {
    let size = (1366.0, 768.0);
    let wrong = Scenario { back: true, ..BASE };
    let at = text_at(wrong, size, "Back")?;
    let drawn = draw_events(wrong, size, click_at(at))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::BackToScene],
        "one click, one action"
    );
    assert!(
        !says(&draw(BASE, size, 3)?, "Back"),
        "nothing to go back to, no button"
    );
    // Below 900 points it is an icon beside Next (D1172).
    let small = (800.0, 600.0);
    let drawn = draw_events_with(wrong, small, vec![Vec::new(); 3], true)?;
    let icon = drawn
        .tree
        .as_ref()
        .and_then(|tree| {
            tree.nodes.iter().find_map(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Back:"))
                    .then(|| node.bounds())
                    .flatten()
            })
        })
        .ok_or_else(|| anyhow::anyhow!("no Back at {small:?}"))?;
    let at = egui::pos2(
        ((icon.x0 + icon.x1) / 2.0) as f32,
        ((icon.y0 + icon.y1) / 2.0) as f32,
    );
    assert_eq!(
        draw_events(wrong, small, click_at(at))?.all_actions,
        vec![Action::BackToScene],
        "the icon does the same"
    );
    let show = Scenario {
        playlist: true,
        ..wrong
    };
    assert!(
        !says(&draw(show, size, 3)?, "Back"),
        "a playlist has Previous"
    );
    Ok(())
}

#[test]
fn escape_from_the_load_question_leaves_the_show_as_it_was() -> Result<()> {
    // It used to stage the scene: a stray click could not be taken back.
    let size = (1440.0, 900.0);
    let show = Scenario {
        playlist: true,
        ..BASE
    };
    let card = text_at(show, size, "03-scene-2")?;
    let mut asked = click_at(card);
    asked.extend(vec![Vec::new(); 20]);
    let mut frames = asked.clone();
    frames.push(vec![press(egui::Key::Escape, egui::Modifiers::NONE)]);
    frames.push(Vec::new());
    let drawn = draw_events(show, size, frames)?;
    assert!(
        drawn.all_actions.is_empty(),
        "Escape does nothing: {:?}",
        drawn.all_actions
    );
    let find = |line: &str| -> Result<egui::Pos2> {
        texts(&draw_events(show, size, asked.clone())?)
            .into_iter()
            .find(|(_, text, _)| text == line)
            .map(|(_, _, rect)| rect.center())
            .ok_or_else(|| anyhow::anyhow!("the question has no {line:?}"))
    };
    for (line, wanted) in [
        ("Keep the playlist", Vec::new()),
        ("Preview", vec![Action::Preview(2)]),
        ("Load, end the playlist", vec![Action::Load(2)]),
    ] {
        let at = find(line)?;
        let mut frames = asked.clone();
        frames.extend(click_at(at));
        frames.push(Vec::new());
        let drawn = draw_events(show, size, frames)?;
        assert_eq!(drawn.all_actions, wanted, "{line}");
    }
    Ok(())
}

#[test]
fn a_cards_menu_starts_a_playlist_and_adds_to_a_loaded_one() -> Result<()> {
    let size = (1440.0, 900.0);
    let names = vec!["03-scene-2".to_string()];
    let show = Scenario {
        playlist: true,
        ..BASE
    };
    for (scenario, entry, wanted) in [
        (
            BASE,
            "New playlist from this scene",
            Action::NewPlaylistFrom(names.clone()),
        ),
        (
            show,
            "Add to playlist",
            Action::AddScenesToPlaylist(names.clone()),
        ),
    ] {
        let card = text_at(scenario, size, "03-scene-2")?;
        let mut open = right_click_at(card);
        open.push(Vec::new());
        open.push(Vec::new());
        let at = texts(&draw_events(scenario, size, open.clone())?)
            .into_iter()
            .find(|(_, text, _)| text == entry)
            .map(|(_, _, rect)| rect.center())
            .ok_or_else(|| anyhow::anyhow!("the menu has no {entry:?}"))?;
        open.extend(click_at(at));
        let drawn = draw_events(scenario, size, open)?;
        assert_eq!(drawn.all_actions, vec![wanted], "{entry}");
    }
    Ok(())
}

#[test]
fn saving_a_playlist_with_no_file_asks_where() -> Result<()> {
    // The page has no path field while a playlist is loaded, so Save could
    // only refuse.
    let size = (1440.0, 900.0);
    let show = Scenario {
        name: "a playlist built by hand",
        playlist: true,
        playlist_dirty: true,
        panes: &[Pane::Playlist],
        ..BASE
    };
    let at = text_at(show, size, "Save")?;
    let drawn = draw_events(show, size, click_at(at))?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::Browse(crate::picker::Purpose::SavePlaylist)],
        "the save dialog opens"
    );
    Ok(())
}

#[test]
fn a_rows_buttons_keep_their_order_in_a_narrow_window() -> Result<()> {
    let show = Scenario {
        playlist: true,
        panes: &[Pane::Playlist],
        ..BASE
    };
    for size in [(1440.0, 900.0), (480.0, 900.0)] {
        let x = |line: &str| text_at(show, size, line).map(|at| at.x);
        let (open, save, unload) = (x("Open...")?, x("Save")?, x("Unload")?);
        assert!(
            open < save && save < unload,
            "Open, Save, Unload at {size:?}: {open} {save} {unload}"
        );
    }
    Ok(())
}

#[test]
fn the_panel_offers_the_library_only_when_it_is_somewhere_else() -> Result<()> {
    let size = (1366.0, 768.0);
    let library = Scenario {
        playing: false,
        ..BASE
    };
    let drawn = draw(library, size, 3)?;
    assert!(says(&drawn, "No scene playing"), "the empty panel");
    assert!(!says(&drawn, "Open library"), "the library is right there");
    let settings = Scenario {
        panes: &[Pane::Settings, Pane::Inspector],
        ..library
    };
    assert!(
        says(&draw(settings, size, 3)?, "Open library"),
        "from Settings it leads there"
    );
    Ok(())
}

#[test]
fn the_time_left_is_the_largest_number_on_the_strip() -> Result<()> {
    let size = (1366.0, 768.0);
    let show = Scenario {
        playlist: true,
        ..BASE
    };
    let drawn = draw(show, size, 3)?;
    let strip = Rect::from_min_max(
        egui::pos2(0.0, size.1 - crate::ui::transport::HEIGHT - 24.0),
        egui::pos2(size.0, size.1),
    );
    let words = lines_in(&drawn, strip);
    let time = words
        .iter()
        .find(|line| line.starts_with("-02:19"))
        .ok_or_else(|| anyhow::anyhow!("no time left in {words:?}"))?;
    let height = |line: &str| {
        texts(&drawn)
            .into_iter()
            .filter(|(_, text, rect)| text == line && strip.contains(rect.center()))
            .map(|(_, _, rect)| rect.height())
            .fold(0.0, f32::max)
    };
    assert!(
        height(time) > height("128 BPM"),
        "the time is larger than the tempo: {} {}",
        height(time),
        height("128 BPM")
    );
    Ok(())
}

/// The question a card click asks over a playlist and a card's menu, and Back, for the
/// pull request (D1153, D1154): `walk-question.png`, `walk-menu.png` and
/// `walk-back.png` in the folder `STROBE_UI_SHOTS` names; nothing without the variable.
#[test]
fn the_walks_pictures_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let size = (1366.0, 768.0);
    let show = Scenario {
        playlist: true,
        ..BASE
    };
    let card = text_at(BASE, size, "03-scene-2")?;
    for (name, scenario, mut frames) in [
        ("walk-question", show, click_at(card)),
        ("walk-menu", BASE, right_click_at(card)),
        (
            "walk-back",
            Scenario { back: true, ..BASE },
            vec![Vec::new()],
        ),
    ] {
        frames.extend(vec![Vec::new(); 30]);
        let mut drawn = draw_events(scenario, size, frames)?;
        shoot(&mut drawn, size, &dir.join(format!("{name}.png")))?;
    }
    Ok(())
}

#[test]
fn the_tag_editor_shows_the_whole_word_cancel() -> Result<()> {
    let tagging = Scenario {
        name: "tagging",
        tagging: true,
        side_tab: crate::ui::side::SideTab::Edit,
        ..BASE
    };
    for size in [(1366.0, 768.0), (1920.0, 1080.0)] {
        let drawn = draw(tagging, size, 5)?;
        let mut seen = 0;
        for clipped in &drawn.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "Cancel"
            {
                seen += 1;
                let ink = text.visual_bounding_rect();
                assert!(
                    clipped.clip_rect.contains_rect(ink) && text.galley.rows.len() == 1,
                    "Cancel {ink:?} is cut by {:?} at {size:?}",
                    clipped.clip_rect
                );
            }
        }
        assert_eq!(seen, 2, "the browser's and the panel's, at {size:?}");
    }
    Ok(())
}

/// A window on the Controls page, driven step by step: each step draws the
/// frames so far, finds what it needs and adds its events (D1224).
///
/// Every new look draws the run again from its first frame, so what a test
/// costs grows with the square of its steps: two short tests beat a long one.
struct Drive {
    scenario: Scenario,
    size: (f32, f32),
    frames: Vec<Vec<egui::Event>>,
    /// The last look, for as long as nothing it was drawn from changes.
    last: std::cell::RefCell<Option<Look>>,
}

/// What [`Drive::drawn`] drew, and what it drew it from.
struct Look {
    scenario: Scenario,
    size: (f32, f32),
    frames: Vec<Vec<egui::Event>>,
    drawn: std::rc::Rc<Drawn>,
}

impl Drive {
    const SIZE: (f32, f32) = (1440.0, 1000.0);

    fn new() -> Self {
        let scenario = Scenario {
            name: "reactions",
            panes: CONTROLS,
            ..BASE
        };
        Self {
            scenario,
            size: Self::SIZE,
            frames: vec![Vec::new(); 3],
            last: std::cell::RefCell::default(),
        }
    }

    /// The window after the frames so far, drawn once however often it is
    /// looked at.
    fn drawn(&self) -> Result<std::rc::Rc<Drawn>> {
        if let Some(look) = &*self.last.borrow()
            && look.scenario == self.scenario
            && look.size == self.size
            && look.frames == self.frames
        {
            return Ok(std::rc::Rc::clone(&look.drawn));
        }
        let drawn = std::rc::Rc::new(self.fresh()?);
        *self.last.borrow_mut() = Some(Look {
            scenario: self.scenario,
            size: self.size,
            frames: self.frames.clone(),
            drawn: std::rc::Rc::clone(&drawn),
        });
        Ok(drawn)
    }

    /// Every line the window reads.
    fn texts(&self) -> Result<Vec<(usize, String, Rect)>> {
        let drawn = self.drawn()?;
        Ok(texts(&drawn))
    }

    /// What [`Drive::drawn`] shows, drawn anew and the caller's own:
    /// [`shoot`] changes it.
    fn fresh(&self) -> Result<Drawn> {
        draw_events_with(self.scenario, self.size, self.frames.clone(), true)
    }

    /// Where `line` is drawn now: the last one painted, which is a menu's
    /// before a row's.
    fn find(&self, line: &str) -> Result<egui::Pos2> {
        let drawn = self.drawn()?;
        texts(&drawn)
            .into_iter()
            .rfind(|(_, text, _)| text == line)
            .map(|(_, _, rect)| rect.center())
            .ok_or_else(|| anyhow::anyhow!("nothing reads {line:?}: {:?}", texts(&drawn)))
    }

    fn then(&mut self, events: Vec<Vec<egui::Event>>) {
        self.frames.extend(events);
        // A menu takes a frame to size itself.
        self.frames.extend(vec![Vec::new(); 3]);
    }

    fn click(&mut self, line: &str) -> Result<()> {
        let at = self.find(line)?;
        self.then(click_at(at));
        Ok(())
    }

    /// A right click on the first row called `line`: the scene's come before
    /// the output's, and the macro strip's cards are along the bottom.
    fn right_click(&mut self, line: &str) -> Result<()> {
        let at = self
            .texts()?
            .into_iter()
            .find(|(_, text, rect)| text == line && rect.bottom() < 850.0)
            .map(|(_, _, rect)| rect.center())
            .ok_or_else(|| anyhow::anyhow!("no row reads {line:?}"))?;
        self.then(right_click_at(at));
        Ok(())
    }

    /// Chooses `option` in the reaction card's `cell`, opening its list if
    /// the options are not side by side.
    fn choose(&mut self, cell: &str, option: &str) -> Result<()> {
        if !self.has(option)? {
            self.click_named(cell)?;
        }
        self.click(option)
    }

    /// Brings the row called `line` into sight with the wheel.
    fn show(&mut self, line: &str) -> Result<()> {
        // Above the macro strip, which has names of its own.
        let low = (self.size.1 - 150.0).min(850.0);
        for _ in 0..8 {
            let seen = self
                .texts()?
                .iter()
                .any(|(_, text, rect)| text == line && rect.top() > 60.0 && rect.bottom() < low);
            if seen {
                return Ok(());
            }
            let middle = egui::pos2(self.size.0 / 2.0, self.size.1 / 2.0);
            self.frames.push(vec![egui::Event::PointerMoved(middle)]);
            self.frames.push(vec![egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -300.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.settle();
        }
        Err(anyhow::anyhow!("{line:?} does not come into sight"))
    }

    /// Lets a scroll come to rest, so that a click does not chase it.
    fn settle(&mut self) {
        self.frames.extend(vec![Vec::new(); 30]);
    }

    fn key(&mut self, key: egui::Key) {
        self.then(tap(key));
    }

    /// Where the widget a screen reader calls `name` is: an icon's or a
    /// swatch's, which paints no words.
    fn named(&self, name: &str) -> Result<Option<egui::Pos2>> {
        let drawn = self.drawn()?;
        let tree = drawn.tree.as_ref();
        let found = tree.and_then(|tree| {
            let mut nodes = tree.nodes.iter().map(|(_, node)| node);
            nodes.find(|node| node.label() == Some(name))
        });
        Ok(found.and_then(|node| node.bounds()).map(|at| {
            egui::pos2(
                f64::midpoint(at.x0, at.x1) as f32,
                f64::midpoint(at.y0, at.y1) as f32,
            )
        }))
    }

    fn click_named(&mut self, name: &str) -> Result<()> {
        let at = self
            .named(name)?
            .ok_or_else(|| anyhow::anyhow!("nothing is called {name:?}"))?;
        self.then(click_at(at));
        Ok(())
    }

    fn has(&self, line: &str) -> Result<bool> {
        Ok(self.texts()?.iter().any(|(_, text, _)| text == line))
    }
}

#[test]
fn a_right_click_on_the_preview_offers_to_keep_the_output_on_top() -> Result<()> {
    let mut window = Drive::new();
    window.right_click("LIVE")?;
    for line in [
        "Keep output on top",
        "Fullscreen output",
        "Side by side with the controls",
        "Small, in the corner",
        "Hide output",
    ] {
        assert!(window.has(line)?, "the menu offers {line:?}");
    }
    window.click("Keep output on top")?;
    assert!(!window.has("Keep output on top")?, "a choice closes it");
    assert!(
        window
            .drawn()?
            .all_actions
            .contains(&Action::KeepOnTop(crate::prefs::OnTop::Output)),
        "and asks for it"
    );
    Ok(())
}

#[test]
fn a_fullscreen_output_is_not_offered_to_be_kept_on_top() -> Result<()> {
    let mut window = Drive::new();
    window.scenario.output_fullscreen = true;
    window.right_click("LIVE")?;
    assert!(window.has("Leave fullscreen")?, "the menu knows it is");
    window.click("Keep output on top")?;
    let drawn = window.drawn()?;
    let asked = &drawn.all_actions;
    assert!(
        !asked
            .iter()
            .any(|action| matches!(action, Action::KeepOnTop(_))),
        "it would hide the controls on one screen (D1356): {asked:?}"
    );
    Ok(())
}

#[test]
fn a_right_click_makes_a_control_react_and_one_click_takes_it_off() -> Result<()> {
    use strobe_scene::control::react::{Band, Event, Follow, Source};
    let mut window = Drive::new();
    window.right_click("Speed")?;
    for line in [
        "Reset to the default",
        "Pin as a macro",
        "Map to MIDI, gamepad or OSC",
    ] {
        assert!(window.has(line)?, "the menu still offers {line:?}");
    }
    assert!(!window.has("Stop reacting")?, "nothing to stop yet");
    window.click("React to the music")?;
    let drawn = window.drawn()?;
    let [(name, reaction)] = drawn.reactions.as_slice() else {
        return Err(anyhow::anyhow!("one reacts: {:?}", drawn.reactions));
    };
    assert_eq!(name, "speed", "the control that was clicked");
    assert_eq!(
        reaction.source,
        Source::Band {
            band: Band::Bass,
            follow: Follow::Hits
        },
        "it moves on the bass at once"
    );
    assert!(reaction.amount.abs() >= 0.5, "far enough to be seen");
    for line in ["React to", "Moves with", "Attack", "Release", "Amount"] {
        assert!(window.has(line)?, "the editor has {line:?} under the row");
    }

    window.choose("React to", "Drop")?;
    let source = window.drawn()?.reactions.first().map(|(_, r)| r.source);
    assert_eq!(
        source,
        Some(Source::Event { event: Event::Drop }),
        "chosen in two clicks"
    );
    assert!(window.has("Try it")?, "a drop can be tried without one");

    window.click("Done")?;
    assert!(!window.has("Attack")?, "the editor closes");
    assert_eq!(window.drawn()?.reactions.len(), 1, "and it goes on");
    // A right click on the row's mark is one on the row.
    let mark = window.find("Drop")?;
    window.then(right_click_at(mark));
    assert!(window.has("Stop reacting")?, "the row's menu");
    assert!(!window.has("Attack")?, "and nothing else");
    window.key(egui::Key::Escape);
    // The row's mark says what it reacts to and opens the editor again.
    window.click("Drop")?;
    assert!(window.has("Attack")?, "the mark opens it");
    window.click("Stop reacting")?;
    assert!(window.drawn()?.reactions.is_empty(), "one click ends it");
    assert!(!window.has("Attack")?, "and closes the editor");
    Ok(())
}

#[test]
fn a_follow_reaction_offers_response_curves() -> Result<()> {
    use strobe_scene::control::react::Curve;
    let mut window = Drive::new();
    window.right_click("Speed")?;
    window.click("React to the music")?;
    window.choose("Moves with", "Loudness")?;
    let drawing = window
        .named("Shape of the movement")?
        .ok_or_else(|| anyhow::anyhow!("no drawing"))?;
    window.then(right_click_at(drawing));
    window.click("Logarithmic")?;
    assert_eq!(
        window.drawn()?.reactions.first().map(|(_, r)| r.curve),
        Some(Curve::Logarithmic),
        "follow stores the selected response curve"
    );
    Ok(())
}

#[test]
fn every_reaction_drawing_opens_a_menu() -> Result<()> {
    each_drawing_opens_a_menu(Drive::SIZE)
}

#[test]
fn every_reaction_drawing_opens_a_menu_on_a_narrow_card() -> Result<()> {
    each_drawing_opens_a_menu(NARROW)
}

/// Clicks the drawing in everything a reaction can do, with each button,
/// but an event's press, which has nothing to choose.
fn each_drawing_opens_a_menu(size: (f32, f32)) -> Result<()> {
    const CURVES: &[&str] = &["Linear", "Exponential", "Logarithmic"];
    const STEPS: &[&str] = &["Ramp", "Exponential", "Logarithmic", "Triangle", "Sine"];
    const WAVES: &[&str] = &["Sine", "Triangle", "Ramp up", "Square", "Random drift"];
    let modes = [
        ("Speed", "Bass", "Each hit", CURVES),
        ("Hue", "Bass", "Step along", STEPS),
        ("Speed", "Bass", "Loudness", CURVES),
        ("Speed", "Beat", "Each hit", CURVES),
        ("Hue", "Beat", "Step along", STEPS),
        ("Speed", "LFO", "One way", WAVES),
        ("Speed", "LFO", "Both ways", WAVES),
        ("FLASH", "Bass", "Each hit", CURVES),
        ("FLASH", "Bass", "Loudness", CURVES),
        ("FLASH", "LFO", "One way", WAVES),
    ];
    for (line, when, does, offered) in modes {
        let what = format!("{line}, {when}, {does} at {size:?}");
        let mut window = Drive {
            size,
            ..Drive::new()
        };
        // On its own: a small window lays a drawer over the other panes.
        window.scenario.panes = &[Pane::Controls];
        window.show(line)?;
        window.right_click(line)?;
        window.click("React to the music")?;
        window.settle();
        if when != "Bass" {
            window.choose("React to", when)?;
        }
        // Chosen from the start: a click on it would only open a narrow
        // card's list, which lies over the drawing.
        if !["Each hit", "One way"].contains(&does) {
            let row = if when == "LFO" {
                "Swings"
            } else {
                "Moves with"
            };
            window.choose(row, does)?;
        }
        window.settle();
        let right: fn(egui::Pos2) -> Vec<Vec<egui::Event>> = right_click_at;
        for (click, events) in [("right", right), ("plain", click_at)] {
            let name = if does == "Each hit" {
                "Response curve"
            } else {
                "Shape of the movement"
            };
            let drawing = window
                .named(name)?
                .ok_or_else(|| anyhow::anyhow!("no {name:?}: {what}"))?;
            let before = menu_items(&window)?;
            assert!(before.is_empty(), "{what}: open already: {before:?}");
            window.then(events(drawing));
            let items = menu_items(&window)?;
            for name in offered {
                assert!(
                    items.iter().any(|item| item == name),
                    "{what}: a {click} click offers {name:?}: {items:?}"
                );
            }
            window.key(egui::Key::Escape);
        }
    }
    Ok(())
}

/// An event presses a button whatever the curve, so none is offered, and the
/// one chosen while a band pressed it is kept (D1371).
#[test]
fn an_event_that_presses_a_button_offers_no_curve() -> Result<()> {
    use strobe_scene::control::react::Curve;
    let mut window = Drive::new();
    window.scenario.panes = &[Pane::Controls];
    window.show("FLASH")?;
    window.right_click("FLASH")?;
    window.click("React to the music")?;
    window.settle();
    let button = window
        .named("Response curve")?
        .ok_or_else(|| anyhow::anyhow!("a band's press has no curve"))?;
    window.then(click_at(button));
    window.click("Exponential")?;
    window.settle();
    assert!(
        window.has("Exponential")?,
        "the button says what was chosen"
    );

    window.choose("React to", "Beat")?;
    window.settle();
    for name in ["Response curve", "Shape of the movement"] {
        assert!(window.named(name)?.is_none(), "an event's has no {name:?}");
    }

    window.choose("React to", "Bass")?;
    window.settle();
    assert_eq!(
        window.drawn()?.reactions.first().map(|(_, r)| r.curve),
        Some(Curve::Exponential),
        "the band's curve was kept"
    );
    Ok(())
}

/// *Each hit* has no drawing, on a wide card or a narrow one (D1359).
#[test]
fn each_hit_shows_its_curve_and_no_drawing() -> Result<()> {
    for size in [Drive::SIZE, NARROW] {
        for when in ["Bass", "Beat"] {
            let mut window = Drive {
                size,
                ..Drive::new()
            };
            window.scenario.panes = &[Pane::Controls];
            window.show("Speed")?;
            window.right_click("Speed")?;
            window.click("React to the music")?;
            window.settle();
            if when != "Bass" {
                window.choose("React to", when)?;
                window.settle();
            }
            let what = format!("{when} at {size:?}");
            assert!(
                window.named("Shape of the movement")?.is_none(),
                "{what}: a drawing is shown"
            );
            assert!(
                window.named("Response curve")?.is_some(),
                "{what}: no curve is offered"
            );
            assert!(window.has("Linear")?, "{what}: the curve is not named");
        }
    }
    Ok(())
}

/// A window whose reaction card has no room for the drawing beside its lists.
const NARROW: (f32, f32) = (300.0, 1000.0);

/// The lines of the menu that is open; none when none is.
fn menu_items(window: &Drive) -> Result<Vec<String>> {
    let drawn = window.drawn()?;
    let nodes = drawn.tree.iter().flat_map(|tree| tree.nodes.iter());
    Ok(nodes
        .filter(|(_, node)| node.role() == egui::accesskit::Role::MenuItem)
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect())
}

#[test]
fn output_brightness_follow_offers_response_curves() -> Result<()> {
    use strobe_scene::control::react::Curve;
    let mut window = Drive::new();
    if !window.has("Brightness")? {
        window.click("Output controls")?;
    }
    window.right_click("Brightness")?;
    window.click("React to the music")?;
    // The card scrolls into sight; a click before it rests misses the list.
    window.settle();
    window.choose("Moves with", "Loudness")?;
    let drawing = window
        .named("Shape of the movement")?
        .ok_or_else(|| anyhow::anyhow!("no brightness reaction drawing"))?;
    window.then(right_click_at(drawing));
    window.click("Exponential")?;
    assert!(
        window.drawn()?.reactions.iter().any(|(name, reaction)| {
            name == "brightness" && reaction.curve == Curve::Exponential
        }),
        "the output brightness reaction stores the selected curve"
    );
    Ok(())
}

#[test]
fn a_reaction_is_made_to_step_along_from_its_editor() -> Result<()> {
    use strobe_scene::control::react::{Event, Rate, Shape, Source, Steps};
    let mut window = Drive::new();
    window.right_click("Speed")?;
    window.click("React to the music")?;
    assert!(
        !window.has("Step along")?,
        "a speed is not the same at both ends"
    );
    let mut window = Drive::new();
    window.show("Hue")?;
    window.right_click("Hue")?;
    window.click("React to the music")?;
    window.settle();
    window.choose("Moves with", "Step along")?;
    for line in ["Along", "Steps a turn", "Glide", "Amount", "Try it"] {
        assert!(window.has(line)?, "stepping has {line:?}");
    }
    assert!(!window.has("Release")?, "it does not fall back");
    let step = |window: &mut Drive| -> Result<_> {
        Ok(window
            .drawn()?
            .reactions
            .first()
            .map(|(_, r)| (r.source, r.step)))
    };
    let on = step(&mut window)?.and_then(|(_, step)| step);
    assert_eq!(
        on,
        Some(Steps {
            shape: Shape::RampUp,
            count: 16
        }),
        "a hue goes on from the other end"
    );
    window.choose("React to", "Beat")?;
    assert_eq!(
        step(&mut window)?,
        Some((Source::Event { event: Event::Beat }, on)),
        "what sets it off is changed by itself"
    );
    // The drawing's own menu has the shapes that can be stepped along.
    let drawing = window
        .named("Shape of the movement")?
        .ok_or_else(|| anyhow::anyhow!("no drawing"))?;
    window.then(right_click_at(drawing));
    assert!(!window.has("Square")?, "a square has no steps to go along");
    window.click("Exponential")?;
    let drawn = window.drawn()?;
    let stepped = drawn.reactions.first().map(|(_, r)| (r.step, r.amount));
    assert_eq!(
        stepped,
        Some((
            Some(Steps {
                shape: Shape::Exponential,
                count: 16
            }),
            0.5
        )),
        "a curved ramp, once round the colours"
    );
    window.choose("React to", "LFO")?;
    let drawing = window
        .named("Shape of the movement")?
        .ok_or_else(|| anyhow::anyhow!("no drawing"))?;
    window.then(right_click_at(drawing));
    assert!(window.has("Random drift")?, "an LFO has every shape");
    window.key(egui::Key::Escape);
    assert!(!window.has("Random drift")?, "Esc closes them");
    window.then(click_at(drawing));
    assert!(window.has("Random drift")?, "a plain click has them too");
    window.click("Random drift")?;
    assert!(!window.has("Random steps")?, "a choice closes them");
    assert_eq!(
        step(&mut window)?.map(|(source, _)| source),
        Some(Source::Lfo {
            shape: Shape::Drift,
            rate: Rate::Beats(4.0),
            both: false
        }),
        "and is taken"
    );
    assert!(!window.has("Step along")?, "an LFO has no moments");
    Ok(())
}

#[test]
fn a_list_on_the_reaction_card_shows_its_choice_whole() -> Result<()> {
    // Side by side in a narrow column they read "Trian" and "1 ba".
    for size in [(1366.0, 768.0), (1440.0, 1000.0), (1920.0, 1080.0)] {
        let mut window = Drive::new();
        window.size = size;
        window.show("Hue")?;
        window.right_click("Hue")?;
        window.click("React to the music")?;
        window.settle();
        window.choose("Moves with", "Step along")?;
        for (when, cell, options) in [
            (None, "Along", ["Logarithmic", "Exponential"]),
            (Some("LFO"), "Shape", ["Random steps", "Triangle"]),
            (None, "One turn", ["16 bars", "1 bar"]),
        ] {
            if let Some(when) = when {
                window.choose("React to", when)?;
            }
            for option in options {
                window.choose(cell, option)?;
                let drawn = window.drawn()?;
                let list = named_bounds(&drawn, &[cell])
                    .first()
                    .map(|(_, rect)| *rect)
                    .ok_or_else(|| anyhow::anyhow!("no list {cell:?}"))?;
                let words = texts(&drawn)
                    .into_iter()
                    .find(|(_, text, rect)| text == option && list.contains(rect.center()))
                    .map(|(_, _, rect)| rect)
                    .ok_or_else(|| anyhow::anyhow!("{cell:?} does not read {option:?}"))?;
                assert!(
                    words.right() <= list.right() - 40.0,
                    "{option:?} runs under the arrow of {cell:?} at {size:?}: {words} in {list}"
                );
            }
        }
    }
    Ok(())
}

// Every choice of the rows the reaction card replaced (D1224), so that none is
// lost when it is laid out again (D1359): three tests, for what [`Drive`] costs.

/// A window whose Speed has just been made to react, its card open.
fn a_new_reaction() -> Result<Drive> {
    let mut window = Drive::new();
    window.right_click("Speed")?;
    window.click("React to the music")?;
    Ok(window)
}

/// What sets off the one reaction in `window`.
fn source_of(window: &Drive) -> Result<strobe_scene::control::react::Source> {
    window
        .drawn()?
        .reactions
        .first()
        .map(|(_, reaction)| reaction.source)
        .ok_or_else(|| anyhow::anyhow!("nothing reacts"))
}

#[test]
fn the_reaction_card_offers_every_band_and_event() -> Result<()> {
    use strobe_scene::control::react::{Band, Event, Follow, Rate, Shape, Source};
    let mut window = a_new_reaction()?;
    for (name, band) in [
        ("All", Band::All),
        ("Mid", Band::Mid),
        ("Mid-high", Band::MidHigh),
        ("High", Band::High),
        ("Window", Band::Window),
        ("Bass", Band::Bass),
    ] {
        window.choose("React to", name)?;
        let follow = Follow::Hits;
        assert_eq!(source_of(&window)?, Source::Band { band, follow }, "{name}");
    }
    window.choose("Moves with", "Loudness")?;
    let follow = Follow::Level;
    let band = Band::Bass;
    assert_eq!(
        source_of(&window)?,
        Source::Band { band, follow },
        "loudness"
    );
    for (name, event) in [
        ("Downbeat", Event::Downbeat),
        ("Drop", Event::Drop),
        ("Breakdown", Event::Breakdown),
        ("New song", Event::Song),
        ("Beat", Event::Beat),
    ] {
        window.choose("React to", name)?;
        assert_eq!(source_of(&window)?, Source::Event { event }, "{name}");
    }
    window.choose("React to", "LFO")?;
    let (shape, rate) = (Shape::Sine, Rate::Beats(4.0));
    let both = false;
    assert_eq!(source_of(&window)?, Source::Lfo { shape, rate, both });
    Ok(())
}

#[test]
fn the_reaction_card_offers_every_shape_of_an_lfo() -> Result<()> {
    use strobe_scene::control::react::{Rate, Shape, Source};
    let mut window = a_new_reaction()?;
    window.choose("React to", "LFO")?;
    let (rate, both) = (Rate::Beats(4.0), false);
    for (name, shape) in [
        ("Triangle", Shape::Triangle),
        ("Ramp up", Shape::RampUp),
        ("Ramp down", Shape::RampDown),
        ("Square", Shape::Square),
        ("Random steps", Shape::Steps),
        ("Random drift", Shape::Drift),
        ("Sine", Shape::Sine),
    ] {
        window.choose("Shape", name)?;
        assert_eq!(
            source_of(&window)?,
            Source::Lfo { shape, rate, both },
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn the_reaction_card_offers_every_turn_of_an_lfo() -> Result<()> {
    use strobe_scene::control::react::{Rate, Shape, Source};
    let mut window = a_new_reaction()?;
    window.choose("React to", "LFO")?;
    let (shape, both) = (Shape::Sine, false);
    let mut rate = Rate::Beats(4.0);
    for (name, beats) in [
        ("1 beat", 1.0),
        ("2 beats", 2.0),
        ("1 bar", 4.0),
        ("2 bars", 8.0),
        ("4 bars", 16.0),
        ("8 bars", 32.0),
        ("16 bars", 64.0),
    ] {
        window.choose("One turn", name)?;
        rate = Rate::Beats(beats);
        assert_eq!(
            source_of(&window)?,
            Source::Lfo { shape, rate, both },
            "{name}"
        );
    }
    window.choose("Swings", "Both ways")?;
    let both = true;
    assert_eq!(source_of(&window)?, Source::Lfo { shape, rate, both });
    window.choose("One turn", "Free")?;
    for line in ["Speed", "Attack", "Release", "Amount"] {
        assert!(window.has(line)?, "a free LFO has {line:?}");
    }
    let rate = Rate::Hz(0.5);
    assert_eq!(source_of(&window)?, Source::Lfo { shape, rate, both });
    Ok(())
}

#[test]
fn a_menu_is_no_wider_than_its_words_need() -> Result<()> {
    // It was 600 points and lay across the controls (D1225).
    let mut window = Drive::new();
    window.right_click("Speed")?;
    let drawn = window.drawn()?;
    let tree = drawn
        .tree
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no tree"))?;
    let widths: Vec<f64> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == egui::accesskit::Role::MenuItem)
        .filter_map(|(_, node)| node.bounds().map(|bounds| bounds.width()))
        .collect();
    assert!(widths.len() >= 3, "the menu's lines: {widths:?}");
    assert!(widths.iter().all(|width| *width <= 280.0), "{widths:?}");
    Ok(())
}

/// The middle of the bottom card called `line`, a little under its name,
/// where its bar is.
fn on_card(window: &Drive, line: &str) -> Result<egui::Pos2> {
    window
        .texts()?
        .into_iter()
        .find(|(_, text, rect)| text == line && rect.top() > 850.0)
        .map(|(_, _, rect)| rect.center() + egui::vec2(0.0, 24.0))
        .ok_or_else(|| anyhow::anyhow!("no card reads {line:?}"))
}

#[test]
fn the_palette_picker_opens_chooses_saves_and_resets() -> Result<()> {
    use crate::colour_palettes::Act;
    let asked = |window: &Drive| -> Result<Vec<Act>> {
        Ok(window
            .drawn()?
            .all_actions
            .iter()
            .filter_map(|action| {
                if let Action::Palette(act) = action {
                    Some(act.clone())
                } else {
                    None
                }
            })
            .collect())
    };
    // The output controls are under the scene's: tall enough to need no scroll.
    let tall = || Drive {
        size: (1440.0, 1700.0),
        ..Drive::new()
    };
    let mut window = tall();
    assert!(!window.has("Deep water")?, "the list starts closed");
    window.click("None")?;
    for name in ["Ember", "Deep water", "Red and white", "From a picture..."] {
        assert!(window.has(name)?, "the open list has {name:?}");
    }
    assert!(asked(&window)?.is_empty(), "opening it chooses nothing");
    window.click("Dusk")?;
    assert_eq!(
        asked(&window)?,
        [Act::Choose(Some("Dusk".into()))],
        "chosen"
    );

    let mut window = tall();
    window.scenario.palettes_open = true;
    assert!(window.has("Back room")?, "the operator's own is listed");
    assert!(!window.has("Delete")?, "a built-in one has no Delete");
    window.click("Save and use")?;
    assert_eq!(asked(&window)?, [Act::SaveDraft], "the draft is saved");

    // The chosen palette can be changed, and the draft's colours are there to
    // change, take out and add to (D1347).
    let mut window = tall();
    window.scenario.palettes_open = true;
    for name in ["Colour 1", "Colour 3", "Take out colour 3", "Add a colour"] {
        assert!(window.named(name)?.is_some(), "the draft has {name:?}");
    }
    assert!(window.named("Colour 4")?.is_none(), "three colours");
    // The swatch is painted in the colour it stands for (D1349).
    let at = window
        .named("Colour 2")?
        .ok_or_else(|| anyhow::anyhow!("a swatch"))?;
    let painted = window.drawn()?.shapes.iter().any(|clipped| {
        let fill = egui::Color32::from_rgb(40, 150, 130);
        if let egui::Shape::Rect(rect) = &clipped.shape {
            rect.rect.contains(at) && rect.fill == fill
        } else if let egui::Shape::Mesh(mesh) = &clipped.shape {
            mesh.calc_bounds().contains(at) && mesh.vertices.iter().any(|v| v.color == fill)
        } else {
            false
        }
    });
    assert!(painted, "Colour 2's swatch is its own colour");
    window.click_named("Add a colour")?;
    assert!(window.named("Colour 4")?.is_some(), "one more");
    window.click_named("Take out colour 1")?;
    assert!(window.named("Colour 4")?.is_none(), "and one less");
    window.click("Edit...")?;
    assert_eq!(
        asked(&window)?,
        [Act::Edit("Ember".into())],
        "the one in force"
    );

    let mut window = tall();
    window.scenario.palettes_open = true;
    window.click("Discard")?;
    assert!(!window.has("Save and use")?, "the draft is gone");
    window.click("From a picture...")?;
    assert!(
        window
            .drawn()?
            .all_actions
            .contains(&Action::Browse(crate::picker::Purpose::PalettePicture)),
        "and another can be taken"
    );
    window.click("Reset output")?;
    assert_eq!(
        asked(&window)?,
        [Act::Choose(None)],
        "Reset output clears it"
    );
    Ok(())
}

#[test]
fn a_right_click_on_a_bottom_card_makes_its_control_react_too() -> Result<()> {
    // Found by hand (D1225): the largest sliders in the window, pinned or
    // not, had no such line in their menu.
    for mapped in [false, true] {
        let mut window = Drive::new();
        window.scenario.mapped = mapped;
        window.scenario.panes = &[Pane::Inspector, Pane::Browser];
        assert_eq!(window.drawn()?.main, Some(Pane::Browser), "in the library");
        let card = on_card(&window, "Speed")?;
        window.then(right_click_at(card));
        assert!(window.has("Reset to the default")?, "the card's menu");
        assert_eq!(window.has("Unpin")?, mapped, "a macro's lines with a macro");
        window.click("React to the music")?;
        let drawn = window.drawn()?;
        let names: Vec<&str> = drawn.reactions.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["speed"], "mapped {mapped}: the card's control");
        assert_eq!(drawn.main, Some(Pane::Controls), "its settings are there");
        assert!(window.has("Attack")?, "and open under the row");
        let card = on_card(&window, "Speed")?;
        window.then(right_click_at(card));
        window.click("Stop reacting")?;
        assert!(window.drawn()?.reactions.is_empty(), "stopped from there");
        window.click("All controls")?;
        window.click("Undo")?;
        assert_eq!(window.drawn()?.reactions.len(), 1, "and Undo has it");
    }
    Ok(())
}

#[test]
fn a_card_opens_the_folded_group_its_controls_settings_are_in() -> Result<()> {
    let mut window = Drive::new();
    let row = |window: &Drive| -> Result<Option<egui::Pos2>> {
        Ok(window
            .texts()?
            .into_iter()
            .find(|(_, text, rect)| text == "Speed" && rect.bottom() < 850.0)
            .map(|(_, _, rect)| rect.center()))
    };
    let at = row(&window)?.ok_or_else(|| anyhow::anyhow!("no Speed row"))?;
    // The group's title is the nearest line above its first row.
    let header = window
        .texts()?
        .into_iter()
        .filter(|(_, _, rect)| rect.bottom() < at.y - 8.0 && (rect.left() - at.x).abs() < 120.0)
        .max_by(|(_, _, a), (_, _, b)| a.bottom().total_cmp(&b.bottom()))
        .map(|(_, _, rect)| rect.center())
        .ok_or_else(|| anyhow::anyhow!("no title over Speed"))?;
    window.then(click_at(header));
    assert!(row(&window)?.is_none(), "the group is folded");
    let card = on_card(&window, "Speed")?;
    window.then(right_click_at(card));
    window.click("React to the music")?;
    assert!(row(&window)?.is_some(), "it opened again");
    assert!(window.has("Attack")?, "with the settings in it");
    // Folding it while they are open is the operator's say.
    window.then(click_at(header));
    assert!(row(&window)?.is_none(), "it folds, and stays so");
    Ok(())
}

#[test]
fn every_kind_of_control_can_be_told_to_react_from_its_row() -> Result<()> {
    for (line, name) in [
        ("Warp", "warp"),
        ("Invert", "invert"),
        ("FLASH", "flash"),
        ("Centre", "centre"),
        ("Tint", "tint"),
        ("Mode", "mode"),
    ] {
        let mut window = Drive::new();
        window.right_click(line)?;
        window.click("React to the music")?;
        let reacting: Vec<String> = window
            .drawn()?
            .reactions
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        assert_eq!(reacting, [name], "{line} reacts");
        window.choose("React to", "LFO")?;
        assert!(window.has("One turn")?, "{line}: an LFO has a speed");
        window.click("Stop reacting")?;
        assert!(
            window.drawn()?.reactions.is_empty(),
            "{line} is still again"
        );
    }
    Ok(())
}

#[test]
fn a_right_click_on_the_pad_itself_opens_its_menu_and_moves_nothing() -> Result<()> {
    // Found by hand (D1224): the pad took the right button for the left one
    // and jumped, and the menu was only on the name above it.
    let mut window = Drive::new();
    let name = window.find("Centre")?;
    let on_the_pad = egui::pos2(name.x + 30.0, name.y + 60.0);
    window.then(right_click_at(on_the_pad));
    assert!(window.has("Pin as a macro")?, "the pad has its row's menu");
    assert_eq!(window.drawn()?.live_modified, 0, "and stays where it was");
    window.click("React to the music")?;
    assert_eq!(window.drawn()?.reactions.len(), 1, "it reacts");
    // An option of a list, which lies on the row, is the row too.
    let mut window = Drive::new();
    let row = window.find("Mode")?;
    let drawn = window.drawn()?;
    let option = texts(&drawn)
        .into_iter()
        .find(|(_, text, rect)| text == "b" && (rect.center().y - row.y).abs() < 6.0)
        .map(|(_, _, rect)| rect.center())
        .ok_or_else(|| anyhow::anyhow!("no option b beside Mode"))?;
    window.then(right_click_at(option));
    assert!(window.has("React to the music")?, "the option opens it");
    assert_eq!(window.drawn()?.live_modified, 0, "and is not chosen");
    Ok(())
}

#[test]
fn the_menu_key_does_all_of_it_without_a_mouse() -> Result<()> {
    let mut window = Drive::new();
    // Tab to the first slider of the page.
    let mut found = false;
    for _ in 0..60 {
        window.frames.extend(tap(egui::Key::Tab));
        let drawn = window.drawn()?;
        if drawn
            .stops
            .last()
            .is_some_and(|stop| stop.name.as_deref() == Some("Speed") && stop.rect.bottom() < 850.0)
        {
            found = true;
            break;
        }
    }
    assert!(found, "Tab reaches the slider");
    window.key(egui::Key::Menu);
    assert!(
        window.has("React to the music")?,
        "the Menu key opens its menu"
    );
    // Reset has nothing to reset, so the next line has the keyboard.
    window.key(egui::Key::Enter);
    let drawn = window.drawn()?;
    assert_eq!(drawn.reactions.len(), 1, "Enter made it react");
    assert_eq!(
        drawn.stops.last().and_then(|stop| stop.name.clone()),
        Some("React to".to_string()),
        "and the keyboard is in the editor: {:?}",
        drawn.stops.last()
    );
    Ok(())
}

#[test]
fn esc_gives_the_keyboard_back_to_the_row_its_menu_key_was_pressed_on() -> Result<()> {
    let mut window = Drive::new();
    for _ in 0..60 {
        window.frames.extend(tap(egui::Key::Tab));
        if window
            .drawn()?
            .stops
            .last()
            .is_some_and(|stop| stop.name.as_deref() == Some("Speed") && stop.rect.bottom() < 850.0)
        {
            break;
        }
    }
    window.key(egui::Key::Menu);
    window.key(egui::Key::Escape);
    let drawn = window.drawn()?;
    assert!(!egui::Popup::is_any_open(&drawn.ctx), "the menu closed");
    assert_eq!(
        drawn.stops.last().and_then(|stop| stop.name.clone()),
        Some("Speed".to_string()),
        "back on the slider"
    );
    Ok(())
}

#[test]
fn the_menu_key_brings_a_row_out_of_sight_back_before_its_menu() -> Result<()> {
    // Found on a laptop (D1224): the menu of a row scrolled away lay on the
    // row in its place, and pinned the one nobody saw.
    let mut window = Drive::new();
    window.size = (1440.0, 640.0);
    for _ in 0..60 {
        window.frames.extend(tap(egui::Key::Tab));
        if window
            .drawn()?
            .stops
            .last()
            .is_some_and(|stop| stop.name.as_deref() == Some("Speed") && stop.rect.bottom() < 480.0)
        {
            break;
        }
    }
    let row = |window: &Drive| -> Result<Rect> {
        window
            .drawn()?
            .stops
            .last()
            .filter(|stop| stop.name.as_deref() == Some("Speed"))
            .map(|stop| stop.rect)
            .ok_or_else(|| anyhow::anyhow!("Speed has not got the keyboard"))
    };
    let home = row(&window)?;
    window.then(vec![
        vec![egui::Event::PointerMoved(home.center())],
        vec![egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }],
    ]);
    window.frames.extend(vec![Vec::new(); 60]);
    let title = |window: &Drive| -> Result<Option<Rect>> {
        Ok(window.drawn()?.shapes.iter().find_map(|clipped| {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "Speed"
            {
                let ink = text.visual_bounding_rect();
                (ink.bottom() < 480.0 && clipped.clip_rect.contains_rect(ink)).then_some(ink)
            } else {
                None
            }
        }))
    };
    assert_eq!(title(&window)?, None, "the row is scrolled away");
    window.key(egui::Key::Menu);
    window.frames.extend(vec![Vec::new(); 60]);
    let there = title(&window)?.ok_or_else(|| anyhow::anyhow!("the row did not come back"))?;
    let menu = window.find("React to the music")?;
    assert!(
        (menu.y - there.center().y).abs() < 140.0,
        "the menu is at its row: {menu:?}, {there:?}"
    );
    Ok(())
}

#[test]
fn stopping_every_reaction_can_be_undone() -> Result<()> {
    let mut window = Drive::new();
    for line in ["Speed", "Warp"] {
        window.right_click(line)?;
        window.click("React to the music")?;
    }
    window.click("Done")?;
    assert_eq!(window.drawn()?.reactions.len(), 2, "two react");
    window.click("All controls")?;
    window.click("Stop all reactions")?;
    assert!(window.drawn()?.reactions.is_empty(), "none does");
    window.click("All controls")?;
    window.click("Undo")?;
    assert_eq!(window.drawn()?.reactions.len(), 2, "both are back");
    Ok(())
}

/// Settings' Audio page with the frequency window on it.
fn window_page() -> Drive {
    let scenario = Scenario {
        name: "frequency window",
        settings_page: Some(crate::ui::settings::SettingsPage::Audio),
        audio_capture: true,
        panes: &[Pane::Settings],
        ..BASE
    };
    Drive {
        scenario,
        // Tall enough that the group is on the screen unscrolled.
        size: (1440.0, 1600.0),
        frames: vec![Vec::new(); 6],
        last: std::cell::RefCell::default(),
    }
}

/// Where a frequency is on the drawn spectrum, half way up it: worked out
/// from the words its grid carries.
fn on_the_spectrum(page: &Drive, hz: f32) -> Result<egui::Pos2> {
    use strobe_audio::Window;
    let drawn = page.drawn()?;
    let mark = |words: &str| {
        texts(&drawn)
            .into_iter()
            .find(|(_, line, _)| line == words)
            .map(|(_, _, rect)| rect.right_top())
            .ok_or_else(|| anyhow::anyhow!("the grid says {words:?}"))
    };
    let (left, right) = (mark("100")?, mark("10k")?);
    let (from, to) = (Window::place(100.0), Window::place(10_000.0));
    let wide = (right.x - left.x) / (to - from);
    let x = left.x + 3.0 + (Window::place(hz) - from) * wide;
    Ok(egui::pos2(x, left.y + 50.0))
}

/// The last place the frequency window was asked to be.
fn window_asked(drawn: &Drawn) -> Option<strobe_audio::Window> {
    drawn.all_actions.iter().rev().find_map(|action| {
        if let Action::SetAudioWindow(window) = action {
            Some(*window)
        } else {
            None
        }
    })
}

#[test]
fn the_frequency_windows_quick_picks_put_it_there() -> Result<()> {
    for pick in strobe_audio::window::Pick::ALL {
        let mut page = window_page();
        page.click(pick.label())?;
        assert_eq!(
            window_asked(&*page.drawn()?),
            Some(pick.window()),
            "{} is one click",
            pick.label()
        );
    }
    Ok(())
}

#[test]
fn the_frequency_window_is_dragged_over_the_spectrum() -> Result<()> {
    // The default, 40 to 120 Hz. Each drag: from, to, and the edges wanted.
    let drags = [
        ("the high edge", 120.0, 400.0, (40.0, 400.0)),
        ("the low edge", 40.0, 80.0, (80.0, 120.0)),
        ("the whole of it", 70.0, 140.0, (80.0, 240.0)),
        ("a press beyond it", 1_000.0, 2_000.0, (40.0, 2_000.0)),
    ];
    for (what, from, to, (low, high)) in drags {
        let mut page = window_page();
        let start = on_the_spectrum(&page, from)?;
        let end = on_the_spectrum(&page, to)?;
        page.then(vec![
            vec![egui::Event::PointerMoved(start)],
            vec![button(start, true)],
            vec![egui::Event::PointerMoved(start.lerp(end, 0.5))],
            vec![egui::Event::PointerMoved(end)],
            vec![button(end, false)],
        ]);
        let Some(window) = window_asked(&*page.drawn()?) else {
            return Err(anyhow::anyhow!("{what}: nothing moved"));
        };
        let near = |got: f32, wanted: f32| (got / wanted - 1.0).abs() < 0.04;
        assert!(
            near(window.low(), low) && near(window.high(), high),
            "{what}: {} to {} Hz, wanted {low} to {high}",
            window.low(),
            window.high()
        );
    }
    Ok(())
}

#[test]
fn a_click_beside_the_frequency_window_brings_the_near_edge() -> Result<()> {
    let mut page = window_page();
    let at = on_the_spectrum(&page, 1_000.0)?;
    page.then(click_at(at));
    let asked = window_asked(&*page.drawn()?).map(|w| (w.low(), (w.high() / 50.0).round()));
    assert_eq!(asked, Some((40.0, 20.0)), "the high edge came to 1 kHz");
    let mut page = window_page();
    let at = on_the_spectrum(&page, 70.0)?;
    page.then(click_at(at));
    assert_eq!(
        window_asked(&*page.drawn()?),
        None,
        "a click inside is no move"
    );
    Ok(())
}

#[test]
fn the_picture_of_the_frequency_window_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let page = window_page();
    shoot(
        &mut page.fresh()?,
        page.size,
        &dir.join("frequency-window.png"),
    )?;
    let mut window = Drive::new();
    window.right_click("Speed")?;
    window.click("React to the music")?;
    window.click("Bass")?;
    shoot(
        &mut window.fresh()?,
        Drive::SIZE,
        &dir.join("react-bands.png"),
    )?;
    window.click("Window")?;
    let drawn = &mut window.fresh()?;
    shoot(drawn, Drive::SIZE, &dir.join("react-window.png"))?;
    Ok(())
}

/// A palette being changed and a suggested reaction, for the pull request
/// (D1347, D1348), in the folder `STROBE_UI_SHOTS` names; nothing without it.
#[test]
fn the_palette_editor_and_idea_pictures_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let mut window = Drive::new();
    window.size = (1440.0, 1700.0);
    window.scenario.palettes_open = true;
    shoot(
        &mut window.fresh()?,
        window.size,
        &dir.join("palette-edit.png"),
    )?;
    window.click_named("Colour 2")?;
    shoot(
        &mut window.fresh()?,
        window.size,
        &dir.join("palette-edit-open.png"),
    )?;
    let mut window = Drive::new();
    window.size = (1600.0, 1000.0);
    window.scenario.generated = true;
    shoot(&mut window.fresh()?, window.size, &dir.join("idea.png"))?;
    window.click("Make it react")?;
    shoot(&mut window.fresh()?, window.size, &dir.join("idea-on.png"))?;
    Ok(())
}

/// Pictures of a reacting row of each kind with an editor open, in the
/// folder `STROBE_UI_SHOTS` names; without the variable it does nothing.
#[test]
fn the_reaction_pictures_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    for (line, source) in [("Speed", "Bass"), ("Centre", "LFO"), ("Mode", "Beat")] {
        let mut window = Drive::new();
        window.right_click(line)?;
        shoot(
            &mut window.fresh()?,
            Drive::SIZE,
            &dir.join(format!("react-menu-{line}.png")),
        )?;
        window.click("React to the music")?;
        if source != "Bass" {
            window.choose("React to", source)?;
        }
        shoot(
            &mut window.fresh()?,
            Drive::SIZE,
            &dir.join(format!("react-editor-{line}.png")),
        )?;
    }
    let mut window = Drive::new();
    window.show("Hue")?;
    window.right_click("Hue")?;
    window.click("React to the music")?;
    window.settle();
    window.choose("Moves with", "Step along")?;
    shoot(
        &mut window.fresh()?,
        Drive::SIZE,
        &dir.join("react-steps-Hue.png"),
    )?;
    let mut window = Drive::new();
    let card = on_card(&window, "Speed")?;
    window.then(right_click_at(card));
    shoot(
        &mut window.fresh()?,
        Drive::SIZE,
        &dir.join("react-menu-card.png"),
    )?;
    Ok(())
}

/// The Editor alone, with the keyboard not yet anywhere.
fn editor_window(pinned: bool) -> Drive {
    let mut window = Drive::new();
    window.scenario = Scenario {
        name: "editor selection",
        pinned,
        panes: &[Pane::Editor],
        ..BASE
    };
    window
}

/// Puts the cursor at the start of the shader and selects its first line.
fn select_first_line(window: &mut Drive) -> Result<()> {
    let start = window
        .texts()?
        .into_iter()
        .find(|(_, text, _)| text.starts_with("// Aurora"))
        .map(|(_, _, rect)| rect.left_top() + egui::vec2(1.0, 6.0))
        .ok_or_else(|| anyhow::anyhow!("the shader is drawn"))?;
    window.then(click_at(start));
    window.then(vec![vec![press(
        egui::Key::ArrowDown,
        egui::Modifiers::SHIFT,
    )]]);
    Ok(())
}

/// Clicks the widget a screen reader calls `name`.
fn click_named(window: &mut Drive, name: &str) -> Result<()> {
    let drawn = window.drawn()?;
    let bounds = drawn
        .tree
        .as_ref()
        .and_then(|tree| {
            tree.nodes
                .iter()
                .find(|(_, node)| node.label() == Some(name))
                .and_then(|(_, node)| node.bounds())
        })
        .ok_or_else(|| anyhow::anyhow!("nothing is called {name:?}"))?;
    #[expect(clippy::cast_possible_truncation, reason = "screen coordinates")]
    let centre = egui::pos2(
        f64::midpoint(bounds.x0, bounds.x1) as f32,
        f64::midpoint(bounds.y0, bounds.y1) as f32,
    );
    window.then(click_at(centre));
    Ok(())
}

#[test]
fn a_selection_is_pinned_by_the_shortcut() -> Result<()> {
    let mut window = editor_window(false);
    assert!(!window.has("main.glsl 1")?, "nothing pinned yet");
    select_first_line(&mut window)?;
    window.then(vec![vec![press(
        egui::Key::P,
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
    )]]);
    assert!(window.has("main.glsl 1")?, "a chip for the first line");
    click_named(&mut window, "Remove pin main.glsl 1")?;
    assert!(!window.has("main.glsl 1")?, "its cross removes it");
    Ok(())
}

#[test]
fn a_selection_outlives_focus_and_the_button_pins_it() -> Result<()> {
    let mut window = editor_window(false);
    select_first_line(&mut window)?;
    // A click on the scene's name takes the keyboard from the code.
    window.click("02-scene-1")?;
    window.click("Pin selection")?;
    assert!(window.has("main.glsl 1")?, "what was selected is pinned");
    Ok(())
}

#[test]
fn a_pins_chip_goes_to_its_file() -> Result<()> {
    let mut window = editor_window(true);
    assert!(window.has("main.glsl 4-5")?, "the shader's pin");
    assert!(window.has("scene.json 1")?, "and the other file's");
    window.click("scene.json 1")?;
    assert!(
        window
            .texts()?
            .iter()
            .any(|(_, text, _)| text.starts_with("{ \"TITLE\"")),
        "its tab is shown"
    );
    Ok(())
}

/// The text of the file the Editor is showing, as drawn.
fn shown_code(window: &Drive, starts: &str) -> Result<String> {
    window
        .texts()?
        .into_iter()
        .find(|(_, text, _)| text.starts_with(starts))
        .map(|(_, text, _)| text)
        .ok_or_else(|| anyhow::anyhow!("no code starting {starts:?} is drawn"))
}

/// Clicks into the code that starts with `starts`, giving it the keyboard.
fn focus_code(window: &mut Drive, starts: &str) -> Result<()> {
    let at = window
        .texts()?
        .into_iter()
        .find(|(_, text, _)| text.starts_with(starts))
        .map(|(_, _, rect)| rect.left_top() + egui::vec2(1.0, 6.0))
        .ok_or_else(|| anyhow::anyhow!("no code starting {starts:?} is drawn"))?;
    window.then(click_at(at));
    Ok(())
}

#[test]
fn an_accept_into_a_background_tab_is_undone_there_and_nowhere_else() -> Result<()> {
    let undo = || vec![vec![press(egui::Key::Z, egui::Modifiers::COMMAND)]];
    // With and without a history of its own in the background tab: a field
    // never focused has only what the accept gives it.
    for seen in [false, true] {
        let mut window = editor_window(false);
        if seen {
            window.click("scene.json")?;
            focus_code(&mut window, "{ ")?;
            window.click("main.glsl \u{2022}")?;
        }
        focus_code(&mut window, "// Aurora")?;
        window.then(vec![vec![egui::Event::Text("zz".to_owned())]]);
        window.scenario.accept_at = Some(window.frames.len());
        window.then(Vec::new());
        assert!(
            shown_code(&window, "zz")?.contains("// Aurora"),
            "the shown tab is untouched"
        );
        window.click("scene.json \u{2022}")?;
        assert!(shown_code(&window, "{ ")?.contains("Sunrise"), "accepted");
        focus_code(&mut window, "{ ")?;
        window.then(undo());
        assert!(
            shown_code(&window, "{ ")?.contains("Aurora"),
            "taken back, seen before: {seen}"
        );
        window.click("main.glsl \u{2022}")?;
        assert!(
            shown_code(&window, "zz")?.contains("// Aurora"),
            "the other tab kept its typing"
        );
        focus_code(&mut window, "zz")?;
        window.then(undo());
        assert!(
            shown_code(&window, "// Aurora").is_ok(),
            "and its own undo still takes that back"
        );
    }
    Ok(())
}

/// Pictures of the Editor with pins and its line numbers, in the folder
/// `STROBE_UI_SHOTS` names; without the variable it does nothing.
#[test]
fn the_editor_pin_pictures_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let mut window = editor_window(true);
    window.size = (1366.0, 768.0);
    shoot(
        &mut window.fresh()?,
        window.size,
        &dir.join("editor-pins.png"),
    )?;
    select_first_line(&mut window)?;
    shoot(
        &mut window.fresh()?,
        window.size,
        &dir.join("editor-pins-selection.png"),
    )?;
    Ok(())
}

// ------------------------------------------------------ pause (D1342)

/// The buttons `scenario` offers at `size`, by name, and the words drawn.
fn pause_screen(scenario: Scenario, size: (f32, f32)) -> Result<(Vec<String>, Vec<String>)> {
    let drawn = draw_events_with(scenario, size, vec![Vec::new(); 3], true)?;
    let buttons = tree_nodes(&drawn)?
        .into_iter()
        .filter(|(role, _)| *role == egui::Role::Button)
        .map(|(_, name)| name)
        .collect();
    let words = texts(&draw(scenario, size, 3)?)
        .into_iter()
        .map(|(_, text, _)| text)
        .collect();
    Ok((buttons, words))
}

#[test]
fn a_paused_scene_is_marked_and_offers_resume_and_step() -> Result<()> {
    const PAUSE: &str =
        "Pause the scene: the output stays on this frame (P; Ctrl+Shift+Space while typing)";
    const RESUME: &str = "Resume the scene (P; Ctrl+Shift+Space while typing)";
    const STEP: &str = "Step one frame (O; Ctrl+Shift+O while typing)";
    let has = |buttons: &[String], name: &str| buttons.iter().any(|b| b == name);
    for size in [(1440.0, 900.0), (1366.0, 768.0)] {
        let (buttons, words) = pause_screen(BASE, size)?;
        assert!(has(&buttons, PAUSE), "{size:?}: {buttons:?}");
        assert!(
            !has(&buttons, STEP),
            "{size:?}: nothing to step while running"
        );
        assert!(
            !words.iter().any(|w| w == "PAUSED"),
            "{size:?}: not marked while running"
        );
        let (buttons, words) = pause_screen(
            Scenario {
                paused: true,
                ..BASE
            },
            size,
        )?;
        assert!(has(&buttons, RESUME), "{size:?}: {buttons:?}");
        assert!(has(&buttons, STEP), "{size:?}: {buttons:?}");
        assert!(
            words.iter().any(|w| w == "PAUSED"),
            "{size:?}: the preview says so; {words:?}"
        );
        assert!(
            !words.iter().any(|w| w == "LIVE"),
            "{size:?}: a frozen picture is not live; {words:?}"
        );
        assert!(
            words.iter().any(|w| w == "Paused"),
            "{size:?}: and the title bar, in every view; {words:?}"
        );
    }
    Ok(())
}

#[test]
fn pause_and_step_have_keys_and_the_chords_work_from_a_text_field() -> Result<()> {
    let drawn = draw_events(
        BASE,
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::P, egui::Modifiers::NONE)],
            vec![press(egui::Key::O, egui::Modifiers::NONE)],
        ],
    )?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::TogglePause, Action::StepFrame],
        "P and O"
    );
    // Ctrl+F puts the keyboard in the search field.
    let drawn = draw_events(
        BASE,
        (1440.0, 900.0),
        vec![
            vec![press(egui::Key::F, egui::Modifiers::COMMAND)],
            Vec::new(),
            vec![press(
                egui::Key::Space,
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            )],
            vec![press(
                egui::Key::O,
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            )],
            // Pressed once more with no release between, so egui calls it
            // a repeat: a fresh key shows the plain press is typing.
            vec![press(egui::Key::B, egui::Modifiers::NONE), typed("b")],
        ],
    )?;
    assert_eq!(
        drawn.all_actions,
        vec![Action::TogglePause, Action::StepFrame],
        "a plain P is typing; the chords act"
    );
    Ok(())
}

/// Enough frames for a rest on a widget and the animation after it.
fn rest_at(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let mut frames = vec![vec![egui::Event::PointerMoved(at)]];
    frames.extend(vec![Vec::new(); 60]);
    frames
}

#[test]
fn a_collapsed_sidebar_shows_its_words_while_the_pointer_is_on_it() -> Result<()> {
    let mut window = Drive::new();
    assert!(window.has("Diagnostics")?, "the words are there at first");
    window.click_named("Collapse")?;
    window.then(rest_at(egui::pos2(700.0, 400.0)));
    assert!(!window.has("Diagnostics")?, "only icons are left");

    let icon = window
        .named("Diagnostics")?
        .ok_or_else(|| anyhow::anyhow!("the icon has a name"))?;
    window.then(rest_at(icon));
    assert!(
        window.has("Diagnostics")?,
        "the words open under the pointer"
    );
    window.click("Diagnostics")?;
    assert_eq!(
        window.drawn()?.main,
        Some(Pane::Diagnostics),
        "a word opens its view"
    );
    window.then(rest_at(egui::pos2(700.0, 400.0)));
    let rail = |(_, text, rect): (usize, String, Rect)| text == "Diagnostics" && rect.left() < 60.0;
    assert!(
        !window.texts()?.into_iter().any(rail),
        "and they go when the pointer does"
    );
    Ok(())
}

#[test]
fn a_theme_under_the_pointer_is_tried_on_and_a_click_keeps_it() -> Result<()> {
    let scenario = Scenario {
        settings_page: Some(crate::ui::settings::SettingsPage::Appearance),
        panes: &[Pane::Settings],
        ..BASE
    };
    let size = (1440.0, 1000.0);
    let paper = text_at(scenario, size, "Paper")?;
    let away = egui::pos2(500.0, 20.0);
    let at = |pos| move |pressed| vec![button(pos, pressed)];
    let settle = vec![Vec::new(); 4];
    let mut steps: std::collections::VecDeque<(Vec<Vec<egui::Event>>, &str, bool)> = [
        (settle, "", false),
        (rest_at(paper), "Paper", true),
        (rest_at(away), "", false),
        (
            vec![vec![egui::Event::PointerMoved(paper)], Vec::new()],
            "",
            false,
        ),
        (vec![at(paper)(true), at(paper)(false)], "Paper", false),
        (rest_at(away), "Paper", false),
    ]
    .into();
    let mut chosen = String::new();
    let mut frame = 0;
    let mut script = |state: &mut UiState,
                      _doc: Option<&mut crate::editor::Doc>,
                      _seen: &Seen<'_>|
     -> Result<Option<Vec<egui::Event>>> {
        if chosen.is_empty() {
            chosen.clone_from(&state.palette().name);
        }
        loop {
            let Some((events, shown, trying)) = steps.front() else {
                return Ok(None);
            };
            if let Some(events) = events.get(frame) {
                frame += 1;
                return Ok(Some(events.clone()));
            }
            let wanted = if shown.is_empty() {
                chosen.as_str()
            } else {
                shown
            };
            assert_eq!(state.palette().name, wanted, "{} steps left", steps.len());
            assert_eq!(state.previewing_theme(), *trying, "{wanted} is on trial");
            steps.pop_front();
            frame = 0;
        }
    };
    draw_core(scenario, size, Vec::new(), false, None, Some(&mut script))?;
    assert!(steps.is_empty(), "every step ran");
    Ok(())
}

#[test]
fn the_window_arrangements_are_on_the_output_page() -> Result<()> {
    use crate::placement::Arrange;
    let mut window = Drive::new();
    window.scenario.settings_page = Some(crate::ui::settings::SettingsPage::Output);
    window.scenario.panes = &[Pane::Settings];
    for (button, arrange) in [
        ("Side by side", Arrange::SideBySide),
        ("Corner", Arrange::Corner),
    ] {
        window.click(button)?;
        assert!(
            window
                .drawn()?
                .all_actions
                .contains(&Action::ArrangeWindows(arrange)),
            "{button} asks for {arrange:?}"
        );
    }
    Ok(())
}

/// A page with room for two columns uses both, and nothing in one lies over
/// the other (D1369).
#[test]
fn a_wide_settings_page_has_two_columns() -> Result<()> {
    use crate::ui::settings::SettingsPage;
    let pages: [(SettingsPage, &[&str]); 2] = [
        (SettingsPage::Output, &["Display", "Changes", "Rendering"]),
        (
            SettingsPage::Audio,
            &["Input", "Response", "Tempo", "Levels and hits"],
        ),
    ];
    for (page, headings) in pages {
        let scenario = Scenario {
            settings_page: Some(page),
            panes: &[Pane::Settings],
            ..BASE
        };
        let lefts = |size: (f32, f32)| -> Result<Vec<i32>> {
            let drawn = draw(scenario, size, 6)?;
            let lines = texts(&drawn);
            let mut lefts: Vec<i32> = headings
                .iter()
                .filter_map(|heading| lines.iter().rfind(|(_, text, _)| text == heading))
                .map(|(_, _, rect)| rect.left().round() as i32)
                .collect();
            assert_eq!(lefts.len(), headings.len(), "{page:?}: all are drawn");
            lefts.sort_unstable();
            lefts.dedup();
            Ok(lefts)
        };
        assert_eq!(lefts((2560.0, 2400.0))?.len(), 2, "{page:?}, wide");
        assert_eq!(lefts((1280.0, 5200.0))?.len(), 1, "{page:?}, narrow");
    }
    Ok(())
}
