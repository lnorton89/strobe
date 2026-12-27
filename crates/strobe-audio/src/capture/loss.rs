// ============================================================================
// Module:       strobe_audio::capture::loss
// Description:  A capture device that goes away and comes back, injected
//               into the real worker: removal with an error, a silent
//               stall, a device that fails the moment it opens, a switch
//               while nothing is open, and an open that blocks.
//
// Dependencies: rtrb, anyhow; crate::capture
// ============================================================================

//! Device loss and return, proved without touching a real audio device
//! (backlog R-01).
//!
//! The worker is the real one, with the real state machine, backoff and
//! stall watchdog. Only the way a device is opened is replaced: [`Bus`] is
//! a pretend sound card the test plugs in and pulls out, and a feeder
//! thread plays the audio callback, pushing a 60 Hz tone into the ring
//! while the card delivers. What stays unproved here is a real driver's
//! behaviour when a USB device is removed; that needs one (`hardware/`).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use rtrb::{Producer, RingBuffer};

use super::device::Opened;
use super::{Capture, CaptureConfig, CaptureError, CaptureState, DeviceChoice};

/// Samples per feeder tick: 10 ms at 48 kHz.
const TICK_SAMPLES: usize = 480;

/// The longest an open is held.
const GIVE_UP: Duration = Duration::from_secs(30);

/// The pretend sound card.
#[derive(Default)]
struct Card {
    /// Whether the device is plugged in: an open succeeds only then.
    present: bool,
    /// Whether the callback delivers buffers.
    delivering: bool,
    /// Whether every open hands back a stream that is already failed.
    fails_on_open: bool,
    /// An open blocks while this is set, until the test lets it go (or for
    /// [`GIVE_UP`], so that a test that never does ends).
    hold_open: bool,
    /// An open is being held now.
    held: bool,
    /// The only device id that exists, when set; any other is not found.
    only: Option<String>,
    /// The open stream's ring and its failure flag.
    producer: Option<Producer<f32>>,
    failed: Option<Arc<AtomicBool>>,
    /// Opens attempted, successful or not.
    attempts: u32,
    /// Opens that succeeded.
    opened: u32,
}

/// A pretend sound card and the thread that plays its callback.
struct Bus {
    card: Arc<Mutex<Card>>,
    stop: Arc<AtomicBool>,
    feeder: Option<std::thread::JoinHandle<()>>,
}

impl Bus {
    fn new(card: Card) -> Self {
        let card = Arc::new(Mutex::new(card));
        let stop = Arc::new(AtomicBool::new(false));
        let feeder = {
            let card = Arc::clone(&card);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut n: u64 = 0;
                while !stop.load(Ordering::Acquire) {
                    {
                        let mut card = card.lock().unwrap_or_else(PoisonError::into_inner);
                        let delivering = card.delivering;
                        if let (true, Some(producer)) = (delivering, card.producer.as_mut()) {
                            for _ in 0..TICK_SAMPLES {
                                let phase = (n % 48_000) as f32 / 48_000.0;
                                n += 1;
                                let sample = 0.5 * (std::f32::consts::TAU * 60.0 * phase).sin();
                                if producer.push(sample).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
        };
        Self {
            card,
            stop,
            feeder: Some(feeder),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut Card) -> T) -> T {
        f(&mut self.card.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The opener the worker calls instead of the real one.
    fn opener(
        &self,
    ) -> impl FnMut(
        &DeviceChoice,
        &Arc<AtomicU32>,
        &Arc<super::tap::Gate>,
    ) -> Result<Opened, CaptureError>
    + Send
    + 'static {
        let card = Arc::clone(&self.card);
        move |choice, _pick, _gate| {
            card.lock().unwrap_or_else(PoisonError::into_inner).attempts += 1;
            let begun = Instant::now();
            let mut card = loop {
                let mut card = card.lock().unwrap_or_else(PoisonError::into_inner);
                card.held = card.hold_open && begun.elapsed() < GIVE_UP;
                if !card.held {
                    break card;
                }
                drop(card);
                std::thread::sleep(Duration::from_millis(1));
            };
            if let Some(only) = card.only.as_ref() {
                let wanted = match choice {
                    DeviceChoice::ById(id) => id.as_str(),
                    DeviceChoice::DefaultInput | DeviceChoice::DefaultLoopback => "",
                };
                if only != wanted {
                    return Err(CaptureError::DeviceNotFound(wanted.to_owned()));
                }
            }
            if !card.present {
                return Err(CaptureError::NoDevice);
            }
            let (producer, consumer) = RingBuffer::<f32>::new(48_000);
            let failed = Arc::new(AtomicBool::new(card.fails_on_open));
            card.producer = Some(producer);
            card.failed = Some(Arc::clone(&failed));
            card.opened += 1;
            Ok(Opened {
                _stream: None,
                #[cfg(target_os = "linux")]
                _pulse: None,
                consumer,
                failed,
                glitches: Arc::new(AtomicU64::new(0)),
                sample_rate: 48_000,
                name: "Pretend USB input".to_owned(),
                loopback: false,
                tap: None,
            })
        }
    }

    /// Pulls the device out with an error, as a stream that reports it.
    fn unplug_with_error(&self) {
        self.with(|card| {
            card.present = false;
            card.delivering = false;
            if let Some(failed) = card.failed.take() {
                failed.store(true, Ordering::Release);
            }
            card.producer = None;
        });
    }

    /// Pulls the device out with no error and no more callbacks (WASAPI's
    /// unplugged USB microphone).
    fn unplug_silently(&self) {
        self.with(|card| card.delivering = false);
    }

    fn plug_in(&self) {
        self.with(|card| {
            card.present = true;
            card.delivering = true;
        });
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(feeder) = self.feeder.take() {
            // A panicked feeder has nothing left to clean up, and the test already failed.
            let _ = feeder.join();
        }
    }
}

fn start(bus: &Bus) -> Result<Capture> {
    Capture::spawn_with(CaptureConfig::default(), false, bus.opener())
        .map_err(|e| anyhow!("capture did not start: {e}"))
}

fn plugged() -> Card {
    Card {
        present: true,
        delivering: true,
        ..Card::default()
    }
}

fn wait_until(limit: Duration, what: &str, mut ready: impl FnMut() -> bool) -> Result<Duration> {
    let begun = Instant::now();
    while begun.elapsed() < limit {
        if ready() {
            return Ok(begun.elapsed());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(anyhow!("after {limit:?}, still not: {what}"))
}

fn bass(capture: &Capture) -> f32 {
    capture.latest().scalar("syn_BassLevel").unwrap_or(0.0)
}

/// Whether the worker keeps publishing: four times in a row a frame newer
/// than the one held turns up within a second. Holding each frame stops its
/// allocation being reused, so a different pointer is a new frame. It asks
/// that frames arrive, not how often: the pass is 10 ms, and a loaded runner
/// that starves the worker for a few passes must not read as a stuck one,
/// which is what counting new frames in a fixed 240 ms did (D1137).
fn frames_keep_coming(capture: &Capture) -> bool {
    (0..4).all(|_| {
        let held = capture.latest();
        wait_until(Duration::from_secs(1), "a newer frame", || {
            !Arc::ptr_eq(&held, &capture.latest())
        })
        .is_ok()
    })
}

#[test]
fn a_device_unplugged_with_an_error_recovers_when_it_returns() -> Result<()> {
    let bus = Bus::new(plugged());
    let capture = start(&bus)?;
    wait_until(Duration::from_secs(3), "live and hearing the tone", || {
        capture.state() == CaptureState::Running && bass(&capture) > 0.3
    })?;
    let heard = bass(&capture);

    bus.unplug_with_error();
    wait_until(Duration::from_secs(2), "no longer Running", || {
        capture.state() != CaptureState::Running
    })?;
    let attempts_at_removal = bus.with(|card| card.attempts);
    // Four seconds with the device gone: the retry is the 2 s period, never
    // a loop, the frames keep coming, and the levels fall away.
    std::thread::sleep(Duration::from_secs(4));
    let retries = bus.with(|card| card.attempts) - attempts_at_removal;
    assert!(
        (1..=4).contains(&retries),
        "a missing device is retried every two seconds, not in a loop: {retries} opens in 4 s"
    );
    // Each retry passes through Recovering, so one reading can land in it.
    wait_until(
        Duration::from_secs(1),
        "the app is told there is no input",
        || capture.state() == CaptureState::SilentFallback,
    )?;
    let status = capture.status();
    assert!(
        status.device.is_none() && status.last_error.is_some(),
        "the status says why: {status:?}"
    );
    assert!(
        frames_keep_coming(&capture),
        "frames kept being published while nothing was open"
    );
    assert!(
        bass(&capture) < heard * 0.5,
        "levels decayed to silence: {} from {heard}",
        bass(&capture)
    );

    bus.plug_in();
    let back = wait_until(
        Duration::from_secs(4),
        "Running again and hearing it",
        || capture.state() == CaptureState::Running && bass(&capture) > 0.3,
    )?;
    assert!(
        back <= Duration::from_millis(3_200),
        "the next retry found it: {back:?}"
    );
    let status = capture.status();
    assert!(
        status.device.as_deref() == Some("Pretend USB input") && status.last_error.is_none(),
        "the status names the device again: {status:?}"
    );
    Ok(())
}

#[test]
fn a_device_that_stops_without_an_error_is_noticed_and_reopened() -> Result<()> {
    let bus = Bus::new(plugged());
    let capture = start(&bus)?;
    wait_until(Duration::from_secs(3), "live", || {
        capture.state() == CaptureState::Running && bass(&capture) > 0.3
    })?;

    bus.unplug_silently();
    wait_until(
        Duration::from_secs(7),
        "the watchdog calls it a stall",
        || capture.state() == CaptureState::SilentFallback,
    )?;
    wait_until(Duration::from_secs(3), "it is reopened", || {
        bus.with(|card| card.opened) >= 2
    })?;
    assert_eq!(
        capture.state(),
        CaptureState::SilentFallback,
        "a reopened stream that stays mute does not read as live"
    );

    bus.plug_in();
    wait_until(
        Duration::from_secs(8),
        "delivering again, so Running",
        || capture.state() == CaptureState::Running && bass(&capture) > 0.3,
    )?;
    Ok(())
}

#[test]
fn a_device_that_fails_the_moment_it_opens_is_not_a_reopen_loop() -> Result<()> {
    let bus = Bus::new(Card {
        fails_on_open: true,
        ..plugged()
    });
    let capture = start(&bus)?;
    std::thread::sleep(Duration::from_secs(4));
    let opened = bus.with(|card| card.opened);
    // At once, then 100, 200, 400, 800 and 1600 ms: about six in four
    // seconds. The loop D266 fixed made seventy a second.
    assert!(
        (2..=8).contains(&opened),
        "{opened} reopens in 4 s: it backs off"
    );
    assert!(
        frames_keep_coming(&capture),
        "frames are published all the while"
    );
    Ok(())
}

#[test]
fn a_device_that_keeps_failing_as_it_opens_is_not_called_live() -> Result<()> {
    let bus = Bus::new(Card {
        fails_on_open: true,
        ..plugged()
    });
    let capture = start(&bus)?;
    // Three tries are over within half a second; from then every look, in
    // the pauses between tries too, finds it said.
    std::thread::sleep(Duration::from_millis(1200));
    for _ in 0..40 {
        let state = capture.state();
        assert_ne!(
            state,
            CaptureState::Running,
            "nothing is heard from it, so it is not live"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let said = capture.status().last_error.unwrap_or_default();
    assert!(said.contains("fails as soon as"), "and it says why: {said}");
    // It stops failing: once a stream has lasted, it is live again.
    bus.with(|card| card.fails_on_open = false);
    wait_until(Duration::from_secs(15), "the device is live again", || {
        capture.state() == CaptureState::Running && capture.status().last_error.is_none()
    })?;
    Ok(())
}

#[test]
fn choosing_another_device_while_none_is_open_opens_it_without_a_restart() -> Result<()> {
    let bus = Bus::new(Card {
        only: Some("usb-2".to_owned()),
        ..plugged()
    });
    let capture = start(&bus)?;
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        capture.state(),
        CaptureState::SilentFallback,
        "the default is not the device that exists"
    );
    capture.select_device(DeviceChoice::ById("usb-2".to_owned()));
    wait_until(Duration::from_secs(2), "the chosen device is live", || {
        capture.state() == CaptureState::Running && bass(&capture) > 0.3
    })?;
    Ok(())
}

#[test]
fn an_open_that_blocks_never_blocks_the_render_thread() -> Result<()> {
    let bus = Bus::new(plugged());
    let capture = start(&bus)?;
    bus.with(|card| card.hold_open = true);
    bus.unplug_with_error();
    bus.plug_in();
    wait_until(Duration::from_secs(10), "an open is held", || {
        bus.with(|card| card.held)
    })?;
    // Every read comes back while the open is still held: none of them
    // waited for it, however slow this machine is. One that did would come
    // back only once the open was let go.
    for _ in 0..200 {
        let frame = capture.latest();
        std::hint::black_box((capture.state(), frame.scalar("syn_Time")));
    }
    assert!(
        bus.with(|card| card.held),
        "the open ended before the reads did: one of them waited for it"
    );
    bus.with(|card| card.hold_open = false);
    wait_until(Duration::from_secs(10), "live once the open ends", || {
        capture.state() == CaptureState::Running
    })?;
    Ok(())
}
