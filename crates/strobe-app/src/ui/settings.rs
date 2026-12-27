// ============================================================================
// Module:       strobe_app::ui::settings
// Description:  The settings pane: a category list with search beside one
//               page of settings at a time (Output, Audio, Appearance,
//               Library, Remote, Projectors, AI, Shortcuts, About).
//
// Dependencies: egui; super::{form, model, theme, widgets, audio, lan,
//               projectors, keys, credits}, crate::{commands, session, icon}
// ============================================================================

//! Settings: everything the operator sets once and rarely touches, kept out
//! of Perform (UI_DESIGN section 3: system health and configuration come
//! after the output and the immediate controls).
//!
//! ## Layout (UI review section 4, the owner's answers in section 5)
//!
//! A category list on the left, with a search field over it, and the chosen
//! page on the right in [`super::form`]'s grammar: a title, then groups of
//! rows, each row a title and a description beside its control. Narrower
//! than [`NAV_BESIDE`], the list becomes a picker over the page.
//!
//! Search matches every row's title and a few words people search for
//! (`INDEX`), plus every command on the Shortcuts page. A result opens its
//! page and lights the row (`form::reveal`).
//!
//! ## Pages, in the order a soundcheck goes
//!
//! - **Output**: show or hide the window, fullscreen, which monitor (D96);
//!   adaptive resolution and the render scale (D64).
//! - **Audio** (`super::audio`): the input device, reactivity, speed and
//!   tap tempo.
//! - **Appearance**: the theme, density, reduced motion, the title bar
//!   (D132), and named layouts (D215).
//! - **Library**: Synesthesia's own scenes, read-only (D271), and the
//!   library's other scene folders (D538). The switch and the list act at
//!   once; the app checks a folder before it is added and saved.
//! - **Remote** (`super::lan`): the LAN remote, pairing and paired devices
//!   (D254), and the form for controlling another Strobe (D275). Ctrl+K
//!   finds it as "Control another Strobe", which opens this page.
//! - **Projectors** (`super::projectors`): projector power over PJLink, the
//!   web page a phone opens, and the projectors' connections (D502).
//! - **AI** (`super::ai`): the provider the editor's assistant will ask, its
//!   model and token budget, and the API key, which goes to the system's
//!   credential store and not to `ui.toml` (D1354).
//! - **Shortcuts**: the command table as data, so what is advertised is
//!   what exists, and the shortcut editor (D208). Change waits for a key; a
//!   key another command holds is named and moved only on a second click;
//!   Reset returns the default. Changes apply at once and are saved under
//!   `hotkeys` in `show-control.json`. A capture lasts only while this page
//!   is up (`shell::drop_unseen_captures`).
//! - **About**: the build and the graphics context, the source and the
//!   licence, then the credits (`super::credits`, D491): contributors, the
//!   projects Strobe is built on, Synesthesia and Shadertoy, and every
//!   crate in the program with its licence.
//!
//! The render-scale slider edits a working value and only commits when the
//! drag ends, because every change reallocates every render target.

use super::ai;
use super::audio;
use super::band_window;
use super::form::{self, Row};
use super::icon as icons;
use super::keys::{self, HotkeyEditor};
use super::model::{Action, Model};
use super::state::SharingEdit;
use super::theme::{self, RADIUS, SPACE_LG, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::commands::{Bindings, Chord, CommandId};
use crate::icon::Icon;
use crate::palette::Palette;
use crate::prefs::{VrChoice, VrPref};
use crate::senders::{SenderKind, SenderSource};
use crate::session::RENDER_SCALE;
use crate::vr_settings::{
    Tone, VrEdit, VrUi, headset_words, held_words, loader_words, showing_words,
};
use crate::workspace::Pane;
use egui::{Rect, Sense, Ui, UiBuilder, Vec2};

/// A page of Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    /// The output window and rendering.
    #[default]
    Output,
    /// The audio input and how scenes respond to it.
    Audio,
    /// Theme, density, motion, the title bar and layouts.
    Appearance,
    /// Synesthesia's scenes and the other scene folders.
    Library,
    /// The LAN remote and controlling another Strobe.
    Remote,
    /// Projector power (D502).
    Projectors,
    /// The AI provider and its key (D1354).
    Ai,
    /// The experimental VR output (M-08).
    Vr,
    /// Keyboard shortcuts.
    Shortcuts,
    /// The build and the graphics context.
    About,
}

impl SettingsPage {
    /// Every page, in the order the list shows them.
    pub const ALL: [Self; 10] = [
        Self::Output,
        Self::Audio,
        Self::Appearance,
        Self::Library,
        Self::Remote,
        Self::Projectors,
        Self::Ai,
        Self::Vr,
        Self::Shortcuts,
        Self::About,
    ];

    /// Every page this build has, in the order the list shows them: no VR
    /// page in a build without the headset code, where every control on it
    /// is dead (D1172).
    pub fn listed() -> impl Iterator<Item = Self> {
        Self::listed_with(crate::vr_settings::BUILT)
    }

    /// [`Self::listed`], for a build with VR (`vr`) or without.
    fn listed_with(vr: bool) -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(move |page| vr || *page != Self::Vr)
    }

    /// The page's name, in the list and as its title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Output => "Output",
            Self::Audio => "Audio",
            Self::Appearance => "Appearance",
            Self::Library => "Library",
            Self::Remote => "Remote",
            Self::Projectors => "Projectors",
            Self::Ai => "AI",
            Self::Vr => "VR",
            Self::Shortcuts => "Shortcuts",
            Self::About => "About",
        }
    }

    /// The page named `key`, its title in lower case (`--open-pane
    /// settings:audio`).
    pub fn from_key(key: &str) -> Option<Self> {
        Self::listed().find(|page| page.title().eq_ignore_ascii_case(key))
    }

    /// The page's icon in the list.
    const fn icon(self) -> Icon {
        match self {
            Self::Output => Icon::Output,
            Self::Audio => Icon::Audio,
            Self::Appearance => Icon::Appearance,
            Self::Library => Icon::Library,
            Self::Remote => Icon::Mapping,
            Self::Projectors => Icon::Blackout,
            Self::Ai => Icon::Editor,
            Self::Vr => Icon::Fullscreen,
            Self::Shortcuts => Icon::Keyboard,
            Self::About => Icon::Info,
        }
    }

    /// The line under the page's title.
    const fn lede(self) -> &'static str {
        match self {
            Self::Output => "The window the audience sees, and how hard the GPU works to draw it.",
            Self::Audio => "What Strobe listens to, and how strongly scenes answer it.",
            Self::Appearance => "How this control window looks. The output is never affected.",
            Self::Library => "Where scenes come from besides your own library folder.",
            Self::Remote => {
                "Run the show from another device, or run another Strobe from this one."
            }
            Self::Projectors => {
                "Switch the venue's projectors on and off, from here or from a phone."
            }
            Self::Ai => {
                "Connect your own AI provider. The scene editor's assistant, still being built, \
                 will use it."
            }
            Self::Vr => {
                "Show the output in a headset through OpenXR. Experimental: it needs a build with VR."
            }
            Self::Shortcuts => {
                "Every command with a key. Shortcuts are off while a text field has focus."
            }
            Self::About => {
                "Which build this is, what it is drawing with, and who and what it is made from."
            }
        }
    }
}

/// The Settings pane's presentation state. Not saved.
#[derive(Debug, Default)]
pub struct SettingsUi {
    /// The page on the right.
    pub page: SettingsPage,
    /// The search field.
    pub query: String,
}

/// The pane narrower than this puts the page picker over the page instead
/// of the list beside it.
pub const NAV_BESIDE: f32 = 620.0;

/// The width of the category list.
const NAV_WIDTH: f32 = 200.0;

/// The share of the narrow layout's top row the page picker takes; the
/// search field has the rest.
const PICKER_SHARE: f32 = 0.4;

/// The narrowest the page picker gets.
const PICKER_MIN: f32 = 140.0;

/// The widest a dropdown in a settings row grows.
const SELECT_WIDTH: f32 = 220.0;

/// A sender's name and groups field, and its picture and rate selects: sized
/// so a switch, kind, name, picture and Remove fit one row of the card.
const SENDER_FIELD_WIDTH: f32 = 150.0;
const SENDER_SELECT_WIDTH: f32 = 164.0;
/// The kind's label, one width, so the names of senders line up.
const SENDER_KIND_WIDTH: f32 = 44.0;

/// The width of the slot a shortcut's key chip sits in, left-aligned, so the
/// chips of the Shortcuts page start at one x.
const KEY_SLOT: f32 = 104.0;

// Row titles. Each is drawn on its page and listed in `INDEX`, from one
// constant, so a search result always names a row that exists.
const OUTPUT_WINDOW: &str = "Output window";
const MONITOR: &str = "Monitor";
const MANUAL_CHANGE: &str = "Manual change";
const CHANGE_LENGTH: &str = "Change length";
const BLACKOUT_FADE: &str = "Blackout fade";
const ADAPTIVE: &str = "Adaptive resolution";
const SCALE: &str = "Render scale";
/// The label of the switch that prerenders the library's scenes (D542).
pub const PRERENDER: &str = "Prerender scenes";
const SHARING: &str = "Sharing";
const ADD_SENDER: &str = "Add a sender";
const NDI_OPTIONS: &str = "Groups and frame rate";
const SENDER_PICTURE: &str = "Picture";
const NDI_GROUPS: &str = "Groups";
/// The Sound switch's label and its one sentence (D1100): what is sent, that
/// it can be a microphone, and who can hear it.
const NDI_SOUND: &str = "Sound";
const NDI_SOUND_WORDS: &str =
    "Sends what Strobe hears, which can be a microphone, to everyone who can see this stream.";
const NDI_FPS: &str = "Frame rate";
const NDI_ABOUT: &str = "About NDI";
const SHARE_SIZE: &str = "Shared size";
const THEME: &str = "Theme";
const DENSITY: &str = "Density";
const INTERFACE_SIZE: &str = "Interface size";
const REDUCE_MOTION: &str = "Reduce motion";
const TITLE_BAR: &str = "Strobe title bar";
/// The Library page's switch for the question before a hand load over a
/// playlist (U-16).
const HAND_LOAD: &str = "Ask before a hand load ends a playlist";
const SAVE_LAYOUT: &str = "Save the current layout";
/// The label of the switch that lists Synesthesia's scenes (D271).
pub const SHOW_SYNESTHESIA: &str = "Show Synesthesia's scenes";
const ADD_FOLDER: &str = "Add a scene folder";
/// The label of the switch that watches the drop folder (D712).
pub const DROP_FOLDER: &str = "Watch a drop folder";
/// The folder that switch watches.
const DROP_FOLDER_PATH: &str = "Folder";
/// The VR page's headset row (M-08).
const VR_HEADSET: &str = "Headset";
/// The VR page's loader row.
const VR_LOADER: &str = "OpenXR loader";
/// The VR page's mode row.
const VR_OUTPUT: &str = "VR output";
const VR_SENDING: &str = "Sending now";
const VR_EYES: &str = "Eye resolution";
const VR_DISTANCE: &str = "Distance";
const VR_ARC: &str = "Screen width";
const VR_TILT: &str = "Dome tilt";
const VR_LIFT: &str = "Screen height";
const VERSION: &str = "Version";
const GRAPHICS: &str = "Graphics";

/// One searchable row: its page, its title, and words a person might
/// search for that the title does not contain.
struct Entry {
    page: SettingsPage,
    title: &'static str,
    words: &'static str,
}

/// Every row search finds, in page order. The Shortcuts page's rows are
/// the commands, matched from [`CommandId::ALL`] instead.
const INDEX: [Entry; 68] = [
    Entry {
        page: SettingsPage::Output,
        title: OUTPUT_WINDOW,
        words: "show hide fullscreen projector",
    },
    Entry {
        page: SettingsPage::Output,
        title: CHANGE_LENGTH,
        words: "fade crossfade black seconds duration time",
    },
    Entry {
        page: SettingsPage::Output,
        title: MANUAL_CHANGE,
        words: "fade crossfade cut transition load scene",
    },
    Entry {
        page: SettingsPage::Output,
        title: BLACKOUT_FADE,
        words: "black dark fade seconds",
    },
    Entry {
        page: SettingsPage::Output,
        title: MONITOR,
        words: "display screen projector",
    },
    Entry {
        page: SettingsPage::Output,
        title: ADAPTIVE,
        words: "performance gpu frame budget",
    },
    Entry {
        page: SettingsPage::Output,
        title: PRERENDER,
        words: "precompile shaders warm cache lag stutter first load",
    },
    Entry {
        page: SettingsPage::Output,
        title: SHARING,
        words: "spout ndi senders list share sharing network stream texture resolume obs \
                vmix touchdesigner madmapper notch syphon output send clean feed raw name \
                rename source picture remove group groups fps frame rate cap limit bandwidth",
    },
    Entry {
        page: SettingsPage::Output,
        title: ADD_SENDER,
        words: "spout ndi sender add new second clean feed raw unprocessed stream",
    },
    Entry {
        page: SettingsPage::Output,
        title: NDI_ABOUT,
        words: "ndi runtime tools install trademark licence license",
    },
    Entry {
        page: SettingsPage::Output,
        title: SHARE_SIZE,
        words: "spout ndi resolution size width height 1080p 720p 4k fixed constant",
    },
    Entry {
        page: SettingsPage::Output,
        title: SCALE,
        words: "resolution quality performance",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::INPUT,
        words: "device microphone loopback sound",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::REACTIVITY,
        words: "gain sensitivity",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::SPEED,
        words: "time",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::TEMPO,
        words: "bpm tap beat",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::CHANNELS,
        words: "input interface pair stereo left right mono",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::SYNC,
        words: "delay latency lag offset milliseconds",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::TEMPO_SOURCE,
        words: "midi clock bpm sequencer mixer",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::TEMPO_READING,
        words: "octave double half time faster slower 87 174 drum bass",
    },
    Entry {
        page: SettingsPage::Audio,
        title: band_window::WINDOW,
        words: "band range hz hertz spectrum edge low high sub kick snare vocal hats filter own react",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::ROOM,
        words: "noise gate microphone silence hiss fake beat threshold",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::BASS,
        words: "band equaliser eq bass mid mid-high high treble kick gain balance",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::RISE,
        words: "attack smooth smoothing speed",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::FALL,
        words: "release decay smooth smoothing speed",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::HIT_FADE,
        words: "flash decay release beat length",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::CONTRAST,
        words: "dynamics loud quiet breakdown normalise auto gain agc",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::DROPS,
        words: "drop breakdown sensitivity event threshold",
    },
    Entry {
        page: SettingsPage::Audio,
        title: audio::SONGS,
        words: "song change track new sensitivity playlist",
    },
    Entry {
        page: SettingsPage::Appearance,
        title: THEME,
        words: "colour color dark light",
    },
    Entry {
        page: SettingsPage::Appearance,
        title: DENSITY,
        words: "compact comfortable",
    },
    Entry {
        page: SettingsPage::Appearance,
        title: INTERFACE_SIZE,
        words: "zoom scale text size larger bigger smaller",
    },
    Entry {
        page: SettingsPage::Appearance,
        title: REDUCE_MOTION,
        words: "animation accessibility",
    },
    Entry {
        page: SettingsPage::Appearance,
        title: TITLE_BAR,
        words: "window chrome",
    },
    Entry {
        page: SettingsPage::Appearance,
        title: SAVE_LAYOUT,
        words: "panes workspace layouts",
    },
    Entry {
        page: SettingsPage::Library,
        title: SHOW_SYNESTHESIA,
        words: "scenes install",
    },
    Entry {
        page: SettingsPage::Library,
        title: HAND_LOAD,
        words: "load click card fav slot playlist unload question confirm",
    },
    Entry {
        page: SettingsPage::Library,
        title: ADD_FOLDER,
        words: "scene folders directory path user-scenes",
    },
    Entry {
        page: SettingsPage::Library,
        title: DROP_FOLDER,
        words: "watch watched inbox downloads import shadertoy json automatic new",
    },
    Entry {
        page: SettingsPage::Library,
        title: DROP_FOLDER_PATH,
        words: "drop directory path downloads watch apply",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::REMOTE,
        words: "remote phone tablet network wifi lan advertise",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::PAIR,
        words: "phone tablet pair approve browser url",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::DESKTOP,
        words: "full control",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::REVOKE_ALL,
        words: "paired devices",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::HOST,
        words: "control another strobe connect host address desktop",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::USE_TRUST,
        words: "venue trust file path browse",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::ADDRESS,
        words: "network ip bind interface lan",
    },
    Entry {
        page: SettingsPage::Remote,
        title: super::lan::PORT,
        words: "network tcp number 47812",
    },
    Entry {
        page: SettingsPage::Ai,
        title: ai::PROVIDER,
        words: "ai llm assistant claude anthropic openai gpt gemini google openrouter ollama \
                custom server address base url",
    },
    Entry {
        page: SettingsPage::Ai,
        title: ai::MODEL,
        words: "ai llm list models",
    },
    Entry {
        page: SettingsPage::Ai,
        title: ai::BUDGET,
        words: "ai llm max tokens limit cost answer length",
    },
    Entry {
        page: SettingsPage::Ai,
        title: ai::KEY,
        words: "ai llm secret token credential password remove save",
    },
    Entry {
        page: SettingsPage::Ai,
        title: ai::TEST,
        words: "ai llm check connect",
    },
    Entry {
        page: SettingsPage::Projectors,
        title: super::projectors::CONTROL,
        words: "projector power pjlink panasonic sony beamer on off",
    },
    Entry {
        page: SettingsPage::Projectors,
        title: super::projectors::WEB,
        words: "projector phone browser api tailscale",
    },
    Entry {
        page: SettingsPage::Projectors,
        title: super::projectors::ADD,
        words: "projector address ip password ntcontrol connection",
    },
    Entry {
        page: SettingsPage::Projectors,
        title: super::projectors::LISTEN,
        words: "projector port bind wifi tailscale",
    },
    Entry {
        page: SettingsPage::Projectors,
        title: super::projectors::PASSWORD,
        words: "projector web page password phone sign in login token",
    },
    Entry {
        page: SettingsPage::Projectors,
        title: super::projectors::SAVE,
        words: "projector connections apply revert changes",
    },
    Entry {
        page: SettingsPage::Vr,
        title: VR_HEADSET,
        words: "vr virtual reality headset hmd vive index quest steamvr openxr connected",
    },
    Entry {
        page: SettingsPage::Vr,
        title: VR_LOADER,
        words: "vr openxr runtime dll steamvr khronos missing",
    },
    Entry {
        page: SettingsPage::Vr,
        title: VR_OUTPUT,
        words: "vr headset screen dome sphere immersive eye scale distance arc tilt lift \
                resolution surface planetarium",
    },
    Entry {
        page: SettingsPage::Shortcuts,
        title: SHORTCUTS_GROUP,
        words: "keyboard hotkeys keys",
    },
    Entry {
        page: SettingsPage::About,
        title: VERSION,
        words: "build commit",
    },
    Entry {
        page: SettingsPage::About,
        title: GRAPHICS,
        words: "opengl gpu driver renderer",
    },
    Entry {
        page: SettingsPage::About,
        title: super::credits::SOURCE,
        words: "github repository code bug issue",
    },
    Entry {
        page: SettingsPage::About,
        title: super::credits::LICENCE,
        words: "license mit commons clause legal",
    },
    Entry {
        page: SettingsPage::About,
        title: super::credits::CRATES,
        words: "credits contributors third party dependencies notices open source thanks",
    },
];

/// The Shortcuts page's group heading, which is also its search entry.
const SHORTCUTS_GROUP: &str = "Keyboard shortcuts";

/// Whether `haystack` contains `needle`, ignoring ASCII case, without
/// allocating.
fn contains_ignoring_case(haystack: &str, needle: &str) -> bool {
    let (haystack, needle) = (haystack.as_bytes(), needle.as_bytes());
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

/// Whether every word of `query` is in one of `fields`.
fn matches(query: &str, fields: &[&str]) -> bool {
    query.split_whitespace().all(|word| {
        fields
            .iter()
            .any(|field| contains_ignoring_case(field, word))
    })
}

/// A search result: the row's page and title.
type Hit = (SettingsPage, &'static str);

/// Every row `query` matches, in page order.
fn search(query: &str) -> impl Iterator<Item = Hit> + '_ {
    search_with(query, crate::vr_settings::BUILT)
}

/// [`search`], for a build with VR (`vr`) or without.
fn search_with(query: &str, vr: bool) -> impl Iterator<Item = Hit> + '_ {
    let rows = INDEX
        .iter()
        .filter(move |entry| vr || entry.page != SettingsPage::Vr)
        .filter(move |entry| matches(query, &[entry.title, entry.words, entry.page.title()]))
        .map(|entry| (entry.page, entry.title));
    let commands = CommandId::ALL
        .into_iter()
        .filter(move |command| matches(query, &[command.name(), "shortcut key"]))
        .map(|command| (SettingsPage::Shortcuts, command.name()));
    rows.chain(commands)
}

/// Draws the pane's contents.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let closed = widgets::pane_header(ui, theme, Icon::Settings, Pane::Settings.title(), |_| {});
    if closed {
        model.ui.panes.close(Pane::Settings);
    }
    // The palette's "Control another Strobe", or a failed connection, asked
    // for the connect form: it is on the Remote page.
    if model.lan.controller.reveal_pending() {
        model.ui.settings.page = SettingsPage::Remote;
        model.ui.settings.query.clear();
    }
    let area = ui.available_rect_before_wrap();
    if area.width() >= NAV_BESIDE {
        let nav = Rect::from_min_size(area.min, Vec2::new(NAV_WIDTH, area.height()));
        let content = Rect::from_min_max(egui::pos2(nav.right() + SPACE_LG, area.top()), area.max);
        ui.scope_builder(UiBuilder::new().max_rect(nav), |ui| {
            search_field(ui, theme, &mut model.ui.settings.query);
            ui.add_space(SPACE_SM);
            egui::ScrollArea::vertical()
                .id_salt("settings-nav")
                .auto_shrink([false, false])
                .show(ui, |ui| nav_list(ui, theme, &mut model.ui.settings));
        });
        ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
            page_scroll(ui, model, theme, actions);
        });
    } else {
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ui.horizontal(|ui| {
                page_picker(ui, &mut model.ui.settings);
                search_field(ui, theme, &mut model.ui.settings.query);
            });
            ui.add_space(SPACE_SM);
            if model.ui.settings.query.trim().is_empty() {
                page_scroll(ui, model, theme, actions);
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("settings-results")
                    .auto_shrink([false, false])
                    .show(ui, |ui| nav_list(ui, theme, &mut model.ui.settings));
            }
        });
    }
    ui.allocate_rect(area, Sense::hover());
}

/// The search field, filling the width it is given.
fn search_field(ui: &mut Ui, theme: &Palette, query: &mut String) {
    let width = ui.available_width();
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let response = egui_material3::MaterialInput::outlined(query)
        .placeholder("Search settings")
        .leading_icon(super::m3::symbol(Icon::Search).0)
        .width(width)
        .show(ui)
        .response;
    widgets::name_control(ui, response.id, "Search settings");
    let _response = widgets::in_view(response);
}

/// The narrow layout's page picker.
fn page_picker(ui: &mut Ui, settings: &mut SettingsUi) {
    let options: Vec<(SettingsPage, &str)> = SettingsPage::listed()
        .map(|page| (page, page.title()))
        .collect();
    // Leaves the search field the rest of the row (it sat at zero width when
    // the picker took it all).
    let width = (ui.available_width() * PICKER_SHARE).clamp(PICKER_MIN, SELECT_WIDTH);
    if widgets::select(
        ui,
        "settings-page",
        "Settings page",
        &mut settings.page,
        &options,
        width,
    )
    .changed()
    {
        settings.query.clear();
    }
}

/// The category list, or with a query, the rows it matches.
fn nav_list(ui: &mut Ui, theme: &Palette, settings: &mut SettingsUi) {
    let query = settings.query.trim();
    if query.is_empty() {
        for page in SettingsPage::listed() {
            if nav_item(
                ui,
                theme,
                page.icon(),
                page.title(),
                None,
                settings.page == page,
            )
            .clicked()
            {
                settings.page = page;
            }
        }
        return;
    }
    let mut chosen = None;
    let mut any = false;
    for (page, title) in search(query) {
        any = true;
        if nav_item(ui, theme, page.icon(), title, Some(page.title()), false).clicked() {
            chosen = Some((page, title));
        }
    }
    if !any {
        ui.label(
            egui::RichText::new("Nothing matches.")
                .font(theme::description_font())
                .color(theme::rgb(theme.text_muted)),
        );
    }
    if let Some((page, title)) = chosen {
        settings.page = page;
        settings.query.clear();
        form::reveal(title);
    }
}

/// One entry of the list: an icon, a label, an optional second line, and
/// the selection bar when it is the page on screen.
fn nav_item(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    label: &str,
    detail: Option<&str>,
    selected: bool,
) -> egui::Response {
    let height = match (theme::density(), detail.is_some()) {
        (theme::Density::Comfortable, false) => 34.0,
        (theme::Density::Compact, false) => 28.0,
        (theme::Density::Comfortable, true) => 46.0,
        (theme::Density::Compact, true) => 38.0,
    };
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let id = egui::Id::unique(("settings-nav", label));
    let fill = widgets::selection_fill(ui, theme, id, selected, response.hovered(), theme.panel);
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(RADIUS), fill);
    if selected {
        widgets::accent_bar(ui, painter, id, rect, widgets::Bar::Inset, theme.accent);
    }
    let ink = if selected {
        theme.selection_text
    } else {
        theme.text
    };
    let left = rect.left() + SPACE_SM * 1.5;
    icons::paint(
        painter,
        Rect::from_center_size(
            egui::pos2(left + icons::INLINE / 2.0, rect.center().y),
            Vec2::splat(icons::INLINE),
        ),
        icon,
        theme::rgb(if selected {
            theme.accent
        } else {
            theme.text_muted
        }),
    );
    let text_left = left + icons::INLINE + SPACE_SM;
    let text_width = (rect.right() - text_left - SPACE_XS).max(0.0);
    let body = egui::TextStyle::Body.resolve(ui.style());
    let title = widgets::truncated(ui, label, body, ink, text_width);
    match detail {
        None => {
            painter.galley(
                egui::pos2(text_left, rect.center().y - title.size().y / 2.0),
                title,
                theme::rgb(ink),
            );
        }
        Some(detail) => {
            let small = widgets::truncated(
                ui,
                detail,
                theme::description_font(),
                theme.text_muted,
                text_width,
            );
            let total = title.size().y + small.size().y;
            let top = rect.center().y - total / 2.0;
            let below = top + title.size().y;
            painter.galley(egui::pos2(text_left, top), title, theme::rgb(ink));
            painter.galley(
                egui::pos2(text_left, below),
                small,
                theme::rgb(theme.text_muted),
            );
        }
    }
    widgets::accessible(
        ui,
        &response,
        egui::Role::Tab,
        label,
        Some(selected),
        egui::CornerRadius::same(RADIUS),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The page on screen, scrolled.
fn page_scroll(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let page = model.ui.settings.page;
    egui::ScrollArea::vertical()
        .id_salt(("settings-scroll", page))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            form::page(ui, theme, page.title(), Some(page.lede()), |ui| {
                match page {
                    SettingsPage::Output => output(ui, model, theme, actions),
                    SettingsPage::Audio => audio::show(ui, theme, &mut model.audio, actions),
                    SettingsPage::Appearance => {
                        appearance(ui, model, theme, actions);
                        layouts(ui, theme, model.ui);
                    }
                    SettingsPage::Library => {
                        hand_load(ui, theme, model.ui);
                        synesthesia(ui, theme, &model.ui.synesthesia, actions);
                        scene_folders(
                            ui,
                            theme,
                            &mut model.ui.scene_folders,
                            model.picking,
                            actions,
                        );
                        drop_folder(ui, theme, &mut model.ui.drop_folder, model.picking, actions);
                    }
                    SettingsPage::Remote => {
                        super::lan::show(ui, theme, &mut model.lan, actions);
                        super::lan::control(ui, theme, &mut model.lan, model.picking, actions);
                        super::lan::network(ui, theme, &mut model.lan);
                    }
                    SettingsPage::Projectors => {
                        super::projectors::show(ui, theme, &mut model.projectors, actions);
                    }
                    SettingsPage::Ai => ai::show(ui, theme, &mut model.ui.llm),
                    SettingsPage::Vr => vr(ui, theme, &model.ui.vr, actions),
                    SettingsPage::Shortcuts => keyboard(
                        ui,
                        theme,
                        model.remote.bindings,
                        &mut model.ui.hotkeys,
                        actions,
                    ),
                    SettingsPage::About => about(ui, theme, model.gl_summary),
                }
                ui.add_space(SPACE_LG);
            });
        });
}

/// The Changes group (U-18, D948): how a scene chosen by hand replaces the
/// playing one, and how long blackout takes. Both keep the old cut until
/// changed.
fn changes(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette) {
    use crate::fade::{self, ManualChange};
    form::group(ui, theme, "Changes", |group| {
        let mut chosen = None;
        let current = model.ui.manual_change;
        group.row(
            Row::new(MANUAL_CHANGE).description(
                "How a scene you pick by hand replaces the one playing. A playlist keeps its \
                 own transitions.",
            ),
            |ui| {
                let options: Vec<(ManualChange, &str)> = ManualChange::ALL
                    .into_iter()
                    .map(|choice| (choice, choice.label()))
                    .collect();
                let mut value = current;
                let width = ui.available_width().min(SELECT_WIDTH);
                if widgets::select(
                    ui,
                    "manual-change",
                    MANUAL_CHANGE,
                    &mut value,
                    &options,
                    width,
                )
                .changed()
                {
                    chosen = Some(value);
                }
            },
        );
        if let Some(choice) = chosen {
            model.ui.manual_change = choice;
        }
        let cut = model.ui.manual_change == ManualChange::Cut;
        let mut seconds = model.ui.manual_seconds;
        group.row(
            Row::new(CHANGE_LENGTH).enabled(!cut).description(if cut {
                "Not used while a manual change is a cut."
            } else {
                "How long the old scene keeps rendering while the new one comes in."
            }),
            |ui| {
                let slider = form::slider(
                    ui,
                    theme,
                    CHANGE_LENGTH,
                    &mut seconds,
                    fade::MIN_SECONDS..=fade::MAX_SECONDS,
                    1.0,
                    (" s", 1),
                );
                if slider.changed() {
                    model.ui.manual_seconds = fade::clean_seconds((seconds * 10.0).round() / 10.0);
                }
            },
        );
        let mut blackout = model.ui.blackout_seconds;
        group.row(
            Row::new(BLACKOUT_FADE).description(
                "How long the output takes to go dark, and to come back. 0 is a cut, as \
                 before. Full-output senders fade with it and stay black; the preview \
                 and clean-picture senders keep the scene.",
            ),
            |ui| {
                let slider = form::slider(
                    ui,
                    theme,
                    BLACKOUT_FADE,
                    &mut blackout,
                    0.0..=fade::MAX_BLACKOUT_SECONDS,
                    0.0,
                    (" s", 1),
                );
                if slider.changed() {
                    model.ui.blackout_seconds =
                        fade::clean_blackout_seconds((blackout * 10.0).round() / 10.0);
                }
            },
        );
    });
}

fn output(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    form::group(ui, theme, "Display", |group| {
        let visible = model.output_visible;
        let (icon, word, colour) = if visible {
            (Icon::Check, "Shown", theme.success)
        } else if model.output_minimised {
            (Icon::Info, "Minimised", theme.text_muted)
        } else {
            (Icon::Info, "Hidden", theme.text_muted)
        };
        group.row(
            Row::new(OUTPUT_WINDOW)
                .status(icon, word, colour)
                .description(
                    "It starts hidden. The scene keeps rendering while it is, and the preview \
                     shows it.",
                ),
            |ui| {
                let fullscreen = if model.fullscreen && visible {
                    "Exit fullscreen"
                } else {
                    "Fullscreen"
                };
                if widgets::button(ui, theme, Some(Icon::Fullscreen), fullscreen)
                    .on_hover_text(
                        "Fullscreen on the chosen monitor (F11); shows the output if it is \
                         hidden.",
                    )
                    .clicked()
                {
                    actions.push(Action::ToggleFullscreen);
                }
                let label = if visible { "Hide" } else { "Show" };
                if widgets::button(ui, theme, Some(Icon::Output), label).clicked() {
                    actions.push(Action::SetOutputVisible(!visible));
                }
            },
        );
        group.row(
            Row::new(MONITOR).description("The display the output goes fullscreen on."),
            |ui| monitor_picker(ui, model, actions),
        );
    });
    changes(ui, model, theme);
    sharing(ui, theme, &mut model.ui.sharing, actions);
    form::group(ui, theme, "Rendering", |group| {
        let timed = model.perf.has_timer;
        let mut adaptive = model.perf.adaptive;
        let row = Row::new(ADAPTIVE).enabled(timed).description(if timed {
            "Lowers the render scale when the GPU misses its frame budget, and raises it again \
             when there is room."
        } else {
            "Not available: this graphics context cannot time the GPU."
        });
        if group.toggle(row, &mut adaptive).changed() {
            actions.push(Action::SetAdaptive(adaptive));
        }
        let description = if model.perf.adaptive && timed {
            "The most adaptive resolution renders at, as a share of the output's size. It \
             applies when you let go."
        } else {
            "The share of the output's size scenes render at. It applies when you let go."
        };
        group.row(Row::new(SCALE).description(description), |ui| {
            // The bar works in percent, whole numbers, and the scale is kept
            // as a share.
            let mut percent = (*model.render_scale * 100.0).round();
            let slider = form::slider(
                ui,
                theme,
                SCALE,
                &mut percent,
                (*RENDER_SCALE.start() * 100.0)..=(*RENDER_SCALE.end() * 100.0),
                100.0,
                ("%", 0),
            );
            if slider.changed() {
                *model.render_scale =
                    (percent.round() / 100.0).clamp(*RENDER_SCALE.start(), *RENDER_SCALE.end());
            }
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                actions.push(Action::SetRenderScale(*model.render_scale));
            }
        });
        prerender(group, theme, &model.ui.prerender, actions);
    });
}

/// The sizes the shared picture can be given; `None` is the picture's own.
const SHARE_SIZES: [Option<[u32; 2]>; 5] = [
    None,
    Some([1280, 720]),
    Some([1920, 1080]),
    Some([2560, 1440]),
    Some([3840, 2160]),
];

/// The NDI frame-rate caps offered; 0 sends every frame.
const NDI_RATES: [u32; 5] = [0, 60, 50, 30, 25];

/// `offered` as a dropdown's options, with `current` after them when it is
/// none of them: a value from the command line or a hand-edited file is
/// shown as it is, not as "Select an option" (D1267).
fn with_current<T: PartialEq + Copy>(offered: &[T], current: T) -> Vec<T> {
    let mut options = offered.to_vec();
    if !options.contains(&current) {
        options.push(current);
    }
    options
}

/// The Sharing group (D573, D1075): the list of senders, each one a card
/// with its switch, name, picture and, for NDI, its groups and rate cap,
/// then the one shared size, the button that adds a sender, and the link
/// NDI's licence asks for beside the choice. Every change is one
/// [`Action::SetSharing`] naming the sender and the one field changed,
/// applied at once to what is shared and saved, so a sender a flag turned on
/// stays on.
fn sharing(
    ui: &mut Ui,
    theme: &Palette,
    state: &mut super::state::SharingUi,
    actions: &mut Vec<Action>,
) {
    form::group(ui, theme, SHARING, |group| {
        let mut chosen: Option<SharingEdit> = None;
        let ids: Vec<u32> = state.live.senders.iter().map(|sender| sender.id).collect();
        for id in ids {
            // One block a sender: the group's own hairline is the only
            // separation between two.
            group.block(|ui| {
                ui.push_id(("sender", id), |ui| {
                    if let Some(edit) = sender_block(ui, theme, state, id) {
                        chosen = Some(edit);
                    }
                });
            });
        }
        let count = state.live.senders.len();
        let full = count >= crate::senders::MAX_SENDERS;
        let description = format!(
            "{count} of {} senders. Spout shares with programs on this computer; NDI goes \
             over the network and needs the NDI 6 runtime from NDI Tools.",
            crate::senders::MAX_SENDERS
        );
        let mut row = Row::new(ADD_SENDER).description(&description);
        let refusal = match &state.refusal {
            Some((None, why)) => Some(why.as_str()),
            Some((Some(_), _)) | None => None,
        };
        if let Some(why) = refusal {
            row = row.note(why, theme.danger);
        }
        group.row(row, |ui| {
            for kind in SenderKind::ALL.into_iter().rev() {
                let label = format!("Add {}", kind.label());
                let added = ui
                    .add_enabled_ui(!full, |ui| {
                        widgets::button(ui, theme, Some(Icon::Plus), &label).on_hover_text(
                            if full {
                                "The list is full: remove a sender first"
                            } else if kind == SenderKind::Spout {
                                "Adds a Spout sender that is on, carrying the full output. If a \
                                 receiver shows nothing on an Intel GPU, turn on CPU sharing in \
                                 SpoutSettings"
                            } else {
                                "Adds an NDI sender that is on, carrying the full output"
                            },
                        )
                    })
                    .inner;
                if added.clicked() {
                    chosen = Some(SharingEdit::Add(kind, SenderSource::Show));
                }
            }
        });
        group.row(
            Row::new(SHARE_SIZE).description(
                "The size every sender shares the picture at: the picture's own, which follows \
                 the render scale, or a fixed size that stays put whatever the scene renders at.",
            ),
            |ui| {
                let sizes = with_current(&SHARE_SIZES, state.live.size);
                let labels: Vec<String> = sizes.iter().map(|size| size_label(*size)).collect();
                let options: Vec<(Option<[u32; 2]>, &str)> = sizes
                    .iter()
                    .copied()
                    .zip(labels.iter().map(String::as_str))
                    .collect();
                let mut size = state.live.size;
                let width = ui.available_width().min(SELECT_WIDTH);
                if widgets::select(ui, "share-size", SHARE_SIZE, &mut size, &options, width)
                    .changed()
                {
                    chosen = Some(SharingEdit::Size(size));
                }
            },
        );
        group.row(
            Row::new(NDI_ABOUT).description(strobe_output::ndi::TRADEMARK),
            |ui| {
                super::credits::link(ui, theme, "ndi.video", strobe_output::ndi::TOOLS_URL);
            },
        );
        if let Some(next) = chosen {
            actions.push(Action::SetSharing(next));
        }
    });
}

/// One sender, in a row or two: its switch, its kind, its name, its picture
/// and Remove together, then what it says about itself in a line under (its
/// status, a note, or "Set by the command line"). An NDI sender's groups and
/// frame-rate cap are folded away until they are set or opened, so a list of
/// eight stays about two screens. Returns the one change made this frame.
fn sender_block(
    ui: &mut Ui,
    theme: &Palette,
    state: &mut super::state::SharingUi,
    id: u32,
) -> Option<SharingEdit> {
    let sender = state.live.get(id)?.clone();
    // Its place in the list: what tells one sender's controls from another's.
    let number = 1 + state.live.senders.iter().position(|one| one.id == id)?;
    let mut chosen: Option<SharingEdit> = None;
    let heading = format!("{} sender {}", sender.kind.label(), sender.name.trim());
    let this_run = state.saved.get(id).is_none_or(|saved| *saved != sender);
    let refusal = match &state.refusal {
        Some((Some(refused), why)) if *refused == id => Some(why.clone()),
        Some(_) | None => None,
    };
    // What the sender says: a short status goes on the row itself, after
    // Remove; a refusal or a failure, which is longer and wants reading, has
    // a line under it.
    let (status, text, colour) = match (&refusal, state.line(id)) {
        (Some(why), _) => (String::new(), why.clone(), theme.danger),
        (None, Some(line)) if !line.note.is_empty() => {
            (String::new(), line.note.clone(), theme.warning)
        }
        (None, Some(line)) => (line.status.clone(), String::new(), theme.text_muted),
        (None, None) => (String::new(), String::new(), theme.text_muted),
    };
    let draft = state
        .name_drafts
        .entry(id)
        .or_insert_with(|| sender.name.clone());
    let mut under: Option<String> = None;
    ui.horizontal_wrapped(|ui| {
        let mut enabled = sender.enabled;
        if form::toggle(ui, theme, &mut enabled, &heading).changed() {
            chosen = Some(SharingEdit::Enable(id, enabled));
        }
        ui.add_sized(
            [SENDER_KIND_WIDTH, ui.spacing().interact_size.y],
            egui::Label::new(
                egui::RichText::new(sender.kind.label()).color(theme::rgb(theme.text_muted)),
            ),
        );
        let field = form::field(
            ui,
            theme,
            format_args!("Name of sender {number}"),
            draft,
            "Strobe",
            SENDER_FIELD_WIDTH,
        );
        if form::escaped(ui, &field) {
            draft.clone_from(&sender.name);
        } else if field.lost_focus() && commit(draft, &sender.name) {
            chosen = Some(SharingEdit::Name(id, draft.trim().to_owned()));
        }
        let options: Vec<(SenderSource, &str)> = SenderSource::ALL
            .into_iter()
            .map(|source| (source, source.label()))
            .collect();
        let mut source = sender.source;
        let picture = widgets::select(
            ui,
            ("source", id),
            SENDER_PICTURE,
            &mut source,
            &options,
            SENDER_SELECT_WIDTH,
        )
        .on_hover_text(
            "The full output is what the projector shows, black while blacked out. The \
             clean picture is the scene before the output's look and mirrors, which \
             blackout leaves alone.",
        );
        widgets::name_control(
            ui,
            picture.id,
            format_args!("{SENDER_PICTURE} of sender {number}"),
        );
        if picture.changed() {
            chosen = Some(SharingEdit::Source(id, source));
        }
        if widgets::icon_button(
            ui,
            theme,
            Icon::Close,
            "Remove this sender: it stops and leaves the list",
        )
        .clicked()
        {
            chosen = Some(SharingEdit::Remove(id));
        }
        if !status.is_empty() {
            // On the row when it fits whole, else under it: a status that
            // wrapped inside what is left of the row read as a stray word.
            let galley = ui.painter().layout_no_wrap(
                status.clone(),
                theme::description_font(),
                theme::rgb(theme.text_muted),
            );
            if galley.size().x <= ui.available_width() {
                ui.add(egui::Label::new(galley));
            } else {
                under = Some(status.clone());
            }
        }
    });
    let said = if this_run {
        Some("Set by the command line for this run: not saved.")
    } else {
        None
    };
    for (words, tint) in [
        (said, theme.text_muted),
        (under.as_deref(), theme.text_muted),
        (Some(text.as_str()), colour),
    ] {
        if let Some(words) = words.filter(|words| !words.is_empty()) {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(words)
                        .font(theme::description_font())
                        .color(theme::rgb(tint)),
                )
                .wrap(),
            );
        }
    }
    if sender.kind == SenderKind::Ndi {
        // The switch and its name on one line, the sentence on its own lines
        // under them, in line with the name, as a setting row does.
        let mut sound = sender.sound;
        let mut indent = 0.0;
        ui.horizontal(|ui| {
            let switch = form::toggle(ui, theme, &mut sound, &format!("{heading}: {NDI_SOUND}"));
            if switch.changed() {
                chosen = Some(SharingEdit::Sound(id, sound));
            }
            indent = switch.rect.width() + ui.spacing().item_spacing.x;
            ui.label(NDI_SOUND);
        });
        ui.scope(|ui| {
            ui.spacing_mut().indent = indent;
            ui.indent(("sound-words", id), |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(NDI_SOUND_WORDS)
                            .font(theme::description_font())
                            .color(theme::rgb(theme.text_muted)),
                    )
                    .wrap(),
                );
            });
        });
        let set = !sender.ndi_groups.is_empty() || sender.ndi_fps != 0;
        let groups = state
            .groups_drafts
            .entry(id)
            .or_insert_with(|| sender.ndi_groups.clone());
        egui::CollapsingHeader::new(
            egui::RichText::new(NDI_OPTIONS).color(theme::rgb(theme.text_muted)),
        )
        .id_salt(("ndi-options", id))
        .default_open(set)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(NDI_GROUPS);
                let field = form::field(
                    ui,
                    theme,
                    format_args!("{NDI_GROUPS} of sender {number}"),
                    groups,
                    "Public",
                    SENDER_FIELD_WIDTH,
                )
                .on_hover_text(
                    "Comma-separated; only receivers in a group see the stream. Empty \
                         sends to everyone.",
                );
                if form::escaped(ui, &field) {
                    groups.clone_from(&sender.ndi_groups);
                } else if field.lost_focus() && groups.trim() != sender.ndi_groups {
                    chosen = Some(SharingEdit::NdiGroups(id, groups.trim().to_owned()));
                }
                ui.label(NDI_FPS);
                let rates = with_current(&NDI_RATES, sender.ndi_fps);
                let labels: Vec<String> = rates.iter().copied().map(rate_label).collect();
                let options: Vec<(u32, &str)> = rates
                    .iter()
                    .copied()
                    .zip(labels.iter().map(String::as_str))
                    .collect();
                let mut rate = sender.ndi_fps;
                let frame_rate = widgets::select(
                    ui,
                    ("ndi-fps", id),
                    NDI_FPS,
                    &mut rate,
                    &options,
                    SENDER_SELECT_WIDTH,
                )
                .on_hover_text(
                    "The most frames a second this stream sends: a lower rate halves the \
                     network and the readback.",
                );
                widgets::name_control(
                    ui,
                    frame_rate.id,
                    format_args!("{NDI_FPS} of sender {number}"),
                );
                if frame_rate.changed() {
                    chosen = Some(SharingEdit::NdiFps(id, rate));
                }
            });
        });
    }
    chosen
}

/// The VR page (M-08): the headset's state, what it is sent, and where the
/// picture hangs. Every choice applies at once and is saved; a command-line
/// flag holds its own for one run and the row says so.
fn vr(ui: &mut Ui, theme: &Palette, state: &VrUi, actions: &mut Vec<Action>) {
    let live = &state.live;
    let colour = |tone| match tone {
        Tone::Good => (Icon::Check, theme.success),
        Tone::Warn => (Icon::Warning, theme.warning),
        Tone::Muted => (Icon::Info, theme.text_muted),
    };
    let headset = headset_words(state);
    let loader = loader_words(state);
    let sending = showing_words(state);
    form::group(ui, theme, "Headset", |group| {
        let mut row = Row::new(VR_HEADSET).description(&headset.text);
        if let Some((tone, word)) = headset.chip {
            let (icon, rgb) = colour(tone);
            row = row.status(icon, word, rgb);
        }
        group.row(row, |ui| {
            if state.can_retry()
                && widgets::button(ui, theme, Some(Icon::Refresh), "Try again").clicked()
            {
                actions.push(Action::RetryVr);
            }
        });
        let mut row = Row::new(VR_LOADER).description(&loader.text);
        if let Some((tone, word)) = loader.chip {
            let (icon, rgb) = colour(tone);
            row = row.status(icon, word, rgb);
        }
        group.row(row, |_| {});
        if let Some(text) = &sending {
            group.row(Row::new(VR_SENDING).description(text), |_| {});
        }
    });
    form::group(ui, theme, "Show in the headset", |group| {
        let mut edit: Option<VrEdit> = None;
        let held = held_words(state.held.mode, "--vr");
        let mut row = Row::new(VR_OUTPUT)
            .description(
                "What the headset shows. Screen, Dome and Sphere hang the output's picture on \
                 that surface. Immersive draws a scene written for VR once per eye, around you; \
                 any other scene shows on the screen. Changes apply at once.",
            )
            .enabled(state.built);
        if let Some(text) = &held {
            row = row.note(text, theme.warning);
        }
        group.row(row, |ui| {
            let options: Vec<(VrChoice, &str)> = VrChoice::ALL
                .into_iter()
                .map(|choice| (choice, choice_label(choice)))
                .collect();
            let mut mode = live.mode;
            let width = ui.available_width().min(SELECT_WIDTH);
            if widgets::select(ui, "vr-mode", VR_OUTPUT, &mut mode, &options, width).changed() {
                edit = Some(VrEdit::Mode(mode));
            }
        });
        let shape = live
            .mode
            .mode()
            .map_or(strobe_gfx::vr::Shape::Screen, strobe_gfx::vr::Mode::shape);
        let base = strobe_gfx::vr::Placement::of(shape);
        let placement = live.placement();
        if live.mode == VrChoice::Immersive {
            let mut scale = live.scale;
            let note = held_words(state.held.scale, "--vr-scale");
            let mut row = Row::new(VR_EYES).description(
                "How large each eye's picture is, against what SteamVR recommends. Lower is \
                 lighter on the GPU and steadier; higher is sharper.",
            );
            if let Some(text) = &note {
                row = row.note(text, theme.warning);
            }
            group.row(row, |ui| {
                if form::slider(
                    ui,
                    theme,
                    VR_EYES,
                    &mut scale,
                    VrPref::SCALE,
                    VrPref::SCALE_DEFAULT,
                    ("x", 2),
                )
                .changed()
                {
                    edit = Some(VrEdit::Scale(scale));
                }
            });
        }
        if live.mode != VrChoice::Off {
            let distance_note = held_words(state.held.distance, "--vr-distance");
            let mut value = placement.distance;
            let mut row = Row::new(VR_DISTANCE).description(match shape {
                strobe_gfx::vr::Shape::Screen => "How far away the screen hangs, in metres.",
                strobe_gfx::vr::Shape::Dome | strobe_gfx::vr::Shape::Sphere => {
                    "The radius of the dome or sphere round you, in metres."
                }
            });
            if let Some(text) = &distance_note {
                row = row.note(text, theme.warning);
            }
            group.row(row, |ui| {
                if form::slider(
                    ui,
                    theme,
                    VR_DISTANCE,
                    &mut value,
                    VrPref::DISTANCE,
                    base.distance,
                    (" m", 1),
                )
                .changed()
                {
                    edit = Some(VrEdit::Distance(follow(value, base.distance)));
                }
            });
        }
        if matches!(shape, strobe_gfx::vr::Shape::Screen) && live.mode != VrChoice::Off {
            let arc_note = held_words(state.held.arc, "--vr-arc");
            let mut value = placement.arc_degrees;
            let mut row = Row::new(VR_ARC).description(
                "How much of the circle round you the screen covers, in degrees. 90 is about a \
                 6 m wide 16:9 screen at 4 m.",
            );
            if let Some(text) = &arc_note {
                row = row.note(text, theme.warning);
            }
            group.row(row, |ui| {
                if form::slider(
                    ui,
                    theme,
                    VR_ARC,
                    &mut value,
                    VrPref::ARC,
                    base.arc_degrees,
                    ("°", 0),
                )
                .changed()
                {
                    edit = Some(VrEdit::Arc(follow(value, base.arc_degrees)));
                }
            });
            let lift_note = held_words(state.held.lift, "--vr-lift");
            let mut value = placement.lift;
            let mut row = Row::new(VR_LIFT)
                .description("The screen's centre above eye level, in metres; below is negative.");
            if let Some(text) = &lift_note {
                row = row.note(text, theme.warning);
            }
            group.row(row, |ui| {
                if form::slider(
                    ui,
                    theme,
                    VR_LIFT,
                    &mut value,
                    VrPref::LIFT,
                    base.lift,
                    (" m", 1),
                )
                .changed()
                {
                    edit = Some(VrEdit::Lift(follow(value, base.lift)));
                }
            });
        }
        if matches!(shape, strobe_gfx::vr::Shape::Dome) && live.mode != VrChoice::Off {
            let tilt_note = held_words(state.held.tilt, "--vr-tilt");
            let mut value = placement.tilt_degrees;
            let mut row = Row::new(VR_TILT).description(
                "How far the dome's top leans towards the front, in degrees, like a tilted \
                 planetarium.",
            );
            if let Some(text) = &tilt_note {
                row = row.note(text, theme.warning);
            }
            group.row(row, |ui| {
                if form::slider(
                    ui,
                    theme,
                    VR_TILT,
                    &mut value,
                    VrPref::TILT,
                    base.tilt_degrees,
                    ("°", 0),
                )
                .changed()
                {
                    edit = Some(VrEdit::Tilt(follow(value, base.tilt_degrees)));
                }
            });
        }
        if let Some(edit) = edit {
            actions.push(Action::SetVr(edit));
        }
    });
}

/// How a VR choice reads in the dropdown.
const fn choice_label(choice: VrChoice) -> &'static str {
    match choice {
        VrChoice::Off => "Off",
        VrChoice::Screen => "Screen",
        VrChoice::Dome => "Dome",
        VrChoice::Sphere => "Sphere",
        VrChoice::Immersive => "Immersive scene",
    }
}

/// A slider's value as the choice to save: the surface's own default when
/// it is where the default sits, so that follows the surface if it changes.
fn follow(value: f32, default: f32) -> Option<f32> {
    ((value - default).abs() > 1e-3).then_some(value)
}

/// Whether a typed name is a new one worth applying: not blank, not the same.
fn commit(draft: &str, current: &str) -> bool {
    let draft = draft.trim();
    !draft.is_empty() && draft != current
}

/// How an NDI rate cap reads.
fn rate_label(rate: u32) -> String {
    if rate == 0 {
        "Every frame".to_string()
    } else {
        format!("{rate} fps")
    }
}

/// How a shared size reads.
fn size_label(size: Option<[u32; 2]>) -> String {
    match size {
        None => "The picture's own".to_string(),
        Some([w, h]) => format!("{w} x {h}"),
    }
}

/// The prerender switch (D542): applied by the app at once and saved, with
/// the app's line saying how far it has got.
fn prerender(
    group: &mut form::Group<'_>,
    theme: &Palette,
    state: &super::state::PrerenderState,
    actions: &mut Vec<Action>,
) {
    let mut on = state.enabled;
    let row = Row::new(PRERENDER).description(
        "Compile and draw every library scene once, at launch and when the library is listed \
         again, so a scene's first load does not stall the output. Each scene kept ready costs \
         a few MB of memory. Paused while a playlist is loaded.",
    );
    let row = if state.note.is_empty() {
        row
    } else {
        row.note(&state.note, theme.text_muted)
    };
    if group.toggle(row, &mut on).changed() {
        actions.push(Action::SetPrerender(on));
    }
}

/// The output-monitor combo box.
pub fn monitor_picker(ui: &mut Ui, model: &Model<'_>, actions: &mut Vec<Action>) {
    if model.monitors.is_empty() {
        ui.label("No monitors reported");
        return;
    }
    let options: Vec<(usize, &str)> = model
        .monitors
        .iter()
        .enumerate()
        .map(|(index, label)| (index, label.as_str()))
        .collect();
    // No monitor chosen yet says so; picking one moves the output there.
    let mut chosen = model.output_monitor.unwrap_or(usize::MAX);
    let width = ui.available_width().min(SELECT_WIDTH);
    if widgets::select_with_placeholder(
        ui,
        "output-monitor",
        "Output monitor",
        &mut chosen,
        &options,
        width,
        "Not chosen",
    )
    .changed()
    {
        actions.push(Action::MoveToMonitor(chosen));
    }
}

fn appearance(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    form::group(ui, theme, "Look", |group| {
        let problems: Vec<String> = model
            .ui
            .catalog()
            .problems()
            .iter()
            .map(|(source, reason)| format!("Theme file {source} not used: {reason}"))
            .collect();
        let problems = problems.join(" ");
        let mut row = Row::new(THEME).description("Colours for this window, light or dark.");
        if !problems.is_empty() {
            row = row.note(&problems, theme.warning);
        }
        let mut chosen = None;
        group.row(row, |ui| {
            let labels: Vec<String> = model
                .ui
                .catalog()
                .themes()
                .iter()
                .map(|palette| {
                    format!(
                        "{}{}",
                        palette.name,
                        match palette.mode {
                            crate::palette::Mode::Dark => "",
                            crate::palette::Mode::Light => " (light)",
                        }
                    )
                })
                .collect();
            let options: Vec<(String, &str)> = model
                .ui
                .catalog()
                .themes()
                .iter()
                .map(|palette| palette.id.clone())
                .zip(labels.iter().map(String::as_str))
                .collect();
            let mut id = model.ui.theme_id().to_owned();
            let width = ui.available_width().min(SELECT_WIDTH);
            if widgets::select(ui, "theme", THEME, &mut id, &options, width).changed() {
                chosen = Some(id);
            }
        });
        if let Some(id) = chosen {
            model.ui.set_theme(&id);
        }
        let current = model.ui.density();
        let mut picked = None;
        let mut size = None;
        group.row(
            Row::new(DENSITY).description(
                "Compact fits more on a small screen with several panes open: smaller text and \
                 tighter rows.",
            ),
            |ui| {
                let options: Vec<(theme::Density, &str)> = theme::Density::ALL
                    .into_iter()
                    .map(|density| (density, density.label()))
                    .collect();
                let mut density = current;
                let width = ui.available_width().min(SELECT_WIDTH);
                if widgets::select(ui, "density", DENSITY, &mut density, &options, width).changed()
                {
                    picked = Some(density);
                }
            },
        );
        if let Some(density) = picked {
            model.ui.set_density(density);
        }
        group.row(
            Row::new(INTERFACE_SIZE).description(
                "How large the whole control window is drawn, 80 to 150%. Ctrl+= and Ctrl+- \
                 step it; the output is never affected.",
            ),
            |ui| {
                let mut percent = model.ui.interface_size() as f32;
                let slider = form::slider(
                    ui,
                    theme,
                    INTERFACE_SIZE,
                    &mut percent,
                    crate::prefs::MIN_INTERFACE_SIZE as f32
                        ..=crate::prefs::MAX_INTERFACE_SIZE as f32,
                    crate::prefs::DEFAULT_INTERFACE_SIZE as f32,
                    ("%", 0),
                );
                if slider.changed() {
                    size = Some(percent.round() as u32);
                }
            },
        );
        if let Some(percent) = size {
            model.ui.set_interface_size(percent);
        }
        let mut reduced = model.ui.reduced_motion();
        if group
            .toggle(
                Row::new(REDUCE_MOTION).description(if model.ui.reduced_motion_follows_system() {
                    "No transitions and no overshoot. Follows the system's animation setting \
                     until changed here."
                } else {
                    "No transitions and no overshoot."
                }),
                &mut reduced,
            )
            .changed()
        {
            model.ui.set_reduced_motion(reduced);
        }
        let mut custom = model.ui.custom_title_bar;
        if group
            .toggle(
                Row::new(TITLE_BAR).description(
                    "Strobe's own title bar, with the health readouts in it. Turn it off to use \
                     the system's if dragging or snapping misbehaves on this machine.",
                ),
                &mut custom,
            )
            .changed()
        {
            actions.push(Action::SetCustomTitleBar(custom));
        }
    });
}

/// Loading a scene by hand while a playlist is loaded (U-16, D968): one
/// switch, applied and saved at once.
fn hand_load(ui: &mut Ui, theme: &Palette, state: &mut super::state::UiState) {
    form::group(ui, theme, "Loading scenes", |group| {
        group.toggle(
            Row::new(HAND_LOAD).description(
                "A click on a scene card, a fav slot or the palette's Load asks once while a \
                 playlist is loaded, with Preview as the way out. Off, it loads at once and the \
                 playlist unloads. MIDI, OSC, the phone remote and cues never ask.",
            ),
            &mut state.hand_load_asks,
        );
    });
}

/// Synesthesia's own scenes in the library (D271): one switch, applied by
/// the app at once and saved, and the app's line saying what is listed or
/// why nothing is.
fn synesthesia(
    ui: &mut Ui,
    theme: &Palette,
    state: &super::state::SynesthesiaState,
    actions: &mut Vec<Action>,
) {
    form::group(ui, theme, "Synesthesia", |group| {
        let mut show = state.show;
        let row = Row::new(SHOW_SYNESTHESIA)
            .description(
                "Where Synesthesia is installed, list its scenes after your library's, \
                 read-only. Strobe only reads your install; copy a scene to your library to \
                 change it.",
            )
            .note(&state.note, theme.text_muted);
        if group.toggle(row, &mut show).changed() {
            actions.push(Action::SetShowSynesthesia(show));
        }
    });
}

/// The library's other scene folders (D538): one row per folder with the
/// app's line saying what it lists, and Remove; then a path, Browse and
/// Add. Nothing here touches the disk or the list: the app checks a folder
/// when the action arrives, and lists the library again.
fn scene_folders(
    ui: &mut Ui,
    theme: &Palette,
    state: &mut super::state::SceneFoldersState,
    picking: bool,
    actions: &mut Vec<Action>,
) {
    form::group(ui, theme, "Scene folders", |group| {
        let mut remove = None;
        for (index, folder) in state.folders.iter().enumerate() {
            let status = state.status.get(index).map_or("", String::as_str);
            group.row(Row::new(folder).description(status), |ui| {
                if widgets::button(ui, theme, None, "Remove")
                    .on_hover_text("Stop listing this folder; its scenes stay where they are")
                    .clicked()
                {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            actions.push(Action::RemoveSceneFolder(index));
        }
        let ready = !state.draft.trim().is_empty();
        let row = Row::new(ADD_FOLDER).description(
            "Its scenes are listed after your library folder's, where they are: nothing is \
             copied, and editing one changes it there.",
        );
        let row = if state.refusal.is_empty() {
            row
        } else {
            row.note(&state.refusal, theme.danger)
        };
        group.wide_row(row, |ui| {
            let add = ui
                .add_enabled_ui(ready, |ui| {
                    widgets::button(ui, theme, None, "Add")
                        .on_hover_text("List this folder's scenes now, and from the next launch")
                })
                .inner;
            if widgets::browse_button(ui, theme, picking) {
                actions.push(Action::Browse(crate::picker::Purpose::SceneFolder));
            }
            let width = ui.available_size_before_wrap().x;
            let field = form::field(
                ui,
                theme,
                "Folder path",
                &mut state.draft,
                "Folder path",
                width,
            );
            let entered =
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if ready && (add.clicked() || entered) {
                actions.push(Action::AddSceneFolder(state.draft.trim().to_string()));
            }
        });
    });
}

/// The watched drop folder (D712): a switch with the app's line, then the
/// folder with Browse and Apply. Off by default. The pane only asks
/// (`Action::SetDropFolder`); the app checks the folder, starts or stops
/// the watch, and saves what it accepted.
fn drop_folder(
    ui: &mut Ui,
    theme: &Palette,
    state: &mut super::state::DropFolderState,
    picking: bool,
    actions: &mut Vec<Action>,
) {
    form::group(ui, theme, "Drop folder", |group| {
        let mut enabled = state.enabled;
        let note_colour = if state.refused {
            theme.danger
        } else {
            theme.text_muted
        };
        let row = Row::new(DROP_FOLDER).description(
            "A Shadertoy export saved here is imported, and a scene folder put here is listed, \
             once each, without playing. What is there when watching starts is left alone.",
        );
        let row = if state.note.is_empty() {
            row
        } else {
            row.note(&state.note, note_colour)
        };
        if group.toggle(row, &mut enabled).changed() {
            let folder = if state.draft.trim().is_empty() {
                state.folder.clone()
            } else {
                state.draft.trim().to_string()
            };
            actions.push(Action::SetDropFolder { folder, enabled });
        }
        let ready = !state.draft.trim().is_empty();
        group.wide_row(
            Row::new(DROP_FOLDER_PATH)
                .description("Where exports and scenes arrive, such as Downloads."),
            |ui| {
                let apply = ui
                    .add_enabled_ui(ready, |ui| {
                        widgets::button(ui, theme, None, "Apply")
                            .on_hover_text("Watch this folder now, and from the next launch")
                    })
                    .inner;
                if widgets::browse_button(ui, theme, picking) {
                    actions.push(Action::Browse(crate::picker::Purpose::DropFolder));
                }
                let width = ui.available_size_before_wrap().x;
                let field = form::field(
                    ui,
                    theme,
                    "Drop folder",
                    &mut state.draft,
                    "D:\\Downloads",
                    width,
                );
                let entered =
                    field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if ready && (apply.clicked() || entered) {
                    actions.push(Action::SetDropFolder {
                        folder: state.draft.trim().to_string(),
                        enabled: true,
                    });
                }
            },
        );
    });
}

/// Named layouts: save the panes as they are, apply or delete one (D215).
fn layouts(ui: &mut Ui, theme: &Palette, state: &mut super::state::UiState) {
    form::group(ui, theme, "Layouts", |group| {
        let name = state.layout_name.trim().to_string();
        let replacing = state.layouts.contains_key(&name);
        let mut save = false;
        group.row(
            Row::new(SAVE_LAYOUT)
                .description("The open panes, their order and widths, under a name."),
            |ui| {
                let label = if replacing { "Replace" } else { "Save" };
                save = ui
                    .add_enabled_ui(!name.is_empty(), |ui| {
                        widgets::button(ui, theme, None, label).on_hover_text(if replacing {
                            "Replace this layout with the panes as they are now"
                        } else {
                            "Save the open panes, their order and widths under this name"
                        })
                    })
                    .inner
                    .clicked();
                let width = ui.available_size_before_wrap().x;
                form::field(
                    ui,
                    theme,
                    "Layout name",
                    &mut state.layout_name,
                    "Prep, Show, Debug...",
                    width,
                );
            },
        );
        if save && state.save_layout(&name) {
            state.layout_name.clear();
        }
        let names: Vec<String> = state.layouts.keys().cloned().collect();
        let mut apply = None;
        let mut delete = None;
        for name in &names {
            group.row(
                Row::new(name).description("Opens these panes, in this order, at these widths."),
                |ui| {
                    if widgets::button(ui, theme, None, "Delete").clicked() {
                        delete = Some(name.clone());
                    }
                    if widgets::button(ui, theme, None, "Apply").clicked() {
                        apply = Some(name.clone());
                    }
                },
            );
        }
        if let Some(name) = apply {
            state.apply_layout(&name);
        }
        if let Some(name) = delete {
            state.delete_layout(&name);
        }
    });
}

fn keyboard(
    ui: &mut Ui,
    theme: &Palette,
    bindings: &Bindings,
    editor: &mut HotkeyEditor,
    actions: &mut Vec<Action>,
) {
    if let Some(command) = editor.capturing {
        match keys::captured(ui.ctx()) {
            keys::Capture::Chord(chord) => {
                editor.capturing = None;
                actions.push(Action::SetHotkey {
                    command,
                    chord: Some(chord),
                    steal: false,
                });
            }
            keys::Capture::Waiting => {}
            keys::Capture::Cancel => editor.capturing = None,
        }
    }
    form::group(ui, theme, SHORTCUTS_GROUP, |group| {
        for command in CommandId::ALL {
            let capturing = editor.capturing == Some(command);
            let custom = bindings.chord(command) != command.chord();
            let clash = editor
                .clash
                .filter(|(wanted, _, _)| *wanted == command)
                .map(|(_, chord, holder)| {
                    (
                        format!("{} is {}.", chord.label(), holder.name()),
                        chord,
                        holder,
                    )
                });
            let typing_note = command
                .typing_chord()
                .map(|typing| format!("{} also works while typing.", typing.label()));
            let mut row = Row::new(command.name());
            if custom {
                row = row.description("Changed from the default.");
            } else if let Some(note) = &typing_note {
                row = row.description(note);
            }
            if let Some((text, _, _)) = &clash {
                row = row.note(text, theme.warning);
            }
            group.row(row, |ui| {
                // The control column, whose left edge the key chip's slot
                // starts at: every chip starts at the same x.
                let column = ui.max_rect();
                let label = if capturing {
                    "press a key".to_owned()
                } else {
                    bindings
                        .chord(command)
                        .map_or_else(|| "none".to_owned(), Chord::label)
                };
                let colour = if capturing {
                    theme.warning
                } else if custom {
                    theme.info
                } else {
                    theme.accent
                };
                if capturing {
                    if widgets::button(ui, theme, None, "Cancel").clicked() {
                        editor.capturing = None;
                    }
                } else {
                    if widgets::button(ui, theme, None, "Change")
                        .on_hover_text("Then press the new key; Esc cancels")
                        .clicked()
                    {
                        editor.capturing = Some(command);
                        editor.clash = None;
                    }
                    if bindings.chord(command).is_some()
                        && widgets::button(ui, theme, None, "Clear")
                            .on_hover_text("No shortcut for this command")
                            .clicked()
                    {
                        actions.push(Action::SetHotkey {
                            command,
                            chord: None,
                            steal: false,
                        });
                    }
                    if custom
                        && widgets::button(ui, theme, Some(Icon::Reset), "Reset")
                            .on_hover_text(command.chord().map_or_else(
                                || "Back to no shortcut".to_owned(),
                                |c| format!("Back to {}", c.label()),
                            ))
                            .clicked()
                    {
                        actions.push(Action::ResetHotkey(command));
                    }
                }
                // The chip sits in the column's left end while the buttons leave
                // it that room, and takes the next line where they do not
                // (U-05: at 1280 px wide it was drawn over Change; D1154).
                if ui.available_size_before_wrap().x < KEY_SLOT {
                    widgets::keycap(ui, theme, &label, colour);
                } else {
                    // Centred on the buttons beside it, whatever their number.
                    let slot = Rect::from_center_size(
                        egui::pos2(column.left() + KEY_SLOT / 2.0, ui.min_rect().center().y),
                        Vec2::new(KEY_SLOT, widgets::BUTTON_HEIGHT),
                    );
                    ui.scope_builder(
                        UiBuilder::new()
                            .max_rect(slot)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        |ui| {
                            widgets::keycap(ui, theme, &label, colour);
                        },
                    );
                }
            });
            if let Some((_, chord, holder)) = clash {
                let mut done = false;
                group.block(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        if widgets::primary_button(ui, theme, "Move it here").clicked() {
                            actions.push(Action::SetHotkey {
                                command,
                                chord: Some(chord),
                                steal: true,
                            });
                            done = true;
                        }
                        ui.label(
                            egui::RichText::new(format!("{} will have no shortcut", holder.name()))
                                .font(theme::description_font())
                                .color(theme::rgb(theme.text_muted)),
                        );
                        if widgets::button(ui, theme, None, "Keep it there").clicked() {
                            done = true;
                        }
                    });
                });
                if done {
                    editor.clash = None;
                }
            }
        }
    });
    ui.add_space(SPACE_SM);
    ui.label(
        egui::RichText::new("Changes apply at once and are saved to show-control.json.")
            .font(theme::description_font())
            .color(theme::rgb(theme.text_faint)),
    );
}

/// The build line, made once: it does not change while the app runs.
fn build() -> &'static str {
    static BUILD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BUILD.get_or_init(strobe_diag::buildinfo::summary)
}

fn about(ui: &mut Ui, theme: &Palette, gl_summary: &str) {
    form::group(ui, theme, "Strobe", |group| {
        group.row(Row::new(VERSION).description(build()), |_| {});
        group.row(Row::new(GRAPHICS).description(gl_summary), |_| {});
        super::credits::project(group, theme);
        group.row(
            Row::new(NDI_ABOUT).description(strobe_output::ndi::TRADEMARK),
            |ui| {
                super::credits::link(ui, theme, "ndi.video", "https://ndi.video");
            },
        );
    });
    super::credits::show(ui, theme);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use anyhow::Result;
    use egui::{Pos2, Vec2};

    /// Every row search can find by its index entry, as (page, title): the
    /// shell's tests check each one is drawn on its page.
    pub(in crate::ui) fn indexed() -> impl Iterator<Item = Hit> {
        INDEX.iter().map(|entry| (entry.page, entry.title))
    }

    /// Whether searching for `text` offers a row of `page`.
    pub(in crate::ui) fn finds(text: &str, page: SettingsPage) -> bool {
        search(text).any(|(on, _)| on == page)
    }

    /// One pass of the scene-folders group; returns where each text was
    /// drawn.
    fn draw(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        folders: &mut super::super::state::SceneFoldersState,
        actions: &mut Vec<Action>,
    ) -> Vec<(String, egui::Rect)> {
        let theme = crate::palette::fallback().clone();
        let pass = crate::ui::testing::run(
            ctx,
            crate::ui::testing::input(Vec2::new(640.0, 480.0), events),
            |ui| scene_folders(ui, &theme, folders, false, actions),
        );
        texts(&pass)
    }

    fn texts(pass: &crate::ui::testing::Pass) -> Vec<(String, egui::Rect)> {
        pass.shapes
            .iter()
            .filter_map(|clipped| {
                let egui::Shape::Text(text) = &clipped.shape else {
                    return None;
                };
                Some((
                    text.galley.text().to_string(),
                    clipped.shape.visual_bounding_rect(),
                ))
            })
            .collect()
    }

    fn click(
        ctx: &egui::Context,
        at: Pos2,
        folders: &mut super::super::state::SceneFoldersState,
        actions: &mut Vec<Action>,
    ) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = draw(
            ctx,
            vec![egui::Event::PointerMoved(at), button(true)],
            folders,
            actions,
        );
        let _ = draw(ctx, vec![button(false)], folders, actions);
    }

    fn find(drawn: &[(String, egui::Rect)], text: &str) -> Result<Pos2> {
        drawn
            .iter()
            .find(|(drawn, _)| drawn == text)
            .map(|(_, rect)| rect.center())
            .ok_or_else(|| anyhow::anyhow!("no {text:?} in {drawn:?}"))
    }

    #[test]
    fn add_and_remove_ask_the_app_and_change_nothing_themselves() -> Result<()> {
        let ctx = egui::Context::default();
        let mut folders = super::super::state::SceneFoldersState {
            folders: vec!["user-scenes".to_string()],
            status: vec!["3 scenes".to_string()],
            draft: "  D:/VJ/friends ".to_string(),
            refusal: String::new(),
        };
        let mut actions = Vec::new();
        let drawn = draw(&ctx, Vec::new(), &mut folders, &mut actions);
        assert!(
            find(&drawn, "user-scenes").is_ok() && find(&drawn, "3 scenes").is_ok(),
            "each folder is drawn with the app's line: {drawn:?}"
        );
        click(&ctx, find(&drawn, "Add")?, &mut folders, &mut actions);
        assert_eq!(
            actions,
            vec![Action::AddSceneFolder("D:/VJ/friends".to_string())],
            "Add asks to add the typed folder, trimmed"
        );
        assert_eq!(
            folders.folders,
            ["user-scenes"],
            "the pane changes nothing itself: the app checks and saves"
        );
        actions.clear();
        let drawn = draw(&ctx, Vec::new(), &mut folders, &mut actions);
        click(&ctx, find(&drawn, "Remove")?, &mut folders, &mut actions);
        assert_eq!(
            actions,
            vec![Action::RemoveSceneFolder(0)],
            "Remove asks to stop listing that folder"
        );
        assert_eq!(
            folders.folders,
            ["user-scenes"],
            "and changes nothing itself"
        );
        Ok(())
    }

    #[test]
    fn every_shortcuts_key_chip_starts_at_the_same_x() -> Result<()> {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        let bindings = Bindings::default();
        let mut editor = HotkeyEditor::default();
        let mut actions = Vec::new();
        let pass = crate::ui::testing::run(
            &ctx,
            crate::ui::testing::input(Vec2::new(900.0, 4000.0), Vec::new()),
            |ui| keyboard(ui, &theme, &bindings, &mut editor, &mut actions),
        );
        let labels: Vec<String> = CommandId::ALL
            .into_iter()
            .map(|command| {
                bindings
                    .chord(command)
                    .map_or_else(|| "none".to_owned(), Chord::label)
            })
            .collect();
        // The chips are the texts after the row titles, in the control column.
        let chips: Vec<f32> = texts(&pass)
            .into_iter()
            .filter(|(text, rect)| rect.left() > 300.0 && labels.contains(text))
            .map(|(_, rect)| rect.left())
            .collect();
        assert!(chips.len() > 4, "the chips are drawn: {chips:?}");
        let first = chips.first().copied().unwrap_or(0.0);
        assert!(
            chips.iter().all(|x| (x - first).abs() <= 1.5),
            "every chip starts at one x: {chips:?}"
        );
        Ok(())
    }

    #[test]
    fn the_drop_folder_asks_the_app_and_changes_nothing_itself() -> Result<()> {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        let mut state = super::super::state::DropFolderState {
            draft: " D:/Downloads ".to_string(),
            note: "Not watching.".to_string(),
            ..super::super::state::DropFolderState::default()
        };
        let mut actions = Vec::new();
        let pass = |events: Vec<egui::Event>,
                    state: &mut super::super::state::DropFolderState,
                    actions: &mut Vec<Action>| {
            let pass = crate::ui::testing::run(
                &ctx,
                crate::ui::testing::input(Vec2::new(640.0, 480.0), events),
                |ui| drop_folder(ui, &theme, state, false, actions),
            );
            texts(&pass)
        };
        let drawn = pass(Vec::new(), &mut state, &mut actions);
        assert!(
            find(&drawn, DROP_FOLDER).is_ok() && find(&drawn, "Not watching.").is_ok(),
            "the switch is drawn with the app's line: {drawn:?}"
        );
        let at = find(&drawn, "Apply")?;
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        pass(
            vec![egui::Event::PointerMoved(at), button(true)],
            &mut state,
            &mut actions,
        );
        pass(vec![button(false)], &mut state, &mut actions);
        assert_eq!(
            actions,
            vec![Action::SetDropFolder {
                folder: "D:/Downloads".to_string(),
                enabled: true
            }],
            "Apply asks to watch the typed folder, trimmed"
        );
        assert!(
            !state.enabled && state.folder.is_empty(),
            "the pane changes nothing itself: the app checks and saves"
        );
        Ok(())
    }

    #[test]
    fn the_synesthesia_switch_asks_the_app_and_changes_nothing_itself() -> Result<()> {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        let state = super::super::state::SynesthesiaState {
            show: true,
            note: "88 scenes from C:\\Program Files (x86)\\Synesthesia".to_string(),
        };
        let mut actions = Vec::new();
        let pass = |events: Vec<egui::Event>, actions: &mut Vec<Action>| {
            crate::ui::testing::run(
                &ctx,
                crate::ui::testing::input(Vec2::new(640.0, 480.0), events),
                |ui| synesthesia(ui, &theme, &state, actions),
            )
        };
        let drawn = texts(&pass(Vec::new(), &mut actions));
        let at = find(&drawn, SHOW_SYNESTHESIA)?;
        assert!(
            drawn.iter().any(|(text, _)| text.starts_with("88 scenes")),
            "the app's line shows: {drawn:?}"
        );
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = pass(
            vec![egui::Event::PointerMoved(at), button(true)],
            &mut actions,
        );
        let _ = pass(vec![button(false)], &mut actions);
        assert_eq!(
            actions,
            vec![Action::SetShowSynesthesia(false)],
            "unticking asks the app to stop listing them"
        );
        assert!(state.show, "the pane changes nothing itself");
        Ok(())
    }

    /// One pass of the VR page; returns where each text was drawn.
    fn draw_vr(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        state: &VrUi,
        actions: &mut Vec<Action>,
    ) -> Vec<(String, egui::Rect)> {
        let theme = crate::palette::fallback().clone();
        let pass = crate::ui::testing::run(
            ctx,
            crate::ui::testing::input(Vec2::new(900.0, 700.0), events),
            |ui| vr(ui, &theme, state, actions),
        );
        texts(&pass)
    }

    fn built(mode: VrChoice) -> VrUi {
        let mut state = VrUi::from_saved(VrPref::default(), true);
        state.live.mode = mode;
        state
    }

    #[test]
    fn the_vr_page_shows_only_the_rows_the_mode_uses() {
        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let has = |drawn: &[(String, egui::Rect)], title: &str| {
            drawn.iter().any(|(text, _)| text == title)
        };
        let off = draw_vr(&ctx, Vec::new(), &built(VrChoice::Off), &mut actions);
        assert!(
            has(&off, VR_HEADSET) && has(&off, VR_LOADER) && has(&off, VR_OUTPUT),
            "the three rows search finds are always there: {off:?}"
        );
        assert!(
            !has(&off, VR_DISTANCE) && !has(&off, VR_EYES),
            "nothing to place while off: {off:?}"
        );
        let screen = draw_vr(&ctx, Vec::new(), &built(VrChoice::Screen), &mut actions);
        assert!(
            has(&screen, VR_DISTANCE) && has(&screen, VR_ARC) && has(&screen, VR_LIFT),
            "a screen has a distance, a width and a height: {screen:?}"
        );
        assert!(
            !has(&screen, VR_TILT) && !has(&screen, VR_EYES),
            "but no tilt or eye size: {screen:?}"
        );
        let dome = draw_vr(&ctx, Vec::new(), &built(VrChoice::Dome), &mut actions);
        assert!(
            has(&dome, VR_TILT) && !has(&dome, VR_ARC),
            "a dome leans and has no width: {dome:?}"
        );
        let immersive = draw_vr(&ctx, Vec::new(), &built(VrChoice::Immersive), &mut actions);
        assert!(
            has(&immersive, VR_EYES) && has(&immersive, VR_ARC),
            "immersive has the eye size, and its screen for the scenes that fall back: \
             {immersive:?}"
        );
        assert!(actions.is_empty(), "drawing asks for nothing: {actions:?}");
    }

    #[test]
    fn the_vr_page_says_what_is_missing_and_offers_try_again_only_when_it_helps() -> Result<()> {
        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let mut state = built(VrChoice::Screen);
        state.set_loader(crate::vr_settings::Loader::Missing(
            "could not load the OpenXR loader (not found). Put Khronos's openxr_loader.dll \
             beside strobe.exe"
                .to_string(),
        ));
        state.status.state = crate::vr_settings::VrState::Waiting {
            error: "could not load the OpenXR loader (not found).".to_string(),
            failures: 1,
        };
        let drawn = draw_vr(&ctx, Vec::new(), &state, &mut actions);
        assert!(
            drawn
                .iter()
                .any(|(text, _)| text.contains("openxr_loader.dll")),
            "the loader row names the file: {drawn:?}"
        );
        assert!(
            drawn.iter().any(|(text, _)| text == "Try again"),
            "a failed try can be tried again: {drawn:?}"
        );
        let at = find(&drawn, "Try again")?;
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = draw_vr(
            &ctx,
            vec![egui::Event::PointerMoved(at), button(true)],
            &state,
            &mut actions,
        );
        let _ = draw_vr(&ctx, vec![button(false)], &state, &mut actions);
        assert_eq!(actions, vec![Action::RetryVr], "the button asks the app");
        let ok = built(VrChoice::Off);
        let drawn = draw_vr(&ctx, Vec::new(), &ok, &mut Vec::new());
        assert!(
            !drawn.iter().any(|(text, _)| text == "Try again"),
            "nothing to try again while off: {drawn:?}"
        );
        Ok(())
    }

    #[test]
    fn a_build_without_vr_has_no_vr_page_and_search_finds_none() {
        assert!(
            SettingsPage::listed_with(true).eq(SettingsPage::ALL),
            "a VR build has every page"
        );
        assert!(
            SettingsPage::listed_with(false).all(|page| page != SettingsPage::Vr),
            "no page of dead controls"
        );
        assert_eq!(
            SettingsPage::listed_with(false).count(),
            SettingsPage::ALL.len() - 1,
            "and only that one goes"
        );
        for query in ["vr", "headset", "openxr", "dome"] {
            assert!(
                search_with(query, false).all(|(page, _)| page != SettingsPage::Vr),
                "{query:?} leads to no missing page"
            );
            assert!(
                search_with(query, true).any(|(page, _)| page == SettingsPage::Vr),
                "{query:?} finds it in a VR build"
            );
        }
    }

    #[test]
    fn a_flag_that_holds_a_choice_is_named_on_its_row() {
        let ctx = egui::Context::default();
        let mut state = built(VrChoice::Immersive);
        state.held.mode = true;
        state.held.scale = true;
        let drawn = draw_vr(&ctx, Vec::new(), &state, &mut Vec::new());
        for flag in ["Held by --vr for", "Held by --vr-scale for"] {
            assert!(
                drawn.iter().any(|(text, _)| text.contains(flag)),
                "{flag} is named: {drawn:?}"
            );
        }
    }

    #[test]
    fn search_finds_rows_by_title_by_word_and_by_command() {
        let hits = |query: &str| search(query).collect::<Vec<_>>();
        assert!(
            hits("reactiv").contains(&(SettingsPage::Audio, audio::REACTIVITY)),
            "a title prefix finds its row: {:?}",
            hits("reactiv")
        );
        assert!(
            hits("display")
                .iter()
                .all(|(page, _)| *page == SettingsPage::Output)
                && !hits("display").is_empty(),
            "a word the title lacks finds the right page: {:?}",
            hits("display")
        );
        assert!(
            hits("projector").iter().all(|(page, _)| {
                matches!(page, SettingsPage::Output | SettingsPage::Projectors)
            }) && hits("projector")
                .contains(&(SettingsPage::Projectors, super::super::projectors::CONTROL)),
            "projector finds the output's rows and projector power: {:?}",
            hits("projector")
        );
        assert!(
            hits("tap tempo")
                .iter()
                .any(|(page, _)| *page == SettingsPage::Shortcuts),
            "a command finds its shortcut row: {:?}",
            hits("tap tempo")
        );
        assert!(hits("zzzz").is_empty(), "nonsense finds nothing");
        assert!(
            hits("LAN").contains(&(SettingsPage::Remote, super::super::lan::REMOTE)),
            "case does not matter: {:?}",
            hits("LAN")
        );
    }

    #[test]
    fn a_page_is_found_by_its_name_in_any_case() {
        assert_eq!(
            SettingsPage::from_key("audio"),
            Some(SettingsPage::Audio),
            "lower case"
        );
        assert_eq!(
            SettingsPage::from_key("Remote"),
            Some(SettingsPage::Remote),
            "as titled"
        );
        assert_eq!(SettingsPage::from_key("nope"), None, "an unknown page");
    }

    #[test]
    fn every_page_has_a_title_icon_and_line() {
        for page in SettingsPage::ALL {
            assert!(!page.title().is_empty(), "{page:?} has a title");
            assert!(!page.lede().is_empty(), "{page:?} has a line under it");
        }
    }
}
