// ============================================================================
// Module:       strobe_remote::desktop
// Description:  Exclusive desktop-control lease, bounded UI inputs and latest
//               captured control-window frame, and the controls as data with
//               their edits, independent of any UI toolkit.
//
// Dependencies: serde, serde_json; std::sync; crate::ServerMessage
// ============================================================================

//! Full desktop access is off by default and separate from phone access.
//! One authenticated connection owns input at a time. Disconnect, revocation
//! and disabling release the lease and request an input reset on the app.
//!
//! The owner may also ask for the controls as data (D513): the host
//! publishes its banks of controls ([`SyncedBank`]) and the controller draws
//! them itself, sending back only what it changed ([`ControlEdit`]). Moving
//! a slider then costs a few bytes each way instead of a picture of the
//! window.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Maximum edge events queued, including text. Overflow releases control
/// instead of silently dropping a key or button release.
const QUEUE: usize = 128;
/// Largest capture dimension. Bounds CPU readback and decoded image memory.
pub const MAX_EDGE: u32 = 4096;
/// Largest encoded JPEG, before base64.
pub const MAX_JPEG: usize = 2 * 1024 * 1024;
/// Maximum JSON server frame, including base64 overhead.
pub const MAX_FRAME: usize = 3 * 1024 * 1024;
/// What a full desktop pairing's label starts with, in the approval
/// request and the paired list, so the operator can tell it from a phone.
pub const LABEL_PREFIX: &str = "Full desktop: ";
/// What a pairing made by trust file (D288) starts with, so the paired
/// list can say "trusted".
pub const TRUSTED_LABEL_PREFIX: &str = "Full desktop: trusted ";

/// Keyboard modifiers accompanying each input event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Modifiers {
    /// Alt / Option.
    pub alt: bool,
    /// Control.
    pub ctrl: bool,
    /// Shift.
    pub shift: bool,
    /// Command (on macOS).
    pub mac_cmd: bool,
}

/// Toolkit-independent inputs. Coordinates are normalized to the image,
/// so different controller DPI and letterboxing do not change the target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    /// Pointer position in the captured host window.
    Move {
        /// Horizontal fraction of the host window.
        x: f32,
        /// Vertical fraction of the host window.
        y: f32,
    },
    /// Pointer button 0 primary, 1 secondary, 2 middle, at this position.
    Button {
        /// Horizontal fraction of the host window.
        x: f32,
        /// Vertical fraction of the host window.
        y: f32,
        /// Primary, secondary or middle button (0, 1, 2).
        button: u8,
        /// Press rather than release.
        down: bool,
        /// Held modifier keys.
        modifiers: Modifiers,
    },
    /// Scroll in logical points.
    Scroll {
        /// Horizontal logical points.
        x: f32,
        /// Vertical logical points.
        y: f32,
        /// Held modifier keys.
        modifiers: Modifiers,
    },
    /// An egui key name; text is sent separately.
    Key {
        /// Stable toolkit key name.
        key: String,
        /// Press rather than release.
        down: bool,
        /// Held modifier keys.
        modifiers: Modifiers,
    },
    /// Committed Unicode text, including IME input.
    Text {
        /// Committed Unicode text.
        text: String,
    },
    /// Text being composed by an input method (L-22): the host shows it in
    /// the focused field, marked as unfinished, until a [`Input::Commit`]
    /// replaces it. Empty text clears it.
    Preedit {
        /// The composition so far.
        text: String,
    },
    /// The text an input method finished composing (L-22), replacing any
    /// [`Input::Preedit`] in the focused field.
    Commit {
        /// The finished text.
        text: String,
    },
    /// Clipboard paste into the focused host widget.
    Paste {
        /// Unicode clipboard text.
        text: String,
    },
    /// Release held inputs when the viewer loses focus.
    Reset {},
    /// Copy the focused widget's selection.
    Copy {},
    /// Cut the focused widget's selection.
    Cut {},
}

/// Largest scroll, in logical points, one event or a merged run may carry.
const SCROLL_LIMIT: f32 = 4096.0;

/// Validate before enqueueing, including nonfinite and oversized input.
pub fn valid_inputs(events: &[Input]) -> bool {
    let point = |x: f32, y: f32| {
        x.is_finite() && y.is_finite() && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)
    };
    !events.is_empty()
        && events.len() <= 32
        && events.iter().all(|event| match event {
            Input::Move { x, y } => point(*x, *y),
            Input::Button { x, y, button, .. } => point(*x, *y) && *button <= 2,
            Input::Scroll { x, y, .. } => {
                x.is_finite() && y.is_finite() && x.abs() <= SCROLL_LIMIT && y.abs() <= SCROLL_LIMIT
            }
            Input::Key { key, .. } => {
                !key.is_empty()
                    && key.len() <= 24
                    && key.bytes().all(|b| (0x21..=0x7e).contains(&b))
            }
            Input::Text { text } | Input::Paste { text } => {
                text.len() <= 2048 && !text.contains('\0')
            }
            Input::Preedit { text } | Input::Commit { text } => {
                text.len() <= 512 && !text.contains('\0')
            }
            Input::Reset {} | Input::Copy {} | Input::Cut {} => true,
        })
}

/// Most control edits in one message (D513).
pub const MAX_CONTROL_EDITS: usize = 32;

/// Most controls in one synced bank: an edit naming a later one is not a
/// control (D513).
pub const MAX_SYNCED_CONTROLS: usize = 256;

/// One change the controller made to a control it draws itself (D513):
/// the control's new target in its own units, as the host's
/// `ControlBank::set` takes it. No values is a bang's press.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlEdit {
    /// The bank, by the id the host gave it in `desktop_controls`.
    pub bank: u64,
    /// The control's place in that bank.
    pub index: u32,
    /// The new target, one value per component (at most three); none for
    /// a press.
    pub values: Vec<f32>,
}

/// Whether `edits` may be queued: 1 to [`MAX_CONTROL_EDITS`] of them, each
/// naming a control within [`MAX_SYNCED_CONTROLS`] with at most three
/// finite values.
pub fn valid_edits(edits: &[ControlEdit]) -> bool {
    !edits.is_empty()
        && edits.len() <= MAX_CONTROL_EDITS
        && edits.iter().all(|edit| {
            (edit.index as usize) < MAX_SYNCED_CONTROLS
                && edit.values.len() <= 3
                && edit.values.iter().all(|value| value.is_finite())
        })
}

/// One bank of controls as the host publishes it (D513): the playing
/// scene's, or the output's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncedBank {
    /// Changes whenever the controls themselves do (another scene, an
    /// edit to the scene), so an edit made against old controls is
    /// dropped rather than applied to whatever now sits at its index.
    pub id: u64,
    /// What the controller heads the bank with.
    pub title: String,
    /// The controls as `scene.json` entries. Sent the first time a
    /// connection sees this id, and left out after, when only values move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defs: Option<Vec<serde_json::Value>>,
    /// Every control's target, in order.
    pub values: Vec<[f32; 3]>,
}

/// Most control rows one picture places (D515).
pub const MAX_CONTROL_ROWS: usize = 512;

/// Where the host drew one control row in the picture that carries the
/// same revision (D515), so the controller can draw its own copy over it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRow {
    /// The bank, by the id the host gave it in `desktop_controls`.
    pub bank: u64,
    /// The control's place in that bank.
    pub index: u32,
    /// Left, top, width and height, as fractions of the picture.
    pub rect: [f32; 4],
    /// Drawn at the Controls page's scale rather than the side panel's.
    pub touch: bool,
}

/// Whether `rows` may be sent: at most [`MAX_CONTROL_ROWS`], each naming a
/// control within [`MAX_SYNCED_CONTROLS`] with a rectangle inside the
/// picture.
pub fn valid_rows(rows: &[ControlRow]) -> bool {
    rows.len() <= MAX_CONTROL_ROWS
        && rows.iter().all(|row| {
            let [x, y, w, h] = row.rect;
            (row.index as usize) < MAX_SYNCED_CONTROLS
                && row.rect.iter().all(|value| value.is_finite())
                && x >= 0.0
                && y >= 0.0
                && w > 0.0
                && h > 0.0
                && x + w <= 1.0 + 1e-3
                && y + h <= 1.0 + 1e-3
        })
}

/// Where one picture has its control rows, and the size of the window it
/// shows in the host's points (D515, D519). The controller lays its copies
/// out at that size and scales them as it scales the picture, so a row
/// drawn there fits the picture's row exactly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlLayout {
    /// The host's window, in its points.
    pub screen: [f32; 2],
    /// The rows drawn and visible.
    pub rows: Vec<ControlRow>,
}

impl ControlLayout {
    /// Whether it may be sent: a real window size, and [`valid_rows`].
    pub fn valid(&self) -> bool {
        self.screen
            .iter()
            .all(|edge| edge.is_finite() && *edge > 0.0 && *edge <= MAX_EDGE as f32)
            && valid_rows(&self.rows)
    }
}

/// What opens every binary paint frame on the wire (D870), before its
/// revision (eight bytes, little-endian) and the encoded body.
pub const PAINT_MAGIC: [u8; 4] = *b"SPF1";

/// The largest encoded body one paint frame may carry: it travels in one
/// WebSocket frame, which a controller reads up to [`MAX_FRAME`].
pub const MAX_PAINT: usize = MAX_FRAME - 1024;

/// How many paint frames may wait for a connection that is not reading,
/// and how many bytes in all. Past either, the queue is dropped and the
/// encoder starts again with a whole frame (D870): frames build on the
/// ones before them, so one cannot be dropped alone.
const PAINT_QUEUE: usize = 32;
const PAINT_BACKLOG: usize = 16 * 1024 * 1024;

/// One frame of the host's UI as drawing data (D870), ready to write.
#[derive(Clone, Debug)]
pub struct PaintFrame {
    /// Its revision, the one its rows go under.
    pub revision: u64,
    /// The whole binary message: [`PAINT_MAGIC`], the revision, the body.
    pub bytes: Arc<Vec<u8>>,
    /// Where it has its control rows (D515), for an owner that asked.
    pub layout: Option<Arc<crate::ServerMessage>>,
}

/// The revision and body of a binary paint message, if it is one.
pub fn read_paint(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let rest = bytes.strip_prefix(PAINT_MAGIC.as_slice())?;
    let (revision, body) = rest.split_first_chunk::<8>()?;
    Some((u64::from_le_bytes(*revision), body))
}

/// What opens every binary scene-preview message on the wire (D878), before
/// its revision (eight bytes, little-endian) and the JPEG. Where the preview
/// sits is not in it: the paint stream has a slot for it, in the host's own
/// drawing order, so what the host draws over its preview is over it on the
/// controller too.
pub const PREVIEW_MAGIC: [u8; 4] = *b"SPV1";

/// How long a drawn session waits on its socket while pictures or input
/// are moving: the most a published frame waits to be sent (D870).
pub const POLL_ACTIVE: Duration = Duration::from_millis(4);

/// How long it waits once nothing has moved for [`POLL_QUIET_AFTER`]: a
/// frame published into a quiet session waits this long at most, and an
/// idle session wakes sixty times a second, not two hundred and fifty
/// (L-22, D945). Inbound data never waits: a read returns when it comes.
pub const POLL_IDLE: Duration = Duration::from_millis(16);

/// How long without a picture that changed or input before the poll is
/// [`POLL_IDLE`].
pub const POLL_QUIET_AFTER: Duration = Duration::from_millis(500);

/// The largest body of a paint message that carries nothing: the host's
/// keepalive, sent once a second to say the picture is current. It does
/// not count as activity, or the idle poll would never be reached.
pub const KEEPALIVE_BYTES: usize = 96;

/// The socket wait for a drawn session that has been quiet for `quiet`.
pub fn poll_for(quiet: Duration) -> Duration {
    if quiet >= POLL_QUIET_AFTER {
        POLL_IDLE
    } else {
        POLL_ACTIVE
    }
}

/// The largest JPEG one preview message may carry. A 384-pixel picture at
/// quality 70 is a few tens of KiB; this is generous, and far below
/// [`MAX_FRAME`].
pub const MAX_PREVIEW: usize = 512 * 1024;

/// Writes a scene-preview message into `out` (cleared first), reusing its
/// buffer. `false`, with `out` empty, when the JPEG is not one a controller
/// would take.
pub fn write_preview(out: &mut Vec<u8>, revision: u64, jpeg: &[u8]) -> bool {
    out.clear();
    if jpeg.is_empty() || jpeg.len() > MAX_PREVIEW {
        return false;
    }
    out.extend_from_slice(&PREVIEW_MAGIC);
    out.extend_from_slice(&revision.to_le_bytes());
    out.extend_from_slice(jpeg);
    true
}

/// The revision and JPEG of a binary preview message, if it is one and every
/// part of it is in bounds: a wrong magic, a short header, or a JPEG that is
/// empty, too big or does not start as one is refused.
pub fn read_preview(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let rest = bytes.strip_prefix(PREVIEW_MAGIC.as_slice())?;
    let (revision, jpeg) = rest.split_first_chunk::<8>()?;
    (!jpeg.is_empty() && jpeg.len() <= MAX_PREVIEW && jpeg.starts_with(&[0xFF, 0xD8]))
        .then_some((u64::from_le_bytes(*revision), jpeg))
}

/// What wakes a drawn session's thread (L-22): the host publishing a
/// frame for it, or its reader thread handing it a message. The thread
/// waits on this rather than polling its socket, so an idle session sleeps
/// until something happens and a frame published is sent at once.
#[derive(Debug, Default)]
pub struct Wake {
    woken: Mutex<bool>,
    wake: Condvar,
    /// How many waits have returned, for measuring an idle session.
    waits: AtomicU64,
}

impl Wake {
    /// Wakes the waiting thread, or makes its next wait return at once.
    pub fn notify(&self) {
        *self.woken.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_one();
    }

    /// Waits until [`Wake::notify`] or `timeout`, whichever is first.
    /// Returns whether it was woken.
    pub fn wait(&self, timeout: Duration) -> bool {
        let woken = self.woken.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut woken, _) = self
            .wake
            .wait_timeout_while(woken, timeout, |woken| !*woken)
            .unwrap_or_else(PoisonError::into_inner);
        self.waits.fetch_add(1, Ordering::Relaxed);
        std::mem::take(&mut *woken)
    }

    /// How many times the thread has woken, by a notify or a timeout.
    pub fn waits(&self) -> u64 {
        self.waits.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Default)]
struct State {
    /// The owner's session thread, woken when something is published for
    /// it (L-22).
    wake: Option<Arc<Wake>>,
    enabled: bool,
    owner: Option<u64>,
    inputs: VecDeque<Input>,
    reset: bool,
    revision: u64,
    frame: Option<Arc<crate::ServerMessage>>,
    /// Where the frame of the same revision has its control rows (D515).
    layout: Option<Arc<crate::ServerMessage>>,
    clipboard: Option<(u64, Arc<crate::ServerMessage>)>,
    clipboard_revision: u64,
    /// The owner asked for the controls as data (D513).
    controls_wanted: bool,
    /// The latest published banks, every one with its definitions.
    controls: Option<Arc<Vec<SyncedBank>>>,
    controls_revision: u64,
    edits: VecDeque<ControlEdit>,
    /// The owner asked for the UI as drawing data (D870) rather than as
    /// pictures.
    paint_wanted: bool,
    /// Paint frames waiting for the owner's connection, in order.
    paint: VecDeque<PaintFrame>,
    paint_bytes: usize,
    /// Moves whenever the frames already sent cannot be built on (a new
    /// owner, a new request, a dropped queue): the encoder then starts
    /// again with a whole frame.
    paint_generation: u64,
    /// The control rows last sent beside a paint frame: a frame whose rows
    /// are the same goes without them, and the controller keeps the last
    /// (D871). `None` until rows go, and again whenever the stream starts
    /// over.
    paint_layout: Option<ControlLayout>,
    /// The owner asked for the scene preview (D878). It is sent only while
    /// the UI goes as drawing data too: a picture of the window carries
    /// the preview itself.
    preview_asked: bool,
    /// The newest preview JPEG: one slot the encoder overwrites, never a
    /// queue, so a slow connection cannot hold up the paint frames.
    preview: Vec<u8>,
    /// Moves with every new picture or keep-alive.
    preview_revision: u64,
}

impl State {
    /// Wakes the owner's session thread, if it asked to be.
    fn wake_owner(&self) {
        if let Some(wake) = &self.wake {
            wake.notify();
        }
    }

    /// Drops the waiting paint frames and has the encoder start again.
    fn restart_paint(&mut self) {
        self.paint.clear();
        self.paint_bytes = 0;
        self.paint_generation = self.paint_generation.wrapping_add(1);
        self.paint_layout = None;
    }

    /// Forgets everything the last owner had: its queued input and edits,
    /// the frame and controls published for it, and its wish for them.
    fn clear_owner(&mut self) {
        self.owner = None;
        self.wake = None;
        self.inputs.clear();
        self.frame = None;
        self.layout = None;
        self.clipboard = None;
        self.reset = true;
        self.controls_wanted = false;
        self.controls = None;
        self.edits.clear();
        self.paint_wanted = false;
        self.preview_asked = false;
        self.preview.clear();
        self.restart_paint();
    }
}

/// Shared desktop bridge. All operations are short and never perform I/O.
#[derive(Clone, Debug, Default)]
pub struct Desktop(Arc<Mutex<State>>);

impl Desktop {
    /// Whether the host's local full-desktop switch is enabled.
    pub fn enabled(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .enabled
    }
    /// Explicit local opt-in. Disabling discards queued inputs and frames.
    pub fn enable(&self, enabled: bool) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.enabled = enabled;
        if !enabled {
            state.clear_owner();
        }
    }

    /// Grant one connection exclusive input; never steal another lease.
    pub fn acquire(&self, connection: u64) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.enabled || state.owner.is_some_and(|owner| owner != connection) {
            return false;
        }
        state.owner = Some(connection);
        true
    }

    /// Drop the connection's lease and release its held input on the app.
    pub fn release(&self, connection: u64) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner == Some(connection) {
            state.clear_owner();
        }
    }

    /// Has `wake` notified whenever something is published for the owner,
    /// `connection`, until it lets go (L-22). Refused for anyone else.
    pub fn set_wake(&self, connection: u64, wake: Arc<Wake>) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner != Some(connection) {
            return false;
        }
        state.wake = Some(wake);
        true
    }

    /// How many times the owner's session thread has woken (a notify or a
    /// timeout), for measuring what an idle session costs.
    pub fn wake_count(&self) -> Option<u64> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.wake.as_ref().map(|wake| wake.waits())
    }

    /// Whether this connection still owns desktop access.
    pub fn owns(&self, connection: u64) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).owner == Some(connection)
    }

    /// Whether the host should capture a frame.
    pub fn active(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .owner
            .is_some()
    }

    /// Submit a validated batch. Overflow fails closed, releasing held input.
    ///
    /// A pointer move that follows another move replaces it: only the latest
    /// position matters to the host's next pass, and a controller moving its
    /// mouse while the host's frame is held up (a scene compiling) would
    /// otherwise fill the queue with positions and lose the lease. Every
    /// other event, a button or key edge above all, keeps its own slot.
    pub fn submit(&self, connection: u64, events: Vec<Input>) -> bool {
        if !valid_inputs(&events) {
            return false;
        }
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.enabled || state.owner != Some(connection) {
            return false;
        }
        for event in events {
            if matches!(event, Input::Move { .. })
                && let Some(last @ Input::Move { .. }) = state.inputs.back_mut()
            {
                *last = event;
                continue;
            }
            if let Input::Scroll { x, y, modifiers } = &event
                && let Some(Input::Scroll {
                    x: lx,
                    y: ly,
                    modifiers: lm,
                }) = state.inputs.back_mut()
                && lm == modifiers
            {
                // D916: a run of wheel events with the same modifiers is one
                // scroll of their sum, within the bound `valid_inputs` allows.
                *lx = (*lx + x).clamp(-SCROLL_LIMIT, SCROLL_LIMIT);
                *ly = (*ly + y).clamp(-SCROLL_LIMIT, SCROLL_LIMIT);
                continue;
            }
            if state.inputs.len() >= QUEUE {
                state.clear_owner();
                return false;
            }
            state.inputs.push_back(event);
        }
        true
    }

    /// Drain on the app thread. Reset precedes events from a new owner.
    pub fn drain(&self, out: &mut Vec<Input>) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if std::mem::take(&mut state.reset) {
            out.push(Input::Reset {});
        }
        out.extend(state.inputs.drain(..));
    }

    /// Publish only the latest image; slow readers never accumulate frames.
    pub fn publish(&self, size: [u32; 2], jpeg: String) {
        self.publish_with_rows(size, jpeg, ControlLayout::default());
    }

    /// As [`Self::publish`], with where the picture has its control rows
    /// (D515). The rows go to an owner that asked for the controls, under
    /// the frame's revision; rows that are not valid are not sent.
    pub fn publish_with_rows(&self, size: [u32; 2], jpeg: String, layout: ControlLayout) {
        if size.contains(&0)
            || size.iter().any(|edge| *edge > MAX_EDGE)
            || jpeg.len() > MAX_FRAME - 1024
        {
            return;
        }
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner.is_none() {
            return;
        }
        state.revision = state.revision.saturating_add(1);
        state.layout =
            (state.controls_wanted && layout.valid() && !layout.rows.is_empty()).then(|| {
                Arc::new(crate::ServerMessage::DesktopLayout {
                    revision: state.revision,
                    screen: layout.screen,
                    rows: layout.rows,
                })
            });
        state.frame = Some(Arc::new(crate::ServerMessage::DesktopFrame {
            revision: state.revision,
            size,
            jpeg,
        }));
    }

    /// Where the latest frame has its control rows, under its revision.
    pub fn layout(&self) -> Option<(u64, Arc<crate::ServerMessage>)> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .layout
            .as_ref()
            .map(|layout| (state.revision, Arc::clone(layout)))
    }

    /// Report capture failure to the owner instead of leaving a stale image
    /// interactive. The controller closes and releases its lease.
    pub fn capture_failed(&self, reason: &str) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner.is_none() {
            return;
        }
        state.revision = state.revision.saturating_add(1);
        state.layout = None;
        state.frame = Some(Arc::new(crate::ServerMessage::error(
            crate::ErrorCode::Unavailable,
            reason,
        )));
    }

    /// Latest frame and revision; image bytes are shared rather than copied.
    pub fn frame(&self) -> Option<(u64, Arc<crate::ServerMessage>)> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .frame
            .as_ref()
            .map(|frame| (state.revision, Arc::clone(frame)))
    }

    /// Forward only text explicitly copied by a host UI widget. Never reads
    /// the host OS clipboard; bounded separately from the window stream.
    pub fn copy_text(&self, text: &str) {
        if text.len() > 64 * 1024 {
            return;
        }
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner.is_none() {
            return;
        }
        state.wake_owner();
        state.clipboard_revision = state.clipboard_revision.saturating_add(1);
        state.clipboard = Some((
            state.clipboard_revision,
            Arc::new(crate::ServerMessage::DesktopClipboard {
                text: text.to_owned(),
            }),
        ));
    }

    /// Latest explicitly copied text, shared with the lease holder.
    pub fn clipboard(&self) -> Option<(u64, Arc<crate::ServerMessage>)> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clipboard
            .clone()
    }

    /// The owner asks for the controls as data, to draw them itself
    /// (D513). Anyone else is refused.
    pub fn want_controls(&self, connection: u64) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.enabled || state.owner != Some(connection) {
            return false;
        }
        state.controls_wanted = true;
        state.paint_layout = None;
        true
    }

    /// Whether the host should publish its controls: an owner asked.
    pub fn controls_wanted(&self) -> bool {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.owner.is_some() && state.controls_wanted
    }

    /// Publishes the banks as they are now, each with its definitions; a
    /// connection leaves out the ones it has already sent.
    pub fn publish_controls(&self, banks: Vec<SyncedBank>) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner.is_none() || !state.controls_wanted {
            return;
        }
        state.controls_revision = state.controls_revision.saturating_add(1);
        state.controls = Some(Arc::new(banks));
        state.wake_owner();
    }

    /// The latest published banks and their revision.
    pub fn controls(&self) -> Option<(u64, Arc<Vec<SyncedBank>>)> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .controls
            .as_ref()
            .map(|banks| (state.controls_revision, Arc::clone(banks)))
    }

    /// Queues the owner's control edits. A new value for a control whose
    /// last one the app has yet to take replaces it, as a pointer move
    /// does; a press keeps its own slot. Overflow fails closed, as input
    /// does.
    pub fn submit_controls(&self, connection: u64, edits: Vec<ControlEdit>) -> bool {
        if !valid_edits(&edits) {
            return false;
        }
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.enabled || state.owner != Some(connection) || !state.controls_wanted {
            return false;
        }
        for edit in edits {
            if !edit.values.is_empty()
                && let Some(queued) = state.edits.iter_mut().find(|queued| {
                    !queued.values.is_empty()
                        && queued.bank == edit.bank
                        && queued.index == edit.index
                })
            {
                *queued = edit;
                continue;
            }
            if state.edits.len() >= QUEUE {
                state.clear_owner();
                return false;
            }
            state.edits.push_back(edit);
        }
        true
    }

    /// The owner asks for the UI as drawing data (D870). The pictures stop,
    /// and the next paint frame is a whole one. Anyone else is refused.
    pub fn want_paint(&self, connection: u64) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.enabled || state.owner != Some(connection) {
            return false;
        }
        state.paint_wanted = true;
        state.frame = None;
        state.restart_paint();
        true
    }

    /// The generation to encode for, while an owner wants paint frames.
    pub fn paint_generation(&self) -> Option<u64> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (state.owner.is_some() && state.paint_wanted).then_some(state.paint_generation)
    }

    /// Queues one encoded paint frame made for `generation`, with where it
    /// has its control rows. Refused (`false`) when the generation moved,
    /// so the encoder starts again; a frame too big for the wire, or a
    /// queue the connection is not draining, moves it.
    pub fn publish_paint(&self, generation: u64, body: &[u8], layout: ControlLayout) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner.is_none() || !state.paint_wanted || state.paint_generation != generation {
            return false;
        }
        if body.len() > MAX_PAINT {
            state.restart_paint();
            return false;
        }
        state.revision = state.revision.saturating_add(1);
        let revision = state.revision;
        let mut bytes = Vec::with_capacity(PAINT_MAGIC.len() + 8 + body.len());
        bytes.extend_from_slice(&PAINT_MAGIC);
        bytes.extend_from_slice(&revision.to_le_bytes());
        bytes.extend_from_slice(body);
        // Rows go when they differ from the last sent: a frame with the
        // same rows leaves the controller on the last ones (D871), and rows
        // that are gone go once, empty, so none stay drawn.
        let changed = match &state.paint_layout {
            Some(sent) => *sent != layout,
            // The first after a restart goes even when empty: the
            // controller may still carry the old stream's rows, and an
            // empty layout is what clears them.
            None => true,
        };
        let layout = (state.controls_wanted && layout.valid() && changed).then(|| {
            state.paint_layout = Some(layout.clone());
            Arc::new(crate::ServerMessage::DesktopLayout {
                revision,
                screen: layout.screen,
                rows: layout.rows,
            })
        });
        state.paint_bytes += bytes.len();
        state.paint.push_back(PaintFrame {
            revision,
            bytes: Arc::new(bytes),
            layout,
        });
        if state.paint.len() > PAINT_QUEUE || state.paint_bytes > PAINT_BACKLOG {
            state.restart_paint();
            return false;
        }
        state.wake_owner();
        true
    }

    /// Takes the paint frames waiting for `connection`, in order.
    pub fn take_paint(&self, connection: u64, out: &mut Vec<PaintFrame>) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner != Some(connection) {
            return;
        }
        state.paint_bytes = 0;
        out.extend(state.paint.drain(..));
    }

    /// The owner asks for the scene preview, or stops it (D878). Anyone
    /// else is refused. The next one goes out whole, with its place.
    pub fn want_preview(&self, connection: u64, on: bool) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.enabled || state.owner != Some(connection) {
            return false;
        }
        state.preview_asked = on;
        if !on {
            state.preview.clear();
        }
        state.preview_revision = state.preview_revision.wrapping_add(1);
        true
    }

    /// Whether the host should make scene previews: an owner asked for
    /// them and takes the UI as drawing data (D878). Otherwise the host
    /// sends nothing and keeps its preview out of the way (D514).
    pub fn preview_wanted(&self) -> bool {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.owner.is_some() && state.paint_wanted && state.preview_asked
    }

    /// Replaces the waiting preview with `jpeg`, copied into a buffer kept
    /// for it (nothing is allocated once it has grown). Refused when no
    /// owner wants one, or the picture is not one a controller would take.
    pub fn publish_preview(&self, jpeg: &[u8]) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner.is_none()
            || !state.paint_wanted
            || !state.preview_asked
            || jpeg.is_empty()
            || jpeg.len() > MAX_PREVIEW
        {
            return false;
        }
        state.preview.clear();
        state.preview.extend_from_slice(jpeg);
        state.preview_revision = state.preview_revision.wrapping_add(1);
        state.wake_owner();
        true
    }

    /// Sends the picture already waiting again, as new: the preview did
    /// not change, and a controller dims one it has not heard from for
    /// two seconds (D878).
    pub fn repeat_preview(&self) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.preview.is_empty() {
            state.preview_revision = state.preview_revision.wrapping_add(1);
            state.wake_owner();
        }
    }

    /// Builds the preview message for `connection` into `out`, when it is
    /// the owner's, wanted, placed, and newer than `seen`; then `seen` is
    /// that revision. Never waits behind paint frames, which have their own
    /// queue.
    pub fn take_preview(&self, connection: u64, seen: &mut Option<u64>, out: &mut Vec<u8>) -> bool {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.owner != Some(connection)
            || !state.paint_wanted
            || !state.preview_asked
            || *seen == Some(state.preview_revision)
        {
            return false;
        }
        if write_preview(out, state.preview_revision, &state.preview) {
            *seen = Some(state.preview_revision);
            true
        } else {
            false
        }
    }

    /// Takes the queued control edits, on the app thread.
    pub fn drain_controls(&self, out: &mut Vec<ControlEdit>) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        out.extend(state.edits.drain(..));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn composition_text_is_bounded_like_other_text() {
        let text = |n: usize| "あ".repeat(n);
        assert!(
            valid_inputs(&[Input::Preedit { text: text(100) }]),
            "a composition of 300 bytes"
        );
        assert!(
            valid_inputs(&[Input::Preedit {
                text: String::new()
            }]),
            "an empty one clears it"
        );
        assert!(
            !valid_inputs(&[Input::Commit { text: text(200) }]),
            "600 bytes is more than a composition"
        );
        assert!(
            !valid_inputs(&[Input::Commit {
                text: "a\0b".to_string()
            }]),
            "no NUL"
        );
    }

    #[test]
    fn a_quiet_drawn_session_polls_slowly_and_a_busy_one_fast() {
        assert_eq!(poll_for(Duration::ZERO), POLL_ACTIVE, "just now");
        assert_eq!(
            poll_for(POLL_QUIET_AFTER - Duration::from_millis(1)),
            POLL_ACTIVE,
            "not yet quiet"
        );
        assert_eq!(poll_for(POLL_QUIET_AFTER), POLL_IDLE, "quiet");
        let wakeups = |poll: Duration| Duration::from_secs(1).as_millis() / poll.as_millis();
        assert!(
            wakeups(POLL_IDLE) * 3 < wakeups(POLL_ACTIVE),
            "an idle session wakes a third as often or less"
        );
    }

    use super::*;

    fn set(bank: u64, index: u32, value: f32) -> ControlEdit {
        ControlEdit {
            bank,
            index,
            values: vec![value],
        }
    }

    fn bank(id: u64) -> SyncedBank {
        SyncedBank {
            id,
            title: "Scene".into(),
            defs: Some(Vec::new()),
            values: vec![[0.5; 3]],
        }
    }

    #[test]
    fn controls_go_only_to_the_owner_that_asked_and_end_with_its_lease() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "owner");
        assert!(!desktop.want_controls(2), "not the owner");
        desktop.publish_controls(vec![bank(1)]);
        assert!(
            desktop.controls().is_none() && !desktop.controls_wanted(),
            "nothing is published before the owner asks"
        );
        assert!(
            !desktop.submit_controls(1, vec![set(1, 0, 0.1)]),
            "edits before asking are refused"
        );
        assert!(desktop.want_controls(1), "the owner asks");
        desktop.publish_controls(vec![bank(1)]);
        assert!(
            desktop
                .controls()
                .is_some_and(|(_, banks)| banks.len() == 1),
            "published"
        );
        assert!(
            !desktop.submit_controls(2, vec![set(1, 0, 0.1)]),
            "another connection's edits are refused"
        );
        assert!(
            desktop.submit_controls(1, vec![set(1, 0, 0.1)]),
            "owner's edit"
        );
        desktop.release(1);
        let mut edits = Vec::new();
        desktop.drain_controls(&mut edits);
        assert!(
            edits.is_empty() && desktop.controls().is_none() && !desktop.controls_wanted(),
            "the lease's end takes its edits, its controls and its wish with it"
        );
        assert!(desktop.acquire(2), "the next owner");
        assert!(!desktop.controls_wanted(), "the next owner asks for itself");
    }

    #[test]
    fn rows_go_with_their_frame_only_to_an_owner_that_asked_for_the_controls() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "owner");
        let row = ControlRow {
            bank: 1,
            index: 0,
            rect: [0.1, 0.1, 0.5, 0.05],
            touch: true,
        };
        let layout = |rows: Vec<ControlRow>, screen: [f32; 2]| ControlLayout { screen, rows };
        desktop.publish_with_rows([8, 8], "jpeg".into(), layout(vec![row.clone()], [8.0, 8.0]));
        assert!(desktop.layout().is_none(), "not asked: no rows");
        assert!(desktop.want_controls(1), "asks");
        desktop.publish_with_rows([8, 8], "jpeg".into(), layout(vec![row.clone()], [8.0, 8.0]));
        let frame = desktop.frame().map(|(revision, _)| revision);
        let sent = desktop.layout().map(|(revision, _)| revision);
        assert!(
            frame.is_some() && sent == frame,
            "the rows under the frame's revision"
        );
        let outside = ControlRow {
            rect: [0.9, 0.1, 0.5, 0.05],
            ..row.clone()
        };
        desktop.publish_with_rows([8, 8], "jpeg".into(), layout(vec![outside], [8.0, 8.0]));
        assert!(
            desktop.layout().is_none() && desktop.frame().is_some(),
            "rows outside the picture are not sent; the frame still is"
        );
        desktop.publish_with_rows([8, 8], "jpeg".into(), layout(vec![row], [0.0, 8.0]));
        assert!(
            desktop.layout().is_none(),
            "nor rows of a window with no size (D519)"
        );
    }

    #[test]
    fn a_newer_value_replaces_an_untaken_one_and_presses_keep_their_slots() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1) && desktop.want_controls(1), "owner asks");
        let press = ControlEdit {
            bank: 1,
            index: 3,
            values: Vec::new(),
        };
        assert!(
            desktop.submit_controls(
                1,
                vec![
                    set(1, 0, 0.1),
                    press.clone(),
                    set(1, 0, 0.2),
                    set(2, 0, 0.9)
                ]
            ),
            "queued"
        );
        assert!(
            desktop.submit_controls(1, vec![press.clone(), set(1, 0, 0.3)]),
            "queued"
        );
        let mut edits = Vec::new();
        desktop.drain_controls(&mut edits);
        assert_eq!(
            edits,
            vec![set(1, 0, 0.3), press.clone(), set(2, 0, 0.9), press],
            "the slider's latest value in its first slot, another bank's kept, both presses"
        );
    }

    #[test]
    fn access_is_explicit_exclusive_and_resets_on_release() {
        let desktop = Desktop::default();
        assert!(!desktop.acquire(1), "off by default");
        desktop.enable(true);
        assert!(desktop.acquire(1), "first controller");
        assert!(!desktop.acquire(2), "exclusive");
        assert!(
            !desktop.submit(2, vec![Input::Reset {}]),
            "nonowner refused"
        );
        assert!(
            desktop.submit(
                1,
                vec![Input::Text {
                    text: "shader".into()
                }]
            ),
            "owner queued"
        );
        desktop.release(1);
        let mut events = Vec::new();
        desktop.drain(&mut events);
        assert_eq!(
            events,
            vec![Input::Reset {}],
            "discard queued work and release input"
        );
        assert!(desktop.acquire(2), "next controller");
        desktop.enable(false);
        assert!(!desktop.owns(2) && !desktop.active(), "kill switch");
    }

    #[test]
    fn pointer_moves_while_the_host_is_busy_do_not_cost_the_lease() {
        // The host drains once per control frame; a scene compile holds that
        // for a second or more. A controller moving its mouse meanwhile sends
        // a batch of moves every 150 ms, and each used to take a queue slot,
        // so the lease was dropped and the session closed for no lost edge.
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        let at = |n: usize| {
            let x = n as f32 / 1000.0;
            Input::Move { x, y: 1.0 - x }
        };
        let press = Input::Button {
            x: 0.5,
            y: 0.5,
            button: 0,
            down: true,
            modifiers: Modifiers::default(),
        };
        for batch in 0..20 {
            let mut events: Vec<Input> = (0..32).map(|i| at(batch * 32 + i)).collect();
            if batch == 10
                && let Some(slot) = events.get_mut(16)
            {
                *slot = press.clone();
            }
            assert!(
                desktop.submit(1, events),
                "batch {batch}: moves never fill the queue"
            );
        }
        assert!(desktop.owns(1), "the lease is kept");
        let mut out = Vec::new();
        desktop.drain(&mut out);
        assert_eq!(
            out,
            vec![at(335), press, at(639)],
            "each run of moves is its last position, and the button keeps its place"
        );
    }

    #[test]
    fn a_scroll_burst_is_summed_and_never_fills_the_queue() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        let wheel = |y: f32, shift: bool| Input::Scroll {
            x: 0.0,
            y,
            modifiers: Modifiers {
                shift,
                ..Modifiers::default()
            },
        };
        for _ in 0..500 {
            assert!(desktop.submit(1, vec![wheel(10.0, false)]), "scroll kept");
        }
        assert!(desktop.submit(1, vec![wheel(1.0, true)]), "other modifiers");
        for _ in 0..2000 {
            assert!(desktop.submit(1, vec![wheel(10.0, true)]), "clamped run");
        }
        let mut out = Vec::new();
        desktop.drain(&mut out);
        assert_eq!(out.len(), 2, "two runs, two events: {out:?}");
        assert!(
            matches!(&out[0], Input::Scroll { y, .. } if (*y - 4096.0).abs() < 0.01),
            "sum clamped: {out:?}"
        );
    }

    #[test]
    fn overflow_and_invalid_input_cannot_stick_a_key() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        for _ in 0..4 {
            assert!(
                desktop.submit(1, vec![Input::Reset {}; 32]),
                "bounded batch"
            );
        }
        assert!(
            !desktop.submit(1, vec![Input::Reset {}]),
            "full releases lease"
        );
        assert!(!desktop.active(), "released");
        assert!(
            !valid_inputs(&[Input::Move {
                x: f32::NAN,
                y: 0.0
            }]),
            "nonfinite"
        );
        assert!(
            !valid_inputs(&[Input::Button {
                x: 0.0,
                y: 0.0,
                button: 9,
                down: true,
                modifiers: Modifiers::default()
            }]),
            "unknown button"
        );
        assert!(
            !valid_inputs(&[Input::Text {
                text: "x".repeat(2049)
            }]),
            "text bound"
        );
    }

    #[test]
    fn paint_frames_go_in_order_to_the_owner_and_a_stalled_queue_starts_again() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        assert!(!desktop.want_paint(2), "only the owner asks");
        assert_eq!(desktop.paint_generation(), None, "nobody asked yet");
        assert!(desktop.want_paint(1), "the owner asks");
        assert!(desktop.paint_generation().is_some(), "a generation opens");
        let generation = desktop.paint_generation().unwrap_or_default();
        assert!(
            desktop.publish_paint(generation, b"one", ControlLayout::default()),
            "first"
        );
        assert!(
            desktop.publish_paint(generation, b"two", ControlLayout::default()),
            "second"
        );
        assert!(
            !desktop.publish_paint(generation.wrapping_add(9), b"x", ControlLayout::default()),
            "a frame for another generation is refused"
        );
        let mut out = Vec::new();
        desktop.take_paint(2, &mut out);
        assert!(out.is_empty(), "nobody else takes them");
        desktop.take_paint(1, &mut out);
        let bodies: Vec<_> = out
            .iter()
            .filter_map(|frame| read_paint(&frame.bytes).map(|(rev, body)| (rev, body.to_vec())))
            .collect();
        assert_eq!(bodies.len(), 2, "both, readable");
        assert!(
            bodies
                .first()
                .zip(bodies.get(1))
                .is_some_and(|(a, b)| a.0 < b.0 && a.1 == b"one" && b.1 == b"two"),
            "in order, each under its own revision"
        );
        // Nobody drains: past the queue's bound the frames go, and the
        // generation moves so the encoder sends a whole frame next.
        let mut refused = false;
        for _ in 0..=PAINT_QUEUE {
            refused |= !desktop.publish_paint(generation, b"frame", ControlLayout::default());
        }
        assert!(refused, "a stalled queue refuses");
        assert_ne!(
            desktop.paint_generation(),
            Some(generation),
            "and asks for a whole frame"
        );
        out.clear();
        desktop.take_paint(1, &mut out);
        assert!(out.is_empty(), "the stale frames are gone");
        desktop.release(1);
        assert_eq!(
            desktop.paint_generation(),
            None,
            "the wish ends with the lease"
        );
    }
    #[test]
    fn paint_frames_carry_their_rows_only_when_the_rows_change() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        assert!(desktop.want_paint(1), "paint");
        assert!(desktop.want_controls(1), "controls");
        let generation = desktop.paint_generation().unwrap_or_default();
        let rows = |left: f32| ControlLayout {
            screen: [800.0, 600.0],
            rows: vec![ControlRow {
                bank: 1,
                index: 0,
                rect: [left, 0.1, 0.2, 0.05],
                touch: false,
            }],
        };
        let empty = ControlLayout {
            screen: [800.0, 600.0],
            rows: Vec::new(),
        };
        for layout in [
            empty.clone(),
            rows(0.1),
            rows(0.1),
            ControlLayout::default(),
            rows(0.1),
            rows(0.3),
            empty.clone(),
            empty,
        ] {
            assert!(desktop.publish_paint(generation, b"f", layout), "published");
        }
        let mut out = Vec::new();
        desktop.take_paint(1, &mut out);
        let carried: Vec<bool> = out.iter().map(|frame| frame.layout.is_some()).collect();
        assert_eq!(
            carried,
            [true, true, false, false, false, true, true, false],
            "the first valid layout goes even empty; then only a change, the rows leaving included"
        );
        // A new generation starts over: its first rows go again.
        assert!(desktop.want_paint(1), "paint again");
        let generation = desktop.paint_generation().unwrap_or_default();
        assert!(
            desktop.publish_paint(generation, b"f", rows(0.3)),
            "published"
        );
        out.clear();
        desktop.take_paint(1, &mut out);
        assert!(
            out.first().is_some_and(|frame| frame.layout.is_some()),
            "a whole frame brings its rows"
        );
    }

    #[test]
    fn a_restarted_stream_sends_its_first_layout_even_when_it_has_no_rows() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        assert!(desktop.want_paint(1), "paint");
        assert!(desktop.want_controls(1), "controls");
        let generation = desktop.paint_generation().unwrap_or_default();
        let with_rows = ControlLayout {
            screen: [800.0, 600.0],
            rows: vec![ControlRow {
                bank: 1,
                index: 0,
                rect: [0.1, 0.1, 0.2, 0.05],
                touch: false,
            }],
        };
        assert!(
            desktop.publish_paint(generation, b"f", with_rows),
            "published"
        );
        assert!(desktop.want_paint(1), "the stream restarts");
        let generation = desktop.paint_generation().unwrap_or_default();
        let empty = ControlLayout {
            screen: [800.0, 600.0],
            rows: Vec::new(),
        };
        assert!(desktop.publish_paint(generation, b"f", empty), "published");
        let mut out = Vec::new();
        desktop.take_paint(1, &mut out);
        assert!(
            out.last().is_some_and(|frame| frame.layout.is_some()),
            "the empty layout clears the rows the controller still carries"
        );
    }

    /// A stand-in JPEG: the two start-of-image bytes and some body.
    fn jpeg(tag: u8) -> Vec<u8> {
        vec![0xFF, 0xD8, tag, tag, 0xFF, 0xD9]
    }

    #[test]
    fn a_preview_message_round_trips_and_a_bad_one_is_refused() {
        let mut bytes = Vec::new();
        assert!(write_preview(&mut bytes, 77, &jpeg(3)), "written");
        assert_eq!(&bytes[..4], b"SPV1", "its own magic");
        assert_eq!(
            read_preview(&bytes),
            Some((77, jpeg(3).as_slice())),
            "revision and picture come back"
        );
        // A wrong magic, and a paint frame's.
        let mut wrong = bytes.clone();
        wrong[0] = b'X';
        assert!(read_preview(&wrong).is_none(), "wrong magic");
        let mut paint = bytes.clone();
        paint[..4].copy_from_slice(&PAINT_MAGIC);
        assert!(read_preview(&paint).is_none(), "a paint frame is not one");
        // Bad lengths: every prefix short of a picture, and an empty or
        // oversized one.
        for length in 0..bytes.len() - jpeg(3).len() {
            assert!(
                read_preview(&bytes[..length]).is_none(),
                "{length} bytes is a short header"
            );
        }
        let header = bytes.len() - jpeg(3).len();
        assert!(read_preview(&bytes[..header]).is_none(), "no picture");
        let mut huge = bytes[..header].to_vec();
        huge.extend_from_slice(&[0xFF, 0xD8]);
        huge.resize(header + MAX_PREVIEW + 1, 0);
        assert!(read_preview(&huge).is_none(), "a picture over the limit");
        let mut not_jpeg = bytes[..header].to_vec();
        not_jpeg.extend_from_slice(b"GIF89a");
        assert!(read_preview(&not_jpeg).is_none(), "not a JPEG");
        assert!(!write_preview(&mut bytes, 1, &[]), "no picture");
        assert!(bytes.is_empty(), "nothing is left half written");
        assert!(
            !write_preview(&mut bytes, 1, &[0xFF; MAX_PREVIEW + 1]),
            "over the limit"
        );
    }

    #[test]
    fn the_host_sends_no_preview_unless_the_owner_asked_and_takes_the_drawing() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        assert!(!desktop.publish_preview(&jpeg(1)), "nobody asked");
        assert!(!desktop.preview_wanted(), "not wanted");
        assert!(!desktop.want_preview(2, true), "only the owner asks");
        assert!(desktop.want_preview(1, true), "the owner asks");
        assert!(
            !desktop.preview_wanted(),
            "a picture of the window carries the preview itself: wanted only with the drawing"
        );
        assert!(desktop.want_paint(1), "the drawing");
        assert!(desktop.preview_wanted(), "now wanted");
        assert!(desktop.publish_preview(&jpeg(1)), "published");
        let (mut seen, mut out) = (None, Vec::new());
        assert!(!desktop.take_preview(2, &mut seen, &mut out), "not theirs");
        assert!(desktop.take_preview(1, &mut seen, &mut out), "the owner's");
        assert!(
            !desktop.take_preview(1, &mut seen, &mut out),
            "the same picture is not sent twice"
        );
        assert!(desktop.want_preview(1, false), "turned off");
        assert!(!desktop.preview_wanted(), "no longer wanted");
        assert!(!desktop.publish_preview(&jpeg(2)), "refused while off");
        assert!(
            !desktop.take_preview(1, &mut seen, &mut out),
            "nothing goes while it is off"
        );
        desktop.release(1);
        assert!(!desktop.preview_wanted(), "a new lease starts without it");
    }

    #[test]
    fn the_newest_preview_wins_and_never_waits_behind_paint_frames() {
        let desktop = Desktop::default();
        desktop.enable(true);
        assert!(desktop.acquire(1), "lease");
        assert!(desktop.want_paint(1), "drawing");
        assert!(desktop.want_preview(1, true), "preview");
        let generation = desktop.paint_generation().unwrap_or_default();
        assert!(
            desktop.publish_paint(generation, b"one", ControlLayout::default()),
            "a paint frame is queued"
        );
        // A thousand previews while the connection is not reading.
        for tag in 0..=255_u8 {
            for _ in 0..4 {
                assert!(desktop.publish_preview(&jpeg(tag)), "published");
            }
        }
        assert!(
            desktop.publish_paint(generation, b"two", ControlLayout::default()),
            "the paint queue was not touched by them"
        );
        let mut frames = Vec::new();
        desktop.take_paint(1, &mut frames);
        assert_eq!(frames.len(), 2, "both paint frames are waiting, in order");
        let (mut seen, mut out) = (None, Vec::new());
        assert!(desktop.take_preview(1, &mut seen, &mut out), "taken");
        assert_eq!(
            read_preview(&out).map(|(_, picture)| picture.to_vec()),
            Some(jpeg(255)),
            "only the newest is left"
        );
        // The buffer it was built in is reused, not made again.
        let capacity = out.capacity();
        assert!(desktop.publish_preview(&jpeg(9)), "another");
        assert!(desktop.take_preview(1, &mut seen, &mut out), "taken");
        assert_eq!(out.capacity(), capacity, "no new allocation");
        // A keep-alive sends the picture again, unchanged.
        desktop.repeat_preview();
        assert!(desktop.take_preview(1, &mut seen, &mut out), "kept alive");
    }
}
