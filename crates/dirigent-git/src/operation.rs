//! Inputs and results of merge, rebase and the other operations that can stop on conflicts.

/// Parameters of a merge into the current branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeSpec {
    /// Revision to merge in.
    pub rev: String,
    /// Create a merge commit even when fast-forward is possible.
    pub no_ff: bool,
    /// Squash the merged commits into one change without a merge commit.
    pub squash: bool,
}

/// Outcome of an operation that may stop on conflicts instead of finishing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationResult {
    /// True when the operation finished; false when it stopped and needs a resolution.
    pub completed: bool,
    /// Paths that still have conflicts.
    pub conflicts: Vec<String>,
    /// Message git printed, for display.
    pub message: String,
}
