//! Request bodies of the orchestration routes (`routes/orch.rs`). Delegation starts, task drafts and answers reuse
//! the domain types ([`dirigent_types::DelegationRequest`], [`dirigent_types::TaskDraft`],
//! [`crate::api::QuestionAnswerRequest`]); only the bodies without a domain type are defined here.

use serde::{Deserialize, Serialize};

use dirigent_types::ProjectId;

/// Body of [`crate::routes::ORCH_HALT`]: engage (`true`) or release (`false`) the global kill switch. Admin only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchHaltRequest {
    /// `true` engages the halt, `false` releases it.
    pub engaged: bool,
}

/// Query of [`crate::routes::TASKS_LIST`] (`GET /api/v1/tasks?project=<id>`). Response: the summaries, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskListQuery {
    /// The project whose tasks are listed.
    pub project: ProjectId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halt_body_round_trips_with_a_plain_flag() {
        let body = OrchHaltRequest { engaged: true };
        let text = serde_json::to_string(&body).unwrap();
        assert_eq!(text, r#"{"engaged":true}"#);
        let back: OrchHaltRequest = serde_json::from_str(&text).unwrap();
        assert_eq!(back, body);
    }

    #[test]
    fn task_list_query_names_the_project() {
        let query = TaskListQuery { project: ProjectId::new("p1") };
        let text = serde_json::to_string(&query).unwrap();
        assert_eq!(text, r#"{"project":"p1"}"#);
        let back: TaskListQuery = serde_json::from_str(&text).unwrap();
        assert_eq!(back, query);
    }
}
