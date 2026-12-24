// ============================================================================
// Module:       strobe_remote::bridge
// Description:  The meeting point between a network adapter (any thread) and
//               the app's event-loop thread: a bounded command queue with a
//               reply per request, and a revisioned state snapshot.
//
// Dependencies: crate (protocol types); std::sync (mpsc, Mutex, Arc)
// ============================================================================

//! The app-thread bridge (backlog L-05, D232).
//!
//! A network adapter must never touch the renderer, the playlist or the
//! UI. It hands each authenticated command to [`Remote::submit`] and waits
//! on the reply it gets back; the app takes commands off the other end
//! with [`AppEnd::next`] once a frame, on its own thread, decides whether
//! each is valid *now*, carries it out through its ordinary command path,
//! and answers it. The other direction is a state snapshot the app
//! publishes with [`AppEnd::publish`] and adapters read with
//! [`Remote::snapshot`].
//!
//! The rules the research note sets (`docs/REMOTE_CONTROL_PWA_RESEARCH.md`)
//! are properties of this type, not of whoever uses it:
//!
//! - **Bounded.** The queue holds at most the capacity it was made with; a
//!   submit to a full queue is answered `Busy` at once. Nothing an adapter
//!   does can grow memory or make the frame wait.
//! - **Never blocking the app.** The app end only ever `try`s: it takes
//!   what is there and answers without waiting on the adapter, whose reply
//!   slot always has room for its one answer.
//! - **Revisioned state.** The revision goes up only when the snapshot
//!   changes, so an adapter can tell a client "nothing new" cheaply, and a
//!   reconnecting client always gets the whole current state.
//! - **A gone app is `Unavailable`.** When the app end is dropped (the
//!   remote switched off, the app closing), every submit and every pending
//!   reply says so instead of hanging.
//! - **`Busy` means not done, ever.** A command whose adapter stopped
//!   waiting is withdrawn: [`AppEnd::next`] skips it, so a phone told
//!   "busy, try again" that tries again runs the command once, not twice
//!   (D460). Whichever side claims the command first wins; once the app has
//!   taken it, the adapter waits for the app's real answer.
//!
//! No socket is opened here: the listener ([`crate::server`], L-02) and
//! pairing ([`crate::pairing`], L-03) sit on top of this type.

use crate::perf::PerfSample;
use crate::show::{Act, LiveState, ShowLists};
use crate::{AudioStatus, ErrorCode, RemoteCommand, ServerMessage, valid_request_id};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// A command still in the queue: either side may claim it.
const WAITING: u8 = 0;
/// The app took it and will run and answer it.
const TAKEN: u8 = 1;
/// Its adapter stopped waiting and told the client `Busy`: never run.
const WITHDRAWN: u8 = 2;

/// What the remote shows: the fields of [`ServerMessage::State`] without
/// the revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// The scene or cue playing.
    pub current: Option<String>,
    /// The next one, if known.
    pub next: Option<String>,
    /// The next cue's note, if it has one (P-15).
    pub next_note: Option<String>,
    /// Milliseconds left in a timed cue.
    pub remaining_ms: Option<u64>,
    /// Whether a playlist is held.
    pub held: bool,
    /// Whether the output is blacked out.
    pub blackout: bool,
    /// Whether the scene is paused (D1342).
    pub paused: bool,
    /// Whether the output window is shown.
    pub output_visible: bool,
    /// The audio input, in a word.
    pub audio_status: AudioStatus,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            current: None,
            next: None,
            next_note: None,
            remaining_ms: None,
            held: false,
            blackout: false,
            paused: false,
            output_visible: false,
            audio_status: AudioStatus::Unknown,
        }
    }
}

impl Snapshot {
    /// This snapshot as the message a client receives.
    pub fn to_message(&self, revision: u64) -> ServerMessage {
        ServerMessage::State {
            revision,
            current: self.current.clone(),
            next: self.next.clone(),
            next_note: self.next_note.clone(),
            remaining_ms: self.remaining_ms,
            held: self.held,
            blackout: self.blackout,
            paused: self.paused,
            output_visible: self.output_visible,
            audio_status: self.audio_status,
        }
    }
}

/// The app's answer to one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Carried out.
    Accepted,
    /// Not carried out, with a short reason for the phone's screen.
    Rejected(String),
}

/// The show revisions at which a list a phone can act on last changed
/// (L-16). A presets-only change moves neither, so it never refuses a tap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowSections {
    /// The playlist and its cues.
    pub cues: u64,
    /// The favourite slots.
    pub favs: u64,
}

/// What a queued request asks for: a version 1 command, or an action with
/// an argument (D763).
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// An argument-free command.
    Command(RemoteCommand),
    /// An action with an argument.
    Act(Act),
}

impl Order {
    /// A short name for the log.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Command(command) => command.id(),
            Self::Act(act) => act.name(),
        }
    }
}

/// A command waiting on the app's thread.
#[derive(Debug)]
pub struct Incoming {
    /// The client's id for it, already validated.
    pub request_id: String,
    /// What it asks for.
    pub order: Order,
    /// When the gesture happened on the host's clock, placed from the
    /// phone's own timing ([`crate::tap::TapClock`]), for a command whose
    /// meaning is in its timing; `None` means when it is run.
    pub at: Option<std::time::Instant>,
    reply: SyncSender<Answer>,
    /// [`WAITING`], [`TAKEN`] or [`WITHDRAWN`], shared with its [`Pending`].
    claim: Arc<AtomicU8>,
}

impl Incoming {
    /// Answers the command. Never blocks: the reply slot has room for
    /// exactly this answer, and an adapter that stopped waiting is fine.
    pub fn answer(self, answer: Answer) {
        // An adapter that stopped waiting has already answered its client
        // Busy.
        let _ = self.reply.try_send(answer);
    }
}

/// A submitted command's reply, for the adapter to wait on.
#[derive(Debug)]
pub struct Pending {
    reply: Receiver<Answer>,
    claim: Arc<AtomicU8>,
}

impl Pending {
    /// Waits up to `timeout` for the app's answer. An app that went away
    /// is [`ErrorCode::Unavailable`]. One that has not taken the command
    /// in time is [`ErrorCode::Busy`], and the command is withdrawn: the
    /// app never runs it (D460). One that took it just as the time ran out
    /// is running it, so this waits on for that answer rather than report
    /// a command it is carrying out as not done.
    pub fn wait(self, timeout: Duration) -> Result<Answer, ErrorCode> {
        match self.reply.recv_timeout(timeout) {
            Ok(answer) => Ok(answer),
            Err(RecvTimeoutError::Disconnected) => Err(ErrorCode::Unavailable),
            Err(RecvTimeoutError::Timeout) => {
                let withdrawn = self
                    .claim
                    .compare_exchange(WAITING, WITHDRAWN, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok();
                if withdrawn {
                    return Err(ErrorCode::Busy);
                }
                // The app took it: it answers in the same pass that runs it,
                // or drops it (gone), which ends this wait too.
                self.reply.recv().map_err(|_| ErrorCode::Unavailable)
            }
        }
    }
}

#[derive(Debug)]
struct Shared {
    revision: u64,
    snapshot: Snapshot,
    /// The newest performance sample and its revision (D567): one slot, never
    /// a queue.
    perf: Option<(u64, PerfSample)>,
    /// The show's lists and live numbers (D763), each with the revision
    /// that moves only when it changes.
    show: (u64, Arc<ShowLists>),
    /// The show revision at which the cue list and the favourite slots
    /// last changed (L-16): an act that names a cue or a slot is stale when
    /// the revision its phone saw is older.
    show_sections: ShowSections,
    live: (u64, LiveState),
    /// The newest preview frame (D765): revision, size and base64 JPEG.
    preview: Option<(u64, [u32; 2], Arc<String>)>,
    /// Scene pictures asked for and made (D767).
    thumbs: Thumbs,
}

/// The most thumbnail requests waiting for the app; past this the oldest is
/// dropped (its connection asks again when the row comes back).
const MAX_WANTED_THUMBS: usize = 96;

/// The most thumbnails kept; past this the cache starts again. Each is a few
/// kilobytes.
const MAX_READY_THUMBS: usize = 1024;

/// Scene pictures (D767), keyed by index into the published scene list.
/// The generation moves whenever that list changes, which empties the cache
/// and makes a picture made for an older list land nowhere.
#[derive(Debug, Default)]
struct Thumbs {
    generation: u64,
    wanted: std::collections::VecDeque<u32>,
    ready: std::collections::HashMap<u32, Option<Arc<String>>>,
}

/// How many connections want each optional feed, so the app does the work
/// for one only while someone is looking (D763, D765).
#[derive(Debug, Default)]
struct Watchers {
    show: AtomicUsize,
    preview: AtomicUsize,
}

/// One connection's interest in a feed: counted while held, uncounted when
/// dropped, so a connection that ends without closing the feed is not
/// counted for ever.
#[derive(Debug)]
pub struct Watch {
    watchers: Arc<Watchers>,
    preview: bool,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let counter = if self.preview {
            &self.watchers.preview
        } else {
            &self.watchers.show
        };
        counter.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Which pads phones hold down (D852), shared by every connection and the
/// app. Counted per pad, so one phone dropping does not release a pad
/// another still holds; the last holder letting go queues a release that
/// the app takes every frame, which a full command queue cannot refuse.
#[derive(Debug, Default)]
struct Holds {
    counts: std::collections::HashMap<u32, usize>,
    /// Pads whose last holder let go and the app has not yet released.
    releases: std::collections::BTreeSet<u32>,
}

/// A handle on which pads phones hold, kept past the app end it came from:
/// a stopping or re-binding listener takes it before the app end is dropped,
/// and drains it once the sessions have ended (D856).
#[derive(Clone, Debug)]
pub struct PadHolds(Arc<Mutex<Holds>>);

impl PadHolds {
    /// Every pad a phone still holds or has let go of without the app having
    /// released it, cleared: the app releases each. Call it once the
    /// sessions are over, so nothing is added after.
    pub fn drain(&self) -> Vec<u32> {
        let mut holds = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ids: std::collections::BTreeSet<u32> = std::mem::take(&mut holds.releases);
        ids.extend(holds.counts.drain().map(|(id, _)| id));
        ids.into_iter().collect()
    }
}

/// The adapter's end: cheap to clone, one per connection if need be.
#[derive(Clone, Debug)]
pub struct Remote {
    /// Optional full desktop bridge, disabled until the host opts in.
    pub desktop: crate::desktop::Desktop,
    commands: SyncSender<Incoming>,
    state: Arc<Mutex<Shared>>,
    watchers: Arc<Watchers>,
    holds: Arc<Mutex<Holds>>,
}

/// The app's end, kept on its event-loop thread.
#[derive(Debug)]
pub struct AppEnd {
    /// Optional full desktop bridge, shared with authenticated connections.
    pub desktop: crate::desktop::Desktop,
    commands: Receiver<Incoming>,
    state: Arc<Mutex<Shared>>,
    watchers: Arc<Watchers>,
    holds: Arc<Mutex<Holds>>,
}

impl Drop for AppEnd {
    fn drop(&mut self) {
        // A gone app cannot receive UI input or publish trustworthy frames.
        self.desktop.enable(false);
    }
}

/// A bridge whose queue holds `capacity` commands (at least one).
pub fn bridge(capacity: usize) -> (Remote, AppEnd) {
    let desktop = crate::desktop::Desktop::default();
    let (commands, receiver) = sync_channel(capacity.max(1));
    let state = Arc::new(Mutex::new(Shared {
        revision: 0,
        snapshot: Snapshot::default(),
        perf: None,
        show: (0, Arc::new(ShowLists::default())),
        show_sections: ShowSections::default(),
        live: (0, LiveState::default()),
        preview: None,
        thumbs: Thumbs::default(),
    }));
    let watchers = Arc::new(Watchers::default());
    let holds = Arc::new(Mutex::new(Holds::default()));
    (
        Remote {
            desktop: desktop.clone(),
            commands,
            state: Arc::clone(&state),
            watchers: Arc::clone(&watchers),
            holds: Arc::clone(&holds),
        },
        AppEnd {
            desktop,
            commands: receiver,
            state,
            watchers,
            holds,
        },
    )
}

impl Remote {
    /// Queues `command` for the app. Refuses an invalid request id
    /// ([`ErrorCode::InvalidRequest`]), a full queue ([`ErrorCode::Busy`])
    /// and a gone app ([`ErrorCode::Unavailable`]) at once.
    pub fn submit(&self, request_id: &str, command: RemoteCommand) -> Result<Pending, ErrorCode> {
        self.submit_order(request_id, Order::Command(command), None)
    }

    /// [`Remote::submit`] for a gesture the phone timed: `at` is when it
    /// happened on the host's clock.
    pub fn submit_at(
        &self,
        request_id: &str,
        command: RemoteCommand,
        at: Option<std::time::Instant>,
    ) -> Result<Pending, ErrorCode> {
        self.submit_order(request_id, Order::Command(command), at)
    }

    /// Queues an action with an argument (D763), as [`Remote::submit`]
    /// queues a command; one whose arguments are out of bounds is
    /// [`ErrorCode::InvalidRequest`].
    pub fn submit_act(&self, request_id: &str, act: Act) -> Result<Pending, ErrorCode> {
        if !act.valid() {
            return Err(ErrorCode::InvalidRequest);
        }
        self.submit_order(request_id, Order::Act(act), None)
    }

    /// Counts one more connection holding pad `id` (its down was accepted).
    /// A release still waiting for the app is cancelled: the pad is held
    /// again.
    pub fn hold_pad(&self, id: u32) {
        let mut holds = self.holds.lock().unwrap_or_else(PoisonError::into_inner);
        *holds.counts.entry(id).or_insert(0) += 1;
        holds.releases.remove(&id);
    }

    /// Whether any connection holds pad `id` now.
    pub fn pad_held(&self, id: u32) -> bool {
        let holds = self.holds.lock().unwrap_or_else(PoisonError::into_inner);
        holds.counts.get(&id).is_some_and(|count| *count > 0)
    }

    /// Counts one connection letting go of pad `id`. Returns whether it was
    /// the last holder, in which case a release is queued for the app. That
    /// path has no capacity limit to hit, unlike [`Remote::submit_act`].
    pub fn let_go_pad(&self, id: u32) -> bool {
        let mut holds = self.holds.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(count) = holds.counts.get_mut(&id) else {
            return false;
        };
        *count = count.saturating_sub(1);
        if *count > 0 {
            return false;
        }
        holds.counts.remove(&id);
        holds.releases.insert(id);
        true
    }

    fn submit_order(
        &self,
        request_id: &str,
        order: Order,
        at: Option<std::time::Instant>,
    ) -> Result<Pending, ErrorCode> {
        if !valid_request_id(request_id) {
            return Err(ErrorCode::InvalidRequest);
        }
        let (reply, answer) = sync_channel(1);
        let claim = Arc::new(AtomicU8::new(WAITING));
        let incoming = Incoming {
            request_id: request_id.to_string(),
            order,
            at,
            reply,
            claim: Arc::clone(&claim),
        };
        match self.commands.try_send(incoming) {
            Ok(()) => Ok(Pending {
                reply: answer,
                claim,
            }),
            Err(TrySendError::Full(_)) => Err(ErrorCode::Busy),
            Err(TrySendError::Disconnected(_)) => Err(ErrorCode::Unavailable),
        }
    }

    /// The latest snapshot and its revision.
    pub fn snapshot(&self) -> (u64, Snapshot) {
        let shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (shared.revision, shared.snapshot.clone())
    }

    /// The newest performance sample and its revision (D567), once the app
    /// has published one.
    pub fn perf(&self) -> Option<(u64, PerfSample)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .perf
    }

    /// Counts a connection as wanting the show's lists and live numbers
    /// until the returned [`Watch`] is dropped.
    pub fn watch_show(&self) -> Watch {
        self.watchers.show.fetch_add(1, Ordering::SeqCst);
        Watch {
            watchers: Arc::clone(&self.watchers),
            preview: false,
        }
    }

    /// Counts a connection as wanting the preview until the returned
    /// [`Watch`] is dropped.
    pub fn watch_preview(&self) -> Watch {
        self.watchers.preview.fetch_add(1, Ordering::SeqCst);
        Watch {
            watchers: Arc::clone(&self.watchers),
            preview: true,
        }
    }

    /// The show's lists and their revision (0 until the app publishes).
    pub fn show(&self) -> (u64, Arc<ShowLists>) {
        let shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (shared.show.0, Arc::clone(&shared.show.1))
    }

    /// The revisions at which the cue list and the favourite slots last
    /// changed (L-16).
    pub fn show_sections(&self) -> ShowSections {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .show_sections
    }

    /// The live numbers and their revision (0 until the app publishes).
    pub fn live(&self) -> (u64, LiveState) {
        let shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        shared.live.clone()
    }

    /// The newest preview frame, once there is one.
    pub fn preview(&self) -> Option<(u64, [u32; 2], Arc<String>)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .preview
            .clone()
    }

    /// Asks the app for the pictures of these scenes (D767); those already
    /// made or already asked for are not asked again.
    pub fn want_thumbs(&self, indices: &[u32]) {
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let thumbs = &mut shared.thumbs;
        for &index in indices {
            if thumbs.ready.contains_key(&index) || thumbs.wanted.contains(&index) {
                continue;
            }
            if thumbs.wanted.len() >= MAX_WANTED_THUMBS {
                thumbs.wanted.pop_front();
            }
            thumbs.wanted.push_back(index);
        }
    }

    /// Scene `index`'s picture: `None` until the app has made it, then the
    /// JPEG, or `Some(None)` for a scene with none that reads.
    pub fn thumb(&self, index: u32) -> Option<Option<Arc<String>>> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .thumbs
            .ready
            .get(&index)
            .cloned()
    }
}

impl AppEnd {
    /// The next waiting command, if any. Never blocks. A command whose
    /// adapter already gave up on it (and told its client `Busy`) is
    /// dropped here, never returned (D460). The one returned is the app's:
    /// it must answer it, or drop it, in the same pass, since its adapter
    /// now waits for that answer.
    pub fn next(&self) -> Option<Incoming> {
        while let Ok(incoming) = self.commands.try_recv() {
            let taken = incoming
                .claim
                .compare_exchange(WAITING, TAKEN, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok();
            if taken {
                return Some(incoming);
            }
            log::info!(
                "remote: skipped {} ({}): its client was already told Strobe was busy",
                incoming.order.name(),
                incoming.request_id
            );
        }
        None
    }

    /// A handle on the held pads that outlives this end (D856).
    pub fn pad_holds(&self) -> PadHolds {
        PadHolds(Arc::clone(&self.holds))
    }

    /// The pads whose last phone let go since the last call (D852): the app
    /// releases each, every frame, ahead of the commands. Never refused for
    /// a full queue.
    pub fn take_pad_releases(&self) -> Vec<u32> {
        let mut holds = self.holds.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut holds.releases).into_iter().collect()
    }

    /// Publishes the app's state; the revision goes up only if it changed.
    /// Returns whether it did.
    pub fn publish(&self, snapshot: &Snapshot) -> bool {
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.snapshot == *snapshot {
            return false;
        }
        shared.snapshot.clone_from(snapshot);
        shared.revision += 1;
        true
    }

    /// Publishes a performance sample (D567), replacing the one before: a
    /// connection that has not sent the last one yet sends this one instead.
    /// Floats that are not finite are stored as 0 ([`PerfSample::sanitized`]).
    pub fn publish_perf(&self, sample: PerfSample) {
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let revision = shared.perf.map_or(1, |(revision, _)| revision + 1);
        shared.perf = Some((revision, sample.sanitized()));
    }

    /// Whether any connection wants the show's lists and live numbers.
    pub fn show_wanted(&self) -> bool {
        self.watchers.show.load(Ordering::SeqCst) > 0
    }

    /// Whether any connection wants the preview.
    pub fn preview_wanted(&self) -> bool {
        self.watchers.preview.load(Ordering::SeqCst) > 0
    }

    /// The revisions at which the cue list and the favourite slots last
    /// changed (L-16), for refusing an act from a page that has not seen
    /// the change.
    pub fn show_sections(&self) -> ShowSections {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .show_sections
    }

    /// Publishes the show's lists, bounded; the revision moves only if they
    /// changed. Returns whether they did.
    pub fn publish_show(&self, lists: ShowLists) -> bool {
        let lists = lists.bounded();
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if *shared.show.1 == lists {
            return false;
        }
        let revision = shared.show.0 + 1;
        if shared.show.1.cues != lists.cues || shared.show.1.playlist != lists.playlist {
            shared.show_sections.cues = revision;
        }
        if shared.show.1.favs != lists.favs {
            shared.show_sections.favs = revision;
        }
        if shared.show.1.scenes != lists.scenes {
            // Indices now name other scenes: every picture is stale.
            let generation = shared.thumbs.generation + 1;
            shared.thumbs = Thumbs {
                generation,
                ..Thumbs::default()
            };
        }
        shared.show = (revision, Arc::new(lists));
        true
    }

    /// The scene pictures connections asked for since the last call, with
    /// the generation they belong to (D767). Empty, and allocating nothing,
    /// when nobody asked.
    pub fn thumbs_wanted(&self) -> (u64, Vec<u32>) {
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let thumbs = &mut shared.thumbs;
        (thumbs.generation, thumbs.wanted.drain(..).collect())
    }

    /// A handle a worker thread can publish scene pictures through.
    pub fn thumb_sink(&self) -> ThumbSink {
        ThumbSink {
            state: Arc::clone(&self.state),
        }
    }

    /// Publishes the live numbers, sanitized; the revision moves only if
    /// they changed. Returns whether they did.
    pub fn publish_live(&self, live: LiveState) -> bool {
        let live = live.sanitized();
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.live.1 == live {
            return false;
        }
        let revision = shared.live.0 + 1;
        shared.live = (revision, live);
        true
    }

    /// A handle a worker thread can publish preview frames through.
    pub fn preview_sink(&self) -> PreviewSink {
        PreviewSink {
            state: Arc::clone(&self.state),
        }
    }
}

/// Where an encoding thread puts preview frames (D765), without holding the
/// app's end.
#[derive(Clone, Debug)]
pub struct PreviewSink {
    state: Arc<Mutex<Shared>>,
}

/// Where a decoding thread puts scene pictures (D767).
#[derive(Clone, Debug)]
pub struct ThumbSink {
    state: Arc<Mutex<Shared>>,
}

impl ThumbSink {
    /// Whether `other` publishes into the same bridge: a worker holding a
    /// sink from a listener that has since stopped publishes nowhere
    /// anyone reads (D856).
    pub fn same_bridge(&self, other: &ThumbSink) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    /// Stores scene `index`'s picture (`None`: it has none that reads) made
    /// for `generation`; one made for a list that has since changed is
    /// dropped.
    pub fn publish(&self, generation: u64, index: u32, jpeg: Option<String>) {
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let thumbs = &mut shared.thumbs;
        if thumbs.generation != generation {
            return;
        }
        if thumbs.ready.len() >= MAX_READY_THUMBS {
            thumbs.ready.clear();
        }
        thumbs.ready.insert(index, jpeg.map(Arc::new));
    }
}

impl PreviewSink {
    /// Replaces the preview frame with `jpeg` (base64) of `size`.
    pub fn publish(&self, size: [u32; 2], jpeg: String) {
        let mut shared = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let revision = shared.preview.as_ref().map_or(1, |(r, _, _)| r + 1);
        shared.preview = Some((revision, size, Arc::new(jpeg)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    #[test]
    fn a_thumbnail_is_asked_once_made_once_and_forgotten_when_the_scenes_change() -> Result<()> {
        use crate::show::SceneItem;
        let (remote, app) = bridge(4);
        let lists = |names: &[&str]| ShowLists {
            scenes: names.iter().map(|n| SceneItem::named(n)).collect(),
            ..ShowLists::default()
        };
        app.publish_show(lists(&["a", "b"]));
        remote.want_thumbs(&[0, 1, 0]);
        remote.want_thumbs(&[1]);
        let (generation, wanted) = app.thumbs_wanted();
        assert_eq!(wanted, vec![0, 1], "each asked once");
        assert!(app.thumbs_wanted().1.is_empty(), "drained");
        let sink = app.thumb_sink();
        sink.publish(generation, 0, Some("/9j/".to_string()));
        sink.publish(generation, 1, None);
        assert_eq!(
            remote.thumb(0).flatten().as_deref().map(String::as_str),
            Some("/9j/"),
            "made"
        );
        assert_eq!(remote.thumb(1), Some(None), "known to have none");
        remote.want_thumbs(&[0]);
        assert!(
            app.thumbs_wanted().1.is_empty(),
            "a made picture is not asked again"
        );
        app.publish_show(lists(&["b", "a"]));
        assert_eq!(remote.thumb(0), None, "a new list forgets the pictures");
        sink.publish(generation, 0, Some("old".to_string()));
        assert_eq!(
            remote.thumb(0),
            None,
            "a picture for the old list lands nowhere"
        );
        Ok(())
    }

    #[test]
    fn a_presets_change_moves_neither_the_cue_nor_the_favourite_revision() -> Result<()> {
        use crate::show::Cue;
        let (remote, app) = bridge(4);
        let cue = |scene: &str| Cue {
            section: None,
            scene: scene.to_string(),
            length_ms: None,
        };
        let base = ShowLists {
            cues: vec![cue("a"), cue("a")],
            favs: vec![Some("a".to_string())],
            ..ShowLists::default()
        };
        assert!(app.publish_show(base.clone()), "first");
        let first = remote.show_sections();
        let with_presets = ShowLists {
            presets: vec!["warm".to_string()],
            ..base.clone()
        };
        assert!(app.publish_show(with_presets.clone()), "presets changed");
        assert_eq!(remote.show().0, 2, "the revision moved");
        assert_eq!(remote.show_sections(), first, "the cues and favs did not");
        let fewer = ShowLists {
            cues: vec![cue("a")],
            ..with_presets
        };
        assert!(app.publish_show(fewer), "a cue was removed");
        let after = remote.show_sections();
        assert_eq!(after.cues, 3, "the cue list moved at revision 3");
        assert_eq!(after.favs, first.favs, "the favs did not");
        Ok(())
    }

    #[test]
    fn a_release_is_not_lost_when_the_command_queue_is_full() -> Result<()> {
        let (remote, app) = bridge(1);
        remote.hold_pad(3);
        let _held = remote
            .submit("fill", RemoteCommand::ToggleBlackout)
            .map_err(|code| anyhow::anyhow!("{code:?}"))?;
        assert!(
            remote
                .submit("more", RemoteCommand::ToggleBlackout)
                .is_err(),
            "the queue is full"
        );
        assert!(remote.let_go_pad(3), "the last holder lets go");
        assert_eq!(app.take_pad_releases(), vec![3], "the app still hears it");
        assert!(app.take_pad_releases().is_empty(), "once");
        Ok(())
    }

    #[test]
    fn one_of_two_holders_dropping_keeps_the_pad_held() -> Result<()> {
        let (remote, app) = bridge(4);
        remote.hold_pad(7);
        remote.hold_pad(7);
        assert!(!remote.let_go_pad(7), "one letting go is not the last");
        assert!(app.take_pad_releases().is_empty(), "nothing released");
        remote.hold_pad(7);
        assert!(!remote.let_go_pad(7), "still one holder");
        assert!(remote.let_go_pad(7), "the last lets go");
        assert_eq!(app.take_pad_releases(), vec![7], "now released");
        remote.let_go_pad(7);
        assert!(
            app.take_pad_releases().is_empty(),
            "a stray release is nothing"
        );
        Ok(())
    }

    #[test]
    fn draining_the_holds_returns_every_pad_still_held_or_waiting() -> Result<()> {
        let (remote, app) = bridge(4);
        remote.hold_pad(1);
        remote.hold_pad(2);
        remote.hold_pad(2);
        remote.hold_pad(5);
        remote.let_go_pad(5);
        assert!(remote.pad_held(2), "two phones hold it");
        assert!(!remote.pad_held(5), "released, waiting for the app");
        let holds = app.pad_holds();
        assert_eq!(holds.drain(), vec![1, 2, 5], "held and waiting alike");
        assert!(holds.drain().is_empty(), "once");
        assert!(!remote.pad_held(2), "forgotten");
        Ok(())
    }

    #[test]
    fn a_hold_cancels_a_release_waiting_for_the_app() -> Result<()> {
        let (remote, app) = bridge(4);
        remote.hold_pad(1);
        remote.let_go_pad(1);
        remote.hold_pad(1);
        assert!(app.take_pad_releases().is_empty(), "held again");
        Ok(())
    }

    #[test]
    fn a_command_goes_to_the_app_and_its_answer_comes_back() -> Result<()> {
        let (remote, app) = bridge(4);
        let pending = remote
            .submit("phone-1", RemoteCommand::ToggleBlackout)
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let Some(incoming) = app.next() else {
            anyhow::bail!("the app saw nothing");
        };
        assert_eq!(
            incoming.order,
            Order::Command(RemoteCommand::ToggleBlackout),
            "the command"
        );
        assert_eq!(incoming.request_id, "phone-1", "and its id");
        incoming.answer(Answer::Rejected("needs a playlist".into()));
        assert_eq!(
            pending.wait(Duration::from_millis(100)),
            Ok(Answer::Rejected("needs a playlist".into())),
            "the answer reaches the adapter"
        );
        assert!(app.next().is_none(), "nothing else is waiting");
        Ok(())
    }

    #[test]
    fn a_full_queue_is_busy_at_once_and_a_bad_id_is_refused() {
        let (remote, _app) = bridge(2);
        assert!(remote.submit("a", RemoteCommand::TapTempo).is_ok(), "one");
        assert!(remote.submit("b", RemoteCommand::TapTempo).is_ok(), "two");
        assert_eq!(
            remote.submit("c", RemoteCommand::TapTempo).err(),
            Some(ErrorCode::Busy),
            "the third waits for nobody: busy"
        );
        assert_eq!(
            remote.submit("has space", RemoteCommand::TapTempo).err(),
            Some(ErrorCode::InvalidRequest),
            "an id the protocol forbids"
        );
    }

    #[test]
    fn a_gone_app_is_unavailable_not_a_hang() -> Result<()> {
        let (remote, app) = bridge(2);
        let pending = remote
            .submit("a", RemoteCommand::NextScene)
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        drop(app);
        assert_eq!(
            pending.wait(Duration::from_secs(5)),
            Err(ErrorCode::Unavailable),
            "the pending reply says so at once"
        );
        assert_eq!(
            remote.submit("b", RemoteCommand::NextScene).err(),
            Some(ErrorCode::Unavailable),
            "and so does the next submit"
        );
        Ok(())
    }

    #[test]
    fn an_unanswered_command_times_out_as_busy() -> Result<()> {
        let (remote, app) = bridge(1);
        let pending = remote
            .submit("a", RemoteCommand::NextScene)
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        assert_eq!(
            pending.wait(Duration::from_millis(20)),
            Err(ErrorCode::Busy),
            "the adapter stops waiting"
        );
        assert!(
            app.next().is_none(),
            "and a command its client was told is busy is never run (D460)"
        );
        Ok(())
    }

    #[test]
    fn a_command_the_app_took_is_answered_truly_even_past_the_timeout() -> Result<()> {
        // The app takes the command just as the adapter's time runs out: it
        // is running it, so "busy" would be a lie the phone acts on.
        let (remote, app) = bridge(1);
        let pending = remote
            .submit("a", RemoteCommand::NextScene)
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let Some(incoming) = app.next() else {
            anyhow::bail!("the app saw nothing");
        };
        let answering = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            incoming.answer(Answer::Accepted);
        });
        assert_eq!(
            pending.wait(Duration::from_millis(10)),
            Ok(Answer::Accepted),
            "the adapter waits for the answer of a command being run"
        );
        answering
            .join()
            .map_err(|_| anyhow::anyhow!("the answering thread panicked"))?;
        Ok(())
    }

    #[test]
    fn only_the_newest_perf_sample_is_kept() -> Result<()> {
        let (remote, app) = bridge(1);
        assert!(remote.perf().is_none(), "nothing published");
        for frames in [58, 59, 60] {
            app.publish_perf(PerfSample {
                frames,
                fps: f32::NAN,
                ..PerfSample::default()
            });
        }
        let (revision, sample) = remote.perf().context("a sample")?;
        assert_eq!(revision, 3, "every publish moves the revision");
        assert_eq!(sample.frames, 60, "and only the last is kept");
        assert_eq!(sample.fps, 0.0, "made finite on the way in");
        assert_eq!(remote.snapshot().0, 0, "the show state is untouched");
        Ok(())
    }

    #[test]
    fn the_revision_moves_only_when_the_state_does() {
        let (remote, app) = bridge(1);
        assert_eq!(remote.snapshot().0, 0, "nothing published");
        let mut state = Snapshot {
            current: Some("Aurora".into()),
            blackout: true,
            ..Snapshot::default()
        };
        assert!(app.publish(&state), "new state");
        assert!(!app.publish(&state), "the same again is not news");
        state.blackout = false;
        assert!(app.publish(&state), "a change is");
        let (revision, seen) = remote.snapshot();
        assert_eq!(
            (revision, seen),
            (2, state.clone()),
            "two revisions, the latest state"
        );
        assert!(
            matches!(
                state.to_message(2),
                ServerMessage::State {
                    revision: 2,
                    blackout: false,
                    ..
                }
            ),
            "and it is the protocol's message"
        );
    }
}
