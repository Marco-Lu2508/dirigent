//! State of the usage pane (P4 PI25): the last fetched views and the revision the server announced. `apply` folds a
//! `UsageEvent` into it; a newer revision marks the views stale so the pane refetches them. Pure, tested natively.
#![allow(dead_code)] // `is_stale` is read by the refetch loop of the UI wiring follow-up

use dirigent_types::{HeatmapCell, UsageBucket, UsageEvent, UsageGroup, UsageSummary};

/// Notice when a usage request failed. The server's text is never shown.
pub const REQUEST_FAILED: &str = "Usage could not be loaded. Try again.";

/// The usage pane's state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageState {
    /// Highest revision the server announced.
    pub revision: u64,
    /// Revision the shown views were fetched at.
    pub fetched_revision: u64,
    /// Totals, cache hit rate and breakdown of the range shown.
    pub summary: Option<UsageSummary>,
    /// Tokens per day of the range shown.
    pub heatmap: Vec<HeatmapCell>,
    /// Breakdown per group (project, agent, model, session), as the server sent it.
    pub breakdowns: Vec<(UsageGroup, Vec<UsageBucket>)>,
    /// The fixed notice of a failed request, if any.
    pub notice: Option<&'static str>,
}

impl UsageState {
    /// Buckets of one group; empty until that breakdown was fetched.
    #[must_use]
    pub fn breakdown(&self, group: UsageGroup) -> &[UsageBucket] {
        self.breakdowns.iter().find(|(g, _)| *g == group).map_or(&[], |(_, b)| b.as_slice())
    }

    /// Stores the buckets of one group, replacing an earlier answer for the same group.
    pub fn set_breakdown(&mut self, group: UsageGroup, buckets: Vec<UsageBucket>) {
        self.breakdowns.retain(|(g, _)| *g != group);
        self.breakdowns.push((group, buckets));
    }

    /// True when the server announced a revision the views were not fetched at.
    #[must_use]
    pub const fn is_stale(&self) -> bool {
        self.revision > self.fetched_revision
    }
}

/// Folds a usage event into the state. A revision that does not grow changes nothing.
pub fn apply(state: &mut UsageState, event: &UsageEvent) {
    match event {
        UsageEvent::Changed { revision } => {
            if *revision > state.revision {
                state.revision = *revision;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_revision_marks_stale_and_older_does_not() {
        let mut s = UsageState::default();
        apply(&mut s, &UsageEvent::Changed { revision: 3 });
        assert!(s.is_stale());
        s.fetched_revision = 3;
        assert!(!s.is_stale());
        apply(&mut s, &UsageEvent::Changed { revision: 2 });
        assert_eq!(s.revision, 3);
        assert!(!s.is_stale());
    }
}
