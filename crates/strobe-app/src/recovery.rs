// ============================================================================
// Module:       strobe_app::recovery
// Description:  The context-loss policy as a pure state machine: from
//               failures, reset statuses and rebuild results to "carry on",
//               "retry", "rebuild here", "fail over to ANGLE" or "give up".
//
// Dependencies: strobe-gfx (Backend, GlChoice, ResetStatus)
// ============================================================================

//! Surviving a lost or unusable GL context: the decisions.
//!
//! A projector must never go dark because one driver call failed. On the
//! owner's T480 a native `make_current` fails mid-show with `The handle is
//! invalid` while ANGLE runs the same scene fine. This module holds the
//! *policy* for that, with no GL and no window in it, so every branch is a
//! unit test and none needs a broken driver. [`crate::app`] feeds it
//! [`Event`]s and carries out the [`Decision`]s.
//!
//! ## The policy
//!
//! | Situation | Decision |
//! |---|---|
//! | a frame presented | forget that window's failures |
//! | one or two failed frames in a row on a window | [`Decision::RetryNextFrame`] |
//! | **three** failed frames in a row on one window | rebuild |
//! | the driver reports a reset (guilty, innocent, unknown) | rebuild **now** |
//! | the GPU stopped and the driver said nothing ([`crate::gpuwatch`], D1170) | rebuild **now**, with no reset status |
//! | a rebuild, with no other native rebuild in the last 60 s | rebuild on the same backend |
//! | a second native rebuild within 60 s, `--gl auto` | **fail over** to ANGLE |
//! | a failed native rebuild, `--gl auto` | **fail over** to ANGLE |
//! | the same, `--gl native` | retry native (a forced backend is never abandoned) |
//! | a failed ANGLE rebuild | retried after a pause, up to [`ANGLE_ATTEMPTS`] times (D984) |
//! | ANGLE failed all its attempts, `--gl auto`, native not yet tried | **fail over** to native (D984) |
//! | ANGLE rebuilt twice within 60 s, or ANGLE and native both failed, `--gl auto` | [`Decision::GiveUp`] |
//! | any backend, more than [`MAX_REBUILDS`] rebuilds in 60 s | [`Decision::GiveUp`] |
//!
//! ### Why these numbers
//!
//! - **Three failed frames, not one.** A single `make_current` failure can
//!   be a window being minimised or moved between monitors, which recovers
//!   by itself. Three in a row on one window is about 50 ms of output at
//!   60 Hz: far too fast for a person to see as a stall, slow enough to
//!   ignore a hiccup. A driver *reset report* is unambiguous and skips the
//!   wait.
//! - **60 seconds, and a second native rebuild means ANGLE.** One rebuild is
//!   cheap insurance against a one-off (a GPU reset by another process, a
//!   sleep/wake). Two within a minute say the native driver cannot hold this
//!   scene at this load, which is the T480 failure, and ANGLE is the
//!   backend known to hold it. Staying on a native context that has died
//!   twice in a minute risks a show-long loop of black seconds.
//! - **`--gl native` never fails over.** A person who forced a backend
//!   chose it (to reproduce a bug, usually); the app keeps trying that
//!   backend, but stops at [`MAX_REBUILDS`] in a minute rather than
//!   thrashing the GPU for the rest of the night.
//! - **Giving up ends in the existing failure path.** The caller returns
//!   the reason as the app's failure, which `main` logs as a structured
//!   failure and shows in the startup-failure dialog: a clear message beats
//!   an endless black window, and the crash is not a native one.
//!
//! The policy is adjustable: the constants above are the whole of it.
//!
//! ## Time
//!
//! Every method takes `now` so tests control the clock. Nothing here reads
//! the system time.

use crate::onair::Shared;
use std::fmt;
use std::time::{Duration, Instant};
use strobe_gfx::gl::ResetStatus;
use strobe_gfx::{Backend, GlChoice};

/// Consecutive failed frames on one window that mean the context is gone.
pub const FAILED_FRAMES_BEFORE_REBUILD: u32 = 3;

/// How long a rebuild stays "recent": a second one on the same backend
/// inside this window is a repeat.
pub const REPEAT_WINDOW: Duration = Duration::from_secs(60);

/// Most rebuilds allowed inside [`REPEAT_WINDOW`], on any backend, before
/// the app gives up instead of thrashing.
pub const MAX_REBUILDS: usize = 4;

/// Attempts on ANGLE after a loss (the first and the retries) before
/// `--gl auto` falls over to native, or gives up if native already failed.
/// A removed Direct3D device can take a moment to come back (D984).
pub const ANGLE_ATTEMPTS: u32 = 3;

/// The pause before the first ANGLE rebuild after a loss: the driver is
/// still resetting when the loss is noticed.
pub const ANGLE_SETTLE: Duration = Duration::from_millis(250);

/// The pause before the second attempt on one backend; each further failure
/// doubles it, up to [`BACKOFF_CAP`].
pub const BACKOFF_BASE: Duration = Duration::from_millis(500);

/// The longest pause between two attempts.
pub const BACKOFF_CAP: Duration = Duration::from_secs(4);

/// The longest the reset status is polled in a healthy run: once a second.
/// It is a driver round trip, so it must not run every frame.
pub const RESET_POLL_PERIOD: Duration = Duration::from_secs(1);

/// Which of the app's two windows a failure was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The show.
    Output,
    /// The operator's window.
    Control,
}

impl Surface {
    fn index(self) -> usize {
        match self {
            Self::Output => 0,
            Self::Control => 1,
        }
    }
}

impl fmt::Display for Surface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Output => "output",
            Self::Control => "control",
        })
    }
}

/// Something that happened to the GL context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<'a> {
    /// `make_current` or the swap failed on `window`. `reset` is the
    /// driver's reset status when the caller could ask for it safely (the
    /// context was current), else `None`.
    Failed {
        /// Which window.
        window: Surface,
        /// The driver or glutin error text.
        error: &'a str,
        /// The reset status, if it was queried.
        reset: Option<ResetStatus>,
    },
    /// A health-check poll of the reset status, made while the context was
    /// current for `window`.
    Reset {
        /// Which window the poll ran for.
        window: Surface,
        /// The driver's answer.
        status: ResetStatus,
    },
    /// The GPU stopped working and the driver has not reported it
    /// ([`crate::gpuwatch`], D1170).
    Silent {
        /// Which window's surface it was noticed on.
        window: Surface,
        /// How it is known.
        evidence: &'a str,
    },
    /// `window` drew and swapped without error.
    Presented(Surface),
    /// A rebuild finished. `error` is `None` when `backend` is up.
    Rebuilt {
        /// The backend that was attempted.
        backend: Backend,
        /// Why it failed, if it did.
        error: Option<&'a str>,
    },
}

/// Why a rebuild was decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// The driver reported a reset.
    Reset {
        /// Which window it was noticed on.
        window: Surface,
        /// What the driver said.
        status: ResetStatus,
        /// The failed call that prompted the query, if there was one.
        error: Option<String>,
    },
    /// Consecutive failed frames on a window.
    FailedFrames {
        /// Which window.
        window: Surface,
        /// How many in a row.
        count: u32,
        /// The last error text.
        error: String,
    },
    /// The GPU stopped working and the driver did not report it (D1170).
    Silent {
        /// Which window's surface it was noticed on.
        window: Surface,
        /// How it is known.
        evidence: String,
    },
    /// The previous rebuild failed.
    FailedRebuild {
        /// The backend that would not start.
        backend: Backend,
        /// What it reported.
        error: String,
    },
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reset {
                window,
                status,
                error: None,
            } => write!(
                f,
                "the driver reported a reset on the {window} window ({status})"
            ),
            Self::Reset {
                window,
                status,
                error: Some(error),
            } => write!(
                f,
                "the driver reported a reset on the {window} window ({status}) after: {error}"
            ),
            Self::FailedFrames {
                window,
                count,
                error,
            } => write!(f, "{count} failed {window} frames in a row: {error}"),
            Self::Silent { evidence, .. } => f.write_str(evidence),
            Self::FailedRebuild { backend, error } => {
                write!(f, "rebuilding on {backend} failed: {error}")
            }
        }
    }
}

impl Cause {
    /// The window the loss was noticed on, if the cause names one.
    pub fn window(&self) -> Option<Surface> {
        match self {
            Self::Reset { window, .. }
            | Self::FailedFrames { window, .. }
            | Self::Silent { window, .. } => Some(*window),
            Self::FailedRebuild { .. } => None,
        }
    }

    /// The driver's reset status, if it was asked and said so.
    pub fn reset_status(&self) -> Option<ResetStatus> {
        match self {
            Self::Reset { status, .. } => Some(*status),
            Self::FailedFrames { .. } | Self::Silent { .. } | Self::FailedRebuild { .. } => None,
        }
    }

    /// The error text of the call that failed, if there was one.
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Reset { error, .. } => error.as_deref(),
            Self::FailedFrames { error, .. } | Self::FailedRebuild { error, .. } => Some(error),
            Self::Silent { .. } => None,
        }
    }
}

/// A rebuild to carry out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rebuild {
    /// The backend to build on.
    pub backend: Backend,
    /// Whether this switches backends (native to ANGLE).
    pub failover: bool,
    /// What led to it.
    pub cause: Cause,
    /// How long to wait before building: the driver needs a moment after a
    /// reset, and more after each failed attempt (D984).
    pub wait: Duration,
}

/// What the app should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to do.
    Continue,
    /// Skip this frame and try again on the next; not yet worth a rebuild.
    RetryNextFrame,
    /// Tear the context down and build another.
    Rebuild(Rebuild),
    /// Nothing more can be tried; the text says why.
    GiveUp(String),
}

/// A rebuild decided at some time, for the repeat rules.
#[derive(Debug, Clone, Copy)]
struct Decided {
    at: Instant,
    backend: Backend,
}

/// The policy's state.
#[derive(Debug, Clone)]
pub struct Recovery {
    /// Whether the person's `--gl` choice allows ANGLE (it is `auto`).
    allow_angle: bool,
    /// The backend in use.
    backend: Backend,
    /// Consecutive failed frames per window.
    failures: [u32; 2],
    /// Rebuilds decided inside [`REPEAT_WINDOW`].
    recent: Vec<Decided>,
    /// Failed rebuilds per backend (native, ANGLE) since the last one that
    /// came up.
    failed: [u32; 2],
    last_poll: Option<Instant>,
}

impl Recovery {
    /// A policy for a run that started on `backend` under `choice`.
    pub fn new(choice: GlChoice, backend: Backend) -> Self {
        Self {
            allow_angle: choice == GlChoice::Auto,
            backend,
            failures: [0; 2],
            recent: Vec::new(),
            failed: [0; 2],
            last_poll: None,
        }
    }

    /// The backend in use.
    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// Whether it is time for a health-check poll of the reset status:
    /// true at most once per [`RESET_POLL_PERIOD`].
    pub fn poll_due(&mut self, now: Instant) -> bool {
        let due = self
            .last_poll
            .is_none_or(|last| now.saturating_duration_since(last) >= RESET_POLL_PERIOD);
        if due {
            self.last_poll = Some(now);
        }
        due
    }

    /// Feeds one event and returns what to do about it.
    pub fn handle(&mut self, now: Instant, event: Event<'_>) -> Decision {
        match event {
            Event::Presented(window) => {
                self.failures[window.index()] = 0;
                Decision::Continue
            }
            Event::Failed {
                window,
                error,
                reset,
            } => {
                let count = &mut self.failures[window.index()];
                *count += 1;
                let count = *count;
                if let Some(status) = reset.filter(|status| status.is_reset()) {
                    let error = Some(error.to_string());
                    return self.rebuild(
                        now,
                        Cause::Reset {
                            window,
                            status,
                            error,
                        },
                    );
                }
                if count >= FAILED_FRAMES_BEFORE_REBUILD {
                    return self.rebuild(
                        now,
                        Cause::FailedFrames {
                            window,
                            count,
                            error: error.to_string(),
                        },
                    );
                }
                Decision::RetryNextFrame
            }
            Event::Reset { window, status } if status.is_reset() => self.rebuild(
                now,
                Cause::Reset {
                    window,
                    status,
                    error: None,
                },
            ),
            Event::Reset { .. } => Decision::Continue,
            Event::Silent { window, evidence } => self.rebuild(
                now,
                Cause::Silent {
                    window,
                    evidence: evidence.to_string(),
                },
            ),
            Event::Rebuilt {
                backend,
                error: None,
            } => {
                self.backend = backend;
                self.failures = [0; 2];
                self.failed = [0; 2];
                Decision::Continue
            }
            Event::Rebuilt {
                backend,
                error: Some(error),
            } => self.rebuild_failed(now, backend, error),
        }
    }

    /// Decides a rebuild after a loss was detected.
    fn rebuild(&mut self, now: Instant, cause: Cause) -> Decision {
        self.prune(now);
        let repeated = self.recent.iter().any(|d| d.backend == self.backend);
        if repeated && self.allow_angle && self.backend == Backend::Angle {
            return Decision::GiveUp(format!(
                "ANGLE lost the GL context twice within {} s; {cause}",
                REPEAT_WINDOW.as_secs()
            ));
        }
        let failover = repeated && self.allow_angle && self.backend == Backend::Native;
        let backend = if failover {
            Backend::Angle
        } else {
            self.backend
        };
        self.begin(now, backend, failover, cause)
    }

    /// Decides what follows a rebuild that did not come up.
    ///
    /// ANGLE gets [`ANGLE_ATTEMPTS`] tries, paused, because a removed
    /// Direct3D device needs a moment; then `--gl auto` falls over to
    /// native (unless native is what just failed) and otherwise gives up.
    fn rebuild_failed(&mut self, now: Instant, backend: Backend, error: &str) -> Decision {
        self.prune(now);
        let slot = backend_slot(backend);
        self.failed[slot] += 1;
        let failed = self.failed[slot];
        let cause = Cause::FailedRebuild {
            backend,
            error: error.to_string(),
        };
        if !self.allow_angle {
            // A forced backend is retried, within the limit.
            return self.begin(now, backend, false, cause);
        }
        match backend {
            Backend::Native => self.begin(now, Backend::Angle, true, cause),
            Backend::Angle if failed < ANGLE_ATTEMPTS => self.begin(now, backend, false, cause),
            Backend::Angle if self.failed[backend_slot(Backend::Native)] == 0 => {
                self.begin(now, Backend::Native, true, cause)
            }
            Backend::Angle => {
                Decision::GiveUp(format!("neither backend could be started again; {cause}"))
            }
        }
    }

    /// The pause before building `backend` for `cause`.
    fn wait_for(&self, backend: Backend, cause: &Cause) -> Duration {
        let failed = self.failed[backend_slot(backend)];
        if failed > 0 && matches!(cause, Cause::FailedRebuild { backend: b, .. } if *b == backend) {
            let doublings = failed.saturating_sub(1).min(16);
            return BACKOFF_BASE.saturating_mul(1 << doublings).min(BACKOFF_CAP);
        }
        match backend {
            Backend::Angle => ANGLE_SETTLE,
            Backend::Native => Duration::ZERO,
        }
    }

    /// Records and returns a rebuild, or gives up at the limit.
    fn begin(&mut self, now: Instant, backend: Backend, failover: bool, cause: Cause) -> Decision {
        if self.recent.len() >= MAX_REBUILDS {
            return Decision::GiveUp(format!(
                "{} rebuilds of the GL context within {} s; {cause}",
                self.recent.len(),
                REPEAT_WINDOW.as_secs()
            ));
        }
        self.recent.push(Decided { at: now, backend });
        let wait = self.wait_for(backend, &cause);
        Decision::Rebuild(Rebuild {
            backend,
            failover,
            cause,
            wait,
        })
    }

    fn prune(&mut self, now: Instant) {
        self.recent
            .retain(|d| now.saturating_duration_since(d.at) < REPEAT_WINDOW);
    }
}

/// Index of `backend` in the per-backend counters.
fn backend_slot(backend: Backend) -> usize {
    match backend {
        Backend::Native => 0,
        Backend::Angle => 1,
    }
}

/// The scenes a lost context is blamed on (R-11). Rebuilding the context
/// and reloading the same scene into it is right for a one-off (another
/// process reset the GPU), and a loop for a scene that causes the reset.
#[derive(Debug, Clone, Default)]
pub struct Culprits {
    /// Scenes whose play ended in a lost context, with how many times.
    lost: Vec<(String, u32)>,
    /// Recoveries blamed on scenes being prepared (D1060).
    prepare_losses: u32,
    /// Resets the driver called innocent that landed while a scene was being
    /// prepared (D1062).
    innocent_preparing: u32,
    /// Every loss at which a scene was the one in preparation, whatever the
    /// driver said about it (D1113).
    in_preparation: Vec<(String, u32)>,
    /// The scenes of each loss that had several suspects (D1115): nobody was
    /// blamed for it, but a scene that is alone at a later loss was in
    /// preparation at that one too.
    several: Vec<Vec<String>>,
    /// Losses that found several scenes on the output (D1175).
    shared: Shared,
}

/// What a loss with more than one scene on the output came to (D1175).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnAirBlame {
    /// Another program's reset, or nothing was on the output.
    Nobody,
    /// This scene has been at one loss too many: it is set aside.
    SetAside(String),
    /// It could be any of these.
    Several(Vec<String>),
}

impl Culprits {
    /// Losses of one scene after which it is not loaded again.
    pub const LOSSES_BEFORE_QUARANTINE: u32 = 2;

    /// Notes that the context was lost while `scene` played. Returns
    /// whether `scene` is now quarantined: the driver said its own work was
    /// the cause ([`ResetStatus::Guilty`]), or it has lost the context
    /// [`Self::LOSSES_BEFORE_QUARANTINE`] times. A loss the driver called
    /// innocent is another program's and is not counted (D1061, D1156).
    pub fn lost_while_playing(&mut self, scene: &str, status: Option<ResetStatus>) -> bool {
        if status == Some(ResetStatus::Innocent) {
            return self.quarantined(scene);
        }
        let at = match self.lost.iter().position(|(name, _)| name == scene) {
            Some(at) => at,
            None => {
                self.lost.push((scene.to_string(), 0));
                self.lost.len() - 1
            }
        };
        let Some((_, count)) = self.lost.get_mut(at) else {
            return false;
        };
        *count += 1;
        // Alone on the output now, and there at an earlier loss that could
        // not name one scene (D1175).
        if status == Some(ResetStatus::Guilty) || self.shared.against(scene) > 0 {
            *count = (*count).max(Self::LOSSES_BEFORE_QUARANTINE);
        }
        let out = *count >= Self::LOSSES_BEFORE_QUARANTINE;
        if out {
            self.shared.explained_by(scene);
        }
        out
    }

    /// The context was lost with every one of `on_air` on the output, each
    /// with its own clock (D1175). It is a suspicion against each, whatever the
    /// driver says: "guilty" is said of the program and not of a scene. The
    /// one that has been at a loss before is set aside. When that is several
    /// of them nobody is, and they are not mixed again
    /// ([`Self::kept_apart`]).
    pub fn lost_on_air(
        &mut self,
        on_air: &[(String, f32)],
        status: Option<ResetStatus>,
    ) -> OnAirBlame {
        if status == Some(ResetStatus::Innocent) || on_air.is_empty() {
            return OnAirBlame::Nobody;
        }
        let before: Vec<&str> = on_air
            .iter()
            .map(|(scene, _)| scene.as_str())
            .filter(|scene| {
                self.shared.against(scene) > 0 || self.lost.iter().any(|(name, _)| name == scene)
            })
            .collect();
        if let [one] = before.as_slice() {
            let one = (*one).to_string();
            match self.lost.iter_mut().find(|(name, _)| *name == one) {
                Some((_, count)) => *count = (*count).max(Self::LOSSES_BEFORE_QUARANTINE),
                None => self
                    .lost
                    .push((one.clone(), Self::LOSSES_BEFORE_QUARANTINE)),
            }
            self.shared.explained_by(&one);
            return OnAirBlame::SetAside(one);
        }
        self.shared.keep_apart(&before);
        self.shared.add(on_air);
        OnAirBlame::Several(on_air.iter().map(|(scene, _)| scene.clone()).collect())
    }

    /// Whether some scene is suspected of a loss it was not alone at, so that
    /// [`Self::survived`] has something to clear.
    #[must_use]
    pub fn suspects_on_air(&self) -> bool {
        self.shared.any()
    }

    /// `scene` was drawn with its clock at `clock` ([`Shared::survived`]).
    pub fn survived(&mut self, scene: &str, clock: f32) {
        self.shared.survived(scene, clock);
    }

    /// The pairs of scenes that are cut between and not mixed (D1175).
    #[must_use]
    pub fn kept_apart(&self) -> &[(String, String)] {
        self.shared.pairs()
    }

    /// Whether `one` and `other` are cut between and not mixed (D1175).
    #[must_use]
    pub fn apart(&self, one: &str, other: &str) -> bool {
        self.shared.apart(one, other)
    }

    /// Notes that the context was lost while `scene` was being prepared
    /// (D1060). The count is the one [`Self::lost_while_playing`] keeps, so
    /// a scene that lost the context once playing and once preparing has lost
    /// it twice. Returns the scene's losses so far.
    pub fn lost_while_preparing(&mut self, scene: &str, status: Option<ResetStatus>) -> u32 {
        self.prepare_losses += 1;
        let at = match self.lost.iter().position(|(name, _)| name == scene) {
            Some(at) => at,
            None => {
                self.lost.push((scene.to_string(), 0));
                self.lost.len() - 1
            }
        };
        let Some((_, count)) = self.lost.get_mut(at) else {
            return 0;
        };
        *count += 1;
        if status == Some(ResetStatus::Guilty) {
            *count = (*count).max(Self::LOSSES_BEFORE_QUARANTINE);
        }
        *count
    }

    /// Decides whom a lost context is blamed on. An innocent reset blames
    /// nobody, and counts only towards stopping the background preparation,
    /// so a driver that calls every reset innocent cannot make it loop
    /// (D1062). Otherwise the `suspect` being prepared if
    /// there is one ([`Preparing`]), which shields `playing`; else
    /// `playing`, by the R-11 rule (not counted while a playlist reloads,
    /// `playing_counts` false). A prepared scene is quarantined by a guilty
    /// reset or a second loss and is otherwise only deferred.
    pub fn blame(
        &mut self,
        suspect: Option<(Job, &str)>,
        playing: Option<&str>,
        playing_counts: bool,
        status: Option<ResetStatus>,
    ) -> Blame {
        if let Some((_, scene)) = suspect {
            self.note_in_preparation(scene);
        }
        if status == Some(ResetStatus::Innocent) {
            self.innocent_preparing += u32::from(suspect.is_some());
            return Blame::Innocent {
                preparing: suspect.map(|(job, scene)| (job, scene.to_string())),
            };
        }
        if let Some((job, scene)) = suspect {
            let losses = self.lost_while_preparing(scene, status);
            return Blame::Prepared {
                scene: scene.to_string(),
                job,
                losses,
                driver: status == Some(ResetStatus::Guilty),
                quarantined: losses >= Self::LOSSES_BEFORE_QUARANTINE,
            };
        }
        match playing {
            Some(scene) if playing_counts => Blame::Playing {
                quarantined: self.lost_while_playing(scene, status),
            },
            Some(_) => Blame::Playing { quarantined: false },
            None => Blame::Nobody,
        }
    }

    /// A loss with `stuck` as the scene the GPU was stuck on, found by the
    /// order of the fences ([`Preparing::stuck`]). Work that never finished
    /// is evidence on its own, so it is quarantined at once, as a driver's
    /// "guilty" would, and not reloaded to hang again; an "innocent" status
    /// still blames nobody (D1125).
    pub fn blame_stuck(
        &mut self,
        stuck: (Job, &str),
        playing: Option<&str>,
        playing_counts: bool,
        status: Option<ResetStatus>,
    ) -> Blame {
        match self.blame(Some(stuck), playing, playing_counts, status) {
            Blame::Prepared {
                scene,
                job,
                losses,
                driver,
                ..
            } => Blame::Prepared {
                scene,
                job,
                losses,
                driver,
                quarantined: true,
            },
            other @ (Blame::Innocent { .. }
            | Blame::Several { .. }
            | Blame::Playing { .. }
            | Blame::Nobody) => other,
        }
    }

    /// [`Self::blame`] with every scene that may have caused the loss
    /// ([`Preparing::suspects`]). One is the suspect as before; none leaves
    /// the playing scene as the suspect. With several nobody is blamed,
    /// quarantined or left out for this loss, the loss still counts towards
    /// the totals of D1062, and preparation goes one scene at a time for the
    /// rest of the run ([`Self::one_at_a_time`]), so that the next loss names
    /// one scene (D1115).
    pub fn blame_among(
        &mut self,
        suspects: &[(Job, &str)],
        playing: Option<&str>,
        playing_counts: bool,
        status: Option<ResetStatus>,
    ) -> Blame {
        match suspects {
            [] => self.blame(None, playing, playing_counts, status),
            [one] => self.blame(Some(*one), playing, playing_counts, status),
            several => {
                if status == Some(ResetStatus::Innocent) {
                    self.innocent_preparing += 1;
                } else {
                    self.prepare_losses += 1;
                }
                self.several
                    .push(several.iter().map(|(_, scene)| scene.to_string()).collect());
                Blame::Several {
                    scenes: several
                        .iter()
                        .map(|(job, scene)| (*job, scene.to_string()))
                        .collect(),
                }
            }
        }
    }

    /// Whether a loss had several suspects, so preparation goes one scene at
    /// a time for the rest of the run (D1115).
    #[must_use]
    pub fn one_at_a_time(&self) -> bool {
        !self.several.is_empty()
    }

    /// Counts one more loss at which `scene` was in preparation, and one for
    /// each earlier loss with several suspects that it was among.
    fn note_in_preparation(&mut self, scene: &str) {
        let among = u32::try_from(
            self.several
                .iter()
                .filter(|set| set.iter().any(|name| name == scene))
                .count(),
        )
        .unwrap_or(u32::MAX);
        match self
            .in_preparation
            .iter_mut()
            .find(|(name, _)| name == scene)
        {
            Some((_, count)) => *count += 1 + among,
            None => self.in_preparation.push((scene.to_string(), 1 + among)),
        }
    }

    /// Whether `scene` is left out for the run: it was the scene in
    /// preparation (being prepared, loaded for a cue or by hand, or just so)
    /// at [`SCENE_PREPARATION_LIMIT`] losses, whatever the driver said. It is
    /// neither blamed nor quarantined, and nothing is saved (D1113).
    #[must_use]
    pub fn left_out(&self, scene: &str) -> bool {
        self.in_preparation
            .iter()
            .any(|(name, count)| name == scene && *count >= SCENE_PREPARATION_LIMIT)
    }

    /// Whether preparing scenes in the background stops for the run: it has
    /// caused [`PREPARE_LOSS_LIMIT`] recoveries, or [`INNOCENT_LIMIT`]
    /// innocent resets landed during it.
    #[must_use]
    pub fn prepare_stopped(&self) -> bool {
        self.prepare_losses >= PREPARE_LOSS_LIMIT || self.innocent_preparing >= INNOCENT_LIMIT
    }

    /// Recoveries blamed on preparation so far.
    #[must_use]
    pub fn prepare_losses(&self) -> u32 {
        self.prepare_losses
    }

    /// Whether `scene` has lost the context enough times to stay unloaded.
    #[must_use]
    pub fn quarantined(&self, scene: &str) -> bool {
        self.lost
            .iter()
            .any(|(name, count)| name == scene && *count >= Self::LOSSES_BEFORE_QUARANTINE)
    }
}

/// The scene a playlist's live cue is playing and the output frame it began
/// at, for [`Preparing::suspects_while_playing`] (D1125). The app notes a cue
/// when it has been drawn once, so a hang inside the cue's first frame finds
/// nothing noted: the live cue comes from the show's clock and counts as
/// begun now, so every earlier preparation of that scene is behind it.
#[must_use]
pub fn playing_cue(
    live: Option<&str>,
    noted: Option<(&str, u64)>,
    now_frame: u64,
) -> Option<(String, u64)> {
    let live = live?;
    Some(match noted {
        Some((name, frame)) if name == live => (name.to_string(), frame),
        Some(_) | None => (live.to_string(), now_frame),
    })
}

/// The `preparing` detail of a context-lost report: the playing cue's scene
/// first, as playing, then each scene still being prepared or in flight.
/// `None` when there is nothing to say (D1125).
#[must_use]
pub fn loss_cause_text(
    suspects: &[(Job, &str)],
    playing: Option<&str>,
    stuck: bool,
) -> Option<String> {
    let mut parts: Vec<String> = playing
        .map(|name| format!("{name} (playing)"))
        .into_iter()
        .collect();
    parts.extend(suspects.iter().map(|(job, name)| {
        if stuck {
            format!(
                "{name} (being {}; first in the GPU's queue and never finished)",
                job.doing()
            )
        } else {
            format!("{name} (being {})", job.doing())
        }
    }));
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The background jobs that put a scene on the GPU without playing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// The library prerender (D542).
    Prerender,
    /// The thumbnail pass (D547).
    Thumbnail,
    /// A playlist's precompile (D151).
    Playlist,
    /// A scene loaded to play: asked for by hand, a cue's turn, a staged
    /// cue, the next cue's warm-up, a restored session or the one named at
    /// start-up (D1113).
    Load,
}

impl Job {
    /// What was being done, for "while it was being ...".
    #[must_use]
    pub fn doing(self) -> &'static str {
        match self {
            Self::Prerender => "prepared in the background",
            Self::Thumbnail => "rendered for its thumbnail",
            Self::Playlist => "compiled for a playlist",
            Self::Load => "loaded",
        }
    }
}

/// Presented output frames after a scene's last preparation work during
/// which it is still a suspect: a driver queues up to three frames ahead, so
/// a draw that hangs or resets the GPU is often noticed by a call a few
/// frames later (D1060).
pub const IN_FLIGHT_FRAMES: u64 = 3;

/// The same in time, for an output that presents nothing (hidden, or held
/// by a blocked call): past this the suspicion is dropped.
pub const IN_FLIGHT_TIME: Duration = Duration::from_secs(3);

/// Prepare-caused recoveries after which preparing stops for the run.
pub const PREPARE_LOSS_LIMIT: u32 = 3;

/// Innocent resets during preparation after which it stops for the run. No
/// scene is skipped for one, so the same scene can meet the next; and two
/// losses already move the output to the other backend, where one or two more
/// within a minute end the output for good. The second is the last that can
/// be afforded (D1062).
pub const INNOCENT_LIMIT: u32 = 2;

/// Losses at which the same scene was in preparation, after which it is left
/// out for the run, whatever the driver said about them. Two: the first may
/// be a coincidence, and the output survives only four rebuilds in a minute
/// ([`MAX_REBUILDS`]), the second of which already moves it to the other
/// backend, so a third loss on one scene would spend half of what is left on
/// a scene that has shown what it does. It equals [`INNOCENT_LIMIT`] on
/// purpose: both say "the second time at the same place" (D1113).
pub const SCENE_PREPARATION_LIMIT: u32 = 2;

/// A scene that finished its preparation work.
#[derive(Debug, Clone)]
struct Finished {
    job: Job,
    scene: String,
    frame: u64,
    at: Instant,
    /// A fence was queued after its work: it stays a suspect until the GPU
    /// has finished that work and a healthy status was read after (D1116).
    fenced: bool,
    /// A scene was drawing to the output when the fence was queued, so its
    /// frames, which no fence follows, were in the queue before this work
    /// (D1156).
    behind_a_show: bool,
    /// The GPU finished the work before its fence.
    work_done: bool,
    /// When the fence was seen signalled, so a log can say how long the GPU
    /// took ([`Preparing::healthy`]).
    done_at: Option<Instant>,
}

/// Which scene the app was preparing, so a lost context is blamed on the work
/// that was under way and not on the scene that happens to be playing (D1060).
///
/// **The rule (D1115, D1116).** When the context is lost the suspects are every
/// scene prepared since the GPU finished its work and the driver's reset
/// status was read healthy: normally one, because the app fences each
/// preparation and reads the status where it can, and
/// several only when the loss is seen late. One suspect is blamed as below;
/// several blame nobody ([`Culprits::blame_among`]). The older rule, for one:
///
/// 1. the scene whose preparation is under way (being linked, finished,
///    primed, drawn for the first time, or rendered for its thumbnail); with
///    several, the one that began first, which has held the driver longest;
/// 2. else the scene whose preparation work ended within the last
///    [`IN_FLIGHT_FRAMES`] presented frames and [`IN_FLIGHT_TIME`], because
///    its GPU work may still have been in flight;
/// 3. else nobody: the playing scene is blamed, as before (R-11).
///
/// A suspect shields the playing scene: with both plausible, work nobody
/// was watching is the likelier cause, and quarantining the scene the
/// audience is watching on a guess is the costlier mistake. If the playing
/// scene was the cause after all, the loss repeats with nothing being
/// prepared (the suspect is skipped from then on) and it is blamed then.
#[derive(Debug, Default)]
pub struct Preparing {
    /// Preparations under way, in the order they began.
    under_way: Vec<(Job, String)>,
    /// Every one that ended since the context was last read healthy
    /// ([`Self::healthy`]), oldest first (D1115).
    finished: Vec<Finished>,
    /// What the session context says now, so it is written on change only.
    published: Option<String>,
    published_too: String,
    /// The scene found stuck while its fence was pending and nothing had
    /// been reset yet ([`Self::latch_stuck`]): kept until it is cleared, so
    /// that what the fences read after a reset cannot undo it (D1125).
    latched: Option<(Job, String)>,
}

impl Preparing {
    /// `scene`'s preparation for `job` begins.
    pub fn begin(&mut self, job: Job, scene: &str) {
        if !self.under_way.iter().any(|(j, s)| *j == job && s == scene) {
            self.under_way.push((job, scene.to_string()));
        }
    }

    /// `scene`'s preparation for `job` ends, with its GPU work possibly
    /// still in flight. Works for a scene that never began (a blocking
    /// compile is one call).
    pub fn end(&mut self, job: Job, scene: &str, frame: u64, now: Instant) {
        self.under_way.retain(|(j, s)| !(*j == job && s == scene));
        self.finished.retain(|f| f.scene != scene);
        if self.latched.as_ref().is_some_and(|(_, name)| name == scene) {
            self.latched = None;
        }
        self.finished.push(Finished {
            job,
            scene: scene.to_string(),
            frame,
            at: now,
            fenced: false,
            behind_a_show: false,
            work_done: false,
            done_at: None,
        });
    }

    /// A fence was queued after `scene`'s finished work: the scene is a
    /// suspect until the GPU is done with that work and the status is read
    /// healthy ([`Self::work_done`], [`Self::healthy`]), however long that
    /// takes and however few frames go by (D1116). Without one the window of
    /// [`IN_FLIGHT_FRAMES`] and [`IN_FLIGHT_TIME`] is the bound.
    /// `behind_a_show` is whether a scene was drawing to the output then: the
    /// fence waits for that scene's frames too ([`Self::stuck`], D1156).
    pub fn fenced(&mut self, scene: &str, behind_a_show: bool) {
        if let Some(f) = self.finished.iter_mut().find(|f| f.scene == scene) {
            f.fenced = true;
            f.behind_a_show = behind_a_show;
        }
    }

    /// The fence after `scene`'s work signalled: the GPU has finished it.
    pub fn work_done(&mut self, scene: &str) {
        if let Some(f) = self.finished.iter_mut().find(|f| f.scene == scene) {
            f.work_done = true;
            f.done_at = Some(Instant::now());
        }
    }

    /// The fence could not say (a lost context): back to the window.
    pub fn unfence(&mut self, scene: &str) {
        if let Some(f) = self.finished.iter_mut().find(|f| f.scene == scene) {
            f.fenced = false;
        }
    }

    /// The driver's reset status was read and said the context is fine: the
    /// scenes whose work the GPU has finished stop being suspects. Those
    /// whose work is still pending stay, and so does what is under way.
    /// Returns the ones cleared, each with how long its fence took from the
    /// end of its preparation, for a log line (nothing for a scene that was
    /// never fenced).
    pub fn healthy(&mut self) -> Vec<(String, Duration)> {
        let mut cleared = Vec::new();
        if let Some((_, scene)) = &self.latched
            && self
                .finished
                .iter()
                .any(|f| &f.scene == scene && f.work_done)
        {
            self.latched = None;
        }
        self.finished.retain(|f| {
            if f.work_done {
                let took = f
                    .done_at
                    .map_or(Duration::ZERO, |done| done.saturating_duration_since(f.at));
                cleared.push((f.scene.clone(), took));
            }
            !f.work_done
        });
        cleared
    }

    /// Whether any finished scene still waits for its fence.
    #[must_use]
    pub fn awaiting_gpu(&self) -> bool {
        self.finished.iter().any(|f| f.fenced && !f.work_done)
    }

    /// Whether `scene`'s preparation for `job` is under way.
    #[must_use]
    pub fn is_under_way(&self, job: Job, scene: &str) -> bool {
        self.under_way.iter().any(|(j, s)| *j == job && s == scene)
    }

    /// Whether `job` has a preparation under way.
    #[must_use]
    pub fn works_on(&self, job: Job) -> bool {
        self.under_way.iter().any(|(j, _)| *j == job)
    }

    /// Whether any preparation is under way or still a suspect: the next one
    /// waits for this to clear when preparing goes one scene at a time.
    #[must_use]
    pub fn busy(&self, frame: u64, now: Instant) -> bool {
        !self.suspects(frame, now).is_empty()
    }

    /// Whether a preparation of another job than `job` is under way.
    #[must_use]
    pub fn busy_besides(&self, job: Job) -> bool {
        self.under_way.iter().any(|(j, _)| *j != job)
    }

    /// Ends whatever `job` has under way.
    pub fn end_job(&mut self, job: Job, frame: u64, now: Instant) {
        let ended: Vec<String> = self
            .under_way
            .iter()
            .filter(|(j, _)| *j == job)
            .map(|(_, scene)| scene.clone())
            .collect();
        for scene in ended {
            self.end(job, &scene, frame, now);
        }
    }

    /// Makes `job`'s preparations under way exactly `names` (a driver that
    /// compiles in the background holds several): the others end.
    pub fn sync(&mut self, job: Job, names: &[&str], frame: u64, now: Instant) {
        let gone: Vec<String> = self
            .under_way
            .iter()
            .filter(|(j, s)| *j == job && !names.contains(&s.as_str()))
            .map(|(_, s)| s.clone())
            .collect();
        for scene in gone {
            self.end(job, &scene, frame, now);
        }
        for name in names {
            self.begin(job, name);
        }
    }

    /// Forgets everything: the context and what was bound to it are gone.
    pub fn clear(&mut self) {
        self.under_way.clear();
        self.finished.clear();
        self.latched = None;
    }

    /// The scene a context lost now is blamed on, and the job it was in.
    #[must_use]
    ///
    /// The first of [`Self::suspects`] (what is under way, else the latest
    /// finished): enough to name a scene in the session context and the log.
    /// The blame uses all of them.
    pub fn suspect(&self, frame: u64, now: Instant) -> Option<(Job, &str)> {
        let suspects = self.suspects(frame, now);
        suspects
            .iter()
            .find(|(job, scene)| self.is_under_way(*job, scene))
            .or_else(|| suspects.last())
            .copied()
    }

    /// Every scene a loss now may be blamed on: those under way, and those
    /// that ended since the context was last read healthy, within
    /// [`IN_FLIGHT_FRAMES`] and [`IN_FLIGHT_TIME`] of now (D1115). Where the
    /// reset status is read after each preparation this is normally one.
    #[must_use]
    pub fn suspects(&self, frame: u64, now: Instant) -> Vec<(Job, &str)> {
        let mut found: Vec<(Job, &str)> = self
            .finished
            .iter()
            .filter(|f| {
                f.fenced
                    || (frame.saturating_sub(f.frame) <= IN_FLIGHT_FRAMES
                        && now.saturating_duration_since(f.at) <= IN_FLIGHT_TIME)
            })
            .map(|f| (f.job, f.scene.as_str()))
            .collect();
        for (job, scene) in &self.under_way {
            if !found.iter().any(|(_, name)| name == scene) {
                found.push((*job, scene.as_str()));
            }
        }
        found
    }

    /// The scene whose work the GPU is stuck on, when fences give an order:
    /// the earliest one whose fence has not signalled. A GPU runs one queue
    /// in order, so every later fence is only waiting behind it and says
    /// nothing, and the earlier ones that signalled are cleared (D1125).
    /// `None` when no fence is pending (nothing is known, or the GPU had
    /// finished everything), and for a scene that was never fenced.
    ///
    /// Nor when that scene was prepared behind a playing one: the playing
    /// scene's frames went into the same queue before it and nothing fences
    /// them, so a pending fence is as well explained by a hang in what the
    /// audience is watching. Quarantining on it set healthy scenes aside, one
    /// a loss, and let the one that hung be loaded again (D1156). The scene
    /// is then one of the ordinary suspects.
    #[must_use]
    pub fn stuck(&self) -> Option<(Job, &str)> {
        if let Some((job, scene)) = &self.latched {
            return Some((*job, scene.as_str()));
        }
        self.finished
            .iter()
            .find(|f| f.fenced && !f.work_done)
            .filter(|f| !f.behind_a_show)
            .map(|f| (f.job, f.scene.as_str()))
    }

    /// Remembers the scene that is stuck now, if any: the verdict stands
    /// until that scene's work is read healthy, whatever a fence says after a
    /// reset. Returns it.
    pub fn latch_stuck(&mut self) -> Option<(Job, String)> {
        if self.latched.is_none() {
            self.latched = self.stuck().map(|(job, scene)| (job, scene.to_string()));
        }
        self.latched.clone()
    }

    /// [`Self::suspects`] for a loss while a scene is playing: `playing` is
    /// the scene whose cue has begun to draw at full size and the output
    /// frame it began at. That scene's own preparation ended before its first
    /// draw, and the work that has been going on since is the draw's, so it
    /// is not a preparation suspect any more: a loss is the playing scene's
    /// (the second item is whether it began, so that it is counted even
    /// when other scenes are still in flight, D1125). A scene prepared again
    /// after it began (a later entry) stays.
    #[must_use]
    pub fn suspects_while_playing(
        &self,
        frame: u64,
        now: Instant,
        playing: Option<(&str, u64)>,
    ) -> (Vec<(Job, &str)>, bool) {
        let mut found = self.suspects(frame, now);
        let Some((name, began)) = playing else {
            return (found, false);
        };
        found.retain(|(_, scene)| {
            *scene != name
                || self.is_under_way_any(scene)
                || self
                    .finished
                    .iter()
                    .any(|f| f.scene == name && f.frame > began)
        });
        (found, true)
    }

    /// Whether `scene` is under way for any job.
    fn is_under_way_any(&self, scene: &str) -> bool {
        self.under_way.iter().any(|(_, s)| s == scene)
    }

    /// The suspects beside the one [`Self::publish`] names, when they differ from
    /// what was last given out. With one suspect or none it allocates nothing.
    pub fn publish_too(&mut self, frame: u64, now: Instant) -> Option<&str> {
        let suspects = self.suspects(frame, now);
        let too = if suspects.len() > 1 {
            others(&suspects, self.published.as_deref())
        } else {
            String::new()
        };
        if too == self.published_too {
            return None;
        }
        self.published_too = too;
        Some(&self.published_too)
    }

    /// The suspect's name when it differs from what the session context
    /// last got, so the context is written when it changes and not every
    /// frame: `Some(None)` clears it.
    pub fn publish(&mut self, frame: u64, now: Instant) -> Option<Option<String>> {
        let current = self.suspect(frame, now).map(|(_, scene)| scene);
        if current == self.published.as_deref() {
            return None;
        }
        self.published = current.map(str::to_string);
        Some(self.published.clone())
    }
}

/// Every suspect but `first`, a line each, for a freeze to name them all.
#[must_use]
pub fn others(suspects: &[(Job, &str)], first: Option<&str>) -> String {
    suspects
        .iter()
        .map(|(_, scene)| *scene)
        .filter(|scene| Some(*scene) != first)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whom a lost context is blamed on (D1060).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blame {
    /// The scene being prepared (or just prepared, work possibly in
    /// flight), which has now been blamed `losses` times; `driver` is set
    /// when the driver itself said the work was the cause.
    Prepared {
        /// The scene.
        scene: String,
        /// What it was doing.
        job: Job,
        /// Losses blamed on it, this one included.
        losses: u32,
        /// The driver answered "guilty".
        driver: bool,
        /// Whether it is now quarantined (guilty, or a second loss,
        /// playing and preparing counted together); if not it is only
        /// deferred, left alone by background preparation (D1061).
        quarantined: bool,
    },
    /// The driver said another context caused the reset: nobody is blamed,
    /// neither the scene being prepared nor the one playing, and nothing is
    /// counted against either (D1061).
    Innocent {
        /// The scene being prepared or loaded, if there was one, and what it
        /// was doing. It counts towards [`INNOCENT_LIMIT`] and
        /// [`SCENE_PREPARATION_LIMIT`] and nothing else.
        preparing: Option<(Job, String)>,
    },
    /// Several scenes were prepared since the context was last known to be
    /// healthy, so the loss cannot name one: nobody is blamed (D1115).
    Several {
        /// Every one of them, in the order they were prepared.
        scenes: Vec<(Job, String)>,
    },
    /// The scene playing; `quarantined` is the R-11 verdict.
    Playing {
        /// Whether it is not loaded into the new context.
        quarantined: bool,
    },
    /// Nothing was playing and nothing was being prepared.
    Nobody,
}

/// Whether a scene that was still being loaded when the context was lost is
/// asked for again in the new one (D1205): somebody wanted it. Not when the
/// loss was put down to it, nor when it is `out` for the run.
#[must_use]
pub fn ask_again(loading: &str, blame: &Blame, out: bool) -> bool {
    !out && !matches!(blame, Blame::Prepared { scene, .. } if scene == loading)
}

/// The scene a recovery puts on the output when it does not load the one
/// that was playing again (left out, quarantined or blamed as the
/// culprit): the scene that was on the output before it in this run, one
/// step back (D1114). `None` is black, as before.
///
/// - `playing_back` is whether the playing scene was loaded again.
/// - `playlist` is whether a show was running: its clock decides what plays.
/// - `earlier` is the scene replaced by the last load, if there was one.
/// - `unusable` says whether a scene is left out, quarantined or failed.
#[must_use]
pub fn back_to(
    playing_back: bool,
    playlist: bool,
    earlier: Option<&str>,
    unusable: impl Fn(&str) -> bool,
) -> Option<&str> {
    if playing_back || playlist {
        return None;
    }
    earlier.filter(|name| !unusable(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    const ERROR: &str = "make current: [6] The handle is invalid. (os error 6)";

    fn auto(backend: Backend) -> (Recovery, Instant) {
        (Recovery::new(GlChoice::Auto, backend), Instant::now())
    }

    fn forced(backend: Backend) -> (Recovery, Instant) {
        (
            Recovery::new(GlChoice::Only(backend), backend),
            Instant::now(),
        )
    }

    fn fail(window: Surface) -> Event<'static> {
        Event::Failed {
            window,
            error: ERROR,
            reset: None,
        }
    }

    /// A health-check poll of the output window's reset status.
    fn poll(status: ResetStatus) -> Event<'static> {
        Event::Reset {
            window: Surface::Output,
            status,
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// Fails the output until the policy decides something other than a
    /// retry, returning that decision.
    fn lose(policy: &mut Recovery, now: Instant) -> Decision {
        for _ in 0..FAILED_FRAMES_BEFORE_REBUILD {
            let decision = policy.handle(now, fail(Surface::Output));
            if decision != Decision::RetryNextFrame {
                return decision;
            }
        }
        Decision::RetryNextFrame
    }

    fn rebuild_of(decision: Decision) -> Result<Rebuild> {
        match decision {
            Decision::Rebuild(rebuild) => Ok(rebuild),
            Decision::Continue | Decision::RetryNextFrame | Decision::GiveUp(_) => {
                Err(anyhow!("expected a rebuild, got {decision:?}"))
            }
        }
    }

    fn done(policy: &mut Recovery, now: Instant, backend: Backend) {
        let decision = policy.handle(
            now,
            Event::Rebuilt {
                backend,
                error: None,
            },
        );
        assert_eq!(decision, Decision::Continue, "a rebuild that came up");
    }

    #[test]
    fn a_presented_frame_costs_nothing() {
        let (mut policy, now) = auto(Backend::Native);
        assert_eq!(
            policy.handle(now, Event::Presented(Surface::Output)),
            Decision::Continue,
            "healthy"
        );
    }

    #[test]
    fn one_and_two_failed_frames_are_retried_and_the_third_rebuilds() -> Result<()> {
        let (mut policy, now) = auto(Backend::Native);
        assert_eq!(
            policy.handle(now, fail(Surface::Output)),
            Decision::RetryNextFrame,
            "first"
        );
        assert_eq!(
            policy.handle(now, fail(Surface::Output)),
            Decision::RetryNextFrame,
            "second"
        );
        let rebuild = rebuild_of(policy.handle(now, fail(Surface::Output)))?;
        assert_eq!(rebuild.backend, Backend::Native, "same backend first");
        assert!(!rebuild.failover, "not a fail-over");
        assert_eq!(
            rebuild.cause,
            Cause::FailedFrames {
                window: Surface::Output,
                count: 3,
                error: ERROR.to_string()
            },
            "the cause names the window, the count and the error"
        );
        Ok(())
    }

    #[test]
    fn a_good_frame_between_failures_starts_the_count_again() {
        let (mut policy, now) = auto(Backend::Native);
        for _ in 0..2 {
            policy.handle(now, fail(Surface::Output));
        }
        policy.handle(now, Event::Presented(Surface::Output));
        for round in 0..2 {
            assert_eq!(
                policy.handle(now, fail(Surface::Output)),
                Decision::RetryNextFrame,
                "failure {round} after the good frame"
            );
        }
    }

    #[test]
    fn the_windows_are_counted_separately() {
        let (mut policy, now) = auto(Backend::Native);
        for _ in 0..2 {
            policy.handle(now, fail(Surface::Output));
            policy.handle(now, fail(Surface::Control));
        }
        // Two each: neither window has three, and a good control frame
        // forgets only the control window's failures.
        policy.handle(now, Event::Presented(Surface::Control));
        assert!(
            matches!(
                policy.handle(now, fail(Surface::Output)),
                Decision::Rebuild(_)
            ),
            "the output's own third failure rebuilds"
        );
    }

    #[test]
    fn a_driver_reset_rebuilds_at_once() -> Result<()> {
        for status in [
            ResetStatus::Guilty,
            ResetStatus::Innocent,
            ResetStatus::Unknown,
        ] {
            let (mut policy, now) = auto(Backend::Native);
            let rebuild = rebuild_of(policy.handle(now, poll(status)))?;
            assert_eq!(
                rebuild.cause,
                Cause::Reset {
                    window: Surface::Output,
                    status,
                    error: None
                },
                "{status}"
            );
        }
        Ok(())
    }

    #[test]
    fn no_error_and_unsupported_are_not_a_loss() {
        let (mut policy, now) = auto(Backend::Native);
        for status in [ResetStatus::NoError, ResetStatus::Unsupported] {
            assert_eq!(
                policy.handle(now, poll(status)),
                Decision::Continue,
                "{status}"
            );
        }
    }

    #[test]
    fn a_failure_with_a_reset_status_does_not_wait_for_three() -> Result<()> {
        let (mut policy, now) = auto(Backend::Native);
        let rebuild = rebuild_of(policy.handle(
            now,
            Event::Failed {
                window: Surface::Output,
                error: "swap buffers: lost",
                reset: Some(ResetStatus::Innocent),
            },
        ))?;
        assert_eq!(
            rebuild.cause,
            Cause::Reset {
                window: Surface::Output,
                status: ResetStatus::Innocent,
                error: Some("swap buffers: lost".to_string())
            },
            "the cause keeps the failed call that prompted the query"
        );
        Ok(())
    }

    #[test]
    fn a_silent_loss_rebuilds_at_once_and_blames_the_playing_scene_by_the_second() -> Result<()> {
        let start = Instant::now();
        let mut recovery = Recovery::new(GlChoice::Auto, Backend::Native);
        let mut culprits = Culprits::default();
        for (after, backend, quarantined) in
            [(0, Backend::Native, false), (20, Backend::Angle, true)]
        {
            let decision = recovery.handle(
                start + Duration::from_secs(after),
                Event::Silent {
                    window: Surface::Control,
                    evidence: "the GPU has finished nothing for 8 s",
                },
            );
            let Decision::Rebuild(rebuild) = decision else {
                anyhow::bail!("a rebuild, not {decision:?}");
            };
            assert_eq!(rebuild.backend, backend, "the loss at {after} s");
            assert_eq!(
                rebuild.cause.reset_status(),
                None,
                "the driver said nothing"
            );
            assert_eq!(
                rebuild.cause.window(),
                Some(Surface::Control),
                "where it was noticed"
            );
            assert_eq!(
                culprits.blame(None, Some("hangs"), true, rebuild.cause.reset_status()),
                Blame::Playing { quarantined },
                "as a loss with no status always is (D1061)"
            );
        }
        Ok(())
    }

    #[test]
    fn a_failure_with_a_clean_reset_status_still_counts_frames() {
        let (mut policy, now) = auto(Backend::Native);
        let decision = policy.handle(
            now,
            Event::Failed {
                window: Surface::Output,
                error: "swap buffers: busy",
                reset: Some(ResetStatus::NoError),
            },
        );
        assert_eq!(decision, Decision::RetryNextFrame, "one failure, no reset");
    }

    #[test]
    fn the_second_native_rebuild_within_a_minute_fails_over_to_angle() -> Result<()> {
        let (mut policy, start) = auto(Backend::Native);
        let first = rebuild_of(lose(&mut policy, start))?;
        assert_eq!(first.backend, Backend::Native, "first loss stays native");
        done(&mut policy, start, Backend::Native);

        let second = rebuild_of(lose(&mut policy, start + secs(30)))?;
        assert_eq!(second.backend, Backend::Angle, "second loss goes to ANGLE");
        assert!(second.failover, "flagged as a fail-over");
        Ok(())
    }

    #[test]
    fn a_native_rebuild_after_the_window_is_a_fresh_start() -> Result<()> {
        let (mut policy, start) = auto(Backend::Native);
        rebuild_of(lose(&mut policy, start))?;
        done(&mut policy, start, Backend::Native);
        let later = rebuild_of(lose(&mut policy, start + REPEAT_WINDOW + secs(1)))?;
        assert_eq!(later.backend, Backend::Native, "61 s later is not a repeat");
        assert!(!later.failover, "no fail-over");
        Ok(())
    }

    #[test]
    fn a_native_rebuild_that_fails_falls_over_to_angle() -> Result<()> {
        let (mut policy, now) = auto(Backend::Native);
        rebuild_of(lose(&mut policy, now))?;
        let next = rebuild_of(policy.handle(
            now,
            Event::Rebuilt {
                backend: Backend::Native,
                error: Some("context: out of memory"),
            },
        ))?;
        assert_eq!(next.backend, Backend::Angle, "ANGLE next");
        assert!(next.failover, "a fail-over");
        assert_eq!(
            next.cause,
            Cause::FailedRebuild {
                backend: Backend::Native,
                error: "context: out of memory".to_string()
            },
            "the cause is the failed rebuild"
        );
        done(&mut policy, now, Backend::Angle);
        assert_eq!(policy.backend(), Backend::Angle, "now on ANGLE");
        Ok(())
    }

    /// A failed rebuild on `backend`.
    fn failed(backend: Backend) -> Event<'static> {
        Event::Rebuilt {
            backend,
            error: Some("configs: argument does not name a valid config"),
        }
    }

    #[test]
    fn if_native_and_angle_both_stay_down_the_policy_gives_up() -> Result<()> {
        let (mut policy, now) = auto(Backend::Native);
        rebuild_of(lose(&mut policy, now))?;
        rebuild_of(policy.handle(now, failed(Backend::Native)))?;
        // ANGLE is tried ANGLE_ATTEMPTS times, then there is nowhere left.
        for attempt in 1..ANGLE_ATTEMPTS {
            let retry = rebuild_of(policy.handle(now, failed(Backend::Angle)))?;
            assert_eq!(retry.backend, Backend::Angle, "ANGLE retry {attempt}");
        }
        let decision = policy.handle(now, failed(Backend::Angle));
        match decision {
            Decision::GiveUp(reason) => {
                assert!(reason.contains("valid config"), "reason: {reason}");
            }
            Decision::Continue | Decision::RetryNextFrame | Decision::Rebuild(_) => {
                return Err(anyhow!("expected GiveUp, got {decision:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn angle_that_stays_down_falls_over_to_native_after_its_attempts() -> Result<()> {
        let (mut policy, now) = auto(Backend::Angle);
        let first = rebuild_of(lose(&mut policy, now))?;
        assert_eq!(first.backend, Backend::Angle, "ANGLE first");
        for attempt in 1..ANGLE_ATTEMPTS {
            let retry = rebuild_of(policy.handle(now, failed(Backend::Angle)))?;
            assert_eq!(retry.backend, Backend::Angle, "ANGLE retry {attempt}");
            assert!(!retry.failover, "a retry is not a fail-over");
        }
        let over = rebuild_of(policy.handle(now, failed(Backend::Angle)))?;
        assert_eq!(over.backend, Backend::Native, "then native");
        assert!(over.failover, "a fail-over");
        done(&mut policy, now, Backend::Native);
        assert_eq!(policy.backend(), Backend::Native, "the show runs on native");
        Ok(())
    }

    #[test]
    fn a_forced_angle_that_stays_down_is_retried_with_longer_pauses_then_gives_up() -> Result<()> {
        let (mut policy, now) = forced(Backend::Angle);
        let first = rebuild_of(lose(&mut policy, now))?;
        assert_eq!(first.wait, ANGLE_SETTLE, "a moment for the driver first");
        let mut waits = Vec::new();
        for _ in 1..MAX_REBUILDS {
            let retry = rebuild_of(policy.handle(now, failed(Backend::Angle)))?;
            assert_eq!(retry.backend, Backend::Angle, "forced stays on ANGLE");
            waits.push(retry.wait);
        }
        assert_eq!(
            waits,
            vec![BACKOFF_BASE, BACKOFF_BASE * 2, BACKOFF_BASE * 4],
            "each pause twice the last"
        );
        let over = policy.handle(now, failed(Backend::Angle));
        assert!(
            matches!(over, Decision::GiveUp(_)),
            "but not forever: {over:?}"
        );
        Ok(())
    }

    #[test]
    fn the_pause_is_capped_and_native_does_not_wait_the_first_time() -> Result<()> {
        let (mut policy, now) = forced(Backend::Native);
        let first = rebuild_of(lose(&mut policy, now))?;
        assert_eq!(first.wait, Duration::ZERO, "native rebuilds at once");
        policy.failed = [12, 0];
        let capped = policy.wait_for(
            Backend::Native,
            &Cause::FailedRebuild {
                backend: Backend::Native,
                error: String::new(),
            },
        );
        assert_eq!(capped, BACKOFF_CAP, "never longer than the cap");
        Ok(())
    }

    #[test]
    fn angle_losing_the_context_twice_in_a_minute_gives_up() -> Result<()> {
        let (mut policy, start) = auto(Backend::Angle);
        let first = rebuild_of(lose(&mut policy, start))?;
        assert_eq!(first.backend, Backend::Angle, "ANGLE rebuilds on ANGLE");
        done(&mut policy, start, Backend::Angle);
        let second = lose(&mut policy, start + secs(10));
        assert!(
            matches!(second, Decision::GiveUp(_)),
            "twice in a minute: {second:?}"
        );
        Ok(())
    }

    #[test]
    fn angle_losing_the_context_a_minute_apart_is_rebuilt_again() -> Result<()> {
        let (mut policy, start) = auto(Backend::Angle);
        rebuild_of(lose(&mut policy, start))?;
        done(&mut policy, start, Backend::Angle);
        let later = rebuild_of(lose(&mut policy, start + REPEAT_WINDOW + secs(5)))?;
        assert_eq!(later.backend, Backend::Angle, "a fresh loss");
        Ok(())
    }

    #[test]
    fn a_forced_native_backend_is_retried_not_abandoned() -> Result<()> {
        let (mut policy, start) = forced(Backend::Native);
        for step in 0..MAX_REBUILDS {
            let now = start + secs(step as u64 * 5);
            let rebuild = rebuild_of(lose(&mut policy, now))?;
            assert_eq!(rebuild.backend, Backend::Native, "rebuild {step}");
            assert!(!rebuild.failover, "never fails over when forced");
            done(&mut policy, now, Backend::Native);
        }
        let over = lose(&mut policy, start + secs(MAX_REBUILDS as u64 * 5));
        assert!(
            matches!(over, Decision::GiveUp(_)),
            "but not forever: {over:?}"
        );
        Ok(())
    }

    #[test]
    fn a_forced_native_rebuild_that_fails_is_tried_again() -> Result<()> {
        let (mut policy, now) = forced(Backend::Native);
        rebuild_of(lose(&mut policy, now))?;
        let retry = rebuild_of(policy.handle(
            now,
            Event::Rebuilt {
                backend: Backend::Native,
                error: Some("context: busy"),
            },
        ))?;
        assert_eq!(retry.backend, Backend::Native, "still native");
        assert!(!retry.failover, "no fail-over");
        Ok(())
    }

    #[test]
    fn a_forced_angle_backend_is_retried_even_on_a_quick_repeat() -> Result<()> {
        let (mut policy, start) = forced(Backend::Angle);
        rebuild_of(lose(&mut policy, start))?;
        done(&mut policy, start, Backend::Angle);
        let second = rebuild_of(lose(&mut policy, start + secs(5)))?;
        assert_eq!(second.backend, Backend::Angle, "forced ANGLE stays");
        Ok(())
    }

    #[test]
    fn too_many_rebuilds_in_a_minute_give_up_on_any_backend() -> Result<()> {
        // A forced backend never fails over or gives up on a repeat, so
        // only the count limit can stop it: resets a second apart.
        let (mut policy, start) = forced(Backend::Angle);
        for step in 0..MAX_REBUILDS {
            let now = start + secs(step as u64);
            rebuild_of(policy.handle(now, poll(ResetStatus::Guilty)))?;
            done(&mut policy, now, Backend::Angle);
        }
        let decision = policy.handle(start + secs(MAX_REBUILDS as u64), poll(ResetStatus::Guilty));
        match decision {
            Decision::GiveUp(reason) => {
                assert!(reason.contains("rebuilds"), "reason: {reason}");
            }
            Decision::Continue | Decision::RetryNextFrame | Decision::Rebuild(_) => {
                return Err(anyhow!("expected GiveUp, got {decision:?}"));
            }
        }
        // Once the old ones age out, rebuilding is allowed again.
        let later = start + REPEAT_WINDOW + secs(MAX_REBUILDS as u64 + 1);
        rebuild_of(policy.handle(later, poll(ResetStatus::Guilty)))?;
        Ok(())
    }

    #[test]
    fn a_successful_rebuild_clears_the_failure_counts() {
        let (mut policy, now) = auto(Backend::Native);
        lose(&mut policy, now);
        done(&mut policy, now, Backend::Native);
        assert_eq!(
            policy.handle(now, fail(Surface::Output)),
            Decision::RetryNextFrame,
            "the next failure is the first again"
        );
    }

    #[test]
    fn the_reset_poll_is_due_at_most_once_a_second() {
        let (mut policy, start) = auto(Backend::Native);
        assert!(policy.poll_due(start), "the first poll is due");
        assert!(
            !policy.poll_due(start + Duration::from_millis(16)),
            "not the next frame"
        );
        assert!(
            !policy.poll_due(start + Duration::from_millis(999)),
            "not before a second"
        );
        assert!(policy.poll_due(start + secs(1)), "a second later");
        assert!(
            !policy.poll_due(start + secs(1) + Duration::from_millis(500)),
            "and then the clock restarts"
        );
    }

    #[test]
    fn the_cause_exposes_its_parts_for_the_failure_record() {
        let frames = Cause::FailedFrames {
            window: Surface::Control,
            count: 3,
            error: ERROR.to_string(),
        };
        assert_eq!(frames.window(), Some(Surface::Control), "window");
        assert_eq!(frames.reset_status(), None, "not queried");
        assert_eq!(frames.error(), Some(ERROR), "error");
        let reset = Cause::Reset {
            window: Surface::Output,
            status: ResetStatus::Guilty,
            error: None,
        };
        assert_eq!(reset.reset_status(), Some(ResetStatus::Guilty), "status");
        assert_eq!(reset.error(), None, "a health poll has no failed call");
        let rebuild = Cause::FailedRebuild {
            backend: Backend::Native,
            error: "x".to_string(),
        };
        assert_eq!(rebuild.window(), None, "no window");
    }

    #[test]
    fn the_cause_reads_as_a_sentence_for_the_failure_record() {
        let text = Cause::FailedFrames {
            window: Surface::Output,
            count: 3,
            error: ERROR.to_string(),
        }
        .to_string();
        assert!(text.contains("3 failed output frames"), "text: {text}");
        assert!(text.contains("The handle is invalid"), "text: {text}");
        let reset = Cause::Reset {
            window: Surface::Output,
            status: ResetStatus::Innocent,
            error: None,
        }
        .to_string();
        assert!(reset.contains("innocent context reset"), "text: {reset}");
        assert!(reset.contains("output window"), "text: {reset}");
    }

    /// `scene` is drawn from its start until its clock says `to`, with no loss.
    fn plays_through(culprits: &mut Culprits, scene: &str, to: f32) {
        let mut clock = 0.0;
        while clock < to {
            culprits.survived(scene, clock);
            clock += 0.5;
        }
    }

    fn output(scenes: &[(&str, f32)]) -> Vec<(String, f32)> {
        scenes
            .iter()
            .map(|(name, clock)| ((*name).to_string(), *clock))
            .collect()
    }

    #[test]
    fn a_scene_that_hangs_while_it_fades_out_is_set_aside_at_the_second_loop() {
        let mut culprits = Culprits::default();
        let fade = output(&[("healthy", 1.0), ("hangs", 24.5)]);
        assert_eq!(
            culprits.lost_on_air(&fade, Some(ResetStatus::Unknown)),
            OnAirBlame::Several(vec!["healthy".to_string(), "hangs".to_string()]),
            "two on the output: it could be either"
        );
        assert!(
            !culprits.quarantined("healthy") && !culprits.quarantined("hangs"),
            "nobody is set aside for it"
        );
        // The show resumes at the healthy cue, plays it out, and comes round.
        plays_through(&mut culprits, "healthy", 25.0);
        plays_through(&mut culprits, "hangs", 24.5);
        assert_eq!(
            culprits.lost_on_air(&fade, Some(ResetStatus::Unknown)),
            OnAirBlame::SetAside("hangs".to_string()),
            "the healthy one played past the point, the other never does"
        );
        assert!(culprits.quarantined("hangs"), "and it stays out");
        assert!(!culprits.quarantined("healthy"), "the healthy one does not");
        assert!(!culprits.suspects_on_air(), "the losses are explained");
    }

    #[test]
    fn a_scene_that_hangs_as_it_fades_in_is_set_aside_when_it_is_next_alone() {
        let mut culprits = Culprits::default();
        culprits.lost_on_air(&output(&[("hangs", 1.0), ("healthy", 24.5)]), None);
        // The show resumes at the cue that was starting, and it hangs again.
        assert_eq!(
            culprits.blame(None, Some("hangs"), true, None),
            Blame::Playing { quarantined: true },
            "alone at the second loss, and there at the first"
        );
        assert!(!culprits.quarantined("healthy"), "the other goes free");
        assert!(!culprits.suspects_on_air(), "for good");
        assert_eq!(
            culprits.blame(None, Some("healthy"), true, None),
            Blame::Playing { quarantined: false },
            "a loss of its own later is its first"
        );
    }

    #[test]
    fn a_scene_seen_at_two_losses_with_different_partners_is_the_one() {
        let mut culprits = Culprits::default();
        culprits.lost_on_air(&output(&[("a", 1.0), ("hangs", 24.0)]), None);
        assert_eq!(
            culprits.lost_on_air(&output(&[("b", 1.0), ("hangs", 24.0)]), None),
            OnAirBlame::SetAside("hangs".to_string()),
            "a hand load's fade, or a staged scene over the playlist"
        );
        assert!(
            !culprits.quarantined("a") && !culprits.quarantined("b"),
            "whoever was with it is not"
        );
    }

    #[test]
    fn a_pair_that_cannot_be_told_apart_is_cut_between_until_it_can() {
        let mut culprits = Culprits::default();
        let pair = output(&[("a", 1.0), ("b", 24.0)]);
        culprits.lost_on_air(&pair, None);
        assert!(!culprits.apart("a", "b"), "one loss changes no fade");
        assert_eq!(
            culprits.lost_on_air(&pair, None),
            OnAirBlame::Several(vec!["a".to_string(), "b".to_string()]),
            "both were at both: a guess could set the healthy one aside"
        );
        assert!(culprits.apart("b", "a"), "they are not mixed again");
        assert_eq!(
            culprits.blame(None, Some("b"), true, None),
            Blame::Playing { quarantined: true },
            "so the third loss finds one of them alone"
        );
        assert!(!culprits.quarantined("a"), "and only that one");
    }

    #[test]
    fn a_reset_another_program_caused_is_no_suspicion_of_anybody() {
        let mut culprits = Culprits::default();
        let pair = output(&[("a", 1.0), ("b", 24.0)]);
        for _ in 0..3 {
            assert_eq!(
                culprits.lost_on_air(&pair, Some(ResetStatus::Innocent)),
                OnAirBlame::Nobody,
                "innocent"
            );
        }
        assert!(!culprits.suspects_on_air(), "nothing is kept (D1061)");
        assert_eq!(
            culprits.lost_on_air(&pair, Some(ResetStatus::Guilty)),
            OnAirBlame::Several(vec!["a".to_string(), "b".to_string()]),
            "a guilty one is this program's, and still names no scene"
        );
    }

    #[test]
    fn an_earlier_loss_of_its_own_counts_at_a_fade() {
        let mut culprits = Culprits::default();
        culprits.lost_while_playing("hangs", None);
        assert_eq!(
            culprits.lost_on_air(&output(&[("healthy", 1.0), ("hangs", 24.0)]), None),
            OnAirBlame::SetAside("hangs".to_string()),
            "once playing alone, once fading out"
        );
    }

    #[test]
    fn two_losses_for_one_scene_quarantine_it() {
        let mut culprits = Culprits::default();
        assert!(
            !culprits.lost_while_playing("aurora", Some(ResetStatus::Unknown)),
            "one loss may be the GPU's and not the scene's"
        );
        assert!(
            !culprits.lost_while_playing("glow", Some(ResetStatus::Unknown)),
            "another scene's loss does not count against aurora"
        );
        assert!(
            culprits.lost_while_playing("aurora", None),
            "the same scene losing the context twice is the cause"
        );
        assert!(culprits.quarantined("aurora"), "and it stays unloaded");
        assert!(!culprits.quarantined("glow"), "glow is still fine");
    }

    #[test]
    fn a_guilty_reset_quarantines_at_once() {
        let mut culprits = Culprits::default();
        assert!(
            culprits.lost_while_playing("aurora", Some(ResetStatus::Guilty)),
            "the driver blamed this context's own work"
        );
        assert!(culprits.quarantined("aurora"), "so it is not reloaded");
    }

    fn at(offset_ms: u64, base: Instant) -> Instant {
        base + Duration::from_millis(offset_ms)
    }

    #[test]
    fn a_scene_being_prepared_is_blamed_and_the_playing_one_is_innocent() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Prerender, "glow");
        let mut culprits = Culprits::default();
        let blame = culprits.blame(
            preparing.suspect(10, at(5, base)),
            Some("aurora"),
            true,
            Some(ResetStatus::Guilty),
        );
        assert_eq!(
            blame,
            Blame::Prepared {
                scene: "glow".into(),
                job: Job::Prerender,
                losses: 2,
                driver: true,
                quarantined: true
            },
            "the prepared scene takes the loss, guilty or not"
        );
        assert!(
            !culprits.quarantined("aurora"),
            "the playing scene is untouched, even by a guilty reset"
        );
    }

    #[test]
    fn with_nothing_prepared_the_playing_scene_is_blamed_as_before() {
        let mut culprits = Culprits::default();
        let first = culprits.blame(None, Some("aurora"), true, None);
        assert_eq!(first, Blame::Playing { quarantined: false }, "one loss");
        let second = culprits.blame(None, Some("aurora"), true, None);
        assert_eq!(second, Blame::Playing { quarantined: true }, "two losses");
        assert_eq!(culprits.blame(None, None, true, None), Blame::Nobody);
        assert_eq!(
            culprits.blame(None, Some("glow"), false, None),
            Blame::Playing { quarantined: false },
            "a playlist reloads, so the scene is not counted"
        );
        assert!(!culprits.quarantined("glow"), "and stays loadable");
    }

    #[test]
    fn a_finished_scene_stays_a_suspect_while_its_work_may_be_in_flight() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Thumbnail, "glow");
        preparing.end(Job::Thumbnail, "glow", 100, at(0, base));
        assert_eq!(
            preparing.suspect(100 + IN_FLIGHT_FRAMES, at(40, base)),
            Some((Job::Thumbnail, "glow")),
            "noticed a few frames after the draw that caused it"
        );
        assert_eq!(
            preparing.suspect(100 + IN_FLIGHT_FRAMES + 1, at(40, base)),
            None,
            "past the queue depth the playing scene is the one"
        );
        assert_eq!(
            preparing.suspect(101, at(0, base) + IN_FLIGHT_TIME * 2),
            None,
            "and an output that presented nothing does not keep it forever"
        );
    }

    #[test]
    fn the_scene_that_began_first_is_the_suspect_and_a_sync_ends_the_rest() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.sync(Job::Playlist, &["a", "b"], 1, base);
        assert_eq!(
            preparing.suspect(1, base),
            Some((Job::Playlist, "a")),
            "the one the driver has held longest"
        );
        preparing.sync(Job::Playlist, &["b"], 2, base);
        assert_eq!(
            preparing.suspect(2, base),
            Some((Job::Playlist, "b")),
            "a finished"
        );
        preparing.end_job(Job::Playlist, 3, base);
        assert_eq!(
            preparing.suspect(3, base),
            Some((Job::Playlist, "b")),
            "ended, but in flight"
        );
        preparing.clear();
        assert_eq!(preparing.suspect(3, base), None, "a new context has none");
    }

    #[test]
    fn a_loss_while_a_preview_is_drawn_never_sets_the_live_scene_aside() {
        let mut culprits = Culprits::default();
        // Twice the same preview hangs, and the live scene plays on between.
        assert_eq!(
            culprits.lost_on_air(&output(&[("live", 40.0), ("previewed", 0.2)]), None),
            OnAirBlame::Several(vec!["live".to_string(), "previewed".to_string()]),
            "it could be either"
        );
        plays_through(&mut culprits, "live", 60.0);
        assert_eq!(
            culprits.lost_on_air(&output(&[("live", 61.0), ("previewed", 0.2)]), None),
            OnAirBlame::SetAside("previewed".to_string()),
            "the one that never got past it"
        );
        assert!(!culprits.quarantined("live"), "the live scene plays on");
    }

    #[test]
    fn a_load_that_was_under_way_at_a_loss_is_asked_for_again_unless_it_did_it() {
        let blamed = |scene: &str| Blame::Prepared {
            scene: scene.to_string(),
            job: Job::Load,
            losses: 1,
            driver: false,
            quarantined: false,
        };
        assert!(!ask_again("new", &blamed("new"), false), "the suspect");
        assert!(ask_again("new", &blamed("other"), false), "another one");
        assert!(
            ask_again("new", &Blame::Playing { quarantined: true }, false),
            "the scene that played"
        );
        assert!(
            ask_again("new", &Blame::Innocent { preparing: None }, false),
            "another program"
        );
        assert!(
            !ask_again("new", &Blame::Nobody, true),
            "left out for the run"
        );
    }

    #[test]
    fn a_job_that_gives_way_to_the_show_is_no_suspect_and_holds_nothing_up() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Thumbnail, "slow");
        assert!(preparing.works_on(Job::Thumbnail), "under way");
        assert!(
            preparing.busy_besides(Job::Playlist),
            "a playlist prepared one scene at a time waits for it"
        );
        preparing.end_job(Job::Thumbnail, 10, base);
        assert!(
            !preparing.busy_besides(Job::Playlist) && !preparing.works_on(Job::Thumbnail),
            "not once it has given way"
        );
        assert_eq!(
            preparing.suspects(10 + IN_FLIGHT_FRAMES + 1, base).len(),
            0,
            "nor is it blamed for what the show meets later"
        );
        preparing.begin(Job::Thumbnail, "slow");
        assert!(preparing.works_on(Job::Thumbnail), "it goes on after");
    }

    #[test]
    fn every_scene_with_the_driver_is_named_for_a_freeze() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Playlist, "first");
        preparing.publish(0, base);
        assert_eq!(preparing.publish_too(0, base), None, "alone");
        preparing.begin(Job::Playlist, "second");
        preparing.begin(Job::Playlist, "third");
        preparing.publish(1, base);
        assert_eq!(preparing.publish_too(1, base), Some("second\nthird"), "all");
        assert_eq!(preparing.publish_too(1, base), None, "once");
        preparing.clear();
        preparing.publish(2, base);
        assert_eq!(preparing.publish_too(2, base), Some(""), "and none");
    }

    #[test]
    fn the_context_fact_is_written_on_change_only() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        assert_eq!(preparing.publish(0, base), None, "nothing, nothing");
        preparing.begin(Job::Prerender, "glow");
        assert_eq!(
            preparing.publish(0, base),
            Some(Some("glow".to_string())),
            "set"
        );
        assert_eq!(preparing.publish(1, base), None, "unchanged");
        preparing.end(Job::Prerender, "glow", 1, base);
        assert_eq!(preparing.publish(2, base), None, "still in flight");
        assert_eq!(
            preparing.publish(1 + IN_FLIGHT_FRAMES + 1, base),
            Some(None),
            "cleared once the work is surely done"
        );
    }

    #[test]
    fn two_losses_with_the_same_scene_being_prepared_name_it_twice() {
        let mut culprits = Culprits::default();
        let suspect = Some((Job::Prerender, "glow"));
        let first = culprits.blame(suspect, Some("aurora"), true, Some(ResetStatus::Unknown));
        let second = culprits.blame(suspect, Some("aurora"), true, Some(ResetStatus::Unknown));
        assert!(
            matches!(
                first,
                Blame::Prepared {
                    losses: 1,
                    quarantined: false,
                    ..
                }
            ),
            "the first loss with an unknown status only defers: {first:?}"
        );
        assert!(
            matches!(
                &second,
                Blame::Prepared { scene, losses: 2, quarantined: true, .. } if scene == "glow"
            ),
            "second names glow again: {second:?}"
        );
        assert!(culprits.quarantined("glow"), "now by the usual rule too");
        assert!(!culprits.quarantined("aurora"), "aurora never counted");
    }

    #[test]
    fn an_innocent_reset_blames_nobody_but_preparing_still_stops_in_the_end() {
        let mut culprits = Culprits::default();
        let suspect = Some((Job::Prerender, "glow"));
        for _ in 0..3 {
            assert_eq!(
                culprits.blame(suspect, Some("aurora"), true, Some(ResetStatus::Innocent)),
                Blame::Innocent {
                    preparing: Some((Job::Prerender, "glow".into()))
                },
                "another context caused it"
            );
            assert_eq!(
                culprits.blame(None, Some("aurora"), true, Some(ResetStatus::Innocent)),
                Blame::Innocent { preparing: None },
                "playing or preparing alike"
            );
        }
        assert!(
            !culprits.quarantined("glow") && !culprits.quarantined("aurora"),
            "nobody is quarantined however often it happens"
        );
        assert_eq!(culprits.prepare_losses(), 0, "none is a scene's doing");
        assert!(
            culprits.prepare_stopped(),
            "a driver that calls every reset innocent cannot make it loop"
        );
        assert_eq!(
            culprits.blame(suspect, None, true, None),
            Blame::Prepared {
                scene: "glow".into(),
                job: Job::Prerender,
                losses: 1,
                driver: false,
                quarantined: false
            },
            "the count started from nothing"
        );
    }

    #[test]
    fn the_second_innocent_reset_during_preparation_stops_it_and_one_while_playing_does_not() {
        let suspect = Some((Job::Prerender, "glow"));
        let innocent = Some(ResetStatus::Innocent);
        let mut culprits = Culprits::default();
        for _ in 0..4 {
            culprits.blame(None, Some("aurora"), true, innocent);
        }
        assert!(!culprits.prepare_stopped(), "nothing was being prepared");
        culprits.blame(suspect, Some("aurora"), true, innocent);
        assert!(!culprits.prepare_stopped(), "one may be a coincidence");
        culprits.blame(suspect, Some("aurora"), true, innocent);
        assert!(culprits.prepare_stopped(), "two are not risked again");
    }

    #[test]
    fn a_guilty_reset_quarantines_a_prepared_scene_at_once_and_an_unknown_one_defers() {
        let mut culprits = Culprits::default();
        let guilty = culprits.blame(
            Some((Job::Thumbnail, "glow")),
            Some("aurora"),
            true,
            Some(ResetStatus::Guilty),
        );
        assert!(
            matches!(
                guilty,
                Blame::Prepared {
                    quarantined: true,
                    driver: true,
                    ..
                }
            ),
            "{guilty:?}"
        );
        let unknown = culprits.blame(Some((Job::Playlist, "dusk")), None, true, None);
        assert!(
            matches!(
                unknown,
                Blame::Prepared {
                    quarantined: false,
                    ..
                }
            ),
            "{unknown:?}"
        );
    }

    #[test]
    fn a_prepared_and_a_played_loss_add_up_for_one_scene() {
        let mut culprits = Culprits::default();
        assert!(!culprits.lost_while_playing("glow", None), "once playing");
        assert_eq!(
            culprits.lost_while_preparing("glow", None),
            2,
            "and once preparing is two"
        );
        assert!(culprits.quarantined("glow"), "so it is quarantined");
    }

    #[test]
    fn preparing_stops_for_the_run_after_a_few_prepare_caused_recoveries() {
        let mut culprits = Culprits::default();
        for n in 0..PREPARE_LOSS_LIMIT {
            assert!(!culprits.prepare_stopped(), "loss {n}: still preparing");
            culprits.blame(
                Some((Job::Prerender, &format!("scene{n}"))),
                None,
                true,
                None,
            );
        }
        assert!(culprits.prepare_stopped(), "the bound is reached");
        assert_eq!(culprits.prepare_losses(), PREPARE_LOSS_LIMIT, "counted");
        culprits.blame(None, Some("aurora"), true, None);
        assert_eq!(
            culprits.prepare_losses(),
            PREPARE_LOSS_LIMIT,
            "a playing loss is not a preparation's"
        );
    }

    #[test]
    fn the_same_scene_in_preparation_at_two_losses_is_left_out_whatever_the_status() {
        let innocent = Some(ResetStatus::Innocent);
        for first in [innocent, None, Some(ResetStatus::Unknown)] {
            let mut culprits = Culprits::default();
            let suspect = Some((Job::Playlist, "glow"));
            culprits.blame(suspect, None, true, first);
            assert!(
                !culprits.left_out("glow"),
                "{first:?}: one loss is a coincidence"
            );
            culprits.blame(suspect, None, true, innocent);
            assert!(
                culprits.left_out("glow"),
                "{first:?} then an innocent one: left out"
            );
            assert!(!culprits.left_out("aurora"), "only the scene that was hit");
        }
    }

    #[test]
    fn an_innocent_scene_left_out_is_not_quarantined_and_blames_nobody() {
        let mut culprits = Culprits::default();
        let suspect = Some((Job::Playlist, "glow"));
        let blame = culprits.blame(suspect, None, true, Some(ResetStatus::Innocent));
        assert_eq!(
            blame,
            Blame::Innocent {
                preparing: Some((Job::Playlist, "glow".into()))
            },
            "the scene is named, as a place and not a culprit"
        );
        culprits.blame(suspect, None, true, Some(ResetStatus::Innocent));
        assert!(culprits.left_out("glow"), "left out at the second");
        assert!(
            !culprits.quarantined("glow"),
            "not quarantined: it is not saved and not blamed"
        );
        assert_eq!(culprits.prepare_losses(), 0, "and not counted as a cause");
        assert!(culprits.prepare_stopped(), "two innocent resets stop it");
    }

    #[test]
    fn a_scene_loaded_for_a_cue_or_by_hand_counts_like_one_prepared() {
        let mut culprits = Culprits::default();
        let suspect = Some((Job::Load, "glow"));
        culprits.blame(suspect, Some("aurora"), true, Some(ResetStatus::Innocent));
        assert!(!culprits.left_out("glow"), "once");
        culprits.blame(suspect, Some("aurora"), true, Some(ResetStatus::Innocent));
        assert!(culprits.left_out("glow"), "twice: not loaded again");
        assert!(
            !culprits.left_out("aurora"),
            "the scene that was playing is not touched"
        );
        assert_eq!(
            Job::Load.doing(),
            "loaded",
            "worded as the work, not a fault"
        );
    }

    #[test]
    fn losses_with_nothing_in_preparation_leave_nothing_out() {
        let mut culprits = Culprits::default();
        for _ in 0..5 {
            culprits.blame(None, Some("aurora"), true, Some(ResetStatus::Innocent));
        }
        assert!(!culprits.left_out("aurora"), "a playing scene is not one");
    }

    fn fine(_: &str) -> bool {
        false
    }

    #[test]
    fn a_scene_that_does_not_come_back_gives_way_to_the_one_before_it() {
        assert_eq!(
            back_to(false, false, Some("aurora"), fine),
            Some("aurora"),
            "the scene on the output before it comes back"
        );
    }

    #[test]
    fn a_scene_that_is_loaded_again_leaves_the_earlier_one_alone() {
        assert_eq!(
            back_to(true, false, Some("aurora"), fine),
            None,
            "the playing scene came back, so nothing else is loaded"
        );
    }

    #[test]
    fn a_playlist_decides_for_itself_what_plays() {
        assert_eq!(
            back_to(false, true, Some("aurora"), fine),
            None,
            "the show's clock chooses, not this rule"
        );
    }

    #[test]
    fn with_no_earlier_scene_the_output_stays_black() {
        assert_eq!(
            back_to(false, false, None, fine),
            None,
            "a start-up scene or a restored session has none before it"
        );
    }

    #[test]
    fn an_earlier_scene_that_is_out_or_failed_is_not_loaded() {
        assert_eq!(
            back_to(false, false, Some("aurora"), |name| name == "aurora"),
            None,
            "left out, quarantined or failed: black, as before"
        );
        assert_eq!(
            back_to(false, false, Some("aurora"), |name| name == "kaleido"),
            Some("aurora"),
            "only the earlier scene's own state counts"
        );
    }

    fn names(suspects: &[(Job, &str)]) -> Vec<String> {
        suspects
            .iter()
            .map(|(_, scene)| scene.to_string())
            .collect()
    }

    #[test]
    fn every_scene_prepared_since_the_context_was_healthy_is_a_suspect() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["03", "05", "06"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 10, at(0, base));
        }
        assert_eq!(
            names(&preparing.suspects(10, at(5, base))),
            ["03", "05", "06"],
            "a loss seen late cannot say which; the old rule named only the last"
        );
        assert_eq!(
            preparing.suspect(10, at(5, base)),
            Some((Job::Playlist, "06")),
            "the single-name view is the latest, as it was"
        );
    }

    #[test]
    fn a_hang_in_the_playing_scene_after_a_settled_precompile_is_its_own() {
        // The T480: three scenes were prepared, then cue 1 began to play and
        // hung at full size. Unsettled, the three were suspects and nobody
        // was blamed, so the scene was loaded again to hang again (D1125).
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["04", "01", "05"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 1, at(0, base));
            preparing.fenced(scene, false);
        }
        let mut unsettled = Culprits::default();
        let before = preparing.suspects(2, at(5, base));
        assert_eq!(before.len(), 3, "the precompile is still suspect");
        assert!(
            matches!(
                unsettled.blame_among(&before, Some("04"), true, Some(ResetStatus::Unknown)),
                Blame::Several { .. }
            ),
            "unsettled it blames nobody"
        );
        // Settled before the first full-size draw: the GPU finished their
        // work and a healthy read followed.
        for scene in ["04", "01", "05"] {
            preparing.work_done(scene);
        }
        assert_eq!(preparing.healthy().len(), 3, "all three cleared");
        let mut culprits = Culprits::default();
        let after = preparing.suspects(2, at(5, base));
        assert!(after.is_empty(), "nothing in flight: {after:?}");
        assert_eq!(
            culprits.blame_among(&after, Some("04"), true, Some(ResetStatus::Unknown)),
            Blame::Playing { quarantined: false },
            "the playing scene has the loss"
        );
        assert_eq!(
            culprits.blame_among(&after, Some("04"), true, Some(ResetStatus::Unknown)),
            Blame::Playing { quarantined: true },
            "and the second one quarantines it, so it is not loaded again"
        );
    }

    #[test]
    fn the_earliest_unsignalled_fence_is_the_stuck_scene_and_later_ones_only_wait_behind_it() {
        // The T480 (D1125): 04's own 1x1 prime hangs the GPU, so its fence
        // never signals, and 01's and 05's, queued behind it, do not either.
        // The cue starts, and the loss comes with all three pending.
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["04", "01", "05"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 1, at(0, base));
            preparing.fenced(scene, false);
        }
        assert_eq!(
            preparing.stuck(),
            Some((Job::Playlist, "04")),
            "the first submitted is the one the GPU is stuck on"
        );
        let mut culprits = Culprits::default();
        let blame = culprits.blame_stuck(
            (Job::Playlist, "04"),
            Some("04"),
            true,
            Some(ResetStatus::Unknown),
        );
        assert!(
            matches!(&blame, Blame::Prepared { scene, quarantined: true, losses: 1, .. } if scene == "04"),
            "04 alone, quarantined at the first loss: {blame:?}"
        );
        assert!(
            !culprits.quarantined("01") && !culprits.quarantined("05"),
            "01 and 05 are not blamed"
        );
        // An earlier scene that signalled is cleared and does not count.
        preparing.work_done("04");
        assert_eq!(
            preparing.stuck(),
            Some((Job::Playlist, "01")),
            "with 04 done, 01 is the first one pending"
        );
        let mut innocent = Culprits::default();
        assert!(
            matches!(
                innocent.blame_stuck(
                    (Job::Playlist, "04"),
                    None,
                    true,
                    Some(ResetStatus::Innocent)
                ),
                Blame::Innocent { .. }
            ),
            "the driver blaming another program still blames nobody"
        );
        for scene in ["04", "01", "05"] {
            preparing.work_done(scene);
        }
        assert_eq!(preparing.stuck(), None, "all signalled: nothing is stuck");
    }

    #[test]
    fn a_scene_prepared_behind_a_playing_one_is_not_the_stuck_one() {
        // A cue hangs the GPU while the next cue's scene, a healthy one, is
        // primed behind it: the prime's fence waits for the cue's frames.
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Load, "next");
        preparing.end(Job::Load, "next", 900, at(0, base));
        preparing.fenced("next", true);
        assert_eq!(
            preparing.stuck(),
            None,
            "the pending fence does not say whose work it waits for"
        );
        assert_eq!(preparing.latch_stuck(), None, "so nothing is latched");
        // The ordinary rule: the scene in preparation is put off once, and
        // the cue that was playing has a loss of its own.
        let mut culprits = Culprits::default();
        let unknown = Some(ResetStatus::Unknown);
        let (suspects, began) =
            preparing.suspects_while_playing(901, at(1, base), Some(("playing", 100)));
        assert!(began, "the cue had begun");
        let blame = culprits.blame_among(&suspects, Some("playing"), true, unknown);
        assert!(
            matches!(&blame, Blame::Prepared { scene, quarantined: false, .. } if scene == "next"),
            "a healthy scene is not set aside at the first loss: {blame:?}"
        );
        assert!(!culprits.lost_while_playing("playing", unknown), "one loss");
        assert!(
            culprits.lost_while_playing("playing", unknown),
            "and the second sets the cue that hung aside"
        );
        assert!(!culprits.quarantined("next"), "not the scene behind it");
    }

    #[test]
    fn another_programs_resets_are_not_counted_against_the_playing_cue() {
        // The app counts a loss against the playing cue even while another
        // scene is a suspect; an innocent one is nobody's.
        let mut culprits = Culprits::default();
        for _ in 0..3 {
            assert!(
                !culprits.lost_while_playing("cue", Some(ResetStatus::Innocent)),
                "the driver said it was another program"
            );
        }
        assert!(!culprits.quarantined("cue"), "and it still plays");
    }

    #[test]
    fn a_stuck_verdict_survives_fences_that_read_signalled_after_the_reset() {
        // The T480 (D1125): the hold saw 04's fence pending and said so; then
        // the TDR came, and a poll before the status read found every fence
        // signalled, which cleared the evidence. Latched, it stands.
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["04", "01", "05"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 1, at(0, base));
            preparing.fenced(scene, false);
        }
        assert_eq!(
            preparing.latch_stuck(),
            Some((Job::Playlist, "04".to_string())),
            "latched when first seen"
        );
        // After the reset every fence reads signalled (or failed) and is
        // marked, as the poll did before it read the status.
        for scene in ["04", "01", "05"] {
            preparing.work_done(scene);
        }
        preparing.unfence("01");
        assert_eq!(
            preparing.stuck(),
            Some((Job::Playlist, "04")),
            "the latched scene is still the stuck one"
        );
        // Without the latch the fences' word would have won.
        let mut unlatched = Preparing::default();
        unlatched.begin(Job::Playlist, "04");
        unlatched.end(Job::Playlist, "04", 1, at(0, base));
        unlatched.fenced("04", false);
        unlatched.work_done("04");
        assert_eq!(unlatched.stuck(), None, "no latch, nothing stuck");
        // A healthy read after the scene's fence signalled lets it go; a
        // scene prepared again is a new fact.
        preparing.healthy();
        assert_eq!(preparing.stuck(), None, "cleared by a healthy read");
        preparing.latch_stuck();
        preparing.begin(Job::Playlist, "04");
        preparing.end(Job::Playlist, "04", 9, at(0, base));
        assert_eq!(
            preparing.stuck(),
            None,
            "re-prepared: the old verdict is gone"
        );
    }

    #[test]
    fn a_scene_alone_at_a_loss_with_its_fence_pending_is_stuck() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Playlist, "04");
        preparing.end(Job::Playlist, "04", 12, at(0, base));
        preparing.fenced("04", false);
        assert_eq!(
            preparing.stuck(),
            Some((Job::Playlist, "04")),
            "alone and pending"
        );
        let mut culprits = Culprits::default();
        let blame = culprits.blame_stuck(
            (Job::Playlist, "04"),
            None,
            true,
            Some(ResetStatus::Unknown),
        );
        assert!(
            matches!(
                &blame,
                Blame::Prepared {
                    quarantined: true,
                    ..
                }
            ),
            "quarantined with the first-in-queue reason, not left out without blame: {blame:?}"
        );
    }

    #[test]
    fn a_cue_that_began_is_the_playing_scene_even_when_nothing_noted_it() {
        // Unfenced entries (no status to read): the old window rule. A hang
        // in the cue's first frame finds the app's note missing, so the
        // clock's live cue stands in, and its preparation entry is not a
        // suspect (D1125).
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["04", "01"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 1, at(0, base));
        }
        let cue = playing_cue(Some("04"), None, 2);
        assert_eq!(
            cue,
            Some(("04".to_string(), 2)),
            "the clock's cue counts as begun now"
        );
        let (suspects, began) = preparing.suspects_while_playing(
            2,
            at(5, base),
            cue.as_ref().map(|(name, frame)| (name.as_str(), *frame)),
        );
        let names: Vec<&str> = suspects.iter().map(|(_, name)| *name).collect();
        assert_eq!(names, ["01"], "04 was prepared before it played");
        assert!(began, "and the playing scene is counted");
        assert_eq!(
            playing_cue(Some("04"), Some(("04", 1)), 9),
            Some(("04".to_string(), 1)),
            "a noted cue keeps its frame"
        );
        assert_eq!(
            playing_cue(None, Some(("04", 1)), 9),
            None,
            "no live cue, none"
        );
    }

    #[test]
    fn a_scene_prepared_again_after_the_cue_began_is_still_a_suspect() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Playlist, "04");
        preparing.end(Job::Playlist, "04", 20, at(0, base));
        preparing.fenced("04", false);
        let (suspects, _) = preparing.suspects_while_playing(21, at(5, base), Some(("04", 5)));
        assert_eq!(suspects.len(), 1, "prepared after it began: {suspects:?}");
        let (none, began) = preparing.suspects_while_playing(21, at(5, base), None);
        assert!(!began && none.len() == 1, "no cue playing, nothing changes");
    }

    #[test]
    fn a_scene_still_in_flight_stays_a_suspect_with_the_playing_one() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["04", "05"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 1, at(0, base));
            preparing.fenced(scene, false);
        }
        preparing.work_done("04");
        preparing.healthy();
        let left: Vec<&str> = preparing
            .suspects(1 + IN_FLIGHT_FRAMES + 20, at(0, base) + IN_FLIGHT_TIME * 3)
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        assert_eq!(
            left,
            ["05"],
            "a fence that has not signalled is really in flight"
        );
    }

    #[test]
    fn a_healthy_read_names_the_scenes_it_clears_and_what_their_fences_took() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["03", "05"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 1, at(0, base));
            preparing.fenced(scene, false);
        }
        preparing.work_done("03");
        let cleared = preparing.healthy();
        let cleared_names: Vec<&str> = cleared.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            cleared_names,
            ["03"],
            "only the scene whose fence signalled is cleared, and named"
        );
        assert!(
            preparing.healthy().is_empty(),
            "a second read has nothing left to clear, so logs nothing"
        );
    }

    #[test]
    fn a_healthy_read_with_the_gpu_still_at_work_keeps_the_suspect_past_the_window() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Playlist, "03");
        preparing.end(Job::Playlist, "03", 1, at(0, base));
        preparing.fenced("03", false);
        // The status reads "no error" while the fence is still pending.
        preparing.healthy();
        let later = at(0, base) + IN_FLIGHT_TIME * 3;
        assert_eq!(
            names(&preparing.suspects(1 + IN_FLIGHT_FRAMES + 50, later)),
            ["03"],
            "a hung GPU draws no frames and a healthy read proves nothing yet"
        );
    }

    #[test]
    fn a_scene_is_cleared_when_the_gpu_finished_its_work_and_the_read_is_healthy() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Playlist, "03");
        preparing.end(Job::Playlist, "03", 1, at(0, base));
        preparing.fenced("03", false);
        preparing.work_done("03");
        assert_eq!(
            names(&preparing.suspects(1, at(1, base))),
            ["03"],
            "work done is not yet a healthy read"
        );
        preparing.healthy();
        assert!(
            preparing.suspects(1, at(1, base)).is_empty(),
            "done and healthy: cleared"
        );
    }

    #[test]
    fn a_scene_without_a_fence_is_let_go_by_the_old_window() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Playlist, "03");
        preparing.end(Job::Playlist, "03", 1, at(0, base));
        let later = at(0, base) + IN_FLIGHT_TIME * 2;
        assert!(
            preparing
                .suspects(1 + IN_FLIGHT_FRAMES + 5, later)
                .is_empty(),
            "where fences or the status are missing the window is the bound"
        );
        assert_eq!(
            names(&preparing.suspects(1, at(5, base))),
            ["03"],
            "and holds inside it"
        );
    }

    #[test]
    fn the_playing_scene_is_not_blamed_for_a_prepared_scenes_late_reset() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        preparing.begin(Job::Playlist, "03");
        preparing.end(Job::Playlist, "03", 1, at(0, base));
        preparing.fenced("03", false);
        preparing.healthy();
        // The reset arrives seconds later, with no frames in between.
        let later = at(0, base) + IN_FLIGHT_TIME * 2;
        let suspects: Vec<(Job, &str)> = preparing.suspects(1, later);
        let mut culprits = Culprits::default();
        let blame =
            culprits.blame_among(&suspects, Some("aurora"), true, Some(ResetStatus::Guilty));
        assert!(
            matches!(&blame, Blame::Prepared { scene, quarantined: true, .. } if scene == "03"),
            "the prepared scene takes it, not the one playing: {blame:?}"
        );
        assert!(
            !culprits.quarantined("aurora"),
            "the scene being watched is untouched"
        );
    }

    #[test]
    fn a_health_check_after_each_scene_leaves_one_suspect() {
        let base = Instant::now();
        let mut preparing = Preparing::default();
        for scene in ["03", "05"] {
            preparing.begin(Job::Playlist, scene);
            preparing.end(Job::Playlist, scene, 10, at(0, base));
            preparing.fenced(scene, false);
            preparing.work_done(scene);
            preparing.healthy();
        }
        preparing.begin(Job::Playlist, "06");
        preparing.end(Job::Playlist, "06", 10, at(0, base));
        assert_eq!(
            names(&preparing.suspects(10, at(5, base))),
            ["06"],
            "what was read healthy is not a suspect any more"
        );
        preparing.begin(Job::Playlist, "07");
        preparing.fenced("06", false);
        preparing.work_done("06");
        preparing.healthy();
        assert_eq!(
            names(&preparing.suspects(10, at(5, base))),
            ["07"],
            "and one still under way is never forgotten"
        );
    }

    #[test]
    fn several_suspects_blame_nobody_and_count_towards_the_totals() {
        let mut culprits = Culprits::default();
        let several = [
            (Job::Playlist, "03"),
            (Job::Playlist, "05"),
            (Job::Playlist, "06"),
        ];
        let blame = culprits.blame_among(&several, None, true, Some(ResetStatus::Innocent));
        assert!(
            matches!(&blame, Blame::Several { scenes, .. } if scenes.len() == 3),
            "nobody is named: {blame:?}"
        );
        assert!(
            !culprits.quarantined("03") && !culprits.left_out("03") && !culprits.left_out("06"),
            "none is quarantined or left out for it"
        );
        assert!(culprits.one_at_a_time(), "preparation goes one at a time");
        assert!(!culprits.prepare_stopped(), "one innocent reset is not two");
        culprits.blame_among(&several, None, true, Some(ResetStatus::Innocent));
        assert!(
            culprits.prepare_stopped(),
            "the loss still counts towards D1062's innocent total"
        );
        let mut other = Culprits::default();
        for _ in 0..PREPARE_LOSS_LIMIT {
            other.blame_among(&several, None, true, None);
        }
        assert!(other.prepare_stopped(), "and towards the prepare total");
    }

    #[test]
    fn a_scene_alone_after_being_among_several_is_left_out_at_once() {
        let mut culprits = Culprits::default();
        let several = [(Job::Playlist, "03"), (Job::Playlist, "06")];
        culprits.blame_among(&several, None, true, Some(ResetStatus::Innocent));
        let alone = [(Job::Playlist, "03")];
        let blame = culprits.blame_among(&alone, None, true, Some(ResetStatus::Innocent));
        assert_eq!(
            blame,
            Blame::Innocent {
                preparing: Some((Job::Playlist, "03".into()))
            },
            "one suspect is blamed as before"
        );
        assert!(
            culprits.left_out("03"),
            "it was in preparation at two losses, so the cue's turn costs nothing"
        );
        assert!(!culprits.left_out("06"), "the other was cleared by it");
    }

    #[test]
    fn one_suspect_or_none_blames_as_before() {
        let mut culprits = Culprits::default();
        let one = [(Job::Prerender, "glow")];
        assert!(
            matches!(
                culprits.blame_among(&one, Some("aurora"), true, Some(ResetStatus::Guilty)),
                Blame::Prepared {
                    quarantined: true,
                    ..
                }
            ),
            "one suspect is the culprit, a guilty status quarantines it"
        );
        assert_eq!(
            culprits.blame_among(&[], Some("aurora"), true, None),
            Blame::Playing { quarantined: false },
            "none leaves the playing scene as the suspect"
        );
        assert!(!culprits.one_at_a_time(), "and nothing goes one at a time");
    }
}
