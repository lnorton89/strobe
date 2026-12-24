// ============================================================================
// Module:       strobe_app::desktop
// Description:  Native remote desktop viewer, UI input translation, the UI
//               as drawing data (paint, D870), and bounded background JPEG
//               capture and decoding workers for older peers.
//
// Dependencies: egui, image, base64; strobe-remote; std::sync, std::thread
// ============================================================================

//! The host's actual UI is mirrored, rather than reimplementing each action.
//! Host rendering and input stay on the app thread; encoding, socket I/O and
//! decoding run on workers. A controller that asks gets the UI as drawing
//! data, laid out at its own size ([`paint`], D870); an older one gets JPEG
//! captures, at most five a second. Only Strobe's control window is exposed,
//! never the operating system desktop.

use base64::Engine as _;
use egui::{Event, Pos2, Vec2};
use std::collections::VecDeque;
use std::io::{self, Cursor};
use std::net::{IpAddr, Shutdown, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use strobe_net::TimedStream;
use strobe_remote::desktop::{
    ControlEdit, ControlLayout, Desktop, Input, MAX_CONTROL_EDITS, MAX_EDGE, MAX_JPEG, Modifiers,
    SyncedBank,
};
use strobe_remote::{ClientMessage, ErrorCode, ServerMessage};

use crate::trusted;

mod meter;
pub mod paint;
#[cfg(test)]
mod rig;

/// Maximum capture rate, including a control window covered by fullscreen output.
pub const STREAM_PERIOD: Duration = Duration::from_millis(200);

/// Whether `action` is one the operator must take at the host, so it is
/// refused from a UI pass that carried remote desktop input (D275).
///
/// Full desktop control is the whole Strobe window, editor and file saves
/// included, as the owner asked. What it must not do is widen who else can
/// reach this computer, or make that wider reach outlive the session:
/// approving or inviting another device, switching a network listener on
/// or rebinding OSC (which is saved, unauthenticated, and could be put on
/// every interface), and turning this host into a controller of a third
/// machine. Narrowing (Stop, Deny, Revoke, switching desktop access off)
/// stays allowed. A local click in the same pass is refused too; the
/// notice says to do it again at the host.
pub fn host_only(action: &crate::ui::Action) -> bool {
    use crate::ui::Action;
    matches!(
        action,
        Action::SetLanRemote(true)
            | Action::SetDesktopAccess(true)
            | Action::DecideRemotePairing { approve: true, .. }
            | Action::ConnectDesktop
            // The dialog would open on the host's screen, which the
            // controller cannot see (D470).
            | Action::Browse(_)
            | Action::SetOsc(_)
            | Action::SetImportListener(true)
    )
}

/// The host's capture of its control window (D275), off the frame's
/// critical path in both halves.
///
/// - **Readback without a stall.** A capture is a `glReadPixels` into a
///   pixel-pack buffer with a fence behind it, which returns at once; a
///   later control frame collects it only when the fence has signalled (a
///   zero-timeout poll). The context is shared with the output, so a
///   readback into client memory would wait for the output's queued frame
///   too. A capture not ready is collected next time; one that failed is
///   dropped.
/// - **No allocation per capture.** The pack buffer lives while a lease
///   does and is rebuilt only when the window's size changes. Pixel
///   buffers go to the encoder and come back to be reused, so at most a
///   few exist.
/// - **Encoding on a worker.** Queue capacity is one: a capture is skipped
///   when the encoder is behind, never waited for or accumulated.
pub struct Capture {
    sender: Option<SyncSender<CaptureFrame>>,
    returned: Option<Receiver<Vec<u8>>>,
    spare: Option<Vec<u8>>,
    worker: Option<JoinHandle<()>>,
    due: Instant,
    gpu: Option<Readback>,
}

/// The pack buffer and the capture in flight, on the context that made them.
struct Readback {
    gl: strobe_gfx::gl::Gl,
    buffer: strobe_gfx::gl::Buffer,
    /// The window size the buffer was made for.
    size: [u32; 2],
    /// The size and fence of the capture in flight, and where its control
    /// rows are (D515).
    pending: Option<([u32; 2], strobe_gfx::gl::Fence, ControlLayout)>,
}

struct CaptureFrame {
    desktop: Desktop,
    size: [u32; 2],
    pixels: Vec<u8>,
    rows: ControlLayout,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            sender: None,
            returned: None,
            spare: None,
            worker: None,
            due: Instant::now(),
            gpu: None,
        }
    }
}

impl Capture {
    /// Once per control frame, after the paint and before the swap: collect
    /// a finished capture for the encoder and, when one is due for an
    /// active lease, start the next. Never waits on the GPU. `rows` is where
    /// this frame drew the control rows a controller draws itself (D515).
    pub fn frame(
        &mut self,
        gl: &strobe_gfx::gl::Gl,
        now: Instant,
        desktop: &Desktop,
        size: [u32; 2],
        rows: ControlLayout,
    ) {
        if !desktop.active() {
            // No lease: free the pack buffer and anything in flight.
            self.gpu = None;
            return;
        }
        if self
            .gpu
            .as_ref()
            .is_some_and(|gpu| gpu.gl.is_lost() || gl.is_lost())
        {
            // A rebuilt context: these objects belong to the old one.
            self.gpu = None;
        }
        self.collect(desktop);
        if self.gpu.as_ref().is_some_and(|gpu| gpu.pending.is_some()) || !self.take_due(now) {
            return;
        }
        if size.contains(&0) {
            // Minimised: nothing to show. The controller sees its image go
            // stale and disables its input until frames come back.
            return;
        }
        if size.iter().any(|edge| *edge > MAX_EDGE) {
            desktop.capture_failed(
                "Resize the host control window to at most 4096 pixels per edge, then pair again",
            );
            return;
        }
        self.start(gl, size, rows);
    }

    /// Whether a capture is due at `now`; when it is, the next one is
    /// scheduled.
    ///
    /// The next is due a little under [`STREAM_PERIOD`] on. A control
    /// window the event loop runs at the stream's own rate (covered, with a
    /// lease: D290) has its frames that far apart as the loop schedules
    /// them, but `now` is read after make_current, which can wait up to a
    /// vertical blank for the output; without the slack, a frame read a
    /// few ms earlier than the last was not due, and the image came every
    /// 400 ms. In view, at 30 Hz, it is still a capture every sixth frame.
    fn take_due(&mut self, now: Instant) -> bool {
        /// Covers make_current's wait, up to a 60 Hz refresh and more.
        const SLACK: Duration = Duration::from_millis(25);
        if now < self.due {
            return false;
        }
        self.due = now + STREAM_PERIOD.saturating_sub(SLACK);
        true
    }

    fn start(&mut self, gl: &strobe_gfx::gl::Gl, size: [u32; 2], rows: ControlLayout) {
        if self.gpu.as_ref().is_none_or(|gpu| gpu.size != size) {
            self.gpu = None;
            match gl.pack_buffer(size[0] as usize * size[1] as usize * 4) {
                Ok(buffer) => {
                    self.gpu = Some(Readback {
                        gl: gl.clone(),
                        buffer,
                        size,
                        pending: None,
                    });
                }
                Err(error) => {
                    log::warn!("desktop capture: no pack buffer: {error}");
                    return;
                }
            }
        }
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        let started = gl
            .read_default_pixels_into(&gpu.buffer, size[0] as i32, size[1] as i32)
            .and_then(|()| gl.fence());
        match started {
            Ok(fence) => gpu.pending = Some((size, fence, rows)),
            Err(error) => log::warn!("desktop capture: readback not started: {error}"),
        }
    }

    fn collect(&mut self, desktop: &Desktop) {
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        let Some((size, fence, _)) = gpu.pending.as_ref() else {
            return;
        };
        let size = *size;
        match gpu.gl.fence_status(fence) {
            strobe_gfx::gl::FenceStatus::Pending => return,
            strobe_gfx::gl::FenceStatus::Failed => {
                gpu.pending = None;
                return;
            }
            strobe_gfx::gl::FenceStatus::Signaled => {}
        }
        let rows = gpu
            .pending
            .take()
            .map(|(_, _, rows)| rows)
            .unwrap_or_default();
        let mut pixels = self
            .spare
            .take()
            .or_else(|| self.returned.as_ref().and_then(|back| back.try_recv().ok()))
            .unwrap_or_default();
        pixels.resize(size[0] as usize * size[1] as usize * 4, 0);
        if gpu.gl.read_buffer(&gpu.buffer, &mut pixels) {
            self.submit(desktop.clone(), size, pixels, rows);
        } else {
            self.spare = Some(pixels);
        }
    }

    /// Hand bottom-up RGBA to the encoder, skipping if the queue is full.
    fn submit(&mut self, desktop: Desktop, size: [u32; 2], pixels: Vec<u8>, rows: ControlLayout) {
        if self.sender.is_none() {
            let (sender, frames) = sync_channel::<CaptureFrame>(1);
            let (give_back, returned) = sync_channel::<Vec<u8>>(2);
            match std::thread::Builder::new()
                .name("desktop capture".into())
                .spawn(move || encoder(&frames, &give_back))
            {
                Ok(worker) => {
                    self.sender = Some(sender);
                    self.returned = Some(returned);
                    self.worker = Some(worker);
                }
                Err(error) => {
                    log::warn!("desktop capture worker: {error}");
                    self.spare = Some(pixels);
                    return;
                }
            }
        }
        let Some(sender) = &self.sender else {
            self.spare = Some(pixels);
            return;
        };
        match sender.try_send(CaptureFrame {
            desktop,
            size,
            pixels,
            rows,
        }) {
            Ok(()) => {}
            // The encoder is behind: this capture is skipped, its buffer kept.
            Err(TrySendError::Full(frame) | TrySendError::Disconnected(frame)) => {
                self.spare = Some(frame.pixels);
            }
        }
    }
}

/// The capture worker: encode, publish, and give the buffer back.
fn encoder(frames: &Receiver<CaptureFrame>, give_back: &SyncSender<Vec<u8>>) {
    let mut ladder = Ladder::default();
    let mut last: Option<Sent> = None;
    while let Ok(mut frame) = frames.recv() {
        if frame.desktop.active() {
            let now = Instant::now();
            let print = fingerprint(&frame.pixels);
            match last
                .as_mut()
                .filter(|sent| sent.matches(print, frame.size, &frame.rows))
            {
                // The same picture as the last one sent (D514): nothing to
                // compress, and only a keep-alive copy now and then, or
                // at once for a lease that has none yet (D729).
                Some(sent) => {
                    if now.saturating_duration_since(sent.at) >= RESEND_UNCHANGED
                        || wants_again(&frame.desktop, &sent.rows)
                    {
                        frame.desktop.publish_with_rows(
                            sent.encoded_size,
                            sent.jpeg.clone(),
                            sent.rows.clone(),
                        );
                        sent.at = now;
                    }
                }
                None => match encode(frame.size, &mut frame.pixels, &mut ladder) {
                    Ok(encoded) => {
                        let jpeg = strobe_remote::client::encode_image(&encoded.jpeg);
                        frame.desktop.publish_with_rows(
                            encoded.size,
                            jpeg.clone(),
                            frame.rows.clone(),
                        );
                        last = Some(Sent {
                            print,
                            size: frame.size,
                            encoded_size: encoded.size,
                            jpeg,
                            rows: std::mem::take(&mut frame.rows),
                            at: now,
                        });
                    }
                    Err(error) => {
                        log::warn!("desktop capture: {error}");
                        frame.desktop.capture_failed(
                            "Host capture failed; resize the host window and pair again",
                        );
                    }
                },
            }
        } else {
            last = None;
        }
        // A full return queue drops this buffer; the app makes another.
        let _ = give_back.try_send(frame.pixels);
    }
}

/// Whether the lease holder lacks what the last picture sent would give
/// it (D729): a new lease has no frame, since the last one's went with it,
/// and one that has just asked for the controls has no rows for a picture
/// that has them. Either gets the cached picture now, not up to
/// [`RESEND_UNCHANGED`] later.
fn wants_again(desktop: &Desktop, rows: &ControlLayout) -> bool {
    desktop.frame().is_none()
        || (desktop.controls_wanted()
            && rows.valid()
            && !rows.rows.is_empty()
            && desktop.layout().is_none())
}

/// How often a picture that has not changed is sent again anyway: well
/// within the 3 s after which a controller takes a silent host for a
/// paused one (D514).
const RESEND_UNCHANGED: Duration = Duration::from_secs(1);

/// The picture last sent, to tell an unchanged capture from it.
struct Sent {
    print: u64,
    size: [u32; 2],
    encoded_size: [u32; 2],
    /// As sent: base64 JPEG.
    jpeg: String,
    /// Where it had its control rows (D515).
    rows: ControlLayout,
    at: Instant,
}

impl Sent {
    fn matches(&self, print: u64, size: [u32; 2], rows: &ControlLayout) -> bool {
        self.print == print && self.size == size && self.rows == *rows
    }
}

/// A 64-bit fingerprint of a capture, eight bytes a step: about a
/// millisecond for a 1080p window where compressing it takes tens (D514).
pub(crate) fn fingerprint(pixels: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let (words, tail) = pixels.as_chunks::<8>();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ pixels.len() as u64;
    for word in words {
        hash = (hash ^ u64::from_le_bytes(*word)).wrapping_mul(PRIME);
        hash ^= hash >> 29;
    }
    for byte in tail {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(PRIME);
    }
    hash
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.sender = None;
        if let Some(worker) = self.worker.take() {
            // Shutdown cannot recover a failed worker; it already reported captures.
            let _ = worker.join();
        }
    }
}

/// The encoder's steps from the best picture to the smallest, as (how many
/// times smaller each edge is, JPEG quality). A capture tries them in turn
/// until one fits [`MAX_JPEG`] (D406).
const LADDER: [(u32, u8); 8] = [
    (1, 90),
    (1, 75),
    (1, 60),
    (1, 45),
    (2, 75),
    (2, 60),
    (2, 45),
    (4, 60),
];

/// Captures in a row that fit in a third of [`MAX_JPEG`] before the
/// encoder tries the next better step again: five seconds at the stream
/// rate, so a picture that only just fits a step is not encoded twice
/// every other capture.
const CLIMB_AFTER: u32 = 25;

/// Where on [`LADDER`] the encoder is, kept from capture to capture so a
/// steady picture is encoded once.
#[derive(Debug, Default)]
struct Ladder {
    step: usize,
    easy: u32,
}

/// One encoded capture: what was sent and at what size.
struct Encoded {
    size: [u32; 2],
    jpeg: Vec<u8>,
}

fn limit_error(why: &str) -> image::ImageError {
    image::ImageError::IoError(io::Error::new(io::ErrorKind::InvalidData, why))
}

/// `rgb` (`size`, top-down) made `factor` times smaller on each edge, each
/// pixel the mean of the block it covers.
fn shrink(rgb: &[u8], size: [u32; 2], factor: u32) -> (Vec<u8>, [u32; 2]) {
    let factor = factor.max(1) as usize;
    let [width, height] = size.map(|edge| edge as usize);
    let small = [(width / factor).max(1), (height / factor).max(1)];
    let mut out = Vec::with_capacity(small[0] * small[1] * 3);
    for y in 0..small[1] {
        for x in 0..small[0] {
            let mut sum = [0_u32; 3];
            let mut count = 0_u32;
            for row in (y * factor..(y + 1) * factor).take_while(|row| *row < height) {
                let start = (row * width + x * factor) * 3;
                let end = (row * width + ((x + 1) * factor).min(width)) * 3;
                for pixel in rgb.get(start..end).unwrap_or_default().as_chunks::<3>().0 {
                    for (total, channel) in sum.iter_mut().zip(pixel) {
                        *total += u32::from(*channel);
                    }
                    count += 1;
                }
            }
            let count = count.max(1);
            out.extend(sum.map(|total| (total / count) as u8));
        }
    }
    (out, small.map(|edge| edge as u32))
}

/// Encodes a bottom-up RGBA capture, from `ladder`'s step down until it
/// fits [`MAX_JPEG`]; it fails only when the smallest step is too big.
fn encode(
    size: [u32; 2],
    pixels: &mut [u8],
    ladder: &mut Ladder,
) -> Result<Encoded, image::ImageError> {
    let [width, height] = size;
    let stride = width as usize * 4;
    if width == 0
        || height == 0
        || width > MAX_EDGE
        || height > MAX_EDGE
        || pixels.len() != stride * height as usize
    {
        return Err(image::ImageError::IoError(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid capture dimensions",
        )));
    }
    for y in 0..height as usize / 2 {
        let other = height as usize - 1 - y;
        let (top, bottom) = pixels.split_at_mut(other * stride);
        top[y * stride..(y + 1) * stride].swap_with_slice(&mut bottom[..stride]);
    }
    let rgb: Vec<u8> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| pixel[..3].iter().copied())
        .collect();
    let mut shrunk: Option<(u32, Vec<u8>, [u32; 2])> = None;
    let mut step = ladder.step.min(LADDER.len() - 1);
    loop {
        let Some(&(factor, quality)) = LADDER.get(step) else {
            return Err(limit_error("capture exceeds JPEG limit"));
        };
        let (source, source_size) = if factor == 1 {
            (rgb.as_slice(), size)
        } else {
            if shrunk.as_ref().is_none_or(|(made, _, _)| *made != factor) {
                let (small, small_size) = shrink(&rgb, size, factor);
                shrunk = Some((factor, small, small_size));
            }
            match shrunk.as_ref() {
                Some((_, small, small_size)) => (small.as_slice(), *small_size),
                None => (rgb.as_slice(), size),
            }
        };
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality).encode(
            source,
            source_size[0],
            source_size[1],
            image::ExtendedColorType::Rgb8,
        )?;
        if jpeg.len() <= MAX_JPEG {
            // Back up a step only after a run of captures with room to spare.
            ladder.easy = if step > 0 && jpeg.len() <= MAX_JPEG / 3 {
                ladder.easy + 1
            } else {
                0
            };
            ladder.step = step;
            if ladder.easy >= CLIMB_AFTER {
                ladder.step = step - 1;
                ladder.easy = 0;
            }
            return Ok(Encoded {
                size: source_size,
                jpeg,
            });
        }
        ladder.easy = 0;
        step += 1;
        if step >= LADDER.len() {
            ladder.step = LADDER.len() - 1;
            return Err(limit_error("capture exceeds JPEG limit"));
        }
        log::debug!(
            "desktop capture: {} KiB is over the limit; trying {}x smaller at quality {} (D406)",
            jpeg.len() / 1024,
            LADDER.get(step).map_or(1, |(factor, _)| *factor),
            LADDER.get(step).map_or(0, |(_, quality)| *quality)
        );
    }
}

#[derive(Default)]
struct View {
    clipboard: Option<String>,
    note: String,
    revision: u64,
    image: Option<Arc<egui::ColorImage>>,
    size: [u32; 2],
    ready: bool,
    stage: Stage,
    /// The connection reuses a saved pairing, so no approval is awaited.
    reconnecting: bool,
    /// The connection proves a trust file (D288/D294): no code, no
    /// approval, and it retries by itself when it drops.
    trusted: bool,
    /// The host's controls as data (D513): the latest publication, each
    /// bank with its definitions (kept from an earlier one when this one
    /// left them out).
    controls: Option<(u64, Vec<SyncedBank>)>,
    /// Where the last few frames have their control rows, by revision
    /// (D515, D519). A frame's rows arrive just before it, so the picture
    /// still shown needs the one before the newest.
    layouts: VecDeque<(u64, ControlLayout)>,
    /// The host's performance feed (D567), when it has one.
    perf: crate::perf_feed::Feed,
    /// The link meter's last reading as a line (D871), empty before one.
    link: String,
    /// The host's UI as drawing data (D870): frames decoded and waiting
    /// for the viewer, in order, by revision.
    paint: VecDeque<(u64, paint::Frame)>,
    /// What the frames in [`Self::paint`] weigh, inflated (D874).
    paint_bytes: usize,
    /// The viewer could not use a frame: the worker asks the host to start
    /// again with a whole one.
    paint_resync: bool,
    /// Moves with every session the host accepts on this connection's
    /// worker: a trusted reconnect is a new one (D727).
    session: u64,
    /// The host's scene preview (D878), decoded off the viewer's thread:
    /// the newest, since an older one is never worth showing.
    preview: Option<PreviewPicture>,
    /// The host takes the preview request, so the viewer offers its switch.
    preview_supported: bool,
}

/// One scene preview from the host (D878).
struct PreviewPicture {
    revision: u64,
    image: Arc<egui::ColorImage>,
    /// When it arrived, to tell a stalled stream from a live one.
    at: Instant,
}

/// The preview the viewer shows: one texture kept for the connection and set
/// again for each new picture, and where and since when it is drawn.
#[derive(Default)]
struct ShownPreview {
    texture: Option<egui::TextureHandle>,
    image: Option<Arc<egui::ColorImage>>,
    /// The revision of the picture last taken.
    revision: Option<u64>,
    heard: Option<Instant>,
    /// It was drawn dimmed, as stalled, last frame.
    dim: bool,
}

impl ShownPreview {
    /// Lets go of the picture shown, and what it was drawn from.
    fn forget(&mut self) {
        *self = Self::default();
    }
}

/// How long the preview may go without a new picture before the viewer
/// dims it (D878). A still scene is sent again every second.
const PREVIEW_STALL: Duration = Duration::from_secs(2);

/// The largest edge of a preview picture the viewer decodes. The host
/// sends 384; a picture much bigger is not one of its own.
const PREVIEW_MAX_EDGE: u32 = 1024;

/// Decodes a preview JPEG, bounded: a picture over [`PREVIEW_MAX_EDGE`] on
/// either edge, or one that is not a JPEG, is refused.
fn decode_preview(jpeg: &[u8]) -> io::Result<egui::ColorImage> {
    let dimensions = image::ImageReader::with_format(Cursor::new(jpeg), image::ImageFormat::Jpeg)
        .into_dimensions()
        .map_err(io::Error::other)?;
    if dimensions.0 == 0
        || dimensions.1 == 0
        || dimensions.0 > PREVIEW_MAX_EDGE
        || dimensions.1 > PREVIEW_MAX_EDGE
    {
        return Err(io::Error::other("Host preview exceeds its limits"));
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(jpeg), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(PREVIEW_MAX_EDGE);
    limits.max_image_height = Some(PREVIEW_MAX_EDGE);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(io::Error::other)?.to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [dimensions.0 as usize, dimensions.1 as usize],
        image.as_raw(),
    ))
}

/// How many frames' layouts a controller keeps: the picture shown is at
/// most a frame or two behind the newest rows.
const LAYOUTS_KEPT: usize = 4;

/// Where a connection stands, for the viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// Connecting, or waiting for the host's operator to approve.
    #[default]
    Connecting,
    /// The host accepted this desktop. Frames arrive, or are paused.
    Live,
    /// Over, and why. The last image, if any, stays on screen.
    Ended(End),
    /// A trusted connection (D294) that dropped, or could not be made yet,
    /// and is being tried again: this is attempt `n`, waiting out its
    /// backoff or in flight. The last image, if any, stays on screen. It
    /// ends only when the person disconnects or the host refuses.
    Reconnecting(u32),
}

/// Why a connection ended, which decides what the viewer offers next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Nobody approved this desktop on the host in time.
    TimedOut,
    /// The host answered no: a wrong or stale code, or a revoked pairing.
    Refused,
    /// The host or the network went away, or the host dropped this desktop,
    /// after it had accepted it.
    Lost,
    /// The host could not be reached, or dropped the attempt before it
    /// accepted this desktop.
    Unreachable,
    /// The host's paint stream is another version's, which this one cannot
    /// read (D874).
    Mismatch,
}

struct Credential {
    address: std::net::SocketAddr,
    token: String,
}

/// How long a connection waits for the host's operator to approve this
/// desktop before it gives up and says so (item 2 of the T480 to RX 580
/// test: it used to wait for ever).
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

/// The host address a person typed, as a socket address. A bare IP address
/// takes the remote's default port, so "192.168.1.20" is enough.
pub fn parse_host(text: &str) -> Result<SocketAddr, &'static str> {
    let text = text.trim();
    if let Ok(address) = text.parse::<SocketAddr>() {
        return Ok(address);
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, strobe_remote::server::DEFAULT_PORT));
    }
    Err("Enter the host's address, for example 192.168.1.20 (add :port if it is not 47812).")
}

/// Whether a connection has waited long enough for approval.
fn approval_expired(waited: Duration, limit: Duration) -> bool {
    waited >= limit
}

/// The viewer's line while it waits: the time spent, and when it stops.
fn waiting_text(waited: Duration, limit: Duration) -> String {
    format!(
        "Waiting {} s of {} s",
        waited.as_secs().min(limit.as_secs()),
        limit.as_secs()
    )
}

/// What to do on the host while this desktop waits.
fn wait_hint(reconnecting: bool, trusted: bool) -> &'static str {
    if trusted {
        "Proving the trust file to the host needs no approval. If this takes more than a few \
         seconds, check that Strobe is running on the host with --remote, \
         --allow-desktop-control and --remote-trust, on the same network."
    } else if reconnecting {
        "Reconnecting with the saved pairing needs no approval. If this takes more than a few \
         seconds, check that Strobe is running on the host and on the same network."
    } else {
        "On the host, a request from this desktop appears in Settings > Remote, and the \
         title bar says so: press Approve."
    }
}

/// What the viewer says when nobody approved in time.
fn timed_out_text(limit: Duration, reconnecting: bool) -> String {
    if reconnecting {
        format!(
            "The host did not answer within {} s. Check that Strobe is running there on the \
             same network, then reconnect.",
            limit.as_secs()
        )
    } else {
        format!(
            "The host did not approve this desktop within {} s. Ask again, and press Approve \
             on the host when the request appears.",
            limit.as_secs()
        )
    }
}

/// What the viewer says when the host answers no before the session starts.
///
/// The host's own words ("not paired, or revoked") are right for a phone
/// and no help to the person at this desktop, so each code says what to do
/// next: ask again, and approve on the host (D468).
fn refusal_text(code: ErrorCode, host_message: &str) -> String {
    const WHERE: &str = "On the host, Settings > Remote needs the remote on and full desktop \
                         control allowed; ask again from here and press Approve there.";
    match code {
        ErrorCode::Unauthorized => format!(
            "The host no longer knows this desktop (not paired, or the pairing was revoked). \
             {WHERE}"
        ),
        ErrorCode::PairingRejected => format!("The host said no ({host_message}). {WHERE}"),
        ErrorCode::Unavailable
        | ErrorCode::VersionMismatch
        | ErrorCode::InvalidState
        | ErrorCode::InvalidRequest
        | ErrorCode::Busy => host_message.to_string(),
    }
}

/// A failure's reason as a sentence: capitalised, with one full stop. The
/// card's heading says what kind of failure it was.
fn lost_text(reason: &str) -> String {
    let reason = reason.trim().trim_end_matches('.');
    let mut chars = reason.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => "The connection ended.".to_string(),
    }
}

/// Records how a connection ended. The first ending stands: a later error
/// from the same worker (the socket it closed itself) does not replace it.
fn end(view: &Mutex<View>, how: End, note: String) {
    let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
    if !matches!(view.stage, Stage::Ended(_)) {
        // The viewer's card says it; the log keeps it for a report.
        log::info!("desktop controller: ended ({how:?}): {note}");
        view.stage = Stage::Ended(how);
        view.note = note;
    }
    view.ready = false;
}

/// Controller state owned by the app. Address/code edits are presentation
/// state; connecting is performed through an Action after the UI pass.
pub struct Controller {
    /// The host's address, e.g. 192.168.1.20 or 192.168.1.20:47812. Empty
    /// until the person types one; the form shows a hint, not a value.
    pub address: String,
    /// One-time code shown by the host; cleared immediately on connect.
    pub code: String,
    /// Venue mode (D294): connect by proving a trust file instead of typing
    /// a code. The form's checkbox; remembered across launches.
    pub use_trust: bool,
    /// Where the trust file is, as typed. Only this path is remembered,
    /// never the file's contents.
    pub trust_path: String,
    /// This laptop's id on the host's list: stable across launches, and
    /// valid for the protocol (`trust::valid_controller_id`).
    pub controller_id: String,
    /// The address, the trust file and its switch as last looked at, to tell
    /// a person's edit from what the command line filled in (D1263).
    seen: (String, String, bool),
    /// The current (or last) connection proves a trust file, so it retries
    /// by itself and a refusal offers Reconnect rather than a new code.
    trusted: bool,
    view: Arc<Mutex<View>>,
    sender: Option<SyncSender<Input>>,
    worker: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TimedStream>>>,
    texture: Option<egui::TextureHandle>,
    texture_context: Option<egui::Context>,
    revision: u64,
    focused: bool,
    credential: Arc<Mutex<Option<Credential>>>,
    input_note: String,
    input_frame: Option<(egui::Context, u64)>,
    /// When the current connection began, for the elapsed time it shows.
    started: Option<Instant>,
    /// How long it waits for approval before it gives up.
    approval_limit: Duration,
    /// Something asked for the connect form to be brought into view and
    /// focused (the command palette, or a failed connection's retry).
    reveal: bool,
    /// The waiting card's heading and time line, and the whole second they
    /// were formatted for: they change once a second, not every frame.
    waiting: Option<(u64, String, String)>,
    /// The stage and readiness the viewer last drew, so the app redraws it
    /// when the worker changes either ([`Self::needs_redraw`]).
    shown: Option<(Stage, bool)>,
    /// The host's controls, drawn here (D513), and the publication drawn.
    mirror: crate::remote_controls::Mirror,
    controls_revision: Option<u64>,
    /// Where the last few pictures have their control rows, drawn over by
    /// the copies here (D515, D519), as the worker last had them.
    layouts: VecDeque<(u64, ControlLayout)>,
    /// A press began on a row drawn here: the pointer stays here until it
    /// is released, and none of it goes to the host.
    local_drag: bool,
    /// Where this computer's pointer was last seen over the window. A wheel
    /// can come in a pass that has lost it (the cursor left and came back
    /// between passes), and it still scrolls what the pointer is on.
    last_hover: Option<Pos2>,
    /// Edits made here, for the worker to send.
    edits: Option<SyncSender<ControlEdit>>,
    /// When the rows were last drawn, for their eased outputs.
    drawn: Option<Instant>,
    /// The rows drawn last frame are still easing, so the viewer wants its
    /// next frame at the ordinary window's rate (D725).
    easing: bool,
    /// Whether rows were drawn last frame, so a change is logged once.
    rows_shown: bool,
    /// The connection's session the viewer last drew (D727).
    session: u64,
    /// The host's performance feed as the worker last had it (D567), and
    /// the strip's line for its newest sample.
    perf: crate::perf_feed::Feed,
    perf_text: String,
    /// The link meter's line (D871), as the worker last had it.
    link_text: String,
    /// The host's UI as drawing data (D870), when it sends it.
    canvas: paint::Canvas,
    /// Where this computer's status line sits over the drawing: the
    /// pointer there stays here.
    overlay: Option<egui::Rect>,
    /// Whether the person wants the host's scene preview (D878): on until
    /// they turn it off, kept across connections. The worker reads it.
    preview_on: Arc<AtomicBool>,
    /// Wakes the worker when the viewer queues input, an edit or a wish,
    /// and when the host's reader thread has a message (L-22).
    wake: Arc<strobe_remote::desktop::Wake>,
    /// The preview drawn over the host's (D878).
    shown_preview: ShownPreview,
    preview_supported: bool,
}

impl Default for Controller {
    fn default() -> Self {
        Self {
            address: String::new(),
            code: String::new(),
            use_trust: false,
            trust_path: String::new(),
            seen: (String::new(), String::new(), false),
            controller_id: String::new(),
            trusted: false,
            view: Arc::new(Mutex::new(View::default())),
            sender: None,
            worker: None,
            stop: Arc::new(AtomicBool::new(false)),
            socket: Arc::new(Mutex::new(None)),
            texture: None,
            texture_context: None,
            revision: 0,
            focused: false,
            credential: Arc::new(Mutex::new(None)),
            input_note: String::new(),
            input_frame: None,
            started: None,
            approval_limit: APPROVAL_TIMEOUT,
            reveal: false,
            waiting: None,
            shown: None,
            mirror: crate::remote_controls::Mirror::default(),
            controls_revision: None,
            layouts: VecDeque::new(),
            local_drag: false,
            last_hover: None,
            edits: None,
            drawn: None,
            easing: false,
            rows_shown: false,
            session: 0,
            perf: crate::perf_feed::Feed::default(),
            perf_text: String::new(),
            link_text: String::new(),
            canvas: paint::Canvas::default(),
            overlay: None,
            preview_on: Arc::new(AtomicBool::new(true)),
            wake: Arc::default(),
            shown_preview: ShownPreview::default(),
            preview_supported: false,
        }
    }
}

impl Controller {
    /// Whether the remote view has replaced the local shell.
    pub fn active(&self) -> bool {
        self.worker.is_some()
    }

    /// The controller a launch starts with, and what to do first (D294).
    ///
    /// The form starts from what was remembered: the trust file's path, and
    /// whether it was in use, and this laptop's `controller_id`.
    /// `--control HOST:PORT` then decides the first action. With
    /// `--remote-trust FILE` it opens straight into the viewer (the file is
    /// used even if the form had it off). Without, it opens the form with
    /// the address filled in and the trust option off, for pairing with a
    /// code: a remembered trust file never connects by itself.
    pub fn at_launch(
        remembered: &crate::prefs::RemotePref,
        control: Option<SocketAddr>,
        trust_file: Option<&std::path::Path>,
    ) -> (Self, Option<crate::ui::Action>) {
        let mut controller = Self::default();
        controller
            .controller_id
            .clone_from(&remembered.controller_id);
        controller.trust_path.clone_from(&remembered.trust_file);
        controller.use_trust = remembered.use_trust;
        controller.address.clone_from(&remembered.host);
        let first = control.map(|address| {
            controller.address = address.to_string();
            match trust_file {
                Some(file) => {
                    controller.trust_path = file.display().to_string();
                    controller.use_trust = true;
                    crate::ui::Action::ConnectDesktop
                }
                None => {
                    controller.use_trust = false;
                    crate::ui::Action::ControlAnotherDesktop
                }
            }
        });
        controller.seen = (
            controller.address.clone(),
            controller.trust_path.clone(),
            controller.use_trust,
        );
        (controller, first)
    }

    /// Puts what a person changed in the form since the last call in `into`:
    /// the address, the trust file's path (never its contents) and whether
    /// it is used, so what was typed is there at the next launch whether or
    /// not Connect was pressed (D1263). What `--control` and
    /// `--remote-trust` filled in is not an edit.
    pub fn keep_edits(&mut self, into: &mut crate::prefs::RemotePref) {
        let (address, trust_path, use_trust) = &mut self.seen;
        if *address != self.address {
            address.clone_from(&self.address);
            self.address.trim().clone_into(&mut into.host);
        }
        if *trust_path != self.trust_path {
            trust_path.clone_from(&self.trust_path);
            into.trust_file = trusted::clean_path(&self.trust_path).to_string();
        }
        if *use_trust != self.use_trust {
            *use_trust = self.use_trust;
            into.use_trust = self.use_trust;
        }
    }

    /// What the form should remember after a Connect: the trust file's
    /// path (never its contents) and whether it is in use.
    pub fn remembered(&self, into: &mut crate::prefs::RemotePref) {
        into.trust_file = trusted::clean_path(&self.trust_path).to_string();
        into.use_trust = self.use_trust;
    }

    /// Points the form at a Strobe found on the network, for its Connect.
    /// A code left in the form is dropped. The trust option stays as the
    /// operator left it: with a trust file chosen, the Connect proves it and
    /// the host accepts with no approval; without one, the host is asked
    /// (D468, D509).
    pub fn choose_found(&mut self, address: SocketAddr) {
        self.address = address.to_string();
        self.code.clear();
    }

    /// Start a fresh pairing session; no bearer secret is saved or logged.
    pub fn connect(&mut self) {
        self.disconnect();
        let address = match parse_host(&self.address) {
            Ok(address) => address,
            Err(note) => {
                self.set_note(note);
                return;
            }
        };
        // Show the address as it will be used, port included.
        self.address = address.to_string();
        let trust = if self.use_trust {
            // The whole path, shown and remembered as the file really read.
            self.trust_path = trusted::whole_path(&self.trust_path);
            match trusted::load_plan(&self.trust_path, &self.controller_id) {
                Ok(plan) => Some(plan),
                Err(note) => {
                    self.set_note(&note);
                    return;
                }
            }
        } else {
            None
        };
        // A trust file replaces the code; one typed as well is dropped.
        let code = std::mem::take(&mut self.code);
        let code = if trust.is_some() { String::new() } else { code };
        // With no code and no pairing held, the worker asks the host to
        // approve this desktop (D468).
        let remembered = self.remembers(address);
        self.trusted = trust.is_some();
        if trust.is_some() {
            log::info!(
                "desktop controller: connecting to {address} as {} with a trust file",
                self.controller_id
            );
        }
        self.view = Arc::new(Mutex::new(View {
            note: "Connecting".into(),
            reconnecting: trust.is_none() && code.trim().is_empty() && remembered,
            trusted: trust.is_some(),
            ..View::default()
        }));
        self.started = Some(Instant::now());
        self.perf = crate::perf_feed::Feed::default();
        self.perf_text.clear();
        self.link_text.clear();
        self.stop = Arc::new(AtomicBool::new(false));
        // A fresh slot, so a worker still ending from the last connection
        // cannot overwrite this one's interrupter.
        self.socket = Arc::new(Mutex::new(None));
        let name = if strobe_remote::trust::valid_controller_id(&self.controller_id) {
            self.controller_id.clone()
        } else {
            strobe_remote::trust::controller_id_for(&trusted::computer_name(), [0; 4])
        };
        let link = Link {
            address,
            code,
            name,
            approval_limit: self.approval_limit,
            view: Arc::clone(&self.view),
            stop: Arc::clone(&self.stop),
            socket: Arc::clone(&self.socket),
            credential: Arc::clone(&self.credential),
            preview_wish: Arc::clone(&self.preview_on),
            wake: Arc::clone(&self.wake),
            trust,
        };
        let (sender, inputs) = sync_channel(512);
        let (edits, edited) = sync_channel(512);
        match std::thread::Builder::new()
            .name("desktop controller".into())
            .spawn(move || work(&link, &inputs, &edited))
        {
            Ok(worker) => {
                self.sender = Some(sender);
                self.edits = Some(edits);
                self.worker = Some(worker);
            }
            Err(error) => {
                self.started = None;
                self.set_note(&error.to_string());
            }
        }
    }

    fn set_note(&self, note: &str) {
        self.view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .note = note.to_string();
    }

    /// Whether a pairing for `address` is held in memory, so a blank code
    /// reconnects without the host's approval.
    fn remembers(&self, address: SocketAddr) -> bool {
        self.credential
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|credential| credential.address == address)
    }

    /// Asks for the connect form to be brought into view and focused the
    /// next time Settings draws it.
    pub fn reveal_form(&mut self) {
        self.reveal = true;
    }

    /// Whether [`Self::reveal_form`] asked and the form has not been shown
    /// since: Settings turns to the page the form is on.
    pub fn reveal_pending(&self) -> bool {
        self.reveal
    }

    /// Takes the request [`Self::reveal_form`] made, once.
    pub fn take_reveal(&mut self) -> bool {
        std::mem::take(&mut self.reveal)
    }

    /// Close the socket before joining; stale input is never replayed.
    pub fn disconnect(&mut self) {
        let was_active = self.worker.is_some();
        self.stop.store(true, Ordering::Relaxed);
        if let Some(socket) = self
            .socket
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            // A socket already closed by the peer is equally interrupted.
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.sender = None;
        if let Some(worker) = self.worker.take()
            && worker.is_finished()
        {
            // The worker's visible status carries errors; shutdown only joins it.
            let _ = worker.join();
        }
        // An unfinished worker is left to end by itself, never joined here:
        // this is the frame loop's thread, and a worker still connecting
        // has no socket to interrupt yet (up to 3 s to connect and 5 s for
        // the handshake). It sees `stop` at its next turn and touches only
        // its own connection's state.
        {
            // The last image is only worth keeping while the viewer shows
            // it. What the form says afterwards must be true of now.
            let mut view = self.view.lock().unwrap_or_else(PoisonError::into_inner);
            view.image = None;
            view.controls = None;
            view.layouts.clear();
            if was_active {
                match view.stage {
                    Stage::Connecting => view.note = "Connection cancelled.".into(),
                    Stage::Live => view.note = "Disconnected from the host.".into(),
                    Stage::Reconnecting(_) => {
                        view.note = "Disconnected from the host. Not reconnecting.".into();
                    }
                    Stage::Ended(_) => {}
                }
            }
        }
        self.started = None;
        self.waiting = None;
        self.shown = None;
        self.edits = None;
        self.mirror = crate::remote_controls::Mirror::default();
        self.controls_revision = None;
        self.layouts.clear();
        self.local_drag = false;
        self.last_hover = None;
        self.drawn = None;
        self.easing = false;
        self.session = 0;
        self.perf = crate::perf_feed::Feed::default();
        self.perf_text.clear();
        self.link_text.clear();
        self.texture = None;
        self.texture_context = None;
        self.shown_preview.forget();
        self.preview_supported = false;
        self.revision = 0;
        self.focused = false;
        self.input_note.clear();
        self.input_frame = None;
    }

    /// Whether the viewer has something new to draw: an image from the
    /// host, or a stage or readiness the worker changed since the last
    /// [`Self::show`]. The app redraws an idle viewer slowly and brings the
    /// next redraw forward for this (D302). One lock, no allocation.
    ///
    /// Rows drawn here that are still easing to a new value say so too
    /// (D725): the app paces the viewer by this alone, not by egui's
    /// repaint requests, so an ease asked for that way moved twice a second.
    pub fn needs_redraw(&self) -> bool {
        if self.easing {
            return true;
        }
        let view = self.view.lock().unwrap_or_else(PoisonError::into_inner);
        view.session != self.session
            || (view.image.is_some() && view.revision != self.revision)
            || self.shown != Some((view.stage, view.ready))
            || view.controls.as_ref().map(|(revision, _)| *revision) != self.controls_revision
            || view.perf.taken() != self.perf.taken()
            || !view.paint.is_empty()
            || view
                .preview
                .as_ref()
                .is_some_and(|picture| self.shown_preview.revision != Some(picture.revision))
            || (self.shown_preview.dim
                != view
                    .preview
                    .as_ref()
                    .is_some_and(|picture| picture.at.elapsed() > PREVIEW_STALL))
    }

    /// Status for Settings or the always-visible viewer toolbar.
    pub fn note(&self) -> String {
        self.view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .note
            .clone()
    }

    fn send(&mut self, event: Input) {
        if let Some(sender) = &self.sender {
            match sender.try_send(event) {
                Ok(()) => self.wake.notify(),
                // A worker held up has a full queue. A pointer position is
                // let go (D726): the next move or press carries a newer
                // one, and the host's edges are all still in order.
                Err(TrySendError::Full(Input::Move { .. })) => {}
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                    // A trusted connection does not stop: closing its socket
                    // makes the worker see the drop and try again (D294).
                    if !self.trusted {
                        self.stop.store(true, Ordering::Relaxed);
                    }
                    if let Some(socket) = self
                        .socket
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_ref()
                    {
                        // A peer-closed socket already satisfies the interruption.
                        let _ = socket.shutdown(Shutdown::Both);
                    }
                    if self.trusted {
                        self.view
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .ready = false;
                        return;
                    }
                    // Ended, not paused: no frame is coming back on this
                    // connection, and a held pairing offers Reconnect.
                    end(
                        &self.view,
                        End::Lost,
                        "The desktop connection was interrupted: input could not reach the host."
                            .into(),
                    );
                }
            }
        }
    }

    /// Entire remote control window, with a local disconnect button that
    /// cannot be captured by the host or forwarded as a remote click.
    ///
    /// What fills the window follows the connection's stage: a waiting
    /// card with the time spent while the host has yet to approve, the
    /// host's window while it is live, and, once it has ended, the last
    /// image the host sent, dimmed and read-only, under a card saying why
    /// and what to do next.
    pub fn show(&mut self, ui: &mut egui::Ui, actions: &mut Vec<crate::ui::Action>) {
        if ui.input_mut(|input| {
            input.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::F12,
            )
        }) {
            actions.push(crate::ui::Action::DisconnectDesktop);
        }
        let (size, ready, stage, note, reconnecting, trusted) = {
            let mut view = self.view.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(text) = view.clipboard.take() {
                ui.ctx().copy_text(text);
            }
            if (view.revision != self.revision || self.texture_context.as_ref() != Some(ui.ctx()))
                && let Some(image) = view.image.clone()
            {
                if self.texture_context.as_ref() != Some(ui.ctx()) {
                    self.texture = None;
                }
                match &mut self.texture {
                    Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                    None => {
                        self.texture = Some(ui.ctx().load_texture(
                            "remote desktop",
                            image,
                            egui::TextureOptions::LINEAR,
                        ))
                    }
                }
                self.revision = view.revision;
                self.texture_context = Some(ui.ctx().clone());
            }
            if view.session != self.session {
                // The worker began a new session (D727): what was drawn
                // from the last one's controls and rows goes too.
                self.session = view.session;
                self.mirror = crate::remote_controls::Mirror::default();
                self.controls_revision = None;
                self.layouts.clear();
                self.canvas.clear();
                self.shown_preview.forget();
            }
            // The host's scene preview (D878): the newest picture goes into
            // the one texture kept for it, only when it is a new picture; a
            // still scene's repeat moves the clock and nothing else.
            match &view.preview {
                Some(picture) if self.shown_preview.revision != Some(picture.revision) => {
                    self.shown_preview.revision = Some(picture.revision);
                    self.shown_preview.heard = Some(picture.at);
                    let same = self
                        .shown_preview
                        .image
                        .as_ref()
                        .is_some_and(|image| Arc::ptr_eq(image, &picture.image));
                    if !same || self.shown_preview.texture.is_none() {
                        match &mut self.shown_preview.texture {
                            Some(texture) => {
                                texture
                                    .set(Arc::clone(&picture.image), egui::TextureOptions::LINEAR);
                            }
                            None => {
                                self.shown_preview.texture = Some(ui.ctx().load_texture(
                                    "remote preview",
                                    Arc::clone(&picture.image),
                                    egui::TextureOptions::LINEAR,
                                ));
                            }
                        }
                        self.shown_preview.image = Some(Arc::clone(&picture.image));
                    }
                }
                Some(_) => {}
                None => self.shown_preview.forget(),
            }
            self.preview_supported = view.preview_supported;
            // The host's UI as data (D870), every frame in order: each
            // builds on the ones before.
            while let Some((revision, frame)) = view.paint.pop_front() {
                if frame.reset {
                    // A new stream: the rows of the old one must not stay
                    // over it, whatever the new one's first layout is
                    // (D874). A layout of this frame's revision arrived
                    // just before it, and stays.
                    forget_rows_before(&mut self.layouts, revision);
                    forget_rows_before(&mut view.layouts, revision);
                }
                if let Err(why) = self.canvas.apply(ui.ctx(), revision, frame) {
                    log::warn!(
                        "desktop controller: a paint frame was not usable ({why}); asking for a whole one"
                    );
                    self.canvas.clear();
                    view.paint.clear();
                    view.paint_resync = true;
                    break;
                }
            }
            view.paint_bytes = 0;
            if let Some(revision) = self.canvas.revision() {
                // The rows go under the drawing's revision (D515).
                self.revision = revision;
            }
            if let Some((revision, banks)) = &view.controls
                && self.controls_revision != Some(*revision)
            {
                self.mirror.take(*revision, banks, Instant::now());
                self.controls_revision = Some(*revision);
            }
            if view.layouts.back().map(|(revision, _)| *revision)
                != self.layouts.back().map(|(revision, _)| *revision)
            {
                self.layouts.clone_from(&view.layouts);
            }
            if view.perf.taken() != self.perf.taken() {
                self.perf.clone_from(&view.perf);
                self.perf_text = self
                    .perf
                    .latest()
                    .map(crate::perf_feed::summary)
                    .unwrap_or_default();
            }
            if view.link != self.link_text {
                self.link_text.clone_from(&view.link);
            }
            (
                view.size,
                view.ready,
                view.stage,
                view.note.clone(),
                view.reconnecting,
                view.trusted,
            )
        };
        self.shown = Some((stage, ready));
        // This computer adds no bar of its own (D870): its line sits small at
        // the right end of the bottom status bar in every state, over the
        // host's hint while live, and takes no room from the host's window.
        let address = &self.address;
        let perf_text = &self.perf_text;
        let link_text = &self.link_text;
        let input_note = &self.input_note;
        let leave = match stage {
            Stage::Connecting => "Cancel",
            Stage::Reconnecting(_) => "Disconnect",
            Stage::Live | Stage::Ended(_) => "Return to local Strobe",
        };
        let live = matches!(stage, Stage::Live);
        let preview_offered = self.preview_supported && self.canvas.ready();
        let preview_wish = &self.preview_on;
        let preview_on = preview_wish.load(Ordering::Relaxed);
        let shown = egui::Area::new(egui::Id::unique("desktop controller status"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-8.0, -1.0))
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    if !input_note.is_empty() {
                        ui.small(input_note.as_str());
                    }
                    if live && preview_offered {
                        // The host's live preview (D878): on until turned off.
                        let label = if preview_on { "Hide preview" } else { "Show preview" };
                        if ui
                            .add(egui::Button::new(label).small())
                            .on_hover_text(
                                "The host's scene preview, sent as a small picture a few times a second",
                            )
                            .clicked()
                        {
                            preview_wish.store(!preview_on, Ordering::Relaxed);
                            self.wake.notify();
                        }
                    }
                    let label = ui.small(format!("Controlling {address}"));
                    if live {
                        let mut hover = note.clone();
                        for line in [perf_text, link_text] {
                            if !line.is_empty() {
                                hover.push('\n');
                                hover.push_str(line);
                            }
                        }
                        label.on_hover_text(hover);
                    }
                    if ui.add(egui::Button::new(leave).small()).clicked() {
                        actions.push(crate::ui::Action::DisconnectDesktop);
                    }
                });
            });
        self.overlay = Some(shown.response.rect);
        // Only a live, ready viewer draws rows, and so has rows easing.
        self.easing = false;
        match stage {
            Stage::Connecting => {
                let waited = self.started.map_or(Duration::ZERO, |began| began.elapsed());
                // The count moves on without any input arriving: repaint
                // when it next changes, once a second.
                ui.ctx().request_repaint_after(
                    Duration::from_secs(1)
                        .saturating_sub(Duration::from_nanos(u64::from(waited.subsec_nanos()))),
                );
                let second = waited.as_secs();
                if self.waiting.as_ref().is_none_or(|(at, ..)| *at != second) {
                    self.waiting = Some((
                        second,
                        format!("Connecting to {}", self.address),
                        waiting_text(waited, self.approval_limit),
                    ));
                }
                if let Some((_, heading, line)) = &self.waiting {
                    card(
                        ui.ctx(),
                        heading,
                        &[line, wait_hint(reconnecting, trusted)],
                        None,
                    );
                }
            }
            Stage::Reconnecting(_) => {
                // The attempt changes on its own schedule, with no input.
                ui.ctx().request_repaint_after(Duration::from_millis(500));
                if let Some(texture) = &self.texture {
                    dimmed_image(ui, texture.id(), size);
                }
                // The attempt is in the note beneath, with the wait; not twice.
                let heading = "Reconnecting\u{2026}";
                let advice = if self.texture.is_some() {
                    "The dimmed picture is the last image the host sent. It is read-only."
                } else {
                    "Nothing has been received from the host yet."
                };
                card(ui.ctx(), heading, &[note.as_str(), advice], None);
            }
            Stage::Ended(how) => {
                let (heading, advice) = match how {
                    End::TimedOut => ("No approval from the host", None),
                    End::Refused => ("The host refused this desktop", None),
                    End::Lost => (
                        "Connection lost",
                        Some(
                            "The dimmed picture is the last image the host sent. It is \
                             read-only.",
                        ),
                    ),
                    End::Unreachable => ("Could not connect to the host", None),
                    End::Mismatch => (
                        "The host is a different Strobe version",
                        Some("Update Strobe on the host and on this computer to the same version."),
                    ),
                };
                if let Some(texture) = &self.texture {
                    dimmed_image(ui, texture.id(), size);
                }
                // A trusted connection needs no pairing held: pressing
                // Reconnect proves the file again.
                let reconnect = self.trusted || self.remembers_current();
                let with_advice;
                let alone;
                let lines: &[&str] = match advice.filter(|_| self.texture.is_some()) {
                    Some(advice) => {
                        with_advice = [note.as_str(), advice];
                        &with_advice
                    }
                    None => {
                        alone = [note.as_str()];
                        &alone
                    }
                };
                let mut offer = |ui: &mut egui::Ui| {
                    if reconnect {
                        if remote_button(ui, "Reconnect").clicked() {
                            actions.push(crate::ui::Action::ConnectDesktop);
                        }
                    } else if remote_button(ui, "Ask again").clicked() {
                        actions.push(crate::ui::Action::ConnectDesktop);
                    }
                };
                card(ui.ctx(), heading, lines, Some(&mut offer));
            }
            Stage::Live => self.live(ui, size, ready),
        }
    }

    /// Draws this computer's copy of each control over the host's picture
    /// of it (D515), where the host says the picture shown has its rows,
    /// and hands what the person changed to the worker, which sends it at
    /// once. Returns where rows were drawn: the pointer there stays here.
    ///
    /// The rows are laid out at the host's own size, in its points, on a
    /// layer scaled and moved exactly as the picture is (D519): drawn at
    /// this computer's size into a shrunken picture they were cut off, and
    /// the picture's own row showed through around them.
    fn draw_rows(&mut self, ui: &mut egui::Ui, image: egui::Rect) -> Vec<egui::Rect> {
        let now = Instant::now();
        let dt = self.drawn.map_or(0.0, |drawn| {
            now.saturating_duration_since(drawn).as_secs_f32()
        });
        self.drawn = Some(now);
        let mut covered = Vec::new();
        let mut edits = Vec::new();
        // The rows of the picture shown, which is a frame or two behind the
        // newest rows: rows placed for another picture would sit wrong.
        let layouts = std::mem::take(&mut self.layouts);
        let shown = rows_for(&layouts, self.revision, self.canvas.ready())
            .filter(|layout| layout.screen[0] > 0.0 && image.width() > 0.0);
        if shown.is_some() != self.rows_shown {
            // A press while the rows are away lands on the host's own
            // picture of them, not on the row drawn here.
            self.rows_shown = shown.is_some();
            log::debug!(
                "desktop controller: control rows {} at revision {} ({} layouts held)",
                if self.rows_shown {
                    "drawn"
                } else {
                    "not drawn"
                },
                self.revision,
                layouts.len()
            );
        }
        if let Some(layout) = shown {
            let [host_width, host_height] = layout.screen;
            let scale = image.width() / host_width;
            let host = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(host_width, host_height));
            let area = egui::Area::new(egui::Id::unique("remote control rows"))
                .fixed_pos(Pos2::ZERO)
                .order(egui::Order::Middle)
                .constrain(false)
                .show(ui.ctx(), |ui| {
                    ui.set_clip_rect(host);
                    for row in &layout.rows {
                        let [x, y, width, height] = row.rect;
                        let rect = egui::Rect::from_min_size(
                            Pos2::new(x * host_width, y * host_height),
                            Vec2::new(width * host_width, height * host_height),
                        );
                        if self.mirror.draw_row(ui, row, rect, now, &mut edits) {
                            covered.push(egui::Rect::from_min_size(
                                image.min + rect.min.to_vec2() * scale,
                                rect.size() * scale,
                            ));
                        }
                    }
                });
            ui.ctx().set_transform_layer(
                area.response.layer_id,
                egui::emath::TSTransform::new(image.min.to_vec2(), scale),
            );
        }
        self.layouts = layouts;
        self.mirror.ease(dt);
        self.easing = !covered.is_empty() && self.mirror.easing();
        for edit in edits {
            if let Some(sender) = &self.edits {
                if sender.try_send(edit).is_err() {
                    // The worker is gone or far behind: the host's own
                    // values come back on the next publication.
                    log::debug!("desktop controller: a control edit was not queued");
                } else {
                    self.wake.notify();
                }
            }
        }
        if self.easing {
            // The copies ease their outputs; keep drawing while they do.
            // The app reads this through `needs_redraw` (D725).
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        covered
    }

    /// Tells the drawing what its preview slot shows (D878): the host's
    /// scene preview, in the place and drawing order of the host's own, so
    /// what the host draws over its preview is over it here. Dimmed when the
    /// stream has gone quiet for [`PREVIEW_STALL`]; a dark rectangle before
    /// the first picture or with the preview off.
    fn sync_preview(&mut self, ui: &egui::Ui) {
        self.shown_preview.dim = false;
        let on = self.preview_on.load(Ordering::Relaxed);
        let slot = match (
            on,
            self.shown_preview.texture.as_ref(),
            self.shown_preview.heard,
        ) {
            (true, Some(texture), Some(heard)) => {
                let quiet = heard.elapsed();
                if quiet > PREVIEW_STALL {
                    self.shown_preview.dim = true;
                } else {
                    // Come back to dim it when it has been quiet long enough.
                    ui.ctx()
                        .request_repaint_after(PREVIEW_STALL.saturating_sub(quiet));
                }
                Some((texture.id(), self.shown_preview.dim))
            }
            _ => None,
        };
        self.canvas.set_preview(slot);
    }

    /// Whether a blank code would reconnect to the address shown.
    fn remembers_current(&self) -> bool {
        parse_host(&self.address).is_ok_and(|address| self.remembers(address))
    }

    /// The host's window: interactive while frames arrive, dimmed while
    /// they are paused.
    fn live(&mut self, ui: &mut egui::Ui, size: [u32; 2], ready: bool) {
        if self.canvas.ready() {
            self.live_drawn(ui, ready);
            return;
        }
        let Some(texture) = &self.texture else {
            return;
        };
        if !ready {
            // No pointer events are read while paused, so a press held on a
            // row is let go of here rather than waiting for a release.
            self.local_drag = false;
            dimmed_image(ui, texture.id(), size);
            card(
                ui.ctx(),
                "Waiting for the host's image",
                &["Input is off until fresh frames arrive. The picture is the last one received."],
                None,
            );
            return;
        }
        let fit = fit_image(ui.available_size(), size);
        let response =
            ui.add(egui::Image::new((texture.id(), fit)).sense(egui::Sense::click_and_drag()));
        self.interact(ui, &response);
    }

    /// The host's UI drawn from its data (D870), as the host's own window
    /// lays it out: 1:1, and fitted only into a window smaller than the
    /// host's. The host's window is never resized or laid out again for it.
    fn live_drawn(&mut self, ui: &mut egui::Ui, ready: bool) {
        let available = ui.available_size();
        let [width, height] = self.canvas.screen();
        let scale = (available.x / width).min(available.y / height).min(1.0);
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(width * scale, height * scale),
            egui::Sense::click_and_drag(),
        );
        self.sync_preview(ui);
        self.canvas.paint(ui.painter(), rect);
        // The host's own cursor over its picture: an I-beam over a text
        // field, resize arrows over a splitter (L-22). Rows drawn here set
        // theirs after it.
        if ready && response.hovered() {
            ui.ctx().set_cursor_icon(self.canvas.cursor());
        }
        // The host's text caret, where this window's input method puts its
        // candidate list (L-22).
        if ready
            && self.focused
            && let Some(caret) = self.canvas.ime()
        {
            let output = ime_output(rect, [width, height], caret);
            ui.ctx().output_mut(|out| out.ime = Some(output));
        }
        if !ready {
            self.local_drag = false;
            ui.painter()
                .rect_filled(rect, 0.0, egui::Color32::from_black_alpha(150));
            card(
                ui.ctx(),
                "Waiting for the host",
                &[
                    "Input is off until the host is heard from again. The drawing is the last one received.",
                ],
                None,
            );
            return;
        }
        self.interact(ui, &response);
    }

    /// Rows drawn here, focus, and the person's input to the host, for a
    /// picture or a drawing of its window at `response`'s rectangle.
    fn interact(&mut self, ui: &mut egui::Ui, response: &egui::Response) {
        let covered = self.draw_rows(ui, response.rect);
        let overlay = self.overlay;
        let on_row = |pos: Pos2| {
            covered.iter().any(|rect| rect.contains(pos))
                || overlay.is_some_and(|rect| rect.contains(pos))
        };
        let pressed_on_row = ui.input(|input| {
            input.pointer.any_pressed() && input.pointer.interact_pos().is_some_and(on_row)
        });
        if !pressed_on_row
            && (response.clicked()
                || response.drag_started()
                || (response.hovered() && ui.input(|input| input.pointer.any_pressed()))
                || (self.focused
                    && ui.input(|input| input.focused && !input.pointer.any_pressed())))
        {
            response.request_focus();
        }
        let frame = ui.ctx().cumulative_frame_nr();
        if self
            .input_frame
            .as_ref()
            .is_some_and(|(ctx, number)| ctx == ui.ctx() && *number == frame)
        {
            return;
        }
        self.input_frame = Some((ui.ctx().clone(), frame));
        let focused = response.has_focus();
        if self.focused && !focused {
            self.send(Input::Reset {});
        }
        self.focused = focused;
        let events = ui.input(|input| input.events.clone());
        let hover = ui
            .input(|input| input.pointer.hover_pos())
            .or(self.last_hover);
        self.last_hover = hover;
        // A run of pointer moves in one frame goes as its last (D726): a
        // 1000 Hz mouse makes dozens a frame, which filled the queue to the
        // worker whenever it was held up, and ended the session.
        let mut moved: Option<Input> = None;
        for event in events {
            if let Event::Paste(text) | Event::Text(text) | Event::Ime(egui::ImeEvent::Commit(text)) =
                &event
                && (text.len() > 64 * 1024 || text.contains('\0'))
            {
                self.input_note =
                    "Text was not sent: paste at most 64 KiB at a time, without NUL characters."
                        .into();
                continue;
            }
            // Inside the host's window, under a row drawn here too: that row
            // is a layer above the picture, so `hovered` and
            // `contains_pointer` would both say no (D515, D870).
            if matches!(event, Event::MouseWheel { .. })
                && !hover.is_some_and(|at| response.rect.contains(at))
            {
                continue;
            }
            if stays_here(&mut self.local_drag, &event, on_row) {
                continue;
            }
            if let Some(position) = wheel_position(&event, hover, response.rect) {
                moved = Some(position);
            }
            for input in outgoing(&event, response.rect, focused) {
                if matches!(input, Input::Move { .. }) {
                    moved = Some(input);
                    continue;
                }
                if let Some(position) = moved.take() {
                    self.send(position);
                }
                self.send(input);
            }
        }
        if let Some(position) = moved {
            self.send(position);
        }
    }
}

/// Where the host's pointer must be before wheel `event`. Moves over a row
/// drawn here stay here (D515), so the host's pointer can be anywhere; a
/// wheel goes to what is under it, and must scroll what this pointer is on.
/// The rows drawn over the frame of `revision`. A picture (before D870)
/// came with its own rows or had none. A paint frame whose rows did not
/// change comes without them, so with `carried` the rows are the newest
/// sent at or before it (D871).
fn rows_for(
    layouts: &VecDeque<(u64, ControlLayout)>,
    revision: u64,
    carried: bool,
) -> Option<&ControlLayout> {
    let mut newest_first = layouts.iter().rev();
    if carried {
        newest_first.find(|(sent, _)| *sent <= revision)
    } else {
        newest_first.find(|(sent, _)| *sent == revision)
    }
    .map(|(_, layout)| layout)
}

/// Drops the rows sent before `revision`: a stream that starts again has
/// none of the last one's.
fn forget_rows_before(layouts: &mut VecDeque<(u64, ControlLayout)>, revision: u64) {
    layouts.retain(|(sent, _)| *sent >= revision);
}

fn wheel_position(event: &Event, hover: Option<Pos2>, rect: egui::Rect) -> Option<Input> {
    let Event::MouseWheel { .. } = event else {
        return None;
    };
    outgoing(&Event::PointerMoved(hover?), rect, false)
        .into_iter()
        .next()
}

/// Whether pointer `event` stays on this computer rather than going to the
/// host. A row drawn here keeps its own pointer: a press on it and
/// everything until the release stay here (D515). `local_drag` says a press
/// on a row is held.
fn stays_here(local_drag: &mut bool, event: &Event, on_row: impl Fn(Pos2) -> bool) -> bool {
    if let Event::PointerButton { pos, pressed, .. } = event {
        if *pressed {
            // Every press decides afresh: a release lost while frames were
            // paused must not leave the next press's release swallowed here
            // and the host's button held down.
            *local_drag = on_row(*pos);
            return *local_drag;
        }
        if *local_drag {
            *local_drag = false;
            return true;
        }
    }
    matches!(event, Event::PointerMoved(pos) if *local_drag || on_row(*pos))
}

/// The largest rectangle of the host window's aspect that fits `available`.
fn fit_image(available: Vec2, size: [u32; 2]) -> Vec2 {
    let aspect = size[0] as f32 / size[1].max(1) as f32;
    Vec2::new(
        available.x.min(available.y * aspect).max(1.0),
        available.y.min(available.x / aspect).max(1.0),
    )
}

/// The last image from the host, darkened and without any input.
fn dimmed_image(ui: &mut egui::Ui, texture: egui::TextureId, size: [u32; 2]) {
    let fit = fit_image(ui.available_size(), size);
    ui.add(egui::Image::new((texture, fit)).tint(egui::Color32::from_gray(70)));
}

/// An outlined M3 button for the controlled-desktop view. That view has no
/// palette of its own (the widget ignores it: the palette drives the M3
/// roles already), so the fallback stands in.
fn remote_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    crate::ui::widgets::button(ui, crate::palette::fallback(), None, label)
}

/// A message card in the middle of the window, over whatever is drawn
/// there, with `buttons` under the text. It is local UI: nothing in it is
/// sent to the host.
fn card(
    ctx: &egui::Context,
    heading: &str,
    lines: &[&str],
    buttons: Option<&mut dyn FnMut(&mut egui::Ui)>,
) {
    let width = (ctx.content_rect().width() - 48.0).clamp(120.0, 460.0);
    egui::Area::new(egui::Id::unique("remote desktop notice"))
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.set_width(width);
                ui.label(egui::RichText::new(heading).strong().size(15.0));
                for line in lines {
                    ui.label(*line);
                }
                if let Some(buttons) = buttons {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(buttons);
                }
            });
        });
}

/// A state of the viewer to draw without a host (tests and screenshots).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Staged {
    /// Waiting for approval, this many seconds in.
    Waiting(u64),
    /// Reconnecting with a saved pairing, this many seconds in.
    Reconnecting(u64),
    /// Live, frames arriving.
    Live,
    /// Live, but the host's image paused.
    Paused,
    /// The host dropped this desktop after frames had arrived.
    Dropped,
    /// Dropped by the network before a single frame arrived.
    Unreachable,
    /// Nobody approved in time.
    TimedOut,
    /// A saved pairing the host no longer knows.
    Refused,
    /// A reconnect that timed out, with its pairing still held.
    TimedOutReconnect,
    /// A trusted connection (D294) that dropped after frames had arrived
    /// and is on this retry attempt.
    Retrying(u32),
    /// A trusted connection the host refused.
    TrustRefused,
    /// Live, over a trusted connection.
    TrustedLive,
}

#[cfg(test)]
impl Controller {
    /// A viewer in `how` talking to `address`, with a gradient standing in
    /// for the host's window where one would have arrived. It has no
    /// connection: nothing is sent or received.
    pub(crate) fn staged(address: &str, how: Staged) -> Self {
        let mut controller = Self::default();
        controller.address = address.into();
        // A worker that has already finished: the viewer is "active".
        controller.worker = std::thread::Builder::new().spawn(|| {}).ok();
        let waited = match how {
            Staged::Waiting(seconds) | Staged::Reconnecting(seconds) => seconds,
            Staged::Live
            | Staged::Paused
            | Staged::Dropped
            | Staged::Unreachable
            | Staged::TimedOut
            | Staged::Refused
            | Staged::TimedOutReconnect
            | Staged::Retrying(_)
            | Staged::TrustRefused
            | Staged::TrustedLive => 0,
        };
        controller.started = Instant::now().checked_sub(Duration::from_secs(waited));
        let with_image = matches!(
            how,
            Staged::Live
                | Staged::Paused
                | Staged::Dropped
                | Staged::Retrying(_)
                | Staged::TrustedLive
        );
        controller.trusted = matches!(
            how,
            Staged::Retrying(_) | Staged::TrustRefused | Staged::TrustedLive
        );
        let reconnecting = matches!(how, Staged::Reconnecting(_) | Staged::TimedOutReconnect);
        if let (Some(address), true) = (
            parse_host(address).ok(),
            matches!(how, Staged::Dropped | Staged::TimedOutReconnect),
        ) {
            *controller
                .credential
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(Credential {
                address,
                token: "held".into(),
            });
        }
        let limit = controller.approval_limit;
        let mut view = controller
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        view.reconnecting = reconnecting;
        view.trusted = controller.trusted;
        if with_image {
            let size = [640_usize, 360];
            let mut pixels = Vec::with_capacity(size[0] * size[1]);
            for y in 0..size[1] {
                for x in 0..size[0] {
                    pixels.push(egui::Color32::from_rgb(
                        (x * 255 / size[0]) as u8,
                        (y * 255 / size[1]) as u8,
                        160,
                    ));
                }
            }
            view.image = Some(Arc::new(egui::ColorImage::new(size, pixels)));
            view.size = [size[0] as u32, size[1] as u32];
            view.revision = 1;
        }
        match how {
            Staged::Waiting(_) | Staged::Reconnecting(_) => {
                view.note = "Connecting".into();
            }
            Staged::Live | Staged::TrustedLive => {
                view.stage = Stage::Live;
                view.ready = true;
                view.note = "Full desktop control. Edits and file paths apply on the host.".into();
            }
            Staged::Paused => {
                view.stage = Stage::Live;
                view.note =
                    "Host image paused. Input is disabled until fresh frames arrive.".into();
            }
            Staged::Dropped => {
                view.stage = Stage::Ended(End::Lost);
                view.note = lost_text("Host closed desktop control");
            }
            Staged::Unreachable => {
                view.stage = Stage::Ended(End::Unreachable);
                view.note = lost_text("connection refused (os error 111)");
            }
            Staged::TimedOut | Staged::TimedOutReconnect => {
                view.stage = Stage::Ended(End::TimedOut);
                view.note = timed_out_text(limit, reconnecting);
            }
            Staged::Refused => {
                view.stage = Stage::Ended(End::Refused);
                view.note = refusal_text(ErrorCode::Unauthorized, "not paired, or revoked");
            }
            Staged::Retrying(attempt) => {
                view.stage = Stage::Reconnecting(attempt);
                view.note =
                    trusted::retry_text("Connection lost: host closed desktop control.", attempt);
            }
            Staged::TrustRefused => {
                view.stage = Stage::Ended(End::Refused);
                view.note = trusted::refusal_text(
                    ErrorCode::PairingRejected,
                    "that trust file does not match this host",
                );
            }
        }
        drop(view);
        controller
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// What a controller worker shares with the app thread.
struct Link {
    address: SocketAddr,
    code: String,
    /// This desktop's name in a code-free request (D468).
    name: String,
    approval_limit: Duration,
    view: Arc<Mutex<View>>,
    stop: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TimedStream>>>,
    credential: Arc<Mutex<Option<Credential>>>,
    /// Whether the person wants the host's scene preview (D878).
    preview_wish: Arc<AtomicBool>,
    /// See `DesktopController::wake`.
    wake: Arc<strobe_remote::desktop::Wake>,
    /// Prove this trust file instead of a code, and retry on a drop.
    trust: Option<trusted::Plan>,
}

/// How long the worker sleeps between looks at `stop` while it waits out a
/// retry.
const RETRY_SLICE: Duration = Duration::from_millis(50);

/// Sleeps for `wait` unless `stop` is set first. Returns whether to go on.
fn pause(stop: &AtomicBool, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(RETRY_SLICE));
    }
}

/// The worker thread's whole life: one connection, and for a trusted one
/// (D294) as many more as it takes.
///
/// A code-paired connection that fails ends the viewer's story, as before
/// (D286): the person chooses Reconnect. A trusted connection that drops, or
/// cannot be made yet, becomes [`Stage::Reconnecting`] and is tried again
/// after [`trusted::backoff`], for ever, until `stop` is set by Disconnect.
/// A refusal, or any other ending `control` has already put into the view as
/// [`Stage::Ended`], is final: retrying a wrong file only feeds the host's
/// failed-proof limiter.
fn work(link: &Link, inputs: &Receiver<Input>, edits: &Receiver<ControlEdit>) {
    let mut attempt: u32 = 0;
    // An approved connection that has dropped once and is being brought
    // back with its saved pairing (D879).
    let mut resuming = false;
    loop {
        let mut pictured = false;
        let began = Instant::now();
        let ended = control(link, (inputs, edits), &mut pictured, resuming);
        // However the connection ended, its socket closes now. The
        // interrupter in the slot is a second handle on it, so dropping the
        // connection alone would leave it open: after a timeout the host
        // would go on listing a request nobody here waits for, and could
        // still approve it.
        if let Some(open) = link
            .socket
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            // A socket the peer or `disconnect` already closed is equally
            // closed.
            let _ = open.shutdown(Shutdown::Both);
        }
        let Err(error) = ended else {
            return;
        };
        // A cancel closes the socket itself: that is not news.
        if link.stop.load(Ordering::Relaxed) {
            return;
        }
        let stage = link
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stage;
        if matches!(stage, Stage::Ended(_)) {
            return;
        }
        let started = stage == Stage::Live;
        let reason = lost_text(&error.to_string());
        // An approved desktop (a code, or the operator's click) comes back
        // by itself with the pairing the host gave it, as a trusted one
        // does, but only for as long as the host has shown it can be
        // reached: it was live, or it is already coming back, and the
        // pairing is still held. A host that says no ends it (`control`
        // has already put that in the view) and the card offers Ask again.
        let resumable = link.trust.is_some()
            || ((started || resuming)
                && link
                    .credential
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                    .is_some_and(|held| held.address == link.address));
        if !resumable {
            let how = if started { End::Lost } else { End::Unreachable };
            end(&link.view, how, reason);
            return;
        }
        // A connection that brought the host's picture starts the schedule
        // again; one that never got that far keeps counting. Being paired is
        // not enough: a host that pairs this laptop and then refuses it the
        // lease (another controller holds it) would otherwise be asked again
        // every second for the whole show.
        attempt = next_attempt(attempt, pictured, began.elapsed());
        if link.trust.is_none() {
            if attempt > APPROVED_RETRIES {
                end(
                    &link.view,
                    End::Lost,
                    format!("{reason} Could not reconnect after {APPROVED_RETRIES} tries."),
                );
                return;
            }
            resuming = true;
        }
        let wait = trusted::backoff(attempt);
        if attempt <= 4 || attempt.is_multiple_of(20) {
            log::info!(
                "desktop controller: {} ({}); attempt {attempt} in {} s",
                if started {
                    "connection to the host lost"
                } else {
                    "could not connect to the host"
                },
                error,
                wait.as_secs()
            );
        }
        {
            let mut view = link.view.lock().unwrap_or_else(PoisonError::into_inner);
            view.stage = Stage::Reconnecting(attempt);
            view.ready = false;
            if link.trust.is_some() {
                view.note = trusted::retry_text(&reason, attempt);
            } else {
                // The saved pairing needs no approval (the hint says so).
                view.reconnecting = true;
                view.note = resume_text(&reason, attempt);
            }
        }
        if !pause(&link.stop, wait) {
            return;
        }
        // Input typed while the host was away is stale; it is never
        // replayed into the new connection (D275).
        while inputs.try_recv().is_ok() {}
        while edits.try_recv().is_ok() {}
    }
}

/// A session must live this long for its picture to start the retry
/// schedule again (D918).
const LIVED_ENOUGH: Duration = Duration::from_secs(30);

/// The retry attempt after a connection ended. One that showed a picture
/// and then lived [`LIVED_ENOUGH`] starts again at 1; a host that drops
/// every session after its first frame keeps counting, so the waits grow
/// and an approved controller stops (D918).
fn next_attempt(attempt: u32, pictured: bool, lived: Duration) -> u32 {
    if pictured && lived >= LIVED_ENOUGH {
        1
    } else {
        attempt.saturating_add(1)
    }
}

/// Whether the host may set this computer's clipboard after `sent`: only a
/// batch with Copy, Cut or a key press with the command modifier asks for
/// it, not pointer moves (L-21).
fn opens_clipboard(sent: &[Input]) -> bool {
    sent.iter().any(|input| match input {
        Input::Copy {} | Input::Cut {} => true,
        Input::Key {
            down: true,
            modifiers,
            ..
        } => modifiers.ctrl || modifiers.mac_cmd,
        Input::Move { .. }
        | Input::Button { .. }
        | Input::Scroll { .. }
        | Input::Key { .. }
        | Input::Text { .. }
        | Input::Preedit { .. }
        | Input::Commit { .. }
        | Input::Paste { .. }
        | Input::Reset {} => false,
    })
}

/// Whether a host's controls are within what one show has: banks and
/// controls per bank are capped on receipt (L-21).
fn banks_sized(banks: &[SyncedBank]) -> bool {
    banks.len() <= MAX_SYNCED_BANKS
        && banks.iter().all(|bank| {
            bank.values.len() <= strobe_remote::desktop::MAX_SYNCED_CONTROLS
                && bank
                    .defs
                    .as_ref()
                    .is_none_or(|defs| defs.len() <= strobe_remote::desktop::MAX_SYNCED_CONTROLS)
        })
}

/// Most banks the controller takes in one message (L-21).
const MAX_SYNCED_BANKS: usize = 64;

/// How many times an approved desktop tries to come back before it says so
/// and offers Reconnect: 1, 2, 4 and 8 s, then 15 s, about two minutes.
/// A trusted one never stops (D294): it is for a host nobody is at; this
/// is for a person who can press the button (D879).
const APPROVED_RETRIES: u32 = 10;

/// The viewer's line while an approved desktop waits to try again (D879).
fn resume_text(reason: &str, attempt: u32) -> String {
    format!(
        "{} Reconnecting in {} s (attempt {attempt} of {APPROVED_RETRIES}).",
        reason.trim(),
        trusted::backoff(attempt).as_secs()
    )
}

/// One connection, until it ends or `stop` is set. `pictured` is set once a
/// frame from the host has arrived on it. `resume` is a try to come back
/// after a drop: it presents the saved pairing even if a code was typed
/// (a code is good once), and a lease the old connection still holds is
/// waited out rather than called a refusal (D879).
fn control(
    link: &Link,
    (inputs, edits): (&Receiver<Input>, &Receiver<ControlEdit>),
    pictured: &mut bool,
    resume: bool,
) -> io::Result<()> {
    let Link {
        address,
        code,
        name,
        approval_limit,
        view,
        stop,
        socket,
        credential,
        trust,
        preview_wish,
        wake,
    } = link;
    let address = *address;
    let approval_limit = *approval_limit;
    // The proof is tied to this connection and the `Host` it sends.
    let mut handshake = trust.as_ref().map(|plan| {
        trusted::Handshake::new(plan.clone(), strobe_remote::client::host_header(address))
    });
    let began = Instant::now();
    let mut connection = strobe_remote::client::Connection::connect(address)?;
    *socket.lock().unwrap_or_else(PoisonError::into_inner) = Some(connection.interrupter()?);
    connection.send(&ClientMessage::Hello {
        protocol_version: strobe_remote::PROTOCOL_VERSION,
    })?;
    let mut next_send = Instant::now();
    let mut next_ping = Instant::now() + Duration::from_secs(5);
    let mut authenticated = false;
    let mut heard = Instant::now();
    let mut last_frame = Instant::now();
    let mut paused = false;
    let mut batch = Vec::new();
    let mut pending = None;
    // When this controller last sent input: the host's clipboard text is
    // taken only shortly after, so a host cannot write into this computer's
    // clipboard unasked.
    let mut last_input: Option<Instant> = None;
    // The controls as data (D513): asked for once the lease is asked for,
    // and known to work once the host has sent some. A host from before
    // D513 answers the request `invalid_request`, which is not a failure.
    let mut controls = Controls::default();
    // The performance feed (D567), asked for beside the controls.
    let mut perf = PerfAsk::default();
    // The UI as drawing data (D870), asked for before both: the newest
    // request, so a host without it refuses it first.
    let mut drawing = Drawing::default();
    // The scene preview (D878), asked for before the drawing: it is the
    // newest request of all.
    let mut preview = PreviewAsk::default();
    // Pings sent and pongs heard on this connection, and the pong that
    // closes the answers to the requests sent on authentication (D728).
    let mut pings: u64 = 0;
    let mut pongs: u64 = 0;
    let mut fence: Option<u64> = None;
    // The link meter (D871), started again once the host accepts us.
    let mut link = meter::Meter::new(Instant::now(), 0);
    while !stop.load(Ordering::Relaxed) {
        // A drawn session sleeps until the host sends something or the
        // viewer queues input (L-22), or the next tick for its timers, or
        // the moment input may next go out.
        let slept = Instant::now();
        let wait = match next_send.checked_duration_since(slept) {
            Some(due) => due.clamp(MIN_WAIT, DRAWN_TICK),
            None => DRAWN_TICK,
        };
        connection.wait(wait);
        let now = Instant::now();
        if authenticated && now.duration_since(last_frame) > Duration::from_secs(3) && !paused {
            let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
            view.ready = false;
            view.note = "Host image paused. Input is disabled until fresh frames arrive.".into();
            connection.send(&ClientMessage::DesktopInput {
                events: vec![Input::Reset {}],
            })?;
            paused = true;
        }
        if now.duration_since(heard) > Duration::from_secs(15) && authenticated {
            // A trusted connection reconnects by itself; only a code needs
            // pairing again.
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                if trust.is_some() {
                    "the host stopped responding"
                } else {
                    "Host stopped responding; pair again"
                },
            ));
        }
        let message = match connection.receive_any()? {
            Some(strobe_remote::client::Incoming::Message(message)) => Some(message),
            Some(strobe_remote::client::Incoming::Paint { revision, body }) => {
                heard = Instant::now();
                last_frame = heard;
                paused = false;
                link.frame(heard);
                drawing.take(&mut connection, view, revision, &body, wake)?;
                *pictured = true;
                // Not a message: the input below still goes this loop.
                None
            }
            Some(strobe_remote::client::Incoming::Preview { revision, jpeg }) => {
                heard = Instant::now();
                // Not a frame of the drawing: it neither keeps the host
                // "heard" for the paused check nor answers an input.
                if preview.asked && preview.on {
                    preview.take(view, revision, &jpeg);
                }
                None
            }
            None => None,
        };
        // The approval deadline is checked only after a poll that brought
        // nothing: an approval the host sent just before it is already in
        // the socket and is read, not thrown away by a timeout that races it.
        if message.is_none() && !authenticated && approval_expired(began.elapsed(), approval_limit)
        {
            if trust.is_none() {
                let reconnecting = view
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .reconnecting;
                end(
                    view,
                    End::TimedOut,
                    timed_out_text(approval_limit, reconnecting),
                );
            }
            // A trusted connection needs no approval, so a host that does
            // not answer is one that is not there: the worker retries.
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                if trust.is_some() {
                    "the host did not answer the trust file in time"
                } else {
                    "the host did not approve in time"
                },
            ));
        }
        if let Some(message) = message {
            heard = Instant::now();
            match message {
                ServerMessage::Hello {
                    protocol_version, ..
                } => {
                    if strobe_remote::negotiate(protocol_version).is_err() {
                        // No retry will change this.
                        end(
                            view,
                            End::Refused,
                            "The host speaks a different protocol version. Update Strobe on both \
                             computers."
                                .into(),
                        );
                        return Err(io::Error::other("Host uses an incompatible protocol"));
                    }
                    if let Some(handshake) = handshake.as_mut() {
                        // Venue mode: ask for a challenge instead of
                        // sending a code or a token. Sent once, only here.
                        if let Some(start) = handshake.start() {
                            connection.send(&start)?;
                        }
                    } else {
                        let token = credential
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .as_ref()
                            .filter(|remembered| {
                                remembered.address == address && (resume || code.trim().is_empty())
                            })
                            .map(|remembered| remembered.token.clone());
                        match token {
                            Some(token) => {
                                connection.send(&ClientMessage::Authenticate { token })?;
                            }
                            None if code.trim().is_empty() => {
                                connection
                                    .send(&ClientMessage::RequestDesktop { name: name.clone() })?;
                            }
                            None => {
                                connection
                                    .send(&ClientMessage::PairDesktop { code: code.clone() })?;
                            }
                        }
                    }
                }
                ServerMessage::Authenticated { .. } => {
                    authenticated = true;
                    last_frame = Instant::now();
                    link = meter::Meter::new(last_frame, connection.bytes_received());
                    {
                        let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                        // A new session (D727): the host may have restarted,
                        // and its revisions with it, so rows and controls
                        // from the last one could match this one's frames.
                        // It sends its own before its first frame.
                        view.session = view.session.wrapping_add(1);
                        view.layouts.clear();
                        view.controls = None;
                        view.link.clear();
                        view.stage = Stage::Live;
                        view.note = if trust.is_some() {
                            "Trusted by the host. Waiting for its first image.".into()
                        } else {
                            "Approved. Waiting for the host's first image.".into()
                        };
                    }
                    // A new session of a host that may have restarted: its
                    // samples start a new trend (D567).
                    view.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .perf
                        .restart();
                    connection.send(&ClientMessage::DesktopOpen {})?;
                    // The drawing first (D870), then the performance feed
                    // (D567): an older host answers each request it does
                    // not know, in order, and each feature came after the
                    // next, so the first `invalid_request` is the newest
                    // one's.
                    drawing = Drawing {
                        asked: true,
                        ..Drawing::default()
                    };
                    {
                        let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                        view.paint.clear();
                        view.paint_bytes = 0;
                        view.paint_resync = false;
                    }
                    // The preview before all of them (D878): a host from
                    // before it refuses it first, and a host that has it
                    // has every other request too. It is sent with the
                    // person's wish as it stands, so the answer shows
                    // whether the host knows it either way.
                    preview = PreviewAsk::default();
                    {
                        let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                        view.preview = None;
                        view.preview_supported = false;
                    }
                    preview.on = preview_wish.load(Ordering::Relaxed);
                    connection.send(&ClientMessage::DesktopPreview { on: preview.on })?;
                    preview.asked = true;
                    connection.send(&ClientMessage::DesktopPaintOpen {})?;
                    connection.send(&ClientMessage::PerfOpen {})?;
                    perf.asked = true;
                    connection.send(&ClientMessage::DesktopControlsOpen {})?;
                    controls.asked = true;
                    // The host answers in order, so the pong to this ping
                    // comes after its answers to the requests above: an
                    // `invalid_request` after it answers something else
                    // (D728).
                    connection.send(&ClientMessage::Ping {})?;
                    pings += 1;
                    fence = Some(pings);
                }
                ServerMessage::DesktopLayout {
                    revision,
                    screen,
                    rows,
                } => {
                    let layout = ControlLayout { screen, rows };
                    // The host applies this to itself before sending; the
                    // controller does not trust it to have (L-21).
                    if !layout.valid() {
                        log::warn!("desktop controller: an invalid control layout was dropped");
                        continue;
                    }
                    let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                    view.layouts.push_back((revision, layout));
                    while view.layouts.len() > LAYOUTS_KEPT {
                        view.layouts.pop_front();
                    }
                }
                ServerMessage::DesktopControls { revision, banks } => {
                    if !banks_sized(&banks) {
                        log::warn!("desktop controller: oversized controls were dropped");
                        continue;
                    }
                    controls.seen = true;
                    let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                    let banks = with_definitions(banks, view.controls.as_ref());
                    view.controls = Some((revision, banks));
                }
                ServerMessage::Error {
                    code: ErrorCode::InvalidRequest,
                    message,
                } if preview.asked
                    && !preview.seen
                    && !preview.confirmed
                    && fence.is_some_and(|fence| pongs < fence)
                    && message == strobe_remote::NOT_UNDERSTOOD =>
                {
                    // A host from before D878 has no preview to send: the
                    // drawing alone, as before. It is the first refusal,
                    // since its request went first (D728).
                    preview.asked = false;
                    log::info!("desktop controller: the host sends no scene preview");
                }
                ServerMessage::Error {
                    code: ErrorCode::InvalidRequest,
                    message,
                } if drawing.asked
                    && !drawing.seen
                    && fence.is_some_and(|fence| pongs < fence)
                    && message == strobe_remote::NOT_UNDERSTOOD =>
                {
                    // A host from before D870 sends pictures, as before.
                    drawing.asked = false;
                    log::info!("desktop controller: the host sends pictures, not drawing data");
                }
                ServerMessage::Error {
                    code: ErrorCode::InvalidRequest,
                    message,
                } if perf.asked
                    && !perf.seen
                    && fence.is_some_and(|fence| pongs < fence)
                    && message == strobe_remote::NOT_UNDERSTOOD =>
                {
                    // A host from before D567 could not decode `perf_open`:
                    // the viewer goes without its strip. Any other
                    // `invalid_request`, or one after the fence, is not
                    // this answer (D728).
                    perf.asked = false;
                    log::info!("desktop controller: the host has no performance feed");
                }
                ServerMessage::Perf { revision, sample } => {
                    perf.seen = true;
                    view.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .perf
                        .take(revision, sample);
                }
                ServerMessage::Error {
                    code: ErrorCode::InvalidRequest,
                    message,
                } if controls.asked
                    && !controls.seen
                    && fence.is_some_and(|fence| pongs < fence)
                    && message == strobe_remote::NOT_UNDERSTOOD =>
                {
                    // A host from before D513 does not know the request:
                    // the window alone, as before. Only the answer to it
                    // counts: a host's other refusals end the session as
                    // they would once the controls had arrived (D728).
                    controls.asked = false;
                    log::info!("desktop controller: the host does not send its controls as data");
                }
                ServerMessage::DesktopFrame {
                    revision,
                    size,
                    jpeg,
                } => {
                    let image = decode(size, &jpeg)?;
                    *pictured = true;
                    last_frame = Instant::now();
                    paused = false;
                    link.frame(last_frame);
                    let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                    view.image = Some(Arc::new(image));
                    view.size = size;
                    view.revision = revision;
                    view.ready = true;
                    view.note =
                        "Full desktop control. Edits and file paths apply on the host.".into();
                }
                ServerMessage::Error { code, message } => {
                    if resume && trust.is_none() && code == ErrorCode::Unavailable {
                        // The host has not yet let go of the lease our old
                        // connection held (it frees one silent for 12 s,
                        // D407): the next try, after the backoff, finds it
                        // free. A host that switched desktop control off
                        // runs out the tries instead.
                        return Err(io::Error::other(message));
                    }
                    if trust.is_some() {
                        // A trusted connection retries unless the host said
                        // no, and then it says why. A pause for failed
                        // proofs ends by itself, and an error after the
                        // session began is a drop like any other: the
                        // retry finds out whether the host still allows
                        // us.
                        if !authenticated && !trusted::is_transient(code) {
                            end(view, End::Refused, trusted::refusal_text(code, &message));
                        }
                        return Err(io::Error::other(message));
                    }
                    if code == ErrorCode::Unauthorized {
                        *credential.lock().unwrap_or_else(PoisonError::into_inner) = None;
                    }
                    if authenticated {
                        end(view, End::Lost, lost_text(&message));
                    } else {
                        end(view, End::Refused, refusal_text(code, &message));
                    }
                    return Err(io::Error::other(message));
                }
                ServerMessage::DesktopClipboard { text } => {
                    if text.len() > 64 * 1024 {
                        return Err(io::Error::other("Host clipboard exceeds desktop limits"));
                    }
                    if last_input.is_some_and(|sent| sent.elapsed() <= Duration::from_secs(3)) {
                        view.lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .clipboard = Some(text);
                    }
                }
                ServerMessage::Paired { token, .. } => {
                    if token.is_empty() || token.len() > strobe_remote::MAX_SECRET_LEN {
                        return Err(io::Error::other("Invalid host credential"));
                    }
                    *credential.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(Credential { address, token });
                }
                ServerMessage::TrustChallenge { nonce } => {
                    // Signed only if it answers the trust_start this very
                    // connection sent, and only once; otherwise this
                    // controller would sign for whoever asked.
                    let reply = handshake
                        .as_mut()
                        .ok_or(trusted::Unanswered::Unsolicited)
                        .and_then(|handshake| handshake.answer(&nonce));
                    match reply {
                        Ok(proof) => connection.send(&proof)?,
                        Err(why) => {
                            end(
                                view,
                                End::Refused,
                                match why {
                                    trusted::Unanswered::Unsolicited => {
                                        "The host sent a trust challenge this computer did not \
                                         ask for, so it was not answered."
                                    }
                                    trusted::Unanswered::Malformed => {
                                        "The host sent a trust challenge that is not valid, so it \
                                         was not answered."
                                    }
                                }
                                .into(),
                            );
                            return Err(io::Error::other("unanswered trust challenge"));
                        }
                    }
                }
                ServerMessage::Pong {} => pongs += 1,
                // A desktop controller never asks for the phone surface.
                ServerMessage::Show { .. }
                | ServerMessage::Live { .. }
                | ServerMessage::Preview { .. }
                | ServerMessage::Hosts { .. }
                | ServerMessage::Thumb { .. } => {}
                ServerMessage::State { .. } | ServerMessage::CommandResult { .. } => {}
            }
        }
        if drawing.seen {
            drawing.follow(&mut connection, view)?;
        }
        if authenticated && preview.asked {
            // Every answer to the requests sent on authentication is in
            // once the pong to the ping behind them is: a host that
            // would refuse the preview has by now, and the person's switch
            // may be offered (and sent) without risking an error here.
            if !preview.confirmed && fence.is_some_and(|fence| pongs >= fence) {
                preview.confirmed = true;
                view.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .preview_supported = true;
            }
            let wish = preview_wish.load(Ordering::Relaxed);
            if preview.confirmed && wish != preview.on {
                connection.send(&ClientMessage::DesktopPreview { on: wish })?;
                preview.on = wish;
                if !wish {
                    view.lock().unwrap_or_else(PoisonError::into_inner).preview = None;
                }
            }
        }
        if authenticated && now >= next_send {
            next_batch(&mut pending, inputs, paused, &mut batch)?;
            if !batch.is_empty() {
                let sent = std::mem::take(&mut batch);
                let opens = opens_clipboard(&sent);
                connection.send(&ClientMessage::DesktopInput { events: sent })?;
                if opens {
                    last_input = Some(now);
                }
                link.input_sent(now);
                // A host that sends its controls also takes input faster
                // from the desktop holding its lease (D513); an older one
                // keeps every client to ten messages a second.
                next_send = now
                    + if drawing.seen {
                        SEND_DRAWN
                    } else if controls.seen {
                        SEND_FAST
                    } else {
                        SEND_SLOW
                    };
            }
        }
        if controls.seen && controls.next_send.is_none_or(|at| now >= at) {
            let edits = next_edits(edits);
            if !edits.is_empty() {
                for chunk in edits.chunks(MAX_CONTROL_EDITS) {
                    connection.send(&ClientMessage::DesktopControl {
                        edits: chunk.to_vec(),
                    })?;
                }
                controls.next_send = Some(now + SEND_FAST);
            }
        }
        if authenticated && let Some(reading) = link.reading(now, connection.bytes_received()) {
            let text = reading.text();
            log::info!("desktop controller: {text}");
            view.lock().unwrap_or_else(PoisonError::into_inner).link = text;
        }
        if now >= next_ping {
            connection.send(&ClientMessage::Ping {})?;
            pings += 1;
            next_ping = now + Duration::from_secs(5);
        }
    }
    Ok(())
}

/// How often input leaves for a host from before D513, which allows every
/// client ten messages a second.
const SEND_SLOW: Duration = Duration::from_millis(150);

/// How often input and control edits leave for a host that sends its
/// controls (D513), which allows the desktop holding its lease fifty.
const SEND_FAST: Duration = Duration::from_millis(50);

/// How often input leaves for a host that sends its UI as drawing data
/// (D870): about a frame, and within the 120 messages a second it allows
/// the desktop holding its lease.
const SEND_DRAWN: Duration = Duration::from_millis(16);

/// How long the worker waits on the socket when no reader thread could be
/// made for a drawn session: a short wait, so input queued here is not
/// held behind an idle read.
const DRAWN_POLL: Duration = strobe_remote::desktop::POLL_ACTIVE;

/// The longest a drawn session's worker sleeps before it looks at its
/// timers: pings, the pause check, the controls and the preview wish.
const DRAWN_TICK: Duration = Duration::from_millis(100);

/// The shortest wait: input due to go out in a moment is not busy-waited.
const MIN_WAIT: Duration = Duration::from_millis(1);

/// How many decoded frames may wait for the viewer before the worker gives
/// up on them and asks for a whole one: a viewer this far behind is not
/// drawing (minimised), and the frames build on each other.
const DRAWN_BACKLOG: usize = 240;

/// How many bytes, inflated, may wait with them (D874): frames are counted
/// above, but a whole frame is megabytes and an incremental one a few
/// hundred bytes. 64 MiB is a score of whole frames, which no viewer that
/// is drawing falls behind by, and bounds what a slow one holds. One frame
/// alone may pass it.
const DRAWN_BACKLOG_BYTES: usize = 64 * 1024 * 1024;

/// How soon the controller may ask the host to start the stream again, and
/// how many times in a window before it stops (D874): a stream that cannot
/// be kept (a texture the controller refuses, a host that sends nonsense)
/// would otherwise be asked for again and again, with the host encoding
/// whole frames for it each time.
const RESTART_SPACING: Duration = Duration::from_secs(1);
const RESTART_WINDOW: Duration = Duration::from_secs(60);
const RESTARTS_ALLOWED: usize = 6;

/// What to do about a wish to start the stream again.
#[derive(Debug, PartialEq, Eq)]
enum Restart {
    Ask,
    /// One was asked a moment ago.
    Wait,
    /// Too many lately: the stream does not work.
    GiveUp,
}

/// When the stream was last asked to start again.
#[derive(Default)]
struct Restarts {
    asked: VecDeque<Instant>,
}

impl Restarts {
    fn judge(&mut self, now: Instant) -> Restart {
        while self
            .asked
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) > RESTART_WINDOW)
        {
            self.asked.pop_front();
        }
        if self
            .asked
            .back()
            .is_some_and(|at| now.saturating_duration_since(*at) < RESTART_SPACING)
        {
            return Restart::Wait;
        }
        if self.asked.len() >= RESTARTS_ALLOWED {
            return Restart::GiveUp;
        }
        self.asked.push_back(now);
        Restart::Ask
    }
}

/// Where one connection stands with the UI as drawing data (D870).
#[derive(Default)]
struct Drawing {
    /// `desktop_paint_open` was sent.
    asked: bool,
    /// A frame came, so the host sends them.
    seen: bool,
    /// Frames are skipped until the whole one asked for arrives.
    discarding: bool,
    /// How often the stream was asked to start again.
    restarts: Restarts,
}

impl Drawing {
    /// Decodes one frame for the viewer; a frame that does not decode, or
    /// a viewer too far behind, asks the host to start again.
    fn take(
        &mut self,
        connection: &mut strobe_remote::client::Connection,
        view: &Mutex<View>,
        revision: u64,
        body: &[u8],
        wake: &Arc<strobe_remote::desktop::Wake>,
    ) -> io::Result<()> {
        if !self.seen {
            self.seen = true;
            // Reading moves to its own thread and the worker waits on the
            // wake, which input and the host's frames both notify (L-22).
            if connection.start_feed(Arc::clone(wake)).is_err() {
                connection.set_poll(DRAWN_POLL)?;
            }
            log::info!("desktop controller: the host sends its UI as drawing data");
        }
        let (frame, weight) = match paint::decode_sized(body) {
            Ok(frame) => frame,
            Err(why @ paint::Undecodable::Format(_)) => {
                // Another version's stream is not one to ask for again.
                log::warn!("desktop controller: {why}");
                let note = "The host is a different Strobe version: its picture cannot be read. \
                            Update Strobe on both computers to the same version."
                    .to_string();
                end(view, End::Mismatch, note);
                return Err(io::Error::other(why));
            }
            Err(why) => {
                log::warn!("desktop controller: a paint frame did not decode ({why})");
                return self.restart(connection, view);
            }
        };
        if self.discarding && !frame.reset {
            return Ok(());
        }
        self.discarding = false;
        let mut waiting = view.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.ready = true;
        waiting.note = "Full desktop control. Edits and file paths apply on the host.".into();
        waiting.paint.push_back((revision, frame));
        waiting.paint_bytes = waiting.paint_bytes.saturating_add(weight);
        if waiting.paint.len() > DRAWN_BACKLOG
            || (waiting.paint.len() > 1 && waiting.paint_bytes > DRAWN_BACKLOG_BYTES)
        {
            drop(waiting);
            return self.restart(connection, view);
        }
        Ok(())
    }

    /// Asks for a whole frame when the viewer could not use one.
    fn follow(
        &mut self,
        connection: &mut strobe_remote::client::Connection,
        view: &Mutex<View>,
    ) -> io::Result<()> {
        let resync = std::mem::take(
            &mut view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .paint_resync,
        );
        if resync {
            self.restart(connection, view)?;
        }
        Ok(())
    }

    /// Drops what waits and asks the host for a whole frame.
    fn restart(
        &mut self,
        connection: &mut strobe_remote::client::Connection,
        view: &Mutex<View>,
    ) -> io::Result<()> {
        {
            let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
            view.paint.clear();
            view.paint_bytes = 0;
        }
        self.discarding = true;
        match self.restarts.judge(Instant::now()) {
            Restart::Ask => connection.send(&ClientMessage::DesktopPaintOpen {}),
            Restart::Wait => Ok(()),
            Restart::GiveUp => {
                let note =
                    lost_text("The host's picture could not be kept in step with this computer's");
                end(view, End::Lost, note.clone());
                Err(io::Error::other(note))
            }
        }
    }
}

/// Where one connection stands with the host's scene preview (D878).
#[derive(Default)]
struct PreviewAsk {
    /// `desktop_preview` was sent and not refused.
    asked: bool,
    /// The host's answers to the first requests are all in, and none of
    /// them refused it: it takes the preview request, and the switch may
    /// be used.
    confirmed: bool,
    /// A picture came, so the host sends them.
    seen: bool,
    /// What the host was last told: whether the preview is wanted.
    on: bool,
    /// The last picture's JPEG and its decoded image: a still scene is sent
    /// again as it was, and is not decoded again.
    last_jpeg: Vec<u8>,
    last_image: Option<Arc<egui::ColorImage>>,
}

impl PreviewAsk {
    /// Takes one picture from the host: decoded here, on the worker, and
    /// left in the view as the newest. A picture that will not decode is
    /// dropped and logged; the connection carries on.
    fn take(&mut self, view: &Mutex<View>, revision: u64, jpeg: &[u8]) {
        self.seen = true;
        let image = match &self.last_image {
            Some(image) if self.last_jpeg == jpeg => Arc::clone(image),
            Some(_) | None => match decode_preview(jpeg) {
                Ok(image) => {
                    self.last_jpeg.clear();
                    self.last_jpeg.extend_from_slice(jpeg);
                    let image = Arc::new(image);
                    self.last_image = Some(Arc::clone(&image));
                    image
                }
                Err(why) => {
                    log::warn!("desktop controller: a preview picture was refused ({why})");
                    return;
                }
            },
        };
        view.lock().unwrap_or_else(PoisonError::into_inner).preview = Some(PreviewPicture {
            revision,
            image,
            at: Instant::now(),
        });
    }
}

/// Where one connection stands with the controls as data (D513).
#[derive(Default)]
struct Controls {
    /// `desktop_controls_open` was sent.
    asked: bool,
    /// The host has sent its controls, so it takes edits.
    seen: bool,
    /// When edits may next leave.
    next_send: Option<Instant>,
}

/// Where one connection stands with the performance feed (D567).
#[derive(Default)]
struct PerfAsk {
    /// `perf_open` was sent.
    asked: bool,
    /// The host has sent a sample, so it has the feed.
    seen: bool,
}

/// The edits waiting in `edits`. A newer value for a control replaces an
/// older one still waiting, in its place; a press keeps its own.
fn next_edits(edits: &Receiver<ControlEdit>) -> Vec<ControlEdit> {
    let mut out: Vec<ControlEdit> = Vec::new();
    while let Ok(edit) = edits.try_recv() {
        if !edit.values.is_empty()
            && let Some(waiting) = out.iter_mut().find(|waiting| {
                !waiting.values.is_empty()
                    && waiting.bank == edit.bank
                    && waiting.index == edit.index
            })
        {
            *waiting = edit;
            continue;
        }
        out.push(edit);
    }
    out
}

/// `banks` with each bank's definitions filled from `before` where the
/// host left them out because it had sent them already (D513).
fn with_definitions(
    mut banks: Vec<SyncedBank>,
    before: Option<&(u64, Vec<SyncedBank>)>,
) -> Vec<SyncedBank> {
    for bank in &mut banks {
        if bank.defs.is_none() {
            bank.defs = before
                .and_then(|(_, earlier)| earlier.iter().find(|earlier| earlier.id == bank.id))
                .and_then(|earlier| earlier.defs.clone());
        }
    }
    banks
}

/// Fills `batch` with the input waiting in `inputs`, at most 32 events and
/// one message's bytes; an event that does not fit waits in `pending`.
/// While `paused`, what is waiting is dropped instead.
///
/// A pointer move that follows another move replaces it, so a run of
/// moves goes as its latest position. A batch leaves every 150 ms, and a
/// 500 or 1000 Hz mouse makes more moves than 32 a batch can carry: sent
/// one each, they filled the queue from the frame loop and ended the
/// connection. Edges and text keep their own slots and their order.
fn next_batch(
    pending: &mut Option<Input>,
    inputs: &Receiver<Input>,
    paused: bool,
    batch: &mut Vec<Input>,
) -> io::Result<()> {
    let mut bytes = 128;
    while batch.len() < 32 {
        let Some(event) = pending.take().or_else(|| inputs.try_recv().ok()) else {
            break;
        };
        if paused {
            continue;
        }
        let length = serde_json::to_vec(&event).map_err(io::Error::other)?.len() + 1;
        if matches!(event, Input::Move { .. })
            && let Some(last @ Input::Move { .. }) = batch.last_mut()
        {
            let replaced = serde_json::to_vec(&*last).map_err(io::Error::other)?.len() + 1;
            if bytes - replaced + length <= strobe_remote::MAX_MESSAGE_BYTES {
                bytes = bytes - replaced + length;
                *last = event;
                continue;
            }
        }
        if bytes + length > strobe_remote::MAX_MESSAGE_BYTES {
            *pending = Some(event);
            break;
        }
        bytes += length;
        batch.push(event);
    }
    Ok(())
}

fn decode(size: [u32; 2], jpeg: &str) -> io::Result<egui::ColorImage> {
    if size.contains(&0)
        || size.iter().any(|edge| *edge > MAX_EDGE)
        || jpeg.len() > strobe_remote::desktop::MAX_FRAME
    {
        return Err(io::Error::other("Host image exceeds desktop limits"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(jpeg)
        .map_err(|_| io::Error::other("Invalid host image encoding"))?;
    if bytes.len() > MAX_JPEG {
        return Err(io::Error::other("Host JPEG exceeds desktop limits"));
    }
    let dimensions = image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Jpeg)
        .into_dimensions()
        .map_err(io::Error::other)?;
    if dimensions != (size[0], size[1]) {
        return Err(io::Error::other("Host image dimensions do not match"));
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(io::Error::other)?.to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [size[0] as usize, size[1] as usize],
        image.as_raw(),
    ))
}

fn modifiers(value: egui::Modifiers) -> Modifiers {
    Modifiers {
        alt: value.alt,
        ctrl: value.ctrl,
        shift: value.shift,
        mac_cmd: value.mac_cmd,
    }
}
fn egui_modifiers(value: Modifiers) -> egui::Modifiers {
    egui::Modifiers {
        alt: value.alt,
        ctrl: value.ctrl,
        shift: value.shift,
        mac_cmd: value.mac_cmd,
        command: value.ctrl || value.mac_cmd,
    }
}

/// Translate viewer input, excluding the local toolbar and letterbox.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only pointer, key and committed text are transferable; local viewport and device events are not"
)]
fn outgoing(event: &Event, rect: egui::Rect, focused: bool) -> Vec<Input> {
    // An image squeezed to no width or height (the window dragged down to
    // nothing) puts every point at its near edge rather than at NaN, which
    // the host would refuse by ending the connection (D404).
    let fraction = |offset: f32, extent: f32| {
        let value = offset / extent;
        if extent > 0.0 && value.is_finite() {
            value
        } else {
            0.0
        }
    };
    let point = |pos: Pos2| {
        (
            fraction(pos.x - rect.min.x, rect.width()),
            fraction(pos.y - rect.min.y, rect.height()),
        )
    };
    match event {
        Event::PointerMoved(pos) if rect.contains(*pos) => {
            let (x, y) = point(*pos);
            vec![Input::Move { x, y }]
        }
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: mods,
        } if rect.contains(*pos) || (!pressed && focused) => {
            let button = match button {
                egui::PointerButton::Primary => 0,
                egui::PointerButton::Secondary => 1,
                egui::PointerButton::Middle => 2,
                egui::PointerButton::Extra1 | egui::PointerButton::Extra2 => return Vec::new(),
            };
            let (x, y) = point(*pos);
            vec![Input::Button {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
                button,
                down: *pressed,
                modifiers: modifiers(*mods),
            }]
        }
        Event::Key {
            key,
            pressed,
            modifiers: mods,
            ..
        } if focused => vec![Input::Key {
            key: key.name().into(),
            down: *pressed,
            modifiers: modifiers(*mods),
        }],
        Event::Text(text) if focused => text_chunks(text, false),
        Event::Paste(text) if focused => text_chunks(text, true),
        Event::Copy if focused => vec![Input::Copy {}],
        Event::Cut if focused => vec![Input::Cut {}],
        // An input method's work in progress and its result go to the
        // host's field as they are, so it shows the composition and the
        // controller's candidate window sits at the host's caret (L-22).
        Event::Ime(egui::ImeEvent::Preedit { text, .. }) if focused => {
            vec![Input::Preedit { text: clip(text) }]
        }
        Event::Ime(egui::ImeEvent::Commit(text)) if focused => {
            vec![Input::Commit { text: clip(text) }]
        }
        // The wheel follows the pointer, not the keyboard focus: the caller
        // passes it only while the pointer is over the host's window, and a
        // drag on a row drawn here (D515) leaves the focus on that row.
        Event::MouseWheel {
            unit,
            delta,
            modifiers: mods,
            ..
        } => {
            let factor = match unit {
                egui::MouseWheelUnit::Point => 1.0,
                egui::MouseWheelUnit::Line => 24.0,
                egui::MouseWheelUnit::Page => rect.height(),
            };
            vec![Input::Scroll {
                x: (delta.x * factor).clamp(-4096.0, 4096.0),
                y: (delta.y * factor).clamp(-4096.0, 4096.0),
                modifiers: modifiers(*mods),
            }]
        }
        Event::WindowFocused(false) | Event::PointerGone if focused => vec![Input::Reset {}],
        _ => Vec::new(),
    }
}

/// What the controller's window tells its input method: the host's caret
/// (`caret`: left, top, right, bottom in the host's points, `screen` wide)
/// placed where the picture drawn into `rect` shows it (L-22).
fn ime_output(rect: egui::Rect, screen: [f32; 2], caret: [f32; 4]) -> egui::output::IMEOutput {
    let scale = |extent: f32, host: f32| {
        if host > 0.0 && host.is_finite() {
            extent / host
        } else {
            1.0
        }
    };
    let (sx, sy) = (
        scale(rect.width(), screen[0]),
        scale(rect.height(), screen[1]),
    );
    let place = |x: f32, y: f32| Pos2::new(rect.min.x + x * sx, rect.min.y + y * sy);
    let cursor = egui::Rect::from_min_max(place(caret[0], caret[1]), place(caret[2], caret[3]));
    egui::output::IMEOutput {
        purpose: egui::IMEPurpose::Normal,
        rect: cursor,
        cursor_rect: cursor,
        should_interrupt_composition: false,
    }
}

/// `text` cut to what one composition message may carry, at a character.
fn clip(text: &str) -> String {
    let mut end = text.len().min(512);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default().replace('\0', "")
}

fn text_chunks(text: &str, paste: bool) -> Vec<Input> {
    let mut rest = text;
    let mut events = Vec::new();
    while !rest.is_empty() {
        let mut end = rest.len().min(512);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let text = rest[..end].to_owned();
        events.push(if paste {
            Input::Paste { text }
        } else {
            Input::Text { text }
        });
        rest = &rest[end..];
    }
    events
}

/// Track injected edges to release them on disconnection or focus loss.
#[derive(Default)]
pub struct HostInput {
    keys: Vec<(egui::Key, egui::Modifiers)>,
    buttons: Vec<(egui::PointerButton, Pos2, egui::Modifiers)>,
    /// A click with modifiers ended with nothing else held: they are let
    /// go before the next input, in a later pass than the release, so the
    /// click itself still sees them (D405).
    release_modifiers: bool,
}

impl HostInput {
    /// Whether any injected edge needs release when remote access stops.
    pub fn held(&self) -> bool {
        !self.keys.is_empty() || !self.buttons.is_empty()
    }
    /// Convert validated wire inputs to the host's ordinary egui events.
    pub fn translate(&mut self, events: &[Input], size: Vec2, out: &mut Vec<Event>) {
        if std::mem::take(&mut self.release_modifiers) {
            out.push(Event::ModifiersChanged(egui::Modifiers::NONE));
        }
        for input in events {
            match input {
                Input::Move { x, y } => {
                    out.push(Event::PointerMoved(Pos2::new(x * size.x, y * size.y)))
                }
                Input::Button {
                    x,
                    y,
                    button,
                    down,
                    modifiers: mods,
                } => {
                    let button = match button {
                        0 => egui::PointerButton::Primary,
                        1 => egui::PointerButton::Secondary,
                        2 => egui::PointerButton::Middle,
                        _ => continue,
                    };
                    let pos = Pos2::new(x * size.x, y * size.y);
                    let mods = egui_modifiers(*mods);
                    out.push(Event::ModifiersChanged(mods));
                    self.buttons.retain(|(held, _, _)| *held != button);
                    if *down {
                        self.buttons.push((button, pos, mods));
                    }
                    out.push(Event::PointerMoved(pos));
                    out.push(Event::PointerButton {
                        pos,
                        button,
                        pressed: *down,
                        modifiers: mods,
                    });
                    // Moves carry no modifiers, so the ones this click set
                    // would stay held at the host until the next key. With
                    // nothing else held they go before the next input; not
                    // in this pass, where a Shift+click or Ctrl+click reads
                    // them on the release (D405).
                    self.release_modifiers = !*down
                        && mods != egui::Modifiers::NONE
                        && self.buttons.is_empty()
                        && self.keys.is_empty();
                }
                Input::Scroll {
                    x,
                    y,
                    modifiers: mods,
                } => out.push(Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Unknown,
                    delta: Vec2::new(*x, *y),
                    modifiers: egui_modifiers(*mods),
                }),
                Input::Key {
                    key,
                    down,
                    modifiers: mods,
                } => {
                    if let Some(key) = egui::Key::from_name(key) {
                        let mods = egui_modifiers(*mods);
                        out.push(Event::ModifiersChanged(mods));
                        // A key states the modifiers itself.
                        self.release_modifiers = false;
                        let repeat = *down && self.keys.iter().any(|(held, _)| *held == key);
                        self.keys.retain(|(held, _)| *held != key);
                        if *down {
                            self.keys.push((key, mods));
                        }
                        out.push(Event::Key {
                            key,
                            physical_key: None,
                            pressed: *down,
                            repeat,
                            modifiers: mods,
                        });
                    }
                }
                Input::Text { text } => out.push(Event::Text(text.clone())),
                Input::Preedit { text } => out.push(Event::Ime(egui::ImeEvent::Preedit {
                    text: text.clone(),
                    active_range_chars: None,
                })),
                Input::Commit { text } => {
                    out.push(Event::Ime(egui::ImeEvent::Commit(text.clone())))
                }
                Input::Copy {} => out.push(Event::Copy),
                Input::Cut {} => out.push(Event::Cut),
                Input::Paste { text } => out.push(Event::Paste(text.clone())),
                Input::Reset {} => {
                    // A composition the host was showing is dismissed.
                    out.push(Event::Ime(egui::ImeEvent::Preedit {
                        text: String::new(),
                        active_range_chars: None,
                    }));
                    for (key, mods) in self.keys.drain(..) {
                        out.push(Event::Key {
                            key,
                            physical_key: None,
                            pressed: false,
                            repeat: false,
                            modifiers: mods,
                        });
                    }
                    for (button, pos, mods) in self.buttons.drain(..) {
                        out.push(Event::PointerButton {
                            pos,
                            button,
                            pressed: false,
                            modifiers: mods,
                        });
                    }
                    out.push(Event::PointerGone);
                    out.push(Event::ModifiersChanged(egui::Modifiers::default()));
                    self.release_modifiers = false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_remote_pass_cannot_widen_who_reaches_this_computer() {
        use crate::ui::Action;
        let refused = [
            Action::SetLanRemote(true),
            Action::SetDesktopAccess(true),
            Action::DecideRemotePairing {
                id: 1,
                approve: true,
            },
            Action::ConnectDesktop,
            Action::Browse(crate::picker::Purpose::Playlist),
            Action::SetOsc(strobe_io::config::OscSettings {
                enabled: true,
                all_interfaces: true,
                ..strobe_io::config::OscSettings::default()
            }),
            Action::SetImportListener(true),
        ];
        for action in &refused {
            assert!(host_only(action), "host-only: {action:?}");
        }
        let allowed = [
            Action::SetLanRemote(false),
            Action::SetDesktopAccess(false),
            Action::DecideRemotePairing {
                id: 1,
                approve: false,
            },
            Action::RevokeRemoteClient("c00000001".into()),
            Action::RevokeAllRemoteClients,
            Action::SetImportListener(false),
            Action::EditorSave,
            Action::DisconnectDesktop,
            // Ends this computer's own viewer, if any, and opens Settings
            // at the form, whose Connect stays host-only.
            Action::ControlAnotherDesktop,
        ];
        for action in &allowed {
            assert!(!host_only(action), "a remote may: {action:?}");
        }
    }

    #[test]
    fn leaving_a_desktop_never_blocks_the_frame_loop() {
        let mut controller = Controller::default();
        // A private address nothing answers: the worker sits in its
        // connect (or fails at once where the route is refused).
        controller.address = "10.255.255.1:47812".into();
        controller.code = "123456".into();
        controller.connect();
        assert!(controller.active(), "connecting");
        let started = Instant::now();
        controller.disconnect();
        assert!(
            started.elapsed() < Duration::from_millis(2000),
            "disconnect returned in {:?}, not after the connect timeout",
            started.elapsed()
        );
        assert!(!controller.active(), "the viewer is gone at once");
    }

    #[test]
    fn viewer_keeps_tab_for_the_host_and_has_a_local_keyboard_exit() {
        let mut controller = Controller::default();
        let (sender, receiver) = sync_channel(128);
        controller.sender = Some(sender);
        {
            let mut view = controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            view.stage = Stage::Live;
            view.ready = true;
            view.revision = 1;
            view.size = [32, 32];
            view.image = Some(Arc::new(egui::ColorImage::filled(
                [32, 32],
                egui::Color32::WHITE,
            )));
        }
        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(640.0, 480.0),
            )),
            focused: true,
            events,
            ..Default::default()
        };
        let click = Event::PointerButton {
            pos: Pos2::new(100.0, 180.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        ctx.run_ui(input(Vec::new()), |ui| controller.show(ui, &mut actions))
            .drop_without_applying_deltas();
        ctx.run_ui(
            input(vec![Event::PointerMoved(Pos2::new(100.0, 180.0)), click]),
            |ui| controller.show(ui, &mut actions),
        )
        .drop_without_applying_deltas();
        assert!(controller.focused, "canvas is focused");
        let tab = Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        ctx.run_ui(input(vec![tab]), |ui| controller.show(ui, &mut actions))
            .drop_without_applying_deltas();
        let sent: Vec<Input> = receiver.try_iter().collect();
        assert!(
            sent.iter()
                .any(|event| matches!(event, Input::Key { key, down: true, .. } if key == "Tab")),
            "Tab reaches the host editor instead of local focus navigation"
        );
        let exit = Event::Key {
            key: egui::Key::F12,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        };
        ctx.run_ui(input(vec![exit]), |ui| controller.show(ui, &mut actions))
            .drop_without_applying_deltas();
        assert!(
            actions.contains(&crate::ui::Action::DisconnectDesktop),
            "keyboard exit remains local"
        );
        assert!(
            !receiver
                .try_iter()
                .any(|event| matches!(event, Input::Key { key, .. } if key == "F12")),
            "exit is not forwarded"
        );
    }

    /// One pass of the viewer in a 640x480 window: the text it drew, the
    /// texture rectangles (with their tint), and the actions it asked for.
    struct Seen {
        text: String,
        images: Vec<egui::Color32>,
        actions: Vec<crate::ui::Action>,
    }

    fn look(controller: &mut Controller, ctx: &egui::Context, size: Vec2) -> Seen {
        let mut actions = Vec::new();
        let mut shapes = Vec::new();
        // An egui area is sized in its first pass and drawn from the second.
        for _ in 0..3 {
            actions.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
                    focused: true,
                    ..Default::default()
                },
                |ui| controller.show(ui, &mut actions),
            );
            shapes = std::mem::take(&mut output.shapes);
            output.drop_without_applying_deltas();
        }
        fn walk(shape: &egui::Shape, text: &mut String, images: &mut Vec<egui::Color32>) {
            match shape {
                egui::Shape::Text(t) => {
                    text.push_str(t.galley.text());
                    text.push('\n');
                }
                egui::Shape::Rect(rect) if rect.fill_texture_id() != egui::TextureId::default() => {
                    images.push(rect.fill);
                }
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    images.push(egui::Color32::WHITE);
                }
                egui::Shape::Vec(inner) => {
                    for shape in inner {
                        walk(shape, text, images);
                    }
                }
                egui::Shape::Noop
                | egui::Shape::Clear(_)
                | egui::Shape::Circle(_)
                | egui::Shape::Ellipse(_)
                | egui::Shape::LineSegment { .. }
                | egui::Shape::Path(_)
                | egui::Shape::Rect(_)
                | egui::Shape::Mesh(_)
                | egui::Shape::QuadraticBezier(_)
                | egui::Shape::CubicBezier(_)
                | egui::Shape::Callback(_)
                | egui::Shape::Band(_) => {}
            }
        }
        let mut text = String::new();
        let mut images = Vec::new();
        for clipped in &shapes {
            walk(&clipped.shape, &mut text, &mut images);
        }
        Seen {
            text,
            images,
            actions,
        }
    }

    #[test]
    fn a_host_address_may_leave_out_the_port() {
        let at = |a: u8, b: u8, c: u8, d: u8, port: u16| SocketAddr::from(([a, b, c, d], port));
        assert_eq!(parse_host("192.168.1.20"), Ok(at(192, 168, 1, 20, 47812)));
        assert_eq!(
            parse_host("  192.168.1.20 "),
            Ok(at(192, 168, 1, 20, 47812))
        );
        assert_eq!(parse_host("10.0.0.5:9000"), Ok(at(10, 0, 0, 5, 9000)));
        for bad in [
            "",
            "   ",
            "192.168.1.20:",
            "my-laptop",
            "192.168.1",
            "1.2.3.4:x",
        ] {
            assert!(parse_host(bad).is_err(), "{bad:?} is not an address");
        }
    }

    #[test]
    fn waiting_for_approval_shows_the_time_and_ends() {
        let limit = APPROVAL_TIMEOUT;
        assert_eq!(limit, Duration::from_secs(60), "about a minute");
        assert!(
            !approval_expired(Duration::from_secs(59), limit),
            "still waiting"
        );
        assert!(approval_expired(limit, limit), "gives up at the limit");
        assert_eq!(
            waiting_text(Duration::from_secs(12), limit),
            "Waiting 12 s of 60 s"
        );
        assert_eq!(
            waiting_text(Duration::from_secs(75), limit),
            "Waiting 60 s of 60 s",
            "a late frame never reads past the limit"
        );
        assert!(
            wait_hint(false, false).contains("Settings > Remote")
                && wait_hint(false, false).contains("Approve"),
            "{}",
            wait_hint(false, false)
        );
        assert!(
            !wait_hint(true, false).contains("Approve"),
            "a reconnect needs no approval: {}",
            wait_hint(true, false)
        );
        let expired = timed_out_text(limit, false);
        assert!(
            expired.contains("60 s")
                && expired.contains("Approve")
                && expired.contains("Ask again"),
            "says how long, what to press and how to try again: {expired}"
        );
    }

    #[test]
    fn a_refused_reconnect_says_to_ask_again_and_approve_on_the_host() {
        let text = refusal_text(ErrorCode::Unauthorized, "not paired, or revoked");
        assert!(
            text.contains("ask again") && text.contains("Approve"),
            "says to ask again and approve: {text}"
        );
        assert!(
            text.contains("Settings > Remote"),
            "and names where on the host: {text}"
        );
        assert!(
            text.contains("revoked"),
            "and still says why it was refused: {text}"
        );
        let declined = refusal_text(ErrorCode::PairingRejected, "declined on the desktop");
        assert!(
            declined.contains("declined on the desktop") && declined.contains("Approve"),
            "{declined}"
        );
        assert_eq!(
            refusal_text(
                ErrorCode::Unavailable,
                "Enable full desktop control on the host before pairing this desktop"
            ),
            "Enable full desktop control on the host before pairing this desktop",
            "a host message that already says what to do is kept"
        );
        assert_eq!(
            lost_text("Host closed desktop control."),
            "Host closed desktop control.",
            "no doubled full stop"
        );
        assert_eq!(
            lost_text("connection refused"),
            "Connection refused.",
            "a sentence"
        );
    }

    #[test]
    fn the_viewer_asks_for_a_redraw_only_for_something_new() {
        let ctx = egui::Context::default();
        let size = Vec2::new(640.0, 480.0);
        let mut viewer = Controller::staged("192.168.1.20:47812", Staged::Live);
        assert!(viewer.needs_redraw(), "never drawn");
        look(&mut viewer, &ctx, size);
        assert!(!viewer.needs_redraw(), "drawn, and nothing has changed");
        viewer
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .revision = 2;
        assert!(viewer.needs_redraw(), "a new image from the host");
        look(&mut viewer, &ctx, size);
        assert!(!viewer.needs_redraw(), "that image drawn");
        viewer
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ready = false;
        assert!(viewer.needs_redraw(), "the host's image paused");
        look(&mut viewer, &ctx, size);
        end(&viewer.view, End::Lost, "gone".into());
        assert!(viewer.needs_redraw(), "the connection ended");
    }

    #[test]
    fn a_dropped_viewer_keeps_showing_the_last_image_dimmed() {
        let ctx = egui::Context::default();
        let size = Vec2::new(640.0, 480.0);
        let mut live = Controller::staged("192.168.1.20:47812", Staged::Live);
        let seen = look(&mut live, &ctx, size);
        assert_eq!(
            seen.images,
            vec![egui::Color32::WHITE],
            "live: at full strength"
        );
        assert!(seen.actions.is_empty(), "nothing asked for");

        let mut dropped = Controller::staged("192.168.1.20:47812", Staged::Dropped);
        let seen = look(&mut dropped, &ctx, size);
        assert_eq!(seen.images.len(), 1, "the last image is still drawn");
        assert!(
            seen.images.iter().all(|tint| tint.r() < 128),
            "and dimmed: {:?}",
            seen.images
        );
        assert!(
            seen.text.contains("Connection lost")
                && seen.text.contains("Host closed desktop control")
                && seen.text.contains("last image")
                && seen.text.contains("read-only"),
            "and the text promises only what is drawn: {}",
            seen.text
        );
        assert!(
            seen.text.contains("Reconnect"),
            "a held pairing offers Reconnect: {}",
            seen.text
        );

        let mut paused = Controller::staged("192.168.1.20:47812", Staged::Paused);
        let seen = look(&mut paused, &ctx, size);
        assert!(
            seen.images.iter().all(|tint| tint.r() < 128) && !seen.images.is_empty(),
            "a paused host image is dimmed too: {:?}",
            seen.images
        );
    }

    #[test]
    fn an_ended_viewer_without_an_image_does_not_promise_one() {
        let ctx = egui::Context::default();
        let size = Vec2::new(640.0, 480.0);
        let mut unreachable = Controller::staged("192.168.1.20:47812", Staged::Unreachable);
        let seen = look(&mut unreachable, &ctx, size);
        assert!(seen.images.is_empty(), "nothing was ever received");
        assert!(
            seen.text.contains("Could not connect") && !seen.text.contains("last image"),
            "{}",
            seen.text
        );
    }

    #[test]
    fn a_waiting_viewer_shows_elapsed_time_a_hint_and_a_way_out() {
        let ctx = egui::Context::default();
        let size = Vec2::new(640.0, 480.0);
        let mut waiting = Controller::staged("192.168.1.20:47812", Staged::Waiting(12));
        let seen = look(&mut waiting, &ctx, size);
        assert!(
            seen.text.contains("Waiting 12 s of 60 s")
                || seen.text.contains("Waiting 13 s of 60 s"),
            "{}",
            seen.text
        );
        assert!(
            seen.text.contains("Approve") && seen.text.contains("Settings > Remote"),
            "the hint says what to do on the host: {}",
            seen.text
        );
        assert!(
            seen.text.contains("Cancel") && !seen.text.contains("Return to local Strobe"),
            "Cancel while it connects: {}",
            seen.text
        );

        let mut reconnecting = Controller::staged("192.168.1.20:47812", Staged::Reconnecting(3));
        let seen = look(&mut reconnecting, &ctx, size);
        assert!(
            seen.text.contains("needs no approval"),
            "a reconnect says so: {}",
            seen.text
        );
    }

    #[test]
    fn a_failed_connection_offers_reconnect_only_when_a_pairing_is_held() {
        let ctx = egui::Context::default();
        let size = Vec2::new(640.0, 480.0);
        for (how, held) in [
            (Staged::TimedOut, false),
            (Staged::Refused, false),
            (Staged::Unreachable, false),
            (Staged::TimedOutReconnect, true),
            (Staged::Dropped, true),
        ] {
            let mut controller = Controller::staged("192.168.1.20:47812", how);
            let seen = look(&mut controller, &ctx, size);
            assert_eq!(
                seen.text.contains("Reconnect"),
                held,
                "{how:?}: {}",
                seen.text
            );
            assert_eq!(
                seen.text.contains("Ask again"),
                !held,
                "{how:?}: {}",
                seen.text
            );
        }
    }

    #[test]
    fn connecting_and_leaving_leave_the_form_with_a_true_note() {
        let mut controller = Controller::default();
        controller.address = "not an address".into();
        controller.connect();
        assert!(
            controller.note().contains("192.168.1.20"),
            "a bad address shows an example: {}",
            controller.note()
        );
        assert!(!controller.active(), "nothing started");
        controller.address = "10.255.255.1".into();
        controller.connect();
        assert!(
            controller.active(),
            "no code and no saved pairing asks the host to approve (D468)"
        );
        assert_eq!(
            controller.address, "10.255.255.1:47812",
            "the form shows the address as used"
        );
        controller.disconnect();
        assert_eq!(
            controller.note(),
            "Connection cancelled.",
            "not the stale 'Connecting' line"
        );
    }

    #[test]
    fn an_unapproved_connection_gives_up_and_says_so() -> Result<()> {
        use strobe_remote::{
            bridge,
            clients::Clients,
            server::{Limits, Server, ServerConfig},
        };
        let (remote, app) = bridge::bridge(4);
        app.desktop.enable(true);
        let mut config = ServerConfig::new(std::net::IpAddr::from([127, 0, 0, 1]), 0);
        config.limits = Limits {
            tick: Duration::from_millis(5),
            ..Limits::default()
        };
        let server = Server::start(config, remote, Clients::in_memory())?;
        let mut controller = Controller::default();
        // Long enough to still be waiting when the test looks: at 400 ms a
        // loaded machine had already given up before the first check.
        controller.approval_limit = Duration::from_secs(2);
        controller.address = server.addr().to_string();
        controller.code = server.open_pairing()?;
        controller.connect();
        eventually(|| !server.pairing_requests().is_empty())?;
        let stage = |controller: &Controller| {
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stage
        };
        assert_eq!(
            stage(&controller),
            Stage::Connecting,
            "waiting while the host has not decided"
        );
        // Nobody approves.
        eventually(|| stage(&controller) == Stage::Ended(End::TimedOut))?;
        assert!(
            controller.note().contains("did not approve"),
            "{}",
            controller.note()
        );
        assert!(controller.active(), "the viewer stays up to say so");
        // The worker closed its socket, so the host withdrew the request
        // rather than keep it for an Approve nobody is waiting on.
        eventually(|| server.pairing_requests().is_empty() && server.connections().is_empty())?;
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn a_desktop_with_no_code_is_put_to_the_host_by_name_and_approved() -> Result<()> {
        use strobe_remote::{
            bridge,
            clients::Clients,
            server::{Limits, Server, ServerConfig},
        };
        let (remote, app) = bridge::bridge(4);
        app.desktop.enable(true);
        let mut config = ServerConfig::new(std::net::IpAddr::from([127, 0, 0, 1]), 0);
        config.limits = Limits {
            tick: Duration::from_millis(5),
            ..Limits::default()
        };
        let server = Server::start(config, remote, Clients::in_memory())?;
        let mut controller = Controller::default();
        controller.controller_id = "foh-laptop-1a2b3c4d".into();
        controller.address = server.addr().to_string();
        // No code: what Connect on a Strobe found on the network does.
        controller.connect();
        eventually(|| !server.pairing_requests().is_empty())?;
        let request = server
            .pairing_requests()
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("no request"))?;
        assert_eq!(
            request.label, "Full desktop: foh-laptop-1a2b3c4d at 127.0.0.1",
            "the host sees this desktop's name and address"
        );
        assert!(server.decide(request.id, true), "approved on the host");
        eventually(|| {
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stage
                == Stage::Live
        })?;
        assert!(
            controller.remembers(server.addr()),
            "the approval left a pairing for Reconnect"
        );
        controller.disconnect();
        server.stop();
        Ok(())
    }

    /// A host and an approved controller, live, over loopback.
    fn approved_pair() -> Result<(
        strobe_remote::server::Server,
        strobe_remote::bridge::AppEnd,
        Controller,
    )> {
        use strobe_remote::{
            bridge,
            clients::Clients,
            server::{Limits, Server, ServerConfig},
        };
        let (remote, app) = bridge::bridge(4);
        app.desktop.enable(true);
        let mut config = ServerConfig::new(std::net::IpAddr::from([127, 0, 0, 1]), 0);
        config.limits = Limits {
            tick: Duration::from_millis(5),
            ..Limits::default()
        };
        let server = Server::start(config, remote, Clients::in_memory())?;
        let mut controller = Controller::default();
        controller.controller_id = "foh-laptop-1a2b3c4d".into();
        controller.address = server.addr().to_string();
        controller.connect();
        eventually(|| !server.pairing_requests().is_empty())?;
        let request = server
            .pairing_requests()
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("no request"))?;
        assert!(server.decide(request.id, true), "approved on the host");
        within(PATIENCE, || {
            stage_of(&controller) == Stage::Live && app.desktop.active()
        })?;
        Ok((server, app, controller))
    }

    /// Cuts the controller's socket from outside, as a middlebox would.
    fn cut(controller: &Controller) -> Result<()> {
        let socket = controller
            .socket
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let socket = socket
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no socket to cut"))?;
        socket.shutdown(Shutdown::Both)?;
        Ok(())
    }

    #[test]
    fn an_approved_controller_whose_socket_is_cut_reconnects_with_its_pairing_and_no_approval()
    -> Result<()> {
        let (server, app, mut controller) = approved_pair()?;
        show_picture(&app, &controller, &a_frame()?)?;
        let session = |controller: &Controller| {
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .session
        };
        let before = session(&controller);
        let frame = a_frame()?;
        cut(&controller)?;
        // Wait on state, not on the clock: a new session is a new
        // authentication, whatever the old socket was still doing when it
        // was cut.
        within(PATIENCE, || {
            session(&controller) > before
                && stage_of(&controller) == Stage::Live
                && app.desktop.active()
        })?;
        assert!(
            server.pairing_requests().is_empty(),
            "the saved pairing needed no approval from anyone"
        );
        show_picture(&app, &controller, &frame)?;
        controller.disconnect();
        within(PATIENCE, || !app.desktop.active())?;
        server.stop();
        Ok(())
    }

    #[test]
    fn an_approved_controller_waiting_to_reconnect_shows_reconnecting_not_a_dead_card() -> Result<()>
    {
        let (server, app, mut controller) = approved_pair()?;
        // The host goes away: nothing answers the retries.
        server.stop();
        drop(app);
        within(PATIENCE, || {
            matches!(stage_of(&controller), Stage::Reconnecting(_))
        })?;
        {
            let view = controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            assert!(
                view.note.contains("Reconnecting in") && view.note.contains("of 10"),
                "the wait and the limit are named: {}",
                view.note
            );
            assert!(view.reconnecting, "the hint says no approval is needed");
        }
        controller.disconnect();
        Ok(())
    }

    #[test]
    fn an_approved_controller_the_host_no_longer_knows_stops_and_asks_again() -> Result<()> {
        let (server, app, mut controller) = approved_pair()?;
        // Revoked on the host while the link is down: the drop is followed
        // by a refusal, which is final, not a loop.
        server.revoke_all();
        within(PATIENCE, || {
            matches!(
                stage_of(&controller),
                Stage::Ended(End::Refused | End::Lost)
            )
        })?;
        std::thread::sleep(trusted::backoff(1) + trusted::backoff(2));
        assert!(
            matches!(
                stage_of(&controller),
                Stage::Ended(End::Refused | End::Lost)
            ),
            "it did not go back to trying: {:?}",
            stage_of(&controller)
        );
        assert!(!app.desktop.active(), "the host gave no control");
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn input_that_cannot_reach_the_host_ends_the_connection() {
        let mut controller = Controller::staged("192.168.1.20:47812", Staged::Live);
        let (sender, receiver) = sync_channel(1);
        drop(receiver);
        controller.sender = Some(sender);
        controller.send(Input::Reset {});
        let view = controller
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            view.stage,
            Stage::Ended(End::Lost),
            "ended, not left waiting for a frame that cannot come"
        );
        assert!(!view.ready, "input is off");
    }

    #[test]
    fn a_blank_code_after_the_host_forgot_us_asks_for_a_new_one() -> Result<()> {
        use strobe_remote::{
            bridge,
            clients::Clients,
            server::{Limits, Server, ServerConfig},
        };
        let (remote, app) = bridge::bridge(4);
        app.desktop.enable(true);
        let clients = Clients::in_memory();
        let mut config = ServerConfig::new(std::net::IpAddr::from([127, 0, 0, 1]), 0);
        config.limits = Limits {
            tick: Duration::from_millis(5),
            ..Limits::default()
        };
        let server = Server::start(config, remote, clients.clone())?;
        let mut controller = Controller::default();
        controller.address = server.addr().to_string();
        controller.code = server.open_pairing()?;
        controller.connect();
        eventually(|| !server.pairing_requests().is_empty())?;
        let request = server
            .pairing_requests()
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("approval request missing"))?;
        assert!(server.decide(request.id, true), "approved on the host");
        eventually(|| app.desktop.active())?;
        controller.disconnect();
        eventually(|| !app.desktop.active())?;
        assert!(
            controller.remembers(server.addr()),
            "the controller holds its rotated pairing"
        );
        // The host revokes it, or restarts and loses it.
        server.revoke_all();
        controller.connect();
        eventually(|| {
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stage
                == Stage::Ended(End::Refused)
        })?;
        let note = controller.note();
        assert!(
            note.contains("ask again") && note.contains("Approve"),
            "says to ask again and approve on the host: {note}"
        );
        assert!(
            !controller.remembers(server.addr()),
            "the refused pairing is forgotten, so Reconnect is not offered"
        );
        controller.disconnect();
        server.stop();
        Ok(())
    }

    fn eventually(mut check: impl FnMut() -> bool) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if check() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        anyhow::bail!("desktop test timed out")
    }

    #[test]
    fn native_controller_pairs_decodes_edits_host_files_and_reconnects_in_memory() -> Result<()> {
        use strobe_remote::{
            bridge,
            clients::Clients,
            server::{Limits, Server, ServerConfig},
        };
        let (remote, app) = bridge::bridge(4);
        app.desktop.enable(true);
        let clients = Clients::in_memory();
        let mut config = ServerConfig::new(std::net::IpAddr::from([127, 0, 0, 1]), 0);
        config.limits = Limits {
            tick: Duration::from_millis(5),
            ..Limits::default()
        };
        let server = Server::start(config, remote, clients.clone())?;
        let mut controller = Controller::default();
        controller.address = server.addr().to_string();
        controller.code = server.open_pairing()?;
        controller.connect();
        eventually(|| !server.pairing_requests().is_empty())?;
        let request = server
            .pairing_requests()
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("approval request missing"))?;
        assert!(server.decide(request.id, true), "approved on the host");
        eventually(|| app.desktop.active())?;
        let jpeg = strobe_remote::client::encode_image(
            &encode(
                [32, 32],
                &mut vec![200; 32 * 32 * 4],
                &mut Ladder::default(),
            )?
            .jpeg,
        );
        show_picture(&app, &controller, &jpeg)?;
        let image = controller
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .image
            .take()
            .ok_or_else(|| anyhow::anyhow!("decoded host image missing"))?;
        assert_eq!(
            image.resolution(),
            [32, 32],
            "native worker decoded the host capture"
        );
        controller.send(Input::Key {
            key: "A".into(),
            down: true,
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        });
        controller.send(Input::Key {
            key: "A".into(),
            down: false,
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        });
        controller.send(Input::Paste {
            text: "// edited remotely\nvec4 renderMain() { return vec4(0.5); }".into(),
        });
        let mut wire = Vec::new();
        eventually(|| {
            app.desktop.drain(&mut wire);
            wire.len() >= 3
        })?;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("strobe-desktop-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&folder)?;
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let scratch = Scratch(folder);
        let scene = scratch.0.join("scene");
        std::fs::create_dir(&scene)?;
        std::fs::write(scene.join("main.glsl"), "original shader")?;
        let mut doc = crate::editor::Doc::open(&scene, "scene")?;
        let ctx = egui::Context::default();
        let field = egui::Id::unique("host code");
        let size = Vec2::new(800.0, 600.0);
        let mut host = HostInput::default();
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
            focused: true,
            events,
            ..egui::RawInput::default()
        };
        ctx.run_ui(input(Vec::new()), |ui| {
            ui.add(egui::TextEdit::multiline(&mut doc.tabs[0].text).id(field));
        })
        .drop_without_applying_deltas();
        ctx.memory_mut(|memory| memory.request_focus(field));
        let mut events = Vec::new();
        host.translate(&wire, size, &mut events);
        ctx.run_ui(input(events), |ui| {
            ui.add(egui::TextEdit::multiline(&mut doc.tabs[0].text).id(field));
        })
        .drop_without_applying_deltas();
        assert_eq!(
            doc.tabs[0].text, "// edited remotely\nvec4 renderMain() { return vec4(0.5); }",
            "network input edited the host widget"
        );
        assert_eq!(
            doc.save(&scratch.0.join("backups"))?,
            1,
            "same editor save and backup path"
        );
        assert_eq!(
            std::fs::read_to_string(scene.join("main.glsl"))?,
            doc.tabs[0].text,
            "edit saved on host filesystem"
        );
        controller.disconnect();
        eventually(|| !app.desktop.active())?;
        controller.connect();
        eventually(|| app.desktop.active())?;
        show_picture(&app, &controller, &jpeg)?;
        assert_eq!(
            clients.list().len(),
            1,
            "reconnect authenticates and rotates the same in-memory credential"
        );
        controller.disconnect();
        server.stop();
        Ok(())
    }

    // ------------------------------------------------ trusted connections

    use std::path::{Path, PathBuf};
    use strobe_remote::bridge::AppEnd;
    use strobe_remote::server::Server;
    use strobe_remote::trust::{self as venue_trust, TrustSecret};

    /// A scratch folder that deletes itself.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Result<Self> {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "strobe-trusted-{tag}-{}-{stamp}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A host on loopback that trusts `secret`, with full desktop access on
    /// and quick connection polling. Port 0 picks a free one; a restart
    /// names the port it had, and tries again if the system has not yet
    /// let go of it.
    fn trusted_host(secret: &TrustSecret, port: u16) -> Result<(Server, AppEnd)> {
        use strobe_remote::{
            bridge,
            clients::Clients,
            server::{Limits, ServerConfig},
        };
        let mut last = None;
        for _ in 0..50 {
            let (remote, app) = bridge::bridge(4);
            app.desktop.enable(true);
            let mut config = ServerConfig::new(IpAddr::from([127, 0, 0, 1]), port);
            config.limits = Limits {
                tick: Duration::from_millis(5),
                ..Limits::default()
            };
            config.trust = Some(secret.clone());
            match Server::start(config, remote, Clients::in_memory()) {
                Ok(server) => return Ok((server, app)),
                Err(error) => last = Some(error),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(anyhow::anyhow!("the host did not start: {last:?}"))
    }

    /// A controller set up as the form leaves it with a trust file chosen.
    fn trusted_controller(file: &Path, address: SocketAddr) -> Controller {
        let mut controller = Controller::default();
        controller.controller_id = "t480-1a2b3c4d".into();
        controller.use_trust = true;
        controller.trust_path = file.display().to_string();
        controller.address = address.to_string();
        controller
    }

    fn stage_of(controller: &Controller) -> Stage {
        controller
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stage
    }

    /// How long a desktop test waits for something to happen. `within`
    /// returns the moment it does, so this costs nothing on a pass; it is
    /// long because the kill-switch path is a drop, a one-second retry
    /// backoff and a reconnect, and five seconds was not always enough on a
    /// loaded CI runner (lnorton89/strobe#25's Linux job).
    const PATIENCE: Duration = Duration::from_secs(20);

    fn within(limit: Duration, mut check: impl FnMut() -> bool) -> Result<()> {
        let until = Instant::now() + limit;
        while Instant::now() < until {
            if check() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        anyhow::bail!("desktop test timed out after {limit:?}")
    }

    /// Publishes `jpeg` until the controller shows it, as a host that draws
    /// all the time does. Once is not enough: the lease is held from
    /// `desktop_open`, and the `desktop_paint_open` behind it drops a picture
    /// still waiting (`Desktop::want_paint`), so a single one published
    /// between the two is never sent.
    fn show_picture(
        app: &strobe_remote::bridge::AppEnd,
        controller: &Controller,
        jpeg: &str,
    ) -> Result<()> {
        within(PATIENCE, || {
            app.desktop.publish([32, 32], jpeg.to_owned());
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .ready
        })
    }

    fn a_frame() -> Result<String> {
        Ok(strobe_remote::client::encode_image(
            &encode(
                [32, 32],
                &mut vec![200; 32 * 32 * 4],
                &mut Ladder::default(),
            )?
            .jpeg,
        ))
    }

    /// A bank of `controls`, each a `scene.json` entry.
    fn bank(controls: &[&str]) -> Result<strobe_scene::control::ControlBank> {
        let defs = controls
            .iter()
            .map(|json| {
                let raw: strobe_scene::json::RawControl = serde_json::from_str(json)?;
                Ok(strobe_scene::control::ControlDef::from_raw(&raw)?)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(strobe_scene::control::ControlBank::new(defs)?)
    }

    #[test]
    fn a_row_is_laid_out_at_the_hosts_size_and_lands_on_the_shrunken_picture() -> Result<()> {
        let host =
            bank(&[r#"{ "NAME": "speed", "TYPE": "slider", "MIN": 0, "MAX": 2, "DEFAULT": 1 }"#])?;
        let mut controller = Controller::default();
        controller.mirror.take(
            1,
            &[SyncedBank {
                id: 9,
                title: "Scene".into(),
                defs: Some(
                    host.defs()
                        .iter()
                        .map(strobe_scene::control::ControlDef::to_json)
                        .collect(),
                ),
                values: vec![[1.0; 3]],
            }],
            Instant::now(),
        );
        controller.revision = 5;
        let row = strobe_remote::desktop::ControlRow {
            bank: 9,
            index: 0,
            rect: [0.1, 0.25, 0.4, 0.05],
            touch: true,
        };
        // An older picture's rows, then the rows of the one shown.
        for revision in [4, 5, 6] {
            controller.layouts.push_back((
                revision,
                ControlLayout {
                    screen: [1000.0, 800.0],
                    rows: vec![row.clone()],
                },
            ));
        }
        let ctx = egui::Context::default();
        let image = egui::Rect::from_min_size(Pos2::new(20.0, 40.0), Vec2::new(500.0, 400.0));
        let mut covered = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(800.0, 600.0),
            )),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| covered = controller.draw_rows(ui, image));
        output.textures_delta.clear();
        // Half size: the host's 400 by 40 point row at (100, 200) is a 200 by
        // 20 rectangle at (50, 100) in the picture.
        let expected = egui::Rect::from_min_size(Pos2::new(70.0, 140.0), Vec2::new(200.0, 20.0));
        let near = |a: egui::Rect, b: egui::Rect| {
            (a.min - b.min).length() < 0.01 && (a.max - b.max).length() < 0.01
        };
        assert!(
            covered.len() == 1 && covered.first().is_some_and(|got| near(*got, expected)),
            "the row lands where the picture has it, at the picture's scale: {covered:?}"
        );
        assert_eq!(controller.layouts.len(), 3, "the layouts are kept");
        controller.revision = 7;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            covered = controller.draw_rows(ui, image);
        });
        output.textures_delta.clear();
        assert!(
            covered.is_empty(),
            "a picture with no rows of its own gets none drawn over it"
        );
        Ok(())
    }

    #[test]
    fn the_hosts_controls_arrive_as_data_and_an_edit_made_here_reaches_its_bank() -> Result<()> {
        use crate::remote_controls::{Live, Publisher};
        let scratch = Scratch::new("controls")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut controller = trusted_controller(&file, server.addr());
        controller.connect();
        within(PATIENCE, || app.desktop.controls_wanted())?;
        let mut scene =
            bank(&[r#"{ "NAME": "speed", "TYPE": "slider", "MIN": 0, "MAX": 2, "DEFAULT": 1 }"#])?;
        let mut output = bank(&[r#"{ "NAME": "fade", "TYPE": "slider" }"#])?;
        let mut publisher = Publisher::default();
        let mut tick = |scene: &mut strobe_scene::control::ControlBank| {
            publisher.tick(
                &app.desktop,
                Some(Live {
                    title: "Acid Mirror",
                    scene,
                    output: &mut output,
                }),
                Instant::now(),
            );
        };
        tick(&mut scene);
        within(PATIENCE, || {
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .controls
                .is_some()
        })?;
        let banks = controller
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .controls
            .clone()
            .map(|(_, banks)| banks)
            .unwrap_or_default();
        let ids: Vec<u64> = banks.iter().map(|bank| bank.id).collect();
        assert!(
            banks.len() == 2 && banks.iter().all(|bank| bank.defs.is_some()),
            "both banks arrived with their controls: {banks:?}"
        );
        let Some(&scene_id) = ids.first() else {
            anyhow::bail!("a scene bank");
        };
        let Some(edits) = controller.edits.as_ref() else {
            anyhow::bail!("an edit channel while connected");
        };
        edits.try_send(ControlEdit {
            bank: scene_id,
            index: 0,
            values: vec![1.5],
        })?;
        within(PATIENCE, || {
            tick(&mut scene);
            scene.target(0).is_some_and(|target| target[0] == 1.5)
        })?;
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn the_hosts_ui_arrives_as_drawing_data_at_its_own_size_with_no_pictures() -> Result<()> {
        let scratch = Scratch::new("paint")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut controller = trusted_controller(&file, server.addr());
        controller.connect();
        within(PATIENCE, || app.desktop.paint_generation().is_some())?;
        assert!(
            app.desktop.frame().is_none(),
            "a controller taking drawing data is sent no pictures (D870)"
        );
        // The host's UI: one pass, handed to the stream as the app does.
        let host = egui::Context::default();
        let mut streamer = paint::Streamer::default();
        let run = |host: &egui::Context, streamer: &mut paint::Streamer, size: egui::Vec2| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
                ..egui::RawInput::default()
            };
            let mut output = host.run_ui(input, |ui| {
                ui.heading("Strobe at the host");
                let _ = ui.button("Blackout");
            });
            streamer.offer(
                host,
                (
                    &output.shapes,
                    &output.textures_delta,
                    output.pixels_per_point,
                ),
                Some(&app.desktop),
                ControlLayout::default(),
            );
            output.textures_delta.clear();
        };
        run(&host, &mut streamer, Vec2::new(800.0, 600.0));
        within(PATIENCE, || {
            !controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .paint
                .is_empty()
        })?;
        // The viewer draws it and says what size it has.
        let viewer = egui::Context::default();
        let mut shown = viewer.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(1000.0, 700.0),
                )),
                ..egui::RawInput::default()
            },
            |ui| {
                let mut actions = Vec::new();
                controller.show(ui, &mut actions);
            },
        );
        shown.textures_delta.clear();
        assert!(
            controller.canvas.ready(),
            "the drawing arrived and was taken"
        );
        assert_eq!(
            controller.canvas.screen(),
            [800.0, 600.0],
            "drawn at the host's own size: the host's window is not laid out again for it"
        );
        // An anchored area takes its place once its size is known: one more
        // pass.
        let mut shown = viewer.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(1000.0, 700.0),
                )),
                ..egui::RawInput::default()
            },
            |ui| {
                let mut actions = Vec::new();
                controller.show(ui, &mut actions);
            },
        );
        shown.textures_delta.clear();
        let Some(strip) = controller.overlay else {
            anyhow::bail!("the controller's status line sits over the drawing");
        };
        assert!(
            strip.bottom() > 690.0 && strip.right() > 990.0 && strip.height() < 30.0,
            "the status line sits small in the bottom bar's right end: {strip:?}"
        );
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn the_hosts_perf_feed_reaches_the_viewers_strip() -> Result<()> {
        let scratch = Scratch::new("perf")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut controller = trusted_controller(&file, server.addr());
        controller.connect();
        within(PATIENCE, || app.desktop.active())?;
        app.publish_perf(strobe_remote::perf::PerfSample {
            fps: 59.9,
            frames: 60,
            budget_ms: 1000.0 / 60.0,
            ..strobe_remote::perf::PerfSample::default()
        });
        within(PATIENCE, || {
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .perf
                .latest()
                .is_some()
        })?;
        assert!(
            controller.needs_redraw(),
            "a new sample asks the viewer to draw"
        );
        let view = controller
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let sample = view.perf.latest().copied().unwrap_or_default();
        assert_eq!(sample.frames, 60, "the host's sample: {sample:?}");
        drop(view);
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn a_trusted_controller_connects_with_no_approval_and_keeps_the_secret_to_itself() -> Result<()>
    {
        let scratch = Scratch::new("connect")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut controller = trusted_controller(&file, server.addr());
        controller.connect();
        within(PATIENCE, || app.desktop.active())?;
        assert!(
            server.pairing_requests().is_empty(),
            "nobody was asked to approve anything"
        );
        show_picture(&app, &controller, &a_frame()?)?;
        assert_eq!(stage_of(&controller), Stage::Live, "live");
        let listed = server.clients().list();
        assert!(
            listed
                .iter()
                .any(|client| client.label.starts_with(&format!(
                    "{}t480-1a2b3c4d",
                    strobe_remote::desktop::TRUSTED_LABEL_PREFIX
                ))),
            "the host lists this laptop as trusted by its controller id: {listed:?}"
        );
        assert!(
            !controller.remembers(server.addr()),
            "no token was issued, so nothing but the file can get back in"
        );
        // Neither the viewer's text nor anything printable holds the secret.
        let text = std::fs::read_to_string(&file)?;
        let hex = text
            .lines()
            .find_map(|line| line.strip_prefix("secret "))
            .ok_or_else(|| anyhow::anyhow!("the file has a secret line"))?;
        assert!(!controller.note().contains(hex), "the secret is not shown");
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn a_listed_strobe_is_proved_the_chosen_trust_file_and_asks_nobody() -> Result<()> {
        let scratch = Scratch::new("listed")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        // The form as remembered from last time: a trust file chosen, no
        // address, and a stray code in the field.
        let mut controller = trusted_controller(&file, server.addr());
        controller.address.clear();
        controller.code = "123456".into();
        controller.choose_found(server.addr());
        assert!(
            controller.use_trust && controller.code.is_empty(),
            "the trust option is kept and the code dropped"
        );
        controller.connect();
        within(PATIENCE, || app.desktop.active())?;
        assert!(
            server.pairing_requests().is_empty(),
            "the found Strobe's Connect proved the file: nobody was asked to approve (D509)"
        );
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn five_two_second_sessions_give_growing_waits_and_an_approved_one_stops() {
        let short = Duration::from_secs(2);
        let mut attempt = 0;
        let mut waits = Vec::new();
        for _ in 0..5 {
            attempt = next_attempt(attempt, true, short);
            waits.push(trusted::backoff(attempt));
        }
        assert!(
            waits.windows(2).all(|pair| pair[1] >= pair[0]) && waits[4] > waits[0],
            "waits grow: {waits:?}"
        );
        for _ in 0..APPROVED_RETRIES {
            attempt = next_attempt(attempt, true, short);
        }
        assert!(attempt > APPROVED_RETRIES, "an approved controller stops");
        assert_eq!(
            next_attempt(7, true, Duration::from_secs(31)),
            1,
            "a session that lived starts again"
        );
        assert_eq!(next_attempt(7, false, LIVED_ENOUGH), 8, "no picture counts");
    }

    #[test]
    fn the_wrong_trust_file_is_refused_once_and_says_why_without_retrying() -> Result<()> {
        let scratch = Scratch::new("wrong")?;
        let host_file = scratch.0.join("host.trust");
        let other_file = scratch.0.join("other.trust");
        let secret = venue_trust::create_file(&host_file)?;
        venue_trust::create_file(&other_file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut controller = trusted_controller(&other_file, server.addr());
        controller.connect();
        within(PATIENCE, || {
            stage_of(&controller) == Stage::Ended(End::Refused)
        })?;
        let note = controller.note();
        assert!(
            note.contains("does not accept this trust file")
                && note.contains("--make-remote-trust"),
            "{note}"
        );
        // Longer than the first backoff (1 s): a retry loop would have shown.
        std::thread::sleep(trusted::backoff(1) + Duration::from_millis(600));
        assert_eq!(
            stage_of(&controller),
            Stage::Ended(End::Refused),
            "still refused, not Reconnecting"
        );
        assert!(
            controller
                .worker
                .as_ref()
                .is_some_and(JoinHandle::is_finished),
            "the worker has ended: nothing is trying again"
        );
        assert!(!app.desktop.active(), "and the host gave no control");
        assert!(server.connections().is_empty(), "no socket is left open");
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn a_trusted_controller_finds_a_restarted_host_by_itself_and_takes_its_lease_back() -> Result<()>
    {
        let scratch = Scratch::new("restart")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let address = server.addr();
        let mut controller = trusted_controller(&file, address);
        controller.connect();
        within(PATIENCE, || app.desktop.active())?;
        show_picture(&app, &controller, &a_frame()?)?;

        // The host goes away: the show machine reboots.
        server.stop();
        drop(app);
        within(PATIENCE, || {
            matches!(stage_of(&controller), Stage::Reconnecting(_))
        })?;
        {
            let view = controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            assert!(view.image.is_some(), "the last image is kept");
            assert!(!view.ready, "and read-only");
            assert!(
                view.note.contains("the wait grows to 15 s"),
                "{}",
                view.note
            );
        }
        // It keeps trying while the host is down, counting its attempts.
        within(
            Duration::from_secs(8),
            || matches!(stage_of(&controller), Stage::Reconnecting(n) if n >= 2),
        )?;

        // The host comes back on the same port.
        let (server, app) = trusted_host(&secret, address.port())?;
        within(Duration::from_secs(12), || {
            stage_of(&controller) == Stage::Live && app.desktop.active()
        })?;
        assert!(
            server.pairing_requests().is_empty(),
            "no approval was asked of anyone"
        );
        show_picture(&app, &controller, &a_frame()?)?;
        controller.disconnect();
        within(PATIENCE, || !app.desktop.active())?;
        server.stop();
        Ok(())
    }

    #[test]
    fn disconnect_stops_the_retrying() -> Result<()> {
        let scratch = Scratch::new("stop")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let address = server.addr();
        let mut controller = trusted_controller(&file, address);
        controller.connect();
        within(PATIENCE, || app.desktop.active())?;
        server.stop();
        drop(app);
        within(PATIENCE, || {
            matches!(stage_of(&controller), Stage::Reconnecting(_))
        })?;

        controller.disconnect();
        assert!(!controller.active(), "the viewer is gone");
        // The host comes back; a controller still trying would be in by now
        // (its first retry is after 1 s).
        let (server, app) = trusted_host(&secret, address.port())?;
        std::thread::sleep(trusted::backoff(1) + trusted::backoff(2));
        assert!(!app.desktop.active(), "nobody took the lease");
        assert!(server.connections().is_empty(), "nobody is connected");
        server.stop();
        Ok(())
    }

    #[test]
    fn a_trusted_controller_shut_out_of_the_lease_backs_off_rather_than_hammering() -> Result<()> {
        // Two laptops with the same file but different ids: the host pairs
        // the second, then refuses it the lease (one desktop at a time) and
        // it is dropped. Being paired is not being live; it must not restart
        // the schedule at 1 s every time, or it would pair and drop once a
        // second for the whole show.
        let scratch = Scratch::new("lease")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut first = trusted_controller(&file, server.addr());
        first.connect();
        within(PATIENCE, || app.desktop.active())?;
        let mut second = trusted_controller(&file, server.addr());
        second.controller_id = "other-laptop-00000000".into();
        second.connect();
        // PATIENCE, as the other desktop tests: ten seconds was not always
        // enough on a loaded machine (seen in WSL, 2026-12-02), and `within`
        // returns the moment the third attempt starts.
        within(
            PATIENCE,
            || matches!(stage_of(&second), Stage::Reconnecting(n) if n >= 3),
        )
        .map_err(|error| {
            anyhow::anyhow!(
                "{error}: the attempts should count up (1 s, 2 s, ...), not start again at 1; \
                 stuck at {:?}",
                stage_of(&second)
            )
        })?;
        assert!(app.desktop.active(), "the first laptop keeps the lease");
        second.disconnect();
        first.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn the_kill_switch_is_retried_once_and_then_refused() -> Result<()> {
        let scratch = Scratch::new("kill")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut controller = trusted_controller(&file, server.addr());
        controller.connect();
        within(PATIENCE, || app.desktop.active())?;
        show_picture(&app, &controller, &a_frame()?)?;
        // What Lan::set_desktop(false) does at the host.
        app.desktop.enable(false);
        server.revoke_desktop();
        within(PATIENCE, || {
            stage_of(&controller) == Stage::Ended(End::Refused)
        })?;
        let note = controller.note();
        assert!(
            note.contains("does not offer trusted pairing right now"),
            "{note}"
        );
        assert!(!app.desktop.active(), "and nothing holds the lease");
        controller.disconnect();
        server.stop();
        Ok(())
    }

    /// A host that sends a trust challenge nobody asked for, and records the
    /// type of every message the controller sends it.
    fn rogue_host() -> Result<(SocketAddr, JoinHandle<Vec<String>>)> {
        use sha1::{Digest as _, Sha1};
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let address = listener.local_addr()?;
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let Ok((stream, _)) = listener.accept() else {
                return seen;
            };
            let mut stream = TimedStream::from(stream);
            let _ = stream.set_wait(Some(Duration::from_millis(50)));
            let mut head = Vec::new();
            let mut byte = [0_u8; 1];
            while !head.ends_with(b"\r\n\r\n") && head.len() < 4096 {
                match stream.read(&mut byte) {
                    Ok(1) => head.push(byte[0]),
                    Ok(_) => return seen,
                    Err(_) => {}
                }
            }
            let head = String::from_utf8_lossy(&head).to_string();
            let Some(key) = head.lines().find_map(|line| {
                line.split_once(':')
                    .filter(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-key"))
                    .map(|(_, value)| value.trim().to_string())
            }) else {
                return seen;
            };
            let mut hasher = Sha1::new();
            hasher.update(key.as_bytes());
            hasher.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
            let accept = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
            let reply = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            let send = |stream: &mut TimedStream, message: &ServerMessage| -> bool {
                let Ok(text) = serde_json::to_string(message) else {
                    return false;
                };
                let Ok(length) = u8::try_from(text.len()) else {
                    return false;
                };
                if length > 125 {
                    return false;
                }
                let mut frame = vec![0x81, length];
                frame.extend_from_slice(text.as_bytes());
                stream.write_all(&frame).is_ok()
            };
            if stream.write_all(reply.as_bytes()).is_err()
                || !send(
                    &mut stream,
                    &ServerMessage::Hello {
                        protocol_version: strobe_remote::PROTOCOL_VERSION,
                        paired: false,
                    },
                )
            {
                return seen;
            }
            let mut buffered: Vec<u8> = Vec::new();
            let mut challenged = false;
            let until = Instant::now() + Duration::from_secs(3);
            let mut chunk = [0_u8; 512];
            while Instant::now() < until {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => buffered.extend_from_slice(&chunk[..n]),
                    Err(_) => {}
                }
                // Masked client frames, each a short text message.
                while buffered.len() >= 2 {
                    let length = usize::from(buffered[1] & 0x7f);
                    if length >= 126 || buffered.len() < 6 + length {
                        break;
                    }
                    let mask = [buffered[2], buffered[3], buffered[4], buffered[5]];
                    let text: Vec<u8> = buffered[6..6 + length]
                        .iter()
                        .zip(mask.iter().cycle())
                        .map(|(byte, key)| byte ^ key)
                        .collect();
                    buffered.drain(..6 + length);
                    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&text)
                        && let Some(kind) = value["type"].as_str()
                    {
                        seen.push(kind.to_string());
                    }
                    if !challenged {
                        challenged = true;
                        // Unprompted: this controller never sent trust_start.
                        let _ = send(
                            &mut stream,
                            &ServerMessage::TrustChallenge {
                                nonce: "ab".repeat(32),
                            },
                        );
                    }
                }
            }
            seen
        });
        Ok((address, handle))
    }

    #[test]
    fn a_challenge_nobody_asked_for_is_not_signed_and_ends_the_connection() -> Result<()> {
        let (address, host) = rogue_host()?;
        // A controller pairing by code has a trust file nowhere near it, and
        // a trusted one has not sent trust_start on this path: either way a
        // volunteered challenge must not be answered. The code controller
        // is the plainest case.
        let mut controller = Controller::default();
        controller.address = address.to_string();
        controller.code = "123456".into();
        controller.connect();
        within(PATIENCE, || {
            stage_of(&controller) == Stage::Ended(End::Refused)
        })?;
        assert!(
            controller.note().contains("did not ask for"),
            "{}",
            controller.note()
        );
        controller.disconnect();
        let seen = host
            .join()
            .map_err(|_| anyhow::anyhow!("the rogue host panicked"))?;
        assert_eq!(
            seen,
            ["hello", "pair_desktop"],
            "the controller answered the hello and nothing more: no proof was made"
        );
        Ok(())
    }

    #[test]
    fn the_viewer_says_reconnecting_with_the_attempt_and_keeps_the_last_image() {
        let ctx = egui::Context::default();
        let size = Vec2::new(640.0, 480.0);
        let mut retrying = Controller::staged("192.168.1.20:47812", Staged::Retrying(3));
        let seen = look(&mut retrying, &ctx, size);
        assert!(
            seen.text.contains("Reconnecting\u{2026}") && seen.text.contains("(attempt 3)"),
            "{}",
            seen.text
        );
        assert!(
            seen.text.contains("Disconnect") && seen.text.contains("last image"),
            "a way out, and only the promise the picture keeps: {}",
            seen.text
        );
        assert_eq!(seen.images.len(), 1, "the last image is still drawn");
        assert!(
            seen.images.iter().all(|tint| tint.r() < 128),
            "dimmed: {:?}",
            seen.images
        );
        assert!(
            !seen.text.contains("pairing code"),
            "a trusted connection never asks for a code: {}",
            seen.text
        );
    }

    #[test]
    fn a_refused_trust_file_offers_reconnect_not_a_new_code() {
        let ctx = egui::Context::default();
        let size = Vec2::new(640.0, 480.0);
        let mut refused = Controller::staged("192.168.1.20:47812", Staged::TrustRefused);
        let seen = look(&mut refused, &ctx, size);
        assert!(
            seen.text.contains("does not accept this trust file")
                && seen.text.contains("Reconnect")
                && !seen.text.contains("Enter a new pairing code"),
            "{}",
            seen.text
        );
    }

    #[test]
    fn a_trust_file_typed_as_a_relative_path_is_shown_and_remembered_whole() -> Result<()> {
        // Typed as `venue.trust` in a run started from its folder, it was
        // remembered as that and looked for in whatever folder the next
        // launch started in; the form's failure did not say where (D463).
        let host = SocketAddr::from(([192, 168, 1, 50], 47812));
        let mut form = trusted_controller(Path::new("  \"no-such-venue.trust\" "), host);
        form.connect();
        let whole = std::env::current_dir()?
            .join("no-such-venue.trust")
            .display()
            .to_string();
        assert!(!form.active(), "a missing file connects nothing");
        assert_eq!(
            form.trust_path, whole,
            "the form shows the file it looked for"
        );
        let note = form
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .note
            .clone();
        assert!(note.contains(&whole), "the failure names it: {note}");
        let mut saved = crate::prefs::RemotePref::default();
        form.remembered(&mut saved);
        assert_eq!(
            saved.trust_file, whole,
            "remembered whole, for a launch from another folder"
        );
        Ok(())
    }

    #[test]
    fn the_form_remembers_a_path_and_a_launch_with_control_decides_the_first_action() {
        use crate::prefs::RemotePref;
        use crate::ui::Action;
        let remembered = RemotePref {
            trust_file: "C:/Users/me/venue.trust".into(),
            use_trust: true,
            controller_id: "t480-1a2b3c4d".into(),
            host: "10.0.0.9".into(),
        };
        let host = SocketAddr::from(([192, 168, 1, 50], 47812));

        let (form, first) = Controller::at_launch(&remembered, None, None);
        assert_eq!(first, None, "no --control, no first action");
        assert!(
            form.use_trust && form.trust_path == "C:/Users/me/venue.trust",
            "the form comes back as it was left"
        );
        assert_eq!(form.address, "10.0.0.9", "with the address typed last");
        assert_eq!(form.controller_id, "t480-1a2b3c4d", "the same laptop id");

        let (viewer, first) = Controller::at_launch(
            &remembered,
            Some(host),
            Some(Path::new("D:/other/show.trust")),
        );
        assert_eq!(
            first,
            Some(Action::ConnectDesktop),
            "straight into the viewer"
        );
        assert!(
            viewer.use_trust
                && viewer.trust_path == "D:/other/show.trust"
                && viewer.address == "192.168.1.50:47812",
            "with the file named on the command line"
        );

        let (prefilled, first) = Controller::at_launch(&remembered, Some(host), None);
        assert_eq!(first, Some(Action::ControlAnotherDesktop), "the form opens");
        assert!(
            !prefilled.use_trust && prefilled.address == "192.168.1.50:47812",
            "address filled in, code pairing, even with a remembered file"
        );

        let mut saved = RemotePref::default();
        let mut typed = Controller::default();
        typed.use_trust = true;
        typed.trust_path = "  \"C:/Users/me/venue.trust\"  ".into();
        typed.remembered(&mut saved);
        assert_eq!(
            (saved.trust_file.as_str(), saved.use_trust),
            ("C:/Users/me/venue.trust", true),
            "the path as a clean path, nothing else about the file"
        );
    }

    #[test]
    fn the_form_keeps_what_is_typed_without_a_connect_and_not_what_a_flag_filled_in() {
        use crate::prefs::RemotePref;
        let host = SocketAddr::from(([192, 168, 1, 50], 47812));
        let mut saved = RemotePref::default();
        let (mut form, _) =
            Controller::at_launch(&saved, Some(host), Some(Path::new("D:/show.trust")));
        form.keep_edits(&mut saved);
        assert_eq!(
            saved,
            RemotePref::default(),
            "--control and --remote-trust are for this run (D1260)"
        );
        form.address = "192.168.1.60".into();
        form.keep_edits(&mut saved);
        assert_eq!(
            (saved.host.as_str(), saved.trust_file.as_str()),
            ("192.168.1.60", ""),
            "the typed address, and not the flag's file"
        );
        form.trust_path = "\"C:/Users/me/venue.trust\"".into();
        form.use_trust = false;
        form.keep_edits(&mut saved);
        form.use_trust = true;
        form.keep_edits(&mut saved);
        let (again, _) = Controller::at_launch(&saved, None, None);
        assert_eq!(
            (
                again.address.as_str(),
                again.trust_path.as_str(),
                again.use_trust
            ),
            ("192.168.1.60", "C:/Users/me/venue.trust", true),
            "all of it is there at the next launch"
        );
        let (again, _) = Controller::at_launch(
            &RemotePref {
                use_trust: true,
                ..RemotePref::default()
            },
            None,
            None,
        );
        assert!(again.use_trust, "the switch too, before a path is typed");
    }

    #[test]
    fn unicode_paste_is_not_truncated_and_toolbar_clicks_stay_local() {
        let text = "界".repeat(21_000);
        let events = text_chunks(&text, true);
        let restored: String = events
            .iter()
            .filter_map(|event| {
                if let Input::Paste { text } = event {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(restored, text, "all Unicode chunks survive");
        assert!(
            events
                .iter()
                .all(|event| strobe_remote::desktop::valid_inputs(std::slice::from_ref(event))),
            "each chunk is a valid bounded input"
        );
        let event = Event::PointerButton {
            pos: Pos2::new(20.0, 10.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(
            outgoing(
                &event,
                egui::Rect::from_min_max(Pos2::new(0.0, 70.0), Pos2::new(640.0, 480.0)),
                true
            )
            .is_empty(),
            "local disconnect toolbar is never sent to host"
        );
    }

    #[test]
    fn paint_frames_keep_the_last_rows_sent_and_pictures_only_their_own() {
        let layout = |width: f32| ControlLayout {
            screen: [width, 600.0],
            rows: Vec::new(),
        };
        let layouts: VecDeque<(u64, ControlLayout)> = [(3, layout(100.0)), (8, layout(200.0))]
            .into_iter()
            .collect();
        let width = |found: Option<&ControlLayout>| found.map(|layout| layout.screen[0]);
        assert_eq!(
            width(rows_for(&layouts, 10, true)),
            Some(200.0),
            "a paint frame with no rows of its own keeps the newest sent"
        );
        assert_eq!(
            width(rows_for(&layouts, 5, true)),
            Some(100.0),
            "an older paint frame keeps the rows sent before it, not after"
        );
        assert_eq!(
            width(rows_for(&layouts, 2, true)),
            None,
            "nothing before the first rows"
        );
        assert_eq!(
            width(rows_for(&layouts, 10, false)),
            None,
            "a picture with no rows of its own gets none"
        );
        assert_eq!(
            width(rows_for(&layouts, 8, false)),
            Some(200.0),
            "a picture gets its own"
        );
    }

    #[test]
    fn a_stream_that_starts_again_forgets_the_rows_of_the_last() {
        let layout = ControlLayout {
            screen: [100.0, 600.0],
            rows: Vec::new(),
        };
        let mut layouts: VecDeque<(u64, ControlLayout)> =
            [(3, layout.clone()), (8, layout.clone()), (9, layout)]
                .into_iter()
                .collect();
        forget_rows_before(&mut layouts, 9);
        assert_eq!(
            layouts
                .iter()
                .map(|(revision, _)| *revision)
                .collect::<Vec<_>>(),
            [9],
            "only the rows sent with the new stream's first frame stay"
        );
    }

    #[test]
    fn a_stream_asked_for_again_and_again_is_asked_less_and_then_given_up() {
        let start = Instant::now();
        let mut restarts = Restarts::default();
        assert_eq!(restarts.judge(start), Restart::Ask, "the first is asked");
        assert_eq!(
            restarts.judge(start + Duration::from_millis(10)),
            Restart::Wait,
            "one a moment later is the same ask"
        );
        let mut at = start;
        for _ in 1..RESTARTS_ALLOWED {
            at += RESTART_SPACING;
            assert_eq!(restarts.judge(at), Restart::Ask, "spaced asks go");
        }
        at += RESTART_SPACING;
        assert_eq!(
            restarts.judge(at),
            Restart::GiveUp,
            "too many in a window ends it"
        );
        assert_eq!(
            restarts.judge(at + RESTART_WINDOW + RESTART_SPACING),
            Restart::Ask,
            "a quiet minute forgets them"
        );
    }

    #[test]
    fn the_wheel_reaches_the_host_without_the_keyboard_focus() {
        // A drag on a row drawn here (D515) keeps the focus on that row; a
        // scroll over the host's window must still scroll the host.
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, -3.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        };
        let rect = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(640.0, 480.0));
        let sent = outgoing(&wheel, rect, false);
        assert!(
            matches!(sent.as_slice(), [Input::Scroll { y, .. }] if *y == -72.0),
            "a scroll goes unfocused, three lines as 72 points: {sent:?}"
        );
    }

    #[test]
    fn a_wheel_moves_the_hosts_pointer_to_this_one_first() -> anyhow::Result<()> {
        // Moves over a row drawn here stayed here, so without this the host
        // scrolls whatever its pointer was last over.
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, -1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        };
        let rect = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(640.0, 480.0));
        let at = Pos2::new(600.0, 300.0);
        let Some(Input::Move { x, y }) = wheel_position(&wheel, Some(at), rect) else {
            anyhow::bail!("a wheel over the host's window moves its pointer first");
        };
        let expected = outgoing(&Event::PointerMoved(at), rect, false);
        assert!(
            matches!(expected.as_slice(), [Input::Move { x: ex, y: ey }] if *ex == x && *ey == y),
            "the move lands where this pointer is: {expected:?}"
        );
        assert!(
            wheel_position(&Event::PointerMoved(at), Some(at), rect).is_none(),
            "only a wheel brings the pointer along"
        );
        Ok(())
    }

    #[test]
    fn a_viewer_image_with_no_width_or_height_sends_only_valid_input() {
        // The controller's window dragged down to nothing: egui fits the
        // image to no room at all. A pointer on its edge, or a release
        // after focus, must not become NaN, which the host refuses by
        // ending the connection (D404).
        let at = Pos2::new(40.0, 30.0);
        let flat = egui::Rect::from_min_max(at, Pos2::new(40.0, 300.0));
        let thin = egui::Rect::from_min_max(at, Pos2::new(400.0, 30.0));
        let point = egui::Rect::from_min_max(at, at);
        let events = [
            Event::PointerMoved(at),
            Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            Event::PointerButton {
                pos: Pos2::new(10.0, 10.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        for rect in [flat, thin, point] {
            for event in &events {
                let sent = outgoing(event, rect, true);
                assert!(
                    sent.is_empty() || strobe_remote::desktop::valid_inputs(&sent),
                    "{event:?} over {rect:?} sends valid input: {sent:?}"
                );
            }
        }
        let release = events.get(2).map(|event| outgoing(event, point, true));
        assert!(
            matches!(
                release.as_deref(),
                Some([Input::Button { down: false, .. }])
            ),
            "a release is still sent, so the host does not keep the button down: {release:?}"
        );
    }

    #[test]
    fn a_control_window_driven_at_the_stream_rate_captures_on_every_frame() {
        // While a lease is held, a covered control window is run by the event
        // loop every STREAM_PERIOD (D290), apart as the loop schedules them.
        // The capture reads its clock after make_current, which can wait up
        // to a vertical blank for the output, so one frame's reading can be
        // a few ms later than the next's. That next frame was then not due,
        // by those few ms, and the controller got an image every 400 ms.
        let mut driven = Capture::default();
        let mut in_view = Capture::default();
        let start = Instant::now();
        // What make_current waited in each frame, in ms.
        let waits = [12_u64, 1, 15, 0, 9, 2, 16, 3];
        let captured = (0_u32..)
            .zip(waits)
            .filter(|(n, wait)| {
                driven.take_due(start + STREAM_PERIOD * *n + Duration::from_millis(*wait))
            })
            .count();
        assert_eq!(
            captured,
            waits.len(),
            "a frame driven at the stream's rate captures every time"
        );
        // In view, the window redraws at 30 Hz: still about five a second.
        let captured = (0_u64..60)
            .filter(|n| in_view.take_due(start + Duration::from_millis(33 * n)))
            .count();
        assert!(
            (9..=11).contains(&captured),
            "{captured} captures in two seconds of 30 Hz frames"
        );
    }

    #[test]
    fn a_fast_mouse_is_sent_as_its_latest_position_and_never_fills_the_queue() -> Result<()> {
        // A batch leaves every 150 ms with at most 32 events, so 213 a
        // second. A 500 or 1000 Hz mouse makes more pointer moves than
        // that, and the 512-event queue between the frame loop and the
        // worker filled within a second or two of steady movement: the
        // connection was then ended as "input could not reach the host".
        let (sender, inputs) = sync_channel(512);
        let at = |n: u16| {
            let x = f32::from(n) / 1000.0;
            Input::Move { x, y: x }
        };
        let press = Input::Button {
            x: 0.5,
            y: 0.5,
            button: 0,
            down: true,
            modifiers: Modifiers::default(),
        };
        for n in 0..400 {
            sender.try_send(at(n))?;
        }
        sender.try_send(press.clone())?;
        for n in 400..500 {
            sender.try_send(at(n))?;
        }
        let mut pending = None;
        let mut batch = Vec::new();
        next_batch(&mut pending, &inputs, false, &mut batch)?;
        assert_eq!(
            batch,
            vec![at(399), press, at(499)],
            "each run of moves is its last position, and the press keeps its place"
        );
        assert!(
            inputs.try_recv().is_err() && pending.is_none(),
            "nothing is left behind"
        );
        Ok(())
    }

    #[test]
    fn a_remote_ctrl_click_leaves_no_ctrl_held_at_the_host() {
        // Pointer moves carry no modifiers, so the Ctrl a click brought
        // used to stay in the host's egui until the next key (D405).
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        let click = |down| Input::Button {
            x: 0.5,
            y: 0.5,
            button: 0,
            down,
            modifiers: ctrl,
        };
        let ctx = egui::Context::default();
        let mut host = HostInput::default();
        let mut held_after = Vec::new();
        for wire in [
            vec![click(true)],
            vec![Input::Move { x: 0.6, y: 0.5 }],
            vec![click(false)],
            vec![Input::Move { x: 0.7, y: 0.5 }],
        ] {
            let mut events = Vec::new();
            host.translate(&wire, Vec2::new(800.0, 600.0), &mut events);
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(800.0, 600.0),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |_| {},
            );
            output.drop_without_applying_deltas();
            held_after.push(ctx.input(|input| input.modifiers.ctrl));
        }
        assert_eq!(
            held_after,
            [true, true, true, false],
            "Ctrl is held from the press through the drag and the release (a \
             Ctrl+click reads it there), and let go before the next input"
        );
    }

    #[test]
    fn reset_releases_keys_and_buttons_at_host_coordinates() {
        let mut host = HostInput::default();
        let mut out = Vec::new();
        host.translate(
            &[
                Input::Button {
                    x: 0.25,
                    y: 0.5,
                    button: 0,
                    down: true,
                    modifiers: Modifiers::default(),
                },
                Input::Key {
                    key: "A".into(),
                    down: true,
                    modifiers: Modifiers::default(),
                },
                Input::Reset {},
            ],
            Vec2::new(800.0, 600.0),
            &mut out,
        );
        assert!(out.iter().any(|event| matches!(event, Event::PointerButton { pos, pressed: false, .. } if *pos == Pos2::new(200.0, 300.0))), "button released at host coordinates");
        assert!(
            out.iter().any(|event| matches!(
                event,
                Event::Key {
                    key: egui::Key::A,
                    pressed: false,
                    ..
                }
            )),
            "key released"
        );
        assert!(
            host.keys.is_empty() && host.buttons.is_empty(),
            "nothing stuck"
        );
    }

    /// A window of noise, bottom-up RGBA as the readback gives it: the
    /// worst a noisy preview can be.
    fn noise(size: [u32; 2]) -> Vec<u8> {
        let mut state = 0x2545_f491_u32;
        (0..size[0] as usize * size[1] as usize * 4)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state.to_le_bytes()[0]
            })
            .collect()
    }

    #[test]
    fn a_capture_too_big_for_the_wire_is_sent_smaller_rather_than_ending_the_session() -> Result<()>
    {
        // A 2560x1600 window of noise is over 3 MiB at quality 90 (4K is
        // about 7 MiB); it used to end the session
        // ("capture exceeds JPEG limit", D406).
        let size = [2560, 1600];
        let mut ladder = Ladder::default();
        let encoded = encode(size, &mut noise(size), &mut ladder)?;
        assert!(encoded.jpeg.len() <= MAX_JPEG, "within the limit");
        assert!(ladder.step > 0, "on a lower step: {ladder:?}");
        let decoded = decode(
            encoded.size,
            &strobe_remote::client::encode_image(&encoded.jpeg),
        )?;
        assert_eq!(
            decoded.resolution(),
            [encoded.size[0] as usize, encoded.size[1] as usize],
            "the viewer reads the size that was sent"
        );
        // The next capture starts where this one fitted: one encode.
        let settled = ladder.step;
        let again = encode(size, &mut noise(size), &mut ladder)?;
        assert_eq!(again.size, encoded.size, "the same step");
        assert_eq!(ladder.step, settled, "and it stays there");

        // A quiet picture afterwards climbs back after a run of easy
        // captures, one step at a time (small, so the test stays quick).
        for _ in 0..CLIMB_AFTER {
            let _ = encode([64, 64], &mut vec![90_u8; 64 * 64 * 4], &mut ladder)?;
        }
        assert_eq!(ladder.step, settled - 1, "one step back up");
        Ok(())
    }

    #[test]
    fn one_changed_pixel_changes_the_fingerprint() {
        let mut pixels = vec![200_u8; 64 * 48 * 4 + 3];
        let before = fingerprint(&pixels);
        assert_eq!(
            fingerprint(&pixels),
            before,
            "the same picture, the same print"
        );
        for at in [0, 1234, pixels.len() - 1] {
            if let Some(byte) = pixels.get_mut(at) {
                *byte ^= 1;
            }
            assert_ne!(fingerprint(&pixels), before, "byte {at} changed");
            if let Some(byte) = pixels.get_mut(at) {
                *byte ^= 1;
            }
        }
    }

    #[test]
    fn an_unchanged_picture_is_not_compressed_again_and_is_resent_only_to_keep_alive() -> Result<()>
    {
        let desktop = Desktop::default();
        desktop.enable(true);
        anyhow::ensure!(desktop.acquire(1), "a lease to capture for");
        let (frames, receive) = sync_channel::<CaptureFrame>(1);
        let (give_back, returned) = sync_channel::<Vec<u8>>(2);
        let worker = std::thread::spawn(move || encoder(&receive, &give_back));
        let send = |pixels: Vec<u8>| -> Result<Vec<u8>> {
            frames.send(CaptureFrame {
                desktop: desktop.clone(),
                size: [32, 32],
                pixels,
                rows: ControlLayout::default(),
            })?;
            Ok(returned.recv_timeout(Duration::from_secs(10))?)
        };
        let revision = || desktop.frame().map(|(revision, _)| revision);
        let still = vec![90_u8; 32 * 32 * 4];
        send(still.clone())?;
        let first = revision();
        assert!(first.is_some(), "the first picture is sent");
        send(still.clone())?;
        assert_eq!(revision(), first, "the same picture again is not");
        let mut moved = still.clone();
        if let Some(byte) = moved.get_mut(100) {
            *byte = 10;
        }
        send(moved.clone())?;
        let second = revision();
        assert_ne!(second, first, "a change is sent");
        std::thread::sleep(RESEND_UNCHANGED + Duration::from_millis(50));
        send(moved)?;
        assert_ne!(
            revision(),
            second,
            "a still picture is sent again to keep alive"
        );
        drop(frames);
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("the encoder ended badly"))?;
        Ok(())
    }

    #[test]
    fn a_shrunk_capture_averages_its_blocks() {
        // Two by two pixels, top row black and white, bottom row white.
        let rgb = [0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255];
        let (small, size) = shrink(&rgb, [2, 2], 2);
        assert_eq!(size, [1, 1], "half on each edge");
        assert_eq!(small, [191, 191, 191], "the mean of the block");
        // An odd edge drops the column that does not fill a block.
        let (_, size) = shrink(&[0; 5 * 3 * 3], [5, 3], 2);
        assert_eq!(size, [2, 1], "floor of each edge");
    }

    #[test]
    fn jpeg_round_trip_flips_bottom_up_capture_and_checks_dimensions() -> Result<()> {
        let mut pixels = Vec::new();
        for y in 0..32 {
            for _ in 0..32 {
                pixels.extend_from_slice(if y < 16 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 0, 255, 255]
                });
            }
        }
        let bytes = encode([32, 32], &mut pixels, &mut Ladder::default())?.jpeg;
        let jpeg = strobe_remote::client::encode_image(&bytes);
        let decoded = decode([32, 32], &jpeg)?;
        assert!(
            decoded.pixels().first().is_some_and(|p| p.b() > 200)
                && decoded.pixels().get(31 * 32).is_some_and(|p| p.r() > 200),
            "top and bottom are flipped"
        );
        assert!(
            decode([64, 32], &jpeg).is_err(),
            "header dimensions checked before decode"
        );
        Ok(())
    }

    #[test]
    fn a_missed_release_on_a_row_does_not_hold_the_hosts_button() {
        // A press on a row drawn here, then frames stop (the host compiles a
        // scene) and the release is never seen. The next press, on the
        // picture, goes to the host, and so must its release, or the host
        // holds its button down and every move drags its sliders.
        let row = egui::Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(100.0, 20.0));
        let on_row = |pos: Pos2| row.contains(pos);
        let button = |x: f32, y: f32, pressed: bool| Event::PointerButton {
            pos: Pos2::new(x, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut local = false;
        assert!(
            stays_here(&mut local, &button(10.0, 10.0, true), on_row),
            "the row keeps its press"
        );
        // ... the release is lost while no frames arrive ...
        assert!(
            !stays_here(&mut local, &button(300.0, 200.0, true), on_row),
            "a press on the picture goes to the host"
        );
        assert!(
            !stays_here(
                &mut local,
                &Event::PointerMoved(Pos2::new(310.0, 200.0)),
                on_row
            ),
            "and so does the drag after it"
        );
        assert!(
            !stays_here(&mut local, &button(310.0, 200.0, false), on_row),
            "and its release, so the host lets go"
        );
    }

    /// The worker and viewer against a scripted host (`rig`): what the
    /// strobe-app review left for want of one (D725 to D729).
    mod rigged {
        use super::super::rig::FakeHost;
        use super::*;
        use strobe_remote::desktop::ControlRow;

        fn row() -> ControlRow {
            ControlRow {
                bank: 9,
                index: 0,
                rect: [0.1, 0.2, 0.5, 0.1],
                touch: false,
            }
        }

        fn view_of(controller: &Controller) -> std::sync::MutexGuard<'_, View> {
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        }

        /// One bank of one smooth slider, at `value`, as the host publishes it.
        fn smooth_bank(value: f32) -> Result<Vec<SyncedBank>> {
            let host = bank(&[
                r#"{ "NAME": "fade", "TYPE": "slider smooth", "MIN": 0, "MAX": 1, "DEFAULT": 0 }"#,
            ])?;
            Ok(vec![SyncedBank {
                id: 9,
                title: "Scene".into(),
                defs: Some(
                    host.defs()
                        .iter()
                        .map(strobe_scene::control::ControlDef::to_json)
                        .collect(),
                ),
                values: vec![[value; 3]],
            }])
        }

        #[test]
        fn the_viewer_redraws_while_its_rows_ease_and_stops_once_they_settle() -> Result<()> {
            let ctx = egui::Context::default();
            let size = Vec2::new(640.0, 480.0);
            let mut viewer = Controller::staged("192.168.1.20:47812", Staged::Live);
            {
                let mut view = view_of(&viewer);
                view.controls = Some((1, smooth_bank(0.0)?));
                view.layouts.push_back((
                    1,
                    ControlLayout {
                        screen: [640.0, 360.0],
                        rows: vec![row()],
                    },
                ));
            }
            look(&mut viewer, &ctx, size);
            assert!(!viewer.needs_redraw(), "drawn, and nothing moves");
            // The host's value jumps; the copy here eases to it.
            view_of(&viewer).controls = Some((2, smooth_bank(1.0)?));
            assert!(viewer.needs_redraw(), "a new publication");
            look(&mut viewer, &ctx, size);
            assert!(
                viewer.needs_redraw(),
                "the row is still easing to the host's value, so the viewer asks for its next \
                 frame (the app redraws an idle viewer only every 500 ms)"
            );
            let mut frames = 0;
            while viewer.needs_redraw() {
                anyhow::ensure!(frames < 200, "the row never settled");
                // A second between frames, so the slider gets there quickly.
                viewer.drawn = Instant::now().checked_sub(Duration::from_secs(1));
                look(&mut viewer, &ctx, size);
                frames += 1;
            }
            assert!(
                frames > 1,
                "it took more than one frame to settle: {frames}"
            );
            Ok(())
        }

        /// A viewer showing the controls `defs` (bank 9, all at zero) as
        /// `rows` over the host's picture, with a channel for the edits it
        /// makes and one for the input it sends, and where the first
        /// slider is on this computer's screen.
        fn viewer_with_rows(
            ctx: &egui::Context,
            drawn: bool,
            defs: &[&str],
            rows: Vec<ControlRow>,
        ) -> Result<(Controller, Receiver<ControlEdit>, Receiver<Input>, Pos2)> {
            ctx.enable_accesskit();
            let mut viewer = Controller::staged("192.168.1.20:47812", Staged::Live);
            {
                let host = bank(defs)?;
                let mut view = view_of(&viewer);
                view.controls = Some((
                    1,
                    vec![SyncedBank {
                        id: 9,
                        title: "Scene".into(),
                        defs: Some(
                            host.defs()
                                .iter()
                                .map(strobe_scene::control::ControlDef::to_json)
                                .collect(),
                        ),
                        values: vec![[0.0; 3]; defs.len()],
                    }],
                ));
                view.layouts.push_back((
                    1,
                    ControlLayout {
                        screen: [640.0, 360.0],
                        rows,
                    },
                ));
                if drawn {
                    // The host's UI as drawing data (D870), not a picture.
                    view.image = None;
                    view.paint.push_back((
                        1,
                        paint::Frame {
                            reset: true,
                            screen: [640.0, 360.0],
                            pixels_per_point: 1.0,
                            font_size: [64, 64],
                            shapes: Some(paint::Shapes::All(Vec::new())),
                            ..paint::Frame::default()
                        },
                    ));
                }
            }
            let (edits, received) = sync_channel(512);
            viewer.edits = Some(edits);
            let (inputs, sent) = sync_channel(512);
            viewer.sender = Some(inputs);
            rows_pass(&mut viewer, ctx, Vec::new());
            let tree = rows_pass(&mut viewer, ctx, Vec::new());
            let at = tree
                .as_ref()
                .and_then(|tree| {
                    tree.nodes
                        .iter()
                        .filter(|(_, node)| node.role() == egui::accesskit::Role::Slider)
                        .find_map(|(_, node)| node.bounds())
                })
                .map(|b| Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
                .ok_or_else(|| anyhow::anyhow!("the rows drew no slider"))?;
            Ok((viewer, received, sent, on_screen(at, drawn)))
        }

        const FADE: &str =
            r#"{ "NAME": "fade", "TYPE": "slider smooth", "MIN": 0, "MAX": 1, "DEFAULT": 0 }"#;
        const FLASH: &str = r#"{ "NAME": "flash", "TYPE": "bang" }"#;

        fn button_row() -> ControlRow {
            ControlRow {
                bank: 9,
                index: 1,
                rect: [0.1, 0.5, 0.5, 0.1],
                touch: false,
            }
        }

        /// Where `host` (a point in the host's own window) is on this
        /// computer's screen: the picture is drawn at the corner of the
        /// panel `rows_pass` makes, scaled to fit its width.
        fn on_screen(host: Pos2, drawn: bool) -> Pos2 {
            let scale = if drawn { 1.0 } else { 660.0 / 640.0 };
            Pos2::new(60.0 + host.x * scale, 40.0 + host.y * scale)
        }

        fn rows_pass(
            viewer: &mut Controller,
            ctx: &egui::Context,
            events: Vec<Event>,
        ) -> Option<egui::accesskit::TreeUpdate> {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(720.0, 440.0),
                    )),
                    focused: true,
                    events,
                    time: Some(ctx.input(|input| input.time) + 1.0 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                            left: 60,
                            top: 40,
                            right: 0,
                            bottom: 0,
                        }))
                        .show(ui, |ui| viewer.show(ui, &mut actions));
                },
            );
            let tree = output.platform_output.accesskit_update.take();
            output.drop_without_applying_deltas();
            tree
        }

        /// Press at `from`, move to `to`, release, a frame each.
        fn drag(viewer: &mut Controller, ctx: &egui::Context, from: Pos2, to: Pos2) {
            let button = |at: Pos2, pressed: bool| Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![Event::PointerMoved(from)],
                vec![button(from, true)],
                vec![Event::PointerMoved(Pos2::new((from.x + to.x) / 2.0, to.y))],
                vec![Event::PointerMoved(to)],
                vec![button(to, false)],
            ]
            .into_iter()
            .chain((0..90).map(|_| Vec::new()))
            {
                rows_pass(viewer, ctx, events);
            }
        }

        #[test]
        fn a_second_drag_on_a_row_moves_it_as_the_first_did() -> Result<()> {
            for drawn in [false, true] {
                for canvas_clicked in [false, true] {
                    let ctx = egui::Context::default();
                    let (mut viewer, edits, _sent, at) =
                        viewer_with_rows(&ctx, drawn, &[FADE], vec![row()])?;
                    if canvas_clicked {
                        let off_row = at + Vec2::new(0.0, 100.0);
                        drag(&mut viewer, &ctx, off_row, off_row);
                    }
                    let to = at + Vec2::new(40.0, 0.0);
                    drag(&mut viewer, &ctx, at, to);
                    let first: Vec<ControlEdit> = edits.try_iter().collect();
                    assert!(
                        !first.is_empty(),
                        "the first drag moved the row (drawn {drawn}, canvas clicked {canvas_clicked})"
                    );
                    // The host's answer comes late, with an older value.
                    std::thread::sleep(Duration::from_millis(700));
                    view_of(&viewer).controls = Some((2, smooth_bank(0.1)?));
                    rows_pass(&mut viewer, &ctx, Vec::new());
                    // Where the pointer rests, press again and drag back.
                    drag(&mut viewer, &ctx, to, at);
                    let second: Vec<ControlEdit> = edits.try_iter().collect();
                    assert!(
                        !second.is_empty(),
                        "the second drag moved the row too (drawn {drawn}, canvas clicked {canvas_clicked})"
                    );
                }
            }
            Ok(())
        }

        #[test]
        fn a_drag_after_a_click_on_a_button_row_moves_the_slider() -> Result<()> {
            for drawn in [false, true] {
                let ctx = egui::Context::default();
                let (mut viewer, edits, _sent, at) =
                    viewer_with_rows(&ctx, drawn, &[FADE, FLASH], vec![row(), button_row()])?;
                let button = on_screen(Pos2::new(224.0, 192.0), drawn);
                let off_row = at + Vec2::new(0.0, 200.0);
                drag(&mut viewer, &ctx, off_row, off_row);
                let to = at + Vec2::new(40.0, 0.0);
                drag(&mut viewer, &ctx, at, to);
                edits.try_iter().for_each(drop);
                drag(&mut viewer, &ctx, button, button);
                let pressed: Vec<ControlEdit> = edits.try_iter().collect();
                assert!(
                    pressed.iter().any(|edit| edit.index == 1),
                    "the button row took the click (drawn {drawn}): {pressed:?}"
                );
                drag(&mut viewer, &ctx, to, at);
                let moved: Vec<ControlEdit> = edits.try_iter().collect();
                assert!(
                    moved.iter().any(|edit| edit.index == 0),
                    "the slider moves on a drag after the button was clicked (drawn {drawn}): {moved:?}"
                );
            }
            Ok(())
        }

        /// L-19 experiment (b): a tap on the row, which opens the value
        /// bar's number entry a moment later, then a drag.
        #[test]
        fn a_drag_after_a_tap_on_the_row_and_a_wait_still_moves_it() -> Result<()> {
            for drawn in [false, true] {
                let ctx = egui::Context::default();
                let (mut viewer, edits, _sent, at) =
                    viewer_with_rows(&ctx, drawn, &[FADE], vec![row()])?;
                drag(&mut viewer, &ctx, at, at);
                edits.try_iter().for_each(drop);
                let to = at + Vec2::new(40.0, 0.0);
                drag(&mut viewer, &ctx, at, to);
                let moved: Vec<ControlEdit> = edits.try_iter().collect();
                assert!(
                    !moved.is_empty(),
                    "a drag after a tap and a wait moves the row (drawn {drawn})"
                );
            }
            Ok(())
        }

        /// L-19 experiment (a): the host's layout and controls are replaced
        /// between the two drags, and the picture's revision moves on.
        #[test]
        fn a_drag_after_the_rows_and_controls_are_replaced_still_moves_it() -> Result<()> {
            for drawn in [false, true] {
                let ctx = egui::Context::default();
                let (mut viewer, edits, _sent, at) =
                    viewer_with_rows(&ctx, drawn, &[FADE], vec![row()])?;
                let to = at + Vec2::new(40.0, 0.0);
                drag(&mut viewer, &ctx, at, to);
                edits.try_iter().for_each(drop);
                {
                    let mut view = view_of(&viewer);
                    view.controls = Some((2, smooth_bank(0.4)?));
                    view.layouts.push_back((
                        2,
                        ControlLayout {
                            screen: [640.0, 360.0],
                            rows: vec![row()],
                        },
                    ));
                }
                rows_pass(&mut viewer, &ctx, Vec::new());
                drag(&mut viewer, &ctx, to, at);
                let moved: Vec<ControlEdit> = edits.try_iter().collect();
                assert!(
                    !moved.is_empty(),
                    "the second drag moves the row after a replacement (drawn {drawn})"
                );
            }
            Ok(())
        }

        /// L-19 experiment (c): a slow pass holds the whole press, move and
        /// release at once. egui reads that as a click, not a drag, so the
        /// row does not move; what matters is that the next drag does.
        #[test]
        fn a_press_move_and_release_in_one_pass_does_not_stick_the_row() -> Result<()> {
            for drawn in [false, true] {
                let ctx = egui::Context::default();
                let (mut viewer, edits, _sent, at) =
                    viewer_with_rows(&ctx, drawn, &[FADE], vec![row()])?;
                let button = |pos: Pos2, pressed: bool| Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                let to = at + Vec2::new(40.0, 0.0);
                rows_pass(&mut viewer, &ctx, vec![Event::PointerMoved(at)]);
                rows_pass(
                    &mut viewer,
                    &ctx,
                    vec![button(at, true), Event::PointerMoved(to), button(to, false)],
                );
                for _ in 0..90 {
                    rows_pass(&mut viewer, &ctx, Vec::new());
                }
                edits.try_iter().for_each(drop);
                // From the left of where the number entry opens, which
                // would take a press on its field.
                drag(&mut viewer, &ctx, at, to);
                let moved: Vec<ControlEdit> = edits.try_iter().collect();
                assert!(
                    !moved.is_empty(),
                    "the drag after a one-pass gesture moves the row (drawn {drawn})"
                );
            }
            Ok(())
        }

        /// L-19 (d): keys typed after a press on a row reach the host. This
        /// passes without any change; the keyboard loss the review traced was
        /// not reproduced, so nothing was changed for it.
        #[test]
        fn a_key_after_a_press_on_a_row_reaches_the_host() -> Result<()> {
            for drawn in [false, true] {
                let ctx = egui::Context::default();
                let (mut viewer, edits, sent, at) =
                    viewer_with_rows(&ctx, drawn, &[FADE], vec![row()])?;
                let off_row = at + Vec2::new(0.0, 100.0);
                drag(&mut viewer, &ctx, off_row, off_row);
                drag(&mut viewer, &ctx, at, at + Vec2::new(40.0, 0.0));
                edits.try_iter().for_each(drop);
                sent.try_iter().for_each(drop);
                rows_pass(
                    &mut viewer,
                    &ctx,
                    vec![Event::Key {
                        key: egui::Key::A,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                let keys: Vec<Input> = sent.try_iter().collect();
                assert!(
                    keys.iter().any(|input| matches!(input, Input::Key { .. })),
                    "the key reaches the host (drawn {drawn}): {keys:?}"
                );
            }
            Ok(())
        }

        #[test]
        fn a_layout_of_a_hundred_thousand_rows_is_dropped_and_clipboard_needs_a_copy() -> Result<()>
        {
            let rows = vec![
                ControlRow {
                    bank: 9,
                    index: 0,
                    rect: [f32::NAN; 4],
                    touch: false,
                };
                100_000
            ];
            let layout = ControlLayout {
                screen: [640.0, 360.0],
                rows,
            };
            assert!(!layout.valid(), "the layout is refused on receipt");
            let moves = [Input::Move { x: 0.5, y: 0.5 }];
            assert!(!opens_clipboard(&moves), "moves alone open no clipboard");
            assert!(opens_clipboard(&[Input::Copy {}]), "copy does");
            let chord = Input::Key {
                key: "C".into(),
                down: true,
                modifiers: strobe_remote::desktop::Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            };
            assert!(opens_clipboard(&[chord]), "a command chord does");
            let bank = |controls: usize| SyncedBank {
                id: 1,
                title: String::new(),
                defs: None,
                values: vec![[0.0; 3]; controls],
            };
            assert!(banks_sized(&[bank(10)]), "a normal bank");
            assert!(!banks_sized(&[bank(100_000)]), "too many controls");
            assert!(
                !banks_sized(&(0..1000).map(|_| bank(1)).collect::<Vec<_>>()),
                "too many banks"
            );
            Ok(())
        }

        #[test]
        fn a_frame_of_pointer_moves_queues_one_and_a_full_queue_does_not_end_the_session()
        -> Result<()> {
            let ctx = egui::Context::default();
            let size = Vec2::new(640.0, 480.0);
            let screen = Some(egui::Rect::from_min_size(Pos2::ZERO, size));
            let mut viewer = Controller::staged("192.168.1.20:47812", Staged::Live);
            let (sender, inputs) = sync_channel(512);
            let filler = sender.clone();
            viewer.sender = Some(sender);
            look(&mut viewer, &ctx, size);
            let frame = |viewer: &mut Controller, events: Vec<Event>| {
                let mut actions = Vec::new();
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: screen,
                        focused: true,
                        events,
                        ..Default::default()
                    },
                    |ui| viewer.show(ui, &mut actions),
                );
                output.drop_without_applying_deltas();
            };
            // A 1000 Hz mouse while the window is slow to draw: 600 moves
            // reach one frame.
            let moves = (0..600_u16)
                .map(|n| Event::PointerMoved(Pos2::new(200.0 + f32::from(n) * 0.1, 250.0)))
                .collect();
            frame(&mut viewer, moves);
            assert_eq!(
                stage_of(&viewer),
                Stage::Live,
                "the session goes on: {}",
                viewer.note()
            );
            let queued: Vec<Input> = inputs.try_iter().collect();
            assert!(
                queued.len() == 1 && matches!(queued.first(), Some(Input::Move { .. })),
                "one frame's moves are one move: {} queued",
                queued.len()
            );
            // The worker is held up and the queue is full: a move is let go,
            // not taken for a host that cannot be reached.
            while filler.try_send(Input::Reset {}).is_ok() {}
            frame(
                &mut viewer,
                vec![Event::PointerMoved(Pos2::new(220.0, 260.0))],
            );
            assert_eq!(
                stage_of(&viewer),
                Stage::Live,
                "a dropped move ends nothing: {}",
                viewer.note()
            );
            Ok(())
        }

        #[test]
        fn a_trusted_reconnect_starts_with_no_rows_or_controls_from_the_last_session() -> Result<()>
        {
            let scratch = Scratch::new("rig-layouts")?;
            let file = scratch.0.join("venue.trust");
            venue_trust::create_file(&file)?;
            let host = FakeHost::bind()?;
            let mut controller = trusted_controller(&file, host.address());
            controller.connect();
            let mut peer = host.accept()?;
            peer.trust()?;
            peer.send(&ServerMessage::DesktopControls {
                revision: 1,
                banks: smooth_bank(0.5)?,
            })?;
            peer.send(&ServerMessage::DesktopLayout {
                revision: 3,
                screen: [640.0, 360.0],
                rows: vec![row()],
            })?;
            peer.frame_at(3, &a_frame()?)?;
            within(PATIENCE, || {
                let view = view_of(&controller);
                view.ready && view.layouts.len() == 1 && view.controls.is_some()
            })?;
            // The host restarts: its revisions start again, and the next
            // frame 3 is a different picture with different rows, or none.
            drop(peer);
            let mut peer = host.accept()?;
            peer.trust()?;
            {
                let view = view_of(&controller);
                assert_eq!(view.stage, Stage::Live, "the new session is under way");
                assert!(
                    view.layouts.is_empty(),
                    "no rows from the last session, which a new frame of the same revision \
                     would be drawn under: {:?}",
                    view.layouts
                );
                assert!(view.controls.is_none(), "nor its controls");
            }
            controller.disconnect();
            Ok(())
        }

        #[test]
        fn an_unrelated_invalid_request_before_any_controls_is_an_error_not_their_absence()
        -> Result<()> {
            let host = FakeHost::bind()?;
            let mut controller = Controller::default();
            controller.address = host.address().to_string();
            controller.code = "123456".into();
            controller.connect();
            let mut peer = host.accept()?;
            peer.pair_by_code()?;
            // A host that knows both requests answers them with nothing and
            // has no controls to publish yet. The controller then sends
            // input, which this host refuses.
            controller.send(Input::Reset {});
            peer.wait_for(|message| matches!(message, ClientMessage::DesktopInput { .. }))?;
            peer.send(&ServerMessage::Error {
                code: ErrorCode::InvalidRequest,
                message: "not now: this connection is past that step".into(),
            })?;
            within(PATIENCE, || {
                stage_of(&controller) == Stage::Ended(End::Lost)
            })?;
            assert!(
                controller.note().contains("past that step"),
                "the host's words: {}",
                controller.note()
            );
            controller.disconnect();
            Ok(())
        }

        #[test]
        fn a_host_from_before_the_controls_and_the_perf_feed_still_streams() -> Result<()> {
            let host = FakeHost::bind()?;
            let mut controller = Controller::default();
            controller.address = host.address().to_string();
            controller.code = "123456".into();
            controller.connect();
            let mut peer = host.accept()?;
            peer.pair_by_code()?;
            // Before D513 and D567: neither request is understood, and each
            // is answered so, in order.
            for _ in 0..2 {
                peer.send(&ServerMessage::Error {
                    code: ErrorCode::InvalidRequest,
                    message: strobe_remote::NOT_UNDERSTOOD.into(),
                })?;
            }
            peer.frame_at(1, &a_frame()?)?;
            within(PATIENCE, || view_of(&controller).ready)?;
            controller.send(Input::Reset {});
            peer.wait_for(|message| matches!(message, ClientMessage::DesktopInput { .. }))?;
            assert_eq!(stage_of(&controller), Stage::Live, "{}", controller.note());
            controller.disconnect();
            Ok(())
        }

        #[test]
        fn a_host_from_before_the_perf_feed_still_sends_its_controls() -> Result<()> {
            let host = FakeHost::bind()?;
            let mut controller = Controller::default();
            controller.address = host.address().to_string();
            controller.code = "123456".into();
            controller.connect();
            let mut peer = host.accept()?;
            peer.pair_by_code()?;
            peer.send(&ServerMessage::Error {
                code: ErrorCode::InvalidRequest,
                message: strobe_remote::NOT_UNDERSTOOD.into(),
            })?;
            peer.send(&ServerMessage::DesktopControls {
                revision: 1,
                banks: smooth_bank(0.5)?,
            })?;
            peer.frame_at(1, &a_frame()?)?;
            within(PATIENCE, || {
                let view = view_of(&controller);
                view.ready && view.controls.is_some()
            })?;
            assert_eq!(stage_of(&controller), Stage::Live, "{}", controller.note());
            assert!(
                peer.seen()
                    .iter()
                    .any(|message| matches!(message, ClientMessage::PerfOpen {})),
                "it asked for the feed, and goes on without it"
            );
            controller.disconnect();
            Ok(())
        }

        #[test]
        fn a_new_lease_gets_the_picture_and_its_rows_at_once() -> Result<()> {
            let desktop = Desktop::default();
            desktop.enable(true);
            anyhow::ensure!(desktop.acquire(1), "a lease to capture for");
            let (frames, receive) = sync_channel::<CaptureFrame>(1);
            let (give_back, returned) = sync_channel::<Vec<u8>>(2);
            let worker = std::thread::spawn(move || encoder(&receive, &give_back));
            let rows = ControlLayout {
                screen: [32.0, 32.0],
                rows: vec![row()],
            };
            let send = |pixels: Vec<u8>| -> Result<Vec<u8>> {
                frames.send(CaptureFrame {
                    desktop: desktop.clone(),
                    size: [32, 32],
                    pixels,
                    rows: rows.clone(),
                })?;
                Ok(returned.recv_timeout(Duration::from_secs(10))?)
            };
            let still = vec![90_u8; 32 * 32 * 4];
            send(still.clone())?;
            anyhow::ensure!(desktop.frame().is_some(), "the first lease's picture");
            // That controller leaves and another takes the lease within the
            // second; the window has not changed.
            desktop.release(1);
            anyhow::ensure!(desktop.acquire(2), "the next lease");
            send(still.clone())?;
            assert!(
                desktop.frame().is_some(),
                "the new lease has the picture from the next capture, not a second later"
            );
            assert!(desktop.layout().is_none(), "no rows: it has not asked");
            anyhow::ensure!(desktop.want_controls(2), "it asks for the controls");
            send(still)?;
            assert!(
                desktop.layout().is_some(),
                "and has the picture's rows from the next capture"
            );
            drop(frames);
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("the encoder ended badly"))?;
            Ok(())
        }

        /// A small real JPEG of one shade.
        fn a_jpeg(width: u32, height: u32, shade: u8) -> Result<Vec<u8>> {
            let rgb = vec![shade; (width * height * 3) as usize];
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 70).encode(
                &rgb,
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )?;
            Ok(out)
        }

        /// A binary preview message as the host sends it.
        fn a_preview(revision: u64, jpeg: &[u8]) -> Result<Vec<u8>> {
            let mut bytes = Vec::new();
            anyhow::ensure!(
                strobe_remote::desktop::write_preview(&mut bytes, revision, jpeg),
                "a valid preview message"
            );
            Ok(bytes)
        }

        #[test]
        fn the_hosts_scene_preview_is_decoded_kept_and_switched_off_by_the_viewer() -> Result<()> {
            let host = FakeHost::bind()?;
            let mut controller = Controller::default();
            controller.address = host.address().to_string();
            controller.code = "123456".into();
            controller.connect();
            let mut peer = host.accept()?;
            peer.pair_by_code()?;
            peer.send_binary(&a_preview(1, &a_jpeg(32, 18, 120)?)?)?;
            within(PATIENCE, || view_of(&controller).preview.is_some())?;
            {
                let view = view_of(&controller);
                let Some(picture) = view.preview.as_ref() else {
                    anyhow::bail!("a picture was decoded");
                };
                assert_eq!(
                    picture.image.resolution(),
                    [32, 18],
                    "decoded off the viewer's thread"
                );
            }
            // A picture that is a JPEG in name only is dropped; the session
            // goes on and the next real one is taken.
            let mut broken = vec![0xFF, 0xD8];
            broken.extend_from_slice(&[7; 40]);
            peer.send_binary(&a_preview(2, &broken)?)?;
            peer.send_binary(&a_preview(3, &a_jpeg(16, 16, 40)?)?)?;
            within(PATIENCE, || {
                view_of(&controller)
                    .preview
                    .as_ref()
                    .is_some_and(|picture| picture.revision == 3)
            })?;
            assert_eq!(stage_of(&controller), Stage::Live, "{}", controller.note());
            // The host answered every first request: the switch is offered,
            // and turning it off is told to the host and clears the picture.
            controller.send(Input::Reset {});
            peer.wait_for(|message| matches!(message, ClientMessage::DesktopInput { .. }))?;
            within(PATIENCE, || view_of(&controller).preview_supported)?;
            controller.preview_on.store(false, Ordering::Relaxed);
            peer.wait_for(|message| {
                matches!(message, ClientMessage::DesktopPreview { on: false })
            })?;
            within(PATIENCE, || view_of(&controller).preview.is_none())?;
            controller.preview_on.store(true, Ordering::Relaxed);
            peer.wait_for(|message| matches!(message, ClientMessage::DesktopPreview { on: true }))?;
            // The preview was the first of the requests (D728): a host that
            // does not know it refuses it before any other.
            let asked: Vec<&ClientMessage> = peer
                .seen()
                .iter()
                .filter(|message| {
                    matches!(
                        message,
                        ClientMessage::DesktopPreview { .. }
                            | ClientMessage::DesktopPaintOpen {}
                            | ClientMessage::PerfOpen {}
                    )
                })
                .collect();
            assert_eq!(
                asked.first(),
                Some(&&ClientMessage::DesktopPreview { on: true }),
                "the preview request goes first, on by default: {asked:?}"
            );
            controller.disconnect();
            Ok(())
        }

        #[test]
        fn a_host_from_before_the_preview_is_not_asked_again_and_the_session_goes_on() -> Result<()>
        {
            let host = FakeHost::bind()?;
            let mut controller = Controller::default();
            controller.address = host.address().to_string();
            controller.code = "123456".into();
            controller.connect();
            let mut peer = host.accept()?;
            peer.pair_by_code()?;
            // The first refusal is the preview's, since it was asked first.
            peer.send(&ServerMessage::Error {
                code: ErrorCode::InvalidRequest,
                message: strobe_remote::NOT_UNDERSTOOD.into(),
            })?;
            peer.frame_at(1, &a_frame()?)?;
            within(PATIENCE, || view_of(&controller).ready)?;
            controller.send(Input::Reset {});
            peer.wait_for(|message| matches!(message, ClientMessage::DesktopInput { .. }))?;
            controller.preview_on.store(false, Ordering::Relaxed);
            controller.send(Input::Reset {});
            peer.wait_for(|message| matches!(message, ClientMessage::DesktopInput { .. }))?;
            assert_eq!(stage_of(&controller), Stage::Live, "{}", controller.note());
            assert!(
                !view_of(&controller).preview_supported,
                "no switch is offered for a host that cannot send a picture"
            );
            let previews = peer
                .seen()
                .iter()
                .filter(|message| matches!(message, ClientMessage::DesktopPreview { .. }))
                .count();
            assert_eq!(
                previews, 1,
                "asked once, and not again when the switch moved"
            );
            assert!(
                peer.seen()
                    .iter()
                    .any(|message| matches!(message, ClientMessage::DesktopPaintOpen {})),
                "the drawing was still asked for, and its answer is not the preview's"
            );
            controller.disconnect();
            Ok(())
        }

        /// The controller's worker over loopback with the host sending only
        /// its one-a-second keepalive: how often does the worker wake?
        /// A measurement for docs/BENCHMARKS.md (L-22); set `STROBE_IDLE_SECS`.
        #[test]
        #[ignore = "a measurement: STROBE_IDLE_SECS seconds (120 by default)"]
        fn an_idle_drawn_controller_sleeps_between_the_hosts_keepalives() -> Result<()> {
            let seconds: u64 = std::env::var("STROBE_IDLE_SECS")
                .ok()
                .and_then(|text| text.parse().ok())
                .unwrap_or(120);
            let host = FakeHost::bind()?;
            let mut controller = Controller::default();
            controller.address = host.address().to_string();
            controller.code = "123456".into();
            controller.connect();
            let mut peer = host.accept()?;
            peer.pair_by_code()?;
            let keepalive = |revision: u64| -> Result<Vec<u8>> {
                let body = paint::encode(&paint::Frame::default()).map_err(anyhow::Error::msg)?;
                let mut message = strobe_remote::desktop::PAINT_MAGIC.to_vec();
                message.extend_from_slice(&revision.to_le_bytes());
                message.extend_from_slice(&body);
                Ok(message)
            };
            peer.send_binary(&keepalive(1)?)?;
            within(PATIENCE, || controller.wake.waits() > 0)?;
            // Let the worker settle into its drawn wait.
            std::thread::sleep(Duration::from_secs(2));
            let before = controller.wake.waits();
            let until = Instant::now() + Duration::from_secs(seconds);
            let mut revision = 1;
            while Instant::now() < until {
                revision += 1;
                peer.send_binary(&keepalive(revision)?)?;
                std::thread::sleep(Duration::from_secs(1));
            }
            let woke = controller.wake.waits() - before;
            println!(
                "idle measurement: the controller's worker woke {woke} times in {seconds} s, {:.2} a second",
                woke as f64 / seconds as f64
            );
            controller.disconnect();
            Ok(())
        }

        #[test]
        fn a_preview_message_with_a_bad_magic_or_length_ends_the_session_as_any_unknown_binary_does()
        -> Result<()> {
            let host = FakeHost::bind()?;
            let mut controller = Controller::default();
            controller.address = host.address().to_string();
            controller.code = "123456".into();
            controller.connect();
            let mut peer = host.accept()?;
            peer.pair_by_code()?;
            let mut short = a_preview(1, &a_jpeg(8, 8, 9)?)?;
            short.truncate(10);
            peer.send_binary(&short)?;
            within(PATIENCE, || view_of(&controller).stage != Stage::Live)?;
            assert_ne!(
                stage_of(&controller),
                Stage::Live,
                "a message that is not a preview ends the session: {}",
                controller.note()
            );
            controller.disconnect();
            Ok(())
        }
    }

    /// The meshes the viewer drew, in drawing order.
    fn meshes_drawn(shown: &egui::FullOutput) -> Vec<Arc<egui::Mesh>> {
        shown
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) => Some(Arc::clone(mesh)),
                egui::Shape::Noop
                | egui::Shape::Vec(_)
                | egui::Shape::Circle(_)
                | egui::Shape::Ellipse(_)
                | egui::Shape::LineSegment { .. }
                | egui::Shape::Path(_)
                | egui::Shape::Rect(_)
                | egui::Shape::Text(_)
                | egui::Shape::QuadraticBezier(_)
                | egui::Shape::CubicBezier(_)
                | egui::Shape::Band(_)
                | egui::Shape::Clear(_)
                | egui::Shape::Callback(_) => None,
            })
            .collect()
    }

    /// Whether a mesh has a vertex of `colour`.
    fn has_colour(mesh: &egui::Mesh, colour: egui::Color32) -> bool {
        mesh.vertices.iter().any(|vertex| vertex.color == colour)
    }

    #[test]
    fn the_preview_keeps_its_place_in_the_hosts_drawing_order_so_badges_stay_over_it() -> Result<()>
    {
        let scratch = Scratch::new("preview-place")?;
        let file = scratch.0.join("venue.trust");
        let secret = venue_trust::create_file(&file)?;
        let (server, app) = trusted_host(&secret, 0)?;
        let mut controller = trusted_controller(&file, server.addr());
        controller.connect();
        within(PATIENCE, || app.desktop.preview_wanted())?;
        // The host's UI: its preview (a user texture), then a badge drawn
        // over it, as the LIVE badges and the Show output chip are.
        let host = egui::Context::default();
        let mut streamer = paint::Streamer::default();
        let slot_texture = egui::TextureId::User(5);
        streamer.set_preview(Some(slot_texture));
        let badge = egui::Color32::from_rgb(250, 20, 30);
        // Two passes: the first, laid out for this computer's own GPU, waits
        // for an atlas a controller can take (D871).
        for _ in 0..2 {
            let mut output = host.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(800.0, 600.0),
                    )),
                    ..egui::RawInput::default()
                },
                |ui| {
                    ui.heading("Strobe at the host");
                    let place =
                        egui::Rect::from_min_size(Pos2::new(200.0, 150.0), Vec2::new(400.0, 300.0));
                    ui.painter().image(
                        slot_texture,
                        place,
                        egui::Rect::from_min_max(Pos2::new(0.0, 1.0), Pos2::new(1.0, 0.0)),
                        egui::Color32::WHITE,
                    );
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(Pos2::new(210.0, 160.0), Vec2::new(60.0, 20.0)),
                        0.0,
                        badge,
                    );
                },
            );
            streamer.offer(
                &host,
                (
                    &output.shapes,
                    &output.textures_delta,
                    output.pixels_per_point,
                ),
                Some(&app.desktop),
                ControlLayout::default(),
            );
            output.textures_delta.clear();
        }
        let jpeg = {
            let rgb = vec![90_u8; 64 * 36 * 3];
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 70).encode(
                &rgb,
                64,
                36,
                image::ExtendedColorType::Rgb8,
            )?;
            out
        };
        anyhow::ensure!(app.desktop.publish_preview(&jpeg), "the host publishes it");
        within(PATIENCE, || {
            let view = controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            view.preview.is_some() && !view.paint.is_empty()
        })?;
        let viewer = egui::Context::default();
        let show = |controller: &mut Controller, size: Vec2| {
            let mut shown = viewer.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
                    ..egui::RawInput::default()
                },
                |ui| {
                    let mut actions = Vec::new();
                    controller.show(ui, &mut actions);
                },
            );
            shown.textures_delta.clear();
            shown
        };
        // Frames arrive as the host's worker makes them: show until the
        // drawing has its slot.
        let until = Instant::now() + PATIENCE;
        let mut shown = show(&mut controller, Vec2::new(1000.0, 700.0));
        while Instant::now() < until
            && !controller
                .shown_preview
                .texture
                .as_ref()
                .is_some_and(|texture| {
                    meshes_drawn(&shown)
                        .iter()
                        .any(|mesh| mesh.texture_id == texture.id())
                })
        {
            std::thread::sleep(Duration::from_millis(10));
            shown = show(&mut controller, Vec2::new(1000.0, 700.0));
        }
        let Some(texture) = controller.shown_preview.texture.as_ref().map(|t| t.id()) else {
            anyhow::bail!("the preview was uploaded into its texture");
        };
        let meshes = meshes_drawn(&shown);
        let Some(slot) = meshes.iter().position(|mesh| mesh.texture_id == texture) else {
            anyhow::bail!("the preview was drawn in its slot");
        };
        let Some(badge_at) = meshes.iter().position(|mesh| has_colour(mesh, badge)) else {
            anyhow::bail!("the badge was drawn");
        };
        assert!(
            badge_at > slot,
            "what the host drew over its preview is over it here: preview {slot}, badge {badge_at}"
        );
        let size = meshes[slot].calc_bounds().size();
        assert!(
            (size - Vec2::new(400.0, 300.0)).length() < 2.0,
            "the host's own rectangle, 1:1: {size:?}"
        );
        // A viewer window half the host's: the drawing is fitted, and the
        // preview with it.
        let shown = show(&mut controller, Vec2::new(400.0, 300.0));
        let meshes = meshes_drawn(&shown);
        let Some(small) = meshes.iter().find(|mesh| mesh.texture_id == texture) else {
            anyhow::bail!("the preview was drawn in the smaller window");
        };
        assert!(
            (small.calc_bounds().size() - Vec2::new(200.0, 150.0)).length() < 2.0,
            "scaled with the drawing: {:?}",
            small.calc_bounds()
        );
        // Quiet for over two seconds: dimmed, and the app is told to redraw.
        let long_ago = Instant::now().checked_sub(Duration::from_secs(3));
        controller.shown_preview.heard = long_ago;
        if let (Some(picture), Some(at)) = (
            controller
                .view
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .preview
                .as_mut(),
            long_ago,
        ) {
            picture.at = at;
        }
        assert!(
            controller.needs_redraw(),
            "going quiet is something to draw"
        );
        let shown = show(&mut controller, Vec2::new(1000.0, 700.0));
        assert!(controller.shown_preview.dim, "a stalled stream is dimmed");
        let meshes = meshes_drawn(&shown);
        assert!(
            meshes
                .iter()
                .any(|mesh| mesh.texture_id == texture
                    && has_colour(mesh, egui::Color32::from_gray(80))),
            "the preview is drawn darker, in its place"
        );
        // Turned off here: the slot is a dark rectangle, and the badge is
        // still over it.
        controller.preview_on.store(false, Ordering::Relaxed);
        let shown = show(&mut controller, Vec2::new(1000.0, 700.0));
        let meshes = meshes_drawn(&shown);
        assert!(
            meshes.iter().all(|mesh| mesh.texture_id != texture),
            "off means the picture is not drawn"
        );
        // Untextured shapes share one mesh, in drawing order: where the first
        // vertex of a colour sits, mesh and vertex, says what is over what.
        let first = |colour: egui::Color32| {
            meshes.iter().enumerate().find_map(|(at, mesh)| {
                mesh.vertices
                    .iter()
                    .position(|vertex| vertex.color == colour)
                    .map(|vertex| (at, vertex))
            })
        };
        let (Some(dark), Some(over)) = (first(egui::Color32::from_gray(16)), first(badge)) else {
            anyhow::bail!("the slot is a dark rectangle, with the badge drawn");
        };
        assert!(
            over > dark,
            "the badge is over the dark slot: {dark:?} {over:?}"
        );
        controller.disconnect();
        server.stop();
        Ok(())
    }

    #[test]
    fn an_input_methods_composition_and_result_reach_the_hosts_text_field() -> Result<()> {
        // L-22: a controller typing Japanese sends its composition as it
        // forms and the finished text after; the host's field shows the
        // first, marked, and ends with the second.
        let ctx = egui::Context::default();
        let mut host = HostInput::default();
        let mut text = String::new();
        let mut pass = |wire: Vec<Input>, text: &mut String| {
            let mut events = Vec::new();
            host.translate(&wire, Vec2::new(800.0, 600.0), &mut events);
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(800.0, 600.0),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.text_edit_singleline(text).request_focus();
                },
            );
            output.drop_without_applying_deltas();
        };
        pass(Vec::new(), &mut text);
        pass(Vec::new(), &mut text);
        pass(
            vec![Input::Preedit {
                text: "にほん".to_string(),
            }],
            &mut text,
        );
        assert_eq!(text, "にほん", "the composition shows in the field");
        pass(
            vec![Input::Preedit {
                text: "にほんご".to_string(),
            }],
            &mut text,
        );
        assert_eq!(text, "にほんご", "and is replaced as it grows");
        pass(
            vec![Input::Commit {
                text: "日本語".to_string(),
            }],
            &mut text,
        );
        assert_eq!(text, "日本語", "the committed text replaces it");
        Ok(())
    }

    #[test]
    fn the_controllers_input_method_events_go_to_the_host_and_a_caret_maps_into_the_picture() {
        let rect = egui::Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(400.0, 300.0));
        let sent = outgoing(
            &Event::Ime(egui::ImeEvent::Preedit {
                text: "か".to_string(),
                active_range_chars: None,
            }),
            rect,
            true,
        );
        assert_eq!(
            sent,
            vec![Input::Preedit {
                text: "か".to_string()
            }],
            "a composition goes as it is"
        );
        let sent = outgoing(
            &Event::Ime(egui::ImeEvent::Commit("漢".to_string())),
            rect,
            true,
        );
        assert_eq!(
            sent,
            vec![Input::Commit {
                text: "漢".to_string()
            }],
            "so does its result"
        );
        assert!(
            outgoing(
                &Event::Ime(egui::ImeEvent::Commit("漢".to_string())),
                rect,
                false
            )
            .is_empty(),
            "nothing goes while the picture is not focused"
        );
        // The host's window is 800 x 600 points, drawn at half size.
        let output = ime_output(rect, [800.0, 600.0], [80.0, 40.0, 82.0, 60.0]);
        assert_eq!(
            output.cursor_rect,
            egui::Rect::from_min_max(Pos2::new(140.0, 70.0), Pos2::new(141.0, 80.0)),
            "the caret is where the picture shows it"
        );
    }
}
