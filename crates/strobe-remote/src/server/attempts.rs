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
//! then the oldest entry still under the limit. An entry at the limit is
//! never evicted, so flooding the map with new addresses cannot clear a
//! block; when every entry is blocked a new address is refused as limited.
//! An IPv6 peer is counted by its /64, since a host owns the whole prefix.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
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

/// What an address is counted as: IPv4-mapped IPv6 as the IPv4 address,
/// any other IPv6 as its /64 prefix.
fn key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let mut octets = v6.octets();
            octets[8..].fill(0);
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        v4 @ IpAddr::V4(_) => v4,
    }
}

impl Attempts {
    /// How long `ip` must wait, if it is over its limit at `now`.
    pub(super) fn blocked(&self, ip: IpAddr, now: Instant) -> Option<Duration> {
        let (count, since) = self.seen.get(&key(ip))?;
        let left = WINDOW
            .checked_sub(now.saturating_duration_since(*since))
            .filter(|left| !left.is_zero())?;
        (*count >= MAX_PER_ADDRESS).then_some(left)
    }

    /// Records one failure by `ip` at `now`; returns whether it is now over.
    pub(super) fn failure(&mut self, ip: IpAddr, now: Instant) -> bool {
        let ip = key(ip);
        if !self.seen.contains_key(&ip) && self.seen.len() >= MAX_ADDRESSES {
            self.seen
                .retain(|_, (_, since)| now.saturating_duration_since(*since) < WINDOW);
            if self.seen.len() >= MAX_ADDRESSES {
                // Never evict a blocked entry: that would hand an attacker
                // a reset by flooding. Evict the oldest one under the limit.
                let oldest = self
                    .seen
                    .iter()
                    .filter(|(_, (count, _))| *count < MAX_PER_ADDRESS)
                    .min_by_key(|(_, (_, since))| *since)
                    .map(|(ip, _)| *ip);
                match oldest {
                    Some(oldest) => {
                        self.seen.remove(&oldest);
                    }
                    // Every entry is blocked: the newcomer is limited.
                    None => return true,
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

    fn fill(attempts: &mut Attempts, t0: Instant) {
        for n in 0..MAX_ADDRESSES as u32 {
            let [_, _, a, b] = n.to_be_bytes();
            let addr = IpAddr::V4(Ipv4Addr::new(10, a, b, 1));
            for _ in 0..MAX_PER_ADDRESS {
                attempts.failure(addr, t0);
            }
        }
    }

    #[test]
    fn flooding_new_addresses_does_not_evict_a_blocked_one() -> Result<()> {
        let mut attempts = Attempts::default();
        let t0 = Instant::now();
        let victim = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 9));
        for _ in 0..MAX_PER_ADDRESS {
            attempts.failure(victim, t0);
        }
        // Fill the rest with under-limit addresses, then flood.
        for n in 0..(MAX_ADDRESSES as u32 * 2) {
            let [_, _, a, b] = n.to_be_bytes();
            let addr = IpAddr::V4(Ipv4Addr::new(10, a, b, 1));
            attempts.failure(addr, t0 + Duration::from_millis(u64::from(n) + 1));
        }
        assert!(
            attempts
                .blocked(victim, t0 + Duration::from_secs(1))
                .is_some(),
            "the blocked address is still blocked"
        );
        assert!(attempts.len() <= MAX_ADDRESSES, "bounded");
        Ok(())
    }

    #[test]
    fn a_new_address_is_limited_when_every_entry_is_blocked() -> Result<()> {
        let mut attempts = Attempts::default();
        let t0 = Instant::now();
        fill(&mut attempts, t0);
        assert_eq!(attempts.len(), MAX_ADDRESSES, "full of blocks");
        let newcomer = IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1));
        assert!(attempts.failure(newcomer, t0), "refused as limited");
        assert_eq!(attempts.len(), MAX_ADDRESSES, "nothing was evicted");
        assert!(
            attempts
                .blocked(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), t0)
                .is_some(),
            "the blocks held"
        );
        Ok(())
    }

    #[test]
    fn an_ipv6_peer_is_counted_by_its_slash_64_and_ipv4_mapped_as_ipv4() -> Result<()> {
        let mut attempts = Attempts::default();
        let t0 = Instant::now();
        let a = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 1, 2, 3, 4));
        let b = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 9, 9, 9, 9));
        let other = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 3, 1, 2, 3, 4));
        for n in 0..MAX_PER_ADDRESS {
            attempts.failure(if n % 2 == 0 { a } else { b }, t0);
        }
        assert!(attempts.blocked(a, t0).is_some(), "the prefix is blocked");
        assert!(attempts.blocked(b, t0).is_some(), "a sibling address too");
        assert_eq!(attempts.blocked(other, t0), None, "another /64 is free");
        assert_eq!(attempts.len(), 1, "one entry for the prefix");
        let mapped = IpAddr::V6(Ipv4Addr::new(10, 0, 0, 7).to_ipv6_mapped());
        attempts.failure(mapped, t0);
        attempts.failure(ip(7), t0);
        assert_eq!(attempts.len(), 2, "a mapped address is its IPv4 one");
        Ok(())
    }

    #[test]
    fn the_map_stays_bounded() -> Result<()> {
        let mut attempts = Attempts::default();
        let t0 = Instant::now();
        for n in 0..(MAX_ADDRESSES as u32 + 50) {
            let [_, _, a, b] = n.to_be_bytes();
            let addr = IpAddr::V4(Ipv4Addr::new(10, a, b, 1));
            attempts.failure(addr, t0 + Duration::from_millis(u64::from(n)));
        }
        assert!(attempts.len() <= MAX_ADDRESSES, "bounded");
        Ok(())
    }
}
