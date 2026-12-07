//! Orchestration types (P3): delegations between agent sessions, tasks on the kanban board, the origin of
//! agent-created sessions, the ask-user policy and the events of the orchestration service. Wire form and
//! compatibility rules are those of the other domain modules: enums are `snake_case`, new fields are
//! `#[serde(default)]`.

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, ProjectId, QuestionId, SessionId};
use crate::session::SessionState;
use crate::transcript::{QuestionRequest, QuestionResolution};

/// Defines a string identifier of the orchestration service, serialised as a plain string.
macro_rules! orch_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Wraps any string-like value.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// The identifier as a string slice.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

orch_id!(
    UserId,
    "Identifier of the user at the browser. Only this actor may approve, reject or release a halt."
);
orch_id!(DelegationId, "Identifier of a delegation: a child session that a parent agent started.");
orch_id!(TaskId, "Identifier of a task on the kanban board.");
orch_id!(TaskRunId, "Identifier of one run of a task.");

/// Where a task stands. Terminal states are `approved`, `rejected` and `cancelled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    /// Created, not yet run.
    Draft,
    /// Waiting for a free runner.
    Queued,
    /// The agent is working in the task worktree.
    Running,
    /// The agent asked a question and the task policy holds the run until the user answers.
    NeedsInput,
    /// The run ended; the user reviews the diff.
    Review,
    /// The user approved; the change is merged into the target branch.
    Approved,
    /// The user rejected; the worktree and branch are removed.
    Rejected,
    /// The run ended with an error.
    Failed,
    /// A budget limit stopped the run.
    BudgetExceeded,
    /// The global halt stopped the run; it resumes only after the halt is released.
    Halted,
    /// The user cancelled the task.
    Cancelled,
}

/// Limits of one delegation or task run. Exceeding any limit stops the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskBudget {
    /// Wall-clock limit of the run, in seconds. Default 1800 (30 minutes).
    pub max_runtime_secs: u64,
    /// Limit of agent turns. Default 40.
    pub max_turns: u32,
    /// Cost limit in micro-units of the driver-reported currency; `None` when the driver reports no usage.
    pub max_cost_micro: Option<u64>,
}

impl Default for TaskBudget {
    fn default() -> Self {
        Self { max_runtime_secs: 1800, max_turns: 40, max_cost_micro: None }
    }
}

/// What happens when the agent asks a question that needs a human.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskPolicy {
    /// Show the question to the user and wait for an answer (interactive sessions).
    AskUser,
    /// The agent gets an explicit "no answer" and the task moves to `needs_input` (tasks and delegations).
    FailClosed,
    /// Answer with the explicit default the question carries; recorded in the audit trail.
    AutoDefault,
}

/// Whether a run uses the sandbox container. The wire form is lowercase only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxPolicy {
    /// Run in a sandbox container; refuse the run when no container engine is available.
    #[default]
    Required,
    /// Run on the host. Only the user can choose this, and the choice is audited.
    Off,
}

/// Who or what started a session. Agent-created sessions are visible, attributable and stoppable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Origin {
    /// Started by the user.
    User,
    /// Started by an agent session, optionally as a delegation.
    Agent {
        /// The session that started this one.
        session: SessionId,
        /// The delegation this session belongs to, when there is one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delegation: Option<DelegationId>,
    },
    /// Started by a task run.
    Task {
        /// The task.
        task_id: TaskId,
        /// The run of the task.
        run_id: TaskRunId,
    },
}

/// The actor of an orchestration command. Only [`Actor::User`] may approve, reject, release a halt or set the
/// sandbox policy to `off`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    /// The user.
    User(UserId),
    /// An agent session.
    Session(SessionId),
    /// The server itself, for changes no user or session asked for (for example an opt-in auto-pickup of a forge item).
    System,
}

/// The agent a delegation runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRef {
    /// The configured agent.
    pub agent: AgentId,
    /// Agent profile; `None` is the agent's default profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// Progress of a delegation, shown on the parent's card. The full transcript stays in the child session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationProgress {
    /// State of the child session.
    pub status: SessionState,
    /// Agent turns the child has taken.
    pub turns: u32,
    /// Short excerpt of the child's last message, for display; `None` before the first message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message_excerpt: Option<String>,
    /// Time of the last change, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
}

/// Body of a delegation start: a child session that `parent` runs with `target`. Lives here (not in
/// `dirigent-sched`) because the protocol crate decodes it and may not depend on the scheduler. Defaults: ask
/// `fail_closed` (delegations run unattended), sandbox `required`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationRequest {
    /// The session that delegates.
    pub parent: SessionId,
    /// The agent the child session runs.
    pub target: AgentRef,
    /// The instruction for the child.
    pub prompt: String,
    /// Limits of the child session.
    #[serde(default)]
    pub budget: TaskBudget,
    /// What happens when the child asks a question.
    #[serde(default = "default_fail_closed")]
    pub ask: AskPolicy,
    /// Whether the child runs in the sandbox.
    #[serde(default)]
    pub sandbox: SandboxPolicy,
}

/// One task as the board lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSummary {
    /// The task.
    pub id: TaskId,
    /// The project the task belongs to.
    pub project: ProjectId,
    /// Title shown on the card.
    pub title: String,
    /// Current state.
    pub state: TaskState,
    /// Time of the last change, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
}

/// What the user submits to create a task. Defaults: budget per [`TaskBudget::default`], ask `fail_closed`,
/// sandbox `required`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDraft {
    /// The project whose repository the task changes.
    pub project: ProjectId,
    /// Title shown on the card; slugged into the branch name.
    pub title: String,
    /// The instruction for the agent.
    pub prompt: String,
    /// Branch the task is based on and merged into on approval.
    pub base_branch: String,
    /// Limits of the run.
    #[serde(default)]
    pub budget: TaskBudget,
    /// What happens when the agent asks a question.
    #[serde(default = "default_fail_closed")]
    pub ask: AskPolicy,
    /// Whether the run uses the sandbox.
    #[serde(default = "TaskDraft::default_sandbox")]
    pub sandbox: SandboxPolicy,
}

impl TaskDraft {
    /// The sandbox policy of a task that does not name one: `required`.
    #[must_use]
    pub fn default_sandbox() -> SandboxPolicy {
        SandboxPolicy::Required
    }
}

/// The default ask policy of tasks and delegations: `fail_closed`, because they run unattended.
fn default_fail_closed() -> AskPolicy {
    AskPolicy::FailClosed
}

/// An orchestration event. JSON: `{"type": "<snake_case name>", "data": <payload>}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum OrchEvent {
    /// A delegation's progress changed.
    DelegationProgress {
        /// The delegation.
        delegation: DelegationId,
        /// The new progress.
        progress: DelegationProgress,
    },
    /// A task changed state.
    TaskState {
        /// The task.
        task: TaskId,
        /// Its new state.
        state: TaskState,
    },
    /// A session asked the user a question.
    QuestionAsked {
        /// The session that asked.
        session: SessionId,
        /// The question.
        request: QuestionRequest,
    },
    /// A question was answered, declined, cancelled or dismissed.
    QuestionResolved {
        /// The session that asked.
        session: SessionId,
        /// The question.
        request: QuestionId,
        /// How it was resolved.
        resolution: QuestionResolution,
    },
    /// The global halt was engaged (`true`) or released (`false`).
    Halted {
        /// Whether the halt is engaged.
        engaged: bool,
    },
}
