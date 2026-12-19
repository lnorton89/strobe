// ============================================================================
// Module:       strobe_app::import
// Description:  Shadertoy import inside the app: a worker thread that runs the
//               converter, the UI's import state, and the localhost listener's
//               handler.
//
// Dependencies: strobe-shadertoy (import, acquire, listener); std::sync::mpsc
// ============================================================================

//! Importing a Shadertoy shader into the running app.
//!
//! ## Threads
//!
//! Three threads touch an import, and only one of them has a GL context:
//!
//! ```text
//! event loop  --Job-->  import worker  --Done-->  event loop
//!                          (convert, write,         (rescan, select,
//!                           download textures)       load: GL, main thread)
//! listener thread --Job(+reply)--> import worker --Reply--> listener thread
//! ```
//!
//! Everything slow and blocking (reading the file, the REST call, texture
//! downloads of up to ten seconds each, conversion, writing the folder)
//! runs on the **worker**. The event loop only ever does a non-blocking
//! `try_recv` on the results, once per wake-up, and compiles the new scene
//! itself, because shader compilation needs the context that thread owns.
//!
//! The queue is bounded ([`QUEUE`]); a full queue refuses the job with a
//! message instead of growing. Jobs run one at a time, in order.
//!
//! ## Sources
//!
//! A [`Job`] carries an [`Input`]: text the person typed or dropped (a file
//! path, a Shadertoy id or URL; the worker classifies it), or JSON that
//! arrived over the listener. Both end in `strobe_shadertoy::import`.
//!
//! ## Where imports go (D547)
//!
//! Into `shadertoy-imports` inside the `user-scenes` folder ([`imports_dir`]),
//! not into the library folder: `scenes/` is tracked by git and holds only
//! original work, and an imported shader is someone else's. The library
//! lists that folder through `user-scenes`, which is searched through its
//! subfolders (D546), or on its own when `user-scenes` is not listed.
//!
//! ## Several at once (D712)
//!
//! Several exports dropped together, a dropped folder of them, or exports
//! arriving in the watched drop folder, are a [`Batch`]: each is imported
//! on the same worker, none is played, a scene already in the library is
//! counted and left as it is (no "Replace?" for each), and when the last
//! is done one summary says what converted and what was refused, and why.
//! The batch feeds the worker [`BATCH_IN_FLIGHT`] jobs at a time, so it
//! never fills the queue the pane and the browser share.
//!
//! Every finished import, one or a batch, leaves a [`ResultItem`] for the
//! pane's results list: its picture once rendered, and the converter's
//! diagnostics with their kind, pass, channel and advice.
//!
//! ## Re-importing
//!
//! A scene already in the library is not replaced silently: the worker
//! answers [`ImportError::Exists`], the panel shows "Replace / Cancel", and
//! Replace sends the same input again with `replace` set (D113). The
//! userscript gets a 409 and asks the same question in the browser.

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;
use strobe_shadertoy::acquire::{ApiKey, AssetCache, Endpoints, UreqFetch};
use strobe_shadertoy::import::{
    Diagnostic, Downloader, ImportError, ImportOptions, Imported, Source, import_file, import_id,
    import_json,
};
use strobe_shadertoy::listener::{Handler, Reply, Submission};

/// The folder inside `user-scenes` that Shadertoy imports are written
/// into (D547).
pub const IMPORTS_FOLDER: &str = "shadertoy-imports";

/// Where Shadertoy imports are written (D547): [`IMPORTS_FOLDER`] inside
/// the `user-scenes` folder, found as a scene folder is
/// (`library::resolve`), else beside the library folder `library`.
pub fn imports_dir(library: &Path) -> PathBuf {
    let user_scenes = Path::new(crate::prefs::SceneFoldersPref::DEFAULT);
    imports_dir_with(library, &crate::library::resolve(user_scenes))
}

/// [`imports_dir`] with the `user-scenes` folder already resolved: used
/// when it is a folder, else the one beside `library` (made by the first
/// import).
pub fn imports_dir_with(library: &Path, user_scenes: &Path) -> PathBuf {
    let user = if user_scenes.is_dir() {
        user_scenes.to_path_buf()
    } else {
        library.parent().map_or_else(
            || user_scenes.to_path_buf(),
            |parent| parent.join(crate::prefs::SceneFoldersPref::DEFAULT),
        )
    };
    user.join(IMPORTS_FOLDER)
}

/// Jobs that may wait for the worker.
pub const QUEUE: usize = 16;

/// How long a browser request waits for its import before the listener
/// gives up on it. An import with several textures on a slow link can take
/// a minute.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(120);

/// What to import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// A file path, shader id or URL, as typed or dropped.
    Text(String),
    /// A shader's JSON, from the browser userscript.
    Json {
        /// The shader JSON.
        text: String,
        /// The page it came from, for the log.
        origin: Option<String>,
    },
}

impl Input {
    /// A short name for messages: the typed text, or where the JSON came from.
    pub fn label(&self) -> String {
        // The last path or URL segment, whichever separator the person's
        // system uses (a Windows path is not a path on every host).
        let shorten = |text: &str| -> String {
            let text = text
                .trim()
                .trim_matches(['"', '\''])
                .trim_end_matches(['/', '\\']);
            let name = text.rsplit(['/', '\\']).next().unwrap_or(text);
            name.chars().take(60).collect()
        };
        match self {
            Self::Text(text) => shorten(text),
            Self::Json {
                origin: Some(origin),
                ..
            } => shorten(origin),
            Self::Json { origin: None, .. } => "a shader from the browser".to_string(),
        }
    }
}

/// One unit of work for the worker.
pub struct Job {
    /// What to import.
    pub input: Input,
    /// Replace an existing scene of the same name.
    pub replace: bool,
    /// Where to send the outcome for a waiting browser request.
    pub reply: Option<SyncSender<Reply>>,
    /// Part of a [`Batch`]: its outcome goes to the batch, not the pane.
    pub batch: bool,
}

/// A finished job.
pub struct Done {
    /// The input, so a "Replace" can send it again.
    pub input: Input,
    /// What happened.
    pub result: Result<Imported, ImportError>,
    /// It came from the browser listener, which answered the browser
    /// itself; the Import panel never queued it.
    pub from_listener: bool,
    /// It is part of a [`Batch`] (D712).
    pub batch: bool,
}

/// What the worker needs to know.
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// The folder imports are written into ([`imports_dir`], D547).
    pub library: PathBuf,
    /// The data directory: the API key, the texture cache.
    pub data_dir: PathBuf,
    /// Fetch missing textures from Shadertoy.
    pub download_textures: bool,
}

/// Why a job was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SubmitError {
    /// The worker is busy and its queue is full.
    #[error("{QUEUE} imports are already waiting; try again in a moment")]
    Full,
    /// The worker has stopped (the app is closing).
    #[error("the importer has stopped")]
    Stopped,
}

/// The worker thread and its two channels.
pub struct Service {
    /// The "Import precision" setting, read by the worker for each job
    /// (I-10): half-float feedback buffers instead of Shadertoy's 32-bit.
    half_precision: Arc<AtomicBool>,
    jobs: SyncSender<Job>,
    done: Receiver<Done>,
    _thread: JoinHandle<()>,
}

impl Service {
    /// Starts the worker.
    pub fn start(config: WorkerConfig) -> std::io::Result<Self> {
        let (jobs, queue) = sync_channel::<Job>(QUEUE);
        let (finished, done) = std::sync::mpsc::channel::<Done>();
        let half_precision = Arc::new(AtomicBool::new(false));
        let worker_precision = Arc::clone(&half_precision);
        let thread = std::thread::Builder::new()
            .name("strobe-import".to_string())
            .spawn(move || work(&queue, &finished, &config, &worker_precision))?;
        Ok(Self {
            half_precision,
            jobs,
            done,
            _thread: thread,
        })
    }

    /// Sets the "Import precision" setting for the jobs that start from now
    /// on: `true` leaves feedback buffers at half floats, for a slow machine
    /// (I-10).
    pub fn set_half_precision(&self, half: bool) {
        self.half_precision.store(half, Ordering::Relaxed);
    }

    /// Queues `input` without blocking.
    pub fn submit(&self, input: Input, replace: bool) -> Result<(), SubmitError> {
        self.send(Job {
            input,
            replace,
            reply: None,
            batch: false,
        })
    }

    /// Queues one shader of a [`Batch`] without blocking. It never
    /// replaces a scene already in the library.
    pub fn submit_batch(&self, input: Input) -> Result<(), SubmitError> {
        self.send(Job {
            input,
            replace: false,
            reply: None,
            batch: true,
        })
    }

    fn send(&self, job: Job) -> Result<(), SubmitError> {
        self.jobs.try_send(job).map_err(|error| match error {
            TrySendError::Full(_) => SubmitError::Full,
            TrySendError::Disconnected(_) => SubmitError::Stopped,
        })
    }

    /// A finished job, if one is waiting. Never blocks.
    pub fn try_next(&self) -> Option<Done> {
        self.done.try_recv().ok()
    }

    /// The listener's handler: queues the browser's shader and waits for the
    /// worker's answer, which it returns to the browser.
    pub fn listener_handler(&self) -> Arc<Handler> {
        let jobs = self.jobs.clone();
        Arc::new(move |submission: Submission| {
            let (reply, answer) = sync_channel(1);
            let job = Job {
                input: Input::Json {
                    text: submission.shader,
                    origin: submission.page_url,
                },
                replace: submission.replace,
                reply: Some(reply),
                batch: false,
            };
            match jobs.try_send(job) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    return Reply::Busy(SubmitError::Full.to_string());
                }
                Err(TrySendError::Disconnected(_)) => {
                    return Reply::Busy(SubmitError::Stopped.to_string());
                }
            }
            answer.recv_timeout(REPLY_TIMEOUT).unwrap_or_else(|_| {
                Reply::Failed(
                    "Strobe did not finish the import in time; check its console".to_string(),
                )
            })
        })
    }
}

/// The worker's loop: one job at a time until the queue closes.
fn work(
    queue: &Receiver<Job>,
    finished: &std::sync::mpsc::Sender<Done>,
    config: &WorkerConfig,
    half_precision: &AtomicBool,
) {
    let fetch = UreqFetch::new();
    let endpoints = Endpoints::from_env();
    let cache = AssetCache::in_data_dir(&config.data_dir);
    while let Ok(job) = queue.recv() {
        let options = ImportOptions {
            replace: job.replace,
            half_precision_buffers: half_precision.load(Ordering::Relaxed),
            downloader: config.download_textures.then_some(Downloader {
                fetch: &fetch,
                endpoints: &endpoints,
                cache: &cache,
            }),
            ..ImportOptions::offline(&config.library)
        };
        let result = run(&job.input, &options, &fetch, &endpoints, config);
        if let Some(reply) = &job.reply {
            // The requester (a browser connection) has gone; the import
            // itself is done and logged.
            let _ = reply.send(Reply::from_import(&result));
        }
        if finished
            .send(Done {
                from_listener: job.reply.is_some(),
                batch: job.batch,
                input: job.input,
                result,
            })
            .is_err()
        {
            return;
        }
    }
}

/// Runs one import with the route its input implies.
fn run(
    input: &Input,
    options: &ImportOptions<'_>,
    fetch: &UreqFetch,
    endpoints: &Endpoints,
    config: &WorkerConfig,
) -> Result<Imported, ImportError> {
    match input {
        Input::Json { text, origin } => {
            if let Some(origin) = origin {
                log::info!("importing a shader sent from {origin}");
            }
            import_json(text, options)
        }
        Input::Text(text) => match Source::classify(text)? {
            Source::File(path) => import_file(&path, options),
            Source::Id(id) => {
                let key = ApiKey::find(&config.data_dir)?;
                import_id(&id, &key, fetch, endpoints, options)
            }
        },
    }
}

/// What the import panel's status line shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Status {
    /// Nothing has been imported this session.
    #[default]
    Idle,
    /// A job is queued or running.
    Working(String),
    /// The last import succeeded.
    Done(String),
    /// The last import succeeded with warnings (listed in the console).
    Warned(String),
    /// The last import failed.
    Failed(String),
}

/// A re-import waiting for the person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacePrompt {
    /// The input to send again with `replace`.
    pub input: Input,
    /// The scene already in the library.
    pub title: String,
}

/// The import panel's state and the rules for updating it.
#[derive(Debug, Default)]
pub struct State {
    /// The path/id field's text.
    pub text: String,
    /// The status line.
    pub status: Status,
    /// A pending "replace?" question.
    pub prompt: Option<ReplacePrompt>,
    /// Jobs queued or running.
    pub in_flight: usize,
    /// A file is being dragged over the window.
    pub drop_hover: bool,
    /// The folder of the last scene this pane imported and loaded, so the
    /// pane can offer to generate controls for it (U-03, D246).
    pub last: Option<PathBuf>,
    /// The batch being imported, if one is (D712).
    pub batch: Option<Batch>,
    /// What the last import or batch did, shader by shader, for the pane's
    /// results list (D712).
    pub results: Vec<ResultItem>,
}

/// What finishing a job means for the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A scene was written at this folder: rescan and load it.
    Imported(PathBuf),
    /// The scene is already in the library, at this folder; the panel
    /// asks whether to replace it. A caller that only needs the scene (a
    /// cue being added, D229) can use it as it is.
    Exists(PathBuf),
    /// Nothing changed in the library.
    Unchanged,
}

impl State {
    /// Records that `input` was queued.
    pub fn queued(&mut self, input: &Input) {
        self.in_flight += 1;
        self.prompt = None;
        self.status = Status::Working(format!("Importing {}…", input.label()));
    }

    /// Records a job that could not be queued.
    pub fn refused(&mut self, error: SubmitError) {
        self.status = Status::Failed(error.to_string());
    }

    /// Applies a finished job: updates the status and prompt, and logs what
    /// a person should see in the console. Returns what to do to the library.
    ///
    /// A job from the browser listener was never counted by [`Self::queued`]
    /// and its browser has had its answer (and asks its own "replace?"), so
    /// it leaves the count and the prompt alone, and shows on the status
    /// line only while the panel has no import of its own running.
    pub fn finished(&mut self, done: Done) -> Outcome {
        if done.from_listener {
            let shown = self.in_flight == 0;
            let (status, prompt) = (self.status.clone(), self.prompt.take());
            let results = self.results.clone();
            let outcome = self.apply(done);
            self.prompt = prompt;
            if !shown || matches!(outcome, Outcome::Exists(_)) {
                self.status = status;
                self.results = results;
            }
            return outcome;
        }
        self.in_flight = self.in_flight.saturating_sub(1);
        self.apply(done)
    }

    /// [`Self::finished`]'s status line, prompt and log lines for `done`.
    fn apply(&mut self, done: Done) -> Outcome {
        let item = ResultItem::new(&done.input, &done.result);
        if !matches!(item.outcome, ItemOutcome::Already { .. }) {
            // Newest first, after what a batch before it said: one more
            // import does not wipe a batch's refusals and warnings.
            self.results.insert(0, item);
            self.results.truncate(MAX_BATCH);
        }
        match done.result {
            Ok(imported) => {
                let verb = if imported.replaced {
                    "Replaced"
                } else {
                    "Imported"
                };
                log::info!(
                    "{verb} \"{}\" as {} ({} file(s), {} texture(s), {} missing)",
                    imported.title,
                    imported.folder,
                    imported.files,
                    imported.textures_found,
                    imported.textures_missing
                );
                for warning in &imported.warnings {
                    log::warn!("import \"{}\": {warning}", imported.title);
                }
                self.status = if imported.warnings.is_empty() {
                    Status::Done(format!("{verb} \"{}\".", imported.title))
                } else {
                    Status::Warned(format!(
                        "{verb} \"{}\" with {} warning(s); see the console.",
                        imported.title,
                        imported.warnings.len()
                    ))
                };
                self.prompt = None;
                Outcome::Imported(imported.dir)
            }
            Err(ImportError::Exists { title, dir, .. }) => {
                self.status = Status::Failed(format!("\"{title}\" is already in the library."));
                self.prompt = Some(ReplacePrompt {
                    input: done.input,
                    title,
                });
                Outcome::Exists(dir)
            }
            Err(error) => {
                self.status = Status::Failed(error.to_string());
                Outcome::Unchanged
            }
        }
    }

    /// The person chose Replace: the input to send again.
    pub fn confirm_replace(&mut self) -> Option<Input> {
        self.prompt.take().map(|prompt| prompt.input)
    }

    /// The person chose Cancel.
    pub fn cancel_replace(&mut self) {
        if self.prompt.take().is_some() {
            self.status = Status::Idle;
        }
    }
}

/// The most jobs a [`Batch`] has on the worker at once, so the pane and
/// the browser always find room in the queue ([`QUEUE`]).
pub const BATCH_IN_FLIGHT: usize = 2;

/// The most exports one batch takes (a folder past it is cut, in name
/// order, and the summary says so).
pub const MAX_BATCH: usize = 500;

/// What one import did, for the pane's results list (D712).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultItem {
    /// The file or input it came from, short ([`Input::label`]).
    pub label: String,
    /// What happened.
    pub outcome: ItemOutcome,
    /// The scene's picture, once one is known: rendered after the import
    /// (D547), or the one a scene already in the library has.
    pub thumbnail: Option<PathBuf>,
}

/// What happened to one import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemOutcome {
    /// Queued or running.
    Waiting,
    /// Written as a scene, with what it lost.
    Converted {
        /// The scene's title.
        title: String,
        /// Its folder.
        dir: PathBuf,
        /// An earlier import of it was replaced.
        replaced: bool,
        /// Textures it still reads black.
        textures_missing: usize,
        /// What the converter reported (D712).
        diagnostics: Vec<Diagnostic>,
    },
    /// Already in the library, left as it was.
    Already {
        /// The scene's title.
        title: String,
        /// Its folder.
        dir: PathBuf,
    },
    /// Nothing written, and why.
    Refused(String),
}

impl ResultItem {
    /// The item for `input` finished with `result`.
    pub fn new(input: &Input, result: &Result<Imported, ImportError>) -> Self {
        let outcome = match result {
            Ok(imported) => ItemOutcome::Converted {
                title: imported.title.clone(),
                dir: imported.dir.clone(),
                replaced: imported.replaced,
                textures_missing: imported.textures_missing,
                diagnostics: imported.warnings.clone(),
            },
            Err(ImportError::Exists { title, dir, .. }) => ItemOutcome::Already {
                title: title.clone(),
                dir: dir.clone(),
            },
            Err(error) => ItemOutcome::Refused(error.to_string()),
        };
        Self {
            label: input.label(),
            outcome,
            thumbnail: None,
        }
    }

    /// The scene folder it names, when it names one.
    pub fn dir(&self) -> Option<&Path> {
        match &self.outcome {
            ItemOutcome::Converted { dir, .. } | ItemOutcome::Already { dir, .. } => Some(dir),
            ItemOutcome::Waiting | ItemOutcome::Refused(_) => None,
        }
    }
}

/// Several Shadertoy exports being imported together (D712): fed to the
/// worker a few at a time, none played, one summary at the end.
#[derive(Debug, Default)]
pub struct Batch {
    /// Inputs not yet sent to the worker, in order.
    waiting: VecDeque<Input>,
    /// Sent and not yet finished.
    in_flight: usize,
    /// One per input, in the order taken.
    items: Vec<(Input, ResultItem)>,
    /// Exports left out past [`MAX_BATCH`], each counted once however
    /// often the watched folder offers it again (D782).
    cut: BTreeSet<PathBuf>,
    /// Exports taken again while on the worker (a file fixed and re-taken
    /// mid-import, D782): sent again once the first read finishes.
    again: Vec<Input>,
    /// Exports finished, so [`Self::progress`] costs nothing per frame.
    done: usize,
    /// The progress last shown, with the count left out, so the line is
    /// rebuilt only on a change.
    shown: Option<(usize, usize, usize)>,
}

impl Batch {
    /// A batch of these exports.
    pub fn new(files: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut batch = Self::default();
        batch.extend(files);
        batch
    }

    /// Adds more exports (another drop, a new arrival in the watched
    /// folder). One still waiting is not taken twice; one taken again after
    /// it finished (the watched folder saw the file change: a refused
    /// half-copy completed) is imported again, and one taken again while
    /// on the worker is sent again once that read finishes (D782). Past
    /// [`MAX_BATCH`] they are left out, counted once each, and returned, so
    /// the watched folder can offer them again once the batch is done.
    pub fn extend(&mut self, files: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        let mut left_out = Vec::new();
        for file in files {
            let input = Input::Text(file.display().to_string());
            if let Some((_, slot)) = self.items.iter_mut().find(|(taken, _)| *taken == input) {
                if !matches!(slot.outcome, ItemOutcome::Waiting) {
                    slot.outcome = ItemOutcome::Waiting;
                    slot.thumbnail = None;
                    self.done = self.done.saturating_sub(1);
                    self.waiting.push_back(input);
                } else if !self.waiting.contains(&input) && !self.again.contains(&input) {
                    self.again.push(input);
                }
                continue;
            }
            if self.items.len() >= MAX_BATCH {
                self.cut.insert(file.clone());
                left_out.push(file);
                continue;
            }
            self.items.push((
                input.clone(),
                ResultItem {
                    label: input.label(),
                    outcome: ItemOutcome::Waiting,
                    thumbnail: None,
                },
            ));
            self.waiting.push_back(input);
        }
        left_out
    }

    /// The progress, when it differs from what was last shown; marks it
    /// shown.
    pub fn progress_changed(&mut self) -> Option<(usize, usize)> {
        let (finished, total) = self.progress();
        let now = (finished, total, self.cut.len());
        (self.shown != Some(now)).then(|| {
            self.shown = Some(now);
            (finished, total)
        })
    }

    /// How many exports were left out past [`MAX_BATCH`], each once.
    pub fn cut(&self) -> usize {
        self.cut.len()
    }

    /// The pane's line while the batch runs: its progress, and the cap
    /// when it was hit (D782).
    pub fn progress_line(&self) -> String {
        let (finished, total) = self.progress();
        let mut line = format!("Importing {finished} of {total} shaders…");
        if !self.cut.is_empty() {
            line.push_str(&format!(
                " {} more left out: at most {MAX_BATCH} at once.",
                self.cut.len()
            ));
        }
        line
    }

    /// The next input to send to the worker, while fewer than
    /// [`BATCH_IN_FLIGHT`] are there. Counts it as sent.
    pub fn next_input(&mut self) -> Option<Input> {
        if self.in_flight >= BATCH_IN_FLIGHT {
            return None;
        }
        let input = self.waiting.pop_front()?;
        self.in_flight += 1;
        Some(input)
    }

    /// The worker's queue was full: `input` goes back to the front, to be
    /// sent on a later frame.
    pub fn put_back(&mut self, input: Input) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.waiting.push_front(input);
    }

    /// Records how `input` ended. Returns the folder of a scene it wrote.
    pub fn finished(
        &mut self,
        input: &Input,
        result: &Result<Imported, ImportError>,
    ) -> Option<PathBuf> {
        self.in_flight = self.in_flight.saturating_sub(1);
        let item = ResultItem::new(input, result);
        let written = match &item.outcome {
            ItemOutcome::Converted { dir, .. } => Some(dir.clone()),
            ItemOutcome::Waiting | ItemOutcome::Already { .. } | ItemOutcome::Refused(_) => None,
        };
        match &item.outcome {
            ItemOutcome::Converted {
                title, diagnostics, ..
            } => {
                log::info!("batch import: \"{title}\" from {}", item.label);
                for diagnostic in diagnostics {
                    log::warn!("import \"{title}\": {diagnostic}");
                }
            }
            ItemOutcome::Already { title, .. } => {
                log::info!("batch import: \"{title}\" is already in the library");
            }
            ItemOutcome::Refused(why) => log::warn!("batch import: {} refused: {why}", item.label),
            ItemOutcome::Waiting => {}
        }
        if let Some(at) = self.again.iter().position(|again| again == input) {
            // Taken again while this read ran: the file changed under it,
            // so this outcome is stale and the export goes round once more.
            self.again.swap_remove(at);
            self.waiting.push_back(input.clone());
            return None;
        }
        match self.items.iter_mut().find(|(taken, _)| taken == input) {
            Some((_, slot)) => {
                if matches!(slot.outcome, ItemOutcome::Waiting) {
                    self.done += 1;
                }
                *slot = item;
            }
            None => {
                self.done += 1;
                self.items.push((input.clone(), item));
            }
        }
        written
    }

    /// Whether every export has finished.
    pub fn is_done(&self) -> bool {
        self.waiting.is_empty() && self.in_flight == 0
    }

    /// The results so far, one per export, in order.
    pub fn items(&self) -> impl Iterator<Item = &ResultItem> {
        self.items.iter().map(|(_, item)| item)
    }

    /// `(finished, total)`, for the pane's line while it runs.
    pub fn progress(&self) -> (usize, usize) {
        (self.done, self.items.len())
    }

    /// The results, given up when the batch is done.
    pub fn into_items(self) -> Vec<ResultItem> {
        self.items.into_iter().map(|(_, item)| item).collect()
    }

    /// The refused exports and why, in order.
    pub fn refused(&self) -> impl Iterator<Item = (&str, &str)> {
        self.items().filter_map(|item| match &item.outcome {
            ItemOutcome::Refused(why) => Some((item.label.as_str(), why.as_str())),
            ItemOutcome::Waiting | ItemOutcome::Converted { .. } | ItemOutcome::Already { .. } => {
                None
            }
        })
    }

    /// The one summary: how many converted (and how many of those with
    /// warnings), already there, refused with each one's name and reason,
    /// and any left out.
    pub fn summary(&self) -> String {
        let shaders = |n: usize| {
            if n == 1 {
                "1 shader".to_string()
            } else {
                format!("{n} shaders")
            }
        };
        let (mut converted, mut warned, mut already) = (0, 0, 0);
        for item in self.items() {
            match &item.outcome {
                ItemOutcome::Converted { diagnostics, .. } => {
                    converted += 1;
                    warned += usize::from(!diagnostics.is_empty());
                }
                ItemOutcome::Already { .. } => already += 1,
                ItemOutcome::Waiting | ItemOutcome::Refused(_) => {}
            }
        }
        let mut head = format!("Imported {}", shaders(converted));
        if warned > 0 {
            head.push_str(&format!(" ({warned} with warnings)"));
        }
        let mut parts = vec![head];
        if already > 0 {
            parts.push(format!("{already} already in the library"));
        }
        let refused: Vec<String> = self
            .refused()
            .map(|(label, why)| format!("{label}: {why}"))
            .collect();
        if !refused.is_empty() {
            parts.push(format!(
                "{} refused ({})",
                refused.len(),
                refused.join("; ")
            ));
        }
        if !self.cut.is_empty() {
            parts.push(format!(
                "{} left out (at most {MAX_BATCH} at once)",
                self.cut.len()
            ));
        }
        format!("{}.", parts.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use std::time::Instant;

    const SINGLE: &str = include_str!("../../strobe-shadertoy/tests/fixtures/single_image.json");

    fn scratch(name: &str) -> Result<PathBuf> {
        let dir =
            std::env::temp_dir().join(format!("strobe-app-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn imports_go_into_user_scenes_or_beside_the_library() -> Result<()> {
        let root = scratch("imports-dir")?;
        let library = root.join("scenes");
        let user = root.join("mine");
        std::fs::create_dir_all(&user)?;
        assert_eq!(
            imports_dir_with(&library, &user),
            user.join(IMPORTS_FOLDER),
            "inside user-scenes when it is a folder"
        );
        assert_eq!(
            imports_dir_with(&library, &root.join("gone")),
            root.join("user-scenes").join(IMPORTS_FOLDER),
            "else in a user-scenes beside the library folder"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    fn service(name: &str) -> Result<(Service, PathBuf)> {
        let library = scratch(name)?;
        let service = Service::start(WorkerConfig {
            library: library.join("scenes"),
            data_dir: library.join("data"),
            download_textures: false,
        })?;
        Ok((service, library))
    }

    /// Waits for the next finished job (the worker is another thread).
    fn next(service: &Service) -> Result<Done> {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if let Some(done) = service.try_next() {
                return Ok(done);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(anyhow!("the worker produced nothing in 20 s"))
    }

    #[test]
    fn a_dropped_file_is_converted_on_the_worker_and_reported_back() -> Result<()> {
        let (service, root) = service("file")?;
        let file = root.join("shader.json");
        std::fs::write(&file, SINGLE)?;
        service.submit(Input::Text(file.display().to_string()), false)?;
        let done = next(&service)?;
        let imported = done.result.map_err(|e| anyhow!("{e}"))?;
        assert!(imported.dir.join("scene.json").is_file(), "scene written");
        assert!(
            imported.dir.starts_with(root.join("scenes")),
            "in the library"
        );
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn json_from_the_listener_gets_an_answer_for_the_browser_and_the_app() -> Result<()> {
        let (service, root) = service("listener")?;
        let handler = service.listener_handler();
        let reply = handler(Submission {
            shader: SINGLE.to_string(),
            page_url: Some("https://www.shadertoy.com/view/Tst001".to_string()),
            replace: false,
        });
        assert!(matches!(reply, Reply::Imported { .. }), "{reply:?}");
        let done = next(&service)?;
        assert!(done.result.is_ok(), "the app hears of it too");
        // Again: the browser is asked, with a 409-able reply.
        let again = handler(Submission {
            shader: SINGLE.to_string(),
            page_url: None,
            replace: false,
        });
        assert!(matches!(again, Reply::Exists { .. }), "{again:?}");
        let replaced = handler(Submission {
            shader: SINGLE.to_string(),
            page_url: None,
            replace: true,
        });
        assert!(
            matches!(replaced, Reply::Imported { replaced: true, .. }),
            "{replaced:?}"
        );
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_bad_file_and_a_bad_id_are_errors_with_words() -> Result<()> {
        let (service, root) = service("errors")?;
        let file = root.join("nope.json");
        std::fs::write(&file, "{ not json")?;
        for text in [file.display().to_string(), "gibberish words".to_string()] {
            service.submit(Input::Text(text.clone()), false)?;
            let done = next(&service)?;
            let error = done
                .result
                .err()
                .ok_or_else(|| anyhow!("`{text}` should fail"))?;
            assert!(!error.to_string().is_empty(), "`{text}` has a message");
        }
        // A well-formed id with no key anywhere says how to get one. (Skipped
        // when the developer has a real key in the environment: that would
        // make a real request.)
        if std::env::var_os(strobe_shadertoy::acquire::KEY_ENV).is_none() {
            service.submit(Input::Text("XsXXDn".to_string()), false)?;
            let message = next(&service)?
                .result
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert!(message.contains("STROBE_SHADERTOY_KEY"), "{message}");
        }
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    fn imported(replaced: bool, warnings: usize) -> Imported {
        Imported {
            dir: PathBuf::from("scenes/x.synScene"),
            folder: "x.synScene".to_string(),
            title: "X".to_string(),
            shader_id: None,
            replaced,
            files: 3,
            textures_found: 0,
            textures_missing: 0,
            warnings: vec![
                Diagnostic {
                    kind: strobe_shadertoy::import::DiagnosticKind::UnboundChannel,
                    pass: Some("Image".to_string()),
                    channel: Some(1),
                    message: "w".to_string(),
                };
                warnings
            ],
        }
    }

    #[test]
    fn the_status_line_follows_a_job_through_its_outcomes() {
        let mut state = State::default();
        let input = Input::Text("C:\\shaders\\tunnel.json".to_string());
        state.queued(&input);
        assert_eq!(
            state.status,
            Status::Working("Importing tunnel.json…".to_string()),
            "working"
        );
        assert_eq!(state.in_flight, 1, "in flight");

        let outcome = state.finished(Done {
            from_listener: false,
            batch: false,
            input: input.clone(),
            result: Ok(imported(false, 0)),
        });
        assert_eq!(
            outcome,
            Outcome::Imported(PathBuf::from("scenes/x.synScene"))
        );
        assert_eq!(
            state.status,
            Status::Done("Imported \"X\".".to_string()),
            "done"
        );
        assert_eq!(state.in_flight, 0, "idle again");

        state.queued(&input);
        state.finished(Done {
            from_listener: false,
            batch: false,
            input: input.clone(),
            result: Ok(imported(true, 2)),
        });
        assert!(
            matches!(&state.status, Status::Warned(m) if m.contains("Replaced") && m.contains("2 warning")),
            "{:?}",
            state.status
        );
    }

    #[test]
    fn exists_asks_and_replace_resends_the_same_input() {
        let mut state = State::default();
        let input = Input::Json {
            text: "{}".to_string(),
            origin: None,
        };
        state.queued(&input);
        let exists = Err(ImportError::Exists {
            dir: PathBuf::from("d"),
            folder: "f".to_string(),
            title: "Tunnel".to_string(),
        });
        let outcome = state.finished(Done {
            from_listener: false,
            batch: false,
            input: input.clone(),
            result: exists,
        });
        assert_eq!(
            outcome,
            Outcome::Exists(PathBuf::from("d")),
            "nothing written; the existing folder named"
        );
        assert_eq!(
            state.prompt.as_ref().map(|p| p.title.as_str()),
            Some("Tunnel"),
            "asks about Tunnel"
        );
        assert_eq!(
            state.confirm_replace(),
            Some(input),
            "resends the same input"
        );
        assert!(state.prompt.is_none(), "the question is answered");

        state.prompt = Some(ReplacePrompt {
            input: Input::Text("x".into()),
            title: "T".into(),
        });
        state.cancel_replace();
        assert!(
            state.prompt.is_none() && state.status == Status::Idle,
            "cancelled"
        );
    }

    #[test]
    fn a_browser_import_leaves_the_panels_own_import_alone() {
        let mut state = State::default();
        let mine = Input::Text("C:\\shaders\\tunnel.json".to_string());
        let browser = Input::Json {
            text: "{}".to_string(),
            origin: Some("https://www.shadertoy.com/view/XsXXDn".to_string()),
        };
        state.queued(&mine);
        let outcome = state.finished(Done {
            from_listener: true,
            batch: false,
            input: browser.clone(),
            result: Ok(imported(false, 0)),
        });
        assert_eq!(
            outcome,
            Outcome::Imported(PathBuf::from("scenes/x.synScene")),
            "the browser's scene is still added"
        );
        assert_eq!(
            state.in_flight, 1,
            "the panel's own import is still running"
        );
        assert_eq!(
            state.status,
            Status::Working("Importing tunnel.json…".to_string()),
            "and its line still says so"
        );
        let outcome = state.finished(Done {
            from_listener: true,
            batch: false,
            input: browser.clone(),
            result: Err(ImportError::Exists {
                dir: PathBuf::from("d"),
                folder: "f".to_string(),
                title: "Tunnel".to_string(),
            }),
        });
        assert_eq!(outcome, Outcome::Exists(PathBuf::from("d")), "exists");
        assert!(
            state.prompt.is_none(),
            "the browser was answered and asks its own question; the app asks nothing"
        );
        state.finished(Done {
            from_listener: false,
            batch: false,
            input: mine,
            result: Ok(imported(false, 0)),
        });
        assert_eq!(
            state.in_flight, 0,
            "the panel's import ends with its own job"
        );
        state.finished(Done {
            from_listener: true,
            batch: false,
            input: browser,
            result: Ok(imported(false, 0)),
        });
        assert_eq!(
            state.status,
            Status::Done("Imported \"X\".".to_string()),
            "with the panel idle, a browser import is shown on its line"
        );
    }

    #[test]
    fn a_failure_shows_the_converters_words_and_changes_nothing() {
        let mut state = State::default();
        state.queued(&Input::Text("x".to_string()));
        let outcome = state.finished(Done {
            from_listener: false,
            batch: false,
            input: Input::Text("x".to_string()),
            result: Err(ImportError::Input("no file at x".to_string())),
        });
        assert_eq!(outcome, Outcome::Unchanged, "nothing to load");
        assert_eq!(state.status, Status::Failed("no file at x".to_string()));
    }

    #[test]
    fn labels_are_short_and_name_the_thing() {
        assert_eq!(
            Input::Text("\"C:\\Users\\me\\Downloads\\a.json\"".into()).label(),
            "a.json",
            "a quoted Windows path"
        );
        assert_eq!(
            Input::Text("https://www.shadertoy.com/view/XsXXDn".into()).label(),
            "XsXXDn",
            "a url"
        );
        assert_eq!(
            Input::Json {
                text: String::new(),
                origin: None
            }
            .label(),
            "a shader from the browser",
            "no origin"
        );
    }
    fn path_input(path: &str) -> Input {
        Input::Text(PathBuf::from(path).display().to_string())
    }

    #[test]
    fn a_batch_feeds_the_worker_a_few_at_a_time_and_takes_each_file_once() {
        let mut batch = Batch::new(["a.json", "b.json", "c.json", "a.json"].map(PathBuf::from));
        assert_eq!(batch.progress(), (0, 3), "a repeat is taken once");
        let first = batch.next_input();
        let second = batch.next_input();
        assert_eq!(
            (first.clone(), second),
            (Some(path_input("a.json")), Some(path_input("b.json"))),
            "in order"
        );
        assert_eq!(
            batch.next_input(),
            None,
            "never more than {BATCH_IN_FLIGHT} on the worker"
        );
        if let Some(first) = first {
            batch.put_back(first);
        }
        assert_eq!(
            batch.next_input(),
            Some(path_input("a.json")),
            "one the full queue refused is sent again first"
        );
        batch.extend([PathBuf::from("b.json"), PathBuf::from("d.json")]);
        assert_eq!(
            batch.progress(),
            (0, 4),
            "another drop joins, repeats left out"
        );
        assert!(!batch.is_done(), "still running");
    }

    #[test]
    fn a_batch_ends_in_one_summary_with_each_refusal_and_its_reason() {
        let mut batch =
            Batch::new(["good.json", "loss.json", "there.json", "bad.json"].map(PathBuf::from));
        let mut sent = Vec::new();
        while let Some(input) = batch.next_input() {
            sent.push(input);
            if sent.len() == 2 {
                break;
            }
        }
        let written = batch.finished(&path_input("good.json"), &Ok(imported(false, 0)));
        assert_eq!(
            written,
            Some(PathBuf::from("scenes/x.synScene")),
            "a converted scene's folder comes back, for its thumbnail"
        );
        batch.finished(&path_input("loss.json"), &Ok(imported(false, 2)));
        while batch.next_input().is_some() {}
        let already = batch.finished(
            &path_input("there.json"),
            &Err(ImportError::Exists {
                dir: PathBuf::from("scenes/t"),
                folder: "t".to_string(),
                title: "There".to_string(),
            }),
        );
        assert_eq!(already, None, "nothing written for one already there");
        assert!(!batch.is_done(), "one still running");
        batch.finished(
            &path_input("bad.json"),
            &Err(ImportError::Input("not a Shadertoy shader".to_string())),
        );
        assert!(batch.is_done(), "every file finished");
        assert_eq!(
            batch.summary(),
            "Imported 2 shaders (1 with warnings); 1 already in the library; 1 refused \
             (bad.json: not a Shadertoy shader).",
            "one summary, naming each refusal and why"
        );
        let items = batch.into_items();
        assert_eq!(items.len(), 4, "one result per file");
        assert!(
            matches!(&items[1].outcome, ItemOutcome::Converted { diagnostics, .. } if diagnostics.len() == 2),
            "each shader keeps its own diagnostics: {:?}",
            items[1]
        );
        assert_eq!(
            items[2].dir(),
            Some(Path::new("scenes/t")),
            "one already there names its folder"
        );
    }

    #[test]
    fn a_batch_past_its_bound_says_how_many_it_left_out() {
        let files = (0..MAX_BATCH + 3).map(|n| PathBuf::from(format!("{n}.json")));
        let batch = Batch::new(files);
        assert_eq!(batch.progress(), (0, MAX_BATCH), "bounded");
        assert!(
            batch.summary().contains("3 left out"),
            "{}",
            batch.summary()
        );
    }

    #[test]
    fn an_export_offered_again_past_the_bound_is_counted_once_and_shown() {
        let files: Vec<PathBuf> = (0..MAX_BATCH + 3)
            .map(|n| PathBuf::from(format!("{n}.json")))
            .collect();
        let mut batch = Batch::new(files.clone());
        assert!(
            batch.progress_line().contains("3 more left out"),
            "the cap is on screen while it runs: {}",
            batch.progress_line()
        );
        // The watched folder offers what was given back, poll after poll.
        for _ in 0..4 {
            let left_out = batch.extend(files[MAX_BATCH..].to_vec());
            assert_eq!(left_out.len(), 3, "still left out, still given back");
        }
        assert_eq!(batch.cut(), 3, "each file counted once");
        assert!(
            batch.summary().contains("3 left out"),
            "{}",
            batch.summary()
        );
    }

    #[test]
    fn a_refused_export_taken_again_mid_batch_is_imported_again() {
        let file = PathBuf::from("half.json");
        let input = Input::Text(file.display().to_string());
        let mut batch = Batch::new([file.clone(), PathBuf::from("other.json")]);
        let first = batch.next_input();
        assert_eq!(first.as_ref(), Some(&input), "sent");
        batch.finished(&input, &Err(ImportError::Input("cut short".to_string())));
        assert_eq!(batch.refused().count(), 1, "refused half-written");
        assert!(batch.extend([file.clone()]).is_empty(), "taken again");
        assert_eq!(batch.refused().count(), 0, "no longer refused: waiting");
        let mut sent = Vec::new();
        while let Some(next) = batch.next_input() {
            sent.push(next.clone());
            batch.finished(&next, &Ok(imported(false, 0)));
        }
        assert!(sent.contains(&input), "sent to the worker again: {sent:?}");
        assert_eq!(batch.progress(), (2, 2), "two exports, both finished once");
        assert!(batch.is_done(), "and the batch ends");
    }

    #[test]
    fn an_export_taken_again_while_on_the_worker_is_read_again_after() {
        let file = PathBuf::from("half.json");
        let input = Input::Text(file.display().to_string());
        let mut batch = Batch::new([file.clone()]);
        let sent = batch.next_input();
        assert_eq!(sent.as_ref(), Some(&input), "on the worker");
        batch.extend([file]);
        batch.finished(&input, &Err(ImportError::Input("cut short".to_string())));
        assert!(!batch.is_done(), "the stale read does not end the batch");
        let again = batch.next_input();
        assert_eq!(again.as_ref(), Some(&input), "read again");
        batch.finished(&input, &Ok(imported(false, 0)));
        assert!(batch.is_done() && batch.refused().count() == 0, "imported");
    }

    #[test]
    fn the_panes_own_import_leaves_one_result_with_its_diagnostics() {
        let mut state = State::default();
        let input = Input::Text("tunnel.json".to_string());
        state.queued(&input);
        state.finished(Done {
            from_listener: false,
            batch: false,
            input,
            result: Ok(imported(false, 1)),
        });
        assert_eq!(state.results.len(), 1, "one result");
        assert!(
            matches!(&state.results[0].outcome, ItemOutcome::Converted { diagnostics, .. }
                if diagnostics[0].kind == strobe_shadertoy::import::DiagnosticKind::UnboundChannel),
            "with the converter's diagnostic: {:?}",
            state.results
        );
    }
    #[test]
    fn a_batch_runs_on_the_worker_and_ends_in_one_summary() -> Result<()> {
        let (service, root) = service("batch")?;
        let good = root.join("good.json");
        let bad = root.join("bad.json");
        std::fs::write(&good, SINGLE)?;
        std::fs::write(&bad, "{ not json")?;
        let mut batch = Batch::new([good, bad]);
        let started = Instant::now();
        while !batch.is_done() {
            if started.elapsed() > Duration::from_secs(20) {
                return Err(anyhow!("the batch did not finish in 20 s"));
            }
            while let Some(input) = batch.next_input() {
                if service.submit_batch(input.clone()).is_err() {
                    batch.put_back(input);
                    break;
                }
            }
            if let Some(done) = service.try_next() {
                assert!(done.batch, "a batch job comes back marked as one");
                batch.finished(&done.input, &done.result);
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let summary = batch.summary();
        assert!(
            summary.starts_with("Imported 1 shader") && summary.contains("1 refused (bad.json: "),
            "one converted, one refused with its reason: {summary}"
        );
        let items = batch.into_items();
        assert!(
            items[0]
                .dir()
                .is_some_and(|dir| dir.join("scene.json").is_file()),
            "the converted scene was written: {items:?}"
        );
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }
}
