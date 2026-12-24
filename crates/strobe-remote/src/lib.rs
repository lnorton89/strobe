// ============================================================================
// Module:       strobe_remote (library crate root)
// Description:  Strobe's LAN show remote: the versioned protocol, the
//               app-thread bridge, pairing and paired clients, and the
//               opt-in listener that serves the controller page.
//
// Dependencies: serde, serde_json, getrandom, sha2, sha1, hmac, log
// ============================================================================

//! Typed protocol shared by Strobe's LAN remote server and its clients, and
//! the server itself.
//!
//! - The **protocol** (this file): allowlisted, versioned messages. Phone
//!   commands never carry files, scripts or settings. The separately
//!   approved desktop extension carries UI input, including editor text,
//!   rather than direct filesystem or script RPC. Unknown message types
//!   and commands fail deserialization instead of being ignored (D236).
//! - The **bridge** ([`bridge`], D232): the bounded queue and revisioned
//!   snapshot where a network thread meets the app's event-loop thread. The
//!   listener never calls renderer or playlist objects; the app runs each
//!   command on its own thread through its ordinary command path.
//! - **Pairing** ([`pairing`]), **paired clients** ([`clients`]) and their
//!   **secrets** ([`secret`]) (D251).
//! - The **performance feed** ([`perf`], D567): one sample a second of the
//!   host's frame timing, for a controller that asks (a phone too, D766).
//! - The **show surface** ([`show`], D763): the lists a phone browses (cues,
//!   scenes, presets, favourites, macros), the live numbers, and the
//!   actions that take an argument; plus the output preview (D765) and the
//!   host list for the picker (D764).
//! - **Discovery** ([`discovery`], D468): a host with the remote on answers
//!   a LAN broadcast, so a controller can list it instead of typing it.
//! - The **listener** ([`server`], D250, D252, D253): opt-in, bound to a
//!   chosen private address, serving one embedded page and one WebSocket on
//!   threads of its own.
//!
//! This is a plain-HTTP LAN remote for trusted networks. The page is an
//! installable web app (D517), but a phone's browser runs its worker and
//! offers the install only in a secure context, which means the operator's
//! HTTPS proxy (D258); real phones are still to be tested (backlog L-07).

pub mod bridge;
pub mod client;
pub mod clients;
pub mod desktop;
pub mod discovery;
pub mod pairing;
pub mod perf;
pub mod secret;
pub mod server;
pub mod show;
pub mod tap;
pub mod trust;

use serde::{Deserialize, Serialize};

/// Current wire-protocol version.
pub const PROTOCOL_VERSION: u16 = 1;

/// Maximum request identifier length accepted by adapters.
pub const MAX_REQUEST_ID_LEN: usize = 64;

/// Maximum human-readable error length emitted to clients.
pub const MAX_ERROR_LEN: usize = 160;

/// The oldest client protocol version this server still speaks.
pub const MIN_PROTOCOL_VERSION: u16 = 1;

/// The largest client message [`decode_client`] reads, in bytes. Every
/// message is a few dozen bytes; anything near this is not a client.
pub const MAX_MESSAGE_BYTES: usize = 4096;

/// The message of the `invalid_request` a host sends for a client message it
/// cannot decode, such as a type it does not know. Every host so far sends
/// exactly this text, so a controller that asked for something an older host
/// lacks (D513, D567) can tell that answer from any other `invalid_request`.
pub const NOT_UNDERSTOOD: &str = "that message was not understood";

/// The longest pairing code or token accepted, in bytes.
pub const MAX_SECRET_LEN: usize = 128;

/// The longest device name a phone may give, in bytes (D469).
pub const MAX_DEVICE_NAME: usize = 32;

/// Whether `name` may name a phone in a request (D469): 1 to
/// [`MAX_DEVICE_NAME`] bytes of ASCII letters, digits, spaces, `.`, `_`,
/// `-` and `'`, not starting or ending with a space. Plain, so it prints
/// the same in the desktop's list, its log and the paired-clients file.
pub fn valid_device_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_DEVICE_NAME
        && name.trim() == name
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'.' | b'_' | b'-' | b'\''))
}

/// A client-to-server message. Adapters must enforce a small frame-size limit
/// before deserializing and must authenticate every command after pairing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMessage {
    /// Start a protocol session and negotiate its version.
    Hello {
        /// Client's supported protocol version.
        protocol_version: u16,
    },
    /// Ask to pair this phone or tablet with no code (D469): the desktop
    /// shows the request, with this name, the device's kind and its
    /// address, and Approve and Deny.
    RequestPair {
        /// What the person called this device ([`valid_device_name`]).
        name: String,
    },
    /// Exchange the short-lived pairing code shown by the desktop app.
    /// Kept so the version 1 message still parses (D236); the desktop no
    /// longer shows a code (D469), so it finds nothing open.
    Pair {
        /// One-time code; never log this field.
        code: String,
    },
    /// Pair for full desktop input, with a separately labelled host approval.
    PairDesktop {
        /// One-use code; host full desktop access must also be enabled.
        code: String,
    },
    /// Authenticate a previously paired client on a new connection.
    ///
    /// Adapters must compare this token in constant time where practical,
    /// never log it, and accept it only in the message body (never a URL).
    Authenticate {
        /// Opaque per-client bearer token.
        token: String,
    },
    /// Request one allowlisted show-control operation.
    Command {
        /// Caller-generated id used to correlate the result.
        request_id: String,
        /// The operation to execute.
        command: RemoteCommand,
        /// When the client made the gesture, in milliseconds on its own
        /// monotonic clock (a phone's `performance.now()`), for a command
        /// whose meaning is in its timing, today a tap of tempo (L-18).
        /// The host takes differences between these, never the value
        /// itself, so Wi-Fi jitter does not bend the tempo.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_ms: Option<f64>,
    },
    /// Keep a connection alive without requesting any state change.
    ///
    /// An empty struct, not a unit variant: serde's `deny_unknown_fields`
    /// does not apply to a unit variant of an internally tagged enum, so
    /// `Ping` would accept `{"type":"ping","anything":...}`.
    Ping {},
    /// Request exclusive control of the desktop UI. Requires the host's
    /// separate full-desktop switch as well as ordinary pairing.
    DesktopOpen {},
    /// Ordered UI events, applied only by the exclusive desktop controller.
    DesktopInput {
        /// A bounded batch of pointer, keyboard and text events.
        events: Vec<desktop::Input>,
    },
    /// Ask to pair for full desktop control with no code (D468): the host
    /// shows the request with Approve and Deny. Requires the host's
    /// full-desktop switch, like `pair_desktop`.
    RequestDesktop {
        /// The controller's name (letters, digits, `.`, `_`, `-`), shown
        /// in the host's request with the connection's address.
        name: String,
    },
    /// Venue mode (D288): ask to pair for full desktop control by proving
    /// knowledge of the host's trust file instead of waiting for an
    /// approval. The host answers `trust_challenge`.
    TrustStart {
        /// A name for this controller (letters, digits, `.`, `_`, `-`),
        /// shown in the host's list and bound into the proof.
        controller_id: String,
    },
    /// The proof for the outstanding challenge: 64 hex digits, never the
    /// secret itself (see [`trust`]).
    TrustProof {
        /// HMAC-SHA256 over the challenge, the host, the controller id and
        /// the protocol context, as hex.
        response: String,
    },
    /// The desktop lease holder asks for the host's controls as data, to
    /// draw them itself (D513). The host answers with `desktop_controls`;
    /// a host from before D513 answers `invalid_request`, and the
    /// controller carries on with the window alone.
    DesktopControlsOpen {},
    /// The desktop lease holder asks for the host's UI as drawing data
    /// (D870): the host stops sending pictures and sends binary paint
    /// frames instead, the first a whole one. Asking again starts again
    /// with a whole frame. A host from before D870 answers
    /// `invalid_request`, and the controller keeps the pictures.
    DesktopPaintOpen {},
    /// The desktop lease holder asks for the host's live scene preview
    /// (`on`), or stops it (D878). While it is on, and the UI goes as
    /// drawing data, the host sends a small JPEG of its output a few times
    /// a second as a binary message ([`desktop::PREVIEW_MAGIC`]); the paint
    /// stream cannot carry the GL texture itself, and holds the preview's
    /// place in the host's drawing order. A host from before D878 answers
    /// `invalid_request`, and the controller shows no preview.
    DesktopPreview {
        /// Whether the preview is wanted.
        on: bool,
    },
    /// Changes the controller made to controls it draws itself (D513).
    DesktopControl {
        /// A bounded batch, applied in order.
        edits: Vec<desktop::ControlEdit>,
    },
    /// A desktop controller asks for the live performance feed (D567). The
    /// host answers with `perf` once a second; a host from before D567
    /// answers `invalid_request`, and the controller goes without.
    PerfOpen {},
    /// Stop the performance feed on this connection.
    PerfClose {},
    /// Ask for the show surface (D763): the host answers with `show` now
    /// and whenever its lists change, and `live` at the state rate. A host
    /// from before D763 answers `invalid_request`, and the page carries on
    /// with version 1's controls.
    ShowOpen {},
    /// Request one action that takes an argument (D763), answered with a
    /// `command_result` like a `command`.
    Act {
        /// Caller-generated id used to correlate the result.
        request_id: String,
        /// The action.
        act: show::Act,
    },
    /// Ask for the output preview (D765): small JPEG frames a few times a
    /// second while open.
    PreviewOpen {},
    /// Stop the preview on this connection.
    PreviewClose {},
    /// Ask for the other Strobes this host finds on the LAN (D764): the
    /// host answers with `hosts` now and whenever the list changes.
    HostsOpen {},
    /// Ask for the pictures of these library scenes (D767), at most
    /// [`show::MAX_THUMBS`] indices into the last `show`'s scenes. Each is
    /// answered with a `thumb` once the host has it.
    Thumbs {
        /// Indices into the scene list.
        indices: Vec<u32>,
    },
}

/// Commands intentionally exposed to a paired phone or tablet.
///
/// Scene loading, filesystem access, arbitrary scripts, shader editing and
/// configuration changes are excluded from the remote-control surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteCommand {
    /// Load the next library scene when no playlist is active, or advance the
    /// playlist when one is active.
    NextScene,
    /// Load the previous library scene when no playlist is active, or move to
    /// the previous cue when supported by the active playlist.
    PrevScene,
    /// Toggle hold/resume on an active playlist.
    ToggleHold,
    /// Hold the cue; already held stays held. A phone sends this or
    /// `HoldOff` by the state it shows, so two phones, or a tap delivered
    /// late, cannot undo each other (D941).
    HoldOn,
    /// Release the hold; not held stays not held.
    HoldOff,
    /// Restart the current playlist cue.
    RestartCue,
    /// Add the standard 30 seconds to the current cue.
    ExtendCue,
    /// Skip to the next playlist section.
    SkipSection,
    /// Toggle output blackout immediately.
    ToggleBlackout,
    /// Black out the output; already black stays black. A phone that lost
    /// its connection cannot know the current state, so it sends this
    /// rather than a toggle that could bring the output back.
    BlackoutOn,
    /// Bring the output back; already showing stays showing.
    BlackoutOff,
    /// Register a tap-tempo event.
    TapTempo,
}

impl RemoteCommand {
    /// Every command a remote may send.
    pub const ALL: [Self; 12] = [
        Self::NextScene,
        Self::PrevScene,
        Self::ToggleHold,
        Self::HoldOn,
        Self::HoldOff,
        Self::RestartCue,
        Self::ExtendCue,
        Self::SkipSection,
        Self::ToggleBlackout,
        Self::BlackoutOn,
        Self::BlackoutOff,
        Self::TapTempo,
    ];

    /// The command's wire name, which is also the app's command id
    /// (`strobe_app`'s `CommandId::id`), so a remote command runs through
    /// the same path as a key, a pad or an OSC message.
    pub fn id(self) -> &'static str {
        match self {
            Self::NextScene => "next_scene",
            Self::PrevScene => "prev_scene",
            Self::ToggleHold => "toggle_hold",
            Self::HoldOn => "hold_on",
            Self::HoldOff => "hold_off",
            Self::RestartCue => "restart_cue",
            Self::ExtendCue => "extend_cue",
            Self::SkipSection => "skip_section",
            Self::ToggleBlackout => "toggle_blackout",
            Self::BlackoutOn => "blackout_on",
            Self::BlackoutOff => "blackout_off",
            Self::TapTempo => "tap_tempo",
        }
    }
}

/// A server-to-client message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerMessage {
    /// Server protocol and pairing state.
    Hello {
        /// Server's supported protocol version.
        protocol_version: u16,
        /// Whether this connection has been paired.
        paired: bool,
    },
    /// Pairing completed; the token must be delivered only over the protected
    /// pairing exchange and stored by the client as securely as the platform
    /// allows. Adapters must never put it in a URL or log.
    Paired {
        /// Opaque identifier used to revoke this client on the desktop.
        client_id: String,
        /// High-entropy bearer token. Send it only in an authenticated channel.
        token: String,
    },
    /// A previously paired client has authenticated successfully.
    Authenticated {
        /// Stable identifier for the paired client.
        client_id: String,
    },
    /// Complete current-state snapshot, sent on connect and resynchronization.
    State {
        /// Monotonically increasing revision for stale-update detection.
        revision: u64,
        /// Current scene or cue label, if one is active.
        current: Option<String>,
        /// Next scene or cue label, if known.
        next: Option<String>,
        /// The next cue's note, when the playlist gave it one (P-15). Absent
        /// from the message when there is none, so protocol version 1's
        /// bytes are unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_note: Option<String>,
        /// Remaining cue duration in milliseconds; absent without a timed cue.
        remaining_ms: Option<u64>,
        /// Whether the active playlist is held.
        held: bool,
        /// Whether output is blacked out.
        blackout: bool,
        /// Whether the scene is paused on a frame (D1342). Absent from the
        /// message while it runs, as `next_note` is, so protocol version
        /// 1's bytes are unchanged.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        paused: bool,
        /// Whether the output window is visible.
        output_visible: bool,
        /// Short audio input status suitable for a small screen.
        audio_status: AudioStatus,
    },
    /// Acknowledgment for a command request.
    CommandResult {
        /// The request identifier supplied by the client.
        request_id: String,
        /// Whether the app accepted the command for execution.
        accepted: bool,
        /// Short reason when the command was rejected.
        reason: Option<String>,
    },
    /// A bounded, user-safe protocol error.
    Error {
        /// Stable machine-readable code.
        code: ErrorCode,
        /// Short human-readable explanation.
        message: String,
    },
    /// Response to a ping (an empty struct, for the reason on `Ping`).
    Pong {},
    /// The host's control window, JPEG encoded. Only the desktop lease
    /// holder receives these; phones retain their original protocol.
    DesktopFrame {
        /// Capture revision.
        revision: u64,
        /// Pixel dimensions of the captured host window.
        size: [u32; 2],
        /// Standard base64 JPEG data.
        jpeg: String,
    },
    /// Text the host UI explicitly copied or cut for the controller.
    DesktopClipboard {
        /// Selected Unicode text (at most 64 KiB).
        text: String,
    },
    /// Venue mode (D288): the nonce a controller must answer with a
    /// `trust_proof`. Good for one answer and [`trust::CHALLENGE_TTL`].
    TrustChallenge {
        /// 32 random bytes as 64 hex digits.
        nonce: String,
    },
    /// The host's controls, to a lease holder that asked for them (D513):
    /// sent when they or their values change.
    DesktopControls {
        /// Moves with every publication.
        revision: u64,
        /// The playing scene's bank, then the output's.
        banks: Vec<desktop::SyncedBank>,
    },
    /// Where the frame of the same revision has the controls' rows (D515),
    /// sent just before that frame to a lease holder that asked for the
    /// controls, which draws its own copies over them.
    DesktopLayout {
        /// The frame this belongs to.
        revision: u64,
        /// The host's window in its points (D519): the controller lays its
        /// rows out at this size and scales them as it scales the picture.
        screen: [f32; 2],
        /// One per control row drawn and visible.
        rows: Vec<desktop::ControlRow>,
    },
    /// One sample of the host's frame timing (D567), sent once a second to
    /// a connection that sent `perf_open`, and to no other.
    Perf {
        /// Moves with every sample the host publishes.
        revision: u64,
        /// The window's numbers.
        sample: perf::PerfSample,
    },
    /// The show's lists (D763), to a connection that sent `show_open`:
    /// sent then and whenever they change.
    Show {
        /// Moves with every change.
        revision: u64,
        /// The lists.
        show: show::ShowLists,
    },
    /// The show's moving numbers (D763), at the state rate while they move.
    Live {
        /// Moves with every change.
        revision: u64,
        /// The numbers.
        live: show::LiveState,
    },
    /// One frame of the output preview (D765), to a connection that sent
    /// `preview_open`.
    Preview {
        /// Moves with every frame.
        revision: u64,
        /// The frame's size in pixels.
        size: [u32; 2],
        /// Standard base64 JPEG data.
        jpeg: String,
    },
    /// The Strobes this host finds on the LAN, itself first (D764).
    Hosts {
        /// At most [`show::MAX_HOSTS`].
        hosts: Vec<show::HostEntry>,
    },
    /// One library scene's picture (D767), answering `thumbs`: a small
    /// JPEG, or `None` when it has none that reads.
    Thumb {
        /// The scene's index in the `show` it was asked from.
        index: u32,
        /// Standard base64 JPEG data.
        jpeg: Option<String>,
    },
}

/// Audio state as displayed by the remote.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioStatus {
    /// A real input is active.
    Active,
    /// The app is running without live input.
    Missing,
    /// The app is using generated test audio.
    Synthetic,
    /// Audio state is not yet known.
    Unknown,
}

/// Stable error categories; implementation details stay in the desktop log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The client and server speak incompatible protocol versions.
    VersionMismatch,
    /// Pairing code is invalid or expired.
    PairingRejected,
    /// Client is not paired or its token was revoked.
    Unauthorized,
    /// The requested command is not valid in the current app state.
    InvalidState,
    /// Request identifier or message shape failed validation.
    InvalidRequest,
    /// The app's bounded command queue is full.
    Busy,
    /// Server is stopping or the remote has been disabled.
    Unavailable,
}

/// The version a session runs at for a client that said `client` in its
/// `hello`, or [`ErrorCode::VersionMismatch`] when this server does not
/// speak it. Versions are whole: there is no partial support.
pub fn negotiate(client: u16) -> Result<u16, ErrorCode> {
    if (MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&client) {
        Ok(client)
    } else {
        Err(ErrorCode::VersionMismatch)
    }
}

/// Decodes one client message, as an adapter must before acting on it:
/// at most [`MAX_MESSAGE_BYTES`], a known type with exactly its fields, a
/// valid request id, and secrets no longer than [`MAX_SECRET_LEN`]. A
/// `hello` from a client of another version that this version cannot parse
/// (a newer client with new fields) is [`ErrorCode::VersionMismatch`], so
/// the client learns why rather than seeing a malformed-request error.
/// Every other failure is [`ErrorCode::InvalidRequest`].
pub fn decode_client(text: &str) -> Result<ClientMessage, ErrorCode> {
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(ErrorCode::InvalidRequest);
    }
    let message = match serde_json::from_str::<ClientMessage>(text) {
        Ok(message) => message,
        Err(_) => return Err(other_version(text).unwrap_or(ErrorCode::InvalidRequest)),
    };
    let valid = match &message {
        ClientMessage::Hello { .. } | ClientMessage::Ping {} => true,
        ClientMessage::Pair { code } | ClientMessage::PairDesktop { code } => {
            !code.is_empty() && code.len() <= MAX_SECRET_LEN
        }
        ClientMessage::Authenticate { token } => !token.is_empty() && token.len() <= MAX_SECRET_LEN,
        ClientMessage::Command {
            request_id, at_ms, ..
        } => valid_request_id(request_id) && at_ms.is_none_or(|at| at.is_finite() && at >= 0.0),
        ClientMessage::DesktopOpen {} => true,
        ClientMessage::DesktopInput { events } => desktop::valid_inputs(events),
        ClientMessage::TrustStart { controller_id } => trust::valid_controller_id(controller_id),
        ClientMessage::RequestDesktop { name } => trust::valid_controller_id(name),
        ClientMessage::RequestPair { name } => valid_device_name(name),
        ClientMessage::TrustProof { response } => trust::valid_hex_block(response),
        ClientMessage::DesktopControlsOpen {}
        | ClientMessage::DesktopPaintOpen {}
        | ClientMessage::DesktopPreview { .. } => true,
        ClientMessage::DesktopControl { edits } => desktop::valid_edits(edits),
        ClientMessage::PerfOpen {} | ClientMessage::PerfClose {} => true,
        ClientMessage::ShowOpen {}
        | ClientMessage::PreviewOpen {}
        | ClientMessage::PreviewClose {}
        | ClientMessage::HostsOpen {} => true,
        ClientMessage::Act { request_id, act } => valid_request_id(request_id) && act.valid(),
        ClientMessage::Thumbs { indices } => {
            !indices.is_empty()
                && indices.len() <= show::MAX_THUMBS
                && indices.iter().all(|&i| (i as usize) < show::MAX_SCENES)
        }
    };
    if valid {
        Ok(message)
    } else {
        Err(ErrorCode::InvalidRequest)
    }
}

/// `VersionMismatch` if `text` is a `hello` naming a version other than
/// this one's, however its other fields look.
fn other_version(text: &str) -> Option<ErrorCode> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let is_hello = value.get("type")?.as_str()? == "hello";
    let version = value.get("protocol_version")?.as_u64()?;
    (is_hello && u16::try_from(version).map_or(true, |v| negotiate(v).is_err()))
        .then_some(ErrorCode::VersionMismatch)
}

impl ServerMessage {
    /// An error for a client, its message cut to [`MAX_ERROR_LEN`] bytes on
    /// a character boundary.
    pub fn error(code: ErrorCode, message: &str) -> Self {
        let mut end = message.len().min(MAX_ERROR_LEN);
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        Self::Error {
            code,
            message: message.get(..end).unwrap_or_default().to_owned(),
        }
    }
}

/// Validates an opaque request identifier before it is used in a response.
///
/// IDs are restricted to printable ASCII to keep logs and UI diagnostics
/// predictable. Empty IDs, control characters and oversized values fail.
pub fn valid_request_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_REQUEST_ID_LEN
        && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn command_messages_round_trip_as_stable_snake_case() -> Result<()> {
        let message = ClientMessage::Command {
            request_id: "phone-42".to_owned(),
            command: RemoteCommand::ToggleBlackout,
            at_ms: None,
        };
        let json = serde_json::to_string(&message)?;
        assert_eq!(
            json, r#"{"type":"command","request_id":"phone-42","command":"toggle_blackout"}"#,
            "the wire form is stable snake_case"
        );
        assert_eq!(
            serde_json::from_str::<ClientMessage>(&json)?,
            message,
            "and reads back as the same message"
        );
        Ok(())
    }

    #[test]
    fn unknown_message_types_and_fields_are_rejected() {
        assert!(
            serde_json::from_str::<ClientMessage>(r#"{"type":"exec","code":"x"}"#).is_err(),
            "an unknown message type fails"
        );
        assert!(
            serde_json::from_str::<ClientMessage>(
                r#"{"type":"hello","protocol_version":1,"unexpected":true}"#
            )
            .is_err(),
            "an unknown field fails"
        );
        assert!(
            serde_json::from_str::<ClientMessage>(r#"{"type":"ping","unexpected":true}"#).is_err(),
            "an unknown field on a message with no fields fails too"
        );
        assert!(
            matches!(
                serde_json::from_str::<ClientMessage>(r#"{"type":"ping"}"#),
                Ok(ClientMessage::Ping {})
            ),
            "a plain ping still parses"
        );
    }

    #[test]
    fn explicit_blackout_commands_have_stable_names() -> Result<()> {
        assert_eq!(
            serde_json::to_string(&RemoteCommand::BlackoutOn)?,
            r#""blackout_on""#,
            "on"
        );
        assert_eq!(
            serde_json::from_str::<RemoteCommand>(r#""blackout_off""#)?,
            RemoteCommand::BlackoutOff,
            "off"
        );
        Ok(())
    }

    #[test]
    fn every_command_id_is_its_wire_name() -> Result<()> {
        for command in RemoteCommand::ALL {
            assert_eq!(
                serde_json::to_string(&command)?,
                format!("\"{}\"", command.id()),
                "{command:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn unknown_commands_are_rejected() {
        assert!(
            serde_json::from_str::<RemoteCommand>(r#""run_shell""#).is_err(),
            "only allowlisted commands parse"
        );
    }

    #[test]
    fn request_ids_are_bounded_printable_ascii() {
        assert!(valid_request_id("phone-42"), "an ordinary id");
        assert!(!valid_request_id(""), "empty");
        assert!(!valid_request_id("contains space"), "a space");
        assert!(!valid_request_id("line\nbreak"), "a control character");
        assert!(
            !valid_request_id(&"x".repeat(MAX_REQUEST_ID_LEN + 1)),
            "too long"
        );
    }

    #[test]
    fn state_messages_round_trip() -> Result<()> {
        let message = ServerMessage::State {
            revision: 7,
            current: Some("Aurora".to_owned()),
            next: Some("Orbit".to_owned()),
            next_note: Some("Dim the house".to_owned()),
            remaining_ms: Some(30_000),
            held: false,
            blackout: true,
            paused: true,
            output_visible: true,
            audio_status: AudioStatus::Active,
        };
        let json = serde_json::to_string(&message)?;
        assert_eq!(
            serde_json::from_str::<ServerMessage>(&json)?,
            message,
            "a state snapshot reads back unchanged"
        );
        Ok(())
    }

    /// Every message of protocol version 1 as a client or server sends it.
    /// A change that breaks one of these breaks shipped clients.
    const V1_CLIENT: [&str; 6] = [
        r#"{"type":"hello","protocol_version":1}"#,
        r#"{"type":"pair","code":"481-226"}"#,
        r#"{"type":"authenticate","token":"tok_abc"}"#,
        r#"{"type":"command","request_id":"r1","command":"blackout_on"}"#,
        r#"{"type":"command","request_id":"r2","command":"tap_tempo"}"#,
        r#"{"type":"ping"}"#,
    ];

    const V1_SERVER: [&str; 7] = [
        r#"{"type":"hello","protocol_version":1,"paired":false}"#,
        r#"{"type":"paired","client_id":"c1","token":"tok_abc"}"#,
        r#"{"type":"authenticated","client_id":"c1"}"#,
        r#"{"type":"state","revision":7,"current":"Aurora","next":null,"remaining_ms":null,"held":false,"blackout":true,"output_visible":true,"audio_status":"active"}"#,
        r#"{"type":"command_result","request_id":"r1","accepted":false,"reason":"needs a playlist"}"#,
        r#"{"type":"error","code":"version_mismatch","message":"speak version 1"}"#,
        r#"{"type":"pong"}"#,
    ];

    #[test]
    fn version_one_messages_still_read_and_write_byte_for_byte() -> Result<()> {
        for text in V1_CLIENT {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(serde_json::to_string(&message)?, text, "client {text}");
        }
        for text in V1_SERVER {
            let message: ServerMessage = serde_json::from_str(text)?;
            assert_eq!(serde_json::to_string(&message)?, text, "server {text}");
        }
        Ok(())
    }

    /// The desktop extension's messages (D275), frozen like version 1's.
    /// A phone never sends or receives one; these are the native
    /// controller's shapes.
    const DESKTOP_CLIENT: [&str; 4] = [
        r#"{"type":"pair_desktop","code":"481226"}"#,
        r#"{"type":"desktop_open"}"#,
        r#"{"type":"desktop_input","events":[{"kind":"move","x":0.25,"y":0.5},{"kind":"button","x":0.25,"y":0.5,"button":0,"down":true,"modifiers":{"alt":false,"ctrl":true,"shift":false,"mac_cmd":false}}]}"#,
        r#"{"type":"desktop_input","events":[{"kind":"key","key":"Tab","down":true,"modifiers":{"alt":false,"ctrl":false,"shift":false,"mac_cmd":false}},{"kind":"text","text":"x"},{"kind":"paste","text":"y"},{"kind":"scroll","x":0.0,"y":-24.0,"modifiers":{"alt":false,"ctrl":false,"shift":false,"mac_cmd":false}},{"kind":"reset"},{"kind":"copy"},{"kind":"cut"}]}"#,
    ];

    /// The code-free requests (D468, D469), frozen like the others.
    const REQUEST_CLIENT: [&str; 2] = [
        r#"{"type":"request_desktop","name":"t480-1a2b3c4d"}"#,
        r#"{"type":"request_pair","name":"Ana's iPad"}"#,
    ];

    #[test]
    fn the_desktop_request_reads_and_writes_byte_for_byte_and_is_validated() -> Result<()> {
        for text in REQUEST_CLIENT {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(serde_json::to_string(&message)?, text, "client {text}");
        }
        for bad in [
            r#"{"type":"request_desktop","name":""}"#,
            r#"{"type":"request_desktop","name":"has space"}"#,
            r#"{"type":"request_desktop"}"#,
            r#"{"type":"request_pair","name":""}"#,
            r#"{"type":"request_pair","name":" padded "}"#,
            r#"{"type":"request_pair","name":"<b>bold</b>"}"#,
            r#"{"type":"request_pair","name":"a name far longer than thirty-two bytes"}"#,
        ] {
            assert_eq!(
                decode_client(bad).err(),
                Some(ErrorCode::InvalidRequest),
                "{bad}"
            );
        }
        Ok(())
    }

    const DESKTOP_SERVER: [&str; 2] = [
        r#"{"type":"desktop_frame","revision":3,"size":[640,480],"jpeg":"/9j/"}"#,
        r#"{"type":"desktop_clipboard","text":"vec4"}"#,
    ];

    /// The venue-mode messages (D288), frozen like the others.
    const TRUST_CLIENT: [&str; 2] = [
        r#"{"type":"trust_start","controller_id":"t480-1a2b3c4d"}"#,
        r#"{"type":"trust_proof","response":"7aea3b9895699f81047022e272038f94ed6995618c444749b1d73c6ce06e5d58"}"#,
    ];

    const TRUST_SERVER: [&str; 1] = [
        r#"{"type":"trust_challenge","nonce":"808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f"}"#,
    ];

    #[test]
    fn trust_messages_read_and_write_byte_for_byte_and_are_validated() -> Result<()> {
        for text in TRUST_CLIENT {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(serde_json::to_string(&message)?, text, "client {text}");
        }
        for text in TRUST_SERVER {
            let message: ServerMessage = serde_json::from_str(text)?;
            assert_eq!(serde_json::to_string(&message)?, text, "server {text}");
        }
        for bad in [
            r#"{"type":"trust_start","controller_id":""}"#,
            r#"{"type":"trust_start","controller_id":"has space"}"#,
            r#"{"type":"trust_start","controller_id":"x","extra":1}"#,
            r#"{"type":"trust_proof","response":"abcd"}"#,
            r#"{"type":"trust_proof","response":"zz7aea3b9895699f81047022e272038f94ed6995618c444749b1d73c6ce06e5d"}"#,
            r#"{"type":"trust_proof"}"#,
        ] {
            assert_eq!(
                decode_client(bad).err(),
                Some(ErrorCode::InvalidRequest),
                "{bad}"
            );
        }
        Ok(())
    }

    /// The controls as data (D513), frozen like the others.
    const CONTROLS_CLIENT: [&str; 2] = [
        r#"{"type":"desktop_controls_open"}"#,
        r#"{"type":"desktop_control","edits":[{"bank":7,"index":2,"values":[0.25]},{"bank":7,"index":5,"values":[]}]}"#,
    ];

    const CONTROLS_SERVER: [&str; 3] = [
        r#"{"type":"desktop_layout","revision":12,"screen":[1904.0,1041.0],"rows":[{"bank":7,"index":0,"rect":[0.05,0.2,0.3,0.04],"touch":true}]}"#,
        r#"{"type":"desktop_controls","revision":4,"banks":[{"id":7,"title":"Acid Mirror","defs":[{"NAME":"speed","TYPE":"slider"}],"values":[[0.5,0.5,0.5]]}]}"#,
        r#"{"type":"desktop_controls","revision":5,"banks":[{"id":7,"title":"Acid Mirror","values":[[0.75,0.75,0.75]]}]}"#,
    ];

    #[test]
    fn the_paint_request_reads_and_writes_byte_for_byte() -> Result<()> {
        let text = r#"{"type":"desktop_paint_open"}"#;
        let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
        assert_eq!(
            message,
            ClientMessage::DesktopPaintOpen {},
            "the request (D870)"
        );
        assert_eq!(serde_json::to_string(&message)?, text, "frozen");
        assert!(
            decode_client(r#"{"type":"desktop_paint_open","x":1}"#).is_err(),
            "no unknown fields"
        );
        Ok(())
    }

    #[test]
    fn the_preview_request_reads_and_writes_byte_for_byte() -> Result<()> {
        for (text, on) in [
            (r#"{"type":"desktop_preview","on":true}"#, true),
            (r#"{"type":"desktop_preview","on":false}"#, false),
        ] {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(message, ClientMessage::DesktopPreview { on }, "{text}");
            assert_eq!(serde_json::to_string(&message)?, text, "frozen");
        }
        for text in [
            r#"{"type":"desktop_preview"}"#,
            r#"{"type":"desktop_preview","on":1}"#,
            r#"{"type":"desktop_preview","on":true,"x":1}"#,
        ] {
            assert!(decode_client(text).is_err(), "{text} is refused");
        }
        Ok(())
    }

    #[test]
    fn control_messages_read_and_write_byte_for_byte_and_are_validated() -> Result<()> {
        for text in CONTROLS_CLIENT {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(serde_json::to_string(&message)?, text, "client {text}");
        }
        for text in CONTROLS_SERVER {
            let message: ServerMessage = serde_json::from_str(text)?;
            assert_eq!(serde_json::to_string(&message)?, text, "server {text}");
        }
        let many = format!(
            r#"{{"type":"desktop_control","edits":[{}]}}"#,
            vec![r#"{"bank":1,"index":0,"values":[0.0]}"#; desktop::MAX_CONTROL_EDITS + 1]
                .join(",")
        );
        for bad in [
            r#"{"type":"desktop_control","edits":[]}"#,
            r#"{"type":"desktop_control","edits":[{"bank":1,"index":0,"values":[0,0,0,0]}]}"#,
            r#"{"type":"desktop_control","edits":[{"bank":1,"index":256,"values":[0]}]}"#,
            r#"{"type":"desktop_control","edits":[{"bank":1,"index":0,"values":[0],"x":1}]}"#,
            r#"{"type":"desktop_controls_open","x":1}"#,
            many.as_str(),
        ] {
            assert_eq!(
                decode_client(bad).err(),
                Some(ErrorCode::InvalidRequest),
                "{bad}"
            );
        }
        Ok(())
    }

    /// The performance feed (D567), frozen like the others.
    const PERF_CLIENT: [&str; 2] = [r#"{"type":"perf_open"}"#, r#"{"type":"perf_close"}"#];

    const PERF_SERVER: [&str; 1] = [
        r#"{"type":"perf","revision":9,"sample":{"window_ms":1000,"fps":59.9,"frames":60,"late":0,"missed":1,"worst_gap_ms":33.4,"gpu_ms":2.1,"cpu_ms":1.25,"budget_ms":16.67,"scale":0.85,"adaptive":true,"control":{"redraws":30,"mean_ms":2.4,"worst_ms":6.1,"unpainted":0,"make_current_ms":0.1,"layout_ms":1.2,"paint_ms":0.8,"swap_ms":0.3},"control_slowed":false,"output_not_foreground":false}}"#,
    ];

    #[test]
    fn perf_messages_read_and_write_byte_for_byte_and_are_validated() -> Result<()> {
        for text in PERF_CLIENT {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(serde_json::to_string(&message)?, text, "client {text}");
        }
        for text in PERF_SERVER {
            let message: ServerMessage = serde_json::from_str(text)?;
            assert_eq!(serde_json::to_string(&message)?, text, "server {text}");
        }
        for bad in [
            r#"{"type":"perf_open","rate":10}"#,
            r#"{"type":"perf_close","x":1}"#,
        ] {
            assert_eq!(
                decode_client(bad).err(),
                Some(ErrorCode::InvalidRequest),
                "{bad}"
            );
        }
        Ok(())
    }

    /// The show surface, preview and picker (D763-D765), frozen like the
    /// others.
    const SHOW_CLIENT: [&str; 11] = [
        r#"{"type":"show_open"}"#,
        r#"{"type":"act","request_id":"r3","act":{"kind":"cue","index":4}}"#,
        r#"{"type":"act","request_id":"r4","act":{"kind":"preset","name":"Warm"}}"#,
        r#"{"type":"act","request_id":"r5","act":{"kind":"macro","id":7,"down":true}}"#,
        r#"{"type":"act","request_id":"r6","act":{"kind":"meta","key":"master","value":0.75}}"#,
        r#"{"type":"act","request_id":"r7","act":{"kind":"palette","name":"Ember"}}"#,
        r#"{"type":"act","request_id":"r8","act":{"kind":"palette"}}"#,
        r#"{"type":"preview_open"}"#,
        r#"{"type":"preview_close"}"#,
        r#"{"type":"hosts_open"}"#,
        r#"{"type":"thumbs","indices":[0,1,7]}"#,
    ];

    const SHOW_SERVER: [&str; 8] = [
        r##"{"type":"show","revision":2,"show":{"playlist":"Friday","cues":[{"section":"Intro","scene":"Aurora","length_ms":30000}],"scenes":[{"name":"Aurora","cover":["#00e5ff","#8a55f7"],"picture":true},{"name":"Orbit","cover":["#3382f6","#ec4b99"],"picture":false}],"presets":["Warm"],"favs":["Aurora",null],"macros":[{"id":7,"name":"Flash","color":"#ff0080"}]}}"##,
        r#"{"type":"live","revision":9,"live":{"cue":0,"scene":1,"preset":null,"progress":0.5,"bpm":124.0,"level":0.25,"meta":{"master":1.0,"brightness":0.5,"reactivity":0.5,"speed":0.5}}}"#,
        r##"{"type":"show","revision":3,"show":{"playlist":null,"cues":[],"scenes":[],"presets":[],"favs":[],"macros":[],"palettes":[{"name":"Ember","colours":["#140500","#ffb020"]}]}}"##,
        r#"{"type":"live","revision":9,"live":{"cue":null,"scene":1,"preset":null,"palette":"Ember","progress":null,"bpm":null,"level":0.25,"meta":{"master":1.0,"brightness":0.5,"reactivity":0.5,"speed":0.5}}}"#,
        r#"{"type":"preview","revision":3,"size":[256,144],"jpeg":"/9j/"}"#,
        r#"{"type":"hosts","hosts":[{"name":"MINIPC","addr":"10.1.10.155","port":47812,"this":true}]}"#,
        r#"{"type":"thumb","index":0,"jpeg":"/9j/"}"#,
        r#"{"type":"thumb","index":1,"jpeg":null}"#,
    ];

    #[test]
    fn show_messages_read_and_write_byte_for_byte_and_are_validated() -> Result<()> {
        for text in SHOW_CLIENT {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(serde_json::to_string(&message)?, text, "client {text}");
        }
        for text in SHOW_SERVER {
            let message: ServerMessage = serde_json::from_str(text)?;
            assert_eq!(serde_json::to_string(&message)?, text, "server {text}");
        }
        for bad in [
            r#"{"type":"act","request_id":"has space","act":{"kind":"cue","index":1}}"#,
            r#"{"type":"act","request_id":"r","act":{"kind":"meta","key":"master","value":2.0}}"#,
            r#"{"type":"act","request_id":"r","act":{"kind":"meta","key":"gamma","value":0.5}}"#,
            r#"{"type":"act","request_id":"r","act":{"kind":"scene","path":"C:/x"}}"#,
            r#"{"type":"show_open","x":1}"#,
            r#"{"type":"preview_open","fps":60}"#,
            r#"{"type":"thumbs","indices":[]}"#,
            r#"{"type":"thumbs","indices":[1000]}"#,
            r#"{"type":"thumbs","indices":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24]}"#,
        ] {
            assert_eq!(
                decode_client(bad).err(),
                Some(ErrorCode::InvalidRequest),
                "{bad}"
            );
        }
        Ok(())
    }

    #[test]
    fn desktop_messages_read_and_write_byte_for_byte() -> Result<()> {
        for text in DESKTOP_CLIENT {
            let message = decode_client(text).map_err(|e| anyhow::anyhow!("{text}: {e:?}"))?;
            assert_eq!(serde_json::to_string(&message)?, text, "client {text}");
        }
        for text in DESKTOP_SERVER {
            let message: ServerMessage = serde_json::from_str(text)?;
            assert_eq!(serde_json::to_string(&message)?, text, "server {text}");
        }
        Ok(())
    }

    #[test]
    fn other_versions_are_told_so_and_bad_messages_are_refused() {
        assert_eq!(negotiate(1), Ok(1), "this version");
        assert_eq!(negotiate(0), Err(ErrorCode::VersionMismatch), "older");
        assert_eq!(negotiate(2), Err(ErrorCode::VersionMismatch), "newer");
        assert_eq!(
            decode_client(r#"{"type":"hello","protocol_version":2,"features":["x"]}"#).err(),
            Some(ErrorCode::VersionMismatch),
            "a newer hello with new fields learns why"
        );
        assert_eq!(
            decode_client(r#"{"type":"hello","protocol_version":70000}"#).err(),
            Some(ErrorCode::VersionMismatch),
            "a version past u16"
        );
        let long = format!(
            r#"{{"type":"pair","code":"{}"}}"#,
            "1".repeat(MAX_SECRET_LEN + 1)
        );
        let huge = format!(
            r#"{{"type":"ping","pad":"{}"}}"#,
            " ".repeat(MAX_MESSAGE_BYTES)
        );
        for bad in [
            r#"{"type":"command","request_id":"has space","command":"tap_tempo"}"#,
            r#"{"type":"command","request_id":"r","command":"run_shell"}"#,
            r#"{"type":"authenticate","token":""}"#,
            r#"{"type":"hello","protocol_version":1,"extra":1}"#,
            "not json",
            long.as_str(),
            huge.as_str(),
        ] {
            assert_eq!(
                decode_client(bad).err(),
                Some(ErrorCode::InvalidRequest),
                "{}",
                bad.get(..60).unwrap_or(bad)
            );
        }
    }

    #[test]
    fn error_messages_are_cut_on_a_character_boundary() -> Result<()> {
        let long = "é".repeat(MAX_ERROR_LEN);
        let ServerMessage::Error { message, .. } = ServerMessage::error(ErrorCode::Busy, &long)
        else {
            anyhow::bail!("not an error message");
        };
        assert!(message.len() <= MAX_ERROR_LEN, "bounded: {}", message.len());
        assert!(message.chars().all(|c| c == 'é'), "no split character");
        Ok(())
    }
}
