//! Wire types of the git operations: repository status, branches, commits, stashes, worktrees, blobs, diff scopes
//! and the git settings. Types of diffs and merges live in `diff` and `merge`.

use serde::{Deserialize, Serialize};

use crate::diff::FileStatus;
use crate::ids::{AgentId, ProjectId};
use crate::merge::ConflictKind;

/// How the diff view lays out the two sides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffViewMode {
    /// Old and new side by side.
    #[default]
    Split,
    /// Old and new lines interleaved in one column.
    Inline,
}

/// The state of `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadInfo {
    /// Name of the checked-out branch; `None` when detached or unborn without a name.
    pub branch: Option<String>,
    /// Object id `HEAD` points to; `None` on an unborn branch.
    pub oid: Option<String>,
    /// True when `HEAD` is detached.
    pub detached: bool,
    /// True when the branch has no commit yet.
    pub unborn: bool,
    /// Upstream branch of the current branch, when configured.
    pub upstream: Option<String>,
    /// Commits the current branch has that the upstream lacks.
    pub ahead: Option<u32>,
    /// Commits the upstream has that the current branch lacks.
    pub behind: Option<u32>,
}

/// One changed path of the working tree or the index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusEntry {
    /// Path of the entry.
    pub path: String,
    /// Original path, set for renames.
    pub orig_path: Option<String>,
    /// Change between `HEAD` and the index, when there is one.
    pub index: Option<FileStatus>,
    /// Change between the index and the working tree, when there is one.
    pub worktree: Option<FileStatus>,
    /// Conflict kind, when the path is conflicted.
    pub conflict: Option<ConflictKind>,
    /// True for files git does not track yet.
    pub untracked: bool,
}

/// An operation git has in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    /// A merge stopped with conflicts or waits for a commit.
    Merge,
    /// A rebase is in progress.
    Rebase,
}

/// The status of one repository. At most 20,000 entries; `truncated` is set when the cap cut the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoStatus {
    /// Absolute path of the repository root.
    pub root: String,
    /// State of `HEAD`.
    pub head: HeadInfo,
    /// Changed paths.
    pub entries: Vec<StatusEntry>,
    /// Operation in progress, when there is one.
    pub operation: Option<OperationKind>,
    /// True when the entry cap cut the list.
    pub truncated: bool,
    /// Counter that grows when the repository changes; see `GitEvent::Changed`.
    pub revision: u64,
}

/// A local or remote branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    /// Short name of the branch.
    pub name: String,
    /// Object id the branch points to.
    pub oid: String,
    /// Upstream branch, when configured.
    pub upstream: Option<String>,
    /// True for the branch checked out in this worktree.
    pub current: bool,
    /// Path of the worktree that has the branch checked out, when there is one.
    pub worktree: Option<String>,
}

/// The branches of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchList {
    /// Name of the current branch.
    pub current: Option<String>,
    /// Local branches.
    pub local: Vec<BranchInfo>,
    /// Remote-tracking branches.
    pub remote: Vec<BranchInfo>,
}

/// One commit of a log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    /// Full object id.
    pub oid: String,
    /// Object ids of the parents.
    pub parents: Vec<String>,
    /// Author name.
    pub author_name: String,
    /// Author email.
    pub author_email: String,
    /// Author time, seconds since the Unix epoch.
    pub time_s: i64,
    /// First line of the message.
    pub subject: String,
    /// Refs that point to the commit.
    pub refs: Vec<String>,
}

/// One page of a commit log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPage {
    /// The commits of the page, newest first.
    pub commits: Vec<CommitInfo>,
    /// True when more commits follow this page.
    pub has_more: bool,
}

/// One stash entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashEntry {
    /// Position in the stash, 0 is the newest.
    pub index: u32,
    /// Object id of the stash commit.
    pub oid: String,
    /// Stash message.
    pub message: String,
    /// Branch the stash was made on.
    pub branch: String,
    /// Stash time, seconds since the Unix epoch.
    pub time_s: i64,
}

/// The stash list; at most 200 entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashList {
    /// The entries, newest first.
    pub entries: Vec<StashEntry>,
}

/// One linked worktree of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct WorktreeInfo {
    /// Absolute path of the worktree.
    pub path: String,
    /// Branch checked out there, when it is not detached.
    pub branch: Option<String>,
    /// Object id checked out there.
    pub oid: Option<String>,
    /// True when the worktree is detached.
    pub detached: bool,
    /// True for the main worktree of the repository.
    pub main: bool,
    /// True when git locked the worktree.
    pub locked: bool,
    /// True when git may prune the worktree (its folder is gone).
    pub prunable: bool,
    /// The Dirigent project registered for this worktree, when there is one.
    pub project_id: Option<ProjectId>,
}

/// The worktrees of a repository; at most 100 entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeList {
    /// The worktrees, main first.
    pub worktrees: Vec<WorktreeInfo>,
}

/// The content of one file at one revision.
///
/// `text` is set only when the blob is valid UTF-8, has no NUL in its first 8 KiB and is at most 2 MiB.
/// `image_base64` is set for PNG, JPEG, GIF and WebP files (by magic bytes) up to 8 MiB. Anything else has
/// `binary: true`, `size` and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobContent {
    /// Path of the file.
    pub path: String,
    /// Size of the blob in bytes.
    pub size: u64,
    /// True when the blob is not shown as text.
    pub binary: bool,
    /// True when the content was cut to the size limit.
    pub truncated: bool,
    /// UTF-8 text, when the blob qualifies.
    pub text: Option<String>,
    /// Base64 image data, when the blob is a supported image.
    pub image_base64: Option<String>,
    /// MIME type of `image_base64`.
    pub mime: Option<String>,
}

/// What a diff compares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiffScope {
    /// Working tree against the index.
    WorkTree,
    /// Index against `HEAD`.
    Staged,
    /// Working tree against `HEAD`.
    Head,
    /// One commit against its first parent.
    Commit {
        /// Revision of the commit.
        rev: String,
    },
    /// Two revisions.
    Range {
        /// Revision on the old side.
        from: String,
        /// Revision on the new side.
        to: String,
    },
    /// A stash entry against its base commit.
    Stash {
        /// Position of the stash entry.
        index: u32,
    },
}

/// Which version of a file a blob request reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlobRev {
    /// The file in the working tree.
    WorkTree,
    /// The file in the index.
    Index,
    /// The file at `HEAD`.
    Head,
    /// The file at a revision.
    Rev {
        /// Revision to read.
        rev: String,
    },
    /// One index stage of a conflicted file: 1 is the base, 2 ours, 3 theirs.
    Stage {
        /// Stage number, 1 to 3.
        stage: u8,
    },
}

/// The author identity Dirigent commits with, when set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitAuthor {
    /// Name, 1 to 100 characters.
    pub name: String,
    /// Email, 3 to 200 characters, without `<` or `>`.
    pub email: String,
}

/// The git section of the settings document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct GitSettings {
    /// Split or inline diff view. Default `split`.
    pub view: DiffViewMode,
    /// Context lines around each hunk, 0 to 20. Default 3.
    pub context_lines: u32,
    /// Highlight changed words inside changed lines. Default `true`.
    pub word_diff: bool,
    /// Ignore whitespace changes in diffs. Default `false`.
    pub ignore_whitespace: bool,
    /// Run git hooks on commit. Default `true`.
    pub run_hooks: bool,
    /// Trust repositories owned by another user. Default `false`.
    pub trust_foreign_owner: bool,
    /// Author identity for commits; `None` uses git's own configuration.
    pub author: Option<GitAuthor>,
    /// Agent that writes commit messages; `None` disables the generator.
    pub commit_message_agent: Option<AgentId>,
    /// Extra instructions for the commit-message agent, at most 2,000 characters. Default empty.
    pub commit_message_instructions: String,
}

impl Default for GitSettings {
    fn default() -> Self {
        Self {
            view: DiffViewMode::Split,
            context_lines: 3,
            word_diff: true,
            ignore_whitespace: false,
            run_hooks: true,
            trust_foreign_owner: false,
            author: None,
            commit_message_agent: None,
            commit_message_instructions: String::new(),
        }
    }
}

/// An event of the git service. JSON: `{"type": "changed", "data": {...}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum GitEvent {
    /// A repository changed. No event carries file names or diff text; clients refetch the status when
    /// `revision` grew. Sent at most once per 200 ms per root.
    Changed {
        /// Root of the repository.
        root: String,
        /// `HEAD` moved.
        head: bool,
        /// The index changed.
        index: bool,
        /// A ref changed.
        refs: bool,
        /// An operation started or ended.
        operation: bool,
        /// Revision of the repository since the server started.
        revision: u64,
    },
}
