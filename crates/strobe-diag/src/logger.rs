// ============================================================================
// Module:       strobe_diag::logger
// Description:  The `log` backend: filtered, timestamped lines to a rotating
//               session file and stderr via a writer thread, plus an
//               in-memory ring for the UI console and crash reports.
//
// Dependencies: log; strobe_diag::{filter, clock, paths, buildinfo}
// ============================================================================

//! Logging.
//!
//! [`init`] installs a [`Logger`] as the global `log` backend. The cost
//! on the thread that logs is small and bounded on purpose, because that
//! thread may be the render thread:
//!
//! 1. the filter check runs first, so disabled records cost a comparison
//!    (and the `log` macros skip even that above `max_level`);
//! 2. an enabled record is formatted once into a shared string;
//! 3. that string goes into the ring buffer (a mutex held for one
//!    `push_back`) and into a bounded channel (`try_send`, never blocking).
//!
//! No file or console I/O happens on the logging thread. A writer thread
//! drains the channel, writes the session file, and flushes whenever it
//! catches up. A line at warning or above is flushed the moment it is
//! written and then synced to the disk, so that neither a kill nor a power
//! cut loses it (D1171); the sync is the writer's wait, never the caller's.
//! Lines mirrored to stderr go through a thread of their own: a pipe nobody
//! reads blocks its writer for good, and used to stop the file with it. If
//! the channel is full (the disk stalled) lines are counted and dropped, and
//! the writer reports the count when it resumes, rather than stalling a frame.
//! [`flush`] is the synchronous escape hatch: it asks the writer to flush the
//! file and waits, with a timeout, then gives stderr time to print what it was
//! sent for as long as it keeps printing. The native crash path's
//! [`flush_for_crash`] waits for the file alone.
//!
//! A session file stops at [`MAX_FILE_BYTES`] (D380). Something that logs
//! on every frame would otherwise fill the disk of an unattended machine
//! over a long show, ten sessions at a time. The file then ends with a line
//! saying so; the ring, and so the console and crash reports, keep going.
//!
//! The ring holds the last [`RING_LINES`] records. A record that spans
//! several lines (a failure report) is one entry. The UI console reads it
//! with [`recent_lines`], and so do crash reports.
//!
//! Line format:
//!
//! ```text
//!    12.345s INFO  [main] strobe_gfx::player: compiled 3 passes
//! ```
//!
//! Time is seconds since process start; the session header line at the top
//! of each file carries the wall clock, in UTC.

use crate::clock::{self, Utc};
use crate::filter::Filter;
use crate::{buildinfo, paths, rotate};
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Records kept in the in-memory ring.
pub const RING_LINES: usize = 2000;

/// Session logs kept on disk, newest first, including the current one.
pub const KEEP_LOGS: usize = 10;

/// The most a session file grows to (D380). An ordinary four-hour show
/// logs well under a megabyte; past this, something is logging per frame.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Records that may wait for the writer thread before new ones are dropped.
const CHANNEL_DEPTH: usize = 8192;

/// How long [`flush`] callers on the crash path wait for the writer.
pub const CRASH_FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

/// What the logger writes and where.
#[derive(Debug, Clone)]
pub struct LoggerConfig {
    /// Which records pass.
    pub filter: Filter,
    /// Directory for the session file; `None` keeps logs in memory only.
    pub dir: Option<PathBuf>,
    /// Whether to mirror lines to stderr.
    pub stderr: bool,
    /// Bytes after which the session file takes no more lines.
    pub max_file_bytes: u64,
}

impl LoggerConfig {
    /// The production configuration: `STROBE_LOG` for the filter, the
    /// per-user logs directory, and stderr in debug builds (or when
    /// `STROBE_LOG_STDERR=1`, for a console build on a test laptop).
    pub fn from_env() -> Self {
        Self {
            filter: Filter::from_env(),
            dir: Some(paths::logs_dir()),
            stderr: cfg!(debug_assertions)
                || std::env::var("STROBE_LOG_STDERR").is_ok_and(|value| value == "1"),
            max_file_bytes: MAX_FILE_BYTES,
        }
    }
}

enum Message {
    Line(Arc<str>),
    /// A line at warning or above: on the disk at once (D1171).
    Urgent(Arc<str>),
    /// A line for the file only, never mirrored to stderr.
    FileLine(Arc<str>),
    /// Flush the file, then send the number back: it tells the crash flush's
    /// acknowledgement from one a timed-out flush left late.
    Flush(SyncSender<u64>, u64),
}

/// Room in the crash flush's reused acknowledgement channel, so that late
/// acknowledgements from earlier timed-out flushes do not crowd out the
/// current one.
const CRASH_ACKS: usize = 4;

/// Asks the writer behind `sink` to flush the file and waits up to `timeout`
/// for it, then for `stderr` to print what it was sent before that, for the
/// rest of `timeout` and only while it is printing. Returns whether the file
/// was flushed: a stuck stderr does not make that untrue.
fn request_flush(sink: &SyncSender<Message>, stderr: Option<&Backlog>, timeout: Duration) -> bool {
    const RETRY: Duration = Duration::from_millis(2);
    let deadline = Instant::now() + timeout;
    let (ack_tx, ack_rx) = sync_channel(1);
    // A full queue is the log storm before a crash, or the burst before a
    // clean exit: the writer is behind, so wait for room until the
    // deadline rather than give up with thousands of lines unwritten.
    // A fresh channel per flush: whatever arrives on it is this flush's.
    let mut message = Message::Flush(ack_tx, 0);
    loop {
        match sink.try_send(message) {
            Ok(()) => break,
            Err(TrySendError::Full(back)) if Instant::now() < deadline => {
                message = back;
                std::thread::sleep(RETRY);
            }
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => return false,
        }
    }
    match ack_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(_) => {}
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return false,
    }
    if let Some(stderr) = stderr {
        stderr.wait(deadline);
    }
    true
}

/// The `log::Log` implementation. Use [`init`] to install the global one;
/// construct directly only in tests.
#[derive(Debug)]
pub struct Logger {
    filter: Filter,
    ring: Mutex<VecDeque<Arc<str>>>,
    sink: Option<SyncSender<Message>>,
    /// What stderr has still to print, when lines are mirrored to it.
    stderr: Option<Arc<Backlog>>,
    dropped: Arc<AtomicU64>,
    /// Records ever pushed, so a reader can tell the ring changed.
    written: AtomicU64,
    path: Option<PathBuf>,
    /// Whether the session header is mirrored to stderr: see
    /// [`header_on_stderr`].
    header_on_stderr: bool,
    /// The acknowledgement channel the crash flush reuses, made in advance
    /// because making one allocates ([`Logger::flush_for_crash`]).
    crash_ack: (SyncSender<u64>, Mutex<Receiver<u64>>),
    /// The number of the last crash flush: only its acknowledgement counts.
    crash_flushes: AtomicU64,
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Line(_) => f.write_str("Line"),
            Self::Urgent(_) => f.write_str("Urgent"),
            Self::FileLine(_) => f.write_str("FileLine"),
            Self::Flush(_, number) => write!(f, "Flush({number})"),
        }
    }
}

impl Logger {
    /// Builds a logger, opens the session file, and starts the writer
    /// thread. Failure to open the file degrades to memory and stderr.
    pub fn new(config: LoggerConfig) -> Self {
        Self::for_role(config, None)
    }

    /// [`Logger::new`] for a helper run in `helper` (R-15): its file is
    /// `helper-<role>-…` under a rotation of its own, and the show's logs
    /// are never looked at. `None` is the show.
    pub fn for_role(config: LoggerConfig, helper: Option<&str>) -> Self {
        clock::start();
        let dropped = Arc::new(AtomicU64::new(0));
        let mut notes = Vec::new();
        let opened = config
            .dir
            .as_deref()
            .and_then(|dir| match open_log_file(dir, helper) {
                Ok(opened) => Some(opened),
                Err(error) => {
                    notes.push(format!(
                        "log file unavailable in {}: {error}",
                        dir.display()
                    ));
                    None
                }
            });
        let path = opened.as_ref().map(|(_, path)| path.clone());
        let file = opened.map(|(file, _)| SessionFile::new(file, config.max_file_bytes));

        let (sink, stderr) = if file.is_some() || config.stderr {
            spawn_writer(file, config.stderr, Arc::clone(&dropped))
                .map_err(|error| notes.push(format!("log writer thread failed: {error}")))
                .map_or((None, None), |(sink, stderr)| (Some(sink), stderr))
        } else {
            (None, None)
        };

        let (crash_ack, crash_acked) = sync_channel(CRASH_ACKS);
        let crash_acked = Mutex::new(crash_acked);
        // On macOS std boxes a mutex's pthread lock on its first lock, a
        // 64-byte allocation: take it now, not first in a crash (R-04).
        drop(crash_acked.lock());
        let logger = Self {
            crash_ack: (crash_ack, crash_acked),
            crash_flushes: AtomicU64::new(0),
            header_on_stderr: header_on_stderr(&config.filter),
            filter: config.filter,
            ring: Mutex::new(VecDeque::with_capacity(RING_LINES)),
            sink,
            stderr,
            dropped,
            written: AtomicU64::new(0),
            path,
        };
        logger.write_header(&notes);
        logger
    }

    /// The session file, if one could be opened.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The newest `count` records, oldest first.
    pub fn recent(&self, count: usize) -> Vec<String> {
        let ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let skip = ring.len().saturating_sub(count);
        ring.iter()
            .skip(skip)
            .map(|line| line.to_string())
            .collect()
    }

    /// Like [`Logger::recent`] but never waits for the ring's lock: the
    /// crash handler may be running on the thread that holds it.
    pub fn try_recent(&self, count: usize) -> Option<Vec<String>> {
        let ring = self.ring.try_lock().ok()?;
        let skip = ring.len().saturating_sub(count);
        Some(
            ring.iter()
                .skip(skip)
                .map(|line| line.to_string())
                .collect(),
        )
    }

    /// Asks the writer thread to flush the file and waits up to `timeout`,
    /// which includes a wait for stderr while it is printing. Returns whether
    /// the file was flushed.
    pub fn flush_within(&self, timeout: Duration) -> bool {
        let Some(sink) = &self.sink else {
            return true;
        };
        request_flush(sink, self.stderr.as_deref(), timeout)
    }

    /// [`Logger::flush_within`] for the native crash path: allocates
    /// nothing (the acknowledgement channel was made with the logger) and
    /// waits on no lock, polling for the acknowledgement until `timeout`
    /// (R-04). It never waits for stderr, stuck or not. Returns whether the
    /// writer confirmed.
    pub fn flush_for_crash(&self, timeout: Duration) -> bool {
        const RETRY: Duration = Duration::from_millis(2);
        let Some(sink) = &self.sink else {
            return true;
        };
        let (ack, acked) = &self.crash_ack;
        let Ok(acked) = acked.try_lock() else {
            return false;
        };
        // Acknowledgements timed-out flushes left behind are not this one,
        // nor are any that arrive later: each flush has its own number.
        while acked.try_recv().is_ok() {}
        let number = self.crash_flushes.fetch_add(1, Ordering::Relaxed) + 1;
        let deadline = Instant::now() + timeout;
        let mut message = Message::Flush(ack.clone(), number);
        loop {
            match sink.try_send(message) {
                Ok(()) => break,
                Err(TrySendError::Full(back)) if Instant::now() < deadline => {
                    message = back;
                    std::thread::sleep(RETRY);
                }
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => return false,
            }
        }
        while Instant::now() < deadline {
            match acked.try_recv() {
                Ok(acknowledged) if acknowledged == number => return true,
                // A late acknowledgement of an earlier flush: skip it.
                Ok(_) => continue,
                Err(_) => std::thread::sleep(RETRY),
            }
        }
        false
    }

    /// The newest `count` records within `cap` bytes, written to `out`
    /// without allocating; `false` when another thread holds the ring.
    pub(crate) fn try_write_recent(
        &self,
        count: usize,
        cap: usize,
        out: &mut impl std::fmt::Write,
    ) -> bool {
        let Ok(ring) = self.ring.try_lock() else {
            return false;
        };
        let skip = ring.len().saturating_sub(count);
        crate::fixed::newest_within(ring.range(skip..), "\n", cap, out);
        true
    }

    /// Records pushed since the logger started, including those the ring
    /// has since evicted. One relaxed load.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    fn push(&self, text: Arc<str>) {
        self.push_as(text, Message::Line);
    }

    /// A header line: in the ring and the file always, on stderr only when
    /// [`header_on_stderr`] said so.
    fn push_header(&self, text: Arc<str>) {
        if self.header_on_stderr {
            self.push_as(text, Message::Line);
        } else {
            self.push_as(text, Message::FileLine);
        }
    }

    fn push_as(&self, text: Arc<str>, message: fn(Arc<str>) -> Message) {
        {
            let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
            if ring.len() == RING_LINES {
                ring.pop_front();
            }
            ring.push_back(Arc::clone(&text));
            self.written.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(sink) = &self.sink
            && sink.try_send(message(text)).is_err()
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn write_header(&self, notes: &[String]) {
        let started = Utc::now().iso();
        self.push_header(
            format!("=== Strobe session started {started} (log times are seconds since start) ===")
                .into(),
        );
        self.push_header(format!("build {}", buildinfo::summary()).into());
        self.push_header(format!("log filter: {}", self.filter.describe()).into());
        for problem in self.filter.problems() {
            self.push(format!("STROBE_LOG: ignored {problem}").into());
        }
        if let Some(held_back) = self.filter.held_back() {
            self.push(format!("STROBE_LOG: {held_back}").into());
        }
        for note in notes {
            self.push(format!("diag: {note}").into());
        }
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        self.filter.enabled(metadata.target(), metadata.level())
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let text = format_record(
            clock::uptime(),
            record.level(),
            std::thread::current().name().unwrap_or("?"),
            record.target(),
            &record.args().to_string(),
        );
        if record.level() <= Level::Warn {
            self.push_as(text.into(), Message::Urgent);
        } else {
            self.push(text.into());
        }
    }

    fn flush(&self) {
        self.flush_within(Duration::from_secs(2));
    }
}

/// Formats one record. Continuation lines of a multi-line message are
/// indented so a record stays visually one unit.
fn format_record(
    uptime: Duration,
    level: Level,
    thread: &str,
    target: &str,
    message: &str,
) -> String {
    let body = if message.contains('\n') {
        message.replace('\n', "\n    ")
    } else {
        message.to_string()
    };
    format!(
        "{:>9.3}s {:<5} [{thread}] {target}: {body}",
        uptime.as_secs_f64(),
        level.as_str()
    )
}

/// Helper logs kept on disk (R-15), apart from the show's [`KEEP_LOGS`].
pub const KEEP_HELPER_LOGS: usize = 5;

/// The log for a run: a helper's own file under its own rotation, or the
/// show's.
fn open_log_file(dir: &Path, helper: Option<&str>) -> std::io::Result<(File, PathBuf)> {
    match helper {
        Some(role) => open_helper_file(dir, role),
        None => open_session_file(dir),
    }
}

/// Creates a helper run's log, `helper-<role>-<stamp>-<pid>.log`, first
/// deleting the oldest helper logs so at most [`KEEP_HELPER_LOGS`] remain.
/// The show's `strobe-*.log` files are never looked at (R-15): ten helper
/// runs during a show used to evict the show's own log.
fn open_helper_file(dir: &Path, role: &str) -> std::io::Result<(File, PathBuf)> {
    fs::create_dir_all(dir)?;
    prune_logs_named(dir, "helper-", KEEP_HELPER_LOGS.saturating_sub(1));
    let name = format!(
        "helper-{role}-{}-{}.log",
        Utc::now().file_stamp(),
        std::process::id()
    );
    let path = dir.join(name);
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    Ok((file, path))
}

/// Creates the session file, first deleting the oldest logs so at most
/// [`KEEP_LOGS`] remain afterwards.
fn open_session_file(dir: &Path) -> std::io::Result<(File, PathBuf)> {
    fs::create_dir_all(dir)?;
    prune_old_logs(dir, KEEP_LOGS.saturating_sub(1));
    let name = format!(
        "strobe-{}-{}.log",
        Utc::now().file_stamp(),
        std::process::id()
    );
    let path = dir.join(name);
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    Ok((file, path))
}

/// Deletes all but the newest `keep` session logs in `dir`, returning how
/// many were deleted. Age is the file's modification time, not the timestamp
/// in its name: after a clock reset (a dead CMOS battery, no NTP) the newest
/// logs carry the oldest-looking names, and name order would delete them
/// first (D397). Deletion failures are skipped. A log another Strobe process
/// still has open is not protected: Linux and Windows (Rust opens files
/// with `FILE_SHARE_DELETE`) both let it be deleted, so it is the count,
/// [`KEEP_LOGS`], that keeps a recent session's log.
pub fn prune_old_logs(dir: &Path, keep: usize) -> usize {
    prune_logs_named(dir, "strobe-", keep)
}

/// [`prune_old_logs`] for the logs whose names start with `prefix`.
fn prune_logs_named(dir: &Path, prefix: &str, keep: usize) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let logs: Vec<(PathBuf, SystemTime)> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".log"))
        })
        .map(|path| {
            let time = rotate::modified(&path);
            (path, time)
        })
        .collect();
    rotate::beyond_newest(logs, keep)
        .iter()
        .filter(|path| fs::remove_file(path).is_ok())
        .count()
}

/// The session file as the writer thread sees it: a buffered file that
/// takes lines until [`MAX_FILE_BYTES`] (or the configured cap) is reached.
struct SessionFile {
    file: BufWriter<File>,
    written: u64,
    limit: u64,
    full: bool,
}

impl SessionFile {
    fn new(file: File, limit: u64) -> Self {
        Self {
            file: BufWriter::new(file),
            written: 0,
            limit,
            full: false,
        }
    }

    /// Writes one record and its newline, unless the cap is reached; the
    /// first record that would cross it is replaced by a note saying why
    /// the file ends there.
    fn line(&mut self, text: &str) {
        if self.full {
            return;
        }
        let length = u64::try_from(text.len()).map_or(u64::MAX, |bytes| bytes.saturating_add(1));
        if self.written.saturating_add(length) > self.limit {
            self.full = true;
            // The logger cannot log its own failure, and this is the file's
            // last line either way.
            writeln!(
                self.file,
                "diag: this session log reached its cap of {} bytes; later lines are not \
                 written here (the console and any crash report keep the newest)",
                self.limit
            )
            .ok();
            // As above: nothing more is written to this file.
            self.file.flush().ok();
            return;
        }
        if writeln!(self.file, "{text}").is_ok() {
            self.written = self.written.saturating_add(length);
        }
    }

    fn flush(&mut self) {
        // The logger cannot log its own failure; the next write tries again.
        self.file.flush().ok();
    }

    /// Puts what was flushed on the disk itself, past the system's cache,
    /// for a power cut (D1171). Tens of milliseconds on a slow disk.
    fn sync(&mut self) {
        // As for a flush: there is nowhere to say that it failed.
        self.file.get_ref().sync_data().ok();
    }
}

/// The least time between two syncs while warnings pour in without a pause,
/// so that a flood of them is not held to the disk's pace.
const SYNC_PERIOD: Duration = Duration::from_millis(250);

/// Lines that may wait for stderr before new ones are left out of it. The
/// file has them all.
const STDERR_DEPTH: usize = 1024;

/// How long a flush waits for a stderr that prints nothing before it leaves
/// it. A line takes a console well under this; a pipe nobody reads takes for
/// ever.
const STDERR_PATIENCE: Duration = Duration::from_millis(250);

/// How far stderr is behind: lines put in its queue, and lines it is done
/// with. A flush watches these rather than put a request in the queue, which
/// a stuck stderr would never answer (D1171, addendum).
#[derive(Debug, Default)]
struct Backlog {
    queued: AtomicU64,
    printed: AtomicU64,
}

impl Backlog {
    /// Waits for the lines queued so far to be printed, until `deadline` or
    /// until none has been printed for [`STDERR_PATIENCE`].
    fn wait(&self, deadline: Instant) {
        const RETRY: Duration = Duration::from_millis(2);
        let target = self.queued.load(Ordering::Acquire);
        let mut printed = self.printed.load(Ordering::Acquire);
        let mut moved = Instant::now();
        while printed < target {
            let now = Instant::now();
            if now >= deadline || now.duration_since(moved) >= STDERR_PATIENCE {
                return;
            }
            std::thread::sleep(RETRY);
            let latest = self.printed.load(Ordering::Acquire);
            if latest != printed {
                printed = latest;
                moved = Instant::now();
            }
        }
    }
}

/// The way to the stderr thread.
struct Mirror {
    lines: SyncSender<Arc<str>>,
    backlog: Arc<Backlog>,
}

impl Mirror {
    /// Queues a line. A stderr that is stuck or behind misses it; the file
    /// does not.
    fn line(&self, text: Arc<str>) {
        if self.lines.try_send(text).is_ok() {
            self.backlog.queued.fetch_add(1, Ordering::Release);
        }
    }
}

/// Starts the thread that mirrors lines to stderr (D1171). `out` is made on
/// that thread, so tests can give it a writer that blocks.
fn spawn_mirror<W: Write>(out: impl FnOnce() -> W + Send + 'static) -> std::io::Result<Mirror> {
    let (lines, queue) = sync_channel::<Arc<str>>(STDERR_DEPTH);
    let backlog = Arc::new(Backlog::default());
    let done = Arc::clone(&backlog);
    std::thread::Builder::new()
        .name("strobe-log-stderr".to_string())
        .spawn(move || {
            let mut out = out();
            for text in queue {
                writeln!(out, "{text}").ok();
                done.printed.fetch_add(1, Ordering::Release);
            }
        })?;
    Ok(Mirror { lines, backlog })
}

fn spawn_writer(
    file: Option<SessionFile>,
    stderr: bool,
    dropped: Arc<AtomicU64>,
) -> std::io::Result<(SyncSender<Message>, Option<Arc<Backlog>>)> {
    let mirror = if stderr {
        Some(spawn_mirror(std::io::stderr)?)
    } else {
        None
    };
    let backlog = mirror.as_ref().map(|mirror| Arc::clone(&mirror.backlog));
    Ok((spawn_writer_to(file, mirror, dropped)?, backlog))
}

fn spawn_writer_to(
    file: Option<SessionFile>,
    mirror: Option<Mirror>,
    dropped: Arc<AtomicU64>,
) -> std::io::Result<SyncSender<Message>> {
    let (tx, rx) = sync_channel(CHANNEL_DEPTH);
    std::thread::Builder::new()
        .name("strobe-log".to_string())
        .spawn(move || Writer { file, mirror }.run(&rx, &dropped))?;
    Ok(tx)
}

/// The writer thread's state.
struct Writer {
    file: Option<SessionFile>,
    mirror: Option<Mirror>,
}

impl Writer {
    fn run(mut self, rx: &Receiver<Message>, dropped: &AtomicU64) {
        let mut synced: Option<Instant> = None;
        while let Ok(first) = rx.recv() {
            let mut next = Some(first);
            let mut unsynced = false;
            while let Some(message) = next.take() {
                unsynced |= self.handle(message);
                if unsynced && synced.is_none_or(|at| at.elapsed() >= SYNC_PERIOD) {
                    self.sync();
                    synced = Some(Instant::now());
                    unsynced = false;
                }
                next = rx.try_recv().ok();
            }
            let lost = dropped.swap(0, Ordering::Relaxed);
            if lost > 0 {
                let note = format!("diag: {lost} log lines dropped while the writer was behind");
                self.handle(Message::Line(note.into()));
            }
            if let Some(file) = self.file.as_mut() {
                file.flush();
            }
            if unsynced {
                self.sync();
                synced = Some(Instant::now());
            }
        }
    }

    fn sync(&mut self) {
        if let Some(file) = self.file.as_mut() {
            file.sync();
        }
    }

    /// Writes one message; returns whether it should be synced to the disk.
    fn handle(&mut self, message: Message) -> bool {
        match message {
            Message::Line(text) => {
                self.line(&text);
                self.mirror(text);
                false
            }
            Message::Urgent(text) => {
                self.line(&text);
                if let Some(file) = self.file.as_mut() {
                    file.flush();
                }
                self.mirror(text);
                true
            }
            Message::FileLine(text) => {
                self.line(&text);
                false
            }
            Message::Flush(ack, number) => {
                if let Some(file) = self.file.as_mut() {
                    file.flush();
                }
                // The flusher stopped waiting, or an ack is already waiting
                // for it (the crash flush's channel is reused); the flush
                // happened anyway, and this must never block the writer.
                ack.try_send(number).ok();
                false
            }
        }
    }

    fn line(&mut self, text: &str) {
        if let Some(file) = self.file.as_mut() {
            file.line(text);
        }
    }

    fn mirror(&self, text: Arc<str>) {
        if let Some(mirror) = &self.mirror {
            mirror.line(text);
        }
    }
}

/// Whether the session header (start time, build, filter) is mirrored to
/// stderr as well as written to the file: only when the filter lets info
/// through somewhere (D506). A quiet command-line tool (`pj`, at warn) then
/// prints only its own output, and the file still starts with the header.
/// `STROBE_LOG` problems and the logger's own notes are warnings and always
/// reach stderr.
fn header_on_stderr(filter: &Filter) -> bool {
    filter.max_level() >= LevelFilter::Info
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Installs the production logger (see [`LoggerConfig::from_env`]).
/// Returns the session file path, or an error if a global logger already
/// exists.
pub fn init() -> Result<Option<PathBuf>, log::SetLoggerError> {
    init_with(LoggerConfig::from_env())
}

/// [`init`] for a helper run in `role` (R-15), or the show for `None`.
pub fn init_for(role: Option<&'static str>) -> Result<Option<PathBuf>, log::SetLoggerError> {
    let logger = LOGGER.get_or_init(|| Logger::for_role(LoggerConfig::from_env(), role));
    log::set_logger(logger)?;
    log::set_max_level(logger.filter.max_level());
    Ok(logger.path.clone())
}

/// Installs a logger with an explicit configuration.
pub fn init_with(config: LoggerConfig) -> Result<Option<PathBuf>, log::SetLoggerError> {
    let logger = LOGGER.get_or_init(|| Logger::new(config));
    log::set_logger(logger)?;
    log::set_max_level(logger.filter.max_level());
    Ok(logger.path.clone())
}

/// The session file, once [`init`] has run.
pub fn log_file() -> Option<PathBuf> {
    LOGGER.get()?.path.clone()
}

/// The newest `count` log records, oldest first. Empty before [`init`].
/// For the UI console.
pub fn recent_lines(count: usize) -> Vec<String> {
    LOGGER
        .get()
        .map_or_else(Vec::new, |logger| logger.recent(count))
}

/// How many records have been logged since [`init`]; zero before it. A UI
/// console compares this with the value it last saw and calls
/// [`recent_lines`] only when it moved, so an idle console costs one
/// atomic load per repaint.
pub fn records_written() -> u64 {
    LOGGER.get().map_or(0, Logger::written)
}

/// [`recent_lines`] that never blocks, for crash handlers.
pub fn try_recent_lines(count: usize) -> Vec<String> {
    LOGGER
        .get()
        .and_then(|logger| logger.try_recent(count))
        .unwrap_or_default()
}

/// The newest `count` log records within `cap` bytes, one per line, written
/// to `out` without allocating: for the native crash path (R-04). `false`
/// before [`init`] or while another thread holds the ring.
pub(crate) fn try_write_recent_lines(
    count: usize,
    cap: usize,
    out: &mut impl std::fmt::Write,
) -> bool {
    LOGGER
        .get()
        .is_some_and(|logger| logger.try_write_recent(count, cap, out))
}

/// [`flush`] for the native crash path: allocates nothing and waits on no
/// lock and never on stderr ([`Logger::flush_for_crash`]).
pub fn flush_for_crash(timeout: Duration) -> bool {
    LOGGER
        .get()
        .is_none_or(|logger| logger.flush_for_crash(timeout))
}

/// Flushes the session file, waiting up to `timeout`, which includes a wait
/// for stderr while it is printing. Returns whether the writer confirmed. For
/// panics, a stall and clean shutdown.
pub fn flush(timeout: Duration) -> bool {
    LOGGER
        .get()
        .is_none_or(|logger| logger.flush_within(timeout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    #[test]
    fn a_flush_waits_for_room_in_a_full_queue() -> Result<()> {
        let (sink, lines) = sync_channel(1);
        sink.try_send(Message::Line(Arc::from("queued")))?;
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            // The writer catches up: the queued line, then the flush.
            for message in lines.iter() {
                match message {
                    Message::Flush(ack, number) => {
                        let _ = ack.send(number);
                        return;
                    }
                    Message::Line(_) | Message::Urgent(_) | Message::FileLine(_) => {}
                }
            }
        });
        let flushed = request_flush(&sink, None, Duration::from_secs(5));
        // Closing the queue ends the stand-in writer whatever happened.
        drop(sink);
        let _ = writer.join();
        assert!(flushed, "a full queue is a reason to wait, not to give up");
        Ok(())
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("strobe-diag-test-{}-{name}", std::process::id()))
    }

    /// A stderr nobody reads: the first write never returns. It says when
    /// that write has begun, which is when its line has left the queue.
    struct Blocked(SyncSender<()>);

    impl Write for Blocked {
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
            self.0.try_send(()).ok();
            loop {
                std::thread::park();
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Waits for `done`, up to five seconds.
    fn eventually(mut done: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn a_stderr_nobody_reads_does_not_stop_the_session_file() -> Result<()> {
        let dir = scratch("blocked-stderr");
        let (file, path) = open_session_file(&dir)?;
        let (began, _) = sync_channel(1);
        let mirror = spawn_mirror(move || Blocked(began))?;
        let stderr = Arc::clone(&mirror.backlog);
        let sink = spawn_writer_to(
            Some(SessionFile::new(file, MAX_FILE_BYTES)),
            Some(mirror),
            Arc::new(AtomicU64::new(0)),
        )?;
        // More than stderr's own queue holds, so both its thread and its
        // queue are stuck.
        for number in 0..STDERR_DEPTH + 10 {
            sink.send(Message::Line(format!("line {number}").into()))?;
        }
        sink.send(Message::Urgent("frame loop stalled for 3 s".into()))?;
        let reached = eventually(|| {
            fs::read_to_string(&path).is_ok_and(|text| text.contains("frame loop stalled"))
        });
        assert!(reached, "the file goes on while stderr is stuck");
        assert!(
            request_flush(&sink, Some(&stderr), Duration::from_secs(5)),
            "and a flush is still answered"
        );
        drop(sink);
        fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    /// A stderr thread that starts late finds its queue full, takes one line
    /// and is stuck on it, which leaves one free place in the queue. A flush
    /// put there was never answered (D1171, addendum).
    #[test]
    fn a_flush_is_answered_when_a_late_stderr_frees_one_place_and_sticks() -> Result<()> {
        let (start, started) = sync_channel::<()>(1);
        let (began, writing) = sync_channel(1);
        let mirror = spawn_mirror(move || {
            started.recv().ok();
            Blocked(began)
        })?;
        let stderr = Arc::clone(&mirror.backlog);
        let sink = spawn_writer_to(None, Some(mirror), Arc::new(AtomicU64::new(0)))?;
        for number in 0..STDERR_DEPTH + 10 {
            sink.send(Message::Line(format!("line {number}").into()))?;
        }
        // The writer has offered every line once it answers this.
        assert!(
            request_flush(&sink, Some(&stderr), Duration::from_secs(5)),
            "answered while stderr has not started"
        );
        start.send(())?;
        writing.recv_timeout(Duration::from_secs(5))?;
        assert!(
            request_flush(&sink, Some(&stderr), Duration::from_secs(5)),
            "answered with one place free in a stuck queue"
        );
        Ok(())
    }

    /// A logger whose lines go to a session file in `dir` and to `out`.
    fn mirrored_logger<W: Write>(
        dir: &Path,
        out: impl FnOnce() -> W + Send + 'static,
    ) -> Result<(Logger, PathBuf)> {
        let (file, path) = open_session_file(dir)?;
        let mirror = spawn_mirror(out)?;
        let mut logger = memory_logger("info");
        logger.stderr = Some(Arc::clone(&mirror.backlog));
        logger.sink = Some(spawn_writer_to(
            Some(SessionFile::new(file, MAX_FILE_BYTES)),
            Some(mirror),
            Arc::clone(&logger.dropped),
        )?);
        Ok((logger, path))
    }

    /// A pipe nobody reads usually sticks with a handful of lines behind it,
    /// not a full queue. The timeouts are long so that waiting one out cannot
    /// be mistaken for a slow machine.
    #[test]
    fn a_stuck_stderr_delays_no_crash_flush_and_an_ordinary_one_briefly() -> Result<()> {
        const LONG: Duration = Duration::from_secs(60);
        let dir = scratch("stuck-few");
        let (began, writing) = sync_channel(1);
        let (logger, path) = mirrored_logger(&dir, move || Blocked(began))?;
        for number in 0..5 {
            emit(&logger, Level::Info, "t", &format!("line {number}"));
        }
        writing.recv_timeout(Duration::from_secs(5))?;
        let from = Instant::now();
        assert!(logger.flush_for_crash(LONG), "the crash flush is answered");
        let text = fs::read_to_string(&path)?;
        assert!(
            text.contains("line 4"),
            "with every line in the file: {text}"
        );
        emit(&logger, Level::Info, "t", "one more");
        assert!(logger.flush_within(LONG), "and so is an ordinary one");
        assert!(from.elapsed() < LONG / 2, "neither waited its timeout out");
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("one more"), "the file goes on: {text}");
        drop(logger);
        fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    /// The backlog here is one no thread will clear.
    #[test]
    fn a_flush_leaves_a_stderr_that_prints_nothing_after_its_patience() -> Result<()> {
        let stuck = Backlog::default();
        stuck.queued.store(3, Ordering::Release);
        let from = Instant::now();
        stuck.wait(from + Duration::from_secs(60));
        let took = from.elapsed();
        assert!(
            took >= STDERR_PATIENCE && took < Duration::from_secs(30),
            "patience, not the deadline: {took:?}"
        );
        Ok(())
    }

    /// Prints a line slowly, as a console does.
    struct Slow(Arc<Mutex<Vec<u8>>>);

    impl Write for Slow {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.contains(&b'\n') {
                std::thread::sleep(Duration::from_millis(15));
            }
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_flush_waits_for_a_slow_stderr_to_print_everything() -> Result<()> {
        let dir = scratch("slow-stderr");
        let printed = Arc::new(Mutex::new(Vec::new()));
        let out = Arc::clone(&printed);
        let (logger, _path) = mirrored_logger(&dir, move || Slow(out))?;
        // Longer in all than the patience for one that prints nothing.
        for number in 0..40 {
            emit(&logger, Level::Info, "t", &format!("line {number}"));
        }
        assert!(logger.flush_within(Duration::from_secs(60)), "flushed");
        let text = String::from_utf8_lossy(&printed.lock().unwrap_or_else(PoisonError::into_inner))
            .into_owned();
        assert!(text.contains("line 39"), "the last line is out: {text}");
        drop(logger);
        fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn a_warning_is_in_the_file_while_other_lines_keep_coming() -> Result<()> {
        let dir = scratch("urgent");
        let (file, path) = open_session_file(&dir)?;
        let mut writer = Writer {
            file: Some(SessionFile::new(file, MAX_FILE_BYTES)),
            mirror: None,
        };
        assert!(
            !writer.handle(Message::Line("ordinary".into())),
            "an ordinary line asks for no sync"
        );
        assert!(
            !fs::read_to_string(&path)?.contains("ordinary"),
            "an ordinary line waits for the writer to catch up"
        );
        assert!(
            writer.handle(Message::Urgent("a warning".into())),
            "a warning asks for a sync"
        );
        let text = fs::read_to_string(&path)?;
        assert!(
            text.contains("ordinary") && text.contains("a warning"),
            "a warning takes what came before it to the file at once: {text}"
        );
        fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    /// What a line costs the thread that logs it: run by hand, `cargo test
    /// -p strobe-diag --release -- --ignored --nocapture the_cost` (D1171).
    #[test]
    #[ignore = "a measurement, not a check"]
    fn the_cost_of_a_line_on_the_logging_thread() -> Result<()> {
        let dir = scratch("cost");
        let logger = Logger::new(LoggerConfig {
            filter: Filter::parse("info", LevelFilter::Info),
            dir: Some(dir.clone()),
            stderr: false,
            max_file_bytes: MAX_FILE_BYTES,
        });
        for level in [Level::Info, Level::Warn] {
            let mut times: Vec<Duration> = (0..400)
                .map(|number| {
                    std::thread::sleep(Duration::from_millis(2));
                    let began = Instant::now();
                    logger.log(
                        &Record::builder()
                            .level(level)
                            .target("strobe_app::app")
                            .args(format_args!("line {number} of a measurement"))
                            .build(),
                    );
                    began.elapsed()
                })
                .collect();
            times.sort_unstable();
            println!(
                "{level}: median {:?}, 99th {:?}, worst {:?}",
                times.get(200),
                times.get(396),
                times.last()
            );
        }
        assert!(logger.flush_within(Duration::from_secs(5)), "flushed");
        fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    fn memory_logger(spec: &str) -> Logger {
        Logger::new(LoggerConfig {
            filter: Filter::parse(spec, LevelFilter::Info),
            dir: None,
            stderr: false,
            max_file_bytes: MAX_FILE_BYTES,
        })
    }

    /// The crash path reads the log tail and flushes the file without the
    /// allocator: the crash may be inside it with its lock held (R-04).
    #[test]
    fn the_crash_flush_and_log_tail_do_not_allocate() -> Result<()> {
        let dir = scratch("crash-flush");
        let logger = Logger::new(LoggerConfig {
            filter: Filter::parse("info", LevelFilter::Info),
            dir: Some(dir.clone()),
            stderr: false,
            max_file_bytes: MAX_FILE_BYTES,
        });
        for index in 0..50 {
            emit(
                &logger,
                Level::Info,
                "t",
                &format!("line {index}\nsecond half"),
            );
        }
        let mut buffer = Vec::with_capacity(4096);
        // The first flush makes no channel either; a second finds the
        // first one's acknowledgement already read.
        let mut flushed = [false; 2];
        let mut wrote = false;
        let info = allocation_counter::measure(|| {
            let mut out = crate::fixed::Fixed::new(&mut buffer);
            wrote = logger.try_write_recent(10, 4096, &mut out);
            flushed[0] = logger.flush_for_crash(Duration::from_secs(5));
            flushed[1] = logger.flush_for_crash(Duration::from_secs(5));
        });
        let text = String::from_utf8_lossy(&buffer).into_owned();
        drop(logger);
        fs::remove_dir_all(&dir).ok();
        assert_eq!(info.count_total, 0, "the crash path allocated: {info:?}");
        assert!(wrote, "the tail was written");
        let last = text.rfind("t: line ").map(|at| &text[at..]).unwrap_or("");
        assert!(
            last.starts_with("t: line 49"),
            "the newest record last: {text}"
        );
        assert!(
            text.contains("t: line 40") && !text.contains("t: line 39"),
            "ten only: {text}"
        );
        assert_eq!(flushed, [true, true], "the writer confirmed both flushes");
        Ok(())
    }

    /// A crash flush that timed out can be acknowledged late, after the
    /// next one has drained the channel; that acknowledgement must not
    /// pass for the next flush's (R-04). The stand-in writer answers the
    /// second flush with the first one's acknowledgement only.
    #[test]
    fn a_late_acknowledgement_does_not_pass_for_a_later_flush() -> Result<()> {
        let mut logger = memory_logger("info");
        let (sink, queue) = sync_channel(4);
        logger.sink = Some(sink);
        let writer = std::thread::spawn(move || {
            let mut first = None;
            for message in queue.iter() {
                match message {
                    Message::Flush(ack, number) => match first.take() {
                        // The first flush goes unanswered until the second.
                        None => first = Some((ack, number)),
                        Some((late, late_number)) => {
                            let _ = late.try_send(late_number);
                            drop((ack, number));
                        }
                    },
                    Message::Line(_) | Message::Urgent(_) | Message::FileLine(_) => {}
                }
            }
        });
        let first = logger.flush_for_crash(Duration::from_millis(30));
        let second = logger.flush_for_crash(Duration::from_millis(200));
        // Closing the queue ends the stand-in writer.
        logger.sink = None;
        let _ = writer.join();
        assert!(!first, "nothing acknowledged the first flush");
        assert!(
            !second,
            "the first flush's late ack passed for the second's"
        );
        Ok(())
    }

    fn emit(logger: &Logger, level: Level, target: &str, message: &str) {
        logger.log(
            &Record::builder()
                .level(level)
                .target(target)
                .args(format_args!("{message}"))
                .build(),
        );
    }

    #[test]
    fn a_record_has_time_level_thread_target_and_message() -> Result<()> {
        let line = format_record(
            Duration::from_millis(12_345),
            Level::Warn,
            "main",
            "strobe_gfx::player",
            "slow frame",
        );
        assert_eq!(
            line, "   12.345s WARN  [main] strobe_gfx::player: slow frame",
            "line layout"
        );
        Ok(())
    }

    #[test]
    fn continuation_lines_are_indented() -> Result<()> {
        let line = format_record(Duration::ZERO, Level::Error, "t", "x", "SHADER\nscene=a");
        assert!(line.ends_with("SHADER\n    scene=a"), "got {line:?}");
        Ok(())
    }

    #[test]
    fn the_written_count_moves_with_every_kept_record() -> Result<()> {
        let logger = memory_logger("info");
        let before = logger.written();
        emit(&logger, Level::Info, "t", "one");
        emit(&logger, Level::Trace, "t", "filtered out");
        emit(&logger, Level::Warn, "t", "two");
        assert_eq!(logger.written(), before + 2, "only kept records count");
        Ok(())
    }

    #[test]
    fn disabled_records_are_not_kept() -> Result<()> {
        let logger = memory_logger("warn,strobe_gfx=trace");
        emit(&logger, Level::Info, "winit", "hidden");
        emit(&logger, Level::Trace, "strobe_gfx::gl", "shown");
        let kept = logger.recent(RING_LINES);
        assert!(
            kept.iter().all(|line| !line.contains("hidden")),
            "filtered record leaked: {kept:?}"
        );
        assert!(
            kept.iter().any(|line| line.contains("shown")),
            "enabled record missing: {kept:?}"
        );
        Ok(())
    }

    #[test]
    fn the_ring_keeps_only_the_newest_records() -> Result<()> {
        let logger = memory_logger("info");
        for index in 0..(RING_LINES + 50) {
            emit(&logger, Level::Info, "t", &format!("record {index}"));
        }
        let all = logger.recent(usize::MAX);
        assert_eq!(all.len(), RING_LINES, "ring is bounded");
        let last = all.last().ok_or_else(|| anyhow!("ring is empty"))?;
        assert!(
            last.ends_with(&format!("record {}", RING_LINES + 49)),
            "newest record last, got {last}"
        );
        assert!(
            all.iter().all(|line| !line.ends_with("record 0")),
            "oldest records were evicted"
        );
        let tail = logger.recent(3);
        assert_eq!(tail.len(), 3, "recent(n) returns n records");
        Ok(())
    }

    #[test]
    fn the_session_file_gets_the_lines_after_a_flush() -> Result<()> {
        let dir = scratch("file");
        let logger = Logger::new(LoggerConfig {
            filter: Filter::parse("info", LevelFilter::Info),
            dir: Some(dir.clone()),
            stderr: false,
            max_file_bytes: MAX_FILE_BYTES,
        });
        emit(&logger, Level::Info, "t", "written to disk");
        assert!(
            logger.flush_within(Duration::from_secs(5)),
            "flush timed out"
        );
        let path = logger.path().ok_or_else(|| anyhow!("no log file"))?;
        let text = fs::read_to_string(path)?;
        fs::remove_dir_all(&dir)?;
        assert!(text.contains("written to disk"), "file was: {text}");
        assert!(
            text.contains("Strobe session started"),
            "header missing: {text}"
        );
        Ok(())
    }

    #[test]
    fn the_header_reaches_stderr_only_when_info_does() -> Result<()> {
        for (spec, default, expected) in [
            ("", LevelFilter::Warn, false),
            ("error", LevelFilter::Info, false),
            ("", LevelFilter::Info, true),
            ("warn,strobe_gfx=debug", LevelFilter::Warn, true),
        ] {
            let filter = Filter::parse(spec, default);
            assert_eq!(
                header_on_stderr(&filter),
                expected,
                "spec {spec:?} over {default}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_quiet_session_file_still_starts_with_the_header() -> Result<()> {
        let dir = scratch("quiet");
        let logger = Logger::new(LoggerConfig {
            filter: Filter::parse("", LevelFilter::Warn),
            dir: Some(dir.clone()),
            stderr: false,
            max_file_bytes: MAX_FILE_BYTES,
        });
        assert!(
            logger.flush_within(Duration::from_secs(5)),
            "flush timed out"
        );
        let path = logger.path().ok_or_else(|| anyhow!("no log file"))?;
        let text = fs::read_to_string(path)?;
        fs::remove_dir_all(&dir)?;
        assert!(
            text.contains("Strobe session started") && text.contains("log filter: "),
            "header missing: {text}"
        );
        assert!(
            logger
                .recent(RING_LINES)
                .iter()
                .any(|line| line.contains("Strobe session started")),
            "the ring keeps the header for the console"
        );
        Ok(())
    }

    #[test]
    fn a_session_file_stops_growing_at_its_cap() -> Result<()> {
        let dir = scratch("cap");
        let cap = 16 * 1024;
        let logger = Logger::new(LoggerConfig {
            filter: Filter::parse("info", LevelFilter::Info),
            dir: Some(dir.clone()),
            stderr: false,
            max_file_bytes: cap,
        });
        let line = "x".repeat(200);
        for index in 0..1000 {
            emit(&logger, Level::Info, "t", &format!("{index} {line}"));
            if index % 100 == 0 {
                // Keep the writer's channel from overflowing; a dropped
                // line would not test the cap.
                logger.flush_within(Duration::from_secs(5));
            }
        }
        assert!(
            logger.flush_within(Duration::from_secs(5)),
            "flush timed out"
        );
        let path = logger.path().ok_or_else(|| anyhow!("no log file"))?;
        let text = fs::read_to_string(path)?;
        fs::remove_dir_all(&dir)?;
        let size = u64::try_from(text.len())?;
        assert!(
            size <= cap + 512,
            "the file grew to {size} bytes past its {cap}-byte cap"
        );
        assert!(
            text.contains("reached its cap"),
            "the file says why it stops: {}",
            text.lines().last().unwrap_or_default()
        );
        let newest = logger.recent(1).concat();
        assert!(
            newest.contains("999 "),
            "the ring keeps the newest lines: {newest}"
        );
        Ok(())
    }

    #[test]
    fn only_the_newest_logs_survive_pruning() -> Result<()> {
        let dir = scratch("prune");
        fs::create_dir_all(&dir)?;
        for index in 0..14 {
            fs::write(
                dir.join(format!("strobe-20260101-0000{index:02}-1.log")),
                "x",
            )?;
        }
        fs::write(dir.join("notes.txt"), "keep me")?;
        let removed = prune_old_logs(&dir, 10);
        let mut left: Vec<String> = fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        left.sort();
        fs::remove_dir_all(&dir)?;
        assert_eq!(removed, 4, "four oldest removed");
        assert_eq!(left.len(), 11, "ten logs plus the unrelated file: {left:?}");
        assert!(
            left.contains(&"notes.txt".to_string()),
            "unrelated file kept"
        );
        assert!(
            !left.iter().any(|name| name.ends_with("000000-1.log")),
            "oldest log was kept: {left:?}"
        );
        Ok(())
    }

    #[test]
    fn opening_a_session_keeps_the_total_at_ten() -> Result<()> {
        let dir = scratch("rotate");
        fs::create_dir_all(&dir)?;
        for index in 0..12 {
            fs::write(
                dir.join(format!("strobe-20250101-0000{index:02}-1.log")),
                "x",
            )?;
        }
        let (_file, path) = open_session_file(&dir)?;
        let count = fs::read_dir(&dir)?.count();
        fs::remove_dir_all(&dir)?;
        assert_eq!(count, KEEP_LOGS, "ten logs including {}", path.display());
        Ok(())
    }

    #[test]
    fn fifteen_helper_runs_leave_the_shows_ten_logs_alone() -> Result<()> {
        let dir = scratch("helpers");
        fs::create_dir_all(&dir)?;
        let show: Vec<PathBuf> = (0..KEEP_LOGS)
            .map(|index| dir.join(format!("strobe-20250101-0000{index:02}-1.log")))
            .collect();
        for path in &show {
            fs::write(path, "x")?;
        }
        for _ in 0..15 {
            let (_file, path) = open_helper_file(&dir, "screenshot")?;
            // Same pid and second: each run's name must still be its own.
            fs::rename(
                &path,
                dir.join(format!("helper-screenshot-{}.log", rotate_name())),
            )?;
        }
        let kept_show = show.iter().filter(|path| path.exists()).count();
        let helpers = fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("helper-"))
            .count();
        fs::remove_dir_all(&dir)?;
        assert_eq!(kept_show, KEEP_LOGS, "the show's logs are all still there");
        assert!(
            helpers <= KEEP_HELPER_LOGS,
            "helper logs rotate on their own: {helpers}"
        );
        Ok(())
    }

    /// A name no earlier call returned.
    fn rotate_name() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    #[test]
    fn a_clock_that_went_backwards_does_not_cost_the_newest_logs() -> Result<()> {
        let dir = scratch("prune-clock");
        fs::create_dir_all(&dir)?;
        let now = SystemTime::now();
        // Twelve ordinary sessions, a minute apart, then two run after the
        // clock was reset to 2001: they sort first by name but are newest.
        let mut files = Vec::new();
        for index in 0..12_u64 {
            files.push((
                format!("strobe-20261001-0000{index:02}-1.log"),
                20_000 - index,
            ));
        }
        files.push(("strobe-20010101-000000-1.log".to_string(), 20));
        files.push(("strobe-20010101-000100-1.log".to_string(), 10));
        for (name, age) in files {
            let path = dir.join(name);
            fs::write(&path, "x")?;
            File::options()
                .write(true)
                .open(&path)?
                .set_modified(now - Duration::from_secs(age))?;
        }
        let removed = prune_old_logs(&dir, 10);
        let mut left: Vec<String> = fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        left.sort();
        fs::remove_dir_all(&dir)?;
        assert_eq!(removed, 4, "fourteen logs, ten kept: {left:?}");
        for newest in [
            "strobe-20010101-000000-1.log",
            "strobe-20010101-000100-1.log",
        ] {
            assert!(
                left.contains(&newest.to_string()),
                "{newest} deleted: {left:?}"
            );
        }
        Ok(())
    }
}
