// ============================================================================
// Module:       strobe_remote::server::attempts
// Description:  Failed pairing and authentication attempts counted per peer
//               address, so a page cannot get more tries by opening more
//               connections.
//
// Dependencies: std
// ============================================================================

//! Per-address failure counting (D852).
//!
//! A connection ends after [`super::session`]'s own few failures, but a LAN
//! page can open another at once. This counts the failures of every
//! connection from one address in a sliding window and refuses more from it
//! until the window passes. The map is bounded: expired entries go first,
//! then the oldest, so a scan from many addresses cannot grow it.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// Failures one address may make in [`WINDOW`] before it is refused.
pub(super) const MAX_PER_ADDRESS: u32 = 20;

/// How long a failure counts.
pub(super) const WINDOW: Duration = Duration::from_secs(60);

/// The most addresses remembered.
const MAX_ADDRESSES: usize = 256;

/// Failures by address.
#[derive(Debug, Default)]
pub(super) struct Attempts {
    seen: HashMap<IpAddr, (u32, Instant)>,
}

impl Attempts {
    /// How long `ip` must wait, if it is over its limit at `now`.
    pub(super) fn blocked(&self, ip: IpAddr, now: Instant) -> Option<Duration> {
        let (count, since) = self.seen.get(&ip.to_canonical())?;
        let left = WINDOW
            .checked_sub(now.saturating_duration_since(*since))
            .filter(|left| !left.is_zero())?;
        (*count >= MAX_PER_ADDRESS).then_some(left)
    }

    /// Records one failure by `ip` at `now`; returns whether it is now over.
    pub(super) fn failure(&mut self, ip: IpAddr, now: Instant) -> bool {
        let ip = ip.to_canonical();
        if !self.seen.contains_key(&ip) && self.seen.len() >= MAX_ADDRESSES {
            self.seen
                .retain(|_, (_, since)| now.saturating_duration_since(*since) < WINDOW);
            if self.seen.len() >= MAX_ADDRESSES {
                let oldest = self
                    .seen
                    .iter()
                    .min_by_key(|(_, (_, since))| *since)
                    .map(|(ip, _)| *ip);
                if let Some(oldest) = oldest {
                    self.seen.remove(&oldest);
                }
            }
        }
        let entry = self.seen.entry(ip).or_insert((0, now));
        if now.saturating_duration_since(entry.1) >= WINDOW {
            *entry = (0, now);
        }
        entry.0 += 1;
        entry.0 >= MAX_PER_ADDRESS
    }

    /// How many addresses are remembered.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.seen.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::net::Ipv4Addr;

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, last))
    }

    #[test]
    fn an_address_is_refused_after_its_failures_across_connections_until_the_window_passes()
    -> Result<()> {
        let mut attempts = Attempts::default();
        let t0 = Instant::now();
        for _ in 0..MAX_PER_ADDRESS - 1 {
            assert!(!attempts.failure(ip(1), t0), "still under");
        }
        assert_eq!(attempts.blocked(ip(1), t0), None, "not yet refused");
        assert!(attempts.failure(ip(1), t0), "the last one tips it");
        assert!(attempts.blocked(ip(1), t0).is_some(), "refused");
        assert_eq!(attempts.blocked(ip(2), t0), None, "another address is free");
        assert_eq!(
            attempts.blocked(ip(1), t0 + WINDOW),
            None,
            "free after the window"
        );
        assert!(
            !attempts.failure(ip(1), t0 + WINDOW),
            "the count starts again"
        );
        Ok(())
    }

    #[test]
    fn the_map_stays_bounded() -> Result<()> {
        let mut attempts = Attempts::default();
        let t0 = Instant::now();
        for n in 0..(MAX_ADDRESSES as u32 + 50) {
            let [a, b, _, _] = n.to_be_bytes();
            let addr = IpAddr::V4(Ipv4Addr::new(10, a, b, 1));
            attempts.failure(addr, t0 + Duration::from_millis(u64::from(n)));
        }
        assert!(attempts.len() <= MAX_ADDRESSES, "bounded");
        Ok(())
    }
}
