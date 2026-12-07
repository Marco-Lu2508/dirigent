//! The new-task form (P3, CO10): its fields, validation and the sandbox-off confirmation state. Pure; the
//! component in `mod.rs` renders it. A `sandbox off` request is sent only after the user confirmed the audit notice.

use dirigent_types::{AskPolicy, ProjectId, SandboxPolicy, TaskBudget, TaskDraft};

/// The audit consequence shown in the `sandbox off` confirmation dialog.
pub const SANDBOX_OFF_CONSEQUENCE: &str = "Sandbox off runs the agent directly on this host, outside the container. \
The choice is recorded in the audit trail with your user identity. Continue only if you accept that.";

/// Note shown under a cost limit: without usage reports from the driver, the run stops at its first turn.
pub const COST_STOP_NOTE: &str = "The driver of this agent reports no cost, so this task stops at its first turn \
when a cost limit is set.";

/// The state of the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftForm {
    /// Title shown on the card.
    pub title: String,
    /// Instruction for the agent.
    pub prompt: String,
    /// Branch the task is based on.
    pub base_branch: String,
    /// Wall-clock limit in seconds.
    pub max_runtime_secs: u64,
    /// Turn limit.
    pub max_turns: u32,
    /// Cost limit in micro-units; `None` sets no limit.
    pub max_cost_micro: Option<u64>,
    /// What happens when the agent asks a question.
    pub ask: AskPolicy,
    /// Sandbox choice.
    pub sandbox: SandboxPolicy,
    /// True once the user confirmed `sandbox off` in the dialog.
    pub sandbox_confirmed: bool,
}

impl Default for DraftForm {
    fn default() -> Self {
        let budget = TaskBudget::default();
        Self {
            title: String::new(),
            prompt: String::new(),
            base_branch: String::new(),
            max_runtime_secs: budget.max_runtime_secs,
            max_turns: budget.max_turns,
            max_cost_micro: budget.max_cost_micro,
            ask: AskPolicy::FailClosed,
            sandbox: SandboxPolicy::Required,
            sandbox_confirmed: false,
        }
    }
}

/// The outcome of pressing submit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submit {
    /// The request to send.
    Send(TaskDraft),
    /// `sandbox off` was chosen and not yet confirmed: show the dialog, send nothing.
    ConfirmSandboxOff,
    /// A field is missing; the text is shown to the user.
    Invalid(&'static str),
}

/// Picks a sandbox policy. Any change clears an earlier confirmation.
pub fn set_sandbox(form: &mut DraftForm, sandbox: SandboxPolicy) {
    form.sandbox = sandbox;
    form.sandbox_confirmed = false;
}

/// The user clicked through the `sandbox off` dialog. Has no effect for other choices.
pub fn confirm_sandbox_off(form: &mut DraftForm) {
    if form.sandbox == SandboxPolicy::Off {
        form.sandbox_confirmed = true;
    }
}

/// The user cancelled the dialog: the sandbox goes back to `required`.
pub fn cancel_sandbox_off(form: &mut DraftForm) {
    set_sandbox(form, SandboxPolicy::Required);
}

/// Validates the form and returns what to do.
#[must_use]
pub fn submit(form: &DraftForm, project: &ProjectId) -> Submit {
    if form.title.trim().is_empty() {
        return Submit::Invalid("Give the task a title.");
    }
    if form.prompt.trim().is_empty() {
        return Submit::Invalid("Write the instruction for the agent.");
    }
    if form.base_branch.trim().is_empty() {
        return Submit::Invalid("Choose the base branch.");
    }
    if form.sandbox == SandboxPolicy::Off && !form.sandbox_confirmed {
        return Submit::ConfirmSandboxOff;
    }
    Submit::Send(TaskDraft {
        project: project.clone(),
        title: form.title.trim().to_owned(),
        prompt: form.prompt.clone(),
        base_branch: form.base_branch.trim().to_owned(),
        budget: TaskBudget {
            max_runtime_secs: form.max_runtime_secs,
            max_turns: form.max_turns,
            max_cost_micro: form.max_cost_micro,
        },
        ask: form.ask,
        sandbox: form.sandbox,
    })
}

/// The note to show under the cost limit, when one is set.
#[must_use]
pub const fn cost_stop_note(max_cost_micro: Option<u64>) -> Option<&'static str> {
    match max_cost_micro {
        Some(_) => Some(COST_STOP_NOTE),
        None => None,
    }
}
