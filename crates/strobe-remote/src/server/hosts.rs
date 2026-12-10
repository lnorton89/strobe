// ============================================================================
// Module:       strobe_remote::server::hosts
// Description:  The other Strobes on the LAN, for the page's picker (D764):
//               one scanner per listener, running only while a connection
//               has the picker open.
//
// Dependencies: crate::{discovery, show}, super::net
// ============================================================================

//! The host list a phone's picker shows (D764).
//!
//! A browser cannot send a UDP broadcast, so the Strobe that served the page
//! looks for the others on its behalf with the same [`Scanner`] a desktop's
//! Remote page uses (D468). The scanner runs while at least one connection
//! holds a [`HostsWatch`] and stops when the last lets go, so a listener
//! nobody is picking from sends no datagrams.
//!
//! What an answer is trusted for is unchanged: a name to show and the
//! address it came from. Connecting to one is the page's own WebSocket to
//! that host, which pairs with that host's operator like any other device.

use crate::discovery::{self, Scanner};
use crate::show::{HostEntry, MAX_HOSTS};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Mutex, PoisonError};

/// The scanner and how many connections are looking.
#[derive(Debug)]
pub(super) struct HostScan {
    /// What this host is called in its own list.
    name: String,
    /// Where this listener listens.
    addr: SocketAddr,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    scanner: Option<Scanner>,
    users: usize,
}

impl HostScan {
    /// A scan for a listener on `addr`, listing itself as `name`.
    pub(super) fn new(name: String, addr: SocketAddr) -> Self {
        Self {
            name,
            addr,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Counts a connection as looking, starting the scanner for the first.
    pub(super) fn open(&self) -> HostsWatch<'_> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.users += 1;
        if inner.scanner.is_none() {
            match Scanner::start(
                targets(self.addr.ip()),
                Some(discovery::instance_id().to_string()),
            ) {
                Ok(scanner) => inner.scanner = Some(scanner),
                Err(error) => log::warn!("remote: not looking for other Strobes: {error}"),
            }
        }
        HostsWatch { scan: self }
    }

    /// This host, then the others heard from lately, at most [`MAX_HOSTS`].
    pub(super) fn list(&self) -> Vec<HostEntry> {
        let mut hosts = vec![HostEntry {
            name: self.name.clone(),
            addr: self.addr.ip().to_string(),
            port: self.addr.port(),
            this: true,
        }];
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(scanner) = inner.scanner.as_ref() {
            for found in scanner.found() {
                if hosts.len() >= MAX_HOSTS {
                    break;
                }
                if found.addr == self.addr {
                    continue;
                }
                hosts.push(HostEntry {
                    name: found.name,
                    addr: found.addr.ip().to_string(),
                    port: found.addr.port(),
                    this: false,
                });
            }
        }
        hosts
    }

    fn close(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.users = inner.users.saturating_sub(1);
        if inner.users == 0 {
            inner.scanner = None;
        }
    }
}

/// One connection looking at the host list; dropping it stops looking.
#[derive(Debug)]
pub(super) struct HostsWatch<'a> {
    scan: &'a HostScan,
}

impl Drop for HostsWatch<'_> {
    fn drop(&mut self) {
        self.scan.close();
    }
}

/// Where to ask from a listener bound to `ip`: only this computer for a
/// loopback listener (tests, a proxy's), so nothing is broadcast and the
/// firewall has nothing to ask (D503); otherwise the LAN's broadcasts.
fn targets(ip: IpAddr) -> Vec<SocketAddr> {
    match ip {
        IpAddr::V4(v4) if v4.is_loopback() => {
            vec![SocketAddr::from((Ipv4Addr::LOCALHOST, discovery::PORT))]
        }
        IpAddr::V4(v4) if !v4.is_unspecified() => {
            discovery::broadcast_targets(&[v4], discovery::PORT)
        }
        IpAddr::V4(_) | IpAddr::V6(_) => {
            let lan: Vec<Ipv4Addr> = super::net::lan_address()
                .and_then(|ip| match ip {
                    IpAddr::V4(v4) => Some(v4),
                    IpAddr::V6(_) => None,
                })
                .into_iter()
                .collect();
            discovery::broadcast_targets(&lan, discovery::PORT)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loopback_listener_asks_only_this_computer() {
        assert_eq!(
            targets(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            vec![SocketAddr::from((Ipv4Addr::LOCALHOST, discovery::PORT))],
            "nothing broadcast from a loopback listener"
        );
        let lan = targets(IpAddr::V4(Ipv4Addr::new(10, 1, 10, 155)));
        assert!(
            lan.contains(&SocketAddr::from((
                Ipv4Addr::new(10, 1, 10, 255),
                discovery::PORT
            ))),
            "a LAN listener asks its /24: {lan:?}"
        );
    }

    #[test]
    fn the_list_starts_with_this_host_and_the_scanner_stops_with_the_last_watch() {
        let scan = HostScan::new(
            "Booth".to_string(),
            SocketAddr::from(([127, 0, 0, 1], 47812)),
        );
        {
            let _one = scan.open();
            let _two = scan.open();
            let list = scan.list();
            assert_eq!(
                list.first().map(|h| (h.name.as_str(), h.this)),
                Some(("Booth", true)),
                "this host first: {list:?}"
            );
        }
        let inner = scan.inner.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(inner.users, 0, "both watches let go");
        assert!(inner.scanner.is_none(), "and the scanner stopped");
    }
}
