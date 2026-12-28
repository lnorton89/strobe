// ============================================================================
// Module:       strobe_app::prefs
// Description:  The operator's UI preferences (which panes are open and how
//               wide, the browser's query, the theme) as a small TOML file in
//               the data directory, saved off the UI thread and debounced.
//
// Dependencies: serde + toml (the file), strobe-diag (the data directory),
//               crate::workspace (the pane model)
// ============================================================================

//! UI preferences (UI_IMPLEMENTATION_PLAN section 17).
//!
//! Preferences are *workflow state*, kept apart from runtime state and from
//! egui's widget memory: pane visibility and widths, the browser's query and
//! filter, the theme and a couple of window behaviours. They live in
//! `ui.toml` under the data directory (beside the logs), never in a
//! Synesthesia-compatible scene file (UI_DESIGN section 29).
//!
//! ## When it is written
//!
//! Never from the paint path. The UI compares its state with what was last
//! saved once per frame (a few comparisons) and tells a [`Debounce`] whether
//! it changed; when the changes have been quiet for [`QUIET`] (or have gone
//! on for [`LONGEST`], as during a pane drag) the serialised text goes over
//! a channel to a [`Saver`] thread, which writes it to a temporary file and
//! renames it over the real one. A crash cannot leave half a file, and a
//! slow disk cannot stall a frame.
//!
//! ## What a bad file does
//!
//! Nothing worse than costing the values that are wrong: a value that does
//! not fit its field is dropped, named in the log, and takes its default,
//! and the rest of the file is used (D780); only text that is not TOML at
//! all loads the defaults. Either way the file is copied to `ui.toml.bak`
//! (or the next free `.bak.N`) before it is written over, and not written
//! over at all if that fails ([`keep_a_copy`], D352, D750). Every field has
//! a default so an old file keeps working, and keys this build does not
//! know are kept and written back as they were, so going back to an older
//! build and forward again loses nothing (D780). Unknown panes are ignored.

use crate::workspace::{Pane, Panes};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use strobe_audio::Window;
use strobe_audio::response::{Response, RoomNoise};

/// The file's name in the data directory.
pub const FILE: &str = "ui.toml";

/// How long changes must be quiet before they are written.
pub const QUIET: Duration = Duration::from_millis(500);

/// The longest a stream of changes (a pane being dragged) may go unwritten.
pub const LONGEST: Duration = Duration::from_secs(5);

/// The file's format version. 2 (D281): the inspector's width is the side
/// panel's, and 0 means it follows the window; a version-1 width was the
/// old inspector's and is dropped on reading ([`Prefs::from_text`]).
/// 3 (D715): `reduced_motion` is written only once the operator has chosen;
/// a version-2 file always wrote it, so its `false` meant "never touched"
/// and is read as no choice, leaving the system's setting to decide.
const VERSION: u32 = 3;

/// One pane's saved state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanePref {
    /// Whether the pane is open.
    pub open: bool,
    /// Its width in points; 0 for none stored (the side panel then follows
    /// the window, D281).
    pub width: f32,
}

impl Default for PanePref {
    fn default() -> Self {
        Self {
            open: false,
            width: 0.0,
        }
    }
}

/// The scene browser's saved workflow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserPref {
    /// The search text.
    pub query: String,
    /// The health filter, by [`crate::library::HealthFilter::key`].
    pub filter: String,
    /// Favourite scenes, by library name (D211).
    pub favourites: Vec<String>,
    /// The library grid's card size (D282): `small`, `medium` or `large`.
    /// Empty means the default.
    pub cards: String,
    /// What the grid is ordered by (D282), by
    /// [`crate::library::SortKey::key`]. Empty means the scan's order.
    pub sort: String,
    /// Whether the order is reversed (D282).
    pub descending: bool,
}

impl Default for BrowserPref {
    fn default() -> Self {
        Self {
            query: String::new(),
            filter: "all".to_string(),
            favourites: Vec::new(),
            cards: String::new(),
            sort: String::new(),
            descending: false,
        }
    }
}

/// How long the pointer rests on a control before its tooltip shows (D1367).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tooltips {
    /// Never.
    Off,
    /// After a second and a half.
    Slow,
    /// After half a second.
    #[default]
    Normal,
    /// Almost at once.
    Fast,
}

impl Tooltips {
    /// Every choice, in the order the picker lists them.
    pub const ALL: [Self; 4] = [Self::Off, Self::Slow, Self::Normal, Self::Fast];

    /// The words in the picker.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Slow => "Slow",
            Self::Normal => "Normal",
            Self::Fast => "Fast",
        }
    }

    /// The wait in seconds; `None` for no tooltips.
    pub const fn delay(self) -> Option<f32> {
        match self {
            Self::Off => None,
            Self::Slow => Some(1.5),
            Self::Normal => Some(0.5),
            Self::Fast => Some(0.1),
        }
    }
}

/// The time of day in the title bar (D1367).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Clock {
    /// Not shown.
    #[default]
    #[serde(rename = "off")]
    Off,
    /// `23:05`.
    #[serde(rename = "24h")]
    Hours24,
    /// `11:05 PM`.
    #[serde(rename = "12h")]
    Hours12,
}

impl Clock {
    /// Every choice, in the order the picker lists them.
    pub const ALL: [Self; 3] = [Self::Off, Self::Hours24, Self::Hours12];

    /// The words in the picker.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Hours24 => "24-hour",
            Self::Hours12 => "12-hour",
        }
    }

    /// The time `seconds` after local midnight; empty when it is off.
    pub fn text(self, seconds: f32) -> String {
        let minutes = (seconds.max(0.0) as u32 / 60) % (24 * 60);
        let (hour, minute) = (minutes / 60, minutes % 60);
        match self {
            Self::Off => String::new(),
            Self::Hours24 => format!("{hour:02}:{minute:02}"),
            Self::Hours12 => {
                let half = if hour < 12 { "AM" } else { "PM" };
                format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
            }
        }
    }
}

/// The view Strobe opens on (D1367).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartView {
    /// The scene library (D543).
    #[default]
    Library,
    /// The live scene's controls.
    Controls,
    /// The playlist.
    Playlist,
    /// The view that was up when Strobe last closed.
    Last,
}

impl StartView {
    /// Every choice, in the order the picker lists them.
    pub const ALL: [Self; 4] = [Self::Library, Self::Controls, Self::Playlist, Self::Last];

    /// The words in the picker.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Controls => "Controls",
            Self::Playlist => "Playlist",
            Self::Last => "Last view",
        }
    }

    /// The view to open; `None` to leave the one that was up.
    pub const fn pane(self) -> Option<Pane> {
        match self {
            Self::Library => Some(Pane::Browser),
            Self::Controls => Some(Pane::Controls),
            Self::Playlist => Some(Pane::Playlist),
            Self::Last => None,
        }
    }
}

/// How the control window is laid out and behaves (D1367).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfacePref {
    /// The sidebar shows its words, where the window has the room.
    pub sidebar_labels: bool,
    /// A sidebar of icons opens while the pointer is on it.
    pub sidebar_reveal: bool,
    /// The line of help along the bottom edge.
    pub help_bar: bool,
    /// How soon a tooltip shows.
    pub tooltips: Tooltips,
    /// The time of day in the title bar.
    pub clock: Clock,
    /// The view Strobe opens on.
    pub start_view: StartView,
    /// The control window fills the screen at start (D65).
    pub start_maximised: bool,
}

impl Default for InterfacePref {
    fn default() -> Self {
        Self {
            sidebar_labels: true,
            sidebar_reveal: true,
            help_bar: true,
            tooltips: Tooltips::default(),
            clock: Clock::default(),
            start_view: StartView::default(),
            start_maximised: true,
        }
    }
}

/// Everything saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// The file format version.
    pub version: u32,
    /// The theme's `id`.
    pub theme: String,
    /// Draw Strobe's own title bar instead of the system's (D132).
    pub custom_title_bar: bool,
    /// Reduce motion: no transitions, no overshoot. `None` until the
    /// operator flips the switch: the system's own setting decides (D715).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduced_motion: Option<bool>,
    /// How tightly the window is packed (D220): `comfortable` or
    /// `compact`.
    pub density: String,
    /// The interface size in percent (U-25): egui's zoom factor times 100,
    /// from [`MIN_INTERFACE_SIZE`] to [`MAX_INTERFACE_SIZE`].
    pub interface_size: u32,
    /// The sidebar, the help and how Strobe starts (D1367).
    pub interface: InterfacePref,
    /// What the operator changed about each theme, by its `id` (D1366).
    pub theme_tweaks: BTreeMap<String, crate::theme_tweak::ThemeTweak>,
    /// A scene loaded by hand (a card, a fav slot, the palette) while a
    /// playlist is loaded asks first (U-16, D968). Off is the old
    /// behaviour: it loads at once and unloads the playlist.
    pub hand_load_asks: bool,
    /// The older version's folder whose scenes and presets the operator was
    /// last offered and did not take (D1202); it is not offered again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub carry_over_offered: String,
    /// Panes by [`Pane::key`].
    pub panes: BTreeMap<String, PanePref>,
    /// Open panes, oldest first, by [`Pane::key`].
    pub order: Vec<String>,
    /// The scene browser.
    pub browser: BrowserPref,
    /// Inspector groups the operator collapsed, by group name.
    pub collapsed_groups: Vec<String>,
    /// The library folder name of the scene last loaded, reopened at the
    /// next launch; empty for none.
    pub last_scene: String,
    /// The playlists opened last, newest first (D481).
    pub recent_playlists: Vec<String>,
    /// Named pane layouts the operator saved (D215).
    pub layouts: BTreeMap<String, Layout>,
    /// The library's other scene folders (D538).
    pub scene_folders: SceneFoldersPref,
    /// The watched drop folder (D712), off by default.
    pub drop_folder: DropFolderPref,
    /// The side panel's tab (D283): `controls`, `playlist` or `presets`.
    /// Empty means the default.
    pub side_tab: String,
    /// The library view's page in an older file (D291): `scenes` or
    /// `controls`. Read only to move a saved `controls` to the Controls
    /// view (D479), and never written again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub library_page: String,
    /// Synesthesia's own scenes in the library (D271).
    pub synesthesia: SynesthesiaPref,
    /// Prerendering the library's scenes (D542).
    pub prerender: PrerenderPref,
    /// How a Shadertoy import is made (I-10).
    pub import: ImportPref,
    /// The output's monitor and how hard the GPU works to draw it (D1261).
    pub output: OutputPref,
    /// Sharing the output through Spout and NDI (D573).
    pub sharing: SharingPref,
    /// The experimental VR output (M-08): which surface the show hangs on in
    /// a headset, and where. Only a build made with `--features vr` acts on
    /// it; every build keeps it.
    pub vr: VrPref,
    /// Fades by hand (U-18): how a hand-loaded scene replaces the playing
    /// one, and how long blackout takes.
    pub fades: FadePref,
    /// The audio input's channels and delay per device, and where the tempo
    /// comes from (P-20, P-22).
    pub audio: AudioPref,
    /// Controlling another Strobe (D294): the trust file's path and this
    /// laptop's controller id.
    pub remote: RemotePref,
    /// Where the LAN remote listens once it is switched on (D1263).
    pub lan: LanPref,
    /// The AI provider the editor's assistant asks (D1354). Never its key.
    pub llm: LlmPref,
    /// Keys this build does not know, at any depth, as read: a newer
    /// build's settings, written back as they were so going back to an
    /// older build and forward again loses nothing (D780). Known keys are
    /// this build's to write; these are only added where it wrote nothing.
    #[serde(skip)]
    pub unknown: toml::Table,
}

/// What the "Control another Strobe" form remembers (D294). The trust
/// file's **path** is saved, never its contents: the secret stays in the
/// file, which is the only place it should be.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemotePref {
    /// The trust file, as typed; empty for none.
    pub trust_file: String,
    /// Whether the form connects with the trust file rather than a code.
    pub use_trust: bool,
    /// The address typed for a Strobe that is not listed; empty for none
    /// (D1263).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub host: String,
    /// This computer's id on a host's list: `name-1a2b3c4d`, made once and
    /// kept, so the host can tell this laptop from another and revoke it by
    /// name. Empty until the first launch makes one.
    pub controller_id: String,
}

pub use crate::senders::SharingPref;

/// The Remote page's Network group (D1263): the address and port the LAN
/// remote listens on. Whether it listens is never saved (D254).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct LanPref {
    /// The address as typed; empty for this computer's LAN address.
    pub address: String,
    /// The port; `None` for the usual one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// The window kept above every other (D1356, D1368).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnTop {
    /// Neither.
    #[default]
    Nothing,
    /// The output, while it is a window.
    Output,
    /// The controls, while the output is a window.
    Controls,
}

impl OnTop {
    /// Every choice, in the order the picker lists them.
    pub const ALL: [Self; 3] = [Self::Nothing, Self::Output, Self::Controls];

    /// The words in the picker.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Nothing => "Nothing",
            Self::Output => "Output",
            Self::Controls => "Controls",
        }
    }
}

/// The Output page's monitor and rendering settings (D1261).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputPref {
    /// The most the scene renders at, as a share of the output's size.
    pub render_scale: f32,
    /// Lower the render scale when the GPU misses its budget.
    pub adaptive: bool,
    /// The monitor chosen for the output; `None` until one is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor: Option<crate::output_monitor::Identity>,
    /// The window kept above every other (D1368).
    pub on_top: OnTop,
}

impl Default for OutputPref {
    fn default() -> Self {
        Self {
            render_scale: *crate::session::RENDER_SCALE.end(),
            adaptive: true,
            monitor: None,
            on_top: OnTop::default(),
        }
    }
}

/// What the VR output shows in the headset (M-08, D760, D761). `Off` is the
/// default: nothing starts SteamVR unless the operator asked for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VrChoice {
    /// No headset output.
    #[default]
    Off,
    /// The show's picture on a flat screen that curves round the viewer.
    Screen,
    /// The picture on a tilted fisheye dome.
    Dome,
    /// The picture on the inside of a sphere.
    Sphere,
    /// A scene written for VR is drawn once per eye around the viewer; any
    /// other scene shows on the screen.
    Immersive,
}

impl VrChoice {
    /// Every choice, in the order the dropdown lists them.
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::Screen,
        Self::Dome,
        Self::Sphere,
        Self::Immersive,
    ];

    /// The mode the headset code runs for it; `None` for off.
    pub fn mode(self) -> Option<strobe_gfx::vr::Mode> {
        use strobe_gfx::vr::{Mode, Shape};
        match self {
            Self::Off => None,
            Self::Screen => Some(Mode::Surface(Shape::Screen)),
            Self::Dome => Some(Mode::Surface(Shape::Dome)),
            Self::Sphere => Some(Mode::Surface(Shape::Sphere)),
            Self::Immersive => Some(Mode::Immersive),
        }
    }

    /// The choice that runs `mode`.
    pub fn of(mode: strobe_gfx::vr::Mode) -> Self {
        use strobe_gfx::vr::{Mode, Shape};
        match mode {
            Mode::Surface(Shape::Screen) => Self::Screen,
            Mode::Surface(Shape::Dome) => Self::Dome,
            Mode::Surface(Shape::Sphere) => Self::Sphere,
            Mode::Immersive => Self::Immersive,
        }
    }
}

/// The experimental VR output's saved choices (M-08). `--vr` and its
/// options override them for one run and are never written back, as the
/// sharing flags are (D573). An option that is `None` follows the surface's
/// own default, so changing the surface moves it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VrPref {
    /// What the headset shows.
    pub mode: VrChoice,
    /// Immersive mode's eye size against the runtime's recommendation.
    pub scale: f32,
    /// The surface's distance in metres; `None` for the surface's own.
    pub distance: Option<f32>,
    /// The screen's width in degrees of the circle round the viewer.
    pub arc: Option<f32>,
    /// How far the dome leans forward, in degrees.
    pub tilt: Option<f32>,
    /// The screen's centre above eye level, in metres.
    pub lift: Option<f32>,
}

impl Default for VrPref {
    fn default() -> Self {
        Self {
            mode: VrChoice::Off,
            scale: Self::SCALE_DEFAULT,
            distance: None,
            arc: None,
            tilt: None,
            lift: None,
        }
    }
}

impl VrPref {
    /// The eye scale when nothing says otherwise: SteamVR's recommendation
    /// already follows its own resolution slider, which on a fast GPU is
    /// well above the panel.
    pub const SCALE_DEFAULT: f32 = 0.8;
    /// The range of the eye scale.
    pub const SCALE: std::ops::RangeInclusive<f32> = 0.25..=2.0;
    /// The range of the distance, in metres. The command line takes any
    /// distance from half a metre up; Settings stops at a far wall.
    pub const DISTANCE: std::ops::RangeInclusive<f32> = 0.5..=30.0;
    /// The range of the screen's arc, in degrees.
    pub const ARC: std::ops::RangeInclusive<f32> = 10.0..=359.0;
    /// The range of the dome's tilt, in degrees.
    pub const TILT: std::ops::RangeInclusive<f32> = -90.0..=90.0;
    /// The range of the screen's lift, in metres.
    pub const LIFT: std::ops::RangeInclusive<f32> = -3.0..=3.0;

    /// The same values forced into their ranges, with a hand-edited file's
    /// nonsense (NaN, a negative distance) put back to the default.
    #[must_use]
    pub fn cleaned(mut self) -> Self {
        let fix = |value: f32, range: &std::ops::RangeInclusive<f32>| -> Option<f32> {
            value
                .is_finite()
                .then(|| value.clamp(*range.start(), *range.end()))
        };
        self.scale = fix(self.scale, &Self::SCALE).unwrap_or(Self::SCALE_DEFAULT);
        self.distance = self.distance.and_then(|v| fix(v, &Self::DISTANCE));
        self.arc = self.arc.and_then(|v| fix(v, &Self::ARC));
        self.tilt = self.tilt.and_then(|v| fix(v, &Self::TILT));
        self.lift = self.lift.and_then(|v| fix(v, &Self::LIFT));
        self
    }

    /// The placement these choices make: the surface's own, with each
    /// option laid over it.
    pub fn placement(&self) -> strobe_gfx::vr::Placement {
        let shape = self
            .mode
            .mode()
            .map_or(strobe_gfx::vr::Shape::Screen, strobe_gfx::vr::Mode::shape);
        let mut placement = strobe_gfx::vr::Placement::of(shape);
        if let Some(distance) = self.distance {
            placement.distance = distance;
        }
        if let Some(arc) = self.arc {
            placement.arc_degrees = arc;
        }
        if let Some(tilt) = self.tilt {
            placement.tilt_degrees = tilt;
        }
        if let Some(lift) = self.lift {
            placement.lift = lift;
        }
        placement
    }

    /// Feeds every field to `hasher` (floats by their bits), so the saved
    /// state's fingerprint sees a change.
    pub fn hash_into(&self, hasher: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.mode.hash(hasher);
        self.scale.to_bits().hash(hasher);
        for option in [self.distance, self.arc, self.tilt, self.lift] {
            option.map(f32::to_bits).hash(hasher);
        }
    }
}

/// The AI provider to ask (D1354): the choice only. The API key is in the
/// operating system's credential store (`llm_settings`), never here.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmPref {
    /// The provider's name (`llm_settings::provider_key`).
    pub provider: String,
    /// The model id; empty until one is chosen.
    pub model: String,
    /// The server's address, for Ollama and a custom server; empty for the
    /// provider's own.
    pub base_url: String,
    /// The most tokens one answer may take; `None` for the client's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
}

impl Default for LlmPref {
    fn default() -> Self {
        let provider = strobe_llm::Provider::Anthropic;
        Self {
            provider: crate::llm_settings::provider_key(provider).to_owned(),
            model: provider.default_model().unwrap_or_default().to_owned(),
            base_url: String::new(),
            max_tokens: None,
        }
    }
}

/// How a Shadertoy import is made (I-10).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportPref {
    /// Leave a feedback buffer at half floats, for a slow machine, where
    /// Shadertoy's own are 32-bit. Off: full precision.
    pub half_precision: bool,
    /// Take shaders from the browser userscript, on this computer only
    /// (D1262).
    pub listen: bool,
}

/// What the audio page remembers (P-20, P-22).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioPref {
    /// [`crate::audio::TempoSource::key`]; empty is the audio.
    pub tempo_source: String,
    /// The tempo held while the source is Manual (D1364).
    pub manual_bpm: f32,
    /// Whether a tapped tempo is rounded to a whole BPM (D1364).
    pub round_taps: bool,
    /// [`strobe_audio::TempoReading::key`]; empty is automatic (P-25).
    pub tempo_reading: String,
    /// The input chosen in Settings, by [`crate::audio::choice_key`]; empty
    /// is [`crate::audio::FIRST_CHOICE`]. Opened again at the next start (D1203).
    pub device: String,
    /// The gain on levels and hits (D1230).
    pub reactivity: f32,
    /// The gain on the audio clocks.
    pub speed: f32,
    /// [`strobe_audio::response::RoomNoise::key`]; empty is the default.
    pub room_noise: String,
    /// The gain on each band: bass, mid, mid-high, high.
    pub bands: [f32; strobe_audio::bands::BAND_COUNT],
    /// Seconds a level takes to rise.
    pub rise: f32,
    /// Seconds a level takes to fall.
    pub fall: f32,
    /// Seconds a hit takes to fade.
    pub hit_fade: f32,
    /// How much quieter a quiet part reads, 0 to 1.
    pub contrast: f32,
    /// The frequency window's low and high edge in Hz (D1330).
    pub window: [f32; 2],
    /// [`strobe_audio::response::Sensitivity::key`] of drops and breakdowns;
    /// empty is normal.
    pub drops: String,
    /// The same of new songs.
    pub songs: String,
    /// Per device, by [`crate::audio::choice_key`].
    pub devices: BTreeMap<String, DevicePref>,
}

impl Default for AudioPref {
    /// The analyser's own numbers ([`Response::default`]).
    fn default() -> Self {
        let response = Response::default();
        let window = Window::default();
        Self {
            window: [window.low(), window.high()],
            tempo_source: String::new(),
            manual_bpm: strobe_audio::BPM_DEFAULT,
            round_taps: false,
            tempo_reading: String::new(),
            device: String::new(),
            reactivity: 1.0,
            speed: 1.0,
            room_noise: String::new(),
            bands: response.bands,
            rise: response.rise,
            fall: response.fall,
            hit_fade: response.hit_fade,
            contrast: response.contrast,
            drops: String::new(),
            songs: String::new(),
            devices: BTreeMap::new(),
        }
    }
}

impl AudioPref {
    /// The saved answer to levels and hits, every value in its range.
    pub fn response(&self) -> Response {
        Response {
            room: RoomNoise::from_key(&self.room_noise).unwrap_or_default(),
            bands: self.bands,
            rise: self.rise,
            fall: self.fall,
            hit_fade: self.hit_fade,
            contrast: self.contrast,
        }
        .clamped()
    }

    /// The saved frequency window, in its range.
    pub fn window(&self) -> Window {
        let [low, high] = self.window;
        Window::new(low, high)
    }

    /// Saves `window`.
    pub fn set_window(&mut self, window: Window) {
        self.window = [window.low(), window.high()];
    }

    /// Saves `response`.
    pub fn set_response(&mut self, response: Response) {
        self.room_noise = response.room.key().to_string();
        self.bands = response.bands;
        self.rise = response.rise;
        self.fall = response.fall;
        self.hit_fade = response.hit_fade;
        self.contrast = response.contrast;
    }
}

/// One audio device's saved channel choice and delay.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DevicePref {
    /// `strobe_audio::capture::ChannelPick::key`; empty is all channels.
    pub channels: String,
    /// The audio delay in milliseconds.
    pub delay_ms: u32,
}

/// Whether the library's scenes are prerendered at launch and when the
/// library is listed again (D542).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrerenderPref {
    /// Prerender them.
    pub enabled: bool,
}

impl Default for PrerenderPref {
    /// On: a scene's first load should not stall the output unless the
    /// person chose that, and a file from before has no switch.
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Fades by hand (U-18, D948): the defaults are the old cut and the old
/// hard blackout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FadePref {
    /// How a hand load replaces the playing scene, by
    /// [`crate::fade::ManualChange::key`].
    pub manual: String,
    /// The length of a crossfade or a fade through black, in seconds.
    pub manual_seconds: f32,
    /// How long blackout takes to go dark and to come back, in seconds;
    /// 0 is a cut.
    pub blackout_seconds: f32,
    /// How a staged scene is laid over the live one, by
    /// [`crate::deck::DeckMode::key`] (D1327).
    pub staged: String,
}

impl Default for FadePref {
    fn default() -> Self {
        Self {
            manual: crate::fade::ManualChange::Cut.key().to_string(),
            manual_seconds: 1.0,
            blackout_seconds: 0.0,
            staged: crate::deck::DeckMode::Mix.key().to_string(),
        }
    }
}

/// Whether the library lists Synesthesia's scenes where it is installed
/// (D271).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SynesthesiaPref {
    /// List them, read-only, after the library folder's own.
    pub show: bool,
}

impl Default for SynesthesiaPref {
    /// On: a person with Synesthesia installed sees its scenes without
    /// looking for a setting, and a file from before has none.
    fn default() -> Self {
        Self { show: true }
    }
}

/// The scene folders listed after the library folder's own (D538), as
/// Settings last left them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneFoldersPref {
    /// The folders, as added; a relative one is found as the library
    /// folder is (`library::resolve`).
    pub folders: Vec<String>,
}

/// The watched drop folder (D712): the folder as typed, and whether it is
/// watched. Saved only when the app accepted it. A file from before has
/// none and watches nothing; D265's old `[watch]` table is not read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DropFolderPref {
    /// The folder; empty for none. A relative one is found as the library
    /// folder is (`library::resolve`).
    pub folder: String,
    /// Whether it is watched.
    pub enabled: bool,
}

impl SceneFoldersPref {
    /// The folder a file from before lists: `user-scenes`, the private
    /// scene folder beside `scenes` (D532).
    pub const DEFAULT: &str = "user-scenes";
}

impl Default for SceneFoldersPref {
    /// [`Self::DEFAULT`] alone. A list the person emptied saves as empty
    /// and stays empty.
    fn default() -> Self {
        Self {
            folders: vec![Self::DEFAULT.to_string()],
        }
    }
}

/// A named arrangement of panes (D215): which are open, in which order,
/// and every pane's width.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// Panes by [`Pane::key`].
    pub panes: BTreeMap<String, PanePref>,
    /// Open panes, oldest first, by [`Pane::key`].
    pub order: Vec<String>,
}

impl Layout {
    /// The layout `panes` has now.
    pub fn capture(panes: &Panes) -> Self {
        Self {
            panes: Pane::ALL
                .into_iter()
                .map(|pane| {
                    // A side panel that follows the window stores no width,
                    // so it still follows after a restart (D281).
                    let follows = pane == Pane::Inspector && panes.side_follows();
                    (
                        pane.key().to_string(),
                        PanePref {
                            open: panes.is_open(pane),
                            width: if follows { 0.0 } else { panes.width(pane) },
                        },
                    )
                })
                .collect(),
            order: panes
                .open_order()
                .into_iter()
                .map(|pane| pane.key().to_string())
                .collect(),
        }
    }

    /// The live pane state this layout describes. Unknown panes are ignored
    /// and widths are clamped to the pane's range.
    pub fn to_panes(&self) -> Panes {
        let mut panes = Panes::default();
        panes.close_all();
        for (key, pref) in &self.panes {
            if let Some(pane) = Pane::from_key(key)
                && pref.width > 0.0
            {
                panes.set_width(pane, pref.width);
            }
        }
        // Open oldest first so the newest ends up on top. A pane marked
        // open but missing from `order` (a hand-edited file) opens first.
        let mut to_open: Vec<Pane> = self
            .panes
            .iter()
            .filter(|(_, pref)| pref.open)
            .filter_map(|(key, _)| Pane::from_key(key))
            .collect();
        to_open.sort_by_key(|pane| {
            self.order
                .iter()
                .position(|key| key == pane.key())
                .map_or(0, |at| at + 1)
        });
        for pane in to_open {
            panes.open(pane);
        }
        panes
    }
}

/// The smallest interface size, in percent (U-25).
pub const MIN_INTERFACE_SIZE: u32 = 80;

/// The largest interface size, in percent (U-25).
pub const MAX_INTERFACE_SIZE: u32 = 150;

/// The interface size when none was chosen, in percent.
pub const DEFAULT_INTERFACE_SIZE: u32 = 100;

/// Whether the custom title bar is on by default here (D132): on Windows
/// and Linux, where the system bar is either unthemeable (Windows) or
/// missing altogether (GNOME's Wayland, D122); off on macOS, whose traffic
/// lights the app does not imitate.
pub const fn default_custom_title_bar() -> bool {
    cfg!(any(windows, target_os = "linux"))
}

impl Default for Prefs {
    fn default() -> Self {
        Self::from_parts(
            &Panes::default(),
            "strobe",
            default_custom_title_bar(),
            None,
            BrowserPref::default(),
            Vec::new(),
        )
    }
}

impl Prefs {
    /// Builds the saved form of the live state.
    pub fn from_parts(
        panes: &Panes,
        theme: &str,
        custom_title_bar: bool,
        reduced_motion: Option<bool>,
        browser: BrowserPref,
        collapsed_groups: Vec<String>,
    ) -> Self {
        let layout = Layout::capture(panes);
        Self {
            version: VERSION,
            theme: theme.to_string(),
            custom_title_bar,
            reduced_motion,
            density: crate::ui::theme::Density::default().key().to_string(),
            interface_size: DEFAULT_INTERFACE_SIZE,
            interface: InterfacePref::default(),
            theme_tweaks: BTreeMap::new(),
            hand_load_asks: true,
            carry_over_offered: String::new(),
            panes: layout.panes,
            order: layout.order,
            browser,
            collapsed_groups,
            last_scene: String::new(),
            recent_playlists: Vec::new(),
            layouts: BTreeMap::new(),
            scene_folders: SceneFoldersPref::default(),
            drop_folder: DropFolderPref::default(),
            side_tab: String::new(),
            library_page: String::new(),
            synesthesia: SynesthesiaPref::default(),
            prerender: PrerenderPref::default(),
            import: ImportPref::default(),
            output: OutputPref::default(),
            sharing: SharingPref::default(),
            vr: VrPref::default(),
            fades: FadePref::default(),
            audio: AudioPref::default(),
            remote: RemotePref::default(),
            lan: LanPref::default(),
            llm: LlmPref::default(),
            unknown: toml::Table::new(),
        }
    }

    /// The live pane state this file describes. Unknown panes are ignored
    /// and widths are clamped to the pane's range.
    pub fn to_panes(&self) -> Panes {
        Layout {
            panes: self.panes.clone(),
            order: self.order.clone(),
        }
        .to_panes()
    }

    /// Serialises to TOML text, with the keys this build did not know put
    /// back where they were (D780).
    pub fn to_text(&self) -> Result<String, String> {
        table_text(&self.to_table()?)
    }

    /// What [`Self::to_text`] writes, as a table.
    pub fn to_table(&self) -> Result<toml::Table, String> {
        let mut table =
            toml::Table::try_from(self).map_err(|e| format!("encoding preferences: {e}"))?;
        add_missing(&mut table, &self.unknown);
        Ok(table)
    }

    /// Parses TOML text, bringing an older version's up to date. A value
    /// that does not fit its field is dropped (and logged) and the field
    /// takes its default; the rest of the file is kept (D780).
    pub fn from_text(text: &str) -> Result<Self, String> {
        let (prefs, dropped) = Self::parse(text)?;
        for key in &dropped {
            log::warn!("UI preferences: `{key}` did not fit and takes its default");
        }
        Ok(prefs)
    }

    /// [`Self::from_text`], returning the dotted paths of the values
    /// dropped instead of logging them.
    ///
    /// Only text that is not TOML at all fails. Otherwise each value is
    /// tried alone, in a file that holds nothing else (every struct here
    /// takes `#[serde(default)]`, so a file of one value parses exactly
    /// when that value fits). A table that does not fit is searched the
    /// same way for the values inside it that do not, and only those go, and
    /// so is an array for its entries (D1266); a scalar goes whole.
    /// Start-up only, on a file of a few kilobytes.
    pub fn parse(text: &str) -> Result<(Self, Vec<String>), String> {
        let (mut table, mut dropped) = parse_leniently(text)?;
        drop_misfits(&mut table, &mut Vec::new(), &mut dropped);
        let mut prefs: Self = table
            .clone()
            .try_into()
            .map_err(|e| format!("parsing preferences: {e}"))?;
        // What this build would write of what it read; the rest it does
        // not know. Taken before `migrate`, so a key it retires (an old
        // `library_page`) counts as known and is not written back.
        let known =
            toml::Table::try_from(&prefs).map_err(|e| format!("parsing preferences: {e}"))?;
        prefs.unknown = not_in(&table, &known);
        prefs.migrate();
        Ok((prefs, dropped))
    }

    /// Brings a file from an older version up to this one. Version 1's
    /// inspector width belonged to the old inspector pane (300 by default),
    /// so the side panel that took its place follows the window instead of
    /// keeping it (D281).
    fn migrate(&mut self) {
        // The keys a file from before the list of senders (D1075) had under
        // `[sharing]` became senders on load; they are not written back.
        if let Some(toml::Value::Table(sharing)) = self.unknown.get_mut("sharing") {
            for key in crate::senders::LEGACY_KEYS {
                sharing.remove(key);
            }
            if sharing.is_empty() {
                self.unknown.remove("sharing");
            }
        }
        // The library's Controls page is the Controls view now (D479): a
        // file saved on it opens there, over the library.
        if std::mem::take(&mut self.library_page) == "controls"
            && self
                .panes
                .get(Pane::Browser.key())
                .is_some_and(|browser| browser.open)
        {
            let key = Pane::Controls.key().to_string();
            self.panes.insert(
                key.clone(),
                PanePref {
                    open: true,
                    width: 0.0,
                },
            );
            self.order.retain(|open| *open != key);
            self.order.push(key);
        }
        if self.version < 2 {
            let layouts = self.layouts.values_mut().map(|layout| &mut layout.panes);
            for panes in std::iter::once(&mut self.panes).chain(layouts) {
                if let Some(side) = panes.get_mut(Pane::Inspector.key()) {
                    side.width = 0.0;
                }
            }
        }
        if self.version < 3 && self.reduced_motion == Some(false) {
            self.reduced_motion = None;
        }
        // A file a newer build wrote keeps its number: this build only
        // knows version `VERSION`, and stamping that over the newer one
        // would make the newer build migrate migrated data again after a
        // rollback.
        if self.version > VERSION {
            log::warn!(
                "settings written by a newer Strobe (version {}); keeping that version",
                self.version
            );
        } else {
            self.version = VERSION;
        }
    }

    /// Loads the file, or the defaults. The second value says what was not
    /// used when a file existed: why the defaults were used when it could
    /// not be read, or which values were dropped (D780). Either way the
    /// caller keeps a copy before writing over it.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        match read_text(path) {
            Ok(text) => match Self::parse(&text) {
                Ok((prefs, dropped)) if dropped.is_empty() => (prefs, None),
                Ok((prefs, dropped)) => (
                    prefs,
                    Some(format!(
                        "{}: kept the rest, but these took their defaults: {}",
                        path.display(),
                        dropped.join(", ")
                    )),
                ),
                Err(error) => (
                    Self::default(),
                    Some(format!("{}: {error}", path.display())),
                ),
            },
            // No file is the normal first run.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Self::default(), None),
            Err(error) => (
                Self::default(),
                Some(format!("reading {}: {error}", path.display())),
            ),
        }
    }
}

/// `table` as the preferences file's text.
pub fn table_text(table: &toml::Table) -> Result<String, String> {
    toml::to_string_pretty(table).map_err(|e| format!("encoding preferences: {e}"))
}

/// What the command line laid over the saved settings for one run (D1260):
/// the settings as they were and as the flags left them. A setting the
/// flags changed is saved as it was, until a person changes it.
#[derive(Debug)]
pub struct RunOnly {
    /// The settings before the flags.
    pub before: toml::Table,
    /// The settings with the flags applied.
    pub after: toml::Table,
}

impl RunOnly {
    /// Puts the saved value back in `now`, about to be written, wherever it
    /// still holds what a flag set. A value that holds something else was
    /// chosen since, and the flag is forgotten for it.
    pub fn withhold(&mut self, now: &mut toml::Table) {
        withhold(now, &self.before, &mut self.after);
    }
}

/// [`RunOnly::withhold`] for one table.
fn withhold(now: &mut toml::Table, before: &toml::Table, after: &mut toml::Table) {
    let mut keys: Vec<String> = after.keys().cloned().collect();
    keys.extend(
        before
            .keys()
            .filter(|key| !after.contains_key(*key))
            .cloned(),
    );
    for key in keys {
        let was = before.get(&key);
        if let (
            Some(toml::Value::Table(now)),
            Some(toml::Value::Table(was)),
            Some(toml::Value::Table(flagged)),
        ) = (now.get_mut(&key), was, after.get_mut(&key))
        {
            withhold(now, was, flagged);
            continue;
        }
        if after.get(&key) == was {
            continue;
        }
        let target = if now.get(&key) == after.get(&key) {
            &mut *now
        } else {
            &mut *after
        };
        match was {
            Some(was) => {
                target.insert(key, was.clone());
            }
            None => {
                target.remove(&key);
            }
        }
    }
}

/// Parses `text` as TOML, and when a line makes it invalid (a duplicate key,
/// a stray word) takes that line out and tries again, so one bad line costs
/// one value and not the file (D992). A bad table header takes its whole
/// section, since its keys would otherwise land in the table before it.
/// Returns the table and a description of each line left out. Fails only
/// when the error has no usable position or too many lines are bad.
fn parse_leniently(text: &str) -> Result<(toml::Table, Vec<String>), String> {
    /// Lines given up before the file is called garbage.
    const MOST_LINES: usize = 64;
    let mut lines: Vec<&str> = text.lines().collect();
    let mut left_out = Vec::new();
    loop {
        let current = lines.join("\n");
        let error = match toml::from_str::<toml::Table>(&current) {
            Ok(table) => return Ok((table, left_out)),
            Err(error) => error,
        };
        let fail = || format!("parsing preferences: {error}");
        let at = error.span().map(|span| span.start).ok_or_else(fail)?;
        if left_out.len() >= MOST_LINES {
            return Err(fail());
        }
        let mut start = 0;
        let mut index = None;
        for (n, line) in lines.iter().enumerate() {
            let end = start + line.len() + 1;
            if at < end {
                index = Some(n);
                break;
            }
            start = end;
        }
        let index = index.unwrap_or(lines.len().saturating_sub(1));
        let Some(bad) = lines.get(index).copied() else {
            return Err(fail());
        };
        let is_header = bad.trim_start().starts_with('[');
        let mut last = index;
        if is_header {
            while lines
                .get(last + 1)
                .is_some_and(|next| !next.trim_start().starts_with('['))
            {
                last += 1;
            }
        }
        left_out.push(format!("line {}: `{}`", index + 1, bad.trim()));
        lines.drain(index..=last);
    }
}

/// Whether `value` at `path` fits [`Prefs`] in a file holding nothing else.
fn fits(path: &[String], value: &toml::Value) -> bool {
    let mut value = value.clone();
    for key in path.iter().rev() {
        let mut table = toml::Table::new();
        table.insert(key.clone(), value);
        value = toml::Value::Table(table);
    }
    value.try_into::<Prefs>().is_ok()
}

/// Removes from `table` (found at `path` in the file) the values that do
/// not fit, recording each one's dotted path in `dropped`.
fn drop_misfits(table: &mut toml::Table, path: &mut Vec<String>, dropped: &mut Vec<String>) {
    let keys: Vec<String> = table.keys().cloned().collect();
    for key in keys {
        path.push(key.clone());
        if !table.get(&key).is_some_and(|value| fits(path, value)) {
            if let Some(toml::Value::Table(inner)) = table.get_mut(&key) {
                drop_misfits(inner, path, dropped);
            } else if fits(path, &toml::Value::Array(Vec::new()))
                && let Some(toml::Value::Array(entries)) = table.get_mut(&key)
            {
                // One bad favourite or sender costs itself, not the list.
                let mut number = 0;
                entries.retain(|entry| {
                    number += 1;
                    let fit = fits(path, &toml::Value::Array(vec![entry.clone()]));
                    if !fit {
                        dropped.push(format!("{}[{number}]", path.join(".")));
                    }
                    fit
                });
            }
            if !table.get(&key).is_some_and(|value| fits(path, value)) {
                table.remove(&key);
                dropped.push(path.join("."));
            }
        }
        path.pop();
    }
}

/// The keys of `read`, at any depth, that `known` does not have.
fn not_in(read: &toml::Table, known: &toml::Table) -> toml::Table {
    let mut unknown = toml::Table::new();
    for (key, value) in read {
        match (value, known.get(key)) {
            (_, None) => {
                unknown.insert(key.clone(), value.clone());
            }
            (toml::Value::Table(read), Some(toml::Value::Table(known))) => {
                let inner = not_in(read, known);
                if !inner.is_empty() {
                    unknown.insert(key.clone(), toml::Value::Table(inner));
                }
            }
            (_, Some(_)) => {}
        }
    }
    unknown
}

/// Adds the keys of `unknown` that `table` does not have, at any depth.
/// A key this build wrote keeps this build's value.
fn add_missing(table: &mut toml::Table, unknown: &toml::Table) {
    for (key, value) in unknown {
        match (table.get_mut(key), value) {
            (None, _) => {
                table.insert(key.clone(), value.clone());
            }
            (Some(toml::Value::Table(ours)), toml::Value::Table(theirs)) => {
                add_missing(ours, theirs);
            }
            (Some(_), _) => {}
        }
    }
}

/// Copies an unreadable file to a backup beside it before the app first
/// writes over it (D352 for `ui.toml`, D178 for `show-control.json`): the
/// favourites, layouts and mappings in a file with one typo are the
/// operator's, and the defaults are about to replace them.
///
/// The first backup is `<file>.bak`, then `<file>.bak.2` and on: an older
/// copy is never replaced, since it is from before earlier trouble, and a
/// copy already holding these bytes is enough (D750). Returns whether the
/// file's bytes are now kept (or there was no file), which is what makes
/// writing over it safe; `false` means the file could not be read or no
/// backup could be written, and the caller must not write over it this run.
pub fn keep_a_copy(path: &Path) -> bool {
    /// Backups kept for one file before the operator is asked to clear them.
    const MOST: u32 = 9;
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
        Err(error) => {
            not_kept(
                path,
                format!("it could not be read to keep a copy ({error})"),
            );
            return false;
        }
    };
    for n in 1..=MOST {
        let mut name = path.as_os_str().to_owned();
        name.push(if n == 1 {
            ".bak".to_string()
        } else {
            format!(".bak.{n}")
        });
        let backup = PathBuf::from(name);
        match std::fs::read(&backup) {
            Ok(held) if held == bytes => return true,
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => continue,
        }
        return match std::fs::write(&backup, &bytes) {
            Ok(()) => {
                log::warn!(
                    "{} could not be read in full; the original is kept as {}",
                    path.display(),
                    backup.display()
                );
                true
            }
            Err(error) => {
                not_kept(
                    path,
                    format!(
                        "a copy could not be written to {} ({error})",
                        backup.display()
                    ),
                );
                false
            }
        };
    }
    not_kept(
        path,
        format!(
            "{MOST} older backups of it are already kept; delete the ones not needed beside it"
        ),
    );
    false
}

/// Tells the operator, not only the log, that a settings file is left
/// alone this run: their changes until the next start are not saved, and a
/// notice is the only way they learn it (D750).
fn not_kept(path: &Path, why: String) {
    strobe_diag::failure::report(
        strobe_diag::failure::Failure::new(strobe_diag::failure::Subsystem::Io, "backup")
            .path(path)
            .message(format!(
                "{} could not be read in full and {why}",
                path.display()
            ))
            .action("changes are not saved until it is fixed or a backup is removed"),
    );
}

/// Reads a settings file as text, whatever Windows saved it as. UTF-8 with
/// or without a byte-order mark is read as it is (the parsers skip the
/// mark); UTF-16 with its mark, which Windows PowerShell's `>` and
/// `Out-File` write, is decoded (D1203). Anything else fails with words
/// that say what to do.
pub fn read_text(path: &Path) -> std::io::Result<String> {
    decode_text(std::fs::read(path)?)
}

/// [`read_text`] for bytes already read.
fn decode_text(bytes: Vec<u8>) -> std::io::Result<String> {
    let invalid = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string());
    let big_endian = match bytes.get(..2) {
        Some([0xFF, 0xFE]) => false,
        Some([0xFE, 0xFF]) => true,
        Some(_) | None => {
            return String::from_utf8(bytes)
                .map_err(|_| invalid("it is not UTF-8 text; save it again as UTF-8 in an editor"));
        }
    };
    let units: Vec<u16> = bytes
        .get(2..)
        .unwrap_or_default()
        .chunks(2)
        .filter_map(|pair| match pair {
            [a, b] if big_endian => Some(u16::from_be_bytes([*a, *b])),
            [a, b] => Some(u16::from_le_bytes([*a, *b])),
            _ => None,
        })
        .collect();
    String::from_utf16(&units)
        .map_err(|_| invalid("it is UTF-16 that does not decode; save it again as UTF-8"))
}

/// Where the preferences file lives.
pub fn path() -> PathBuf {
    strobe_diag::paths::base_dir().join(FILE)
}

/// Decides when a stream of "something changed" observations should become
/// a write. Pure: the caller supplies the clock.
#[derive(Debug, Default)]
pub struct Debounce {
    /// When the oldest unwritten change happened.
    first: Option<Instant>,
    /// When the newest one did.
    last: Option<Instant>,
}

impl Debounce {
    /// Notes one frame: `changed` is whether the state changed *this
    /// frame* (a fingerprint differs from last frame's). Returns true when
    /// the pending changes should be written now, and forgets them.
    pub fn note(&mut self, changed: bool, now: Instant) -> bool {
        if changed {
            self.first.get_or_insert(now);
            self.last = Some(now);
        }
        match (self.first, self.last) {
            (Some(first), Some(last))
                if now.duration_since(last) >= QUIET || now.duration_since(first) >= LONGEST =>
            {
                self.first = None;
                self.last = None;
                true
            }
            (Some(_), Some(_)) | (Some(_), None) | (None, Some(_)) | (None, None) => false,
        }
    }

    /// Whether a change is waiting to be written.
    pub fn pending(&self) -> bool {
        self.first.is_some()
    }
}

/// How a settings file is read, to merge what another Strobe wrote into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `ui.toml`: [`Prefs`].
    Preferences,
    /// `show-control.json`: [`strobe_io::config::ShowControl`].
    ShowControl,
}

impl Format {
    /// `ours` with what the file (`theirs`) gained since `base`, all three
    /// texts of this kind of file (D1265). The second value says whether all
    /// of `theirs` could be read.
    fn merge(self, base: &str, ours: &str, theirs: &str) -> Result<(String, bool), String> {
        match self {
            Self::Preferences => {
                let Ok((theirs, dropped)) = Prefs::parse(theirs) else {
                    return Ok((ours.to_string(), false));
                };
                let tree = |text: &str| {
                    toml::from_str::<toml::Table>(text)
                        .map(toml::Value::Table)
                        .map_err(|e| format!("reading preferences back: {e}"))
                };
                let theirs = toml::Value::Table(theirs.to_table()?);
                let merged = crate::merge::merged(&tree(base)?, &tree(ours)?, &theirs);
                let text = toml::to_string_pretty(&merged)
                    .map_err(|e| format!("encoding preferences: {e}"))?;
                Ok((text, dropped.is_empty()))
            }
            Self::ShowControl => {
                let loaded = strobe_io::config::ShowControl::from_text(theirs);
                let encoding = |e: serde_json::Error| format!("merging show control: {e}");
                let tree =
                    |text: &str| serde_json::from_str::<serde_json::Value>(text).map_err(encoding);
                let theirs = tree(&loaded.config.to_text().map_err(encoding)?)?;
                let merged = crate::merge::merged(&tree(base)?, &tree(ours)?, &theirs);
                let mut text = serde_json::to_string_pretty(&merged).map_err(encoding)?;
                text.push('\n');
                Ok((text, loaded.problems.is_empty()))
            }
        }
    }
}

/// The writer's side of one settings file.
struct Writer {
    path: PathBuf,
    format: Format,
    /// What this Strobe last had: what was read at start-up, then each text
    /// it was given and wrote. What the file holds beyond it is another's.
    base: String,
    /// The bytes last put in the file.
    written: Option<String>,
}

impl Writer {
    /// Writes `ours`, with what another Strobe (or a person's editor) put in
    /// the file meanwhile merged in (D1265).
    fn write(&mut self, ours: &str) -> Result<(), String> {
        let found = match read_text(&self.path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            // Text in no known encoding: kept beside it, then replaced.
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                self.keep()?;
                None
            }
            Err(error) => return Err(format!("reading {}: {error}", self.path.display())),
        };
        let text = match found {
            Some(theirs) if self.written.as_ref() != Some(&theirs) => {
                let (text, whole) = self.format.merge(&self.base, ours, &theirs)?;
                if !whole {
                    self.keep()?;
                }
                text
            }
            Some(_) | None => ours.to_string(),
        };
        write_atomically(&self.path, &text)?;
        // What the file holds beyond this copy's own settings is merged into
        // the next save too, so only a file that is just `ours` needs none.
        self.written = (text == ours).then_some(text);
        ours.clone_into(&mut self.base);
        Ok(())
    }

    /// Keeps a copy of a file that could not be read in full.
    fn keep(&self) -> Result<(), String> {
        if keep_a_copy(&self.path) {
            Ok(())
        } else {
            Err(format!(
                "{} could not be read in full, and no copy could be kept",
                self.path.display()
            ))
        }
    }

    /// Writes what `rx` brings until it closes, trying a write that failed
    /// again every two seconds and telling the operator once if it goes on
    /// failing (D1264).
    fn run(mut self, rx: &std::sync::mpsc::Receiver<String>) {
        /// How long until a failed write is tried again.
        const RETRY: Duration = Duration::from_secs(2);
        /// The same once Strobe is closing, and how many tries it gets.
        const LAST_RETRY: Duration = Duration::from_millis(100);
        const LAST_TRIES: u32 = 15;
        remove_stale_temporaries(&self.path);
        let mut waiting: Option<String> = None;
        let mut failures = 0_u32;
        loop {
            let next = if waiting.is_some() {
                rx.recv_timeout(RETRY)
            } else {
                rx.recv().map_err(RecvTimeoutError::from)
            };
            match next {
                // Several queued saves collapse into the newest.
                Ok(text) => waiting = Some(rx.try_iter().last().unwrap_or(text)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let Some(text) = &waiting else {
                continue;
            };
            match self.write(text) {
                Ok(()) => {
                    if failures > 0 {
                        log::info!("{} is saved again", self.path.display());
                    }
                    waiting = None;
                    failures = 0;
                }
                Err(error) => {
                    failures = failures.saturating_add(1);
                    self.failed(failures, &error);
                }
            }
        }
        let Some(text) = waiting else {
            return;
        };
        for _ in 0..LAST_TRIES {
            if self.write(&text).is_ok() {
                return;
            }
            std::thread::sleep(LAST_RETRY);
        }
        log::error!(
            "{} could not be saved before Strobe closed: the last changes to it are lost",
            self.path.display()
        );
    }

    /// Says that a write failed: the first time in the log, since a virus
    /// scanner holding the file for a moment is over by the next try, and
    /// the second time to the operator.
    fn failed(&self, failures: u32, error: &str) {
        match failures {
            1 => log::warn!("could not save {}: {error}", self.path.display()),
            2 => strobe_diag::failure::report(
                strobe_diag::failure::Failure::new(
                    strobe_diag::failure::Subsystem::Io,
                    "save settings",
                )
                .path(&self.path)
                .message(format!("your settings are not being saved: {error}"))
                .action("Strobe keeps trying; free some disk space or check the folder"),
            ),
            _ => {}
        }
    }
}

/// Writes a settings file on a thread of its own.
pub struct Saver {
    tx: Option<Sender<String>>,
    worker: Option<JoinHandle<()>>,
}

impl Saver {
    /// Starts the writer for `path`. `base` is the text this Strobe would
    /// have written for what it read, so what another Strobe writes to the
    /// file later can be told from it. If the thread cannot start, saving is
    /// off for the run (and said so in the log).
    pub fn start(path: PathBuf, format: Format, base: String) -> Self {
        let (tx, rx) = channel::<String>();
        let writer = Writer {
            path,
            format,
            base,
            written: None,
        };
        let spawned = std::thread::Builder::new()
            .name("strobe-prefs".to_string())
            .spawn(move || writer.run(&rx));
        match spawned {
            Ok(worker) => Self {
                tx: Some(tx),
                worker: Some(worker),
            },
            Err(error) => {
                log::warn!("could not start the preferences writer: {error}");
                Self {
                    tx: None,
                    worker: None,
                }
            }
        }
    }

    /// Queues `text` to be written. Never blocks.
    pub fn save(&self, text: String) {
        if let Some(tx) = &self.tx {
            // A closed channel means the writer is gone; nothing to do.
            let _ = tx.send(text);
        }
    }

    /// Stops accepting saves, lets the writer finish what it has, and waits
    /// up to `limit` for it.
    pub fn finish(mut self, limit: Duration) {
        self.tx = None;
        let Some(worker) = self.worker.take() else {
            return;
        };
        let deadline = Instant::now() + limit;
        while !worker.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        if worker.is_finished() {
            // The writer has finished (checked above); a panic in it already
            // aborted the process in release builds.
            let _ = worker.join();
        } else {
            log::warn!("the preferences writer did not finish in time");
        }
    }
}

/// Writes `text` to `path` through a temporary file and a rename.
///
/// The temporary file is this process's own (`ui.toml.<pid>.tmp`): two
/// Strobes saving at once each rename a whole file of their own, never a mix
/// of the two ([`Writer::write`] merges what each changed). It is synced
/// before the rename, so a power cut leaves the old file or the new one,
/// not an empty one.
fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    /// How long the writer's own thread waits for a program that has the
    /// file open: a cloud sync can take a second or two (D1290).
    const PATIENCE: Duration = Duration::from_secs(3);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let written = std::fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    if let Err(error) = written {
        // Best-effort cleanup; the write's own error is the one reported.
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("writing {}: {error}", temporary.display()));
    }
    strobe_scene::replace::replace(&temporary, path, PATIENCE).map_err(|e| {
        // Best-effort cleanup; the rename's error is the one reported.
        let _ = std::fs::remove_file(&temporary);
        format!("replacing {}: {e}", path.display())
    })
}

/// Removes the temporary files a Strobe that was killed in the middle of a
/// save left beside `path` (`ui.toml.<pid>.tmp`), on the writer's thread at
/// start-up. Only ones older than ten minutes go: a younger one may be
/// another Strobe's save, a few milliseconds from its rename.
fn remove_stale_temporaries(path: &Path) {
    /// How old a temporary file is before nobody can still be writing it.
    const STALE_AFTER: Duration = Duration::from_secs(600);
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let file = entry.file_name();
        let file = file.to_string_lossy();
        let Some(pid) = file
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".tmp"))
        else {
            continue;
        };
        let stale = pid.parse::<u32>().is_ok()
            && entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age >= STALE_AFTER);
        if stale && std::fs::remove_file(entry.path()).is_ok() {
            log::info!(
                "removed {}, left by a save that never finished",
                entry.path().display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_file_saved_as_utf_16_is_read_and_one_in_no_known_encoding_says_what_to_do() -> Result<()> {
        let text = "theme = \"graphite\"\n[fades]\nmanual = \"crossfade\"\n";
        // What `"..." > ui.toml` writes in Windows PowerShell: FF FE, then
        // little-endian UTF-16.
        let mut little = vec![0xFF, 0xFE];
        let mut big = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            little.extend(unit.to_le_bytes());
            big.extend(unit.to_be_bytes());
        }
        let dir = std::env::temp_dir().join(format!("strobe-prefs-utf16-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(FILE);
        for (how, bytes) in [("little-endian", little), ("big-endian", big)] {
            std::fs::write(&path, bytes)?;
            let (prefs, problem) = Prefs::load(&path);
            assert!(
                problem.is_none(),
                "{how}: read without complaint: {problem:?}"
            );
            assert_eq!(prefs.theme, "graphite", "{how}: the theme");
            assert_eq!(prefs.fades.manual, "crossfade", "{how}: the fades");
        }
        // Latin-1 with an accent: not UTF-8, no mark.
        std::fs::write(&path, b"theme = \"caf\xe9\"\n")?;
        let (prefs, problem) = Prefs::load(&path);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(prefs, Prefs::default(), "the defaults are used");
        assert!(
            problem
                .as_deref()
                .is_some_and(|why| why.contains("save it again as UTF-8")),
            "and the reason says what to do: {problem:?}"
        );
        Ok(())
    }

    fn sample() -> Prefs {
        let mut panes = Panes::default();
        panes.open(Pane::Browser);
        panes.set_width(Pane::Browser, 320.0);
        panes.set_width(Pane::Inspector, 340.0);
        Prefs::from_parts(
            &panes,
            "graphite",
            false,
            Some(true),
            BrowserPref {
                query: "tunnel".to_string(),
                filter: "failed".to_string(),
                favourites: vec!["05-domain-warp".to_string()],
                cards: "large".to_string(),
                sort: "author".to_string(),
                descending: true,
            },
            vec!["Motion".to_string()],
        )
    }

    #[test]
    fn preferences_round_trip_through_toml() -> Result<()> {
        let mut prefs = sample();
        prefs.last_scene = "05-domain-warp".to_string();
        prefs.scene_folders = SceneFoldersPref {
            folders: vec!["D:\\VJ\\friends".to_string(), "user-scenes".to_string()],
        };
        prefs.drop_folder = DropFolderPref {
            folder: "D:\\Downloads\\shaders".to_string(),
            enabled: true,
        };
        prefs.synesthesia = SynesthesiaPref { show: false };
        prefs.prerender = PrerenderPref { enabled: false };
        prefs.import = ImportPref {
            half_precision: true,
            listen: true,
        };
        prefs.remote = RemotePref {
            trust_file: "C:\\Users\\me\\venue.trust".to_string(),
            use_trust: true,
            controller_id: "t480-1a2b3c4d".to_string(),
            host: "192.168.1.60".to_string(),
        };
        let text = prefs.to_text().map_err(anyhow::Error::msg)?;
        let back = Prefs::from_text(&text).map_err(anyhow::Error::msg)?;
        assert_eq!(back, prefs, "what was written is what is read");
        assert!(
            text.contains("venue.trust") && !text.to_lowercase().contains("secret"),
            "the file's path is saved and no word of its contents: {text}"
        );
        Ok(())
    }

    #[test]
    fn a_file_from_before_venue_mode_has_no_remote_section_and_loads() -> Result<()> {
        let back = Prefs::from_text("theme = \"graphite\"\n").map_err(anyhow::Error::msg)?;
        assert_eq!(back.remote, RemotePref::default(), "nothing remembered yet");
        assert!(!back.remote.use_trust, "and the code is the default");
        Ok(())
    }

    #[test]
    fn an_undragged_side_panel_still_follows_the_window_after_a_restart() -> Result<()> {
        let prefs = Prefs::default();
        let back = Prefs::from_text(&prefs.to_text().map_err(anyhow::Error::msg)?)
            .map_err(anyhow::Error::msg)?;
        assert!(back.to_panes().side_follows(), "undragged stays undragged");
        let mut dragged = Panes::default();
        dragged.set_width(Pane::Inspector, Pane::Inspector.default_width());
        let prefs = Prefs::from_parts(
            &dragged,
            "strobe",
            false,
            None,
            BrowserPref::default(),
            Vec::new(),
        );
        let back = Prefs::from_text(&prefs.to_text().map_err(anyhow::Error::msg)?)
            .map_err(anyhow::Error::msg)?;
        let panes = back.to_panes();
        assert!(
            !panes.side_follows() && panes.width(Pane::Inspector) == 440.0,
            "a drag to the default width is kept as a drag"
        );
        Ok(())
    }

    #[test]
    fn a_version_one_inspector_width_is_dropped_so_the_panel_follows_the_window() -> Result<()> {
        let text = "version = 1\n\
                    [panes.inspector]\nopen = true\nwidth = 300.0\n\
                    [panes.browser]\nopen = false\nwidth = 320.0\n\
                    [layouts.show.panes.inspector]\nopen = true\nwidth = 300.0\n";
        let prefs = Prefs::from_text(text).map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.version, VERSION, "brought up to date");
        let panes = prefs.to_panes();
        assert!(panes.side_follows(), "the old inspector's 300 is dropped");
        assert_eq!(panes.width(Pane::Browser), 320.0, "other widths are kept");
        let layout = prefs.layouts.get("show").map(Layout::to_panes);
        assert!(
            layout.is_some_and(|panes| panes.side_follows()),
            "and in a saved layout"
        );
        Ok(())
    }

    #[test]
    fn a_version_two_motion_off_is_no_choice_so_the_system_decides() -> Result<()> {
        let old = Prefs::from_text(
            "version = 2
reduced_motion = false
",
        )
        .map_err(anyhow::Error::msg)?;
        assert_eq!(old.reduced_motion, None, "the old default is not a choice");
        let chose = Prefs::from_text(
            "version = 2
reduced_motion = true
",
        )
        .map_err(anyhow::Error::msg)?;
        assert_eq!(chose.reduced_motion, Some(true), "an old true was a choice");
        let mut prefs = Prefs {
            reduced_motion: Some(false),
            ..Prefs::default()
        };
        let back = Prefs::from_text(&prefs.to_text().map_err(anyhow::Error::msg)?)
            .map_err(anyhow::Error::msg)?;
        assert_eq!(back.reduced_motion, Some(false), "a new false is kept");
        prefs.reduced_motion = None;
        let text = prefs.to_text().map_err(anyhow::Error::msg)?;
        assert!(!text.contains("reduced_motion"), "no choice is not written");
        Ok(())
    }

    #[test]
    fn the_saved_panes_restore_their_state_and_their_order() -> Result<()> {
        let prefs = sample();
        let panes = prefs.to_panes();
        assert!(panes.is_open(Pane::Browser) && panes.is_open(Pane::Inspector));
        assert_eq!(panes.width(Pane::Browser), 320.0, "browser width");
        assert_eq!(panes.width(Pane::Inspector), 340.0, "inspector width");
        assert_eq!(
            panes.topmost(),
            Some(Pane::Browser),
            "the browser was opened last, so it is on top again"
        );
        assert!(!panes.is_open(Pane::Settings), "closed panes stay closed");
        Ok(())
    }

    #[test]
    fn a_file_saved_on_the_library_controls_page_opens_the_controls_view() -> Result<()> {
        let text = "library_page = \"controls\"
order = [\"inspector\", \"browser\"]
                    [panes.browser]
open = true
width = 0.0
                    [panes.inspector]
open = true
width = 0.0
";
        let prefs = Prefs::from_text(text).map_err(anyhow::Error::msg)?;
        let panes = prefs.to_panes();
        assert_eq!(
            panes.shown_in(crate::workspace::Dock::Main),
            Some(Pane::Controls),
            "the Controls view, over the library (D479)"
        );
        assert!(panes.is_open(Pane::Browser), "the library stays under it");
        let saved = prefs.to_text().map_err(anyhow::Error::msg)?;
        assert!(
            !saved.contains("library_page"),
            "the old key is not written again: {saved}"
        );
        Ok(())
    }

    #[test]
    fn a_file_with_missing_fields_takes_defaults_for_them() -> Result<()> {
        let prefs = Prefs::from_text("theme = \"void\"\n").map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.theme, "void", "the field that was there");
        assert_eq!(prefs.browser, BrowserPref::default(), "default browser");
        assert!(
            prefs.last_scene.is_empty(),
            "a file from before the field reopens nothing"
        );
        assert_eq!(
            prefs.scene_folders.folders,
            ["user-scenes"],
            "a file from before the scene folders lists user-scenes"
        );
        let emptied =
            Prefs::from_text("[scene_folders]\nfolders = []\n\n[watch]\nenabled = true\n")
                .map_err(anyhow::Error::msg)?;
        assert!(
            emptied.scene_folders.folders.is_empty(),
            "a list the person emptied stays empty, and the old [watch] table is ignored"
        );
        assert_eq!(
            (prefs.drop_folder.clone(), emptied.drop_folder),
            (DropFolderPref::default(), DropFolderPref::default()),
            "no drop folder is watched by a file from before, nor by D265's old table"
        );
        assert!(
            prefs.synesthesia.show,
            "a file from before the switch lists Synesthesia's scenes where installed"
        );
        assert_eq!(
            prefs.custom_title_bar,
            default_custom_title_bar(),
            "the platform default"
        );
        Ok(())
    }

    #[test]
    fn unknown_keys_and_panes_are_ignored() -> Result<()> {
        let text = "future = 3\n[panes.hologram]\nopen = true\nwidth = 99.0\n";
        let prefs = Prefs::from_text(text).map_err(anyhow::Error::msg)?;
        let panes = prefs.to_panes();
        for pane in Pane::ALL {
            assert!(!panes.is_open(pane), "{pane:?} opened by an unknown key");
        }
        Ok(())
    }

    #[test]
    fn an_old_sharing_table_becomes_senders_and_its_keys_are_not_written_back() -> Result<()> {
        let text = "[sharing]\nspout = true\nspout_name = \"Main\"\nndi = true\n\
                    ndi_fps = 30\nlaser = \"on\"\n";
        let prefs = Prefs::from_text(text).map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.sharing.senders.len(), 2, "Spout and NDI, as before");
        let saved = prefs.to_text().map_err(anyhow::Error::msg)?;
        let table: toml::Table = toml::from_str(&saved)?;
        let sharing = table
            .get("sharing")
            .and_then(toml::Value::as_table)
            .ok_or_else(|| anyhow::anyhow!("no sharing table: {saved}"))?;
        for key in crate::senders::LEGACY_KEYS {
            assert!(!sharing.contains_key(key), "`{key}` is gone: {saved}");
        }
        assert!(
            sharing.contains_key("laser"),
            "an unknown key stays: {saved}"
        );
        let again = Prefs::from_text(&saved).map_err(anyhow::Error::msg)?;
        assert_eq!(again.sharing, prefs.sharing, "and it reads back the same");
        Ok(())
    }

    #[test]
    fn a_newer_files_unknown_keys_are_written_back_as_they_were() -> Result<()> {
        let text = "version = 9\ntheme = \"void\"\nhologram = 3\n\
                    [sharing]\nspout = true\nlaser = \"on\"\n\
                    [future_table]\nx = [1, 2]\n";
        let prefs = Prefs::from_text(text).map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.theme, "void", "the known keys are read");
        let saved = prefs.to_text().map_err(anyhow::Error::msg)?;
        let table: toml::Table = toml::from_str(&saved)?;
        assert_eq!(
            table.get("hologram").and_then(toml::Value::as_integer),
            Some(3),
            "a top-level key: {saved}"
        );
        assert_eq!(
            table
                .get("sharing")
                .and_then(|sharing| sharing.get("laser"))
                .and_then(toml::Value::as_str),
            Some("on"),
            "a key inside a known table: {saved}"
        );
        assert!(
            table
                .get("future_table")
                .and_then(|t| t.get("x"))
                .is_some_and(|x| x.as_array().is_some_and(|x| x.len() == 2)),
            "a whole unknown table: {saved}"
        );
        assert_eq!(
            table.get("version").and_then(toml::Value::as_integer),
            Some(9),
            "the newer file's version is kept: {saved}"
        );
        let again = Prefs::from_text(&saved).map_err(anyhow::Error::msg)?;
        assert_eq!(again, prefs, "and they survive another round");
        Ok(())
    }

    #[test]
    fn a_retired_key_is_not_written_back_as_unknown() -> Result<()> {
        let prefs =
            Prefs::from_text("version = 2\nreduced_motion = false\nlibrary_page = \"scenes\"\n")
                .map_err(anyhow::Error::msg)?;
        let saved = prefs.to_text().map_err(anyhow::Error::msg)?;
        assert!(
            !saved.contains("library_page") && !saved.contains("reduced_motion"),
            "keys this build reads and retires are its own: {saved}"
        );
        Ok(())
    }

    #[test]
    fn one_bad_value_takes_its_default_and_the_rest_is_kept() -> Result<()> {
        let text = "theme = \"void\"\ncustom_title_bar = \"yes\"\n\
                    [browser]\nquery = \"tunnel\"\nfilter = 7\nfavourites = [\"a\"]\n\
                    [panes.browser]\nopen = true\nwidth = \"wide\"\n";
        let (prefs, dropped) = Prefs::parse(text).map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.theme, "void", "a good top-level value is kept");
        assert_eq!(
            prefs.custom_title_bar,
            default_custom_title_bar(),
            "the bad one takes its default"
        );
        assert_eq!(
            prefs.browser.query, "tunnel",
            "a good value beside a bad one"
        );
        assert_eq!(prefs.browser.favourites, ["a"], "and another");
        assert_eq!(
            prefs.browser.filter, "all",
            "the struct's own default, not \"\""
        );
        assert!(
            prefs.panes.get("browser").is_some_and(|pane| pane.open),
            "the pane stays open though its width was bad"
        );
        let mut dropped = dropped;
        dropped.sort();
        assert_eq!(
            dropped,
            ["browser.filter", "custom_title_bar", "panes.browser.width"],
            "each dropped value is named"
        );
        let saved = prefs.to_text().map_err(anyhow::Error::msg)?;
        assert!(
            !saved.contains("wide"),
            "a dropped value is not written back: {saved}"
        );
        Ok(())
    }

    #[test]
    fn a_bad_audio_value_costs_itself_and_a_wild_one_is_brought_into_range() -> Result<()> {
        let text = "[audio]\nreactivity = \"loud\"\nspeed = 0.5\nroom_noise = \"heard\"\n\
                    bands = [1.0, \"x\", 1.0, 1.0]\nrise = 0.2\nfall = false\nhit_fade = nan\n\
                    contrast = 900.0\nwindow = [9e9, nan]\ndrops = 3\nsongs = \"low\"\n";
        let (prefs, dropped) = Prefs::parse(text).map_err(anyhow::Error::msg)?;
        assert_eq!(
            dropped,
            [
                "audio.bands",
                "audio.drops",
                "audio.fall",
                "audio.reactivity"
            ],
            "the values that cannot be read, and no others"
        );
        // As text, since a NaN equals nothing, itself included.
        assert_eq!(
            format!("{:?}", prefs.audio),
            format!(
                "{:?}",
                AudioPref {
                    speed: 0.5,
                    room_noise: "heard".to_string(),
                    rise: 0.2,
                    hit_fade: f32::NAN,
                    contrast: 900.0,
                    window: [9e9, f32::NAN],
                    songs: "low".to_string(),
                    ..AudioPref::default()
                }
            ),
            "the rest is kept and the bad ones are the defaults"
        );
        let window = prefs.audio.window();
        assert_eq!(
            (window.low(), window.high()),
            (Window::default().high(), Window::HIGHEST),
            "a wild window is brought into range, the right way up"
        );
        let response = prefs.audio.response();
        assert_eq!(response, response.clamped(), "in range: {response:?}");
        assert!(
            response.hit_fade.is_finite() && response.contrast <= 1.0,
            "a number no slider can give does not reach the analyser: {response:?}"
        );
        Ok(())
    }

    #[test]
    fn one_bad_entry_of_a_list_costs_itself_and_not_the_list() -> Result<()> {
        let text = "[browser]\nfavourites = [\"a\", 7, \"b\"]\n\
                    [[sharing.senders]]\nid = 1\nname = \"Good\"\n\
                    [[sharing.senders]]\nid = 2\nname = 4\n";
        let (prefs, dropped) = Prefs::parse(text).map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.browser.favourites, ["a", "b"], "both good stars");
        let names: Vec<&str> = prefs
            .sharing
            .senders
            .iter()
            .map(|sender| sender.name.as_str())
            .collect();
        assert_eq!(names, ["Good"], "the good sender");
        assert_eq!(
            dropped,
            ["browser.favourites[2]", "sharing.senders[2]"],
            "the bad ones are named by their place"
        );
        Ok(())
    }

    /// A folder of its own for a test's settings file.
    fn folder(tag: &str) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("strobe-prefs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// The text `change` makes of the default preferences.
    fn changed(change: impl FnOnce(&mut Prefs)) -> Result<String> {
        let mut prefs = Prefs::default();
        change(&mut prefs);
        prefs.to_text().map_err(anyhow::Error::msg)
    }

    #[test]
    fn two_strobes_saving_to_one_file_keep_each_others_changes() -> Result<()> {
        let dir = folder("two")?;
        let file = dir.join(FILE);
        let base = changed(|_| {})?;
        let start = || Saver::start(file.clone(), Format::Preferences, base.clone());
        let (one, two) = (start(), start());
        one.save(changed(|prefs| {
            prefs.hand_load_asks = false;
            prefs.browser.favourites = vec!["a".to_string()];
        })?);
        one.finish(Duration::from_secs(5));
        two.save(changed(|prefs| {
            prefs.reduced_motion = Some(true);
            prefs.browser.favourites = vec!["b".to_string()];
        })?);
        // Its next save, on top of the merged file, keeps them too.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !std::fs::read_to_string(&file)?.contains("reduced_motion = true")
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        two.save(changed(|prefs| {
            prefs.reduced_motion = Some(true);
            prefs.browser.favourites = vec!["b".to_string()];
            prefs.interface_size = 120;
        })?);
        two.finish(Duration::from_secs(5));
        let (prefs, problem) = Prefs::load(&file);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(problem, None, "the merged file reads clean");
        assert!(!prefs.hand_load_asks, "the first one's change is kept");
        assert_eq!(
            (prefs.reduced_motion, prefs.interface_size),
            (Some(true), 120),
            "and the second one's, from both its saves"
        );
        let mut stars = prefs.browser.favourites;
        stars.sort();
        assert_eq!(stars, ["a", "b"], "and both their stars");
        Ok(())
    }

    #[test]
    fn a_save_that_fails_is_told_and_made_again_when_it_can_be() -> Result<()> {
        let dir = folder("blocked")?;
        let file = dir.join(FILE);
        // A folder where the file goes: no write can succeed.
        std::fs::create_dir(&file)?;
        let saver = Saver::start(file.clone(), Format::Preferences, String::new());
        saver.save(changed(|prefs| prefs.hand_load_asks = false)?);
        let told = || {
            strobe_diag::failure::recent(64).iter().any(|failure| {
                failure
                    .to_string()
                    .contains("your settings are not being saved")
            })
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while !told() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let was_told = told();
        std::fs::remove_dir(&file)?;
        while !file.is_file() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let (prefs, _) = Prefs::load(&file);
        saver.finish(Duration::from_secs(5));
        std::fs::remove_dir_all(&dir)?;
        assert!(was_told, "the operator hears that nothing is being saved");
        assert!(
            !prefs.hand_load_asks,
            "the change is written once it can be, with nothing changed again"
        );
        Ok(())
    }

    #[test]
    fn a_file_with_a_bad_value_is_reported_so_a_copy_is_kept() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-prefs-one-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(FILE);
        std::fs::write(&file, "theme = \"void\"\ndensity = 3\n")?;
        let (prefs, problem) = Prefs::load(&file);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(prefs.theme, "void", "the rest is used");
        assert!(
            problem.is_some_and(|problem| problem.contains("density")),
            "the dropped field is named, so the caller keeps a copy"
        );
        Ok(())
    }

    #[test]
    fn nonsense_widths_are_clamped_on_the_way_in() -> Result<()> {
        let text = "[panes.browser]\nopen = true\nwidth = 99999.0\n";
        let prefs = Prefs::from_text(text).map_err(anyhow::Error::msg)?;
        let panes = prefs.to_panes();
        assert_eq!(panes.width(Pane::Browser), Pane::Browser.max_width());
        Ok(())
    }

    #[test]
    fn a_malformed_file_loads_the_defaults_and_says_why() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-prefs-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(FILE);
        std::fs::write(&file, "this is [ not toml")?;
        let (prefs, problem) = Prefs::load(&file);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(prefs, Prefs::default(), "defaults");
        assert!(problem.is_some(), "the reason is reported");
        Ok(())
    }

    #[test]
    fn a_duplicate_key_costs_that_line_and_keeps_everything_else() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-prefs-dup-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(FILE);
        let text = "theme = \"light\"\n[fades]\nblackout_seconds = 2.0\nblackout_seconds = 3.0\n";
        std::fs::write(&file, text)?;
        let (prefs, problem) = Prefs::load(&file);
        let kept = std::fs::read_to_string(&file)?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(prefs.theme, "light", "the theme survives");
        assert_eq!(prefs.fades.blackout_seconds, 2.0, "the first value stays");
        let problem = problem.unwrap_or_default();
        assert!(problem.contains("line 4"), "names the line: {problem}");
        assert_eq!(kept, text, "the file itself is untouched");
        Ok(())
    }

    #[test]
    fn a_garbage_line_keeps_the_rest_of_the_file() -> Result<()> {
        let text = "theme = \"light\"\nthis is not toml\n[fades]\nblackout_seconds = 2.0\n";
        let (prefs, dropped) = Prefs::parse(text).map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.theme, "light", "the theme survives");
        assert_eq!(prefs.fades.blackout_seconds, 2.0, "the fade survives");
        assert_eq!(dropped.len(), 1, "one line lost: {dropped:?}");
        Ok(())
    }

    #[test]
    fn the_ai_choices_round_trip_and_hold_no_key() -> Result<()> {
        let old = Prefs::from_text("theme = \"light\"\n").map_err(anyhow::Error::msg)?;
        assert_eq!(
            old.llm,
            LlmPref::default(),
            "a file from before has the default"
        );
        let prefs = Prefs {
            llm: LlmPref {
                provider: "ollama".to_string(),
                model: "a-model".to_string(),
                base_url: "http://localhost:11434/v1".to_string(),
                max_tokens: Some(2000),
            },
            ..old
        };
        let text = prefs.to_text().map_err(anyhow::Error::msg)?;
        assert!(text.contains("[llm]"), "{text}");
        assert!(!text.contains("key ="), "no key field: {text}");
        let back = Prefs::from_text(&text).map_err(anyhow::Error::msg)?;
        assert_eq!(back.llm, prefs.llm, "what was saved is what loads");
        Ok(())
    }

    #[test]
    fn vr_choices_round_trip_and_an_old_file_has_none() -> Result<()> {
        let old = Prefs::from_text("theme = \"light\"\n[sharing]\nspout = true\n")
            .map_err(anyhow::Error::msg)?;
        assert_eq!(old.vr, VrPref::default(), "a file from before has VR off");
        assert_eq!(old.vr.mode, VrChoice::Off, "and nothing starts SteamVR");
        assert!(
            old.sharing.senders.iter().any(|s| s.enabled),
            "the rest of the old file still loads"
        );
        let prefs = Prefs {
            vr: VrPref {
                mode: VrChoice::Dome,
                scale: 1.25,
                distance: Some(6.5),
                arc: None,
                tilt: Some(-20.0),
                lift: Some(0.5),
            },
            ..Prefs::default()
        };
        let text = prefs.to_text().map_err(anyhow::Error::msg)?;
        assert!(
            text.contains("[vr]") && text.contains("mode = \"dome\""),
            "{text}"
        );
        let back = Prefs::from_text(&text).map_err(anyhow::Error::msg)?;
        assert_eq!(back.vr, prefs.vr, "what was saved is what loads");
        Ok(())
    }

    #[test]
    fn a_bad_vr_value_costs_that_value_and_nothing_else() -> Result<()> {
        let text = "[vr]\nmode = \"cube\"\nscale = 1.5\ndistance = 7.0\n";
        let (prefs, dropped) = Prefs::parse(text).map_err(anyhow::Error::msg)?;
        assert_eq!(prefs.vr.mode, VrChoice::Off, "an unknown mode is off");
        assert_eq!(prefs.vr.scale, 1.5, "the scale survives");
        assert_eq!(prefs.vr.distance, Some(7.0), "and the distance");
        assert_eq!(dropped, vec!["vr.mode".to_string()], "the mode is named");
        Ok(())
    }

    #[test]
    fn a_newer_builds_vr_keys_survive_and_nonsense_numbers_are_put_right() -> Result<()> {
        let text = "[vr]\nmode = \"sphere\"\nscale = 90.0\ndistance = -4.0\nfoveation = 2\n";
        let prefs = Prefs::from_text(text).map_err(anyhow::Error::msg)?;
        let saved = prefs.to_text().map_err(anyhow::Error::msg)?;
        assert!(
            saved.contains("foveation = 2"),
            "an unknown key is kept: {saved}"
        );
        let cleaned = prefs.vr.clone().cleaned();
        assert_eq!(cleaned.scale, 2.0, "the scale is held to its range");
        assert_eq!(cleaned.distance, Some(0.5), "and the distance");
        assert_eq!(cleaned.mode, VrChoice::Sphere, "the mode stands");
        let nan = VrPref {
            scale: f32::NAN,
            arc: Some(f32::INFINITY),
            ..VrPref::default()
        }
        .cleaned();
        assert_eq!(nan.scale, VrPref::SCALE_DEFAULT, "NaN is the default scale");
        assert_eq!(nan.arc, None, "an infinite arc follows the surface");
        Ok(())
    }

    #[test]
    fn a_missing_file_is_a_normal_first_run() {
        let (prefs, problem) = Prefs::load(Path::new("/definitely/not/here/ui.toml"));
        assert_eq!(prefs, Prefs::default(), "defaults");
        assert!(problem.is_none(), "no complaint on a first run");
    }

    #[test]
    fn the_saver_writes_the_newest_text_and_leaves_no_temporary_file() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-prefs-save-{}", std::process::id()));
        let file = dir.join(FILE);
        let saver = Saver::start(file.clone(), Format::Preferences, String::new());
        saver.save("first = 1\n".to_string());
        saver.save("second = 2\n".to_string());
        saver.finish(Duration::from_secs(5));
        let text = std::fs::read_to_string(&file)?;
        let leftovers = std::fs::read_dir(&dir)?.count();
        std::fs::remove_dir_all(&dir)?;
        assert!(text.contains("second"), "the newest save wins: {text}");
        assert_eq!(leftovers, 1, "only the real file remains");
        Ok(())
    }

    #[test]
    fn a_save_never_writes_into_another_strobes_temporary_file() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-prefs-tmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(FILE);
        // A second Strobe on this machine (or an older build) is halfway
        // through writing the same file: its temporary file is not ours to
        // truncate, or its rename would put a mix of the two in place.
        let theirs = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&theirs, "half = ")?;
        let result = write_atomically(&file, "mine = 1\n");
        let left = std::fs::read_to_string(&theirs);
        let written = std::fs::read_to_string(&file);
        std::fs::remove_dir_all(&dir)?;
        result.map_err(anyhow::Error::msg)?;
        assert_eq!(left?, "half = ", "the other writer's file is untouched");
        assert_eq!(written?, "mine = 1\n", "and ours is in place");
        Ok(())
    }

    #[test]
    fn an_unchanged_state_never_writes() {
        let mut debounce = Debounce::default();
        let start = Instant::now();
        for frame in 0..100_u32 {
            assert!(
                !debounce.note(false, start + Duration::from_millis(33) * frame),
                "frame {frame} wrote an unchanged state"
            );
        }
    }

    #[test]
    fn a_change_is_written_once_it_has_been_quiet() {
        let mut debounce = Debounce::default();
        let start = Instant::now();
        assert!(!debounce.note(true, start), "the change frame itself");
        assert!(debounce.pending(), "now waiting");
        assert!(
            !debounce.note(false, start + Duration::from_millis(100)),
            "too soon"
        );
        assert!(debounce.note(false, start + QUIET), "quiet long enough");
        assert!(!debounce.pending(), "and it is no longer pending");
    }

    #[test]
    fn a_stream_of_changes_is_written_every_so_often_not_every_frame() {
        let mut debounce = Debounce::default();
        let start = Instant::now();
        let mut writes = 0;
        // A pane drag: the state changes on every one of 600 frames (20 s).
        for frame in 0..600_u32 {
            let now = start + Duration::from_millis(33) * frame;
            if debounce.note(true, now) {
                writes += 1;
            }
        }
        assert!(writes >= 3, "a long drag must still be saved: {writes}");
        assert!(writes <= 5, "but not on every frame: {writes}");
    }

    #[test]
    fn a_save_that_never_finished_is_cleared_away_and_a_fresh_one_is_left() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-prefs-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(FILE);
        let old = dir.join(format!("{FILE}.4242.tmp"));
        let fresh = dir.join(format!("{FILE}.4343.tmp"));
        let other = dir.join(format!("{FILE}.bak"));
        for file in [&old, &fresh, &other] {
            std::fs::write(file, "x")?;
        }
        let an_hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&old)?
            .set_modified(an_hour_ago)?;
        remove_stale_temporaries(&path);
        let left = (old.exists(), fresh.exists(), other.exists());
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            left,
            (false, true, true),
            "the old temporary file goes; a fresh one and the backup stay"
        );
        Ok(())
    }
}
