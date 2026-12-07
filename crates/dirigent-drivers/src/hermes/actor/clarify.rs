//! Detects the clarify questions Hermes asks as permission requests.
//!
//! Hermes 0.23.3 has no `elicitation/create` for this client, so it asks its clarify questions as permission requests
//! whose tool-call id starts with `clarify-` (the convention of `dirigent-acp` permissions and the fake agent).

use dirigent_types::{
    PermissionOption, PermissionOptionKind, PermissionRequest, QuestionKind, QuestionRequest,
    QuestionResolution,
};

use crate::DriverError;
use crate::ask::resolve::resolve_answer;

/// Tool-call id prefix Hermes uses for clarify questions.
const CLARIFY_PREFIX: &str = "clarify-";

/// Whether a permission request is a clarify question.
///
/// `CO2c` replaces this with the typed `elicitation/create` path; until then the prefix is the only signal.
#[must_use]
pub fn is_clarify(request: &PermissionRequest) -> bool {
    request.tool_call_id.as_ref().is_some_and(|id| id.as_str().starts_with(CLARIFY_PREFIX))
}

/// The id of the permission option that carries a resolution back to Hermes: `Ok(Some(id))` selects it, `Ok(None)`
/// cancels the permission request.
///
/// An answer must be one of the options the question offered (checked by [`resolve_answer`]) and is mapped to the
/// permission option with the same id, else the one with the same label. A decline selects the first reject option
/// (Hermes' `skip`); a dismissal cancels. Pure: nothing is sent and no state changes.
///
/// # Errors
///
/// [`DriverError::Rejected`] for an answer outside the offered set, or one that no permission option matches.
pub(super) fn permission_choice(
    question: &QuestionRequest,
    options: &[PermissionOption],
    resolution: &QuestionResolution,
) -> Result<Option<String>, DriverError> {
    match resolution {
        QuestionResolution::Answered { answers } => {
            let checked =
                resolve_answer(question, answers).map_err(|e| DriverError::Rejected(e.to_string()))?;
            let QuestionResolution::Answered { answers } = checked else {
                return Err(DriverError::Rejected("the reply holds no answer".to_owned()));
            };
            let (QuestionKind::Choice { options: offered, .. }, [picked]) =
                (&question.kind, answers.as_slice())
            else {
                return Err(DriverError::Rejected("Hermes clarify takes exactly one choice".to_owned()));
            };
            let label = offered.iter().find(|o| &o.id == picked).map(|o| o.name.as_str());
            options
                .iter()
                .find(|o| &o.id == picked)
                .or_else(|| options.iter().find(|o| Some(o.name.as_str()) == label))
                .map(|o| Some(o.id.clone()))
                .ok_or_else(|| DriverError::Rejected("no Hermes choice matches the answer".to_owned()))
        }
        QuestionResolution::Declined => Ok(options
            .iter()
            .find(|o| matches!(o.kind, PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways))
            .map(|o| o.id.clone())),
        QuestionResolution::Cancelled => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use dirigent_types::{
        PermissionOption, PermissionOptionKind, PermissionRequest, PermissionRequestId, QuestionId,
        QuestionKind, QuestionOption, QuestionRequest, QuestionResolution, ToolCallId,
    };

    use crate::DriverError;

    use super::{is_clarify, permission_choice};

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

    fn question(options: &[(&str, &str)]) -> QuestionRequest {
        QuestionRequest {
            id: QuestionId::new("q1"),
            message: "Which colour?".to_owned(),
            kind: QuestionKind::Choice {
                options: options
                    .iter()
                    .map(|(id, name)| QuestionOption { id: (*id).to_owned(), name: (*name).to_owned() })
                    .collect(),
                multi: false,
            },
            resolution: None,
        }
    }

    fn permission_options() -> Vec<PermissionOption> {
        let option =
            |id: &str, name: &str, kind| PermissionOption { id: id.to_owned(), name: name.to_owned(), kind };
        vec![
            option("a", "red", PermissionOptionKind::AllowOnce),
            option("b", "blue", PermissionOptionKind::AllowOnce),
            option("skip", "Skip", PermissionOptionKind::RejectOnce),
        ]
    }

    fn answered(id: &str) -> QuestionResolution {
        QuestionResolution::Answered { answers: vec![id.to_owned()] }
    }

    #[test]
    fn answers_map_by_id_then_by_label() {
        let by_id = question(&[("a", "red"), ("b", "blue")]);
        assert_eq!(
            permission_choice(&by_id, &permission_options(), &answered("b")).unwrap(),
            Some("b".to_owned())
        );
        let by_label = question(&[("1", "red"), ("2", "blue")]);
        assert_eq!(
            permission_choice(&by_label, &permission_options(), &answered("2")).unwrap(),
            Some("b".to_owned())
        );
    }

    #[test]
    fn answers_outside_the_offered_set_or_without_a_match_are_refused() {
        let q = question(&[("a", "red"), ("b", "blue")]);
        assert!(matches!(
            permission_choice(&q, &permission_options(), &answered("skip")),
            Err(DriverError::Rejected(_))
        ));
        let unmatched = question(&[("x", "green")]);
        assert!(matches!(
            permission_choice(&unmatched, &permission_options(), &answered("x")),
            Err(DriverError::Rejected(_))
        ));
    }

    #[test]
    fn decline_selects_the_reject_option_and_dismissal_cancels() {
        let q = question(&[("a", "red")]);
        assert_eq!(
            permission_choice(&q, &permission_options(), &QuestionResolution::Declined).unwrap(),
            Some("skip".to_owned())
        );
        assert_eq!(
            permission_choice(&q, &permission_options(), &QuestionResolution::Cancelled).unwrap(),
            None
        );
    }
}
