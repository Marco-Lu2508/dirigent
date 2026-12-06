//! Automation model: draft validation and the creation, pause and resume rules.
//!
//! These are free functions because `Automation` and `AutomationDraft` live in `dirigent-types`, which this crate
//! cannot extend with inherent methods. Nothing here reads the clock (`now` is passed in) or touches the filesystem:
//! the project-root check of `cwd` is the server's job.

use chrono::{DateTime, Utc};
use dirigent_types::{Automation, AutomationDraft};

use crate::SchedError;
use crate::cron;
use crate::zone::resolve_zone;

/// Longest allowed automation name, in characters.
pub const NAME_MAX_CHARS: usize = 120;

/// Longest allowed prompt, in characters.
pub const PROMPT_MAX_CHARS: usize = 20_000;

/// Checks a draft against the automation rules.
///
/// - `name`: 1 to 120 characters, none of them control characters.
/// - `prompt`: 1 to 20,000 characters.
/// - `cwd`: an absolute path (existence is checked by the server).
/// - `zone`: resolves with [`resolve_zone`].
/// - `cron`, when set: parses with [`cron::parse`].
///
/// # Errors
///
/// [`SchedError::InvalidAutomation`] for name, prompt and `cwd` refusals; [`SchedError::InvalidZone`] and
/// [`SchedError::InvalidCron`] for the zone and the cron expression.
pub fn validate(draft: &AutomationDraft) -> Result<(), SchedError> {
    let name_len = draft.name.chars().count();
    if !(1..=NAME_MAX_CHARS).contains(&name_len) {
        return Err(invalid(format!("name must be 1 to {NAME_MAX_CHARS} characters, found {name_len}")));
    }
    if draft.name.chars().any(char::is_control) {
        return Err(invalid("name must not contain control characters".to_owned()));
    }
    let prompt_len = draft.prompt.chars().count();
    if !(1..=PROMPT_MAX_CHARS).contains(&prompt_len) {
        return Err(invalid(format!(
            "prompt must be 1 to {PROMPT_MAX_CHARS} characters, found {prompt_len}"
        )));
    }
    if !std::path::Path::new(&draft.cwd).is_absolute() {
        return Err(invalid("working directory must be an absolute path".to_owned()));
    }
    resolve_zone(&draft.zone)?;
    if let Some(expr) = &draft.cron {
        cron::parse(expr)?;
    }
    Ok(())
}

/// Builds an automation from a valid draft and computes its next fire after `now`.
///
/// A draft without a cron expression is on demand only, so `next_run_utc` is `None`. A disabled draft has no next
/// fire either. The id is taken from the draft; the server assigns it for new automations.
///
/// # Errors
///
/// Returns the error of [`validate`] when the draft is refused.
pub fn from_draft(draft: &AutomationDraft, now: DateTime<Utc>) -> Result<Automation, SchedError> {
    validate(draft)?;
    let next_run_utc = next_run(draft.cron.as_deref(), &draft.zone, draft.enabled, now)?;
    Ok(Automation {
        id: draft.id.clone().unwrap_or_default(),
        name: draft.name.clone(),
        prompt: draft.prompt.clone(),
        agent: draft.agent.clone(),
        cwd: draft.cwd.clone(),
        zone: draft.zone.clone(),
        cron: draft.cron.clone(),
        enabled: draft.enabled,
        next_run_utc,
        last_run_utc: None,
    })
}

/// Pauses an automation: `enabled` becomes false and it has no next fire.
pub fn pause(automation: &mut Automation) {
    automation.enabled = false;
    automation.next_run_utc = None;
}

/// Resumes an automation: `enabled` becomes true and the next fire is computed from `now`, not from the paused time,
/// so a resumed job does not fire once for every missed slot.
///
/// # Errors
///
/// Returns [`SchedError::InvalidCron`] or [`SchedError::InvalidZone`] if the stored schedule is no longer valid.
pub fn resume(automation: &mut Automation, now: DateTime<Utc>) -> Result<(), SchedError> {
    automation.next_run_utc = next_run(automation.cron.as_deref(), &automation.zone, true, now)?;
    automation.enabled = true;
    Ok(())
}

/// The next fire as an RFC 3339 UTC string, or `None` when there is no cron, the job is disabled or it never fires.
fn next_run(
    cron_expr: Option<&str>,
    zone: &str,
    enabled: bool,
    now: DateTime<Utc>,
) -> Result<Option<String>, SchedError> {
    let Some(expr) = cron_expr.filter(|_| enabled) else {
        return Ok(None);
    };
    let schedule = cron::parse(expr)?;
    let tz = resolve_zone(zone)?;
    Ok(cron::next_after(&schedule, now, tz).map(|next| next.to_rfc3339()))
}

fn invalid(message: String) -> SchedError {
    SchedError::InvalidAutomation(message)
}
