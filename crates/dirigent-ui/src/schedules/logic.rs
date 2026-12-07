//! Pure logic of the schedules screen (P3 CS13a): row view models, source badges, run state chips, the source error
//! banner and the automation form validation that mirrors the server limits. No DOM here; `tests/schedules_view.rs`
//! runs it natively.

use dirigent_types::{AgentBinding, AutomationDraft, RunState, ScheduleRow, ScheduleSource};

/// Longest automation name the server accepts, in characters.
pub const NAME_MAX_CHARS: usize = 120;
/// Longest automation prompt the server accepts, in characters.
pub const PROMPT_MAX_CHARS: usize = 20_000;

/// Text of the paused marker. Shown as text so the state is not carried by colour alone.
pub const PAUSED_TEXT: &str = "Paused";
/// Text shown in place of a next fire when there is none.
pub const NO_NEXT_RUN_TEXT: &str = "No next run";

/// One row of the schedules table, ready to render as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowView {
    /// Source badge text: `automation`, `hermes` or `prime`.
    pub badge: &'static str,
    /// Display label of the row.
    pub label: String,
    /// Schedule text as the source writes it.
    pub schedule: String,
    /// Next fire text: the RFC 3339 instant, or [`NO_NEXT_RUN_TEXT`].
    pub next_run: String,
    /// Paused marker text, when the row is paused.
    pub status: Option<&'static str>,
    /// Whether the row shows the zone column; Hermes and Prime rows never carry a zone (risk R1).
    pub show_zone: bool,
}

/// The source badge text of a row.
#[must_use]
pub fn badge(source: ScheduleSource) -> &'static str {
    match source {
        ScheduleSource::Automation => "automation",
        ScheduleSource::Hermes => "hermes",
        ScheduleSource::Prime => "prime",
    }
}

/// Builds the view of one row.
#[must_use]
pub fn row_view(row: &ScheduleRow) -> RowView {
    RowView {
        badge: badge(row.source),
        label: row.label.clone(),
        schedule: row.schedule.clone(),
        next_run: row.next_run_utc.clone().unwrap_or_else(|| NO_NEXT_RUN_TEXT.to_owned()),
        status: row.paused.then_some(PAUSED_TEXT),
        show_zone: row.source == ScheduleSource::Automation,
    }
}

/// Sorts rows by next fire, earliest first. Rows without a next fire go last. RFC 3339 UTC strings of the same
/// format sort the same way as their instants, so a plain string compare is enough.
pub fn sort_rows(rows: &mut [ScheduleRow]) {
    rows.sort_by(|a, b| match (&a.next_run_utc, &b.next_run_utc) {
        (Some(x), Some(y)) => x.cmp(y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

/// Text of the banner shown for a failed source. Names the source; the rest of the list stays visible.
#[must_use]
pub fn source_error_banner(source: ScheduleSource) -> String {
    format!("Could not read the {} schedules. The other schedules are shown.", badge(source))
}

/// Label and chip text of a run state. The chip carries text, never colour alone.
#[must_use]
pub fn run_chip(state: RunState) -> &'static str {
    match state {
        RunState::Running => "running",
        RunState::Succeeded => "succeeded",
        RunState::Failed => "failed",
        RunState::Interrupted => "interrupted",
        RunState::Skipped => "skipped",
    }
}

/// Why a form draft is refused on the client. The server stays the authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    /// The name is empty or longer than [`NAME_MAX_CHARS`].
    Name,
    /// The prompt is empty or longer than [`PROMPT_MAX_CHARS`].
    Prompt,
}

impl FormError {
    /// Inline message for the field.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::Name => "The name must be 1 to 120 characters.",
            Self::Prompt => "The prompt must be 1 to 20,000 characters.",
        }
    }
}

/// The automation form as typed by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormDraft {
    /// Automation id when editing; `None` when creating.
    pub id: Option<String>,
    /// Name text.
    pub name: String,
    /// Prompt text.
    pub prompt: String,
    /// The agent the runs start with.
    pub agent: AgentBinding,
    /// Working directory of the runs.
    pub cwd: String,
    /// Zone chosen from [`super::zones::ZONES`].
    pub zone: String,
    /// Cron field text, trimmed; empty means on demand only.
    pub cron: String,
    /// Whether the automation runs on its schedule.
    pub enabled: bool,
}

/// Validates the draft for emptiness and length only, then builds the request body.
///
/// # Errors
///
/// Returns the first [`FormError`] for an empty or too long name or prompt.
pub fn submit_model(draft: &FormDraft) -> Result<AutomationDraft, FormError> {
    let name_len = draft.name.chars().count();
    if name_len == 0 || name_len > NAME_MAX_CHARS {
        return Err(FormError::Name);
    }
    let prompt_len = draft.prompt.chars().count();
    if prompt_len == 0 || prompt_len > PROMPT_MAX_CHARS {
        return Err(FormError::Prompt);
    }
    let cron = draft.cron.trim();
    Ok(AutomationDraft {
        id: draft.id.clone(),
        name: draft.name.clone(),
        prompt: draft.prompt.clone(),
        agent: draft.agent.clone(),
        cwd: draft.cwd.clone(),
        zone: draft.zone.clone(),
        cron: (!cron.is_empty()).then(|| cron.to_owned()),
        enabled: draft.enabled,
    })
}
