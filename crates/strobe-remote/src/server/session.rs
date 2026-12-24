// ============================================================================
// Module:       strobe_remote::server::session
// Description:  One connection: the HTTP checks (Host, route, Origin), the
//               page, the WebSocket upgrade, then the v1 protocol with its
//               pairing, authentication, rate limit and timers.
//
// Dependencies: crate (protocol, bridge, clients, pairing); super::{http, ws,
//               page, net, Shared}
// ============================================================================

//! A connection's life (L-02, L-03, L-04).
//!
//! The protocol, once the socket is up:
//!
//! ```text
//! client: hello {protocol_version}
//! server: hello {protocol_version, paired: false}
//! client: authenticate {token}          | client: pair {code}
//! server: authenticated {client_id}     |   (operator approves on the desktop)
//!         paired {client_id, token}     | server: paired {client_id, token}
//!           (the rotated token)         |         authenticated {client_id}
//!         state {...}                   |         state {...}
//! client: command {request_id, command}  -> server: command_result {...}
//! client: ping                           -> server: pong
//!                                           server: state {...} whenever it changes
//! ```
//!
//! Venue mode (D288) adds a third way past `Unauthenticated`, when the host
//! was started with a trust file and full desktop access is on:
//!
//! ```text
//! client: trust_start {controller_id}  -> server: trust_challenge {nonce}
//! client: trust_proof {response}       -> server: authenticated {client_id}
//!                                                 state {...}
//! ```
//!
//! The proof is an HMAC over the nonce, this connection's `Host`, and the
//! controller id ([`crate::trust`]); no token is issued, and the pairing
//! lasts as long as this connection.
//!
//! A `paired` message after `authenticated` is a token rotation (D251): the
//! client replaces the token it keeps.
//!
//! Every client message goes through [`crate::decode_client`] and costs one
//! token of a per-connection bucket ([`super::Limits::rate_per_second`],
//! [`super::Limits::burst`]); an empty bucket closes an unpaired connection with
//! 1008 and answers a paired one `busy` (L-13). Five failed pairing or authentication attempts on one
//! connection. A connection that is not authenticated within
//! [`super::Limits::auth_timeout`], or sends nothing for
//! [`super::Limits::idle_timeout`], is closed.
//!
//! Once authenticated, a client may also open the show surface
//! (`show_open`, then `act`; D763), the output preview (`preview_open`,
//! D765), the host list for the picker (`hosts_open`, D764) and the
//! performance feed (`perf_open`, D567, phones too since D766). Each is
//! sent only to a connection that asked, and only when it changed.

use super::hosts::HostsWatch;
use super::http::{self, Head, HeadError, Response};
use super::ws::{self, Message, Reader, close};
use super::{Shared, net, page};
use crate::bridge::{Answer, Pending, Watch};
use crate::clients::{Device, TrustedRefusal};
use crate::pairing::{Decision, Origin, Refusal};
use crate::show::{Act, HostEntry};
use crate::trust::{Challenge, Verdict};
use crate::{
    ClientMessage, ErrorCode, PROTOCOL_VERSION, RemoteCommand, ServerMessage, decode_client,
    negotiate,
};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use strobe_net::TimedStream;

/// The most scene pictures one connection waits for (D767): about four
/// screens of rows.
const MAX_PENDING_THUMBS: usize = 96;

/// How often a connection with the picker open looks at the host list.
const HOSTS_EVERY: Duration = Duration::from_secs(1);

/// How long a connection taking paint frames (D870) waits on its socket
/// before it looks for frames to send when no reader thread could be made
/// for it: at most this much is added to each.
const FALLBACK_POLL: Duration = crate::desktop::POLL_ACTIVE;

/// The most messages a drawn session's reader thread holds before it waits
/// for the session to take them.
const INBOX_MAX: usize = 64;

/// A drawn session's messages, read on a thread of its own so the session
/// thread can wait for a frame to send or a message to answer at once and
/// not poll its socket (L-22).
#[derive(Debug, Default)]
struct Inbox {
    items: std::sync::Mutex<std::collections::VecDeque<Result<Message, ws::WsError>>>,
    stop: std::sync::atomic::AtomicBool,
}

impl Inbox {
    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::VecDeque<Result<Message, ws::WsError>>> {
        self.items
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Reads `stream` until the inbox is stopped or the connection ends,
/// putting each message in the inbox and waking the session.
fn read_into(
    mut reader: Reader,
    mut stream: TimedStream,
    inbox: &Inbox,
    wake: &crate::desktop::Wake,
) {
    while !inbox.stopped() {
        if inbox.lock().len() >= INBOX_MAX {
            // The session is behind: let it catch up before reading more.
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        match reader.read(&mut stream) {
            Ok(Some(message)) => {
                inbox.lock().push_back(Ok(message));
                wake.notify();
            }
            Ok(None) => {}
            Err(error) => {
                inbox.lock().push_back(Err(error));
                wake.notify();
                return;
            }
        }
    }
}

/// Failed pairing or authentication attempts one connection may make.
const MAX_FAILURES: u32 = 5;

/// Serves one connection to the end.
pub(super) fn serve(mut stream: TimedStream, shared: &Shared, conn: u64, peer: SocketAddr) {
    let deadline = Instant::now() + shared.limits.handshake_timeout;
    let head = match http::read_head(&mut stream, deadline) {
        Ok(head) => head,
        Err(HeadError::Closed) => return,
        Err(HeadError::TooLarge) => {
            // The connection ends after this reply either way; a peer that
            // left needs none.
            let _ = http::respond(
                &mut stream,
                &Response::text(431, "The request is too large."),
            );
            return;
        }
        Err(HeadError::TooSlow) => return,
        Err(HeadError::Malformed(why)) => {
            // The connection ends either way; the reply is a courtesy.
            let _ = http::respond(&mut stream, &Response::text(400, why));
            return;
        }
        Err(HeadError::Io(error)) => {
            log::debug!("remote: reading a request from {peer} failed: {error}");
            return;
        }
    };
    if let Err(refusal) = route(&mut stream, shared, &head, peer) {
        // The connection ends either way; the reply is a courtesy.
        let _ = http::respond(&mut stream, &refusal);
        return;
    }
    if head.path() == "/ws" {
        let platform = platform(&head);
        let label = format!("{platform} at {}", peer.ip());
        // The `Host` just checked: what the controller dialled, and so what
        // a trusted pairing's proof is bound to (D288). It is used for that
        // only if it names the address this connection reached (or the
        // operator's proxy, from this computer): a listener on every
        // interface takes any literal, and a relay elsewhere could then
        // forward a controller's handshake here under its own address.
        let header = head.header("host").unwrap_or_default();
        let proxied = shared
            .proxied
            .as_deref()
            .is_some_and(|name| header.eq_ignore_ascii_case(name) && peer.ip().is_loopback());
        let here = proxied
            || stream
                .local_addr()
                .is_ok_and(|local| net::host_is_local(header, local));
        let host = here.then(|| header.to_ascii_lowercase());
        let leftover = head.leftover;
        Session::new(
            stream,
            shared,
            conn,
            peer,
            (platform, label, proxied),
            host,
            leftover,
        )
        .run();
    }
}

/// Checks the request and serves the page, or answers the upgrade. A
/// refusal is returned to be written; `Ok` with `/ws` means the socket is
/// now a WebSocket.
fn route(
    stream: &mut TimedStream,
    shared: &Shared,
    head: &Head,
    peer: SocketAddr,
) -> Result<(), Response<'static>> {
    let header = head.header("host");
    // Through the operator's own HTTPS proxy (D258): its exact name, from
    // this computer only, so no other machine can claim it.
    let proxied = match (header, shared.proxied.as_deref()) {
        (Some(host), Some(name)) => host.eq_ignore_ascii_case(name) && peer.ip().is_loopback(),
        (Some(_) | None, None) | (None, Some(_)) => false,
    };
    let Some(host) = header.filter(|host| proxied || net::host_matches(host, shared.addr)) else {
        return Err(Response::text(
            421,
            "Open the remote at the address Strobe shows (an IP address, not a name).",
        ));
    };
    let scheme = if proxied { "https" } else { "http" };
    if head.has_body() {
        return Err(Response::text(400, "Requests here have no body."));
    }
    match head.path() {
        "/" | "/index.html" => {
            let head_only = head.method == "HEAD";
            if head.method != "GET" && !head_only {
                return Err(Response::text(405, "GET only."));
            }
            let headers = page::headers(host, proxied);
            // The connection ends after this reply either way; a peer that
            // left needs none.
            let _ = http::respond(
                stream,
                &Response {
                    status: 200,
                    content_type: "text/html; charset=utf-8",
                    headers: &headers,
                    body: page::HTML.as_bytes(),
                    head_only,
                },
            );
            Ok(())
        }
        "/ws" => upgrade(stream, head, &format!("{scheme}://{host}"), proxied),
        path => {
            // The web app's manifest, worker and icons (D517): the same
            // Host check as the page, GET only, nothing secret in any.
            let Some((content_type, body, extra)) = page::asset(path) else {
                return Err(Response::text(404, "Not here."));
            };
            if head.method != "GET" {
                return Err(Response::text(405, "GET only."));
            }
            let headers: Vec<String> = extra.iter().map(|line| (*line).to_string()).collect();
            // As for the page: the connection ends after this reply either
            // way, and a peer that left needs none.
            let _ = http::respond(
                stream,
                &Response {
                    status: 200,
                    content_type,
                    headers: &headers,
                    body,
                    head_only: false,
                },
            );
            Ok(())
        }
    }
}

/// Whether `origin` is another Strobe's remote page on this LAN (D764):
/// `http://`, an IPv4 literal that is private, link-local or loopback, and a
/// port. A website on the internet has a name or a public address for an
/// origin, so it is still refused; a page on the LAN may only ask to pair,
/// which this host's operator approves, or use a token it was given.
fn lan_page_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else {
        return false;
    };
    let Some((ip, port)) = rest.rsplit_once(':') else {
        return false;
    };
    let Ok(ip) = ip.parse::<Ipv4Addr>() else {
        return false;
    };
    port.parse::<u16>().is_ok_and(|port| port != 0)
        && matches!(
            net::scope(IpAddr::V4(ip)),
            net::Scope::Private | net::Scope::LinkLocal | net::Scope::Loopback
        )
}

/// Validates a WebSocket upgrade and answers it with 101. The origin must
/// be this page's own, or, unless the request came through the HTTPS proxy,
/// another Strobe's page on the LAN (D764).
fn upgrade(
    stream: &mut TimedStream,
    head: &Head,
    own: &str,
    proxied: bool,
) -> Result<(), Response<'static>> {
    if head.method != "GET" {
        return Err(Response::text(405, "GET only."));
    }
    let origin_ok = head.header("origin").is_some_and(|origin| {
        origin.eq_ignore_ascii_case(own) || (!proxied && lan_page_origin(origin))
    });
    if !origin_ok {
        log::warn!("remote: refused a WebSocket from another origin");
        return Err(Response::text(
            403,
            "Only Strobe's own remote page may connect here.",
        ));
    }
    if !head.lists("connection", "upgrade") || !head.lists("upgrade", "websocket") {
        return Err(Response::text(
            426,
            "This address takes WebSocket upgrades.",
        ));
    }
    if head.header("sec-websocket-version") != Some("13") {
        return Err(Response {
            headers: VERSION_HEADER.as_slice(),
            ..Response::text(426, "WebSocket version 13 only.")
        });
    }
    let Some(key) = head
        .header("sec-websocket-key")
        .filter(|k| ws::valid_key(k))
    else {
        return Err(Response::text(
            400,
            "A valid Sec-WebSocket-Key is required.",
        ));
    };
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n\r\n",
        ws::accept_key(key)
    );
    use io::Write as _;
    stream
        .write_all(response.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|_| Response::text(400, "The upgrade could not be written."))
}

/// The header a 426 for a wrong version carries.
static VERSION_HEADER: LazyLock<Vec<String>> =
    LazyLock::new(|| vec!["Sec-WebSocket-Version: 13".to_string()]);

/// What kind of device a connection is, from its User-Agent: one word,
/// never the whole string. The desktop names a phone by it and its address.
fn platform(head: &Head) -> &'static str {
    let agent = head.header("user-agent").unwrap_or_default();
    [
        ("Strobe Desktop", "Strobe desktop"),
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Macintosh", "Mac"),
        ("Windows", "Windows"),
        ("CrOS", "Chromebook"),
        ("Linux", "Linux"),
    ]
    .iter()
    .find(|(needle, _)| agent.contains(needle))
    .map_or("Device", |(_, kind)| kind)
}

/// After a close frame: stops sending, then reads and discards what the
/// client still sends for a moment. Closing with unread data makes the
/// system reset the connection, and a reset can destroy the close frame
/// (with its reason, "revoked" say) before the phone reads it.
fn linger(stream: &mut TimedStream) {
    /// Read at most this much.
    const BYTES: usize = 64 * 1024;
    /// For at most this long.
    const TIME: std::time::Duration = std::time::Duration::from_millis(250);
    use io::Read as _;
    // Lingering is best effort; a closed socket needs no half-close.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let until = Instant::now() + TIME;
    let mut sink = [0_u8; 4096];
    let mut total = 0;
    while total < BYTES && Instant::now() < until {
        match stream.read(&mut sink) {
            Ok(0) => break,
            Ok(read) => total += read,
            Err(error) if http::timed_out(&error) => {}
            Err(_) => break,
        }
    }
}

/// Where the protocol stands on this connection.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    /// Waiting for `hello`.
    Hello,
    /// Said hello; must pair or authenticate.
    Unauthenticated,
    /// Gave the right code; the operator has not answered.
    Approval(u64),
    /// A paired client.
    Authenticated(String),
}

/// A token bucket.
#[derive(Debug)]
struct Bucket {
    tokens: f64,
    last: Instant,
    /// When a paired client was last told `busy`.
    last_busy: Instant,
}

/// Why the session ends.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// Send this close frame first.
    Close(u16, &'static str),
    /// The socket is gone; just stop.
    Gone,
}

/// An I/O error as `kind: message`, so a reset, an abort and a timeout
/// read differently in a log (D879).
fn io_text(error: &io::Error) -> String {
    format!("{:?}: {error}", error.kind())
}

/// What a failed read says about the peer (D879): a socket the peer closed
/// with no close frame (end of stream) is a different story from one the
/// network reset, and neither is a protocol error.
fn read_failure_text(error: &ws::WsError) -> String {
    match error {
        ws::WsError::Closed => {
            "the peer closed the socket with no close frame (end of stream)".to_string()
        }
        ws::WsError::Io(error) => format!("reading failed: {}", io_text(error)),
        ws::WsError::Protocol(_)
        | ws::WsError::TooBig
        | ws::WsError::NotUtf8
        | ws::WsError::Unsupported => format!("the peer sent a bad frame: {}", error.reason()),
    }
}

/// How a session ended, as a clause for the log line (D879).
fn end_text(end: &End, gone: Option<&str>) -> String {
    match (end, gone) {
        (End::Close(code, reason), Some(note)) => {
            format!("{note}; this host closed with code {code} ({reason})")
        }
        (End::Close(code, reason), None) => {
            format!("this host closed it with code {code} ({reason})")
        }
        (End::Gone, Some(note)) => note.to_string(),
        (End::Gone, None) => "the socket went away; no reason was recorded".to_string(),
    }
}

struct Session<'a> {
    stream: TimedStream,
    shared: &'a Shared,
    conn: u64,
    peer: SocketAddr,
    /// Its kind, from the User-Agent ([`platform`]).
    platform: &'static str,
    /// `PLATFORM at ADDRESS`.
    label: String,
    /// It came through the operator's HTTPS proxy, so its address is the
    /// proxy's and names no phone (D856).
    proxied: bool,
    /// The name it asked under (empty for a code) and the label the
    /// operator was shown: what a pairing approved for it keeps (D500).
    asked: (String, String),
    reader: Reader,
    phase: Phase,
    bucket: Bucket,
    failures: u32,
    /// Pads this connection holds down (D852), released when it ends.
    held_macros: Vec<u32>,
    /// Places this phone's timed taps on the host's clock (L-18).
    tap_clock: crate::tap::TapClock,
    heard: Instant,
    since_auth_wait: Instant,
    sent_revision: Option<u64>,
    desktop_revision: Option<u64>,
    clipboard_revision: Option<u64>,
    /// The controls publication last sent, and the banks whose definitions
    /// went with it or before (D513): later sends leave those out.
    controls_revision: Option<u64>,
    banks_sent: Vec<u64>,
    /// This connection asked for the controls (D513), so it is also sent
    /// where each picture has their rows (D515).
    controls_asked: bool,
    /// This connection asked for the UI as drawing data (D870): it is
    /// sent paint frames, and wakes as each is published rather than at the
    /// next tick.
    paint_open: bool,
    /// Woken when something is published for this connection, or its
    /// reader thread has a message (L-22).
    wake: Arc<crate::desktop::Wake>,
    /// A drawn session's messages and the thread that reads them; before
    /// the drawing is asked for, the session reads its socket itself.
    inbox: Option<Arc<Inbox>>,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    paint_out: Vec<crate::desktop::PaintFrame>,
    /// The scene preview last sent (D878), and the buffer it is built in.
    desk_preview_revision: Option<u64>,
    desk_preview_out: Vec<u8>,
    desk_preview_pace: PreviewPace,
    /// The preview frame being written and how much of it is out (L-20):
    /// one that timed out part-way is finished before anything else is
    /// written, since the stream holds half of it.
    desk_preview_frame: Vec<u8>,
    desk_preview_sent: usize,
    /// This connection asked for the performance feed (D567), and the
    /// sample last sent on it.
    perf_open: bool,
    perf_revision: Option<u64>,
    /// The show surface (D763): held while open, with the revisions of the
    /// lists and the live numbers last sent.
    show_watch: Option<Watch>,
    show_revision: Option<u64>,
    live_revision: Option<u64>,
    /// The preview (D765): held while open, and the frame last sent.
    preview_watch: Option<Watch>,
    preview_revision: Option<u64>,
    /// The picker (D764): held while open, the list last sent and when it
    /// was last looked at.
    hosts_watch: Option<HostsWatch<'a>>,
    hosts_sent: Vec<HostEntry>,
    hosts_checked: Instant,
    /// Scene pictures this connection asked for and has not had (D767).
    thumbs_pending: Vec<u32>,
    desktop_open: bool,
    desktop_pairing: bool,
    desktop_authorized: bool,
    /// When the connection began, for the length of its life in the line
    /// that says how it ended (D879).
    began: Instant,
    /// What the socket said when it went: the error a read or a write
    /// failed with, or that the peer closed it. [`End::Gone`] carries no
    /// reason of its own, so [`end_text`] reads it from here (D879).
    gone: Option<String>,
    /// The `Host` this connection was opened for, if it names the address
    /// the connection reached; `None` refuses trusted pairing (D288).
    host: Option<String>,
    /// The trust challenge waiting for its proof (D288). Taken, not
    /// cloned, when answered: a nonce answers once.
    trust_challenge: Option<Challenge>,
    /// This connection's trusted pairing, removed when it ends.
    trusted_client: Option<String>,
}

/// What a controller is told when trusted pairing is not on. One text for
/// "no trust file" and "full desktop access is off", so a scan learns
/// nothing about how the host was started.
const TRUST_UNAVAILABLE: &str = "Trusted pairing is not available on this host";

impl<'a> Session<'a> {
    fn new(
        stream: TimedStream,
        shared: &'a Shared,
        conn: u64,
        peer: SocketAddr,
        (platform, label, proxied): (&'static str, String, bool),
        host: Option<String>,
        leftover: Vec<u8>,
    ) -> Self {
        let now = Instant::now();
        Self {
            stream,
            shared,
            conn,
            peer,
            platform,
            label,
            proxied,
            asked: (String::new(), String::new()),
            reader: Reader::new(shared.limits.max_message, leftover),
            phase: Phase::Hello,
            bucket: Bucket {
                tokens: shared.limits.burst,
                last: now,
                last_busy: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
            },
            failures: 0,
            held_macros: Vec::new(),
            tap_clock: crate::tap::TapClock::default(),
            heard: now,
            since_auth_wait: now,
            sent_revision: None,
            desktop_revision: None,
            clipboard_revision: None,
            controls_revision: None,
            banks_sent: Vec::new(),
            controls_asked: false,
            paint_open: false,
            wake: Arc::default(),
            inbox: None,
            reader_thread: None,
            paint_out: Vec::new(),
            desk_preview_revision: None,
            desk_preview_out: Vec::new(),
            desk_preview_pace: PreviewPace::default(),
            desk_preview_frame: Vec::new(),
            desk_preview_sent: 0,
            perf_open: false,
            perf_revision: None,
            show_watch: None,
            show_revision: None,
            live_revision: None,
            preview_watch: None,
            preview_revision: None,
            hosts_watch: None,
            hosts_sent: Vec::new(),
            hosts_checked: now,
            thumbs_pending: Vec::new(),
            desktop_open: false,
            desktop_pairing: false,
            desktop_authorized: false,
            began: now,
            gone: None,
            host,
            trust_challenge: None,
            trusted_client: None,
        }
    }

    fn run(mut self) {
        let end = loop {
            if let Err(end) = self.step() {
                break end;
            }
        };
        // A desktop that controlled this one leaves a line however it went,
        // a socket gone without a close included: the host's window changes
        // back, and a report should say why (D870). It says how, too: which
        // end closed, with what code, or the error the socket gave (D879).
        // Phones come and go all day; only a connection that was, or was
        // allowed to be, a desktop is worth a line at info.
        let how = end_text(&end, self.gone.as_deref());
        let lived = self.began.elapsed().as_secs();
        if self.desktop_open {
            log::info!(
                "remote: {} stopped controlling this desktop after {lived} s: {how}",
                self.peer
            );
        } else if self.desktop_authorized {
            log::info!(
                "remote: desktop {} disconnected after {lived} s: {how}",
                self.peer
            );
        } else {
            log::debug!("remote: {} disconnected after {lived} s: {how}", self.peer);
        }
        self.shared.remote.desktop.release(self.conn);
        self.release_macros();
        if let Some(id) = self.trusted_client.take() {
            self.shared.clients.forget_trusted(&id);
        } else if let Phase::Authenticated(id) = &self.phase {
            // Last seen is when it left, not when it came (D500).
            self.shared.clients.seen(id);
        }
        if let Phase::Approval(id) = self.phase {
            self.shared.pairing().forget(id);
        }
        // A frame half written (L-20) leaves no room for a close frame.
        if let End::Close(code, reason) = end
            && self.desk_preview_sent == 0
            && ws::write_close(&mut self.stream, code, reason).is_ok()
        {
            linger(&mut self.stream);
        }
        // Closing: a socket already closed by its peer needs no shutdown.
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        // The shutdown ends the reader thread's read at once.
        if let Some(inbox) = &self.inbox {
            inbox.stop.store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(handle) = self.reader_thread.take() {
            // A panic in it already aborted the process in release builds.
            let _ = handle.join();
        }
    }

    /// One read (or tick), then the timers and the state push.
    fn step(&mut self) -> Result<(), End> {
        self.ordered_out()?;
        let read = match &self.inbox {
            Some(inbox) => {
                // A drawn session waits here, for a message from the reader
                // thread or a frame published for it, or a tick for the
                // timers and the rest of what it pushes.
                if inbox.lock().is_empty() {
                    self.wake.wait(self.shared.limits.tick);
                }
                inbox
                    .lock()
                    .pop_front()
                    .map_or(Ok(None), |item| item.map(Some))
            }
            None => self.reader.read(&mut self.stream),
        };
        match read {
            Ok(Some(message)) => {
                // The read may have waited a whole tick, and a revoke in
                // that time comes before what the client sent (D1144).
                self.ordered_out()?;
                self.heard = Instant::now();
                self.shared.heard(self.conn);
                if self.spend()? {
                    self.message(message)?;
                } else {
                    self.release_over_rate(&message)?;
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.gone = Some(read_failure_text(&error));
                return Err(match error.close_code() {
                    Some(code) => {
                        log::info!("remote: {} closed: {}", self.peer, error.reason());
                        End::Close(code, error.reason())
                    }
                    None => End::Gone,
                });
            }
        }
        self.timers()?;
        self.push_state()?;
        Ok(())
    }

    /// Whether this connection has been told to end: the remote stopped, a
    /// newer connection took its place, or its client was revoked.
    fn ordered_out(&self) -> Result<(), End> {
        if self.shared.stopping() {
            return Err(End::Close(close::GOING_AWAY, "the remote was switched off"));
        }
        if self.shared.evicted(self.conn) {
            return Err(End::Close(
                close::POLICY,
                "too many connections from this address",
            ));
        }
        if self.shared.revoked(self.conn) {
            return Err(End::Close(close::POLICY, "revoked on the desktop"));
        }
        Ok(())
    }

    /// Moves a drawn session's reading to a thread of its own, once, and
    /// has the host wake this thread when it publishes for it (L-22). If
    /// the socket cannot be shared with a thread, the session polls it as
    /// before.
    fn start_reader(&mut self) -> Result<(), End> {
        if self.inbox.is_some() {
            return Ok(());
        }
        let tick = self.shared.limits.tick;
        let set_poll = |stream: &TimedStream, wait: Duration| {
            if let Err(error) = stream.set_wait(Some(wait)) {
                log::debug!("remote: poll interval not set: {error}");
            }
        };
        let stream = match self.stream.try_clone() {
            Ok(stream) => stream,
            Err(error) => {
                log::debug!("remote: {}: no second handle ({error}); polling", self.peer);
                set_poll(&self.stream, FALLBACK_POLL);
                return Ok(());
            }
        };
        // The read timeout is the socket's, so the reader's wait is set
        // here: it only has to notice that it should stop.
        set_poll(&stream, tick);
        let inbox = Arc::new(Inbox::default());
        let reader = std::mem::replace(&mut self.reader, Reader::new(0, Vec::new()));
        let (queue, wake) = (Arc::clone(&inbox), Arc::clone(&self.wake));
        match std::thread::Builder::new()
            .name("strobe-remote-read".to_string())
            .spawn(move || read_into(reader, stream, &queue, &wake))
        {
            Ok(handle) => {
                self.reader_thread = Some(handle);
                self.inbox = Some(inbox);
                if !self
                    .shared
                    .remote
                    .desktop
                    .set_wake(self.conn, Arc::clone(&self.wake))
                {
                    log::debug!("remote: {} is not the owner to wake", self.peer);
                }
                Ok(())
            }
            Err(error) => {
                // The reader went with the closure; the connection cannot
                // go on without it.
                self.gone = Some(format!("no thread for reading: {error}"));
                Err(End::Gone)
            }
        }
    }

    /// Takes one token from the bucket. A paired client over its rate gets
    /// `busy` (at most once a second) and `Ok(false)`: its message is
    /// dropped and the connection stays, so two faders moved at once do not
    /// disconnect the phone (L-13). The desktop holding the lease waits for
    /// its token instead: its messages carry the ends of presses and typed
    /// text, and one dropped would leave a button down on the host (D1144).
    /// Anyone not yet paired is closed.
    fn spend(&mut self) -> Result<bool, End> {
        let limits = &self.shared.limits;
        // The desktop holding the lease sends its edits as they happen
        // (D513); anyone else keeps the phone's budget.
        let (rate, burst) = if self.desktop_open {
            (limits.desktop_rate_per_second, limits.desktop_burst)
        } else {
            (limits.rate_per_second, limits.burst)
        };
        let now = Instant::now();
        let elapsed = now
            .saturating_duration_since(self.bucket.last)
            .as_secs_f64();
        self.bucket.last = now;
        self.bucket.tokens = (self.bucket.tokens + elapsed * rate).min(burst);
        if self.bucket.tokens < 1.0 && self.desktop_open {
            // A few milliseconds at the lease holder's rate. What it sends
            // meanwhile waits in the socket, which slows it down.
            let short = Duration::try_from_secs_f64((1.0 - self.bucket.tokens) / rate)
                .unwrap_or(limits.tick);
            std::thread::sleep(short.min(limits.tick));
            self.bucket.last = Instant::now();
            self.bucket.tokens = 1.0;
        }
        if self.bucket.tokens < 1.0 {
            if matches!(self.phase, Phase::Authenticated(_)) {
                if now.saturating_duration_since(self.bucket.last_busy) >= Duration::from_secs(1) {
                    self.bucket.last_busy = now;
                    log::warn!("remote: {} is over its rate; messages dropped", self.peer);
                    // A failed write ends the connection on its next read.
                    let _ = self.send(&ServerMessage::error(ErrorCode::Busy, "too many messages"));
                }
                return Ok(false);
            }
            log::warn!("remote: {} sent too many messages; dropped", self.peer);
            // If the error cannot be sent, the read loop ends this connection
            // on its next turn.
            let _ = self.send(&ServerMessage::error(ErrorCode::Busy, "too many messages"));
            return Err(End::Close(close::POLICY, "too many messages"));
        }
        self.bucket.tokens -= 1.0;
        Ok(true)
    }

    /// A message dropped because its phone is over its rate still lets go of
    /// a pad that phone holds (D1144): the page sends a release once, so one
    /// dropped would leave the macro held on the host for the rest of the
    /// connection. Each needs an earlier press that was within the rate.
    fn release_over_rate(&mut self, message: &Message) -> Result<(), End> {
        if self.held_macros.is_empty() {
            return Ok(());
        }
        let Message::Text(text) = message else {
            return Ok(());
        };
        let Ok(ClientMessage::Act {
            request_id,
            act: Act::Macro { id, down: false },
        }) = decode_client(text)
        else {
            return Ok(());
        };
        if self.let_go(id) {
            return self.send_result(request_id, true, None);
        }
        Ok(())
    }

    /// Lets go of pad `id` if this connection holds it; whether it did.
    fn let_go(&mut self, id: u32) -> bool {
        let Some(at) = self.held_macros.iter().position(|held| *held == id) else {
            return false;
        };
        self.held_macros.swap_remove(at);
        self.shared.remote.let_go_pad(id);
        true
    }

    fn timers(&mut self) -> Result<(), End> {
        let limits = &self.shared.limits;
        let now = Instant::now();
        if now.saturating_duration_since(self.heard) >= limits.idle_timeout {
            return Err(End::Close(close::GOING_AWAY, "idle"));
        }
        // A phone that vanished with a pad down is not holding it (D1144).
        // The connection itself is given the full idle time to come back.
        if !self.held_macros.is_empty()
            && now.saturating_duration_since(self.heard) >= limits.dead_hold
        {
            log::info!(
                "remote: {} went silent holding a pad; the pad is released",
                self.peer
            );
            self.release_macros();
        }
        match self.phase.clone() {
            Phase::Hello | Phase::Unauthenticated => {
                if now.saturating_duration_since(self.since_auth_wait) >= limits.auth_timeout {
                    return Err(End::Close(close::POLICY, "pair or authenticate first"));
                }
            }
            Phase::Approval(id) => {
                let decision = self.shared.pairing().decision(id, now);
                match decision {
                    Decision::Waiting => {}
                    Decision::Approved => {
                        self.shared.pairing().forget(id);
                        self.approved()?;
                    }
                    Decision::Denied | Decision::Expired => {
                        self.shared.pairing().forget(id);
                        self.phase = Phase::Unauthenticated;
                        self.since_auth_wait = now;
                        let why = if decision == Decision::Denied {
                            "declined on the desktop"
                        } else {
                            "not approved in time; ask again"
                        };
                        log::info!("remote: pairing for {} {why}", self.peer);
                        self.send(&ServerMessage::error(ErrorCode::PairingRejected, why))?;
                    }
                }
            }
            Phase::Authenticated(id) => {
                // The trusted pairing belongs to the switch it was proved
                // under: with it off the session ends, whatever raced.
                if self.trusted_client.is_some() && !self.shared.remote.desktop.enabled() {
                    return Err(End::Close(close::POLICY, "desktop control disabled"));
                }
                // Every session belongs to its entry in the list. A revoke,
                // a revoke all or a trusted reconnect that replaced it can
                // land between the authentication (a token, an approval or
                // a proof) and this connection being marked with its client
                // id, which would leave the session running with nothing on
                // the list to revoke.
                if !self.shared.clients.contains(&id) {
                    return Err(End::Close(close::POLICY, "revoked on the desktop"));
                }
            }
        }
        Ok(())
    }

    /// A request with no code (D468, D469), labelled `label`, from a
    /// device that called itself `name`: in front of the operator, or
    /// refused with why.
    fn ask(&mut self, label: String, name: &str) -> Result<(), End> {
        self.asked = (name.to_owned(), label.clone());
        let attempt = self
            .shared
            .pairing()
            .request(label, self.origin(), Instant::now());
        match attempt {
            Ok(id) => {
                log::info!(
                    "remote: {} ({name}) asked to pair{}; waiting for approval",
                    self.peer,
                    if self.desktop_pairing {
                        " for desktop control"
                    } else {
                        ""
                    }
                );
                self.phase = Phase::Approval(id);
                Ok(())
            }
            Err(refusal) => {
                let why = match refusal {
                    Refusal::Full => "too many devices are waiting for approval",
                    Refusal::Pending => "this device is already waiting for approval",
                    Refusal::Cooling => "the desktop said no a moment ago; try again later",
                    Refusal::NotOpen | Refusal::Wrong(_) | Refusal::Burned => "not now; try again",
                };
                log::info!("remote: refused a request from {}: {refusal:?}", self.peer);
                self.failed(ErrorCode::PairingRejected, why)
            }
        }
    }

    /// Trusted pairing, step one (D288): hand out a challenge.
    fn trust_start(&mut self, controller_id: String) -> Result<(), End> {
        let Some(trust) = self
            .shared
            .trust
            .as_ref()
            .filter(|_| self.shared.remote.desktop.enabled())
        else {
            log::info!(
                "remote: {} asked for trusted pairing; the host has no trust file or full \
                 desktop access is off",
                self.peer
            );
            return self.send(&ServerMessage::error(
                ErrorCode::Unavailable,
                TRUST_UNAVAILABLE,
            ));
        };
        let Some(host) = self.host.clone() else {
            log::warn!(
                "remote: {} asked for trusted pairing under a Host that is not the address it \
                 reached",
                self.peer
            );
            return self.send(&ServerMessage::error(
                ErrorCode::InvalidRequest,
                "for trusted pairing, open the host at its own IP address and port",
            ));
        };
        let now = Instant::now();
        let admitted = super::lock(&trust.limiter).admit(self.peer.ip(), now);
        if let Err(wait) = admitted {
            log::warn!(
                "remote: trusted pairing from {} paused after failed proofs ({} s left)",
                self.peer,
                wait.as_secs() + 1
            );
            // The close that follows ends the connection either way.
            let _ = self.send(&ServerMessage::error(
                ErrorCode::Busy,
                &format!(
                    "too many failed attempts; try again in {} s",
                    wait.as_secs() + 1
                ),
            ));
            return Err(End::Close(close::POLICY, "too many failed attempts"));
        }
        if self.shared.clients.trust_blocked(&controller_id) {
            log::warn!(
                "remote: refused trusted controller {controller_id} from {}: revoked on the host",
                self.peer
            );
            return self.send(&ServerMessage::error(
                ErrorCode::Unauthorized,
                "this controller was revoked on the host",
            ));
        }
        match Challenge::issue(&host, &controller_id, now) {
            Ok(challenge) => {
                let nonce = challenge.nonce_hex();
                self.trust_challenge = Some(challenge);
                self.send(&ServerMessage::TrustChallenge { nonce })
            }
            Err(error) => {
                log::warn!("remote: no random bytes for a trust challenge: {error}");
                self.send(&ServerMessage::error(
                    ErrorCode::Unavailable,
                    TRUST_UNAVAILABLE,
                ))
            }
        }
    }

    /// Trusted pairing, step two (D288): judge the proof and, if it holds,
    /// pair for full desktop control with no approval.
    fn trust_proof(&mut self, response: &str) -> Result<(), End> {
        let Some(challenge) = self.trust_challenge.take() else {
            return self.failed(
                ErrorCode::InvalidRequest,
                "no trust challenge is waiting; start again",
            );
        };
        let Some(trust) = self
            .shared
            .trust
            .as_ref()
            .filter(|_| self.shared.remote.desktop.enabled())
        else {
            return self.send(&ServerMessage::error(
                ErrorCode::Unavailable,
                TRUST_UNAVAILABLE,
            ));
        };
        let now = Instant::now();
        let controller_id = challenge.controller_id().to_owned();
        let verdict = challenge.verify(&trust.secret, response, now);
        let why = match verdict {
            Verdict::Accepted => None,
            Verdict::Expired => Some("the challenge expired; try again"),
            Verdict::Wrong => Some("that trust file does not match this host"),
        };
        if let Some(why) = why {
            let recorded = super::lock(&trust.limiter).failure(self.peer.ip(), now);
            log::warn!(
                "remote: trusted pairing for {controller_id} from {} refused ({verdict:?}); \
                 failure {} from this address{}{}",
                self.peer,
                recorded.failures,
                recorded
                    .peer_pause
                    .map_or(String::new(), |p| format!(", paused for {} s", p.as_secs())),
                recorded.global_pause.map_or(String::new(), |p| format!(
                    ", and every address paused for {} s",
                    p.as_secs()
                )),
            );
            return self.failed(ErrorCode::PairingRejected, why);
        }
        super::lock(&trust.limiter).success(self.peer.ip());
        let label = format!(
            "{}{controller_id}, {}",
            crate::desktop::TRUSTED_LABEL_PREFIX,
            self.label
        );
        let device = self.device(&controller_id);
        match self
            .shared
            .clients
            .pair_trusted(&label, &device, &controller_id)
        {
            Ok(pairing) => {
                // The switch may have gone off while the proof was judged.
                if !self.shared.remote.desktop.enabled() {
                    self.shared.clients.forget_trusted(&pairing.client_id);
                    return self.send(&ServerMessage::error(
                        ErrorCode::Unavailable,
                        TRUST_UNAVAILABLE,
                    ));
                }
                self.shared.supersede(&pairing.superseded);
                log::info!(
                    "remote: {} paired as trusted controller {controller_id} (client {}) \
                     with the trust file; no approval was asked",
                    self.peer,
                    pairing.client_id
                );
                self.trusted_client = Some(pairing.client_id.clone());
                self.desktop_authorized = true;
                self.authenticated(pairing.client_id)
            }
            Err(TrustedRefusal::Revoked) => {
                log::warn!(
                    "remote: refused trusted controller {controller_id} from {}: revoked on the host",
                    self.peer
                );
                self.send(&ServerMessage::error(
                    ErrorCode::Unauthorized,
                    "this controller was revoked on the host",
                ))
            }
            Err(TrustedRefusal::Full) => self.send(&ServerMessage::error(
                ErrorCode::Unavailable,
                "too many remotes are paired; revoke one on the host",
            )),
            Err(TrustedRefusal::NoRandom(error)) => {
                log::warn!("remote: no random bytes for a trusted pairing: {error}");
                self.send(&ServerMessage::error(
                    ErrorCode::Unavailable,
                    TRUST_UNAVAILABLE,
                ))
            }
        }
    }

    /// The operator approved: issue the client's token.
    fn approved(&mut self) -> Result<(), End> {
        if self.desktop_pairing && !self.shared.remote.desktop.enabled() {
            self.phase = Phase::Unauthenticated;
            self.since_auth_wait = Instant::now();
            return self.send(&ServerMessage::error(
                ErrorCode::Unavailable,
                "Full desktop access was disabled before approval; open pairing again",
            ));
        }
        // What the operator approved, the name included (D500).
        let (name, label) = self.asked.clone();
        let device = self.device(&name);
        match self
            .shared
            .clients
            .pair_device(&label, &device, self.desktop_pairing)
        {
            Ok((client_id, token)) => {
                log::info!("remote: {} paired as client {client_id}", self.peer);
                self.send(&ServerMessage::Paired {
                    client_id: client_id.clone(),
                    token: token.expose().to_string(),
                })?;
                self.desktop_authorized = self.desktop_pairing;
                self.authenticated(client_id)
            }
            Err(error) => {
                log::warn!("remote: could not pair {}: {error}", self.peer);
                self.phase = Phase::Unauthenticated;
                self.since_auth_wait = Instant::now();
                self.send(&ServerMessage::error(
                    ErrorCode::PairingRejected,
                    &format!("the desktop could not save the pairing: {error}"),
                ))
            }
        }
    }

    /// This connection's device, under `name` (D500).
    fn device(&self, name: &str) -> Device {
        Device {
            name: name.to_owned(),
            platform: self.platform.to_owned(),
            address: Some(self.peer.ip()),
        }
    }

    /// Enters the authenticated phase and sends the whole state.
    fn authenticated(&mut self, client_id: String) -> Result<(), End> {
        self.shared.set_client(self.conn, &client_id);
        self.send(&ServerMessage::Authenticated {
            client_id: client_id.clone(),
        })?;
        self.phase = Phase::Authenticated(client_id);
        self.sent_revision = None;
        self.push_state()
    }

    /// Sends the snapshot if its revision moved since the last one sent.
    fn push_state(&mut self) -> Result<(), End> {
        if !matches!(self.phase, Phase::Authenticated(_)) {
            return Ok(());
        }
        if self.desktop_open {
            if !self.shared.remote.desktop.owns(self.conn) {
                return Err(End::Close(close::POLICY, "desktop control disabled"));
            }
            self.push_paint()?;
            self.push_desktop_preview()?;
            if let Some((revision, frame)) = self.shared.remote.desktop.frame()
                && self.desktop_revision != Some(revision)
            {
                // The rows go first, so the frame finds them waiting (D515).
                if self.controls_asked
                    && let Some((at, layout)) = self.shared.remote.desktop.layout()
                    && at == revision
                {
                    self.send(&layout)?;
                }
                self.send(&frame)?;
                self.desktop_revision = Some(revision);
            }
            if let Some((revision, message)) = self.shared.remote.desktop.clipboard()
                && self.clipboard_revision != Some(revision)
            {
                self.send(&message)?;
                self.clipboard_revision = Some(revision);
            }
            self.push_controls()?;
        }
        self.push_perf()?;
        self.push_show()?;
        self.push_preview()?;
        self.push_hosts()?;
        self.push_thumbs()?;
        let (revision, snapshot) = self.shared.remote.snapshot();
        if self.sent_revision == Some(revision) {
            return Ok(());
        }
        self.send(&snapshot.to_message(revision))?;
        self.sent_revision = Some(revision);
        Ok(())
    }

    /// Sends the newest performance sample (D567) if this connection asked
    /// for the feed and has not had that one yet. The host publishes once a
    /// second, so this sends at most that often.
    fn push_perf(&mut self) -> Result<(), End> {
        if !self.perf_open {
            return Ok(());
        }
        let Some((revision, sample)) = self.shared.remote.perf() else {
            return Ok(());
        };
        if self.perf_revision == Some(revision) {
            return Ok(());
        }
        self.send(&ServerMessage::Perf { revision, sample })?;
        self.perf_revision = Some(revision);
        Ok(())
    }

    /// Sends the show's lists and live numbers (D763) that this connection
    /// has not had, if it opened the show surface. Nothing is sent before the
    /// app first publishes (revision 0).
    fn push_show(&mut self) -> Result<(), End> {
        if self.show_watch.is_none() {
            return Ok(());
        }
        let (revision, lists) = self.shared.remote.show();
        if revision > 0 && self.show_revision != Some(revision) {
            self.send(&ServerMessage::Show {
                revision,
                show: (*lists).clone(),
            })?;
            self.show_revision = Some(revision);
        }
        let (revision, live) = self.shared.remote.live();
        if revision > 0 && self.live_revision != Some(revision) {
            self.send(&ServerMessage::Live { revision, live })?;
            self.live_revision = Some(revision);
        }
        Ok(())
    }

    /// Sends the newest preview frame (D765) if this connection opened the
    /// preview and has not had it.
    fn push_preview(&mut self) -> Result<(), End> {
        if self.preview_watch.is_none() {
            return Ok(());
        }
        let Some((revision, size, jpeg)) = self.shared.remote.preview() else {
            return Ok(());
        };
        if self.preview_revision == Some(revision) {
            return Ok(());
        }
        self.send(&ServerMessage::Preview {
            revision,
            size,
            jpeg: (*jpeg).clone(),
        })?;
        self.preview_revision = Some(revision);
        Ok(())
    }

    /// Sends the host list (D764) when it changed, looking at most every
    /// [`HOSTS_EVERY`], if this connection opened the picker.
    fn push_hosts(&mut self) -> Result<(), End> {
        if self.hosts_watch.is_none() {
            return Ok(());
        }
        let now = Instant::now();
        if !self.hosts_sent.is_empty()
            && now.saturating_duration_since(self.hosts_checked) < HOSTS_EVERY
        {
            return Ok(());
        }
        self.hosts_checked = now;
        let hosts = self.shared.hosts.list();
        if hosts == self.hosts_sent {
            return Ok(());
        }
        self.send(&ServerMessage::Hosts {
            hosts: hosts.clone(),
        })?;
        self.hosts_sent = hosts;
        Ok(())
    }

    /// Sends each scene picture this connection asked for that the app has
    /// made since (D767).
    fn push_thumbs(&mut self) -> Result<(), End> {
        let mut at = 0;
        while let Some(&index) = self.thumbs_pending.get(at) {
            let Some(jpeg) = self.shared.remote.thumb(index) else {
                at += 1;
                continue;
            };
            self.thumbs_pending.swap_remove(at);
            self.send(&ServerMessage::Thumb {
                index,
                jpeg: jpeg.map(|j| (*j).clone()),
            })?;
        }
        Ok(())
    }

    /// Waits for a submitted request's answer and sends it as a
    /// `command_result`, for `command` and `act` alike.
    fn answer(
        &mut self,
        request_id: String,
        submitted: Result<Pending, ErrorCode>,
    ) -> Result<(), End> {
        let reply = match submitted {
            Ok(pending) => pending.wait(self.shared.limits.command_timeout),
            Err(code) => Err(code),
        };
        let result = match reply {
            Ok(Answer::Accepted) => (true, None),
            Ok(Answer::Rejected(reason)) => (false, Some(reason)),
            Err(ErrorCode::Busy) => (false, Some("Strobe is busy; try again".to_string())),
            Err(ErrorCode::Unavailable) => {
                // If the error cannot be sent, the read loop ends this
                // connection on its next turn.
                let _ = self.send(&ServerMessage::error(
                    ErrorCode::Unavailable,
                    "the remote was switched off",
                ));
                return Err(End::Close(close::GOING_AWAY, "the remote was switched off"));
            }
            Err(other) => (false, Some(format!("{other:?}"))),
        };
        self.send_result(request_id, result.0, result.1)
    }

    /// Sends a command's result, then the state.
    fn send_result(
        &mut self,
        request_id: String,
        accepted: bool,
        reason: Option<String>,
    ) -> Result<(), End> {
        self.send(&ServerMessage::CommandResult {
            request_id,
            accepted,
            reason,
        })?;
        self.push_state()
    }

    /// Sends the paint frames waiting for this connection (D870), in order,
    /// each after its rows (D515).
    fn push_paint(&mut self) -> Result<(), End> {
        if !self.paint_open {
            return Ok(());
        }
        self.finish_preview()?;
        let mut frames = std::mem::take(&mut self.paint_out);
        self.shared
            .remote
            .desktop
            .take_paint(self.conn, &mut frames);
        let mut result = Ok(());
        for frame in frames.drain(..) {
            if self.controls_asked
                && let Some(layout) = &frame.layout
                && let Err(end) = self.send(layout)
            {
                result = Err(end);
                break;
            }
            if let Err(error) = ws::write_binary(&mut self.stream, &frame.bytes) {
                result = Err(self.write_failed("a paint frame", &error));
                break;
            }
            self.desktop_revision = Some(frame.revision);
        }
        frames.clear();
        self.paint_out = frames;
        result
    }

    /// Sends the newest scene preview (D878) after the paint frames
    /// waiting, never before them. It is one slot the encoder overwrites,
    /// so a slow connection costs it pictures, not the paint stream.
    fn push_desktop_preview(&mut self) -> Result<(), End> {
        if !self.paint_open || !self.desk_preview_pace.due(Instant::now()) {
            return Ok(());
        }
        let started = Instant::now();
        if self.desk_preview_sent == 0 {
            // Nothing half-written: take the newest picture.
            let mut out = std::mem::take(&mut self.desk_preview_out);
            let taken = self.shared.remote.desktop.take_preview(
                self.conn,
                &mut self.desk_preview_revision,
                &mut out,
            );
            if taken {
                ws::binary_frame_into(&mut self.desk_preview_frame, &out);
            }
            self.desk_preview_out = out;
            if !taken {
                return Ok(());
            }
        }
        // A short wait, not the session's write timeout: a link that cannot
        // take a picture in this long is told so by the pacer, and keeps
        // its session (L-20).
        // Best effort: without it the picture waits the session's own
        // timeout, as before.
        let _ = self
            .stream
            .set_write_timeout(Some(PreviewPace::WRITE_TIMEOUT));
        let written = ws::write_resumable(
            &mut self.stream,
            &self.desk_preview_frame,
            &mut self.desk_preview_sent,
            ws::TIMEOUT_TAKES_ALL,
        );
        // Best effort, as above.
        let _ = self
            .stream
            .set_write_timeout(Some(self.shared.limits.write_timeout));
        match written {
            Ok(true) => {
                self.desk_preview_sent = 0;
                self.desk_preview_pace.wrote(started, started.elapsed());
                Ok(())
            }
            Ok(false) if self.desk_preview_sent == 0 => {
                // Not a byte went out: the picture is dropped at a frame
                // boundary and the next one is tried after a back-off.
                log::debug!(
                    "remote: {} is slow; a preview picture was dropped",
                    self.peer
                );
                self.desk_preview_pace
                    .wrote(started, PreviewPace::WRITE_TIMEOUT);
                Ok(())
            }
            Ok(false) => {
                // Part of it is out and cannot be taken back: the rest goes
                // before anything else (`finish_preview`), and the pacer
                // slows the pictures meanwhile.
                self.desk_preview_pace
                    .wrote(started, PreviewPace::WRITE_TIMEOUT);
                Ok(())
            }
            Err(error) => Err(self.write_failed("a preview", &error)),
        }
    }

    /// Finishes a preview picture that timed out part-way (L-20), with the
    /// session's own write timeout, before another message is written: the
    /// stream is in the middle of a frame until it is out. A link that
    /// still does not take it ends the session, as before.
    fn finish_preview(&mut self) -> Result<(), End> {
        if self.desk_preview_sent == 0 {
            return Ok(());
        }
        match ws::write_resumable(
            &mut self.stream,
            &self.desk_preview_frame,
            &mut self.desk_preview_sent,
            ws::TIMEOUT_TAKES_ALL,
        ) {
            Ok(true) => {
                self.desk_preview_sent = 0;
                Ok(())
            }
            Ok(false) => Err(self.write_failed(
                "the rest of a preview",
                &io::Error::from(io::ErrorKind::TimedOut),
            )),
            Err(error) => Err(self.write_failed("the rest of a preview", &error)),
        }
    }

    /// Sends the host's controls if a newer publication is out (D513). A
    /// bank's definitions go once per connection, the first time its id is
    /// sent; after that only its values do.
    fn push_controls(&mut self) -> Result<(), End> {
        let Some((revision, banks)) = self.shared.remote.desktop.controls() else {
            return Ok(());
        };
        if self.controls_revision == Some(revision) {
            return Ok(());
        }
        let banks: Vec<_> = banks
            .iter()
            .map(|bank| crate::desktop::SyncedBank {
                defs: bank
                    .defs
                    .clone()
                    .filter(|_| !self.banks_sent.contains(&bank.id)),
                ..bank.clone()
            })
            .collect();
        self.banks_sent = banks.iter().map(|bank| bank.id).collect();
        self.send(&ServerMessage::DesktopControls { revision, banks })?;
        self.controls_revision = Some(revision);
        Ok(())
    }

    /// Writes one message; a write that fails or times out drops the client.
    fn send(&mut self, message: &ServerMessage) -> Result<(), End> {
        self.finish_preview()?;
        let text = match serde_json::to_string(message) {
            Ok(text) => text,
            Err(error) => {
                self.gone = Some(format!("a message could not be encoded: {error}"));
                return Err(End::Gone);
            }
        };
        match ws::write_text(&mut self.stream, &text) {
            Ok(()) => Ok(()),
            Err(error) => Err(self.write_failed("a message", &error)),
        }
    }

    /// A write to the socket failed: say so at warn when the peer simply
    /// stopped reading, and keep the error for the line that ends the
    /// session, whatever it was (D879).
    fn write_failed(&mut self, what: &str, error: &io::Error) -> End {
        if http::timed_out(error) {
            log::warn!("remote: {} is not reading; dropped", self.peer);
        }
        self.gone = Some(format!("writing {what} failed: {}", io_text(error)));
        End::Gone
    }

    /// Lets go of every pad this connection holds (D852). A phone that
    /// sleeps, loses signal or is closed with a pad down would otherwise
    /// leave its macro held on the host. Pads are counted per holder: the
    /// host releases one only when the last phone holding it lets go, and
    /// that release goes by a path a full command queue cannot refuse.
    fn release_macros(&mut self) {
        for id in std::mem::take(&mut self.held_macros) {
            self.shared.remote.let_go_pad(id);
        }
    }

    /// Who this connection is counted as when it asks to pair.
    fn origin(&self) -> Origin {
        if self.proxied {
            Origin::proxied(self.peer.ip(), self.conn)
        } else {
            Origin::direct(self.peer.ip())
        }
    }

    /// Refuses an attempt from an address that has failed too often across
    /// its connections (D852). Not for a peer behind the proxy, whose
    /// address is every phone's: its own failure count ends the connection,
    /// and the connection slots and message limits bound the rest (D856).
    fn gate(&mut self) -> Result<(), End> {
        if self.proxied {
            return Ok(());
        }
        let blocked = super::lock(&self.shared.attempts).blocked(self.peer.ip(), Instant::now());
        let Some(wait) = blocked else {
            return Ok(());
        };
        // The close that follows ends the connection either way.
        let _ = self.send(&ServerMessage::error(
            ErrorCode::Busy,
            &format!(
                "too many failed attempts; try again in {} s",
                wait.as_secs() + 1
            ),
        ));
        Err(End::Close(close::POLICY, "too many failed attempts"))
    }

    /// A failed pairing or authentication attempt; too many end it.
    fn failed(&mut self, code: ErrorCode, why: &str) -> Result<(), End> {
        self.failures += 1;
        let over = !self.proxied
            && super::lock(&self.shared.attempts).failure(self.peer.ip(), Instant::now());
        self.send(&ServerMessage::error(code, why))?;
        if self.failures >= MAX_FAILURES || over {
            log::warn!("remote: {} failed {MAX_FAILURES} times; dropped", self.peer);
            return Err(End::Close(close::POLICY, "too many failed attempts"));
        }
        Ok(())
    }

    fn message(&mut self, message: Message) -> Result<(), End> {
        match message {
            Message::Text(text) => self.text(&text),
            Message::Ping(payload) => {
                self.finish_preview()?;
                match ws::write_pong(&mut self.stream, &payload) {
                    Ok(()) => Ok(()),
                    Err(error) => Err(self.write_failed("a pong", &error)),
                }
            }
            Message::Pong => Ok(()),
            // A host's reader refuses a client's binary frame before this
            // (D870); should one get here, it is the same refusal.
            Message::Binary(_) => Err(End::Close(close::UNSUPPORTED, "binary frames")),
            Message::Close(code) => {
                log::debug!("remote: {} closed the connection ({code:?})", self.peer);
                self.gone = Some(match code {
                    Some(code) => format!("the peer sent a close frame (code {code})"),
                    None => "the peer sent a close frame".to_string(),
                });
                Err(End::Close(close::NORMAL, "bye"))
            }
        }
    }

    fn text(&mut self, text: &str) -> Result<(), End> {
        let message = match decode_client(text) {
            Ok(message) => message,
            Err(code) => {
                let fatal = self.phase == Phase::Hello;
                self.send(&ServerMessage::error(code, crate::NOT_UNDERSTOOD))?;
                return if fatal || code == ErrorCode::VersionMismatch {
                    Err(End::Close(close::POLICY, "say hello first"))
                } else {
                    Ok(())
                };
            }
        };
        match (self.phase.clone(), message) {
            (Phase::Unauthenticated, ClientMessage::TrustStart { controller_id }) => {
                self.trust_start(controller_id)
            }
            (Phase::Unauthenticated, ClientMessage::TrustProof { response }) => {
                self.trust_proof(&response)
            }
            (Phase::Authenticated(client_id), ClientMessage::DesktopOpen {}) => {
                let desktop = &self.shared.remote.desktop;
                // Our own earlier connection, gone silent, gives its lease
                // back (D407); nobody else's ever does.
                let leased = self.desktop_authorized
                    && (desktop.acquire(self.conn)
                        || (self.shared.reclaim_dead_lease(self.conn, &client_id) && {
                            log::info!(
                                "remote: client {client_id} reconnected from {}; its earlier \
                                 connection had gone silent and gave up the desktop lease (D407)",
                                self.peer
                            );
                            desktop.acquire(self.conn)
                        }));
                if leased {
                    self.desktop_open = true;
                    self.desktop_revision = None;
                    self.push_state()
                } else {
                    self.send(&ServerMessage::error(ErrorCode::Unavailable, "Enable full desktop control on the host; only one desktop can control it at a time"))
                }
            }
            (Phase::Authenticated(_), ClientMessage::DesktopInput { events }) => {
                if self.desktop_open && self.shared.remote.desktop.submit(self.conn, events) {
                    Ok(())
                } else {
                    Err(End::Close(close::POLICY, "desktop input refused"))
                }
            }
            (Phase::Authenticated(_), ClientMessage::DesktopControlsOpen {}) => {
                if self.desktop_open && self.shared.remote.desktop.want_controls(self.conn) {
                    self.controls_asked = true;
                    self.controls_revision = None;
                    self.banks_sent.clear();
                    self.push_state()
                } else {
                    self.send(&ServerMessage::error(
                        ErrorCode::Unavailable,
                        "only the desktop holding control gets the controls",
                    ))
                }
            }
            (Phase::Authenticated(_), ClientMessage::DesktopPaintOpen {}) => {
                if self.desktop_open && self.shared.remote.desktop.want_paint(self.conn) {
                    if !self.paint_open {
                        log::info!("remote: {} takes the UI as drawing data (D870)", self.peer);
                    }
                    self.paint_open = true;
                    self.start_reader()?;
                    self.push_state()
                } else {
                    self.send(&ServerMessage::error(
                        ErrorCode::Unavailable,
                        "only the desktop holding control gets its drawing",
                    ))
                }
            }
            (Phase::Authenticated(_), ClientMessage::DesktopPreview { on }) => {
                if self.desktop_open && self.shared.remote.desktop.want_preview(self.conn, on) {
                    // The next preview goes out whole, with its place.
                    self.desk_preview_revision = None;
                    Ok(())
                } else {
                    self.send(&ServerMessage::error(
                        ErrorCode::Unavailable,
                        "only the desktop holding control gets the preview",
                    ))
                }
            }
            (Phase::Authenticated(_), ClientMessage::DesktopControl { edits }) => {
                if self.desktop_open && self.shared.remote.desktop.submit_controls(self.conn, edits)
                {
                    Ok(())
                } else {
                    Err(End::Close(close::POLICY, "control edits refused"))
                }
            }
            (Phase::Authenticated(_), ClientMessage::PerfOpen {}) => {
                // Any paired controller may watch (D567); a phone too since
                // D766, for its Diagnostics tab: the numbers are read-only
                // and change nothing. No lease is needed, so watching never
                // takes control.
                if !self.perf_open {
                    log::info!("remote: {} is watching the performance feed", self.peer);
                }
                self.perf_open = true;
                self.perf_revision = None;
                self.push_state()
            }
            (Phase::Authenticated(_), ClientMessage::PerfClose {}) => {
                self.perf_open = false;
                Ok(())
            }
            (
                Phase::Unauthenticated | Phase::Approval(_),
                ClientMessage::DesktopOpen {}
                | ClientMessage::DesktopInput { .. }
                | ClientMessage::DesktopControlsOpen {}
                | ClientMessage::DesktopPaintOpen {}
                | ClientMessage::DesktopPreview { .. }
                | ClientMessage::DesktopControl { .. }
                | ClientMessage::PerfOpen {}
                | ClientMessage::PerfClose {},
            ) => self.send(&ServerMessage::error(
                ErrorCode::Unauthorized,
                "pair this desktop first",
            )),
            (_, ClientMessage::Ping {}) => self.send(&ServerMessage::Pong {}),
            (Phase::Hello, ClientMessage::Hello { protocol_version }) => {
                match negotiate(protocol_version) {
                    Ok(_) => {
                        self.phase = Phase::Unauthenticated;
                        self.send(&ServerMessage::Hello {
                            protocol_version: PROTOCOL_VERSION,
                            paired: false,
                        })
                    }
                    Err(code) => {
                        // If the error cannot be sent, the read loop ends
                        // this connection on its next turn.
                        let _ = self.send(&ServerMessage::error(
                            code,
                            &format!("this Strobe speaks protocol version {PROTOCOL_VERSION}"),
                        ));
                        Err(End::Close(close::POLICY, "version mismatch"))
                    }
                }
            }
            (Phase::Hello, _) => {
                // If the error cannot be sent, the read loop ends this
                // connection on its next turn.
                let _ = self.send(&ServerMessage::error(
                    ErrorCode::InvalidRequest,
                    "say hello first",
                ));
                Err(End::Close(close::POLICY, "say hello first"))
            }
            (Phase::Unauthenticated, ClientMessage::Authenticate { token }) => {
                self.gate()?;
                match self
                    .shared
                    .clients
                    .authenticate_from(&token, self.peer.ip())
                {
                    Some(auth) => {
                        log::info!(
                            "remote: client {} connected from {}",
                            auth.client_id,
                            self.peer
                        );
                        let client_id = auth.client_id.clone();
                        self.desktop_authorized = auth.desktop;
                        self.shared.set_client(self.conn, &client_id);
                        self.send(&ServerMessage::Authenticated {
                            client_id: client_id.clone(),
                        })?;
                        if let Some(next) = auth.rotated {
                            self.send(&ServerMessage::Paired {
                                client_id: client_id.clone(),
                                token: next.expose().to_string(),
                            })?;
                        }
                        self.phase = Phase::Authenticated(client_id);
                        self.sent_revision = None;
                        self.push_state()
                    }
                    None => {
                        log::info!("remote: {} sent a token that is not valid", self.peer);
                        self.failed(ErrorCode::Unauthorized, "not paired, or revoked")
                    }
                }
            }
            (
                Phase::Unauthenticated,
                request @ (ClientMessage::Pair { .. } | ClientMessage::PairDesktop { .. }),
            ) => {
                let (code, desktop) = match request {
                    ClientMessage::Pair { code } => (code, false),
                    ClientMessage::PairDesktop { code } => (code, true),
                    ClientMessage::Hello { .. }
                    | ClientMessage::Authenticate { .. }
                    | ClientMessage::Command { .. }
                    | ClientMessage::Ping {}
                    | ClientMessage::DesktopOpen {}
                    | ClientMessage::DesktopInput { .. }
                    | ClientMessage::DesktopControlsOpen {}
                    | ClientMessage::DesktopPaintOpen {}
                    | ClientMessage::DesktopPreview { .. }
                    | ClientMessage::DesktopControl { .. }
                    | ClientMessage::TrustStart { .. }
                    | ClientMessage::TrustProof { .. }
                    | ClientMessage::RequestDesktop { .. }
                    | ClientMessage::RequestPair { .. }
                    | ClientMessage::PerfOpen {}
                    | ClientMessage::PerfClose {}
                    | ClientMessage::ShowOpen {}
                    | ClientMessage::Act { .. }
                    | ClientMessage::PreviewOpen {}
                    | ClientMessage::PreviewClose {}
                    | ClientMessage::HostsOpen {}
                    | ClientMessage::Thumbs { .. } => return Err(End::Gone),
                };
                self.gate()?;
                if desktop && !self.shared.remote.desktop.enabled() {
                    return self.send(&ServerMessage::error(
                        ErrorCode::Unavailable,
                        "Enable full desktop control on the host before pairing this desktop",
                    ));
                }
                self.desktop_pairing = desktop;
                let label = if desktop {
                    format!("{}{}", crate::desktop::LABEL_PREFIX, self.label)
                } else {
                    self.label.clone()
                };
                self.asked = (String::new(), label.clone());
                let attempt = self.shared.pairing().try_code(&code, label, Instant::now());
                match attempt {
                    Ok(id) => {
                        log::info!(
                            "remote: {} gave the pairing code; waiting for approval",
                            self.peer
                        );
                        self.phase = Phase::Approval(id);
                        Ok(())
                    }
                    Err(refusal) => {
                        let why = match refusal {
                            Refusal::NotOpen => {
                                "pairing is not open on the desktop, or the code expired"
                            }
                            Refusal::Wrong(_) => "wrong code",
                            Refusal::Burned => "too many wrong codes; open pairing again",
                            Refusal::Full => "too many devices are waiting for approval",
                            Refusal::Pending | Refusal::Cooling => "not now; try again",
                        };
                        log::info!(
                            "remote: refused a pairing code from {}: {refusal:?}",
                            self.peer
                        );
                        self.failed(ErrorCode::PairingRejected, why)
                    }
                }
            }
            (Phase::Unauthenticated, ClientMessage::RequestPair { name }) => {
                self.desktop_pairing = false;
                let label = format!("{name}, {}", self.label);
                self.ask(label, &name)
            }
            (Phase::Unauthenticated, ClientMessage::RequestDesktop { name }) => {
                if !self.shared.remote.desktop.enabled() {
                    return self.send(&ServerMessage::error(
                        ErrorCode::Unavailable,
                        "Full desktop control is off on the host",
                    ));
                }
                self.desktop_pairing = true;
                let label = format!(
                    "{}{name} at {}",
                    crate::desktop::LABEL_PREFIX,
                    self.peer.ip()
                );
                self.ask(label, &name)
            }
            (Phase::Unauthenticated | Phase::Approval(_), ClientMessage::Command { .. }) => self
                .send(&ServerMessage::error(
                    ErrorCode::Unauthorized,
                    "pair this device first",
                )),
            (
                Phase::Authenticated(_),
                ClientMessage::Command {
                    request_id,
                    command,
                    at_ms,
                },
            ) => {
                // A tap of tempo is placed by the phone's own clock (L-18).
                let at = match (command, at_ms) {
                    (RemoteCommand::TapTempo, Some(phone_ms)) => {
                        Some(self.tap_clock.place(phone_ms, Instant::now()))
                    }
                    (_, _) => None,
                };
                let submitted = self.shared.remote.submit_at(&request_id, command, at);
                self.answer(request_id, submitted)
            }
            (Phase::Authenticated(_), ClientMessage::Act { request_id, act }) => {
                let held = match &act {
                    Act::Macro { id, down } => Some((*id, *down)),
                    Act::Cue { .. }
                    | Act::Scene { .. }
                    | Act::Preset { .. }
                    | Act::Palette { .. }
                    | Act::Fav { .. }
                    | Act::Meta { .. } => None,
                };
                // A release by a phone that holds the pad goes through the
                // host's holder count, not the command queue: it cannot be
                // refused for a full queue, and it lets the pad go only
                // when no other phone holds it.
                if let Some((id, false)) = held
                    && self.let_go(id)
                {
                    return self.send_result(request_id, true, None);
                }
                // A release from a phone that never held the pad, while
                // another phone does, is not the other phone's release
                // (D856): accepted, and nothing is submitted.
                if let Some((id, false)) = held
                    && self.shared.remote.pad_held(id)
                {
                    return self.send_result(request_id, true, None);
                }
                let submitted = self.shared.remote.submit_act(&request_id, act);
                if let (Some((id, true)), Ok(_)) = (held, &submitted)
                    && !self.held_macros.contains(&id)
                    && self.held_macros.len() < crate::show::MAX_MACROS
                {
                    self.held_macros.push(id);
                    self.shared.remote.hold_pad(id);
                }
                self.answer(request_id, submitted)
            }
            (Phase::Authenticated(_), ClientMessage::ShowOpen {}) => {
                if self.show_watch.is_none() {
                    self.show_watch = Some(self.shared.remote.watch_show());
                }
                self.show_revision = None;
                self.live_revision = None;
                self.push_state()
            }
            (Phase::Authenticated(_), ClientMessage::PreviewOpen {}) => {
                if self.preview_watch.is_none() {
                    log::info!("remote: {} is watching the preview", self.peer);
                    self.preview_watch = Some(self.shared.remote.watch_preview());
                }
                self.preview_revision = None;
                self.push_state()
            }
            (Phase::Authenticated(_), ClientMessage::PreviewClose {}) => {
                self.preview_watch = None;
                Ok(())
            }
            (Phase::Authenticated(_), ClientMessage::HostsOpen {}) => {
                if self.hosts_watch.is_none() {
                    self.hosts_watch = Some(self.shared.hosts.open());
                }
                self.hosts_sent.clear();
                self.push_state()
            }
            (Phase::Authenticated(_), ClientMessage::Thumbs { indices }) => {
                // The newest rows first: a phone scrolling fast wants what it
                // shows now, not what it flew past.
                self.thumbs_pending.retain(|i| !indices.contains(i));
                self.thumbs_pending.extend(&indices);
                let excess = self.thumbs_pending.len().saturating_sub(MAX_PENDING_THUMBS);
                self.thumbs_pending.drain(..excess);
                self.shared.remote.want_thumbs(&indices);
                self.push_thumbs()
            }
            (
                Phase::Unauthenticated | Phase::Approval(_),
                ClientMessage::Act { .. }
                | ClientMessage::ShowOpen {}
                | ClientMessage::PreviewOpen {}
                | ClientMessage::PreviewClose {}
                | ClientMessage::HostsOpen {}
                | ClientMessage::Thumbs { .. },
            ) => self.send(&ServerMessage::error(
                ErrorCode::Unauthorized,
                "pair this device first",
            )),
            (
                Phase::Unauthenticated | Phase::Approval(_) | Phase::Authenticated(_),
                ClientMessage::Hello { .. },
            )
            | (
                Phase::Approval(_) | Phase::Authenticated(_),
                ClientMessage::Pair { .. }
                | ClientMessage::PairDesktop { .. }
                | ClientMessage::Authenticate { .. }
                | ClientMessage::TrustStart { .. }
                | ClientMessage::TrustProof { .. }
                | ClientMessage::RequestDesktop { .. }
                | ClientMessage::RequestPair { .. },
            ) => self.send(&ServerMessage::error(
                ErrorCode::InvalidRequest,
                "not now: this connection is past that step",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_strobe_page_on_the_lan_may_connect_from_elsewhere() {
        for good in [
            "http://10.1.10.124:47812",
            "http://192.168.1.20:8080",
            "http://169.254.3.4:47812",
            "http://127.0.0.1:47812",
        ] {
            assert!(lan_page_origin(good), "{good}");
        }
        for bad in [
            "https://10.1.10.124:47812",
            "http://8.8.8.8:47812",
            "http://evil.example:47812",
            "http://10.1.10.124",
            "http://10.1.10.124:0",
            "http://[fd00::1]:47812",
            "null",
            "http://10.1.10.124:47812/path",
        ] {
            assert!(!lan_page_origin(bad), "{bad}");
        }
    }

    fn head(agent: &str) -> Head {
        Head {
            method: "GET".into(),
            target: "/ws".into(),
            headers: vec![("user-agent".into(), agent.into())],
            leftover: Vec::new(),
        }
    }

    #[test]
    fn a_device_is_named_by_one_word_of_its_user_agent() {
        assert_eq!(
            platform(&head(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) Secret/1.0"
            )),
            "iPhone",
            "an iPhone, and nothing else of the string"
        );
        assert_eq!(
            platform(&head("Mozilla/5.0 (Linux; Android 14; Pixel 8)")),
            "Android",
            "Android before Linux"
        );
        assert_eq!(platform(&head("")), "Device", "unknown");
    }

    #[test]
    fn a_session_end_says_who_closed_and_why() -> anyhow::Result<()> {
        let eof = read_failure_text(&ws::WsError::Closed);
        assert!(
            eof.contains("no close frame") && eof.contains("end of stream"),
            "a socket closed with no close frame says so: {eof}"
        );
        let reset = read_failure_text(&ws::WsError::Io(io::Error::new(
            io::ErrorKind::ConnectionReset,
            "reset by peer",
        )));
        assert!(
            reset.contains("ConnectionReset") && reset.contains("reset by peer"),
            "a reset keeps its kind and message: {reset}"
        );
        let bad = read_failure_text(&ws::WsError::TooBig);
        assert!(
            bad.contains("bad frame"),
            "a protocol fault is not a drop: {bad}"
        );
        assert_eq!(
            end_text(&End::Gone, Some(&eof)),
            eof,
            "a gone socket is its recorded reason"
        );
        assert!(
            end_text(&End::Gone, None).contains("no reason was recorded"),
            "and says so when nothing was recorded"
        );
        let closed = end_text(&End::Close(1008, "idle"), None);
        assert!(
            closed.contains("1008") && closed.contains("idle"),
            "a close names its code and reason: {closed}"
        );
        let both = end_text(
            &End::Close(1000, "bye"),
            Some("the peer sent a close frame"),
        );
        assert!(
            both.contains("the peer sent a close frame") && both.contains("1000"),
            "a peer's close and the answer are both named: {both}"
        );
        Ok(())
    }
}

/// How the scene preview adapts to its link (D917): each write is timed, a
/// slow one pushes the next preview further out (halving its rate, up to a
/// stop of a few seconds between pictures) and a fast one eases back. The
/// paint stream and the session are never slowed by it.
#[derive(Debug, Default)]
struct PreviewPace {
    /// Slow writes in a row, net of fast ones; the delay doubles per step.
    slow: u32,
    /// No preview is sent before this.
    not_before: Option<Instant>,
}

impl PreviewPace {
    /// A write slower than this says the link is struggling.
    const SLOW: Duration = Duration::from_millis(150);
    /// The delay after a slow write, per step, before doubling.
    const STEP: Duration = Duration::from_millis(100);
    /// Most doublings: 100 ms << 5 is 3.2 s between pictures.
    const MAX_STEPS: u32 = 5;
    /// How long one picture may take to start going out before it is
    /// dropped (L-20).
    const WRITE_TIMEOUT: Duration = Duration::from_millis(250);

    /// Whether a preview may be sent at `now`.
    fn due(&self, now: Instant) -> bool {
        self.not_before.is_none_or(|at| now >= at)
    }

    /// Records a write that began at `started` and took `took`.
    fn wrote(&mut self, started: Instant, took: Duration) {
        if took >= Self::SLOW {
            self.slow = (self.slow + 1).min(Self::MAX_STEPS);
            self.not_before = Some(started + took + Self::STEP * (1 << self.slow));
        } else {
            self.slow = self.slow.saturating_sub(1);
            self.not_before = None;
        }
    }
}

#[cfg(test)]
mod preview_pace_tests {
    use super::*;

    #[test]
    fn a_slow_link_drops_the_preview_rate_and_a_fast_one_restores_it() {
        let mut pace = PreviewPace::default();
        let t0 = Instant::now();
        assert!(pace.due(t0), "the first preview goes");
        pace.wrote(t0, Duration::from_millis(400));
        assert!(!pace.due(t0 + Duration::from_millis(500)), "backed off");
        let first = pace.not_before;
        pace.wrote(t0, Duration::from_millis(400));
        assert!(
            pace.not_before > first,
            "a second slow write backs off more"
        );
        for _ in 0..20 {
            pace.wrote(t0, Duration::from_secs(1));
        }
        assert_eq!(pace.slow, PreviewPace::MAX_STEPS, "the back-off is bounded");
        for _ in 0..PreviewPace::MAX_STEPS {
            pace.wrote(t0, Duration::from_millis(5));
        }
        assert!(pace.due(t0), "fast writes lift it");
    }
}
