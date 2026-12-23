// ============================================================================
// Module:       strobe_app::output
// Description:  Sharing the finished picture: the list of Spout and NDI
//               senders the operator keeps, the GPU stage per source that
//               sizes, blacks out and packs the picture for them, and the
//               lines Settings shows for each sender.
//
// Dependencies: strobe-output (the senders, Output and its policy),
//               strobe-gfx (the share stage, the texture);
//               crate::{prefs, senders, worker}; log
// ============================================================================

//! Sharing the picture (D570, D571, D573, D1075 to D1079; backlog M-06).
//!
//! Strobe draws one finished picture a frame, after the output post stage and
//! at the picture's size rather than a window's. This module hands that
//! picture, and the clean one before the post stage, to the senders in the
//! operator's list ([`crate::senders`]), the way the VJ tools people already
//! use do it (research in `docs/research/m06-ndi-spout.md`):
//!
//! - **What a sender carries** is its source: the show's final picture
//!   (after the post stage's master, colour and mirrors, black while the show
//!   is blacked out) or the clean picture (before the post stage, never
//!   blacked out by the blackout, black only while nothing plays).
//! - **Its size** is the picture's own, or one fixed size chosen in Settings
//!   (`--share-size`) for every sender.
//! - **One stage per source, not per sender.** Each source has one
//!   [`ShareStage`]: one scaled draw, one UYVY pack and one fenced readback
//!   a frame however many senders take it. Two NDI senders of the full
//!   output read the GPU once; an NDI and a Spout sender of the clean
//!   picture share the one scaled texture. The most the list can ever cost
//!   is two draws, two packs and two readbacks a frame; [`plan`] decides
//!   them and is tested by counting.
//! - **Spout** takes the texture itself, on the render thread with the
//!   context current: nothing is read back (D571). The Spout library copies
//!   the texture into each sender's own shared surface, which is a GPU copy
//!   per Spout sender and is not Strobe's to share.
//! - **NDI** takes UYVY packed on the GPU and read back through the ring
//!   (`strobe_gfx::share`), submitted asynchronously. While a sender reports
//!   no receiver, it asks for nothing: no pack, no readback. Its frame-rate
//!   cap is its own, and a frame read back for two senders goes to each one
//!   that was due when the read began (the stage's tag, D1076).
//!
//! A sender that fails is said once, with its name, and dropped, and frames
//! go nowhere for it while it is down: no other sender and never the show
//! is touched (D1078). Each frame, the senders that are on and down are
//! opened again on a backoff of one second doubling to thirty (D570, backlog
//! M-09). Only the change of state is said: the failure once, "back" once,
//! and a try that fails again is silent.
//!
//! Spout is opened on the render thread, where it needs the context current.
//! An NDI sender is opened, and closed, on the senders' thread ([`Door`]):
//! how long the runtime and the network take is not a frame's to wait for.
//! Its row says "Opening" until it arrives, and one that is no longer asked
//! for when it does is closed there too (D1214, backlog M-14).
//!
//! The GPU side ([`GpuShare`]: the stages and the Spout senders, both bound
//! to the GL context) lives in the app's context stack and goes with it; a
//! rebuilt context gets a fresh one, and [`Sharing::context_changed`] makes
//! the Spout senders open again on it.

use crate::prefs::SharingPref;
use crate::senders::{SenderKind, SenderLine, SenderPref, SenderSource};
use crate::worker::{Handle, Worker};
use std::sync::Arc;
use std::time::{Duration, Instant};
use strobe_audio::capture::{AudioTap, MAX_CHANNELS, MAX_CHUNK_FRAMES};
use strobe_gfx::caps::Caps;
use strobe_gfx::gl::{Gl, Texture};
use strobe_gfx::share::{ShareStage, Want};
use strobe_output::{
    AudioChunk, Backoff, Layout, NdiOptions, NdiSender, Output, Pixels, Problem, SharedTexture,
    Sink, SpoutSender, Status, deinterleave, timecode,
};

/// How often NDI's receiver count is asked, and the status lines redrawn.
const POLL: Duration = Duration::from_millis(500);

/// A Spout sender and the number of the sender in the list it belongs to.
/// Its output is `None` while it has never opened.
struct SpoutHeld {
    id: u32,
    output: Option<Output>,
}

/// The share pieces that belong to one GL context: a stage for each source,
/// and the Spout senders, whose interop is tied to the context they were
/// made on.
#[derive(Default)]
pub(crate) struct GpuShare {
    /// Indexed by [`SenderSource::index`]; built when a sender first wants
    /// that source.
    stages: [Option<ShareStage>; 2],
    /// A stage would not build; said once, then Spout goes direct.
    stage_failed: bool,
    /// Black for Spout when no stage can draw it, made before a stage is.
    dark: Option<Texture>,
    /// It was made or refused: a driver that refuses it is asked once, and it
    /// is said once.
    dark_tried: bool,
    spouts: Vec<SpoutHeld>,
}

impl GpuShare {
    /// Lets go of everything after the context was lost: the stages' GL
    /// objects are skipped by their owners on a lost context, and the Spout
    /// senders are leaked rather than released, because releasing them calls
    /// into a context that no longer exists.
    pub(crate) fn abandon(self) {
        let Self { stages, spouts, .. } = self;
        drop(stages);
        for held in spouts {
            if let Some(output) = held.output {
                std::mem::forget(output);
            }
        }
    }
}

/// The size of the black sent when the stage cannot make one.
const DARK_SIZE: [u32; 2] = [64, 36];

/// Black at [`DARK_SIZE`] as UYVY: a constant, so nothing can keep a dark show
/// from sending it (D1180).
static DARK_UYVY: [u8; (DARK_SIZE[0] * DARK_SIZE[1] * 2) as usize] = {
    let mut data = [16; (DARK_SIZE[0] * DARK_SIZE[1] * 2) as usize];
    let mut at = 0;
    while at < data.len() {
        data[at] = 128;
        at += 2;
    }
    data
};

/// The same for Spout, which shares a texture.
fn dark_texture(gl: &Gl) -> Result<Texture, String> {
    let black = [0, 0, 0, 255].repeat((DARK_SIZE[0] * DARK_SIZE[1]) as usize);
    gl.texture_2d(
        DARK_SIZE[0] as i32,
        DARK_SIZE[1] as i32,
        strobe_gfx::gl::Format::Rgba8,
        strobe_gfx::gl::Sampling::LINEAR_CLAMP,
        Some(&black),
    )
}

/// This frame's pictures, as [`Sharing::frame`] takes them.
#[derive(Clone, Copy)]
pub(crate) struct Pictures<'a> {
    /// The show's picture: after the post stage.
    pub(crate) show: &'a Texture,
    /// The clean picture: before the post stage (D574).
    pub(crate) clean: &'a Texture,
    /// The show is blacked out: the show's picture goes out black.
    pub(crate) black: bool,
    /// Nothing is playing: the clean picture goes out black too, so a
    /// receiver that connects before a scene is chosen shows black, not
    /// nothing.
    pub(crate) clean_black: bool,
}

/// What a sender was opened for, compared without allocating per frame.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ask {
    kind: SenderKind,
    source: SenderSource,
    name: String,
    groups: String,
    fps: u32,
    /// NDI: carries the sound (D1100). Not part of which stream it is.
    sound: bool,
}

impl Ask {
    fn of(sender: &SenderPref) -> Self {
        Self {
            kind: sender.kind,
            source: sender.source,
            name: sender.name.clone(),
            groups: sender.ndi_groups.clone(),
            fps: sender.ndi_fps,
            sound: sender.sound,
        }
    }

    /// Whether `sender` still asks for this, without building another.
    fn is(&self, sender: &SenderPref) -> bool {
        self.kind == sender.kind
            && self.source == sender.source
            && self.name == sender.name
            && self.groups == sender.ndi_groups
            && self.fps == sender.ndi_fps
            && self.sound == sender.sound
    }

    /// Whether `sender` is still the same stream to a receiver: the same
    /// protocol, name and groups. A change of picture or frame-rate cap is
    /// not one: both are decided on our side of the sender (the plan and the
    /// tag) and are applied to the running sender (D1075), so a receiver does
    /// not drop out of the show.
    fn same_stream(&self, sender: &SenderPref) -> bool {
        self.kind == sender.kind && self.name == sender.name && self.groups == sender.ndi_groups
    }

    /// The least time between two NDI frames, from the cap. No cap sends at
    /// the 60 fps the sender advertises (M-12), not at the display's rate: a
    /// 144 Hz output would otherwise send 144 frames a second under a 60 fps
    /// label.
    fn interval(&self) -> Duration {
        let paced = if self.fps == 0 { 60 } else { self.fps };
        Duration::from_secs_f64(1.0 / f64::from(paced))
    }
}

/// One sender that is on: what it was opened for and how it is doing. Its
/// NDI output is here; a Spout one is in [`GpuShare`].
struct Slot {
    id: u32,
    ask: Ask,
    /// NDI only.
    ndi: Option<Output>,
    /// Refused before it opened (another sender of the protocol has its
    /// name): not a failure to retry.
    refused: bool,
    /// Whether its output is sending, as of this frame.
    live: bool,
    /// NDI: its sender is being opened off the frame, and is not here yet
    /// (D1214).
    opening: bool,
    /// The open under way is a try at bringing a failed sender back.
    retry: bool,
    backoff: Backoff,
    /// What went wrong with it, said once; empty while all is well.
    note: String,
    /// NDI: when its next frame is due, for the cap.
    next_pack: Option<Instant>,
    receivers: Option<u32>,
    /// NDI frames sent since `counted_from`, for the measured rate.
    counted: u32,
    counted_from: Option<Instant>,
    fps: f32,
    /// Spout: the size last shared, for the status line.
    size: Option<[u32; 2]>,
}

impl Slot {
    fn new(id: u32, ask: Ask) -> Self {
        Self {
            id,
            ask,
            ndi: None,
            refused: false,
            live: false,
            opening: false,
            retry: false,
            backoff: Backoff::new(),
            note: String::new(),
            next_pack: None,
            receivers: None,
            counted: 0,
            counted_from: None,
            fps: 0.0,
            size: None,
        }
    }
}

/// Applies a changed picture or frame-rate cap to a sender that keeps
/// running: nothing is closed or opened, so no receiver drops out.
fn retune(slot: &mut Slot, sender: &SenderPref) {
    if slot.ask.is(sender) {
        return;
    }
    if slot.ask.source != sender.source {
        slot.ask.source = sender.source;
        slot.size = None;
    }
    // The sound is switched in place too: the stream stays, and a receiver
    // hears it start or stop (D1100).
    slot.ask.sound = sender.sound;
    if slot.ask.fps != sender.ndi_fps {
        slot.ask.fps = sender.ndi_fps;
        slot.next_pack = None;
        slot.counted = 0;
        slot.counted_from = None;
        if let Some(output) = slot.ndi.as_mut() {
            output.set_rate(sender.ndi_fps);
        }
    }
}

/// A sender's bit in a [`SourcePlan::tag`]; none for a number out of range.
fn bit(id: u32) -> u32 {
    1_u32.checked_shl(id).unwrap_or(0)
}

/// What one source's stage is asked for this frame, from [`plan`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SourcePlan {
    /// A Spout sender takes the texture.
    texture: bool,
    /// An NDI sender is due a frame: one pack and one readback.
    pixels: bool,
    /// The NDI senders (by bit of their number) that are due this frame.
    tag: u32,
}

/// Decides this frame's work, one [`SourcePlan`] a source: a texture when
/// any live Spout sender carries it, and one pack and read when any live NDI
/// sender with a receiver is due. Moves each due sender's deadline on.
fn plan(slots: &mut [Slot], now: Instant) -> [SourcePlan; 2] {
    let mut plans = [SourcePlan::default(); 2];
    for slot in slots.iter_mut().filter(|slot| slot.live) {
        let Some(plan) = plans.get_mut(slot.ask.source.index()) else {
            continue;
        };
        match slot.ask.kind {
            SenderKind::Spout => plan.texture = true,
            SenderKind::Ndi => {
                let interval = Some(slot.ask.interval());
                if slot.receivers != Some(0) && pack_due(interval, slot.next_pack, now) {
                    slot.next_pack = pack_next(interval, slot.next_pack, now);
                    plan.pixels = true;
                    plan.tag |= bit(slot.id);
                }
            }
        }
    }
    plans
}

/// Hands a source's shared texture to each live Spout sender that carries
/// it. A sender that fails is taken down by its [`Output`] and no other is
/// touched.
fn deliver_texture(
    slots: &mut [Slot],
    spouts: &mut [SpoutHeld],
    source: SenderSource,
    texture: SharedTexture,
) {
    for slot in slots
        .iter_mut()
        .filter(|slot| slot.live && slot.ask.kind == SenderKind::Spout && slot.ask.source == source)
    {
        let Some(output) = spouts
            .iter_mut()
            .find(|held| held.id == slot.id)
            .and_then(|held| held.output.as_mut())
        else {
            continue;
        };
        output.show_texture(texture);
        slot.size = Some([texture.width, texture.height]);
    }
}

/// Hands a read-back frame to each live NDI sender of `source` that was due
/// when the read began (`tag`). A sender that fails is taken down by its
/// [`Output`] and no other is touched.
fn deliver_pixels(slots: &mut [Slot], source: SenderSource, tag: u32, frame: Pixels<'_>) {
    // The same frame goes to each; its stamp says when it was drawn.
    for slot in slots.iter_mut().filter(|slot| {
        slot.live
            && slot.ask.kind == SenderKind::Ndi
            && slot.ask.source == source
            && tag & bit(slot.id) != 0
    }) {
        let Some(ndi) = slot.ndi.as_mut() else {
            continue;
        };
        if ndi.show(frame) == strobe_output::Outcome::Sent {
            slot.counted += 1;
        }
    }
}

/// A sender that goes nowhere: takes every frame, has no receiver.
struct Idle;

impl Sink for Idle {
    fn send(&mut self, _pixels: Pixels<'_>) -> Result<(), Problem> {
        Ok(())
    }

    fn send_texture(&mut self, _texture: SharedTexture) -> Result<(), Problem> {
        Ok(())
    }

    fn receivers(&self) -> Option<u32> {
        Some(0)
    }
}

/// What the app hears, for the senders that carry the sound (D1100).
#[derive(Clone, Copy)]
pub enum Hearing<'a> {
    /// A capture is running; its tap hands over what the device delivers.
    Tap(&'a AudioTap),
    /// There is no sound to send, and why, in words for Settings: synthetic
    /// audio makes none, and an input that is still opening has none yet.
    Silent(&'static str),
}

/// The most chunks sent in one frame: a frame that finds more waiting (a
/// stall, a long hitch) sends this many and leaves the rest queued, so the
/// frame never spends long on sound. The queue holds seconds (`strobe_audio`'s
/// tap), and a frame normally finds one or two.
const CHUNKS_A_FRAME: usize = 24;

/// How a sender opens: the real runtimes in the app, a fake in a test.
type Opener<'a> = &'a mut dyn FnMut(&Ask) -> Result<Box<dyn Sink>, Problem>;

/// Opens `ask` on its runtime.
fn open_real(ask: &Ask) -> Result<Box<dyn Sink>, Problem> {
    match ask.kind {
        SenderKind::Spout => SpoutSender::open(&ask.name).map(|s| Box::new(s) as Box<dyn Sink>),
        SenderKind::Ndi => NdiSender::open(&NdiOptions {
            name: ask.name.clone(),
            groups: ask.groups.clone(),
            fps: ask.fps,
        })
        .map(|s| Box::new(s) as Box<dyn Sink>),
    }
}

/// How an NDI sender is opened off the frame: the runtime in the app, a fake
/// in a test.
type NdiOpen = Arc<dyn Fn(&Ask) -> Result<Box<dyn Sink>, Problem> + Send + Sync>;

/// Opens `ask` on the NDI runtime.
fn open_ndi(ask: &Ask) -> Result<Box<dyn Sink>, Problem> {
    NdiSender::open(&NdiOptions {
        name: ask.name.clone(),
        groups: ask.groups.clone(),
        fps: ask.fps,
    })
    .map(|s| Box::new(s) as Box<dyn Sink>)
}

/// An NDI sender that was opened off the frame, or why it was not.
struct Opened {
    ask: Ask,
    result: Result<Box<dyn Sink>, Problem>,
}

/// What the senders' thread hands back: an [`Opened`], or nothing for a
/// sender it closed.
type DoorWork = Option<Opened>;

/// Whether two asks are one stream to a receiver, as [`Ask::same_stream`].
fn one_stream(a: &Ask, b: &Ask) -> bool {
    a.kind == b.kind && a.name == b.name && a.groups == b.groups
}

/// An NDI sender whose closing is left to the senders' thread: letting go
/// of it, on purpose or after a failure, costs the frame a channel send,
/// whatever the runtime does to say goodbye (D1214).
struct Parted {
    sink: Option<Box<dyn Sink>>,
    closer: Handle<DoorWork>,
}

impl Parted {
    fn part(&mut self) {
        if let Some(sink) = self.sink.take() {
            self.closer.submit(move || {
                drop(sink);
                None
            });
        }
    }
}

impl Sink for Parted {
    fn send(&mut self, pixels: Pixels<'_>) -> Result<(), Problem> {
        match self.sink.as_mut() {
            Some(sink) => sink.send(pixels),
            None => Err(Problem::new("the sender is closed")),
        }
    }

    fn send_texture(&mut self, texture: SharedTexture) -> Result<(), Problem> {
        match self.sink.as_mut() {
            Some(sink) => sink.send_texture(texture),
            None => Err(Problem::new("the sender is closed")),
        }
    }

    fn receivers(&self) -> Option<u32> {
        self.sink.as_ref().and_then(|sink| sink.receivers())
    }

    fn set_rate(&mut self, fps: u32) {
        if let Some(sink) = self.sink.as_mut() {
            sink.set_rate(fps);
        }
    }

    fn send_audio(&mut self, chunk: AudioChunk<'_>) -> Result<(), Problem> {
        match self.sink.as_mut() {
            Some(sink) => sink.send_audio(chunk),
            None => Err(Problem::new("the sender is closed")),
        }
    }

    fn close(&mut self) {
        self.part();
    }
}

impl Drop for Parted {
    fn drop(&mut self) {
        self.part();
    }
}

/// Where NDI senders are opened and closed: one thread, in the order asked,
/// so a sender closed and one opened under its name do not meet (D1214).
struct Door {
    open: NdiOpen,
    /// Started when the first sender is asked for.
    worker: Option<Worker<DoorWork>>,
    /// The opens under way.
    asked: Vec<Ask>,
}

impl Door {
    fn new(open: NdiOpen) -> Self {
        Self {
            open,
            worker: None,
            asked: Vec::new(),
        }
    }

    /// Asks for `ask`'s sender, unless one of that stream is already being
    /// opened: a sender switched off and on again while it opens takes the
    /// one on its way, and no second one is opened to fight it for the name.
    fn ask(&mut self, ask: &Ask) {
        if self
            .asked
            .iter()
            .any(|under_way| one_stream(under_way, ask))
        {
            return;
        }
        self.asked.push(ask.clone());
        let worker = self
            .worker
            .get_or_insert_with(|| Worker::new("ndi-senders"));
        let (open, closer, ask) = (Arc::clone(&self.open), worker.handle(), ask.clone());
        worker.submit(move || {
            let result = open(&ask).map(|sink| {
                Box::new(Parted {
                    sink: Some(sink),
                    closer,
                }) as Box<dyn Sink>
            });
            Some(Opened { ask, result })
        });
    }

    /// A sender that has been opened (or refused), oldest first. Never
    /// waits.
    fn take(&mut self) -> Option<Opened> {
        let worker = self.worker.as_ref()?;
        loop {
            // `None` is a sender closed: nothing to hand on.
            let Some(opened) = worker.poll()? else {
                continue;
            };
            if let Some(at) = self
                .asked
                .iter()
                .position(|under_way| one_stream(under_way, &opened.ask))
            {
                self.asked.swap_remove(at);
            }
            return Some(opened);
        }
    }

    /// Waits, for `limit` at most, until every sender asked for is open and
    /// every one let go of is closed. Returns whether they all are.
    fn settle_within(&self, limit: Duration) -> bool {
        self.worker
            .as_ref()
            .is_none_or(|worker| worker.handle().settle_within(limit))
    }
}

/// The senders' state that outlives a context, and what Settings shows.
pub(crate) struct Sharing {
    /// The senders that are on, in the list's order.
    slots: Vec<Slot>,
    /// Where NDI senders are opened and closed off the frame; `None` opens
    /// them where they are asked for (a screenshot's run, and tests of the
    /// rest).
    door: Option<Door>,
    /// The context changed: the Spout senders are opened again.
    stale: bool,
    size: Option<[i32; 2]>,
    /// What was said of the stage building, for the NDI senders that cannot
    /// do without it.
    stage_note: String,
    /// What was said of a stage's size, for each source.
    size_notes: [String; 2],
    /// The shared size a stage last failed to make, so it is not tried again
    /// every frame; cleared when the size changes.
    failed_size: [Option<Option<[i32; 2]>>; 2],
    /// Whether some NDI sender of each source had a receiver last frame. When
    /// one does again, the reads left from before are forgotten.
    watched: [bool; 2],
    polled: Option<Instant>,
    /// What Settings shows for each sender that is on.
    lines: Vec<SenderLine>,
    /// Why a sender that carries the sound has none to send (synthetic
    /// audio, no input yet); `None` while it is heard (D1100).
    deaf: Option<&'static str>,
    /// The buffers sound passes through, made once when a sender first
    /// carries it: a chunk's interleaved samples, then the same planar.
    sound_in: Vec<f32>,
    sound_out: Vec<f32>,
    /// Frames of sound lost on the way to a sender since the run began, as
    /// last seen; a rise is said once in the log.
    sound_lost: u64,
    /// NDI pictures the GPU was too late with, as last said in the log, and
    /// when that was (D1209).
    late_said: (u64, Option<Instant>),
}

impl Drop for Sharing {
    /// Quitting: the NDI senders are let go of, and their thread is given a
    /// moment to close them, so a receiver is told and does not time out.
    /// A runtime that takes longer than that is left to the exit.
    fn drop(&mut self) {
        const GOODBYE: Duration = Duration::from_secs(2);
        self.slots.clear();
        if let Some(door) = self.door.as_mut() {
            while door.take().is_some() {}
            if !door.settle_within(GOODBYE) {
                log::info!("sharing: the NDI senders were still closing at exit");
            }
        }
    }
}

impl Sharing {
    /// A run with nothing shared yet.
    pub(crate) fn new() -> Self {
        Self::with_door(Some(Door::new(Arc::new(open_ndi))))
    }

    /// [`Self::new`], with NDI senders opened where they are asked for.
    #[cfg(test)]
    fn inline() -> Self {
        Self::with_door(None)
    }

    fn with_door(door: Option<Door>) -> Self {
        Self {
            slots: Vec::new(),
            door,
            stale: false,
            size: None,
            stage_note: String::new(),
            size_notes: [String::new(), String::new()],
            failed_size: [None, None],
            watched: [false; 2],
            polled: None,
            lines: Vec::new(),
            deaf: None,
            sound_in: Vec::new(),
            sound_out: Vec::new(),
            sound_lost: 0,
            late_said: (0, None),
        }
    }

    /// What Settings shows for each sender that is on: its note when
    /// something is wrong, else its status.
    pub(crate) fn lines(&self) -> &[SenderLine] {
        &self.lines
    }

    /// The context was rebuilt: the Spout senders went with the old one, so
    /// the next apply opens them again on the new.
    pub(crate) fn context_changed(&mut self) {
        self.stale = true;
        for slot in &mut self.slots {
            if slot.ask.kind == SenderKind::Spout {
                slot.backoff.recovered();
            }
        }
    }

    /// Applies `live`: opens a sender that was turned on or renamed, closes
    /// one turned off or removed, and does nothing (and allocates nothing)
    /// when none changed. Opening is where a missing runtime is reported.
    pub(crate) fn apply(&mut self, live: &SharingPref, gpu: &mut GpuShare) -> bool {
        self.apply_with(live, gpu, &mut open_real)
    }

    /// [`Self::apply`] for a run that must not publish anything: every
    /// sender opens as one that discards what it is given and says it has no
    /// receiver, so Settings shows the list as it would be (a screenshot's
    /// run, D1100) and nothing reaches the network or another program.
    pub(crate) fn apply_idle(&mut self, live: &SharingPref, gpu: &mut GpuShare) -> bool {
        // Nothing is opened for real, so nothing needs the senders' thread.
        self.door = None;
        self.apply_with(live, gpu, &mut |_ask: &Ask| {
            Ok(Box::new(Idle) as Box<dyn Sink>)
        })
    }

    /// [`Self::apply`] with the way a sender opens given.
    fn apply_with(&mut self, live: &SharingPref, gpu: &mut GpuShare, open: Opener<'_>) -> bool {
        let mut changed = false;
        let size = live.size.map(|[w, h]| {
            [
                i32::try_from(w).unwrap_or(i32::MAX),
                i32::try_from(h).unwrap_or(i32::MAX),
            ]
        });
        if size != self.size {
            self.size = size;
            // A new size is a new try: forget the old size's failure and its
            // note.
            for (failed, note) in self.failed_size.iter_mut().zip(&mut self.size_notes) {
                if failed.take().is_some() {
                    note.clear();
                }
            }
            changed = true;
        }
        if self.unchanged(live, gpu) {
            if changed {
                self.refresh();
            }
            return changed;
        }
        self.rebuild(live, gpu, open);
        self.refresh();
        true
    }

    /// Whether the senders running are the ones `live` asks for, checked
    /// without allocating: this is called every frame.
    fn unchanged(&self, live: &SharingPref, gpu: &GpuShare) -> bool {
        if self.stale {
            return false;
        }
        let mut wanted = live.senders.iter().filter(|sender| sender.enabled);
        let mut spouts = 0;
        for slot in &self.slots {
            let Some(sender) = wanted.next() else {
                return false;
            };
            if slot.id != sender.id || !slot.ask.is(sender) {
                return false;
            }
            spouts += usize::from(slot.ask.kind == SenderKind::Spout);
        }
        wanted.next().is_none() && gpu.spouts.len() == spouts
    }

    /// Closes the senders `live` no longer asks for, then opens the ones it
    /// newly does, keeping the rest running untouched.
    fn rebuild(&mut self, live: &SharingPref, gpu: &mut GpuShare, open: Opener<'_>) {
        let stale = std::mem::take(&mut self.stale);
        // A name another sender of the protocol, earlier in the list, has:
        // the earlier one keeps it, and this one says why it is not sending.
        let enabled: Vec<&SenderPref> = live.senders.iter().filter(|s| s.enabled).collect();
        let mut refused: Vec<(u32, String)> = Vec::new();
        for (at, sender) in enabled.iter().enumerate() {
            let name = sender.name.trim().to_lowercase();
            let twin = enabled.get(..at).and_then(|before| {
                before.iter().find(|other| {
                    other.kind == sender.kind
                        && other.name.trim().to_lowercase() == name
                        && !refused.iter().any(|(id, _)| *id == other.id)
                })
            });
            if twin.is_some() {
                refused.push((
                    sender.id,
                    format!(
                        "{} needs a name of its own: `{}` is an earlier {} sender's",
                        sender.kind.label(),
                        sender.name.trim(),
                        sender.kind.label()
                    ),
                ));
            }
        }
        let keeps = |slot: &Slot, spouts: &[SpoutHeld]| {
            // A refused slot is never kept: its twin may be gone (renamed,
            // turned off, removed), and the only way to find out is to try
            // to open it again.
            !slot.refused
                && enabled
                    .iter()
                    .any(|sender| sender.id == slot.id && slot.ask.same_stream(sender))
                && !refused.iter().any(|(id, _)| *id == slot.id)
                && !(slot.ask.kind == SenderKind::Spout
                    && (stale || !spouts.iter().any(|held| held.id == slot.id)))
        };
        // The ones that go are dropped first: two senders of one name fight.
        let mut old = std::mem::take(&mut self.slots);
        old.retain(|slot| keeps(slot, &gpu.spouts));
        gpu.spouts
            .retain(|held| old.iter().any(|slot| slot.id == held.id));
        let mut next: Vec<Slot> = Vec::with_capacity(enabled.len());
        for sender in &enabled {
            if let Some(at) = old.iter().position(|slot| slot.id == sender.id) {
                let mut slot = old.swap_remove(at);
                retune(&mut slot, sender);
                next.push(slot);
                continue;
            }
            let mut slot = Slot::new(sender.id, Ask::of(sender));
            let mut output = None;
            if let Some((_, why)) = refused.iter().find(|(id, _)| *id == sender.id) {
                slot.refused = true;
                why.clone_into(&mut slot.note);
            } else if let (SenderKind::Ndi, Some(door)) = (slot.ask.kind, self.door.as_mut()) {
                // The NDI runtime's time is not the frame's: the sender is
                // opened off it and arrives when it is ready (D1214).
                door.ask(&slot.ask);
                slot.opening = true;
            } else {
                match open(&slot.ask) {
                    Ok(sink) => {
                        log::info!("{}", opened_line(&slot.ask));
                        output = Some(Output::open(slot.ask.name.clone(), sink));
                    }
                    Err(problem) => slot.note = problem.to_string(),
                }
            }
            match slot.ask.kind {
                SenderKind::Spout => gpu.spouts.push(SpoutHeld {
                    id: slot.id,
                    output,
                }),
                SenderKind::Ndi => slot.ndi = output,
            }
            next.push(slot);
        }
        self.slots = next;
        // The buffers a sender's sound passes through are made here, once,
        // never on the frame that needs them.
        let size = MAX_CHUNK_FRAMES * MAX_CHANNELS;
        if self.slots.iter().any(|slot| slot.ask.sound) && self.sound_in.len() != size {
            self.sound_in = vec![0.0; size];
            self.sound_out = vec![0.0; size];
        }
    }

    /// Whether anything is being shared, so the frame can skip all of this.
    /// A sender that is on and down counts: the frame is where it is opened
    /// again (M-09).
    pub(crate) fn active(&self) -> bool {
        !self.slots.is_empty()
    }

    /// Opens again each sender that is on and down, when its backoff says so.
    /// Returns whether a note changed.
    fn revive(&mut self, gpu: &mut GpuShare, now: Instant, open: Opener<'_>) -> bool {
        let mut changed = false;
        let Self { slots, door, .. } = self;
        for slot in slots {
            if slot.refused || slot.opening {
                continue;
            }
            if let (SenderKind::Ndi, Some(door)) = (slot.ask.kind, door.as_mut()) {
                // Asked for off the frame; `arrivals` says how it went.
                if down(slot.ndi.as_ref()) && slot.backoff.due(now) {
                    door.ask(&slot.ask);
                    slot.opening = true;
                    slot.retry = true;
                }
                continue;
            }
            let output = match slot.ask.kind {
                SenderKind::Spout => gpu
                    .spouts
                    .iter_mut()
                    .find(|held| held.id == slot.id)
                    .map(|held| &mut held.output),
                SenderKind::Ndi => Some(&mut slot.ndi),
            };
            let Some(output) = output else { continue };
            if !down(output.as_ref()) {
                continue;
            }
            let ask = slot.ask.clone();
            changed |= revive(
                output,
                &ask.name,
                &mut slot.backoff,
                &mut slot.note,
                now,
                || open(&ask),
            );
            if output
                .as_ref()
                .is_some_and(|out| out.status() == Status::Live)
            {
                // Counted again from the new sender.
                slot.size = None;
                slot.receivers = None;
                slot.counted = 0;
                slot.counted_from = None;
            }
        }
        changed
    }

    /// Takes in the NDI senders that were opened off the frame since the
    /// last call, each into the slot that still asks for its stream. One
    /// nobody asks for any more (switched off, renamed or removed while it
    /// opened) is let go of, which closes it off the frame too. Returns
    /// whether a line changed (D1214).
    fn arrivals(&mut self, now: Instant) -> bool {
        let Some(door) = self.door.as_mut() else {
            return false;
        };
        let mut changed = false;
        while let Some(Opened { ask, result }) = door.take() {
            let Some(slot) = self
                .slots
                .iter_mut()
                .find(|slot| slot.opening && one_stream(&slot.ask, &ask))
            else {
                continue;
            };
            slot.opening = false;
            let retry = std::mem::take(&mut slot.retry);
            match result {
                Ok(mut sink) => {
                    if slot.ask.fps != ask.fps {
                        sink.set_rate(slot.ask.fps);
                    }
                    match slot.ndi.as_mut() {
                        Some(output) => {
                            output.reopen(sink);
                        }
                        None => slot.ndi = Some(Output::open(slot.ask.name.clone(), sink)),
                    }
                    if retry {
                        log::info!("sharing: `{}` is back", slot.ask.name);
                    } else {
                        log::info!("{}", opened_line(&slot.ask));
                    }
                    slot.backoff.recovered();
                    slot.note.clear();
                    // Counted from the new sender.
                    slot.size = None;
                    slot.receivers = None;
                    slot.counted = 0;
                    slot.counted_from = None;
                    changed = true;
                }
                Err(problem) => {
                    if retry {
                        log::debug!(
                            "sharing: `{}` is still down ({problem}); trying again in {} s",
                            slot.ask.name,
                            (slot.backoff.wait() * 2)
                                .min(strobe_output::backoff::CEILING)
                                .as_secs()
                        );
                        slot.backoff.missed(now);
                    }
                    // A try that fails again is silent: the first reason stays.
                    if slot.note.is_empty() {
                        slot.note = problem.to_string();
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Lets go of every NDI sender that finished opening after its slot was
    /// gone. For the frames on which nothing is shared, which never reach
    /// [`Self::frame`].
    pub(crate) fn discard_arrivals(&mut self) {
        if let Some(door) = self.door.as_mut() {
            while door.take().is_some() {}
        }
    }

    /// Hands this frame's pictures to every open sender: the show's (black
    /// when `pictures.black`) to the senders of the full output and the clean
    /// one (black only when `pictures.clean_black`) to the senders of the
    /// clean picture. Returns whether a line changed, so the app copies them
    /// to Settings only then.
    pub(crate) fn frame(
        &mut self,
        gpu: &mut GpuShare,
        gl: &Gl,
        caps: &Caps,
        pictures: Pictures<'_>,
        now: Instant,
    ) -> bool {
        if !self.active() {
            self.discard_arrivals();
            self.watched = [false; 2];
            return false;
        }
        let mut changed = self.arrivals(now);
        changed |= self.revive(gpu, now, &mut open_real);
        let poll = self.polled.is_none_or(|at| now.duration_since(at) >= POLL);
        if poll {
            self.polled = Some(now);
        }
        for slot in &mut self.slots {
            slot.live = match slot.ask.kind {
                SenderKind::Spout => gpu
                    .spouts
                    .iter()
                    .find(|held| held.id == slot.id)
                    .is_some_and(|held| !down(held.output.as_ref())),
                SenderKind::Ndi => !down(slot.ndi.as_ref()),
            };
            if poll && slot.ask.kind == SenderKind::Ndi {
                slot.receivers = slot.ndi.as_ref().and_then(Output::receivers);
            }
        }
        self.note_watched(gpu);
        let plans = plan(&mut self.slots, now);
        for source in SenderSource::ALL {
            let (picture, black) = match source {
                SenderSource::Show => (pictures.show, pictures.black),
                SenderSource::Clean => (pictures.clean, pictures.clean_black),
            };
            let Some(wanted) = plans.get(source.index()).copied() else {
                continue;
            };
            changed |= self.share_source(gpu, (gl, caps), source, (picture, black), (wanted, now));
        }
        changed |= self.take_failures(gpu);
        if poll {
            let late = gpu.stages.iter().flatten().map(ShareStage::dropped).sum();
            if let Some(more) = late_to_say(late, &mut self.late_said, now) {
                log::warn!(
                    "sharing: the GPU was late with {more} NDI pictures, which were not sent; \
                     the sender's rate in Settings is what went out"
                );
            }
            for slot in &mut self.slots {
                let from = *slot.counted_from.get_or_insert(now);
                let span = now.duration_since(from).as_secs_f32();
                if span >= 1.0 {
                    slot.fps = slot.counted as f32 / span;
                    slot.counted = 0;
                    slot.counted_from = Some(now);
                }
            }
            changed |= self.refresh();
        } else if changed {
            changed |= self.refresh();
        }
        changed
    }

    /// Notes which sources an NDI receiver is watching, and has the stage of
    /// one that is watched again forget the pictures it was still reading when
    /// the last receiver left (or the sender was turned off or failed): they
    /// are as old as the gap, and the show may be blacked out since.
    fn note_watched(&mut self, gpu: &mut GpuShare) {
        for (source, (was, stage)) in SenderSource::ALL
            .into_iter()
            .zip(self.watched.iter_mut().zip(&mut gpu.stages))
        {
            let now = self.slots.iter().any(|slot| {
                slot.live
                    && slot.ask.kind == SenderKind::Ndi
                    && slot.ask.source == source
                    && slot.receivers != Some(0)
            });
            if now
                && !*was
                && let Some(stage) = stage.as_mut()
            {
                stage.forget_reads();
            }
            *was = now;
        }
    }

    /// One source's stage for this frame: the draw and the pack as `wanted`
    /// says, then the texture to its Spout senders and the read-back frame to
    /// the NDI senders that were due. Returns whether a note changed.
    fn share_source(
        &mut self,
        gpu: &mut GpuShare,
        (gl, caps): (&Gl, &Caps),
        source: SenderSource,
        (picture, black): (&Texture, bool),
        (wanted, now): (SourcePlan, Instant),
    ) -> bool {
        let at = source.index();
        // When this picture is drawn, for the timecode its frame gets when
        // the read arrives (D1101).
        let stamp = u64::try_from(timecode(now)).unwrap_or(0);
        if !(wanted.texture || wanted.pixels) {
            if let Some(stage) = gpu.stages[at].as_mut() {
                stage.collect(black, stamp);
                self.send_pixels(stage, source);
            }
            return false;
        }
        let mut changed = false;
        if wanted.texture && !gpu.dark_tried {
            gpu.dark_tried = true;
            match dark_texture(gl) {
                Ok(dark) => gpu.dark = Some(dark),
                Err(error) => log::warn!("no black to share if the stage fails: {error}"),
            }
        }
        if gpu.stages[at].is_none() && !gpu.stage_failed {
            match ShareStage::new(gl, caps) {
                Ok(stage) => gpu.stages[at] = Some(stage),
                Err(error) => {
                    gpu.stage_failed = true;
                    self.stage_note = format!(
                        "the share stage would not build ({error}); Spout shares the picture \
                         as it is, and NDI cannot send it"
                    );
                    log::warn!("{}", self.stage_note);
                    changed = true;
                }
            }
        }
        let want = Want {
            size: self.size,
            black,
            texture: wanted.texture,
            pixels: wanted.pixels,
            tag: wanted.tag,
            stamp,
        };
        let mut prepared = false;
        let texture = match gpu.stages[at].as_mut() {
            Some(_) if self.failed_size[at] == Some(self.size) => None,
            Some(stage) => match stage.prepare(picture, want) {
                Ok(texture) => {
                    prepared = true;
                    texture
                }
                Err(error) => {
                    self.failed_size[at] = Some(self.size);
                    self.size_notes[at] = format!(
                        "the {} could not be sized: {error}",
                        source.label().to_lowercase()
                    );
                    changed = true;
                    None
                }
            },
            None => wanted.texture.then(|| picture.share()),
        };
        // A dark show with no stage to make its black: never the picture, nor
        // the last one left standing (D1180).
        let unmade = black && !prepared && !gl.is_lost();
        let texture = if unmade {
            gpu.dark
                .as_ref()
                .filter(|_| wanted.texture)
                .map(Texture::share)
        } else {
            texture
        };
        if unmade && wanted.pixels {
            if let Some(stage) = gpu.stages[at].as_mut() {
                stage.forget_reads();
            }
            deliver_pixels(
                &mut self.slots,
                source,
                wanted.tag,
                Pixels {
                    width: DARK_SIZE[0],
                    height: DARK_SIZE[1],
                    layout: Layout::Uyvy,
                    data: &DARK_UYVY,
                    timecode: i64::try_from(stamp).ok(),
                },
            );
        }
        if let Some(texture) = texture {
            let width = u32::try_from(texture.width).unwrap_or(0);
            let height = u32::try_from(texture.height).unwrap_or(0);
            deliver_texture(
                &mut self.slots,
                &mut gpu.spouts,
                source,
                SharedTexture::new(texture.id, width, height),
            );
        }
        if let Some(stage) = gpu.stages[at].as_mut() {
            if !wanted.pixels {
                stage.collect(black, stamp);
            }
            self.send_pixels(stage, source);
        }
        changed
    }

    /// Hands the frame that has arrived, if one has, to the NDI senders that
    /// were due when its picture was drawn.
    fn send_pixels(&mut self, stage: &mut ShareStage, source: SenderSource) {
        // The stamp is of the read that arrives now, set when it did.
        let drawn = i64::try_from(stage.frame_stamp()).ok();
        if let Some((data, [width, height], tag)) = stage.take_tagged() {
            deliver_pixels(
                &mut self.slots,
                source,
                tag,
                Pixels {
                    width,
                    height,
                    layout: Layout::Uyvy,
                    data,
                    timecode: drawn,
                },
            );
        }
    }

    /// Whether any NDI sender is up, carries the sound and has a receiver
    /// (or cannot say): the only case that asks the audio input for anything.
    fn wants_sound(&self) -> bool {
        self.slots.iter().any(|slot| {
            slot.live
                && slot.ask.kind == SenderKind::Ndi
                && slot.ask.sound
                && slot.receivers != Some(0)
        })
    }

    /// Hands the sound the input has heard to the NDI senders that carry it,
    /// on the frame thread, once a frame (D1100). With no such sender it
    /// switches the tap off and returns after one loop over the senders: the
    /// audio callback then does nothing for it. With one it switches the tap
    /// on, takes the waiting chunks (at most [`CHUNKS_A_FRAME`]) into buffers
    /// made beforehand, makes them planar once and lends the same chunk to
    /// each sender; nothing is allocated, waited on or copied twice. Sound a
    /// sender refuses is dropped and counted by its [`Output`]; it never
    /// takes the sender, or the picture, down. Returns whether a line changed.
    pub(crate) fn sound(&mut self, hearing: Hearing<'_>) -> bool {
        let wants = self.wants_sound();
        let tap = match hearing {
            Hearing::Tap(tap) => Some(tap),
            Hearing::Silent(_) => None,
        };
        if let Some(tap) = tap {
            tap.set_wanted(wants);
        }
        let deaf = match hearing {
            Hearing::Tap(_) => None,
            Hearing::Silent(why) => Some(why),
        };
        let mut changed = false;
        if deaf != self.deaf {
            self.deaf = deaf;
            if self.slots.iter().any(|slot| slot.ask.sound) {
                changed = self.refresh();
            }
        }
        let Some(tap) = tap.filter(|_| wants) else {
            return changed;
        };
        let size = MAX_CHUNK_FRAMES * MAX_CHANNELS;
        if self.sound_in.len() < size || self.sound_out.len() < size {
            // `rebuild` makes them when a sender first carries the sound; a
            // sender that began another way waits for the next apply.
            return changed;
        }
        for _ in 0..CHUNKS_A_FRAME {
            let Some(chunk) = tap.next_chunk(&mut self.sound_in) else {
                break;
            };
            let channels = usize::from(chunk.channels);
            let samples = chunk.frames * channels;
            let (Some(interleaved), Some(planar)) = (
                self.sound_in.get(..samples),
                self.sound_out.get_mut(..samples),
            ) else {
                continue;
            };
            deinterleave(interleaved, channels, planar);
            let lent = AudioChunk {
                sample_rate: chunk.sample_rate,
                channels: chunk.channels,
                frames: chunk.frames,
                began: Some(chunk.began),
                planar,
            };
            for slot in self.slots.iter_mut().filter(|slot| {
                slot.live
                    && slot.ask.kind == SenderKind::Ndi
                    && slot.ask.sound
                    && slot.receivers != Some(0)
            }) {
                if let Some(output) = slot.ndi.as_mut() {
                    output.show_audio(lent);
                }
            }
        }
        let lost = tap.dropped();
        if lost > self.sound_lost {
            log::debug!(
                "sharing: {} frames of sound were dropped on the way to NDI ({lost} in all); the \
                 picture is not affected",
                lost - self.sound_lost
            );
            self.sound_lost = lost;
        }
        changed
    }

    /// Notes each sender the policy took down, once per outage, with its
    /// name: several senders may be on, and "NDI stopped" alone would not
    /// say which.
    fn take_failures(&mut self, gpu: &GpuShare) -> bool {
        let mut changed = false;
        for slot in &mut self.slots {
            if !slot.note.is_empty() {
                continue;
            }
            let output = match slot.ask.kind {
                SenderKind::Ndi => slot.ndi.as_ref(),
                SenderKind::Spout => gpu
                    .spouts
                    .iter()
                    .find(|held| held.id == slot.id)
                    .and_then(|held| held.output.as_ref()),
            };
            if let Some(reason) = output.and_then(down_reason) {
                slot.note = format!(
                    "{} `{}` stopped: {reason}",
                    slot.ask.kind.label(),
                    slot.ask.name.trim()
                );
                changed = true;
            }
        }
        changed
    }

    /// Rebuilds what Settings shows for each sender; returns whether it
    /// changed. Twice a second at most, and on a change, so its allocation is
    /// not a per-frame one.
    fn refresh(&mut self) -> bool {
        let mut lines = Vec::with_capacity(self.slots.len());
        for slot in &self.slots {
            // The stage not building stops NDI, which cannot do without it;
            // Spout shares the picture as it is.
            let stage = if slot.ask.kind == SenderKind::Ndi {
                self.stage_note.as_str()
            } else {
                ""
            };
            let sized = self
                .size_notes
                .get(slot.ask.source.index())
                .map_or("", String::as_str);
            let note = [slot.note.as_str(), stage, sized]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let status = if note.is_empty() {
                status_of(slot, self.deaf)
            } else {
                String::new()
            };
            lines.push(SenderLine {
                id: slot.id,
                note,
                status,
            });
        }
        for line in &lines {
            if !line.note.is_empty()
                && !self
                    .lines
                    .iter()
                    .any(|old| old.id == line.id && old.note == line.note)
            {
                log::warn!("sharing: {}", line.note);
            }
        }
        let changed = lines != self.lines;
        self.lines = lines;
        changed
    }
}

/// The status line for a sender that is up.
fn status_of(slot: &Slot, deaf: Option<&str>) -> String {
    if slot.opening && slot.ndi.is_none() {
        return "Opening".to_owned();
    }
    if !slot.live {
        return String::new();
    }
    let sound = match (slot.ask.sound, deaf) {
        (false, _) => String::new(),
        (true, None) => ", with sound".to_owned(),
        (true, Some(why)) => format!(", no sound: {why}"),
    };
    match slot.ask.kind {
        SenderKind::Spout => match slot.size {
            Some([w, h]) => format!("Live at {w}x{h}"),
            None => "Waiting for the first frame".to_owned(),
        },
        SenderKind::Ndi => match slot.receivers {
            Some(0) => "Waiting for a receiver".to_owned(),
            Some(1) => format!("To 1 receiver at {:.0} fps{sound}", slot.fps),
            Some(n) => format!("To {n} receivers at {:.0} fps{sound}", slot.fps),
            None => format!("At {:.0} fps{sound}", slot.fps),
        },
    }
}

/// What the log says when a sender opens.
fn opened_line(ask: &Ask) -> String {
    let what = match ask.source {
        SenderSource::Show => "the output",
        SenderSource::Clean => "the clean picture",
    };
    match ask.kind {
        SenderKind::Spout => format!("sharing {what} through Spout as `{}`", ask.name),
        SenderKind::Ndi if ask.groups.is_empty() => {
            format!("sharing {what} over NDI as `{}`", ask.name)
        }
        SenderKind::Ndi => format!(
            "sharing {what} over NDI as `{}` in groups {}",
            ask.name, ask.groups
        ),
    }
}

/// Lays this run's sharing flags over the saved list: `--spout`, `--ndi` and
/// `--spout-clean` turn a sender on under a name, the others set an option.
/// Only `live` changes, so the flags are never saved (D573, D1077):
///
/// - `--spout NAME` is the list's first Spout sender of the full output: it
///   is turned on and renamed for this run, or one is added if there is
///   none. `--spout-clean NAME` is the same for the clean picture, and
///   `--ndi NAME` for NDI's full output.
/// - `--ndi-groups` and `--ndi-fps` set that option on every NDI sender for
///   this run.
/// - `--share-size` sets the size.
///
/// A flag that needs a sender the full list has no room for is said in the
/// log and skipped.
pub(crate) fn apply_flags(cli: &crate::cli::Cli, sharing: &mut crate::ui::state::SharingUi) {
    if cli.demo_senders {
        // For a screenshot of Settings: three rows, none on.
        let mut demo = SharingPref::default();
        for (id, kind, source) in [
            (0, SenderKind::Spout, SenderSource::Show),
            (1, SenderKind::Ndi, SenderSource::Show),
            (2, SenderKind::Ndi, SenderSource::Clean),
        ] {
            if demo.add(id, kind, source).is_ok()
                && let Some(sender) = demo.get_mut(id)
            {
                sender.enabled = false;
                sender.sound = id == 1;
            }
        }
        *sharing = crate::ui::state::SharingUi::from_saved(demo);
    }
    for (name, kind, source) in [
        (cli.spout.as_deref(), SenderKind::Spout, SenderSource::Show),
        (
            cli.spout_clean.as_deref(),
            SenderKind::Spout,
            SenderSource::Clean,
        ),
        (cli.ndi.as_deref(), SenderKind::Ndi, SenderSource::Show),
    ] {
        if let Some(name) = name {
            sharing.flag_sender(kind, source, name);
        }
    }
    for sender in sharing
        .live
        .senders
        .iter_mut()
        .filter(|sender| sender.kind == SenderKind::Ndi)
    {
        if let Some(groups) = cli.ndi_groups.as_deref() {
            groups.clone_into(&mut sender.ndi_groups);
        }
        if let Some(fps) = cli.ndi_fps {
            sender.ndi_fps = fps;
        }
        if cli.ndi_audio {
            sender.sound = true;
        }
    }
    match cli.share_size {
        Some(crate::cli::ShareSize::Picture) => sharing.live.size = None,
        Some(crate::cli::ShareSize::Fixed(width, height)) => {
            sharing.live.size = Some([width, height]);
        }
        None => {}
    }
    sharing.reset_drafts();
}

/// Why `output`'s sender was taken down, if it was.
fn down_reason(output: &Output) -> Option<&str> {
    (output.status() == Status::Down)
        .then(|| output.reason())
        .flatten()
}

/// Whether a sender is down: never opened, or taken down by a failure.
fn down(output: Option<&Output>) -> bool {
    output.is_none_or(|output| output.status() != Status::Live)
}

/// How many NDI pictures to say were dropped for a late GPU, given the
/// stages' count `late` and what was `said` and when: the rise, at most once
/// every ten seconds, so a GPU that stays late is one line now and then and
/// not two a second. A count that fell is a rebuilt stage's, and starts over.
fn late_to_say(late: u64, said: &mut (u64, Option<Instant>), now: Instant) -> Option<u64> {
    const EVERY: Duration = Duration::from_secs(10);
    if late < said.0 {
        said.0 = 0;
    }
    let more = late - said.0;
    if more == 0 || said.1.is_some_and(|at| now.duration_since(at) < EVERY) {
        return None;
    }
    *said = (late, Some(now));
    Some(more)
}

/// One try at opening a sender that is down, if its backoff says it is time:
/// `open` makes the new sink, which replaces the failed one in `slot` (or
/// fills an empty one). A failed try doubles the wait and is not said again;
/// a good one clears the note and says "back" once. Returns whether the note
/// changed.
fn revive(
    slot: &mut Option<Output>,
    name: &str,
    backoff: &mut Backoff,
    note: &mut String,
    now: Instant,
    open: impl FnOnce() -> Result<Box<dyn Sink>, Problem>,
) -> bool {
    if !backoff.due(now) {
        return false;
    }
    // A Spout sender's try is made on the render thread (it needs the
    // context), so one that held a frame up is said, with how long (D1209).
    // NDI's are made on the senders' thread (D1214).
    const SLOW: Duration = Duration::from_millis(20);
    let began = Instant::now();
    let opened = open();
    let took = began.elapsed();
    if took >= SLOW {
        log::warn!(
            "sharing: trying to open `{name}` again held the frame for {} ms",
            took.as_millis()
        );
    }
    match opened {
        Ok(sink) => {
            match slot.as_mut() {
                Some(output) => {
                    output.reopen(sink);
                }
                None => *slot = Some(Output::open(name, sink)),
            }
            backoff.recovered();
            let changed = !note.is_empty();
            note.clear();
            log::info!("sharing: `{name}` is back");
            changed
        }
        Err(problem) => {
            log::debug!(
                "sharing: `{name}` is still down ({problem}); trying again in {} s",
                (backoff.wait() * 2)
                    .min(strobe_output::backoff::CEILING)
                    .as_secs()
            );
            backoff.missed(now);
            // A sender that never opened has its first reason from `apply`;
            // one that had never said anything gets this one.
            if note.is_empty() {
                *note = problem.to_string();
                return true;
            }
            false
        }
    }
}

/// How early a frame may be taken for its deadline: under a millisecond, so
/// float rounding in a 60 Hz show's frame times never skips a whole frame.
const PACK_SLACK: Duration = Duration::from_millis(1);

/// Whether NDI's frame-rate cap lets this frame be packed: always without a
/// cap or before the first pack, otherwise once the deadline `next` is
/// reached. Deadlines are a fixed `interval` apart ([`pack_next`]), so a show
/// at any refresh rate sends the capped rate on average: a 144 Hz output
/// capped at 60 packs 60 a second, not the 72 that a gap measured from the
/// last frame gives.
fn pack_due(interval: Option<Duration>, next: Option<Instant>, now: Instant) -> bool {
    match (interval, next) {
        (Some(_), Some(next)) => now + PACK_SLACK >= next,
        _ => true,
    }
}

/// The deadline after a frame packed at `now`: one `interval` after the one
/// it met, so the rate does not drift with the display's; after a stall that
/// would leave it in the past, one `interval` from now.
fn pack_next(interval: Option<Duration>, due: Option<Instant>, now: Instant) -> Option<Instant> {
    let interval = interval?;
    let next = due.unwrap_or(now) + interval;
    Some(if next <= now { now + interval } else { next })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::senders::MAX_SENDERS;
    use anyhow::{Result, anyhow};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A sink that takes every frame, counts what it was sent, and counts two
    /// receivers.
    struct Counting {
        sent: Arc<AtomicUsize>,
    }

    impl Sink for Counting {
        fn send(&mut self, _pixels: Pixels<'_>) -> Result<(), Problem> {
            self.sent.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn send_texture(&mut self, _texture: SharedTexture) -> Result<(), Problem> {
            self.sent.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn receivers(&self) -> Option<u32> {
            Some(2)
        }
    }

    /// A sink whose every send fails.
    struct Broken;

    impl Sink for Broken {
        fn send(&mut self, _pixels: Pixels<'_>) -> Result<(), Problem> {
            Err(Problem::new("the network card went away"))
        }

        fn send_texture(&mut self, _texture: SharedTexture) -> Result<(), Problem> {
            Err(Problem::new("the shared surface was lost"))
        }
    }

    /// A list of `(kind, source, name, fps)` senders, numbered in order, all on.
    fn list(senders: &[(SenderKind, SenderSource, &str, u32)]) -> SharingPref {
        SharingPref {
            senders: senders
                .iter()
                .enumerate()
                .map(|(id, (kind, source, name, fps))| SenderPref {
                    id: u32::try_from(id).unwrap_or(0),
                    enabled: true,
                    kind: *kind,
                    name: (*name).to_owned(),
                    source: *source,
                    ndi_groups: String::new(),
                    ndi_fps: *fps,
                    sound: false,
                })
                .collect(),
            size: None,
        }
    }

    /// An opener that counts what it opens and fails for the names in `fail`.
    fn opener<'a>(
        opened: &'a mut Vec<String>,
        sent: &'a Arc<AtomicUsize>,
        fail: &'a [&str],
    ) -> impl FnMut(&Ask) -> Result<Box<dyn Sink>, Problem> + 'a {
        move |ask: &Ask| {
            if fail.contains(&ask.name.as_str()) {
                return Err(Problem::new(format!("{} would not start", ask.name)));
            }
            opened.push(format!("{} {}", ask.kind.label(), ask.name));
            Ok(Box::new(Counting { sent: sent.clone() }))
        }
    }

    fn apply(sharing: &mut Sharing, gpu: &mut GpuShare, live: &SharingPref) -> Vec<String> {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut opened = Vec::new();
        sharing.apply_with(live, gpu, &mut opener(&mut opened, &sent, &[]));
        opened
    }

    #[test]
    fn nothing_is_opened_or_said_while_the_list_is_empty() {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let live = SharingPref::default();
        assert!(
            apply(&mut sharing, &mut gpu, &live).is_empty(),
            "no senders"
        );
        assert!(
            !sharing.active(),
            "nothing is shared, so the frame skips it all"
        );
        assert!(sharing.lines().is_empty(), "and nothing is said");
        assert!(
            !sharing.apply_with(&live, &mut gpu, &mut |_: &Ask| Err(Problem::new("unused"))),
            "the same list again changes nothing"
        );
    }

    #[test]
    fn a_sender_off_in_the_list_is_not_opened() {
        let mut live = list(&[(SenderKind::Spout, SenderSource::Show, "Main", 0)]);
        live.senders[0].enabled = false;
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        assert!(
            apply(&mut sharing, &mut gpu, &live).is_empty(),
            "off is off"
        );
        assert!(!sharing.active(), "and costs the frame nothing");
    }

    #[test]
    fn a_change_opens_and_closes_only_the_senders_it_touches() -> Result<()> {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let mut live = list(&[
            (SenderKind::Spout, SenderSource::Show, "Main", 0),
            (SenderKind::Ndi, SenderSource::Show, "Stage", 30),
            (SenderKind::Ndi, SenderSource::Clean, "Raw", 0),
        ]);
        let opened = apply(&mut sharing, &mut gpu, &live);
        assert_eq!(
            opened,
            ["Spout Main", "NDI Stage", "NDI Raw"],
            "each opened once, in the list's order"
        );
        live.senders[1].name = "Booth".to_owned();
        let opened = apply(&mut sharing, &mut gpu, &live);
        assert_eq!(opened, ["NDI Booth"], "a rename reopens that sender alone");
        live.senders[0].enabled = false;
        assert!(
            apply(&mut sharing, &mut gpu, &live).is_empty(),
            "off opens nothing"
        );
        assert_eq!(sharing.slots.len(), 2, "and the sender is gone");
        assert_eq!(gpu.spouts.len(), 0, "with its Spout output");
        let order: Vec<_> = sharing.slots.iter().map(|s| s.ask.name.as_str()).collect();
        assert_eq!(order, ["Booth", "Raw"], "the others stay in order");
        live.senders.remove(1);
        let sent = Arc::new(AtomicUsize::new(0));
        let mut opened = Vec::new();
        sharing.apply_with(&live, &mut gpu, &mut opener(&mut opened, &sent, &[]));
        assert!(opened.is_empty(), "removing opens nothing");
        let order: Vec<_> = sharing.slots.iter().map(|s| s.id).collect();
        assert_eq!(order, [2], "only the sender still listed runs");
        Ok(())
    }

    #[test]
    fn a_second_sender_of_a_name_is_refused_and_the_first_is_not() {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let live = list(&[
            (SenderKind::Spout, SenderSource::Show, "Strobe", 0),
            (SenderKind::Spout, SenderSource::Clean, " strobe", 0),
            (SenderKind::Ndi, SenderSource::Clean, "Strobe", 0),
        ]);
        let opened = apply(&mut sharing, &mut gpu, &live);
        assert_eq!(
            opened,
            ["Spout Strobe", "NDI Strobe"],
            "the second Spout `Strobe` is not opened; NDI has names of its own"
        );
        let [first, second, third] = sharing.lines() else {
            return;
        };
        assert!(first.note.is_empty(), "the first is fine: {first:?}");
        assert!(
            second.note.contains("name of its own"),
            "the second says why: {second:?}"
        );
        assert!(third.note.is_empty(), "NDI is a separate list of names");
    }

    /// The refused sender opens once its earlier twin is off, renamed or
    /// gone (the slot used to be kept, with its refusal, for ever).
    #[test]
    fn a_refused_sender_opens_when_its_twin_is_turned_off_renamed_or_removed() -> Result<()> {
        for kind in [SenderKind::Spout, SenderKind::Ndi] {
            for change in ["off", "rename", "remove"] {
                let mut sharing = Sharing::inline();
                let mut gpu = GpuShare::default();
                let mut live = list(&[
                    (kind, SenderSource::Show, "Twin", 0),
                    (kind, SenderSource::Clean, "twin", 0),
                ]);
                let opened = apply(&mut sharing, &mut gpu, &live);
                assert_eq!(opened.len(), 1, "{kind:?}: the second is refused");
                match change {
                    "off" => live.senders[0].enabled = false,
                    "rename" => live.senders[0].name = "Other".to_owned(),
                    _ => {
                        live.senders.remove(0);
                    }
                }
                let opened = apply(&mut sharing, &mut gpu, &live);
                let wanted = if change == "rename" { 2 } else { 1 };
                assert_eq!(
                    opened.len(),
                    wanted,
                    "{kind:?} {change}: the refused sender opens ({opened:?})"
                );
                let second = sharing
                    .lines()
                    .iter()
                    .find(|line| line.id == 1)
                    .ok_or_else(|| anyhow!("{kind:?} {change}: no line for it"))?;
                assert!(
                    second.note.is_empty(),
                    "{kind:?} {change}: and its refusal is gone: {second:?}"
                );
            }
        }
        Ok(())
    }

    /// A sink that records the rate it was last told.
    struct Rated {
        fps: Arc<AtomicUsize>,
    }

    impl Sink for Rated {
        fn send(&mut self, _pixels: Pixels<'_>) -> Result<(), Problem> {
            Ok(())
        }

        fn set_rate(&mut self, fps: u32) {
            self.fps.store(fps as usize, Ordering::SeqCst);
        }
    }

    /// The picture and the frame-rate cap are ours to decide, so changing
    /// them on a running sender opens and closes nothing: a receiver stays
    /// connected through the show (D1075).
    #[test]
    fn a_new_picture_or_cap_is_applied_in_place_and_a_new_name_reopens() -> Result<()> {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let opens = Arc::new(AtomicUsize::new(0));
        let told = Arc::new(AtomicUsize::new(0));
        let mut live = list(&[
            (SenderKind::Ndi, SenderSource::Show, "Stage", 30),
            (SenderKind::Spout, SenderSource::Show, "Main", 0),
        ]);
        let mut open = |_: &Ask| -> Result<Box<dyn Sink>, Problem> {
            opens.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Rated { fps: told.clone() }))
        };
        sharing.apply_with(&live, &mut gpu, &mut open);
        assert_eq!(opens.load(Ordering::SeqCst), 2, "two opened");
        for fps in [24, 25, 26, 27, 0] {
            live.senders[0].ndi_fps = fps;
            sharing.apply_with(&live, &mut gpu, &mut open);
        }
        live.senders[0].source = SenderSource::Clean;
        live.senders[1].source = SenderSource::Clean;
        sharing.apply_with(&live, &mut gpu, &mut open);
        assert_eq!(
            opens.load(Ordering::SeqCst),
            2,
            "dragging the cap and changing the picture opened nothing again"
        );
        assert_eq!(
            told.load(Ordering::SeqCst),
            0,
            "the NDI sender was told the last rate (0, the default of 60)"
        );
        let stage = sharing.slots.first().ok_or_else(|| anyhow!("no slot"))?;
        assert_eq!(stage.ask.source, SenderSource::Clean, "the picture moved");
        assert_eq!(stage.ask.fps, 0, "and the cap");
        let main = sharing.slots.get(1).ok_or_else(|| anyhow!("no slot"))?;
        assert_eq!(main.ask.source, SenderSource::Clean, "Spout's too");
        live.senders[0].name = "Booth".to_owned();
        sharing.apply_with(&live, &mut gpu, &mut open);
        assert_eq!(
            opens.load(Ordering::SeqCst),
            3,
            "a new name is a new stream: it reopens"
        );
        Ok(())
    }

    #[test]
    fn a_sender_that_will_not_open_says_so_and_the_others_run() {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let live = list(&[
            (SenderKind::Ndi, SenderSource::Show, "A", 0),
            (SenderKind::Ndi, SenderSource::Show, "B", 0),
            (SenderKind::Spout, SenderSource::Clean, "C", 0),
        ]);
        let sent = Arc::new(AtomicUsize::new(0));
        let mut opened = Vec::new();
        sharing.apply_with(&live, &mut gpu, &mut opener(&mut opened, &sent, &["B"]));
        assert_eq!(opened, ["NDI A", "Spout C"], "B failed, the rest opened");
        let notes: Vec<_> = sharing.lines().iter().map(|l| l.note.as_str()).collect();
        assert_eq!(notes, ["", "B would not start", ""], "only B has a note");
        assert!(sharing.active(), "and the show shares");
    }

    #[test]
    fn a_sender_that_fails_while_sending_is_down_alone() -> Result<()> {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let live = list(&[
            (SenderKind::Ndi, SenderSource::Show, "Good", 0),
            (SenderKind::Ndi, SenderSource::Show, "Bad", 0),
            (SenderKind::Spout, SenderSource::Show, "Tex", 0),
        ]);
        let sent = Arc::new(AtomicUsize::new(0));
        sharing.apply_with(&live, &mut gpu, &mut |ask: &Ask| {
            if ask.name == "Bad" {
                Ok(Box::new(Broken) as Box<dyn Sink>)
            } else {
                Ok(Box::new(Counting { sent: sent.clone() }) as Box<dyn Sink>)
            }
        });
        for slot in &mut sharing.slots {
            slot.live = true;
        }
        let frame = [0_u8; 8];
        let pixels = Pixels {
            width: 2,
            height: 2,
            layout: Layout::Uyvy,
            data: &frame,
            timecode: None,
        };
        deliver_pixels(&mut sharing.slots, SenderSource::Show, 0b11, pixels);
        deliver_texture(
            &mut sharing.slots,
            &mut gpu.spouts,
            SenderSource::Show,
            SharedTexture::new(1, 4, 4),
        );
        assert_eq!(
            sent.load(Ordering::SeqCst),
            2,
            "the good NDI sender and the Spout one took their frame; the bad one did not"
        );
        assert!(sharing.take_failures(&gpu), "the failure is noted");
        let bad = sharing.slots.get(1).ok_or_else(|| anyhow!("no slot"))?;
        assert!(
            bad.note.contains("NDI `Bad` stopped") && bad.note.contains("network card"),
            "in plain words, naming the sender: {:?}",
            bad.note
        );
        assert!(
            sharing
                .slots
                .iter()
                .enumerate()
                .all(|(at, slot)| at == 1 || slot.note.is_empty()),
            "and no other sender has anything said"
        );
        assert!(!sharing.take_failures(&gpu), "said once");
        // The next frame: the bad one is skipped, the good one goes on.
        for slot in &mut sharing.slots {
            slot.live = slot.ndi.as_ref().is_none_or(|o| o.status() == Status::Live);
        }
        deliver_pixels(&mut sharing.slots, SenderSource::Show, 0b11, pixels);
        assert_eq!(
            sent.load(Ordering::SeqCst),
            3,
            "only the good sender took the next one"
        );
        // It opens again on its backoff, with the others untouched.
        let now = Instant::now();
        let mut opened = Vec::new();
        let mut open = opener(&mut opened, &sent, &[]);
        assert!(
            !sharing.revive(&mut gpu, now, &mut open),
            "not in the same frame"
        );
        let later = now + Duration::from_secs(2);
        assert!(
            sharing.revive(&mut gpu, later, &mut open),
            "after the first wait"
        );
        assert!(
            sharing.slots.iter().all(|slot| slot.note.is_empty()),
            "it is back, and its note is cleared"
        );
        Ok(())
    }

    /// A list of NDI and Spout senders as slots that are live, with `receivers`.
    fn live_slots(senders: &[(SenderKind, SenderSource, u32)]) -> Vec<Slot> {
        senders
            .iter()
            .enumerate()
            .map(|(id, (kind, source, fps))| {
                let mut slot = Slot::new(
                    u32::try_from(id).unwrap_or(0),
                    Ask {
                        kind: *kind,
                        source: *source,
                        name: format!("s{id}"),
                        groups: String::new(),
                        fps: *fps,
                        sound: false,
                    },
                );
                slot.live = true;
                slot
            })
            .collect()
    }

    #[test]
    fn senders_of_one_source_share_one_readback_and_one_texture() {
        let now = Instant::now();
        // Four NDI and three Spout senders of the full output, two NDI and
        // one Spout of the clean picture: nine senders, two sources.
        let mut slots = live_slots(&[
            (SenderKind::Ndi, SenderSource::Show, 0),
            (SenderKind::Ndi, SenderSource::Show, 30),
            (SenderKind::Ndi, SenderSource::Show, 60),
            (SenderKind::Ndi, SenderSource::Show, 25),
            (SenderKind::Spout, SenderSource::Show, 0),
            (SenderKind::Spout, SenderSource::Show, 0),
            (SenderKind::Spout, SenderSource::Show, 0),
            (SenderKind::Ndi, SenderSource::Clean, 0),
            (SenderKind::Ndi, SenderSource::Clean, 30),
            (SenderKind::Spout, SenderSource::Clean, 0),
        ]);
        let plans = plan(&mut slots, now);
        let readbacks = plans.iter().filter(|p| p.pixels).count();
        let textures = plans.iter().filter(|p| p.texture).count();
        assert_eq!(readbacks, 2, "one readback a source, not one an NDI sender");
        assert_eq!(
            textures, 2,
            "one scaled texture a source, not one a Spout sender"
        );
        assert_eq!(
            plans[0].tag, 0b1111,
            "all four NDI senders of the show take the frame"
        );
        assert_eq!(
            plans[1].tag, 0b1_1000_0000,
            "and the two of the clean picture"
        );
    }

    #[test]
    fn a_slow_senders_deadline_is_its_own() {
        let start = Instant::now();
        let mut slots = live_slots(&[
            (SenderKind::Ndi, SenderSource::Show, 60),
            (SenderKind::Ndi, SenderSource::Show, 30),
        ]);
        let (mut fast, mut slow) = (0, 0);
        let mut readbacks = 0;
        for frame in 0..60 {
            let now = start + Duration::from_secs_f64(f64::from(frame) / 60.0);
            let plans = plan(&mut slots, now);
            readbacks += usize::from(plans[0].pixels);
            fast += u32::from(plans[0].tag & 1 != 0);
            slow += u32::from(plans[0].tag & 2 != 0);
        }
        assert!(fast.abs_diff(60) <= 1, "60 fps asked, {fast} frames");
        assert!(slow.abs_diff(30) <= 1, "30 fps asked, {slow} frames");
        assert_eq!(
            readbacks, 60,
            "the two senders cost one readback a frame, the faster one's"
        );
    }

    #[test]
    fn a_sender_with_no_receiver_asks_for_nothing_and_a_down_one_neither() {
        let now = Instant::now();
        let mut slots = live_slots(&[
            (SenderKind::Ndi, SenderSource::Show, 0),
            (SenderKind::Ndi, SenderSource::Clean, 0),
        ]);
        slots[0].receivers = Some(0);
        slots[1].live = false;
        let plans = plan(&mut slots, now);
        assert_eq!(
            plans,
            [SourcePlan::default(); 2],
            "no receiver and no sender mean no pack and no read"
        );
        slots[0].receivers = Some(1);
        assert!(
            plan(&mut slots, now)[0].pixels,
            "a receiver connects: it packs"
        );
    }

    #[test]
    fn the_list_costs_at_most_two_readbacks_at_its_limit() {
        let kinds: Vec<_> = (0..MAX_SENDERS)
            .map(|n| {
                (
                    if n % 2 == 0 {
                        SenderKind::Ndi
                    } else {
                        SenderKind::Spout
                    },
                    if n % 3 == 0 {
                        SenderSource::Clean
                    } else {
                        SenderSource::Show
                    },
                    0,
                )
            })
            .collect();
        let mut slots = live_slots(&kinds);
        let plans = plan(&mut slots, Instant::now());
        assert!(
            plans.iter().filter(|p| p.pixels).count() <= 2,
            "{MAX_SENDERS} senders, at most one readback a source"
        );
    }

    #[test]
    fn a_size_is_a_change_without_a_sender() {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let mut live = SharingPref::default();
        apply(&mut sharing, &mut gpu, &live);
        live.size = Some([1920, 1080]);
        assert!(
            sharing.apply_with(&live, &mut gpu, &mut |_: &Ask| Err(Problem::new("unused"))),
            "a new size applies"
        );
        assert_eq!(sharing.size, Some([1920, 1080]), "and is kept");
    }

    #[test]
    fn a_new_size_clears_the_last_sizes_failure() {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let mut live = list(&[(SenderKind::Spout, SenderSource::Show, "Main", 0)]);
        apply(&mut sharing, &mut gpu, &live);
        sharing.failed_size[0] = Some(None);
        sharing.size_notes[0] = "the full output could not be sized: no memory".to_owned();
        sharing.refresh();
        assert!(!sharing.lines()[0].note.is_empty(), "the failure is shown");
        live.size = Some([1920, 1080]);
        let sent = Arc::new(AtomicUsize::new(0));
        let mut opened = Vec::new();
        assert!(
            sharing.apply_with(&live, &mut gpu, &mut opener(&mut opened, &sent, &[])),
            "a new size applies"
        );
        assert!(sharing.failed_size[0].is_none(), "the new size is tried");
        assert!(
            sharing.lines()[0].note.is_empty(),
            "and the old failure is no longer shown: {:?}",
            sharing.lines()
        );
    }

    #[test]
    fn a_context_change_opens_the_spout_senders_again_and_not_ndi() {
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let live = list(&[
            (SenderKind::Spout, SenderSource::Show, "Main", 0),
            (SenderKind::Ndi, SenderSource::Show, "Net", 0),
        ]);
        apply(&mut sharing, &mut gpu, &live);
        sharing.context_changed();
        // The new context's GpuShare is empty.
        let mut fresh = GpuShare::default();
        let opened = apply(&mut sharing, &mut fresh, &live);
        assert_eq!(
            opened,
            ["Spout Main"],
            "Spout is opened on the new context; NDI went on"
        );
        assert_eq!(fresh.spouts.len(), 1, "its output is in the new GpuShare");
    }

    /// Frames packed in one second of a `hz` show under a `cap`.
    fn packed_in_a_second(hz: u32, cap: u32) -> u32 {
        let interval = Some(Duration::from_secs_f64(1.0 / f64::from(cap)));
        let start = Instant::now();
        let mut next = None;
        let mut packed = 0;
        for frame in 0..hz {
            let now = start + Duration::from_secs_f64(f64::from(frame) / f64::from(hz));
            if pack_due(interval, next, now) {
                next = pack_next(interval, next, now);
                packed += 1;
            }
        }
        packed
    }

    #[test]
    fn the_frame_rate_cap_takes_whole_frames_near_the_cap() {
        for (hz, cap, want) in [
            (60, 30, 30),
            (60, 60, 60),
            (75, 30, 30),
            (144, 30, 30),
            (144, 60, 60),
            (30, 60, 30),
        ] {
            let got = packed_in_a_second(hz, cap);
            assert!(
                got.abs_diff(want) <= 1,
                "a {hz} Hz show capped at {cap} fps packs about {want}, not {got}"
            );
        }
        assert!(
            pack_due(None, Some(Instant::now()), Instant::now()),
            "no interval packs every frame"
        );
    }

    #[test]
    fn no_cap_paces_at_the_advertised_sixty_on_a_fast_display() {
        let ask = Ask {
            kind: SenderKind::Ndi,
            source: SenderSource::Show,
            name: "x".to_owned(),
            groups: String::new(),
            fps: 0,
            sound: false,
        };
        assert_eq!(
            (1.0 / ask.interval().as_secs_f64()).round() as u32,
            60,
            "no cap means the sender's 60 fps"
        );
        let got = packed_in_a_second(144, 60);
        assert!(
            got.abs_diff(60) <= 1,
            "144 Hz with no cap packs about 60, not {got}"
        );
    }

    #[test]
    fn late_pictures_are_said_as_a_rise_and_not_more_than_every_ten_seconds() {
        let start = Instant::now();
        let mut said = (0, None);
        assert_eq!(late_to_say(0, &mut said, start), None, "none late, nothing");
        assert_eq!(late_to_say(3, &mut said, start), Some(3), "the first rise");
        let soon = start + Duration::from_secs(1);
        assert_eq!(late_to_say(9, &mut said, soon), None, "not again so soon");
        let later = start + Duration::from_secs(11);
        assert_eq!(late_to_say(9, &mut said, later), Some(6), "what came since");
        let rebuilt = start + Duration::from_secs(30);
        assert_eq!(late_to_say(2, &mut said, rebuilt), Some(2), "a new stage");
    }

    #[test]
    fn a_sender_that_failed_is_opened_again_on_the_backoff_and_said_once() -> Result<()> {
        let sent = Arc::new(AtomicUsize::new(0));
        let tries = AtomicUsize::new(0);
        let open = || -> Result<Box<dyn Sink>, Problem> {
            if tries.fetch_add(1, Ordering::SeqCst) < 3 {
                Err(Problem::new("the runtime is not up"))
            } else {
                Ok(Box::new(Counting { sent: sent.clone() }))
            }
        };
        let start = Instant::now();
        let mut backoff = Backoff::new();
        let mut note = String::from("NDI stopped: the network went");
        let mut slot: Option<Output> = None;
        // Down from the start: nothing for the first second.
        assert!(!revive(
            &mut slot,
            "show",
            &mut backoff,
            &mut note,
            start,
            open
        ));
        assert_eq!(
            tries.load(Ordering::SeqCst),
            0,
            "not tried in the frame that found it"
        );
        let mut now = start;
        let mut said = 0;
        let mut tried_at = Vec::new();
        for _ in 0..40 {
            now += Duration::from_secs(1);
            let before = tries.load(Ordering::SeqCst);
            if revive(&mut slot, "show", &mut backoff, &mut note, now, open) {
                said += 1;
            }
            if tries.load(Ordering::SeqCst) != before {
                tried_at.push((now - start).as_secs());
            }
            if slot.is_some() {
                break;
            }
        }
        assert_eq!(tried_at, [1, 3, 7, 15], "1 s, then 2, 4, 8 s apart");
        assert_eq!(said, 1, "only the recovery changes the note");
        assert!(note.is_empty(), "the note is cleared on recovery");
        let output = slot.as_mut().ok_or_else(|| anyhow!("no output"))?;
        assert_eq!(output.status(), Status::Live, "the sender is live again");
        assert_eq!(output.receivers(), Some(2), "receivers are counted again");
        assert_eq!(
            backoff.wait(),
            strobe_output::backoff::FIRST,
            "the wait starts over"
        );
        Ok(())
    }

    #[test]
    fn a_failed_sender_in_a_slot_is_reopened_in_place() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut slot = Some(Output::new("show"));
        let mut backoff = Backoff::new();
        let mut note = String::new();
        let start = Instant::now();
        revive(&mut slot, "show", &mut backoff, &mut note, start, || {
            Err(Problem::new("unused"))
        });
        let changed = revive(
            &mut slot,
            "show",
            &mut backoff,
            &mut note,
            start + Duration::from_secs(2),
            || Ok(Box::new(Counting { sent: sent.clone() }) as Box<dyn Sink>),
        );
        assert!(!changed, "no note to clear");
        assert!(!down(slot.as_ref()), "the down output is live again");
    }

    fn flagged(args: &[&str], saved: SharingPref) -> Result<crate::ui::state::SharingUi> {
        let mut argv = vec!["strobe"];
        argv.extend_from_slice(args);
        let cli = <crate::cli::Cli as clap::Parser>::try_parse_from(argv)?;
        let mut ui = crate::ui::state::SharingUi::from_saved(saved);
        apply_flags(&cli, &mut ui);
        Ok(ui)
    }

    #[test]
    fn the_old_flags_mean_what_they_did_over_an_empty_list() -> Result<()> {
        let ui = flagged(
            &[
                "--spout",
                "Mix",
                "--spout-clean",
                "Raw",
                "--ndi",
                "Net",
                "--ndi-fps",
                "30",
                "--ndi-groups",
                "stage",
                "--share-size",
                "1280x720",
            ],
            SharingPref::default(),
        )?;
        let got: Vec<_> = ui
            .live
            .senders
            .iter()
            .map(|s| (s.kind, s.source, s.name.as_str(), s.enabled, s.ndi_fps))
            .collect();
        assert_eq!(
            got,
            [
                (SenderKind::Spout, SenderSource::Show, "Mix", true, 0),
                (SenderKind::Spout, SenderSource::Clean, "Raw", true, 0),
                (SenderKind::Ndi, SenderSource::Show, "Net", true, 30),
            ],
            "the three senders the flags made"
        );
        assert_eq!(ui.live.senders[2].ndi_groups, "stage", "groups on NDI");
        assert_eq!(ui.live.size, Some([1280, 720]), "the size");
        assert!(ui.saved.senders.is_empty(), "and none of it saved");
        Ok(())
    }

    #[test]
    fn a_flag_overrides_the_saved_sender_for_the_run_and_never_the_file() -> Result<()> {
        let mut saved = list(&[
            (SenderKind::Spout, SenderSource::Show, "Saved", 0),
            (SenderKind::Ndi, SenderSource::Clean, "Clean net", 25),
            (SenderKind::Ndi, SenderSource::Show, "Main net", 60),
        ]);
        saved.senders[0].enabled = false;
        let ui = flagged(&["--spout", "Flagged", "--ndi-fps", "30"], saved.clone())?;
        assert_eq!(
            ui.live.senders.len(),
            3,
            "no extra sender: the first Spout one is used"
        );
        assert!(ui.live.senders[0].enabled, "turned on by the flag");
        assert_eq!(ui.live.senders[0].name, "Flagged", "under the flag's name");
        assert!(
            ui.live
                .senders
                .iter()
                .filter(|s| s.kind == SenderKind::Ndi)
                .all(|s| s.ndi_fps == 30),
            "--ndi-fps reaches every NDI sender for this run"
        );
        assert_eq!(ui.saved, saved, "the saved list is untouched");
        let none = flagged(&[], saved.clone())?;
        assert_eq!(none.live, saved, "no flags, no change");
        Ok(())
    }

    #[test]
    fn a_flag_with_no_room_in_the_list_is_skipped() -> Result<()> {
        let mut full = SharingPref::default();
        for id in 0..MAX_SENDERS {
            full.add(u32::try_from(id)?, SenderKind::Ndi, SenderSource::Show)?;
        }
        let ui = flagged(&["--spout", "Mix"], full.clone())?;
        assert_eq!(ui.live, full, "nothing is added past the limit");
        Ok(())
    }

    /// The sound a [`Hearer`] was lent: rate, channels, frames and samples.
    type Heard = Arc<std::sync::Mutex<Vec<(u32, u16, usize, Vec<f32>)>>>;

    /// An NDI sink that records the sound it is lent, and the receivers it
    /// says it has.
    struct Hearer {
        heard: Heard,
        receivers: Option<u32>,
        refuse: bool,
    }

    impl Sink for Hearer {
        fn send(&mut self, _pixels: Pixels<'_>) -> Result<(), Problem> {
            Ok(())
        }

        fn receivers(&self) -> Option<u32> {
            self.receivers
        }

        fn send_audio(&mut self, chunk: AudioChunk<'_>) -> Result<(), Problem> {
            if self.refuse {
                return Err(Problem::new("NDI refused 3 channels at 7 Hz"));
            }
            if let Ok(mut heard) = self.heard.lock() {
                heard.push((
                    chunk.sample_rate,
                    chunk.channels,
                    chunk.frames,
                    chunk.planar.to_vec(),
                ));
            }
            Ok(())
        }
    }

    /// A sharing with NDI senders `(name, sound)` on, each a [`Hearer`] with
    /// `receivers`; the heard record is shared by all of them.
    fn hearing_sharing(
        senders: &[(&str, bool)],
        receivers: Option<u32>,
        refuse: bool,
    ) -> Result<(Sharing, GpuShare, Heard)> {
        let heard: Heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut live = list(
            &senders
                .iter()
                .map(|(name, _)| (SenderKind::Ndi, SenderSource::Show, *name, 0))
                .collect::<Vec<_>>(),
        );
        for (sender, (_, sound)) in live.senders.iter_mut().zip(senders) {
            sender.sound = *sound;
        }
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let record = Arc::clone(&heard);
        sharing.apply_with(&live, &mut gpu, &mut move |_ask: &Ask| {
            Ok(Box::new(Hearer {
                heard: Arc::clone(&record),
                receivers,
                refuse,
            }) as Box<dyn Sink>)
        });
        for slot in &mut sharing.slots {
            slot.live = true;
            slot.receivers = slot.ndi.as_ref().and_then(Output::receivers);
        }
        Ok((sharing, gpu, heard))
    }

    fn stereo_ramp(frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|n| [n as f32, -(n as f32)]).collect()
    }

    #[test]
    fn a_sender_without_sound_costs_the_audio_input_nothing() -> Result<()> {
        let (mut sharing, _gpu, heard) = hearing_sharing(&[("Plain", false)], Some(1), false)?;
        let (tap, mut feed) = strobe_audio::capture::audio_tap_pair();
        tap.set_wanted(true);
        feed.push(&stereo_ramp(64), 2, 48_000, Instant::now());
        sharing.sound(Hearing::Tap(&tap));
        assert!(
            !tap.wanted(),
            "with no sender carrying the sound the tap is switched off"
        );
        let mut buffer = vec![0.0; MAX_CHUNK_FRAMES * MAX_CHANNELS];
        tap.set_wanted(true);
        feed.push(&stereo_ramp(64), 2, 48_000, Instant::now());
        sharing.sound(Hearing::Tap(&tap));
        assert!(
            tap.next_chunk(&mut buffer).is_some(),
            "and what was queued is left alone, not taken and thrown away"
        );
        assert!(
            heard.lock().map_err(|_| anyhow!("poisoned"))?.is_empty(),
            "nothing was handed to the sender"
        );
        assert!(
            sharing.sound_in.is_empty(),
            "no buffers were made for a show with no sound"
        );
        Ok(())
    }

    #[test]
    fn sound_reaches_the_senders_that_carry_it_planar_and_at_the_devices_own_format() -> Result<()>
    {
        let (mut sharing, _gpu, heard) = hearing_sharing(
            &[("Loud", true), ("Quiet", false), ("Loud too", true)],
            Some(1),
            false,
        )?;
        let (tap, mut feed) = strobe_audio::capture::audio_tap_pair();
        assert!(
            !sharing.sound(Hearing::Tap(&tap)),
            "nothing to say about it"
        );
        assert!(tap.wanted(), "a sender carries the sound, so the tap is on");
        feed.push(&stereo_ramp(4), 2, 44_100, Instant::now());
        sharing.sound(Hearing::Tap(&tap));
        let heard = heard.lock().map_err(|_| anyhow!("poisoned"))?;
        assert_eq!(heard.len(), 2, "two senders carry it, one does not");
        for (rate, channels, frames, planar) in heard.iter() {
            assert_eq!(
                (*rate, *channels, *frames),
                (44_100, 2, 4),
                "the device's own rate and channel count"
            );
            assert_eq!(
                planar.as_slice(),
                [0.0, 1.0, 2.0, 3.0, -0.0, -1.0, -2.0, -3.0],
                "planar: all of the left, then all of the right"
            );
        }
        Ok(())
    }

    #[test]
    fn a_sender_with_no_receiver_asks_the_input_for_nothing() -> Result<()> {
        let (mut sharing, _gpu, heard) = hearing_sharing(&[("Alone", true)], Some(0), false)?;
        let (tap, mut feed) = strobe_audio::capture::audio_tap_pair();
        tap.set_wanted(true);
        sharing.sound(Hearing::Tap(&tap));
        assert!(
            !tap.wanted(),
            "nobody is watching, so nothing is captured for it"
        );
        feed.push(&stereo_ramp(8), 2, 48_000, Instant::now());
        sharing.sound(Hearing::Tap(&tap));
        assert!(
            heard.lock().map_err(|_| anyhow!("poisoned"))?.is_empty(),
            "and nothing is sent"
        );
        Ok(())
    }

    #[test]
    fn sound_a_sender_refuses_is_counted_and_never_takes_it_down() -> Result<()> {
        let (mut sharing, _gpu, _heard) = hearing_sharing(&[("Picky", true)], Some(1), true)?;
        let (tap, mut feed) = strobe_audio::capture::audio_tap_pair();
        tap.set_wanted(true);
        feed.push(&stereo_ramp(8), 2, 48_000, Instant::now());
        sharing.sound(Hearing::Tap(&tap));
        let output = sharing
            .slots
            .first()
            .and_then(|slot| slot.ndi.as_ref())
            .ok_or_else(|| anyhow!("no output"))?;
        assert_eq!(output.sound_refused(), 8, "the refused frames are counted");
        assert_eq!(
            output.status(),
            Status::Live,
            "the stream, and its picture, carry on"
        );
        Ok(())
    }

    #[test]
    fn synthetic_audio_says_in_the_senders_line_that_it_makes_no_sound() -> Result<()> {
        let (mut sharing, _gpu, _heard) = hearing_sharing(&[("Booth", true)], Some(1), false)?;
        let changed = sharing.sound(Hearing::Silent("synthetic audio makes no sound"));
        assert!(changed, "the line changed, so Settings is told");
        let line = sharing.lines().first().ok_or_else(|| anyhow!("no line"))?;
        assert!(
            line.status
                .contains("no sound: synthetic audio makes no sound"),
            "the row says why: {:?}",
            line.status
        );
        assert!(
            !sharing.sound(Hearing::Silent("synthetic audio makes no sound")),
            "said once"
        );
        sharing.sound(Hearing::Tap(&AudioTap::idle()));
        let line = sharing.lines().first().ok_or_else(|| anyhow!("no line"))?;
        assert!(
            line.status.contains("with sound"),
            "and with an input it says it is carrying sound: {:?}",
            line.status
        );
        Ok(())
    }

    #[test]
    fn carrying_the_sound_adds_nothing_to_the_plan() {
        let now = Instant::now();
        let mut plain = live_slots(&[
            (SenderKind::Ndi, SenderSource::Show, 0),
            (SenderKind::Ndi, SenderSource::Clean, 30),
        ]);
        let mut loud = live_slots(&[
            (SenderKind::Ndi, SenderSource::Show, 0),
            (SenderKind::Ndi, SenderSource::Clean, 30),
        ]);
        for slot in &mut loud {
            slot.ask.sound = true;
        }
        assert_eq!(
            plan(&mut plain, now),
            plan(&mut loud, now),
            "the same readbacks, packs and textures with or without the sound"
        );
    }

    #[test]
    fn the_sound_switch_is_applied_in_place_and_does_not_reopen_the_stream() -> Result<()> {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut live = list(&[(SenderKind::Ndi, SenderSource::Show, "Net", 0)]);
        let mut sharing = Sharing::inline();
        let mut gpu = GpuShare::default();
        let mut opened = Vec::new();
        sharing.apply_with(&live, &mut gpu, &mut opener(&mut opened, &sent, &[]));
        assert_eq!(opened.len(), 1, "opened once");
        if let Some(sender) = live.senders.first_mut() {
            sender.sound = true;
        }
        sharing.apply_with(&live, &mut gpu, &mut opener(&mut opened, &sent, &[]));
        assert_eq!(
            opened.len(),
            1,
            "switching the sound on is not a new stream"
        );
        assert!(
            sharing.slots.first().is_some_and(|slot| slot.ask.sound),
            "but the sender now carries it"
        );
        assert_eq!(
            sharing.sound_in.len(),
            MAX_CHUNK_FRAMES * MAX_CHANNELS,
            "and its buffers were made then, not on a frame"
        );
        Ok(())
    }

    #[test]
    fn ndi_audio_switches_the_sound_on_for_the_run_and_never_in_the_file() -> Result<()> {
        let saved = list(&[
            (SenderKind::Ndi, SenderSource::Show, "Main net", 0),
            (SenderKind::Spout, SenderSource::Show, "Local", 0),
        ]);
        let ui = flagged(&["--ndi-audio"], saved.clone())?;
        assert!(
            ui.live
                .senders
                .iter()
                .filter(|s| s.kind == SenderKind::Ndi)
                .all(|s| s.sound),
            "every NDI sender carries the sound for this run"
        );
        assert!(
            ui.live
                .senders
                .iter()
                .filter(|s| s.kind == SenderKind::Spout)
                .all(|s| !s.sound),
            "Spout shares a picture only"
        );
        assert_eq!(ui.saved, saved, "and none of it is saved");
        let none = flagged(&[], saved)?;
        assert!(
            none.live.senders.iter().all(|s| !s.sound),
            "without the flag it is off"
        );
        Ok(())
    }

    /// An NDI sink whose receivers a test sets, keeping the first UYVY pair of
    /// each frame it is sent.
    struct Watched {
        receivers: Arc<AtomicUsize>,
        frames: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }

    impl Sink for Watched {
        fn send(&mut self, pixels: Pixels<'_>) -> Result<(), Problem> {
            let pair = pixels.data.get(..4).unwrap_or_default().to_vec();
            self.frames
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(pair);
            Ok(())
        }

        fn receivers(&self) -> Option<u32> {
            u32::try_from(self.receivers.load(Ordering::SeqCst)).ok()
        }
    }

    /// A receiver that comes back (or a sender switched on again) is never
    /// sent the pictures whose reads were under way when nobody was left:
    /// they are as old as the gap, and the show may be blacked out by now.
    #[test]
    fn a_receiver_that_comes_back_gets_no_picture_from_before_it_left() -> Result<()> {
        use strobe_gfx::gl::{Format, Sampling};
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let red = [255_u8, 0, 0, 255].repeat(4);
        let picture = gl
            .texture_2d(2, 2, Format::Rgba8, Sampling::LINEAR_CLAMP, Some(&red))
            .map_err(|e| anyhow!("{e}"))?;
        // Leaving: the last receiver goes, or the sender is switched off.
        for switched_off in [false, true] {
            let receivers = Arc::new(AtomicUsize::new(1));
            let frames = Arc::new(std::sync::Mutex::new(Vec::new()));
            let mut open = |_: &Ask| {
                Ok(Box::new(Watched {
                    receivers: receivers.clone(),
                    frames: frames.clone(),
                }) as Box<dyn Sink>)
            };
            // Beside it a Spout sender keeps the same stage at work.
            let mut live = list(&[
                (SenderKind::Ndi, SenderSource::Show, "Stage", 0),
                (SenderKind::Spout, SenderSource::Show, "Tex", 0),
            ]);
            let mut sharing = Sharing::inline();
            let mut gpu = GpuShare::default();
            sharing.apply_with(&live, &mut gpu, &mut open);
            let mut now = Instant::now();
            let mut run = |sharing: &mut Sharing, gpu: &mut GpuShare, black: bool| {
                for _ in 0..40 {
                    now += Duration::from_millis(20);
                    let pictures = Pictures {
                        show: &picture,
                        clean: &picture,
                        black,
                        clean_black: black,
                    };
                    sharing.frame(gpu, gl, &caps, pictures, now);
                    gl.finish();
                }
            };
            let sent = || {
                std::mem::take(
                    &mut *frames
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                )
            };
            run(&mut sharing, &mut gpu, false);
            assert!(
                sent().iter().any(|pair| pair != &[128, 16, 128, 16]),
                "the show goes out in colour while it is watched"
            );
            receivers.store(0, Ordering::SeqCst);
            if switched_off {
                live.senders[0].enabled = false;
                sharing.apply_with(&live, &mut gpu, &mut open);
            }
            run(&mut sharing, &mut gpu, false);
            let _ = sent();
            receivers.store(1, Ordering::SeqCst);
            if switched_off {
                live.senders[0].enabled = true;
                sharing.apply_with(&live, &mut gpu, &mut open);
            }
            run(&mut sharing, &mut gpu, true);
            let after = sent();
            assert!(!after.is_empty(), "frames go out again");
            assert!(
                after.iter().all(|pair| pair == &[128, 16, 128, 16]),
                "switched off {switched_off}: only black, for the show is blacked out: {:?}",
                after.get(..3)
            );
        }
        Ok(())
    }

    /// A sender capped far below the display's rate is sent no picture after
    /// the show went dark, its first frame after the lights come back is
    /// not two of its own late, and the clean picture is not blacked out
    /// (M-13, D1180).
    #[test]
    fn a_capped_senders_next_frame_after_a_blackout_is_black() -> Result<()> {
        use strobe_gfx::gl::{Format, Sampling};
        const BLACK: [u8; 4] = [128, 16, 128, 16];
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let red = [255_u8, 0, 0, 255].repeat(4);
        let picture = gl
            .texture_2d(2, 2, Format::Rgba8, Sampling::LINEAR_CLAMP, Some(&red))
            .map_err(|e| anyhow!("{e}"))?;
        // 15 fps on a 60 Hz display, alone and beside a 60 fps sender that
        // keeps the same readback busy. The blackout comes at each of the
        // four frames there are between two of the sender's.
        for beside in [false, true] {
            for offset in 0..4 {
                let feeds: [Arc<std::sync::Mutex<Vec<Vec<u8>>>>; 2] = Default::default();
                let mut open = |ask: &Ask| {
                    Ok(Box::new(Watched {
                        receivers: Arc::new(AtomicUsize::new(1)),
                        frames: feeds[ask.source.index()].clone(),
                    }) as Box<dyn Sink>)
                };
                let live = list(&[
                    (SenderKind::Ndi, SenderSource::Show, "Slow", 15),
                    (SenderKind::Ndi, SenderSource::Clean, "Clean", 15),
                ]);
                let mut sharing = Sharing::inline();
                let mut gpu = GpuShare::default();
                sharing.apply_with(&live, &mut gpu, &mut open);
                if beside {
                    // Its frames are not kept: only the slow one is judged.
                    let mut ask = sharing.slots[0].ask.clone();
                    ask.fps = 60;
                    let mut fast = Slot::new(9, ask);
                    let sink = Watched {
                        receivers: Arc::new(AtomicUsize::new(1)),
                        frames: Arc::default(),
                    };
                    fast.ndi = Some(Output::open("Fast", Box::new(sink)));
                    sharing.slots.push(fast);
                }
                let mut now = Instant::now();
                let mut run = |frames: usize, black: bool| {
                    for _ in 0..frames {
                        now += Duration::from_micros(16_667);
                        let pictures = Pictures {
                            show: &picture,
                            clean: &picture,
                            black,
                            clean_black: false,
                        };
                        sharing.frame(&mut gpu, gl, &caps, pictures, now);
                        gl.finish();
                    }
                    [0, 1].map(|feed: usize| {
                        std::mem::take(
                            &mut *feeds[feed]
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner),
                        )
                    })
                };
                let case = format!("beside {beside}, offset {offset}");
                let [lit, _] = run(40 + offset, false);
                assert!(lit.len() >= 9, "{case}: 15 fps goes out: {}", lit.len());
                assert!(lit.iter().all(|pair| *pair != BLACK), "{case}: in colour");
                let [dark, clean] = run(12, true);
                assert!(dark.len() >= 3, "{case}: still 15 fps: {}", dark.len());
                assert!(
                    dark.iter().all(|pair| *pair == BLACK),
                    "{case}: black from the first frame: {dark:?}"
                );
                assert!(
                    !clean.is_empty() && clean.iter().all(|pair| *pair != BLACK),
                    "{case}: the clean picture stays: {clean:?}"
                );
                // The first of its frames drawn in the light is at most four
                // display frames off, and arrives with the frame after.
                let [back, _] = run(6, false);
                assert!(
                    back.iter().any(|pair| *pair != BLACK),
                    "{case}: the picture is back within 100 ms: {back:?}"
                );
            }
        }
        Ok(())
    }

    /// A sink that keeps what it was sent: the frames, and the textures by
    /// name.
    struct Kept {
        frames: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
        textures: Arc<std::sync::Mutex<Vec<u32>>>,
    }

    impl Sink for Kept {
        fn send(&mut self, pixels: Pixels<'_>) -> Result<(), Problem> {
            assert!(pixels.is_whole(), "the whole of a frame");
            self.frames
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(pixels.data.to_vec());
            Ok(())
        }

        fn send_texture(&mut self, texture: SharedTexture) -> Result<(), Problem> {
            self.textures
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(texture.id);
            Ok(())
        }
    }

    /// What a [`Kept`] was sent since the last call.
    fn kept<T>(sent: &std::sync::Mutex<Vec<T>>) -> Vec<T> {
        std::mem::take(
            &mut *sent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// With no stage, or one that cannot take the size, a dark show still
    /// sends black to Spout and to NDI, and not the picture (D1180).
    #[test]
    fn a_blackout_with_a_failed_stage_sends_black_and_no_picture() -> Result<()> {
        use strobe_gfx::gl::{Format, Sampling};
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let red = [255_u8, 0, 0, 255].repeat(4);
        let picture = gl
            .texture_2d(2, 2, Format::Rgba8, Sampling::LINEAR_CLAMP, Some(&red))
            .map_err(|e| anyhow!("{e}"))?;
        for resize_fails in [false, true] {
            // `late`: it fails once the show is dark, with reads under way.
            for late in [false, true] {
                let case = format!("resize {resize_fails}, late {late}");
                let frames = Arc::new(std::sync::Mutex::new(Vec::new()));
                let textures = Arc::new(std::sync::Mutex::new(Vec::new()));
                let mut open = |_: &Ask| {
                    Ok(Box::new(Kept {
                        frames: frames.clone(),
                        textures: textures.clone(),
                    }) as Box<dyn Sink>)
                };
                let live = list(&[
                    (SenderKind::Ndi, SenderSource::Show, "Stage", 60),
                    (SenderKind::Spout, SenderSource::Show, "Tex", 0),
                ]);
                let mut sharing = Sharing::inline();
                let mut gpu = GpuShare::default();
                sharing.apply_with(&live, &mut gpu, &mut open);
                let mut now = Instant::now();
                let mut run = |sharing: &mut Sharing, gpu: &mut GpuShare, black: bool| {
                    for _ in 0..6 {
                        now += Duration::from_millis(20);
                        let pictures = Pictures {
                            show: &picture,
                            clean: &picture,
                            black,
                            clean_black: false,
                        };
                        sharing.frame(gpu, gl, &caps, pictures, now);
                        gl.finish();
                    }
                };
                let fail = |sharing: &mut Sharing, gpu: &mut GpuShare| {
                    if resize_fails {
                        // No driver takes a side this long.
                        sharing.size = Some([1 << 24, 16]);
                    } else {
                        gpu.stages = [None, None];
                        gpu.stage_failed = true;
                    }
                };
                if !late {
                    // One lit frame first, as the black is made with the stage.
                    run(&mut sharing, &mut gpu, false);
                    fail(&mut sharing, &mut gpu);
                }
                run(&mut sharing, &mut gpu, false);
                if late {
                    fail(&mut sharing, &mut gpu);
                }
                drop((kept(&frames), kept(&textures)));
                run(&mut sharing, &mut gpu, true);
                if resize_fails {
                    assert!(sharing.failed_size[0].is_some(), "{case}: it did fail");
                }
                let sent = kept(&frames);
                assert_eq!(sent.len(), 6, "{case}: NDI goes on at its rate");
                assert!(
                    sent.iter().all(|data| data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|p| *p == [128, 16, 128, 16])),
                    "{case}: every NDI frame is black"
                );
                let dark = gpu.dark.as_ref().ok_or_else(|| anyhow!("black is ready"))?;
                let shared = kept(&textures);
                assert_eq!(shared, vec![dark.share().id; 6], "{case}: Spout gets black");
                let fbo = gl.framebuffer(dark).map_err(|e| anyhow!("{e}"))?;
                let pixels = gl.read_rgba8(&fbo, 64, 36);
                assert!(
                    pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|p| *p == [0, 0, 0, 255]),
                    "{case}: which is black"
                );
            }
        }
        Ok(())
    }

    /// What the fake NDI runtime saw, for the tests of the senders' thread.
    #[derive(Default)]
    struct Seen {
        /// The names opened, in order.
        opened: std::sync::Mutex<Vec<String>>,
        /// The names closed, and whether that was on the thread that let go.
        closed: std::sync::Mutex<Vec<(String, std::thread::ThreadId)>>,
        /// The first UYVY pair of each frame sent.
        frames: std::sync::Mutex<Vec<Vec<u8>>>,
    }

    fn held<T>(lock: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A sender of the fake runtime.
    struct Told {
        name: String,
        seen: Arc<Seen>,
    }

    impl Sink for Told {
        fn send(&mut self, pixels: Pixels<'_>) -> Result<(), Problem> {
            held(&self.seen.frames).push(pixels.data.get(..4).unwrap_or_default().to_vec());
            Ok(())
        }
    }

    impl Drop for Told {
        fn drop(&mut self) {
            held(&self.seen.closed).push((self.name.clone(), std::thread::current().id()));
        }
    }

    /// A [`Sharing`] whose NDI runtime is a fake that takes as long to open
    /// a sender as the test likes: each open waits for one `()` on the
    /// channel returned, and fails for a name that starts with `bad`.
    fn slow_runtime() -> (Sharing, std::sync::mpsc::Sender<()>, Arc<Seen>) {
        let seen = Arc::new(Seen::default());
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Mutex::new(gate);
        let on_thread = Arc::clone(&seen);
        let open: NdiOpen = Arc::new(move |ask: &Ask| {
            let _ = held(&gate).recv();
            if ask.name.starts_with("bad") {
                return Err(Problem::new(format!("{} would not start", ask.name)));
            }
            held(&on_thread.opened).push(ask.name.clone());
            Ok(Box::new(Told {
                name: ask.name.clone(),
                seen: Arc::clone(&on_thread),
            }) as Box<dyn Sink>)
        });
        (Sharing::with_door(Some(Door::new(open))), release, seen)
    }

    /// Waits for the senders' thread to have done all it was asked.
    fn settled(sharing: &Sharing) -> Result<()> {
        let done = sharing
            .door
            .as_ref()
            .is_some_and(|door| door.settle_within(Duration::from_secs(20)));
        if done {
            Ok(())
        } else {
            Err(anyhow!("the senders' thread did not finish"))
        }
    }

    fn no_spout(_: &Ask) -> Result<Box<dyn Sink>, Problem> {
        Err(Problem::new("no Spout in this test"))
    }

    fn ndi_of(sharing: &Sharing, at: usize) -> Option<Status> {
        sharing
            .slots
            .get(at)
            .and_then(|slot| slot.ndi.as_ref())
            .map(Output::status)
    }

    /// The NDI runtime's time is not the frame's: asking for a sender comes
    /// straight back, the row says it is opening, and the sender is taken in
    /// on the frame after it is ready (M-14, D1214).
    #[test]
    fn an_ndi_sender_opens_off_the_frame_and_arrives_when_it_is_ready() -> Result<()> {
        let (mut sharing, release, seen) = slow_runtime();
        let mut gpu = GpuShare::default();
        let live = list(&[(SenderKind::Ndi, SenderSource::Show, "Stage", 0)]);
        let began = Instant::now();
        assert!(
            sharing.apply_with(&live, &mut gpu, &mut no_spout),
            "the list changed"
        );
        let now = Instant::now();
        assert!(!sharing.arrivals(now), "nothing has arrived");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the frame did not wait for a runtime that has not answered"
        );
        assert_eq!(
            sharing.lines().first().map(|line| line.status.as_str()),
            Some("Opening"),
            "the row says what is going on"
        );
        assert_eq!(ndi_of(&sharing, 0), None, "no sender yet");
        // A frame that asks again while it opens asks for nothing new.
        assert!(!sharing.revive(&mut gpu, now + Duration::from_secs(60), &mut no_spout));

        release.send(()).map_err(|e| anyhow!("{e}"))?;
        settled(&sharing)?;
        assert!(
            sharing.arrivals(now),
            "the sender arrives, and the row changes"
        );
        assert_eq!(ndi_of(&sharing, 0), Some(Status::Live), "and is live");
        assert_eq!(*held(&seen.opened), ["Stage"], "opened once");
        Ok(())
    }

    /// A sender switched off, or renamed, while it opens is never taken in:
    /// it is closed, off the frame, and the one asked for under the new name
    /// is the one that sends.
    #[test]
    fn a_sender_switched_off_or_renamed_while_it_opens_is_closed_and_not_used() -> Result<()> {
        let here = std::thread::current().id();
        // Switched off.
        let (mut sharing, release, seen) = slow_runtime();
        let mut gpu = GpuShare::default();
        let mut live = list(&[(SenderKind::Ndi, SenderSource::Show, "Stage", 0)]);
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        live.senders[0].enabled = false;
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        release.send(()).map_err(|e| anyhow!("{e}"))?;
        settled(&sharing)?;
        sharing.discard_arrivals();
        settled(&sharing)?;
        assert!(sharing.slots.is_empty(), "nothing is on");
        let closed = held(&seen.closed).clone();
        assert_eq!(closed.len(), 1, "the sender that arrived late was closed");
        assert!(
            closed
                .iter()
                .all(|(name, thread)| name == "Stage" && *thread != here),
            "by the senders' thread, not by the frame: {closed:?}"
        );

        // Renamed.
        let (mut sharing, release, seen) = slow_runtime();
        let mut live = list(&[(SenderKind::Ndi, SenderSource::Show, "Stage", 0)]);
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        live.senders[0].name = "Booth".to_owned();
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        for _ in 0..2 {
            release.send(()).map_err(|e| anyhow!("{e}"))?;
        }
        settled(&sharing)?;
        let now = Instant::now();
        sharing.arrivals(now);
        settled(&sharing)?;
        assert_eq!(
            ndi_of(&sharing, 0),
            Some(Status::Live),
            "the renamed sender is on"
        );
        assert_eq!(*held(&seen.opened), ["Stage", "Booth"], "both were opened");
        let closed = held(&seen.closed).clone();
        assert!(
            matches!(closed.as_slice(), [(name, thread)] if name == "Stage" && *thread != here),
            "and only the old name's was closed, off the frame: {closed:?}"
        );
        // Quitting lets go of the one that is live, off the frame too.
        drop(sharing);
        let closed = held(&seen.closed).clone();
        assert!(
            matches!(closed.as_slice(), [_, (name, thread)] if name == "Booth" && *thread != here),
            "closed at the end: {closed:?}"
        );
        Ok(())
    }

    /// Switched off and on again while it opens: the sender on its way is
    /// the one used. A second one opened under the same name would be
    /// refused by the runtime, or fight the first.
    #[test]
    fn a_sender_asked_for_again_while_it_opens_takes_the_one_on_its_way() -> Result<()> {
        let (mut sharing, release, seen) = slow_runtime();
        let mut gpu = GpuShare::default();
        let mut live = list(&[(SenderKind::Ndi, SenderSource::Show, "Stage", 0)]);
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        for enabled in [false, true] {
            live.senders[0].enabled = enabled;
            sharing.apply_with(&live, &mut gpu, &mut no_spout);
        }
        // Were a second open under way, this would let only one of them go.
        release.send(()).map_err(|e| anyhow!("{e}"))?;
        settled(&sharing)?;
        assert!(sharing.arrivals(Instant::now()), "it arrives");
        assert_eq!(ndi_of(&sharing, 0), Some(Status::Live), "and is used");
        assert_eq!(*held(&seen.opened), ["Stage"], "opened once");
        assert!(held(&seen.closed).is_empty(), "and nothing was closed");
        Ok(())
    }

    /// A sender the runtime refuses says why in its row, and is asked for
    /// again on the backoff, off the frame as the first time.
    #[test]
    fn a_sender_the_runtime_refuses_says_so_and_is_tried_again_off_the_frame() -> Result<()> {
        let (mut sharing, release, seen) = slow_runtime();
        let mut gpu = GpuShare::default();
        let mut live = list(&[(SenderKind::Ndi, SenderSource::Show, "bad name", 0)]);
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        release.send(()).map_err(|e| anyhow!("{e}"))?;
        settled(&sharing)?;
        let start = Instant::now();
        assert!(sharing.arrivals(start), "the refusal arrives");
        sharing.refresh();
        assert_eq!(
            sharing.lines().first().map(|line| line.note.as_str()),
            Some("bad name would not start"),
            "and is the row's note"
        );
        // The backoff: nothing at once, a try a second later, which fails
        // without a word, and waits twice as long.
        assert!(
            !sharing.revive(&mut gpu, start, &mut no_spout),
            "the wait starts"
        );
        let later = start + Duration::from_secs(2);
        sharing.revive(&mut gpu, later, &mut no_spout);
        assert!(
            sharing.slots.first().is_some_and(|slot| slot.opening),
            "a try is under way"
        );
        release.send(()).map_err(|e| anyhow!("{e}"))?;
        settled(&sharing)?;
        assert!(!sharing.arrivals(later), "a second refusal is silent");
        assert_eq!(
            sharing.slots.first().map(|slot| slot.backoff.wait()),
            Some(strobe_output::backoff::FIRST * 2),
            "and the next try is further off"
        );
        // Renamed to one the runtime takes: opened, and the note is gone.
        live.senders[0].name = "Stage".to_owned();
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        release.send(()).map_err(|e| anyhow!("{e}"))?;
        settled(&sharing)?;
        assert!(sharing.arrivals(later), "it arrives");
        sharing.refresh();
        assert_eq!(
            sharing.lines().first().map(|line| line.note.as_str()),
            Some(""),
            "no note is left"
        );
        assert_eq!(*held(&seen.opened), ["Stage"], "the one that could open");
        Ok(())
    }

    /// The show goes dark while a sender is still opening: when it arrives,
    /// the first picture it sends is black, never one from before (D1180).
    #[test]
    fn a_sender_that_arrives_during_a_blackout_sends_black_from_its_first_frame() -> Result<()> {
        use strobe_gfx::gl::{Format, Sampling};
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let red = [255_u8, 0, 0, 255].repeat(4);
        let picture = gl
            .texture_2d(2, 2, Format::Rgba8, Sampling::LINEAR_CLAMP, Some(&red))
            .map_err(|e| anyhow!("{e}"))?;
        let (mut sharing, release, seen) = slow_runtime();
        let mut gpu = GpuShare::default();
        let live = list(&[(SenderKind::Ndi, SenderSource::Show, "Stage", 0)]);
        sharing.apply_with(&live, &mut gpu, &mut no_spout);
        let mut now = Instant::now();
        let mut run = |sharing: &mut Sharing, gpu: &mut GpuShare, black: bool| {
            for _ in 0..40 {
                now += Duration::from_millis(20);
                let pictures = Pictures {
                    show: &picture,
                    clean: &picture,
                    black,
                    clean_black: black,
                };
                sharing.frame(gpu, gl, &caps, pictures, now);
                gl.finish();
            }
        };
        // In colour while it opens: frames go on, and nothing is sent.
        run(&mut sharing, &mut gpu, false);
        assert!(
            held(&seen.frames).is_empty(),
            "there is no sender to send to"
        );
        // Dark, and then it arrives.
        run(&mut sharing, &mut gpu, true);
        release.send(()).map_err(|e| anyhow!("{e}"))?;
        settled(&sharing)?;
        run(&mut sharing, &mut gpu, true);
        let sent = held(&seen.frames).clone();
        assert!(!sent.is_empty(), "the sender sends once it is here");
        assert!(
            sent.iter().all(|pair| pair == &[128, 16, 128, 16]),
            "only black: {:?}",
            sent.get(..3)
        );
        Ok(())
    }
}
