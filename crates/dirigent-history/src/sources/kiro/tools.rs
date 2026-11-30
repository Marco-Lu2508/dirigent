// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Kiro's built-in tools in Dirigent's terms: kind, title, locations and the diff of an edit. Ported from Codeg's
//! `canonical_tool` (`src-tauri/src/parsers/kiro.rs`, lines 485-617). Kiro's `write` is one tool whose `command`
//! picks the operation, and `read` takes a list of operations; both are read here into the shapes the dedicated
//! cards use. A tool without a card keeps its own name and kind `Other`.
//!
//! Not ported: the per-call purpose (`__tool_use_purpose`), which Dirigent's tool call has no field for, and the
//! `read` line offset (the title shows the path only).

use dirigent_types::{ToolContent, ToolKind, ToolLocation};
use serde_json::Value;

use crate::text::truncate_chars;

/// How one tool call reads in the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Call {
    /// Kind of tool, for icons and grouping.
    pub(super) kind: ToolKind,
    /// One-line title such as `Read src/main.rs`.
    pub(super) title: String,
    /// Files the call touches.
    pub(super) locations: Vec<ToolLocation>,
    /// The change an edit makes, shown while the call is pending. Empty for other tools.
    pub(super) diffs: Vec<ToolContent>,
}

impl Call {
    fn plain(kind: ToolKind, title: String) -> Self {
        Self { kind, title, locations: Vec::new(), diffs: Vec::new() }
    }

    fn at(kind: ToolKind, title: String, path: &str) -> Self {
        Self {
            locations: vec![ToolLocation { path: path.to_owned(), line: None }],
            ..Self::plain(kind, title)
        }
    }
}

/// Describes one call from its name and arguments. Never fails: an unrecognised shape is an `Other` call titled
/// with the tool's name.
pub(super) fn describe(name: &str, input: &Value) -> Call {
    let described = match name {
        "shell" => text(input, "command").map(|command| Call::plain(ToolKind::Execute, short(command))),
        "write" => write(input),
        "read" => read(input),
        "grep" => text(input, "pattern").map(|pattern| match text(input, "path") {
            Some(path) => Call::plain(ToolKind::Search, format!("Search \"{}\" in {path}", short(pattern))),
            None => Call::plain(ToolKind::Search, format!("Search \"{}\"", short(pattern))),
        }),
        "glob" => text(input, "pattern")
            .map(|pattern| Call::plain(ToolKind::Search, format!("Find {}", short(pattern)))),
        "web_fetch" => {
            text(input, "url").map(|url| Call::plain(ToolKind::Fetch, format!("Fetch {}", short(url))))
        }
        "web_search" => text(input, "query")
            .map(|query| Call::plain(ToolKind::Fetch, format!("Search the web for \"{}\"", short(query)))),
        _ => None,
    };
    described.unwrap_or_else(|| Call::plain(ToolKind::Other, name.to_owned()))
}

/// `write`: `create` makes a new file (a diff without old text), `strReplace` and `insert` edit one.
fn write(input: &Value) -> Option<Call> {
    let path = text(input, "path")?;
    let content = text(input, "content").unwrap_or_default();
    let (verb, diff) = match text(input, "command")? {
        "create" => (
            "Write",
            ToolContent::Diff { path: path.to_owned(), old_text: None, new_text: content.to_owned() },
        ),
        "strReplace" => (
            "Edit",
            ToolContent::Diff {
                path: path.to_owned(),
                old_text: Some(text(input, "oldStr").unwrap_or_default().to_owned()),
                new_text: text(input, "newStr").unwrap_or_default().to_owned(),
            },
        ),
        "insert" => (
            "Edit",
            ToolContent::Diff {
                path: path.to_owned(),
                old_text: Some(String::new()),
                new_text: content.to_owned(),
            },
        ),
        _ => return None,
    };
    Some(Call { diffs: vec![diff], ..Call::at(ToolKind::Edit, format!("{verb} {path}"), path) })
}

/// `read` with exactly one operation: a line range or an image is a read, a directory listing is a search.
fn read(input: &Value) -> Option<Call> {
    let operations = input.get("operations")?.as_array()?;
    let [operation] = operations.as_slice() else {
        return None;
    };
    match text(operation, "mode").unwrap_or("Line") {
        "Line" => {
            let path = text(operation, "path")?;
            Some(Call::at(ToolKind::Read, format!("Read {path}"), path))
        }
        "Directory" => {
            let path = text(operation, "path")?;
            Some(Call::at(ToolKind::Search, format!("List {path}"), path))
        }
        "Image" => {
            let [path] = operation.get("image_paths")?.as_array()?.as_slice() else {
                return None;
            };
            let path = path.as_str()?;
            Some(Call::at(ToolKind::Read, format!("Read {path}"), path))
        }
        _ => None,
    }
}

/// A string argument, if present.
fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The first line of a value, trimmed and cut to 80 characters, for titles.
fn short(text: &str) -> String {
    truncate_chars(text.lines().next().unwrap_or_default().trim(), 80)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn write_commands_become_edits_with_diffs() {
        let call = describe(
            "write",
            &json!({"command": "strReplace", "path": "/home/dev/demo/README.md",
            "oldStr": "teh", "newStr": "the"}),
        );
        assert_eq!(call.kind, ToolKind::Edit);
        assert_eq!(call.title, "Edit /home/dev/demo/README.md");
        assert_eq!(call.locations[0].path, "/home/dev/demo/README.md");
        assert_eq!(
            call.diffs,
            vec![ToolContent::Diff {
                path: "/home/dev/demo/README.md".into(),
                old_text: Some("teh".into()),
                new_text: "the".into(),
            }]
        );
    }

    #[test]
    fn a_single_line_read_is_a_read_and_several_are_unknown() {
        let one = describe("read", &json!({"operations": [{"path": "/home/dev/demo/src/main.rs"}]}));
        assert_eq!(one.kind, ToolKind::Read);
        assert_eq!(one.title, "Read /home/dev/demo/src/main.rs");
        let two = describe("read", &json!({"operations": [{"path": "a"}, {"path": "b"}]}));
        assert_eq!(two, Call::plain(ToolKind::Other, "read".into()));
    }

    #[test]
    fn shell_is_an_execute_titled_by_its_first_line() {
        let call = describe("shell", &json!({"command": "cargo test\nmore"}));
        assert_eq!((call.kind, call.title.as_str()), (ToolKind::Execute, "cargo test"));
    }

    #[test]
    fn unknown_tools_keep_their_name() {
        assert_eq!(describe("use_aws", &json!({})), Call::plain(ToolKind::Other, "use_aws".into()));
        assert_eq!(describe("shell", &json!(null)), Call::plain(ToolKind::Other, "shell".into()));
    }
}
