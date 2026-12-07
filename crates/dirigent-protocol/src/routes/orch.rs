//! Routes of the orchestration service (P3). All are `POST` with a JSON body and the CSRF header, except `TASKS_LIST`
//! (`GET`) and `TASK_DIFF` (`GET`). Path parameters `{id}` are filled by the caller. Bodies and responses are in
//! [`crate::api::orch`] or the domain types named in each doc line. Every route is behind the API's auth and rate limit.

/// Start a delegation: a child session of a parent. Body: [`dirigent_types::DelegationRequest`]. Response: the
/// [`dirigent_types::DelegationId`] as a JSON string.
pub const DELEGATION_START: &str = "/api/v1/delegations";
/// Stop a delegation's child session. Path `{id}` is the delegation. Body: empty object. Response: 204, no body.
pub const DELEGATION_STOP: &str = "/api/v1/delegations/{id}/stop";
/// `GET`: tasks of a project. Query: [`crate::api::TaskListQuery`]. Response: `Vec<dirigent_types::TaskSummary>`.
pub const TASKS_LIST: &str = "/api/v1/tasks";
/// Create a task on the board. Body: [`dirigent_types::TaskDraft`]. Response: the [`dirigent_types::TaskId`] as a JSON string.
pub const TASK_CREATE: &str = "/api/v1/tasks";
/// Run a task in its own worktree. Path `{id}` is the task. Body: empty object. Response: the
/// [`dirigent_types::TaskRunId`] as a JSON string.
pub const TASK_RUN: &str = "/api/v1/tasks/{id}/run";
/// `GET`: the diff of a task's worktree against its recorded base commit. Path `{id}` is the task. Response:
/// [`dirigent_types::DiffFiles`].
pub const TASK_DIFF: &str = "/api/v1/tasks/{id}/diff";
/// Approve a task: merge its branch into the target branch. Path `{id}` is the task. Body: empty object. Response:
/// [`crate::api::GitOperationResponse`]. Only the user may call it.
pub const TASK_APPROVE: &str = "/api/v1/tasks/{id}/approve";
/// Reject a task: remove its worktree and branch after the user confirms. Path `{id}` is the task. Body: empty
/// object. Response: 204, no body.
pub const TASK_REJECT: &str = "/api/v1/tasks/{id}/reject";
/// Answer a question a task's agent asked. Path `{id}` is the task. Body: [`crate::api::QuestionAnswerRequest`].
/// Response: [`crate::api::Ack`].
pub const TASK_ANSWER: &str = "/api/v1/tasks/{id}/answer";
/// Release a task that the global halt stopped, so it is queued again (user only). Path `{id}` is the task. Body:
/// empty object. Response: 204, no body. The run does not start by itself: `TASK_RUN` starts it.
pub const TASK_RELEASE: &str = "/api/v1/tasks/{id}/release";
/// Engage or release the global halt (admin only). Body: [`crate::api::OrchHaltRequest`]. Response: [`crate::api::Ack`].
pub const ORCH_HALT: &str = "/api/v1/orch/halt";

#[cfg(test)]
mod tests {
    use super::*;

    /// Every orchestration route constant, for the namespace check.
    const ORCH: &[&str] = &[
        DELEGATION_START,
        DELEGATION_STOP,
        TASKS_LIST,
        TASK_CREATE,
        TASK_RUN,
        TASK_DIFF,
        TASK_APPROVE,
        TASK_REJECT,
        TASK_ANSWER,
        TASK_RELEASE,
        ORCH_HALT,
    ];

    #[test]
    fn orch_routes_live_under_the_api_namespace() {
        assert_eq!(ORCH.len(), 11);
        for route in ORCH {
            assert!(route.starts_with("/api/v1/"), "orchestration route outside the API: {route}");
        }
    }
}
