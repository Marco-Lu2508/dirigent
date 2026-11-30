// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Maps Antigravity's tool names to Dirigent's tool kinds.

use dirigent_types::ToolKind;

/// The kind of a tool, by the name the step or the planner gives it. Unknown names are [`ToolKind::Other`].
pub(super) fn kind_of(name: &str) -> ToolKind {
    match name {
        "run_command" => ToolKind::Execute,
        "view_file" | "read_url_content" => ToolKind::Read,
        "write_to_file" | "file_change" => ToolKind::Edit,
        "grep_search" | "list_directory" | "search_web" => ToolKind::Search,
        _ => ToolKind::Other,
    }
}
