// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Grok's `summary.json` (Codeg `src-tauri/src/parsers/grok.rs`, `read_summary_json`, lines 592-653): the session's
//! cwd, title, model, branch, times and sub-agent link. Every field is optional; a missing or malformed file yields
//! the empty summary, and the transcript's own data fills the gaps.

use std::path::Path;

use serde_json::Value;

use crate::timestamp::parse_rfc3339_ms;

/// The fields of `summary.json` this source reads.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Summary {
    /// `info.cwd`.
    pub(super) cwd: Option<String>,
    /// `generated_title`, else `session_summary`.
    pub(super) title: Option<String>,
    /// `current_model_id`.
    pub(super) model: Option<String>,
    /// `head_branch`.
    pub(super) git_branch: Option<String>,
    /// `created_at`, milliseconds.
    pub(super) created_ms: Option<i64>,
    /// `updated_at`, milliseconds.
    pub(super) updated_ms: Option<i64>,
    /// `parent_session_id`, set for a sub-agent session (`session_kind == "subagent"`).
    pub(super) parent_id: Option<String>,
}

/// Reads `<session_dir>/summary.json`. Missing, unreadable or malformed files give the empty summary.
pub(super) fn read(session_dir: &Path) -> Summary {
    let Ok(raw) = std::fs::read_to_string(session_dir.join("summary.json")) else {
        return Summary::default();
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Summary::default();
    };
    parse(&value)
}

/// Extracts the fields from a parsed `summary.json`.
pub(super) fn parse(value: &Value) -> Summary {
    let text = |pointer: &str| {
        value
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let time = |key: &str| value.get(key).and_then(Value::as_str).and_then(parse_rfc3339_ms);
    let is_subagent = value.get("session_kind").and_then(Value::as_str) == Some("subagent");
    Summary {
        cwd: text("/info/cwd"),
        title: text("/generated_title").or_else(|| text("/session_summary")),
        model: text("/current_model_id"),
        git_branch: text("/head_branch"),
        created_ms: time("created_at"),
        updated_ms: time("updated_at"),
        parent_id: if is_subagent { text("/parent_session_id") } else { None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_generated_title_and_ignores_blank_fields() {
        let value = serde_json::json!({
            "info": {"cwd": "  "},
            "generated_title": "",
            "session_summary": "Fallback",
            "current_model_id": "grok-4.5",
        });
        let summary = parse(&value);
        assert_eq!(summary.cwd, None);
        assert_eq!(summary.title.as_deref(), Some("Fallback"));
        assert_eq!(summary.model.as_deref(), Some("grok-4.5"));
    }

    #[test]
    fn parent_is_read_only_for_subagents() {
        let child = serde_json::json!({"session_kind": "subagent", "parent_session_id": "p1"});
        assert_eq!(parse(&child).parent_id.as_deref(), Some("p1"));
        let primary = serde_json::json!({"session_kind": "primary", "parent_session_id": "p1"});
        assert_eq!(parse(&primary).parent_id, None);
    }
}
