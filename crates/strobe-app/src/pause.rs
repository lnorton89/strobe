// ============================================================================
// Module:       strobe_app::pause
// Description:  Whether the free-running scene is stopped, the step waiting
//               to be taken, and why a pause is refused or ended.
//
// Dependencies: crate::session (STEP_DT)
// ============================================================================

//! Pause is a skipped advance (D1330).
//!
//! A paused scene is not advanced at all, so its `TIME`, `FRAMECOUNT`,
//! script, audio uniforms and feedback buffers stand still, and the output
//! and the preview go on presenting the frame it stopped on. A step takes
//! exactly one frame of [`STEP_DT`].
//!
//! Only a scene that runs by itself can be paused: see [`refusal`].

use crate::session::STEP_DT;

/// What the output is doing besides playing one scene.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Situation {
    /// A scene is playing.
    pub scene: bool,
    /// A playlist is loaded.
    pub playlist: bool,
    /// The last scene by hand is still fading out.
    pub changing: bool,
    /// The staged scene is on the output, or being taken there.
    pub mixing: bool,
}

/// Why the scene cannot be paused now, or `Ok` when it can. A paused scene
/// that gets into one of these is resumed.
pub fn refusal(now: Situation) -> Result<(), &'static str> {
    if now.playlist {
        Err(
            "Pause is for one scene by itself. A playlist is running: use Hold (Space) to \
             keep its cue. Nothing was paused.",
        )
    } else if !now.scene {
        Err("Nothing is playing to pause.")
    } else if now.changing {
        Err("A scene change is under way. Pause when it has finished.")
    } else if now.mixing {
        Err("The staged scene is mixed into the output. Take or eject it, then pause.")
    } else {
        Ok(())
    }
}

/// The pause itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pause {
    paused: bool,
    step: bool,
}

impl Pause {
    /// Whether the scene is stopped.
    pub const fn is_paused(self) -> bool {
        self.paused
    }

    /// Stops the scene where it is.
    pub fn pause(&mut self) {
        *self = Self {
            paused: true,
            step: false,
        };
    }

    /// Lets it run again.
    pub fn resume(&mut self) {
        *self = Self::default();
    }

    /// Asks for one frame; nothing while the scene runs.
    pub fn step(&mut self) {
        self.step = self.paused;
    }

    /// The `dt` the scene advances by this frame, given the measured one:
    /// `None` leaves it, and its picture, as they are.
    pub fn frame_dt(&mut self, measured: f32) -> Option<f32> {
        if !self.paused {
            Some(measured)
        } else if std::mem::take(&mut self.step) {
            Some(STEP_DT)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_gives_one_nominal_frame_and_only_while_paused() {
        let mut pause = Pause::default();
        pause.step();
        assert_eq!(
            pause.frame_dt(0.5),
            Some(0.5),
            "running takes the measured dt"
        );
        pause.pause();
        assert_eq!(
            pause.frame_dt(0.5),
            None,
            "a step asked while running is not kept"
        );
        pause.step();
        pause.step();
        assert_eq!(pause.frame_dt(0.5), Some(STEP_DT), "one frame");
        assert_eq!(pause.frame_dt(0.5), None, "however often it was asked");
        pause.resume();
        assert_eq!(pause.frame_dt(0.25), Some(0.25), "running again");
    }

    #[test]
    fn only_a_scene_by_itself_is_paused() {
        let alone = Situation {
            scene: true,
            ..Situation::default()
        };
        assert!(refusal(alone).is_ok(), "one scene by itself");
        for not in [
            Situation::default(),
            Situation {
                playlist: true,
                ..alone
            },
            Situation {
                changing: true,
                ..alone
            },
            Situation {
                mixing: true,
                ..alone
            },
        ] {
            assert!(refusal(not).is_err(), "{not:?}");
        }
    }
}
