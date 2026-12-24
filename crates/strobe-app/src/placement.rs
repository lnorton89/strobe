// ============================================================================
// Module:       strobe_app::placement
// Description:  Where a window is, kept so that a rebuilt one goes back
//               there: across monitors, scales, minimising and unplugging.
//
// Dependencies: winit (sizes)
// ============================================================================

//! Putting a window back (D1295).
//!
//! A lost GL context takes both windows with it, and the pair that replaces
//! them is made where the old ones were. Asking the old window where it is
//! goes wrong four ways, each of which leaves an operator with no controls or
//! an audience with the wrong picture:
//!
//! - **Minimised.** Windows parks a minimised window at -32000, -32000, with
//!   no size, and no longer calls it maximised.
//! - **Another scale.** A new window is made on the main monitor and moved. At
//!   the move Windows scales it by the two monitors' scales, so a size in
//!   pixels taken on a 200 % monitor came back doubled.
//! - **Maximised elsewhere.** A maximised window with no place comes up on the
//!   main monitor, which in a two-monitor rig can be the projector.
//! - **Unplugged.** A place on a monitor that has gone is nowhere, and Windows
//!   moves only the windows that are open when a monitor goes.
//!
//! [`Place`] is looked at whenever a window changes, ignores what a minimised
//! one says, and gives its size in units of the monitor's scale.
//! Coordinates are the virtual desktop's, where monitors left of or above the
//! main one are negative.

use winit::dpi::{LogicalSize, PhysicalSize};

/// How far from a monitor's top-left corner a window is put, in pixels: its
/// title bar and the monitor's own corner both stay in reach.
pub const MONITOR_INSET: i32 = 40;

/// What the window system says of a window now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    /// The client area, in pixels.
    pub size: [u32; 2],
    /// The scale of the monitor it is on (1.0 is 100 percent).
    pub scale: f64,
    /// The outer top-left corner, if the system tells it.
    pub position: Option<[i32; 2]>,
    /// The top-left corner of the monitor it is on.
    pub monitor: Option<[i32; 2]>,
    /// Whether it is maximised.
    pub maximized: bool,
    /// Whether it is minimised.
    pub minimised: bool,
}

/// A monitor's corner and size, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    /// The top-left corner in the virtual desktop.
    pub position: [i32; 2],
    /// Its size.
    pub size: [u32; 2],
}

/// Where a window was when it was last up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place(Option<Seen>);

/// How to open a window so that it is where it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Opening {
    /// Its size, or `None` for the default.
    pub size: Option<LogicalSize<f64>>,
    /// Its outer top-left corner, or `None` to leave it to the system.
    pub position: Option<[i32; 2]>,
    /// Whether it opens maximised.
    pub maximized: bool,
}

impl Place {
    /// A window nothing is known of yet.
    pub const UNKNOWN: Self = Self(None);

    /// Takes in what the window is now, unless it is minimised.
    pub fn look(&mut self, seen: Seen) {
        if !seen.minimised && !seen.size.contains(&0) {
            self.0 = Some(seen);
        }
    }

    /// How to open it again with `screens` connected.
    #[must_use]
    pub fn opening(&self, screens: &[Screen]) -> Option<Opening> {
        let seen = self.0?;
        if seen.maximized {
            // The system sizes it; the corner only says which monitor.
            return Some(Opening {
                size: None,
                position: seen
                    .monitor
                    .filter(|corner| screens.iter().any(|s| s.position == *corner))
                    .map(|[x, y]| {
                        [
                            x.saturating_add(MONITOR_INSET),
                            y.saturating_add(MONITOR_INSET),
                        ]
                    }),
                maximized: true,
            });
        }
        let scale = if winit::dpi::validate_scale_factor(seen.scale) {
            seen.scale
        } else {
            1.0
        };
        Some(Opening {
            size: Some(PhysicalSize::new(seen.size[0], seen.size[1]).to_logical(scale)),
            position: seen
                .position
                .filter(|corner| screens.iter().any(|s| in_reach(*corner, seen.size[0], *s))),
            maximized: false,
        })
    }
}

/// Whether enough of the top of a window `width` wide at `corner` is on
/// `screen` to see it and take hold of it.
fn in_reach(corner: [i32; 2], width: u32, screen: Screen) -> bool {
    /// How much of the title bar has to show, in pixels.
    const HOLD: i64 = 64;
    /// How far above the screen the top may be: Windows puts a snapped
    /// window's invisible border there.
    const ABOVE: i64 = 16;
    let [x, y] = corner.map(i64::from);
    let [left, top] = screen.position.map(i64::from);
    let [w, h] = screen.size.map(i64::from);
    let shown = (x + i64::from(width)).min(left + w) - x.max(left);
    shown >= HOLD.min(i64::from(width)) && y >= top - ABOVE && y <= top + h - HOLD
}

/// `wanted` if it is among `now`. A monitor that has gone since the list was
/// made cannot be asked anything: winit panics on its size.
pub fn still_there<M: PartialEq>(wanted: Option<M>, now: impl IntoIterator<Item = M>) -> Option<M> {
    let wanted = wanted?;
    now.into_iter().any(|m| m == wanted).then_some(wanted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    /// The operator's laptop, the main monitor, at 100 percent.
    const LAPTOP: Screen = Screen {
        position: [0, 0],
        size: [1920, 1080],
    };
    /// A 4K monitor left of it and higher, at 200 percent.
    const LEFT: Screen = Screen {
        position: [-3840, -400],
        size: [3840, 2160],
    };
    /// A projector above it.
    const ABOVE: Screen = Screen {
        position: [200, -768],
        size: [1024, 768],
    };
    const ALL: [Screen; 3] = [LAPTOP, LEFT, ABOVE];

    const ON_LEFT: Seen = Seen {
        size: [1920, 1080],
        scale: 2.0,
        position: Some([-3000, -100]),
        monitor: Some([-3840, -400]),
        maximized: false,
        minimised: false,
    };

    fn opening(seen: &[Seen], screens: &[Screen]) -> Result<Opening> {
        let mut place = Place::UNKNOWN;
        for each in seen {
            place.look(*each);
        }
        place
            .opening(screens)
            .ok_or_else(|| anyhow!("a window that was seen has a place"))
    }

    /// The size on the monitor it is moved to, as winit and Windows make it:
    /// made at the main monitor's scale, then scaled by the move.
    fn after_the_move(size: LogicalSize<f64>, main: f64, to: f64) -> [u32; 2] {
        let made: PhysicalSize<u32> = size.to_physical(main);
        made.to_logical::<f64>(main).to_physical::<u32>(to).into()
    }

    #[test]
    fn a_window_on_a_monitor_of_another_scale_keeps_its_size() -> Result<()> {
        for (main, to) in [(1.0, 2.0), (2.0, 1.0), (1.25, 1.5), (1.0, 1.0)] {
            let seen = Seen {
                size: [1920, 1080],
                scale: to,
                ..ON_LEFT
            };
            let found = opening(&[seen], &ALL)?;
            let size = found.size.ok_or_else(|| anyhow!("a windowed size"))?;
            let [w, h] = after_the_move(size, main, to);
            assert!(
                w.abs_diff(1920) <= 1 && h.abs_diff(1080) <= 1,
                "main at {main}, the window's monitor at {to}: {w}x{h}"
            );
            assert_eq!(found.position, Some([-3000, -100]), "negative and kept");
        }
        Ok(())
    }

    #[test]
    fn a_minimised_window_goes_back_to_where_it_was_up() -> Result<()> {
        let parked = Seen {
            size: [0, 0],
            scale: 1.0,
            position: Some([-32000, -32000]),
            monitor: Some([0, 0]),
            maximized: false,
            minimised: true,
        };
        let up = Seen {
            maximized: true,
            position: Some([-3848, -408]),
            size: [3840, 2100],
            ..ON_LEFT
        };
        assert_eq!(
            opening(&[up, parked], &ALL)?,
            Opening {
                size: None,
                position: Some([-3800, -360]),
                maximized: true
            },
            "maximised, on the monitor it was on"
        );
        assert_eq!(
            opening(&[ON_LEFT, parked], &ALL)?,
            opening(&[ON_LEFT], &ALL)?,
            "a windowed one, the same"
        );
        let mut place = Place::UNKNOWN;
        place.look(parked);
        assert_eq!(place.opening(&ALL), None, "never seen up");
        Ok(())
    }

    #[test]
    fn a_place_on_a_monitor_that_went_is_left_to_the_system() -> Result<()> {
        assert_eq!(opening(&[ON_LEFT], &[LAPTOP])?.position, None, "windowed");
        let maximized = Seen {
            maximized: true,
            ..ON_LEFT
        };
        let found = opening(&[maximized], &[LAPTOP])?;
        assert_eq!((found.position, found.maximized), (None, true), "maximised");
        Ok(())
    }

    #[test]
    fn a_window_in_reach_is_one_whose_title_bar_can_be_held() {
        for (corner, reach, why) in [
            ([-8, 0], true, "snapped to the left edge"),
            ([1900, 500], false, "20 pixels of it show"),
            ([1800, 500], true, "120 pixels show"),
            (
                [-900, 200],
                true,
                "its right 60 on the laptop, the rest on the left one",
            ),
            ([300, -700], true, "on the projector above"),
            ([300, 1070], false, "under the bottom"),
            ([-5000, 0], false, "past the left monitor"),
            (
                [-32000, -32000],
                false,
                "where Windows parks minimised ones",
            ),
            ([i32::MAX, i32::MIN], false, "the ends of the range"),
        ] {
            assert_eq!(
                ALL.iter().any(|screen| in_reach(corner, 960, *screen)),
                reach,
                "{corner:?}: {why}"
            );
        }
    }

    #[test]
    fn a_monitor_that_went_is_not_gone_to() {
        assert_eq!(still_there(Some(2), [1, 2]), Some(2), "there");
        assert_eq!(still_there(Some(2), [1]), None, "gone");
        assert_eq!(still_there(None, [1]), None, "none asked for");
    }
}
