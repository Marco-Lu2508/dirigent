//! Routes of the git service (P2). All are `POST` with a JSON body and the CSRF header, except `GIT_INFO`, which
//! takes an empty object. Bodies and responses are in [`crate::api::git`].

/// Status of a repository. Body: [`crate::api::GitStatusRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_STATUS: &str = "/api/v1/git/status";
/// Initialise a repository. Body: [`crate::api::GitInitRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_INIT: &str = "/api/v1/git/init";
/// File list of a diff. Body: [`crate::api::GitDiffFilesRequest`]. Response: [`dirigent_types::DiffFiles`].
pub const GIT_DIFF_FILES: &str = "/api/v1/git/diff/files";
/// Full diff of one file. Body: [`crate::api::GitDiffFileRequest`]. Response: [`dirigent_types::FileDiff`].
pub const GIT_DIFF_FILE: &str = "/api/v1/git/diff/file";
/// Content of one file at one revision. Body: [`crate::api::GitBlobRequest`]. Response: [`dirigent_types::BlobContent`].
pub const GIT_BLOB: &str = "/api/v1/git/blob";
/// Stage whole files. Body: [`crate::api::GitPathsRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_STAGE: &str = "/api/v1/git/stage";
/// Unstage whole files. Body: [`crate::api::GitPathsRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_UNSTAGE: &str = "/api/v1/git/unstage";
/// Stage selected hunks. Body: [`crate::api::GitHunksRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_STAGE_HUNKS: &str = "/api/v1/git/stage-hunks";
/// Unstage selected hunks. Body: [`crate::api::GitHunksRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_UNSTAGE_HUNKS: &str = "/api/v1/git/unstage-hunks";
/// Discard working-tree changes of files. Body: [`crate::api::GitDiscardRequest`]. Response: [`crate::api::GitDiscardResponse`].
pub const GIT_DISCARD: &str = "/api/v1/git/discard";
/// Discard selected hunks. Body: [`crate::api::GitHunksRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_DISCARD_HUNKS: &str = "/api/v1/git/discard-hunks";
/// Commit staged changes or the given paths. Body: [`crate::api::GitCommitRequest`]. Response: [`crate::api::GitCommitResponse`].
pub const GIT_COMMIT: &str = "/api/v1/git/commit";
/// Generate a commit message with the commit-message agent. Body: [`crate::api::GitCommitMessageRequest`].
/// Response: [`crate::api::GitCommitMessageResponse`].
pub const GIT_COMMIT_MESSAGE: &str = "/api/v1/git/commit-message";
/// Cancel a running commit-message generation. Body: [`crate::api::GitCommitMessageCancel`]. Response: [`crate::api::Ack`].
pub const GIT_COMMIT_MESSAGE_CANCEL: &str = "/api/v1/git/commit-message/cancel";
/// One page of the commit log. Body: [`crate::api::GitLogRequest`]. Response: [`dirigent_types::LogPage`].
pub const GIT_LOG: &str = "/api/v1/git/log";
/// Files changed by one commit. Body: [`crate::api::GitRevRequest`]. Response: [`dirigent_types::DiffFiles`].
pub const GIT_COMMIT_FILES: &str = "/api/v1/git/commit-files";
/// Move `HEAD` and optionally the index and worktree. Body: [`crate::api::GitResetRequest`]. Response: [`crate::api::GitResetResponse`].
pub const GIT_RESET: &str = "/api/v1/git/reset";
/// Local and remote branches. Body: [`crate::api::GitRepoRequest`]. Response: [`dirigent_types::BranchList`].
pub const GIT_BRANCHES: &str = "/api/v1/git/branches";
/// Create a branch. Body: [`crate::api::GitBranchCreateRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_BRANCH_CREATE: &str = "/api/v1/git/branch/create";
/// Switch to a branch. Body: [`crate::api::GitCheckoutRequest`]. Response: [`crate::api::GitCheckoutResponse`].
pub const GIT_CHECKOUT: &str = "/api/v1/git/checkout";
/// Delete a branch. Body: [`crate::api::GitBranchDeleteRequest`]. Response: [`crate::api::GitBranchDeleteResponse`].
pub const GIT_BRANCH_DELETE: &str = "/api/v1/git/branch/delete";
/// Stash entries. Body: [`crate::api::GitRepoRequest`]. Response: [`dirigent_types::StashList`].
pub const GIT_STASH_LIST: &str = "/api/v1/git/stash/list";
/// Stash the working tree. Body: [`crate::api::GitStashPushRequest`]. Response: [`dirigent_types::StashList`].
pub const GIT_STASH_PUSH: &str = "/api/v1/git/stash/push";
/// Apply a stash entry and keep it. Body: [`crate::api::GitStashRefRequest`]. Response: [`crate::api::GitOperationResponse`].
pub const GIT_STASH_APPLY: &str = "/api/v1/git/stash/apply";
/// Apply a stash entry and drop it. Body: [`crate::api::GitStashRefRequest`]. Response: [`crate::api::GitOperationResponse`].
pub const GIT_STASH_POP: &str = "/api/v1/git/stash/pop";
/// Drop one stash entry. Body: [`crate::api::GitStashDropRequest`]. Response: [`crate::api::GitStashDropResponse`].
pub const GIT_STASH_DROP: &str = "/api/v1/git/stash/drop";
/// Drop every stash entry. Body: [`crate::api::GitConfirmRequest`]. Response: [`crate::api::GitStashDropResponse`].
pub const GIT_STASH_CLEAR: &str = "/api/v1/git/stash/clear";
/// Linked worktrees. Body: [`crate::api::GitRepoRequest`]. Response: [`dirigent_types::WorktreeList`].
pub const GIT_WORKTREES: &str = "/api/v1/git/worktrees";
/// Add a linked worktree. Body: [`crate::api::GitWorktreeAddRequest`]. Response: [`dirigent_types::WorktreeInfo`].
pub const GIT_WORKTREE_ADD: &str = "/api/v1/git/worktree/add";
/// Register a worktree as a project and return it. Body: [`crate::api::GitWorktreeRef`]. Response: [`dirigent_types::ProjectInfo`].
pub const GIT_WORKTREE_OPEN: &str = "/api/v1/git/worktree/open";
/// Remove a linked worktree. Body: [`crate::api::GitWorktreeRemoveRequest`]. Response: [`crate::api::GitWorktreeRemoveResponse`].
pub const GIT_WORKTREE_REMOVE: &str = "/api/v1/git/worktree/remove";
/// Merge a revision into `HEAD`. Body: [`crate::api::GitMergeRequest`]. Response: [`crate::api::GitOperationResponse`].
pub const GIT_MERGE: &str = "/api/v1/git/merge";
/// Rebase `HEAD` onto a revision. Body: [`crate::api::GitRebaseRequest`]. Response: [`crate::api::GitOperationResponse`].
pub const GIT_REBASE: &str = "/api/v1/git/rebase";
/// Abort the merge or rebase in progress. Body: [`crate::api::GitOperationRef`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_ABORT: &str = "/api/v1/git/abort";
/// Continue the merge or rebase in progress. Body: [`crate::api::GitOperationRef`]. Response: [`crate::api::GitOperationResponse`].
pub const GIT_CONTINUE: &str = "/api/v1/git/continue";
/// Conflicted paths. Body: [`crate::api::GitRepoRequest`]. Response: [`dirigent_types::ConflictList`].
pub const GIT_CONFLICTS: &str = "/api/v1/git/conflicts";
/// Merge model of one conflicted file. Body: [`crate::api::GitConflictRef`]. Response: [`dirigent_types::ConflictModel`].
pub const GIT_CONFLICT_MODEL: &str = "/api/v1/git/conflict/model";
/// Write the resolved text of a conflicted file. Body: [`crate::api::GitConflictResolveRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_CONFLICT_RESOLVE: &str = "/api/v1/git/conflict/resolve";
/// Resolve a conflicted file by taking one whole side. Body: [`crate::api::GitConflictSideRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_CONFLICT_SIDE: &str = "/api/v1/git/conflict/side";
/// Whether git is installed and its version. Body: empty object. Response: [`crate::api::GitInfoResponse`].
pub const GIT_INFO: &str = "/api/v1/git/info";
/// Append paths to `.gitignore`. Body: [`crate::api::GitPathsRequest`]. Response: [`crate::api::GitStatusResponse`].
pub const GIT_IGNORE_FILE: &str = "/api/v1/git/ignore";
/// Trust this repository's config for this server run. Body: [`crate::api::GitRepoRequest`]. Response: [`crate::api::Ack`].
pub const GIT_TRUST: &str = "/api/v1/git/trust";
