// ============================================================================
// Module:       strobe_app::generate
// Description:  Generated controls from inside the app: a child process of the
//               same executable runs strobe-autocontrol on its own context and
//               writes `<name>-auto.synScene`; the app polls it, never blocks.
//
// Dependencies: strobe-autocontrol, strobe-gfx (offscreen), serde_json;
//               strobe-diag (the data directory)
// ============================================================================

//! "Generate controls", the app's side (backlog U-03 and I-03, D202).
//!
//! `strobe-autocontrol` scores candidate controls by rendering the scene
//! many times. That cannot happen on the app's own context: the frame loop
//! would stop for seconds on an old laptop, and the output is on a
//! projector. So the app starts **itself** again as a worker,
//! `strobe --generate-controls <scene> --generate-library <dir>
//! --generate-report <file>`. The worker:
//! - opens its own offscreen context (`strobe_gfx::offscreen`: an EGL
//!   device, or one hidden window on Windows);
//! - runs the engine and writes the result as a **new** scene beside the
//!   library, `<name>-auto.synScene`, a copy whose licence and attribution
//!   files travel with it;
//! - writes a [`Summary`] as JSON and exits.
//!
//! The worker never writes the source scene. The app polls the child once a
//! frame with [`Job::poll`] and shows the summary for review. The operator
//! then opens the new scene, discards it ([`discard`], which deletes only a
//! folder this module wrote), or **saves the controls into the scene
//! itself** ([`save_into`], D488): only the files the generator rewrites
//! (`scene.json` and shader sources) are copied back, each one it replaces
//! is backed up where the Editor keeps its backups, and a scene changed
//! since it was measured is refused.
//!
//! A process boundary also means a driver crash during scoring takes down
//! the worker, not the show.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};
pub use strobe_autocontrol::report::Kept;
pub use strobe_autocontrol::suggest::AudioSuggestion;
use strobe_autocontrol::{
    Options, authored_controls, generate, generate_scripted, output_name, write_scene_to,
};
use strobe_gfx::offscreen::{self, ContextMode, Request};
use strobe_scene::SceneFolder;
use strobe_scene::control::ControlBank;
use strobe_scene::control::react::{Band, Follow, Reaction, Source};

/// The flag that makes the executable a worker.
pub const WORKER_FLAG: &str = "--generate-controls";

/// The longest a worker may run before it is stopped. Scoring a heavy scene
/// on an HD 4000 takes tens of seconds; minutes means something is stuck.
const MAX_RUNTIME: Duration = Duration::from_secs(10 * 60);

/// Numbers each worker's report file within this process.
static NEXT_REPORT: AtomicU64 = AtomicU64::new(0);

/// The suffix every generated scene folder carries
/// ([`strobe_autocontrol::output_name`]).
const GENERATED_SUFFIX: &str = "-auto.synScene";

/// What a worker reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    /// The scene's title.
    pub scene: String,
    /// The scene folder that was measured (never written).
    #[serde(default)]
    pub source: PathBuf,
    /// The new scene folder, when one was written.
    pub written: Option<PathBuf>,
    /// Where the scoring context came from.
    pub context: String,
    /// How many literals the analysis found.
    pub candidates: usize,
    /// The image difference between the original and the rewrite with every
    /// control at its default; zero when faithful.
    pub fidelity: Option<f32>,
    /// The controls made, strongest first.
    pub kept: Vec<Kept>,
    /// Suggested audio pairings, which the review can accept (D1348).
    pub suggestions: Vec<AudioSuggestion>,
    /// Why nothing could be measured, when that is the answer: the scene
    /// draws black, or its script could not run (not "no control found").
    #[serde(default)]
    pub not_measured: Option<String>,
}

/// A worker's whole answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// It ran.
    Done(Summary),
    /// It could not.
    Failed {
        /// Why, in a sentence.
        message: String,
    },
}

/// What the worker was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerArgs {
    /// The scene folder.
    pub scene: PathBuf,
    /// Where `<name>-auto.synScene` goes.
    pub library: PathBuf,
    /// Where the [`Outcome`] goes.
    pub report: PathBuf,
    /// Add to authored controls instead of refusing.
    pub merge: bool,
}

/// The worker: runs the engine and writes the outcome. Returns whether it
/// produced one (the exit status).
pub fn worker(args: &WorkerArgs) -> bool {
    let outcome = match run_worker(args) {
        Ok(summary) => Outcome::Done(summary),
        Err(message) => Outcome::Failed { message },
    };
    match write_outcome(&args.report, &outcome) {
        Ok(()) => true,
        Err(error) => {
            log::error!("could not write {}: {error}", args.report.display());
            false
        }
    }
}

fn run_worker(args: &WorkerArgs) -> Result<Summary, String> {
    let folder = SceneFolder::load(&args.scene)
        .map_err(|e| format!("could not read {}: {e}", args.scene.display()))?;
    let authored = authored_controls(&folder.def);
    if !authored.is_empty() && !args.merge {
        return Err(format!(
            "{} already has {} control(s) of its own; choose \"Add controls\" to keep them and add more",
            folder.def.title,
            authored.len()
        ));
    }
    let options = Options {
        merge: args.merge,
        ..Options::default()
    };
    let request = Request {
        mode: ContextMode::Auto,
        ..Request::default()
    };
    let (generated, context) = offscreen::run(
        &request,
        |why| log::info!("generate controls: {why}"),
        |gl, caps, context| {
            let line = format!("{context} | {}", caps.info.renderer);
            let made = match folder.script.as_deref().filter(|s| !s.trim().is_empty()) {
                // The script runs for every probe, as a loaded scene runs it.
                Some(source) => {
                    let script = crate::generate_script::factory(source, &folder.def.title);
                    generate_scripted(gl, caps, &folder, &options, script)
                }
                None => generate(gl, caps, &folder, &options),
            };
            made.map(|g| (g, line))
        },
    )
    .map_err(|e| format!("no GL context to measure with: {e}"))?
    .map_err(|e| e.to_string())?;

    let written = if generated.control_lines.is_empty() {
        None
    } else {
        Some(
            write_scene_to(
                &args.scene,
                &free_copy(&args.library, &args.scene)?,
                &generated,
                false,
            )
            .map_err(|e| format!("could not write the new scene: {e}"))?,
        )
    };
    let report = &generated.report;
    Ok(Summary {
        scene: report.scene.clone(),
        source: args.scene.clone(),
        written,
        context,
        candidates: report.candidates.len(),
        fidelity: report.fidelity,
        kept: report.kept_controls(),
        suggestions: report.suggestions.clone(),
        not_measured: report.why_not_measured(),
    })
}

/// Where in `library` a new generated copy of `scene` goes: the first of
/// `<name>-auto.synScene`, `<name>-2-auto.synScene`... not taken. An earlier
/// copy is never written over: the person may have played it for weeks and
/// saved presets in it, and nothing has asked (D1150).
fn free_copy(library: &Path, scene: &Path) -> Result<PathBuf, String> {
    /// The most copies of one scene.
    const MAX_COPIES: u32 = 99;
    let plain = output_name(scene);
    let stem = plain.strip_suffix(GENERATED_SUFFIX).unwrap_or(&plain);
    std::iter::once(plain.clone())
        .chain((2..=MAX_COPIES).map(|n| format!("{stem}-{n}{GENERATED_SUFFIX}")))
        .map(|name| library.join(name))
        .find(|path| !path.exists())
        .ok_or_else(|| {
            format!("the library already has {MAX_COPIES} generated copies of {stem}; delete some")
        })
}

/// Writes `outcome` beside its final name and renames it into place, so the
/// app never reads half a file.
fn write_outcome(path: &Path, outcome: &Outcome) -> io::Result<()> {
    let text = serde_json::to_string_pretty(outcome).map_err(io::Error::other)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}

/// A running worker.
#[derive(Debug)]
pub struct Job {
    child: Child,
    report: PathBuf,
    started: Instant,
    /// The scene being worked on, for the progress line.
    pub scene: String,
}

impl Job {
    /// Starts a worker on `scene`, writing into `library`. `exe` is this
    /// executable.
    ///
    /// # Errors
    ///
    /// When the process cannot be started.
    pub fn spawn(exe: &Path, scene: &Path, library: &Path, merge: bool) -> io::Result<Self> {
        let dir = strobe_diag::paths::base_dir().join("generate");
        std::fs::create_dir_all(&dir)?;
        let serial = NEXT_REPORT.fetch_add(1, Ordering::Relaxed);
        let report = dir.join(format!("{}-{serial}.json", std::process::id()));
        // A stale report under this name must not be read; a missing file is
        // the normal case.
        let _ = std::fs::remove_file(&report);
        let mut command = Command::new(exe);
        command
            .arg(WORKER_FLAG)
            .arg(scene)
            .arg("--generate-library")
            .arg(library)
            .arg("--generate-report")
            .arg(&report)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if merge {
            command.arg("--generate-merge");
        }
        let child = command.spawn()?;
        Ok(Self {
            child,
            report,
            started: Instant::now(),
            scene: strobe_scene::load::folder_title(scene),
        })
    }

    /// How long it has run.
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// The outcome, once the worker has ended; `None` while it runs. Never
    /// blocks.
    pub fn poll(&mut self) -> Option<Outcome> {
        let status = match self.child.try_wait() {
            Ok(Some(status)) => status,
            Ok(None) if self.started.elapsed() > MAX_RUNTIME => {
                self.stop();
                return Some(Outcome::Failed {
                    message: format!(
                        "stopped after {} minutes with no result",
                        MAX_RUNTIME.as_secs() / 60
                    ),
                });
            }
            Ok(None) => return None,
            Err(error) => {
                return Some(Outcome::Failed {
                    message: format!("lost track of the worker: {error}"),
                });
            }
        };
        let read = std::fs::read_to_string(&self.report)
            .ok()
            .and_then(|text| serde_json::from_str::<Outcome>(&text).ok());
        // Best effort: the report was read (or the worker was stopped); a
        // file left behind is harmless.
        let _ = std::fs::remove_file(&self.report);
        Some(read.unwrap_or_else(|| Outcome::Failed {
            message: format!(
                "the worker ended ({status}) without a result; the session log has its last words"
            ),
        }))
    }

    /// Stops the worker and waits for it.
    pub fn stop(&mut self) {
        // The worker may already have exited; stopping is all that is asked.
        let _ = self.child.kill();
        // Reaps the stopped worker; its status is not needed.
        let _ = self.child.wait();
        // Best effort: the report was read (or the worker was stopped); a
        // file left behind is harmless.
        let _ = std::fs::remove_file(&self.report);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // A worker must not outlive the app that started it.
        if matches!(self.child.try_wait(), Ok(None)) {
            self.stop();
        }
    }
}

/// The operator's edit of one generated control in the review (D219),
/// parallel to [`Summary::kept`].
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    /// Whether the control stays.
    pub keep: bool,
    /// The control's name, which the operator may change (D246). Checked
    /// when applied: a name the scene cannot declare is refused there.
    pub name: String,
    /// A slider's lower bound.
    pub min: f32,
    /// A slider's upper bound.
    pub max: f32,
    /// Whether it is to react as suggested once the scene plays (D1348).
    pub react: bool,
}

impl Review {
    /// The review of `kept` as the engine proposed it: kept, its own range.
    pub fn of(kept: &Kept) -> Self {
        Self {
            keep: true,
            name: kept.name.clone(),
            min: kept.min.first().copied().unwrap_or(0.0),
            max: kept.max.first().copied().unwrap_or(1.0),
            react: false,
        }
    }

    /// Whether the copy has to be written again for this. What a control
    /// reacts to is not in the scene's files.
    pub fn changes(&self, kept: &Kept) -> bool {
        Self {
            react: false,
            ..self.clone()
        } != Self::of(kept)
    }
}

/// The part of the sound a suggestion names, and what the review calls it.
pub fn heard(suggestion: &AudioSuggestion) -> Option<(Band, &'static str)> {
    match suggestion.band.as_str() {
        "syn_BassLevel" => Some((Band::Bass, "the bass")),
        "syn_HighLevel" => Some((Band::High, "the highs")),
        "syn_Level" => Some((Band::All, "the whole sound")),
        _ => None,
    }
}

/// The suggestions accepted in a review, waiting for the scene they are for
/// to play with its new controls (D1348).
#[derive(Debug, Clone, PartialEq)]
pub struct Accepted {
    /// The scene's folder.
    pub dir: PathBuf,
    /// Each control by its name in the scene, the band and how far.
    wanted: Vec<(String, Band, f32)>,
}

impl Accepted {
    /// What `reviews` accepted, for the scene in `dir`; `None` for nothing.
    pub fn of(summary: &Summary, reviews: &[Review], dir: &Path) -> Option<Self> {
        let wanted: Vec<_> = summary
            .suggestions
            .iter()
            .filter_map(|suggestion| {
                let at = summary
                    .kept
                    .iter()
                    .position(|kept| kept.name == suggestion.control)?;
                let review = reviews.get(at).filter(|r| r.keep && r.react)?;
                let (band, _) = heard(suggestion)?;
                Some((review.name.trim().to_string(), band, suggestion.amount))
            })
            .collect();
        (!wanted.is_empty()).then(|| Self {
            dir: dir.to_path_buf(),
            wanted,
        })
    }

    /// Makes the controls react if `bank` has them all; false while it does
    /// not, as before the scene is loaded again with them.
    pub fn apply(&self, bank: &mut ControlBank) -> bool {
        let found: Option<Vec<usize>> = self
            .wanted
            .iter()
            .map(|(name, ..)| bank.find(name))
            .collect();
        let Some(found) = found else { return false };
        let defs = bank.shared_defs();
        for (index, (_, band, amount)) in found.into_iter().zip(&self.wanted) {
            let source = Source::Band {
                band: *band,
                follow: Follow::Level,
            };
            let target = bank.target(index).copied().unwrap_or_default();
            if let Some(def) = defs.get(index) {
                let mut reaction = Reaction::new(source, def, &target);
                // As far as was suggested, the way that has room.
                reaction.amount = amount.copysign(reaction.amount);
                bank.set_reaction(index, reaction.checked());
            }
        }
        true
    }
}

/// What applying a review did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reviewed {
    /// Nothing was changed; the copy stands as written.
    AsWritten,
    /// The copy was written again with the kept controls and ranges.
    Rewritten,
    /// Every control was dropped, so the copy was deleted.
    Discarded,
}

/// Applies `reviews` (one per [`Summary::kept`]) to the copy the worker
/// wrote: written again with only the kept controls and their ranges
/// (`strobe_autocontrol::rewrite_chosen`, no measuring), or deleted when
/// none is kept. The measured source is read, never written.
///
/// # Errors
///
/// When the source changed since it was measured, or a file cannot be
/// read or written; the copy is then left as it was.
pub fn review(summary: &Summary, reviews: &[Review], library: &Path) -> Result<Reviewed, String> {
    let Some(written) = summary.written.as_ref() else {
        return Ok(Reviewed::AsWritten);
    };
    let unchanged = reviews.len() == summary.kept.len()
        && !summary
            .kept
            .iter()
            .zip(reviews)
            .any(|(kept, review)| review.changes(kept));
    if unchanged {
        return Ok(Reviewed::AsWritten);
    }
    let choices: Vec<strobe_autocontrol::Choice> = summary
        .kept
        .iter()
        .zip(reviews)
        .filter(|(_, review)| review.keep)
        .map(|(kept, review)| strobe_autocontrol::Choice {
            candidate: kept.candidate,
            name: review.name.trim().to_string(),
            context: kept.context.clone(),
            min: review.min,
            max: review.max,
        })
        .collect();
    if choices.is_empty() {
        discard(library, written).map_err(|e| e.to_string())?;
        return Ok(Reviewed::Discarded);
    }
    let folder = SceneFolder::load(&summary.source)
        .map_err(|e| format!("could not read {}: {e}", summary.source.display()))?;
    let generated =
        strobe_autocontrol::rewrite_chosen(&folder, &choices).map_err(|e| e.to_string())?;
    write_scene_to(&summary.source, written, &generated, true)
        .map_err(|e| format!("could not write the copy again: {e}"))?;
    Ok(Reviewed::Rewritten)
}

/// Deletes a scene this module wrote. Refuses anything that is not a
/// `*-auto.synScene` folder directly inside `library`, so a bad path can
/// never delete a source scene.
///
/// # Errors
///
/// When the folder is not one this module writes, or cannot be removed.
pub fn discard(library: &Path, written: &Path) -> io::Result<()> {
    let name = written
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let inside = written
        .parent()
        .zip(std::fs::canonicalize(library).ok())
        .and_then(|(parent, library)| {
            std::fs::canonicalize(parent)
                .ok()
                .map(|parent| parent == library)
        })
        .unwrap_or(false);
    if !name.ends_with(GENERATED_SUFFIX) || !inside {
        return Err(io::Error::other(format!(
            "{} is not a generated scene in the library",
            written.display()
        )));
    }
    std::fs::remove_dir_all(written)
}

/// Whether `file` (a path inside a scene folder) is one the generator
/// rewrites: the scene's `scene.json`, or a shader source. A picture, a
/// script or a texture in the copy is the source's own, as it was when it
/// was measured, and is never copied back.
fn generator_writes(file: &Path) -> bool {
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if name == "scene.json" {
        return true;
    }
    matches!(
        file.extension().and_then(|e| e.to_str()),
        Some("glsl" | "frag" | "fs")
    )
}

/// The files under `dir`, as paths relative to it, depth first.
fn files_in(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(dir.join(&relative))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Saves generated controls into the scene they were made for (D488): the
/// files of `written` (the reviewed copy) that the generator rewrites and
/// that differ from `source`'s are written over `source`'s, each replaced
/// file first backed up under `backups` for that scene (the Editor's
/// backups, so Restore backup undoes it). Returns the files written, as
/// paths inside the scene.
///
/// # Errors
///
/// When a file the save would replace changed after `since` (the scene was
/// edited while it was being measured: generate again), or a file cannot
/// be read, backed up or written. A refusal for a changed scene writes
/// nothing; an I/O failure part-way leaves the files written so far, each
/// with its backup.
pub fn save_into(
    written: &Path,
    source: &Path,
    backups: &Path,
    since: SystemTime,
) -> Result<Vec<String>, String> {
    let read =
        |path: &Path| std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()));
    let mut changes = Vec::new();
    let files = files_in(written).map_err(|e| format!("{}: {e}", written.display()))?;
    for relative in files.iter().filter(|f| generator_writes(f)) {
        let new = read(&written.join(relative))?;
        let target = source.join(relative);
        let old = match std::fs::read_to_string(&target) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("{}: {error}", target.display())),
        };
        if old.as_deref() == Some(new.as_str()) {
            continue;
        }
        let edited = std::fs::metadata(&target)
            .and_then(|m| m.modified())
            .is_ok_and(|modified| modified > since);
        if edited {
            return Err(format!(
                "{} changed after the scene was measured; generate the controls again",
                relative.display()
            ));
        }
        changes.push((relative.clone(), target, old, new));
    }
    let mut saved = Vec::new();
    for (relative, target, old, new) in changes {
        let label = relative.to_string_lossy().replace('\\', "/");
        if let Some(old) = old {
            crate::editor::backup(backups, source, &label, &old)
                .map_err(|e| format!("backing up {label}: {e}"))?;
        }
        crate::editor::write_atomically(&target, &new)
            .map_err(|e| format!("{}: {e}", target.display()))?;
        saved.push(label);
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    /// A scene folder and its generated copy in a fresh temporary folder.
    struct Pair {
        root: PathBuf,
    }

    impl Pair {
        fn new(tag: &str) -> Result<Self> {
            static COUNT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "strobe-save-into-{tag}-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            for dir in ["source", "copy"] {
                std::fs::create_dir_all(root.join(dir))?;
            }
            Ok(Self { root })
        }

        fn write(&self, side: &str, file: &str, text: &str) -> Result<()> {
            std::fs::write(self.root.join(side).join(file), text)?;
            Ok(())
        }

        fn read(&self, side: &str, file: &str) -> Result<String> {
            Ok(std::fs::read_to_string(self.root.join(side).join(file))?)
        }
    }

    impl Drop for Pair {
        fn drop(&mut self) {
            // Best effort: a temporary folder left behind is harmless.
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn saving_writes_only_the_rewritten_files_and_backs_them_up() -> Result<()> {
        let pair = Pair::new("save")?;
        pair.write("source", "scene.json", "{}")?;
        pair.write("source", "main.glsl", "x * 2.0")?;
        pair.write("source", "thumbnail.jpg", "new picture")?;
        // Measuring starts after the scene's files were last written.
        let since = SystemTime::now() + Duration::from_secs(1);
        pair.write("copy", "scene.json", "{ \"CONTROLS\": [] }")?;
        pair.write("copy", "main.glsl", "x * zoom")?;
        pair.write("copy", "thumbnail.jpg", "old picture")?;
        let backups = pair.root.join("backups");
        let saved = save_into(
            &pair.root.join("copy"),
            &pair.root.join("source"),
            &backups,
            since,
        )
        .map_err(anyhow::Error::msg)?;
        assert_eq!(
            saved,
            ["main.glsl", "scene.json"],
            "the two rewritten files"
        );
        assert_eq!(
            pair.read("source", "main.glsl")?,
            "x * zoom",
            "shader saved"
        );
        assert_eq!(
            pair.read("source", "thumbnail.jpg")?,
            "new picture",
            "a picture taken since is not overwritten with the old one"
        );
        assert_eq!(
            crate::editor::latest_backup(&backups, &pair.root.join("source"), "main.glsl")
                .as_deref(),
            Some("x * 2.0"),
            "what it replaced is backed up where the Editor's Restore finds it"
        );
        Ok(())
    }

    #[test]
    fn a_scene_edited_while_it_was_measured_is_refused_and_left_alone() -> Result<()> {
        let pair = Pair::new("edited")?;
        pair.write("source", "main.glsl", "x * 3.0")?;
        pair.write("copy", "main.glsl", "x * zoom")?;
        // Measured before the source was last written.
        let since = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options()
            .append(true)
            .open(pair.root.join("source").join("main.glsl"))?
            .set_modified(SystemTime::now())?;
        let refused = save_into(
            &pair.root.join("copy"),
            &pair.root.join("source"),
            &pair.root.join("backups"),
            since + Duration::from_secs(1800),
        );
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("generate the controls again")),
            "{refused:?}"
        );
        assert_eq!(
            pair.read("source", "main.glsl")?,
            "x * 3.0",
            "nothing written"
        );
        Ok(())
    }

    #[test]
    fn an_outcome_round_trips_through_json() -> Result<()> {
        let outcome = Outcome::Done(Summary {
            scene: "Plasma".to_owned(),
            source: PathBuf::from("lib/plasma.synScene"),
            written: Some(PathBuf::from("lib/plasma-auto.synScene")),
            context: "headless EGL device | llvmpipe".to_owned(),
            candidates: 12,
            fidelity: Some(0.0),
            kept: vec![Kept {
                candidate: 0,
                name: "speed".to_owned(),
                group: "Motion".to_owned(),
                kind: "time scale".to_owned(),
                default: vec![0.5],
                min: vec![0.0],
                max: vec![2.0],
                score: Some(0.12),
                context: "float t = TIME * 0.5;".to_owned(),
            }],
            suggestions: vec![AudioSuggestion {
                control: "speed".to_owned(),
                band: "syn_BassLevel".to_owned(),
                amount: 0.5,
                reason: "bass drives motion".to_owned(),
                expressible: false,
            }],
            not_measured: None,
        });
        let text = serde_json::to_string(&outcome)?;
        assert_eq!(
            serde_json::from_str::<Outcome>(&text)?,
            outcome,
            "the app reads what the worker wrote"
        );
        let failed = Outcome::Failed {
            message: "nope".to_owned(),
        };
        assert!(
            serde_json::to_string(&failed)?.contains("\"outcome\":\"failed\""),
            "tagged"
        );
        Ok(())
    }

    #[test]
    fn discard_only_removes_generated_scenes_inside_the_library() -> Result<()> {
        let root = std::env::temp_dir().join(format!("strobe-discard-{}", std::process::id()));
        let library = root.join("lib");
        let source = library.join("plasma.synScene");
        let generated = library.join("plasma-auto.synScene");
        let elsewhere = root.join("other-auto.synScene");
        for dir in [&source, &generated, &elsewhere] {
            std::fs::create_dir_all(dir)?;
        }
        assert!(
            discard(&library, &source).is_err(),
            "a source scene is refused"
        );
        assert!(
            discard(&library, &elsewhere).is_err(),
            "a generated-looking folder outside the library is refused"
        );
        assert!(source.is_dir() && elsewhere.is_dir(), "neither was touched");
        discard(&library, &generated)?;
        assert!(!generated.exists(), "the generated scene is gone");
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_review_rewrites_the_copy_drops_it_or_leaves_it() -> Result<()> {
        let root = std::env::temp_dir().join(format!("strobe-review-{}", std::process::id()));
        let library = root.join("lib");
        let source = library.join("pulse.synScene");
        std::fs::create_dir_all(&source)?;
        std::fs::write(source.join("scene.json"), "{}\n")?;
        std::fs::write(
            source.join("main.glsl"),
            "vec4 renderMain() {\n\
             \x20   float t = TIME * 0.5;\n\
             \x20   float rings = 12.0;\n\
             \x20   float d = length(_uv - 0.5);\n\
             \x20   vec3 tint = vec3(0.9, 0.4, 0.2);\n\
             \x20   return vec4(tint * (0.5 + 0.5 * sin(d * rings - t * 3.0)), 1.0);\n\
             }\n",
        )?;
        let folder = SceneFolder::load(&source)?;
        let candidates =
            strobe_autocontrol::analyze(&strobe_autocontrol::source::Sources::from_folder(&folder))
                .candidates;
        let kept: Vec<Kept> = candidates
            .iter()
            .take(2)
            .enumerate()
            .map(|(i, c)| Kept {
                candidate: c.id,
                name: format!("knob_{i}"),
                group: c.group.ui_name().to_owned(),
                kind: c.kind.label().to_owned(),
                default: c.default.clone(),
                min: c.min.clone(),
                max: c.max.clone(),
                score: Some(0.1),
                context: c.context.trim().to_owned(),
            })
            .collect();
        anyhow::ensure!(
            kept.len() == 2,
            "the scene has a speed and a colour: {candidates:?}"
        );
        // What the worker would have written.
        let choices: Vec<strobe_autocontrol::Choice> = kept
            .iter()
            .map(|k| strobe_autocontrol::Choice {
                candidate: k.candidate,
                name: k.name.clone(),
                context: k.context.clone(),
                min: k.min.first().copied().unwrap_or(0.0),
                max: k.max.first().copied().unwrap_or(1.0),
            })
            .collect();
        let generated = strobe_autocontrol::rewrite_chosen(&folder, &choices)?;
        // An earlier copy, which the person kept and saved a preset in.
        let kept_copy = library.join("pulse-auto.synScene");
        std::fs::create_dir_all(kept_copy.join("presets"))?;
        std::fs::write(kept_copy.join("presets/mine.json"), "mine")?;
        let free = free_copy(&library, &source).map_err(anyhow::Error::msg)?;
        assert_eq!(
            free,
            library.join("pulse-2-auto.synScene"),
            "a new copy goes beside the earlier one"
        );
        let written = write_scene_to(&source, &free, &generated, false)?;
        let summary = Summary {
            scene: "Pulse".to_owned(),
            source: source.clone(),
            written: Some(written.clone()),
            context: String::new(),
            candidates: candidates.len(),
            fidelity: Some(0.0),
            kept: kept.clone(),
            suggestions: Vec::new(),
            not_measured: None,
        };
        let proposed: Vec<Review> = kept.iter().map(Review::of).collect();
        assert_eq!(
            review(&summary, &proposed, &library).map_err(anyhow::Error::msg)?,
            Reviewed::AsWritten,
            "nothing edited, nothing written"
        );

        let mut edited = proposed.clone();
        edited[1].keep = false;
        edited[0].max = edited[0].min + 42.0;
        assert_eq!(
            review(&summary, &edited, &library).map_err(anyhow::Error::msg)?,
            Reviewed::Rewritten,
            "edited, so written again"
        );
        let copy = SceneFolder::load(&written)?;
        let names: Vec<&str> = copy.def.controls.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["knob_0"], "only the kept control is left");
        let text = std::fs::read_to_string(written.join("scene.json"))?;
        assert!(
            text.contains(&format!("{:?}", edited[0].max)),
            "with its new range: {text}"
        );
        assert!(
            std::fs::read_to_string(source.join("main.glsl"))?.contains("TIME * 0.5"),
            "the source is untouched"
        );

        // A rename is written under the new name (D246); one the scene
        // cannot declare is refused with the reason, and the copy stays.
        edited[0].name = " pulse_rate ".to_owned();
        assert_eq!(
            review(&summary, &edited, &library).map_err(anyhow::Error::msg)?,
            Reviewed::Rewritten,
            "renamed, so written again"
        );
        let copy = SceneFolder::load(&written)?;
        let names: Vec<&str> = copy.def.controls.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["pulse_rate"],
            "the control has its new name, trimmed"
        );
        edited[0].name = "vec2".to_owned();
        let refused = review(&summary, &edited, &library);
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("cannot be a control's name")),
            "a GLSL type is refused: {refused:?}"
        );
        assert!(written.is_dir(), "a refused rename leaves the copy");
        edited[0].name = kept[0].name.clone();

        let none: Vec<Review> = proposed
            .iter()
            .map(|r| Review {
                keep: false,
                ..r.clone()
            })
            .collect();
        assert_eq!(
            review(&summary, &none, &library).map_err(anyhow::Error::msg)?,
            Reviewed::Discarded,
            "nothing kept, so the copy goes"
        );
        assert!(!written.exists(), "deleted");
        assert!(source.is_dir(), "and the source stays");
        assert_eq!(
            std::fs::read_to_string(kept_copy.join("presets/mine.json"))?,
            "mine",
            "neither writing, reviewing nor discarding touched the earlier copy"
        );
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn an_accepted_idea_waits_for_its_control_and_then_makes_it_react() -> Result<()> {
        let kept = |name: &str| Kept {
            candidate: 0,
            name: name.to_owned(),
            group: "Shape".to_owned(),
            kind: "scale".to_owned(),
            default: vec![0.5],
            min: vec![0.0],
            max: vec![1.0],
            score: None,
            context: String::new(),
        };
        let idea = |control: &str, band: &str| AudioSuggestion {
            control: control.to_owned(),
            band: band.to_owned(),
            amount: 0.3,
            reason: String::new(),
            expressible: true,
        };
        let summary = Summary {
            scene: "Scene".to_owned(),
            source: PathBuf::from("a.synScene"),
            written: None,
            context: String::new(),
            candidates: 2,
            fidelity: None,
            kept: vec![kept("zoom"), kept("glow")],
            suggestions: vec![idea("zoom", "syn_BassLevel"), idea("glow", "syn_HighLevel")],
            not_measured: None,
        };
        let mut reviews: Vec<Review> = summary.kept.iter().map(Review::of).collect();
        let dir = Path::new("a.synScene");
        assert_eq!(Accepted::of(&summary, &reviews, dir), None, "none unasked");
        reviews[0].react = true;
        reviews[0].name = " size ".to_owned();
        reviews[1].react = true;
        reviews[1].keep = false;
        let accepted = Accepted::of(&summary, &reviews, dir)
            .ok_or_else(|| anyhow::anyhow!("one was accepted"))?;

        let bank = |names: [&str; 2]| -> Result<ControlBank> {
            let json = format!(
                r#"{{"CONTROLS":[{{"NAME":"{}","TYPE":"slider"}},{{"NAME":"{}","TYPE":"slider"}}]}}"#,
                names[0], names[1]
            );
            Ok(ControlBank::new(
                strobe_scene::SceneDef::parse(&json, "t")?.controls,
            )?)
        };
        let mut before = bank(["speed", "tint"])?;
        assert!(
            !accepted.apply(&mut before),
            "the scene as it was: it waits"
        );
        assert_eq!(before.reactions().count(), 0, "and nothing reacts");

        let mut after = bank(["size", "glow"])?;
        assert!(
            accepted.apply(&mut after),
            "the scene with its new controls"
        );
        let made: Vec<_> = after.reactions().collect();
        assert_eq!(made.len(), 1, "not the one that was dropped: {made:?}");
        let reaction = after
            .reaction(0)
            .ok_or_else(|| anyhow::anyhow!("under its new name"))?;
        assert_eq!(
            reaction.source,
            Source::Band {
                band: Band::Bass,
                follow: Follow::Level
            },
            "the band suggested"
        );
        assert!(
            (reaction.amount.abs() - 0.3).abs() < 1e-6,
            "as far as suggested"
        );
        Ok(())
    }
}
