// ============================================================================
// Module:       strobe_app::show
// Description:  Playing a playlist: the glue between strobe-playlist's clock
//               and the app's scenes, compositor, transport and UI.
//
// Dependencies: strobe-playlist; submodules
// ============================================================================

//! The show: a playlist being played.
//!
//! `strobe-playlist` is pure (D73-D77): it knows which cue should be playing
//! and says so in events. This module is the other half, everything that
//! touches the app.
//!
//! | Module | What |
//! |---|---|
//! | [`beat`] | `BeatInfo` from an audio frame's scalars |
//! | [`cache`] | one slot per distinct scene; precompile progress |
//! | [`changeover`] | a staged playlist taking over from the one playing (U-17) |
//! | [`resolve`] | scene references to folders; control overrides to bank writes |
//! | [`start`] | wall clock, then resume point, then the first cue |
//! | [`resume`] | the resume file, written off the frame loop |
//! | [`controls`] | the active scene's control targets in the resume file (P-12) |
//! | [`autosave`] | unsaved playlist edits, kept beside the file (D943) |
//! | [`saving`] | where a save goes, and what is said about it (D1172) |
//! | [`run`] | [`Show`]: the precompile, the frame, warm-up and transitions |
//! | [`view`] | timeline rows for the LIST pane |
//! | [`edit`] | cue edits by authored position |
//! | [`moves`] | records control moves into the live cue and replays them (D1300) |
//! | [`paste`] | a Shadertoy URL or id pasted onto the cue list |
//! | [`watch`] | noticing that the playlist file was saved |
//! | [`generate`] | the Generate dialog's form and the library snapshot |

pub mod autosave;
#[cfg(test)]
mod bar_cue_tests;
pub mod beat;
pub mod cache;
pub mod changeover;
pub mod controls;
pub mod edit;
pub mod generate;
pub mod moves;
pub mod paste;
pub mod resolve;
pub mod resume;
pub mod run;
pub mod saving;
pub mod start;
pub mod view;
pub mod watch;

pub use run::{Env, FrameReport, Notice, PARKED, Phase, Show, Step, StepReport, warm_size};
