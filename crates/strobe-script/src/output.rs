// ============================================================================
// Module:       strobe_script::output
// Description:  What one script frame produces: uniforms, console lines,
//               and the script's health.
//
// Dependencies: strobe_scene::assemble (ExtraType)
// ============================================================================

//! Frame output.
//!
//! Everything a script can *do* that the host cannot apply itself leaves
//! through [`FrameOutput`]. Control writes are the exception: they go
//! straight into the [`strobe_scene::control::ControlBank`]s the caller
//! passed in, the scene's own and the meta bank
//! ([`strobe_scene::meta`]), so a `meta/` write is applied the same way as
//! any other and the caller reads the result from its bank.

use std::sync::Arc;
use strobe_scene::assemble::ExtraType;

/// A uniform the script publishes, ready to upload.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptUniform {
    /// The uniform's name in the shader.
    pub name: Arc<str>,
    /// Its GLSL type, fixed by how many components the script first gave.
    pub ty: ExtraType,
    /// The value. Components past the type's width are zero.
    pub value: [f32; 4],
}

/// How loud a console line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleLevel {
    /// `print`, `console.log`, `console.info`, `console.debug`.
    Log,
    /// `console.warn`, and a name the scene does not declare: real template
    /// scripts reference controls their scene lacks, which is the scene's
    /// business, not a fault (TORNADO T2, D193).
    Warn,
    /// `console.error`, and what the host itself reports as broken: faults
    /// and missing callbacks.
    Error,
}

/// One line for the developer console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    /// Severity.
    pub level: ConsoleLevel,
    /// The text, without a trailing newline.
    pub text: String,
}

/// The script's health after a frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ScriptStatus {
    /// The frame ran to completion.
    #[default]
    Running,
    /// The frame threw or ran out of time. Its uniforms were discarded and
    /// the last good ones stay in force. `consecutive` counts faulted
    /// frames in a row, including this one.
    Faulted {
        /// Faulted frames in a row.
        consecutive: u32,
    },
    /// Too many faults in a row: the script no longer runs, and the last
    /// good uniforms stay in force until the host is rebuilt.
    Disabled,
    /// Three frames in a row ran past the time budget. The script waits
    /// out a pause (2 s, then 10 s each time) and runs again by itself; the
    /// last good uniforms stay in force meanwhile (D911).
    Paused,
}

/// Everything one [`crate::ScriptHost::frame`] call produced.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct FrameOutput {
    /// Every uniform the script has published, in the order each first
    /// appeared (so the order is stable across frames). Values are the last
    /// good ones: a faulted frame contributes nothing. After
    /// [`crate::ScriptHost::seal_uniforms`] the list can no longer grow.
    pub uniforms: Vec<ScriptUniform>,
    /// The values of the uniforms named to
    /// [`crate::ScriptHost::bind_uniforms`] (or
    /// [`crate::ScriptHost::seal_uniforms_to`]), in that order and with no
    /// names: what the app uploads. A name the script has not published
    /// reads as zeros. Empty until something is bound.
    pub bound: Vec<[f32; 4]>,
    /// Lines for the developer console, in order.
    pub console: Vec<ConsoleLine>,
    /// Whether the script is healthy.
    pub status: ScriptStatus,
}

impl FrameOutput {
    /// Empties the output, keeping the capacity of its vectors, for
    /// [`crate::ScriptHost::frame_into`] to refill.
    pub fn clear(&mut self) {
        self.uniforms.clear();
        self.bound.clear();
        self.console.clear();
        self.status = ScriptStatus::Running;
    }

    /// The uniforms as `(name, type)` pairs, the shape
    /// [`strobe_scene::assemble::Request::extra`] takes.
    pub fn extras(&self) -> Vec<(String, ExtraType)> {
        self.uniforms
            .iter()
            .map(|uniform| (uniform.name.to_string(), uniform.ty))
            .collect()
    }
}
