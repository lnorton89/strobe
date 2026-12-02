// ============================================================================
// Module:       strobe_script::shared
// Description:  State shared between the host and the native functions it
//               installs: name tables, queued writes, handlers, console.
//
// Dependencies: strobe_scene (ControlBank, names, audio), crate::{events,
//               output, uniforms}
// ============================================================================

//! Shared host state.
//!
//! JavaScript calls native functions (`setControl`, `setUniform`, …) that
//! must reach the host's state, and the host must read what they wrote
//! once the script returns. Both hold an `Rc<Shared>`. The immutable half,
//! [`Names`], is built once from the control bank; the mutable half,
//! [`State`], sits behind one `RefCell` that is only ever borrowed for the
//! length of a single native call or host step, never across a call into
//! JavaScript, so a native function that re-enters the host (registering a
//! handler from inside a handler) cannot hit a double borrow.
//!
//! ## Queued control writes
//!
//! A native function cannot hold `&mut ControlBank`: the bank belongs to
//! the caller of `frame`, and keeping a pointer to it across the
//! interpreter would need `unsafe`. Natives push a [`Command`] instead and
//! the host applies the queue, in order, before `frame` returns, so the
//! write still lands in the frame that made it.

use crate::events::{Handler, Source};
use crate::output::{ConsoleLevel, ConsoleLine};
use crate::uniforms::UniformStore;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::names::normalize;

/// Console lines kept per frame. A script printing in a tight loop for its
/// whole budget would otherwise hand the app thousands of lines.
const MAX_CONSOLE_LINES: usize = 200;

/// Distinct one-time messages remembered before further ones are dropped,
/// so a script generating unique error text cannot grow the set forever.
const MAX_REMEMBERED_MESSAGES: usize = 256;

/// Longest console line kept, in bytes. The line count is capped per frame,
/// but a single `print` of a 30 MB string would otherwise be copied out of
/// the engine whole, two hundred times a frame, past the heap cap that
/// only covers the engine (D680).
pub(crate) const MAX_LINE_BYTES: usize = 4096;

/// Control writes queued in one frame (and in `setup()` before it) before
/// further ones are dropped. The queue lives outside the engine's heap, and
/// a loop of `setControl` under the 250 ms load budget would otherwise
/// queue millions; ten thousand writes a frame is still well inside (D680).
const MAX_QUEUED_COMMANDS: usize = 16_384;

/// Shortens `text` to [`MAX_LINE_BYTES`] at a character boundary and says
/// so; shorter text is left alone.
pub(crate) fn clip(text: &mut String) {
    if text.len() <= MAX_LINE_BYTES {
        return;
    }
    let end = clipped(text).len();
    text.truncate(end);
    text.push_str(" ... (clipped)");
}

/// The longest prefix of `text` that [`clip`] keeps.
fn clipped(text: &str) -> &str {
    if text.len() <= MAX_LINE_BYTES {
        return text;
    }
    let end = (0..=MAX_LINE_BYTES)
        .rev()
        .find(|&end| text.is_char_boundary(end))
        .unwrap_or(0);
    text.get(..end).unwrap_or_default()
}

/// Which bank a queued write is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// The scene's own controls.
    Scene,
    /// The meta controls (`meta/…`, or `bank: "meta"`).
    Meta,
}

/// A control write waiting to be applied to a bank.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Command {
    /// `setControl` / `setControlNormalized`.
    Set {
        /// The bank written to.
        target: Target,
        /// The control's index in that bank.
        index: usize,
        /// The `dimension` option.
        dimension: Option<usize>,
        /// The values; only the first `len` are meaningful.
        values: [f32; 3],
        /// How many of `values` were given.
        len: usize,
        /// True when the values are `0..1`.
        normalized: bool,
    },
    /// `randomizeControl`, or one member of `randomizeGroup`.
    Randomize(Target, usize),
    /// `defaultControl`, or one member of `defaultGroup`.
    Default(Target, usize),
}

/// The name tables, built once from the bank and never changed.
#[derive(Debug)]
pub(crate) struct Names {
    /// Normalised control name to bank index; where two names normalise
    /// alike (`in_or_out`, `inOrOut`, D196), the first declared.
    pub(crate) controls: HashMap<String, usize>,
    /// Control names exactly as declared, to bank index. The exact name is
    /// tried first, as [`ControlBank::find`] does; a script uniform with
    /// one of these names would redeclare the control's uniform in GLSL.
    pub(crate) control_exact: HashMap<String, usize>,
    /// Normalised `UI_GROUP` to the bank indices in it.
    pub(crate) groups: HashMap<String, Vec<usize>>,
    /// Normalised meta control name to its index in the meta bank, old
    /// names (D578) included.
    pub(crate) meta_controls: HashMap<String, usize>,
    /// Meta control names exactly as declared, to meta bank index.
    pub(crate) meta_exact: HashMap<String, usize>,
    /// Normalised meta group to the meta bank indices in it.
    pub(crate) meta_groups: HashMap<String, Vec<usize>>,
    /// Normalised input name to what an event handler would watch.
    pub(crate) sources: HashMap<String, Source>,
}

/// The index `name` finds: its exact spelling first, then its normalised
/// key, the rule [`ControlBank::find`] follows, so a script reaches the
/// control a mapping or a preset of the same name reaches.
pub(crate) fn find(
    exact: &HashMap<String, usize>,
    normalized: &HashMap<String, usize>,
    name: &str,
) -> Option<usize> {
    exact
        .get(name)
        .or_else(|| normalized.get(&normalize(name)))
        .copied()
}

impl Names {
    /// Builds the tables for `bank` and the `meta` bank.
    pub(crate) fn build(bank: &ControlBank, meta: &ControlBank) -> Self {
        let mut controls = HashMap::new();
        let mut control_exact = HashMap::new();
        let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
        let mut sources = HashMap::new();
        for (index, name) in SCALARS.iter().enumerate() {
            sources.insert(normalize(name), Source::Audio(index));
        }
        sources.insert(normalize("TIME"), Source::Time);
        sources.insert(normalize("FRAMECOUNT"), Source::FrameCount);
        for (index, def) in bank.defs().iter().enumerate() {
            control_exact.insert(def.name.clone(), index);
            // The first of two names equal once normalised keeps the key.
            let first = *controls.entry(normalize(&def.name)).or_insert(index);
            sources.insert(normalize(&def.name), Source::Control(first));
            if let Some(group) = &def.group {
                groups.entry(normalize(group)).or_default().push(index);
            }
        }
        let mut meta_controls = HashMap::new();
        let mut meta_exact = HashMap::new();
        let mut meta_groups: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, def) in meta.defs().iter().enumerate() {
            meta_exact.insert(def.name.clone(), index);
            meta_controls.entry(normalize(&def.name)).or_insert(index);
            if let Some(group) = &def.group {
                meta_groups.entry(normalize(group)).or_default().push(index);
            }
        }
        // The meta controls' names from before D578 keep working.
        for (old, new) in strobe_scene::meta::ALIASES {
            if let Some(&index) = meta_controls.get(&normalize(new)) {
                meta_controls.entry(normalize(old)).or_insert(index);
            }
        }
        Self {
            controls,
            control_exact,
            groups,
            meta_controls,
            meta_exact,
            meta_groups,
            sources,
        }
    }

    /// What an event handler on `name` watches: a control by its exact
    /// name first, then any input by its normalised one.
    pub(crate) fn source(&self, name: &str) -> Option<Source> {
        match self.control_exact.get(name) {
            Some(&index) => Some(Source::Control(index)),
            None => self.sources.get(&normalize(name)).copied(),
        }
    }
}

/// The mutable half of the shared state.
#[derive(Debug)]
pub(crate) struct State {
    /// Uniforms the script has published.
    pub(crate) uniforms: UniformStore,
    /// Console output since the last frame was returned.
    pub(crate) console: Vec<ConsoleLine>,
    /// Control writes not yet applied.
    pub(crate) commands: Vec<Command>,
    /// Registered event handlers, in registration order.
    pub(crate) handlers: Vec<Handler>,
    /// Functions passed by value as callbacks so far, each kept in the
    /// callbacks registry as `#<n>` (`natives::CALLBACKS`).
    pub(crate) function_callbacks: usize,
    /// Messages already logged once.
    once: HashSet<String>,
    /// The final-pass downsample, or empty when there is none.
    pub(crate) final_pass: Vec<u8>,
    /// Generator state for randomize.
    rng: u64,
}

impl State {
    /// Fresh state seeded with `seed`.
    pub(crate) fn new(seed: u64) -> Self {
        Self {
            uniforms: UniformStore::default(),
            console: Vec::new(),
            commands: Vec::new(),
            handlers: Vec::new(),
            function_callbacks: 0,
            once: HashSet::new(),
            final_pass: Vec::new(),
            // xorshift cannot leave the all-zero state.
            rng: seed | 1,
        }
    }

    /// Appends a console line, clipping a long one and truncating a flood.
    pub(crate) fn log(&mut self, level: ConsoleLevel, text: impl Into<String>) {
        let count = self.console.len();
        if count > MAX_CONSOLE_LINES {
            return;
        }
        let text = if count == MAX_CONSOLE_LINES {
            "(console output truncated for this frame)".to_string()
        } else {
            let mut text = text.into();
            clip(&mut text);
            text
        };
        self.console.push(ConsoleLine { level, text });
    }

    /// Logs `text` the first time it is seen and never again. This is what
    /// stops a bad name inside `update` from printing sixty times a second.
    /// The text is remembered as clipped, so a huge one costs no more than
    /// a line.
    pub(crate) fn log_once(&mut self, level: ConsoleLevel, text: &str) {
        let key = clipped(text);
        if self.once.contains(key) || self.once.len() >= MAX_REMEMBERED_MESSAGES {
            return;
        }
        self.once.insert(key.to_string());
        self.log(level, text);
    }

    /// Queues a control write, unless [`MAX_QUEUED_COMMANDS`] are already
    /// waiting: then it is dropped, with one console warning.
    pub(crate) fn queue(&mut self, command: Command) {
        if self.commands.len() >= MAX_QUEUED_COMMANDS {
            self.log_once(
                ConsoleLevel::Warn,
                &format!(
                    "more than {MAX_QUEUED_COMMANDS} control writes in one frame; the rest of \
                     this frame's are dropped"
                ),
            );
            return;
        }
        self.commands.push(command);
    }

    /// The next random number in `0..1` (xorshift64*).
    pub(crate) fn next_unit(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        let mixed = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        // The top 24 bits fill an f32 mantissa exactly.
        (mixed >> 40) as f32 / 16_777_216.0
    }
}

/// Everything a native function and the host both touch.
#[derive(Debug)]
pub(crate) struct Shared {
    /// Immutable name tables.
    pub(crate) names: Names,
    /// Mutable state.
    pub(crate) state: RefCell<State>,
    /// When the running call must stop; `None` outside a call.
    pub(crate) deadline: Rc<Cell<Option<Instant>>>,
}

impl Shared {
    /// Shared state for a script driving `bank` and the `meta` bank.
    pub(crate) fn new(
        bank: &ControlBank,
        meta: &ControlBank,
        seed: u64,
        deadline: Rc<Cell<Option<Instant>>>,
    ) -> Self {
        Self {
            names: Names::build(bank, meta),
            state: RefCell::new(State::new(seed)),
            deadline,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generator_stays_in_unit_range_and_moves() {
        let mut state = State::new(7);
        let draws: Vec<f32> = (0..1000).map(|_| state.next_unit()).collect();
        assert!(
            draws.iter().all(|d| (0.0..1.0).contains(d)),
            "every draw is in 0..1"
        );
        assert!(
            draws.windows(2).any(|pair| pair[0] != pair[1]),
            "the sequence is not constant"
        );
    }

    #[test]
    fn a_console_flood_is_truncated() {
        let mut state = State::new(1);
        for _ in 0..(MAX_CONSOLE_LINES * 3) {
            state.log(ConsoleLevel::Log, "x");
        }
        assert_eq!(
            state.console.len(),
            MAX_CONSOLE_LINES + 1,
            "the cap plus one truncation notice"
        );
    }

    #[test]
    fn clipping_keeps_a_character_boundary() {
        let mut text = "é".repeat(MAX_LINE_BYTES);
        clip(&mut text);
        assert!(
            text.len() < MAX_LINE_BYTES + 32 && text.ends_with("(clipped)"),
            "clipped to the cap and marked: {} bytes",
            text.len()
        );
        let mut short = "short".to_string();
        clip(&mut short);
        assert_eq!(short, "short", "a short line is left alone");
    }

    #[test]
    fn a_message_is_logged_once() {
        let mut state = State::new(1);
        state.log_once(ConsoleLevel::Error, "no such control");
        state.log_once(ConsoleLevel::Error, "no such control");
        assert_eq!(state.console.len(), 1, "the repeat was swallowed");
    }
}
