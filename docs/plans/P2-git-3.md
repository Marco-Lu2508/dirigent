# P2 git plan, part 3: shared contracts (task P2-GIT0)

Part of [P2-git.md](P2-git.md). Everything here lands in ONE task, [P2-GIT0](P2-git-tasks-1.md), before any other GIT task.
Rules: [P1-contracts.md](P1-contracts.md) section 1 (additive, `#[serde(default)]` on new fields, snake_case, adjacently
tagged event enums, `dirigent-types` stays serde-only and builds for wasm32). Every struct below derives
`Debug, Clone, PartialEq, Eq, Serialize, Deserialize` (floats excluded, none here) and has doc comments on every field.
Every list is capped on the server (caps named in the doc comment); every free string a client sends is length-checked
by the server (limits in [P2-git-4.md](P2-git-4.md) section 7).

## 5. `dirigent-types` additions

### 5.1 `diff.rs` (new module, re-exported at the crate root)

```rust
#[serde(rename_all = "snake_case")] pub enum LineKind { Context, Added, Removed }
pub struct DiffLine { pub kind: LineKind, pub old_no: Option<u32>, pub new_no: Option<u32>, pub text: String,
                      #[serde(default, skip_serializing_if = "is_false")] pub no_newline: bool }
pub struct Hunk { pub id: u32, pub old_start: u32, pub old_lines: u32, pub new_start: u32, pub new_lines: u32,
                  pub heading: String, pub lines: Vec<DiffLine> }
#[serde(rename_all = "snake_case")] pub enum FileStatus { Added, Modified, Deleted, Renamed, Copied, TypeChanged }
pub struct FileDiff { pub path: String, pub old_path: Option<String>, pub status: FileStatus, pub binary: bool,
                      pub submodule: bool, pub old_mode: Option<String>, pub new_mode: Option<String>,
                      pub similarity: Option<u8>, pub additions: u32, pub deletions: u32, pub hunks: Vec<Hunk>,
                      pub truncated: bool, pub token: String }
pub struct DiffFileEntry { pub path: String, pub old_path: Option<String>, pub status: FileStatus,
                           pub binary: bool, pub additions: u32, pub deletions: u32 }
pub struct DiffFiles { pub files: Vec<DiffFileEntry>, pub truncated: bool, pub total_additions: u32, pub total_deletions: u32 }
pub struct Span { pub start: u32, pub end: u32 }          // byte offsets into one line's `text`, char boundaries
```

`DiffLine.text` has no `\n`; a trailing `\r` is kept by the parser (the view hides it) so a CRLF file round-trips through
`hunk_patch`. `old_no`/`new_no` are 1-based. `FileDiff.token` is the lower-case hex
SHA-256 of the raw git output of that file (the server computes it; the engine treats it as opaque). `truncated` is true when
the 50,000-line or 8 MiB cap cut the file. Word spans are not on the wire (D4).

### 5.2 `merge.rs` (new)

```rust
#[serde(rename_all = "snake_case")] pub enum ChunkKind { Stable, OursOnly, TheirsOnly, Both, Conflict }
pub struct MergeChunk { pub kind: ChunkKind, pub base: Vec<String>, pub ours: Vec<String>, pub theirs: Vec<String> }
pub struct MergeModel { pub chunks: Vec<MergeChunk> }
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChunkChoice { Auto, Ours, Theirs, OursThenTheirs, TheirsThenOurs, Base, Custom { text: String } }
pub struct ResultSpan { pub chunk: u32, pub start_line: u32, pub end_line: u32 }     // end exclusive, 0-based lines of the result
pub struct Composed { pub text: String, pub unresolved: Vec<u32>, pub spans: Vec<ResultSpan> }
#[serde(rename_all = "snake_case")] pub enum ConflictKind { BothModified, BothAdded, DeletedByUs, DeletedByThem,
                                                            AddedByUs, AddedByThem, BothDeleted }
pub struct ConflictFile { pub path: String, pub kind: ConflictKind }
pub struct ConflictList { pub operation: Option<OperationKind>, pub files: Vec<ConflictFile> }
pub struct ConflictModel { pub path: String, pub kind: ConflictKind, pub token: String, pub ours_label: String,
                           pub theirs_label: String, pub base_label: String, pub crlf: bool,
                           pub final_newline: bool, pub whole_file_only: Option<WholeFileReason>,
                           pub model: Option<MergeModel> }
#[serde(rename_all = "snake_case")] pub enum WholeFileReason { Binary, NotUtf8, TooLarge, DeleteConflict }
#[serde(rename_all = "snake_case")] pub enum ConflictSide { Ours, Theirs, Delete }
```

Storage rule that keeps a 200,000-line file small: a `Stable` chunk keeps its lines only in `base` (`ours` and `theirs` are
empty); a `Both` chunk keeps the shared new lines in `ours` and `base` the old ones (`theirs` empty). `OursOnly`,
`TheirsOnly`, `Conflict` keep all three. Lines keep their terminators, so `join` of any consistent choice reproduces the
bytes. `Auto` means: `Stable` as is, `Both`/`OursOnly`/`TheirsOnly` the changed side, `Conflict` unresolved (the result
shows the git markers for it and `Composed.unresolved` names it). `ConflictModel.model` is `None` exactly when
`whole_file_only` is `Some`. `base_label` is `"base"` or a short oid.

### 5.3 `git.rs` (new)

```rust
pub struct HeadInfo { pub branch: Option<String>, pub oid: Option<String>, pub detached: bool, pub unborn: bool,
                      pub upstream: Option<String>, pub ahead: Option<u32>, pub behind: Option<u32> }
pub struct StatusEntry { pub path: String, pub orig_path: Option<String>, pub index: Option<FileStatus>,
                         pub worktree: Option<FileStatus>, pub conflict: Option<ConflictKind>, pub untracked: bool }
#[serde(rename_all = "snake_case")] pub enum OperationKind { Merge, Rebase }
pub struct RepoStatus { pub root: String, pub head: HeadInfo, pub entries: Vec<StatusEntry>,
                        pub operation: Option<OperationKind>, pub truncated: bool, pub revision: u64 }  // cap 20,000 entries
pub struct BranchInfo { pub name: String, pub oid: String, pub upstream: Option<String>, pub current: bool,
                        pub worktree: Option<String> }
pub struct BranchList { pub current: Option<String>, pub local: Vec<BranchInfo>, pub remote: Vec<BranchInfo> }
pub struct CommitInfo { pub oid: String, pub parents: Vec<String>, pub author_name: String, pub author_email: String,
                        pub time_s: i64, pub subject: String, pub refs: Vec<String> }
pub struct LogPage { pub commits: Vec<CommitInfo>, pub has_more: bool }
pub struct StashEntry { pub index: u32, pub oid: String, pub message: String, pub branch: String, pub time_s: i64 }
pub struct StashList { pub entries: Vec<StashEntry> }                      // cap 200
pub struct WorktreeInfo { pub path: String, pub branch: Option<String>, pub oid: Option<String>, pub detached: bool,
                          pub main: bool, pub locked: bool, pub prunable: bool, pub project_id: Option<ProjectId> }
pub struct WorktreeList { pub worktrees: Vec<WorktreeInfo> }              // cap 100
pub struct BlobContent { pub path: String, pub size: u64, pub binary: bool, pub truncated: bool,
                         pub text: Option<String>, pub image_base64: Option<String>, pub mime: Option<String> }
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiffScope { WorkTree, Staged, Head, Commit { rev: String }, Range { from: String, to: String },
                     Stash { index: u32 } }
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlobRev { WorkTree, Index, Head, Rev { rev: String }, Stage { stage: u8 } }
pub struct GitAuthor { pub name: String, pub email: String }
pub struct GitSettings { pub view: DiffViewMode, pub context_lines: u32, pub word_diff: bool, pub ignore_whitespace: bool,
                         pub run_hooks: bool, pub trust_foreign_owner: bool, pub author: Option<GitAuthor>,
                         pub commit_message_agent: Option<AgentId>, pub commit_message_instructions: String }
#[serde(rename_all = "snake_case")] pub enum DiffViewMode { Split, Inline }
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum GitEvent { Changed { root: String, head: bool, index: bool, refs: bool, operation: bool, revision: u64 } }
```

`BlobContent`: text is returned only when the blob is valid UTF-8, has no NUL in its first 8 KiB and is at most 2 MiB; an image
(PNG, JPEG, GIF, WebP, decided by magic bytes, not by name) up to 8 MiB is returned as base64; anything else has
`binary: true`, `size` and nothing else. `Stage { stage }` allows 1, 2, 3 only. `GitSettings` defaults: `view: Split`,
`context_lines: 3`, `word_diff: true`, `ignore_whitespace: false`, `run_hooks: true`, `trust_foreign_owner: false`,
`author: None`, `commit_message_agent: None`, `commit_message_instructions: ""`. `Settings.git: GitSettings` (new section,
`#[serde(default, deny_unknown_fields)]` like its siblings); `Settings::validate` gets: `context_lines` 0..=20,
`commit_message_instructions` at most 2,000 characters without control characters other than `\n`, author name 1..=100 and
email 3..=200 characters without control characters or `<>`. `GlobalEvent::Git(GitEvent)` is appended after `Agent` (rule 3).
The P0/P1 JSON golden files must stay byte-identical (settings without `git` still decode).

## 6. `dirigent-protocol` additions (`api/git.rs`, `routes/git.rs`)

Routes: part 2 section 4. Bodies (all `Serialize + Deserialize`, derive as above; field docs required):

```rust
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RepoRef { Project { project_id: ProjectId, worktree: Option<String> },
                   Session { session_id: SessionId, worktree: Option<String> } }
pub struct GitRepoRequest { pub repo: RepoRef }
pub struct GitInitRequest { pub repo: RepoRef, #[serde(default)] pub initial_branch: Option<String> }
pub struct GitStatusRequest { pub repo: RepoRef, #[serde(default)] pub all_untracked: bool }
pub struct GitStatusResponse { pub status: RepoStatus }
pub struct GitInfoResponse { pub installed: bool, pub version: Option<String>, pub too_old: bool, pub min_version: String }
pub struct GitDiffFilesRequest { pub repo: RepoRef, pub scope: DiffScope, #[serde(default)] pub ignore_whitespace: Option<bool> }
pub struct GitDiffFileRequest { pub repo: RepoRef, pub scope: DiffScope, pub path: String,
                                #[serde(default)] pub context: Option<u32>, #[serde(default)] pub ignore_whitespace: Option<bool> }
pub struct GitBlobRequest { pub repo: RepoRef, pub rev: BlobRev, pub path: String }
pub struct GitPathsRequest { pub repo: RepoRef, pub paths: Vec<String> }                  // 1..=500 paths
pub struct GitHunksRequest { pub repo: RepoRef, pub scope: DiffScope, pub path: String, pub token: String,
                             pub hunks: Vec<u32>, #[serde(default)] pub confirm: bool }  // discard needs confirm
pub struct GitDiscardRequest { pub repo: RepoRef, pub paths: Vec<String>, #[serde(default)] pub confirm: bool,
                               #[serde(default)] pub include_untracked: bool }
pub struct GitDiscardResponse { pub performed: bool, pub files: Vec<String>, pub untracked: Vec<String>, pub status: Option<RepoStatus> }
pub struct GitCommitRequest { pub repo: RepoRef, pub message: String, #[serde(default)] pub paths: Vec<String>,
                              #[serde(default)] pub amend: bool, #[serde(default)] pub allow_empty: bool,
                              #[serde(default)] pub signoff: bool }
pub struct GitCommitResponse { pub oid: String, pub committed_files: u32, pub status: RepoStatus }
pub struct GitCommitMessageRequest { pub repo: RepoRef, #[serde(default)] pub paths: Vec<String>,
                                     #[serde(default)] pub agent_id: Option<AgentId>, pub request_id: String }
pub struct GitCommitMessageResponse { pub message: String, pub truncated_files: Vec<String> }
pub struct GitCommitMessageCancel { pub request_id: String }
pub struct GitLogRequest { pub repo: RepoRef, #[serde(default)] pub rev: Option<String>, #[serde(default)] pub path: Option<String>,
                           #[serde(default)] pub author: Option<String>, #[serde(default)] pub offset: u32, pub limit: u32 } // limit 1..=200
pub struct GitRevRequest { pub repo: RepoRef, pub rev: String }
pub struct GitResetRequest { pub repo: RepoRef, pub rev: String, pub mode: ResetMode, #[serde(default)] pub confirm: bool }
#[serde(rename_all = "snake_case")] pub enum ResetMode { Soft, Mixed, Hard }
pub struct GitResetResponse { pub performed: bool, pub lost_files: Vec<String>, pub lost_commits: Vec<CommitInfo>, pub status: Option<RepoStatus> }
pub struct GitBranchCreateRequest { pub repo: RepoRef, pub name: String, #[serde(default)] pub start: Option<String>, #[serde(default)] pub checkout: bool }
pub struct GitCheckoutRequest { pub repo: RepoRef, pub target: String, #[serde(default)] pub stash_first: bool }
pub struct GitCheckoutResponse { pub status: RepoStatus, pub worktree_path: Option<String> }  // set when the branch is checked out elsewhere: no switch happened
pub struct GitBranchDeleteRequest { pub repo: RepoRef, pub name: String, #[serde(default)] pub force: bool, #[serde(default)] pub confirm: bool }
pub struct GitBranchDeleteResponse { pub performed: bool, pub unmerged_commits: Vec<CommitInfo> }
pub struct GitStashPushRequest { pub repo: RepoRef, #[serde(default)] pub message: Option<String>, #[serde(default)] pub include_untracked: bool, #[serde(default)] pub keep_index: bool }
pub struct GitStashRefRequest { pub repo: RepoRef, pub index: u32 }
pub struct GitStashDropRequest { pub repo: RepoRef, pub index: u32, #[serde(default)] pub confirm: bool }
pub struct GitConfirmRequest { pub repo: RepoRef, #[serde(default)] pub confirm: bool }
pub struct GitStashDropResponse { pub performed: bool, pub entries: Vec<StashEntry> }  // preview lists what would go
pub struct GitWorktreeAddRequest { pub repo: RepoRef, pub branch: String, #[serde(default)] pub new_branch: bool,
                                   #[serde(default)] pub start: Option<String>, #[serde(default)] pub path: Option<String> }
pub struct GitWorktreeRef { pub repo: RepoRef, pub path: String }
pub struct GitWorktreeRemoveRequest { pub repo: RepoRef, pub path: String, #[serde(default)] pub force: bool, #[serde(default)] pub confirm: bool }
pub struct GitWorktreeRemoveResponse { pub performed: bool, pub dirty_files: Vec<String>, pub removed_project: Option<ProjectId> }
pub struct GitMergeRequest { pub repo: RepoRef, pub rev: String, #[serde(default)] pub no_ff: bool, #[serde(default)] pub squash: bool }
pub struct GitRebaseRequest { pub repo: RepoRef, pub onto: String }
pub struct GitOperationRef { pub repo: RepoRef, pub operation: OperationKind }
pub struct GitOperationResponse { pub completed: bool, pub conflicts: Vec<ConflictFile>, pub message: String, pub status: RepoStatus }
pub struct GitConflictRef { pub repo: RepoRef, pub path: String }
pub struct GitConflictResolveRequest { pub repo: RepoRef, pub path: String, pub token: String, pub text: String }
pub struct GitConflictSideRequest { pub repo: RepoRef, pub path: String, pub side: ConflictSide }
```

Behavioural rules shared by the bodies (server enforces, `ErrorCode::BadRequest` otherwise): `paths` are relative, checked by
`check_rel_path`; at most 500 paths; `message` 1..=20,000 characters without NUL; `rev`/`target`/`start`/`onto` pass `check_rev`
(and, for a new branch name, `check_ref_name`); `limit` 1..=200; `offset` at most 1,000,000; `request_id` 8..=64 ASCII
alphanumerics or `-`; `text` of a resolve at most 20 MiB (the request body limit of the git routes is 24 MiB, set on the
sub-router, not globally). `GitConflictResolveRequest.token` must equal the current `ConflictModel.token` (hash of the three
stages), else `409 conflict` and the UI reloads the model. Hunk requests carry the `FileDiff.token` of the diff the user saw
(stale: `409`). `RepoRef` resolution and root checks: part 4 section 7 and D3.

### 6.1 Event wiring

`GlobalEvent::Git(GitEvent::Changed { root, head, index, refs, operation, revision })`: `revision` counts per `root` since the
server started; clients refetch `git/status` (and the open diff) when it grew. Sent at most once per 200 ms per root
(coalescing in `GitService::notify`). `ServerMessage` is unchanged. No event carries file names or diff text.
