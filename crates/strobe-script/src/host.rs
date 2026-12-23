// ============================================================================
// Module:       strobe_script::host
// Description:  ScriptHost: one QuickJS runtime per scene instance, its
//               per-frame sequence, and the fault and watchdog policy.
//
// Dependencies: rquickjs, strobe_scene, crate::{natives, shared, events,
//               output, inputs, budget, error}
// ============================================================================

//! The script host.
//!
//! A frame runs in a fixed order, and the order is part of the contract:
//!
//! 1. **Write globals.** Time, audio, every control's output and the mouse
//!    become JavaScript globals. Vector values are objects built once at
//!    load; a frame only overwrites their numeric fields, and a scalar
//!    global is a single property write, so steady state creates no
//!    garbage on the JavaScript side.
//! 2. **Dispatch events.** Each registered handler compares this frame's
//!    value with last frame's and calls its callback if the condition
//!    holds, in registration order.
//! 3. **`update(dt)`.**
//! 4. **Promise jobs.** Callbacks the frame queued (`then`, the rest of an
//!    `async` function after an `await`) run now, as any engine runs them
//!    once the script returns, under the same deadline. Loading runs them
//!    after `setup()` the same way. A promise still rejected with no handler
//!    once they have run is a console error, once per distinct reason, as a
//!    browser reports `unhandledrejection` after its microtasks (D413).
//! 5. **Harvest.** The deprecated `uniforms` object is scanned, then the
//!    frame's uniforms are committed (or, after a fault, discarded) and the
//!    queued control writes are applied to the bank.
//!
//! [`ScriptHost::frame_into`] fills a [`FrameOutput`] the caller keeps, so a
//! frame that logs nothing allocates nothing of its own: the uniforms and the
//! bound values are written over the last frame's, and the console is moved
//! across line by line.
//!
//! The caller then ticks the control bank, so a script's `setControl` is
//! visible to the shader in the same frame it was made.
//!
//! ## The watchdog
//!
//! The interpreter calls the interrupt handler every few thousand
//! instructions; the handler reads one `Cell` and the clock. That makes
//! the budget a *watchdog*, not a hard real-time guarantee: a single
//! native call that takes long (a huge `Array.prototype.sort`) runs to
//! completion, and the overrun shows up in the next check. For the loops a
//! script can write by accident it is tight. A frame that comes back by
//! itself at more than twice its budget is counted as one over it, so a
//! script made of slow native calls is paused like any other (D1188).

use crate::budget::Budget;
use crate::error::ScriptError;
use crate::events::Source;
use crate::inputs::{FINAL_PASS_BYTES, ScriptInputs};
use crate::natives::{callbacks, display, install, stage_uniform};
use crate::output::{ConsoleLevel, FrameOutput, ScriptStatus};
use crate::shared::{Command, Shared, Target, clip};
use rquickjs::context::EvalOptions;
use rquickjs::{Context, Ctx, Exception, Function, Object, Persistent, Runtime, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use strobe_scene::audio::{SCALARS, silent_value};
use strobe_scene::control::{ControlBank, ControlKind};

/// Consecutive faulted frames after which the script is switched off.
const MAX_CONSECUTIVE_FAULTS: u32 = 3;

/// How many times its budget a frame that returned by itself may take before
/// it counts as one over the budget (D1188). The watchdog cuts a loop off
/// within a check of the deadline, so only a frame it could not see, or a
/// machine that stalled, gets this far.
const LATE: u32 = 2;

/// File name shown in stack traces.
const SCRIPT_NAME: &str = "script.js";

/// Installs `inputs`, the deprecated read-only view of the globals: every
/// read goes to the global of the same name, so there is no second copy to
/// keep in step. A write is refused (silently in sloppy mode, with a
/// `TypeError` in strict mode, as for any read-only property).
const INPUTS_PRELUDE: &str = "new Proxy({}, {\
    get: function (_target, key) { return globalThis[key]; },\
    has: function (_target, key) { return key in globalThis; },\
    set: function () { return false; }\
})";

/// How `script.js` is evaluated: as a global script in sloppy mode, since
/// scenes in the wild are sloppy-mode scripts that assign to undeclared
/// variables, named so stack traces point at `script.js`.
fn script_options() -> EvalOptions {
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some(SCRIPT_NAME.to_string());
    options
}

/// A vector-valued global: its object is created once and rewritten each
/// frame.
struct VectorGlobal {
    /// Index of the control in the bank.
    control: usize,
    /// Components to write (2 or 3).
    dims: usize,
    /// Whether `r`, `g`, `b` aliases are written too.
    color: bool,
    /// The JavaScript object, kept alive across `with` calls.
    object: Persistent<Object<'static>>,
}

/// Every global the host rewrites each frame.
///
/// Declared before the runtime in [`ScriptHost`] so it is dropped first:
/// a [`Persistent`] that outlives its runtime makes the runtime abort.
struct Globals {
    /// Float-valued controls by global name and bank index.
    scalars: Vec<(String, usize)>,
    /// Vector-valued controls.
    vectors: Vec<VectorGlobal>,
    /// `_mouse`, `_click`, `_muv`, `_muvc`, in that order.
    mouse: Vec<Persistent<Object<'static>>>,
    /// `update` when the script declared it with a top-level `let` or
    /// `const`, which the global object does not carry (see
    /// [`lifecycle`]). `None` for `function update`, which is looked up on
    /// the global object each frame, so a script may reassign it.
    lexical_update: Option<Persistent<Function<'static>>>,
    /// Controls not written as globals because the name is taken: by an API
    /// function or a builtin (`print`, `inputs`, `Math`), or by a function
    /// the script declared (`update`). Still reachable through
    /// `setControl` (D912).
    skipped: Vec<String>,
}

/// Most rejected promises remembered between two drains. A script that
/// rejects thousands in one frame reports the first ones; the rest are not
/// kept, so the list cannot grow with it.
const MAX_PENDING_REJECTIONS: usize = 64;

/// Promises rejected with no handler, and the reason's text, since the
/// last [`drain_rejections`]. Filled by the runtime's rejection tracker and
/// emptied after every load and frame, so no handle in it outlives the
/// runtime (a [`Persistent`] that does makes the runtime abort).
type Rejections = Rc<RefCell<Vec<(Persistent<Value<'static>>, String)>>>;

/// Installs QuickJS's host rejection tracker on `runtime`. The engine calls
/// it with `is_handled == false` when a promise is rejected and nothing
/// handles it yet, and with `true` when a handler is attached to such a
/// promise later (`p.catch(...)` after `Promise.reject`, or an `await`), so
/// a rejection still listed when the jobs have run was never handled.
fn track_rejections(runtime: &Runtime, rejections: &Rejections) {
    let pending = Rc::clone(rejections);
    runtime.set_host_promise_rejection_tracker(Some(Box::new(
        move |ctx: Ctx<'_>, promise: Value<'_>, reason: Value<'_>, is_handled: bool| {
            let Ok(mut pending) = pending.try_borrow_mut() else {
                return;
            };
            if is_handled {
                pending.retain(|(kept, _)| {
                    kept.clone()
                        .restore(&ctx)
                        .map_or(true, |kept| kept != promise)
                });
            } else if pending.len() < MAX_PENDING_REJECTIONS {
                // An `Error` reads as its message and line; anything else
                // (`Promise.reject("why")`) as itself.
                let is_error = reason
                    .as_object()
                    .is_some_and(|object| Exception::from_object(object.clone()).is_some());
                let text = if is_error {
                    describe_thrown(&ctx, reason)
                } else {
                    display(&ctx, &reason)
                };
                pending.push((Persistent::save(&ctx, promise), text));
            }
        },
    )));
}

/// Reports every rejection [`track_rejections`] still holds as a console
/// error, once per distinct text (D325's rule for faults), and empties the
/// list. A rejection is the script's business, not a fault (D322): the
/// frame stands and its uniforms are kept.
fn drain_rejections(rejections: &Rejections, shared: &Shared) {
    let pending = std::mem::take(&mut *rejections.borrow_mut());
    if pending.is_empty() {
        return;
    }
    let mut state = shared.state.borrow_mut();
    for (_, text) in pending {
        state.log_once(
            ConsoleLevel::Error,
            &format!("{SCRIPT_NAME}: unhandled promise rejection: {text}"),
        );
    }
}

/// One QuickJS runtime driving one scene's `script.js`.
///
/// Not `Send`: build it and call [`Self::frame`] on the same thread.
pub struct ScriptHost {
    // Field order is drop order: the persistent handles go before the
    // context and runtime that own what they point at.
    globals: Globals,
    shared: Rc<Shared>,
    /// Rejected promises not handled yet; empty between frames.
    rejections: Rejections,
    context: Context,
    #[expect(
        dead_code,
        reason = "held so the runtime drops last, after the context and the handles into it"
    )]
    runtime: Runtime,
    budget: Budget,
    consecutive_faults: u32,
    /// Faulted frames in a row that were cut off by the time budget rather
    /// than thrown (D911).
    consecutive_timeouts: u32,
    /// Set by the interrupt handler when it cuts a run off, so a timeout
    /// can be told from a throw.
    interrupted: Rc<Cell<bool>>,
    /// Pauses taken after repeated timeouts, for the length of the next.
    pauses: u32,
    /// When a paused script tries again; `None` while it runs.
    retry_at: Option<Instant>,
    disabled: bool,
    last_fault: Option<String>,
}

impl Drop for ScriptHost {
    /// Lets go of any rejected promise still held while the runtime is
    /// alive; the fields (the runtime among them) drop after this.
    fn drop(&mut self) {
        if let Ok(mut pending) = self.rejections.try_borrow_mut() {
            pending.clear();
        }
    }
}

impl std::fmt::Debug for ScriptHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptHost")
            .field("consecutive_faults", &self.consecutive_faults)
            .field("disabled", &self.disabled)
            .field("last_fault", &self.last_fault)
            .finish_non_exhaustive()
    }
}

/// Turns an engine error into one line of text, with the line number when
/// the engine gave a stack.
fn describe(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    if !matches!(error, rquickjs::Error::Exception) {
        return error.to_string();
    }
    describe_thrown(ctx, ctx.catch())
}

/// A thrown (or rejected) value as one line of text: an `Error`'s message
/// and the first line of its stack, or the value itself.
fn describe_thrown<'js>(ctx: &Ctx<'js>, thrown: Value<'js>) -> String {
    let exception = thrown
        .as_object()
        .and_then(|object| Exception::from_object(object.clone()));
    let Some(exception) = exception else {
        // QuickJS cannot build an Error object once the heap is full, so a
        // memory-limit breach surfaces as a thrown `null`, or as no value at
        // all. A script's own `throw null` looks the same, so the text
        // names both; `throw undefined` is only ever the script's.
        if thrown.is_null() || thrown.type_of() == rquickjs::Type::Uninitialized {
            return "out of memory (the engine raised null, which a full heap throws; or the \
                    script threw null)"
                .to_string();
        }
        return format!("uncaught {}", display(ctx, &thrown));
    };
    let message = exception.message().unwrap_or_default();
    let location = exception.stack().and_then(|stack| {
        stack
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
    });
    match location {
        Some(location) => format!("{message} ({location})"),
        None => message,
    }
}

/// Runs every queued promise job, including the ones those jobs queue,
/// until the queue is empty. A job that throws past the script's reach (an
/// interrupt, the memory cap) is the fault text; a chain still going at the
/// deadline is stopped by the interrupt handler, which watches the same
/// deadline inside every job.
///
/// It asks for a job even when none is queued, because that also moves
/// QuickJS's stack reference to this call's depth: the stack cap (D321)
/// then counts from where frames run, not from where the scene loaded.
/// rquickjs 0.15 hands a failed job's exception back as a `JobError`; it is
/// thrown again here so it is described like any other exception.
fn run_jobs(context: &Context) -> Result<(), String> {
    context.with(|ctx| match ctx.drain_jobs() {
        Ok(()) => Ok(()),
        Err(error) => Err(match error.into_value(&ctx) {
            Ok(value) => describe(&ctx, ctx.throw(value)),
            Err(lost) => describe(&ctx, lost),
        }),
    })
}

/// The script's `setup` or `update` (`name`), however it was declared.
///
/// `function update` and `var update` make a property of the global
/// object. A top-level `let` or `const` (`const update = (dt) => ...`) makes
/// a global binding that is *not* a property, so reading `globalThis` alone
/// would never find it and the script would silently do nothing. Failing
/// the property, the name is read as an expression. Called once at load,
/// so the evaluation costs nothing per frame.
fn lifecycle<'js>(ctx: &Ctx<'js>, name: &str) -> rquickjs::Result<Option<Function<'js>>> {
    let value: Value<'js> = ctx.globals().get(name)?;
    if let Some(function) = value.as_function() {
        return Ok(Some(function.clone()));
    }
    let value: Value<'js> =
        ctx.eval(format!("typeof {name} === 'function' ? {name} : undefined"))?;
    Ok(value.as_function().cloned())
}

/// Overwrites `keys` on `object` with `values`.
fn write_fields(object: &Object<'_>, keys: &[&str], values: &[f32]) -> rquickjs::Result<()> {
    for (key, value) in keys.iter().zip(values) {
        object.set(*key, f64::from(*value))?;
    }
    Ok(())
}

/// Creates the object for a vector global with every field zero.
fn new_vector<'js>(
    ctx: &Ctx<'js>,
    keys: &[&str],
) -> rquickjs::Result<(Object<'js>, Persistent<Object<'static>>)> {
    let object = Object::new(ctx.clone())?;
    for key in keys {
        object.set(*key, 0.0_f64)?;
    }
    let handle = Persistent::save(ctx, object.clone());
    Ok((object, handle))
}

impl Globals {
    /// Creates every global object and publishes it.
    fn build<'js>(ctx: &Ctx<'js>, controls: &ControlBank) -> rquickjs::Result<Self> {
        let globals = ctx.globals();
        let mut scalars = Vec::new();
        let mut vectors = Vec::new();
        let mut skipped = Vec::new();
        for (index, def) in controls.defs().iter().enumerate() {
            let dims = def.dims();
            // A name something already holds (an API function, `inputs`, a
            // builtin) is not overwritten with the control's value.
            let taken = globals
                .get::<_, Value<'js>>(def.name.as_str())
                .is_ok_and(|existing| !existing.is_undefined());
            if taken {
                skipped.push(def.name.clone());
                continue;
            }
            if dims < 2 {
                scalars.push((def.name.clone(), index));
                continue;
            }
            let color = matches!(def.kind, ControlKind::Color { .. });
            let keys: &[&str] = if color {
                &["x", "y", "z", "r", "g", "b"]
            } else {
                &["x", "y", "z"]
            };
            let (object, handle) = new_vector(ctx, keys.get(..dims).unwrap_or(keys))?;
            if color {
                for key in ["r", "g", "b"] {
                    object.set(key, 0.0_f64)?;
                }
            }
            globals.set(def.name.as_str(), object)?;
            vectors.push(VectorGlobal {
                control: index,
                dims,
                color,
                object: handle,
            });
        }
        // `syn_PrimeBang` is read by real scripts as a trigger (Q25). What
        // fires it in Synesthesia is not known yet (it stayed 0 through a
        // minute of music on the T480), so it never fires here: a script
        // that tests it keeps running instead of throwing. Synesthesia also
        // defines `syn_BassExpoCurve` (0 but for loud peaks) and
        // `syn_InputLevel`, written each frame (D705).
        globals.set("syn_PrimeBang", 0.0_f64)?;
        globals.set("syn_BassExpoCurve", 0.0_f64)?;
        globals.set("syn_InputLevel", 0.0_f64)?;
        let mut mouse = Vec::new();
        for (name, keys) in [
            ("_mouse", &["x", "y", "z", "w"][..]),
            ("_click", &["x", "y", "z"][..]),
            ("_muv", &["x", "y"][..]),
            ("_muvc", &["x", "y"][..]),
        ] {
            let (object, handle) = new_vector(ctx, keys)?;
            globals.set(name, object)?;
            mouse.push(handle);
        }
        Ok(Self {
            scalars,
            vectors,
            mouse,
            lexical_update: None,
            skipped,
        })
    }

    /// Stops writing the controls whose global the script has made a
    /// function (`function update() {}` beside a slider called `update`):
    /// writing the number each frame would replace the script's own.
    fn release_shadowed<'js>(&mut self, ctx: &Ctx<'js>) {
        let globals = ctx.globals();
        let is_function = |name: &str| {
            globals
                .get::<_, Value<'js>>(name)
                .is_ok_and(|value| value.is_function())
        };
        let mut skipped = std::mem::take(&mut self.skipped);
        self.scalars.retain(|(name, _)| {
            let shadowed = is_function(name);
            if shadowed {
                skipped.push(name.clone());
            }
            !shadowed
        });
        self.skipped = skipped;
    }

    /// Writes this frame's values into the JavaScript globals.
    fn write<'js>(
        &self,
        ctx: &Ctx<'js>,
        inputs: &ScriptInputs<'_>,
        controls: &ControlBank,
    ) -> rquickjs::Result<()> {
        let globals = ctx.globals();
        globals.set("TIME", f64::from(inputs.time))?;
        globals.set("FRAMECOUNT", inputs.frame_count as f64)?;
        for (index, name) in SCALARS.iter().enumerate() {
            let value = inputs
                .audio
                .get(index)
                .copied()
                .unwrap_or_else(|| silent_value(name));
            globals.set(*name, f64::from(value))?;
            if *name == "syn_Level" {
                // Synesthesia's input level (0.02 to 0.43 over room music,
                // peaks past 1) has no measured match here; the overall
                // level stands in, so a script that reads it follows the
                // music instead of reading NaN (D705, Q25).
                globals.set("syn_InputLevel", f64::from(value))?;
            }
        }
        for (name, index) in &self.scalars {
            let value = controls.output(*index).map_or(0.0, |output| output[0]);
            globals.set(name.as_str(), f64::from(value))?;
        }
        for vector in &self.vectors {
            let object = vector.object.clone().restore(ctx)?;
            let Some(output) = controls.output(vector.control) else {
                continue;
            };
            let values = output.get(..vector.dims).unwrap_or(&output[..]);
            write_fields(&object, &["x", "y", "z"], values)?;
            if vector.color {
                write_fields(&object, &["r", "g", "b"], values)?;
            }
        }
        let mouse: [(&[&str], &[f32]); 4] = [
            (&["x", "y", "z", "w"], &inputs.mouse),
            (&["x", "y", "z"], &inputs.click),
            (&["x", "y"], &inputs.muv),
            (&["x", "y"], &inputs.muvc),
        ];
        for (handle, (keys, values)) in self.mouse.iter().zip(mouse) {
            write_fields(&handle.clone().restore(ctx)?, keys, values)?;
        }
        Ok(())
    }
}

/// The bank a queued write is aimed at.
fn pick<'a>(
    target: Target,
    controls: &'a mut ControlBank,
    meta: &'a mut ControlBank,
) -> &'a mut ControlBank {
    match target {
        Target::Scene => controls,
        Target::Meta => meta,
    }
}

/// What a handler of `source` sees this frame, as the `f64` the script
/// is handed: `FRAMECOUNT` stays exact past 2^24 frames.
fn source_value(source: Source, inputs: &ScriptInputs<'_>, controls: &ControlBank) -> f64 {
    let value = match source {
        Source::Audio(index) => inputs
            .audio
            .get(index)
            .copied()
            .unwrap_or_else(|| SCALARS.get(index).map_or(0.0, |name| silent_value(name))),
        Source::Time => inputs.time,
        Source::FrameCount => return inputs.frame_count as f64,
        Source::Control(index) => controls.output(index).map_or(0.0, |output| output[0]),
    };
    f64::from(value)
}

/// Whether a legacy `uniforms` entry is the script's own state rather than
/// a uniform: a function, or an object with no vector components (`x`/`r`
/// keys) and no `length`. Synesthesia's scenes keep such things there
/// (thresholder stores a counter object); they are skipped without a word,
/// where a string or another non-number is still reported as a mistake.
fn is_script_state(value: &Value<'_>) -> bool {
    if value.is_function() {
        return true;
    }
    if value.is_array() {
        return false;
    }
    let Some(object) = value.as_object() else {
        return false;
    };
    !["x", "r", "length"]
        .iter()
        .any(|key| object.contains_key(*key).unwrap_or(false))
}

impl ScriptHost {
    /// Starts a script for a scene whose controls are `controls`.
    ///
    /// Evaluates `source` (the text of `script.js`), then calls `setup()`
    /// if it defined one, all under [`Budget::load`]. Control writes and
    /// event registrations `setup()` makes take effect from the first
    /// [`Self::frame`]. An empty `source` is a valid script that does
    /// nothing.
    ///
    /// `controls` and `meta` must be the banks later passed to `frame`: the
    /// names the script can use are fixed here. `meta` is normally
    /// [`strobe_scene::meta::bank`].
    pub fn new(
        source: &str,
        controls: &ControlBank,
        meta: &ControlBank,
        budget: Budget,
    ) -> Result<Self, ScriptError> {
        let runtime = Runtime::new()?;
        runtime.set_memory_limit(budget.memory_limit);
        runtime.set_max_stack_size(budget.max_stack);
        let deadline = Rc::new(Cell::new(None::<Instant>));
        let watch = Rc::clone(&deadline);
        let interrupted = Rc::new(Cell::new(false));
        let cut = Rc::clone(&interrupted);
        runtime.set_interrupt_handler(Some(Box::new(move || {
            let over = watch.get().is_some_and(|limit| Instant::now() >= limit);
            if over {
                cut.set(true);
            }
            over
        })));
        let context = Context::full(&runtime)?;
        let shared = Rc::new(Shared::new(controls, meta, budget.seed, deadline));
        let rejections = Rejections::default();
        track_rejections(&runtime, &rejections);

        shared.deadline.set(Some(Instant::now() + budget.load));
        let built = context.with(|ctx| -> Result<Globals, ScriptError> {
            install(&ctx, &shared)?;
            if budget.deterministic {
                crate::natives::install_deterministic(&ctx, &shared)?;
            }
            let inputs: Value<'_> = ctx.eval(INPUTS_PRELUDE)?;
            ctx.globals().set("inputs", inputs)?;
            ctx.globals().set("uniforms", Object::new(ctx.clone())?)?;
            let mut globals = Globals::build(&ctx, controls)?;
            globals.write(&ctx, &ScriptInputs::default(), controls)?;

            if let Err(error) = ctx.eval_with_options::<Value<'_>, _>(source, script_options()) {
                return Err(ScriptError::Load {
                    message: describe(&ctx, error),
                });
            }
            if !ctx.globals().get::<_, Value<'_>>("update")?.is_function() {
                globals.lexical_update =
                    lifecycle(&ctx, "update")?.map(|function| Persistent::save(&ctx, function));
            }
            globals.release_shadowed(&ctx);
            if let Some(function) = lifecycle(&ctx, "setup")?
                && let Err(error) = function.call::<_, ()>(())
            {
                return Err(ScriptError::Setup {
                    message: describe(&ctx, error),
                });
            }
            Ok(globals)
        });
        let built = built.and_then(|globals| {
            run_jobs(&context)
                .map(|()| globals)
                .map_err(|message| ScriptError::Load { message })
        });
        shared.deadline.set(None);
        // Before anything returns, so a load that fails drops no handle
        // after the runtime.
        drain_rejections(&rejections, &shared);
        let globals = built?;
        for name in &globals.skipped {
            shared.state.borrow_mut().log_once(
                ConsoleLevel::Warn,
                &format!(
                    "control `{name}` is not a global here, because the name is a script \
                     function or built in; read it by another name, or set it with \
                     setControl(\"{name}\", v)"
                ),
            );
        }
        shared.state.borrow_mut().uniforms.commit();

        Ok(Self {
            globals,
            shared,
            rejections,
            context,
            runtime,
            budget,
            consecutive_faults: 0,
            consecutive_timeouts: 0,
            interrupted,
            pauses: 0,
            retry_at: None,
            disabled: false,
            last_fault: None,
        })
    }

    /// Runs one frame: write globals, dispatch events, `update(dt)`,
    /// harvest. See the module docs for the exact order.
    ///
    /// Control writes the script made are applied to `controls` (and, for
    /// `meta/` writes, to `meta`) before this returns, so call `tick(dt)` on
    /// both banks afterwards. A fault does not stop those writes: they
    /// already happened, and unlike uniforms they are not replaced by the
    /// next good frame.
    pub fn frame(
        &mut self,
        dt: f32,
        inputs: &ScriptInputs<'_>,
        controls: &mut ControlBank,
        meta: &mut ControlBank,
    ) -> FrameOutput {
        let mut output = FrameOutput::default();
        self.frame_into(dt, inputs, controls, meta, &mut output);
        output
    }

    /// [`Self::frame`] into an output the caller keeps, which is cleared and
    /// refilled in place. A caller that runs a frame every frame passes the
    /// same `output` each time, and once its vectors have grown to size
    /// the host allocates nothing for it (the script's own work, in the
    /// engine, is its own).
    pub fn frame_into(
        &mut self,
        dt: f32,
        inputs: &ScriptInputs<'_>,
        controls: &mut ControlBank,
        meta: &mut ControlBank,
        output: &mut FrameOutput,
    ) {
        self.frame_within(self.budget.frame, dt, inputs, controls, meta, output);
    }

    /// Runs the frame the scene's load runs before its shaders are
    /// compiled, exactly as [`Self::frame`] but under [`Budget::load`]: it
    /// is paid while the scene loads, not on screen, and the uniforms it
    /// publishes are the ones the shaders declare. Cut at the frame budget,
    /// a first `update` that does set-up work would fault on a slow machine
    /// only, and its uniforms would never be declared (D324).
    pub fn load_frame(
        &mut self,
        dt: f32,
        inputs: &ScriptInputs<'_>,
        controls: &mut ControlBank,
        meta: &mut ControlBank,
    ) -> FrameOutput {
        let mut output = FrameOutput::default();
        self.load_frame_into(dt, inputs, controls, meta, &mut output);
        output
    }

    /// [`Self::load_frame`] into an output the caller keeps, as
    /// [`Self::frame_into`].
    pub fn load_frame_into(
        &mut self,
        dt: f32,
        inputs: &ScriptInputs<'_>,
        controls: &mut ControlBank,
        meta: &mut ControlBank,
        output: &mut FrameOutput,
    ) {
        self.frame_within(self.budget.load, dt, inputs, controls, meta, output);
    }

    /// [`Self::frame`] under a deadline of `budget` from now.
    fn frame_within(
        &mut self,
        budget: Duration,
        dt: f32,
        inputs: &ScriptInputs<'_>,
        controls: &mut ControlBank,
        meta: &mut ControlBank,
        output: &mut FrameOutput,
    ) {
        if self.disabled {
            self.finish(ScriptStatus::Disabled, output);
            return;
        }
        if let Some(at) = self.retry_at {
            if Instant::now() < at {
                self.finish(ScriptStatus::Paused, output);
                return;
            }
            // Try again; one more timeout pauses it again, for longer.
            self.retry_at = None;
            self.consecutive_faults = MAX_CONSECUTIVE_FAULTS - 1;
            self.consecutive_timeouts = MAX_CONSECUTIVE_FAULTS - 1;
        }
        self.interrupted.set(false);
        self.stage_final_pass(inputs);

        let began = Instant::now();
        self.shared.deadline.set(Some(began + budget));
        let bank: &ControlBank = controls;
        let outcome = self
            .context
            .with(|ctx| self.run(&ctx, dt, inputs, bank))
            .and_then(|()| run_jobs(&self.context))
            .map(|()| {
                self.context.with(|ctx| self.harvest_legacy_uniforms(&ctx));
            });
        self.shared.deadline.set(None);
        drain_rejections(&self.rejections, &self.shared);

        let status = match outcome {
            Ok(()) => {
                self.shared.state.borrow_mut().uniforms.commit();
                self.consecutive_faults = 0;
                if began.elapsed() > budget.saturating_mul(LATE) {
                    self.late()
                } else {
                    self.consecutive_timeouts = 0;
                    self.pauses = 0;
                    ScriptStatus::Running
                }
            }
            Err(message) => self.fault(&message, self.interrupted.get()),
        };
        self.apply_commands(controls, meta);
        self.finish(status, output);
    }

    /// The text of the most recent fault, if the script has faulted.
    pub fn last_fault(&self) -> Option<&str> {
        self.last_fault.as_deref()
    }

    /// Control writes queued and not yet applied: `setup()`'s, before the
    /// first frame applies them.
    #[cfg(test)]
    pub(crate) fn queued_commands(&self) -> usize {
        self.shared.state.borrow().commands.len()
    }

    /// Whether three faults in a row have switched the script off.
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Whether the script is waiting out a pause after three frames in a
    /// row ran past the time budget (D911). It tries again by itself.
    pub fn is_paused(&self) -> bool {
        self.retry_at.is_some()
    }

    /// Seals the script's uniforms and lists them as `(name, type)`: every
    /// uniform published so far (in `setup()` and any frames already run).
    ///
    /// Call this once the shaders have been compiled with that list. From
    /// then on a `setUniform` of any other name is refused with a console
    /// error and stores nothing, so the host can never ask for a shader
    /// recompile mid-show (D161). Declared uniforms keep updating.
    pub fn seal_uniforms(&mut self) -> Vec<(String, strobe_scene::assemble::ExtraType)> {
        self.shared.state.borrow_mut().uniforms.seal()
    }

    /// Seals the script's uniforms with exactly `names` declared: the
    /// uniforms the shaders were compiled with when this script is a fresh
    /// start of one that already ran under them (a playlist cueing its
    /// scene again). As with [`Self::seal_uniforms`], any other new name
    /// is refused from then on, while a declared name not set yet may
    /// still be set.
    ///
    /// `names` are also bound, in the order given, as by
    /// [`Self::bind_uniforms`]: they are the shaders' uniforms in the order
    /// the shaders declared them.
    pub fn seal_uniforms_to<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        self.shared.state.borrow_mut().uniforms.seal_to(names);
    }

    /// Chooses which uniforms [`FrameOutput::bound`] carries and in what
    /// order: normally the ones the shaders were compiled with, in the order
    /// they declared them, which can differ from the order the script first
    /// set them in. The names are resolved to the script's uniforms here,
    /// once, so a frame looks nothing up. Replaces an earlier choice; takes
    /// effect from the next frame, and [`Self::bound_uniforms_into`] reads
    /// it now.
    pub fn bind_uniforms<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        self.shared.state.borrow_mut().uniforms.bind(names);
    }

    /// Writes the current value of each bound uniform into `out`, which is
    /// cleared first: [`FrameOutput::bound`] as of the last frame, for a
    /// caller that has just bound or sealed and has no frame to read it from.
    pub fn bound_uniforms_into(&self, out: &mut Vec<[f32; 4]>) {
        self.shared.state.borrow().uniforms.bound_into(out);
    }

    /// Copies the final-pass downsample where `textureFinalPass` reads it.
    fn stage_final_pass(&self, inputs: &ScriptInputs<'_>) {
        let mut state = self.shared.state.borrow_mut();
        state.final_pass.clear();
        if let Some(pixels) = inputs.final_pass
            && pixels.len() == FINAL_PASS_BYTES
        {
            state.final_pass.extend_from_slice(pixels);
        }
    }

    /// The scripted part of a frame. Returns the fault text on failure.
    fn run<'js>(
        &self,
        ctx: &Ctx<'js>,
        dt: f32,
        inputs: &ScriptInputs<'_>,
        controls: &ControlBank,
    ) -> Result<(), String> {
        self.globals
            .write(ctx, inputs, controls)
            .map_err(|error| describe(ctx, error))?;
        self.dispatch(ctx, inputs, controls)?;

        let globals = ctx.globals();
        let update: Value<'js> = globals
            .get("update")
            .map_err(|error| describe(ctx, error))?;
        let update = match (update.as_function(), &self.globals.lexical_update) {
            (Some(function), _) => Some(function.clone()),
            (None, Some(saved)) => Some(
                saved
                    .clone()
                    .restore(ctx)
                    .map_err(|error| describe(ctx, error))?,
            ),
            (None, None) => None,
        };
        if let Some(function) = update {
            function
                .call::<_, ()>((f64::from(dt),))
                .map_err(|error| describe(ctx, error))?;
        }
        Ok(())
    }

    /// Calls the callback of every handler whose condition holds.
    fn dispatch<'js>(
        &self,
        ctx: &Ctx<'js>,
        inputs: &ScriptInputs<'_>,
        controls: &ControlBank,
    ) -> Result<(), String> {
        let globals = ctx.globals();
        let mut position = 0;
        loop {
            // The borrow ends before the callback runs: the callback may
            // register handlers or write controls, which borrow again.
            let due = {
                let mut state = self.shared.state.borrow_mut();
                let Some(handler) = state.handlers.get_mut(position) else {
                    break;
                };
                let value = source_value(handler.source, inputs, controls);
                handler
                    .step(value)
                    .map(|previous| (Rc::clone(&handler.callback), value, previous))
            };
            position += 1;
            let Some((callback, value, previous)) = due else {
                continue;
            };
            // A name on the global object first, so a script that reassigns
            // a `function` callback is followed; then the callbacks kept at
            // registration (a `const` one, or one passed by value, D414).
            let mut function: Value<'js> = globals
                .get(&*callback)
                .map_err(|error| describe(ctx, error))?;
            if !function.is_function() {
                function = callbacks(ctx)
                    .and_then(|kept| kept.get(&*callback))
                    .map_err(|error| describe(ctx, error))?;
            }
            if let Some(function) = function.as_function() {
                function
                    .call::<_, ()>((value, previous))
                    .map_err(|error| describe(ctx, error))?;
            }
        }
        Ok(())
    }

    /// Scans the deprecated `uniforms` object for values to publish.
    ///
    /// A bad entry is reported once and skipped; it does not fault the
    /// frame, because the rest of the object is still good.
    fn harvest_legacy_uniforms<'js>(&self, ctx: &Ctx<'js>) {
        let Ok(object) = ctx.globals().get::<_, Object<'js>>("uniforms") else {
            // Replaced by something that is not an object; nothing to scan.
            let _ = ctx.catch();
            return;
        };
        for entry in object.props::<String, Value<'js>>() {
            let Ok((name, value)) = entry else {
                // A property that throws when read is skipped; its exception
                // is cleared so the next call starts clean.
                let _ = ctx.catch();
                continue;
            };
            if is_script_state(&value) {
                continue;
            }
            if let Err(error) = stage_uniform(ctx, &self.shared, &name, &[value]) {
                let message = describe(ctx, error);
                self.shared
                    .state
                    .borrow_mut()
                    .log_once(ConsoleLevel::Error, &format!("uniforms.{name}: {message}"));
            }
        }
    }

    /// A frame that returned by itself long after its budget ([`LATE`]): the
    /// watchdog never saw it, because the interpreter asks the interrupt
    /// handler only every ten thousand loops and calls, and a few hundred
    /// slow native calls (`TypedArray.prototype.fill` over megabytes) are
    /// fewer than that. What it wrote is kept, since it finished; but it
    /// counts as a frame over the budget, so three in a row pause the script
    /// as three cut off do, and the show is not held at two seconds a frame
    /// for as long as the scene plays (D1188).
    fn late(&mut self) -> ScriptStatus {
        self.consecutive_timeouts += 1;
        if self.consecutive_timeouts >= MAX_CONSECUTIVE_FAULTS {
            self.pause()
        } else {
            ScriptStatus::Running
        }
    }

    /// Pauses the script after [`MAX_CONSECUTIVE_FAULTS`] frames over the
    /// time budget: 2 s the first time and 10 s each time after (D911).
    fn pause(&mut self) -> ScriptStatus {
        let wait = if self.pauses == 0 {
            self.budget.pause_first
        } else {
            self.budget.pause_later
        };
        self.pauses += 1;
        self.retry_at = Some(Instant::now() + wait);
        self.shared.state.borrow_mut().log(
            ConsoleLevel::Error,
            format!(
                "{SCRIPT_NAME} ran over its time budget {MAX_CONSECUTIVE_FAULTS} frames in \
                 a row; paused for {:.0} s, then it runs again",
                wait.as_secs_f32()
            ),
        );
        ScriptStatus::Paused
    }

    /// Records a fault and decides what follows it. Three thrown errors in
    /// a row switch the script off for good. Three frames in a row cut off
    /// by the time budget (`timed_out`) pause it instead, for 2 s and then
    /// 10 s each time, and it runs again afterwards: a slow machine (a
    /// power-saving state, a window drag, a virus scan) is not the script's
    /// fault (D911).
    fn fault(&mut self, message: &str, timed_out: bool) -> ScriptStatus {
        let mut state = self.shared.state.borrow_mut();
        state.uniforms.discard();
        self.consecutive_faults += 1;
        self.consecutive_timeouts = if timed_out {
            self.consecutive_timeouts + 1
        } else {
            0
        };
        // Once per distinct message: a fault that comes back every other
        // frame never disables the script, and would otherwise be thirty
        // lines a second. The status still reports every faulted frame.
        state.log_once(ConsoleLevel::Error, &format!("{SCRIPT_NAME}: {message}"));
        let mut kept = message.to_string();
        clip(&mut kept);
        self.last_fault = Some(kept);
        if self.consecutive_faults < MAX_CONSECUTIVE_FAULTS {
            return ScriptStatus::Faulted {
                consecutive: self.consecutive_faults,
            };
        }
        if timed_out && self.consecutive_timeouts >= MAX_CONSECUTIVE_FAULTS {
            drop(state);
            return self.pause();
        }
        self.disabled = true;
        state.log(
            ConsoleLevel::Error,
            format!(
                "{SCRIPT_NAME} disabled after {MAX_CONSECUTIVE_FAULTS} faulted frames in a \
                 row; reload the scene to run it again"
            ),
        );
        ScriptStatus::Disabled
    }

    /// Applies the control writes queued during the frame, in order, each
    /// to the bank it was aimed at.
    fn apply_commands(&self, controls: &mut ControlBank, meta: &mut ControlBank) {
        let mut state = self.shared.state.borrow_mut();
        let mut commands = std::mem::take(&mut state.commands);
        for command in commands.drain(..) {
            match command {
                Command::Set {
                    target,
                    index,
                    dimension,
                    values,
                    len,
                    normalized,
                } => {
                    let values = values.get(..len).unwrap_or(&values);
                    if normalized {
                        pick(target, controls, meta).set_normalized(index, dimension, values);
                    } else {
                        pick(target, controls, meta).set(index, dimension, values);
                    }
                }
                Command::Randomize(target, index) => {
                    pick(target, controls, meta).randomize(index, || state.next_unit());
                }
                Command::Default(target, index) => pick(target, controls, meta).set_default(index),
            }
        }
        state.commands = commands;
    }

    /// Collects the frame's output into `output`, over what it held.
    fn finish(&self, status: ScriptStatus, output: &mut FrameOutput) {
        let mut state = self.shared.state.borrow_mut();
        output.clear();
        state.uniforms.snapshot_into(&mut output.uniforms);
        state.uniforms.bound_into(&mut output.bound);
        // Moved line by line, not swapped, so `state.console` keeps the
        // capacity it has grown to as well.
        output.console.append(&mut state.console);
        output.status = status;
    }
}
