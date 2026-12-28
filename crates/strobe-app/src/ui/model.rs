// ============================================================================
// Module:       strobe_app::ui::model
// Description:  What the panels read each frame, and the actions they hand
//               back to the app.
//
// Dependencies: strobe-scene (ControlBank); crate::{library, console, stats,
//               import, script}; super::{state, widgets}
// ============================================================================

//! The UI's inputs and outputs.
//!
//! [`Model`] borrows from the app for one frame. Three things in it are
//! mutable: the control bank, which is the point of the inspector (the one
//! sanctioned direct write into runtime state, because the bank *is* the
//! control model and a second copy would be the fake the plan forbids); the
//! [`UiState`], which is presentation state (pane
//! visibility, the browser query) that the app owns and persists; and the
//! render-scale slider's working value, which exists so a drag does not
//! reallocate every render target on every pointer move.
//!
//! Everything else the panels want done comes back as an [`Action`], and the
//! app carries it out after the frame is painted. Widgets never reach into
//! the renderer, the audio input or the windows.

use super::state::UiState;
use super::widgets::Tone;
use crate::console::Console;
use crate::import::Status;
use crate::library::{Health, Library};
use crate::remote::Remote;
use crate::script::ScriptState;
use crate::show::Show;
use crate::show::generate::GenerateForm;
use crate::stats::FrameStats;
use strobe_audio::capture::{ChannelPick, DeviceChoice, DeviceInfo};
use strobe_io::OscSettings;
use strobe_playlist::Generated;
use strobe_scene::control::ControlBank;

/// Where a new playlist's scenes come from (D968).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistSource {
    /// The favourite scenes, in library order.
    Favourites,
    /// The scenes the browser shows now, in the order it shows them.
    Search,
}

/// Something the UI asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Load the library entry at this index (the scene becomes live).
    Load(usize),
    /// Prepare the entry at this index in the browser's preview, without
    /// changing what is live (UI_IMPLEMENTATION_PLAN section 8).
    Preview(usize),
    /// Throw away the browser's preview.
    ClosePreview,
    /// Move the staged deck's fader: how much of the staged scene the output
    /// shows, 0 to 1 (U-32, D974).
    DeckMix(f32),
    /// Lay the staged scene over the live one in this mode (D1325).
    DeckMode(crate::deck::DeckMode),
    /// The mode a mapped controller picked, by its place or a step.
    DeckModePick(strobe_io::Pick),
    /// Take the staged scene: mix it in over the manual change length and
    /// make it the live scene (U-32).
    DeckTake,
    /// Point the controls pane at the staged scene's controls, or back at
    /// the live scene's (U-34).
    DeckControls(bool),
    /// Stage the library's next scene after the staged one, or after the
    /// playing one (U-32).
    StageNext,
    /// Load the scene the last load by hand replaced, with its controls as
    /// they were (D1153).
    BackToScene,
    /// Reload the current scene from disk.
    Reload,
    /// Start the playing scene's script over, as a load would (D911).
    RestartScript,
    /// Something of the output's palettes (D1270).
    Palette(crate::colour_palettes::Act),
    /// Generate controls for the playing scene in a worker process (D202).
    GenerateControls,
    /// Stop the generate worker.
    CancelGenerate,
    /// Put the projector test card on the output and the senders, or take
    /// it away (M-11).
    ToggleTestCard,
    /// Load the scene the worker wrote.
    OpenGenerated,
    /// Save the reviewed controls into the scene they were made for, with
    /// backups of what they replace (D488).
    SaveGeneratedToScene,
    /// Delete the scene the worker wrote.
    DiscardGenerated,
    /// Put the worker's result away.
    DismissGenerated,
    /// Open a scene in the Editor: the library entry by name, or the
    /// playing scene when `None` (D204).
    OpenEditor(Option<String>),
    /// Write these tags into a library scene's `scene.json` (D205): the
    /// playing one, the one just imported, or one selected in the browser
    /// (D264).
    SetSceneTags {
        /// The scene's library name.
        scene: String,
        /// Its tags, replacing the ones it has.
        tags: Vec<String>,
    },
    /// Save the playing scene's live frame as its thumbnail (D222).
    CaptureThumbnail,
    /// Render a thumbnail for every scene without a picture (D547).
    MakeThumbnails,
    /// Copy this scene folder (one of Synesthesia's, which Strobe only
    /// reads) into the person's own library under a free name, then rescan
    /// and select the copy, or carry on playing from it (D271).
    CopyToLibrary(std::path::PathBuf),
    /// Copy the operator's own scenes and presets from the older version's
    /// folder found beside this one (D1202). Copies only; nothing there
    /// changes and nothing here is replaced.
    CarryOver,
    /// List Synesthesia's scenes in the library where it is installed, or
    /// not (D271). Applied at once and saved.
    SetShowSynesthesia(bool),
    /// The "Import precision" setting (I-10): half-float feedback buffers
    /// in the imports made from now on, or Shadertoy's 32-bit. Applied at
    /// once and saved.
    SetImportHalfPrecision(bool),
    /// Make the same setting edit to several cues (D230).
    EditCues {
        /// The cues, as authored.
        ats: Vec<crate::show::edit::At>,
        /// The change.
        edit: crate::show::edit::CueEdit,
    },
    /// Import a Shadertoy shader (a URL, an id or a file) and add it as a
    /// cue after this one (D229).
    ImportCueAfter {
        /// The cue it goes after.
        at: crate::show::edit::At,
        /// What was typed.
        text: String,
    },
    /// A macro's key went down or up (D228).
    MacroKey {
        /// The macro.
        id: u32,
        /// Down, or up.
        down: bool,
    },
    /// Show this picture or folder of pictures behind `syn_Media`, or give
    /// each scene its own back with `None` (D217).
    SetMedia(Option<std::path::PathBuf>),
    /// Change one cue of the loaded playlist (D213).
    EditCue {
        /// The cue, as authored.
        at: crate::show::edit::At,
        /// The change.
        edit: crate::show::edit::CueEdit,
    },
    /// Replace the edited playlist with its file, which changed on disk.
    ReloadPlaylistFromDisk,
    /// Take back the edits a crash left in the playlist's autosave (D943).
    RecoverPlaylistEdits,
    /// Throw the autosave away.
    DiscardPlaylistRecovery,
    /// Give a command this shortcut, or none (D208). `steal` takes it from
    /// a command that holds it, which is then left with none.
    SetHotkey {
        /// The command.
        command: crate::commands::CommandId,
        /// The new chord; `None` for no shortcut.
        chord: Option<crate::commands::Chord>,
        /// Take the chord from its holder.
        steal: bool,
    },
    /// Put a command back on its default shortcut.
    ResetHotkey(crate::commands::CommandId),
    /// Pin a control as a Performance Macro, or unpin its macro (D210).
    PinMacro {
        /// The control's name.
        name: String,
        /// A meta control rather than one of the scene's.
        meta: bool,
        /// Pin (`true`) or unpin.
        pin: bool,
    },
    /// Write the Editor's unsaved files.
    EditorSave,
    /// Write them and load the scene again.
    EditorSaveReload,
    /// Throw away the Editor's unsaved edits.
    EditorRevert,
    /// Put the active file's backup text in the Editor.
    EditorRestoreBackup,
    /// List the scene folder again.
    RescanLibrary,
    /// Step to the next scene in the library.
    NextScene,
    /// Step to the previous scene in the library.
    PrevScene,
    /// Hold or resume the cue. With a playlist loaded this freezes the
    /// cue's clock; without one there is nothing to hold and the app says
    /// so.
    ToggleHold,
    /// Stop the free-running scene on its frame, or let it run (D1342).
    TogglePause,
    /// Draw one frame of a paused scene.
    StepFrame,
    /// Hold the cue (or release it) whatever it is now (D941).
    SetHold(bool),
    /// Load the playlist file at this path (the LIST pane's field).
    LoadPlaylist(String),
    /// Open the system's file or folder dialog for this purpose (D470).
    /// The app runs it off the frame loop and acts on the answer.
    Browse(crate::picker::Purpose),
    /// Unload the playlist and go back to library order.
    UnloadPlaylist,
    /// Add 30 seconds to the current cue.
    ExtendCue,
    /// Start the current cue again.
    RestartCue,
    /// Go to the first cue of the next section.
    SkipSection,
    /// Record control moves into the cue that is playing, or stop (D1300).
    RecordMoves,
    /// Forget the moves recorded into the cue that is playing.
    ClearMoves,
    /// Go to this timeline cue.
    JumpToCue(usize),
    /// Make this timeline cue the next one, without cutting to it (U-23).
    PlayNextCue(usize),
    /// Run the Generate dialog's form and show the result as a preview.
    GeneratePreview,
    /// Add the previewed section to the playlist.
    GenerateCommit,
    /// Write the playlist to its file.
    SavePlaylist,
    /// Black the output out or bring it back.
    SetBlackout(bool),
    /// Black the output out or bring it back, fading over the Blackout fade
    /// length (a couple of seconds when that is a cut): the mapped
    /// `blackout_fade_on` and `blackout_fade_off` (U-18).
    SetBlackoutFade(bool),
    /// Apply this render scale.
    SetRenderScale(f32),
    /// Show or hide the output window. The scene keeps rendering either way.
    SetOutputVisible(bool),
    /// Toggle borderless fullscreen on the output window (showing it first
    /// if it is hidden).
    ToggleFullscreen,
    /// Keep the output window above every other window while it is not
    /// fullscreen, or stop. Shows it first if it is hidden (D1356).
    KeepOnTop(crate::prefs::OnTop),
    /// Put the two windows side by side, or the output in a corner (D1368).
    ArrangeWindows(crate::placement::Arrange),
    /// Move the output window to the monitor at this index.
    MoveToMonitor(usize),
    /// Empty the console.
    ClearConsole,
    /// Capture from this audio input.
    SelectAudioInput(DeviceChoice),
    /// List the capturable audio devices again.
    RefreshAudioDevices,
    /// Set the gain on audio levels and hits.
    SetReactivity(f32),
    /// Set the gain on the audio time clocks.
    SetAudioSpeed(f32),
    /// Read these channels of the audio input (P-22); saved for the device.
    SetAudioChannels(ChannelPick),
    /// Delay the audio against the picture by this many seconds (P-22);
    /// saved for the device.
    SetAudioDelay(f32),
    /// Take the tempo from here (P-20).
    SetTempoSource(crate::audio::TempoSource),
    /// Hold the tempo at this many BPM (D1364).
    SetManualTempo(f32),
    /// Take one step with the tempo (D1364).
    StepTempo(crate::audio::TempoStep),
    /// Round a tapped tempo to a whole BPM, or keep it as tapped (D1364).
    SetRoundTaps(bool),
    /// Prefer this octave of the tempo (P-25).
    SetTempoReading(strobe_audio::TempoReading),
    /// Answer levels and hits like this (D1230).
    SetAudioResponse(strobe_audio::response::Response),
    /// Put the frequency window here (D1330).
    SetAudioWindow(strobe_audio::Window),
    /// Put one edge of it at this share of the way from its lowest to its
    /// highest frequency: a mapped fader or OSC (D1331).
    SetAudioWindowEdge(strobe_audio::window::Edge, f32),
    /// Call drops and breakdowns this readily.
    SetDropSensitivity(strobe_audio::response::Sensitivity),
    /// Call new songs this readily.
    SetSongSensitivity(strobe_audio::response::Sensitivity),
    /// Register a tap-tempo tap.
    TapTempo,
    /// A new song started, says the operator (D489).
    NewSong,
    /// Put the playing scene's controls back to the state before the last
    /// sweep, preset or fav recall; with none left and no playlist, back to
    /// the scene before the last hand load (U-20, D968).
    UndoControls,
    /// Turn adaptive resolution on or off.
    SetAdaptive(bool),
    /// Share the output as this says, through Spout and NDI, and save it
    /// (D573).
    SetSharing(super::state::SharingEdit),
    /// Prerender the library's scenes, or stop and let them go (D542).
    /// Applied at once and saved.
    SetPrerender(bool),
    /// Change the VR output as this says, and save it (M-08). Applied at once
    /// where the headset code is built in.
    SetVr(crate::vr_settings::VrEdit),
    /// Try the headset again now: it failed, gave up or was closed by the
    /// runtime (M-08).
    RetryVr,
    /// Import this file path, Shadertoy id or URL.
    Import(String),
    /// Replace the scene the import panel is asking about.
    ConfirmReplace,
    /// Leave the existing scene alone.
    CancelReplace,
    /// Start or stop the browser listener.
    SetImportListener(bool),
    /// List this folder's scenes after the library folder's own (D538).
    /// Checked by the app, applied at once and saved when it is added.
    AddSceneFolder(String),
    /// Stop listing the scene folder at this place in Settings' list
    /// (D538). Its scenes stay where they are.
    RemoveSceneFolder(usize),
    /// Watch this folder for new Shadertoy exports and scene folders, or
    /// stop (D712). Checked by the app, applied at once and saved only when
    /// accepted.
    SetDropFolder {
        /// The folder, as typed.
        folder: String,
        /// Watch it.
        enabled: bool,
    },
    /// Quit the app (the control window is the app, D96).
    Quit,
    /// Draw Strobe's title bar (true) or the system's (false).
    SetCustomTitleBar(bool),
    /// Dismiss the scene-failure banner.
    DismissFailure,
    /// Dismiss the notice banner: a no, if it offers something.
    DismissNotice,
    /// Take the notice banner down because its offer was taken.
    CloseNotice,
    /// The warnings counted in the title bar were seen (U-24).
    AckWarnings,
    /// Apply these OSC settings (and save them).
    SetOsc(OscSettings),
    /// Open MIDI input devices at all, or none.
    SetMidiEnabled(bool),
    /// Send MIDI mappings' controls back to their devices (D257).
    SetMidiFeedback(bool),
    /// Use or ignore one MIDI device, by its key.
    SetMidiDevice(String, bool),
    /// List the MIDI ports again now.
    RescanMidi,
    /// Listen to game controllers, or stop.
    SetPadsEnabled(bool),
    /// Use the game controller with this key, or stop using it.
    SetPad(String, bool),
    /// Save the controls as a preset of this name in the scene folder.
    SavePreset(String),
    /// Recall a preset of the playing scene.
    RecallPreset(String),
    /// Delete a preset file of the playing scene.
    DeletePreset(String),
    /// Rename a preset of the playing scene (P-07).
    RenamePreset {
        /// Its name now.
        from: String,
        /// The new name.
        to: String,
    },
    /// Store the playing scene (and its active preset) in fav slot `n`,
    /// counted from 0.
    StoreFav(usize),
    /// Add these library scenes (by name) to the loaded playlist after the
    /// selected cue, or at its end (U-31).
    AddScenesToPlaylist(Vec<String>),
    /// Load a new playlist of these library scenes, one cue each (U-31).
    NewPlaylistFrom(Vec<String>),
    /// Load a new playlist of what the library shows: the favourites, or
    /// the scenes the current search and filter leave (U-23, U-31, D968).
    NewPlaylistFromView(PlaylistSource),
    /// Empty fav slot `n`.
    ClearFav(usize),
    /// Put fav slot `slot` back as it was: the undo of a store (U-31).
    RestoreFav {
        /// The slot, counted from 0.
        slot: usize,
        /// What it held; `None` for a slot that was empty.
        previous: Option<strobe_scene::preset::Fav>,
    },
    /// Recall fav slot `n`.
    RecallFav(usize),
    /// Run a command from the command table by its id (a macro or the MAP
    /// pane's test button; keys, MIDI and OSC reach the same place).
    RunCommand(String),
    /// Default or randomize a bank, a group or a control (Synesthesia's
    /// `/default` and `/random`, D247).
    ControlAction(strobe_io::ControlAction),
    /// Start or stop the LAN remote (D254). Stop drops every phone at once.
    SetLanRemote(bool),
    /// Turn projector control on or off (D502).
    SetProjectorControl(bool),
    /// Serve the projector web page from Strobe, or stop.
    SetProjectorWeb(bool),
    /// Switch `target` (`all` or a projector's key) on or off.
    ProjectorPower {
        /// `all` or a key.
        target: String,
        /// On, or off.
        on: bool,
    },
    /// Read every projector's status now.
    RefreshProjectors,
    /// Check and save the Connections form.
    SaveProjectors,
    /// Put the Connections form back to what is saved.
    RevertProjectors,
    /// Explicit full desktop permission on the host, only for this run.
    SetDesktopAccess(bool),
    /// Connect using Settings' desktop address and one-time pairing code.
    ConnectDesktop,
    /// Leave the remote desktop and return to this instance's UI.
    DisconnectDesktop,
    /// Open Settings at the form for controlling another Strobe, with its
    /// address field focused: the command palette's "Control another
    /// Strobe", and a failed connection's retry. Any viewer still on screen
    /// is closed first.
    ControlAnotherDesktop,
    /// Approve or deny a phone or desktop that asked to pair (D468, D469).
    DecideRemotePairing {
        /// The request.
        id: u64,
        /// Approve (`true`) or deny.
        approve: bool,
    },
    /// Revoke one paired device, by its id.
    RevokeRemoteClient(String),
    /// Revoke every paired device.
    RevokeAllRemoteClients,
}

/// What the performance readouts and the adaptive toggle show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerfPanel {
    /// Whether adaptive resolution is switched on.
    pub adaptive: bool,
    /// Whether the GPU can be timed on this context at all.
    pub has_timer: bool,
    /// Smoothed GPU milliseconds per frame, once measured.
    pub gpu_ms: Option<f32>,
    /// The per-frame budget in milliseconds.
    pub budget_ms: f32,
    /// The render scale in force.
    pub scale: f32,
    /// Whether the computer's display is on, which sets the frame rate
    /// Windows composes at (D1167).
    pub display: crate::display_wake::Reading,
}

/// The audio settings panel's inputs.
pub struct AudioPanel<'a> {
    /// The status line: which source is active, and on which device.
    pub source: &'a str,
    /// Whether a live capture is the active source.
    pub live: bool,
    /// Whether anything is playing, rather than an empty room (D1227).
    pub playing: bool,
    /// How levels and hits answer (D1230).
    pub response: &'a mut strobe_audio::response::Response,
    /// The frequency window, as set (D1330).
    pub window: strobe_audio::Window,
    /// Its level and its hits in the latest frame.
    pub window_now: [f32; 2],
    /// `syn_Spectrum` of the latest frame.
    pub spectrum: &'a [[f32; 4]],
    /// The rate the latest frame's spectrum was taken at, 0 when no
    /// analyser made it.
    pub sample_rate: f32,
    /// How readily a drop or a breakdown is called.
    pub drops: strobe_audio::response::Sensitivity,
    /// How readily a new song is called.
    pub songs: strobe_audio::response::Sensitivity,
    /// Whether capture was asked for (`--audio synthetic` says no).
    pub can_capture: bool,
    /// Capturable devices: inputs, on Windows and Linux outputs for loopback,
    /// and on Linux applications.
    pub devices: &'a [DeviceInfo],
    /// The device chosen.
    pub choice: &'a DeviceChoice,
    /// Reactivity slider's value.
    pub reactivity: &'a mut f32,
    /// Audio-speed slider's value.
    pub speed: &'a mut f32,
    /// The tempo in the latest frame.
    pub bpm: f32,
    /// The input's raw RMS in the latest frame (not auto-gained), 0 when
    /// nothing arrives: what the Diagnostics card shows as the input level,
    /// so a dead microphone does not pass for a live one.
    pub input_rms: f32,
    /// The channels read (P-22).
    pub channels: ChannelPick,
    /// The audio delay in seconds (P-22).
    pub delay: &'a mut f32,
    /// Where the tempo comes from (P-20).
    pub tempo_source: crate::audio::TempoSource,
    /// The tempo held while the source is Manual (D1364).
    pub manual_bpm: f32,
    /// Whether a tapped tempo is rounded to a whole BPM (D1364).
    pub round_taps: bool,
    /// Which octave of the tempo is preferred (P-25).
    pub tempo_reading: strobe_audio::TempoReading,
    /// The tempo a MIDI clock is sending, if one is (P-20).
    pub midi_bpm: Option<f32>,
}

/// The browser listener's row in the import panel.
pub struct ListenerPanel<'a> {
    /// Whether the person has it switched on.
    pub enabled: bool,
    /// One line: where it listens, or why it does not.
    pub state: &'a str,
    /// Whether `state` is an error.
    pub failed: bool,
    /// The token to paste into the userscript, once the listener has one.
    pub token: Option<&'a str>,
}

/// The LAN remote, for Settings and the title bar.
pub struct LanPanel<'a> {
    /// Host opt-in for full desktop access, separate from phone commands.
    pub desktop_enabled: bool,
    /// Native controller connection form and status.
    pub controller: &'a mut crate::desktop::Controller,
    /// What it is doing, made by the app this frame.
    pub view: &'a crate::lan::LanView,
    /// The address field.
    pub address: &'a mut String,
    /// The port field.
    pub port: &'a mut String,
    /// Other Strobes on the LAN, while Settings shows Remote (D468).
    pub found: &'a [strobe_remote::discovery::Found],
}

/// Projector power, for Settings > Projectors.
pub struct ProjectorPanel<'a> {
    /// What it is doing, made by the app this frame.
    pub view: &'a crate::projectors::ProjectorView,
    /// The Connections form and the Off confirmation.
    pub form: &'a mut crate::projectors::Form,
}

/// The import panel's inputs.
pub struct ImportPanel<'a> {
    /// The path/id field.
    pub text: &'a mut String,
    /// The result line.
    pub status: &'a Status,
    /// The scene the panel is asking whether to replace.
    pub replace_title: Option<&'a str>,
    /// An import is queued or running.
    pub busy: bool,
    /// A file is being dragged over the window.
    pub drop_hover: bool,
    /// The browser listener.
    pub listener: ListenerPanel<'a>,
    /// The playing scene is the one this pane just imported, so it may
    /// offer "Generate controls" for it (U-03, D246).
    pub imported_playing: bool,
    /// The library entry this pane last imported, playing or not, so it can
    /// be tagged here (D264).
    pub imported: Option<usize>,
    /// A generate-controls worker is running.
    pub generating: bool,
    /// What the last import or batch did, shader by shader (D712).
    pub results: &'a [crate::import::ResultItem],
}

/// A texture of the scene's output, for a preview.
#[derive(Debug, Clone, Copy)]
pub struct Preview {
    /// The registered texture.
    pub texture: egui::TextureId,
    /// Width over height of the rendered frame.
    pub aspect: f32,
    /// The render resolution, for the readout.
    pub size: [i32; 2],
}

/// The scene the browser is previewing without playing it.
#[derive(Debug, Clone, Copy)]
pub struct ScenePreview<'a> {
    /// Its library index.
    pub index: usize,
    /// Its name.
    pub name: &'a str,
    /// Its picture.
    pub image: Preview,
}

/// The staged scene's own controls, pointed at by the toggle on the deck
/// strip (U-34, D976): the controls pane edits this bank in place of the
/// live scene's, and nothing else (mappings, macros, the meta controls)
/// moves off the live scene.
#[derive(Debug)]
pub struct StagedControls<'a> {
    /// The staged scene's library index.
    pub index: usize,
    /// Its name.
    pub name: &'a str,
    /// Its controls.
    pub bank: &'a mut ControlBank,
}

/// The staged deck: how the staged scene stands against the output (U-32).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckPanel {
    /// How much of the staged scene the output shows, 0 to 1.
    pub mix: f32,
    /// How it is laid over the live scene.
    pub mode: crate::deck::DeckMode,
    /// A Take is running the fader.
    pub taking: bool,
    /// The staged scene alone is held over a playlist (D977).
    pub held: bool,
    /// The controls pane is pointed at the staged scene (U-34).
    pub controls_staged: bool,
    /// The fader can mix: a scene is live and nothing else is changing it.
    pub can_mix: bool,
    /// A playlist is loaded. Take holds the staged scene over it while the
    /// fader can mix, and is a hand load that ends it when it cannot.
    pub playlist: bool,
    /// Why the fader cannot mix, when it cannot.
    pub reason: &'static str,
}

impl Default for DeckPanel {
    fn default() -> Self {
        Self {
            mix: 0.0,
            mode: crate::deck::DeckMode::Mix,
            taking: false,
            held: false,
            controls_staged: false,
            can_mix: false,
            playlist: false,
            reason: "",
        }
    }
}

/// The playlist cue the transport is on, when a playlist is loaded.
#[derive(Debug, Clone, Copy)]
pub struct CueTransport<'a> {
    /// Position in the timeline, from 0.
    pub index: usize,
    /// How many cues the timeline has.
    pub total: usize,
    /// The section it is in.
    pub section: &'a str,
    /// Seconds the cue has played.
    pub elapsed: f32,
    /// Seconds until it ends, or `None` when only a person ends it.
    pub remaining: Option<f32>,
    /// The cue's clock is frozen.
    pub held: bool,
    /// Control moves are being recorded into it (D1300).
    pub recording: bool,
    /// How far the transition into this cue has got, 0 to 1.
    pub transition: Option<f32>,
    /// Seconds until an anchored start, while the show waits for it.
    pub waiting: Option<f32>,
}

/// The transport strip's inputs.
#[derive(Debug, Clone, Copy)]
pub struct TransportPanel<'a> {
    /// The playing scene's name.
    pub now: Option<&'a str>,
    /// The scene a Next press would load: the playlist's next cue, or the
    /// next in library order when there is no playlist.
    pub next: Option<&'a str>,
    /// The next cue's note, drawn beside NEXT (P-15).
    pub next_note: Option<&'a str>,
    /// The playlist cue, when a playlist is loaded.
    pub cue: Option<CueTransport<'a>>,
    /// The playing scene's clock, in seconds.
    pub scene_time: f32,
    /// Whether the output is blacked out.
    pub blackout: bool,
    /// Whether the scene is paused (D1342).
    pub paused: bool,
    /// Whether it could be paused now.
    pub can_pause: bool,
    /// Whether there is more than one scene to step through.
    pub can_step: bool,
    /// The scene the last load by hand replaced, which Back loads again
    /// (D1153); `None` with a playlist loaded.
    pub back: Option<&'a str>,
    /// Whether Next and Previous follow a narrowed or reordered browser
    /// rather than the whole library in its own order (U-22).
    pub browsed: bool,
}

/// What the LIST pane keeps between frames. Presentation state: none of it
/// is saved.
#[derive(Debug, Default)]
pub struct PlaylistUi {
    /// The load field.
    pub path: String,
    /// The Generate dialog is open.
    pub generate_open: bool,
    /// The Generate dialog's fields.
    pub form: GenerateForm,
    /// The last Generate preview, or why there is none.
    pub preview: Option<Result<Generated, String>>,
    /// The scenes the last preview's exclude field left out, and why
    /// (D264).
    pub excluded: Vec<(String, strobe_playlist::Why)>,
    /// The row highlighted in the timeline.
    pub selected: Option<usize>,
    /// More rows Ctrl-clicked into the selection (D230); the card's setting
    /// edits go to these too.
    pub also: Vec<usize>,
    /// The current cue the list last scrolled to, so it scrolls once per
    /// cue rather than fighting a person who scrolled away.
    pub scrolled_to: Option<usize>,
    /// The last load's outcome: whether it is an error, and the message.
    pub status: Option<(bool, String)>,
    /// The playlist differs from its file.
    pub dirty: bool,
    /// The selected cue's fields while they are edited (D213).
    pub cue: CueDraft,
    /// The playlist's file changed on disk while the playlist had unsaved
    /// edits: the path, so the pane can offer to reload it.
    pub external_change: Option<String>,
    /// The playlist's file has newer unsaved edits beside it from a run
    /// that ended without a Save: the path, so the pane can offer them.
    pub recovery: Option<String>,
}

impl PlaylistUi {
    /// Forgets the selected cues, the card's draft and the scroll position:
    /// they are row numbers in a playlist that has just been replaced, and
    /// would put the next edit on cues nobody picked.
    pub fn forget_cues(&mut self) {
        self.selected = None;
        self.also.clear();
        self.cue.for_cue = None;
        self.scrolled_to = None;
    }

    /// Shift-click: selects every cue from the selected one (the anchor,
    /// which stays the card's cue) to `to`, either way round, so a run of
    /// cues is edited together without a click on each (U-07). With no
    /// anchor it selects `to` alone.
    pub fn select_range(&mut self, to: usize) {
        let Some(anchor) = self.selected else {
            self.selected = Some(to);
            self.also.clear();
            return;
        };
        let (low, high) = (anchor.min(to), anchor.max(to));
        self.also = (low..=high).filter(|index| *index != anchor).collect();
    }

    /// Ctrl+A over the cue list: every one of `total` cues. The card's cue
    /// stays the one selected, or the first when none was.
    pub fn select_all(&mut self, total: usize) {
        if total == 0 {
            return;
        }
        let anchor = self.selected.filter(|index| *index < total).unwrap_or(0);
        self.selected = Some(anchor);
        self.also = (0..total).filter(|index| *index != anchor).collect();
    }
}

/// The cue card's fields, as typed. Refilled from the cue whenever another
/// cue is selected or the playlist changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CueDraft {
    /// The cue these fields were filled from, and the rows' revision.
    pub for_cue: Option<(crate::show::edit::At, u64)>,
    /// The other selected rows these fields were filled for (D714): a
    /// field the selection differs in starts empty.
    pub for_also: Vec<usize>,
    /// The length, as typed (`3m`, `32 bars`); empty to inherit.
    pub length: String,
    /// The transition's kind.
    pub transition: crate::show::generate::TransitionChoice,
    /// The shader transition the cue carries, which the card cannot edit:
    /// shown as it is and written back by Set unless another kind is chosen.
    pub shader: Option<std::path::PathBuf>,
    /// The transition's length.
    pub transition_length: String,
    /// The preset's name; empty for none.
    pub preset: String,
    /// The cue's media path; empty for none (D217).
    pub media: String,
    /// The palette's name; empty to inherit (D1272).
    pub palette: String,
    /// A Shadertoy URL or id to import and add after the cue (D229).
    pub shadertoy: String,
}

/// Where the picture behind `syn_Media` comes from (D217).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFrom {
    /// The scene's own `MEDIA`, or nothing for a scene without one.
    Scene,
    /// The playing cue's `media`.
    Cue,
    /// The operator's choice.
    Chosen,
}

/// The Inspector's media row.
#[derive(Debug, Clone, Copy)]
pub struct MediaPanel<'a> {
    /// What shows, or is on its way; `None` for nothing.
    pub showing: Option<&'a std::path::Path>,
    /// Where that comes from.
    pub from: MediaFrom,
    /// Whether it is still decoding.
    pub loading: bool,
    /// Whether the scene reads `syn_Media` at all.
    pub read: bool,
    /// Whether the operator has chosen media, which shows wherever a cue
    /// names none.
    pub chosen: bool,
}

/// The LIST pane's inputs.
pub struct PlaylistPanel<'a> {
    /// The pane's own state.
    pub ui: &'a mut PlaylistUi,
    /// The playlist being played, if one is loaded.
    pub show: Option<&'a Show>,
}

/// What a new mapping or macro is being made of, in the MAP pane's form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AddKind {
    /// A control of the playing scene.
    #[default]
    SceneControl,
    /// A meta control.
    Meta,
    /// A transport or window command.
    Command,
    /// A playlist cue number.
    Cue,
    /// A fav slot.
    Fav,
    /// A preset of the playing scene.
    Preset,
    /// An existing Performance Macro.
    Macro,
    /// The staged deck's fader (U-32).
    Deck,
    /// The staged deck's blend mode (D1327).
    DeckMode,
    /// The frequency window's low edge (D1331).
    WindowLow,
    /// Its high edge.
    WindowHigh,
}

/// The MAP pane's "add" form.
#[derive(Debug, Default, Clone)]
pub struct AddForm {
    /// The form is open.
    pub open: bool,
    /// What kind of target.
    pub kind: AddKind,
    /// The control, command or preset name, or the cue or slot number.
    pub text: String,
    /// The component for a pad or colour, from 0.
    pub component: u8,
    /// Make a macro for it instead of a mapping.
    pub as_macro: bool,
}

/// What the MAP pane keeps between frames. Presentation state: none of it
/// is saved.
#[derive(Debug, Default)]
pub struct MapUi {
    /// The mapping row whose options are open.
    pub selected: Option<usize>,
    /// The macro row whose options are open.
    pub selected_macro: Option<u32>,
    /// The unreadable macro whose deletion waits for a second click: the
    /// one copy of a macro a newer version wrote is not lost to a slip
    /// (D713).
    pub confirm_forget: Option<usize>,
    /// The macro whose deletion waits for a second press. A row's buttons
    /// are laid out right to left, so Delete is the Tab stop beside Move
    /// later, and a stray Enter there must not lose the macro (U-04).
    pub confirm_remove: Option<u32>,
    /// The mapping whose deletion waits for a second press, as a macro's
    /// does (U-19).
    pub confirm_mapping: Option<usize>,
    /// What learn was armed for when last seen, when it was first seen
    /// (seconds of egui time) and whether the MAP pane was showing then:
    /// learn that is left armed times out, and is dropped when the pane it
    /// was armed from is left (U-19).
    pub learn_seen: Option<(strobe_io::engine::Armed, f64, bool)>,
    /// The egui frame the pane was last drawn in: a pane that was away
    /// (closed, or another page showing) takes its armed deletions back.
    pub drawn_frame: u64,
    /// The search box.
    pub search: String,
    /// The OSC port field while it is being edited.
    pub port_text: String,
    /// The feedback host field while it is being edited.
    pub feedback_host_text: String,
    /// The feedback port field while it is being edited.
    pub feedback_port_text: String,
    /// The add form.
    pub add: AddForm,
    /// The preset name field of the controls pane.
    pub preset_name: String,
    /// The preset whose delete button was clicked once, and the scene it
    /// belongs to: the second click deletes (P-07). The scene is part of it
    /// because two scenes can each have a "Default".
    pub delete_armed: Option<(Option<String>, String)>,
    /// The filled fav slot whose "store here" was pressed once: the second
    /// press replaces it (U-31, D927).
    pub fav_armed: Option<usize>,
    /// The macro waiting for its key to be pressed (D228).
    pub key_capture: Option<u32>,
    /// Why the last key offered to a macro was refused.
    pub key_problem: Option<String>,
}

/// Show control, for the MAP pane, the macro strip and the preset row.
pub struct RemotePanel<'a> {
    /// The pane's own state.
    pub ui: &'a mut MapUi,
    /// The mapper, the devices, the fav slots and the activity log.
    pub remote: &'a mut Remote,
    /// The playing scene's preset names.
    pub presets: &'a [String],
    /// The preset last recalled or saved.
    pub active_preset: Option<&'a str>,
    /// The playing scene's library name, for fav slots.
    pub scene_name: Option<&'a str>,
    /// The keyboard shortcuts in force.
    pub bindings: &'a crate::commands::Bindings,
}

/// A scene that did not load.
#[derive(Debug, Clone, Copy)]
pub struct FailurePanel<'a> {
    /// Which scene.
    pub scene: &'a str,
    /// The first lines of why.
    pub summary: &'a str,
    /// The scene still playing, if there is one.
    pub kept: Option<&'a str>,
}

/// A banner that is not a failure: a recovered context, say.
#[derive(Debug, Clone, Copy)]
pub struct NoticePanel<'a> {
    /// How serious.
    pub tone: Tone,
    /// What to say.
    pub text: &'a str,
    /// A button that does what the notice suggests, beside Dismiss.
    pub offer: Option<Offer<'a>>,
}

/// A notice's button: what it says, and the action it asks for (D271's
/// "Copy to my library" on a refused write).
#[derive(Debug, Clone, Copy)]
pub struct Offer<'a> {
    /// The button's label.
    pub label: &'a str,
    /// What a click asks the app for.
    pub action: &'a Action,
}

/// The warnings not yet acknowledged, for the title bar (U-24).
#[derive(Debug, Clone, Copy, Default)]
pub struct WarningsPanel<'a> {
    /// How many.
    pub unseen: u32,
    /// The latest one's words, as the tooltip.
    pub latest: &'a str,
}

/// Everything the panels need for one frame.
pub struct Model<'a> {
    /// Presentation state: panes, the browser query. Persisted by the app.
    pub ui: &'a mut UiState,
    /// The scenes on disk.
    pub library: &'a Library,
    /// What is known of each scene's health, parallel to the library.
    pub health: &'a [Health],
    /// Bumped whenever the library or its health changes, so the browser
    /// knows when to refilter.
    pub library_rev: u64,
    /// `(finished, total)` while thumbnails are being rendered (D547).
    pub thumbnails: Option<(usize, usize)>,
    /// Why the last library scan failed, if it did.
    pub scan_error: Option<&'a str>,
    /// The library entry currently playing.
    pub playing: Option<usize>,
    /// The playing scene's title, from its definition.
    pub scene_title: &'a str,
    /// Whether the playing scene changes its look on a new song (its
    /// `HARD_TRANSITIONS` or `SMOOTH_TRANSITIONS`, D489).
    pub scene_transitions: bool,
    /// The playing scene's controls.
    pub controls: Option<&'a mut ControlBank>,
    /// The staged scene's controls, while the deck strip's toggle points
    /// the controls pane at them (U-34).
    pub staged_controls: Option<StagedControls<'a>>,
    /// What the playing scene shows behind `syn_Media` (D217).
    pub media: Option<MediaPanel<'a>>,
    /// The output-wide meta controls of the playing scene's session (D180).
    pub meta: Option<&'a mut ControlBank>,
    /// The palettes the output can be put into, and the picker's state.
    pub palettes: &'a mut crate::colour_palettes::Palettes,
    /// The palette the playing session asks for, by name.
    pub palette: Option<&'a str>,
    /// The live preview, once a scene has rendered.
    pub preview: Option<Preview>,
    /// Another Strobe controls this one (D514): the preview is left out
    /// of the window it sees, and says so.
    pub preview_paused: bool,
    /// Another Strobe controls this one (a desktop controller, D514): the
    /// title bar draws no window buttons (R-20).
    pub remote_controlled: bool,
    /// The browser's preview of a scene that is not live.
    pub scene_preview: Option<ScenePreview<'a>>,
    /// The staged deck under the live preview (U-32).
    pub deck: DeckPanel,
    /// The scene being compiled right now, shown for the frame before the
    /// UI thread blocks on it.
    pub loading: Option<&'a str>,
    /// The last scene that failed to load.
    pub failure: Option<FailurePanel<'a>>,
    /// A notice to show.
    pub notice: Option<NoticePanel<'a>>,
    /// Warnings that stay until acknowledged (U-24).
    pub warnings: WarningsPanel<'a>,
    /// Each time the graphics card stopped and Strobe recovered: when, and
    /// what was said, oldest first (D1175).
    pub recoveries: &'a [(String, String)],
    /// What the file hovering over the window would do if dropped (D218).
    pub drop_hint: Option<&'a str>,
    /// The transport strip.
    pub transport: TransportPanel<'a>,
    /// Console lines.
    pub console: &'a Console,
    /// Frame timings.
    pub stats: &'a FrameStats,
    /// The render-scale slider's working value.
    pub render_scale: &'a mut f32,
    /// Monitor labels, for the output picker.
    pub monitors: &'a [String],
    /// The monitor the output was last sent to.
    pub output_monitor: Option<usize>,
    /// Whether the output window is on a screen: shown and not minimised.
    pub output_visible: bool,
    /// The output window is shown but minimised: the show runs on as with a
    /// hidden one, and "Show output" brings it back (D1176).
    pub output_minimised: bool,
    /// Whether the output window is fullscreen.
    pub fullscreen: bool,
    /// Whether the control window is maximised.
    pub maximized: bool,
    /// The GL backend, renderer and version, one line.
    pub gl_summary: &'a str,
    /// Audio source and settings.
    pub audio: AudioPanel<'a>,
    /// The playing scene's script, if it has one.
    pub script: Option<&'a ScriptState>,
    /// GPU time, budget and adaptive resolution.
    pub perf: PerfPanel,
    /// A file or folder dialog is open (D470): Browse buttons wait.
    pub picking: bool,
    /// Shadertoy import.
    pub import: ImportPanel<'a>,
    /// The playlist pane.
    pub playlist: PlaylistPanel<'a>,
    /// MIDI, OSC, mappings, macros, presets.
    pub remote: RemotePanel<'a>,
    /// Generated controls for the playing scene.
    pub generate: GeneratePanel<'a>,
    /// The Editor's open scene.
    pub editor: EditorPanel<'a>,
    /// The LAN remote.
    pub lan: LanPanel<'a>,
    /// Projector power.
    pub projectors: ProjectorPanel<'a>,
}

impl Model<'_> {
    /// Why the output is not on a screen, in a word.
    #[must_use]
    pub fn output_word(&self) -> &'static str {
        if self.output_minimised {
            "minimised"
        } else {
            "hidden"
        }
    }

    /// Whether nobody but the operator sees the picture: the output window
    /// is hidden or minimised, no sender shares it and no headset shows it (D1153).
    #[must_use]
    pub fn output_unseen(&self) -> bool {
        !self.output_visible && !self.ui.sharing.live.any_enabled() && !self.ui.vr.wanted()
    }
}

/// The Editor pane's inputs.
#[derive(Debug, Default)]
pub struct EditorPanel<'a> {
    /// The scene open in the Editor, if any.
    pub doc: Option<&'a mut crate::editor::Doc>,
    /// The folder of the scene on screen.
    pub playing_dir: Option<&'a std::path::Path>,
    /// The open scene is one of Synesthesia's, which Strobe never writes
    /// (D271): the pane says so and offers Copy to my library.
    pub read_only: bool,
}

impl EditorPanel<'_> {
    /// Every pin's text and place, oldest first, for whatever sends them
    /// to a model (D1328). Places the pins first, so an edit made this
    /// frame is taken in.
    pub fn excerpts(&mut self) -> Vec<crate::editor::pins::Excerpt> {
        let Some(doc) = self.doc.as_deref_mut() else {
            return Vec::new();
        };
        doc.sync_pins();
        doc.pins
            .list()
            .iter()
            .filter_map(|pin| doc.excerpt(pin.id))
            .collect()
    }
}

/// The Inspector's "Generate controls" strip.
#[derive(Clone, Copy, Debug, Default)]
pub struct GeneratePanel<'a> {
    /// The scene a worker is measuring, and for how many seconds.
    pub running: Option<(&'a str, f32)>,
    /// The last worker's result, until it is opened, discarded or put away.
    pub outcome: Option<&'a crate::generate::Outcome>,
    /// The playing scene has controls a person wrote, so generation adds to
    /// them.
    pub authored: bool,
    /// The measured scene is one of Synesthesia's, which is never written
    /// (D271): its controls can only be kept as a copy.
    pub read_only: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_click_selects_the_run_between_the_anchor_and_the_click() {
        let mut ui = PlaylistUi {
            selected: Some(3),
            also: vec![9],
            ..PlaylistUi::default()
        };
        ui.select_range(6);
        assert_eq!(ui.selected, Some(3), "the anchor stays the card's cue");
        assert_eq!(
            ui.also,
            vec![4, 5, 6],
            "the run after it, the old extra gone"
        );
        ui.select_range(1);
        assert_eq!(
            ui.also,
            vec![1, 2],
            "a click before the anchor reaches back"
        );
        ui.select_range(3);
        assert!(
            ui.also.is_empty(),
            "a click on the anchor is the anchor alone"
        );
        let mut none = PlaylistUi::default();
        none.select_range(5);
        assert_eq!(
            none.selected,
            Some(5),
            "with no anchor the click is one cue"
        );
        assert!(none.also.is_empty(), "and nothing more");
    }

    #[test]
    fn select_all_reaches_every_cue_and_keeps_the_anchor() {
        let mut ui = PlaylistUi {
            selected: Some(7),
            ..PlaylistUi::default()
        };
        ui.select_all(80);
        assert_eq!(ui.selected, Some(7), "the card's cue is kept");
        assert_eq!(ui.also.len(), 79, "the other 79 are with it");
        assert!(!ui.also.contains(&7), "and the anchor is not listed twice");
        let mut stale = PlaylistUi {
            selected: Some(200),
            ..PlaylistUi::default()
        };
        stale.select_all(3);
        assert_eq!(
            stale.selected,
            Some(0),
            "an anchor past the end starts at 0"
        );
        assert_eq!(stale.also, vec![1, 2], "the rest");
        let mut empty = PlaylistUi::default();
        empty.select_all(0);
        assert_eq!(empty.selected, None, "no cues, nothing selected");
    }

    #[test]
    fn a_replaced_playlist_leaves_no_cue_selected_for_the_next_edit() {
        let mut ui = PlaylistUi {
            selected: Some(2),
            also: vec![4, 6],
            scrolled_to: Some(3),
            ..PlaylistUi::default()
        };
        ui.cue.for_cue = Some((crate::show::edit::At { section: 0, cue: 2 }, 9));
        ui.forget_cues();
        assert_eq!(ui.selected, None, "no primary cue");
        assert!(ui.also.is_empty(), "no multi-selection for Set to reach");
        assert_eq!(
            ui.cue.for_cue, None,
            "the card is refilled from the new cue"
        );
        assert_eq!(
            ui.scrolled_to, None,
            "the list scrolls to the new current cue"
        );
    }
}

#[cfg(test)]
mod kept_tests {
    use super::*;
    use crate::colour_palettes::Act;

    /// Where what an action chose is kept.
    #[derive(Debug, PartialEq, Eq)]
    enum Kept {
        /// In `ui.toml`, at this key.
        Preference(&'static str),
        /// In `ui.toml` under `[audio]`.
        Audio,
        /// In `show-control.json`.
        ShowControl,
        /// In a file of its own: a scene, a preset, a playlist, the paired
        /// devices, `projectors.json`.
        OwnFile,
        /// Nowhere, on purpose: it lasts for the run, for this recorded
        /// reason.
        ThisRun(&'static str),
        /// Nothing to keep: it does something once, or answers a question.
        Once,
    }

    /// Every action by name, so one that is added does not compile until it
    /// is decided whether what it chooses is kept. Reactivity and Audio
    /// speed were settings nobody had asked that of (D1268).
    fn kept(action: &Action) -> Kept {
        use Kept::{Audio, Once, OwnFile, Preference, ShowControl, ThisRun};
        match action {
            Action::SetRenderScale(_) => Preference("output.render_scale"),
            Action::SetAdaptive(_) => Preference("output.adaptive"),
            Action::MoveToMonitor(_) => Preference("output.monitor"),
            Action::Load(_) => Preference("last_scene"),
            Action::LoadPlaylist(_) => Preference("recent_playlists"),
            Action::SetShowSynesthesia(_) => Preference("synesthesia.show"),
            Action::SetImportHalfPrecision(_) => Preference("import.half_precision"),
            Action::SetImportListener(_) => Preference("import.listen"),
            Action::SetSharing(_) => Preference("sharing.senders"),
            Action::SetPrerender(_) => Preference("prerender.enabled"),
            Action::SetVr(_) => Preference("vr.mode"),
            Action::AddSceneFolder(_) | Action::RemoveSceneFolder(_) => {
                Preference("scene_folders.folders")
            }
            Action::SetDropFolder { .. } => Preference("drop_folder.folder"),
            Action::SetCustomTitleBar(_) => Preference("custom_title_bar"),
            Action::DismissNotice => Preference("carry_over_offered"),
            Action::DeckMode(_) | Action::DeckModePick(_) => Preference("fades.staged"),
            Action::ConnectDesktop => Preference("remote.host"),
            Action::SelectAudioInput(_)
            | Action::SetReactivity(_)
            | Action::SetAudioSpeed(_)
            | Action::SetAudioResponse(_)
            | Action::SetAudioWindow(_)
            | Action::SetAudioWindowEdge(..)
            | Action::SetDropSensitivity(_)
            | Action::SetSongSensitivity(_)
            | Action::SetAudioChannels(_)
            | Action::SetAudioDelay(_)
            | Action::SetTempoSource(_)
            | Action::SetManualTempo(_)
            | Action::StepTempo(_)
            | Action::SetRoundTaps(_)
            | Action::SetTempoReading(_) => Audio,
            Action::SetHotkey { .. }
            | Action::ResetHotkey(_)
            | Action::PinMacro { .. }
            | Action::SetOsc(_)
            | Action::SetMidiEnabled(_)
            | Action::SetMidiFeedback(_)
            | Action::SetMidiDevice(..)
            | Action::SetPadsEnabled(_)
            | Action::SetPad(..)
            | Action::StoreFav(_)
            | Action::ClearFav(_)
            | Action::RestoreFav { .. } => ShowControl,
            Action::SetSceneTags { .. }
            | Action::CaptureThumbnail
            | Action::MakeThumbnails
            | Action::CopyToLibrary(_)
            | Action::CarryOver
            | Action::EditCues { .. }
            | Action::EditCue { .. }
            | Action::RecordMoves
            | Action::ClearMoves
            | Action::ImportCueAfter { .. }
            | Action::OpenGenerated
            | Action::SaveGeneratedToScene
            | Action::EditorSave
            | Action::EditorSaveReload
            | Action::EditorRestoreBackup
            | Action::RecoverPlaylistEdits
            | Action::GenerateCommit
            | Action::SavePlaylist
            | Action::Import(_)
            | Action::ConfirmReplace
            | Action::SavePreset(_)
            | Action::DeletePreset(_)
            | Action::RenamePreset { .. }
            | Action::AddScenesToPlaylist(_)
            | Action::NewPlaylistFrom(_)
            | Action::NewPlaylistFromView(_)
            | Action::SetProjectorControl(_)
            | Action::SetProjectorWeb(_)
            | Action::SaveProjectors
            | Action::DecideRemotePairing { .. }
            | Action::RevokeRemoteClient(_)
            | Action::RevokeAllRemoteClients => OwnFile,
            Action::SetOutputVisible(_) | Action::ToggleFullscreen => ThisRun("D96"),
            Action::KeepOnTop(_) => Preference("output.on_top"),
            Action::ArrangeWindows(_) => ThisRun("D1368"),
            Action::SetLanRemote(_) => ThisRun("D254"),
            Action::SetMedia(_) => ThisRun("D217"),
            // Until the show, whose resume file names it, or a preset keeps it.
            Action::Palette(Act::Choose(_) | Act::Next) => ThisRun("D1272"),
            Action::Palette(Act::SaveDraft | Act::Delete(_)) => OwnFile,
            // It opens a draft, which SaveDraft keeps.
            Action::Palette(Act::Edit(_)) => Once,
            Action::SetDesktopAccess(_) => ThisRun("D275"),
            Action::Preview(_)
            | Action::ClosePreview
            | Action::DeckMix(_)
            | Action::DeckTake
            | Action::DeckControls(_)
            | Action::StageNext
            | Action::BackToScene
            | Action::Reload
            | Action::RestartScript
            | Action::GenerateControls
            | Action::CancelGenerate
            | Action::ToggleTestCard
            | Action::DiscardGenerated
            | Action::DismissGenerated
            | Action::OpenEditor(_)
            | Action::MacroKey { .. }
            | Action::ReloadPlaylistFromDisk
            | Action::DiscardPlaylistRecovery
            | Action::EditorRevert
            | Action::RescanLibrary
            | Action::NextScene
            | Action::PrevScene
            | Action::ToggleHold
            | Action::SetHold(_)
            | Action::TogglePause
            | Action::StepFrame
            | Action::Browse(_)
            | Action::UnloadPlaylist
            | Action::ExtendCue
            | Action::RestartCue
            | Action::SkipSection
            | Action::JumpToCue(_)
            | Action::PlayNextCue(_)
            | Action::GeneratePreview
            | Action::SetBlackout(_)
            | Action::SetBlackoutFade(_)
            | Action::ClearConsole
            | Action::RefreshAudioDevices
            | Action::TapTempo
            | Action::NewSong
            | Action::UndoControls
            | Action::RetryVr
            | Action::CancelReplace
            | Action::Quit
            | Action::DismissFailure
            | Action::CloseNotice
            | Action::AckWarnings
            | Action::RescanMidi
            | Action::RecallPreset(_)
            | Action::RecallFav(_)
            | Action::RunCommand(_)
            | Action::ControlAction(_)
            | Action::ProjectorPower { .. }
            | Action::RefreshProjectors
            | Action::RevertProjectors
            | Action::DisconnectDesktop
            | Action::ControlAnotherDesktop => Once,
        }
    }

    #[test]
    fn every_settings_action_names_where_its_choice_is_kept() -> anyhow::Result<()> {
        let table = crate::ui::state::tests::nothing_default()?
            .to_table()
            .map_err(anyhow::Error::msg)?;
        for action in [
            Action::SetRenderScale(0.5),
            Action::SetAdaptive(false),
            Action::MoveToMonitor(1),
            Action::KeepOnTop(crate::prefs::OnTop::Output),
            Action::Load(0),
            Action::LoadPlaylist(String::new()),
            Action::SetShowSynesthesia(false),
            Action::SetImportHalfPrecision(true),
            Action::SetImportListener(true),
            Action::SetSharing(crate::ui::state::SharingEdit::Size(None)),
            Action::SetPrerender(false),
            Action::AddSceneFolder(String::new()),
            Action::SetDropFolder {
                folder: String::new(),
                enabled: true,
            },
            Action::SetCustomTitleBar(false),
            Action::DismissNotice,
            Action::ConnectDesktop,
            Action::DeckMode(crate::deck::DeckMode::Add),
            Action::DeckModePick(strobe_io::Pick::Step(1)),
        ] {
            let Kept::Preference(key) = kept(&action) else {
                anyhow::bail!("{action:?} is a setting kept in the preferences");
            };
            let found = key
                .split('.')
                .try_fold(toml::Value::Table(table.clone()), |value, key| {
                    value.get(key).cloned()
                });
            assert!(
                found.is_some(),
                "{action:?} is kept as {key}, which is there"
            );
        }
        for (action, reason) in [
            (Action::SetLanRemote(true), "D254"),
            (Action::SetDesktopAccess(true), "D275"),
            (Action::SetOutputVisible(true), "D96"),
            (
                Action::ArrangeWindows(crate::placement::Arrange::SideBySide),
                "D1368",
            ),
            (Action::SetMedia(None), "D217"),
            (Action::Palette(Act::Choose(None)), "D1272"),
        ] {
            assert_eq!(
                kept(&action),
                Kept::ThisRun(reason),
                "{action:?} is for the run, as recorded"
            );
        }
        Ok(())
    }
}
