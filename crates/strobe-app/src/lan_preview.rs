// ============================================================================
// Module:       strobe_app::lan_preview
// Description:  The remote's output preview (D765, D878): while a phone or a
//               desktop controller watches, the output picture downsampled
//               and read back a few times a second without a stall, and
//               JPEG encoded on a worker thread.
//
// Dependencies: strobe-gfx (FinalPassReader, Gl, Texture, Framebuffer),
//               strobe-remote (PreviewSink, Desktop, encode_image),
//               image (JPEG)
// ============================================================================

//! The remote's picture of the show (D765, D878).
//!
//! The research note left "a low-rate thumbnail" as a separate, measured
//! feature; this is it. Nothing here runs unless a connection asked, and it
//! stops (freeing its GL objects and its thread) when the last one closes or
//! leaves. Two feeds share this code, each its own instance:
//!
//! - **The phone's** ([`PreviewFeed::default`], D765): 320 wide, six a
//!   second, published as base64 JSON through a [`PreviewSink`].
//! - **A desktop controller's** ([`PreviewFeed::for_desktop`], D878): the
//!   longest edge at most [`DESKTOP_EDGE`], ten a second, published as a
//!   JPEG into the desktop bridge's one newest-wins slot, only when it
//!   changed.
//!
//! - **On the frame thread**, every period: the output texture (what
//!   the output window shows, meta controls included) is downsampled and
//!   read back through the same pixel-buffer ring and
//!   fences as `textureFinalPass` ([`FinalPassReader`]), so it never waits
//!   for the GPU and asks the driver nothing. A picture that has arrived is
//!   copied into a buffer the worker gave back, so the frame thread does not
//!   allocate once the pool is full.
//! - **On the worker**: flip, JPEG at [`QUALITY`], hand to the sink. One
//!   picture waits at most; if the worker is still busy the next is skipped.
//!
//! The reader is rebuilt only when the output's size changes. The output
//! texture itself changes every frame for a scene with feedback (the player
//! alternates two final targets) and when a transition starts or ends, so
//! a framebuffer is kept for each texture seen, at most [`MAX_TEXTURES`]:
//! made once, then reused, never per frame.

use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use strobe_gfx::gl::{Framebuffer, Gl, Texture};
use strobe_gfx::readback::FinalPassReader;
use strobe_remote::bridge::PreviewSink;
use strobe_remote::desktop::Desktop;

/// How often a picture is taken while a phone watches: about six a second.
pub const PERIOD: Duration = Duration::from_millis(150);

/// How often a picture is taken while a desktop controller watches (D878):
/// ten a second.
pub const DESKTOP_PERIOD: Duration = Duration::from_millis(100);

/// The phone's preview width in pixels; the height follows the output's
/// aspect.
pub const WIDTH: i32 = 320;

/// The longest edge of a desktop controller's preview (D878).
pub const DESKTOP_EDGE: i32 = 384;

/// JPEG quality: small on the air, fine on a phone held at arm's length.
pub const QUALITY: u8 = 70;

/// How often a picture that has not changed is sent again anyway to a
/// desktop controller: well inside the 2 s after which it dims the preview
/// as stalled (D878).
const REPEAT_UNCHANGED: Duration = Duration::from_millis(1000);

/// How the preview is sized from the output's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// This many pixels wide, the height following the aspect.
    Width(i32),
    /// The longest edge this long, the other following the aspect.
    Longest(i32),
}

/// Where a finished picture goes, and which pictures are worth encoding.
trait Sink: Send {
    /// Whether `rgb` (the picture about to be encoded) should be. A sink
    /// that sends only what changed says no to a repeat, and does its own
    /// keeping alive.
    fn admit(&mut self, _rgb: &[u8]) -> bool {
        true
    }
    /// Takes the encoded JPEG.
    fn publish(&mut self, size: [u32; 2], jpeg: &[u8]);
}

/// The phone's: base64 into the bridge's preview slot (D765).
struct PhoneSink(PreviewSink);

impl Sink for PhoneSink {
    fn publish(&mut self, size: [u32; 2], jpeg: &[u8]) {
        self.0
            .publish(size, strobe_remote::client::encode_image(jpeg));
    }
}

/// A desktop controller's (D878): the bridge's one slot, and only a picture
/// that differs from the last one sent (D514's fingerprint), with the last
/// sent again once a second so the controller does not take a still scene
/// for a stalled stream.
struct DesktopSink {
    desktop: Desktop,
    print: Option<u64>,
    sent: Instant,
}

impl Sink for DesktopSink {
    fn admit(&mut self, rgb: &[u8]) -> bool {
        let print = crate::desktop::fingerprint(rgb);
        if self.print == Some(print) {
            if self.sent.elapsed() >= REPEAT_UNCHANGED {
                self.desktop.repeat_preview();
                self.sent = Instant::now();
            }
            return false;
        }
        self.print = Some(print);
        true
    }

    fn publish(&mut self, _size: [u32; 2], jpeg: &[u8]) {
        self.desktop.publish_preview(jpeg);
        self.sent = Instant::now();
    }
}

/// One picture for the worker: RGB8 rows from the bottom up, and its size.
struct Picture {
    rgb: Vec<u8>,
    size: [u32; 2],
}

/// The encoding thread and its two channels.
struct Worker {
    pictures: SyncSender<Picture>,
    spare: Receiver<Vec<u8>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn start(sink: Box<dyn Sink>, name: &str) -> Option<Self> {
        let (pictures, inbox) = sync_channel::<Picture>(1);
        let (give_back, spare) = sync_channel::<Vec<u8>>(2);
        let thread = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || encode_loop(&inbox, &give_back, sink))
            .map_err(|error| log::warn!("remote: no preview thread: {error}"))
            .ok()?;
        Some(Self {
            pictures,
            spare,
            thread: Some(thread),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing the channel ends the loop; the thread is not joined on the
        // frame thread, it finishes its one picture and exits.
        drop(self.thread.take());
    }
}

/// How many output textures keep a framebuffer: the player's two final
/// targets, the compositor's and the post stage's.
const MAX_TEXTURES: usize = 4;

/// How many captures a framebuffer may go unused before it is let go. The
/// output's textures alternate within a capture or two, so one that has not
/// been the output for this long was deleted (a scene switch) or is not in
/// use (the post stage turned off): either way it only pins a dead or idle
/// texture in video memory (D856).
const UNUSED_CAPTURES: u64 = 8;

/// A framebuffer kept for an output texture: its serial, the framebuffer,
/// and the capture it was last the output at.
type Kept<T> = (u64, T, u64);

/// The reader for one output size, and a framebuffer around each texture
/// the output has shown at that size.
struct Source {
    size: [i32; 2],
    fbos: Vec<Kept<Framebuffer>>,
    /// Captures taken from this reader.
    captures: u64,
    reader: FinalPassReader,
}

/// Lets go of the entries of `kept` last used more than [`UNUSED_CAPTURES`]
/// captures before `now`. Allocates nothing.
fn retire<T>(kept: &mut Vec<Kept<T>>, now: u64) {
    kept.retain(|(_, _, used)| now.saturating_sub(*used) <= UNUSED_CAPTURES);
}

/// The framebuffer around `texture` in `fbos`, made the first time it is
/// seen, keyed by its serial and not its GL name, which GL reuses once a
/// texture is deleted (a scene reload would then leave a framebuffer around
/// a dead attachment; D852). One not used for [`UNUSED_CAPTURES`] captures
/// is let go (D856), and the oldest past [`MAX_TEXTURES`].
fn fbo_for<'a>(
    fbos: &'a mut Vec<Kept<Framebuffer>>,
    gl: &Gl,
    texture: &Texture,
    now: u64,
) -> Option<&'a Framebuffer> {
    let raw = texture.serial();
    retire(fbos, now);
    if !fbos.iter().any(|(t, _, _)| *t == raw) {
        match gl.framebuffer(texture) {
            Ok(fbo) => {
                if fbos.len() >= MAX_TEXTURES {
                    fbos.remove(0);
                }
                fbos.push((raw, fbo, now));
            }
            Err(error) => {
                log::warn!("remote: no preview of the output: {error}");
                return None;
            }
        }
    }
    let kept = fbos.iter_mut().find(|(t, _, _)| *t == raw)?;
    kept.2 = now;
    Some(&kept.1)
}

/// The preview while it runs; empty while nobody watches.
pub struct PreviewFeed {
    period: Duration,
    shape: Shape,
    name: &'static str,
    source: Option<Source>,
    worker: Option<Worker>,
    last: Option<Instant>,
    seen: u64,
}

impl Default for PreviewFeed {
    /// The phone's feed (D765).
    fn default() -> Self {
        Self::new(PERIOD, Shape::Width(WIDTH), "remote preview")
    }
}

impl std::fmt::Debug for PreviewFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewFeed")
            .field("running", &self.source.is_some())
            .field("seen", &self.seen)
            .finish()
    }
}

impl PreviewFeed {
    fn new(period: Duration, shape: Shape, name: &'static str) -> Self {
        Self {
            period,
            shape,
            name,
            source: None,
            worker: None,
            last: None,
            seen: 0,
        }
    }

    /// A desktop controller's feed (D878).
    pub fn for_desktop() -> Self {
        Self::new(
            DESKTOP_PERIOD,
            Shape::Longest(DESKTOP_EDGE),
            "desktop preview",
        )
    }

    /// Stops taking pictures and lets go of the GL objects and the thread.
    /// Cheap when already stopped.
    pub fn stop(&mut self) {
        if self.source.is_some() || self.worker.is_some() {
            log::info!("remote: {} stopped", self.name);
            *self = Self::new(self.period, self.shape, self.name);
        }
    }

    /// The phone's feed for one output frame (D765): see [`Self::frame`].
    pub fn frame(
        &mut self,
        gl: &Gl,
        texture: &Texture,
        sink: Option<PreviewSink>,
        wanted: bool,
        now: Instant,
    ) {
        self.frame_to(gl, texture, wanted, now, || {
            sink.map(|sink| Box::new(PhoneSink(sink)) as Box<dyn Sink>)
        });
    }

    /// A desktop controller's feed for one output frame (D878).
    pub fn frame_for_desktop(
        &mut self,
        gl: &Gl,
        texture: &Texture,
        desktop: &Desktop,
        now: Instant,
    ) {
        let wanted = desktop.preview_wanted();
        self.frame_to(gl, texture, wanted, now, || {
            Some(Box::new(DesktopSink {
                desktop: desktop.clone(),
                print: None,
                sent: Instant::now(),
            }) as Box<dyn Sink>)
        });
    }

    /// Called once per output frame after the picture is drawn, with the
    /// texture the output shows, whether anyone watches, and (made only
    /// when the worker starts) where frames go. Stops everything when
    /// nobody watches.
    fn frame_to(
        &mut self,
        gl: &Gl,
        texture: &Texture,
        wanted: bool,
        now: Instant,
        make_sink: impl FnOnce() -> Option<Box<dyn Sink>>,
    ) {
        if !wanted {
            self.stop();
            return;
        }
        if self
            .last
            .is_some_and(|at| now.saturating_duration_since(at) < self.period)
        {
            return;
        }
        self.last = Some(now);
        if self.worker.is_none() {
            log::info!("remote: {} started", self.name);
            self.worker = make_sink().and_then(|sink| Worker::start(sink, self.name));
        }
        let size = [texture.width(), texture.height()];
        let stale = self.source.as_ref().is_none_or(|s| s.size != size);
        if stale {
            self.source = make_source(gl, size, self.shape);
            self.seen = 0;
        }
        let Some(source) = self.source.as_mut() else {
            return;
        };
        source.captures += 1;
        let Some(fbo) = fbo_for(&mut source.fbos, gl, texture, source.captures) else {
            return;
        };
        source.reader.capture(fbo);
        if source.reader.arrivals() == self.seen {
            return;
        }
        self.seen = source.reader.arrivals();
        let (Some(pixels), Some(worker)) = (source.reader.pixels(), self.worker.as_ref()) else {
            return;
        };
        let target = source.reader.target();
        let mut rgb = worker.spare.try_recv().unwrap_or_default();
        rgb.clear();
        rgb.extend_from_slice(pixels);
        let picture = Picture {
            rgb,
            size: [target[0].unsigned_abs(), target[1].unsigned_abs()],
        };
        match worker.pictures.try_send(picture) {
            Ok(()) | Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => self.worker = None,
        }
    }
}

/// A reader from an output of `size` down to `shape`.
fn make_source(gl: &Gl, size: [i32; 2], shape: Shape) -> Option<Source> {
    let target = target_size(shape, size);
    match FinalPassReader::with_target(gl, size, target) {
        Ok(reader) => Some(Source {
            size,
            fbos: Vec::with_capacity(MAX_TEXTURES),
            captures: 0,
            reader,
        }),
        Err(error) => {
            log::warn!("remote: no preview of the output: {error}");
            None
        }
    }
}

/// The preview's size for an output of `size`, at the output's aspect, both
/// edges even and at least 2.
fn target_size(shape: Shape, size: [i32; 2]) -> [i32; 2] {
    let (width, height) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let even = |edge: f32, limit: i32| (((edge.round() as i32).clamp(2, limit)) / 2) * 2;
    match shape {
        Shape::Width(wide) => [wide, even(wide as f32 * height / width, wide * 2)],
        Shape::Longest(edge) => {
            if width >= height {
                [edge, even(edge as f32 * height / width, edge)]
            } else {
                [even(edge as f32 * width / height, edge), edge]
            }
        }
    }
}

/// The phone's preview height for an output of `size`: its aspect at
/// [`WIDTH`], even, at least 2.
#[cfg(test)]
fn preview_height(size: [i32; 2]) -> i32 {
    target_size(Shape::Width(WIDTH), size)[1]
}

/// The worker: each picture flipped, offered to the sink, encoded, handed
/// over, and its buffer given back.
fn encode_loop(
    inbox: &Receiver<Picture>,
    give_back: &SyncSender<Vec<u8>>,
    mut sink: Box<dyn Sink>,
) {
    let mut flipped = Vec::new();
    let mut jpeg = Vec::new();
    while let Ok(picture) = inbox.recv() {
        let [width, height] = picture.size;
        let row = width as usize * 3;
        flipped.clear();
        for line in picture.rgb.chunks_exact(row.max(1)).rev() {
            flipped.extend_from_slice(line);
        }
        if sink.admit(&flipped) {
            jpeg.clear();
            let encoded = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
                .encode(&flipped, width, height, image::ExtendedColorType::Rgb8);
            match encoded {
                Ok(()) => sink.publish(picture.size, &jpeg),
                Err(error) => log::warn!("remote: a preview frame did not encode: {error}"),
            }
        }
        // A full pool just drops the buffer.
        let _ = give_back.try_send(picture.rgb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_framebuffer_for_a_texture_no_longer_shown_is_let_go() {
        // Two alternating textures, then a scene switch deletes them.
        let mut kept: Vec<Kept<()>> = vec![(1, (), 10), (2, (), 11)];
        retire(&mut kept, 12);
        assert_eq!(kept.len(), 2, "both alternate, both stay");
        kept.push((3, (), 12));
        kept[0].2 = 20;
        retire(&mut kept, 21);
        let serials: Vec<u64> = kept.iter().map(|(serial, (), _)| *serial).collect();
        assert_eq!(serials, vec![1], "only the one still shown is kept");
        let capacity = kept.capacity();
        retire(&mut kept, 22);
        assert_eq!(kept.capacity(), capacity, "nothing is reallocated");
    }

    #[test]
    fn the_preview_keeps_the_outputs_aspect_at_an_even_height() {
        assert_eq!(preview_height([1920, 1080]), 180, "16:9");
        assert_eq!(preview_height([1024, 768]), 240, "4:3");
        assert_eq!(preview_height([1080, 1920]), 568, "portrait, even");
        assert_eq!(preview_height([0, 0]), 320, "a zero size is square");
        assert_eq!(preview_height([100_000, 1]), 2, "never below 2");
    }

    #[test]
    fn a_desktop_preview_is_at_most_384_on_its_longest_edge_at_the_outputs_aspect() {
        let shape = Shape::Longest(DESKTOP_EDGE);
        assert_eq!(target_size(shape, [1920, 1080]), [384, 216], "16:9");
        assert_eq!(target_size(shape, [1080, 1920]), [216, 384], "portrait");
        assert_eq!(target_size(shape, [1024, 768]), [384, 288], "4:3");
        assert_eq!(target_size(shape, [1000, 1000]), [384, 384], "square");
        assert_eq!(target_size(shape, [100_000, 1]), [384, 2], "never below 2");
        assert_eq!(
            target_size(shape, [0, 0]),
            [384, 384],
            "a zero size is square"
        );
        for size in [[1920, 1080], [3440, 1440], [640, 480], [1366, 768]] {
            let [width, height] = target_size(shape, size);
            assert!(
                width.max(height) <= DESKTOP_EDGE && width % 2 == 0 && height % 2 == 0,
                "{size:?} gives {width}x{height}"
            );
        }
    }

    #[test]
    fn a_desktop_sink_encodes_only_a_changed_picture_and_repeats_the_rest_once_a_second()
    -> anyhow::Result<()> {
        let desktop = Desktop::default();
        desktop.enable(true);
        anyhow::ensure!(desktop.acquire(1), "lease");
        anyhow::ensure!(desktop.want_paint(1), "drawing");
        anyhow::ensure!(desktop.want_preview(1, true), "preview");
        desktop.set_preview_place(Some([0.0, 0.0, 1.0, 1.0]));
        let mut sink = DesktopSink {
            desktop: desktop.clone(),
            print: None,
            sent: Instant::now(),
        };
        let one = vec![1_u8; 96];
        let mut two = one.clone();
        two[40] = 9;
        assert!(sink.admit(&one), "the first picture is encoded");
        sink.publish([4, 8], &[0xFF, 0xD8, 1]);
        let (mut seen, mut out) = (None, Vec::new());
        assert!(desktop.take_preview(1, &mut seen, &mut out), "it goes out");
        assert!(!sink.admit(&one), "the same picture is not encoded again");
        assert!(
            !desktop.take_preview(1, &mut seen, &mut out),
            "and nothing new goes out"
        );
        sink.sent = Instant::now() - REPEAT_UNCHANGED;
        assert!(!sink.admit(&one), "still not encoded");
        assert!(
            desktop.take_preview(1, &mut seen, &mut out),
            "but the last is sent again after a second, as a keep-alive"
        );
        assert!(sink.admit(&two), "one changed pixel is a new picture");
        Ok(())
    }
}
