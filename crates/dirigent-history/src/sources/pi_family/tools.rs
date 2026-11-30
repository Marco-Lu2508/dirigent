// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Maps pi tool names to Dirigent's tool kinds, titles and locations. Ported from Codeg's tool handling in
//! `parsers/pi.rs` (the `toolCall` names and the `bashExecution` synthetic `bash` tool, 1256-1319). Only what the
//! transcript model shows is kept: kind, a one-line title, and the file paths of read, write and edit calls.

use dirigent_types::{ToolKind, ToolLocation};
use serde_json::Value;

use crate::text::truncate_chars;

/// The kind of a pi tool, for icons and grouping. Unknown names are `Other`.
#[must_use]
pub fn kind_of(name: &str) -> ToolKind {
    match name {
        "read" => ToolKind::Read,
        "write" | "edit" => ToolKind::Edit,
        "bash" => ToolKind::Execute,
        "grep" | "find" | "ls" => ToolKind::Search,
        _ => ToolKind::Other,
    }
}

/// A one-line title such as `read src/main.rs` or the command a `bash` call ran. Falls back to the tool name.
#[must_use]
pub fn title_of(name: &str, input: &Value) -> String {
    let path = input.get("path").and_then(Value::as_str).filter(|p| !p.is_empty());
    let title = match name {
        "read" | "write" | "edit" => path.map(|path| format!("{name} {path}")),
        "bash" => input
            .get("command")
            .and_then(Value::as_str)
            .and_then(|command| command.lines().next())
            .map(|line| truncate_chars(line.trim(), 80)),
        _ => None,
    };
    title.unwrap_or_else(|| name.to_owned())
}

/// The file a read, write or edit call touches, as a location.
#[must_use]
pub fn locations_of(name: &str, input: &Value) -> Vec<ToolLocation> {
    if !matches!(name, "read" | "write" | "edit") {
        return Vec::new();
    }
    match input.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()) {
        Some(path) => vec![ToolLocation { path: path.to_owned(), line: None }],
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn titles_locations_and_kinds() {
        let input = json!({"path": "src/main.rs"});
        assert_eq!(title_of("read", &input), "read src/main.rs");
        assert_eq!(locations_of("read", &input)[0].path, "src/main.rs");
        assert_eq!(kind_of("edit"), ToolKind::Edit);
        assert_eq!(kind_of("mystery"), ToolKind::Other);
        assert_eq!(title_of("bash", &json!({"command": "cargo test\nmore"})), "cargo test");
        assert_eq!(locations_of("bash", &json!({"command": "ls"})).len(), 0);
    }
}
