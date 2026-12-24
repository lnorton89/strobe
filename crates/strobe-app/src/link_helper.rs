// ============================================================================
// Module:       strobe_app::link_helper
// Description:  The link helper (G-15, D996): a long-lived child process of
//               this executable that links scene programs on a context of
//               its own and stores their binaries in the program cache, so
//               the show's GL calls never wait behind a driver's link lock.
//               The framing, the host the app talks to, and the helper's
//               serve loop.
//
// Dependencies: strobe-gfx (the helper trait and ticket, offscreen window
//               context); serde, postcard; std::process
// ============================================================================

//! The link helper, both ends (backlog G-15, D996).
//!
//! On a driver without `KHR_parallel_shader_compile` the show's own link
//! stalls every GL call (761 ms for one scene on the T480), and so does a
//! link on a second thread of the same process: the driver holds a lock
//! through `glLinkProgram` (measured, D996). A link in **another process**
//! does not stall the show. So on a program-cache miss the player hands the
//! sources to [`Host`], which sends them down a pipe to a child of this
//! executable (`--link-helper`); the child links on its own hidden window's
//! context, never presents, and stores the binary in the cache folder; the
//! frame thread then loads it as an ordinary cache hit.
//!
//! A native driver that does compile in the background may still finish a
//! program only at its first draw, with every frame behind it waiting (up to
//! 1.4 s, D1178). There the helper prepares the library and also makes that
//! draw, with no pixel in it, and the next start finds the result. ANGLE gets
//! no helper: its driver finishes a program by itself, and a binary another
//! process made can hold a running show for half a second to load.
//!
//! - **Transport:** length-prefixed [`postcard`] frames on the child's
//!   stdin and stdout. No sockets, so no firewall surface. The frame thread
//!   only ever touches a channel: a manager thread writes the jobs and a
//!   reader thread reads the answers.
//! - **Order:** one job at a time, jobs somebody asked for before the ones
//!   that only prepare the library, a job whose ticket was dropped skipped.
//! - **Lifetime:** started on the first job, one at a time, below normal
//!   priority on Windows. It leaves when its stdin closes (the app quitting
//!   or dying, crash included), and a reader thread there ends the process at
//!   once even if the main thread is inside a driver call. The host kills it
//!   on drop and never waits for it.
//! - **Failure:** a refused link, a job it could not be given, a helper that
//!   never came up or is on another driver answers [`Answer::Failed`] and the
//!   scene is built on the frame thread, never blamed for the helper. A
//!   helper that dies on a job gets the job tried once more, then the load
//!   is [`Answer::Refused`]; one still linking after [`Limits::linking`] is
//!   ended and the load is [`Answer::TimedOut`] (nothing crashed, and a build
//!   here would freeze the show as long). A helper that dies is replaced at
//!   most [`MAX_DEATHS`] times in a row, then it is off.
//! - **Identity:** the helper's first message names its driver, backend and
//!   dialect; anything but the app's own identity turns the helper off.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use strobe_gfx::gl::Format;
use strobe_gfx::helper::{Answer, LinkHelper, Reply, Request, Ticket};

/// The flag that makes the executable a link helper.
pub const FLAG: &str = "--link-helper";

/// The helper's cache folder argument.
pub const DIR_FLAG: &str = "--link-helper-dir";

/// The most a helper may be replaced in one run.
pub const MAX_DEATHS: u32 = 4;

/// How many times a background link may be ended to let a scene somebody
/// asked for through. The next time it is deferred for the run (D1095).
pub const MAX_CUTS: u8 = 2;

/// How long the app waits on the helper before it builds the scene itself.
/// An asked scene is built here at most this long after the helper stopped
/// answering, and the scene that was playing keeps playing meanwhile, the
/// load shown as pending (D1056).
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// From starting the helper to its first message. A helper that never
    /// says hello fails the jobs waiting for it and is replaced.
    pub startup: Duration,
    /// From handing a job to the writer to its frame being out. A pipe that
    /// takes no frame this long means a broken helper (it stopped reading):
    /// it is replaced, no death is counted on the job, and what waited is
    /// built here, as for one that never came up.
    pub delivery: Duration,
    /// From the frame being out to the answer. A link takes about a second
    /// on most drivers and 5 s for one scene on the T480's ANGLE; one past
    /// this is a link the driver cannot finish: the helper is killed, the job
    /// is not tried again and not built here (that would freeze the show as
    /// long), and its load fails with [`strobe_gfx::helper::TIMED_OUT`].
    pub linking: Duration,
    /// How long an asked job may wait behind a link nobody wants any more
    /// (its ticket was dropped, the scene was replaced) before that link is
    /// cut short by killing the helper. No death is counted.
    pub abandoned: Duration,
    /// How long a helper with nothing to do is kept; the next job starts
    /// another. `None` keeps it for the run.
    pub idle: Option<Duration>,
}

/// [`Limits::idle`] where the show can do without it for a third of a second:
/// it holds 115 to 160 MB on the RX 580 (D1178).
pub const IDLE: Duration = Duration::from_secs(60);

/// The manager's thread wakes at least once a second; this much longer than
/// it asked for is a machine that was asleep.
const ASLEEP: Duration = Duration::from_secs(5);

impl Default for Limits {
    fn default() -> Self {
        Self {
            startup: Duration::from_secs(20),
            delivery: Duration::from_secs(10),
            linking: Duration::from_secs(120),
            abandoned: Duration::from_secs(5),
            idle: None,
        }
    }
}

/// The biggest frame either end accepts, so a damaged length is refused
/// rather than allocated.
const MAX_FRAME: usize = 64 * 1024 * 1024;

/// A target's format, as it goes down the pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    /// 8 bits a channel.
    Rgba8,
    /// 16-bit float.
    Rgba16f,
    /// 32-bit float.
    Rgba32f,
}

impl Target {
    /// `None` for a format no scene's pass draws into.
    fn of(format: Format) -> Option<Self> {
        match format {
            Format::Rgba8 => Some(Self::Rgba8),
            Format::Rgba16f => Some(Self::Rgba16f),
            Format::Rgba32f => Some(Self::Rgba32f),
            Format::R8 => None,
        }
    }

    fn format(self) -> Format {
        match self {
            Self::Rgba8 => Format::Rgba8,
            Self::Rgba16f => Format::Rgba16f,
            Self::Rgba32f => Format::Rgba32f,
        }
    }
}

/// What the app tells the helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Down {
    /// Link this program and store its binary under `key`.
    Job {
        /// Which job, echoed in the answer.
        id: u64,
        /// The cache key.
        key: String,
        /// The vertex source.
        vertex: String,
        /// The fragment source.
        fragment: String,
        /// What it draws into, when the helper is to make its first draw
        /// (D1178).
        first_draw: Option<Target>,
    },
}

/// What the helper tells the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Up {
    /// First message: which driver the helper is on.
    Hello {
        /// [`identity`] of the helper's context.
        identity: String,
    },
    /// A job is done.
    Done {
        /// The job's id.
        id: u64,
        /// Whether the binary is stored.
        stored: bool,
        /// Why not, for the log.
        note: String,
    },
}

/// The line the app and the helper compare: the driver (and whether it links
/// on the calling thread) and the dialect. A helper on anything else would
/// store binaries the app cannot use.
pub fn identity(driver: &str, dialect: &str) -> String {
    format!("{driver}|{dialect}")
}

/// Why a job stored nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// For the log.
    pub note: String,
    /// The helper's own context is lost: it ends rather than fail every job
    /// after this one. An ordinary shader or link error is not fatal.
    pub fatal: bool,
}

/// Writes one frame: a little-endian `u32` length, then `message`.
///
/// # Errors
///
/// A failed write, or a message too big to frame.
pub fn write_frame<W: Write, T: Serialize>(out: &mut W, message: &T) -> io::Result<()> {
    out.write_all(&encode_frame(message)?)?;
    out.flush()
}

/// One frame's bytes: the length, then the message.
///
/// # Errors
///
/// A message too big to frame.
fn encode_frame<T: Serialize>(message: &T) -> io::Result<Vec<u8>> {
    let body = postcard::to_stdvec(message).map_err(io::Error::other)?;
    if body.len() > MAX_FRAME {
        return Err(io::Error::other("frame too big"));
    }
    let length = u32::try_from(body.len()).map_err(io::Error::other)?;
    let mut bytes = Vec::with_capacity(body.len() + 4);
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(&body);
    Ok(bytes)
}

/// Reads one frame. `Ok(None)` is a clean end of input at a frame boundary.
///
/// # Errors
///
/// A truncated frame, a length past [`MAX_FRAME`], or bytes that are not a
/// message.
pub fn read_frame<R: Read, T: DeserializeOwned>(input: &mut R) -> io::Result<Option<T>> {
    let mut length = [0_u8; 4];
    let mut got = 0;
    while got < length.len() {
        let read = input.read(length.get_mut(got..).unwrap_or_default())?;
        if read == 0 {
            return if got == 0 {
                Ok(None)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated frame length",
                ))
            };
        }
        got += read;
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame length past the limit",
        ));
    }
    let mut body = vec![0_u8; length];
    input.read_exact(&mut body)?;
    postcard::from_bytes(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

// ---------------------------------------------------------------- the host

/// One connection to a helper: where to write jobs, where answers come
/// from, and how to stop it.
pub struct Transport {
    /// The helper's stdin.
    pub writer: Box<dyn Write + Send>,
    /// The helper's stdout.
    pub reader: Box<dyn Read + Send>,
    /// Ends the helper at once.
    pub kill: Box<dyn FnMut() + Send>,
}

/// Opens a connection to a new helper.
pub type Connector = Box<dyn Fn() -> io::Result<Transport> + Send>;

/// The connector that starts this executable as a helper for `backend`
/// ("native" or "angle") with its cache in `dir`.
pub fn process_connector(
    exe: std::path::PathBuf,
    backend: &str,
    dir: std::path::PathBuf,
) -> Connector {
    let backend = backend.to_string();
    Box::new(move || {
        let mut command = Command::new(&exe);
        command
            .arg(FLAG)
            .arg(&backend)
            .arg(DIR_FLAG)
            .arg(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // BELOW_NORMAL_PRIORITY_CLASS, so the show wins every contest for
            // the CPU, and CREATE_NO_WINDOW.
            command.creation_flags(0x0000_4000 | 0x0800_0000);
        }
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            // The pipes were asked for; a child without them cannot be used.
            let _ = child.kill();
            return Err(io::Error::other("the helper has no pipes"));
        };
        let child = Arc::new(Mutex::new(child));
        Ok(Transport {
            writer: Box::new(stdin),
            reader: Box::new(stdout),
            kill: Box::new(move || kill_child(&child)),
        })
    })
}

/// Kills and reaps `child` without blocking the caller long: the reaping is
/// left to a thread.
fn kill_child(child: &Arc<Mutex<Child>>) {
    let child = Arc::clone(child);
    if let Ok(mut guard) = child.lock() {
        // Already gone is the same as killed.
        let _ = guard.kill();
    }
    // Reaping can wait for a driver; no caller waits for it.
    let _ = std::thread::Builder::new()
        .name("link-helper-reap".to_string())
        .spawn(move || {
            if let Ok(mut guard) = child.lock() {
                // The exit status says nothing more.
                let _ = guard.wait();
            }
        });
}

enum Event {
    Submit(Request, Reply),
    Msg(u64, Up),
    Closed(u64),
    /// Connection, job: the job's frame has been written.
    Sent(u64, u64),
    Shutdown,
}

/// The app's end: a [`LinkHelper`] that talks to the helper process.
pub struct Host {
    events: Sender<Event>,
    off: Arc<std::sync::atomic::AtomicBool>,
}

impl Host {
    /// A host that connects with `connect` on the first job and expects the
    /// helper to report `expected` as its [`identity`].
    pub fn new(connect: Connector, expected: String) -> Self {
        Self::with_limits(connect, expected, Limits::default())
    }

    /// [`Self::new`] with other limits (the tests use short ones).
    pub fn with_limits(connect: Connector, expected: String, limits: Limits) -> Self {
        let (events, inbox) = channel();
        let off = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let manager = Manager {
            inbox,
            events: events.clone(),
            connect,
            expected,
            limits,
            conn: None,
            generation: 0,
            deaths: 0,
            next_id: 0,
            off: Arc::clone(&off),
            asked: VecDeque::new(),
            background: VecDeque::new(),
            in_flight: None,
            worked: Instant::now(),
        };
        // Without its thread the host answers every job as failed.
        if std::thread::Builder::new()
            .name("link-helper".to_string())
            .spawn(move || manager.run())
            .is_err()
        {
            off.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Self { events, off }
    }
}

impl LinkHelper for Host {
    fn submit(&self, request: Request) -> Ticket {
        let (ticket, reply) = strobe_gfx::helper::ticket();
        if self.off.load(std::sync::atomic::Ordering::Relaxed) {
            reply.send(Answer::Failed);
            return ticket;
        }
        if let Err(lost) = self.events.send(Event::Submit(request, reply))
            && let Event::Submit(_, reply) = lost.0
        {
            reply.send(Answer::Failed);
        }
        ticket
    }

    fn available(&self) -> bool {
        !self.off.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The manager kills the helper; nothing here waits for it.
        let _ = self.events.send(Event::Shutdown);
    }
}

struct Conn {
    id: u64,
    /// Frames (with their job's id) for the writer thread, which is the only
    /// one that ever blocks on the helper's stdin: a helper that stops
    /// reading cannot stop the manager from reaching its time limits. It
    /// says [`Event::Sent`] when a frame is out.
    writer: Sender<(u64, Vec<u8>)>,
    kill: Box<dyn FnMut() + Send>,
    ready: bool,
    since: Instant,
}

/// The job the helper has been given.
struct InFlight {
    id: u64,
    pending: Pending,
    /// When it went to the writer.
    since: Instant,
    /// When its frame was out, and so the helper had it.
    sent: Option<Instant>,
}

struct Pending {
    request: Request,
    /// Everybody who wants this program: equal keys share one link.
    replies: Vec<Reply>,
    /// When it was asked for.
    queued: Instant,
    /// How many times a background job was cut short to let an asked one
    /// through (twice at most, then it is deferred).
    cuts: u8,
    /// How many helpers have died while holding this job. The first death
    /// gives it to the next helper; the second refuses it.
    deaths: u8,
}

impl Pending {
    /// Nobody wants the answer any more: every ticket was dropped.
    fn cancelled(&self) -> bool {
        self.replies.iter().all(Reply::cancelled)
    }

    /// Gives the answer to everybody waiting for it.
    fn answer(self, answer: Answer) {
        let Self {
            request, replies, ..
        } = self;
        let cache = request.cache.filter(|_| answer == Answer::Stored);
        let Some(cache) = cache else {
            for reply in replies {
                reply.send(answer);
            }
            return;
        };
        // The binary the helper just wrote is read here, off the frame
        // thread, and goes with the answer: a file opened for the first
        // time can cost the frame 20 ms (an antivirus scan, T480, D1123).
        // On a thread of its own, so the next job is not held for it.
        let key = request.key;
        let shared = std::sync::Arc::new(std::sync::Mutex::new(Some(replies)));
        let theirs = std::sync::Arc::clone(&shared);
        let reader = std::thread::Builder::new()
            .name("link-binary".to_string())
            .spawn(move || {
                let replies = theirs.lock().ok().and_then(|mut slot| slot.take());
                let binary = cache.load(&key);
                for reply in replies.into_iter().flatten() {
                    reply.send_with(Answer::Stored, binary.clone());
                }
            });
        if reader.is_err() {
            let replies = shared.lock().ok().and_then(|mut slot| slot.take());
            for reply in replies.into_iter().flatten() {
                reply.send(Answer::Stored);
            }
        }
    }
}

struct Manager {
    inbox: Receiver<Event>,
    events: Sender<Event>,
    connect: Connector,
    expected: String,
    limits: Limits,
    conn: Option<Conn>,
    generation: u64,
    /// Helpers that died since a job last came back answered.
    deaths: u32,
    next_id: u64,
    off: Arc<std::sync::atomic::AtomicBool>,
    asked: VecDeque<Pending>,
    background: VecDeque<Pending>,
    in_flight: Option<InFlight>,
    /// When there was last something for the helper to do.
    worked: Instant,
}

impl Manager {
    fn run(mut self) {
        let mut looked = Instant::now();
        loop {
            let tick = (self
                .limits
                .startup
                .min(self.limits.delivery)
                .min(self.limits.abandoned)
                / 4)
            .clamp(Duration::from_millis(5), Duration::from_secs(1));
            match self.inbox.recv_timeout(tick) {
                Ok(Event::Submit(request, reply)) => self.submit(request, reply),
                Ok(Event::Msg(id, message)) => self.message(id, message),
                Ok(Event::Closed(id)) => self.closed(id),
                Ok(Event::Sent(conn, job)) => self.sent(conn, job),
                Ok(Event::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    self.stop();
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            let gap = looked.elapsed();
            looked = Instant::now();
            if gap > tick + ASLEEP {
                self.woke(gap);
            }
            self.check_limits();
        }
    }

    /// The machine slept for about `gap`: the helper did too, so none of it
    /// counts against a limit. Without this a laptop closed during a link
    /// fails that scene for the run when it is opened (D1165).
    fn woke(&mut self, gap: Duration) {
        log::info!("link helper: {} s went by unseen", gap.as_secs());
        let later = |at: &mut Instant| *at = at.checked_add(gap).unwrap_or(*at).min(Instant::now());
        if let Some(flight) = self.in_flight.as_mut() {
            later(&mut flight.since);
            if let Some(sent) = flight.sent.as_mut() {
                later(sent);
            }
        }
        if let Some(conn) = self.conn.as_mut() {
            later(&mut conn.since);
        }
        for pending in self.asked.iter_mut().chain(self.background.iter_mut()) {
            later(&mut pending.queued);
        }
    }

    /// The waits, each with its own limit (D1056): a job that could not be
    /// delivered, one that is still linking, and one nobody wants any more
    /// that is holding up one somebody does.
    fn check_limits(&mut self) {
        if self.in_flight.is_some() || !self.asked.is_empty() || !self.background.is_empty() {
            self.worked = Instant::now();
        } else if self.conn.is_some()
            && self
                .limits
                .idle
                .is_some_and(|idle| self.worked.elapsed() > idle)
        {
            log::info!("link helper: nothing to do; ended until there is");
            self.end_helper();
            return;
        }
        let undelivered = self
            .in_flight
            .as_ref()
            .is_some_and(|f| f.sent.is_none() && f.since.elapsed() > self.limits.delivery);
        if undelivered {
            log::error!(
                "link helper: it took no job in {} s; replacing it",
                self.limits.delivery.as_secs()
            );
            self.fail_everything_waiting();
            self.crashed();
            return;
        }
        let too_long = self
            .in_flight
            .as_ref()
            .is_some_and(|f| f.sent.is_some_and(|at| at.elapsed() > self.limits.linking));
        if too_long {
            log::error!(
                "link helper: a link has run {} s; ending the helper and failing the load",
                self.limits.linking.as_secs()
            );
            self.end_helper();
            if let Some(f) = self.in_flight.take() {
                f.pending.answer(Answer::TimedOut);
            }
            // It was working, only slow: no death counts towards turning
            // it off.
            self.pump();
            return;
        }
        let unwanted = self
            .in_flight
            .as_ref()
            .is_some_and(|f| f.pending.cancelled());
        let waiting = self
            .asked
            .iter()
            .chain(self.background.iter())
            .any(|p| !p.cancelled() && p.queued.elapsed() > self.limits.abandoned);
        if unwanted && waiting {
            log::info!("link helper: ending a link nobody wants any more; another is waiting");
            self.end_helper();
            // Its ticket is gone; nothing to tell and no death to count.
            self.in_flight = None;
            self.pump();
            return;
        }
        // A background job (the library's preparation) in flight while a
        // scene somebody asked for waits: the performer's pick comes first.
        let in_the_way = self
            .in_flight
            .as_ref()
            .is_some_and(|f| f.pending.request.background);
        let asked_waiting = self
            .asked
            .iter()
            .any(|p| !p.cancelled() && p.queued.elapsed() > self.limits.abandoned);
        if in_the_way && asked_waiting {
            log::info!(
                "link helper: ending a background link so the scene somebody asked for goes next"
            );
            self.end_helper();
            if let Some(mut flight) = self.in_flight.take() {
                // The helper was working and nothing crashed: no death.
                if flight.pending.cuts >= MAX_CUTS {
                    log::info!(
                        "link helper: {} was cut short {MAX_CUTS} times; too slow to prepare behind a show this run",
                        flight.pending.request.key
                    );
                    flight.pending.answer(Answer::Deferred);
                } else {
                    flight.pending.cuts += 1;
                    // Back of the background queue, behind what has not had
                    // a turn.
                    self.background.push_back(flight.pending);
                }
            }
            self.pump();
            return;
        }
        let silent = self
            .conn
            .as_ref()
            .is_some_and(|c| !c.ready && c.since.elapsed() > self.limits.startup);
        if silent {
            log::error!(
                "link helper: no word from it in {} s; killing it",
                self.limits.startup.as_secs()
            );
            // What waits for a helper that never came up is built on the
            // frame thread now, not after the next attempts.
            self.fail_everything_waiting();
            self.crashed();
        }
    }

    /// Answers every job waiting, queued or not yet delivered, as failed (so
    /// it is built here).
    fn fail_everything_waiting(&mut self) {
        for pending in self.asked.drain(..).chain(self.background.drain(..)) {
            pending.answer(Answer::Failed);
        }
        if let Some(f) = self.in_flight.take() {
            f.pending.answer(Answer::Failed);
        }
    }

    /// Kills the helper without counting a death.
    fn end_helper(&mut self) {
        if let Some(mut conn) = self.conn.take() {
            (conn.kill)();
        }
    }

    fn sent(&mut self, conn: u64, job: u64) {
        if self.conn.as_ref().map(|c| c.id) != Some(conn) {
            return;
        }
        if let Some(f) = self.in_flight.as_mut()
            && f.id == job
        {
            f.sent = Some(Instant::now());
        }
    }

    fn off(&self) -> bool {
        self.off.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn submit(&mut self, request: Request, reply: Reply) {
        if self.off() {
            reply.send(Answer::Failed);
            return;
        }
        // The same key is the same program (a hash of the driver and dialect,
        // the vertex and the fragment source): one link serves every asker.
        let Some(reply) = self.join(&request, reply) else {
            self.pump();
            return;
        };
        let queue = if request.background {
            &mut self.background
        } else {
            &mut self.asked
        };
        queue.push_back(Pending {
            request,
            replies: vec![reply],
            queued: Instant::now(),
            cuts: 0,
            deaths: 0,
        });
        self.pump();
    }

    /// Hands `reply` to the job with the same key, in flight or queued, and
    /// gives it back when there is no such job. Somebody asking for it
    /// makes it an asked job: a queued background one moves to the front of
    /// the asked queue's turn order (behind asked jobs already waiting), and
    /// one in flight is no longer cut short for another asked job.
    fn join(&mut self, request: &Request, reply: Reply) -> Option<Reply> {
        let asking = !request.background;
        let key = request.key.as_str();
        if let Some(flight) = self
            .in_flight
            .as_mut()
            .filter(|f| f.pending.request.key == key)
        {
            flight.pending.replies.push(reply);
            if asking {
                flight.pending.request.background = false;
            }
            return None;
        }
        if let Some(pending) = self.asked.iter_mut().find(|p| p.request.key == key) {
            pending.replies.push(reply);
            return None;
        }
        if let Some(at) = self.background.iter().position(|p| p.request.key == key) {
            if asking {
                if let Some(mut pending) = self.background.remove(at) {
                    pending.replies.push(reply);
                    pending.request.background = false;
                    self.asked.push_back(pending);
                }
            } else if let Some(pending) = self.background.get_mut(at) {
                pending.replies.push(reply);
            }
            return None;
        }
        Some(reply)
    }

    fn message(&mut self, id: u64, message: Up) {
        if self.conn.as_ref().map(|c| c.id) != Some(id) {
            return;
        }
        match message {
            Up::Hello { identity } => {
                if identity != self.expected {
                    log::warn!(
                        "link helper: it is on another driver ({identity} against {}); off",
                        self.expected
                    );
                    self.turn_off();
                    return;
                }
                if let Some(conn) = self.conn.as_mut() {
                    conn.ready = true;
                }
                self.pump();
            }
            Up::Done {
                id: job,
                stored,
                note,
            } => {
                if let Some(flight) = self.in_flight.take() {
                    let (current, pending) = (flight.id, flight.pending);
                    if current == job {
                        log::debug!(
                            "link helper: job {job} ({}) done in {:.0} ms, {}",
                            if pending.request.background {
                                "background"
                            } else {
                                "asked"
                            },
                            flight.since.elapsed().as_secs_f64() * 1000.0,
                            if stored { "stored" } else { "not stored" }
                        );
                        if !stored {
                            log::warn!("link helper: not stored ({note})");
                        }
                        // A helper that answers is a working one.
                        self.deaths = 0;
                        pending.answer(if stored {
                            Answer::Stored
                        } else {
                            Answer::Failed
                        });
                    } else {
                        self.in_flight = Some(InFlight {
                            id: current,
                            pending,
                            since: flight.since,
                            sent: flight.sent,
                        });
                    }
                }
                self.pump();
            }
        }
    }

    fn closed(&mut self, id: u64) {
        if self.conn.as_ref().map(|c| c.id) == Some(id) {
            self.crashed();
        }
    }

    /// The helper died, hung or wrote nonsense. The job it held goes to the
    /// next helper once; if that one dies on it too, the job is refused (the
    /// caller must not build it, it would crash the app). A death with no
    /// job in flight blames nobody. The helper is replaced unless it has died
    /// [`MAX_DEATHS`] times with no job answered between: two bad scenes in a
    /// row (two deaths each) leave it running, a helper that cannot work is
    /// off after the fifth.
    fn crashed(&mut self) {
        if let Some(mut conn) = self.conn.take() {
            (conn.kill)();
        }
        self.deaths += 1;
        if let Some(InFlight { mut pending, .. }) = self.in_flight.take() {
            pending.deaths += 1;
            if pending.deaths >= 2 {
                log::error!(
                    "link helper: two helpers died on {}; the load is refused",
                    pending.request.key
                );
                pending.answer(Answer::Refused);
            } else if self.deaths > MAX_DEATHS {
                pending.answer(Answer::Failed);
            } else {
                let queue = if pending.request.background {
                    &mut self.background
                } else {
                    &mut self.asked
                };
                queue.push_front(pending);
            }
        }
        if self.deaths > MAX_DEATHS {
            log::warn!(
                "link helper: gone {} times in a row; off for this run",
                self.deaths
            );
            self.turn_off();
            return;
        }
        log::warn!("link helper: it ended; starting another");
        self.pump();
    }

    fn turn_off(&mut self) {
        self.off.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(mut conn) = self.conn.take() {
            (conn.kill)();
        }
        if let Some(flight) = self.in_flight.take() {
            flight.pending.answer(Answer::Failed);
        }
        for pending in self.asked.drain(..).chain(self.background.drain(..)) {
            pending.answer(Answer::Failed);
        }
    }

    fn stop(&mut self) {
        self.turn_off();
    }

    /// Connects if there is work and no helper, and sends the next job if
    /// the helper is ready and idle.
    fn pump(&mut self) {
        if self.off() {
            return;
        }
        let has_work = !self.asked.is_empty() || !self.background.is_empty();
        if self.conn.is_none() && has_work && !self.connect() {
            return;
        }
        let ready = self.conn.as_ref().is_some_and(|c| c.ready);
        if !ready || self.in_flight.is_some() {
            return;
        }
        let next = loop {
            let Some(pending) = self
                .asked
                .pop_front()
                .or_else(|| self.background.pop_front())
            else {
                return;
            };
            if pending.cancelled() {
                continue;
            }
            break pending;
        };
        self.next_id += 1;
        let id = self.next_id;
        let job = Down::Job {
            id,
            key: next.request.key.clone(),
            vertex: next.request.vertex.clone(),
            fragment: next.request.fragment.clone(),
            first_draw: next.request.first_draw.and_then(Target::of),
        };
        let written = encode_frame(&job).is_ok_and(|bytes| {
            self.conn
                .as_ref()
                .is_some_and(|conn| conn.writer.send((id, bytes)).is_ok())
        });
        if written {
            log::debug!(
                "link helper: job {id} sent ({}), waited {:.0} ms in the queue",
                if next.request.background {
                    "background"
                } else {
                    "asked"
                },
                next.queued.elapsed().as_secs_f64() * 1000.0
            );
            self.in_flight = Some(InFlight {
                id,
                pending: next,
                since: Instant::now(),
                sent: None,
            });
        } else {
            next.answer(Answer::Failed);
            self.crashed();
        }
    }

    fn connect(&mut self) -> bool {
        match (self.connect)() {
            Ok(transport) => {
                self.generation += 1;
                let id = self.generation;
                let Transport {
                    writer,
                    mut reader,
                    kill,
                } = transport;
                let events = self.events.clone();
                let spawned = std::thread::Builder::new()
                    .name("link-helper-read".to_string())
                    .spawn(move || {
                        loop {
                            match read_frame::<_, Up>(&mut reader) {
                                Ok(Some(message)) => {
                                    if events.send(Event::Msg(id, message)).is_err() {
                                        return;
                                    }
                                }
                                Ok(None) | Err(_) => {
                                    // The manager may be gone already.
                                    let _ = events.send(Event::Closed(id));
                                    return;
                                }
                            }
                        }
                    })
                    .is_ok();
                let (frames, queued) = channel::<(u64, Vec<u8>)>();
                let events = self.events.clone();
                let mut writer = writer;
                let writing = std::thread::Builder::new()
                    .name("link-helper-write".to_string())
                    .spawn(move || {
                        for (job, bytes) in queued {
                            if writer
                                .write_all(&bytes)
                                .and_then(|()| writer.flush())
                                .is_err()
                            {
                                // The manager may be gone already.
                                let _ = events.send(Event::Closed(id));
                                return;
                            }
                            // The manager may be gone already.
                            let _ = events.send(Event::Sent(id, job));
                        }
                    })
                    .is_ok();
                let mut conn = Conn {
                    id,
                    writer: frames,
                    kill,
                    ready: false,
                    since: Instant::now(),
                };
                if !spawned || !writing {
                    (conn.kill)();
                    self.turn_off();
                    return false;
                }
                self.conn = Some(conn);
                true
            }
            Err(error) => {
                log::warn!("link helper: could not start ({error}); off for this run");
                self.turn_off();
                false
            }
        }
    }
}

// --------------------------------------------------------- the helper side

/// The helper's loop: says hello, then links each job with `link` and
/// answers it. `on_eof` runs on the reader thread when the app's end closes,
/// so the process can end even while the main thread is inside a driver call.
/// Returns when the input ends, or after a job that failed fatally: the
/// helper's own context is lost, so every later job would fail too. The app
/// sees the pipe close and replaces it (D1056).
///
/// # Errors
///
/// A failed write to the app.
pub fn serve<R, W, L, E>(
    identity: &str,
    input: R,
    mut output: W,
    mut link: L,
    on_eof: E,
) -> io::Result<()>
where
    R: Read + Send + 'static,
    W: Write,
    L: FnMut(&str, &str, &str, Option<Format>) -> Result<(), Failure>,
    E: FnOnce() + Send + 'static,
{
    write_frame(
        &mut output,
        &Up::Hello {
            identity: identity.to_string(),
        },
    )?;
    let (jobs, inbox) = channel::<Down>();
    let reader = std::thread::Builder::new()
        .name("link-helper-stdin".to_string())
        .spawn(move || {
            let mut input = input;
            while let Ok(Some(job)) = read_frame::<_, Down>(&mut input) {
                if jobs.send(job).is_err() {
                    break;
                }
            }
            // Dropping `jobs` ends the main loop; `on_eof` ends the process
            // even if that loop is stuck in the driver.
            drop(jobs);
            on_eof();
        })?;
    for job in inbox {
        let Down::Job {
            id,
            key,
            vertex,
            fragment,
            first_draw,
        } = job;
        let (answer, fatal) = match link(&key, &vertex, &fragment, first_draw.map(Target::format)) {
            Ok(()) => (
                Up::Done {
                    id,
                    stored: true,
                    note: String::new(),
                },
                false,
            ),
            Err(Failure { note, fatal }) => (
                Up::Done {
                    id,
                    stored: false,
                    note,
                },
                fatal,
            ),
        };
        write_frame(&mut output, &answer)?;
        if fatal {
            return Ok(());
        }
    }
    // The reader has ended (its input closed); nothing more to wait for.
    let _ = reader.join();
    Ok(())
}

/// Runs this process as the link helper for `backend` ("native" or "angle"),
/// storing into `dir`. Returns the exit status.
pub fn run(backend: &str, dir: &std::path::Path) -> bool {
    use strobe_gfx::{Backend, GlChoice};
    let choice = match backend {
        "native" => GlChoice::Only(Backend::Native),
        "angle" => GlChoice::Only(Backend::Angle),
        other => {
            log::error!("link helper: no backend called {other:?}");
            return false;
        }
    };
    let dir = dir.to_path_buf();
    let outcome = strobe_gfx::offscreen::run_window(choice, false, move |gl, caps, context| {
        let dialect = format!("{:?}", caps.dialect);
        if !gl.enable_helper_program_cache(dir, &dialect) {
            log::error!("link helper: this driver keeps no program binaries");
            return false;
        }
        let mine = identity(&gl.driver_identity(), &dialect);
        log::info!("link helper: ready on {context}");
        let served = serve(
            &mine,
            std::io::stdin(),
            std::io::stdout(),
            |key, vertex, fragment, first_draw| {
                gl.link_for_cache(key, vertex, fragment, first_draw)
                    .map_err(|note| {
                        // Asked once, after a failure only: a lost context is
                        // reported once and then reads as fine again.
                        let status = gl.reset_status();
                        let fatal = !matches!(
                            status,
                            strobe_gfx::gl::ResetStatus::NoError
                                | strobe_gfx::gl::ResetStatus::Unsupported
                        );
                        if fatal {
                            log::error!("link helper: its context was reset ({status:?}); ending");
                        }
                        Failure { note, fatal }
                    })
            },
            || std::process::exit(0),
        );
        served.is_ok()
    });
    outcome.unwrap_or_else(|error| {
        log::error!("link helper: no GL context: {error}");
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender};

    /// A pipe end that reads what the other end sends; closed when the
    /// sender goes.
    struct ChanReader {
        from: Receiver<Vec<u8>>,
        held: Vec<u8>,
    }

    impl Read for ChanReader {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.held.is_empty() {
                match self.from.recv() {
                    Ok(bytes) => self.held = bytes,
                    Err(_) => return Ok(0),
                }
            }
            let n = out.len().min(self.held.len());
            out[..n].copy_from_slice(&self.held[..n]);
            self.held.drain(..n);
            Ok(n)
        }
    }

    struct ChanWriter(Sender<Vec<u8>>);

    impl Write for ChanWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .send(bytes.to_vec())
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "closed"))?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn pipe() -> (ChanWriter, ChanReader) {
        let (to, from) = channel();
        (
            ChanWriter(to),
            ChanReader {
                from,
                held: Vec::new(),
            },
        )
    }

    const ME: &str = "driver|Core33";

    /// What the fake helper does.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Good,
        /// Reads one job and vanishes, as a crashed helper does.
        Crash,
        /// Reports another driver.
        Elsewhere,
        /// Links nothing: every job fails.
        Refuse,
        /// Starts and never says a word.
        Silent,
        /// Says hello and then stops reading: its pipe fills.
        Deaf,
        /// Takes a job and never answers: a link that does not end.
        Slow,
    }

    /// A pipe nobody reads: a write waits (a while, so a test ends).
    struct Stuck;

    impl Write for Stuck {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_secs(5));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Rig {
        connects: Arc<AtomicUsize>,
        killed: Arc<AtomicBool>,
        seen: Arc<Mutex<Vec<String>>>,
        gate: Sender<()>,
    }

    /// A connector to a thread playing the helper. `modes` is the behaviour
    /// of the first connection, the second, and so on (the last repeats). A
    /// job whose key is `slow` waits for a token from the rig.
    fn rig(modes: Vec<Mode>) -> (Connector, Rig) {
        let connects = Arc::new(AtomicUsize::new(0));
        let killed = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (gate, gated) = channel::<()>();
        let gated = Arc::new(Mutex::new(gated));
        let (c, k, s) = (
            Arc::clone(&connects),
            Arc::clone(&killed),
            Arc::clone(&seen),
        );
        let connector: Connector = Box::new(move || {
            let n = c.fetch_add(1, Ordering::SeqCst);
            let mode = modes
                .get(n)
                .or_else(|| modes.last())
                .copied()
                .unwrap_or(Mode::Good);
            let (app_writer, helper_reader) = pipe();
            let (helper_writer, app_reader) = pipe();
            let (seen, gated) = (Arc::clone(&s), Arc::clone(&gated));
            let app_writer: Box<dyn Write + Send> = if mode == Mode::Deaf {
                Box::new(Stuck)
            } else {
                Box::new(app_writer)
            };
            std::thread::spawn(move || {
                if mode == Mode::Silent {
                    std::thread::sleep(Duration::from_secs(5));
                    return;
                }
                if mode == Mode::Slow {
                    let (mut out, mut input) = (helper_writer, helper_reader);
                    // The app may be gone; this is only a stand-in.
                    let _ = write_frame(
                        &mut out,
                        &Up::Hello {
                            identity: ME.to_string(),
                        },
                    );
                    let _ = read_frame::<_, Down>(&mut input);
                    std::thread::sleep(Duration::from_secs(5));
                    return;
                }
                if mode == Mode::Deaf {
                    let mut out = helper_writer;
                    // The app may be gone; this is only a stand-in.
                    let _ = write_frame(
                        &mut out,
                        &Up::Hello {
                            identity: ME.to_string(),
                        },
                    );
                    std::thread::sleep(Duration::from_secs(5));
                    return;
                }
                let identity = if mode == Mode::Elsewhere {
                    "other|Core33"
                } else {
                    ME
                };
                if mode == Mode::Crash {
                    let (mut out, mut input) = (helper_writer, helper_reader);
                    // The app may be gone; this is only a stand-in.
                    let _ = write_frame(
                        &mut out,
                        &Up::Hello {
                            identity: identity.to_string(),
                        },
                    );
                    let _ = read_frame::<_, Down>(&mut input);
                    return;
                }
                // The app may be gone; this is only a stand-in.
                let _ = serve(
                    identity,
                    helper_reader,
                    helper_writer,
                    |key, _, _, _| -> Result<(), Failure> {
                        if let Ok(mut seen) = seen.lock() {
                            seen.push(key.to_string());
                        }
                        if key == "slow"
                            && let Ok(gated) = gated.lock()
                        {
                            // Released by the test, or by the rig going.
                            let _ = gated.recv();
                        }
                        if mode == Mode::Refuse {
                            Err(Failure {
                                note: "refused".to_string(),
                                fatal: false,
                            })
                        } else {
                            Ok(())
                        }
                    },
                    || {},
                );
            });
            let killed = Arc::clone(&k);
            Ok(Transport {
                writer: app_writer,
                reader: Box::new(app_reader),
                kill: Box::new(move || killed.store(true, Ordering::SeqCst)),
            })
        });
        (
            connector,
            Rig {
                connects,
                killed,
                seen,
                gate,
            },
        )
    }

    fn request(key: &str, background: bool) -> Request {
        Request {
            key: key.to_string(),
            vertex: "v".to_string(),
            fragment: "f".to_string(),
            background,
            first_draw: None,
            cache: None,
        }
    }

    /// Whether the helper was ended, waited for until `within`. A failed
    /// answer is given to what waits and the helper is killed in the same
    /// pass of the manager's thread, in that order (nothing depends on it:
    /// what waits builds on its own thread and a replacement starts after
    /// both), so a test that reads the flag at once can win the race.
    fn ended(rig: &Rig, within: Duration) -> bool {
        let began = Instant::now();
        while !rig.killed.load(Ordering::SeqCst) && began.elapsed() < within {
            std::thread::sleep(Duration::from_millis(2));
        }
        rig.killed.load(Ordering::SeqCst)
    }

    fn answer(ticket: Ticket) -> Answer {
        let began = Instant::now();
        while !ticket.is_ready() {
            if began.elapsed() > Duration::from_secs(10) {
                return Answer::Failed;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        ticket.wait()
    }

    #[test]
    fn a_helper_with_nothing_to_do_ends_and_the_next_job_starts_another() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let limits = Limits {
            idle: Some(Duration::from_millis(100)),
            ..Limits::default()
        };
        let host = Host::with_limits(connector, ME.to_string(), limits);
        assert_eq!(
            answer(host.submit(request("a", true))),
            Answer::Stored,
            "the first"
        );
        assert!(ended(&rig, Duration::from_secs(20)), "ended once idle");
        assert!(host.available(), "not given up on");
        assert_eq!(
            answer(host.submit(request("b", false))),
            Answer::Stored,
            "and again"
        );
        assert_eq!(rig.connects.load(Ordering::SeqCst), 2, "by a second helper");
        Ok(())
    }

    #[test]
    fn every_format_a_pass_draws_into_survives_the_pipe() {
        for format in [Format::Rgba8, Format::Rgba16f, Format::Rgba32f] {
            assert_eq!(
                Target::of(format).map(Target::format),
                Some(format),
                "the helper draws into what the show will"
            );
        }
        assert_eq!(Target::of(Format::R8), None, "no pass draws into it");
    }

    #[test]
    fn frames_round_trip_and_damaged_ones_are_refused() -> anyhow::Result<()> {
        let job = Down::Job {
            id: 7,
            key: "k".to_string(),
            vertex: "v".to_string(),
            fragment: "f".to_string(),
            first_draw: Some(Target::Rgba16f),
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &job)?;
        assert_eq!(
            read_frame::<_, Down>(&mut bytes.as_slice())?,
            Some(job),
            "a frame comes back as written"
        );
        assert_eq!(
            read_frame::<_, Down>(&mut [].as_slice())?,
            None,
            "an empty input is a clean end"
        );
        let cut = bytes.get(..bytes.len() - 1).unwrap_or_default();
        assert!(
            read_frame::<_, Down>(&mut &cut[..]).is_err(),
            "a frame cut short is an error"
        );
        let cut = bytes.get(..2).unwrap_or_default();
        assert!(
            read_frame::<_, Down>(&mut &cut[..]).is_err(),
            "a cut length is an error"
        );
        let huge = u32::MAX.to_le_bytes();
        assert!(
            read_frame::<_, Down>(&mut huge.as_slice()).is_err(),
            "a length past the limit is refused, not allocated"
        );
        let mut junk = 3_u32.to_le_bytes().to_vec();
        junk.extend_from_slice(&[0xff, 0xff, 0xff]);
        assert!(
            read_frame::<_, Down>(&mut junk.as_slice()).is_err(),
            "bytes that are no message are an error"
        );
        Ok(())
    }

    #[test]
    fn a_link_under_way_while_the_machine_slept_is_not_timed_out() -> anyhow::Result<()> {
        let slept = Duration::from_secs(3);
        let ago = Instant::now()
            .checked_sub(slept)
            .ok_or_else(|| anyhow::anyhow!("the clock is three seconds old"))?;
        for told in [false, true] {
            let (events, inbox) = channel();
            let (ticket, reply) = strobe_gfx::helper::ticket();
            let mut manager = Manager {
                inbox,
                events,
                connect: Box::new(|| Err(io::Error::other("not in this test"))),
                expected: ME.to_string(),
                limits: Limits {
                    linking: Duration::from_secs(1),
                    ..Limits::default()
                },
                conn: None,
                generation: 0,
                deaths: 0,
                next_id: 1,
                off: Arc::new(AtomicBool::new(false)),
                asked: VecDeque::new(),
                background: VecDeque::new(),
                in_flight: Some(InFlight {
                    id: 1,
                    pending: Pending {
                        request: request("a", false),
                        replies: vec![reply],
                        queued: ago,
                        cuts: 0,
                        deaths: 0,
                    },
                    since: ago,
                    sent: Some(ago),
                }),
                worked: ago,
            };
            if told {
                manager.woke(slept);
            }
            manager.check_limits();
            assert_eq!(
                manager.in_flight.is_some(),
                told,
                "the link goes on only when the sleep is known (known: {told})"
            );
            drop(ticket);
        }
        Ok(())
    }

    /// A stored answer brings the binary the helper wrote with it, read on
    /// the host's thread, so the frame thread never opens the file just
    /// written (D1123); a job with no cache answers as before.
    #[test]
    fn a_stored_answer_carries_the_binary_the_helper_wrote() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-binary-{}", std::process::id()));
        let cache = strobe_gfx::progcache::ProgramCache::new(dir.clone(), "v", "r", "1", "core");
        let binary = strobe_gfx::progcache::Binary {
            format: 7,
            bytes: vec![1, 2, 3, 4],
        };
        assert!(
            cache.store("a", &binary),
            "the stand-in helper's file is written"
        );
        let (connector, _rig) = rig(vec![Mode::Good]);
        let host = Host::new(connector, ME.to_string());
        let mut asked = request("a", false);
        asked.cache = Some(cache);
        let ticket = host.submit(asked);
        let began = Instant::now();
        while !ticket.is_ready() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let (answer, bytes) = ticket.wait_with_binary();
        let plain = answer_of(host.submit(request("b", false)));
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(answer, Answer::Stored, "stored");
        assert_eq!(bytes, Some(binary), "the bytes came with the answer");
        assert_eq!(
            plain,
            Answer::Stored,
            "a job with no cache is answered as before"
        );
        Ok(())
    }

    fn answer_of(ticket: Ticket) -> Answer {
        answer(ticket)
    }

    #[test]
    fn a_job_is_linked_and_answered_stored() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Stored,
            "the helper stored it"
        );
        assert_eq!(
            rig.seen.lock().map(|s| s.clone()).unwrap_or_default(),
            vec!["a".to_string()],
            "the helper saw the key"
        );
        Ok(())
    }

    #[test]
    fn a_link_that_fails_answers_failed_and_the_helper_stays() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Refuse]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Failed,
            "refused"
        );
        assert_eq!(
            answer(host.submit(request("b", false))),
            Answer::Failed,
            "again"
        );
        assert_eq!(
            rig.connects.load(Ordering::SeqCst),
            1,
            "one helper throughout"
        );
        assert!(host.available(), "a refused link does not turn it off");
        Ok(())
    }

    #[test]
    fn a_job_a_helper_died_on_goes_to_the_next_helper_not_to_the_frame_thread() -> anyhow::Result<()>
    {
        let (connector, rig) = rig(vec![Mode::Crash, Mode::Good]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Stored,
            "the replacement delivers the job the first helper died on"
        );
        assert_eq!(rig.connects.load(Ordering::SeqCst), 2, "started twice");
        assert_eq!(
            answer(host.submit(request("b", false))),
            Answer::Stored,
            "and it goes on working"
        );
        Ok(())
    }

    #[test]
    fn a_job_that_kills_two_helpers_is_refused_and_the_helper_stays_on() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Crash, Mode::Crash, Mode::Good]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("bad", false))),
            Answer::Refused,
            "never built on the frame thread: it would take the app down"
        );
        assert_eq!(
            answer(host.submit(request("good", false))),
            Answer::Stored,
            "the next scene is linked as usual"
        );
        assert!(host.available(), "one bad scene does not turn it off");
        assert_eq!(rig.connects.load(Ordering::SeqCst), 3, "three helpers");
        Ok(())
    }

    #[test]
    fn two_bad_scenes_in_a_row_do_not_turn_the_helper_off() -> anyhow::Result<()> {
        let (connector, _rig) = rig(vec![
            Mode::Crash,
            Mode::Crash,
            Mode::Crash,
            Mode::Crash,
            Mode::Good,
        ]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Refused,
            "a"
        );
        assert_eq!(
            answer(host.submit(request("b", false))),
            Answer::Refused,
            "b"
        );
        assert_eq!(
            answer(host.submit(request("c", false))),
            Answer::Stored,
            "c"
        );
        assert!(host.available(), "still on");
        Ok(())
    }

    #[test]
    fn a_helper_that_cannot_work_is_given_up_on_after_a_run_of_deaths() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Crash]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Refused,
            "a"
        );
        assert_eq!(
            answer(host.submit(request("b", false))),
            Answer::Refused,
            "b"
        );
        assert_eq!(
            answer(host.submit(request("c", false))),
            Answer::Failed,
            "the fifth death in a row ends it, and c is built here"
        );
        let began = Instant::now();
        while host.available() && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!host.available(), "off");
        assert_eq!(rig.connects.load(Ordering::SeqCst), 5, "five helpers died");
        assert_eq!(
            answer(host.submit(request("d", false))),
            Answer::Failed,
            "once off, jobs fail at once"
        );
        Ok(())
    }

    #[test]
    fn a_helper_on_another_driver_is_turned_off() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Elsewhere]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Failed,
            "no help"
        );
        assert!(!host.available(), "the identity differs: off");
        assert!(ended(&rig, Duration::from_secs(5)), "and it is ended");
        Ok(())
    }

    #[test]
    fn asked_jobs_go_first_and_a_dropped_ticket_is_never_linked() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::new(connector, ME.to_string());
        let slow = host.submit(request("slow", false));
        // Let the helper take `slow` before the others queue behind it.
        let began = Instant::now();
        while rig.seen.lock().map(|s| s.is_empty()).unwrap_or(true) {
            anyhow::ensure!(
                began.elapsed() < Duration::from_secs(10),
                "slow never started"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let background = host.submit(request("background", true));
        let dropped = host.submit(request("dropped", false));
        let asked = host.submit(request("asked", false));
        drop(dropped);
        rig.gate.send(())?;
        assert_eq!(answer(slow), Answer::Stored, "slow done");
        assert_eq!(answer(asked), Answer::Stored, "asked done");
        assert_eq!(answer(background), Answer::Stored, "background done");
        assert_eq!(
            rig.seen.lock().map(|s| s.clone()).unwrap_or_default(),
            vec![
                "slow".to_string(),
                "asked".to_string(),
                "background".to_string()
            ],
            "asked before background, and the dropped one never ran"
        );
        Ok(())
    }

    #[test]
    fn dropping_the_host_ends_the_helper_without_waiting_for_it() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::new(connector, ME.to_string());
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Stored,
            "up"
        );
        let slow = host.submit(request("slow", false));
        let began = Instant::now();
        drop(host);
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "dropping the host does not wait for a job in the driver"
        );
        let began = Instant::now();
        while !rig.killed.load(Ordering::SeqCst) && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(rig.killed.load(Ordering::SeqCst), "the helper is killed");
        assert_eq!(answer(slow), Answer::Failed, "the job it was on fails");
        // Releases the stand-in's wait so its thread ends.
        let _ = rig.gate.send(());
        Ok(())
    }

    fn quick() -> Limits {
        Limits {
            startup: Duration::from_millis(200),
            delivery: Duration::from_millis(200),
            linking: Duration::from_millis(200),
            abandoned: Duration::from_secs(60),
            idle: None,
        }
    }

    /// [`quick`], for a helper that does answer: a busy computer can take
    /// longer than that to give the stand-in's thread a turn.
    fn patient() -> Limits {
        Limits {
            startup: Duration::from_secs(10),
            delivery: Duration::from_secs(10),
            ..quick()
        }
    }

    #[test]
    fn a_helper_that_never_says_hello_fails_what_waits_for_it() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Silent]);
        let host = Host::with_limits(connector, ME.to_string(), quick());
        let began = Instant::now();
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Failed,
            "a scene waiting for a helper that never came up is built here"
        );
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "in bounded time, not the ticket's own limit"
        );
        assert!(
            ended(&rig, Duration::from_secs(5)),
            "the silent helper is ended"
        );
        Ok(())
    }

    #[test]
    fn a_helper_that_stops_reading_is_given_up_on_in_bounded_time() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Deaf, Mode::Good]);
        let host = Host::with_limits(connector, ME.to_string(), quick());
        let began = Instant::now();
        assert_eq!(
            answer(host.submit(request("a", false))),
            Answer::Failed,
            "a job a deaf helper could not take is built here, as for one that never came up"
        );
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "the manager is not stuck in the write"
        );
        assert!(
            ended(&rig, Duration::from_secs(5)),
            "the deaf helper is ended"
        );
        assert_eq!(
            answer(host.submit(request("b", false))),
            Answer::Stored,
            "and its replacement links the next one: the job was not blamed"
        );
        Ok(())
    }

    #[test]
    fn a_link_that_never_ends_fails_the_load_without_a_retry_or_a_death() -> anyhow::Result<()> {
        // Six slow links in a row: more than the deaths that turn a helper
        // off, so none of them may count as one.
        let (connector, rig) = rig(vec![Mode::Slow]);
        let host = Host::with_limits(connector, ME.to_string(), patient());
        for key in ["a", "b", "c", "d", "e", "f"] {
            assert_eq!(
                answer(host.submit(request(key, false))),
                Answer::TimedOut,
                "{key}: not built here, not refused as a crash"
            );
        }
        assert!(host.available(), "a slow link is not a dead helper");
        assert_eq!(
            rig.connects.load(Ordering::SeqCst),
            6,
            "one helper per job: no retry of the same job"
        );
        Ok(())
    }

    #[test]
    fn a_link_nobody_wants_does_not_hold_up_the_one_somebody_does() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let limits = Limits {
            linking: Duration::from_secs(60),
            abandoned: Duration::from_millis(200),
            ..quick()
        };
        let host = Host::with_limits(connector, ME.to_string(), limits);
        let slow = host.submit(request("slow", false));
        let began = Instant::now();
        while rig.seen.lock().map(|s| s.is_empty()).unwrap_or(true) {
            anyhow::ensure!(
                began.elapsed() < Duration::from_secs(10),
                "slow never started"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        // The scene was replaced: nobody wants it any more.
        drop(slow);
        let began = Instant::now();
        assert_eq!(
            answer(host.submit(request("next", false))),
            Answer::Stored,
            "the asked scene gets its turn on a fresh helper"
        );
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "it did not wait out the abandoned link"
        );
        assert!(host.available(), "and no death was counted");
        assert!(
            ended(&rig, Duration::from_secs(5)),
            "the abandoned link was cut short"
        );
        // Releases the stand-in's wait so its thread ends.
        let _ = rig.gate.send(());
        Ok(())
    }

    /// Waits until the stand-in helpers have seen `count` jobs.
    fn until_seen(rig: &Rig, count: usize) -> anyhow::Result<()> {
        let began = Instant::now();
        while rig.seen.lock().map(|s| s.len()).unwrap_or(0) < count {
            anyhow::ensure!(
                began.elapsed() < Duration::from_secs(10),
                "the helper never saw {count} jobs"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn eager() -> Limits {
        Limits {
            linking: Duration::from_secs(60),
            abandoned: Duration::from_millis(200),
            ..patient()
        }
    }

    #[test]
    fn a_scene_somebody_asked_for_goes_before_a_background_link_in_the_way() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::with_limits(connector, ME.to_string(), eager());
        let background = host.submit(request("slow", true));
        until_seen(&rig, 1)?;
        let began = Instant::now();
        assert_eq!(
            answer(host.submit(request("asked", false))),
            Answer::Stored,
            "the performer's pick is linked next"
        );
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "it did not wait behind the background link"
        );
        assert!(host.available(), "no death was counted");
        // The background job went back in the queue and gets its turn
        // again: two tokens, one for the helper that was ended.
        rig.gate.send(())?;
        rig.gate.send(())?;
        assert_eq!(
            answer(background),
            Answer::Stored,
            "and is linked after all, once nobody is waiting"
        );
        Ok(())
    }

    #[test]
    fn a_background_link_cut_short_twice_is_deferred_not_built_here() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::with_limits(connector, ME.to_string(), eager());
        let background = host.submit(request("slow", true));
        until_seen(&rig, 1)?;
        for (n, key) in ["first", "second"].into_iter().enumerate() {
            assert_eq!(
                answer(host.submit(request(key, false))),
                Answer::Stored,
                "{key} goes through"
            );
            // The requeued background job starts again behind it.
            until_seen(&rig, 3 + 2 * n)?;
        }
        assert_eq!(
            answer(host.submit(request("third", false))),
            Answer::Stored,
            "the third goes through too"
        );
        assert_eq!(
            answer(background),
            Answer::Deferred,
            "cut short twice already: too slow for this run, so the preparation skips it"
        );
        assert!(host.available(), "and no death was ever counted");
        Ok(())
    }

    fn seen(rig: &Rig) -> Vec<String> {
        rig.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }

    #[test]
    fn asking_for_the_scene_already_linking_in_the_background_shares_the_link() -> anyhow::Result<()>
    {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::with_limits(connector, ME.to_string(), eager());
        let background = host.submit(request("slow", true));
        until_seen(&rig, 1)?;
        let asked = host.submit(request("slow", false));
        // Longer than an asked job may wait behind a background link: it
        // is the same link, so nothing cuts it.
        std::thread::sleep(Duration::from_millis(600));
        rig.gate.send(())?;
        assert_eq!(answer(asked), Answer::Stored, "the asker gets the answer");
        assert_eq!(
            answer(background),
            Answer::Stored,
            "and so does the library"
        );
        assert_eq!(seen(&rig), ["slow"], "one link, not three");
        assert_eq!(
            rig.connects.load(Ordering::SeqCst),
            1,
            "one helper, never ended"
        );
        Ok(())
    }

    #[test]
    fn asking_for_a_queued_background_scene_moves_it_past_the_others() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::with_limits(connector, ME.to_string(), quick_wait());
        let first = host.submit(request("slow", true));
        until_seen(&rig, 1)?;
        let other = host.submit(request("other", true));
        let target = host.submit(request("target", true));
        let asked = host.submit(request("target", false));
        rig.gate.send(())?;
        for (name, ticket) in [
            ("first", first),
            ("other", other),
            ("target", target),
            ("asked", asked),
        ] {
            assert_eq!(answer(ticket), Answer::Stored, "{name}");
        }
        assert_eq!(
            seen(&rig),
            ["slow", "target", "other"],
            "the asked scene goes before the background one, once"
        );
        Ok(())
    }

    #[test]
    fn dropping_one_of_two_tickets_for_a_link_leaves_the_other_alive() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::with_limits(connector, ME.to_string(), quick_wait());
        let blocker = host.submit(request("slow", true));
        until_seen(&rig, 1)?;
        let library = host.submit(request("target", true));
        let asked = host.submit(request("target", false));
        drop(library);
        rig.gate.send(())?;
        assert_eq!(answer(blocker), Answer::Stored, "the blocker");
        assert_eq!(
            answer(asked),
            Answer::Stored,
            "the other ticket still wanted it, so it was linked"
        );
        assert_eq!(seen(&rig), ["slow", "target"], "linked once");
        Ok(())
    }

    #[test]
    fn a_link_somebody_asked_for_is_not_cut_for_another_asked_one() -> anyhow::Result<()> {
        let (connector, rig) = rig(vec![Mode::Good]);
        let host = Host::with_limits(connector, ME.to_string(), eager());
        let library = host.submit(request("slow", true));
        until_seen(&rig, 1)?;
        let asked = host.submit(request("slow", false));
        let other = host.submit(request("other", false));
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(
            rig.connects.load(Ordering::SeqCst),
            1,
            "not cut: somebody wants it"
        );
        rig.gate.send(())?;
        assert_eq!(answer(asked), Answer::Stored, "asked");
        assert_eq!(answer(library), Answer::Stored, "library");
        assert_eq!(answer(other), Answer::Stored, "the other, after it");
        Ok(())
    }

    /// Nothing is ever cut or timed out in these.
    fn quick_wait() -> Limits {
        Limits {
            linking: Duration::from_secs(60),
            abandoned: Duration::from_secs(60),
            ..quick()
        }
    }

    #[test]
    fn a_wait_outlasts_the_hosts_own_limits() -> anyhow::Result<()> {
        let limits = Limits::default();
        let longest = limits.startup + limits.delivery + limits.linking * 2;
        assert!(
            strobe_gfx::helper::WAIT_LIMIT > longest,
            "a waiter must never give up on a link the host still allows"
        );
        Ok(())
    }

    #[test]
    fn a_fatal_failure_answers_and_then_ends_the_helper() -> anyhow::Result<()> {
        let (mut to_helper, helper_reader) = pipe();
        let (helper_writer, mut app_reader) = pipe();
        let helper = std::thread::spawn(move || {
            serve(
                ME,
                helper_reader,
                helper_writer,
                |key, _, _, _| {
                    Err(Failure {
                        note: "lost".to_string(),
                        fatal: key == "fatal",
                    })
                },
                || {},
            )
        });
        let _ = read_frame::<_, Up>(&mut app_reader)?;
        for (id, key) in [(1, "plain"), (2, "fatal")] {
            write_frame(
                &mut to_helper,
                &Down::Job {
                    id,
                    key: key.to_string(),
                    vertex: String::new(),
                    fragment: String::new(),
                    first_draw: None,
                },
            )?;
            assert!(
                matches!(
                    read_frame::<_, Up>(&mut app_reader)?,
                    Some(Up::Done { stored: false, .. })
                ),
                "{key}: answered as not stored"
            );
        }
        // The input is still open: only a fatal failure ends the loop.
        helper
            .join()
            .map_err(|_| anyhow::anyhow!("the helper thread panicked"))??;
        Ok(())
    }

    #[test]
    fn serve_ends_when_its_input_closes() -> anyhow::Result<()> {
        let (to_helper, helper_reader) = pipe();
        let (helper_writer, mut app_reader) = pipe();
        let closed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&closed);
        let helper = std::thread::spawn(move || {
            serve(
                ME,
                helper_reader,
                helper_writer,
                |_, _, _, _| Ok(()),
                move || {
                    flag.store(true, Ordering::SeqCst);
                },
            )
        });
        assert_eq!(
            read_frame::<_, Up>(&mut app_reader)?,
            Some(Up::Hello {
                identity: ME.to_string()
            }),
            "it says hello first"
        );
        drop(to_helper);
        helper
            .join()
            .map_err(|_| anyhow::anyhow!("the helper thread panicked"))??;
        assert!(closed.load(Ordering::SeqCst), "the end-of-input hook ran");
        Ok(())
    }
}
