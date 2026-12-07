//! Pure view model of the capabilities page (P4 PB16): grouping by kind, the deterministic sort, the error row and the
//! empty state. No DOM here; `tests/capabilities_ui.rs` includes this file and runs it natively.

use dirigent_types::{Capability, CapabilityInventory, CapabilityKind};
use serde::Deserialize;

/// Longest stderr text shown, in characters. The server cuts it too; the page cuts again as a second bound.
pub const STDERR_MAX_CHARS: usize = 500;

/// The kinds in the order the page shows their tables.
pub const KIND_ORDER: [CapabilityKind; 6] = [
    CapabilityKind::Package,
    CapabilityKind::Plugin,
    CapabilityKind::Extension,
    CapabilityKind::Skill,
    CapabilityKind::Prompt,
    CapabilityKind::McpServer,
];

/// Position of `kind` in [`KIND_ORDER`].
#[must_use]
pub const fn kind_rank(kind: CapabilityKind) -> usize {
    match kind {
        CapabilityKind::Package => 0,
        CapabilityKind::Plugin => 1,
        CapabilityKind::Extension => 2,
        CapabilityKind::Skill => 3,
        CapabilityKind::Prompt => 4,
        CapabilityKind::McpServer => 5,
    }
}

/// Heading of a kind's table.
#[must_use]
pub const fn kind_label(kind: CapabilityKind) -> &'static str {
    match kind {
        CapabilityKind::Package => "Packages",
        CapabilityKind::Plugin => "Plugins",
        CapabilityKind::Extension => "Extensions",
        CapabilityKind::Skill => "Skills",
        CapabilityKind::Prompt => "Prompts",
        CapabilityKind::McpServer => "MCP servers",
    }
}

/// The enabled flag as text.
#[must_use]
pub const fn enabled_label(enabled: bool) -> &'static str {
    if enabled { "Enabled" } else { "Disabled" }
}

/// The error body the server sends for a failed request: a stable code, a fixed message and, for a failed listing,
/// the cut stderr.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ErrorBody {
    /// Stable error kind.
    pub code: String,
    /// Fixed text for the kind.
    pub message: String,
    /// Start of the listing command's stderr, when there is one.
    #[serde(default)]
    pub stderr: Option<String>,
}

/// An error row: the kind, its message and the stderr cut to [`STDERR_MAX_CHARS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRow {
    /// Error kind shown in the row.
    pub code: String,
    /// Fixed message of the kind.
    pub message: String,
    /// Stderr text, already cut; shown as a text node only.
    pub stderr: Option<String>,
}

/// One kind's table: its capabilities in sort order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The kind of every row.
    pub kind: CapabilityKind,
    /// The rows, sorted by name.
    pub rows: Vec<Capability>,
}

/// What the page shows for one listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    /// The agent reports nothing installed.
    Empty,
    /// One table per kind that has rows, in [`KIND_ORDER`].
    Rows(Vec<Group>),
    /// The listing failed: one row with the error kind.
    Error(ErrorRow),
}

/// Cuts `text` to [`STDERR_MAX_CHARS`] characters.
#[must_use]
pub fn cut_stderr(text: &str) -> String {
    text.chars().take(STDERR_MAX_CHARS).collect()
}

/// Sorts by kind (in [`KIND_ORDER`]) and then by name. The sort is stable: equal keys keep their input order.
pub fn sort_items(items: &mut [Capability]) {
    items.sort_by(|a, b| kind_rank(a.kind).cmp(&kind_rank(b.kind)).then_with(|| a.name.cmp(&b.name)));
}

/// Groups the capabilities by kind. Kinds without rows get no table.
#[must_use]
pub fn group(items: &[Capability]) -> Vec<Group> {
    let mut sorted = items.to_vec();
    sort_items(&mut sorted);
    KIND_ORDER
        .iter()
        .filter_map(|kind| {
            let rows: Vec<Capability> = sorted.iter().filter(|item| item.kind == *kind).cloned().collect();
            (!rows.is_empty()).then_some(Group { kind: *kind, rows })
        })
        .collect()
}

/// The view of a successful listing.
#[must_use]
pub fn view_of(inventory: &CapabilityInventory) -> View {
    if inventory.items.is_empty() { View::Empty } else { View::Rows(group(&inventory.items)) }
}

/// The view of a failed request. The stderr is cut here as well as on the server.
#[must_use]
pub fn error_view(body: &ErrorBody) -> View {
    View::Error(ErrorRow {
        code: body.code.clone(),
        message: body.message.clone(),
        stderr: body.stderr.as_deref().map(cut_stderr),
    })
}
