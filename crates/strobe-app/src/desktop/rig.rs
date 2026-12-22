// ============================================================================
// Module:       strobe_app::desktop::rig
// Description:  A scripted fake host on loopback for the desktop controller's
//               worker tests: the WebSocket upgrade, framing, and messages.
//
// Dependencies: std::net, sha1, base64, serde_json; strobe-remote (messages)
// ============================================================================

//! The controller's worker talks to a real socket, so the rig is a host the
//! test drives by hand: it accepts one connection at a time on loopback,
//! answers the upgrade, says hello, and then sends exactly what the test
//! tells it to and hands back each message the controller sends, in order.
//! There is no window and no network beyond 127.0.0.1.
//!
//! A real host answers every request in the order it arrived
//! (`strobe_remote::server::session`'s read loop handles one message at a
//! time). The rig keeps that order because the test is the host: whatever
//! it sends before reading the controller's next message is what a host
//! would have answered so far. Pings are the exception: [`Peer::wait_for`]
//! answers each one it reads with a pong, as a host does, so a test that
//! does not care about them can forget they exist.

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{SocketAddr, TcpListener};
use std::time::{Duration, Instant};
use strobe_net::TimedStream;
use strobe_remote::{ClientMessage, ServerMessage};

/// How long a rig step waits for the controller before the test fails.
pub(super) const WAIT: Duration = Duration::from_secs(10);

/// A listening fake host. Each [`Self::accept`] is one connection.
pub(super) struct FakeHost {
    listener: TcpListener,
    address: SocketAddr,
}

impl FakeHost {
    /// Listens on a free loopback port.
    pub(super) fn bind() -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        Ok(Self { listener, address })
    }

    /// Where a controller connects.
    pub(super) fn address(&self) -> SocketAddr {
        self.address
    }

    /// The next connection, upgraded and greeted with a `hello`.
    pub(super) fn accept(&self) -> Result<Peer> {
        let until = Instant::now() + WAIT;
        let stream = loop {
            match self.listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= until {
                        bail!("no controller connected within {WAIT:?}");
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(error.into()),
            }
        };
        stream.set_nonblocking(false)?;
        let stream = TimedStream::from(stream);
        stream.set_wait(Some(Duration::from_millis(20)))?;
        let mut peer = Peer {
            stream,
            buffered: Vec::new(),
            seen: Vec::new(),
        };
        peer.upgrade()?;
        peer.send(&ServerMessage::Hello {
            protocol_version: strobe_remote::PROTOCOL_VERSION,
            paired: false,
        })?;
        Ok(peer)
    }
}

/// One accepted connection, as the host's end.
pub(super) struct Peer {
    stream: TimedStream,
    /// Bytes read and not yet a whole frame.
    buffered: Vec<u8>,
    /// Every message the controller sent, in order, pings included.
    seen: Vec<ClientMessage>,
}

impl Peer {
    /// Answers the controller's upgrade request.
    fn upgrade(&mut self) -> Result<()> {
        use sha1::{Digest as _, Sha1};
        let until = Instant::now() + WAIT;
        while !self.buffered.ends_with(b"\r\n\r\n") {
            if Instant::now() >= until || self.buffered.len() > 8192 {
                bail!("no upgrade request");
            }
            self.fill()?;
        }
        let head = String::from_utf8_lossy(&self.buffered).to_string();
        self.buffered.clear();
        let key = head
            .lines()
            .find_map(|line| {
                line.split_once(':')
                    .filter(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-key"))
                    .map(|(_, value)| value.trim().to_string())
            })
            .context("an upgrade request without a key")?;
        let mut hasher = Sha1::new();
        hasher.update(key.as_bytes());
        hasher.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
        let accept = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
        let reply = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: \
             Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        self.stream.write_all(reply.as_bytes())?;
        Ok(())
    }

    /// Reads what the socket has, waiting at most its short read timeout.
    fn fill(&mut self) -> Result<()> {
        let mut chunk = [0_u8; 4096];
        match self.stream.read(&mut chunk) {
            Ok(0) => bail!("the controller closed the connection"),
            Ok(n) => {
                self.buffered
                    .extend_from_slice(chunk.get(..n).unwrap_or_default());
                Ok(())
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Sends one message as an unmasked text frame.
    pub(super) fn send(&mut self, message: &ServerMessage) -> Result<()> {
        let text = serde_json::to_string(message)?;
        let mut frame = vec![0x81_u8];
        match u16::try_from(text.len()) {
            Ok(length @ 0..=125) => frame.push(length as u8),
            Ok(length) => {
                frame.push(126);
                frame.extend_from_slice(&length.to_be_bytes());
            }
            Err(_) => {
                frame.push(127);
                frame.extend_from_slice(&(text.len() as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(text.as_bytes());
        self.stream.write_all(&frame)?;
        Ok(())
    }

    /// Sends one binary message, unmasked, as a host sends its paint and
    /// preview frames.
    pub(super) fn send_binary(&mut self, payload: &[u8]) -> Result<()> {
        let mut frame = vec![0x82_u8];
        match u16::try_from(payload.len()) {
            Ok(length @ 0..=125) => frame.push(length as u8),
            Ok(length) => {
                frame.push(126);
                frame.extend_from_slice(&length.to_be_bytes());
            }
            Err(_) => {
                frame.push(127);
                frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(payload);
        self.stream.write_all(&frame)?;
        Ok(())
    }

    /// The next whole client frame's text, if one is buffered.
    fn frame(&mut self) -> Result<Option<String>> {
        let Some(&[first, second]) = self.buffered.get(..2) else {
            return Ok(None);
        };
        if first & 0x0f == 0x8 {
            bail!("the controller closed the connection");
        }
        let (length, at) = match second & 0x7f {
            126 => match self.buffered.get(2..4) {
                Some(&[a, b]) => (usize::from(u16::from_be_bytes([a, b])), 4),
                _ => return Ok(None),
            },
            127 => match self.buffered.get(2..10) {
                Some(bytes) => {
                    let mut wide = [0_u8; 8];
                    wide.copy_from_slice(bytes);
                    (usize::try_from(u64::from_be_bytes(wide))?, 10)
                }
                None => return Ok(None),
            },
            short => (usize::from(short), 2),
        };
        let Some(&[a, b, c, d]) = self.buffered.get(at..at + 4) else {
            return Ok(None);
        };
        let mask = [a, b, c, d];
        let Some(payload) = self.buffered.get(at + 4..at + 4 + length) else {
            return Ok(None);
        };
        let text: Vec<u8> = payload
            .iter()
            .zip(mask.iter().cycle())
            .map(|(byte, key)| byte ^ key)
            .collect();
        self.buffered.drain(..at + 4 + length);
        Ok(Some(String::from_utf8(text)?))
    }

    /// The controller's next message, whatever it is.
    pub(super) fn next(&mut self) -> Result<ClientMessage> {
        let until = Instant::now() + WAIT;
        loop {
            if let Some(text) = self.frame()? {
                let message = strobe_remote::decode_client(&text)
                    .map_err(|code| anyhow::anyhow!("not a client message ({code:?}): {text}"))?;
                self.seen.push(message.clone());
                return Ok(message);
            }
            if Instant::now() >= until {
                bail!("the controller sent nothing within {WAIT:?}");
            }
            self.fill()?;
        }
    }

    /// Reads until a message `wanted` accepts, and returns it. Each ping
    /// on the way is answered, as a host answers it; every other message
    /// on the way is only recorded.
    pub(super) fn wait_for(
        &mut self,
        wanted: impl Fn(&ClientMessage) -> bool,
    ) -> Result<ClientMessage> {
        loop {
            let message = self.next()?;
            if wanted(&message) {
                return Ok(message);
            }
            if matches!(message, ClientMessage::Ping {}) {
                self.send(&ServerMessage::Pong {})?;
            }
        }
    }

    /// Everything the controller has sent on this connection so far.
    pub(super) fn seen(&self) -> &[ClientMessage] {
        &self.seen
    }

    /// Pairs a controller that sent a code: `paired` and `authenticated`,
    /// as the host sends them. Returns once the controller has asked for
    /// the lease and both feeds, in the order it sends them.
    pub(super) fn pair_by_code(&mut self) -> Result<()> {
        self.wait_for(|message| matches!(message, ClientMessage::PairDesktop { .. }))?;
        self.send(&ServerMessage::Paired {
            client_id: "c00000001".into(),
            token: "rig-token".into(),
        })?;
        self.send(&ServerMessage::Authenticated {
            client_id: "c00000001".into(),
        })?;
        self.opened()
    }

    /// Accepts a trusted controller's proof without checking it: the rig
    /// stands in for a host that holds the same file.
    pub(super) fn trust(&mut self) -> Result<()> {
        self.wait_for(|message| matches!(message, ClientMessage::TrustStart { .. }))?;
        self.send(&ServerMessage::TrustChallenge {
            nonce: "ab".repeat(32),
        })?;
        self.wait_for(|message| matches!(message, ClientMessage::TrustProof { .. }))?;
        self.send(&ServerMessage::Authenticated {
            client_id: "c00000002".into(),
        })?;
        self.opened()
    }

    /// Waits for the requests a controller sends once it is authenticated:
    /// the lease, the performance feed and the controls, in that order.
    fn opened(&mut self) -> Result<()> {
        self.wait_for(|message| matches!(message, ClientMessage::DesktopOpen {}))?;
        self.wait_for(|message| matches!(message, ClientMessage::PerfOpen {}))?;
        self.wait_for(|message| matches!(message, ClientMessage::DesktopControlsOpen {}))?;
        Ok(())
    }

    /// Sends a frame of the host's window under `revision`.
    pub(super) fn frame_at(&mut self, revision: u64, jpeg: &str) -> Result<()> {
        self.send(&ServerMessage::DesktopFrame {
            revision,
            size: [32, 32],
            jpeg: jpeg.to_string(),
        })
    }
}
