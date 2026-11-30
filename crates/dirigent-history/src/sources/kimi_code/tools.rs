// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Tool names, kinds, titles and locations for Kimi Code's tool calls. Codeg's `tool.call` handling (`kimi_code.rs`
//! 934-1000 for previews) keeps the name and the argument preview; the kind mapping is this port's, because Kimi's
//! tool names are not classified in Codeg's Kimi parser.

use dirigent_types::{ToolKind, ToolLocation};
use serde_json::Value;

/// Plan-review tool. Its result is a success when Kimi's wording says so (see [`plan_review_kept_ok`]).
pub(super) const EXIT_PLAN_MODE: &str = "ExitPlanMode";

/// What a Kimi tool does. Unknown names are `Other`.
pub(super) fn kind_of(name: &str) -> ToolKind {
    match name {
        "ReadFile" | "ReadMediaFile" => ToolKind::Read,
        "WriteFile" | "StrReplaceFile" | "EditFile" => ToolKind::Edit,
        "Shell" | "Bash" => ToolKind::Execute,
        "Glob" | "Grep" => ToolKind::Search,
        "SearchWeb" | "FetchURL" => ToolKind::Fetch,
        "Agent" => ToolKind::Think,
        EXIT_PLAN_MODE => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    }
}

/// A one-line title: the tool name followed by its main argument, cut to 100 characters.
pub(super) fn title_of(name: &str, input: Option<&Value>) -> String {
    let detail = input.and_then(|args| main_argument(args));
    let title = match detail {
        Some(detail) => format!("{name} {detail}"),
        None => name.to_owned(),
    };
    crate::text::truncate_chars(&title, crate::text::TITLE_MAX_CHARS)
}

/// The argument a title shows: a command, a path, a pattern or a URL, whichever the tool carries.
fn main_argument(args: &Value) -> Option<&str> {
    ["command", "path", "file_path", "pattern", "query", "url", "description"]
        .iter()
        .find_map(|key| args.get(key).and_then(Value::as_str).filter(|text| !text.trim().is_empty()))
}

/// Files a call touches, from a `path` or `file_path` argument.
pub(super) fn locations_of(input: Option<&Value>) -> Vec<ToolLocation> {
    let Some(args) = input else { return Vec::new() };
    ["path", "file_path"]
        .iter()
        .find_map(|key| args.get(key).and_then(Value::as_str).filter(|path| !path.is_empty()))
        .map_or_else(Vec::new, |path| vec![ToolLocation { path: path.to_owned(), line: None }])
}

/// Whether an `ExitPlanMode` result is one Kimi means as success. Codeg's `kimi_plan_review_kept_ok`
/// (`kimi_code.rs` 976-983): the plan review reports an approved, dismissed or revised plan with `isError: true`
/// in some Kimi versions, so the wording decides, not the flag.
pub(super) fn plan_review_kept_ok(output: &str) -> bool {
    const OK_PREFIXES: &[&str] = &[
        "Exited plan mode.",
        "Plan approval dismissed.",
        "User requested revisions.",
        "User rejected the plan. Feedback:",
    ];
    let output = output.trim_start();
    OK_PREFIXES.iter().any(|prefix| output.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kinds_titles_and_locations_follow_the_tool() {
        assert_eq!(kind_of("Shell"), ToolKind::Execute);
        assert_eq!(kind_of("StrReplaceFile"), ToolKind::Edit);
        assert_eq!(kind_of("Mystery"), ToolKind::Other);
        assert_eq!(title_of("Shell", Some(&json!({"command": "ls -la"}))), "Shell ls -la");
        assert_eq!(title_of("Glob", None), "Glob");
        let locations = locations_of(Some(&json!({"path": "/home/dev/demo/README.md"})));
        assert_eq!(locations, vec![ToolLocation { path: "/home/dev/demo/README.md".into(), line: None }]);
    }

    #[test]
    fn plan_review_wording_decides_success() {
        assert!(plan_review_kept_ok("Exited plan mode. Proceed."));
        assert!(!plan_review_kept_ok("Plan rejected by user. Stop."));
    }
}
