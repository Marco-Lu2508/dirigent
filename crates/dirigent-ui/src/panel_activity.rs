//! The activity panel: sessions that need the user. Drawn by CV-21.
//!
//! [`activity_entries`] is the pure view model, tested natively. Each row opens its session. A handled row has a
//! "Clear" button, and the panel has "Clear all handled". Running and waiting rows are never clearable.

use dirigent_protocol::api::ActivityClearRequest;
use dirigent_protocol::routes;
use dirigent_types::{SessionId, SessionInfo, SessionState};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::actions::open;
use crate::api::post_empty;
use crate::app::Ctx;
use crate::state::{ActivityStatus, AppState, activity_status};

/// Group of an activity row, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActivityGroup {
    /// Waiting for a permission answer or user input.
    Waiting,
    /// Running now.
    Running,
    /// The last turn failed.
    Failed,
    /// The last turn was cancelled.
    Cancelled,
    /// The last turn finished.
    Finished,
}

impl ActivityGroup {
    /// Heading of the group.
    #[must_use]
    pub fn heading(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting for you",
            Self::Running => "Running",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Finished => "Finished",
        }
    }
}

/// One row of the activity panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityEntry {
    /// The session the row opens.
    pub session_id: SessionId,
    /// The session's title.
    pub title: String,
    /// Group of the row.
    pub group: ActivityGroup,
    /// True when the row has a "Clear" button (handled work only).
    pub clearable: bool,
    /// Sort key inside the group: newer first.
    pub at_ms: i64,
}

/// Rows for the activity panel, grouped in display order and newest first inside a group. Handled marks are
/// excluded, so a cleared row disappears. Running rows are listed but never clearable.
#[must_use]
pub fn activity_entries(sessions: &[SessionInfo]) -> Vec<ActivityEntry> {
    let mut entries: Vec<ActivityEntry> = sessions.iter().filter_map(entry_for).collect();
    entries.sort_by(|a, b| a.group.cmp(&b.group).then(b.at_ms.cmp(&a.at_ms)));
    entries
}

fn entry_for(info: &SessionInfo) -> Option<ActivityEntry> {
    let entry = |group, clearable, at_ms| ActivityEntry {
        session_id: info.id.clone(),
        title: info.title.clone(),
        group,
        clearable,
        at_ms,
    };
    if let Some(status) = activity_status(info) {
        let at_ms = info.activity.map_or(info.updated_at_ms, |mark| mark.at_ms);
        return Some(match status {
            // Waiting comes from the live state, not from a finished mark, so it is not clearable.
            ActivityStatus::Waiting => entry(ActivityGroup::Waiting, false, at_ms),
            ActivityStatus::Failed => entry(ActivityGroup::Failed, true, at_ms),
            ActivityStatus::Cancelled => entry(ActivityGroup::Cancelled, true, at_ms),
            ActivityStatus::Finished => entry(ActivityGroup::Finished, true, at_ms),
        });
    }
    match info.state {
        SessionState::Running => Some(entry(ActivityGroup::Running, false, info.updated_at_ms)),
        _ => None,
    }
}

/// Clears the handled rows of the given sessions, or every handled row when `session_ids` is empty.
pub fn clear_activity(ctx: Ctx, session_ids: Vec<SessionId>) {
    spawn_local(async move {
        let token = ctx.csrf.get_untracked();
        let body = ActivityClearRequest { session_ids };
        if let Err(err) = post_empty(routes::ACTIVITY_CLEAR, Some(token.as_str()), &body).await {
            ctx.error.set(Some(err.message));
        }
    });
}

/// Activity panel. Says so when nothing needs attention.
#[component]
pub fn ActivityPanel(ctx: Ctx) -> impl IntoView {
    let entries = move || ctx.state.with(|s| activity_entries(&s.sessions));
    let count = move || ctx.state.with(AppState::attention_count);
    let has_handled = move || entries().iter().any(|entry| entry.clearable);
    view! {
        <section class="activity" aria-label="Activity">
            <h2>"Activity"</h2>
            <Show when=move || count() == 0>
                <p class="muted empty">"Nothing needs your attention."</p>
            </Show>
            <Show when=has_handled>
                <button type="button" class="btn activity-clear-all"
                    on:click=move |_| clear_activity(ctx, Vec::new())>
                    "Clear all handled"
                </button>
            </Show>
            <For each=entries key=|entry| (entry.session_id.clone(), entry.group) let:entry>
                <ActivityRow ctx=ctx entry=entry />
            </For>
        </section>
    }
}

/// One row: group label, a button that opens the session, and "Clear" when the row is handled.
#[component]
fn ActivityRow(ctx: Ctx, entry: ActivityEntry) -> impl IntoView {
    let open_id = entry.session_id.clone();
    let clear_id = StoredValue::new(entry.session_id.clone());
    let group = entry.group.heading();
    let clearable = entry.clearable;
    let open_label = format!("Open {}", entry.title);
    let clear_label = format!("Clear {}", entry.title);
    view! {
        <div class="activity-row" data-group=group>
            <span class="activity-group">{group}</span>
            <button type="button" class="btn-link activity-open" aria-label=open_label
                on:click=move |_| open(ctx, open_id.clone())>
                {entry.title.clone()}
            </button>
            <Show when=move || clearable>
                <button type="button" class="btn activity-clear" aria-label=clear_label.clone()
                    on:click=move |_| clear_activity(ctx, vec![clear_id.get_value()])>
                    "Clear"
                </button>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{ActivityMark, ActivityOutcome, AgentId, SessionId};

    fn session(id: &str, state: SessionState, mark: Option<(ActivityOutcome, bool, i64)>) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            agent_id: AgentId::new("fake"),
            title: id.into(),
            cwd: "/work".into(),
            state,
            created_at_ms: 0,
            updated_at_ms: 0,
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: mark.map(|(outcome, unhandled, at_ms)| ActivityMark { at_ms, outcome, unhandled }),
            agent_session_id: None,
            profile: None,
        }
    }

    fn ids(entries: &[ActivityEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.session_id.as_str()).collect()
    }

    #[test]
    fn groups_come_in_order_and_newest_first_inside_a_group() {
        let sessions = [
            session("fin-old", SessionState::Idle, Some((ActivityOutcome::Finished, true, 1))),
            session("fail", SessionState::Idle, Some((ActivityOutcome::Failed, true, 5))),
            session("fin-new", SessionState::Idle, Some((ActivityOutcome::Finished, true, 9))),
            session("run", SessionState::Running, None),
            session("wait", SessionState::AwaitingPermission, None),
            session("cancel", SessionState::Idle, Some((ActivityOutcome::Cancelled, true, 3))),
        ];
        let entries = activity_entries(&sessions);
        assert_eq!(ids(&entries), ["wait", "run", "fail", "cancel", "fin-new", "fin-old"]);
    }

    #[test]
    fn handled_marks_are_excluded_and_running_is_never_clearable() {
        let sessions = [
            session("cleared", SessionState::Idle, Some((ActivityOutcome::Finished, false, 1))),
            session("run", SessionState::Running, None),
            session("wait", SessionState::AwaitingInput, None),
            session("done", SessionState::Idle, Some((ActivityOutcome::Finished, true, 2))),
        ];
        let entries = activity_entries(&sessions);
        assert_eq!(ids(&entries), ["wait", "run", "done"]);
        let clearable: Vec<&str> =
            entries.iter().filter(|entry| entry.clearable).map(|entry| entry.session_id.as_str()).collect();
        assert_eq!(clearable, ["done"]);
    }

    #[test]
    fn idle_session_without_mark_is_not_listed() {
        let entries = activity_entries(&[session("idle", SessionState::Idle, None)]);
        assert_eq!(entries.len(), 0);
    }

    #[test]
    fn group_headings_are_distinct() {
        let groups = [
            ActivityGroup::Waiting,
            ActivityGroup::Running,
            ActivityGroup::Failed,
            ActivityGroup::Cancelled,
            ActivityGroup::Finished,
        ];
        let mut headings: Vec<&str> = groups.iter().map(|group| group.heading()).collect();
        headings.sort_unstable();
        headings.dedup();
        assert_eq!(headings.len(), groups.len());
    }
}
