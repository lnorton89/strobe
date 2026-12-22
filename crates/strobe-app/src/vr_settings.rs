// ============================================================================
// Module:       strobe_app::vr_settings
// Description:  The VR output's settings and what Settings says about it:
//               the saved choice and the run's, the command-line flags laid
//               over it, one edit at a time, the headset's state and what is
//               being sent, and the words for both. Compiled in every build,
//               so a build without VR can say so and keep the choices.
//
// Dependencies: strobe-gfx (vr: Mode, Shape); crate::prefs
// ============================================================================

//! The VR page's model (backlog M-08, D1070 to D1074).
//!
//! `saved` is what Settings chose and what `ui.toml` keeps under `[vr]`;
//! `live` is what this run uses, which is `saved` with `--vr` and its
//! options laid over it ([`VrUi::apply_flags`]). A flag wins for one run and
//! is never written back, as the sharing flags are (D573); a choice made in
//! Settings after that moves both, because the operator's hand is later than
//! the launcher's line, and the row says no flag holds it any more.
//!
//! The state ([`VrStatus`]) is written by the app from what the headset
//! code says (`crate::vr::Vr`), and only on a change, so drawing the page
//! costs nothing a frame.
//!
//! Nothing here talks to a headset. What needs one is in [`crate::vr`] and
//! `strobe_gfx::gl::xr`.

use crate::prefs::{VrChoice, VrPref};
use strobe_gfx::vr::{Mode, Shape};

/// One change Settings made to the VR choice.
#[derive(Debug, Clone, PartialEq)]
pub enum VrEdit {
    /// What the headset shows, or off.
    Mode(VrChoice),
    /// Immersive mode's eye size against the runtime's recommendation.
    Scale(f32),
    /// The surface's distance in metres; `None` for the surface's own.
    Distance(Option<f32>),
    /// The screen's arc in degrees; `None` for the default.
    Arc(Option<f32>),
    /// The dome's tilt in degrees; `None` for the default.
    Tilt(Option<f32>),
    /// The screen's lift in metres; `None` for the default.
    Lift(Option<f32>),
}

impl VrEdit {
    /// Sets this one field of `pref`.
    pub fn apply(&self, pref: &mut VrPref) {
        match *self {
            Self::Mode(mode) => pref.mode = mode,
            Self::Scale(scale) => pref.scale = scale,
            Self::Distance(distance) => pref.distance = distance,
            Self::Arc(arc) => pref.arc = arc,
            Self::Tilt(tilt) => pref.tilt = tilt,
            Self::Lift(lift) => pref.lift = lift,
        }
    }
}

/// What the command line asked of VR for this run: `--vr` and its options.
/// The same in every build, so the layering is tested without the feature.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VrFlags {
    /// `--vr`.
    pub mode: Option<Mode>,
    /// `--vr-scale`.
    pub scale: Option<f32>,
    /// `--vr-distance`.
    pub distance: Option<f32>,
    /// `--vr-arc`.
    pub arc: Option<f32>,
    /// `--vr-tilt`.
    pub tilt: Option<f32>,
    /// `--vr-lift`.
    pub lift: Option<f32>,
}

impl VrFlags {
    /// The VR flags in `cli`; none in a build without VR, which has none.
    #[cfg(feature = "vr")]
    pub fn of(cli: &crate::cli::Cli) -> Self {
        Self {
            mode: cli.vr,
            scale: cli.vr_scale,
            distance: cli.vr_distance,
            arc: cli.vr_arc,
            tilt: cli.vr_tilt,
            lift: cli.vr_lift,
        }
    }

    /// The VR flags in `cli`; none in a build without VR, which has none.
    #[cfg(not(feature = "vr"))]
    pub fn of(_cli: &crate::cli::Cli) -> Self {
        Self::default()
    }
}

/// Which choices a flag holds for this run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    /// `--vr`.
    pub mode: bool,
    /// `--vr-scale`.
    pub scale: bool,
    /// `--vr-distance`.
    pub distance: bool,
    /// `--vr-arc`.
    pub arc: bool,
    /// `--vr-tilt`.
    pub tilt: bool,
    /// `--vr-lift`.
    pub lift: bool,
}

impl Held {
    /// Whether any flag still holds a choice.
    pub fn any(self) -> bool {
        self.mode || self.scale || self.distance || self.arc || self.tilt || self.lift
    }

    /// The flag that holds the choice `edit` changes, now let go.
    fn release(&mut self, edit: &VrEdit) {
        match edit {
            VrEdit::Mode(_) => self.mode = false,
            VrEdit::Scale(_) => self.scale = false,
            VrEdit::Distance(_) => self.distance = false,
            VrEdit::Arc(_) => self.arc = false,
            VrEdit::Tilt(_) => self.tilt = false,
            VrEdit::Lift(_) => self.lift = false,
        }
    }
}

/// Making the session on the render thread holds the picture still; at or
/// over this many milliseconds the page says so.
pub const SLOW_OPEN_MS: u32 = 500;

/// Whether the headset code is in this build.
pub const BUILT: bool = cfg!(feature = "vr");

/// Whether Khronos's OpenXR loader (`openxr_loader.dll`) can be loaded.
/// Loading it starts nothing: no runtime, no SteamVR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Loader {
    /// Not looked for yet, or this build has no VR.
    #[default]
    Unchecked,
    /// It loaded.
    Found,
    /// It did not, and why.
    Missing(String),
}

/// The headset connection, as far as Strobe has got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum VrState {
    /// VR is off for this run.
    #[default]
    Off,
    /// On, and the headset has not been tried yet.
    Looking,
    /// A try failed; Strobe tries again after a wait that grows.
    Waiting {
        /// What the runtime or the loader said.
        error: String,
        /// Failed tries in a row.
        failures: u32,
    },
    /// Enough tries failed that Strobe stopped, so a machine with SteamVR
    /// and no headset does not stall the projector (D857).
    GaveUp {
        /// What the last try said.
        error: String,
        /// Failed tries in a row.
        failures: u32,
    },
    /// A session is open.
    Open {
        /// The headset, the runtime and the eye size.
        headset: String,
        /// The runtime has started the session: the headset is on and the
        /// headset paces the show.
        running: bool,
        /// How long making the session took on the render thread, in
        /// milliseconds: the picture paused that long.
        took_ms: u32,
    },
    /// The runtime ended the session (SteamVR closed, the headset lost).
    Ended,
}

/// What the headset is being sent this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Showing {
    /// No session is open.
    #[default]
    Nothing,
    /// The show is blacked out, or nothing plays: black.
    Black,
    /// The show's picture on a surface.
    Surface(Shape),
    /// Immersive mode: the playing scene, drawn once per eye.
    Eyes {
        /// Each eye's size in pixels.
        size: [i32; 2],
    },
    /// Immersive mode, but the playing scene does not ask for the eye's
    /// rays (or its eyes would not build), so it shows on the screen.
    Flat,
    /// Immersive mode, but no single scene is live (a playlist's transition,
    /// or nothing playing yet): the screen.
    Mixing,
    /// Immersive mode, with the scene's eyes still compiling: the screen.
    Compiling,
}

/// The state and what is sent, as the page shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VrStatus {
    /// The connection.
    pub state: VrState,
    /// What it carries.
    pub showing: Showing,
}

/// How a line of words should be coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Working.
    Good,
    /// Something to do or know.
    Warn,
    /// Neutral.
    Muted,
}

/// A status in words: an optional chip, and the sentence under the title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    /// The chip's word and tone; none where the control says it already.
    pub chip: Option<(Tone, &'static str)>,
    /// What it means, and what to do.
    pub text: String,
}

/// The VR output's choices and state for the Settings page.
#[derive(Debug, Clone, PartialEq)]
pub struct VrUi {
    /// What Settings chose: saved.
    pub saved: VrPref,
    /// What this run uses: `saved` and the command line.
    pub live: VrPref,
    /// Which flags still hold a choice.
    pub held: Held,
    /// Whether the loader loads. Not saved.
    pub loader: Loader,
    /// The connection and what it carries. Not saved.
    pub status: VrStatus,
    /// Whether this build has the headset code. Not saved.
    pub built: bool,
    /// The revision of the headset's state last copied here, 0 for none.
    pub seen: u64,
}

impl Default for VrUi {
    fn default() -> Self {
        Self::from_saved(VrPref::default(), BUILT)
    }
}

impl VrUi {
    /// The state for `saved`, in a build that has the headset code or not.
    pub fn from_saved(saved: VrPref, built: bool) -> Self {
        let saved = saved.cleaned();
        Self {
            live: saved.clone(),
            saved,
            held: Held::default(),
            loader: Loader::Unchecked,
            status: VrStatus::default(),
            built,
            seen: 0,
        }
    }

    /// Lays this run's flags over the saved choice, with the command line's
    /// own limits (not the sliders'). Only `live` changes (D573).
    pub fn apply_flags(&mut self, flags: &VrFlags) {
        if let Some(mode) = flags.mode {
            self.live.mode = VrChoice::of(mode);
            self.held.mode = true;
        }
        if let Some(scale) = flags.scale {
            self.live.scale = scale.clamp(*VrPref::SCALE.start(), *VrPref::SCALE.end());
            self.held.scale = true;
        }
        if let Some(distance) = flags.distance {
            self.live.distance = Some(distance.max(*VrPref::DISTANCE.start()));
            self.held.distance = true;
        }
        if let Some(arc) = flags.arc {
            self.live.arc = Some(arc.clamp(*VrPref::ARC.start(), *VrPref::ARC.end()));
            self.held.arc = true;
        }
        if let Some(tilt) = flags.tilt {
            self.live.tilt = Some(tilt.clamp(*VrPref::TILT.start(), *VrPref::TILT.end()));
            self.held.tilt = true;
        }
        if let Some(lift) = flags.lift {
            self.live.lift = Some(lift);
            self.held.lift = true;
        }
    }

    /// Settings changed one choice: it is saved and used from now on, and no
    /// flag holds it any more. Only that field moves in what the run uses,
    /// so a flag on another field stays.
    pub fn choose(&mut self, edit: &VrEdit) {
        let mut edit = edit.clone();
        // A hand-dragged value is kept inside its range.
        match &mut edit {
            VrEdit::Scale(v) => *v = clamp(*v, &VrPref::SCALE, VrPref::SCALE_DEFAULT),
            VrEdit::Distance(Some(v)) => *v = clamp(*v, &VrPref::DISTANCE, 4.0),
            VrEdit::Arc(Some(v)) => *v = clamp(*v, &VrPref::ARC, 90.0),
            VrEdit::Tilt(Some(v)) => *v = clamp(*v, &VrPref::TILT, 30.0),
            VrEdit::Lift(Some(v)) => *v = clamp(*v, &VrPref::LIFT, 0.0),
            VrEdit::Mode(_)
            | VrEdit::Distance(None)
            | VrEdit::Arc(None)
            | VrEdit::Tilt(None)
            | VrEdit::Lift(None) => {}
        }
        edit.apply(&mut self.saved);
        edit.apply(&mut self.live);
        self.held.release(&edit);
    }

    /// The loader's state once more: the app asked again.
    pub fn set_loader(&mut self, loader: Loader) {
        self.loader = loader;
    }

    /// Whether this run shows the output in a headset. A mode saved by a VR
    /// build shows nothing in a build without the headset code (D1172).
    pub fn wanted(&self) -> bool {
        self.built && self.live.mode != VrChoice::Off
    }

    /// Whether the connection can be tried again by hand: it failed, gave
    /// up or was ended, and VR is on.
    pub fn can_retry(&self) -> bool {
        self.wanted()
            && matches!(
                self.status.state,
                VrState::Waiting { .. } | VrState::GaveUp { .. } | VrState::Ended
            )
    }
}

/// `value` inside `range`, or `fallback` when it is not a number.
fn clamp(value: f32, range: &std::ops::RangeInclusive<f32>, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(*range.start(), *range.end())
    } else {
        fallback
    }
}

/// What the headset row says.
pub fn headset_words(ui: &VrUi) -> Words {
    let said = |chip, text: &str| Words {
        chip,
        text: text.to_string(),
    };
    if !ui.built {
        return said(
            Some((Tone::Muted, "Not in this build")),
            "VR is experimental and is only in a build made with --features vr; no release \
             carries it. What a build with VR saved is kept here untouched.",
        );
    }
    match (&ui.status.state, ui.live.mode) {
        (_, VrChoice::Off) | (VrState::Off, _) => said(
            None,
            "Nothing is sent to a headset. Choose what to show below to start.",
        ),
        (VrState::Looking, _) => said(
            Some((Tone::Muted, "Looking")),
            "Opening the headset through OpenXR. Start SteamVR first if it is not running.",
        ),
        (VrState::Waiting { error, failures }, _) => Words {
            chip: Some((Tone::Warn, "Not found")),
            text: format!(
                "{} Strobe tries again about every 10 s, then less often; {failures} failed \
                 so far. The show goes on without it.",
                reason(ui, error)
            ),
        },
        (VrState::GaveUp { error, failures }, _) => Words {
            chip: Some((Tone::Warn, "Gave up")),
            text: format!(
                "{} {failures} tries in a row failed, so Strobe stopped trying: opening the \
                 runtime can stall the show. Fix that, then use Try again.",
                reason(ui, error)
            ),
        },
        (
            VrState::Open {
                headset,
                running,
                took_ms,
            },
            _,
        ) => Words {
            chip: Some(if *running {
                (Tone::Good, "In use")
            } else {
                (Tone::Muted, "Connected")
            }),
            text: {
                let mut text = if *running {
                    format!("{headset}. The headset sets the frame rate while it is on.")
                } else {
                    format!(
                        "{headset}. The runtime has not started the session yet: put the headset \
                         on or wake it."
                    )
                };
                if *took_ms >= SLOW_OPEN_MS {
                    text.push_str(&format!(
                        " Opening it paused the picture for {:.1} s.",
                        f64::from(*took_ms) / 1000.0
                    ));
                }
                text
            },
        },
        (VrState::Ended, _) => said(
            Some((Tone::Warn, "Closed")),
            "SteamVR closed the session, or the headset was lost. Strobe does not open it \
             again by itself, because that would start SteamVR behind your back. Use Try \
             again when you want it back.",
        ),
    }
}

/// Why the last try failed, as a sentence: the loader row's own words, not
/// repeated, when the loader is what is missing; otherwise what the runtime
/// said, with its full stop.
fn reason(ui: &VrUi, error: &str) -> String {
    if matches!(ui.loader, Loader::Missing(_)) {
        return "The OpenXR loader is missing, so there is nothing to open (see below)."
            .to_string();
    }
    let error = error.trim();
    if error.ends_with(['.', '!', '?']) {
        error.to_string()
    } else {
        format!("{error}.")
    }
}

/// `text` as a sentence: its first letter capital.
fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// What the loader row says.
pub fn loader_words(ui: &VrUi) -> Words {
    if !ui.built {
        return Words {
            chip: None,
            text: "Not needed: this build has no VR.".to_string(),
        };
    }
    match &ui.loader {
        Loader::Unchecked => Words {
            chip: None,
            text: "Not looked for yet.".to_string(),
        },
        Loader::Found => Words {
            chip: Some((Tone::Good, "Found")),
            text: "openxr_loader.dll loads. Whether a runtime and a headset answer shows above \
                   once VR is on."
                .to_string(),
        },
        Loader::Missing(why) => Words {
            chip: Some((Tone::Warn, "Missing")),
            text: sentence(why),
        },
    }
}

/// What the headset is being sent, in words; none when nothing is.
pub fn showing_words(ui: &VrUi) -> Option<String> {
    if !matches!(ui.status.state, VrState::Open { .. }) {
        return None;
    }
    Some(match ui.status.showing {
        Showing::Nothing => "Nothing yet: the first frame has not been drawn.".to_string(),
        Showing::Black => "Black: the show is blacked out, or nothing is playing.".to_string(),
        Showing::Surface(shape) => format!(
            "The show's picture, the one Spout and NDI share, on {}.",
            match shape {
                Shape::Screen => "a screen",
                Shape::Dome => "a dome",
                Shape::Sphere => "the inside of a sphere",
            }
        ),
        Showing::Eyes { size } => format!(
            "The playing scene, drawn once for each eye around you, {} x {} pixels per eye.",
            size[0], size[1]
        ),
        Showing::Flat => {
            "The playing scene on a screen: it was not written for VR, so it has no inside to \
             draw."
                .to_string()
        }
        Showing::Mixing => {
            "The picture on a screen: a change between scenes, or nothing playing, has no single \
             scene to draw round you."
                .to_string()
        }
        Showing::Compiling => {
            "The picture on a screen while the scene's two eyes compile; they take over when \
             ready."
                .to_string()
        }
    })
}

/// The line under a choice that a flag holds, if one does.
pub fn held_words(held: bool, flag: &str) -> Option<String> {
    held.then(|| {
        format!(
            "Held by {flag} for this run. Changing it here saves your choice and lets go of the \
             flag."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_gfx::vr::Shape;

    fn on(mode: VrChoice) -> VrUi {
        let mut ui = VrUi::from_saved(VrPref::default(), true);
        ui.live.mode = mode;
        ui
    }

    #[test]
    fn a_mode_a_vr_build_saved_shows_nothing_in_a_build_without_vr() {
        let saved = VrPref {
            mode: VrChoice::Screen,
            ..VrPref::default()
        };
        assert!(
            VrUi::from_saved(saved.clone(), true).wanted(),
            "a VR build shows it"
        );
        let plain = VrUi::from_saved(saved, false);
        assert!(!plain.wanted(), "nobody sees it here");
        assert_eq!(plain.saved.mode, VrChoice::Screen, "the choice is kept");
        assert!(
            !VrUi::from_saved(VrPref::default(), true).wanted(),
            "and off is off"
        );
    }

    #[test]
    fn a_flag_wins_for_the_run_and_is_never_saved() {
        let mut ui = VrUi::from_saved(
            VrPref {
                mode: VrChoice::Dome,
                scale: 1.2,
                distance: Some(7.0),
                ..VrPref::default()
            },
            true,
        );
        ui.apply_flags(&VrFlags {
            mode: Some(Mode::Immersive),
            scale: Some(0.5),
            lift: Some(0.4),
            ..VrFlags::default()
        });
        assert_eq!(ui.live.mode, VrChoice::Immersive, "--vr wins");
        assert_eq!(ui.live.scale, 0.5, "--vr-scale wins");
        assert_eq!(ui.live.lift, Some(0.4), "--vr-lift wins");
        assert_eq!(
            ui.live.distance,
            Some(7.0),
            "a field no flag names is saved's"
        );
        assert_eq!(ui.saved.mode, VrChoice::Dome, "the saved mode is untouched");
        assert_eq!(ui.saved.scale, 1.2, "and so is the scale");
        assert_eq!(ui.saved.lift, None, "and the lift");
        assert!(
            ui.held.mode && ui.held.scale && ui.held.lift,
            "held: {:?}",
            ui.held
        );
        assert!(!ui.held.distance, "the distance is not held");
    }

    #[test]
    fn the_command_line_keeps_its_own_limits() {
        let mut ui = VrUi::default();
        ui.apply_flags(&VrFlags {
            distance: Some(0.1),
            arc: Some(900.0),
            tilt: Some(-200.0),
            scale: Some(9.0),
            lift: Some(5.0),
            ..VrFlags::default()
        });
        assert_eq!(ui.live.distance, Some(0.5), "at least half a metre");
        assert_eq!(ui.live.arc, Some(359.0), "less than a full circle");
        assert_eq!(ui.live.tilt, Some(-90.0), "no further than straight down");
        assert_eq!(ui.live.scale, 2.0, "twice the recommendation at most");
        assert_eq!(
            ui.live.lift,
            Some(5.0),
            "a lift has no limit on the command line"
        );
    }

    #[test]
    fn a_choice_in_settings_is_saved_used_and_lets_go_of_its_flag() {
        let mut ui = VrUi::default();
        ui.apply_flags(&VrFlags {
            mode: Some(Mode::Immersive),
            scale: Some(0.5),
            ..VrFlags::default()
        });
        ui.choose(&VrEdit::Mode(VrChoice::Screen));
        assert_eq!(ui.saved.mode, VrChoice::Screen, "saved");
        assert_eq!(ui.live.mode, VrChoice::Screen, "used at once");
        assert!(!ui.held.mode, "the mode flag no longer holds it");
        assert!(ui.held.scale, "the scale flag still does");
        assert_eq!(ui.live.scale, 0.5, "and its value stands");
        assert_eq!(ui.saved.scale, VrPref::SCALE_DEFAULT, "unsaved");
    }

    #[test]
    fn a_dragged_value_stays_in_range_and_a_non_number_falls_back() {
        let mut ui = VrUi::default();
        ui.choose(&VrEdit::Distance(Some(500.0)));
        assert_eq!(ui.saved.distance, Some(30.0), "clamped to the far wall");
        ui.choose(&VrEdit::Scale(f32::NAN));
        assert_eq!(ui.saved.scale, VrPref::SCALE_DEFAULT, "NaN falls back");
        ui.choose(&VrEdit::Distance(None));
        assert_eq!(ui.saved.distance, None, "None follows the surface again");
    }

    #[test]
    fn placement_follows_the_surface_unless_a_value_was_set() {
        let pref = |mode, distance| VrPref {
            mode,
            distance,
            ..VrPref::default()
        };
        assert_eq!(
            pref(VrChoice::Screen, None).placement().distance,
            4.0,
            "a screen is 4 m away"
        );
        assert_eq!(
            pref(VrChoice::Dome, None).placement().distance,
            10.0,
            "a dome is 10 m away"
        );
        assert_eq!(
            pref(VrChoice::Dome, Some(6.0)).placement().distance,
            6.0,
            "a set distance stays"
        );
        assert_eq!(
            pref(VrChoice::Immersive, None).placement().shape,
            Shape::Screen,
            "immersive falls back to the screen"
        );
    }

    #[test]
    fn a_build_without_vr_says_so_and_keeps_the_choices() {
        let ui = VrUi::from_saved(
            VrPref {
                mode: VrChoice::Dome,
                ..VrPref::default()
            },
            false,
        );
        let words = headset_words(&ui);
        assert_eq!(
            words.chip,
            Some((Tone::Muted, "Not in this build")),
            "the chip"
        );
        assert!(words.text.contains("--features vr"), "{}", words.text);
        assert_eq!(ui.saved.mode, VrChoice::Dome, "the choice is kept");
        assert!(!ui.can_retry(), "nothing to try again");
        assert_eq!(showing_words(&ui), None, "nothing is sent");
    }

    #[test]
    fn off_says_nothing_is_sent() {
        let ui = on(VrChoice::Off);
        let words = headset_words(&ui);
        assert_eq!(words.chip, None, "the switch says it already");
        assert!(words.text.starts_with("Nothing is sent"), "{}", words.text);
    }

    #[test]
    fn each_failure_has_its_reason_and_what_to_do() {
        let mut ui = on(VrChoice::Screen);
        ui.status.state = VrState::Waiting {
            error: "could not load the OpenXR loader (x).".to_string(),
            failures: 2,
        };
        let waiting = headset_words(&ui);
        assert_eq!(waiting.chip, Some((Tone::Warn, "Not found")), "chip");
        assert!(
            waiting.text.contains("loader") && waiting.text.contains("2 failed"),
            "{}",
            waiting.text
        );
        assert!(ui.can_retry(), "a failed try can be tried again");
        ui.status.state = VrState::GaveUp {
            error: "no headset found.".to_string(),
            failures: 5,
        };
        let gave_up = headset_words(&ui);
        assert_eq!(gave_up.chip, Some((Tone::Warn, "Gave up")), "chip");
        assert!(gave_up.text.contains("Try again"), "{}", gave_up.text);
        ui.status.state = VrState::Ended;
        let ended = headset_words(&ui);
        assert!(
            ended.text.contains("behind your back"),
            "says why it does not reopen: {}",
            ended.text
        );
        assert!(ui.can_retry(), "an ended session can be reopened by hand");
        ui.live.mode = VrChoice::Off;
        assert!(!ui.can_retry(), "not when VR is off");
    }

    #[test]
    fn an_open_session_says_the_headset_and_what_is_sent() {
        let mut ui = on(VrChoice::Immersive);
        ui.status = VrStatus {
            state: VrState::Open {
                headset: "Vive through SteamVR 2.0, 2016x2240 per eye".to_string(),
                running: false,
                took_ms: 40,
            },
            showing: Showing::Nothing,
        };
        let idle = headset_words(&ui);
        assert_eq!(idle.chip, Some((Tone::Muted, "Connected")), "not worn yet");
        assert!(idle.text.contains("put the headset on"), "{}", idle.text);
        ui.status.state = VrState::Open {
            headset: "Vive".to_string(),
            running: true,
            took_ms: 2300,
        };
        assert!(
            headset_words(&ui)
                .text
                .contains("paused the picture for 2.3 s"),
            "a slow open says so: {}",
            headset_words(&ui).text
        );
        assert_eq!(
            headset_words(&ui).chip,
            Some((Tone::Good, "In use")),
            "running"
        );
        let said = |ui: &VrUi, showing| {
            let mut ui = ui.clone();
            ui.status.showing = showing;
            showing_words(&ui).unwrap_or_default()
        };
        assert!(
            said(&ui, Showing::Eyes { size: [1612, 1792] }).contains("1612 x 1792"),
            "per eye"
        );
        assert!(
            said(&ui, Showing::Flat).contains("not written for VR"),
            "a flat scene"
        );
        assert!(
            said(&ui, Showing::Mixing).contains("change between scenes"),
            "a transition"
        );
        assert!(
            said(&ui, Showing::Compiling).contains("compile"),
            "compiling"
        );
        assert!(
            said(&ui, Showing::Surface(Shape::Dome)).contains("a dome"),
            "a dome"
        );
        assert!(said(&ui, Showing::Black).starts_with("Black"), "black");
    }

    #[test]
    fn the_loader_row_says_found_or_what_to_do() {
        let mut ui = on(VrChoice::Off);
        assert_eq!(loader_words(&ui).chip, None, "not looked for");
        ui.set_loader(Loader::Found);
        assert_eq!(loader_words(&ui).chip, Some((Tone::Good, "Found")), "found");
        ui.set_loader(Loader::Missing(
            "Put openxr_loader.dll beside it".to_string(),
        ));
        let missing = loader_words(&ui);
        assert_eq!(missing.chip, Some((Tone::Warn, "Missing")), "missing");
        assert!(
            missing.text.contains("openxr_loader.dll"),
            "{}",
            missing.text
        );
    }

    #[test]
    fn a_held_choice_names_its_flag() -> Result<()> {
        let said = held_words(true, "--vr-scale").ok_or_else(|| anyhow::anyhow!("no line"))?;
        assert!(said.contains("--vr-scale"), "{said}");
        assert_eq!(held_words(false, "--vr"), None, "nothing when not held");
        Ok(())
    }
}
