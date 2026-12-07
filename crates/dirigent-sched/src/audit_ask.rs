//! The audit entry of a question nobody answered: the ask policy used its explicit default, or the dialog timed out
//! and resolved to a denial. The drivers cannot write it (`dirigent-drivers` does not depend on the store), so the
//! server calls [`record_defaulted`] when a driver reports such a resolution.

use dirigent_store::orch::{AuditAction, OrchAudit};
use dirigent_store::{Store, StoreError};
use dirigent_types::Actor;
use serde_json::json;

// CO2c/CS: the server calls `record_defaulted` when it sees a `QuestionResolved` followed by one of the marker
// notices of `dirigent_drivers::ask::resolve` (`TIMEOUT_NOTICE`, `POLICY_DEFAULT_NOTICE`); not wired in CO2b.

/// Longest option id the payload keeps; option ids come from the agent.
const MAX_OPTION_LEN: usize = 64;

/// Why a question was resolved without the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultCause {
    /// The dialog timed out and resolved to a denial.
    Timeout,
    /// `AutoDefault` answered with the explicit default option the question carried.
    PolicyDefault,
}

impl DefaultCause {
    fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::PolicyDefault => "policy_default",
        }
    }
}

/// Writes an `AuditAction::Defaulted` entry for `subject` (the question id) through [`OrchAudit::record`].
///
/// The payload holds the kind, the cause and, for a policy default, the chosen option id cut to 64 characters. It never
/// holds the question text, the choices' labels, file contents, tokens or paths.
///
/// # Errors
///
/// Returns the store's error if the entry cannot be written.
pub fn record_defaulted(
    store: &Store,
    actor: Actor,
    subject: &str,
    cause: DefaultCause,
    option_id: Option<&str>,
) -> Result<u64, StoreError> {
    let option: Option<String> = option_id.map(|id| id.chars().take(MAX_OPTION_LEN).collect());
    let payload = json!({ "kind": "defaulted", "cause": cause.as_str(), "option": option });
    OrchAudit::record(&store.orch_audit(), actor, AuditAction::Defaulted, subject, &payload)
}
