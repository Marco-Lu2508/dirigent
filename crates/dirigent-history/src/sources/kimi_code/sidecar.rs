// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! The two small files next to a session's wire log: `state.json` (title) and `logs/kimi-code.log` (model).
//! Ported from Codeg's `read_state_title` and `read_session_log_model` (`kimi_code.rs` lines 1344-1403).

use std::path::Path;

use crate::text::{title_from_text, truncate_chars};

/// Kimi's placeholder title for a session nothing has titled yet.
const UNTITLED_SESSION_TITLE: &str = "New Session";

/// The title Kimi wrote to `state.json`, if it wrote a real one. Codeg cuts a title at the first injected
/// `<resource uri=…>` block; this port keeps the text as written, folded to one line.
pub(super) fn state_title(session_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(session_dir.join("state.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let typed = value.get("title")?.as_str()?.trim();
    if typed.is_empty() || typed == UNTITLED_SESSION_TITLE {
        return None;
    }
    title_from_text(typed).map(|title| truncate_chars(&title, crate::text::TITLE_MAX_CHARS))
}

/// The real model id from the session's own log: the `model=` token of the first `llm config` line.
/// `modelAlias=` does not match because only the exact `model=` token is read.
pub(super) fn log_model(session_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(session_dir.join("logs").join("kimi-code.log")).ok()?;
    raw.lines()
        .filter(|line| line.contains("llm config"))
        .flat_map(str::split_whitespace)
        .find_map(|token| token.strip_prefix("model=").map(str::trim).filter(|model| !model.is_empty()))
        .map(str::to_owned)
}
