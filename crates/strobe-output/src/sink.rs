// ============================================================================
// Module:       strobe_output::sink
// Description:  The sender seam: one `Sink` per destination, and `Output`,
//               which owns one, sends frames to it and takes it down once
//               when it fails.
//
// Dependencies: log; crate::frame (Pixels), crate::texture
// ============================================================================

//! The sender seam.
//!
//! A [`Sink`] is one destination (an NDI stream, a Spout sender, a file in a
//! test). [`Output`] owns the current one, sends frames to it and, when it
//! fails, drops it and remembers why. Dropping it is the whole recovery: an
//! NDI sender that lost the runtime, or a Spout sender created before a
//! display existed, is gone from the network and a fresh one is what starts
//! it again. Building that fresh one is the host's job, because only the
//! host knows the name and the options; [`Output::reopen`] takes it.
//!
//! The rules here are the show's, not the sender's: a failure is said once
//! and never stops the frame, and a frame that goes nowhere costs a log line
//! per outage and nothing else.

use crate::audio::AudioChunk;
use crate::frame::Pixels;
use crate::texture::SharedTexture;

/// Why a sink could not send. The wording is for a person reading the
/// console or the failure record, and the app acts on none of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// What went wrong, in a sentence.
    pub note: String,
}

impl Problem {
    /// A problem described by `note`.
    pub fn new(note: impl Into<String>) -> Self {
        Self { note: note.into() }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.note)
    }
}

impl std::error::Error for Problem {}

/// One destination for finished frames.
///
/// `send` is called on the render thread once a frame, so it must not block
/// for long and must not allocate in steady state; the backends queue a copy
/// into the sender's own storage.
pub trait Sink: Send + 'static {
    /// Hands `frame` over. An error takes the sink down
    /// ([`Output::show`] drops it), so a failure is not reported twice and
    /// is not retried against the same broken sender.
    fn send(&mut self, pixels: Pixels<'_>) -> Result<(), Problem>;

    /// Hands over the renderer's texture instead of pixels, for a
    /// destination that shares GPU memory (Spout). The default refuses, so a
    /// frame-only sender is never handed a handle it cannot use.
    fn send_texture(&mut self, _texture: SharedTexture) -> Result<(), Problem> {
        Err(Problem::new(
            "this destination takes frames of pixels, not a texture",
        ))
    }

    /// How many receivers are connected, for a destination that can tell
    /// (NDI can; Spout cannot). A host skips the work of a frame nobody is
    /// watching when this is `Some(0)`.
    fn receivers(&self) -> Option<u32> {
        None
    }

    /// Tells a destination that carries a frame rate the rate to send at,
    /// in frames a second (0 for 60), without opening it again. The default
    /// does nothing: only NDI says a rate, and it says it on every frame.
    fn set_rate(&mut self, _fps: u32) {}

    /// Hands over a piece of sound, for a destination that carries it (NDI).
    /// The default takes none, and says so: Spout shares a picture only.
    /// A refusal here never takes the sink down ([`Output::show_audio`]):
    /// sound that cannot go is dropped and counted, and the picture goes on.
    fn send_audio(&mut self, _chunk: AudioChunk<'_>) -> Result<(), Problem> {
        Err(Problem::new("this destination carries no sound"))
    }

    /// Releases the destination now, on the thread that owns it.
    ///
    /// Dropping does the same, so a backend whose release has to happen on a
    /// particular thread implements this and leaves its `Drop` empty.
    fn close(&mut self) {}
}

/// What [`Output::show`] did with a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The sink took it.
    Sent,
    /// There is no sink: it failed earlier, or was never opened.
    Nothing,
}

/// Whether an output is sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// A sink is open.
    Live,
    /// No sink: it failed, and [`Output::reopen`] has not replaced it.
    Down,
    /// Closed by the host, on purpose.
    Stopped,
}

/// One destination, with the show's failure policy around it.
pub struct Output {
    name: String,
    sink: Option<Box<dyn Sink>>,
    status: Status,
    /// Why the sink failed, kept after it is dropped.
    reason: Option<String>,
    sent: u64,
    dropped: u64,
    /// Samples a channel handed to the sink as sound.
    sound_sent: u64,
    /// Sound the sink would not take, in samples a channel.
    sound_refused: u64,
}

impl Output {
    /// An output named `name` with no sink yet, as the show starts before
    /// the destination is chosen.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sink: None,
            status: Status::Down,
            reason: None,
            sent: 0,
            dropped: 0,
            sound_sent: 0,
            sound_refused: 0,
        }
    }

    /// An output that sends to `sink` from the next frame.
    pub fn open(name: impl Into<String>, sink: Box<dyn Sink>) -> Self {
        Self {
            name: name.into(),
            sink: Some(sink),
            status: Status::Live,
            reason: None,
            sent: 0,
            dropped: 0,
            sound_sent: 0,
            sound_refused: 0,
        }
    }

    /// The name a receiver sees.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is sending.
    pub fn status(&self) -> Status {
        self.status
    }

    /// Why the last sink failed, if one has.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// How many receivers the sink says are connected, when it can tell.
    pub fn receivers(&self) -> Option<u32> {
        self.sink.as_ref().and_then(|sink| sink.receivers())
    }

    /// Changes the frame rate the sink advertises, without closing it.
    pub fn set_rate(&mut self, fps: u32) {
        if let Some(sink) = self.sink.as_mut() {
            sink.set_rate(fps);
        }
    }

    /// Frames a sink took.
    pub fn sent(&self) -> u64 {
        self.sent
    }

    /// Frames that went nowhere after the sink was taken down, or before one
    /// was opened.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Hands one frame to the sink.
    ///
    /// A failing sink is closed, dropped and said once; the frame is
    /// dropped, not queued, so a slow or broken destination can never
    /// back up inside the show.
    pub fn show(&mut self, pixels: Pixels<'_>) -> Outcome {
        let Some(sink) = self.sink.as_mut() else {
            self.dropped += 1;
            return Outcome::Nothing;
        };
        match sink.send(pixels) {
            Ok(()) => {
                self.sent += 1;
                Outcome::Sent
            }
            Err(problem) => {
                self.dropped += 1;
                self.take_down(&problem.note);
                Outcome::Nothing
            }
        }
    }

    /// Hands one piece of sound to the sink. Unlike a picture, sound that
    /// cannot go never takes the sink down: a chunk the sender refuses (a
    /// rate the runtime will not carry) is dropped and counted, and the
    /// stream, its picture and the next chunk carry on (D1100). Nothing
    /// happens while there is no sink.
    pub fn show_audio(&mut self, chunk: AudioChunk<'_>) -> Outcome {
        let Some(sink) = self.sink.as_mut() else {
            return Outcome::Nothing;
        };
        let frames = chunk.frames as u64;
        match sink.send_audio(chunk) {
            Ok(()) => {
                self.sound_sent += frames;
                Outcome::Sent
            }
            Err(_) => {
                self.sound_refused += frames;
                Outcome::Nothing
            }
        }
    }

    /// Samples a channel handed to the sink as sound.
    pub fn sound_sent(&self) -> u64 {
        self.sound_sent
    }

    /// Samples a channel of sound the sink would not take.
    pub fn sound_refused(&self) -> u64 {
        self.sound_refused
    }

    /// Hands one texture to the sink, for a destination that shares GPU
    /// memory. The same policy as [`Self::show`]: a failure takes the sink
    /// down, and a frame that cannot go is counted, never queued.
    pub fn show_texture(&mut self, texture: SharedTexture) -> Outcome {
        let Some(sink) = self.sink.as_mut() else {
            self.dropped += 1;
            return Outcome::Nothing;
        };
        match sink.send_texture(texture) {
            Ok(()) => {
                self.sent += 1;
                Outcome::Sent
            }
            Err(problem) => {
                self.dropped += 1;
                self.take_down(&problem.note);
                Outcome::Nothing
            }
        }
    }

    /// Replaces a failed or stopped sink with `sink`, so the next frame goes
    /// out again. Nothing happens while a sink is live: one sender at a time
    /// or two of the same name fight over the receiver. A sink turned away is
    /// closed here, on the caller's thread, as every other sink this type
    /// lets go of is: a backend may leave its `Drop` empty and release only
    /// in [`Sink::close`].
    pub fn reopen(&mut self, mut sink: Box<dyn Sink>) -> bool {
        if self.status == Status::Live {
            sink.close();
            return false;
        }
        self.sink = Some(sink);
        self.status = Status::Live;
        self.reason = None;
        true
    }

    /// Closes the sink because the host asked, which is not a failure: the
    /// reason stays empty and no log line is written.
    pub fn shut(&mut self) {
        if let Some(mut sink) = self.sink.take() {
            sink.close();
        }
        self.status = Status::Stopped;
        self.reason = None;
    }

    /// Closes the sink and records why.
    fn take_down(&mut self, reason: &str) {
        log::warn!(
            "output {:?} stopped: {reason}; the picture stops being shared until it is reopened (D570)",
            self.name
        );
        if let Some(mut sink) = self.sink.take() {
            sink.close();
        }
        self.status = Status::Down;
        self.reason = Some(reason.to_owned());
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Some(mut sink) = self.sink.take() {
            sink.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Frame;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A sink that records frames, and starts failing after `fail_after`.
    struct Fake {
        sent: Arc<AtomicUsize>,
        closes: Arc<AtomicUsize>,
        fail_after: usize,
    }

    impl Sink for Fake {
        fn send(&mut self, _pixels: Pixels<'_>) -> Result<(), Problem> {
            if self.sent.load(Ordering::SeqCst) >= self.fail_after {
                return Err(Problem::new("the fake said no"));
            }
            self.sent.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn close(&mut self) {
            self.closes.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn frame() -> Frame {
        Frame {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        }
    }

    fn fake(sent: &Arc<AtomicUsize>, closes: &Arc<AtomicUsize>, fail_after: usize) -> Box<Fake> {
        Box::new(Fake {
            sent: sent.clone(),
            closes: closes.clone(),
            fail_after,
        })
    }

    #[test]
    fn frames_go_to_a_live_sink_and_are_counted() {
        let sent = Arc::new(AtomicUsize::new(0));
        let closes = Arc::new(AtomicUsize::new(0));
        let mut output = Output::open("test", fake(&sent, &closes, usize::MAX));
        for _ in 0..3 {
            assert_eq!(
                output.show(frame().pixels()),
                Outcome::Sent,
                "the sink takes it"
            );
        }
        assert_eq!(output.sent(), 3, "three frames went out");
        assert_eq!(output.dropped(), 0, "none were lost");
        assert_eq!(output.status(), Status::Live, "still live");
        assert_eq!(closes.load(Ordering::SeqCst), 0, "nothing was closed");
    }

    #[test]
    fn a_failure_takes_the_sink_down_once_and_drops_frames_after_it() {
        let sent = Arc::new(AtomicUsize::new(0));
        let closes = Arc::new(AtomicUsize::new(0));
        let mut output = Output::open("test", fake(&sent, &closes, 2));
        assert_eq!(
            output.show(frame().pixels()),
            Outcome::Sent,
            "the first frame"
        );
        assert_eq!(output.show(frame().pixels()), Outcome::Sent, "the second");
        assert_eq!(
            output.show(frame().pixels()),
            Outcome::Nothing,
            "the failure"
        );
        assert_eq!(output.status(), Status::Down, "it is down");
        assert_eq!(
            output.reason(),
            Some("the fake said no"),
            "the reason is kept after the sink is gone"
        );
        assert_eq!(closes.load(Ordering::SeqCst), 1, "it was closed once");
        assert_eq!(
            output.show(frame().pixels()),
            Outcome::Nothing,
            "nothing after"
        );
        assert_eq!(output.dropped(), 2, "both lost frames were counted");
        assert_eq!(closes.load(Ordering::SeqCst), 1, "and never closed twice");
    }

    #[test]
    fn reopening_replaces_a_failed_sink_and_never_a_live_one() {
        let sent = Arc::new(AtomicUsize::new(0));
        let closes = Arc::new(AtomicUsize::new(0));
        let mut output = Output::new("test");
        assert_eq!(output.status(), Status::Down, "nothing opened yet");
        assert!(
            output.reopen(fake(&sent, &closes, 1)),
            "a down output takes a sink"
        );
        assert!(
            !output.reopen(fake(&sent, &closes, 1)),
            "a live one does not"
        );
        assert_eq!(output.show(frame().pixels()), Outcome::Sent, "and it sends");
        assert_eq!(
            output.show(frame().pixels()),
            Outcome::Nothing,
            "then fails"
        );
        assert!(
            output.reopen(fake(&sent, &closes, usize::MAX)),
            "a failed one is replaced"
        );
        assert_eq!(output.reason(), None, "the old reason is gone");
        assert_eq!(
            output.show(frame().pixels()),
            Outcome::Sent,
            "and pictures flow"
        );
    }

    #[test]
    fn a_sink_turned_away_by_a_live_output_is_closed() {
        let sent = Arc::new(AtomicUsize::new(0));
        let live_closes = Arc::new(AtomicUsize::new(0));
        let spare_closes = Arc::new(AtomicUsize::new(0));
        let mut output = Output::open("test", fake(&sent, &live_closes, usize::MAX));
        assert!(
            !output.reopen(fake(&sent, &spare_closes, usize::MAX)),
            "a live output keeps its sink"
        );
        assert_eq!(
            spare_closes.load(Ordering::SeqCst),
            1,
            "the sink it turned away was closed, not only dropped"
        );
        assert_eq!(
            live_closes.load(Ordering::SeqCst),
            0,
            "and the live one was left alone"
        );
        assert_eq!(output.show(frame().pixels()), Outcome::Sent, "still sends");
    }

    #[test]
    fn shutting_closes_on_purpose_and_is_not_a_failure() {
        let sent = Arc::new(AtomicUsize::new(0));
        let closes = Arc::new(AtomicUsize::new(0));
        let mut output = Output::open("test", fake(&sent, &closes, usize::MAX));
        output.shut();
        assert_eq!(output.status(), Status::Stopped, "stopped, not down");
        assert_eq!(output.reason(), None, "no failure to report");
        assert_eq!(closes.load(Ordering::SeqCst), 1, "the sink was closed");
        assert_eq!(
            output.show(frame().pixels()),
            Outcome::Nothing,
            "and sends nothing"
        );
        drop(output);
        assert_eq!(
            closes.load(Ordering::SeqCst),
            1,
            "dropping a shut output closes nothing twice"
        );
    }

    #[test]
    fn dropping_an_open_output_closes_its_sink() {
        let sent = Arc::new(AtomicUsize::new(0));
        let closes = Arc::new(AtomicUsize::new(0));
        let output = Output::open("test", fake(&sent, &closes, usize::MAX));
        drop(output);
        assert_eq!(
            closes.load(Ordering::SeqCst),
            1,
            "a sender never outlives its output"
        );
    }
}
