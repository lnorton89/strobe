// ============================================================================
// Module:       strobe_gfx::live
// Description:  A live picture source behind syn_Media (a webcam, a Spout
//               sender, an NDI source):
//               the one-picture mailbox between a capture thread and the
//               render thread, and the host's hook that opens a source by name.
//
// Dependencies: std::sync; strobe_scene::live (how a source is named)
// ============================================================================

//! Live sources for `syn_Media` (backlog M-04, D528).
//!
//! A capture thread [`Mailbox::put`]s each new picture; each player reads
//! the [`Mailbox::newest`] at most once a frame and uploads it into one
//! reused texture of its own. The picture stays in the mailbox until the next
//! replaces it, so several players of one source (both scenes of a
//! crossfade, the two eyes of a headset) each see every picture, and one that
//! joins late sees the picture there is (D1145). A picture nobody read by the
//! time the next arrives is dropped and counted, so a slow frame never queues
//! lag behind it. A player hands its loan back with [`Mailbox::give_back`],
//! and a replaced picture's bytes are filled again, so no picture's bytes are
//! allocated once the source is running.
//!
//! A source is named in a media request as `camera:<name>`, `spout:<name>`
//! or `ndi:<name>` ([`strobe_scene::live`], D575). The player does not know
//! how to open one: the host installs [`LiveSources`] once at start
//! ([`install`]), and a request for a live source asks it for that source's
//! mailbox. Without it (the bench, the tests, a build with no capture) a
//! live source reads black and says so once.
//!
//! The mailbox also tells the capture side whether anyone still shows it:
//! every player showing a camera holds a clone, and the capture keeps one.
//! [`Mailbox::retire_if_unshown`] is true once only the capture's is left,
//! and the host's registry then opens a fresh one the next time the camera
//! is asked for.

use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::Instant;
pub use strobe_scene::live::{Kind, Source};

/// What `syn_MediaType` holds while a live source shows, as SSF documents
/// for a webcam (Q22). SSF has no value of its own for a shared texture, so
/// a Spout sender or an NDI source reads 3 as well (D575).
pub const MEDIA_TYPE_WEBCAM: f32 = 3.0;

/// One live picture.
#[derive(Debug, Default)]
pub struct LiveFrame {
    /// Width in texels.
    pub width: u32,
    /// Height in texels.
    pub height: u32,
    /// RGBA8, bottom row first (GL's order, so `syn_Media` reads upright).
    pub rgba: Vec<u8>,
    /// When the capture thread had it.
    pub captured: Option<Instant>,
}

/// Counters, for the log and the bench.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LiveStats {
    /// Pictures the source put.
    pub put: u64,
    /// Pictures replaced before any player read them.
    pub dropped: u64,
    /// Pictures read, counted once for each player that read one.
    pub taken: u64,
}

#[derive(Debug, Default)]
struct Slot {
    /// The newest picture, kept until the next so every player can read it.
    latest: Option<Arc<LiveFrame>>,
    /// Counts the pictures put; a player compares it with the last it read.
    serial: u64,
    /// Whether any player has read `latest`.
    read: bool,
    spare: Option<Vec<u8>>,
    /// Set by a failure, cleared by the next picture.
    failed: bool,
    /// Why, and what to tell the person, until a player takes it to
    /// report.
    reason: Option<(String, String)>,
    /// No one shows this any more; the capture is stopping.
    retired: bool,
    stats: LiveStats,
}

impl Slot {
    /// Keeps `frame`'s bytes to be filled again, unless a player still has it
    /// on loan (its [`Mailbox::give_back`] keeps them then).
    fn recycle(&mut self, frame: Arc<LiveFrame>) {
        if let Ok(frame) = Arc::try_unwrap(frame) {
            self.spare = Some(frame.rgba);
        }
    }

    /// Lets go of the newest picture.
    fn forget_latest(&mut self) {
        if let Some(old) = self.latest.take() {
            self.recycle(old);
        }
    }
}

/// The one-picture hand-over between a capture thread and the render thread.
#[derive(Debug, Clone, Default)]
pub struct Mailbox(Arc<Mutex<Slot>>);

/// A [`Mailbox`] that does not keep it alive, for a host's registry.
#[derive(Debug, Clone, Default)]
pub struct WeakMailbox(Weak<Mutex<Slot>>);

impl WeakMailbox {
    /// The mailbox, if it is still alive and its capture still running.
    pub fn upgrade(&self) -> Option<Mailbox> {
        let mailbox = Mailbox(self.0.upgrade()?);
        (!mailbox.with(|slot| slot.retired)).then_some(mailbox)
    }
}

impl Mailbox {
    /// An empty mailbox.
    pub fn new() -> Self {
        Self::default()
    }

    fn with<T>(&self, f: impl FnOnce(&mut Slot) -> T) -> T {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut slot)
    }

    /// A handle that does not keep the mailbox alive.
    pub fn downgrade(&self) -> WeakMailbox {
        WeakMailbox(Arc::downgrade(&self.0))
    }

    /// A buffer to fill: a replaced picture's, once there is one.
    pub fn buffer(&self) -> Vec<u8> {
        self.with(|slot| slot.spare.take()).unwrap_or_default()
    }

    /// Offers the newest picture, replacing one not yet taken, and ends a
    /// failure. A picture whose bytes do not match its size is never the
    /// newest (G-11): it is a failure, said once on the change from good to
    /// bad, and black until a sound picture comes.
    pub fn put(&self, frame: LiveFrame) {
        let sound = (frame.width as usize)
            .checked_mul(frame.height as usize)
            .and_then(|texels| texels.checked_mul(4))
            == Some(frame.rgba.len());
        if !sound {
            self.with(|slot| {
                slot.stats.put += 1;
                if !slot.failed {
                    slot.failed = true;
                    slot.reason = Some((
                        format!(
                            "a {}x{} picture arrived with {} bytes",
                            frame.width,
                            frame.height,
                            frame.rgba.len()
                        ),
                        "the source is sending damaged pictures".to_string(),
                    ));
                }
                slot.forget_latest();
                slot.spare = Some(frame.rgba);
            });
            return;
        }
        self.with(|slot| {
            slot.stats.put += 1;
            slot.failed = false;
            slot.reason = None;
            slot.serial += 1;
            if let Some(old) = slot.latest.replace(Arc::new(frame)) {
                if !slot.read {
                    slot.stats.dropped += 1;
                }
                slot.recycle(old);
            }
            slot.read = false;
        });
    }

    /// Says the source stopped, why, and what the person is told (the
    /// failure record's action): the picture reads black until the next
    /// [`Self::put`]. Drops the picture there was.
    pub fn fail(&self, why: String, action: String) {
        self.with(|slot| {
            slot.failed = true;
            slot.reason = Some((why, action));
            slot.forget_latest();
        });
    }

    /// The newest picture on loan, if it is not the one `seen` stands for;
    /// `seen` is the caller's own (0 before the first) and moves on to it.
    /// Other players of this source still get the same picture (D1145).
    pub fn newest(&self, seen: &mut u64) -> Option<Arc<LiveFrame>> {
        self.with(|slot| {
            if slot.serial == *seen {
                return None;
            }
            let frame = slot.latest.clone()?;
            *seen = slot.serial;
            slot.read = true;
            slot.stats.taken += 1;
            Some(frame)
        })
    }

    /// Ends the loan of a picture [`Self::newest`] lent, keeping its bytes
    /// for the source to fill again if it has been replaced meanwhile.
    pub fn give_back(&self, frame: Arc<LiveFrame>) {
        self.with(|slot| slot.recycle(frame));
    }

    /// Whether the source is in a failure (black until its next picture).
    pub fn failed(&self) -> bool {
        self.with(|slot| slot.failed)
    }

    /// Takes why the source failed and what to say, once, for the one
    /// player that reports.
    pub fn take_reason(&self) -> Option<(String, String)> {
        self.with(|slot| slot.reason.take())
    }

    /// The counters so far.
    pub fn stats(&self) -> LiveStats {
        self.with(|slot| slot.stats)
    }

    /// For the capture side: true, and the mailbox retired for good, when
    /// this is the last clone, so no player shows it. Checked and set under
    /// the lock, so a registry that upgrades a [`WeakMailbox`] either sees
    /// it retired or keeps it alive.
    pub fn retire_if_unshown(&self) -> bool {
        self.with(|slot| {
            if !slot.retired && Arc::strong_count(&self.0) == 1 {
                slot.retired = true;
            }
            slot.retired
        })
    }
}

/// How a host opens a live source by name.
pub trait LiveSources: Send + Sync {
    /// The mailbox of `source` (a camera, a Spout sender or an NDI source),
    /// starting its capture if none is running. Must return at once: the
    /// source opens in the background, and one that is not there fails
    /// through the mailbox.
    fn open(&self, source: Source<'_>) -> Mailbox;
}

static SOURCES: RwLock<Option<Arc<dyn LiveSources>>> = RwLock::new(None);

/// Installs the host's live sources, replacing any before.
pub fn install(sources: Arc<dyn LiveSources>) {
    *SOURCES.write().unwrap_or_else(PoisonError::into_inner) = Some(sources);
}

/// The installed live sources, if any.
pub(crate) fn sources() -> Option<Arc<dyn LiveSources>> {
    SOURCES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32) -> LiveFrame {
        LiveFrame {
            width,
            height: 1,
            rgba: vec![0; width as usize * 4],
            captured: None,
        }
    }

    #[test]
    fn the_newest_picture_wins_and_buffers_come_back() {
        let mailbox = Mailbox::new();
        let mut seen = 0;
        mailbox.put(frame(1));
        mailbox.put(frame(2));
        assert_eq!(mailbox.buffer().len(), 4, "the dropped one's buffer");
        let lent = mailbox.newest(&mut seen);
        assert_eq!(lent.as_ref().map(|f| f.width), Some(2), "the newest");
        assert!(mailbox.newest(&mut seen).is_none(), "read once");
        // Replaced while it is on loan: its bytes come back with the loan.
        mailbox.put(frame(3));
        assert_eq!(mailbox.buffer().capacity(), 0, "still on loan");
        if let Some(lent) = lent {
            mailbox.give_back(lent);
        }
        assert_eq!(mailbox.buffer().len(), 8, "the shown one's buffer");
        let stats = mailbox.stats();
        assert_eq!(
            (stats.put, stats.dropped, stats.taken),
            (3, 1, 1),
            "{stats:?}"
        );
    }

    #[test]
    fn every_reader_gets_every_picture() {
        let mailbox = Mailbox::new();
        let (mut one, mut two) = (0, 0);
        for width in 1..4 {
            mailbox.put(frame(width));
            for (which, seen) in [("one", &mut one), ("two", &mut two)] {
                let lent = mailbox.newest(seen);
                assert_eq!(lent.as_ref().map(|f| f.width), Some(width), "{which}");
                if let Some(lent) = lent {
                    mailbox.give_back(lent);
                }
            }
        }
        let mut late = 0;
        assert_eq!(
            mailbox.newest(&mut late).map(|f| f.width),
            Some(3),
            "one that joins late gets the picture there is"
        );
        assert_eq!(mailbox.stats().dropped, 0, "none went unread");
    }

    #[test]
    fn a_failure_holds_until_the_next_picture_and_is_told_once() {
        let mailbox = Mailbox::new();
        let mut seen = 0;
        mailbox.put(frame(1));
        mailbox.fail("unplugged".to_string(), "replug it".to_string());
        assert!(mailbox.failed(), "black now");
        assert!(
            mailbox.newest(&mut seen).is_none(),
            "the stale picture went"
        );
        assert_eq!(
            mailbox.take_reason(),
            Some(("unplugged".to_string(), "replug it".to_string())),
            "told"
        );
        assert_eq!(mailbox.take_reason(), None, "once");
        assert!(mailbox.failed(), "still black");
        mailbox.put(frame(1));
        assert!(!mailbox.failed(), "a picture ends it");
    }

    #[test]
    fn a_hundred_malformed_pictures_are_one_report_and_never_shown() {
        let mailbox = Mailbox::new();
        let mut seen = 0;
        mailbox.put(frame(2));
        let mut reports = 0;
        let bad = || LiveFrame {
            width: 4,
            height: 4,
            rgba: vec![0; 10],
            captured: None,
        };
        for _ in 0..100 {
            mailbox.put(bad());
            assert!(
                mailbox.newest(&mut seen).is_none(),
                "a bad picture is never newest"
            );
            if mailbox.take_reason().is_some() {
                reports += 1;
            }
        }
        assert_eq!(reports, 1, "one report for the run of bad pictures");
        assert!(mailbox.failed(), "black while bad");
        mailbox.put(frame(2));
        assert!(!mailbox.failed(), "a sound picture recovers");
        assert!(mailbox.newest(&mut seen).is_some(), "and is shown");
        mailbox.put(bad());
        assert!(
            mailbox.take_reason().is_some(),
            "breaking again reports again"
        );
    }

    #[test]
    fn a_mailbox_retires_when_no_one_else_holds_it() {
        let capture = Mailbox::new();
        let registry = capture.downgrade();
        let player = registry.upgrade();
        assert!(player.is_some(), "alive while the capture runs");
        assert!(!capture.retire_if_unshown(), "a player shows it");
        drop(player);
        assert!(capture.retire_if_unshown(), "no one shows it");
        assert!(
            registry.upgrade().is_none(),
            "retired: a fresh one is needed"
        );
        drop(capture);
        assert!(registry.upgrade().is_none(), "and gone");
    }
}
