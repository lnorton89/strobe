// ============================================================================
// Module:       strobe_app::warnings
// Description:  The warnings a show cannot afford to miss: counted until
//               someone acknowledges them, whatever the banner did since.
//
// Dependencies: crate::ui::widgets (Tone)
// ============================================================================

//! Warnings stay until seen (U-24).
//!
//! The banner holds one notice for twelve seconds and the next `say`
//! replaces it, so a "Saved" ten seconds after "audio lost" hid the warning
//! for good. Every warning and error that is said is also recorded here. The
//! title bar shows a count of the ones not yet acknowledged, and a click
//! acknowledges them all; the history keeps the last few either way.

use crate::ui::widgets::Tone;
use std::collections::VecDeque;

/// Notices kept in the history.
const HISTORY: usize = 30;

/// One thing that was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// How serious it was.
    pub tone: Tone,
    /// What was said.
    pub text: String,
}

/// The unacknowledged warnings and the history of notices.
#[derive(Debug, Default)]
pub struct Warnings {
    unseen: u32,
    /// The latest unacknowledged warning with what a click does, for the
    /// title bar's tooltip. Built when it is recorded, not per frame.
    latest: String,
    history: VecDeque<Entry>,
}

impl Warnings {
    /// Records a notice. Warnings and errors are counted until
    /// [`Self::acknowledge`]; information only goes to the history.
    pub fn record(&mut self, tone: Tone, text: &str) {
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(Entry {
            tone,
            text: text.to_string(),
        });
        match tone {
            Tone::Warning | Tone::Error => {
                self.unseen = self.unseen.saturating_add(1);
                self.latest = format!("{text} Click to dismiss the warning count.");
            }
            Tone::Info => {}
        }
    }

    /// How many warnings have not been acknowledged.
    #[must_use]
    pub fn unseen(&self) -> u32 {
        self.unseen
    }

    /// The latest unacknowledged warning, as a tooltip.
    #[must_use]
    pub fn latest(&self) -> &str {
        &self.latest
    }

    /// The person has seen them.
    pub fn acknowledge(&mut self) {
        self.unseen = 0;
        self.latest.clear();
    }

    /// The last notices said, oldest first.
    pub fn history(&self) -> impl Iterator<Item = &Entry> {
        self.history.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_outlives_the_banner_and_the_notice_that_replaced_it() {
        let mut warnings = Warnings::default();
        warnings.record(Tone::Warning, "Audio input lost.");
        // The banner holds the next notice in its place; the count does not
        // depend on it, or on the twelve seconds it lasts.
        warnings.record(Tone::Info, "Saved.");
        assert_eq!(warnings.unseen(), 1, "the warning is still counted");
        assert!(
            warnings.latest().starts_with("Audio input lost."),
            "and its words are kept for the tooltip: {}",
            warnings.latest()
        );
        warnings.record(Tone::Error, "The output was lost.");
        assert_eq!(warnings.unseen(), 2, "a second warning adds to it");
    }

    #[test]
    fn acknowledging_clears_the_count_but_not_the_history() {
        let mut warnings = Warnings::default();
        warnings.record(Tone::Warning, "A cue was skipped.");
        warnings.acknowledge();
        assert_eq!(warnings.unseen(), 0, "seen");
        assert_eq!(warnings.history().count(), 1, "still in the history");
    }

    #[test]
    fn the_history_is_bounded() {
        let mut warnings = Warnings::default();
        for n in 0..HISTORY + 5 {
            warnings.record(Tone::Info, &format!("note {n}"));
        }
        assert_eq!(warnings.history().count(), HISTORY, "the oldest go");
        assert_eq!(
            warnings.history().next().map(|e| e.text.as_str()),
            Some("note 5"),
            "the first five were dropped"
        );
    }
}
