// ============================================================================
// Module:       strobe_projector::service
// Description:  Keeps the web page listening on the right address: waits for
//               one, binds it, checks it every 30 s, and moves when the
//               address, port or bind mode changes. Strobe and the headless
//               binary both run it.
//
// Dependencies: std::thread, std::fs; crate::{bind, config, server}
// ============================================================================

//! The supervisor (the Python tool's `server.py` main loop, D502).
//!
//! [`Service::start`] runs a thread that:
//!
//! 1. refuses to serve without a usable password (`api.password`, at least
//!    [`crate::config::SERVING_MIN_PASSWORD`] characters, D516, D904), and says so;
//! 2. asks [`bind::resolve`] for the address, and waits [`RETRY`] while
//!    there is none or it is not [`bind::safe`];
//! 3. binds it, or waits [`RETRY`] when that fails, which is what happens
//!    when another process (the headless service, or Strobe) already holds
//!    the port: one configuration, and whoever binds first serves it;
//! 4. checks every [`CHECK`] that the address, port and bind mode are
//!    still what it bound, and rebinds when they are not (a DHCP renewal,
//!    Tailscale coming up, a change in Settings).
//!
//! [`Service::state`] is what Settings shows.
//!
//! The headless service also [`follow_file`]s its config: Strobe's Settings
//! saves the same file, and a new password or port reaches the
//! running service within [`RELOAD`], as long as the file still loads.

use crate::bind::{self, Kind};
use crate::config::Config;
use crate::server::{Server, Shared};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::{self, JoinHandle};
use std::time::SystemTime;
use std::time::{Duration, Instant};

/// How long to wait before trying again when there is no address, or the
/// bind failed.
pub const RETRY: Duration = Duration::from_secs(15);

/// How often a listening service checks its address.
pub const CHECK: Duration = Duration::from_secs(30);

/// How often a listening service runs the full address lookup, which may
/// start `tailscale` and PowerShell (L-25). Between lookups a cheap local
/// check, [`address_is_local`], watches the bound address.
pub const RESOLVE_EVERY: Duration = Duration::from_secs(300);

/// How long [`Service::shutdown`] waits for the supervisor at exit.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(2);

/// How often a followed config file is checked for a change.
pub const RELOAD: Duration = Duration::from_secs(10);

/// What the service is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Not started, or stopped.
    Stopped,
    /// Waiting to bind, and why.
    Waiting(String),
    /// Listening.
    Listening {
        /// The address and port.
        address: SocketAddr,
        /// Where the address came from.
        kind: Kind,
    },
}

impl State {
    /// The page's address, while listening.
    pub fn url(&self) -> Option<String> {
        match self {
            Self::Listening { address, .. } => Some(format!("http://{address}/")),
            Self::Stopped | Self::Waiting(_) => None,
        }
    }
}

/// Finds the address to bind; [`bind::resolve`] outside tests.
pub type Resolver = fn(&Config) -> (Option<Ipv4Addr>, Kind);

/// Whether `ip` is still an address of this machine, checked without
/// starting a process: a UDP socket binds only to a local address.
pub fn address_is_local(ip: Ipv4Addr) -> bool {
    std::net::UdpSocket::bind((ip, 0)).is_ok()
}

/// The supervisor thread and what it reports.
#[derive(Debug)]
pub struct Service {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// What the page answers with, to close it the moment it is stopped.
    shared: Arc<Shared>,
}

impl Service {
    /// Starts supervising the page for `shared`'s configuration.
    pub fn start(shared: Arc<Shared>) -> Self {
        Self::start_with(shared, bind::resolve)
    }

    /// [`Service::start`] with another address lookup (tests).
    pub fn start_with(shared: Arc<Shared>, resolve: Resolver) -> Self {
        Self::start_checked(shared, resolve, address_is_local)
    }

    /// [`Service::start_with`] with the cheap local-address check given
    /// too (tests).
    pub fn start_checked(
        shared: Arc<Shared>,
        resolve: Resolver,
        local: fn(Ipv4Addr) -> bool,
    ) -> Self {
        let state = Arc::new(Mutex::new(State::Waiting("starting".into())));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("projector-service".into())
                .spawn(move || supervise(&shared, resolve, local, &state, &stop))
        };
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                set(
                    &state,
                    State::Waiting(format!("cannot start a thread: {error}")),
                );
                None
            }
        };
        Self {
            state,
            stop,
            thread,
            shared,
        }
    }

    /// What it is doing now.
    pub fn state(&self) -> State {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Asks the supervisor to stop and returns at once: it may be inside an
    /// address lookup that starts a process (L-25), and the caller is the
    /// window's thread. The supervisor closes the page as soon as it
    /// notices; [`Service::shutdown`] waits for that.
    pub fn stop(&mut self) {
        // First: the listener may stay up for as long as an address lookup
        // takes, and must answer nothing in that time (D1199).
        self.shared.close();
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = &self.thread {
            thread.thread().unpark();
        }
        set(&self.state, State::Stopped);
    }

    /// [`Service::stop`], then waits up to `limit` for the supervisor to
    /// end (at exit, so the port is free). Returns whether it ended.
    pub fn shutdown(&mut self, limit: Duration) -> bool {
        self.stop();
        let Some(thread) = self.thread.take() else {
            return true;
        };
        let end = Instant::now() + limit;
        while !thread.is_finished() {
            if Instant::now() >= end {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        // A join error would mean the thread panicked, and the release
        // build aborts first; there is nothing left to stop either way.
        thread.join().ok();
        true
    }

    /// Runs until the process ends (the headless binary).
    pub fn run_forever(mut self) {
        if let Some(thread) = self.thread.take() {
            // The supervisor only returns when stopped, which nothing does
            // here; a panic would already have aborted the process.
            thread.join().ok();
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set(state: &Mutex<State>, new: State) {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    if *state != new {
        match &new {
            State::Listening { address, kind } => {
                log::info!(
                    "projector page: listening on http://{address}/ ({})",
                    kind.name()
                );
            }
            State::Waiting(why) => log::warn!("projector page: {why}"),
            State::Stopped => log::info!("projector page: stopped"),
        }
    }
    *state = new;
}

/// Sleeps `duration` or until stopped; returns whether stopped.
fn pause(stop: &AtomicBool, duration: Duration) -> bool {
    let end = Instant::now() + duration;
    while !stop.load(Ordering::Acquire) {
        let Some(left) = end
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
        else {
            return false;
        };
        thread::park_timeout(left);
    }
    true
}

/// What a listening service watches for change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bound {
    ip: Option<Ipv4Addr>,
    port: u16,
    mode: crate::config::Bind,
}

/// Decides, each [`CHECK`], whether a listening service must move.
struct Watch {
    bound: Bound,
    resolved_at: Instant,
}

impl Watch {
    /// Whether the address, port or bind mode changed. The full lookup runs
    /// when the bound address is no longer local, the port or mode changed,
    /// or [`RESOLVE_EVERY`] has passed; otherwise nothing is spawned.
    fn changed(
        &mut self,
        now: &Config,
        resolve: Resolver,
        local: fn(Ipv4Addr) -> bool,
        at: Instant,
    ) -> bool {
        if now.api_problem().is_some()
            || now.api.port != self.bound.port
            || now.api.bind != self.bound.mode
        {
            return true;
        }
        let still_local = self.bound.ip.is_some_and(local);
        if still_local && at.saturating_duration_since(self.resolved_at) < RESOLVE_EVERY {
            return false;
        }
        self.resolved_at = at;
        let (found, kind) = resolve(now);
        // While the bound address is still this machine's, only a better
        // answer moves the page. No answer is a lookup that failed or timed
        // out, and in `auto` one that finds the Wi-Fi's address after the
        // tailnet's is a `tailscale` that did: when Tailscale really goes
        // down its address goes with it.
        let tailnet = self.bound.ip.is_some_and(bind::in_tailnet);
        match found {
            _ if !still_local => found != self.bound.ip,
            None => false,
            Some(_) if tailnet && kind == Kind::Wifi => false,
            Some(_) => found != self.bound.ip,
        }
    }
}

fn supervise(
    shared: &Arc<Shared>,
    resolve: Resolver,
    local: fn(Ipv4Addr) -> bool,
    state: &Mutex<State>,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::Acquire) {
        let config = shared.config();
        if let Some(problem) = config.api_problem() {
            set(state, State::Waiting(format!("{problem}; not serving")));
            if pause(stop, RETRY) {
                break;
            }
            continue;
        }
        if let Some(warning) = config.api_warning() {
            log::warn!("projector page: {warning}");
        }
        let (ip, kind) = resolve(&config);
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Some(ip) = ip.filter(|ip| bind::safe(*ip, &config)) else {
            let shown = ip.map_or_else(|| "none".to_string(), |ip| ip.to_string());
            set(
                state,
                State::Waiting(format!(
                    "no usable {} address yet ({shown}); retrying in {}s",
                    kind.name(),
                    RETRY.as_secs()
                )),
            );
            if pause(stop, RETRY) {
                break;
            }
            continue;
        };
        if stop.load(Ordering::Acquire) {
            break;
        }
        let address = SocketAddr::from((ip, config.api.port));
        let mut server = match Server::start(address, Arc::clone(shared)) {
            Ok(server) => server,
            Err(error) => {
                let why = if error.kind() == std::io::ErrorKind::AddrInUse {
                    format!(
                        "{address} is in use (the projector service or another Strobe is \
                         serving the page)"
                    )
                } else {
                    format!("bind {address} failed: {error}")
                };
                set(
                    state,
                    State::Waiting(format!("{why}; retrying in {}s", RETRY.as_secs())),
                );
                if pause(stop, RETRY) {
                    break;
                }
                continue;
            }
        };
        if stop.load(Ordering::Acquire) {
            server.stop();
            break;
        }
        set(state, State::Listening { address, kind });
        let mut watch = Watch {
            bound: Bound {
                ip: Some(ip),
                port: config.api.port,
                mode: config.api.bind,
            },
            resolved_at: Instant::now(),
        };
        loop {
            if pause(stop, CHECK) {
                server.stop();
                return;
            }
            let now = shared.config();
            if watch.changed(&now, resolve, local, Instant::now()) {
                log::warn!("projector page: {:?} changed; rebinding", watch.bound);
                server.stop();
                break;
            }
        }
    }
    set(state, State::Stopped);
}

/// When `path` was last written, if it can be read.
fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// Loads `path` into `config` if it changed since `seen`, and moves `seen`
/// on. A file that no longer loads is logged and left out: the service
/// keeps the configuration it has. Returns whether `config` changed.
pub fn reload_if_changed(
    path: &Path,
    seen: &mut Option<SystemTime>,
    config: &RwLock<Config>,
) -> bool {
    let now = modified(path);
    if now == *seen {
        return false;
    }
    *seen = now;
    match Config::load(path) {
        Ok(loaded) => {
            let mut current = config.write().unwrap_or_else(PoisonError::into_inner);
            if *current == loaded {
                return false;
            }
            *current = loaded;
            log::info!("projector config: reloaded {}", path.display());
            true
        }
        Err(error) => {
            log::warn!("projector config: {error}; keeping the one loaded");
            false
        }
    }
}

/// Follows `path` on a thread of its own for the life of the process,
/// reloading `config` within [`RELOAD`] of a change.
pub fn follow_file(path: &Path, config: Arc<RwLock<Config>>) {
    let path: PathBuf = path.to_path_buf();
    let spawned = thread::Builder::new()
        .name("projector-config".into())
        .spawn(move || {
            let mut seen = modified(&path);
            loop {
                thread::sleep(RELOAD);
                reload_if_changed(&path, &mut seen, &config);
            }
        });
    if let Err(error) = spawned {
        log::warn!("projector config: not followed: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::Audit;
    use crate::unit::Timing;
    use anyhow::Result;

    fn shared(password: &str) -> Arc<Shared> {
        let mut config = Config::default();
        config.api.password = password.into();
        Arc::new(Shared {
            config: Arc::new(RwLock::new(config)),
            audit: Audit::none(),
            timing: Timing::default(),
            closed: Arc::default(),
        })
    }

    fn wait_for(service: &Service, done: impl Fn(&State) -> bool) -> State {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let state = service.state();
            if done(&state) || Instant::now() > end {
                return state;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_changed_file_is_reloaded_and_a_broken_one_is_not() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-projector-follow-{}", std::process::id()));
        let path = dir.join(crate::config::FILE_NAME);
        let mut first = Config::default();
        first.projectors.insert(
            "sony".into(),
            crate::config::Projector::new("Sony", "192.168.50.11"),
        );
        first.save(&path)?;
        let config = RwLock::new(first.clone());
        let mut seen = None;
        assert!(
            !reload_if_changed(&path, &mut seen, &config),
            "the same contents"
        );
        let mut second = first.clone();
        second.api.password = "stage-left".into();
        second.save(&path)?;
        seen = None;
        assert!(
            reload_if_changed(&path, &mut seen, &config),
            "a new password"
        );
        let password = config
            .read()
            .map_err(|_| anyhow::anyhow!("lock"))?
            .api
            .password
            .clone();
        assert_eq!(password, second.api.password, "reloaded");
        std::fs::write(&path, "{ broken")?;
        seen = None;
        assert!(
            !reload_if_changed(&path, &mut seen, &config),
            "broken file ignored"
        );
        let password = config
            .read()
            .map_err(|_| anyhow::anyhow!("lock"))?
            .api
            .password
            .clone();
        assert_eq!(password, second.api.password, "kept");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_stopped_service_answers_nothing_whatever_its_listener_is_doing() -> Result<()> {
        // The supervisor is held in a lookup, as it is for up to 40 s when
        // `tailscale` or PowerShell hangs; a listener it had started before
        // would still be accepting.
        static HOLD: AtomicBool = AtomicBool::new(true);
        fn resolve(_: &Config) -> (Option<Ipv4Addr>, Kind) {
            let end = Instant::now() + Duration::from_secs(20);
            while HOLD.load(Ordering::Acquire) && Instant::now() < end {
                thread::sleep(Duration::from_millis(5));
            }
            (None, Kind::Wifi)
        }
        let shared = shared("stage-left");
        let mut service = Service::start_with(Arc::clone(&shared), resolve);
        let head = crate::server::http::read_head(
            &mut "GET /api/units HTTP/1.1\r\nAuthorization: Bearer stage-left\r\n\r\n".as_bytes(),
            Instant::now() + Duration::from_secs(5),
        )
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
        let peer = std::net::IpAddr::V4(Ipv4Addr::new(203, 0, 113, 81));
        let before = crate::server::handle(&head, peer, &shared).status;
        service.stop();
        let state = service.state();
        let after = crate::server::handle(&head, peer, &shared).status;
        HOLD.store(false, Ordering::Release);
        assert_eq!(before, 200, "it answered while it was on");
        assert_eq!(state, State::Stopped, "it says Off at once");
        assert_eq!(after, 503, "and from then it takes nothing");
        Ok(())
    }

    #[test]
    fn no_password_no_page() -> Result<()> {
        let mut service = Service::start_with(shared("short"), |_| (None, Kind::Wifi));
        let state = wait_for(
            &service,
            |state| matches!(state, State::Waiting(why) if why.contains("password")),
        );
        assert!(
            matches!(&state, State::Waiting(why) if why.contains("api.password")),
            "{state:?}"
        );
        service.stop();
        assert_eq!(service.state(), State::Stopped, "stopped");
        Ok(())
    }

    #[test]
    fn loopback_and_no_address_are_never_bound() -> Result<()> {
        let password = "stage-left";
        let service = Service::start_with(shared(password), |_| {
            (Some(Ipv4Addr::LOCALHOST), Kind::Wifi)
        });
        let state = wait_for(
            &service,
            |state| matches!(state, State::Waiting(why) if why.contains("127.0.0.1")),
        );
        assert!(
            matches!(&state, State::Waiting(why) if why.contains("no usable wifi address")),
            "{state:?}"
        );
        drop(service);
        let service = Service::start_with(shared(password), |_| (None, Kind::Tailscale));
        let state = wait_for(
            &service,
            |state| matches!(state, State::Waiting(why) if why.contains("tailscale")),
        );
        assert!(
            matches!(&state, State::Waiting(why) if why.contains("no usable tailscale address yet (none)")),
            "{state:?}"
        );
        assert_eq!(state.url(), None, "no url while waiting");
        Ok(())
    }

    #[test]
    fn a_stable_address_is_looked_up_once_in_five_minutes() -> Result<()> {
        use std::sync::atomic::AtomicUsize;
        static LOOKUPS: AtomicUsize = AtomicUsize::new(0);
        fn resolve(_: &Config) -> (Option<Ipv4Addr>, Kind) {
            LOOKUPS.fetch_add(1, Ordering::SeqCst);
            (Some(Ipv4Addr::new(10, 1, 10, 155)), Kind::Wifi)
        }
        let mut config = Config::default();
        config.api.password = "stage-left".into();
        let start = Instant::now();
        let mut watch = Watch {
            bound: Bound {
                ip: Some(Ipv4Addr::new(10, 1, 10, 155)),
                port: config.api.port,
                mode: config.api.bind,
            },
            resolved_at: start,
        };
        // Every 30 s for just under five minutes: still local, no lookup.
        for tick in 1..10 {
            let at = start + CHECK * tick;
            assert!(!watch.changed(&config, resolve, |_| true, at), "stable");
        }
        assert_eq!(LOOKUPS.load(Ordering::SeqCst), 0, "no process spawned");
        assert!(
            !watch.changed(&config, resolve, |_| true, start + RESOLVE_EVERY),
            "the five-minute lookup agrees"
        );
        assert_eq!(
            LOOKUPS.load(Ordering::SeqCst),
            1,
            "one lookup in five minutes"
        );
        // An address that left the machine is looked up at once.
        assert!(
            !watch.changed(&config, resolve, |_| false, start + RESOLVE_EVERY + CHECK),
            "same address after a lookup"
        );
        assert_eq!(
            LOOKUPS.load(Ordering::SeqCst),
            2,
            "looked up when not local"
        );
        Ok(())
    }

    /// A lookup that timed out must not take down a page whose address is
    /// still there: `None`, or in `auto` the Wi-Fi's answer after a
    /// `tailscale` that hung.
    #[test]
    fn a_lookup_that_fails_does_not_move_a_page_whose_address_is_still_local() {
        const TAILNET: Ipv4Addr = Ipv4Addr::new(100, 64, 1, 2);
        const WIFI: Ipv4Addr = Ipv4Addr::new(10, 1, 10, 155);
        let config = Config::default();
        let start = Instant::now();
        let moved = |bound, resolve: Resolver, local: fn(Ipv4Addr) -> bool| {
            Watch {
                bound: Bound {
                    ip: Some(bound),
                    port: config.api.port,
                    mode: config.api.bind,
                },
                resolved_at: start,
            }
            .changed(
                &Config {
                    api: crate::config::Api {
                        password: "stage-left".into(),
                        ..config.api.clone()
                    },
                    ..config.clone()
                },
                resolve,
                local,
                start + RESOLVE_EVERY,
            )
        };
        let nothing: Resolver = |_| (None, Kind::Wifi);
        let wifi: Resolver = |_| (Some(WIFI), Kind::Wifi);
        let tailnet: Resolver = |_| (Some(TAILNET), Kind::Tailscale);
        assert!(!moved(WIFI, nothing, |_| true), "no answer");
        assert!(!moved(TAILNET, wifi, |_| true), "tailscale did not answer");
        assert!(moved(TAILNET, wifi, |_| false), "Tailscale went down");
        assert!(moved(WIFI, nothing, |_| false), "the address went away");
        assert!(moved(WIFI, tailnet, |_| true), "Tailscale came up");
    }

    #[test]
    fn stop_returns_while_a_lookup_is_running() -> Result<()> {
        fn slow(_: &Config) -> (Option<Ipv4Addr>, Kind) {
            thread::sleep(Duration::from_secs(3));
            (None, Kind::Wifi)
        }
        let mut service = Service::start_with(shared("stage-left"), slow);
        thread::sleep(Duration::from_millis(200));
        let began = Instant::now();
        service.stop();
        assert!(
            began.elapsed() < Duration::from_millis(100),
            "stop took {:?}",
            began.elapsed()
        );
        assert_eq!(service.state(), State::Stopped, "stopped");
        assert!(
            service.shutdown(Duration::from_secs(5)),
            "the supervisor ends once the lookup returns"
        );
        Ok(())
    }
}
