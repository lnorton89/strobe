// ============================================================================
// Module:       strobe_projector::server::auth
// Description:  The page's sign-in: an expiring HMAC session cookie from a
//               random secret, the per-address lockout after wrong
//               passwords, and the limiter on denied-request log lines.
//
// Dependencies: hmac, sha2, getrandom; std::sync, std::collections
// ============================================================================

//! Sign-in state for the projector page (L-24, D904).
//!
//! - **The cookie** is `<expiry>.<tag>`: the expiry in Unix seconds and
//!   the HMAC-SHA256 of it and of a digest of the password, keyed by a
//!   random secret made once per process. The password cannot be derived
//!   from a sniffed cookie by guessing offline (the key is not on the
//!   wire), the cookie lapses after [`LIFETIME`], and a password change
//!   invalidates every cookie because the digest is part of what is
//!   signed. A restart signs phones out: the secret lives in memory only.
//! - **The lockout.** [`MISSES`] wrong passwords from one address within
//!   [`WINDOW`] lock it out for [`LOCKOUT`]; while locked, even the right
//!   password gets 429.
//! - **Denied-request log lines** are limited to one per source per
//!   [`DENIED_EVERY`] and [`DENIED_BUDGET`] across all sources, so an
//!   unauthenticated flood cannot fill the log.

use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

/// How long a cookie stays valid.
pub const LIFETIME: Duration = Duration::from_secs(30 * 24 * 3600);

/// Wrong passwords from one address that lock it out.
pub const MISSES: u32 = 5;

/// The period in which [`MISSES`] count.
pub const WINDOW: Duration = Duration::from_secs(60);

/// How long a locked-out address waits.
pub const LOCKOUT: Duration = Duration::from_secs(60);

/// At most one denied line per source in this long.
pub const DENIED_EVERY: Duration = Duration::from_secs(10);

/// At most this many denied lines in one [`DENIED_EVERY`], from all sources.
pub const DENIED_BUDGET: u32 = 20;

/// The most addresses remembered at once.
const TRACKED: usize = 4096;

/// The per-process secret that keys the cookie.
fn secret() -> &'static [u8; 32] {
    static SECRET: OnceLock<[u8; 32]> = OnceLock::new();
    SECRET.get_or_init(|| {
        let mut bytes = [0_u8; 32];
        if getrandom::fill(&mut bytes).is_err() {
            // No system random source: derive from the clock and the
            // process, which still cannot be computed from a cookie.
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let seed = Sha256::new()
                .chain_update(now.to_le_bytes())
                .chain_update(std::process::id().to_le_bytes())
                .finalize();
            bytes.copy_from_slice(&seed);
        }
        bytes
    })
}

/// Unix seconds now.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The tag over `expiry` for `password`.
fn tag(password: &str, expiry: u64) -> Option<HmacSha256> {
    let digest = Sha256::new()
        .chain_update(b"strobe-projector password v2\n")
        .chain_update(password.as_bytes())
        .finalize();
    let mut mac = HmacSha256::new_from_slice(secret()).ok()?;
    mac.update(b"strobe-projector session v2\n");
    mac.update(&expiry.to_be_bytes());
    mac.update(&digest);
    Some(mac)
}

/// The cookie value for `password`, valid until `expiry` (Unix seconds).
pub fn session_until(password: &str, expiry: u64) -> String {
    let tag = tag(password, expiry)
        .map(|mac| crate::wire::hex(&mac.finalize().into_bytes()))
        .unwrap_or_default();
    format!("{expiry}.{tag}")
}

/// A fresh cookie value for `password`, valid for [`LIFETIME`].
pub fn session(password: &str) -> String {
    session_until(password, unix_now() + LIFETIME.as_secs())
}

/// Whether `cookie` is a live session for `password` at `now` (Unix
/// seconds). The tag is compared in constant time.
pub fn session_valid(cookie: &str, password: &str, now: u64) -> bool {
    let Some((expiry, given)) = cookie.split_once('.') else {
        return false;
    };
    let Ok(expiry) = expiry.parse::<u64>() else {
        return false;
    };
    if expiry <= now || password.is_empty() {
        return false;
    }
    let Some(given) = unhex(given) else {
        return false;
    };
    tag(password, expiry).is_some_and(|mac| mac.verify_slice(&given).is_ok())
}

/// Bytes from lowercase or uppercase hex.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(pair, 16).ok()
        })
        .collect()
}

/// One address's wrong passwords.
#[derive(Clone, Copy, Debug)]
struct Misses {
    count: u32,
    since: Instant,
    locked_until: Option<Instant>,
}

/// The per-address lockout.
#[derive(Debug, Default)]
pub struct Lockout {
    seen: Mutex<HashMap<IpAddr, Misses>>,
}

impl Lockout {
    /// Whether `peer` is locked out at `now`, and for how much longer.
    pub fn locked(&self, peer: IpAddr, now: Instant) -> Option<Duration> {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.get(&peer)
            .and_then(|m| m.locked_until)
            .and_then(|until| until.checked_duration_since(now))
            .filter(|left| !left.is_zero())
    }

    /// Records a wrong password from `peer`; returns whether it is now
    /// locked out.
    pub fn miss(&self, peer: IpAddr, now: Instant) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.len() >= TRACKED {
            seen.retain(|_, m| {
                m.locked_until.is_some_and(|until| until > now)
                    || now.saturating_duration_since(m.since) < WINDOW
            });
            if seen.len() >= TRACKED {
                seen.clear();
            }
        }
        let entry = seen.entry(peer).or_insert(Misses {
            count: 0,
            since: now,
            locked_until: None,
        });
        if now.saturating_duration_since(entry.since) >= WINDOW
            && entry.locked_until.is_none_or(|until| until <= now)
        {
            *entry = Misses {
                count: 0,
                since: now,
                locked_until: None,
            };
        }
        entry.count += 1;
        if entry.count >= MISSES {
            entry.locked_until = Some(now + LOCKOUT);
            entry.count = 0;
            entry.since = now;
        }
        entry.locked_until.is_some_and(|until| until > now)
    }
}

/// The process-wide lockout the page uses.
pub fn lockout() -> &'static Lockout {
    static LOCKOUT_STATE: OnceLock<Lockout> = OnceLock::new();
    LOCKOUT_STATE.get_or_init(Lockout::default)
}

/// Decides which denied requests are written down.
#[derive(Debug, Default)]
pub struct DeniedLog {
    state: Mutex<DeniedState>,
}

#[derive(Debug, Default)]
struct DeniedState {
    last: HashMap<IpAddr, Instant>,
    window_start: Option<Instant>,
    in_window: u32,
}

impl DeniedLog {
    /// Whether a denied request from `peer` at `now` gets a line.
    pub fn allow(&self, peer: IpAddr, now: Instant) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state
            .window_start
            .is_none_or(|start| now.saturating_duration_since(start) >= DENIED_EVERY)
        {
            state.window_start = Some(now);
            state.in_window = 0;
        }
        if state.in_window >= DENIED_BUDGET {
            return false;
        }
        if state
            .last
            .get(&peer)
            .is_some_and(|last| now.saturating_duration_since(*last) < DENIED_EVERY)
        {
            return false;
        }
        if state.last.len() >= TRACKED {
            state
                .last
                .retain(|_, last| now.saturating_duration_since(*last) < DENIED_EVERY);
        }
        state.last.insert(peer, now);
        state.in_window += 1;
        true
    }
}

/// The process-wide denied-line limiter.
pub fn denied_log() -> &'static DeniedLog {
    static DENIED: OnceLock<DeniedLog> = OnceLock::new();
    DENIED.get_or_init(DeniedLog::default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::net::Ipv4Addr;

    #[test]
    fn a_cookie_is_valid_until_it_expires_and_only_for_its_password() -> Result<()> {
        let cookie = session_until("stage-left", 2_000);
        assert!(session_valid(&cookie, "stage-left", 1_999), "live");
        assert!(!session_valid(&cookie, "stage-left", 2_000), "expired");
        assert!(
            !session_valid(&cookie, "stage-right", 1_000),
            "new password"
        );
        let forged = cookie.replacen("2000", "9999999999", 1);
        assert!(
            !session_valid(&forged, "stage-left", 1_000),
            "a later expiry"
        );
        assert!(!session_valid("2000.zz", "stage-left", 1), "not hex");
        assert!(!session_valid("", "stage-left", 1), "empty");
        Ok(())
    }

    #[test]
    fn the_cookie_does_not_hold_what_a_password_hash_would() -> Result<()> {
        use sha2::{Digest as _, Sha256};
        let cookie = session_until("stage-left", 2_000);
        let old = crate::wire::hex(
            &Sha256::new()
                .chain_update(b"strobe-projector session v1\n")
                .chain_update(b"stage-left")
                .finalize(),
        );
        assert!(!cookie.contains(&old), "not the unsalted hash: {cookie}");
        assert!(!cookie.contains("stage-left"), "not the password");
        Ok(())
    }

    #[test]
    fn five_misses_lock_an_address_for_a_minute() -> Result<()> {
        let lockout = Lockout::default();
        let peer = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 9));
        let other = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 10));
        let t0 = Instant::now();
        for _ in 1..MISSES {
            assert!(!lockout.miss(peer, t0), "not yet");
        }
        assert!(lockout.miss(peer, t0), "the fifth locks");
        assert!(lockout.locked(peer, t0).is_some(), "locked");
        assert!(lockout.locked(other, t0).is_none(), "others are not");
        assert!(
            lockout
                .locked(peer, t0 + LOCKOUT + Duration::from_secs(1))
                .is_none(),
            "free after a minute"
        );
        Ok(())
    }

    #[test]
    fn denied_lines_are_one_per_source_and_capped_overall() -> Result<()> {
        let log = DeniedLog::default();
        let t0 = Instant::now();
        let one = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
        assert!(log.allow(one, t0), "the first");
        assert!(
            !log.allow(one, t0 + Duration::from_secs(1)),
            "the same source"
        );
        assert!(log.allow(one, t0 + DENIED_EVERY), "ten seconds on");
        let log = DeniedLog::default();
        let allowed = (0..5_000_u32)
            .filter(|n| {
                let [a, b, ..] = n.to_be_bytes();
                let [_, _, c, d] = n.to_be_bytes();
                log.allow(IpAddr::V4(Ipv4Addr::new(a | 10, b, c, d)), t0)
            })
            .count();
        assert_eq!(allowed, usize::try_from(DENIED_BUDGET)?, "capped");
        Ok(())
    }
}
