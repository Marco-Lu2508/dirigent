//! Heartbeat and goal commands through the Prime driver.
//!
//! The caller passes the running session's handle. Set, pause, resume and clear are sent as
//! `SessionCommand::Extension` carrying a `HeartbeatCommand`, so the driver maps them to the session command path.
//! Stop goes through `AgentRequest::ScheduleAction`, because the driver has no session command for it. Goal text is
//! built by the driver's `goal_text`, so the text sent here is the text the driver sends.

use dirigent_drivers::prime::goal_text;
use dirigent_drivers::{AgentDriver, AgentRequest, DriverError, SessionCommand, SessionHandle};
use dirigent_types::{
    AgentRef, ExtensionCommand, ExtensionResult, GoalCommand, HeartbeatCommand, ScheduleAction,
    ScheduleDelivery, ScheduledJob,
};
use tokio::sync::oneshot;

use crate::{SchedError, cron};

/// Longest heartbeat prompt, in characters.
pub const MAX_PROMPT_CHARS: usize = 8_000;
/// Longest goal objective, in characters.
pub const MAX_OBJECTIVE_CHARS: usize = 2_000;
/// Smallest goal token budget.
pub const MIN_BUDGET: u64 = 1;
/// Largest goal token budget.
pub const MAX_BUDGET: u64 = 10_000_000;

/// A heartbeat to set on a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatDraft {
    /// Schedule as a five-field cron expression.
    pub schedule: String,
    /// The prompt, at most [`MAX_PROMPT_CHARS`] characters.
    pub prompt: String,
    /// How a run reaches the session: `Steer` or `FollowUp`.
    pub delivery: ScheduleDelivery,
}

/// A goal objective with an optional token budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Objective {
    /// The objective, at most [`MAX_OBJECTIVE_CHARS`] characters.
    pub text: String,
    /// Token budget between [`MIN_BUDGET`] and [`MAX_BUDGET`]; `None` is unlimited.
    pub budget: Option<u64>,
}

/// A goal action, sent as the `/goal` slash text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalAction {
    /// Set the objective.
    Objective(Objective),
    /// Report the goal again.
    Status,
    /// Clear the goal.
    Clear,
    /// Stop the goal.
    Stop,
    /// Pause the goal.
    Pause,
    /// Resume the goal.
    Resume,
}

/// Sets the session's heartbeat, then reads it back so the caller gets the job with its id.
///
/// Validates the schedule (cron), the prompt length and the delivery before any driver call.
pub async fn set(handle: &SessionHandle, draft: HeartbeatDraft) -> Result<ScheduledJob, SchedError> {
    validate_draft(&draft)?;
    let command =
        HeartbeatCommand::Set { schedule: draft.schedule, prompt: draft.prompt, delivery: draft.delivery };
    extension(handle, command).await?;
    match extension(handle, HeartbeatCommand::Get).await? {
        ExtensionResult::Heartbeat(Some(job)) => Ok(job),
        _ => Err(SchedError::Driver(DriverError::Protocol("the heartbeat is missing after set".to_owned()))),
    }
}

/// Pauses the session's heartbeat.
pub async fn pause(handle: &SessionHandle) -> Result<(), SchedError> {
    extension(handle, HeartbeatCommand::Pause).await.map(|_| ())
}

/// Resumes the session's heartbeat.
pub async fn resume(handle: &SessionHandle) -> Result<(), SchedError> {
    extension(handle, HeartbeatCommand::Resume).await.map(|_| ())
}

/// Removes the session's heartbeat.
pub async fn clear(handle: &SessionHandle) -> Result<(), SchedError> {
    extension(handle, HeartbeatCommand::Clear).await.map(|_| ())
}

/// Stops a heartbeat job for good. The owner comes from the job, so the caller passes the job it read.
pub async fn stop(driver: &dyn AgentDriver, agent: &AgentRef, job: &ScheduledJob) -> Result<(), SchedError> {
    let request = AgentRequest::ScheduleAction {
        job_id: job.id.clone(),
        owner: job.owner.clone(),
        action: ScheduleAction::Stop,
    };
    driver.agent_request(agent.profile.clone(), request).await?;
    Ok(())
}

/// The `/goal` slash text for an action. Pure: it checks the objective and budget and builds no driver call.
pub fn goal_prompt(action: GoalAction) -> Result<String, SchedError> {
    match action {
        GoalAction::Objective(Objective { text, budget }) => {
            let chars = text.chars().count();
            if chars == 0 || chars > MAX_OBJECTIVE_CHARS {
                return Err(invalid(format!(
                    "the objective is {chars} characters, the limit is {MAX_OBJECTIVE_CHARS}"
                )));
            }
            if let Some(value) = budget.filter(|v| !(MIN_BUDGET..=MAX_BUDGET).contains(v)) {
                return Err(invalid(format!("the budget {value} is outside {MIN_BUDGET}..={MAX_BUDGET}")));
            }
            Ok(goal_text(&GoalCommand::Set { objective: text, token_budget: budget }))
        }
        GoalAction::Status => Ok(goal_text(&GoalCommand::Status)),
        GoalAction::Clear => Ok(goal_text(&GoalCommand::Clear)),
        GoalAction::Pause => Ok(goal_text(&GoalCommand::Pause)),
        GoalAction::Resume => Ok(goal_text(&GoalCommand::Resume)),
        GoalAction::Stop => Ok("/goal stop".to_owned()),
    }
}

/// Checks a heartbeat draft; no driver call is made when it fails.
fn validate_draft(draft: &HeartbeatDraft) -> Result<(), SchedError> {
    cron::parse(&draft.schedule)?;
    let chars = draft.prompt.chars().count();
    if chars > MAX_PROMPT_CHARS {
        return Err(invalid(format!("the prompt is {chars} characters, the limit is {MAX_PROMPT_CHARS}")));
    }
    match draft.delivery {
        ScheduleDelivery::Steer | ScheduleDelivery::FollowUp => Ok(()),
        ScheduleDelivery::NewSession => Err(invalid("delivery must be steer or follow_up".to_owned())),
    }
}

/// Sends one heartbeat command to the session and waits for its answer. A closed session or a dropped reply is
/// `DriverError::Closed`; a refused command arrives as the driver's own typed error.
async fn extension(handle: &SessionHandle, command: HeartbeatCommand) -> Result<ExtensionResult, SchedError> {
    let (reply, outcome) = oneshot::channel();
    let command = SessionCommand::Extension { command: ExtensionCommand::Heartbeat(command), reply };
    handle.commands.send(command).await.map_err(|_| DriverError::Closed)?;
    let answer = outcome.await.map_err(|_| DriverError::Closed)?;
    answer.map_err(SchedError::from)
}

/// A rule break in a command's input, reported as a rejected command (the scheduler has no validation variant for
/// heartbeats; see the report).
fn invalid(message: String) -> SchedError {
    SchedError::Driver(DriverError::Rejected(message))
}
