//! Tolerant reading of the uninstall answer (audit 06 F01).
//!
//! The protocol documents a `JobRef` for `agents/uninstall`, but the server answers `Ack`
//! (`{"ok": true}`) — and a future 204 or an empty body must not turn a successful uninstall into a
//! reported failure either. So the UI accepts every success shape: no body at all, an explicitly ok
//! `Ack`, a `JobRef`, or an empty object. Anything else (notably `{"ok": false}`) stays a failure.

use serde_json::Value;

/// Whether the answer `body` of an uninstall call (`None` for a 204 or an empty body) means success.
#[must_use]
pub fn uninstall_succeeded(body: Option<&Value>) -> bool {
    let Some(value) = body else { return true };
    let Some(object) = value.as_object() else { return false };
    if object.get("ok") == Some(&Value::Bool(false)) {
        return false;
    }
    object.get("ok") == Some(&Value::Bool(true))
        || object.contains_key("job_id")
        || object.contains_key("jobId")
        || object.is_empty()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::uninstall_succeeded;

    #[test]
    fn the_servers_ack_is_a_success() {
        // Regression test: the server really answers Ack, which the old JobRef decoding reported as failure.
        assert!(uninstall_succeeded(Some(&json!({"ok": true}))));
    }

    #[test]
    fn every_documented_success_shape_counts() {
        assert!(uninstall_succeeded(None), "204 / empty body");
        assert!(uninstall_succeeded(Some(&json!({}))), "empty JSON object");
        assert!(uninstall_succeeded(Some(&json!({"job_id": "j1"}))), "protocol JobRef");
        assert!(uninstall_succeeded(Some(&json!({"jobId": "j1"}))), "camelCase JobRef");
    }

    #[test]
    fn failures_stay_failures() {
        assert!(!uninstall_succeeded(Some(&json!({"ok": false}))));
        assert!(!uninstall_succeeded(Some(&json!({"error": "nope"}))));
        assert!(!uninstall_succeeded(Some(&json!("ok"))));
        assert!(!uninstall_succeeded(Some(&json!(null))));
    }
}
