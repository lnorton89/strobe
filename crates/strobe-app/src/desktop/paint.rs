// ============================================================================
// Module:       strobe_app::desktop::paint
// Description:  The host's UI as drawing data (D870): egui's shapes, text
//               layouts and texture changes, encoded on a worker at the host
//               and drawn natively by the controller.
//
// Dependencies: egui (epaint, serde), postcard, flate2; strobe-remote
//               (desktop bridge); std::sync, std::thread
// ============================================================================

//! The desktop remote's picture, as data.
//!
//! Until D870 a controlled host read its control window back, compressed
//! it to JPEG at most five times a second, and sent it as base64 inside
//! JSON; the controller decoded it and showed it as one texture. That was
//! up to 200 ms behind before the network, blurred at any other size, and
//! cost the host a readback and an encode per frame.
//!
//! Now the host sends what its UI pass drew: each frame's shapes
//! ([`Piece`]), the text layouts they use (egui's own [`Galley`]s, sent
//! once each and then named by a number), and the texture changes (the
//! font atlas and the scene thumbnails), sent only when a shape first
//! needs them. A frame that draws what the last one drew is not sent at
//! all; a small one keeps the stream alive each second. The controller
//! tessellates what it receives itself and draws it at its own size, with
//! nothing between the host's pass and the controller's screen but the
//! socket.
//!
//! Frames build on the ones before them (a text layout or a texture sent
//! once is named afterwards), so none may be dropped alone. When one
//! cannot be delivered, the bridge moves its generation and the host
//! starts again with a whole frame ([`Frame::reset`]).

use egui::emath::TSTransform;
use egui::epaint::{
    self, CircleShape, ClippedShape, Color32, ColorImage, CornerRadius, Galley, ImageData,
    ImageDelta, Mesh, PathShape, PathStroke, Pos2, Rect, RectShape, Shape, Stroke, StrokeKind,
    TextShape, TextureId, Vertex,
};
use egui::{TextureOptions, TexturesDelta};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read as _, Write as _};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};
use strobe_remote::desktop::{ControlLayout, Desktop, MAX_PAINT};

/// The egui texture that holds the font atlas: `TextureId::Managed(0)`.
const FONT: u64 = 0;

/// The most bytes a frame may inflate to: far above a real one (a whole
/// frame with the font atlas is a few megabytes), and a bound on what a
/// host could make this computer allocate.
const MAX_INFLATED: u64 = 96 * 1024 * 1024;

/// The widest texture edge accepted, the font atlas's included: what a
/// 2012 laptop's GPU loads. The host keeps its own textures to it while it
/// streams (`UiHost::set_remote_painting`).
pub(crate) const MAX_TEXTURE_EDGE: usize = 8192;

/// How many shapes one frame may hold.
const MAX_SHAPES: usize = 200_000;

/// The most points one path, and the most indices or vertices one mesh,
/// may carry (L-21): each shape draws something, so a host cannot make the
/// controller walk a message's whole size in one.
const MAX_PIECE_POINTS: usize = 16_384;

/// The most texture pixels the controller keeps in all (D874): 64 million
/// is 256 MB of RGBA, which is more than the font atlas and every
/// thumbnail of a real show come to, and bounds what a host could make
/// this computer hold. Past it the stream starts again.
const MAX_CANVAS_PIXELS: usize = 64 * 1024 * 1024;

/// The most text layouts the controller keeps (D874): four times what the
/// host keeps named before it forgets the unused ones ([`MAX_GALLEYS`]).
const MAX_CANVAS_GALLEYS: usize = 4 * MAX_GALLEYS;

/// The format of the encoded body (D874). It is the first four bytes of
/// every body, and moves whenever [`Frame`] or egui's own serialised types
/// change, which postcard does not describe: egui's version changing is
/// one (a test pins `EPAINT_VERSION`). A controller refuses a body of
/// another format with a message, rather than reading it as something
/// else.
const FORMAT: u32 = 6;

/// The brush key of the host's live scene preview (D878). It is not a
/// texture the host sends: the controller draws the picture it was sent
/// separately (an `SPV1` message) in that shape's place, in the shape's own
/// order, so what the host draws over the preview is over it here too. A
/// host that does not send the preview names no such key, and one that does
/// is format 3, which an older controller refuses rather than draws a
/// preview it cannot place.
const PREVIEW_SLOT: u64 = u64::MAX;

/// The epaint version [`FORMAT`] was made for; `Cargo.lock` must agree.
#[cfg(test)]
const EPAINT_VERSION: &str = "0.38.1";

/// How many consecutive frames too big for the wire, or that would not
/// encode, the host tries again after before it stops until the
/// controller asks anew (D874).
const MAX_STRIKES: u32 = 3;

/// How many text layouts the host keeps named before it forgets the ones
/// the current frame does not use. A readout that changes every frame
/// makes a new layout every frame.
const MAX_GALLEYS: usize = 4096;

/// How many raw texture bytes go in one frame before the rest wait for
/// the next: a frame must stay inside one WebSocket message.
const TEXTURE_BUDGET: usize = 2 * 1024 * 1024;

/// How often a host whose UI has not changed still sends a frame, so the
/// controller knows the picture is current rather than paused.
const KEEPALIVE: Duration = Duration::from_secs(1);

/// One frame of the host's UI.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Frame {
    /// Forget every text layout and texture from before this frame: a new
    /// stream, or one started again after a frame was lost.
    pub reset: bool,
    /// The host's window, in its points.
    pub screen: [f32; 2],
    /// The host's pixels per point: text was laid out for it.
    pub pixels_per_point: f32,
    /// The font atlas's size, which glyph positions are measured in.
    pub font_size: [usize; 2],
    /// Text layouts named for the first time.
    pub galleys: Vec<(u32, Arc<Galley>)>,
    /// Text layouts no longer named.
    pub forget: Vec<u32>,
    /// Texture changes, in order, by the host's texture number.
    pub textures: Vec<(u64, ImageDelta)>,
    /// Textures gone.
    pub frees: Vec<u64>,
    /// What the frame draws, or `None` to keep drawing the last.
    pub shapes: Option<Shapes>,
    /// The mouse cursor the host's UI asked for under its pointer (L-22,
    /// D945): a text field's I-beam, a splitter's resize arrows, a link's
    /// hand. Every frame says it, so a keepalive keeps it.
    pub cursor: egui::CursorIcon,
    /// Where the host's text caret is, as the left, top, right and bottom
    /// of its rectangle in the host's points, while a text field there
    /// takes input (L-22): the controller puts its IME candidate window
    /// there. Every frame says it, so a keepalive keeps it.
    pub ime: Option<[f32; 4]>,
}

/// A frame's shapes: all of them, or what changed since the last frame
/// (D871). A UI with a meter or a clock changes a few shapes a frame, and
/// sending every shape for them was most of an idle host's bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Shapes {
    /// Every shape.
    All(Vec<Item>),
    /// The last frame's shapes, as many, with these replaced by index.
    Patch(Vec<(u32, Item)>),
    /// The last frame's shapes with `remove` of them from `start` replaced
    /// by `insert`.
    Splice {
        start: u32,
        remove: u32,
        insert: Vec<Item>,
    },
}

/// What turns `old` into `new`, or `None` when they are the same. A patch
/// that would replace more than half the shapes goes as all of them.
fn delta(old: &[Item], new: &[Item]) -> Option<Shapes> {
    if old.is_empty() {
        return (!new.is_empty()).then(|| Shapes::All(new.to_vec()));
    }
    if old.len() == new.len() {
        let changed: Vec<(u32, Item)> = old
            .iter()
            .zip(new)
            .enumerate()
            .filter(|(_, (was, now))| was != now)
            .filter_map(|(at, (_, now))| Some((u32::try_from(at).ok()?, now.clone())))
            .collect();
        return if changed.is_empty() {
            None
        } else if changed.len() * 2 > new.len() {
            Some(Shapes::All(new.to_vec()))
        } else {
            Some(Shapes::Patch(changed))
        };
    }
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    let insert = new.get(prefix..new.len() - suffix).unwrap_or_default();
    if insert.len() * 2 > new.len() {
        return Some(Shapes::All(new.to_vec()));
    }
    Some(Shapes::Splice {
        start: u32::try_from(prefix).ok()?,
        remove: u32::try_from(old.len() - prefix - suffix).ok()?,
        insert: insert.to_vec(),
    })
}

/// One shape and the rectangle it is clipped to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Item {
    pub clip: Rect,
    /// egui's transform applied after tessellation (a popup scaling in).
    pub transform: TSTransform,
    pub piece: Piece,
}

/// A shape, as the controller needs it. Shapes with nothing that cannot
/// travel go as themselves; the rest are tessellated at the host into a
/// [`Piece::Mesh`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Piece {
    Rect {
        rect: Rect,
        corner_radius: CornerRadius,
        fill: Color32,
        stroke: Stroke,
        stroke_kind: StrokeKind,
        round_to_pixels: Option<bool>,
        blur_width: f32,
        /// A texture to fill with and its UV rectangle; the texture is
        /// `None` when it does not travel (the live preview).
        brush: Option<(Option<u64>, Rect)>,
        angle: f32,
    },
    Circle {
        center: Pos2,
        radius: f32,
        fill: Color32,
        stroke: Stroke,
    },
    Path {
        points: Vec<Pos2>,
        closed: bool,
        fill: Color32,
        stroke: Stroke,
        kind: StrokeKind,
    },
    Text {
        pos: Pos2,
        galley: u32,
        underline: Stroke,
        fallback_color: Color32,
        override_text_color: Option<Color32>,
        opacity_factor: f32,
        angle: f32,
    },
    Mesh {
        /// `None`: untextured (its UVs point at the atlas's white texel).
        texture: Option<u64>,
        indices: Vec<u32>,
        vertices: Vec<Vertex>,
    },
}

/// Packs a frame for the wire: the [`FORMAT`], then postcard deflated at
/// its fastest.
pub(crate) fn encode(frame: &Frame) -> Result<Vec<u8>, String> {
    let packed = postcard::to_allocvec(frame).map_err(|e| format!("pack: {e}"))?;
    let mut head = Vec::with_capacity(4 + packed.len() / 3);
    head.extend_from_slice(&FORMAT.to_le_bytes());
    let mut out = flate2::write::DeflateEncoder::new(head, flate2::Compression::fast());
    out.write_all(&packed)
        .map_err(|e| format!("deflate: {e}"))?;
    out.finish().map_err(|e| format!("deflate: {e}"))
}

/// Why a body did not unpack.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Undecodable {
    /// The host's [`FORMAT`] is not this one's: a different Strobe version.
    /// Nothing is read of the rest.
    Format(u32),
    /// Damaged or malformed.
    Bad(String),
}

impl std::fmt::Display for Undecodable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Format(host) => write!(
                f,
                "the host sends paint format {host}, this Strobe reads {FORMAT}"
            ),
            Self::Bad(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Undecodable {}

/// Unpacks a frame, refusing one that inflates past [`MAX_INFLATED`].
#[cfg(test)]
pub(crate) fn decode(body: &[u8]) -> Result<Frame, Undecodable> {
    decode_sized(body).map(|(frame, _)| frame)
}

/// `decode`, and how many bytes the frame inflated to, which is what it
/// weighs while it waits for the viewer.
pub(crate) fn decode_sized(body: &[u8]) -> Result<(Frame, usize), Undecodable> {
    let Some((format, body)) = body.split_first_chunk::<4>() else {
        return Err(Undecodable::Bad("the frame has no header".into()));
    };
    let format = u32::from_le_bytes(*format);
    if format != FORMAT {
        return Err(Undecodable::Format(format));
    }
    let mut packed = Vec::new();
    flate2::read::DeflateDecoder::new(body)
        .take(MAX_INFLATED + 1)
        .read_to_end(&mut packed)
        .map_err(|e| Undecodable::Bad(format!("inflate: {e}")))?;
    if packed.len() as u64 > MAX_INFLATED {
        return Err(Undecodable::Bad("the frame inflates past the limit".into()));
    }
    let frame =
        postcard::from_bytes(&packed).map_err(|e| Undecodable::Bad(format!("unpack: {e}")))?;
    Ok((frame, packed.len()))
}

// ---------------------------------------------------------------------------
// The host
// ---------------------------------------------------------------------------

/// The host's half: watches every UI frame's textures, and while a
/// controller asks for paint frames, hands each frame to an encoder thread.
#[derive(Default)]
pub struct Streamer {
    /// Every managed texture but the font atlas, as egui last set it: the
    /// thumbnails. A controller that connects later needs the ones on
    /// screen, and egui sends each only once.
    shadow: HashMap<u64, (Arc<ColorImage>, TextureOptions)>,
    /// The font atlas's options, from the last time egui set it whole.
    font_options: Option<TextureOptions>,
    /// The generation the encoder was last given a whole frame for.
    offered: Option<u64>,
    worker: Option<Worker>,
    /// The user texture the host draws its live preview with, while a
    /// controller wants it (D878).
    preview: Option<u64>,
    /// The cursor the host's UI asked for in this pass (L-22).
    cursor: egui::CursorIcon,
    /// The text caret's rectangle in this pass, if a field takes input.
    ime: Option<[f32; 4]>,
}

impl Streamer {
    /// Names the text caret the host's UI reported in this pass (L-22).
    pub fn set_ime(&mut self, ime: Option<[f32; 4]>) {
        self.ime = ime;
    }

    /// Names the cursor the host's UI asked for in this pass, which goes
    /// to a controller in its next frame (L-22, D945).
    pub fn set_cursor(&mut self, cursor: egui::CursorIcon) {
        self.cursor = cursor;
    }

    /// Names the texture the host draws its preview with this pass, or none
    /// (D878): shapes that use it go to the controller as the preview's
    /// slot, in their place in the drawing order.
    pub fn set_preview(&mut self, texture: Option<TextureId>) {
        self.preview = match texture {
            Some(TextureId::User(id)) => Some(id),
            Some(TextureId::Managed(_)) | None => None,
        };
    }

    /// Called with every control-window frame's output, before it is
    /// tessellated. Cheap when no controller asks: the textures are noted
    /// and nothing else happens.
    pub fn offer(
        &mut self,
        ctx: &egui::Context,
        frame: (&[ClippedShape], &TexturesDelta, f32),
        desktop: Option<&Desktop>,
        layout: ControlLayout,
    ) {
        let (shapes, delta, pixels_per_point) = frame;
        self.note(delta);
        let Some((desktop, generation)) =
            desktop.and_then(|desktop| desktop.paint_generation().map(|g| (desktop, g)))
        else {
            self.offered = None;
            self.worker = None;
            return;
        };
        let worker = self
            .worker
            .get_or_insert_with(|| Worker::start(desktop.clone()));
        if worker.take_failed() {
            // A frame did not encode: the bridge's generation did not
            // move, so nothing else would have a whole frame made again.
            self.offered = None;
        }
        if worker.stopped_at(generation) {
            // Frames for this generation failed again and again (D874):
            // wait for the controller to ask anew rather than loop.
            return;
        }
        let screen = ctx.content_rect().size();
        let whole = self.offered != Some(generation);
        let atlas = whole.then(|| ctx.fonts(|fonts| fonts.image()));
        if atlas.as_ref().is_some_and(|atlas| {
            atlas
                .resolution()
                .iter()
                .any(|edge| *edge > MAX_TEXTURE_EDGE)
        }) {
            // The controller asked during a pass laid out for this
            // computer's own GPU: the next pass makes the atlas small
            // enough for any controller (D871), and starts from there.
            return;
        }
        let start = atlas.map(|atlas| Start {
            atlas: Arc::new(atlas),
            atlas_options: self.font_options.unwrap_or(TextureOptions::LINEAR),
            shadow: self.shadow.clone(),
        });
        self.offered = Some(generation);
        worker.give(Job {
            generation,
            start,
            shapes: shapes.to_vec(),
            changes: changes_of(delta),
            frees: frees_of(delta),
            pixels_per_point,
            screen: [screen.x, screen.y],
            font_size: ctx.fonts(|fonts| fonts.font_image_resolution()),
            layout,
            preview: self.preview,
            cursor: self.cursor,
            ime: self.ime,
        });
    }

    /// Follows egui's texture changes into [`Self::shadow`].
    fn note(&mut self, delta: &TexturesDelta) {
        for (id, changes) in &delta.set {
            let TextureId::Managed(key) = *id else {
                continue;
            };
            for change in changes {
                let ImageData::Color(image) = &change.image;
                if key == FONT {
                    if change.pos.is_none() {
                        self.font_options = Some(change.options);
                    }
                    continue;
                }
                match change.pos {
                    None => {
                        self.shadow.insert(key, (Arc::clone(image), change.options));
                    }
                    Some(pos) => {
                        if let Some((target, _)) = self.shadow.get_mut(&key) {
                            blit(Arc::make_mut(target), pos, image);
                        }
                    }
                }
            }
        }
        for id in &delta.free {
            if let TextureId::Managed(key) = *id {
                self.shadow.remove(&key);
            }
        }
    }
}

/// egui's texture changes as a list, managed textures only: the live
/// preview is a native texture and does not travel (D514).
fn changes_of(delta: &TexturesDelta) -> Vec<(u64, ImageDelta)> {
    let mut out = Vec::new();
    for (id, changes) in &delta.set {
        if let TextureId::Managed(key) = *id {
            out.extend(changes.iter().map(|change| (key, change.clone())));
        }
    }
    out
}

/// The managed textures egui freed.
fn frees_of(delta: &TexturesDelta) -> Vec<u64> {
    delta
        .free
        .iter()
        .filter_map(|id| match *id {
            TextureId::Managed(key) => Some(key),
            TextureId::User(_) => None,
        })
        .collect()
}

/// Copies `source` into `target` at `pos`, as far as it fits.
fn blit(target: &mut ColorImage, pos: [usize; 2], source: &ColorImage) {
    let [width, height] = target.resolution();
    let [source_width, source_height] = source.resolution();
    for row in 0..source_height {
        let y = pos[1] + row;
        if y >= height {
            break;
        }
        let columns = source_width.min(width.saturating_sub(pos[0]));
        let from = row * source_width;
        let to = y * width + pos[0];
        if let (Some(dst), Some(src)) = (
            target.pixels_mut().get_mut(to..to + columns),
            source.pixels().get(from..from + columns),
        ) {
            dst.copy_from_slice(src);
        }
    }
}

/// What a whole frame starts from: every texture as it is now.
struct Start {
    atlas: Arc<ColorImage>,
    atlas_options: TextureOptions,
    shadow: HashMap<u64, (Arc<ColorImage>, TextureOptions)>,
}

impl Start {
    /// Follows a change egui made to the font atlas after this was taken.
    fn follow_font(&mut self, change: &ImageDelta) {
        let ImageData::Color(image) = &change.image;
        match change.pos {
            None => {
                self.atlas = Arc::clone(image);
                self.atlas_options = change.options;
            }
            Some(pos) => blit(Arc::make_mut(&mut self.atlas), pos, image),
        }
    }
}

/// One UI frame for the encoder.
struct Job {
    generation: u64,
    start: Option<Start>,
    shapes: Vec<ClippedShape>,
    /// egui's texture changes, by managed texture, each texture's in order.
    changes: Vec<(u64, ImageDelta)>,
    frees: Vec<u64>,
    pixels_per_point: f32,
    screen: [f32; 2],
    font_size: [usize; 2],
    layout: ControlLayout,
    /// The host's user texture that is its live preview (D878), if a
    /// controller asked for it.
    preview: Option<u64>,
    /// The cursor the host's UI asked for (L-22).
    cursor: egui::CursorIcon,
    /// The text caret the host's UI reported (L-22).
    ime: Option<[f32; 4]>,
}

impl Job {
    /// Folds a later frame into this one, which the encoder has yet to
    /// take: its shapes replace these, and its texture changes follow.
    fn then(&mut self, later: Self) {
        if later.start.is_some() || later.generation != self.generation {
            *self = later;
            return;
        }
        match self.start.as_mut() {
            // A whole frame sends the atlas as it is when it is made, and
            // none of the font's changes after (the controller has them in
            // the atlas): later ones must go into the atlas itself (D874).
            Some(start) => {
                for (key, change) in later.changes {
                    if key == FONT {
                        start.follow_font(&change);
                    } else {
                        self.changes.push((key, change));
                    }
                }
            }
            None => self.changes.extend(later.changes),
        }
        self.frees.extend(later.frees);
        self.shapes = later.shapes;
        self.pixels_per_point = later.pixels_per_point;
        self.preview = later.preview;
        self.screen = later.screen;
        self.font_size = later.font_size;
        self.layout = later.layout;
        self.cursor = later.cursor;
        self.ime = later.ime;
    }
}

/// The encoder thread and the one job waiting for it.
struct Worker {
    shared: Arc<(Mutex<Slot>, Condvar)>,
}

#[derive(Default)]
struct Slot {
    job: Option<Job>,
    stop: bool,
    /// Frames in a row that were too big for the wire or did not encode.
    strikes: u32,
    /// The generation the encoder stopped at after [`MAX_STRIKES`] of them.
    stopped_at: Option<u64>,
    /// A frame did not encode, and the bridge's generation did not move.
    failed: bool,
}

/// Locks the slot, through a poisoned lock.
fn locked(slot: &Mutex<Slot>) -> std::sync::MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Counts a frame that could not go. At [`MAX_STRIKES`] in a row the
/// encoder stops until the controller asks anew: the generation `next` is
/// the one the bridge is at now.
fn strike(slot: &Mutex<Slot>, next: u64, what: &str) {
    let mut slot = locked(slot);
    slot.strikes += 1;
    if slot.strikes >= MAX_STRIKES && slot.stopped_at.is_none() {
        slot.stopped_at = Some(next);
        log::error!(
            "desktop paint: {what}, {} times in a row; stopping until the controller asks again",
            slot.strikes
        );
    }
}

impl Worker {
    fn start(desktop: Desktop) -> Self {
        let shared = Arc::new((Mutex::new(Slot::default()), Condvar::new()));
        let theirs = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("desktop paint".into())
            .spawn(move || encode_loop(&theirs, &desktop));
        if let Err(error) = spawned {
            log::warn!("desktop paint: the encoder did not start: {error}");
        }
        Self { shared }
    }

    /// Whether a frame did not encode since the last look.
    fn take_failed(&self) -> bool {
        std::mem::take(&mut locked(&self.shared.0).failed)
    }

    /// Whether the encoder gave up at `generation`. Any other generation
    /// is a fresh ask, which starts the count again.
    fn stopped_at(&self, generation: u64) -> bool {
        let mut slot = locked(&self.shared.0);
        match slot.stopped_at {
            Some(at) if at == generation => true,
            Some(_) => {
                slot.stopped_at = None;
                slot.strikes = 0;
                false
            }
            None => false,
        }
    }

    /// Hands over a frame, folding it into one the encoder has not taken.
    fn give(&self, job: Job) {
        let (slot, ready) = &*self.shared;
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.job.as_mut() {
            Some(waiting) => waiting.then(job),
            None => slot.job = Some(job),
        }
        ready.notify_one();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (slot, ready) = &*self.shared;
        slot.lock().unwrap_or_else(PoisonError::into_inner).stop = true;
        ready.notify_one();
    }
}

fn encode_loop(shared: &(Mutex<Slot>, Condvar), desktop: &Desktop) {
    let (slot, ready) = shared;
    let mut encoder = Encoder::default();
    loop {
        let job = {
            let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if slot.stop {
                    return;
                }
                if let Some(job) = slot.job.take() {
                    break Some(job);
                }
                let (next, waited) = ready
                    .wait_timeout(slot, KEEPALIVE)
                    .unwrap_or_else(PoisonError::into_inner);
                slot = next;
                if waited.timed_out() && slot.job.is_none() && !slot.stop {
                    break None;
                }
            }
        };
        let frames = match job {
            Some(job) => encoder.frames(job),
            None => encoder.keepalive(),
        };
        // Frames that all went clear the count of those that did not; a
        // job with none (one for a generation not started) says nothing.
        let mut complete = !frames.is_empty();
        for (frame, layout) in frames {
            let Some(generation) = encoder.generation else {
                complete = false;
                break;
            };
            match encode(&frame) {
                Ok(body) => {
                    let oversize = body.len() > MAX_PAINT;
                    if !desktop.publish_paint(generation, &body, layout) {
                        // The bridge moved on: the next job starts whole.
                        encoder.generation = None;
                        complete = false;
                        if oversize {
                            // The bridge started again for it, so the
                            // generation is the next one.
                            strike(slot, generation.wrapping_add(1), "a frame is too big");
                        }
                        break;
                    }
                }
                Err(error) => {
                    log::warn!("desktop paint: a frame did not encode: {error}");
                    // The bridge's generation did not move: the streamer
                    // must offer a whole frame again by itself.
                    locked(slot).failed = true;
                    encoder.generation = None;
                    complete = false;
                    strike(slot, generation, "a frame did not encode");
                    break;
                }
            }
        }
        if complete {
            locked(slot).strikes = 0;
        }
    }
}

/// What the encoder knows the controller has, for one generation.
#[derive(Default)]
struct Encoder {
    generation: Option<u64>,
    /// The last frame's text layouts by where they live: egui keeps a
    /// layout that did not change from one frame to the next, so the same
    /// address is the same text, found without looking at it.
    galleys: HashMap<usize, (u32, Arc<Galley>)>,
    /// This frame's, becoming [`Self::galleys`] when it is done.
    this_frame: HashMap<usize, (u32, Arc<Galley>)>,
    /// Every layout the controller has, by what it holds: a widget that
    /// lays its text out again each frame makes the same layout at a new
    /// address, and is named by the number it already has (D871).
    named: HashMap<u64, Vec<(u32, Arc<Galley>)>>,
    named_count: usize,
    next_galley: u32,
    /// Every texture as it is now, and the ones the controller has.
    known: HashMap<u64, (Arc<ColorImage>, TextureOptions)>,
    sent: HashSet<u64>,
    /// The last shapes sent, which the next frame's are sent against.
    last_shapes: Vec<Item>,
    /// Where the last frame sent had its control rows. The rows can change
    /// under the same drawing: a scene's controls are published a moment
    /// after they are drawn, under a new bank (D1160).
    last_layout: ControlLayout,
    last_sent: Option<Instant>,
    /// This frame's preview texture (D878).
    preview: Option<u64>,
    /// The cursor the last frame carried (L-22).
    cursor: egui::CursorIcon,
    /// The text caret the last frame carried (L-22).
    ime: Option<[f32; 4]>,
}

impl Encoder {
    /// The frames that carry `job`: usually one, more when textures are
    /// too many for one; none when nothing changed.
    fn frames(&mut self, job: Job) -> Vec<(Frame, ControlLayout)> {
        self.preview = job.preview;
        let cursor_moved = self.cursor != job.cursor || self.ime != job.ime;
        self.cursor = job.cursor;
        self.ime = job.ime;
        let mut head = Frame {
            cursor: job.cursor,
            ime: job.ime,
            screen: job.screen,
            pixels_per_point: job.pixels_per_point,
            font_size: job.font_size,
            ..Frame::default()
        };
        let mut atlas = None;
        if let Some(start) = job.start {
            self.galleys.clear();
            self.this_frame.clear();
            self.named.clear();
            self.named_count = 0;
            self.sent.clear();
            self.known = start.shadow;
            self.last_shapes.clear();
            self.generation = Some(job.generation);
            head.reset = true;
            atlas = Some(ImageDelta::full(
                ImageData::Color(start.atlas),
                start.atlas_options,
            ));
            self.sent.insert(FONT);
        }
        if self.generation != Some(job.generation) {
            // A frame for a generation this encoder never started: the
            // whole frame it needs is on its way.
            return Vec::new();
        }
        let mut textures = Vec::new();
        textures.extend(atlas.map(|atlas| (FONT, atlas)));
        for (key, change) in job.changes {
            if key != FONT {
                let ImageData::Color(image) = &change.image;
                match change.pos {
                    None => {
                        self.known.insert(key, (Arc::clone(image), change.options));
                    }
                    Some(pos) => {
                        if let Some((target, _)) = self.known.get_mut(&key) {
                            blit(Arc::make_mut(target), pos, image);
                        }
                    }
                }
            }
            if self.sent.contains(&key) && !head.reset {
                textures.push((key, change));
            }
        }
        for key in job.frees {
            self.known.remove(&key);
            if self.sent.remove(&key) {
                head.frees.push(key);
            }
        }
        let mut tessellator = epaint::Tessellator::new(
            job.pixels_per_point,
            epaint::TessellationOptions::default(),
            job.font_size,
            Vec::new(),
        );
        let mut pieces = Vec::with_capacity(job.shapes.len());
        let mut used = HashSet::new();
        let mut wanted = Vec::new();
        for clipped in job.shapes {
            let ClippedShape {
                clip_rect,
                shape,
                transform_after_tessellation,
            } = clipped;
            tessellator.set_clip_rect(clip_rect);
            self.flatten(
                shape,
                (clip_rect, transform_after_tessellation),
                &mut tessellator,
                Gather {
                    pieces: &mut pieces,
                    galleys: &mut head.galleys,
                    used: &mut used,
                    wanted: &mut wanted,
                },
            );
        }
        // Textures shapes now use that the controller does not have.
        for key in wanted {
            if self.sent.contains(&key) {
                continue;
            }
            if let Some((image, options)) = self.known.get(&key) {
                textures.push((
                    key,
                    ImageDelta::full(ImageData::Color(Arc::clone(image)), *options),
                ));
                self.sent.insert(key);
            }
        }
        self.galleys = std::mem::take(&mut self.this_frame);
        if self.named_count > MAX_GALLEYS {
            for bucket in self.named.values_mut() {
                bucket.retain(|(id, _)| {
                    let keep = used.contains(id);
                    if !keep {
                        head.forget.push(*id);
                    }
                    keep
                });
            }
            self.named.retain(|_, bucket| !bucket.is_empty());
            self.named_count = self.named.values().map(Vec::len).sum();
        }
        let shapes = if head.reset {
            Some(Shapes::All(pieces.clone()))
        } else {
            delta(&self.last_shapes, &pieces)
        };
        if shapes.is_none()
            && !head.reset
            && head.galleys.is_empty()
            && head.forget.is_empty()
            && head.frees.is_empty()
            && textures.is_empty()
            && !cursor_moved
            && self.last_layout == job.layout
        {
            if self
                .last_sent
                .is_some_and(|sent| sent.elapsed() < KEEPALIVE)
            {
                return Vec::new();
            }
            self.last_sent = Some(Instant::now());
            return vec![(head, ControlLayout::default())];
        }
        self.last_shapes = pieces;
        self.last_layout.clone_from(&job.layout);
        self.last_sent = Some(Instant::now());
        // Textures go first, as many to a frame as fit the budget; the
        // last frame carries the shapes that use them.
        let mut frames = Vec::new();
        let mut budget = 0;
        let bands = textures
            .into_iter()
            .flat_map(|(key, change)| in_bands(key, change));
        for (key, change, bytes) in bands {
            if budget > 0 && budget + bytes > TEXTURE_BUDGET {
                let carried = Frame {
                    screen: head.screen,
                    pixels_per_point: head.pixels_per_point,
                    font_size: head.font_size,
                    reset: std::mem::take(&mut head.reset),
                    galleys: Vec::new(),
                    forget: Vec::new(),
                    textures: std::mem::take(&mut head.textures),
                    frees: Vec::new(),
                    shapes: None,
                    cursor: head.cursor,
                    ime: head.ime,
                };
                frames.push((carried, ControlLayout::default()));
                budget = 0;
            }
            budget += bytes;
            head.textures.push((key, change));
        }
        head.shapes = shapes;
        frames.push((head, job.layout));
        frames
    }

    /// A frame that changes nothing, so the controller knows the host is
    /// there; none before the first whole frame.
    fn keepalive(&mut self) -> Vec<(Frame, ControlLayout)> {
        if self.generation.is_none() {
            return Vec::new();
        }
        self.last_sent = Some(Instant::now());
        let kept = Frame {
            cursor: self.cursor,
            ime: self.ime,
            ..Frame::default()
        };
        vec![(kept, ControlLayout::default())]
    }

    /// Turns one egui shape into pieces.
    fn flatten(
        &mut self,
        shape: Shape,
        clip: (Rect, TSTransform),
        tessellator: &mut epaint::Tessellator,
        out: Gather<'_>,
    ) {
        let Gather {
            pieces,
            galleys,
            used,
            wanted,
        } = out;
        let preview = self.preview;
        let texture = |id: TextureId, wanted: &mut Vec<u64>| match id {
            TextureId::Managed(key) => {
                wanted.push(key);
                Some(key)
            }
            // The live preview keeps its place in the drawing (D878);
            // any other texture that does not travel is not drawn.
            TextureId::User(user) if Some(user) == preview => Some(PREVIEW_SLOT),
            TextureId::User(_) => None,
        };
        let piece = match shape {
            Shape::Noop | Shape::Callback(_) => return,
            Shape::Vec(shapes) => {
                for shape in shapes {
                    self.flatten(
                        shape,
                        clip,
                        tessellator,
                        Gather {
                            pieces: &mut *pieces,
                            galleys: &mut *galleys,
                            used: &mut *used,
                            wanted: &mut *wanted,
                        },
                    );
                }
                return;
            }
            Shape::Rect(rect) => Piece::Rect {
                rect: rect.rect,
                corner_radius: rect.corner_radius,
                fill: rect.fill,
                stroke: rect.stroke,
                stroke_kind: rect.stroke_kind,
                round_to_pixels: rect.round_to_pixels,
                blur_width: rect.blur_width,
                brush: rect
                    .brush
                    .as_ref()
                    .map(|brush| (texture(brush.fill_texture_id, wanted), brush.uv)),
                angle: rect.angle,
            },
            Shape::LineSegment { points, stroke } => Piece::Path {
                points: points.to_vec(),
                closed: false,
                fill: Color32::TRANSPARENT,
                stroke,
                kind: StrokeKind::Middle,
            },
            Shape::Circle(circle) => Piece::Circle {
                center: circle.center,
                radius: circle.radius,
                fill: circle.fill,
                stroke: circle.stroke,
            },
            Shape::Path(path) => match path.stroke.color {
                epaint::ColorMode::Solid(color) => Piece::Path {
                    points: path.points,
                    closed: path.closed,
                    fill: path.fill,
                    stroke: Stroke::new(path.stroke.width, color),
                    kind: path.stroke.kind,
                },
                epaint::ColorMode::UV(_) => {
                    match mesh_piece(Shape::Path(path), tessellator, wanted) {
                        Some(piece) => piece,
                        None => return,
                    }
                }
            },
            Shape::Text(text) => {
                let at = Arc::as_ptr(&text.galley) as usize;
                let id = match self.galleys.get(&at).or_else(|| self.this_frame.get(&at)) {
                    Some((id, _)) => *id,
                    None => {
                        let bucket = self.named.entry(content_key(&text.galley)).or_default();
                        match bucket.iter().find(|(_, had)| **had == *text.galley) {
                            Some((id, _)) => *id,
                            None => {
                                let id = self.next_galley;
                                self.next_galley = self.next_galley.wrapping_add(1);
                                bucket.push((id, Arc::clone(&text.galley)));
                                self.named_count += 1;
                                galleys.push((id, Arc::clone(&text.galley)));
                                id
                            }
                        }
                    }
                };
                self.this_frame.insert(at, (id, Arc::clone(&text.galley)));
                used.insert(id);
                wanted.push(FONT);
                Piece::Text {
                    pos: text.pos,
                    galley: id,
                    underline: text.underline,
                    fallback_color: text.fallback_color,
                    override_text_color: text.override_text_color,
                    opacity_factor: text.opacity_factor,
                    angle: text.angle,
                }
            }
            Shape::Mesh(mesh) => {
                // A texture that does not travel (the live preview) is
                // dropped, not read at the controller as the font atlas,
                // which is what a mesh without a texture means.
                match mesh.texture_id {
                    TextureId::Managed(key) => {
                        wanted.push(key);
                        Piece::Mesh {
                            texture: Some(key),
                            indices: mesh.indices.clone(),
                            vertices: mesh.vertices.clone(),
                        }
                    }
                    // `Painter::image` makes a quad: the preview keeps its
                    // place as a slot, with its tint (D878).
                    TextureId::User(user) if Some(user) == preview => {
                        let Some(first) = mesh.vertices.first() else {
                            return;
                        };
                        Piece::Rect {
                            rect: mesh.calc_bounds(),
                            corner_radius: CornerRadius::ZERO,
                            fill: first.color,
                            stroke: Stroke::NONE,
                            stroke_kind: StrokeKind::Middle,
                            round_to_pixels: None,
                            blur_width: 0.0,
                            brush: Some((
                                Some(PREVIEW_SLOT),
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            )),
                            angle: 0.0,
                        }
                    }
                    TextureId::User(_) => return,
                }
            }
            shape @ (Shape::Ellipse(_)
            | Shape::Band(_)
            | Shape::QuadraticBezier(_)
            | Shape::CubicBezier(_)
            | Shape::Clear(_)) => match mesh_piece(shape, tessellator, wanted) {
                Some(piece) => piece,
                None => return,
            },
        };
        pieces.push(Item {
            clip: clip.0,
            transform: clip.1,
            piece,
        });
    }
}

/// A texture change as pieces that each fit [`TEXTURE_BUDGET`], and what
/// each weighs. A texture is never split by the frame budget alone, and
/// one over it would make a frame the wire refuses, again and again
/// (D874). A whole one goes as an empty texture of its size (which deflate
/// makes nothing of) and then its rows in bands; a partial one as bands at
/// its own position.
fn in_bands(key: u64, change: ImageDelta) -> Vec<(u64, ImageDelta, usize)> {
    let ImageData::Color(image) = &change.image;
    let [width, height] = image.resolution();
    let row = change.image.bytes_per_pixel() * width;
    let bytes = row * height;
    if bytes <= TEXTURE_BUDGET || row == 0 || image.pixels().len() != width * height {
        return vec![(key, change, bytes)];
    }
    let rows = (TEXTURE_BUDGET / row).max(1);
    let [x, y] = change.pos.unwrap_or([0, 0]);
    let mut out = Vec::new();
    if change.pos.is_none() {
        let blank = ColorImage::filled([width, height], Color32::TRANSPARENT);
        out.push((
            key,
            ImageDelta::full(ImageData::Color(Arc::new(blank)), change.options),
            0,
        ));
    }
    for first in (0..height).step_by(rows) {
        let count = rows.min(height - first);
        let Some(pixels) = image.pixels().get(first * width..(first + count) * width) else {
            break;
        };
        let band = ColorImage::new([width, count], pixels.to_vec());
        out.push((
            key,
            ImageDelta::partial(
                [x, y + first],
                ImageData::Color(Arc::new(band)),
                change.options,
            ),
            row * count,
        ));
    }
    out
}

/// What a text layout is keyed by among those the controller has: its job
/// and the scale it was laid out at, which together decide it. Equal keys
/// are compared whole before a number is reused.
fn content_key(galley: &Galley) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    galley.job.hash(&mut hasher);
    galley.pixels_per_point.to_bits().hash(&mut hasher);
    hasher.finish()
}

/// Where [`Encoder::flatten`] puts what it finds.
struct Gather<'a> {
    pieces: &'a mut Vec<Item>,
    /// Layouts named for the first time in this frame.
    galleys: &'a mut Vec<(u32, Arc<Galley>)>,
    /// Layouts this frame uses.
    used: &'a mut HashSet<u32>,
    /// Textures this frame uses.
    wanted: &'a mut Vec<u64>,
}

/// Tessellates a shape that does not travel as itself, or `None` when its
/// texture does not travel either.
fn mesh_piece(
    shape: Shape,
    tessellator: &mut epaint::Tessellator,
    wanted: &mut Vec<u64>,
) -> Option<Piece> {
    let mut mesh = Mesh::default();
    tessellator.tessellate_shape(shape, &mut mesh);
    let TextureId::Managed(key) = mesh.texture_id else {
        return None;
    };
    wanted.push(key);
    Some(Piece::Mesh {
        texture: Some(key),
        indices: mesh.indices,
        vertices: mesh.vertices,
    })
}

// ---------------------------------------------------------------------------
// The controller
// ---------------------------------------------------------------------------

/// The font atlas's options for a controller whose pixels per point are
/// `controller`, drawing text the host rasterised at `host` (L-22). The
/// controller scales the host's glyphs and cannot rasterise its own, so
/// text is sharp only when the two agree. Where the controller is the
/// coarser (a host at 1.5 drawn on a 1.0 laptop), the atlas is drawn with
/// mipmaps, which keeps small text smooth and legible instead of
/// shimmering; where it is the finer, bilinear magnification is already
/// what is asked for. Chosen when the atlas is set whole, so a window
/// dragged to a screen of another scale keeps the choice until the next
/// whole atlas.
fn font_options_for(sent: TextureOptions, controller: f32, host: f32) -> TextureOptions {
    let valid = |ppp: f32| ppp.is_finite() && ppp > 0.0;
    if valid(controller) && valid(host) && controller / host < MIPMAP_BELOW {
        TextureOptions {
            minification: egui::TextureFilter::Linear,
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..sent
        }
    } else {
        sent
    }
}

/// The ratio of the controller's scale to the host's below which the font
/// atlas is drawn with mipmaps ([`font_options_for`]).
const MIPMAP_BELOW: f32 = 0.85;

/// The controller's half: what the host sent so far, turned back into
/// egui shapes, and drawn into a rectangle of its own window.
#[derive(Default)]
pub struct Canvas {
    galleys: HashMap<u32, Arc<Galley>>,
    textures: HashMap<u64, (egui::TextureHandle, [usize; 2])>,
    items: Vec<Item>,
    screen: [f32; 2],
    pixels_per_point: f32,
    font_size: [usize; 2],
    /// The revision of the last frame that drew something.
    revision: Option<u64>,
    /// The frame, tessellated and placed for the rectangle it was drawn
    /// into last, which most frames reuse.
    meshes: Vec<(Rect, Arc<Mesh>)>,
    placed: Option<(Rect, u64)>,
    /// The texture the host's preview slot is drawn with, and whether it
    /// is dimmed (D878); none draws the slot as a dark rectangle.
    preview: Option<(TextureId, bool)>,
    /// The cursor the host's UI asked for, as of the last frame (L-22).
    cursor: egui::CursorIcon,
    /// The host's text caret as of the last frame (L-22).
    ime: Option<[f32; 4]>,
}

impl Canvas {
    /// The host's text caret as the left, top, right and bottom of its
    /// rectangle in the host's points, while a text field there takes
    /// input (L-22).
    pub fn ime(&self) -> Option<[f32; 4]> {
        self.ime
    }

    /// The cursor the host's UI asked for under its pointer: what the
    /// controller shows over the drawing (L-22).
    pub fn cursor(&self) -> egui::CursorIcon {
        self.cursor
    }

    /// Whether a frame has arrived to draw.
    pub fn ready(&self) -> bool {
        self.revision.is_some() && self.screen.iter().all(|edge| *edge > 0.0)
    }

    /// The revision of the frame drawn: its control rows come under it.
    pub fn revision(&self) -> Option<u64> {
        self.revision
    }

    /// The host's window in its points.
    pub fn screen(&self) -> [f32; 2] {
        self.screen
    }

    /// Forgets everything: a new session.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Takes one frame, in order. An error means the stream is broken
    /// (a frame referred to something never sent) and must start again.
    pub(crate) fn apply(
        &mut self,
        ctx: &egui::Context,
        revision: u64,
        frame: Frame,
    ) -> Result<(), String> {
        if frame.reset {
            self.galleys.clear();
            self.textures.clear();
            self.items.clear();
            self.revision = None;
            self.placed = None;
        }
        self.cursor = frame.cursor;
        self.ime = frame.ime;
        let before = (self.font_size, self.pixels_per_point, self.screen);
        let retextured = !frame.textures.is_empty() || !frame.frees.is_empty();
        for id in frame.forget {
            self.galleys.remove(&id);
        }
        // As egui does: what is set, then what is freed. A texture changed
        // and freed in one frame is changed first.
        for (key, mut change) in frame.textures {
            if key == FONT {
                change.options = font_options_for(
                    change.options,
                    ctx.pixels_per_point(),
                    frame.pixels_per_point,
                );
            }
            self.texture(ctx, key, change)?;
        }
        for key in frame.frees {
            self.textures.remove(&key);
        }
        for (id, galley) in frame.galleys {
            if !galley_valid(&galley) {
                return Err("a text layout is not valid".into());
            }
            self.galleys.insert(id, galley);
        }
        if self.galleys.len() > MAX_CANVAS_GALLEYS {
            return Err("too many text layouts".into());
        }
        if frame.font_size.iter().all(|edge| *edge > 0) {
            self.font_size = frame.font_size;
        }
        if frame.pixels_per_point.is_finite() && frame.pixels_per_point > 0.0 {
            self.pixels_per_point = frame.pixels_per_point;
        }
        if frame
            .screen
            .iter()
            .all(|edge| edge.is_finite() && *edge > 0.0)
        {
            self.screen = frame.screen;
        }
        if retextured || before != (self.font_size, self.pixels_per_point, self.screen) {
            // What the placed meshes were made from changed, though no
            // shape did.
            self.placed = None;
        }
        if let Some(shapes) = frame.shapes {
            match shapes {
                Shapes::All(items) => {
                    if items.len() > MAX_SHAPES {
                        return Err("too many shapes".into());
                    }
                    if !items.iter().all(item_sized) {
                        return Err("a shape is too large".into());
                    }
                    self.items = items;
                }
                Shapes::Patch(changed) => {
                    for (at, item) in changed {
                        if !item_sized(&item) {
                            return Err("a shape is too large".into());
                        }
                        let Some(slot) = usize::try_from(at)
                            .ok()
                            .and_then(|at| self.items.get_mut(at))
                        else {
                            return Err("a shape patched past the last".into());
                        };
                        *slot = item;
                    }
                }
                Shapes::Splice {
                    start,
                    remove,
                    insert,
                } => {
                    let start = usize::try_from(start).map_err(|_| "a splice too far")?;
                    let end = usize::try_from(remove)
                        .ok()
                        .and_then(|remove| start.checked_add(remove))
                        .filter(|end| *end <= self.items.len())
                        .ok_or("a shape splice past the last")?;
                    if self.items.len() - (end - start) + insert.len() > MAX_SHAPES {
                        return Err("too many shapes".into());
                    }
                    if !insert.iter().all(item_sized) {
                        return Err("a shape is too large".into());
                    }
                    self.items.splice(start..end, insert);
                }
            }
            self.revision = Some(revision);
            self.placed = None;
        }
        Ok(())
    }

    /// Applies one texture change, refusing one that does not fit.
    fn texture(&mut self, ctx: &egui::Context, key: u64, change: ImageDelta) -> Result<(), String> {
        let ImageData::Color(image) = &change.image;
        let [width, height] = image.resolution();
        if width == 0
            || height == 0
            || width > MAX_TEXTURE_EDGE
            || height > MAX_TEXTURE_EDGE
            || image.pixels().len() != width * height
        {
            return Err(format!(
                "texture {key} is not valid: {width} x {height}, {} pixels",
                image.pixels().len()
            ));
        }
        let others: usize = self
            .textures
            .iter()
            .filter(|(other, _)| **other != key)
            .map(|(_, (_, [w, h]))| w * h)
            .sum();
        if change.pos.is_none() && !pixels_fit(others, [width, height]) {
            return Err("the textures hold too many pixels".into());
        }
        match change.pos {
            None => match self.textures.get_mut(&key) {
                Some((handle, size)) => {
                    handle.set(Arc::clone(image), change.options);
                    *size = [width, height];
                }
                None => {
                    let handle = ctx.load_texture(
                        format!("host texture {key}"),
                        Arc::clone(image),
                        change.options,
                    );
                    self.textures.insert(key, (handle, [width, height]));
                }
            },
            Some([x, y]) => {
                let Some((handle, [full_width, full_height])) = self.textures.get_mut(&key) else {
                    return Err("a change to a texture never sent".into());
                };
                let fits = x.checked_add(width).is_some_and(|end| end <= *full_width)
                    && y.checked_add(height).is_some_and(|end| end <= *full_height);
                if !fits {
                    return Err("a texture change outside its texture".into());
                }
                handle.set_partial([x, y], Arc::clone(image), change.options);
            }
        }
        Ok(())
    }

    /// Sets what the host's preview slot is drawn with (D878): the picture's
    /// texture and whether the stream has gone quiet, which dims it. The
    /// slot keeps its place among the host's shapes, so what the host draws
    /// over its preview is over it here. `None` draws a dark rectangle, as
    /// before the first picture or with the preview switched off.
    pub fn set_preview(&mut self, preview: Option<(TextureId, bool)>) {
        if self.preview != preview {
            self.preview = preview;
            self.placed = None;
        }
    }

    /// Draws the frame into `rect`, scaled from the host's points.
    pub fn paint(&mut self, painter: &egui::Painter, rect: Rect) {
        let Some(revision) = self.revision else {
            return;
        };
        if self.placed != Some((rect, revision)) {
            self.meshes = self.place(rect);
            self.placed = Some((rect, revision));
        }
        for (clip, mesh) in &self.meshes {
            painter
                .with_clip_rect(*clip)
                .add(Shape::Mesh(Arc::clone(mesh)));
        }
    }

    /// Tessellates the frame as the host would, then moves and scales it
    /// into `rect`.
    fn place(&self, rect: Rect) -> Vec<(Rect, Arc<Mesh>)> {
        let [host_width, _] = self.screen;
        let Some(font) = self.textures.get(&FONT).map(|(handle, _)| handle.id()) else {
            return Vec::new();
        };
        if host_width <= 0.0 || self.font_size.contains(&0) {
            return Vec::new();
        }
        let scale = rect.width() / host_width;
        let offset = rect.min.to_vec2();
        let shapes: Vec<ClippedShape> = self
            .items
            .iter()
            .filter_map(|item| {
                self.shape(&item.piece, font).map(|shape| ClippedShape {
                    clip_rect: item.clip,
                    shape,
                    transform_after_tessellation: item.transform,
                })
            })
            .collect();
        let mut tessellator = epaint::Tessellator::new(
            self.pixels_per_point,
            epaint::TessellationOptions::default(),
            self.font_size,
            Vec::new(),
        );
        tessellator
            .tessellate_shapes(shapes)
            .into_iter()
            .filter_map(|primitive| match primitive.primitive {
                epaint::Primitive::Mesh(mut mesh) => {
                    if mesh.texture_id == TextureId::default() {
                        mesh.texture_id = font;
                    }
                    for vertex in &mut mesh.vertices {
                        vertex.pos = Pos2::new(
                            vertex.pos.x * scale + offset.x,
                            vertex.pos.y * scale + offset.y,
                        );
                    }
                    let clip = Rect::from_min_max(
                        (primitive.clip_rect.min.to_vec2() * scale + offset).to_pos2(),
                        (primitive.clip_rect.max.to_vec2() * scale + offset).to_pos2(),
                    )
                    .intersect(rect);
                    Some((clip, Arc::new(mesh)))
                }
                epaint::Primitive::Callback(_) | epaint::Primitive::Clear(_) => None,
            })
            .collect()
    }

    /// One piece as an egui shape, with this computer's textures, or
    /// `None` when it names a layout this side does not have.
    fn shape(&self, piece: &Piece, font: TextureId) -> Option<Shape> {
        let texture = |key: u64| {
            if key == FONT {
                Some(font)
            } else {
                self.textures.get(&key).map(|(handle, _)| handle.id())
            }
        };
        Some(match piece {
            Piece::Rect {
                rect,
                corner_radius,
                fill,
                stroke,
                stroke_kind,
                round_to_pixels,
                blur_width,
                brush,
                angle,
            } => {
                let mut shape = RectShape::new(*rect, *corner_radius, *fill, *stroke, *stroke_kind);
                shape.round_to_pixels = *round_to_pixels;
                shape.blur_width = *blur_width;
                shape.angle = *angle;
                match brush {
                    Some((Some(PREVIEW_SLOT), _)) => match self.preview {
                        Some((id, dim)) => {
                            // The picture is sent top-down, whole.
                            shape.brush = Some(Arc::new(epaint::Brush {
                                fill_texture_id: id,
                                uv: Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            }));
                            shape.fill = if dim {
                                Color32::from_gray(80)
                            } else {
                                Color32::WHITE
                            };
                        }
                        None => shape.fill = Color32::from_gray(16),
                    },
                    Some((Some(key), uv)) => match texture(*key) {
                        Some(id) => {
                            shape.brush = Some(Arc::new(epaint::Brush {
                                fill_texture_id: id,
                                uv: *uv,
                            }));
                        }
                        // Not here yet: a dark fill until it is.
                        None => shape.fill = Color32::from_gray(24),
                    },
                    // A texture that does not travel.
                    Some((None, _)) => shape.fill = Color32::from_gray(16),
                    None => {}
                }
                Shape::Rect(shape)
            }
            Piece::Circle {
                center,
                radius,
                fill,
                stroke,
            } => Shape::Circle(CircleShape {
                center: *center,
                radius: *radius,
                fill: *fill,
                stroke: *stroke,
            }),
            Piece::Path {
                points,
                closed,
                fill,
                stroke,
                kind,
            } => Shape::Path(PathShape {
                points: points.clone(),
                closed: *closed,
                fill: *fill,
                stroke: PathStroke {
                    width: stroke.width,
                    color: epaint::ColorMode::Solid(stroke.color),
                    kind: *kind,
                },
            }),
            Piece::Text {
                pos,
                galley,
                underline,
                fallback_color,
                override_text_color,
                opacity_factor,
                angle,
            } => Shape::Text(TextShape {
                pos: *pos,
                galley: Arc::clone(self.galleys.get(galley)?),
                underline: *underline,
                fallback_color: *fallback_color,
                override_text_color: *override_text_color,
                opacity_factor: *opacity_factor,
                angle: *angle,
            }),
            Piece::Mesh {
                texture: key,
                indices,
                vertices,
            } => {
                let mesh = Mesh {
                    indices: indices.clone(),
                    vertices: vertices.clone(),
                    texture_id: match key {
                        Some(key) => texture(*key)?,
                        None => font,
                    },
                };
                if !mesh.is_valid() {
                    return None;
                }
                Shape::Mesh(Arc::new(mesh))
            }
        })
    }
}

/// Whether a shape's point, index and vertex counts are within
/// [`MAX_PIECE_POINTS`].
fn item_sized(item: &Item) -> bool {
    match &item.piece {
        Piece::Path { points, .. } => points.len() <= MAX_PIECE_POINTS,
        Piece::Mesh {
            indices, vertices, ..
        } => indices.len() <= 3 * MAX_PIECE_POINTS && vertices.len() <= MAX_PIECE_POINTS,
        Piece::Rect { .. } | Piece::Circle { .. } | Piece::Text { .. } => true,
    }
}

/// Whether a texture of `size` fits beside `others` pixels already held.
fn pixels_fit(others: usize, size: [usize; 2]) -> bool {
    size[0]
        .checked_mul(size[1])
        .and_then(|pixels| pixels.checked_add(others))
        .is_some_and(|total| total <= MAX_CANVAS_PIXELS)
}

/// Whether a layout from the host can be tessellated without reading past
/// its own meshes.
fn galley_valid(galley: &Galley) -> bool {
    galley.rows.iter().all(|row| {
        let mesh = &row.visuals.mesh;
        mesh.is_valid()
            && row.visuals.glyph_vertex_range.end <= mesh.vertices.len()
            && mesh.vertices.len() < 1 << 24
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    /// What one UI pass of a small window hands the stream.
    struct Pass {
        shapes: Vec<ClippedShape>,
        changes: Vec<(u64, ImageDelta)>,
        frees: Vec<u64>,
        pixels_per_point: f32,
    }

    /// One UI pass of a small window, as the host's egui makes it.
    fn pass(ctx: &egui::Context, text: &str) -> Pass {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ui.heading(text);
            ui.label("A label that stays the same");
            let _ = ui.button("Press");
            ui.painter()
                .circle_filled(Pos2::new(50.0, 250.0), 12.0, Color32::RED);
        });
        let pass = Pass {
            shapes: std::mem::take(&mut output.shapes),
            changes: changes_of(&output.textures_delta),
            frees: frees_of(&output.textures_delta),
            pixels_per_point: output.pixels_per_point,
        };
        output.textures_delta.clear();
        pass
    }

    /// A controller's egui after its first pass, its own textures handled.
    fn controller() -> egui::Context {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx
    }

    /// The encoder as the stream drives it, without its thread.
    fn job(ctx: &egui::Context, output: &Pass, generation: u64, start: bool) -> Job {
        Job {
            generation,
            start: start.then(|| Start {
                atlas: Arc::new(ctx.fonts(|fonts| fonts.image())),
                atlas_options: TextureOptions::LINEAR,
                shadow: HashMap::new(),
            }),
            shapes: output.shapes.clone(),
            changes: output.changes.clone(),
            frees: output.frees.clone(),
            pixels_per_point: output.pixels_per_point,
            screen: [400.0, 300.0],
            font_size: ctx.fonts(|fonts| fonts.font_image_resolution()),
            layout: ControlLayout::default(),
            preview: None,
            cursor: egui::CursorIcon::default(),
            ime: None,
        }
    }

    #[test]
    fn a_frame_survives_the_wire_and_draws_the_same_shapes_at_the_controller() -> Result<()> {
        let host = egui::Context::default();
        let output = pass(&host, "Strobe");
        let mut encoder = Encoder::default();
        let frames = encoder.frames(job(&host, &output, 1, true));
        assert_eq!(frames.len(), 1, "one frame carries a small window");
        let controller = controller();
        let mut canvas = Canvas::default();
        for (index, (frame, _)) in frames.into_iter().enumerate() {
            let body = encode(&frame).map_err(anyhow::Error::msg)?;
            let back = decode(&body).map_err(anyhow::Error::msg)?;
            assert!(back == frame, "the frame comes back as it went");
            canvas
                .apply(&controller, index as u64 + 1, back)
                .map_err(anyhow::Error::msg)?;
        }
        assert!(canvas.ready(), "the controller has a frame to draw");
        assert_eq!(canvas.screen(), [400.0, 300.0], "the host's size");
        let placed = canvas.place(Rect::from_min_size(
            Pos2::new(10.0, 20.0),
            egui::vec2(200.0, 150.0),
        ));
        assert!(!placed.is_empty(), "it tessellates to meshes");
        let inside = placed.iter().all(|(clip, mesh)| {
            mesh.vertices
                .iter()
                .all(|vertex| clip.expand(2.0).contains(vertex.pos) || !clip.is_positive())
        });
        assert!(
            inside,
            "every vertex lands in its clip, scaled by half and moved"
        );
        let text = canvas
            .items
            .iter()
            .filter(|item| matches!(item.piece, Piece::Text { .. }))
            .count();
        assert!(
            text >= 3,
            "the heading, the label and the button's text: {text}"
        );
        Ok(())
    }

    #[test]
    fn the_hosts_cursor_survives_the_wire_and_a_change_alone_is_sent() -> Result<()> {
        let host = egui::Context::default();
        let mut encoder = Encoder::default();
        let controller = controller();
        let mut canvas = Canvas::default();
        let mut revision = 0;
        let mut carry =
            |encoder: &mut Encoder, canvas: &mut Canvas, wanted: egui::CursorIcon, start: bool| {
                let output = pass(&host, "Strobe");
                let mut job = job(&host, &output, 1, start);
                job.cursor = wanted;
                let frames = encoder.frames(job);
                for (frame, _) in frames.iter() {
                    let body = encode(frame).map_err(anyhow::Error::msg)?;
                    let back = decode(&body).map_err(anyhow::Error::msg)?;
                    revision += 1;
                    canvas
                        .apply(&controller, revision, back)
                        .map_err(anyhow::Error::msg)?;
                }
                Ok::<usize, anyhow::Error>(frames.len())
            };
        carry(&mut encoder, &mut canvas, egui::CursorIcon::Text, true)?;
        assert_eq!(
            canvas.cursor(),
            egui::CursorIcon::Text,
            "the I-beam arrives with the first frame"
        );
        assert_eq!(
            carry(&mut encoder, &mut canvas, egui::CursorIcon::Text, false)?,
            0,
            "the same UI and cursor again is not sent"
        );
        assert_eq!(
            carry(
                &mut encoder,
                &mut canvas,
                egui::CursorIcon::PointingHand,
                false
            )?,
            1,
            "a new cursor over the same picture is a frame"
        );
        assert_eq!(canvas.cursor(), egui::CursorIcon::PointingHand, "the hand");
        let kept = encoder.keepalive();
        let (frame, _) = kept
            .first()
            .ok_or_else(|| anyhow::anyhow!("no keepalive"))?;
        assert_eq!(
            frame.cursor,
            egui::CursorIcon::PointingHand,
            "a keepalive does not reset it to an arrow"
        );
        Ok(())
    }

    #[test]
    fn a_coarser_controller_draws_the_font_atlas_with_mipmaps() {
        let sent = TextureOptions::LINEAR;
        assert_eq!(
            font_options_for(sent, 1.0, 1.0),
            sent,
            "the same scale is left as the host sent it"
        );
        assert_eq!(
            font_options_for(sent, 2.0, 1.0),
            sent,
            "a finer controller magnifies, which is already linear"
        );
        let shrunk = font_options_for(sent, 1.0, 1.5);
        assert_eq!(
            shrunk.mipmap_mode,
            Some(egui::TextureFilter::Linear),
            "a coarser one mipmaps"
        );
        assert_eq!(
            font_options_for(sent, f32::NAN, 1.5),
            sent,
            "an unknown scale changes nothing"
        );
    }

    #[test]
    fn the_hosts_text_caret_survives_the_wire_and_a_change_alone_is_sent() -> Result<()> {
        let host = egui::Context::default();
        let mut encoder = Encoder::default();
        let controller = controller();
        let mut canvas = Canvas::default();
        let mut revision = 0;
        let mut carry =
            |encoder: &mut Encoder, canvas: &mut Canvas, wanted: Option<[f32; 4]>, start: bool| {
                let output = pass(&host, "Strobe");
                let mut job = job(&host, &output, 1, start);
                job.ime = wanted;
                let frames = encoder.frames(job);
                for (frame, _) in frames.iter() {
                    let body = encode(frame).map_err(anyhow::Error::msg)?;
                    let back = decode(&body).map_err(anyhow::Error::msg)?;
                    revision += 1;
                    canvas
                        .apply(&controller, revision, back)
                        .map_err(anyhow::Error::msg)?;
                }
                Ok::<usize, anyhow::Error>(frames.len())
            };
        let caret = Some([10.0, 20.0, 11.0, 34.0]);
        carry(&mut encoder, &mut canvas, caret, true)?;
        assert_eq!(canvas.ime(), caret, "the caret arrives with the frame");
        assert_eq!(
            carry(&mut encoder, &mut canvas, caret, false)?,
            0,
            "the same caret again is not sent"
        );
        let moved = Some([30.0, 20.0, 31.0, 34.0]);
        assert_eq!(
            carry(&mut encoder, &mut canvas, moved, false)?,
            1,
            "a caret that moved is a frame"
        );
        assert_eq!(canvas.ime(), moved, "and arrives");
        assert_eq!(
            carry(&mut encoder, &mut canvas, None, false)?,
            1,
            "a field that lost focus is a frame too"
        );
        assert_eq!(canvas.ime(), None, "and the controller forgets the caret");
        Ok(())
    }

    #[test]
    fn an_unchanged_ui_sends_nothing_and_a_changed_label_sends_only_its_layout() -> Result<()> {
        let host = egui::Context::default();
        let first = pass(&host, "Strobe");
        let mut encoder = Encoder::default();
        let whole = encoder.frames(job(&host, &first, 1, true));
        let named = whole
            .iter()
            .map(|(frame, _)| frame.galleys.len())
            .sum::<usize>();
        assert!(named >= 3, "the first frame names every layout: {named}");
        let same = pass(&host, "Strobe");
        assert!(
            encoder.frames(job(&host, &same, 1, false)).is_empty(),
            "the same UI again is not sent"
        );
        let changed = pass(&host, "Strobe live");
        let frames = encoder.frames(job(&host, &changed, 1, false));
        assert_eq!(frames.len(), 1, "a change is one frame");
        let (frame, _) = frames.first().ok_or_else(|| anyhow::anyhow!("no frame"))?;
        assert!(!frame.reset, "it builds on the last");
        assert_eq!(frame.galleys.len(), 1, "only the changed heading is new");
        let small = encode(frame).map_err(anyhow::Error::msg)?.len();
        let mut big = 0;
        for (frame, _) in &whole {
            big += encode(frame).map_err(anyhow::Error::msg)?.len();
        }
        assert!(
            small * 4 < big,
            "a change costs a fraction of the whole: {small} of {big}"
        );
        Ok(())
    }

    #[test]
    fn a_frame_for_another_generation_waits_for_its_whole_frame() {
        let host = egui::Context::default();
        let output = pass(&host, "Strobe");
        let mut encoder = Encoder::default();
        assert!(
            encoder.frames(job(&host, &output, 3, false)).is_empty(),
            "nothing builds on a stream never started"
        );
        let frames = encoder.frames(job(&host, &output, 3, true));
        assert!(
            frames.first().is_some_and(|(frame, _)| frame.reset),
            "the whole frame starts it"
        );
    }

    /// A pass of a window with many still rows and one meter whose fill
    /// follows `level`, as a level meter does every frame.
    fn meter_pass(ctx: &egui::Context, level: f32, rows: usize) -> Pass {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            for row in 0..rows {
                ui.label(format!("Row {row}"));
            }
            ui.painter().rect_filled(
                Rect::from_min_size(Pos2::new(10.0, 280.0), egui::vec2(300.0 * level, 8.0)),
                0.0,
                Color32::GREEN,
            );
            ui.label("After the meter");
        });
        let pass = Pass {
            shapes: std::mem::take(&mut output.shapes),
            changes: changes_of(&output.textures_delta),
            frees: frees_of(&output.textures_delta),
            pixels_per_point: output.pixels_per_point,
        };
        output.textures_delta.clear();
        pass
    }

    /// Sends `frames` through the wire into `canvas`.
    fn deliver(
        controller: &egui::Context,
        canvas: &mut Canvas,
        frames: Vec<(Frame, ControlLayout)>,
    ) -> Result<usize> {
        let mut bytes = 0;
        for (index, (frame, _)) in frames.into_iter().enumerate() {
            let body = encode(&frame).map_err(anyhow::Error::msg)?;
            bytes += body.len();
            let back = decode(&body).map_err(anyhow::Error::msg)?;
            canvas
                .apply(controller, index as u64 + 1, back)
                .map_err(anyhow::Error::msg)?;
        }
        Ok(bytes)
    }

    #[test]
    fn a_moving_meter_sends_only_its_own_shape_and_the_controller_draws_the_same() -> Result<()> {
        let host = egui::Context::default();
        let controller = controller();
        let mut canvas = Canvas::default();
        let mut encoder = Encoder::default();
        let first = meter_pass(&host, 0.2, 12);
        let whole = deliver(
            &controller,
            &mut canvas,
            encoder.frames(job(&host, &first, 1, true)),
        )?;
        let moved = meter_pass(&host, 0.7, 12);
        let frames = encoder.frames(job(&host, &moved, 1, false));
        let patch = frames
            .last()
            .and_then(|(frame, _)| frame.shapes.as_ref())
            .ok_or_else(|| anyhow::anyhow!("the moved meter sends shapes"))?;
        assert!(
            matches!(patch, Shapes::Patch(changed) if changed.len() == 1),
            "one shape changed, so one goes: {patch:?}"
        );
        let small = deliver(&controller, &mut canvas, frames)?;
        assert!(
            small * 10 < whole,
            "the meter costs a sliver of the whole: {small} of {whole}"
        );
        assert!(
            canvas.items == encoder.last_shapes,
            "the controller has exactly the host's shapes after the patch"
        );
        // A row more: the shapes after it move along, and a splice says so.
        let longer = meter_pass(&host, 0.7, 13);
        let frames = encoder.frames(job(&host, &longer, 1, false));
        assert!(
            frames
                .last()
                .is_some_and(|(frame, _)| matches!(frame.shapes, Some(Shapes::Splice { .. }))),
            "a shape added in the middle is a splice"
        );
        deliver(&controller, &mut canvas, frames)?;
        assert!(
            canvas.items == encoder.last_shapes,
            "the controller has exactly the host's shapes after the splice"
        );
        Ok(())
    }

    #[test]
    fn a_layout_made_again_with_the_same_text_is_not_sent_again() -> Result<()> {
        let host = egui::Context::default();
        let first = pass(&host, "Strobe");
        let mut encoder = Encoder::default();
        encoder.frames(job(&host, &first, 1, true));
        // The same pass with every layout copied to a new address, as a
        // widget that lays its text out each frame makes it.
        let mut again = pass(&host, "Strobe");
        for clipped in &mut again.shapes {
            if let Shape::Text(text) = &mut clipped.shape {
                text.galley = Arc::new((*text.galley).clone());
            }
        }
        assert!(
            encoder.frames(job(&host, &again, 1, false)).is_empty(),
            "the same text at a new address changes nothing"
        );
        Ok(())
    }

    #[test]
    fn a_path_of_too_many_points_is_refused() -> Result<()> {
        let controller = controller();
        let mut canvas = Canvas::default();
        let item = |points: usize| Item {
            clip: Rect::EVERYTHING,
            transform: TSTransform::IDENTITY,
            piece: Piece::Path {
                points: vec![Pos2::ZERO; points],
                closed: false,
                fill: Color32::TRANSPARENT,
                stroke: Stroke::NONE,
                kind: StrokeKind::Middle,
            },
        };
        let frame = |points| Frame {
            shapes: Some(Shapes::All(vec![item(points)])),
            ..Frame::default()
        };
        assert!(
            canvas.apply(&controller, 1, frame(100)).is_ok(),
            "a small path is drawn"
        );
        assert!(
            canvas
                .apply(&controller, 2, frame(MAX_PIECE_POINTS + 1))
                .is_err(),
            "a path of a million points is refused"
        );
        Ok(())
    }

    #[test]
    fn a_patch_or_splice_past_the_shapes_is_refused() -> Result<()> {
        let host = egui::Context::default();
        let controller = controller();
        let mut canvas = Canvas::default();
        let mut encoder = Encoder::default();
        let first = meter_pass(&host, 0.2, 2);
        deliver(
            &controller,
            &mut canvas,
            encoder.frames(job(&host, &first, 1, true)),
        )?;
        let item = canvas
            .items
            .first()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("a shape"))?;
        let count = u32::try_from(canvas.items.len())?;
        let past = Frame {
            shapes: Some(Shapes::Patch(vec![(count, item.clone())])),
            ..Frame::default()
        };
        assert!(
            canvas.apply(&controller, 9, past).is_err(),
            "a patch past the last shape is refused"
        );
        let splice = Frame {
            shapes: Some(Shapes::Splice {
                start: count,
                remove: 1,
                insert: vec![item],
            }),
            ..Frame::default()
        };
        assert!(
            canvas.apply(&controller, 10, splice).is_err(),
            "a splice past the last shape is refused"
        );
        Ok(())
    }

    #[test]
    fn the_controller_refuses_what_would_read_past_its_textures() -> Result<()> {
        let controller = controller();
        let mut canvas = Canvas::default();
        let image = Arc::new(ColorImage::new([4, 4], vec![Color32::WHITE; 16]));
        let partial = Frame {
            textures: vec![(
                7,
                ImageDelta::partial(
                    [0, 0],
                    ImageData::Color(Arc::clone(&image)),
                    TextureOptions::LINEAR,
                ),
            )],
            ..Frame::default()
        };
        assert!(
            canvas.apply(&controller, 1, partial).is_err(),
            "a change to a texture never sent"
        );
        let whole = Frame {
            textures: vec![(
                7,
                ImageDelta::full(ImageData::Color(image), TextureOptions::LINEAR),
            )],
            ..Frame::default()
        };
        canvas
            .apply(&controller, 2, whole)
            .map_err(anyhow::Error::msg)?;
        let outside = Frame {
            textures: vec![(
                7,
                ImageDelta::partial(
                    [2, 2],
                    ImageData::Color(Arc::new(ColorImage::new([4, 4], vec![Color32::BLACK; 16]))),
                    TextureOptions::LINEAR,
                ),
            )],
            ..Frame::default()
        };
        assert!(
            canvas.apply(&controller, 3, outside).is_err(),
            "a change that spills out of its texture"
        );
        // An image whose size and pixels disagree, as a host could send.
        let honest = serde_json::to_string(&ColorImage::new([1, 1], vec![Color32::WHITE]))?;
        let lie: ColorImage = serde_json::from_str(&honest.replacen("[1,1]", "[100,100]", 1))?;
        assert_eq!(lie.resolution(), [100, 100], "the lie decodes");
        let lying = Frame {
            textures: vec![(
                8,
                ImageDelta::full(ImageData::Color(Arc::new(lie)), TextureOptions::LINEAR),
            )],
            ..Frame::default()
        };
        assert!(
            canvas.apply(&controller, 4, lying).is_err(),
            "an image whose pixels do not fill its size"
        );
        assert!(decode(&[0xde, 0xad]).is_err(), "garbage is not a frame");
        Ok(())
    }

    #[test]
    fn a_thumbnail_is_sent_when_a_shape_first_needs_it_and_then_not_again() {
        let host = egui::Context::default();
        let output = pass(&host, "Strobe");
        let mut encoder = Encoder::default();
        let mut start = job(&host, &output, 1, true);
        let picture = Arc::new(ColorImage::new([2, 2], vec![Color32::BLUE; 4]));
        if let Some(start) = start.start.as_mut() {
            start
                .shadow
                .insert(5, (Arc::clone(&picture), TextureOptions::LINEAR));
        }
        let frames = encoder.frames(start);
        let sent_early = frames
            .iter()
            .any(|(frame, _)| frame.textures.iter().any(|(key, _)| *key == 5));
        assert!(!sent_early, "a thumbnail nothing shows stays at the host");
        let mut with_picture = job(&host, &output, 1, false);
        with_picture.shapes.push(ClippedShape {
            clip_rect: Rect::EVERYTHING,
            transform_after_tessellation: TSTransform::IDENTITY,
            shape: Shape::image(
                TextureId::Managed(5),
                Rect::from_min_size(Pos2::ZERO, egui::vec2(20.0, 20.0)),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            ),
        });
        let frames = encoder.frames(with_picture);
        let sent = frames
            .iter()
            .filter(|(frame, _)| frame.textures.iter().any(|(key, _)| *key == 5))
            .count();
        assert_eq!(sent, 1, "sent with the frame that shows it");
        let mut again = job(&host, &output, 1, false);
        again.shapes.push(ClippedShape {
            clip_rect: Rect::EVERYTHING,
            transform_after_tessellation: TSTransform::IDENTITY,
            shape: Shape::image(
                TextureId::Managed(5),
                Rect::from_min_size(Pos2::new(5.0, 5.0), egui::vec2(20.0, 20.0)),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            ),
        });
        let frames = encoder.frames(again);
        assert!(
            frames
                .iter()
                .all(|(frame, _)| frame.textures.iter().all(|(key, _)| *key != 5)),
            "and not again"
        );
    }

    /// What the controller's egui holds for texture `key` after `canvas`
    /// applied frames to it: its own texture manager's changes replayed.
    fn held(ctx: &egui::Context, canvas: &Canvas, key: u64) -> Result<ColorImage> {
        let id = canvas
            .textures
            .get(&key)
            .map(|(handle, _)| handle.id())
            .ok_or_else(|| anyhow::anyhow!("the controller has no texture {key}"))?;
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        let mut image: Option<ColorImage> = None;
        for (set, changes) in &output.textures_delta.set {
            if *set != id {
                continue;
            }
            for change in changes {
                let ImageData::Color(part) = &change.image;
                match (&mut image, change.pos) {
                    (Some(whole), Some(pos)) => blit(whole, pos, part),
                    (slot, _) => *slot = Some((**part).clone()),
                }
            }
        }
        output.textures_delta.clear();
        image.ok_or_else(|| anyhow::anyhow!("no change reached texture {key}"))
    }

    #[test]
    fn a_texture_over_the_budget_goes_in_bands_that_each_fit_the_wire() -> Result<()> {
        let host = egui::Context::default();
        let output = pass(&host, "Strobe");
        // An atlas of noise, which deflate cannot shrink.
        let mut seed: u32 = 0x9e37_79b9;
        let pixels: Vec<Color32> = (0..2048 * 2048)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let [r, g, b, a] = seed.to_le_bytes();
                Color32::from_rgba_premultiplied(r, g, b, a)
            })
            .collect();
        let atlas = Arc::new(ColorImage::new([2048, 2048], pixels));
        let mut whole = job(&host, &output, 1, true);
        if let Some(start) = whole.start.as_mut() {
            start.atlas = Arc::clone(&atlas);
        }
        let mut encoder = Encoder::default();
        let frames = encoder.frames(whole);
        assert!(frames.len() > 4, "many frames: {}", frames.len());
        assert!(
            frames.first().is_some_and(|(frame, _)| frame.reset),
            "the first starts the stream"
        );
        let controller = controller();
        let mut canvas = Canvas::default();
        for (frame, _) in &frames {
            let body = encode(frame).map_err(anyhow::Error::msg)?;
            assert!(
                body.len() <= MAX_PAINT,
                "a frame of {} bytes is past the wire's {MAX_PAINT}",
                body.len()
            );
        }
        deliver(&controller, &mut canvas, frames)?;
        let held = held(&controller, &canvas, FONT)?;
        assert!(
            held.pixels() == atlas.pixels() && held.resolution() == atlas.resolution(),
            "the controller ends with the host's atlas"
        );
        Ok(())
    }

    #[test]
    fn a_partial_change_past_the_end_of_the_address_space_is_refused() -> Result<()> {
        let controller = controller();
        let mut canvas = Canvas::default();
        let image = Arc::new(ColorImage::new([4, 4], vec![Color32::WHITE; 16]));
        let whole = Frame {
            textures: vec![(
                7,
                ImageDelta::full(ImageData::Color(Arc::clone(&image)), TextureOptions::LINEAR),
            )],
            ..Frame::default()
        };
        canvas
            .apply(&controller, 1, whole)
            .map_err(anyhow::Error::msg)?;
        for pos in [[usize::MAX - 1, 0], [0, usize::MAX - 1]] {
            let wrapped = Frame {
                textures: vec![(
                    7,
                    ImageDelta::partial(
                        pos,
                        ImageData::Color(Arc::clone(&image)),
                        TextureOptions::LINEAR,
                    ),
                )],
                ..Frame::default()
            };
            assert!(
                canvas.apply(&controller, 2, wrapped).is_err(),
                "a position that wraps is outside the texture: {pos:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_font_change_folded_into_a_pending_whole_frame_still_reaches_the_controller() -> Result<()>
    {
        let host = egui::Context::default();
        let output = pass(&host, "Strobe");
        let mut whole = job(&host, &output, 1, true);
        let mut expected = whole
            .start
            .as_ref()
            .map(|start| (*start.atlas).clone())
            .ok_or_else(|| anyhow::anyhow!("a start"))?;
        let patch = Arc::new(ColorImage::new([2, 2], vec![Color32::RED; 4]));
        let mut later = job(&host, &output, 1, false);
        later.changes = vec![(
            FONT,
            ImageDelta::partial(
                [1, 1],
                ImageData::Color(Arc::clone(&patch)),
                TextureOptions::LINEAR,
            ),
        )];
        whole.then(later);
        blit(&mut expected, [1, 1], &patch);
        let mut encoder = Encoder::default();
        let controller = controller();
        let mut canvas = Canvas::default();
        deliver(&controller, &mut canvas, encoder.frames(whole))?;
        let held = held(&controller, &canvas, FONT)?;
        assert!(
            held.pixels() == expected.pixels(),
            "the atlas the controller ends with has the later change"
        );
        Ok(())
    }

    #[test]
    fn a_change_and_a_free_of_one_texture_in_one_frame_apply_in_egui_s_order() -> Result<()> {
        let controller = controller();
        let mut canvas = Canvas::default();
        let image = Arc::new(ColorImage::new([4, 4], vec![Color32::WHITE; 16]));
        let whole = Frame {
            textures: vec![(
                9,
                ImageDelta::full(ImageData::Color(Arc::clone(&image)), TextureOptions::LINEAR),
            )],
            ..Frame::default()
        };
        canvas
            .apply(&controller, 1, whole)
            .map_err(anyhow::Error::msg)?;
        let both = Frame {
            textures: vec![(
                9,
                ImageDelta::partial([0, 0], ImageData::Color(image), TextureOptions::LINEAR),
            )],
            frees: vec![9],
            ..Frame::default()
        };
        canvas
            .apply(&controller, 2, both)
            .map_err(anyhow::Error::msg)?;
        assert!(
            !canvas.textures.contains_key(&9),
            "the texture is freed after it was changed"
        );
        Ok(())
    }

    #[test]
    fn a_texture_that_does_not_travel_on_a_mesh_is_dropped_not_drawn_as_the_font() {
        let host = egui::Context::default();
        let output = pass(&host, "Strobe");
        let mut encoder = Encoder::default();
        encoder.frames(job(&host, &output, 1, true));
        let mut with_preview = job(&host, &output, 1, false);
        with_preview.changes.clear();
        with_preview.shapes.push(ClippedShape {
            clip_rect: Rect::EVERYTHING,
            transform_after_tessellation: TSTransform::IDENTITY,
            shape: Shape::mesh(Mesh::with_texture(TextureId::User(3))),
        });
        assert!(
            encoder.frames(with_preview).is_empty(),
            "a mesh of a user texture adds nothing the controller could draw"
        );
    }

    #[test]
    fn the_preview_keeps_its_slot_in_drawing_order_and_other_user_textures_still_do_not_travel()
    -> Result<()> {
        let host = egui::Context::default();
        let mut output = pass(&host, "Strobe");
        let uv = Rect::from_min_max(Pos2::new(0.0, 1.0), Pos2::new(1.0, 0.0));
        let at = |x: f32| Rect::from_min_size(Pos2::new(x, 40.0), egui::vec2(100.0, 60.0));
        let draw = |shape| ClippedShape {
            clip_rect: Rect::EVERYTHING,
            transform_after_tessellation: TSTransform::IDENTITY,
            shape,
        };
        let image = |texture, rect| Shape::image(texture, rect, uv, Color32::WHITE);
        output
            .shapes
            .push(draw(image(TextureId::User(7), at(10.0))));
        output
            .shapes
            .push(draw(image(TextureId::User(9), at(200.0))));
        output.shapes.push(draw(Shape::rect_filled(
            at(20.0),
            0.0,
            Color32::from_rgb(250, 20, 30),
        )));
        let mut encoder = Encoder::default();
        let mut with_preview = job(&host, &output, 1, true);
        with_preview.preview = Some(7);
        let frames = encoder.frames(with_preview);
        let Some(Shapes::All(items)) = frames.first().and_then(|(frame, _)| frame.shapes.clone())
        else {
            anyhow::bail!("a whole frame");
        };
        let slots: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                matches!(
                    &item.piece,
                    Piece::Rect {
                        brush: Some((Some(PREVIEW_SLOT), _)),
                        ..
                    }
                )
            })
            .map(|(at, _)| at)
            .collect();
        assert_eq!(slots.len(), 1, "the preview's texture is a slot, once");
        let others = items
            .iter()
            .filter(|item| {
                matches!(
                    &item.piece,
                    Piece::Rect {
                        brush: Some((None, _)),
                        ..
                    }
                )
            })
            .count();
        assert_eq!(others, 0, "another user texture still does not travel");

        let badge = items
            .iter()
            .position(|item| {
                matches!(&item.piece, Piece::Rect { fill, brush: None, .. }
                    if *fill == Color32::from_rgb(250, 20, 30))
            })
            .ok_or_else(|| anyhow::anyhow!("the badge travels"))?;
        assert!(
            slots[0] < badge,
            "the badge is after the preview: {slots:?} {badge}"
        );
        Ok(())
    }

    #[test]
    fn a_slot_draws_the_picture_when_given_one_dimmed_when_stalled_and_dark_without() -> Result<()>
    {
        let host = egui::Context::default();
        let controller = controller();
        let mut encoder = Encoder::default();
        let mut output = pass(&host, "Strobe");
        output.shapes.push(ClippedShape {
            clip_rect: Rect::EVERYTHING,
            transform_after_tessellation: TSTransform::IDENTITY,
            shape: Shape::Rect(
                RectShape::filled(
                    Rect::from_min_size(Pos2::new(10.0, 40.0), egui::vec2(100.0, 60.0)),
                    0.0,
                    Color32::WHITE,
                )
                .with_texture(TextureId::User(7), Rect::NOTHING),
            ),
        });
        let mut slot_job = job(&host, &output, 1, true);
        slot_job.preview = Some(7);
        let mut canvas = Canvas::default();
        for (frame, _) in encoder.frames(slot_job) {
            canvas
                .apply(&controller, 1, frame)
                .map_err(anyhow::Error::msg)?;
        }
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
        let picture = TextureId::User(41);
        let find = |canvas: &Canvas, colour: Color32| {
            canvas.place(rect).iter().any(|(_, mesh)| {
                mesh.texture_id == picture && mesh.vertices.iter().any(|v| v.color == colour)
            })
        };
        let dark = |canvas: &Canvas| {
            canvas.place(rect).iter().any(|(_, mesh)| {
                mesh.texture_id != picture
                    && mesh
                        .vertices
                        .iter()
                        .any(|v| v.color == Color32::from_gray(16))
            })
        };
        assert!(dark(&canvas), "no picture yet: a dark rectangle");
        canvas.set_preview(Some((picture, false)));
        assert!(
            find(&canvas, Color32::WHITE),
            "the picture, at full strength"
        );
        canvas.set_preview(Some((picture, true)));
        assert!(find(&canvas, Color32::from_gray(80)), "dimmed when stalled");
        canvas.set_preview(None);
        assert!(dark(&canvas), "off: dark again");
        Ok(())
    }
    #[test]
    fn a_change_to_what_the_meshes_were_placed_from_drops_the_placement() -> Result<()> {
        let controller = controller();
        let mut canvas = Canvas::default();
        let first = Frame {
            screen: [400.0, 300.0],
            pixels_per_point: 1.0,
            shapes: Some(Shapes::All(Vec::new())),
            ..Frame::default()
        };
        canvas
            .apply(&controller, 1, first)
            .map_err(anyhow::Error::msg)?;
        canvas.placed = Some((Rect::ZERO, 1));
        canvas
            .apply(&controller, 2, Frame::default())
            .map_err(anyhow::Error::msg)?;
        assert!(canvas.placed.is_some(), "an empty frame changes nothing");
        let rescaled = Frame {
            pixels_per_point: 2.0,
            ..Frame::default()
        };
        canvas
            .apply(&controller, 3, rescaled)
            .map_err(anyhow::Error::msg)?;
        assert!(
            canvas.placed.is_none(),
            "a new scale with no new shapes places again"
        );
        canvas.placed = Some((Rect::ZERO, 1));
        let freed = Frame {
            frees: vec![4],
            ..Frame::default()
        };
        canvas
            .apply(&controller, 4, freed)
            .map_err(anyhow::Error::msg)?;
        assert!(canvas.placed.is_none(), "a texture freed places again");
        Ok(())
    }

    #[test]
    fn the_controller_holds_bounded_layouts_and_pixels() -> Result<()> {
        assert!(pixels_fit(0, [8192, 4096]), "a big atlas fits alone");
        assert!(
            !pixels_fit(MAX_CANVAS_PIXELS, [1, 1]),
            "none fit beside a full canvas"
        );
        assert!(!pixels_fit(0, [usize::MAX, 2]), "a product that wraps");
        let host = egui::Context::default();
        let output = pass(&host, "Strobe");
        let galley = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Text(text) => Some(Arc::clone(&text.galley)),
                Shape::Noop
                | Shape::Vec(_)
                | Shape::Circle(_)
                | Shape::Ellipse(_)
                | Shape::LineSegment { .. }
                | Shape::Path(_)
                | Shape::Band(_)
                | Shape::Rect(_)
                | Shape::Mesh(_)
                | Shape::QuadraticBezier(_)
                | Shape::CubicBezier(_)
                | Shape::Callback(_)
                | Shape::Clear(_) => None,
            })
            .ok_or_else(|| anyhow::anyhow!("a text shape"))?;
        let many = Frame {
            galleys: (0..=MAX_CANVAS_GALLEYS as u32)
                .map(|id| (id, Arc::clone(&galley)))
                .collect(),
            ..Frame::default()
        };
        assert!(
            Canvas::default().apply(&controller(), 1, many).is_err(),
            "more layouts than a host keeps named is refused"
        );
        Ok(())
    }

    #[test]
    fn a_body_of_another_format_is_named_as_that_and_not_read() -> Result<()> {
        let mut body = encode(&Frame::default()).map_err(anyhow::Error::msg)?;
        assert!(decode(&body).is_ok(), "this format reads");
        body[0] = body[0].wrapping_add(1);
        assert!(
            matches!(decode(&body), Err(Undecodable::Format(host)) if host != FORMAT),
            "another format is refused as a different version"
        );
        assert!(
            matches!(decode(&[1]), Err(Undecodable::Bad(_))),
            "a stub is just damaged"
        );
        Ok(())
    }

    #[test]
    fn the_format_number_is_made_for_the_epaint_this_is_built_with() -> Result<()> {
        let lock = include_str!("../../../../Cargo.lock");
        let mut lines = lock.lines();
        let mut found = None;
        while let Some(line) = lines.next() {
            if line == "name = \"epaint\"" {
                found = lines.next().map(str::to_owned);
                break;
            }
        }
        assert_eq!(
            found.as_deref(),
            Some(format!("version = \"{EPAINT_VERSION}\"").as_str()),
            "egui's serialised types changed with epaint: bump FORMAT and EPAINT_VERSION (D874)"
        );
        Ok(())
    }

    #[test]
    fn frames_that_keep_failing_stop_the_encoder_until_the_controller_asks_again() {
        let worker = Worker {
            shared: Arc::new((Mutex::new(Slot::default()), Condvar::new())),
        };
        for _ in 0..MAX_STRIKES {
            assert!(!worker.stopped_at(7), "not yet");
            strike(&worker.shared.0, 7, "a frame is too big");
        }
        assert!(worker.stopped_at(7), "stopped at the generation it gave up");
        assert!(!worker.stopped_at(8), "a new ask starts again");
        assert_eq!(locked(&worker.shared.0).strikes, 0, "with a clean count");
        locked(&worker.shared.0).failed = true;
        assert!(worker.take_failed(), "a failed encode is noticed once");
        assert!(!worker.take_failed(), "and then not again");
    }

    #[test]
    fn rows_that_change_under_the_same_drawing_are_sent() -> Result<()> {
        let ctx = egui::Context::default();
        let first = pass(&ctx, "Same");
        let again = pass(&ctx, "Same");
        let mut encoder = Encoder::default();
        let _ = encoder.frames(job(&ctx, &first, 1, true));
        let _ = encoder.frames(job(&ctx, &again, 1, false));
        assert!(
            encoder.frames(job(&ctx, &again, 1, false)).is_empty(),
            "nothing changed"
        );
        let layout = ControlLayout {
            screen: [400.0, 300.0],
            rows: vec![strobe_remote::desktop::ControlRow {
                bank: 2,
                index: 0,
                rect: [0.1, 0.1, 0.5, 0.1],
                touch: false,
            }],
        };
        let mut moved = job(&ctx, &again, 1, false);
        moved.layout = layout.clone();
        let sent = encoder.frames(moved);
        let (_, carried) = sent
            .last()
            .ok_or_else(|| anyhow::anyhow!("the new rows went nowhere"))?;
        assert_eq!(*carried, layout, "with a frame to carry them");
        let mut same = job(&ctx, &again, 1, false);
        same.layout = layout;
        assert!(encoder.frames(same).is_empty(), "and only once");
        Ok(())
    }
}
