// ============================================================================
// Module:       strobe_audio::capture::tap
// Description:  The audio tap: what the capture device hears, every channel
//               at the device's own rate, handed to a sender (NDI) through
//               pre-allocated lock-free rings that drop when full.
//
// Dependencies: rtrb
// ============================================================================

//! The audio tap (D1100, backlog M-06).
//!
//! The analyser reads one mono mix. A sender that carries the sound (NDI)
//! wants what the capture stream delivers: every channel at the stream's
//! sample rate. Linux sound-server monitors are converted to stereo at
//! 48 kHz by the server before reaching this tap (D1363).
//!
//! ```text
//! audio callback --ring (per device)--> worker --chunk rings--> frame thread
//! (interleaved f32)                     (10 ms)                 (AudioTap)
//! ```
//!
//! - **The callback does nothing until someone asks.** [`AudioTap::set_wanted`]
//!   is one atomic the callback checks; while it is false the callback pushes
//!   nothing and counts nothing. With it true, the callback converts to `f32`
//!   and pushes the interleaved samples into a ring made when the device
//!   opened. It takes no lock and allocates nothing. If the ring cannot take
//!   the whole buffer, the buffer is dropped and counted ([`AudioTap::dropped`]);
//!   it never waits.
//! - **The worker re-cuts the samples into chunks.** Each chunk is at most
//!   [`MAX_CHUNK_FRAMES`] frames, carries its own sample rate and channel
//!   count, and is queued as a header and its samples in two rings made once
//!   when capture starts. A device that changes (another rate, another channel
//!   count, a replug) simply makes chunks with another format; nothing is
//!   resized or reallocated. A chunk the rings cannot hold is dropped and
//!   counted.
//! - **The frame thread reads the chunks.** [`AudioTap::next_chunk`] takes the
//!   oldest chunk into a buffer the caller owns. It never blocks: if the lock
//!   is not free (it is only ever taken here) or no chunk is waiting, it
//!   returns `None`.
//!
//! Each chunk is stamped with the instant its first sample was captured,
//! estimated from the moment the worker read it, so a sender can give audio
//! and picture one clock (D1101).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

/// Channels the tap carries; a device with more has its first sixteen sent.
pub const MAX_CHANNELS: usize = 16;

/// The most frames (samples a channel) in one chunk. At 48 kHz that is about
/// 85 ms, far more than the worker's 10 ms pass produces; it bounds the
/// buffer a reader needs: [`MAX_CHUNK_FRAMES`] times [`MAX_CHANNELS`] samples.
pub const MAX_CHUNK_FRAMES: usize = 4096;

/// Seconds of audio the device-side ring holds for the worker.
const DEVICE_SECONDS: f32 = 0.25;

/// Samples the chunk ring holds: a little over 0.6 s of sixteen channels at
/// 48 kHz, or ten seconds of stereo. Allocated once, when capture starts.
const QUEUE_SAMPLES: usize = 1 << 19;

/// Chunk headers the queue holds.
const QUEUE_CHUNKS: usize = 512;

/// What the callback and the host share: whether anyone wants the samples,
/// and how many the callback had to drop.
#[derive(Debug, Default)]
pub(crate) struct Gate {
    wanted: AtomicBool,
    /// Frames the callback dropped because the device ring was full.
    dropped: AtomicU64,
}

impl Gate {
    /// Whether a host wants samples.
    pub(crate) fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }

    /// Counts `frames` the callback had to drop.
    pub(crate) fn drop_frames(&self, frames: usize) {
        self.dropped.fetch_add(frames as u64, Ordering::Relaxed);
    }
}

/// The tap's end of a device: made when the device opened, read by the
/// worker.
pub(crate) struct DeviceTap {
    /// Interleaved samples from the callback.
    pub(crate) consumer: Consumer<f32>,
    /// Channels in the interleaving (at most [`MAX_CHANNELS`]).
    pub(crate) channels: u16,
    /// The device's sample rate.
    pub(crate) sample_rate: u32,
}

/// The callback's end of a device's tap.
pub(crate) struct CallbackTap {
    pub(crate) producer: Producer<f32>,
    pub(crate) gate: Arc<Gate>,
    /// Channels in the device's frames.
    pub(crate) device_channels: usize,
    /// Channels the tap keeps.
    pub(crate) kept: usize,
}

impl CallbackTap {
    /// Pushes one callback's samples, converted by `convert`, if anyone
    /// wants them and the ring has room for all of them; else counts the
    /// frames as dropped. Allocates nothing and never waits.
    pub(crate) fn push<T: Copy>(&mut self, data: &[T], convert: impl Fn(T) -> f32) {
        if !self.gate.wanted() {
            return;
        }
        let frames = data.len() / self.device_channels.max(1);
        if self.producer.slots() < frames * self.kept {
            self.gate.drop_frames(frames);
            return;
        }
        for frame in data.chunks_exact(self.device_channels.max(1)) {
            for sample in frame.iter().take(self.kept) {
                // The room was checked above, and this is the only producer.
                let _ = self.producer.push(convert(*sample));
            }
        }
    }
}

/// Makes a device's tap for a stream of `channels` channels at
/// `sample_rate`.
pub(crate) fn device_tap(
    gate: &Arc<Gate>,
    channels: u16,
    sample_rate: u32,
) -> (CallbackTap, DeviceTap) {
    let device_channels = usize::from(channels.max(1));
    let kept = device_channels.min(MAX_CHANNELS);
    let capacity = ((sample_rate as f32 * DEVICE_SECONDS) as usize)
        .saturating_mul(kept)
        .max(MAX_CHUNK_FRAMES * kept);
    let (producer, consumer) = RingBuffer::<f32>::new(capacity);
    (
        CallbackTap {
            producer,
            gate: Arc::clone(gate),
            device_channels,
            kept,
        },
        DeviceTap {
            consumer,
            channels: u16::try_from(kept).unwrap_or(1),
            sample_rate,
        },
    )
}

/// How one chunk is laid out, and when it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TapChunk {
    /// Samples a second.
    pub sample_rate: u32,
    /// Channels, interleaved in the samples.
    pub channels: u16,
    /// Samples a channel.
    pub frames: usize,
    /// When the first sample was captured, estimated.
    pub began: Instant,
}

/// The reader's end: what the frame thread takes chunks from.
struct Reader {
    headers: Consumer<TapChunk>,
    samples: Consumer<f32>,
    /// When the tap was last switched on: a chunk that ended before it is
    /// older than the switch and is never handed on, whichever side of the
    /// flush its writer was on.
    since: Option<Instant>,
}

/// The worker's end: what it pushes chunks into.
pub(crate) struct Writer {
    headers: Producer<TapChunk>,
    samples: Producer<f32>,
    shared: Arc<Shared>,
}

/// What the writer and the readers share.
struct Shared {
    gate: Arc<Gate>,
    reader: Mutex<Reader>,
    /// Frames the worker dropped because the chunk queue was full.
    dropped: AtomicU64,
    /// Chunks queued.
    queued: AtomicU64,
}

/// A handle to the tap. Clones share one queue; one reader at a time takes
/// chunks (the lock is held only for the length of a read).
#[derive(Clone)]
pub struct AudioTap {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for AudioTap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioTap")
            .field("wanted", &self.shared.gate.wanted())
            .field("dropped", &self.dropped())
            .finish()
    }
}

/// The writing end of a tap with no device behind it: a host that has sound
/// of its own to hand on (and the tests of the hosts) pushes chunks here and
/// reads them back through the [`AudioTap`], through the same queue a
/// capture's worker fills.
pub struct TapFeed {
    writer: Writer,
}

impl TapFeed {
    /// Queues `samples` (interleaved, `channels` of them to a frame) as the
    /// chunks the queue takes, the first captured at `began`. Dropped, and
    /// counted, when the queue is full or nobody wants the sound.
    pub fn push(&mut self, samples: &[f32], channels: u16, sample_rate: u32, began: Instant) {
        if !self.writer.shared.gate.wanted() {
            return;
        }
        let channels_n = usize::from(channels.max(1));
        let mut at = began;
        for part in samples.chunks(MAX_CHUNK_FRAMES * channels_n) {
            let frames = part.len() / channels_n;
            if frames == 0 {
                break;
            }
            self.writer.push(
                TapChunk {
                    sample_rate,
                    channels,
                    frames,
                    began: at,
                },
                part,
                &[],
                0,
                frames * channels_n,
            );
            at += Duration::from_secs_f64(frames as f64 / f64::from(sample_rate.max(1)));
        }
    }
}

/// An [`AudioTap`] with a [`TapFeed`] to write it by hand.
#[must_use]
pub fn pair() -> (AudioTap, TapFeed) {
    let (tap, writer, _gate) = queue();
    (tap, TapFeed { writer })
}

/// Makes the tap: the reader's handle, the worker's writer and the callback's
/// gate. Allocates the queue, once.
pub(crate) fn queue() -> (AudioTap, Writer, Arc<Gate>) {
    let (header_tx, header_rx) = RingBuffer::<TapChunk>::new(QUEUE_CHUNKS);
    let (sample_tx, sample_rx) = RingBuffer::<f32>::new(QUEUE_SAMPLES);
    let gate = Arc::new(Gate::default());
    let shared = Arc::new(Shared {
        gate: Arc::clone(&gate),
        reader: Mutex::new(Reader {
            headers: header_rx,
            samples: sample_rx,
            since: None,
        }),
        dropped: AtomicU64::new(0),
        queued: AtomicU64::new(0),
    });
    (
        AudioTap {
            shared: Arc::clone(&shared),
        },
        Writer {
            headers: header_tx,
            samples: sample_tx,
            shared,
        },
        gate,
    )
}

impl AudioTap {
    /// A tap with no capture behind it, for a host that has no audio input
    /// (and for tests): nothing is ever queued.
    #[must_use]
    pub fn idle() -> Self {
        queue().0
    }

    /// Says whether a host wants the samples. While false the audio callback
    /// does nothing at all for the tap. Going from false to true forgets what
    /// is queued, so a sender never starts on old sound.
    pub fn set_wanted(&self, wanted: bool) {
        let before = self.shared.gate.wanted.swap(wanted, Ordering::AcqRel);
        if wanted && !before {
            self.flush();
        }
    }

    /// Whether the tap is switched on.
    #[must_use]
    pub fn wanted(&self) -> bool {
        self.shared.gate.wanted()
    }

    /// Forgets every queued chunk, by its header: each header popped skips
    /// exactly the samples it names, never "whatever is waiting", because the
    /// worker writes a chunk's samples before its header and may be between
    /// the two. Samples whose header has not arrived stay and pair with it
    /// when it does; a chunk that ended before now is dropped by its stamp
    /// when it is read.
    fn flush(&self) {
        let Ok(mut reader) = self.shared.reader.lock() else {
            return;
        };
        reader.since = Some(Instant::now());
        while let Ok(header) = reader.headers.peek().copied() {
            let count = header.frames * usize::from(header.channels);
            let Ok(chunk) = reader.samples.read_chunk(count) else {
                break;
            };
            chunk.commit_all();
            // The header was peeked a line ago and only this lock pops: it is there.
            let _ = reader.headers.pop();
        }
    }

    /// Takes the oldest chunk's samples, interleaved, into `out`, which must
    /// hold [`MAX_CHUNK_FRAMES`] times [`MAX_CHANNELS`] samples. `None` when
    /// no chunk is waiting, or another reader holds the queue this instant.
    /// Never waits and never allocates. A header leaves the queue only after
    /// its samples have been read, so a short read leaves it in step.
    pub fn next_chunk(&self, out: &mut [f32]) -> Option<TapChunk> {
        let mut reader = match self.shared.reader.try_lock() {
            Ok(reader) => reader,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        loop {
            let header = reader.headers.peek().copied().ok()?;
            let count = header.frames * usize::from(header.channels);
            let ended = header.began
                + Duration::from_secs_f64(
                    header.frames as f64 / f64::from(header.sample_rate.max(1)),
                );
            let stale = reader.since.is_some_and(|since| ended < since);
            let chunk = reader.samples.read_chunk(count).ok()?;
            let target = out.get_mut(..count).filter(|_| !stale);
            let fits = target.is_some();
            if let Some(target) = target {
                let (head, tail) = chunk.as_slices();
                let (first, second) = target.split_at_mut(head.len());
                first.copy_from_slice(head);
                second.copy_from_slice(tail);
            }
            chunk.commit_all();
            // The header was peeked a line ago and only this lock pops: it is there.
            let _ = reader.headers.pop();
            if fits {
                return Some(header);
            }
            if !stale {
                // A buffer too small for any chunk: skipped, in step.
                return None;
            }
        }
    }

    /// Frames lost to a full queue or a full device ring since capture
    /// started: sound that was wanted and could not be handed on.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
            + self.shared.gate.dropped.load(Ordering::Relaxed)
    }

    /// Chunks the worker has queued since capture started.
    #[must_use]
    pub fn queued(&self) -> u64 {
        self.shared.queued.load(Ordering::Relaxed)
    }
}

impl Writer {
    /// Moves what a device's ring holds into the queue as chunks, stamped
    /// from `now` (the instant its last sample was read). With nobody
    /// wanting the sound the ring is emptied and nothing is queued. Worker
    /// thread only.
    pub(crate) fn forward(&mut self, device: &mut DeviceTap, now: Instant) {
        let channels = usize::from(device.channels.max(1));
        let waiting = device.consumer.slots();
        let usable = waiting - waiting % channels;
        if usable == 0 {
            return;
        }
        let Ok(read) = device.consumer.read_chunk(usable) else {
            return;
        };
        if !self.shared.gate.wanted() {
            read.commit_all();
            return;
        }
        let rate = device.sample_rate.max(1);
        let total_frames = usable / channels;
        // The last sample was captured about `now`; the first, that much
        // earlier.
        let span = Duration::from_secs_f64(total_frames as f64 / f64::from(rate));
        let mut began = now.checked_sub(span).unwrap_or(now);
        let (head, tail) = read.as_slices();
        let mut offset = 0;
        let mut left = total_frames;
        while left > 0 {
            let frames = left.min(MAX_CHUNK_FRAMES);
            let count = frames * channels;
            self.push(
                TapChunk {
                    sample_rate: device.sample_rate,
                    channels: device.channels,
                    frames,
                    began,
                },
                head,
                tail,
                offset,
                count,
            );
            offset += count;
            left -= frames;
            began += Duration::from_secs_f64(frames as f64 / f64::from(rate));
        }
        read.commit_all();
    }

    /// Queues one chunk made of `count` samples starting `offset` into the
    /// two slices, or counts its frames as dropped when the queue is full.
    fn push(&mut self, chunk: TapChunk, head: &[f32], tail: &[f32], offset: usize, count: usize) {
        if self.write_samples(&chunk, head, tail, offset, count) {
            self.publish(chunk);
        }
    }

    /// The first half of a push: the samples, counted as dropped when the
    /// queue has no room. False when nothing was written.
    fn write_samples(
        &mut self,
        chunk: &TapChunk,
        head: &[f32],
        tail: &[f32],
        offset: usize,
        count: usize,
    ) -> bool {
        if self.headers.slots() == 0 || self.samples.slots() < count {
            self.shared
                .dropped
                .fetch_add(chunk.frames as u64, Ordering::Relaxed);
            return false;
        }
        let Ok(mut write) = self.samples.write_chunk(count) else {
            self.shared
                .dropped
                .fetch_add(chunk.frames as u64, Ordering::Relaxed);
            return false;
        };
        let (first, second) = write.as_mut_slices();
        for (at, slot) in (offset..).zip(first.iter_mut().chain(second.iter_mut())) {
            let value = if at < head.len() {
                head.get(at)
            } else {
                tail.get(at - head.len())
            };
            *slot = value.copied().unwrap_or(0.0);
        }
        write.commit_all();
        true
    }

    /// The second half: the header, last, so a reader that sees it finds its
    /// samples.
    fn publish(&mut self, chunk: TapChunk) {
        if self.headers.push(chunk).is_ok() {
            self.shared.queued.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    fn device(channels: u16, rate: u32) -> (CallbackTap, DeviceTap, AudioTap, Writer) {
        let (tap, writer, gate) = queue();
        let (callback, device) = device_tap(&gate, channels, rate);
        (callback, device, tap, writer)
    }

    fn buffer() -> Vec<f32> {
        vec![0.0; MAX_CHUNK_FRAMES * MAX_CHANNELS]
    }

    #[test]
    fn nothing_is_pushed_while_nobody_wants_the_sound() -> Result<()> {
        let (mut callback, mut device, tap, mut writer) = device(2, 48_000);
        callback.push(&[0.5_f32; 64], |s| s);
        assert_eq!(
            device.consumer.slots(),
            0,
            "the callback did nothing but check the gate"
        );
        writer.forward(&mut device, Instant::now());
        assert_eq!(tap.queued(), 0, "nothing was queued");
        assert_eq!(tap.dropped(), 0, "and nothing counted as dropped");
        Ok(())
    }

    #[test]
    fn a_stereo_buffer_comes_out_whole_in_order() -> Result<()> {
        let (mut callback, mut device, tap, mut writer) = device(2, 44_100);
        tap.set_wanted(true);
        let data: Vec<f32> = (0..64).map(|n| n as f32).collect();
        callback.push(&data, |s| s);
        writer.forward(&mut device, Instant::now());
        let mut out = buffer();
        let chunk = tap
            .next_chunk(&mut out)
            .ok_or_else(|| anyhow!("a chunk was queued"))?;
        assert_eq!(chunk.sample_rate, 44_100, "the device's own rate");
        assert_eq!(chunk.channels, 2, "the device's own channel count");
        assert_eq!(chunk.frames, 32, "32 frames of two channels");
        assert_eq!(
            out.get(..64),
            Some(data.as_slice()),
            "the samples are interleaved as the device gave them"
        );
        assert!(tap.next_chunk(&mut out).is_none(), "and that was all");
        Ok(())
    }

    #[test]
    fn a_full_device_ring_drops_the_buffer_and_counts_it() -> Result<()> {
        let (mut callback, mut device, tap, mut writer) = device(2, 48_000);
        tap.set_wanted(true);
        let room = device.consumer.buffer().capacity();
        let data = vec![0.25_f32; room];
        callback.push(&data, |s| s);
        assert_eq!(device.consumer.slots(), room, "the first filled the ring");
        callback.push(&[0.5_f32; 480], |s| s);
        assert_eq!(
            tap.dropped(),
            240,
            "the buffer that did not fit was dropped whole and its frames counted"
        );
        assert_eq!(device.consumer.slots(), room, "nothing was half-written");
        writer.forward(&mut device, Instant::now());
        Ok(())
    }

    #[test]
    fn a_full_queue_drops_chunks_and_counts_them_never_waiting() -> Result<()> {
        let (mut callback, mut device, tap, mut writer) = device(2, 48_000);
        tap.set_wanted(true);
        let burst = vec![0.1_f32; 2 * MAX_CHUNK_FRAMES];
        let mut sent = 0_u64;
        // The reader never reads: the queue fills, then chunks are dropped.
        for _ in 0..(QUEUE_CHUNKS + 64) {
            callback.push(&burst, |s| s);
            writer.forward(&mut device, Instant::now());
            sent += MAX_CHUNK_FRAMES as u64;
        }
        assert!(
            tap.dropped() > 0,
            "a queue that nobody reads drops, and says so"
        );
        assert!(
            tap.queued() < sent / MAX_CHUNK_FRAMES as u64,
            "not every chunk was queued: {} of {}",
            tap.queued(),
            sent / MAX_CHUNK_FRAMES as u64
        );
        Ok(())
    }

    #[test]
    fn an_empty_tap_gives_nothing_and_does_not_wait() -> Result<()> {
        let tap = AudioTap::idle();
        let mut out = buffer();
        assert!(tap.next_chunk(&mut out).is_none(), "no chunk, no wait");
        Ok(())
    }

    #[test]
    fn a_device_that_changes_rate_and_channels_makes_chunks_of_its_own_format() -> Result<()> {
        let (tap, mut writer, gate) = queue();
        tap.set_wanted(true);
        let (mut one, mut first) = {
            let (callback, device) = device_tap(&gate, 2, 48_000);
            (callback, device)
        };
        one.push(&[0.5_f32; 96], |s| s);
        writer.forward(&mut first, Instant::now());
        // The device is replaced by one with six channels at 44.1 kHz.
        drop(one);
        drop(first);
        let (mut two, mut second) = device_tap(&gate, 6, 44_100);
        two.push(&[0.25_f32; 120], |s| s);
        writer.forward(&mut second, Instant::now());
        let mut out = buffer();
        let a = tap.next_chunk(&mut out).ok_or_else(|| anyhow!("first"))?;
        let b = tap.next_chunk(&mut out).ok_or_else(|| anyhow!("second"))?;
        assert_eq!(
            (a.sample_rate, a.channels, a.frames),
            (48_000, 2, 48),
            "the first device's chunk"
        );
        assert_eq!(
            (b.sample_rate, b.channels, b.frames),
            (44_100, 6, 20),
            "the second device's chunk keeps its own rate and channels"
        );
        assert!(
            out.iter().take(120).all(|s| (*s - 0.25).abs() < 1e-6),
            "and its own samples"
        );
        Ok(())
    }

    #[test]
    fn switching_on_forgets_old_sound() -> Result<()> {
        let (mut callback, mut device, tap, mut writer) = device(2, 48_000);
        tap.set_wanted(true);
        callback.push(&[0.5_f32; 64], |s| s);
        writer.forward(&mut device, Instant::now());
        tap.set_wanted(false);
        tap.set_wanted(true);
        let mut out = buffer();
        assert!(
            tap.next_chunk(&mut out).is_none(),
            "a sender that starts hears what is played after it started"
        );
        Ok(())
    }

    #[test]
    fn more_channels_than_the_tap_carries_are_cut_to_its_limit() -> Result<()> {
        let (mut callback, mut device, tap, mut writer) = device(20, 48_000);
        tap.set_wanted(true);
        let mut frame = vec![0.0_f32; 20];
        for (n, sample) in frame.iter_mut().enumerate() {
            *sample = n as f32;
        }
        callback.push(&frame, |s| s);
        writer.forward(&mut device, Instant::now());
        let mut out = buffer();
        let chunk = tap
            .next_chunk(&mut out)
            .ok_or_else(|| anyhow!("a chunk was queued"))?;
        assert_eq!(chunk.channels, 16, "sixteen channels of twenty");
        assert_eq!(out.get(15), Some(&15.0), "the first sixteen, in order");
        Ok(())
    }

    fn chunk_of(frames: usize, began: Instant) -> TapChunk {
        TapChunk {
            sample_rate: 48_000,
            channels: 2,
            frames,
            began,
        }
    }

    #[test]
    fn a_flush_between_a_chunks_samples_and_its_header_keeps_the_queue_in_step() -> Result<()> {
        let (tap, mut writer, _gate) = queue();
        tap.set_wanted(true);
        // The worker has written one chunk's samples and not yet its header.
        let old: Vec<f32> = (0..4).map(|n| n as f32).collect();
        let old_chunk = chunk_of(2, Instant::now());
        assert!(
            writer.write_samples(&old_chunk, &old, &[], 0, 4),
            "room for the samples"
        );
        std::thread::sleep(Duration::from_millis(2));
        // The sender is switched off and on in that gap.
        tap.set_wanted(false);
        tap.set_wanted(true);
        writer.publish(old_chunk);
        std::thread::sleep(Duration::from_millis(2));
        let fresh: Vec<f32> = (100..108).map(|n| n as f32).collect();
        writer.push(chunk_of(4, Instant::now()), &fresh, &[], 0, 8);
        let mut out = buffer();
        let got = tap
            .next_chunk(&mut out)
            .ok_or_else(|| anyhow!("the fresh chunk is queued"))?;
        assert_eq!(got.frames, 4, "the fresh chunk's own header");
        assert_eq!(
            out.get(..8),
            Some(fresh.as_slice()),
            "its own samples, and the chunk older than the switch never sent"
        );
        assert!(tap.next_chunk(&mut out).is_none(), "and nothing else");
        Ok(())
    }

    #[test]
    fn a_header_whose_samples_are_short_stays_queued() -> Result<()> {
        let (tap, mut writer, _gate) = queue();
        tap.set_wanted(true);
        std::thread::sleep(Duration::from_millis(2));
        writer.publish(chunk_of(4, Instant::now()));
        let mut out = buffer();
        assert!(tap.next_chunk(&mut out).is_none(), "no samples yet");
        let samples = [1.0_f32; 8];
        assert!(
            writer.write_samples(&chunk_of(4, Instant::now()), &samples, &[], 0, 8),
            "the samples arrive"
        );
        let got = tap
            .next_chunk(&mut out)
            .ok_or_else(|| anyhow!("the header was still there"))?;
        assert_eq!(got.frames, 4, "read whole once its samples came");
        Ok(())
    }

    #[test]
    fn every_chunk_read_while_the_switch_toggles_is_whole_and_in_order() -> Result<()> {
        const FRAMES: usize = 64;
        let (tap, mut feed) = pair();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let writer = std::thread::spawn(move || {
            let mut next = 0_u32;
            while !flag.load(Ordering::Relaxed) {
                // One number a sample, so a chunk is whole when they run on.
                let samples: Vec<f32> = (0..FRAMES * 2).map(|n| (next + n as u32) as f32).collect();
                feed.push(&samples, 2, 48_000, Instant::now());
                next += (FRAMES * 2) as u32;
                if next > 8_000_000 {
                    // f32 counts exactly to 16 million: stop short of it.
                    break;
                }
                std::thread::sleep(Duration::from_micros(50));
            }
        });
        let mut out = buffer();
        let (mut last, mut read) = (-1.0_f32, 0_u32);
        let started = Instant::now();
        let mut flips = 0_u32;
        while started.elapsed() < Duration::from_millis(400) {
            flips += 1;
            tap.set_wanted(!flips.is_multiple_of(7));
            last = if flips.is_multiple_of(7) { -1.0 } else { last };
            for _ in 0..16 {
                if let Some(chunk) = tap.next_chunk(&mut out) {
                    let count = chunk.frames * usize::from(chunk.channels);
                    let first = *out.first().ok_or_else(|| anyhow!("a sample"))?;
                    for (at, sample) in out.iter().take(count).enumerate() {
                        assert_eq!(*sample, first + at as f32, "chunk samples run on");
                    }
                    assert_eq!(count, FRAMES * 2, "a whole chunk");
                    assert!(first > last, "in order");
                    last = first;
                    read += 1;
                }
            }
            std::thread::yield_now();
        }
        stop.store(true, Ordering::Relaxed);
        writer
            .join()
            .map_err(|_| anyhow!("the writer thread ended"))?;
        assert!(read > 0, "some chunks were read ({flips} switches)");
        Ok(())
    }
}
