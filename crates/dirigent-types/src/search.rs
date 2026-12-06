//! Wire types of workspace search (P2): fuzzy file matches, content matches, the search event stream and its
//! options. Search events travel on the WebSocket hub as `GlobalEvent::Search`.

use serde::{Deserialize, Serialize};

use crate::files::WorkspacePath;

/// A file whose path matched a fuzzy query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMatch {
    /// The matched file.
    pub path: WorkspacePath,
    /// Scorer result; higher is better.
    pub score: u32,
    /// Char ranges `(start, end)` of the query inside the path, end exclusive.
    pub match_ranges: Vec<(u32, u32)>,
}

/// One line of a file that matched a content query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentMatch {
    /// The file.
    pub path: WorkspacePath,
    /// Zero-based line index.
    pub line: u32,
    /// Char column where the first match starts.
    pub col: u32,
    /// The line, trimmed to a short window around the match.
    pub preview: String,
    /// Char ranges `(start, end)` of every match inside `preview`, end exclusive.
    pub ranges: Vec<(u32, u32)>,
}

/// One event of a content search stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum SearchEvent {
    /// A batch of up to 100 matches.
    Batch {
        /// The matches, in path order.
        matches: Vec<ContentMatch>,
    },
    /// How many files were scanned so far.
    Progress {
        /// Files scanned.
        scanned: u64,
        /// Files to scan in total.
        total: u64,
    },
    /// The search finished.
    Done {
        /// `true` when `max_results` cut the result short.
        truncated: bool,
        /// Wall-clock time of the search.
        elapsed_ms: u64,
    },
    /// The search stopped with an error.
    Failed {
        /// Safe to show to the user.
        message: String,
    },
}

/// Options of a content search. [`Default`] gives a literal, case-insensitive search of files up to 2 MiB with at
/// most 10,000 results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchOptions {
    /// The query is a regular expression (`true`) or literal text (`false`).
    pub regex: bool,
    /// Match case exactly.
    pub case_sensitive: bool,
    /// Match whole words only.
    pub whole_word: bool,
    /// Glob patterns a path must match; empty means every path.
    pub include: Vec<String>,
    /// Glob patterns that exclude a path.
    pub exclude: Vec<String>,
    /// Files larger than this are skipped, in bytes.
    pub max_file_bytes: u64,
    /// Stop after this many matches.
    pub max_results: u32,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            regex: false,
            case_sensitive: false,
            whole_word: false,
            include: Vec::new(),
            exclude: Vec::new(),
            max_file_bytes: 2_097_152,
            max_results: 10_000,
        }
    }
}
