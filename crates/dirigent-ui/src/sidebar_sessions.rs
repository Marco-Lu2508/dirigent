//! Pure view model of the sessions sidebar: state badges, grouping, the per-session menu, rename validation, the delete
//! confirmation state machine and the new-session defaults. No browser calls live here; the components in `sidebar.rs`
//! and the actions in `act_sessions.rs` use these functions.

use std::collections::HashSet;

use dirigent_protocol::api::CreateSessionRequest;
use dirigent_types::{
    AgentId, AgentInfo, GeneralSettings, ProjectId, ProjectInfo, SessionId, SessionInfo, SessionState,
};

/// Longest session title a rename accepts, in characters.
pub const TITLE_MAX_CHARS: usize = 200;

/// The question shown in the delete confirmation dialog.
pub const DELETE_QUESTION: &str =
    "Delete this session? Its transcript and attachments are removed permanently.";

/// Reason the archive action is disabled while the agent is busy.
pub const ARCHIVE_BUSY_REASON: &str = "Stop the session first.";

/// Label and CSS class of a state badge.
#[must_use]
pub fn state_badge(state: &SessionState) -> (&'static str, &'static str) {
    match state {
        SessionState::Starting => ("starting", "badge-muted"),
        SessionState::Idle => ("idle", "badge-ok"),
        SessionState::Running => ("running", "badge-accent"),
        SessionState::AwaitingPermission => ("awaiting permission", "badge-warn"),
        SessionState::AwaitingInput => ("awaiting input", "badge-warn"),
        SessionState::Failed { .. } => ("failed", "badge-danger"),
        SessionState::Closed => ("closed", "badge-muted"),
    }
}

/// True when the session is archived.
#[must_use]
pub fn is_archived(info: &SessionInfo) -> bool {
    info.archived_at_ms.is_some()
}

/// True while the agent is starting or working; such a session must be stopped before it is archived.
#[must_use]
pub fn is_busy(state: &SessionState) -> bool {
    matches!(
        state,
        SessionState::Starting
            | SessionState::Running
            | SessionState::AwaitingPermission
            | SessionState::AwaitingInput
    )
}

/// Which section of the sidebar a group is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupKey {
    /// Active sessions of one project.
    Project(ProjectId),
    /// Active sessions that belong to no known project.
    NoProject,
    /// Archived sessions.
    Archived,
}

/// One section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The section.
    pub key: GroupKey,
    /// Heading text.
    pub title: String,
    /// Sessions, most recently updated first.
    pub sessions: Vec<SessionInfo>,
}

/// Groups sessions for the sidebar.
///
/// Projects come first in `sort_order`; empty projects stay so that a session can be created in them. Active sessions
/// without a known project follow under "No project" (omitted when empty). Archived sessions appear only in the
/// "Archived (n)" group, and only when `show_archived` is set. Every group lists newest first. A session id that
/// appears twice is shown once.
#[must_use]
pub fn group_sessions(sessions: &[SessionInfo], projects: &[ProjectInfo], show_archived: bool) -> Vec<Group> {
    let mut sorted: Vec<&ProjectInfo> = projects.iter().collect();
    sorted.sort_by_key(|project| project.sort_order);
    let mut groups: Vec<Group> = sorted
        .iter()
        .map(|project| Group {
            key: GroupKey::Project(project.id.clone()),
            title: project.name.clone(),
            sessions: Vec::new(),
        })
        .collect();

    let mut newest_first: Vec<&SessionInfo> = sessions.iter().collect();
    newest_first.sort_by_key(|info| std::cmp::Reverse(info.updated_at_ms));
    let mut seen: HashSet<&SessionId> = HashSet::new();
    let mut no_project = Vec::new();
    let mut archived = Vec::new();
    for info in newest_first {
        if !seen.insert(&info.id) {
            continue;
        }
        if is_archived(info) {
            archived.push(info.clone());
            continue;
        }
        let target = info
            .project_id
            .as_ref()
            .and_then(|pid| groups.iter_mut().find(|group| group.key == GroupKey::Project(pid.clone())));
        match target {
            Some(group) => group.sessions.push(info.clone()),
            None => no_project.push(info.clone()),
        }
    }

    if !no_project.is_empty() {
        groups.push(Group { key: GroupKey::NoProject, title: "No project".to_owned(), sessions: no_project });
    }
    if show_archived {
        let title = format!("Archived ({})", archived.len());
        groups.push(Group { key: GroupKey::Archived, title, sessions: archived });
    }
    groups
}

/// An entry of a session's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    /// Edit the title inline.
    Rename,
    /// Archive the session (disabled while busy).
    Archive,
    /// Bring an archived session back to the active list.
    Restore,
    /// Start a closed or failed session again.
    Resume,
    /// Delete permanently, after confirmation.
    Delete,
}

/// The menu entries of a session, in display order, for its current state.
#[must_use]
pub fn menu_items(info: &SessionInfo) -> Vec<MenuItem> {
    if is_archived(info) {
        return vec![MenuItem::Rename, MenuItem::Restore, MenuItem::Delete];
    }
    let mut items = vec![MenuItem::Rename, MenuItem::Archive];
    if matches!(info.state, SessionState::Closed | SessionState::Failed { .. }) {
        items.push(MenuItem::Resume);
    }
    items.push(MenuItem::Delete);
    items
}

/// Why the archive item is disabled, or `None` when it is enabled.
#[must_use]
pub fn archive_disabled_reason(info: &SessionInfo) -> Option<&'static str> {
    is_busy(&info.state).then_some(ARCHIVE_BUSY_REASON)
}

/// Why a proposed title was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleError {
    /// Nothing is left after trimming spaces.
    Empty,
    /// More than [`TITLE_MAX_CHARS`] characters.
    TooLong,
}

impl TitleError {
    /// Text shown next to the rename field.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "Enter a name.",
            Self::TooLong => "Use at most 200 characters.",
        }
    }
}

/// Checks a proposed title. Surrounding whitespace is removed; the result has 1 to 200 characters.
///
/// # Errors
///
/// Returns [`TitleError::Empty`] when nothing is left after trimming and [`TitleError::TooLong`] above the limit.
pub fn validate_title(input: &str) -> Result<String, TitleError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(TitleError::Empty);
    }
    if trimmed.chars().count() > TITLE_MAX_CHARS {
        return Err(TitleError::TooLong);
    }
    Ok(trimmed.to_owned())
}

/// The delete confirmation dialog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DeleteDialog {
    /// No dialog is open.
    #[default]
    Closed,
    /// Asking whether to delete this session.
    Confirming(SessionId),
}

/// An input to the delete confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteStep {
    /// The user chose Delete on this session's menu.
    Ask(SessionId),
    /// The user cancelled (button or Escape).
    Cancel,
    /// The user confirmed.
    Confirm,
}

/// Moves the delete dialog one step. Returns the new dialog and the session to delete: `Some` only when a confirmation
/// arrives while a session is being asked about.
#[must_use]
pub fn step_delete(dialog: DeleteDialog, step: DeleteStep) -> (DeleteDialog, Option<SessionId>) {
    match step {
        DeleteStep::Ask(id) => (DeleteDialog::Confirming(id), None),
        DeleteStep::Cancel => (DeleteDialog::Closed, None),
        DeleteStep::Confirm => match dialog {
            DeleteDialog::Confirming(id) => (DeleteDialog::Closed, Some(id)),
            DeleteDialog::Closed => (DeleteDialog::Closed, None),
        },
    }
}

/// Initial selections of the new-session form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSessionDefaults {
    /// `general.default_agent` when it is available, else the first available agent.
    pub agent: Option<AgentId>,
    /// `general.default_project` when it still exists, else none.
    pub project: Option<ProjectId>,
}

/// Works out the preselected agent and project of the new-session form.
#[must_use]
pub fn new_session_defaults(
    general: &GeneralSettings,
    agents: &[AgentInfo],
    projects: &[ProjectInfo],
) -> NewSessionDefaults {
    let preferred = general
        .default_agent
        .as_ref()
        .filter(|id| agents.iter().any(|agent| &agent.id == *id && agent.available));
    let agent = preferred
        .cloned()
        .or_else(|| agents.iter().find(|agent| agent.available).map(|agent| agent.id.clone()));
    let project = general
        .default_project
        .as_ref()
        .filter(|id| projects.iter().any(|project| &project.id == *id))
        .cloned();
    NewSessionDefaults { agent, project }
}

/// The body of a create-session request. Every option except the agent and project is left to the server.
#[must_use]
pub fn create_request(agent: AgentId, project: Option<ProjectId>) -> CreateSessionRequest {
    CreateSessionRequest { project_id: project, ..CreateSessionRequest::new(agent) }
}

/// Index of the menu item a key moves the focus to, or `None` when the key does not move it.
///
/// `current` is the focused item; arrow keys wrap around, Home and End jump to the ends.
#[must_use]
pub fn next_menu_index(current: usize, key: &str, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    match key {
        "ArrowDown" => Some(if current >= last { 0 } else { current + 1 }),
        "ArrowUp" => Some(if current == 0 || current > last { last } else { current - 1 }),
        "Home" => Some(0),
        "End" => Some(last),
        _ => None,
    }
}

/// Index reached by Tab (or Shift+Tab, `backwards`) inside a focus trap of `len` elements. Wraps at both ends.
#[must_use]
pub fn focus_cycle(current: usize, len: usize, backwards: bool) -> usize {
    if len == 0 {
        return 0;
    }
    if backwards {
        if current == 0 || current >= len { len - 1 } else { current - 1 }
    } else if current + 1 >= len {
        0
    } else {
        current + 1
    }
}

/// DOM ids of the delete dialog's buttons, in Tab order.
pub const DELETE_DIALOG_BUTTONS: [&str; 2] = ["delete-dialog-cancel", "delete-dialog-confirm"];

/// DOM id of a session's menu trigger; focus returns here when its menu or dialog closes.
#[must_use]
pub fn menu_button_id(session: &SessionId) -> String {
    format!("session-menu-btn-{session}")
}

/// DOM id of the menu item at `index` of a session's menu.
#[must_use]
pub fn menu_item_id(session: &SessionId, index: usize) -> String {
    format!("session-menu-{session}-{index}")
}

#[cfg(test)]
mod tests {
    use dirigent_types::{AgentInfo, AgentProtocol, GeneralSettings, ProjectInfo};

    use super::*;

    fn session(
        id: &str,
        updated: i64,
        project: Option<&str>,
        archived: bool,
        state: SessionState,
    ) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            agent_id: AgentId::new("claude"),
            title: format!("title {id}"),
            cwd: "/tmp".to_owned(),
            state,
            created_at_ms: 0,
            updated_at_ms: updated,
            project_id: project.map(ProjectId::new),
            archived_at_ms: archived.then_some(1),
            forked_from: None,
            activity: None,
            agent_session_id: None,
            profile: None,
        }
    }

    fn project(id: &str, name: &str, order: i64) -> ProjectInfo {
        ProjectInfo {
            id: ProjectId::new(id),
            name: name.to_owned(),
            path: "/tmp/p".to_owned(),
            color: None,
            default_agent: None,
            sort_order: order,
            scripts: Vec::new(),
            created_at_ms: 0,
        }
    }

    fn agent(id: &str, available: bool) -> AgentInfo {
        AgentInfo {
            id: AgentId::new(id),
            name: id.to_owned(),
            protocol: AgentProtocol::Acp,
            available,
            description: None,
            runtime: None,
        }
    }

    fn ids(group: &Group) -> Vec<String> {
        group.sessions.iter().map(|info| info.id.to_string()).collect()
    }

    #[test]
    fn projects_follow_sort_order_and_empty_projects_stay() {
        let projects = [project("b", "Beta", 2), project("a", "Alpha", 1), project("e", "Empty", 3)];
        let sessions = [session("s1", 10, Some("b"), false, SessionState::Idle)];
        let groups = group_sessions(&sessions, &projects, false);
        let titles: Vec<&str> = groups.iter().map(|group| group.title.as_str()).collect();
        assert_eq!(titles, ["Alpha", "Beta", "Empty"]);
        assert_eq!(groups[2].sessions.len(), 0);
    }

    #[test]
    fn sessions_are_newest_first_and_ungrouped_ones_land_in_no_project() {
        let projects = [project("a", "Alpha", 1)];
        let sessions = [
            session("old", 1, Some("a"), false, SessionState::Idle),
            session("new", 5, Some("a"), false, SessionState::Idle),
            session("loose", 3, None, false, SessionState::Idle),
            session("gone", 4, Some("missing"), false, SessionState::Idle),
        ];
        let groups = group_sessions(&sessions, &projects, false);
        assert_eq!(ids(&groups[0]), ["new", "old"]);
        assert_eq!(groups[1].key, GroupKey::NoProject);
        assert_eq!(ids(&groups[1]), ["gone", "loose"]);
    }

    #[test]
    fn no_project_group_is_omitted_when_empty() {
        let groups = group_sessions(&[], &[project("a", "Alpha", 1)], false);
        assert_eq!(groups.len(), 1);
    }

    #[test]
    fn archived_sessions_only_appear_in_the_archived_group() {
        let projects = [project("a", "Alpha", 1)];
        let sessions = [
            session("live", 2, Some("a"), false, SessionState::Idle),
            session("kept", 9, Some("a"), true, SessionState::Closed),
        ];
        let hidden = group_sessions(&sessions, &projects, false);
        assert!(hidden.iter().all(|group| group.key != GroupKey::Archived));
        assert_eq!(hidden.iter().map(|group| group.sessions.len()).sum::<usize>(), 1);

        let shown = group_sessions(&sessions, &projects, true);
        let archived = shown.last().cloned();
        assert_eq!(archived.as_ref().map(|g| g.key.clone()), Some(GroupKey::Archived));
        assert_eq!(archived.as_ref().map(|g| g.title.as_str()), Some("Archived (1)"));
        assert_eq!(archived.map(|g| ids(&g)), Some(vec!["kept".to_owned()]));
    }

    #[test]
    fn a_duplicate_session_id_is_shown_once() {
        let sessions = [
            session("dup", 1, None, false, SessionState::Idle),
            session("dup", 2, None, false, SessionState::Idle),
        ];
        let groups = group_sessions(&sessions, &[], false);
        assert_eq!(ids(&groups[0]), ["dup"]);
    }

    #[test]
    fn rename_accepts_one_to_200_characters_after_trimming() {
        assert_eq!(validate_title("  Plan  "), Ok("Plan".to_owned()));
        assert_eq!(validate_title("x"), Ok("x".to_owned()));
        assert_eq!(validate_title(&"x".repeat(200)).map(|t| t.len()), Ok(200));
        assert_eq!(validate_title(""), Err(TitleError::Empty));
        assert_eq!(validate_title("   "), Err(TitleError::Empty));
        assert_eq!(validate_title(&"x".repeat(201)), Err(TitleError::TooLong));
        assert_eq!(TitleError::TooLong.message(), "Use at most 200 characters.");
    }

    #[test]
    fn rename_counts_characters_not_bytes() {
        assert_eq!(validate_title(&"ä".repeat(200)).map(|t| t.chars().count()), Ok(200));
        assert_eq!(validate_title(&"ä".repeat(201)), Err(TitleError::TooLong));
    }

    #[test]
    fn delete_dialog_state_machine() {
        let a = SessionId::new("a");
        let b = SessionId::new("b");
        let (dialog, done) = step_delete(DeleteDialog::Closed, DeleteStep::Ask(a.clone()));
        assert_eq!((dialog.clone(), done), (DeleteDialog::Confirming(a), None));

        let (dialog, done) = step_delete(dialog, DeleteStep::Cancel);
        assert_eq!((dialog, done), (DeleteDialog::Closed, None));

        let (dialog, _) = step_delete(DeleteDialog::Closed, DeleteStep::Ask(b.clone()));
        let (dialog, done) = step_delete(dialog, DeleteStep::Confirm);
        assert_eq!((dialog, done), (DeleteDialog::Closed, Some(b)));

        // Confirm with no dialog open deletes nothing.
        let (dialog, done) = step_delete(DeleteDialog::Closed, DeleteStep::Confirm);
        assert_eq!((dialog, done), (DeleteDialog::Closed, None));
    }

    #[test]
    fn menu_items_follow_the_state() {
        let idle = session("i", 0, None, false, SessionState::Idle);
        assert_eq!(menu_items(&idle), [MenuItem::Rename, MenuItem::Archive, MenuItem::Delete]);

        let failed = session("f", 0, None, false, SessionState::Failed { reason: "x".to_owned() });
        assert_eq!(
            menu_items(&failed),
            [MenuItem::Rename, MenuItem::Archive, MenuItem::Resume, MenuItem::Delete]
        );

        let closed = session("c", 0, None, false, SessionState::Closed);
        assert!(menu_items(&closed).contains(&MenuItem::Resume));

        let archived = session("a", 0, None, true, SessionState::Closed);
        assert_eq!(menu_items(&archived), [MenuItem::Rename, MenuItem::Restore, MenuItem::Delete]);
    }

    #[test]
    fn archive_is_disabled_only_while_busy() {
        let busy = session("r", 0, None, false, SessionState::Running);
        assert_eq!(archive_disabled_reason(&busy), Some(ARCHIVE_BUSY_REASON));
        let idle = session("i", 0, None, false, SessionState::Idle);
        assert_eq!(archive_disabled_reason(&idle), None);
        assert_eq!(ARCHIVE_BUSY_REASON, "Stop the session first.");
        assert!(is_busy(&SessionState::AwaitingInput));
        assert!(!is_busy(&SessionState::Closed));
    }

    #[test]
    fn new_session_defaults_come_from_settings_when_valid() {
        let agents = [agent("a", false), agent("b", true)];
        let projects = [project("p", "P", 1)];
        let general = GeneralSettings {
            default_agent: Some(AgentId::new("b")),
            default_project: Some(ProjectId::new("p")),
            project_roots: Vec::new(),
        };
        let defaults = new_session_defaults(&general, &agents, &projects);
        assert_eq!(defaults.agent, Some(AgentId::new("b")));
        assert_eq!(defaults.project, Some(ProjectId::new("p")));

        // An unavailable default agent and a missing default project fall back.
        let general = GeneralSettings {
            default_agent: Some(AgentId::new("a")),
            default_project: Some(ProjectId::new("gone")),
            project_roots: Vec::new(),
        };
        let defaults = new_session_defaults(&general, &agents, &projects);
        assert_eq!(defaults.agent, Some(AgentId::new("b")));
        assert_eq!(defaults.project, None);
    }

    #[test]
    fn next_menu_index_moves_wraps_and_jumps() {
        assert_eq!(next_menu_index(0, "ArrowDown", 3), Some(1));
        assert_eq!(next_menu_index(2, "ArrowDown", 3), Some(0));
        assert_eq!(next_menu_index(0, "ArrowUp", 3), Some(2));
        assert_eq!(next_menu_index(2, "ArrowUp", 3), Some(1));
        assert_eq!(next_menu_index(1, "Home", 3), Some(0));
        assert_eq!(next_menu_index(0, "End", 3), Some(2));
        // A stale index past the end starts from the matching edge.
        assert_eq!(next_menu_index(9, "ArrowDown", 3), Some(0));
        assert_eq!(next_menu_index(9, "ArrowUp", 3), Some(2));
        assert_eq!(next_menu_index(0, "Enter", 3), None);
        assert_eq!(next_menu_index(0, "ArrowDown", 0), None);
    }

    #[test]
    fn focus_cycle_wraps_in_both_directions() {
        assert_eq!(focus_cycle(0, 2, false), 1);
        assert_eq!(focus_cycle(1, 2, false), 0);
        assert_eq!(focus_cycle(0, 2, true), 1);
        assert_eq!(focus_cycle(1, 2, true), 0);
        assert_eq!(focus_cycle(7, 2, false), 0);
        assert_eq!(focus_cycle(0, 0, false), 0);
    }

    #[test]
    fn menu_and_dialog_ids_are_distinct() {
        let a = SessionId::new("a");
        let b = SessionId::new("b");
        assert_ne!(menu_item_id(&a, 0), menu_item_id(&a, 1));
        assert_ne!(menu_item_id(&a, 0), menu_item_id(&b, 0));
        assert_ne!(menu_button_id(&a), menu_item_id(&a, 0));
        assert_eq!(DELETE_DIALOG_BUTTONS.len(), 2);
    }

    #[test]
    fn create_request_carries_the_project_and_defaults() {
        let request = create_request(AgentId::new("claude"), Some(ProjectId::new("p")));
        assert_eq!(request.agent_id, AgentId::new("claude"));
        assert_eq!(request.project_id, Some(ProjectId::new("p")));
        assert_eq!(request.cwd, None);
        assert_eq!(request.sandbox, None);
        let json = serde_json::to_value(&request).ok();
        assert_eq!(json.as_ref().and_then(|j| j["project_id"].as_str()), Some("p"));
        let bare = serde_json::to_value(create_request(AgentId::new("claude"), None)).ok();
        assert!(bare.as_ref().and_then(|j| j.get("project_id")).is_none());
    }
}
