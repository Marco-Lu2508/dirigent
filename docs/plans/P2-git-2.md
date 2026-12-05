# P2 git plan, part 2: crates, modules, routes

Part of [P2-git.md](P2-git.md) (findings and decisions D1-D15). Types and bodies: [P2-git-3.md](P2-git-3.md). UI, security,
performance: [P2-git-4.md](P2-git-4.md).

## 3. Crates and modules

Layering (CI layering check gains two rows, GIT0 edits `docs/ARCHITECTURE.md` section 2):

| Crate | Responsibility | May depend on |
|---|---|---|
| `dirigent-diff` (new) | pure text algorithms, builds for wasm32: text diff, unified-patch parser, hunk patch builder, word spans, row layout, three-way merge, merge composer | `dirigent-types`, `similar` |
| `dirigent-git` (new) | the git runner and every operation of ENG-02, change watcher, commit-message prompt assembly, fixture repositories (feature `testkit`) | `dirigent-types`, `dirigent-diff`, `tokio`, `thiserror`, `notify`, `sha2`, `tempfile` (testkit) |
| `dirigent-server` | `git/` module: addressing, routes, events, hook, commit-message run | adds `dirigent-git` |
| `dirigent-ui` | `git/` module: Changes panel, `diff_view`, `merge/` editor | adds `dirigent-diff` |

New dependencies: **none new to the workspace** except path crates. `similar` (3.2.1), `notify` (9.0.0), `sha2`, `tokio`,
`thiserror`, `tempfile`, `serde` are already in `[workspace.dependencies]` [V, root `Cargo.toml`]. `similar` for
`dirigent-diff` is used with its default features plus `inline` is **not** enabled (spans come from `diff_words`, 1 finding 5).

### 3.1 `dirigent-diff` (`crates/dirigent-diff/src/`)

Types it returns live in `dirigent-types` (`diff.rs`, `merge.rs`, part 3). Files (each < 300 lines):

| File | Public API (exact) |
|---|---|
| `lib.rs` | module declarations and re-exports; `#![forbid(unsafe_code)]` is inherited from workspace lints |
| `lines.rs` | `pub fn split_lines(text: &str) -> Vec<&str>` (= `split_inclusive('\n')`, terminators kept; empty text gives `[]`), `pub fn join_lines<S: AsRef<str>>(lines: &[S]) -> String` |
| `build.rs` | `pub struct DiffOptions { pub context: u32, pub ignore_whitespace: bool }` (`Default`: 3, false); `pub fn diff_texts(old: &str, new: &str, old_path: &str, new_path: &str, opts: &DiffOptions) -> FileDiff`; `#[cfg(not(target_arch = "wasm32"))] pub fn diff_texts_with_timeout(.., timeout: std::time::Duration) -> FileDiff` (sets `TextDiff::configure().timeout(..)`; never compiled for the browser) |
| `patch.rs` | `pub struct PatchLimits { pub max_files: usize, pub max_lines: usize }`; `pub struct ParsedPatch { pub files: Vec<FileDiff>, pub truncated: bool }`; `pub fn parse_patch(patch: &str, limits: &PatchLimits) -> Result<ParsedPatch, PatchError>`; `pub fn hunk_patch(file: &FileDiff, hunk_ids: &[u32]) -> Result<String, PatchError>` (a patch `git apply --recount` accepts: file header lines, then only the chosen hunks, their `@@` counts recomputed); `#[derive(Debug, thiserror::Error)] pub enum PatchError { Malformed { line: usize }, UnknownHunk(u32), NotText, Lossy }` |
| `words.rs` | `pub fn word_spans(old: &str, new: &str) -> (Vec<Span>, Vec<Span>)`; returns `([], [])` when either line is longer than `WORD_DIFF_MAX_BYTES = 2000` or identical |
| `layout.rs` | `pub fn inline_rows(file: &FileDiff) -> Vec<InlineRow>`; `pub fn split_rows(file: &FileDiff) -> Vec<SplitRow>`; `pub fn paired(hunk: &Hunk) -> Vec<(Option<u32>, Option<u32>)>` (removed run i pairs with added run i; leftovers pair with `None`); `pub fn window_rows(file: &FileDiff, mode: DiffViewMode, first: usize, count: usize, word_diff: bool) -> Vec<RowView>` (structure of the rows in view with word spans; the same function feeds the Leptos view and the benchmark); `pub fn row_count(file: &FileDiff, mode: DiffViewMode) -> usize`; `pub enum RowView { HunkHeader { text: String }, Inline { kind: LineKind, old_no: Option<u32>, new_no: Option<u32>, text: String, spans: Vec<Span> }, Split { left: Option<Cell>, right: Option<Cell> } }`; `pub struct Cell { pub kind: LineKind, pub no: u32, pub text: String, pub spans: Vec<Span> }`; `InlineRow`/`SplitRow` are private index rows (`{ hunk: u32, line: u32 }` and `{ hunk: u32, left: Option<u32>, right: Option<u32> }`) |
| `merge3.rs` | `pub struct MergeOptions { pub max_lines: usize }` (default 200,000 per side); `pub fn merge3(base: &str, ours: &str, theirs: &str, opts: &MergeOptions) -> Result<MergeModel, MergeError>`; `pub enum MergeError { TooLarge, Binary }` |
| `compose.rs` | `pub fn default_choices(model: &MergeModel) -> Vec<ChunkChoice>`; `pub fn compose(model: &MergeModel, choices: &[ChunkChoice]) -> Composed`; `pub fn conflict_markers(model: &MergeModel, labels: (&str, &str, &str)) -> String` (git-style `<<<<<<<` text, for "Reset to markers" and tests) |
| `hash.rs` | none: tokens are made by `dirigent-git` |

`merge3` algorithm (decided here so builders do not invent one): split the three texts with `split_lines`; compute
`TextDiff::from_slices(Algorithm::Myers)` ops base-to-ours and base-to-theirs (`similar::capture_diff_slices`); turn each
into change ranges `(base_start, base_end, new_lines)` where a pure insertion has `base_start == base_end`; sweep both lists
in base order merging ranges that **overlap or touch** (`a.end >= b.start` and `b.end >= a.start`; the probe of 1.3 shows git
conflicts on adjacent edits and same-position inserts); a cluster with one side only is `OursOnly`/`TheirsOnly`; a cluster
where both sides produce identical lines is `Both`; the rest is `Conflict`. Stable runs between clusters become `Stable`.
Differential test: 300 generated triples compared with `git merge-file -p --diff3` (task GIT4).

### 3.2 `dirigent-git` (`crates/dirigent-git/src/`)

```rust
pub struct GitConfig {
    pub program: PathBuf,              // "git"
    pub run_hooks: bool,               // true
    pub trust_foreign_owner: bool,     // false
    pub read_timeout: Duration,        // 30 s
    pub write_timeout: Duration,       // 120 s
    pub long_timeout: Duration,        // 300 s: merge, rebase, stash, worktree add
    pub max_output: usize,             // 16 MiB stdout per call
    pub home: PathBuf,                 // <data_dir>/git-home, holds the generated .gitconfig (security 5)
    pub max_concurrent: usize,         // 4 git processes at once
}
pub struct GitRunner { /* cfg + semaphore of max_concurrent */ }   // one per server
impl GitRunner { pub fn new(cfg: GitConfig) -> Arc<GitRunner>; pub fn config(&self) -> &GitConfig;
                 pub fn set_policy(&self, run_hooks: bool, trust_foreign_owner: bool); }   // applied to calls started afterwards; the server calls it on every settings change
pub struct Repo { /* root: PathBuf (canonical), runner: Arc<GitRunner> */ }
```

| File | Contents |
|---|---|
| `lib.rs`, `error.rs` | re-exports; `GitError` (below) |
| `runner.rs` | `GitRunner` (above); `pub(crate) struct RunSpec { pub timeout: Duration, pub stdin: Option<Vec<u8>>, pub max_stdout: usize, pub read_only: bool, pub env: Vec<(OsString, OsString)> }`; `pub(crate) struct RawOutput { pub stdout: Vec<u8>, pub stderr: String, pub code: Option<i32>, pub truncated: bool }`; `pub(crate) async fn run(&self, cwd: &Path, args: &[OsString], spec: RunSpec) -> Result<RawOutput, GitError>`; applies D13 (env, flags, process group, timeouts, output cap, redaction of `://user:secret@`) |
| `paths.rs` | `pub fn check_rel_path(p: &str) -> Result<&str, GitError>` (non-empty, no NUL, no `..` component, not absolute, no `\`, <= 4096 bytes), `pub fn check_ref_name(n: &str) -> Result<&str, GitError>` (no leading `-`, passes `git check-ref-format refs/heads/<n>` via `Repo::valid_branch_name`), `pub fn check_rev(r: &str) -> Result<&str, GitError>` (<= 256 bytes, no whitespace/control, no leading `-`) |
| `repo.rs` | `Repo::open(runner: &Arc<GitRunner>, root: &Path) -> Result<Repo, GitError>` (`rev-parse --show-toplevel` must equal canonical root), `Repo::risky_config(&self) -> Result<Vec<String>, GitError>` (names of config keys that can run programs, security 4), `Repo::init(runner: &Arc<GitRunner>, root: &Path, initial_branch: Option<&str>) -> Result<Repo, GitError>`, `pub async fn git_version(runner: &GitRunner) -> Result<GitVersion, GitError>` (`pub struct GitVersion { pub major: u32, pub minor: u32, pub patch: u32, pub text: String }`), `Repo::root() -> &Path`, `Repo::head() -> Result<HeadInfo, GitError>` |
| `status.rs` | `Repo::status(&self, untracked: UntrackedMode) -> Result<RepoStatus, GitError>`; `pub fn parse_status_v2(bytes: &[u8]) -> Result<RepoStatus, GitError>` |
| `diff.rs` | (also the files of a commit or stash: `DiffScope::Commit`/`Stash`) `Repo::diff_files(&self, scope: &DiffScope, opts: &DiffQuery) -> Result<DiffFiles, GitError>`; `Repo::diff_file(&self, scope: &DiffScope, path: &str, opts: &DiffQuery) -> Result<FileDiff, GitError>`; `Repo::blob(&self, rev: &BlobRev, path: &str, max: usize) -> Result<BlobContent, GitError>` |
| `stage.rs` | `stage(&self, paths: &[String]) -> Result<(), GitError>`, `unstage(&self, paths: &[String]) -> Result<(), GitError>`, `stage_hunks(&self, file: &FileDiff, hunks: &[u32], reverse: bool) -> Result<(), GitError>` (`reverse` = unstage; patch on stdin to `git apply --cached --recount [-R]`), `discard_hunks(&self, file: &FileDiff, hunks: &[u32]) -> Result<(), GitError>` (`git apply -R --recount` on the work tree), `discard_preview(&self, paths: &[String], include_untracked: bool) -> Result<DiscardPreview, GitError>`, `discard(&self, paths: &[String], include_untracked: bool) -> Result<(), GitError>`; `pub struct DiscardPreview { pub files: Vec<String>, pub untracked: Vec<String> }`. The caller (server) fetches the fresh `FileDiff` and compares tokens (D9); `stage.rs` does not call `diff.rs` |
| `commit.rs` | `commit(&self, req: &CommitSpec) -> Result<CommitResult, GitError>`, `log(&self, q: &LogQuery) -> Result<LogPage, GitError>` (the files of a commit are `diff_files(&DiffScope::Commit { rev })`), `reset_preview(&self, rev: &str, mode: ResetMode) -> Result<ResetPreview, GitError>`, `reset(&self, rev: &str, mode: ResetMode) -> Result<(), GitError>`; `pub struct CommitSpec { pub message: String, pub paths: Vec<String>, pub amend: bool, pub allow_empty: bool, pub signoff: bool, pub author: Option<GitAuthor> }`; `pub struct CommitResult { pub oid: String, pub committed_files: u32 }`; `pub struct LogQuery { pub rev: Option<String>, pub path: Option<String>, pub author: Option<String>, pub offset: u32, pub limit: u32 }`; `pub struct ResetPreview { pub lost_files: Vec<String>, pub lost_commits: Vec<CommitInfo> }` |
| `branch.rs` | `branches(&self) -> Result<BranchList, GitError>`, `create_branch(&self, name, start: Option<&str>, checkout: bool)`, `checkout(&self, name: &str) -> Result<CheckoutOutcome, GitError>`, `delete_branch_preview(&self, name: &str) -> Result<Vec<CommitInfo>, GitError>` (commits not reachable from any other branch), `delete_branch(&self, name: &str, force: bool) -> Result<(), GitError>` |
| `stash.rs` | `stash_list`, `stash_push(&self, message: Option<&str>, include_untracked: bool, keep_index: bool)`, `stash_apply(&self, index)`, `stash_pop(&self, index)`, `stash_drop(&self, index: u32)`, `stash_clear(&self)` (the server previews with `stash_list`); the diff of a stash is `DiffScope::Stash { index }` |
| `worktree.rs` | `worktrees(&self) -> Result<Vec<WorktreeInfo>, GitError>`, `worktree_add(&self, spec: &WorktreeAddSpec) -> Result<WorktreeInfo, GitError>`, `worktree_dirty_files(&self, path: &Path) -> Result<Vec<String>, GitError>`, `worktree_remove(&self, path: &Path, force: bool) -> Result<(), GitError>`, `default_worktree_dir(data_dir: &Path, project: &str, slug: &str) -> PathBuf` |
| `operation.rs` | `merge(&self, spec: &MergeSpec) -> Result<OperationResult, GitError>`, `rebase(&self, onto: &str) -> Result<OperationResult, GitError>`, `abort(&self, op: OperationKind)`, `continue_op(&self, op: OperationKind) -> Result<OperationResult, GitError>`, `operation_state(&self) -> Result<Option<OperationKind>, GitError>` (reads `MERGE_HEAD`, `rebase-merge/`, `rebase-apply/`, `CHERRY_PICK_HEAD` in the git dir from `rev-parse --git-dir`) |
| `conflict.rs` | `conflicts(&self) -> Result<Vec<ConflictFile>, GitError>`, `conflict_model(&self, path) -> Result<ConflictModel, GitError>`, `resolve(&self, path, text: &str, token: &str) -> Result<(), GitError>`, `resolve_side(&self, path, side: ConflictSide) -> Result<(), GitError>` |
| `message.rs` | pure: `pub fn build_message_prompt(input: &MessageInput<'_>) -> MessagePrompt`, `pub const PATCH_BUDGET_CHARS: usize = 48_000`, `pub fn clean_message(raw: &str) -> String`; the git read is `Repo::message_input(&self, paths: Option<&[String]>) -> Result<MessageInputOwned, GitError>` |
| `watch.rs` | `pub struct GitWatcher`; `GitWatcher::start(root: &Path, on_change: impl Fn(GitChange) + Send + 'static) -> Result<GitWatcher, GitError>` (debounce 300 ms, watches the git dir non-recursively plus `refs/`), `Drop` stops it |
| `testkit/` (feature `testkit`) | `FixtureRepo::new() -> FixtureRepo` (tempdir, `git init -b main`, identity, fixed dates via `GIT_AUTHOR_DATE`/`GIT_COMMITTER_DATE`), `write`, `commit_all`, `branch`, `checkout`, `conflicted_merge() -> FixtureRepo` (the fixture merge of ENG-04), `git(&self, args) -> String` (oracle) |

`GitError` (`error.rs`): `NotInstalled`, `TooOld { found: String, needed: &'static str }`, `NotARepo`, `Dubious`,
`InvalidInput(String)`, `Conflict(String)`, `Unsupported(String)`, `Failed { command: String, code: Option<i32>, stderr: String }`,
`Timeout { command: String }`, `TooLarge`, `Io(std::io::Error)`. Server mapping (`git/error.rs`): `NotInstalled`, `TooOld`,
`Unsupported` -> `ErrorCode::Unsupported`; `Dubious` -> `Forbidden`; `InvalidInput`, `NotARepo`, `Failed` -> `BadRequest`;
`Conflict` -> `Conflict`; `TooLarge` -> `BadRequest`; `Timeout`, `Io` -> `Internal` (log the cause, message fixed).

## 4. Routes (`crates/dirigent-protocol/src/routes/git.rs`)

All `POST`, JSON body, CSRF header, namespace `git/*`. Every body carries `repo: RepoRef` except where noted. Responses are
named in part 3. `GIT_*` constants, listed in `routes.rs` `ALL` (GIT0 adds the 42 lines and raises the count assertion by 42).

| Constant | Path | Body | Response | Codeg command |
|---|---|---|---|---|
| `GIT_STATUS` | `git/status` | `GitStatusRequest` | `GitStatusResponse` | `git_status`, `get_git_head`, `git_has_merge_head` |
| `GIT_INIT` | `git/init` | `GitInitRequest` | `GitStatusResponse` | `git_init` |
| `GIT_DIFF_FILES` | `git/diff/files` | `GitDiffFilesRequest` | `DiffFiles` | `git_diff`, `git_diff_with_branch`, `git_stash_show` |
| `GIT_DIFF_FILE` | `git/diff/file` | `GitDiffFileRequest` | `FileDiff` | `git_diff`, `git_show_diff` |
| `GIT_BLOB` | `git/blob` | `GitBlobRequest` | `BlobContent` | `git_show_file`, `git_show_file_base64` |
| `GIT_STAGE` | `git/stage` | `GitPathsRequest` | `GitStatusResponse` | `git_add_files` |
| `GIT_UNSTAGE` | `git/unstage` | `GitPathsRequest` | `GitStatusResponse` | (reset) |
| `GIT_STAGE_HUNKS` | `git/stage-hunks` | `GitHunksRequest` | `GitStatusResponse` | GooeyPi staging |
| `GIT_UNSTAGE_HUNKS` | `git/unstage-hunks` | `GitHunksRequest` | `GitStatusResponse` | " |
| `GIT_DISCARD` | `git/discard` | `GitDiscardRequest` | `GitDiscardResponse` | `git_rollback_file` |
| `GIT_DISCARD_HUNKS` | `git/discard-hunks` | `GitHunksRequest` | `GitStatusResponse` | " |
| `GIT_COMMIT` | `git/commit` | `GitCommitRequest` | `GitCommitResponse` | `git_commit` |
| `GIT_COMMIT_MESSAGE` | `git/commit-message` | `GitCommitMessageRequest` | `GitCommitMessageResponse` | `git_generate_commit_message` |
| `GIT_COMMIT_MESSAGE_CANCEL` | `git/commit-message/cancel` | `GitCommitMessageCancel` | `Ack` | `..._cancel` |
| `GIT_LOG` | `git/log` | `GitLogRequest` | `LogPage` | `git_log`, `git_search_authors`, `git_commit_branches` |
| `GIT_COMMIT_FILES` | `git/commit-files` | `GitRevRequest` | `DiffFiles` | `git_commit_files` |
| `GIT_RESET` | `git/reset` | `GitResetRequest` | `GitResetResponse` | `git_reset` |
| `GIT_BRANCHES` | `git/branches` | `GitRepoRequest` | `BranchList` | `git_list_all_branches`, `git_list_branches` |
| `GIT_BRANCH_CREATE` | `git/branch/create` | `GitBranchCreateRequest` | `GitStatusResponse` | `git_new_branch` |
| `GIT_CHECKOUT` | `git/checkout` | `GitCheckoutRequest` | `GitCheckoutResponse` | `git_checkout` |
| `GIT_BRANCH_DELETE` | `git/branch/delete` | `GitBranchDeleteRequest` | `GitBranchDeleteResponse` | `git_delete_branch` |
| `GIT_STASH_LIST` | `git/stash/list` | `GitRepoRequest` | `StashList` | `git_stash_list` |
| `GIT_STASH_PUSH` | `git/stash/push` | `GitStashPushRequest` | `StashList` | `git_stash_push` |
| `GIT_STASH_APPLY` | `git/stash/apply` | `GitStashRefRequest` | `GitOperationResponse` | `git_stash_apply` |
| `GIT_STASH_POP` | `git/stash/pop` | `GitStashRefRequest` | `GitOperationResponse` | `git_stash_pop` |
| `GIT_STASH_DROP` | `git/stash/drop` | `GitStashDropRequest` | `GitStashDropResponse` | `git_stash_drop` |
| `GIT_STASH_CLEAR` | `git/stash/clear` | `GitConfirmRequest` | `GitStashDropResponse` | `git_stash_clear` |
| `GIT_WORKTREES` | `git/worktrees` | `GitRepoRequest` | `WorktreeList` | `git_list_all_branches`, `parse_worktrees` |
| `GIT_WORKTREE_ADD` | `git/worktree/add` | `GitWorktreeAddRequest` | `WorktreeInfo` | `git_worktree_add` |
| `GIT_WORKTREE_OPEN` | `git/worktree/open` | `GitWorktreeRef` | `dirigent_types::ProjectInfo` | `open_worktree_folder` |
| `GIT_WORKTREE_REMOVE` | `git/worktree/remove` | `GitWorktreeRemoveRequest` | `GitWorktreeRemoveResponse` | `git_remove_worktree` |
| `GIT_MERGE` | `git/merge` | `GitMergeRequest` | `GitOperationResponse` | `git_merge` |
| `GIT_REBASE` | `git/rebase` | `GitRebaseRequest` | `GitOperationResponse` | `git_rebase` |
| `GIT_ABORT` | `git/abort` | `GitOperationRef` | `GitStatusResponse` | `git_abort_operation` |
| `GIT_CONTINUE` | `git/continue` | `GitOperationRef` | `GitOperationResponse` | `git_continue_operation` |
| `GIT_CONFLICTS` | `git/conflicts` | `GitRepoRequest` | `ConflictList` | `git_list_conflicts` |
| `GIT_CONFLICT_MODEL` | `git/conflict/model` | `GitConflictRef` | `ConflictModel` | `git_conflict_file_versions` |
| `GIT_CONFLICT_RESOLVE` | `git/conflict/resolve` | `GitConflictResolveRequest` | `GitStatusResponse` | `git_resolve_conflict` |
| `GIT_CONFLICT_SIDE` | `git/conflict/side` | `GitConflictSideRequest` | `GitStatusResponse` | (new) |
| `GIT_INFO` | `git/info` | empty object | `GitInfoResponse` | `detect_git`, `test_git_path` |
| `GIT_IGNORE_FILE` | `git/ignore` | `GitPathsRequest` | `GitStatusResponse` | (new, appends to `.gitignore`) |
| `GIT_TRUST` | `git/trust` | `GitRepoRequest` | `Ack` | (new, security rule 4: trust this repository's config for this server run) |

That is 42 constants; `GIT_IGNORE_FILE` appends the literal paths (escaped) to the repository's `.gitignore` through a temp file and
rename, creating it when missing. The count GIT0 adds to `ALL` is **42** (95 becomes 137 if GIT0 lands first; the other P2 plans add theirs, so the assertion is
rewritten by whichever contract lands last).
