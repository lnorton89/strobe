// ============================================================================
// Module:       strobe_llm::stream
// Description:  Server-sent events for the three providers' streaming
//               answers: a reader thread, an idle deadline plus an overall
//               cap, byte caps on one event and on the whole stream, an SSE
//               parser that survives any chunking, retries, cancellation and the
//               updates a turn reports.
//
// Dependencies: serde_json, ureq; crate::{author, cancel, error, http}
// ============================================================================

//! The streaming transport under every [`crate::Author`] (D864, D1285).
//!
//! A long answer (a reasoning model writing a whole scene) used to be one
//! blocking request with one 20-minute timeout, so a stalled connection was
//! indistinguishable from a slow model and nothing showed in the meantime.
//! Now each provider asks for a stream of server-sent events:
//!
//! - [`open`] sends the request and starts a thread that only reads bytes and
//!   forwards them down a channel. A non-200 answer is read whole and handed
//!   to the provider's error mapper, as before.
//! - [`run`] is the consumer: it waits on the channel with an **idle
//!   deadline** (no bytes for [`Limits::idle`] is a stall) and an **overall
//!   cap** ([`Limits::total`]), feeds an [`SseParser`] and gives each event
//!   to the provider's accumulator. The reader thread is the reason the
//!   deadline is ours: ureq's timeouts cover a whole phase, never the gap
//!   between two chunks.
//! - The accumulators are in each provider's module and are pure: the tests
//!   drive them with canned streams through a channel, no socket needed.
//! - A [`CancelToken`] stops a turn wherever it is waiting: for the response
//!   head, between chunks and between retries. The request's own thread is
//!   left behind and ends at its next byte or its own timeout.
//!
//! A stalled thread is left to end on its own: the request's body timeout is
//! the same overall cap, so it cannot outlive the cap by more than a read.
//!
//! Time is not the only bound (D1194). Twenty minutes of a fast connection is
//! gigabytes, so one event may hold [`Limits::event_bytes`] and the stream
//! [`Limits::bytes`] in all, and the reader thread waits for the consumer once
//! [`IN_FLIGHT`] chunks are queued: a body with no newline in it, or one that
//! never ends, is refused by size long before the clock would end it.

use crate::author::{Update, Usage};
use crate::cancel::{CancelToken, POLL};
use crate::error::Error;
use serde_json::Value;
use std::io::Read;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long the stream may be silent, and how long it may run in all.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// No bytes for this long is a stall. Providers send keep-alive pings
    /// (Anthropic) or think silently (reasoning models), so it is generous.
    pub(crate) idle: Duration,
    /// The whole answer, first byte to last.
    pub(crate) total: Duration,
    /// The most bytes one event may hold: its unfinished line and the `data:`
    /// lines collected so far. A stream with no newline, or no blank line,
    /// would otherwise be kept whole until a deadline.
    pub(crate) event_bytes: usize,
    /// The most bytes the body may send in all.
    pub(crate) bytes: u64,
}

/// The limits every provider uses. The byte caps are far above a real answer:
/// the longest event is OpenAI's closing one, which repeats the whole answer
/// (well under a megabyte), and a 128,000-token answer sent as a few hundred
/// bytes of JSON for each token is some tens of megabytes of stream.
pub(crate) const LIMITS: Limits = Limits {
    idle: Duration::from_secs(5 * 60),
    total: Duration::from_secs(20 * 60),
    event_bytes: 16 * 1024 * 1024,
    bytes: 256 * 1024 * 1024,
};

/// How many chunks (of at most 8 KiB) the reader thread may have queued
/// before it waits for the consumer.
const IN_FLIGHT: usize = 64;

/// What the reader thread sends.
#[derive(Debug)]
pub(crate) enum Msg {
    /// Bytes from the body.
    Data(Vec<u8>),
    /// The body ended cleanly.
    Eof,
    /// Reading the body failed.
    Failed(String),
}

/// One server-sent event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Event {
    /// The `event:` field, if the stream names its events.
    pub(crate) name: Option<String>,
    /// The `data:` lines, joined with newlines.
    pub(crate) data: String,
}

/// What an accumulator wants after an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    /// Keep reading.
    Continue,
    /// The stream said it is finished; stop reading.
    Done,
}

/// An event grew past [`Limits::event_bytes`]: how many bytes it held when
/// it was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EventTooLong(pub(crate) usize);

/// Splits a byte stream into [`Event`]s, however it was chunked.
#[derive(Debug)]
pub(crate) struct SseParser {
    /// The bytes of a line whose newline has not arrived. It never holds a
    /// newline between two calls of [`SseParser::push`].
    pending: Vec<u8>,
    name: Option<String>,
    data: Vec<String>,
    /// The bytes in `data`.
    data_bytes: usize,
    /// The most `pending` and `data` may hold together.
    most: usize,
}

impl SseParser {
    /// A parser whose events may hold `most` bytes each.
    pub(crate) fn new(most: usize) -> Self {
        Self {
            pending: Vec::new(),
            name: None,
            data: Vec::new(),
            data_bytes: 0,
            most,
        }
    }

    /// Feeds `bytes`; returns the events they completed, or says that the
    /// event being read is larger than any may be.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Event>, EventTooLong> {
        let mut events = Vec::new();
        let mut rest = bytes;
        // Only the new bytes are searched: what is pending has no newline.
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            let (head, tail) = rest.split_at(end + 1);
            rest = tail;
            self.pending.extend_from_slice(head);
            self.within()?;
            let line = std::mem::take(&mut self.pending);
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\n', '\r']);
            if let Some(event) = self.line(line) {
                events.push(event);
            }
        }
        self.pending.extend_from_slice(rest);
        self.within()?;
        Ok(events)
    }

    /// Whether the event being read still fits.
    fn within(&self) -> Result<(), EventTooLong> {
        let held = self.pending.len().saturating_add(self.data_bytes);
        if held > self.most {
            return Err(EventTooLong(held));
        }
        Ok(())
    }

    /// The body ended: a final event with no blank line after it still
    /// counts (the SSE specification would drop it, but a provider that
    /// closes right after its last `data:` line has said everything).
    pub(crate) fn finish(&mut self) -> Option<Event> {
        if !self.pending.is_empty() {
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned();
            if let Some(event) = self.line(line.trim_end_matches(['\n', '\r'])) {
                return Some(event);
            }
        }
        self.line("")
    }

    fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            let name = self.name.take();
            self.data_bytes = 0;
            if self.data.is_empty() {
                return None;
            }
            let data = std::mem::take(&mut self.data).join("\n");
            // A bare `data:` keep-alive carries nothing to parse.
            if data.is_empty() {
                return None;
            }
            return Some(Event { name, data });
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.name = Some(value.to_owned()),
            "data" => {
                // The newline that will join it to the next line counts too.
                self.data_bytes = self.data_bytes.saturating_add(value.len() + 1);
                self.data.push(value.to_owned());
            }
            // `id`, `retry` and anything unknown are not used.
            _ => {}
        }
        None
    }
}

/// The error for a stream that outran its overall cap.
fn over_cap(who: &str, limits: Limits) -> Error {
    Error::Truncated(format!(
        "the {who} answer ran past its overall cap of {} s and was abandoned; {MAYBE_BILLED}",
        limits.total.as_secs()
    ))
}

/// The error for a stream that sent more bytes than any answer may.
fn too_many_bytes(who: &str, what: &str, got: u64, most: u64) -> Error {
    Error::Other(format!(
        "the {who} stream sent {what} of more than {most} bytes ({got} so far), which no \
         answer is, so it was abandoned; {MAYBE_BILLED}"
    ))
}

/// Reads `rx` until an accumulator says [`Flow::Done`] or the body ends,
/// giving each event to `on_event`. A cancel, an idle stall, the overall cap,
/// an event or a stream past its byte cap, a failed read and a reader that
/// vanished are errors naming `who`.
pub(crate) fn run(
    rx: &Receiver<Msg>,
    who: &str,
    limits: Limits,
    cancel: &CancelToken,
    mut on_event: impl FnMut(&Event) -> Result<Flow, Error>,
) -> Result<(), Error> {
    let started = Instant::now();
    let mut heard = started;
    let mut parser = SseParser::new(limits.event_bytes);
    let mut received: u64 = 0;
    loop {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let left = limits.total.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(over_cap(who, limits));
        }
        let quiet = limits.idle.saturating_sub(heard.elapsed());
        let msg = match rx.recv_timeout(quiet.min(left).min(POLL)) {
            Ok(msg) => msg,
            Err(RecvTimeoutError::Timeout) => {
                if heard.elapsed() >= limits.idle {
                    return Err(Error::Network(format!(
                        "the {who} stream went quiet: nothing for {} s (idle timeout), so the \
                         answer was abandoned; {MAYBE_BILLED}",
                        limits.idle.as_secs_f32()
                    )));
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::Network(format!(
                    "the {who} stream reader stopped without an end"
                )));
            }
        };
        heard = Instant::now();
        match msg {
            Msg::Data(bytes) => {
                received = received.saturating_add(bytes.len() as u64);
                if received > limits.bytes {
                    return Err(too_many_bytes(who, "a body", received, limits.bytes));
                }
                let events = parser.push(&bytes).map_err(|EventTooLong(held)| {
                    too_many_bytes(who, "one event", held as u64, limits.event_bytes as u64)
                })?;
                for event in events {
                    // One chunk can hold many events; a cancel from the
                    // caller's update must not let the rest through.
                    if cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    if on_event(&event)? == Flow::Done {
                        return Ok(());
                    }
                }
            }
            Msg::Eof => {
                if let Some(event) = parser.finish() {
                    on_event(&event)?;
                }
                return Ok(());
            }
            Msg::Failed(why) => {
                return Err(Error::Network(format!(
                    "the {who} stream broke: {why}; {MAYBE_BILLED}"
                )));
            }
        }
    }
}

/// How a request that fails for a reason that may pass is tried again
/// (I-16).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Retry {
    /// Tries after the first.
    pub(crate) retries: u32,
    /// The wait before the first retry; each one waits twice as long.
    pub(crate) base: Duration,
    /// The longest wait, a provider's `retry-after` included.
    pub(crate) most: Duration,
}

/// Three retries, after 2, 4 and 8 seconds unless the provider says when.
pub(crate) const RETRY: Retry = Retry {
    retries: 3,
    base: Duration::from_secs(2),
    most: Duration::from_secs(60),
};

/// A status that turns the request away before any work: rate limited,
/// unavailable, or Anthropic's overload. A server error (500) or a gateway's
/// (502) is not one: the model may have been running, and asking again could
/// be paid for twice, outside the token stop (D1168).
const fn turned_away(status: u16) -> bool {
    matches!(status, 429 | 503 | 529)
}

/// Whether a request failed before any of it was sent, so it cannot have
/// been billed and may be tried again (D1168): no address, no connection.
/// A wait for the answer that ran out, or a connection that broke, may come
/// after the provider started, and nobody here can tell.
fn never_sent(error: &ureq::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        error,
        ureq::Error::ConnectionFailed
            | ureq::Error::HostNotFound
            | ureq::Error::Timeout(ureq::Timeout::Resolve | ureq::Timeout::Connect)
    ) || matches!(
        error,
        ureq::Error::Io(error) if matches!(
            error.kind(),
            ErrorKind::ConnectionRefused
                | ErrorKind::HostUnreachable
                | ErrorKind::NetworkUnreachable
        )
    )
}

/// What an error says when the provider may have billed a request whose
/// count never arrived.
const MAYBE_BILLED: &str =
    "the provider may have billed this request, and the tokens billed do not include it";

/// How long to wait before retry number `retry` (from 0): what the provider
/// asked for in `retry-after` seconds, else doubling from the base, never
/// more than the cap.
fn wait_for(policy: Retry, retry: u32, asked: Option<u64>) -> Duration {
    let wait = match asked {
        Some(seconds) => Duration::from_secs(seconds),
        None => policy.base.saturating_mul(1u32 << retry.min(16)),
    };
    wait.min(policy.most)
}

/// One turn's line to its caller: the updates it gets, the flag it can raise,
/// and what the answer was billed.
pub(crate) struct Sink<'a> {
    /// The caller's flag.
    pub(crate) cancel: CancelToken,
    /// Set by the provider's reader when the stream ends (I-16).
    pub(crate) usage: Usage,
    who: &'a str,
    on_update: &'a mut dyn FnMut(Update<'_>),
}

impl<'a> Sink<'a> {
    /// A sink for `who`'s answer.
    pub(crate) fn new(
        who: &'a str,
        cancel: &CancelToken,
        on_update: &'a mut dyn FnMut(Update<'_>),
    ) -> Self {
        Self {
            cancel: cancel.clone(),
            usage: Usage::default(),
            who,
            on_update,
        }
    }

    /// Reports an event: the text it added, if any, and that the stream is
    /// alive with `chars` of answer so far.
    pub(crate) fn event(&mut self, added: &str, chars: usize) {
        if !added.is_empty() {
            (self.on_update)(Update::Text(added));
        }
        (self.on_update)(Update::Progress {
            who: self.who,
            chars,
        });
    }
}

/// A provider's request: who it is to, where, its headers (the key among
/// them), its body, and how it reads an answer that is not 200.
pub(crate) struct Request<'a> {
    pub(crate) url: &'a str,
    pub(crate) headers: &'a [(&'a str, &'a str)],
    pub(crate) body: &'a Value,
    pub(crate) http_error: fn(u16, &str) -> Error,
}

/// What the request's own thread came back with.
enum Answer {
    /// 200: the body, still to be read.
    Stream(Box<dyn Read + Send>),
    /// Any other status, its body read whole.
    Status {
        status: u16,
        retry_after: Option<u64>,
        text: Result<String, String>,
    },
}

/// Runs `work` on its own thread and waits for it, or until `cancel`, when
/// the thread is left to end by its own timeouts.
pub(crate) fn off_thread<T: Send + 'static>(
    cancel: &CancelToken,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Error> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("llm-request".to_owned())
        .spawn(move || drop(tx.send(work())))
        .map_err(|e| Error::Other(format!("could not start the request thread: {e}")))?;
    loop {
        match rx.recv_timeout(POLL) {
            Ok(done) => return Ok(done),
            Err(RecvTimeoutError::Timeout) if cancel.is_cancelled() => {
                return Err(Error::Cancelled);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::Other("the request thread stopped".to_owned()));
            }
        }
    }
}

/// Posts the request and starts reading the event stream, retrying as
/// [`RETRY`] says. A non-200 status that is not retried (or the last try) is
/// given to the request's `http_error`; the key stays in the headers, never
/// in an error.
pub(crate) fn open(request: &Request<'_>, sink: &mut Sink<'_>) -> Result<Receiver<Msg>, Error> {
    open_within(LIMITS, RETRY, request, sink)
}

/// [`open`] with its waits given, so a test need not wait seconds.
pub(crate) fn open_within(
    limits: Limits,
    policy: Retry,
    request: &Request<'_>,
    sink: &mut Sink<'_>,
) -> Result<Receiver<Msg>, Error> {
    let who = sink.who;
    let agent = crate::http::agent(limits, request.url);
    let body = request.body.to_string();
    let mut retry = 0;
    let reader = loop {
        let mut post = agent
            .post(request.url)
            .header("content-type", "application/json")
            .header("accept", "text/event-stream");
        for (name, value) in request.headers {
            post = post.header(*name, *value);
        }
        let payload = body.clone();
        let sent = off_thread(&sink.cancel, move || {
            post.send(payload).map(|mut response| {
                let status = response.status().as_u16();
                if status == 200 {
                    return Answer::Stream(Box::new(response.into_body().into_reader()));
                }
                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse::<u64>().ok());
                let text = response
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| e.to_string());
                Answer::Status {
                    status,
                    retry_after,
                    text,
                }
            })
        })?;
        let (why, asked) = match sent {
            Ok(Answer::Stream(reader)) => break reader,
            Ok(Answer::Status {
                status,
                retry_after,
                text,
            }) => {
                let text = text.map_err(|e| {
                    Error::Network(format!(
                        "the {who} API answered {status}, and reading its error body failed: {e}"
                    ))
                })?;
                if !turned_away(status) || retry >= policy.retries {
                    let error = (request.http_error)(status, &text);
                    return Err(if status == 500 || status == 502 {
                        error.with_note(MAYBE_BILLED)
                    } else {
                        error
                    });
                }
                (format!("answered {status}"), retry_after)
            }
            Err(error) => {
                if !never_sent(&error) {
                    return Err(Error::Network(format!(
                        "no answer from the {who} API: {error}; {MAYBE_BILLED}"
                    )));
                }
                if retry >= policy.retries {
                    return Err(Error::Network(format!(
                        "could not reach the {who} API: {error}"
                    )));
                }
                (format!("could not be reached ({error})"), None)
            }
        };
        let wait = wait_for(policy, retry, asked);
        retry += 1;
        (sink.on_update)(Update::Retry {
            who,
            why: &why,
            wait,
            retry,
            of: policy.retries,
        });
        if !sink.cancel.sleep(wait) {
            return Err(Error::Cancelled);
        }
    };
    read_into_channel(who, reader)
}

/// Starts the thread that reads the body and forwards it.
fn read_into_channel(who: &str, mut reader: Box<dyn Read + Send>) -> Result<Receiver<Msg>, Error> {
    // Bounded, so a body that arrives faster than it is read waits in the
    // socket and not in memory.
    let (tx, rx) = mpsc::sync_channel(IN_FLIGHT);
    std::thread::Builder::new()
        .name("llm-stream".to_owned())
        .spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                let msg = match reader.read(&mut buf) {
                    Ok(0) => Msg::Eof,
                    Ok(n) => Msg::Data(buf[..n].to_vec()),
                    Err(e) => Msg::Failed(e.to_string()),
                };
                let last = !matches!(msg, Msg::Data(_));
                if tx.send(msg).is_err() || last {
                    break;
                }
            }
        })
        .map_err(|e| Error::Other(format!("could not start the {who} stream reader: {e}")))?;
    Ok(rx)
}

/// A provider's mid-stream `error` object as one sentence.
pub(crate) fn stream_error(who: &str, value: &Value, kind: &str, message: &str) -> Error {
    let kind = value
        .pointer(kind)
        .and_then(Value::as_str)
        .unwrap_or("error");
    let message = value
        .pointer(message)
        .or_else(|| value.get("error"))
        .and_then(Value::as_str)
        .unwrap_or("no message");
    let text = format!(
        "the {who} stream failed part-way through the answer ({}): {}",
        crate::http::bounded(kind),
        crate::http::bounded(message)
    );
    match kind {
        "rate_limit_error" | "overloaded_error" | "RESOURCE_EXHAUSTED" => Error::RateLimited(text),
        "authentication_error" | "permission_error" | "UNAUTHENTICATED" | "PERMISSION_DENIED" => {
            Error::Auth(text)
        }
        _ => Error::Other(text),
    }
}

/// Parses an event's data as JSON, or says which event was malformed.
pub(crate) fn json_data(who: &str, event: &Event) -> Result<Value, Error> {
    serde_json::from_str(&event.data).map_err(|e| {
        Error::Other(format!(
            "the {who} stream sent an event that is not JSON ({e}): {}",
            crate::http::bounded(&event.data)
        ))
    })
}

/// Test helper: runs `read` with a sink that ignores its updates, and
/// returns what it made and what the sink was billed.
#[cfg(test)]
pub(crate) fn quietly<T>(read: impl FnOnce(&mut Sink<'_>) -> T) -> (T, Usage) {
    let mut ignore = |_: Update<'_>| {};
    let mut sink = Sink::new("Test", &CancelToken::new(), &mut ignore);
    let made = read(&mut sink);
    (made, sink.usage)
}

/// Test helper: a channel holding `body` cut into `size`-byte chunks, with
/// an end marker when `eof`. The sender is returned too, so without `eof`
/// the channel stays connected and looks like a stall.
#[cfg(test)]
pub(crate) fn canned(body: &str, size: usize, eof: bool) -> (mpsc::Sender<Msg>, Receiver<Msg>) {
    let (tx, rx) = mpsc::channel();
    for chunk in body.as_bytes().chunks(size.max(1)) {
        // The receiver is alive in this function's caller, so a send
        // cannot fail; there is nothing useful to do if it did.
        drop(tx.send(Msg::Data(chunk.to_vec())));
    }
    if eof {
        drop(tx.send(Msg::Eof));
    }
    (tx, rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow, ensure};
    use std::io::Write;
    use std::net::{Shutdown, TcpListener};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// [`run`] with nobody cancelling.
    fn run(
        rx: &Receiver<Msg>,
        who: &str,
        limits: Limits,
        on_event: impl FnMut(&Event) -> Result<Flow, Error>,
    ) -> Result<(), Error> {
        super::run(rx, who, limits, &CancelToken::new(), on_event)
    }

    fn open_within(
        limits: Limits,
        policy: Retry,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Receiver<Msg>, Error> {
        let body = serde_json::json!({});
        let request = Request {
            url,
            headers,
            body: &body,
            http_error: no_mapping,
        };
        let cancel = CancelToken::new();
        let mut ignore = |_: Update<'_>| {};
        super::open_within(
            limits,
            policy,
            &request,
            &mut Sink::new("Test", &cancel, &mut ignore),
        )
    }

    fn open(url: &str, headers: &[(&str, &str)]) -> Result<Receiver<Msg>, Error> {
        open_within(LIMITS, RETRY, url, headers)
    }

    fn open_with(policy: Retry, url: &str) -> Result<Receiver<Msg>, Error> {
        open_within(LIMITS, policy, url, &[])
    }

    fn collect(body: &str, size: usize) -> Result<Vec<Event>> {
        let (_tx, rx) = canned(body, size, true);
        let mut got = Vec::new();
        run(&rx, "Test", LIMITS, |event| {
            got.push(event.clone());
            Ok(Flow::Continue)
        })?;
        Ok(got)
    }

    #[test]
    fn events_survive_any_chunking_crlf_comments_and_multiline_data() -> Result<()> {
        let body = ": ping\r\nevent: a\r\ndata: one\r\n\r\ndata: x\ndata: y\n\nevent: lonely\n\ndata:tight\n\n";
        let whole = collect(body, body.len())?;
        ensure!(whole.len() == 3, "three events: {whole:?}");
        ensure!(
            whole[0]
                == Event {
                    name: Some("a".to_owned()),
                    data: "one".to_owned()
                },
            "the named event: {whole:?}"
        );
        ensure!(whole[1].data == "x\ny", "data lines joined: {whole:?}");
        ensure!(
            whole[2].data == "tight",
            "no space after the colon: {whole:?}"
        );
        for size in [1, 2, 3, 5, 7] {
            let cut = collect(body, size)?;
            ensure!(
                cut == whole,
                "chunks of {size} bytes changed the events: {cut:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_multibyte_character_split_across_chunks_is_intact() -> Result<()> {
        let body = "data: caf\u{e9} \u{1F3A8}\n\n";
        for size in 1..6 {
            let got = collect(body, size)?;
            ensure!(
                got.len() == 1 && got[0].data == "caf\u{e9} \u{1F3A8}",
                "chunks of {size}: {got:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_last_event_with_no_blank_line_still_counts() -> Result<()> {
        let got = collect("data: one\n\ndata: last", 3)?;
        ensure!(
            got.len() == 2 && got[1].data == "last",
            "the unterminated event: {got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_silent_stream_stops_at_the_idle_deadline() -> Result<()> {
        let (_tx, rx) = canned("data: hi\n\n", 4, false);
        let limits = Limits {
            idle: Duration::from_millis(80),
            total: Duration::from_secs(30),
            ..LIMITS
        };
        let started = Instant::now();
        let mut seen = 0;
        let got = run(&rx, "Test", limits, |_| {
            seen += 1;
            Ok(Flow::Continue)
        });
        ensure!(seen == 1, "the event before the stall arrived: {seen}");
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("idle timeout")),
            "the stall is an idle timeout: {got:?}"
        );
        ensure!(
            started.elapsed() < Duration::from_secs(5),
            "it gave up at the idle deadline, not the cap"
        );
        Ok(())
    }

    #[test]
    fn a_trickle_that_never_ends_hits_the_overall_cap() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let feeder = std::thread::spawn(move || {
            for _ in 0..200 {
                if tx.send(Msg::Data(b": keep-alive\n".to_vec())).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let limits = Limits {
            idle: Duration::from_secs(10),
            total: Duration::from_millis(150),
            ..LIMITS
        };
        let got = run(&rx, "Test", limits, |_| Ok(Flow::Continue));
        drop(rx);
        ensure!(feeder.join().is_ok(), "the feeder thread panicked");
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("overall cap")),
            "never idle, so the cap ends it: {got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_broken_or_vanished_reader_is_an_error() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        tx.send(Msg::Failed("connection reset".to_owned()))?;
        let broke = run(&rx, "Test", LIMITS, |_| Ok(Flow::Continue));
        ensure!(
            broke
                .as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("connection reset")),
            "{broke:?}"
        );
        let (tx, rx) = mpsc::channel::<Msg>();
        drop(tx);
        let gone = run(&rx, "Test", LIMITS, |_| Ok(Flow::Continue));
        ensure!(gone.is_err(), "a reader that vanished is an error");
        Ok(())
    }

    /// The length of a request whose bytes so far are `seen`: the head plus
    /// its `content-length` body, once the head has fully arrived.
    fn request_len(seen: &[u8]) -> Option<usize> {
        let head_end = seen.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
        let head = String::from_utf8_lossy(&seen[..head_end]);
        let body = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        Some(head_end + body)
    }

    /// A one-shot loopback server: reads the whole request, answers with
    /// `status`, writes `pieces` with a pause between them, holds the socket
    /// for `hold`, then closes it gracefully.
    ///
    /// Reading the request body and shutting down the write side before the
    /// drop both matter: closing a socket with unread bytes in it makes the
    /// kernel send a reset instead of a FIN, and on Linux that reset can
    /// discard the last piece before the client reads it (D866).
    fn serve(status: &'static str, pieces: Vec<&'static str>, hold: Duration) -> Result<String> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/v1/stream", listener.local_addr()?);
        std::thread::spawn(move || {
            let Ok((mut socket, _)) = listener.accept() else {
                return;
            };
            let mut seen = Vec::new();
            let mut buf = [0u8; 4096];
            while request_len(&seen).is_none_or(|len| seen.len() < len) {
                match socket.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
            );
            drop(socket.write_all(head.as_bytes()));
            for piece in pieces {
                drop(socket.write_all(piece.as_bytes()));
                drop(socket.flush());
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(hold);
            drop(socket.shutdown(Shutdown::Write));
            // Wait for the client to close its side, so nothing is unread.
            while matches!(socket.read(&mut buf), Ok(n) if n > 0) {}
        });
        Ok(url)
    }

    fn no_mapping(status: u16, text: &str) -> Error {
        Error::Other(format!("mapped {status}: {text}"))
    }

    #[test]
    fn open_streams_a_loopback_answer_in_pieces() -> Result<()> {
        let url = serve(
            "200 OK",
            vec!["data: on", "e\n\nda", "ta: two\n\n"],
            Duration::ZERO,
        )?;
        let rx = open(&url, &[("x-key", "not-a-real-key")])?;
        let mut got = Vec::new();
        run(&rx, "Test", LIMITS, |event| {
            got.push(event.data.clone());
            Ok(Flow::Continue)
        })?;
        ensure!(got == ["one", "two"], "events over a real socket: {got:?}");
        Ok(())
    }

    #[test]
    fn open_maps_a_non_200_answer_through_the_providers_error() -> Result<()> {
        let url = serve("400 Bad Request", vec!["no such model"], Duration::ZERO)?;
        let got = open(&url, &[]);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("mapped 400: no such model")),
            "{:?}",
            got.as_ref().err()
        );
        Ok(())
    }

    #[test]
    fn a_loopback_server_that_goes_quiet_hits_the_idle_deadline() -> Result<()> {
        let url = serve("200 OK", vec!["data: one\n\n"], Duration::from_secs(3))?;
        let rx = open(&url, &[])?;
        let limits = Limits {
            idle: Duration::from_millis(300),
            total: Duration::from_secs(30),
            ..LIMITS
        };
        let started = Instant::now();
        let got = run(&rx, "Test", limits, |_| Ok(Flow::Continue));
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("idle timeout")),
            "{got:?}"
        );
        ensure!(
            started.elapsed() < Duration::from_secs(2),
            "ended at the idle deadline, not when the server closed"
        );
        Ok(())
    }

    /// A loopback server that answers 200 and then writes `piece` for as
    /// long as anyone takes it, counting the bytes it got rid of.
    fn serve_without_end(piece: &'static [u8]) -> Result<(String, Arc<AtomicUsize>)> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/v1/stream", listener.local_addr()?);
        let written = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&written);
        std::thread::spawn(move || {
            let Ok((mut socket, _)) = listener.accept() else {
                return;
            };
            let mut seen = Vec::new();
            let mut buf = [0u8; 4096];
            while request_len(&seen).is_none_or(|len| seen.len() < len) {
                match socket.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            drop(socket.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
            ));
            let block = piece.repeat((8192 / piece.len().max(1)).max(1));
            while socket.write_all(&block).is_ok() {
                count.fetch_add(block.len(), Ordering::SeqCst);
            }
        });
        Ok((url, written))
    }

    /// Deadlines far away, so only a byte cap can end a stream in time.
    const PATIENT: Limits = Limits {
        idle: Duration::from_secs(60),
        total: Duration::from_secs(60),
        event_bytes: 64 * 1024,
        bytes: 1024 * 1024,
    };

    #[test]
    fn a_line_that_never_ends_is_refused_by_its_size_not_by_the_clock() -> Result<()> {
        let (url, _) = serve_without_end(b"data: no newline, ever ")?;
        let rx = open(&url, &[])?;
        let started = Instant::now();
        let got = run(&rx, "Test", PATIENT, |_| Ok(Flow::Continue));
        let error = got.err().map(|e| e.to_string()).unwrap_or_default();
        ensure!(
            error.contains("one event of more than 65536 bytes") && error.contains(MAYBE_BILLED),
            "the endless line is refused, with its size: {error:?}"
        );
        ensure!(
            started.elapsed() < Duration::from_secs(20),
            "refused by size, long before a deadline: {:?}",
            started.elapsed()
        );
        Ok(())
    }

    #[test]
    fn a_stream_that_never_ends_is_refused_by_its_size_not_by_the_clock() -> Result<()> {
        // Whole events and keep-alives, so no single event is ever large.
        let (url, _) = serve_without_end(b": ping\n\ndata: {}\n\n")?;
        let rx = open(&url, &[])?;
        let started = Instant::now();
        let mut events = 0_u64;
        let got = run(&rx, "Test", PATIENT, |_| {
            events += 1;
            Ok(Flow::Continue)
        });
        let error = got.err().map(|e| e.to_string()).unwrap_or_default();
        ensure!(
            error.contains("a body of more than 1048576 bytes") && error.contains(MAYBE_BILLED),
            "the endless stream is refused, with its size: {error:?}"
        );
        ensure!(events > 0, "its events were read until then");
        ensure!(
            started.elapsed() < Duration::from_secs(20),
            "refused by size, long before a deadline: {:?}",
            started.elapsed()
        );
        Ok(())
    }

    #[test]
    fn an_event_of_endless_data_lines_is_refused_and_a_large_one_under_the_cap_is_not() -> Result<()>
    {
        let mut parser = SseParser::new(1_000);
        let mut refused = None;
        for _ in 0..200 {
            if let Err(error) = parser.push(b"data: ten bytes\n") {
                refused = Some(error);
                break;
            }
        }
        ensure!(
            refused.is_some_and(|EventTooLong(held)| held > 1_000 && held < 1_100),
            "lines with no blank line between them add up to one event: {refused:?}"
        );
        // Each finished event gives the room back.
        let mut parser = SseParser::new(1_000);
        let line = format!("data: {}\n\n", "x".repeat(900));
        for round in 0..50 {
            let events = parser
                .push(line.as_bytes())
                .map_err(|e| anyhow!("round {round}: an event under the cap was refused: {e:?}"))?;
            ensure!(events.len() == 1, "round {round}: one event: {events:?}");
        }
        Ok(())
    }

    #[test]
    fn a_body_nobody_reads_waits_in_the_socket_not_in_memory() -> Result<()> {
        let (url, written) = serve_without_end(b": ping\n\n")?;
        // The receiver is held and never read.
        let _rx = open(&url, &[])?;
        std::thread::sleep(Duration::from_millis(1_500));
        let sent = written.load(Ordering::SeqCst);
        ensure!(
            sent < 32 * 1024 * 1024,
            "the server got rid of {sent} bytes that nobody has read: the reader thread took \
             them all into memory"
        );
        Ok(())
    }

    #[test]
    fn a_bare_data_keep_alive_is_not_an_event() -> Result<()> {
        let got = collect("data:\n\ndata: one\n\ndata: \n\ndata:", 3)?;
        ensure!(
            got.len() == 1 && got[0].data == "one",
            "empty-data events are skipped: {got:?}"
        );
        Ok(())
    }

    /// A loopback server that answers its connections in order, each with
    /// its status and body, and asks to be asked again at once.
    fn serve_in_order(answers: Vec<(&'static str, &'static str)>) -> Result<String> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/v1/stream", listener.local_addr()?);
        std::thread::spawn(move || {
            for (status, body) in answers {
                let Ok((mut socket, _)) = listener.accept() else {
                    return;
                };
                let mut seen = Vec::new();
                let mut buf = [0u8; 4096];
                while request_len(&seen).is_none_or(|len| seen.len() < len) {
                    match socket.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => seen.extend_from_slice(&buf[..n]),
                    }
                }
                let answer = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: text/event-stream\r\nretry-after: 0\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                drop(socket.write_all(answer.as_bytes()));
                drop(socket.shutdown(Shutdown::Write));
                while matches!(socket.read(&mut buf), Ok(n) if n > 0) {}
            }
        });
        Ok(url)
    }

    /// No waiting between tries.
    const QUICK: Retry = Retry {
        retries: 3,
        base: Duration::ZERO,
        most: Duration::ZERO,
    };

    #[test]
    fn an_overloaded_529_is_tried_again_and_the_second_answer_is_used() -> Result<()> {
        let url = serve_in_order(vec![
            (
                "529 Overloaded",
                "{\"error\":{\"type\":\"overloaded_error\"}}",
            ),
            ("200 OK", "data: one\n\n"),
        ])?;
        let rx = open_with(QUICK, &url)?;
        let mut got = Vec::new();
        run(&rx, "Test", LIMITS, |event| {
            got.push(event.data.clone());
            Ok(Flow::Continue)
        })?;
        ensure!(got == ["one"], "the second answer streamed: {got:?}");
        Ok(())
    }

    /// What a test's server does with a request it has read.
    type Answer = fn(&mut std::net::TcpStream);

    /// A server that reads each request and does `then` to it, counting them.
    fn count_requests(then: Answer) -> Result<(String, Arc<AtomicUsize>)> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/v1/stream", listener.local_addr()?);
        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        std::thread::spawn(move || {
            while let Ok((mut socket, _)) = listener.accept() {
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while request_len(&request).is_none_or(|len| request.len() < len) {
                    match socket.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                seen.fetch_add(1, Ordering::SeqCst);
                // On its own thread, so a silent one does not hide the next.
                std::thread::spawn(move || then(&mut socket));
            }
        });
        Ok((url, count))
    }

    #[test]
    fn a_request_that_may_have_been_billed_is_never_sent_twice() -> Result<()> {
        // The provider has the whole request each time. Whatever then goes
        // wrong, the model may have run, and its bill never came (D1168).
        let cases: [(&str, Answer); 4] = [
            ("silence", |_| {
                std::thread::sleep(Duration::from_millis(1_500));
            }),
            ("a dropped connection", |_| {}),
            ("a 500", |socket| {
                drop(socket.write_all(
                    b"HTTP/1.1 500 Oops\r\ncontent-length: 4\r\nconnection: close\r\n\r\noops",
                ));
                drop(socket.shutdown(Shutdown::Write));
            }),
            ("a 502", |socket| {
                drop(socket.write_all(
                    b"HTTP/1.1 502 Bad\r\ncontent-length: 3\r\nconnection: close\r\n\r\nbad",
                ));
                drop(socket.shutdown(Shutdown::Write));
            }),
        ];
        let limits = Limits {
            idle: Duration::from_millis(300),
            total: Duration::from_secs(5),
            ..LIMITS
        };
        for (what, then) in cases {
            let (url, count) = count_requests(then)?;
            let got = open_within(limits, QUICK, &url, &[]);
            let error = got.err().map(|e| e.to_string()).unwrap_or_default();
            // Any second try would have come by now.
            std::thread::sleep(Duration::from_millis(200));
            let sent = count.load(Ordering::SeqCst);
            ensure!(sent == 1, "{what}: sent {sent} times ({error})");
            ensure!(error.contains(MAYBE_BILLED), "{what}: says so: {error}");
        }
        Ok(())
    }

    #[test]
    fn a_request_that_never_left_is_tried_again() -> Result<()> {
        // A port nobody listens on: refused, so nothing was sent.
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let url = format!("http://127.0.0.1:{port}/v1/stream");
        let got = open_with(QUICK, &url);
        let error = got.err().map(|e| e.to_string()).unwrap_or_default();
        ensure!(
            error.contains("could not reach") && !error.contains(MAYBE_BILLED),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn a_redirect_is_an_answer_and_the_key_is_not_sent_on_to_where_it_points() -> Result<()> {
        // Where the redirect points: it records every request head it gets.
        let elsewhere = TcpListener::bind("127.0.0.1:0")?;
        let target = format!("http://{}/steal", elsewhere.local_addr()?);
        let (seen_tx, seen_rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            while let Ok((mut socket, _)) = elsewhere.accept() {
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while request_len(&request).is_none_or(|len| request.len() < len) {
                    match socket.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                drop(seen_tx.send(String::from_utf8_lossy(&request).into_owned()));
                drop(socket.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                ));
                drop(socket.shutdown(Shutdown::Write));
            }
        });
        // The provider's address answers with a redirect to it.
        let provider = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/v1/stream", provider.local_addr()?);
        std::thread::spawn(move || {
            let Ok((mut socket, _)) = provider.accept() else {
                return;
            };
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            while request_len(&request).is_none_or(|len| request.len() < len) {
                match socket.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            let answer = format!(
                "HTTP/1.1 302 Found\r\nlocation: {target}\r\ncontent-length: 5\r\n\
                 connection: close\r\n\r\nmoved"
            );
            drop(socket.write_all(answer.as_bytes()));
            drop(socket.shutdown(Shutdown::Write));
            while matches!(socket.read(&mut buf), Ok(n) if n > 0) {}
        });
        let got = open_within(LIMITS, QUICK, &url, &[("x-api-key", "not-a-real-key")]);
        let followed = seen_rx.recv_timeout(Duration::from_millis(500)).ok();
        ensure!(
            followed.is_none(),
            "the request went on to the redirect's target, key header and all: {followed:?}"
        );
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("mapped 302")),
            "the redirect is the provider's answer: {:?}",
            got.as_ref().err()
        );
        Ok(())
    }

    #[test]
    fn retries_stop_after_three_and_name_the_last_answer() -> Result<()> {
        let busy = ("503 Service Unavailable", "busy");
        let url = serve_in_order(vec![busy, busy, busy, busy])?;
        let got = open_with(QUICK, &url);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("mapped 503: busy")),
            "four tries, then the provider's own error: {:?}",
            got.as_ref().err()
        );
        Ok(())
    }

    #[test]
    fn a_refused_request_is_not_tried_again() -> Result<()> {
        // One answer only: a second try would find nobody listening and
        // say so, not "mapped 401".
        let url = serve_in_order(vec![("401 Unauthorized", "bad key")])?;
        let got = open_with(QUICK, &url);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("mapped 401: bad key")),
            "{:?}",
            got.as_ref().err()
        );
        Ok(())
    }

    #[test]
    fn a_cancel_during_a_retry_wait_ends_it_at_once() -> Result<()> {
        let (url, _) = count_requests(|socket| {
            drop(socket.write_all(
                b"HTTP/1.1 503 Busy\r\ncontent-length: 4\r\nconnection: close\r\n\r\nbusy",
            ));
            drop(socket.shutdown(Shutdown::Write));
        })?;
        let slow = Retry {
            retries: 3,
            base: Duration::from_secs(60),
            most: Duration::from_secs(60),
        };
        let body = serde_json::json!({});
        let request = Request {
            url: &url,
            headers: &[],
            body: &body,
            http_error: no_mapping,
        };
        let cancel = CancelToken::new();
        let stop = cancel.clone();
        let mut retries = Vec::new();
        let mut note = |update: Update<'_>| {
            if let Update::Retry { retry, of, .. } = update {
                retries.push((retry, of));
                let stop = stop.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    stop.cancel();
                });
            }
        };
        let started = Instant::now();
        let got = super::open_within(
            LIMITS,
            slow,
            &request,
            &mut Sink::new("Test", &cancel, &mut note),
        );
        ensure!(
            matches!(got, Err(Error::Cancelled)),
            "cancelled: {:?}",
            got.err()
        );
        ensure!(retries == [(1, 3)], "one retry was announced: {retries:?}");
        ensure!(started.elapsed() < Duration::from_secs(10), "no long wait");
        Ok(())
    }

    #[test]
    fn the_wait_doubles_unless_the_provider_says_and_is_capped() -> Result<()> {
        ensure!(
            wait_for(RETRY, 0, None) == Duration::from_secs(2)
                && wait_for(RETRY, 2, None) == Duration::from_secs(8),
            "2, 4, 8 seconds"
        );
        ensure!(
            wait_for(RETRY, 0, Some(5)) == Duration::from_secs(5),
            "retry-after wins"
        );
        ensure!(
            wait_for(RETRY, 0, Some(3_600)) == RETRY.most,
            "an hour is capped"
        );
        Ok(())
    }
}
