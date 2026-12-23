// ============================================================================
// Module:       strobe_app::fault
// Description:  STROBE_FAULT: injected GL faults, so context-loss recovery can
//               be exercised end to end without a broken driver.
//
// Dependencies: strobe-gfx (Backend)
// ============================================================================

//! Fault injection.
//!
//! Recovery from a lost GL context (see [`crate::recovery`]) only runs when
//! a driver misbehaves, and the machine that misbehaves is a laptop in
//! another room. `STROBE_FAULT` makes the app misbehave on purpose, on any
//! machine, so the whole path (detect, decide, tear down, rebuild, restore,
//! reload the scene) can be run under Xvfb and in CI.
//!
//! The variable is read **once**, at startup. It is a comma-separated list:
//!
//! | Item | Effect |
//! |---|---|
//! | `lose-context@60` | After 60 output frames have been presented, the context dies: from then on every `make_current`, on either window, fails with an injected error and the `Gl` is marked lost, as if the driver had reset. A rebuild gives the app a new, working context. |
//! | `lose-context@60,200` | Two losses, after 60 and after 200 output frames. A bare number after a `lose-context` item adds another frame. |
//! | `lose-context-guilty@60` | As `lose-context@60`, but the driver says the scene's own work caused the reset (`GL_GUILTY_CONTEXT_RESET`), so the playing scene is quarantined at once and not reloaded into the new context (R-11). Run it twice under one `STROBE_DIAG_DIR` to see the second start not reopen the scene. |
//! | `lose-context-preparing:glow` | The context dies each time the scene named `glow` begins to be prepared (the library prerender, the thumbnail pass, a playlist's precompile, or a scene loaded to play: by hand, at start-up, for a cue or staged, D1113), as if its link or first draw had reset the GPU. A name may be repeated or listed with others. Options follow the name after `=`, joined with `+`: `guilty`, `innocent` or `unknown` is what the driver says about the reset (default: it says nothing at all, as the RX 580's native driver does; `unknown` is a driver that answers "unknown context reset", as every real hang on the T480 did, D1116), and `once` fires only the first time, and `late<N>` (`innocent+late3`) has the driver report the loss only after N scenes have been prepared since this one began, when several are prepared before its status is read, as a real reset is seen late (D1115); without it the loss is read right after this scene's own preparation. `after<ms>` (`innocent+after2500`) has the GPU hang instead: the scene's fence does not signal and the loss is reported that many milliseconds after its preparation ended, with no frames needed, as Windows reports a hang after about two seconds (D1116). Without the blame for preparation (D1060) this loops: each recovery prepares the library again and reaches `glow` again; with it, `glow` is left alone by background preparation after the first loss and quarantined after the second (D1061). With `=innocent` nobody is blamed, and at the second loss `glow` is left out for the run, whatever is preparing or loading it (D1113). |
//! | `freeze-preparing:glow` | The frame loop blocks for good, as `freeze@N` does and a reset is taken as confirmed, when `glow` begins to be prepared, so the stall watchdog's restart can be seen naming `glow` and not the scene playing (D1064). First process of a restart chain only. |
//! | `lose-context-playing:glow` | The context dies at the first full-size frame of `glow` once it plays (a playlist's cue starting, or a scene loaded by hand), after whatever was prepared before it, as a hang of the playing scene does. The same options as `lose-context-preparing` (`=guilty`, `=innocent`, `=unknown`, `+once`) say what the driver reports (D1125). |
//! | `never-compiles:text` | The driver never says it has finished a program whose shader holds `text`, as a stuck compiler thread would: with a scene's title in it, that scene is set aside from preparation after two minutes and the ones behind it are still prepared (D1164). A program from the program cache is not compiled, so start with an empty one (`STROBE_NO_PROGRAM_CACHE=1`). |
//! | `thumbnails@30` | After 30 output frames the thumbnail pass is queued for every scene without a picture, as the library's "Make thumbnails" button does. Fires once. |
//! | `lose-context-previewing:glow` | The context dies when `glow`, open in the library's preview, has been drawn there, as a scene that hangs in its preview does. The options of `lose-context-playing` apply (D1182). |
//! | `slow-disk@60` | Every read of a scene's folder, and every look at whether it changed, takes 60 ms longer, as on a busy computer, a spinning disk or a network drive (D1211). |
//! | `ask@300=load:glow` | After 300 output frames `glow` is asked for as a click on it does. Also `preview:<scene>` (its preview is opened), `playlist:<file>` (a playlist is opened) and `rescan` (the library is listed again). May be given several times; each fires once. With these a request can be put in the middle of any background work without a hand at the machine (D1182). |
//! | `fail-rebuild:native` | Rebuilding on the native backend fails (every time). |
//! | `fail-rebuild:angle` | Rebuilding on ANGLE fails (every time). |
//! | `hang@120` | After 120 output frames the frame loop freezes for fifteen seconds (a sleep in the scene frame), so the stall watchdog's log line, its minidump and its recovery line can be checked without a broken driver (R-13). Fires once. |
//! | `freeze@120` | After 120 output frames the frame loop blocks for good, as the main thread does in `SwapBuffers` after an AMD driver reset on a native context without robustness (R-07, D983), and a reset is taken as confirmed. After fifteen seconds the stall watchdog ends this process and starts a replacement (under `--fullscreen`, only ends it). Fires once, in the first process of a restart chain only. |
//! | `crash@300` | After 300 output frames the process overflows its stack, so a packaged build's crash capture (minidump, report, notifier) can be checked without a debugger (R-04). A stack overflow, not `abort`: on Windows `abort` is `__fastfail`, which no handler sees. |
//! | `display-off` | The display is taken to be off for the whole run, whatever Windows says, so the wake (two mouse events that leave the pointer where it is), its log lines and the Diagnostics row can be checked on a machine in use (D1167). Nothing turns the display off, so frames keep their rate. |
//!
//! Frames count presented output frames over the whole run, across
//! rebuilds, and each `lose-context` frame fires once. Examples:
//!
//! ```text
//! STROBE_FAULT=lose-context@60                    # one loss: rebuild in place
//! STROBE_FAULT=lose-context@60,120                # second loss within 60 s: fail over to ANGLE
//! STROBE_FAULT=lose-context@60,fail-rebuild:native  # the native rebuild fails: ANGLE
//! STROBE_FAULT=lose-context@60,fail-rebuild:native,fail-rebuild:angle   # give up
//! ```
//!
//! A malformed value is reported in the log and ignored, so a typo cannot
//! silently turn a test into a no-op that passes.

use strobe_gfx::Backend;
use strobe_gfx::gl::ResetStatus;

/// The environment variable.
pub const ENV: &str = "STROBE_FAULT";

/// A loss injected when a scene begins to be prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparingLoss {
    scene: String,
    /// What the driver says about the reset.
    status: Option<ResetStatus>,
    /// Fires the first time only.
    once: bool,
    fired: bool,
    /// How many preparations later the loss is read, when several scenes are
    /// prepared before the driver's status is (`late<N>`, D1115).
    late: u32,
    /// How long the GPU "hangs" after the scene's preparation before the
    /// loss is reported (`after<ms>`, D1116): its fence does not signal
    /// meanwhile, frames or not.
    after: Option<std::time::Duration>,
}

/// Something a person does, put at a frame (`ask@N=`, D1182).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// The scene of this name is asked for.
    Load(String),
    /// Its preview is opened.
    Preview(String),
    /// This playlist file is opened.
    Playlist(String),
    /// The library is listed again.
    Rescan,
}

/// The faults in force.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Faults {
    /// Output-frame counts at which the context dies, ascending, not yet
    /// fired.
    lose_at: Vec<u64>,
    /// The injected loss is one the driver blames on the playing scene.
    guilty: bool,
    /// Scenes whose preparation loses the context when it begins.
    lose_preparing: Vec<PreparingLoss>,
    /// Scenes whose first full-size frame loses the context, as a hang of the
    /// playing scene does right after a precompile (D1125).
    lose_playing: Vec<PreparingLoss>,
    /// Scenes that lose the context each time they fade out (D1175).
    lose_fading: Vec<PreparingLoss>,
    /// Scenes that lose the context when they are drawn in the preview
    /// (D1182).
    lose_previewing: Vec<PreparingLoss>,
    /// How much longer each read of a scene folder takes (D1211).
    slow_disk: Option<std::time::Duration>,
    /// What a person asks for, and at which output frame, not yet asked.
    asked: Vec<(u64, Asked)>,
    /// Scenes whose preparation freezes the frame loop for good.
    freeze_preparing: Vec<String>,
    /// Text of the shaders whose compile never completes (D1164).
    never_compiles: Option<String>,
    /// The output-frame count at which the thumbnail pass is queued.
    thumbnails_at: Option<u64>,
    /// Backends whose rebuild fails.
    fail_rebuild: Vec<Backend>,
    /// The output-frame count at which the process aborts.
    crash_at: Option<u64>,
    /// The output-frame count at which the frame loop freezes, until it has.
    hang_at: Option<u64>,
    /// The output-frame count at which the frame loop freezes for good.
    freeze_at: Option<u64>,
    /// GPUs that stop without a word (D1170), not yet fired.
    silent: Vec<(u64, Silence)>,
    /// The display is taken to be off (D1167).
    display_off: bool,
}

/// How a GPU stops without anyone saying so (D1170).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Silence {
    /// `stuck-gpu@N`: from there no timer query is ever ready and no fence
    /// signals, and no call fails.
    Stuck {
        /// The driver reports an unknown reset this long after (`late<ms>`);
        /// never, without it.
        late: Option<std::time::Duration>,
        /// The context has timer queries; without them (`notimer`) only the
        /// fence can tell.
        timers: bool,
    },
    /// `silent-loss@N`: the swap is stuck for [`STUCK_SWAP`] and returns
    /// without an error, and then every query answers and nothing is drawn.
    Lost,
}

/// How long `silent-loss@N` holds the swap: what the T480's took.
pub const STUCK_SWAP: std::time::Duration = std::time::Duration::from_secs(5);

impl Faults {
    /// Reads `STROBE_FAULT`. Unset gives no faults; a malformed value is
    /// logged and gives none.
    pub fn from_env() -> Self {
        let Ok(text) = std::env::var(ENV) else {
            return Self::default();
        };
        match Self::parse(&text) {
            Ok(faults) => {
                if !faults.is_empty() {
                    log::warn!(
                        "{ENV}={text}: fault injection is on ({})",
                        faults.describe()
                    );
                }
                faults
            }
            Err(error) => {
                log::error!("{ENV}={text}: ignored, {error}");
                Self::default()
            }
        }
    }

    /// Parses a `STROBE_FAULT` value.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut faults = Self::default();
        let mut after_lose = false;
        for item in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(frame) = item.strip_prefix("lose-context-guilty@") {
                faults.lose_at.push(frame_number(frame, item)?);
                faults.guilty = true;
                after_lose = true;
            } else if let Some(frame) = item.strip_prefix("lose-context@") {
                faults.lose_at.push(frame_number(frame, item)?);
                after_lose = true;
            } else if let Some(scene) = item.strip_prefix("lose-context-preparing:") {
                faults.lose_preparing.push(preparing_loss(scene, item)?);
                after_lose = false;
            } else if let Some(scene) = item.strip_prefix("lose-context-playing:") {
                faults.lose_playing.push(preparing_loss(scene, item)?);
                after_lose = false;
            } else if let Some(scene) = item.strip_prefix("lose-context-fading:") {
                faults.lose_fading.push(preparing_loss(scene, item)?);
                after_lose = false;
            } else if let Some(scene) = item.strip_prefix("lose-context-previewing:") {
                faults.lose_previewing.push(preparing_loss(scene, item)?);
                after_lose = false;
            } else if let Some(millis) = item.strip_prefix("slow-disk@") {
                let millis: u64 = millis
                    .parse()
                    .map_err(|_| format!("`{item}`: `{millis}` is not a number of ms"))?;
                faults.slow_disk = Some(std::time::Duration::from_millis(millis));
                after_lose = false;
            } else if let Some(text) = item.strip_prefix("ask@") {
                faults.asked.push(asked(text, item)?);
                after_lose = false;
            } else if let Some(scene) = item.strip_prefix("freeze-preparing:") {
                if scene.trim().is_empty() {
                    return Err(format!("`{item}`: name the scene to freeze on"));
                }
                faults.freeze_preparing.push(scene.trim().to_string());
                after_lose = false;
            } else if let Some(text) = item.strip_prefix("never-compiles:") {
                if text.trim().is_empty() {
                    return Err(format!("`{item}`: give text the shader holds"));
                }
                faults.never_compiles = Some(text.trim().to_string());
                after_lose = false;
            } else if let Some(frame) = item.strip_prefix("thumbnails@") {
                faults.thumbnails_at = Some(frame_number(frame, item)?);
                after_lose = false;
            } else if let Some(backend) = item.strip_prefix("fail-rebuild:") {
                faults.fail_rebuild.push(match backend {
                    "native" => Backend::Native,
                    "angle" => Backend::Angle,
                    _ => {
                        return Err(format!("`{item}`: the backend must be `native` or `angle`"));
                    }
                });
                after_lose = false;
            } else if let Some(text) = item.strip_prefix("stuck-gpu@") {
                faults.silent.push(stuck_gpu(text, item)?);
                after_lose = false;
            } else if let Some(frame) = item.strip_prefix("silent-loss@") {
                faults
                    .silent
                    .push((frame_number(frame, item)?, Silence::Lost));
                after_lose = false;
            } else if let Some(frame) = item.strip_prefix("crash@") {
                faults.crash_at = Some(frame_number(frame, item)?);
                after_lose = false;
            } else if let Some(frame) = item.strip_prefix("hang@") {
                faults.hang_at = Some(frame_number(frame, item)?);
                after_lose = false;
            } else if let Some(frame) = item.strip_prefix("freeze@") {
                faults.freeze_at = Some(frame_number(frame, item)?);
                after_lose = false;
            } else if item == "display-off" {
                faults.display_off = true;
                after_lose = false;
            } else if after_lose && item.bytes().all(|b| b.is_ascii_digit()) {
                faults.lose_at.push(frame_number(item, item)?);
            } else {
                return Err(format!(
                    "unrecognised item `{item}`; expected lose-context@<frame>[,<frame>...], lose-context-guilty@<frame>, lose-context-preparing:<scene>[=guilty|innocent|once], lose-context-playing:<scene>[=guilty|innocent|unknown|once], lose-context-fading:<scene>[=guilty|innocent|unknown|once], lose-context-previewing:<scene>[=guilty|innocent|unknown|once], slow-disk@<ms>, ask@<frame>=<load:scene|preview:scene|playlist:file|rescan>, freeze-preparing:<scene>, never-compiles:<text>, thumbnails@<frame>, fail-rebuild:<native|angle>, hang@<frame>, freeze@<frame>, stuck-gpu@<frame>[=late<ms>|notimer], silent-loss@<frame>, crash@<frame> or display-off"
                ));
            }
        }
        faults.lose_at.sort_unstable();
        faults.lose_at.dedup();
        Ok(faults)
    }

    /// Whether no fault is configured.
    pub fn is_empty(&self) -> bool {
        self.lose_at.is_empty()
            && self.lose_preparing.is_empty()
            && self.lose_playing.is_empty()
            && self.lose_fading.is_empty()
            && self.lose_previewing.is_empty()
            && self.asked.is_empty()
            && self.slow_disk.is_none()
            && self.freeze_preparing.is_empty()
            && self.never_compiles.is_none()
            && self.thumbnails_at.is_none()
            && self.fail_rebuild.is_empty()
            && self.crash_at.is_none()
            && self.hang_at.is_none()
            && self.freeze_at.is_none()
            && self.silent.is_empty()
            && !self.display_off
    }

    /// Whether the display is taken to be off (`display-off`, D1167).
    pub fn display_off(&self) -> bool {
        self.display_off
    }

    /// Whether the GPU should stop without a word now, with `frames` output
    /// frames so far, and how. Each item fires once, in the order given.
    pub fn silence_due(&mut self, frames: u64) -> Option<Silence> {
        let at = self.silent.iter().position(|(at, _)| *at <= frames)?;
        Some(self.silent.remove(at).1)
    }

    /// Whether the injected loss is reported as the scene's own fault.
    pub fn loss_is_guilty(&self) -> bool {
        self.guilty
    }

    /// Whether the context should die now, with `frames` output frames
    /// presented so far. Fires each configured frame once.
    pub fn lose_context_due(&mut self, frames: u64) -> bool {
        let due = self.lose_at.iter().take_while(|at| **at <= frames).count();
        self.lose_at.drain(..due);
        due > 0
    }

    /// Whether the context should die now because the scene called `name`
    /// begins to be prepared (`lose-context-preparing:`): `Some(status)`,
    /// the status the driver gives, when it should. Fires every time unless
    /// `once`, so a recovery that prepares the scene again meets the fault
    /// again.
    pub fn lose_while_preparing(&mut self, name: &str) -> Option<Option<ResetStatus>> {
        let loss = self
            .lose_preparing
            .iter_mut()
            .find(|loss| loss.scene == name && !(loss.once && loss.fired))?;
        loss.fired = true;
        Some(loss.status)
    }

    /// How long after `name`'s preparation the injected loss is reported,
    /// the GPU hanging meanwhile, when `after<ms>` is given (D1116).
    #[must_use]
    pub fn lose_hang(&self, name: &str) -> Option<std::time::Duration> {
        self.lose_preparing
            .iter()
            .find(|loss| loss.scene == name)
            .and_then(|loss| loss.after)
    }

    /// Whether any `lose-context-preparing:` item is in force, so the app
    /// reads the reset status after each preparation as a driver that can
    /// be asked would (D1115).
    #[must_use]
    pub fn has_preparing_loss(&self) -> bool {
        !self.lose_preparing.is_empty()
            || !self.lose_playing.is_empty()
            || !self.lose_fading.is_empty()
            || !self.lose_previewing.is_empty()
    }

    /// Whether the context should die now because the scene called `name` was
    /// drawn in the preview (`lose-context-previewing:`), as for
    /// [`Self::lose_while_playing`] (D1182).
    pub fn lose_while_previewing(&mut self, name: &str) -> Option<Option<ResetStatus>> {
        let loss = self
            .lose_previewing
            .iter_mut()
            .find(|loss| loss.scene == name && !(loss.once && loss.fired))?;
        loss.fired = true;
        Some(loss.status)
    }

    /// How much longer each read of a scene folder is to take (`slow-disk@`).
    pub fn slow_disk(&self) -> Option<std::time::Duration> {
        self.slow_disk
    }

    /// What a person is to ask for now, with `frames` output frames so far
    /// (`ask@N=`). Each item is given once.
    pub fn asked_due(&mut self, frames: u64) -> Option<Asked> {
        let at = self.asked.iter().position(|(at, _)| *at <= frames)?;
        Some(self.asked.remove(at).1)
    }

    /// Whether the context should die now because the scene called `name` is
    /// fading out (`lose-context-fading:`), as for
    /// [`Self::lose_while_playing`]. Asked once a fade (D1175).
    pub fn lose_while_fading(&mut self, name: &str) -> Option<Option<ResetStatus>> {
        let loss = self
            .lose_fading
            .iter_mut()
            .find(|loss| loss.scene == name && !(loss.once && loss.fired))?;
        loss.fired = true;
        Some(loss.status)
    }

    /// Whether the context should die now because the scene called `name`
    /// has just begun to play, at its first full-size frame
    /// (`lose-context-playing:`): `Some(status)` when it should. As for
    /// preparing, it fires every time unless `once`.
    pub fn lose_while_playing(&mut self, name: &str) -> Option<Option<ResetStatus>> {
        let loss = self
            .lose_playing
            .iter_mut()
            .find(|loss| loss.scene == name && !(loss.once && loss.fired))?;
        loss.fired = true;
        Some(loss.status)
    }

    /// How many preparations after `name`'s own the injected loss is read
    /// when scenes are prepared several at a time: 1 is at once, right
    /// after `name`'s own preparation, the way a driver whose status is read
    /// after each scene reports it (D1115); `late3` is after two more.
    #[must_use]
    pub fn lose_after(&self, name: &str) -> u32 {
        self.lose_preparing
            .iter()
            .find(|loss| loss.scene == name)
            .map_or(1, |loss| loss.late.max(1))
    }

    /// Whether the frame loop should freeze for good because `name` begins
    /// to be prepared (`freeze-preparing:`).
    pub fn freeze_while_preparing(&self, name: &str) -> bool {
        self.freeze_preparing.iter().any(|scene| scene == name)
    }

    /// Whether the thumbnail pass should be queued now, with `frames`
    /// output frames presented. Fires once.
    pub fn thumbnails_due(&mut self, frames: u64) -> bool {
        if self.thumbnails_at.is_some_and(|at| frames >= at) {
            self.thumbnails_at = None;
            return true;
        }
        false
    }

    /// Whether the process should abort now, with `frames` output frames
    /// presented so far.
    pub fn crash_due(&self, frames: u64) -> bool {
        self.crash_at.is_some_and(|at| frames >= at)
    }

    /// Whether the frame loop should freeze now, with `frames` output
    /// frames presented so far. Fires once.
    pub fn hang_due(&mut self, frames: u64) -> bool {
        if self.hang_at.is_some_and(|at| frames >= at) {
            self.hang_at = None;
            return true;
        }
        false
    }

    /// Whether the frame loop should freeze for good now, with `frames`
    /// output frames presented so far. Fires once.
    pub fn freeze_due(&mut self, frames: u64) -> bool {
        if self.freeze_at.is_some_and(|at| frames >= at) {
            self.freeze_at = None;
            return true;
        }
        false
    }

    /// Whether rebuilding on `backend` should fail.
    pub fn rebuild_fails(&self, backend: Backend) -> bool {
        self.fail_rebuild.contains(&backend)
    }

    /// A one-line summary for the log.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.lose_at.is_empty() {
            let frames: Vec<String> = self.lose_at.iter().map(u64::to_string).collect();
            parts.push(format!(
                "lose the context{} after output frame {}",
                if self.guilty { " (guilty reset)" } else { "" },
                frames.join(", ")
            ));
        }
        for loss in &self.lose_preparing {
            parts.push(format!(
                "lose the context whenever {} is being prepared{}",
                loss.scene,
                match loss.status {
                    Some(ResetStatus::Guilty) => " (guilty reset)",
                    Some(ResetStatus::Innocent) => " (innocent reset)",
                    Some(
                        ResetStatus::Unknown | ResetStatus::NoError | ResetStatus::Unsupported,
                    )
                    | None => "",
                }
            ));
        }
        for loss in &self.lose_playing {
            parts.push(format!(
                "lose the context at the first frame of {} playing",
                loss.scene
            ));
        }
        for loss in &self.lose_fading {
            parts.push(format!(
                "lose the context whenever {} fades out",
                loss.scene
            ));
        }
        for loss in &self.lose_previewing {
            parts.push(format!(
                "lose the context when {} is drawn in the preview",
                loss.scene
            ));
        }
        if let Some(each) = self.slow_disk {
            parts.push(format!(
                "each read of a scene folder takes {} ms longer",
                each.as_millis()
            ));
        }
        for (frame, what) in &self.asked {
            parts.push(format!("{what:?} is asked for after output frame {frame}"));
        }
        for scene in &self.freeze_preparing {
            parts.push(format!(
                "freeze the frame loop when {scene} is being prepared"
            ));
        }
        if let Some(text) = &self.never_compiles {
            parts.push(format!("never finish a shader that holds \"{text}\""));
        }
        if let Some(frame) = self.thumbnails_at {
            parts.push(format!(
                "queue the thumbnail pass after output frame {frame}"
            ));
        }
        for backend in &self.fail_rebuild {
            parts.push(format!("rebuilding on {backend} fails"));
        }
        if let Some(frame) = self.hang_at {
            parts.push(format!("freeze the frame loop after output frame {frame}"));
        }
        if let Some(frame) = self.freeze_at {
            parts.push(format!(
                "freeze the frame loop for good after output frame {frame}, as a driver reset does to a context without robustness"
            ));
        }
        for (frame, how) in &self.silent {
            parts.push(match how {
                Silence::Stuck { late, timers } => format!(
                    "the GPU finishes nothing after output frame {frame}{}, and {}",
                    if *timers { "" } else { " (no timer queries)" },
                    late.map_or_else(
                        || "the driver never says so".to_string(),
                        |late| format!("the driver says so {} ms later", late.as_millis())
                    )
                ),
                Silence::Lost => format!(
                    "the swap is stuck for {} s after output frame {frame} and the context draws nothing after it, unreported",
                    STUCK_SWAP.as_secs()
                ),
            });
        }
        if let Some(frame) = self.crash_at {
            parts.push(format!("abort after output frame {frame}"));
        }
        if self.display_off {
            parts.push("take the display to be off".to_string());
        }
        parts.join("; ")
    }
}

/// Tells a new context which shaders never finish (`never-compiles:`). The
/// value is logged, or refused, by [`Faults::from_env`].
pub fn withhold_completion(gl: &strobe_gfx::gl::Gl) {
    let text = std::env::var(ENV)
        .ok()
        .and_then(|value| Faults::parse(&value).ok())
        .and_then(|faults| faults.never_compiles);
    if let Some(text) = text {
        gl.withhold_completion(&text, strobe_gfx::COMPLETION_LIMIT);
    }
}

/// How long [`hang`] freezes the frame loop: past the watchdog's dump
/// threshold (ten seconds) and then some, so the recovery is seen too.
const HANG: std::time::Duration = std::time::Duration::from_secs(15);

/// Freezes the calling thread for [`HANG`]. Only `hang@N` calls it.
pub fn hang() {
    std::thread::sleep(HANG);
}

/// Blocks the calling thread for good and takes a driver reset as
/// confirmed, so the watchdog's restart runs on a healthy driver. Only
/// `freeze@N` calls it.
pub fn freeze() -> ! {
    strobe_diag::restart::assume_reset();
    loop {
        std::thread::park();
    }
}

/// Overflows the stack, as `crash_demo overflow` does: the crash every
/// platform's handler sees (`abort` is `__fastfail` on Windows, which none
/// does). Only `crash@N` calls it.
pub fn crash() -> ! {
    let depth = recurse(0);
    // Unreachable in practice; the opaque condition keeps the optimiser
    // from proving that, so the recursion is real.
    log::error!("the stack survived {depth} frames");
    std::process::exit(101)
}

/// Recurses until the stack is gone.
fn recurse(depth: u64) -> u64 {
    let pad = [depth as u8; 4096];
    let deeper = if std::hint::black_box(true) {
        recurse(depth + 1)
    } else {
        0
    };
    deeper + u64::from(std::hint::black_box(pad)[0])
}

/// `name[=option+option]` of a `lose-context-preparing:` item.
fn preparing_loss(text: &str, item: &str) -> Result<PreparingLoss, String> {
    let (scene, options) = text.split_once('=').unwrap_or((text, ""));
    if scene.trim().is_empty() {
        return Err(format!("`{item}`: name the scene to lose the context on"));
    }
    let mut loss = PreparingLoss {
        scene: scene.trim().to_string(),
        status: None,
        once: false,
        fired: false,
        late: 1,
        after: None,
    };
    for option in options.split('+').map(str::trim).filter(|o| !o.is_empty()) {
        match option {
            "guilty" => loss.status = Some(ResetStatus::Guilty),
            "innocent" => loss.status = Some(ResetStatus::Innocent),
            "unknown" => loss.status = Some(ResetStatus::Unknown),
            "once" => loss.once = true,
            after if after.starts_with("after") => {
                let millis: u64 = after
                    .trim_start_matches("after")
                    .parse()
                    .map_err(|_| format!("`{item}`: `{after}` is not after<ms>, ms a number"))?;
                loss.after = Some(std::time::Duration::from_millis(millis));
            }
            late if late.starts_with("late") => {
                loss.late = late
                    .trim_start_matches("late")
                    .parse()
                    .map_err(|_| format!("`{item}`: `{late}` is not late<N>, N a number"))?;
            }
            _ => {
                return Err(format!(
                    "`{item}`: `{option}` is not guilty, innocent, unknown, once, late<N> or after<ms>"
                ));
            }
        }
    }
    Ok(loss)
}

/// `<frame>[=late<ms>+notimer]` of a `stuck-gpu@` item.
fn stuck_gpu(text: &str, item: &str) -> Result<(u64, Silence), String> {
    let (frame, options) = text.split_once('=').unwrap_or((text, ""));
    let mut late = None;
    let mut timers = true;
    for option in options.split('+').map(str::trim).filter(|o| !o.is_empty()) {
        if option == "notimer" {
            timers = false;
        } else if let Some(millis) = option.strip_prefix("late") {
            let millis: u64 = millis
                .parse()
                .map_err(|_| format!("`{item}`: `{option}` is not late<ms>, ms a number"))?;
            late = Some(std::time::Duration::from_millis(millis));
        } else {
            return Err(format!("`{item}`: `{option}` is not late<ms> or notimer"));
        }
    }
    Ok((frame_number(frame, item)?, Silence::Stuck { late, timers }))
}

/// `<frame>=<what>` of an `ask@` item.
fn asked(text: &str, item: &str) -> Result<(u64, Asked), String> {
    let (frame, what) = text.split_once('=').unwrap_or((text, ""));
    let asked = match what.split_once(':').unwrap_or((what, "")) {
        ("load", scene) if !scene.is_empty() => Asked::Load(scene.to_string()),
        ("preview", scene) if !scene.is_empty() => Asked::Preview(scene.to_string()),
        ("playlist", file) if !file.is_empty() => Asked::Playlist(file.to_string()),
        ("rescan", "") => Asked::Rescan,
        _ => {
            return Err(format!(
                "`{item}`: ask for load:<scene>, preview:<scene>, playlist:<file> or rescan"
            ));
        }
    };
    Ok((frame_number(frame, item)?, asked))
}

fn frame_number(text: &str, item: &str) -> Result<u64, String> {
    text.parse()
        .map_err(|_| format!("`{item}`: `{text}` is not a frame number"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn display_off_is_read_and_described() -> Result<()> {
        let faults = Faults::parse("display-off").map_err(anyhow::Error::msg)?;
        assert!(faults.display_off(), "on");
        assert!(!faults.is_empty(), "counts as a fault, so it is logged");
        assert_eq!(faults.describe(), "take the display to be off", "said");
        assert!(!Faults::default().display_off(), "off by default");
        Ok(())
    }

    #[test]
    fn a_gpu_that_stops_without_a_word_parses_and_fires_once_each() -> Result<()> {
        let mut faults =
            Faults::parse("stuck-gpu@60=late3000,stuck-gpu@60=notimer,silent-loss@90,stuck-gpu@99")
                .map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "it is a fault");
        assert_eq!(faults.silence_due(59), None, "not yet");
        assert_eq!(
            faults.silence_due(60),
            Some(Silence::Stuck {
                late: Some(std::time::Duration::from_secs(3)),
                timers: true
            }),
            "reported three seconds late"
        );
        assert_eq!(
            faults.silence_due(60),
            Some(Silence::Stuck {
                late: None,
                timers: false
            }),
            "without timer queries"
        );
        assert_eq!(faults.silence_due(60), None, "each fires once");
        assert_eq!(faults.silence_due(95), Some(Silence::Lost), "a silent loss");
        assert!(
            Faults::parse("stuck-gpu@60=slowly").is_err(),
            "an unknown option is refused"
        );
        assert!(
            Faults::parse("silent-loss@x").is_err(),
            "so is a non-number"
        );
        Ok(())
    }

    #[test]
    fn a_loss_while_fading_out_fires_at_every_fade_of_its_scene() -> Result<()> {
        let mut faults =
            Faults::parse("lose-context-fading:red=unknown").map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "it is a fault");
        assert_eq!(faults.lose_while_fading("green"), None, "another scene");
        for fade in 0..3 {
            assert_eq!(
                faults.lose_while_fading("red"),
                Some(Some(ResetStatus::Unknown)),
                "fade {fade}: like a scene that hangs at the same place each time"
            );
        }
        Ok(())
    }

    #[test]
    fn what_a_person_asks_for_is_read_and_asked_once() -> Result<()> {
        let mut faults = Faults::parse(
            "ask@9=playlist:C:/shows/a.strobelist, ask@5=load:Deep Field, ask@5=rescan, \
             lose-context-previewing:glow=guilty+once",
        )
        .map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "in force");
        assert_eq!(faults.asked_due(4), None, "not yet");
        assert_eq!(
            faults.asked_due(5),
            Some(Asked::Load("Deep Field".to_string())),
            "a name may hold a space"
        );
        assert_eq!(faults.asked_due(5), Some(Asked::Rescan), "one at a time");
        assert_eq!(faults.asked_due(5), None, "each once");
        assert_eq!(
            faults.asked_due(20),
            Some(Asked::Playlist("C:/shows/a.strobelist".to_string())),
            "a path keeps its colon"
        );
        assert_eq!(
            faults.lose_while_previewing("glow"),
            Some(Some(ResetStatus::Guilty)),
            "with the driver's word"
        );
        assert_eq!(faults.lose_while_previewing("glow"), None, "once");
        let slow = Faults::parse("slow-disk@60").map_err(anyhow::Error::msg)?;
        assert_eq!(
            slow.slow_disk(),
            Some(std::time::Duration::from_millis(60)),
            "a slow disk"
        );
        for bad in [
            "slow-disk@soon",
            "ask@5",
            "ask@x=rescan",
            "ask@5=load:",
            "ask@5=dance:glow",
        ] {
            assert!(Faults::parse(bad).is_err(), "refused: {bad}");
        }
        Ok(())
    }

    #[test]
    fn a_single_loss_parses() -> Result<()> {
        let faults = Faults::parse("lose-context@60").map_err(anyhow::Error::msg)?;
        assert_eq!(faults.lose_at, [60], "one frame");
        assert!(faults.fail_rebuild.is_empty(), "nothing else");
        Ok(())
    }

    #[test]
    fn a_guilty_loss_parses_and_says_so() -> Result<()> {
        let faults = Faults::parse("lose-context-guilty@90").map_err(anyhow::Error::msg)?;
        assert_eq!(faults.lose_at, [90], "one frame");
        assert!(faults.loss_is_guilty(), "the driver blames the scene");
        let plain = Faults::parse("lose-context@90").map_err(anyhow::Error::msg)?;
        assert!(!plain.loss_is_guilty(), "a plain loss blames no one");
        assert!(
            faults.describe().contains("guilty"),
            "the log line says it: {}",
            faults.describe()
        );
        Ok(())
    }

    #[test]
    fn bare_numbers_extend_the_last_loss_and_the_list_is_sorted() -> Result<()> {
        let faults = Faults::parse("lose-context@120, 60 ,200").map_err(anyhow::Error::msg)?;
        assert_eq!(faults.lose_at, [60, 120, 200], "sorted");
        Ok(())
    }

    #[test]
    fn a_rebuild_failure_names_its_backend() -> Result<()> {
        let faults =
            Faults::parse("lose-context@5,fail-rebuild:native").map_err(anyhow::Error::msg)?;
        assert!(faults.rebuild_fails(Backend::Native), "native fails");
        assert!(!faults.rebuild_fails(Backend::Angle), "angle does not");
        Ok(())
    }

    #[test]
    fn a_bare_number_after_a_rebuild_item_is_an_error() {
        let result = Faults::parse("fail-rebuild:native,60");
        assert!(result.is_err(), "60 belongs to nothing: {result:?}");
    }

    #[test]
    fn nonsense_is_reported_with_the_grammar() {
        for bad in [
            "lose-context",
            "lose-context@soon",
            "fail-rebuild:vulkan",
            "explode@5",
        ] {
            let result = Faults::parse(bad);
            assert!(result.is_err(), "`{bad}` should not parse: {result:?}");
        }
        let message = Faults::parse("explode@5").err().unwrap_or_default();
        assert!(
            message.contains("lose-context@"),
            "grammar shown: {message}"
        );
    }

    #[test]
    fn empty_means_no_faults() -> Result<()> {
        assert!(
            Faults::parse("").map_err(anyhow::Error::msg)?.is_empty(),
            "empty"
        );
        assert!(
            Faults::parse(" , ").map_err(anyhow::Error::msg)?.is_empty(),
            "blanks"
        );
        Ok(())
    }

    #[test]
    fn each_loss_fires_once_when_its_frame_is_reached() -> Result<()> {
        let mut faults = Faults::parse("lose-context@60,120").map_err(anyhow::Error::msg)?;
        assert!(!faults.lose_context_due(59), "too early");
        assert!(faults.lose_context_due(60), "first");
        assert!(!faults.lose_context_due(60), "only once");
        assert!(!faults.lose_context_due(119), "between");
        assert!(faults.lose_context_due(120), "second");
        assert!(!faults.lose_context_due(10_000), "none left");
        Ok(())
    }

    #[test]
    fn a_late_check_still_fires_a_loss_that_was_passed() -> Result<()> {
        let mut faults = Faults::parse("lose-context@60").map_err(anyhow::Error::msg)?;
        assert!(faults.lose_context_due(75), "passed frames count");
        Ok(())
    }

    #[test]
    fn hang_is_parsed_and_fires_once() -> anyhow::Result<()> {
        let mut faults = Faults::parse("hang@120").map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "configured");
        assert!(!faults.hang_due(119), "not before");
        assert!(faults.hang_due(120), "at the frame");
        assert!(!faults.hang_due(121), "only once");
        Ok(())
    }

    #[test]
    fn freeze_is_parsed_and_fires_once() -> anyhow::Result<()> {
        let mut faults = Faults::parse("freeze@90").map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "configured");
        assert!(!faults.freeze_due(89), "not before");
        assert!(faults.freeze_due(90), "at the frame");
        assert!(!faults.freeze_due(91), "only once");
        assert!(Faults::parse("freeze@later").is_err(), "a frame number");
        Ok(())
    }

    #[test]
    fn a_loss_while_a_named_scene_is_prepared_parses_and_fires_every_time() -> Result<()> {
        let mut faults = Faults::parse("lose-context-preparing:glow, lose-context@60")
            .map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "configured");
        assert_eq!(faults.lose_while_preparing("glow"), Some(None), "named");
        assert_eq!(faults.lose_while_preparing("glow"), Some(None), "again");
        assert_eq!(faults.lose_while_preparing("aurora"), None, "not another");
        assert!(
            faults.describe().contains("glow is being prepared"),
            "described: {}",
            faults.describe()
        );
        assert!(
            Faults::parse("lose-context-preparing:").is_err(),
            "a scene is named"
        );
        Ok(())
    }

    #[test]
    fn a_playing_loss_fires_for_its_scene_and_says_what_the_driver_says() -> Result<()> {
        let mut faults =
            Faults::parse("lose-context-playing:a=unknown+once,lose-context-playing:b")
                .map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "it is a fault");
        assert!(
            faults.has_preparing_loss(),
            "the app reads the status for it"
        );
        assert_eq!(
            faults.lose_while_playing("a"),
            Some(Some(ResetStatus::Unknown)),
            "named, with the status"
        );
        assert_eq!(faults.lose_while_playing("a"), None, "once");
        assert_eq!(faults.lose_while_playing("b"), Some(None), "no word");
        assert_eq!(faults.lose_while_playing("b"), Some(None), "every time");
        assert_eq!(faults.lose_while_playing("c"), None, "not another");
        assert_eq!(
            faults.lose_while_preparing("a"),
            None,
            "and it is not a preparing loss"
        );
        Ok(())
    }

    #[test]
    fn a_preparing_loss_can_say_what_the_driver_says_and_fire_once() -> Result<()> {
        let mut faults = Faults::parse(
            "lose-context-preparing:a=guilty,lose-context-preparing:b=innocent+once,lose-context-preparing:c=once",
        )
        .map_err(anyhow::Error::msg)?;
        assert_eq!(
            faults.lose_while_preparing("a"),
            Some(Some(ResetStatus::Guilty)),
            "guilty"
        );
        assert_eq!(
            faults.lose_while_preparing("b"),
            Some(Some(ResetStatus::Innocent)),
            "innocent"
        );
        assert_eq!(faults.lose_while_preparing("b"), None, "once");
        assert_eq!(
            faults.lose_while_preparing("c"),
            Some(None),
            "unknown, once"
        );
        assert_eq!(faults.lose_while_preparing("c"), None, "once");
        assert!(
            Faults::parse("lose-context-preparing:a=sulky").is_err(),
            "an unknown option"
        );
        Ok(())
    }

    #[test]
    fn a_preparing_loss_can_be_read_late() -> Result<()> {
        let faults =
            Faults::parse("lose-context-preparing:a=innocent+late3,lose-context-preparing:b")
                .map_err(anyhow::Error::msg)?;
        assert_eq!(faults.lose_after("a"), 3, "late3");
        assert_eq!(faults.lose_after("b"), 1, "at once by default");
        assert!(
            Faults::parse("lose-context-preparing:a=lateX").is_err(),
            "a number is needed"
        );
        Ok(())
    }

    #[test]
    fn unknown_is_a_status_and_no_status_is_none() -> Result<()> {
        let mut faults = Faults::parse("lose-context-preparing:a=unknown,lose-context-preparing:b")
            .map_err(anyhow::Error::msg)?;
        assert_eq!(
            faults.lose_while_preparing("a"),
            Some(Some(ResetStatus::Unknown)),
            "a driver that answers unknown"
        );
        assert_eq!(
            faults.lose_while_preparing("b"),
            Some(None),
            "a driver that gives no status stays none"
        );
        Ok(())
    }

    #[test]
    fn a_preparing_loss_can_hang_the_gpu_first() -> Result<()> {
        let faults = Faults::parse("lose-context-preparing:a=guilty+after2500")
            .map_err(anyhow::Error::msg)?;
        assert_eq!(
            faults.lose_hang("a"),
            Some(std::time::Duration::from_millis(2500)),
            "after2500"
        );
        assert_eq!(faults.lose_hang("b"), None, "not another");
        assert!(
            Faults::parse("lose-context-preparing:a=afterX").is_err(),
            "a number is needed"
        );
        Ok(())
    }

    #[test]
    fn freezing_while_preparing_and_queuing_thumbnails_parse() -> Result<()> {
        let mut faults =
            Faults::parse("freeze-preparing:glow,thumbnails@30").map_err(anyhow::Error::msg)?;
        assert!(faults.freeze_while_preparing("glow"), "named");
        assert!(!faults.freeze_while_preparing("dusk"), "not another");
        assert!(!faults.thumbnails_due(29), "early");
        assert!(faults.thumbnails_due(30), "due");
        assert!(!faults.thumbnails_due(31), "once");
        assert!(Faults::parse("freeze-preparing:").is_err(), "a scene");
        let never = Faults::parse("never-compiles:Kaleido Tunnel").map_err(anyhow::Error::msg)?;
        assert_eq!(never.never_compiles.as_deref(), Some("Kaleido Tunnel"));
        assert!(!never.is_empty(), "it is a fault: {}", never.describe());
        assert!(Faults::parse("never-compiles:").is_err(), "some text");
        Ok(())
    }

    #[test]
    fn crash_is_parsed_and_fires_at_its_frame() -> anyhow::Result<()> {
        let faults = Faults::parse("crash@300").map_err(anyhow::Error::msg)?;
        assert!(!faults.is_empty(), "configured");
        assert!(!faults.crash_due(299), "not before");
        assert!(faults.crash_due(300), "at the frame");
        assert!(
            faults.describe().contains("abort after output frame 300"),
            "described: {}",
            faults.describe()
        );
        assert!(Faults::parse("crash@soon").is_err(), "a frame number");
        Ok(())
    }
}
