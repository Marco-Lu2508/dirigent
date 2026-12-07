//! Declarative UI specs (P4 PB20). An agent describes a panel as a tree of these nodes; the browser renders it with
//! escaped text only. `UiSpec::parse` and the limit checks live with the parser (PB20); this module holds the types
//! and the limits they share.

use serde::{Deserialize, Serialize};

mod limits;
mod parse;

pub use parse::UiSpecError;

/// Deepest nesting of nodes a spec may have.
pub const MAX_DEPTH: usize = 8;
/// Most nodes a spec may have in total.
pub const MAX_NODES: usize = 2_000;
/// Longest string of a node, in characters.
pub const MAX_TEXT: usize = 8_000;

/// A whole spec. The version this build understands is 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSpec {
    /// Spec version; must be 1.
    pub version: u32,
    /// The root node.
    pub root: UiNode,
}

impl UiSpec {
    /// Parses and checks the body of a fenced `dirigent-ui` block.
    ///
    /// Refuses, before building the tree: input over 64 KiB, a version other than 1, unknown tags or fields, a
    /// link scheme outside http, https and mailto, nesting deeper than [`MAX_DEPTH`], more than [`MAX_NODES`]
    /// nodes, strings over [`MAX_TEXT`] characters, and any schema mismatch.
    ///
    /// # Errors
    ///
    /// Returns [`UiSpecError`] for every refusal. The caller renders the raw block as plain text.
    pub fn parse(block: &str) -> Result<Self, UiSpecError> {
        parse::parse_spec(block)
    }
}

/// Kind of a chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    /// Vertical bars.
    Bar,
    /// A line through the values.
    Line,
    /// A pie of the values.
    Pie,
}

/// Colour tone of a badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// Neutral.
    Neutral,
    /// Good.
    Ok,
    /// Attention.
    Warn,
    /// Failure.
    Error,
}

/// One node of a spec. The tag is `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiNode {
    /// A titled box around child nodes.
    Card {
        /// Title text.
        title: String,
        /// Child nodes.
        children: Vec<UiNode>,
    },
    /// A table of text cells.
    Table {
        /// Column headers.
        headers: Vec<String>,
        /// Rows of cells.
        rows: Vec<Vec<String>>,
    },
    /// A chart of labelled values.
    Chart {
        /// Kind of chart.
        chart: ChartKind,
        /// One label per value.
        labels: Vec<String>,
        /// The values.
        values: Vec<f64>,
    },
    /// A list of child nodes.
    List {
        /// The items.
        items: Vec<UiNode>,
    },
    /// Plain text.
    Text {
        /// The text.
        value: String,
    },
    /// A code block; `language` is a token such as `rust`.
    Code {
        /// Language token, at most 32 characters.
        language: String,
        /// The code.
        value: String,
    },
    /// A short coloured label.
    Badge {
        /// Label text.
        label: String,
        /// Colour tone.
        tone: Tone,
    },
    /// A link. Only `https` and loopback `http` targets are rendered as links.
    Link {
        /// Link text.
        label: String,
        /// Target URL.
        href: String,
    },
}
