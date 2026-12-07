//! Detects the clarify questions Hermes asks as permission requests.
//!
//! Hermes 0.23.3 has no `elicitation/create` for this client, so it asks its clarify questions as permission requests
//! whose tool-call id starts with `clarify-` (the convention of `dirigent-acp` permissions and the fake agent).

use dirigent_types::PermissionRequest;

/// Tool-call id prefix Hermes uses for clarify questions.
const CLARIFY_PREFIX: &str = "clarify-";

/// Whether a permission request is a clarify question.
///
/// CO2c replaces this with the typed `elicitation/create` path; until then the prefix is the only signal.
#[must_use]
pub fn is_clarify(request: &PermissionRequest) -> bool {
    request.tool_call_id.as_ref().is_some_and(|id| id.as_str().starts_with(CLARIFY_PREFIX))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use dirigent_types::{PermissionRequest, PermissionRequestId, ToolCallId};

    use super::is_clarify;

    fn request(tool_call_id: Option<&str>) -> PermissionRequest {
        PermissionRequest {
            id: PermissionRequestId::new("p1"),
            tool_call_id: tool_call_id.map(ToolCallId::new),
            title: "Which colour?".to_owned(),
            options: Vec::new(),
            resolution: None,
        }
    }

    #[test]
    fn clarify_prefix_is_a_clarify_question() {
        assert!(is_clarify(&request(Some("clarify-3"))));
        assert!(!is_clarify(&request(Some("perm-check-3"))));
        assert!(!is_clarify(&request(Some("edit-approval-1"))));
        assert!(!is_clarify(&request(None)));
    }
}
