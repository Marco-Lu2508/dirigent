// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Tool names, kinds and locations for `OpenClaw` tool calls (Codeg `extract_assistant_content`, `openclaw.rs` lines
//! 800-860). Codeg's edit-tool input limit does not apply here: Dirigent keeps the raw arguments whole.

use dirigent_types::{ToolKind, ToolLocation};
use serde_json::Value;

/// The kind a tool name stands for; unknown names are [`ToolKind::Other`].
#[must_use]
pub(super) fn kind_of(name: &str) -> ToolKind {
    match name.to_ascii_lowercase().as_str() {
        "read" | "read_file" | "cat" => ToolKind::Read,
        "write" | "edit" | "apply_patch" | "applypatch" | "patch" | "edit_file" | "editfile" => {
            ToolKind::Edit
        }
        "delete" | "rm" => ToolKind::Delete,
        "exec" | "bash" | "shell" | "process" | "run" => ToolKind::Execute,
        "grep" | "glob" | "find" | "search" | "ls" => ToolKind::Search,
        "web_fetch" | "web_search" | "fetch" => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}

/// The arguments of a tool call block: `arguments` as written, or `input` when that is what the block carries.
#[must_use]
pub(super) fn arguments_of(block: &Value) -> Option<&Value> {
    block.get("arguments").or_else(|| block.get("input"))
}

/// File locations named by the arguments (`path` or `file_path`), in the order the tool gives them.
#[must_use]
pub(super) fn locations_of(arguments: Option<&Value>) -> Vec<ToolLocation> {
    let Some(arguments) = arguments else { return Vec::new() };
    ["path", "file_path"]
        .iter()
        .filter_map(|key| arguments.get(key).and_then(Value::as_str).filter(|path| !path.is_empty()))
        .map(|path| ToolLocation { path: path.to_owned(), line: None })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_locations() {
        assert_eq!(kind_of("Edit"), ToolKind::Edit);
        assert_eq!(kind_of("exec"), ToolKind::Execute);
        assert_eq!(kind_of("mystery"), ToolKind::Other);
        let args = serde_json::json!({"file_path": "/a/b.rs"});
        assert_eq!(locations_of(Some(&args))[0].path, "/a/b.rs");
        assert!(locations_of(None).is_empty(), "no arguments, no locations");
    }
}
