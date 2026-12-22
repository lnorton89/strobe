// ============================================================================
// Module:       strobe_projector::server
// Description:  The web page and JSON API: password check, the routes
//               (units, status, power), the password form and the
//               password-to-cookie exchange, and the listener that serves
//               them on one address.
//
// Dependencies: serde_json, log; std::net, std::thread;
//               crate::{audit, config, unit, wire}; self::http
// ============================================================================

//! The page a phone opens to switch the projectors (D502, D516).
//!
//! Every route but `/favicon.ico` and the installable app's files (its
//! manifest, service worker and icons, D517) needs the password from
//! `api.password`: as `Authorization: Bearer <password>`, or as the
//! `pj_session` cookie a browser gets from `/login`. The password form
//! sends it to `/login` in that header, never in the address, and the
//! answer sets the cookie (`HttpOnly`, `SameSite=Strict`). The cookie holds
//! not the password but [`session`], made from it, so changing the password
//! signs every browser out. Both are compared in constant time. A request
//! without either gets the password form (a page) or
//! `{"error": "unauthorized"}` (the API), and a line in the audit log.
//!
//! | Method | Path | |
//! |---|---|---|
//! | GET | `/login` | the bearer password for the cookie: 204, or 401 |
//! | GET | `/` | the page |
//! | GET | `/api/units` | the configured projectors |
//! | GET | `/api/status`, `/api/status/{all\|key}` | status |
//! | POST | `/api/power/{all\|key}/{on\|off}` | 200, or 502 if any unit failed |
//!
//! The browser asks for `/favicon.ico` before anyone has logged in; it is
//! answered with 204 and no audit line (on the venue PC it was the only
//! noise in the Python tool's log).
//!
//! The listener accepts on its own thread and answers each connection on
//! another, at most [`MAX_CONNECTIONS`] at once: a power command can hold
//! its connection for the 90 s retry budget.

pub mod auth;
pub mod http;

use crate::audit::Audit;
use crate::config::{self, Config};
use crate::unit::{self, Timing, Unit};
pub use auth::session;
use http::{Head, HeadError, Reply};
use serde_json::{Map, Value, json};
use std::io;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use strobe_net::TimedStream;

/// The cookie a signed-in browser keeps (D516): [`session`], not the
/// password.
pub const COOKIE: &str = "pj_session";

/// Connections answered at once; more are closed unanswered.
pub const MAX_CONNECTIONS: usize = 32;

/// How long a client has to send its request head.
const HEAD_DEADLINE: Duration = Duration::from_secs(10);

/// The page.
const PAGE: &str = include_str!("ui.html");

/// The form a browser without the cookie gets. It sends the password to
/// `/login` in a header, so it never lands in the address bar or the
/// history, then loads the page.
const LOGIN: &str = include_str!("login.html");

/// The web app manifest both pages link to.
const MANIFEST: &str = include_str!("manifest.webmanifest");

/// The service worker: network first, never `/api`, the page kept for
/// a launch with this service unreachable.
const WORKER: &str = include_str!("sw.js");

/// The installable app's files (D517), with their `Content-Type`. They
/// carry nothing secret and a browser fetches the manifest without
/// cookies, so they need no password, like `/favicon.ico`. The icons are
/// the brand's own renders (`cargo xtask brand`).
fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/manifest.webmanifest" => ("application/manifest+json", MANIFEST.as_bytes()),
        "/sw.js" => ("text/javascript; charset=utf-8", WORKER.as_bytes()),
        "/icon.svg" => (
            "image/svg+xml",
            include_bytes!("../../../../assets/brand/icon.svg"),
        ),
        "/icon-192.png" => (
            "image/png",
            include_bytes!("../../../../assets/brand/icon-192.png"),
        ),
        "/icon-512.png" => (
            "image/png",
            include_bytes!("../../../../assets/brand/icon-512.png"),
        ),
        "/icon-maskable-512.png" => (
            "image/png",
            include_bytes!("../../../../assets/brand/icon-maskable-512.png"),
        ),
        _ => return None,
    })
}

/// What every connection needs: the configuration (which Strobe's
/// Settings may change while the server runs), the audit log, and the
/// power sequence's timings.
#[derive(Debug)]
pub struct Shared {
    /// The configuration, read afresh by each request.
    pub config: Arc<RwLock<Config>>,
    /// The command log.
    pub audit: Audit,
    /// The power sequence's timings.
    pub timing: Timing,
    /// The page was switched off ([`Self::close`]).
    pub closed: Arc<AtomicBool>,
}

impl Shared {
    /// Switches the page off for good: from now every request is refused,
    /// and a power command still waiting out a cool-down is not sent. The
    /// listener closes when its supervisor gets to it, which can be many
    /// seconds later if it is in the middle of an address lookup; what the
    /// operator was told is "Off", so nothing is taken from this moment
    /// (D1199).
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    /// Whether [`Self::close`] was called.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// A copy of the configuration as it is now.
    pub fn config(&self) -> Config {
        self.config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The units `target` names, with this server's timings.
    fn units(&self, config: &Config, target: &str) -> Result<Vec<Unit>, config::ConfigError> {
        Ok(unit::units_for(config, target)?
            .into_iter()
            .map(|unit| {
                unit.with_timing(self.timing)
                    .with_cancel(Arc::clone(&self.closed))
            })
            .collect())
    }
}

/// Whether `a` and `b` are equal, taking as long whichever byte differs.
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The password the request presents in `Authorization: Bearer`.
fn bearer(head: &Head) -> Option<String> {
    head.header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(|given| given.trim().to_string())
}

/// What the request presents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Credential {
    /// The configured password, or a live cookie made from it.
    Valid,
    /// A password that is wrong.
    Wrong,
    /// Neither, or only a cookie whose session is over.
    Missing,
}

/// Judges the password or cookie `head` carries.
fn credential(head: &Head, password: &str) -> Credential {
    if password.is_empty() {
        return Credential::Missing;
    }
    let given = bearer(head);
    let cookie = head.cookie(COOKIE);
    if given.is_none() && cookie.is_none() {
        return Credential::Missing;
    }
    let bearer_ok = given
        .as_ref()
        .is_some_and(|given| !given.is_empty() && same(given.as_bytes(), password.as_bytes()));
    let cookie_ok = cookie
        .as_ref()
        .is_some_and(|given| auth::session_valid(given, password, auth::unix_now()));
    if bearer_ok || cookie_ok {
        Credential::Valid
    } else if given.is_some() {
        Credential::Wrong
    } else {
        // A cookie that does not verify is a session that is over (it ran
        // out, or Strobe was started again and signs with another secret),
        // not a guess at the password: nobody can make one without the
        // secret. Counted as guesses, the page a phone had open spent the
        // phone's tries before its owner typed anything (D1193).
        Credential::Missing
    }
}

/// The reply that turns a request away, or `None` to let it through: 429
/// while the address is locked out (even for the right password), the
/// form or 401 for no or a wrong password, and a miss counted against the
/// address for a wrong one (L-24).
fn gate(shared: &Shared, head: &Head, peer: IpAddr, password: &str, page: bool) -> Option<Reply> {
    let now = Instant::now();
    if let Some(left) = auth::lockout().locked(peer, now) {
        note_denied(shared, peer, head, "DENIED locked out");
        return Some(
            Reply::json(429, &json!({"error": "too many wrong passwords; wait"}))
                .with_header(format!("Retry-After: {}", left.as_secs() + 1)),
        );
    }
    match credential(head, password) {
        Credential::Valid => None,
        Credential::Missing => Some(reject(shared, peer, head, page)),
        Credential::Wrong => {
            if auth::lockout().miss(peer, now) {
                log::warn!("projector page: {peer} locked out after wrong passwords");
            }
            Some(reject(shared, peer, head, page))
        }
    }
}

/// The unit key and action in `/api/power/{key}/{on|off}`.
fn power_route(path: &str) -> Option<(&str, bool)> {
    let rest = path.strip_prefix("/api/power/")?;
    let (target, action) = rest.split_once('/')?;
    let on = match action {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    config::valid_key(target).then_some((target, on))
}

/// The target in `/api/status` or `/api/status/{key}`.
fn status_route(path: &str) -> Option<&str> {
    if path == "/api/status" {
        return Some("all");
    }
    let target = path.strip_prefix("/api/status/")?;
    config::valid_key(target).then_some(target)
}

/// The reply to `head` from `peer`. Power and status block while the
/// projectors answer.
pub fn handle(head: &Head, peer: IpAddr, shared: &Shared) -> Reply {
    if shared.is_closed() {
        return Reply::json(503, &json!({"error": "the projector page is switched off"}));
    }
    let source = peer.to_string();
    let path = head.path();
    let config = shared.config();
    match head.method.as_str() {
        "GET" => {
            if path == "/favicon.ico" {
                return Reply::empty(204);
            }
            if let Some((content_type, body)) = asset(path) {
                return Reply::bytes(200, content_type, body);
            }
            let page = !path.starts_with("/api") && path != "/login";
            if let Some(reply) = gate(shared, head, peer, &config.api.password, page) {
                return reply;
            }
            if path == "/login" {
                // Hex, so nothing in it could break the header.
                return Reply::empty(204).with_header(format!(
                    "Set-Cookie: {COOKIE}={}; HttpOnly; SameSite=Strict; Path=/; \
                     Max-Age={}",
                    session(&config.api.password),
                    auth::LIFETIME.as_secs()
                ));
            }
            if path == "/" {
                return Reply::html(200, PAGE);
            }
            if path == "/api/units" {
                let units: Map<String, Value> = config
                    .projectors
                    .iter()
                    .map(|(key, projector)| {
                        (
                            key.clone(),
                            json!({"name": projector.name, "ip": projector.ip}),
                        )
                    })
                    .collect();
                return Reply::json(200, &Value::Object(units));
            }
            match status_route(path) {
                Some(target) => status(shared, &config, &source, target),
                None => Reply::json(404, &json!({"error": "not found"})),
            }
        }
        "POST" => {
            if let Some(reply) = gate(shared, head, peer, &config.api.password, false) {
                return reply;
            }
            match power_route(path) {
                Some((target, on)) => power(shared, &config, &source, target, on),
                None => Reply::json(404, &json!({"error": "not found"})),
            }
        }
        _ => Reply::json(405, &json!({"error": "method not allowed"})),
    }
}

/// Writes a denied request down, at most one line per source per ten
/// seconds and a few per ten seconds overall, in the denial log and not the
/// command log, with the path cut short (L-24).
fn note_denied(shared: &Shared, peer: IpAddr, head: &Head, result: &str) {
    /// The longest path written.
    const PATH_CHARS: usize = 80;
    if !auth::denied_log().allow(peer, Instant::now()) {
        return;
    }
    let path: String = head.path().chars().take(PATH_CHARS).collect();
    let method: String = head.method.chars().take(8).collect();
    shared
        .audit
        .record_denied(&peer.to_string(), &format!("{method} {path}"), result);
}

/// The password form or the API's 401, and a denial line.
fn reject(shared: &Shared, peer: IpAddr, head: &Head, page: bool) -> Reply {
    note_denied(shared, peer, head, "DENIED no/wrong password");
    if page {
        Reply::html(401, LOGIN).with_header("WWW-Authenticate: Bearer".to_string())
    } else {
        Reply::json(401, &json!({"error": "unauthorized"}))
    }
}

fn status(shared: &Shared, config: &Config, source: &str, target: &str) -> Reply {
    let units = match shared.units(config, target) {
        Ok(units) => units,
        Err(error) => return Reply::json(404, &json!({"error": error.to_string()})),
    };
    let results = unit::run_on(units, |unit| Ok(unit.status()));
    let mut out = Map::new();
    let mut all_ok = true;
    for (unit, result) in results {
        let value = match result {
            Ok(status) => {
                all_ok &= status.ok;
                serde_json::to_value(status).unwrap_or(Value::Null)
            }
            Err(error) => {
                all_ok = false;
                json!({"ok": false, "error": error.to_string()})
            }
        };
        out.insert(unit.key().to_string(), value);
    }
    shared.audit.record(
        source,
        target,
        "status",
        if all_ok { "OK" } else { "PARTIAL" },
    );
    Reply::json(200, &Value::Object(out))
}

fn power(shared: &Shared, config: &Config, source: &str, target: &str, on: bool) -> Reply {
    let units = match shared.units(config, target) {
        Ok(units) => units,
        Err(error) => return Reply::json(404, &json!({"error": error.to_string()})),
    };
    let action = if on { "on" } else { "off" };
    let results = unit::run_on(units, |unit| unit.set_power(on, false));
    let mut out = Map::new();
    let mut all_ok = true;
    for (unit, result) in results {
        let value = match result {
            Ok(result) => {
                let mut value = serde_json::to_value(&result).unwrap_or(Value::Null);
                shared
                    .audit
                    .record(source, unit.key(), action, &format!("OK {value}"));
                if let Value::Object(fields) = &mut value {
                    fields.insert("ok".to_string(), Value::Bool(true));
                }
                value
            }
            Err(error) => {
                all_ok = false;
                shared
                    .audit
                    .record(source, unit.key(), action, &format!("FAIL {error}"));
                json!({"ok": false, "error": error.to_string()})
            }
        };
        out.insert(unit.key().to_string(), value);
    }
    Reply::json(if all_ok { 200 } else { 502 }, &Value::Object(out))
}

/// Holds one slot of [`MAX_CONNECTIONS`] while a connection is answered.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Answers one connection.
fn serve_connection(stream: TcpStream, peer: SocketAddr, shared: &Shared) {
    // An accepted socket can inherit the listener's non-blocking mode on
    // Windows; a failure here only makes the reads below fail fast.
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let mut stream = TimedStream::from(stream);
    if stream
            .set_wait(Some(Duration::from_secs(1)))
            .is_err()
        // A client that stops reading must not hold one of the
        // `MAX_CONNECTIONS` slots for ever.
        || stream.set_write_timeout(Some(HEAD_DEADLINE)).is_err()
    {
        return;
    }
    let reply = match http::read_head(&mut stream, Instant::now() + HEAD_DEADLINE) {
        Ok(head) => {
            let reply = handle(&head, peer.ip(), shared);
            log::info!(
                "{} \"{} {}\" {}",
                peer.ip(),
                head.method,
                head.path(),
                reply.status
            );
            reply
        }
        Err(HeadError::Closed | HeadError::Io(_)) => return,
        Err(HeadError::TooSlow) => return,
        Err(HeadError::TooLarge) => Reply::json(431, &json!({"error": "request too large"})),
        Err(HeadError::Malformed(why)) => Reply::json(400, &json!({"error": why})),
    };
    if let Err(error) = http::respond(&mut stream, &reply) {
        log::info!("{}: reply not sent: {error}", peer.ip());
    }
}

/// A running listener. Dropping it (or [`Server::stop`]) stops accepting;
/// a request already being answered finishes.
#[derive(Debug)]
pub struct Server {
    local: SocketAddr,
    stop: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl Server {
    /// Binds `address` and starts answering.
    pub fn start(address: SocketAddr, shared: Arc<Shared>) -> io::Result<Self> {
        /// How often the accept loop checks for a stop.
        const TICK: Duration = Duration::from_millis(50);
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        let local = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let active = Arc::new(AtomicUsize::new(0));
        let accepting = thread::Builder::new()
            .name("projector-http".into())
            .spawn(move || {
                while !stopping.load(Ordering::Acquire) {
                    let (stream, peer) = match listener.accept() {
                        Ok(accepted) => accepted,
                        Err(error) => {
                            if error.kind() != io::ErrorKind::WouldBlock {
                                log::warn!("projector page: accept failed: {error}");
                            }
                            thread::sleep(TICK);
                            continue;
                        }
                    };
                    if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                        active.fetch_sub(1, Ordering::AcqRel);
                        log::warn!("projector page: busy, closing {peer}");
                        continue;
                    }
                    let slot = Slot(Arc::clone(&active));
                    let shared = Arc::clone(&shared);
                    let spawned = thread::Builder::new()
                        .name("projector-request".into())
                        .spawn(move || {
                            let _slot = slot;
                            serve_connection(stream, peer, &shared);
                        });
                    if let Err(error) = spawned {
                        log::warn!("projector page: no thread for {peer}: {error}");
                    }
                }
            })?;
        Ok(Self {
            local,
            stop,
            accepting: Some(accepting),
        })
    }

    /// The address it listens on.
    pub const fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Stops accepting and waits for the accept loop to end.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(accepting) = self.accepting.take() {
            // The loop only ends by seeing the flag; a join error would
            // mean it panicked, and the release build aborts first.
            accepting.join().ok();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use std::net::Ipv4Addr;

    /// The page's password in these tests.
    const PASSWORD: &str = "stage-left";

    fn shared() -> Shared {
        let mut config = Config::default();
        config.api.password = PASSWORD.into();
        config
            .projectors
            .insert("sony".into(), config::Projector::new("Sony", "192.0.2.1"));
        Shared {
            config: Arc::new(RwLock::new(config)),
            audit: Audit::none(),
            timing: Timing::default(),
            closed: Arc::default(),
        }
    }

    /// Each call comes from an address of its own, so the tests that send
    /// wrong passwords do not lock each other out.
    fn request(text: &str) -> Result<Reply> {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let n = u32::try_from(NEXT.fetch_add(1, Ordering::Relaxed))?;
        let [_, a, b, c] = n.to_be_bytes();
        request_from(
            IpAddr::V4(Ipv4Addr::new(10 + (a & 0x7f), a, b, c)),
            text,
            &shared(),
        )
    }

    fn request_from(peer: IpAddr, text: &str, shared: &Shared) -> Result<Reply> {
        let head = http::read_head(
            &mut format!("{text}\r\n\r\n").as_bytes(),
            Instant::now() + Duration::from_secs(5),
        )
        .map_err(|error| anyhow!("{error:?}"))?;
        Ok(handle(&head, peer, shared))
    }

    #[test]
    fn an_old_six_character_password_still_signs_in() -> Result<()> {
        let mut shared = shared();
        shared
            .config
            .write()
            .map_err(|_| anyhow!("lock"))?
            .api
            .password = "abc123".into();
        shared.audit = Audit::none();
        let peer = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 90));
        let reply = request_from(
            peer,
            "GET /api/units HTTP/1.1\r\nAuthorization: Bearer abc123",
            &shared,
        )?;
        assert_eq!(reply.status, 200, "a stored 6-character password works");
        assert!(
            shared.config().api_warning().is_some(),
            "and the config warns about it"
        );
        Ok(())
    }

    #[test]
    fn a_session_that_is_over_is_not_a_wrong_password() -> Result<()> {
        // The page left open on a phone while Strobe was started again asks
        // every 30 s with the cookie it has.
        let peer = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 79));
        let shared = shared();
        for _ in 0..6 {
            let reply = request_from(
                peer,
                "GET /api/units HTTP/1.1\r\nCookie: pj_session=1.00",
                &shared,
            )?;
            assert_eq!(reply.status, 401, "it has to sign in again");
        }
        let right = request_from(
            peer,
            &format!("GET /api/units HTTP/1.1\r\nAuthorization: Bearer {PASSWORD}"),
            &shared,
        )?;
        assert_eq!(
            right.status, 200,
            "and can: the old cookie did not use up its tries"
        );
        Ok(())
    }

    #[test]
    fn the_page_promises_the_wait_the_power_sequence_keeps() {
        let seconds = Timing::default().transition_limit().as_secs();
        let promise = format!("up to {} minutes", seconds / 60);
        assert_eq!(seconds % 60, 0, "whole minutes: {seconds} s");
        assert_eq!(
            PAGE.matches("is waited out, up to").count(),
            PAGE.matches(&format!("is waited out, {promise}")).count(),
            "every wait the page names is {promise}"
        );
        assert!(PAGE.contains(&promise), "and it names one");
    }

    #[test]
    fn a_page_that_was_switched_off_takes_nothing_more() -> Result<()> {
        let peer = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 80));
        let shared = shared();
        let power = format!("POST /api/power/sony/on HTTP/1.1\r\nAuthorization: Bearer {PASSWORD}");
        let units = format!("GET /api/units HTTP/1.1\r\nAuthorization: Bearer {PASSWORD}");
        assert_eq!(request_from(peer, &units, &shared)?.status, 200, "open");
        shared.close();
        for text in [&power, &units, &"GET / HTTP/1.1".to_string()] {
            assert_eq!(
                request_from(peer, text, &shared)?.status,
                503,
                "refused, with the right password too: {text}"
            );
        }
        Ok(())
    }

    #[test]
    fn ten_wrong_tries_lock_an_address_out_even_for_the_right_password() -> Result<()> {
        let peer = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 77));
        let shared = shared();
        let mut statuses = Vec::new();
        for n in 0..10 {
            let reply = request_from(
                peer,
                &format!("GET /api/units HTTP/1.1\r\nAuthorization: Bearer wrong-{n}"),
                &shared,
            )?;
            statuses.push(reply.status);
        }
        assert_eq!(
            statuses[..5],
            [401; 5],
            "the first five are plain misses: {statuses:?}"
        );
        assert_eq!(statuses[5..], [429; 5], "then locked: {statuses:?}");
        let right = request_from(
            peer,
            &format!("GET /api/units HTTP/1.1\r\nAuthorization: Bearer {PASSWORD}"),
            &shared,
        )?;
        assert_eq!(right.status, 429, "the right password is refused too");
        assert!(
            right
                .headers
                .iter()
                .any(|line| line.starts_with("Retry-After:")),
            "{:?}",
            right.headers
        );
        let elsewhere = request_from(
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 78)),
            &format!("GET /api/units HTTP/1.1\r\nAuthorization: Bearer {PASSWORD}"),
            &shared,
        )?;
        assert_eq!(elsewhere.status, 200, "another address is not affected");
        Ok(())
    }

    #[test]
    fn a_flood_of_denied_requests_leaves_the_command_record_alone() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-projector-flood-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut shared = shared();
        shared.audit = Audit::new(&dir);
        shared.audit.record("10.9.9.9", "sony", "off", "OK");
        let long = "a".repeat(8000);
        for n in 0..5_000_u32 {
            let [_, a, b, c] = n.to_be_bytes();
            request_from(
                IpAddr::V4(Ipv4Addr::new(198, a, b, c)),
                &format!("GET /{long} HTTP/1.1"),
                &shared,
            )?;
        }
        let commands = std::fs::read_to_string(dir.join("commands.log"))?;
        assert!(
            commands.contains("action=off"),
            "the earlier line survives: {commands}"
        );
        assert_eq!(commands.lines().count(), 1, "nothing else in it");
        let denied = std::fs::read_to_string(dir.join("denied.log"))?;
        assert!(
            denied.lines().count() <= usize::try_from(auth::DENIED_BUDGET)?,
            "{} denied lines",
            denied.lines().count()
        );
        assert!(
            denied.lines().all(|line| line.len() < 300),
            "the path is cut short"
        );
        assert!(!dir.join("commands.log.1").exists(), "no rotation");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn no_password_gets_the_form_or_401() -> Result<()> {
        let page = request("GET / HTTP/1.1")?;
        assert_eq!(page.status, 401, "page");
        assert_eq!(page.content_type, "text/html; charset=utf-8", "form");
        assert!(
            String::from_utf8_lossy(&page.body).contains("type=\"password\""),
            "a password field"
        );
        let api = request("GET /api/units HTTP/1.1")?;
        assert_eq!(api.status, 401, "api");
        assert_eq!(api.content_type, "application/json", "json");
        let wrong = request("GET /api/units HTTP/1.1\r\nAuthorization: Bearer nope")?;
        assert_eq!(wrong.status, 401, "wrong password");
        let login = request("GET /login HTTP/1.1\r\nAuthorization: Bearer nope")?;
        assert_eq!(
            (login.status, login.content_type),
            (401, "application/json"),
            "a wrong password at /login is a plain 401, for the form to say so"
        );
        let favicon = request("GET /favicon.ico HTTP/1.1")?;
        assert_eq!(favicon.status, 204, "favicon needs no password");
        Ok(())
    }

    #[test]
    fn the_web_app_files_need_no_password() -> Result<()> {
        let mut named: Vec<&str> = [PAGE, LOGIN]
            .iter()
            .flat_map(|page| page.split("href=\"").skip(1))
            .filter_map(|piece| piece.split('"').next())
            .filter(|path| path.starts_with('/') && *path != "/")
            .collect();
        named.extend(
            MANIFEST
                .split("\"src\": \"")
                .skip(1)
                .filter_map(|piece| piece.split('"').next()),
        );
        named.push("/sw.js");
        assert!(named.len() >= 11, "pages, manifest and worker: {named:?}");
        for path in named {
            let reply = request(&format!("GET {path} HTTP/1.1"))?;
            assert_eq!(reply.status, 200, "{path} without a password");
            assert!(!reply.body.is_empty(), "{path} has a body");
        }
        let manifest: Value = serde_json::from_str(MANIFEST)?;
        assert_eq!(manifest["display"], "standalone", "its own window");
        assert!(
            PAGE.contains("register('/sw.js')"),
            "the page registers the worker"
        );
        assert!(
            !WORKER.contains("cache.put(\"/api") && WORKER.contains("\"/api/\""),
            "the worker leaves the API alone"
        );
        let page = request("GET / HTTP/1.1")?;
        assert_eq!(page.body, LOGIN.as_bytes(), "the page still needs one");
        Ok(())
    }

    #[test]
    fn the_password_buys_a_cookie_that_is_not_the_password() -> Result<()> {
        let reply = request(&format!(
            "GET /login HTTP/1.1\r\nAuthorization: Bearer {PASSWORD}"
        ))?;
        assert_eq!(reply.status, 204, "signed in");
        let cookie = reply
            .headers
            .iter()
            .find(|line| line.starts_with("Set-Cookie:"))
            .ok_or_else(|| anyhow!("no cookie"))?;
        let value = cookie
            .split(&format!("{COOKIE}="))
            .nth(1)
            .and_then(|rest| rest.split(';').next())
            .ok_or_else(|| anyhow!("no value"))?
            .to_string();
        assert!(
            auth::session_valid(&value, PASSWORD, auth::unix_now()) && !cookie.contains(PASSWORD),
            "the session, not the password: {cookie}"
        );
        assert!(
            cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"),
            "{cookie}"
        );
        let page = request(&format!("GET / HTTP/1.1\r\nCookie: {COOKIE}={value}"))?;
        assert_eq!(page.status, 200, "the cookie opens the page");
        assert_eq!(page.body, PAGE.as_bytes(), "the page");
        let raw = request(&format!("GET / HTTP/1.1\r\nCookie: {COOKIE}={PASSWORD}"))?;
        assert_eq!(raw.status, 401, "the password itself is not a cookie");
        assert!(
            !auth::session_valid(&value, "stage-right", auth::unix_now()),
            "another password, another cookie: changing it signs everyone out"
        );
        Ok(())
    }

    #[test]
    fn the_password_never_goes_in_the_address() -> Result<()> {
        let page = request(&format!("GET /?token={PASSWORD} HTTP/1.1"))?;
        assert_eq!(page.status, 401, "a query does not sign in");
        let post = request(&format!(
            "POST /api/power/sony/on?password={PASSWORD} HTTP/1.1"
        ))?;
        assert_eq!(post.status, 401, "nor does it for the API");
        Ok(())
    }

    #[test]
    fn units_and_unknown_routes() -> Result<()> {
        let bearer = format!("Authorization: Bearer {PASSWORD}");
        let units = request(&format!("GET /api/units HTTP/1.1\r\n{bearer}"))?;
        assert_eq!(units.status, 200, "units");
        let value: Value = serde_json::from_slice(&units.body)?;
        assert_eq!(value["sony"]["ip"], "192.0.2.1", "{value}");
        let unknown = request(&format!("GET /api/status/nobody HTTP/1.1\r\n{bearer}"))?;
        assert_eq!(unknown.status, 404, "unknown unit");
        let missing = request(&format!("GET /nowhere HTTP/1.1\r\n{bearer}"))?;
        assert_eq!(missing.status, 404, "unknown path");
        let bad_action = request(&format!("POST /api/power/sony/toggle HTTP/1.1\r\n{bearer}"))?;
        assert_eq!(bad_action.status, 404, "bad action");
        let method = request(&format!("DELETE / HTTP/1.1\r\n{bearer}"))?;
        assert_eq!(method.status, 405, "method");
        Ok(())
    }

    #[test]
    fn routes_parse() {
        assert_eq!(
            power_route("/api/power/all/on"),
            Some(("all", true)),
            "all on"
        );
        assert_eq!(
            power_route("/api/power/sony/off"),
            Some(("sony", false)),
            "off"
        );
        assert_eq!(power_route("/api/power/a b/on"), None, "bad key");
        assert_eq!(status_route("/api/status"), Some("all"), "bare");
        assert_eq!(status_route("/api/status/sony"), Some("sony"), "one");
        assert!(
            same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"a", b"ab"),
            "same"
        );
    }
}
