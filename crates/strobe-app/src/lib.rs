// ============================================================================
// Module:       strobe_app (library crate root)
// Description:  The desktop app's parts: window and frame loop, scene
//               session, control-window UI, theme, and the CLI.
//
// Dependencies: winit, egui, strobe-gfx, strobe-scene, strobe-diag
// ============================================================================

//! The `strobe` desktop app, as a library so its logic is testable and
//! every item can be `pub` without being dead.
//!
//! - [`app`]: the winit application and frame loop.
//! - [`assistant`]: the Editor assistant's engine (D1355): a conversation
//!   with a model on a worker thread, and a reply's edits as a proposal.
//! - [`perf`]: GPU timing and adaptive resolution.
//! - [`behind`]: drawing a thumbnail or a preview without holding up the
//!   show (D1177).
//! - [`script`], [`mouse`]: a scene's `script.js` at run time, and the
//!   pointer uniforms it and the shaders read.
//! - [`audio`]: live capture, silence or the synthetic track, and its settings.
//! - [`live`]: live sources behind `syn_Media`, webcams (D528) and Spout
//!   and NDI input (D575): the registry the player asks for a source by
//!   name, and listing each kind off the frame thread; [`share_input`] is
//!   the Spout and NDI capture backends.
//! - [`session`]: the one active scene and the render-scale arithmetic.
//! - [`react`]: what the music says to the controls that react to it
//!   (D1220).
//! - [`song`]: hearing a new song once a frame (or the operator saying so),
//!   for a scene's transitions and a playlist's `audio-song` cues (D489).
//! - [`ui`]: the control window's panels (Contextual Perform, D120), as a
//!   function of a model.
//! - The UI system ported from rustaman (D5, D130): [`color`] and
//!   [`palette`] (themes, with their contrast tests), [`motion`] (durations
//!   and reduced motion) and [`icon`] (geometry icons). None of them knows
//!   about egui; `ui::theme`, `ui::motion` and `ui::icon` are the bindings.
//! - [`workspace`], [`prefs`], [`commands`]: the pane model and how it fits
//!   a window, the saved UI preferences, and the keyboard command table with
//!   its focus rule. All pure, all tested without a window.
//! - [`import`]: Shadertoy import on a worker thread, the panel's state, and
//!   the browser listener's handler.
//! - [`intake`]: what a dropped file or folder is for, and copying a
//!   dropped scene folder into the library.
//! - [`library`], [`console`], [`stats`]: the data the UI shows. The console
//!   is a view of `strobe-diag`'s log ring.
//! - [`failures`], [`dialog`], [`gldebug`], [`diagnose`]: how errors,
//!   crashes and driver messages reach a person (all through `strobe-diag`).
//! - [`recovery`], [`fault`]: surviving a lost GL context (the policy, as a
//!   pure state machine) and `STROBE_FAULT`, which injects one to test it.
//! - [`localtime`]: local wall-clock time for `strobe_Date`.
//! - [`output_monitor`]: the monitor chosen for the output, followed across
//!   display changes by what it is rather than its place in the list (D400).
//! - [`foreground`]: whether the fullscreen output over the control window
//!   has the focus, so the log says when Windows may compose it (D453).
//! - [`screenshot`]: the `--screenshot` verification mode.
//! - [`brand`]: the window and taskbar icon (D190).
//! - [`projectors`]: projector power (D502): `projectors.json`, power and
//!   status on worker threads, and the web page's service.
//! - [`venue`]: venue mode's launch-time pieces (D288), the trust file for an
//!   unattended show machine.
//! - [`trusted`]: the laptop's half of venue mode (D294), the trust-file
//!   proof, the retry schedule and the refusal texts.
//! - [`perf_feed`], [`perf_watch`]: the controller's side of the live
//!   performance feed (D567): the desktop viewer's strip, and
//!   `strobe --watch-perf`, which prints a host's samples with no window.
//! - [`cli`]: the command line.
//! - [`corpus`]: the scene-corpus compatibility harness behind
//!   `strobe-corpus` and `cargo xtask corpus` (D195).

pub mod app;
pub mod arriving;
pub mod assistant;
pub mod audio;
pub mod awake;
pub mod behind;
pub mod brand;
pub mod carryover;
pub mod cli;
pub mod color;
pub mod colour_palettes;
pub mod command_palette;
pub mod commands;
pub mod console;
pub mod corpus;
pub mod deck;
pub mod desktop;
pub mod diagnose;
pub mod dialog;
pub mod display_wake;
pub mod editor;
pub mod fade;
pub mod failures;
pub mod fault;
pub mod foreground;
pub mod generate;
pub mod generate_script;
pub mod gldebug;
pub mod gpuwatch;
pub mod icon;
pub mod import;
pub mod intake;
pub mod lan;
pub mod lan_preview;
pub mod lan_show;
pub mod lan_thumbs;
pub mod library;
pub mod link_helper;
pub mod live;
pub mod llm_settings;
pub mod localtime;
pub mod merge;
pub mod motion;
pub mod mouse;
pub mod onair;
mod output;
pub mod output_monitor;
pub mod outwindow;
pub mod pacing;
pub mod palette;
pub mod pause;
pub mod perf;
pub mod perf_feed;
pub mod perf_watch;
pub mod picker;
pub mod placement;
pub mod pointer;
pub mod prefs;
pub mod prerender;
mod preset_writer;
pub mod projectors;
pub mod pulse;
pub mod react;
pub mod recovery;
pub mod remote;
pub mod remote_controls;
pub mod runmarker;
pub mod screenshot;
pub mod script;
pub mod senders;
pub mod session;
pub mod session_end;
pub mod share_input;
pub mod show;
pub mod snapshot;
pub mod song;
pub mod stats;
pub mod theme_tweak;
pub mod thumbnails;
pub mod trusted;
pub mod ui;
pub mod update;
pub mod venue;
#[cfg(feature = "vr")]
mod vr;
#[cfg(feature = "vr")]
mod vr_remote;
pub mod vr_settings;
pub mod warnings;
pub mod watch;
mod worker;
pub mod workspace;
