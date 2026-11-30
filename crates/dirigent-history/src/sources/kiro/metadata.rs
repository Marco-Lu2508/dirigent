// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Kiro's `<id>.json` metadata, rewritten at the end of every turn. Ported from Codeg's `parse_meta`
//! (`src-tauri/src/parsers/kiro.rs`, lines 145-225), keeping the fields Dirigent's summary shows: the working
//! directory, the title, the times and the model named by `rts_model_state`.

use serde_json::Value;

use crate::timestamp::value_ms;

/// What the metadata file says about a session. Every field is optional: a missing or damaged file yields the
/// empty value and the log alone describes the session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Metadata {
    /// Working directory, as written.
    pub(super) cwd: Option<String>,
    /// Title the user or Kiro gave the session.
    pub(super) title: Option<String>,
    /// `created_at`, milliseconds since the Unix epoch.
    pub(super) created_ms: Option<i64>,
    /// `updated_at`, milliseconds since the Unix epoch.
    pub(super) updated_ms: Option<i64>,
    /// `session_state.rts_model_state.model_info.model_id`.
    pub(super) model: Option<String>,
}

/// Parses the bytes of a metadata file. Never fails: unparseable input gives [`Metadata::default`].
pub(super) fn parse(bytes: &[u8]) -> Metadata {
    let Ok(root) = serde_json::from_slice::<Value>(bytes) else {
        return Metadata::default();
    };
    let model_info = root
        .get("session_state")
        .and_then(|state| state.get("rts_model_state"))
        .and_then(|rts| rts.get("model_info"));
    Metadata {
        cwd: text_at(root.get("cwd")),
        title: text_at(root.get("title")),
        created_ms: root.get("created_at").and_then(value_ms),
        updated_ms: root.get("updated_at").and_then(value_ms),
        model: text_at(model_info.and_then(|info| info.get("model_id"))),
    }
}

/// A non-blank string value, unchanged.
fn text_at(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|text| !text.trim().is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_fields_the_summary_shows() {
        let bytes = br#"{"cwd":"/home/dev/demo","title":" ","created_at":"2026-03-01T10:00:00Z",
            "updated_at":"2026-03-01T10:01:30Z","session_state":{"rts_model_state":
            {"model_info":{"model_id":"claude-sonnet-4.5"}}}}"#;
        let meta = parse(bytes);
        assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
        assert_eq!(meta.title, None, "a blank title is no title");
        assert_eq!(meta.model.as_deref(), Some("claude-sonnet-4.5"));
        assert!(meta.updated_ms > meta.created_ms);
    }

    #[test]
    fn garbage_is_the_empty_metadata() {
        assert_eq!(parse(b"{not json"), Metadata::default());
        assert_eq!(parse(b"[]"), Metadata::default());
    }
}
