// ============================================================================
// Module:       strobe_app::output_monitor
// Description:  The monitor chosen for the output, followed across monitor
//               list refreshes by what it is (name, position, size) rather
//               than by its place in the list, and one the command line
//               named that is not connected yet. Pure, no winit.
//
// Dependencies: none
// ============================================================================

//! Which monitor the output belongs on (D400).
//!
//! The app re-reads the monitor list every couple of seconds. A place in
//! that list is not a monitor: unplug a projector, or let Windows renumber
//! its displays after a change, and the same place names another monitor,
//! possibly the operator's own, which F11 or the picker would then cover
//! with the show. The handle is no better, since Windows can issue a new
//! one after a display change. So the choice is kept as an [`Identity`]
//! (the name the system gives the monitor, its position on the desktop and
//! its size) and looked up again in each new list ([`Chosen::follow`]).
//!
//! - **Found as it was:** the same name, position and size.
//! - **Found changed:** exactly one monitor with the same (known) name and
//!   either the same position (its mode changed) or the same size (the
//!   desktop was rearranged). A name is needed for this, and only one
//!   candidate may fit, so a guess between two is never made.
//! - **Gone:** nothing is chosen until it comes back. F11 then does what it
//!   does when nothing was ever chosen: fullscreen on the monitor the
//!   output is on. The identity is remembered, so a projector that blinks
//!   off and on is chosen again when it returns; choosing another monitor
//!   replaces it.
//!
//! ## A fullscreen output whose monitor goes (D1292)
//!
//! Windows moves the window to a monitor that is left, and winit then fits
//! it to that one: the show covers the operator's controls, with nothing to
//! click but Alt+Tab, and stays there when the projector is back.
//! [`Fullscreen`] notices both from the same refresh and says what to do:
//! leave fullscreen, and go back.

/// What identifies a monitor across refreshes of the list, and from one run
/// to the next (D1261).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Identity {
    /// The name the system reports (`\\.\DISPLAY2` on Windows), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The top-left corner on the desktop, in physical pixels.
    pub position: [i32; 2],
    /// The size in physical pixels.
    pub size: [u32; 2],
}

/// What a refresh did to the choice, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Followed {
    /// Nothing is chosen, or the chosen monitor kept its place.
    Same,
    /// The chosen monitor is at another place in the list now.
    Moved {
        /// Its old place.
        from: usize,
        /// Its new place.
        to: usize,
    },
    /// The chosen monitor is not in the list.
    Lost,
    /// The chosen monitor, gone before, is back at this place.
    Found(usize),
}

/// The output's monitor: what was chosen, and where it is in the current
/// list.
#[derive(Debug, Default)]
pub struct Chosen {
    /// What was chosen, kept while it is gone.
    identity: Option<Identity>,
    /// Its place in the current list, while it is in it.
    index: Option<usize>,
}

impl Chosen {
    /// The monitor chosen in an earlier run, looked for in the first list
    /// read ([`Self::follow`]).
    pub fn remembered(identity: Option<Identity>) -> Self {
        Self {
            identity,
            index: None,
        }
    }

    /// What was chosen, there or gone.
    pub fn identity(&self) -> Option<&Identity> {
        self.identity.as_ref()
    }

    /// The chosen monitor's place in the current list, if it is in it.
    pub fn index(&self) -> Option<usize> {
        self.index
    }

    /// Chooses the monitor at `index` of `monitors`. Returns whether there
    /// is one there; if not, the choice is unchanged.
    pub fn choose(&mut self, index: usize, monitors: &[Identity]) -> bool {
        let Some(monitor) = monitors.get(index) else {
            return false;
        };
        self.identity = Some(monitor.clone());
        self.index = Some(index);
        true
    }

    /// Finds the chosen monitor in a newly read list.
    pub fn follow(&mut self, monitors: &[Identity]) -> Followed {
        let Some(identity) = self.identity.as_mut() else {
            return Followed::Same;
        };
        let before = self.index;
        let found = find(identity, monitors);
        if let Some(monitor) = found.and_then(|at| monitors.get(at)) {
            // A changed mode or place is the monitor's new identity, so the
            // next change is measured from it.
            monitor.clone_into(identity);
        }
        self.index = found;
        match (before, found) {
            (Some(from), Some(to)) if from != to => Followed::Moved { from, to },
            (Some(_), Some(_)) | (None, None) => Followed::Same,
            (Some(_), None) => Followed::Lost,
            (None, Some(at)) => Followed::Found(at),
        }
    }
}

/// A monitor the command line asked for (`--output-monitor N`) that was
/// not connected at launch: a projector switched on after the machine
/// booted (D451). The request is kept until the list is long enough to
/// have that number, then carried out once; the operator choosing a monitor
/// or pressing F11 first drops it, so a late projector never takes the
/// output from where a person has put it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Awaited {
    /// The place in the list the command line named, numbered from 0.
    index: Option<usize>,
    /// Whether the output is to go fullscreen there (`--fullscreen`).
    fullscreen: bool,
}

impl Awaited {
    /// Waits for the monitor at `index`, to be made fullscreen on it if
    /// `fullscreen`.
    pub fn new(index: usize, fullscreen: bool) -> Self {
        Self {
            index: Some(index),
            fullscreen,
        }
    }

    /// The place still waited for, if any.
    pub fn index(&self) -> Option<usize> {
        self.index
    }

    /// Stops waiting: someone placed the output by hand.
    pub fn cancel(&mut self) {
        self.index = None;
    }

    /// With `count` monitors connected now: the place to move the output to
    /// and whether to make it fullscreen there, the first time the awaited
    /// monitor is in the list; then nothing.
    pub fn arrived(&mut self, count: usize) -> Option<(usize, bool)> {
        let index = self.index.filter(|&index| index < count)?;
        self.index = None;
        Some((index, self.fullscreen))
    }
}

/// What to do with a fullscreen output after a refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing changed for it.
    Stay,
    /// Its monitor is gone and it covers another: leave fullscreen.
    Leave,
    /// Its monitor is back at this place in the list: fullscreen there.
    Return(usize),
}

/// The monitor a fullscreen output is on, or was on when it went.
#[derive(Debug, Default)]
pub struct Fullscreen {
    on: Option<Identity>,
    gone: bool,
}

impl Fullscreen {
    /// Looks at a newly read list, with the place in it of the monitor the
    /// output is fullscreen on, if it is.
    pub fn follow(&mut self, monitors: &[Identity], covers: Option<usize>) -> Step {
        let there = self.on.as_ref().and_then(|on| find(on, monitors));
        if self.gone {
            return there.map_or(Step::Stay, |at| {
                self.gone = false;
                self.on = monitors.get(at).cloned();
                Step::Return(at)
            });
        }
        // No monitor at all is a screen being switched or a session locked:
        // the window has not been put anywhere yet.
        if monitors.is_empty() {
            return Step::Stay;
        }
        match covers.and_then(|at| monitors.get(at)) {
            Some(_) if self.on.is_some() && there.is_none() => {
                self.gone = true;
                Step::Leave
            }
            now => {
                self.on = now.cloned();
                Step::Stay
            }
        }
    }

    /// The operator placed or hid the output: that is where it stays.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// Where `identity` is in `monitors`: exactly, or as the one monitor with
/// its name and either its position or its size.
fn find(identity: &Identity, monitors: &[Identity]) -> Option<usize> {
    if let Some(at) = monitors.iter().position(|monitor| monitor == identity) {
        return Some(at);
    }
    let name = identity.name.as_ref()?;
    let mut candidates = monitors.iter().enumerate().filter(|(_, monitor)| {
        monitor.name.as_ref() == Some(name)
            && (monitor.position == identity.position || monitor.size == identity.size)
    });
    let (at, _) = candidates.next()?;
    candidates.next().is_none().then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn monitor(name: &str, x: i32, width: u32) -> Identity {
        Identity {
            name: Some(name.to_owned()),
            position: [x, 0],
            size: [width, 1080],
        }
    }

    /// The venue: the operator's laptop panel, then two projectors.
    fn venue() -> Vec<Identity> {
        vec![
            monitor(r"\\.\DISPLAY1", 0, 1920),
            monitor(r"\\.\DISPLAY2", 1920, 1920),
            monitor(r"\\.\DISPLAY3", 3840, 1280),
        ]
    }

    #[test]
    fn an_unplugged_monitor_never_leaves_its_place_to_another() -> Result<()> {
        let mut monitors = venue();
        let mut chosen = Chosen::default();
        assert!(chosen.choose(2, &monitors), "the third monitor exists");
        // DISPLAY2 is unplugged: the list closes up, and place 2 is gone,
        // while place 1 is now the third projector.
        monitors.remove(1);
        assert_eq!(
            chosen.follow(&monitors),
            Followed::Moved { from: 2, to: 1 },
            "it moved up when the one before it went"
        );
        assert_eq!(
            chosen.index(),
            Some(1),
            "the same projector, at its new place"
        );

        // Now the chosen one goes: nothing is chosen, not the next one along.
        let mut chosen = Chosen::default();
        let mut monitors = venue();
        assert!(chosen.choose(1, &monitors), "the second monitor exists");
        monitors.remove(1);
        assert_ne!(
            monitors.get(1),
            Some(&venue()[1]),
            "the old place names another monitor now"
        );
        assert_eq!(
            chosen.follow(&monitors),
            Followed::Lost,
            "the chosen monitor went"
        );
        assert_eq!(chosen.index(), None, "nothing chosen while it is gone");
        assert_eq!(chosen.follow(&monitors), Followed::Same, "said once");

        // Plugged back in, at the end of the list: chosen again.
        monitors.push(venue()[1].clone());
        assert_eq!(chosen.follow(&monitors), Followed::Found(2), "it came back");
        assert_eq!(chosen.index(), Some(2), "followed back");
        Ok(())
    }

    #[test]
    fn a_reordered_list_keeps_the_same_monitor() -> Result<()> {
        let mut monitors = venue();
        let mut chosen = Chosen::default();
        assert!(chosen.choose(0, &monitors), "the first monitor exists");
        monitors.reverse();
        assert_eq!(
            chosen.follow(&monitors),
            Followed::Moved { from: 0, to: 2 },
            "it moved to the end"
        );
        assert_eq!(
            chosen.index().and_then(|at| monitors.get(at)),
            Some(&venue()[0]),
            "still the operator's chosen monitor"
        );
        Ok(())
    }

    #[test]
    fn a_monitor_whose_mode_or_place_changed_is_followed_by_its_name() -> Result<()> {
        let mut monitors = venue();
        let mut chosen = Chosen::default();
        assert!(chosen.choose(1, &monitors), "the second monitor exists");
        // The projector came back at another resolution.
        if let Some(projector) = monitors.get_mut(1) {
            projector.size = [1280, 720];
        }
        assert_eq!(
            chosen.follow(&monitors),
            Followed::Same,
            "a new mode is the same monitor"
        );
        assert_eq!(chosen.index(), Some(1), "same name and position");
        // Then the desktop was rearranged: same name and size, new place.
        if let Some(projector) = monitors.get_mut(1) {
            projector.position = [-1280, 0];
        }
        assert_eq!(chosen.index(), Some(1), "unchanged before the refresh");
        assert_eq!(
            chosen.follow(&monitors),
            Followed::Same,
            "a new place is the same monitor"
        );
        assert_eq!(chosen.index(), Some(1), "same name and size");
        // Both at once is another monitor as far as anyone can tell.
        if let Some(projector) = monitors.get_mut(1) {
            projector.position = [5000, 0];
            projector.size = [3840, 2160];
        }
        assert_eq!(
            chosen.follow(&monitors),
            Followed::Lost,
            "a new mode and place is not"
        );
        Ok(())
    }

    #[test]
    fn a_partial_match_is_never_a_guess_between_two_or_without_a_name() -> Result<()> {
        // Two monitors that share a name (a system that reports a model
        // name, say) and the chosen one's size: which one it became cannot
        // be told, so neither is chosen.
        let twin = |x| monitor("Projector", x, 1920);
        let mut monitors = vec![twin(0), twin(1920), twin(3840)];
        let mut chosen = Chosen::default();
        assert!(chosen.choose(2, &monitors), "the third monitor exists");
        monitors.remove(2);
        assert_eq!(chosen.follow(&monitors), Followed::Lost, "two candidates");

        let unnamed = |x| Identity {
            name: None,
            position: [x, 0],
            size: [1920, 1080],
        };
        let mut monitors = vec![unnamed(0), unnamed(1920)];
        let mut chosen = Chosen::default();
        assert!(chosen.choose(1, &monitors), "the second monitor exists");
        monitors.remove(1);
        assert_eq!(
            chosen.follow(&monitors),
            Followed::Lost,
            "a size alone is not a monitor"
        );
        Ok(())
    }

    #[test]
    fn a_monitor_asked_for_before_it_is_connected_is_taken_when_it_appears() -> Result<()> {
        // `--output-monitor 2 --fullscreen` with only the laptop panel on at
        // boot: the projector is switched on a minute later.
        let mut panel_only = venue();
        panel_only.truncate(1);
        let mut chosen = Chosen::default();
        assert!(
            !chosen.choose(1, &panel_only),
            "monitor 2 is not there at launch"
        );
        let mut awaited = Awaited::new(1, true);
        assert_eq!(awaited.arrived(panel_only.len()), None, "still waiting");
        assert_eq!(awaited.index(), Some(1), "and remembered");
        let both = venue();
        assert_eq!(
            awaited.arrived(both.len()),
            Some((1, true)),
            "the projector is on: move there and go fullscreen"
        );
        assert!(chosen.choose(1, &both), "which the caller then chooses");
        assert_eq!(
            awaited.arrived(both.len()),
            None,
            "once: a later refresh does not move it again"
        );

        let mut placed_by_hand = Awaited::new(1, false);
        placed_by_hand.cancel();
        assert_eq!(
            placed_by_hand.arrived(both.len()),
            None,
            "an operator's own choice wins over the late projector"
        );
        assert_eq!(Awaited::default().arrived(3), None, "nothing asked for");
        Ok(())
    }

    #[test]
    fn a_show_whose_projector_goes_uncovers_the_controls_and_goes_back() -> Result<()> {
        let all = venue();
        let mut left = venue();
        left.remove(1);
        let mut output = Fullscreen::default();
        assert_eq!(output.follow(&all, None), Step::Stay, "in a window");
        assert_eq!(output.follow(&all, Some(1)), Step::Stay, "on the projector");
        assert_eq!(output.follow(&[], None), Step::Stay, "no list for a moment");
        // The projector is unplugged: Windows and winit put the output over
        // the laptop's panel.
        assert_eq!(output.follow(&left, Some(0)), Step::Leave, "uncover it");
        assert_eq!(output.follow(&left, None), Step::Stay, "said once");
        assert_eq!(output.follow(&all, None), Step::Return(1), "it is back");
        assert_eq!(output.follow(&all, Some(1)), Step::Stay, "as before");

        // The operator puts it somewhere while the projector is away.
        assert_eq!(output.follow(&left, Some(0)), Step::Leave, "gone again");
        output.forget();
        assert_eq!(output.follow(&left, Some(1)), Step::Stay, "by hand");
        assert_eq!(
            output.follow(&all, Some(2)),
            Step::Stay,
            "and it stays there"
        );

        // Another monitor goes, or this one changes its mode: not its business.
        let mut without_first = venue();
        without_first.remove(0);
        assert_eq!(
            output.follow(&without_first, Some(1)),
            Step::Stay,
            "another"
        );
        if let Some(projector) = without_first.get_mut(1) {
            projector.size = [800, 600];
        }
        assert_eq!(output.follow(&without_first, Some(1)), Step::Stay, "a mode");
        Ok(())
    }

    #[test]
    fn choosing_past_the_end_changes_nothing() -> Result<()> {
        let monitors = venue();
        let mut chosen = Chosen::default();
        assert!(!chosen.choose(3, &monitors), "there is no fourth monitor");
        assert_eq!(chosen.index(), None, "nothing chosen");
        assert!(chosen.choose(1, &monitors), "the second exists");
        assert!(!chosen.choose(9, &monitors), "nor a tenth");
        assert_eq!(chosen.index(), Some(1), "the earlier choice stands");
        assert_eq!(chosen.follow(&monitors), Followed::Same, "nothing moved");
        Ok(())
    }
}
