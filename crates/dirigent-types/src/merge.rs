//! Wire types of three-way merges: the chunk model of a conflicted file, the user's per-chunk choices, the composed
//! result, and the conflict lists of an operation.
//!
//! Storage rule (P2 part 3, section 5.2): a `Stable` chunk keeps its lines only in `base`; a `Both` chunk keeps the
//! shared new lines in `ours`; `OursOnly`, `TheirsOnly` and `Conflict` keep all three sides. Lines keep their
//! terminators, so joining any consistent choice reproduces the bytes of the file.

use serde::{Deserialize, Serialize};

use crate::git::OperationKind;

/// How a chunk of a three-way merge relates the three sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChunkKind {
    /// Unchanged on both sides.
    Stable,
    /// Changed only on our side.
    OursOnly,
    /// Changed only on their side.
    TheirsOnly,
    /// Changed identically on both sides.
    Both,
    /// Changed differently on both sides; needs a choice.
    Conflict,
}

/// One chunk of a merge model. The lines each chunk keeps depend on its kind (see the module documentation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeChunk {
    /// Relation of the three sides.
    pub kind: ChunkKind,
    /// Lines of the common ancestor.
    pub base: Vec<String>,
    /// Lines of our side.
    pub ours: Vec<String>,
    /// Lines of their side.
    pub theirs: Vec<String>,
}

/// The chunks of one conflicted file, in file order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeModel {
    /// The chunks; at most 200,000 lines in total.
    pub chunks: Vec<MergeChunk>,
}

/// The user's resolution of one chunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChunkChoice {
    /// Take the automatic result of the chunk (see `Auto` in the module documentation).
    Auto,
    /// Take our lines.
    Ours,
    /// Take their lines.
    Theirs,
    /// Take our lines, then theirs.
    OursThenTheirs,
    /// Take their lines, then ours.
    TheirsThenOurs,
    /// Take the common ancestor's lines.
    Base,
    /// Take the given text instead; it is split into lines on the server.
    Custom {
        /// Replacement text.
        text: String,
    },
}

/// Where a chunk landed in the composed result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultSpan {
    /// Index of the chunk in the merge model.
    pub chunk: u32,
    /// First line of the chunk in the result, 0-based.
    pub start_line: u32,
    /// Line after the chunk's last line in the result, 0-based, exclusive.
    pub end_line: u32,
}

/// A composed file: the text with the choices applied, and where each chunk ended up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Composed {
    /// The resulting file content. Unresolved conflicts show git's conflict markers.
    pub text: String,
    /// Indices of the conflict chunks that still have no choice.
    pub unresolved: Vec<u32>,
    /// Line ranges of every chunk in `text`.
    pub spans: Vec<ResultSpan>,
}

/// The kind of conflict a path is in, as git reports it in the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// Both sides modified the file.
    BothModified,
    /// Both sides added the file with different content.
    BothAdded,
    /// We deleted the file, they modified it.
    DeletedByUs,
    /// They deleted the file, we modified it.
    DeletedByThem,
    /// We added the file, they have no such file.
    AddedByUs,
    /// They added the file, we have no such file.
    AddedByThem,
    /// Both sides deleted the file.
    BothDeleted,
}

/// One conflicted path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictFile {
    /// Path of the conflicted file.
    pub path: String,
    /// The kind of conflict.
    pub kind: ConflictKind,
}

/// The conflicted paths of the repository, with the operation that produced them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictList {
    /// The operation in progress, when there is one.
    pub operation: Option<OperationKind>,
    /// The conflicted paths; at most 20,000 entries.
    pub files: Vec<ConflictFile>,
}

/// Why a conflict has no chunk model and can only be resolved as a whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WholeFileReason {
    /// The file is binary.
    Binary,
    /// The file is not valid UTF-8.
    NotUtf8,
    /// The file is larger than the model limit.
    TooLarge,
    /// The conflict is a delete against a modification.
    DeleteConflict,
}

/// One side of a conflict, used to take a whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictSide {
    /// Our version of the file.
    Ours,
    /// Their version of the file.
    Theirs,
    /// Delete the file.
    Delete,
}

/// Everything the merge editor needs to show one conflicted file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictModel {
    /// Path of the conflicted file.
    pub path: String,
    /// The kind of conflict.
    pub kind: ConflictKind,
    /// Hash of the three stages; `GitConflictResolveRequest.token` must equal it.
    pub token: String,
    /// Label of our side, for the conflict markers.
    pub ours_label: String,
    /// Label of their side, for the conflict markers.
    pub theirs_label: String,
    /// Label of the common ancestor: `"base"` or a short oid.
    pub base_label: String,
    /// True when the file uses CRLF line endings.
    pub crlf: bool,
    /// True when the file ends with a line terminator.
    pub final_newline: bool,
    /// Set when only a whole-file resolution is possible; `model` is then `None`.
    pub whole_file_only: Option<WholeFileReason>,
    /// The chunk model; `None` exactly when `whole_file_only` is set.
    pub model: Option<MergeModel>,
}
