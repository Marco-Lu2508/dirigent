//! History state as the UI has seen it, and the pure decisions the history page makes from it.

use dirigent_types::{HistoryFilter, HistorySession};

use crate::windowing::{self, Window};

/// Quiet time after the last keystroke before a search is sent, in milliseconds.
pub const SEARCH_DEBOUNCE_MS: i64 = 150;

/// The newest history index revision the UI has been told about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryState {
    /// The revision; clients refetch what they show when it grows.
    pub revision: u64,
}

impl HistoryState {
    /// Records a revision. Revisions only move forward, so an older one is ignored.
    pub fn apply_revision(&mut self, revision: u64) {
        self.revision = self.revision.max(revision);
    }
}

/// True when the page must refetch: the index moved past the revision the page last loaded.
#[must_use]
pub fn refetch_due(loaded: u64, current: u64) -> bool {
    current > loaded
}

/// Collects keystrokes and reports, once per burst, that the burst has gone quiet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Debouncer {
    last_input_ms: Option<i64>,
}

impl Debouncer {
    /// Records an input at `now_ms`, restarting the quiet period.
    pub fn input(&mut self, now_ms: i64) {
        self.last_input_ms = Some(now_ms);
    }

    /// True once, when at least [`SEARCH_DEBOUNCE_MS`] have passed since the last input. Clears the burst.
    pub fn take_due(&mut self, now_ms: i64) -> bool {
        match self.last_input_ms {
            Some(last) if now_ms - last >= SEARCH_DEBOUNCE_MS => {
                self.last_input_ms = None;
                true
            }
            _ => false,
        }
    }
}

/// A date-range chip. `Days(n)` starts `n` days before `now`; `Any` has no lower bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateChip {
    /// No date filter.
    Any,
    /// Updated within the last N days.
    Days(u32),
}

const DAY_MS: i64 = 86_400_000;

/// The lower bound a date chip gives at `now_ms`.
#[must_use]
pub fn date_from(chip: DateChip, now_ms: i64) -> Option<i64> {
    match chip {
        DateChip::Any => None,
        DateChip::Days(days) => Some(now_ms - i64::from(days) * DAY_MS),
    }
}

/// One group of sessions that share a project, in the order the projects first appear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGroup {
    /// The project path, or `No project` for sessions without one.
    pub project: String,
    /// Indexes into the input slice, in input order (so newest first stays newest first).
    pub indexes: Vec<usize>,
}

/// Label of the group of sessions that have no project.
pub const NO_PROJECT: &str = "No project";

/// Groups sessions by project. Each group keeps the input order, so the newest session of each group comes first.
#[must_use]
pub fn group_by_project(sessions: &[HistorySession]) -> Vec<ProjectGroup> {
    let mut groups: Vec<ProjectGroup> = Vec::new();
    for (index, session) in sessions.iter().enumerate() {
        let project = session.project.clone().unwrap_or_else(|| NO_PROJECT.to_owned());
        match groups.iter_mut().find(|group| group.project == project) {
            Some(group) => group.indexes.push(index),
            None => groups.push(ProjectGroup { project, indexes: vec![index] }),
        }
    }
    groups
}

/// Height of every row of the history list in CSS pixels. Headings and sessions share it, so the window maths is
/// uniform and needs no measuring.
pub const ROW_HEIGHT: f64 = 48.0;

/// Viewport height used until the list has been measured, in CSS pixels.
pub const DEFAULT_VIEWPORT: f64 = 480.0;

/// One row of the flattened list: a project heading or a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    /// A project heading.
    Header(String),
    /// A session under the heading above it.
    Session(Box<HistorySession>),
}

/// The rows of the list in display order: each project heading followed by its sessions, newest first.
#[must_use]
pub fn flatten_rows(sessions: &[HistorySession]) -> Vec<ListRow> {
    group_by_project(sessions)
        .into_iter()
        .flat_map(|group| {
            let items: Vec<ListRow> = group
                .indexes
                .iter()
                .map(|&index| ListRow::Session(Box::new(sessions[index].clone())))
                .collect();
            std::iter::once(ListRow::Header(group.project)).chain(items)
        })
        .collect()
}

/// The rows to draw for a list of `count` rows at a scroll position and viewport height. Rows outside the window
/// are not drawn; the spacers around it stand in for them.
#[must_use]
pub fn list_window(count: usize, scroll_top: f64, viewport: f64) -> Window {
    let heights = vec![ROW_HEIGHT; count];
    windowing::compute(&heights, scroll_top, viewport, windowing::OVERSCAN)
}

/// The filter the page sends to both list and search.
pub type Filter = HistoryFilter;

/// The body of the manual rescan (`history/refresh`): no agent named, so every source rescans.
#[must_use]
pub fn refresh_request() -> dirigent_protocol::api::HistoryRefreshRequest {
    dirigent_protocol::api::HistoryRefreshRequest::default()
}

#[cfg(test)]
mod tests {
    use dirigent_protocol::api::BootstrapResponse;
    use dirigent_protocol::ws::ServerMessage;
    use dirigent_types::GlobalEvent;

    use super::*;
    use crate::state::{Action, AppState};

    fn bootstrapped() -> AppState {
        let mut state = AppState::default();
        state.load_bootstrap(&BootstrapResponse {
            server_version: "0.0.1".into(),
            protocol_version: 1,
            csrf_token: "t".into(),
            agents: vec![],
            sessions: vec![],
            event_seq: 1,
            projects: vec![],
            settings: dirigent_types::Settings::default(),
            runs: vec![],
            browser_session: String::new(),
            browser_available: false,
            browser_unavailable_reason: None,
        });
        state
    }

    #[test]
    fn history_changed_event_moves_the_revision_forward_only() {
        let mut state = bootstrapped();
        let first = state.on_server_message(ServerMessage::Global {
            seq: 2,
            event: GlobalEvent::HistoryChanged { revision: 7 },
        });
        assert_eq!(first, Action::None);
        assert_eq!(state.history.revision, 7);
        state.on_server_message(ServerMessage::Global {
            seq: 3,
            event: GlobalEvent::HistoryChanged { revision: 4 },
        });
        assert_eq!(state.history.revision, 7);
    }

    #[test]
    fn a_higher_revision_refetches_and_a_lower_or_equal_one_does_not() {
        assert!(refetch_due(3, 4));
        assert!(!refetch_due(4, 4));
        assert!(!refetch_due(5, 4));
    }

    #[test]
    fn a_manual_refresh_rescans_every_source() {
        // `agent_id: None` is the protocol's "rescan all" form; the serialized body must not name an agent.
        let request = refresh_request();
        assert_eq!(request.agent_id, None);
        assert_eq!(serde_json::to_value(&request).expect("serializes"), serde_json::json!({}));
    }

    #[test]
    fn a_burst_of_keystrokes_sends_one_search_after_the_quiet_period() {
        let mut debounce = Debouncer::default();
        debounce.input(0);
        debounce.input(50);
        debounce.input(100);
        assert!(!debounce.take_due(200), "only 100 ms since the last key");
        assert!(debounce.take_due(250), "150 ms quiet after the burst");
        assert!(!debounce.take_due(400), "the burst was already sent");
    }

    fn session(native: &str, project: Option<&str>) -> HistorySession {
        HistorySession {
            key: format!("claude-code:{native}"),
            agent_id: dirigent_types::AgentId::new("claude-code"),
            native_id: native.into(),
            title: None,
            cwd: None,
            project: project.map(str::to_owned),
            git_branch: None,
            models: vec![],
            created_at_ms: 0,
            updated_at_ms: 0,
            message_count: 0,
            usage: dirigent_types::TokenUsage::default(),
            parent_key: None,
            dirigent_session: None,
            resumable: true,
        }
    }

    #[test]
    fn grouping_by_project_keeps_newest_first_within_each_group() {
        // Input is newest first across all projects.
        let sessions = [
            session("a1", Some("/p/alpha")),
            session("b1", Some("/p/beta")),
            session("a2", Some("/p/alpha")),
            session("n1", None),
            session("a3", Some("/p/alpha")),
        ];
        let groups = group_by_project(&sessions);
        let names: Vec<&str> = groups.iter().map(|g| g.project.as_str()).collect();
        assert_eq!(names, vec!["/p/alpha", "/p/beta", NO_PROJECT]);
        assert_eq!(groups[0].indexes, vec![0, 2, 4]);
        assert_eq!(groups[1].indexes, vec![1]);
        assert_eq!(groups[2].indexes, vec![3]);
    }

    #[test]
    fn list_window_draws_only_rows_near_the_viewport_of_ten_thousand() {
        assert_eq!(list_window(0, 0.0, 480.0).range, 0..0);
        // 10 000 rows of 48 px in a 480 px viewport: 10 visible rows plus 10 of overscan at the top.
        let top = list_window(10_000, 0.0, 480.0);
        assert_eq!(top.range, 0..20);
        assert!(top.top_pad.abs() < 1e-9);
        // Scrolled to row 500: rows 490..520 are drawn and the spacers hold the rest.
        let middle = list_window(10_000, 24_000.0, 480.0);
        assert_eq!(middle.range, 490..520);
        assert!((middle.top_pad - 23_520.0).abs() < 1e-9);
        assert!((middle.bottom_pad - 455_040.0).abs() < 1e-9);
        // Scrolled to the end: the last row is drawn and nothing follows it.
        let end = list_window(10_000, 479_900.0, 480.0);
        assert_eq!(end.range.end, 10_000);
        assert!(end.range.contains(&9_999));
    }

    #[test]
    fn each_project_heading_comes_before_its_sessions() {
        let sessions = [
            session("a1", Some("/p/alpha")),
            session("b1", Some("/p/beta")),
            session("a2", Some("/p/alpha")),
        ];
        let labels: Vec<String> = flatten_rows(&sessions)
            .iter()
            .map(|row| match row {
                ListRow::Header(name) => format!("H:{name}"),
                ListRow::Session(s) => format!("S:{}", s.native_id),
            })
            .collect();
        assert_eq!(labels, vec!["H:/p/alpha", "S:a1", "S:a2", "H:/p/beta", "S:b1"]);
    }

    #[test]
    fn date_chip_bounds() {
        assert_eq!(date_from(DateChip::Any, 1_000), None);
        assert_eq!(date_from(DateChip::Days(7), 8 * DAY_MS), Some(DAY_MS));
    }
}
