# P2 git tasks, part 5: server module (`dirigent-server/src/git/`)

Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md). Design: [P2-git-4.md](P2-git-4.md) section 7 (files, resolution rules), routes
[P2-git-2.md](P2-git-2.md) section 4, bodies [P2-git-3.md](P2-git-3.md) section 6. Library tasks needed: [tasks-2](P2-git-tasks-2.md),
[tasks-3](P2-git-tasks-3.md), [tasks-4](P2-git-tasks-4.md). Every acceptance test here runs against the real listener with the harness of
`crates/dirigent-server/tests/support/mod.rs` (`TestServer::start`, `Client::pair`, `post_json`, `post_status`) and a `FixtureRepo` registered as a project
through `projects/add`; a response is checked with the field values the CLI oracle gives (`FixtureRepo::git`), and every error test also checks the
repository is unchanged. Hook and route registration is append-only (one line each, see [P1-schedule.md](P1-schedule.md)).

## GIT18 Server skeleton: service, resolution, errors, events, hook, trust (Sonnet; L; wave 3; needs GIT0, GIT5, GIT6, GIT12, GIT13, GIT16)

Creates: `crates/dirigent-server/src/git/{mod,resolve,error,notify,hook,guard}.rs`, and stub route files
`crates/dirigent-server/src/git/{routes_read,routes_write,routes_branch,routes_worktree,routes_ops,message}.rs` each holding only
`pub(super) fn router() -> axum::Router<crate::app::AppState> { axum::Router::new() }` and a `//!` comment naming the task that fills it,
`crates/dirigent-server/tests/git_support/mod.rs` (helper: `GitTestServer::start() -> (TestServer, Client, FixtureRepo, ProjectId)` registering the fixture as a project;
`GitTestServer::post(&self, route, body)`; `GitTestServer::events(&self)` collecting `GlobalEvent::Git` frames from the WebSocket helper `support/ws.rs`),
`crates/dirigent-server/tests/p2_git_skeleton.rs`.
Modifies: `crates/dirigent-server/src/{lib,app,hooks,config}.rs` (one `mod git;`, one `.merge(crate::git::router())`, one `AppState` field `pub git: Arc<crate::git::GitService>`
built in `assemble`, one `crate::git::hook()` in `all_hooks()`, one `ServerConfig` field `pub git: dirigent_git::GitConfig` defaulting to `GitConfig::default()` with `home = <data_dir>/git-home`),
`crates/dirigent-server/src/settings.rs` (on a settings change call `state.git.runner().set_policy(run_hooks, trust_foreign_owner)`; one call in the existing apply path; read the file first and keep the edit to that call),
`crates/dirigent-server/Cargo.toml` (`dirigent-git` dependency; dev-dependency `dirigent-git = { workspace = true, features = ["testkit"] }`), `crates/dirigent-ui/src/state.rs` is **not** touched.
Behaviour: `GitService` as in part 4 section 7 (`new(runner, hub)`, `runner()`, `resolve`, `notify`, `ensure_watcher`, `touch`, per-root write lock `lock(root) -> OwnedMutexGuard<()>`, trusted-roots set). `resolve.rs`: exactly the five rules
of part 4 section 7 (project or session, root check, canonicalise, `Repo::open`, worktree membership); returns `pub(crate) struct Resolved { pub repo: Repo, pub root: PathBuf }`.
`error.rs`: the `GitError` to `HttpError` mapping of part 2 section 3.2 and `audit`. `notify.rs`: `notify(root, flags)` coalesces to at most one event per 200 ms per root (a `tokio::time::sleep` task flushing the OR of flags),
increments the per-root `revision`, publishes `GlobalEvent::Git(GitEvent::Changed { .. })`; `ensure_watcher` starts a `GitWatcher` for the root (max 8; the 9th evicts the least recently used), whose callback calls `notify`; a sweep task
(`tokio::time::interval(60 s)`) drops watchers idle for 10 minutes; `touch(root)` = `notify` with all flags. `hook.rs`: `after` with `turn_end.is_some()` looks up the session's `cwd`, and when it is inside a registered project or a watched root calls `touch`.
`guard.rs`: `require_trusted(state, repo)` returns `Ok` when the root is in the trusted set or `repo.risky_config()` is empty, else `HttpError(Conflict, "This repository's config can run programs (<keys>). Confirm to continue")` (keys sorted, at most 5 named);
`trust` handler for `GIT_TRUST` adds the root and audits; registered by `mod.rs`'s router (the only route this task serves, plus `GIT_INFO` returning `GitInfoResponse` from `git_version`). The router applies `DefaultBodyLimit::max(24 MiB)` to the git sub-router only and `.merge`s the six stub routers of the route files, so GIT19 to GIT24 never edit `mod.rs`. `fresh_status` (used by every write route) is defined in `mod.rs`: `Repo::status` plus `operation_state()` plus the per-root revision.
Acceptance tests:

1. `resolve`: project reference, session reference (mock agent session created with `cwd` = the fixture), `worktree` equal to a listed linked worktree: each yields the repository; a session whose `cwd` lies outside `project_roots` (settings set) and `default_cwd` gives 403; a project path that was replaced by a symlink to an outside directory gives 403 (canonical path leaves the roots); a non-repository folder gives 400 `not a git repository`; `worktree` of an unlisted path gives 400.
2. `GIT_INFO` returns `installed: true`, the version string and `too_old: false`; with `GitConfig.program` pointing to a missing file `installed: false`.
3. Events: `touch(root)` ten times in 50 ms yields exactly one `GlobalEvent::Git` within 600 ms with a growing `revision`; two roots count independently. A commit made with the CLI in the fixture (watcher started by `ensure_watcher`) yields an event within 3 s with `head` or `refs` set.
4. Hook: a prompt turn on a mock session in the fixture folder, ended, yields an event; a turn in an unrelated folder yields none.
5. Trust: a fixture whose config has `filter.x.clean = touch <marker>` and `.gitattributes` `* filter=x`: `require_trusted` gives 409 with the key `filter.x.clean` named; after `GIT_TRUST` it returns `Ok`; the trusted set is per root and not persisted (a second server start asks again).
6. Eviction: starting 9 watchers keeps 8; sweeping with a fake clock (`tokio::time::pause`) drops idle ones.
7. Settings change: patching `git.run_hooks` to false reaches the runner (shim program records its arguments: contains `core.hooksPath=/dev/null`).
8. The git routes require the session cookie and CSRF like every route (a request without them is 401 and 403); body over 24 MiB is rejected with 413.
9. `[M]` skip the root check for sessions: test 1 fails. `[M]` publish an event per `notify` call without coalescing: test 3 fails. `[M]` forget `require_trusted` result (treat as ok): test 5 fails.
Done when: tests pass; `cargo clippy -p dirigent-server -p dirigent-git --all-targets -- -D warnings`; `cargo test -p dirigent-server --test p2_git_skeleton` and the existing server tests still pass (`cargo test -p dirigent-server`).

## GIT19 Read routes: status, diff files, diff file, blob, log, commit files (Haiku; M; wave 4; needs GIT6, GIT7, GIT9, GIT18)

Modifies: `crates/dirigent-server/src/git/routes_read.rs`. Creates: `crates/dirigent-server/tests/p2_git_read.rs`.
Behaviour: handlers `status` (calls `fresh_status` of GIT18, ensures the watcher, answers `GitStatusResponse`), `diff_files`, `diff_file`
(`context` default from `Settings.git.context_lines`, `ignore_whitespace` default from settings), `blob`, `log` and `commit_files` (= `diff_files(DiffScope::Commit { rev })`), `info` stays in GIT18. Limits of part 3 section 6 are enforced here
(`paths`, `limit`, `offset`, rev lengths). All read-only: no write lock, no trust check (reads run `-c` hardened flags and cannot run filters; the diff for an untracked file uses `--no-index` which honours `--no-ext-diff`).
Registered by editing nothing outside this file: `router()` returns the routes `GIT_STATUS`, `GIT_DIFF_FILES`, `GIT_DIFF_FILE`, `GIT_BLOB`, `GIT_LOG`, `GIT_COMMIT_FILES`.
Acceptance tests (HTTP, fixture with 8 change types):

1. `git/status`: entries equal `git status --porcelain=v1` of the fixture as (path, X, Y); `head.branch` is `main`; `revision` grows after `touch`.
2. `git/diff/files` for `WorkTree`, `Staged`, `Head`, a commit and a stash: lists equal `git diff --numstat` of the same scope (stash scope includes the untracked file).
3. `git/diff/file`: the `FileDiff` of a modified file equals what `dirigent_diff::parse_patch` makes of `git diff` text; changing the file on disk changes the `token`.
4. `git/blob` of an image fixture returns `mime image/png` and base64 that decodes to the exact bytes; a symlinked path gives 400.
5. `git/log` pages (limit 3, offset 3) equal `git log` slices; `limit 0` and `limit 201` give 400.
6. Validation: `path` of `../x`, `/etc/passwd`, `a\b`; `rev` of `--output=/tmp/x`; a body with 501 paths: each gives 400, no file is created at `/tmp/x`.
7. A session reference works the same as a project reference; an unknown project is 404.
8. `[M]` skip `limit` validation: test 5 fails.
Done when: tests pass, server and git crate gates.

## GIT20 Write routes: init, stage, unstage, hunks, discard, commit, reset, ignore (Sonnet; L; wave 4; needs GIT8, GIT9, GIT7, GIT18)

Modifies: `crates/dirigent-server/src/git/routes_write.rs`. Creates: `crates/dirigent-server/tests/p2_git_write.rs`.
Behaviour: every handler resolves, takes the per-root write lock, calls `require_trusted` (except `init`), performs the operation through `Repo`, then `notify(root, ..)` and answers with the fresh `RepoStatus` (`GitStatusResponse`) built exactly like GIT19's `status`
(the shared builder `pub(super) async fn fresh_status(svc: &GitService, repo: &Repo, root: &Path) -> Result<RepoStatus, HttpError>` is defined in `mod.rs` by GIT18, its body calling `Repo::status`, `operation_state` and the revision counter; GIT19, GIT21, GIT22 and GIT23 use it too).
`stage_hunks`/`unstage_hunks`/`discard_hunks`: re-run `Repo::diff_file` for scope `WorkTree` (stage, discard) or `Staged` (unstage), compare `FileDiff.token` with the request (409 `conflict` when different), then call `stage_hunks`/`discard_hunks`; `discard_hunks` needs `confirm: true`; without it the handler answers 409 `conflict` with the message `confirmation required` and changes nothing (the UI has already shown the hunk).
`discard`: `confirm: false` returns `GitDiscardResponse { performed: false, files, untracked, status: None }` from `discard_preview`; `confirm: true` performs, audits (`audit("discard", root, "<n> files, <m> untracked")`) and returns `performed: true` with the status. `reset`: same preview rule with `reset_preview`; `Hard` needs `confirm`, `Soft`/`Mixed` run directly (their preview is returned inside the response `lost_commits` as information). `commit`: `GitCommitSpec` from the request with `Settings.git.author` as fallback identity; audits `commit` with the count; `init`: only for a folder that is not yet a repository (`Repo::init` with `initial_branch` checked by `check_ref_name`, default `main`), refuses when a `.git` exists (409). `ignore`: `Repo::ignore_paths`. Message limits as in part 3 section 6.
Acceptance tests:

1. `stage` then `status` shows the staged entries; `unstage` returns to the start; both return the status JSON in the response.
2. `discard` with `confirm:false` returns the file list and changes nothing (file bytes equal before and after, `git status` equal); with `confirm:true` restores the files; untracked files are removed only when `include_untracked`; the audit log line exists (capture `tracing` target `audit`, no file names in it).
3. Hunk routes: stale token (file modified between diff and request) gives 409 and the index is unchanged; fresh token stages exactly the hunk (`git diff --cached --numstat` equals the expectation).
4. `commit` creates the commit (`git log -1 --format=%s` equals the message), emits a `GlobalEvent::Git` event, returns `committed_files`; empty message 400; a refusing pre-commit hook returns 400 with the hook text and unstages what the call staged.
5. `reset` `Hard` without confirm returns the preview with `lost_commits` and nothing changes; with confirm HEAD moves.
6. `init` on a plain folder creates a repository with branch `main`; on an existing repository 409; `initial_branch: "-x"` 400.
7. With the filter fixture of GIT18 test 5, `stage` returns 409 until `git/trust`, then succeeds and the filter marker file appears (proving the trusted path runs the filter, the untrusted path did not).
8. Two concurrent `commit` calls on one repository both finish (second one 400 nothing to commit or 409 busy), neither corrupts the repository (`git fsck` exit 0).
9. `[M]` skip the token compare: test 3 fails. `[M]` perform discard when `confirm` is false: test 2 fails. `[M]` skip the write lock: test 8 may fail intermittently, so the mutation is run 5 times and must fail at least once.
Done when: tests pass, server gates.

## GIT21 Branch and stash routes (Haiku; M; wave 4; needs GIT10, GIT11, GIT14, GIT18)

Modifies: `crates/dirigent-server/src/git/routes_branch.rs`. Creates: `crates/dirigent-server/tests/p2_git_branch.rs`.
Behaviour: routes `GIT_BRANCHES`, `GIT_BRANCH_CREATE`, `GIT_CHECKOUT`, `GIT_BRANCH_DELETE`, `GIT_STASH_LIST|PUSH|APPLY|POP|DROP|CLEAR`. Writes take the root lock, call `require_trusted`, then `notify`.
`checkout`: `CheckoutOutcome::OtherWorktree(p)` becomes `GitCheckoutResponse { status, worktree_path: Some(p) }` with no switch; with `stash_first: true` the handler runs `stash_push(Some("dirigent: before switch to <target>"), true, false)`, switches, and on a failed switch pops the stash again
(a failed pop is reported in the error message). `branch_delete`: `confirm: false` returns `GitBranchDeleteResponse { performed: false, unmerged_commits }` (preview); `true` deletes (`force` as sent) and audits. `stash_drop`/`stash_clear`: `confirm: false`
returns `GitStashDropResponse { performed: false, entries }` listing what would go; `true` performs and audits. `stash_apply|pop` return `GitOperationResponse { completed, conflicts: Vec<ConflictFile>, message, status }`
(conflict kinds from `Repo::conflicts()`).
Acceptance tests:

1. `git/branches` equals `git branch -a` of the fixture (names, current, upstream, worktree path).
2. Create with checkout, checkout back, checkout of `origin/x` creates the tracking branch; checkout of a branch held by a worktree returns `worktree_path` and HEAD is unchanged.
3. `stash_first`: a dirty conflicting file, checkout with `stash_first: true` switches and leaves a stash entry named `dirigent: before switch to <target>`; when the switch fails for another reason (target does not exist) the stash is popped back and the work tree is as before.
4. Delete preview (`confirm:false`) lists unique commits and the branch survives; `confirm:true, force:true` deletes; current branch 400; audit line captured.
5. Stash: push (untracked included), list equals `git stash list`, apply, pop with conflict returns `completed:false` with `conflicts`, drop and clear with and without `confirm` (without: entries listed, nothing dropped).
6. Events: each write publishes a `GlobalEvent::Git`.
7. `[M]` perform `stash_clear` when `confirm` is false: test 5 fails. `[M]` skip the pop-back in `stash_first`: test 3 fails.
Done when: tests pass, server gates.

## GIT22 Worktree routes (Haiku; M; wave 4; needs GIT12, GIT18)

Modifies: `crates/dirigent-server/src/git/routes_worktree.rs`. Creates: `crates/dirigent-server/tests/p2_git_worktree.rs`.
Behaviour: `worktrees` lists `Repo::worktrees()` and fills `project_id` by comparing each canonical path with `store.list_projects()` paths (canonicalised once per call). `worktree_add`: path = request `path` (must pass the project-roots rule of `projects/paths.rs::resolve_folder` after
creating nothing: validated as an absolute path whose **parent** is inside a configured root or inside `<data_dir>/worktrees`) or `default_worktree_dir(data_dir, project_id, slug(branch))`; the handler creates the parent directories (`create_dir_all`, mode default) and calls `worktree_add`;
no registration. `worktree_open`: the path must be listed by `worktrees()` and not be the main tree; registers it exactly like `projects/add` does (`resolve_folder` with the configured roots — a worktree under `<data_dir>/worktrees` is allowed even when `project_roots` is set, the one exception, because the server created it — then `store.add_project`, `publish_upserted`) and returns the `ProjectInfo`; an already registered path returns the existing project (idempotent).
`worktree_remove`: `confirm: false` returns `GitWorktreeRemoveResponse { performed: false, dirty_files, removed_project: None }`; `true` removes (`force` as sent; a dirty tree without `force` is 409), and when a project is registered for the path, removes it as `projects/remove` does (stop scripts, clear links, `ProjectRemoved` event) and reports `removed_project`; audits.
Acceptance tests:

1. Add with a new branch under the data dir: directory exists, `git worktree list` shows it, response `WorktreeInfo` matches; a `path` outside the roots and outside `<data_dir>/worktrees` gives 400 and nothing is created; an existing branch with `new_branch` gives 409.
2. `worktree_open` registers a project whose `path` is the canonical worktree path; a second call returns the same project id; a session created on that project uses the worktree as `cwd` and `git/status` for it reports the worktree's branch; `worktrees` now shows `project_id` for that entry.
3. Remove with `confirm:false` on a dirty tree lists the dirty files and removes nothing; `confirm:true` without `force` is 409; with `force` the directory is gone, the project is removed (`ProjectRemoved` event received), `removed_project` is set.
4. The main tree cannot be opened or removed (400).
5. A worktree directory name with spaces and unicode works.
6. `[M]` skip the roots rule on `path`: test 1 fails. `[M]` remove the project on `confirm:false`: test 3 fails.
Done when: tests pass, server gates.

## GIT23 Operation and conflict routes (Sonnet; M; wave 4; needs GIT13, GIT14, GIT18)

Modifies: `crates/dirigent-server/src/git/routes_ops.rs`. Creates: `crates/dirigent-server/tests/p2_git_ops.rs`.
Behaviour: routes `GIT_MERGE`, `GIT_REBASE`, `GIT_ABORT`, `GIT_CONTINUE`, `GIT_CONFLICTS`, `GIT_CONFLICT_MODEL`, `GIT_CONFLICT_RESOLVE`, `GIT_CONFLICT_SIDE`. Writes take the root lock and call `require_trusted`; the merge editor's read of
`conflict_model` does not take the lock. `merge`/`rebase`/`continue` map `OperationResult` to `GitOperationResponse` with `conflicts` as `Vec<ConflictFile>`; `abort` returns the fresh status. `conflict_resolve` forwards `text` and `token`; a token mismatch is 409.
The merge body limit of GIT18 (24 MiB) applies. Audit lines for merge, rebase, abort, continue and each conflict resolution (path count only).
Acceptance tests (the ENG-04 done-when, over HTTP):

1. With `conflicted_merge()`: `git/conflicts` lists `f.txt` and `g.txt` with kinds and `operation: "merge"`; `git/status` shows `operation: merge` and the conflict entries.
2. `git/conflict/model` for `f.txt` returns a model whose `compose` with the choice "ours then theirs" for the conflict (computed by the test with `dirigent_diff::compose`) equals the expected text; the token changes after `git/conflict/side` on the same file is not applicable: test the token is stable across calls.
3. Full workflow: `conflict/resolve` for `f.txt` with the composed text, `conflict/side` `Delete` for `g.txt`, `git/continue` with `operation: merge` gives `completed: true`; the repository has the merge commit with two parents, `git status --porcelain` is empty, and the tree equals a twin repository resolved with the CLI using the same texts. **This is the ENG-04 acceptance test.**
4. `git/continue` with an unresolved path is 409 and nothing changes; `git/abort` restores the pre-merge state (compare with the twin) and the `GlobalEvent::Git` has `operation: true`.
5. Rebase: conflicting feature branch, `git/rebase` returns `completed:false`, resolve, `git/continue` completes.
6. Stale token (a stage was changed by the CLI between model and resolve) gives 409 and the file is unchanged. A `text` containing NUL gives 400. A symlink at the target path gives 400.
7. Validation: merge `rev` of `--abort`, `a b`, 300 bytes: 400, state unchanged.
8. `[M]` run `git merge` without taking the lock: concurrent merge test (two calls) fails at least once in 5 runs. `[M]` ignore the token: test 6 fails.
Done when: tests pass, server gates.

## GIT24 Commit-message generation (Sonnet; M; wave 4; needs GIT15, GIT18)

Modifies: `crates/dirigent-server/src/git/message.rs`, `crates/dirigent-server/src/sessions.rs` (one new method only, verified need: `SessionManager.directory` is private, `sessions.rs:97`:
`pub(crate) async fn prepare_agent(&self, id: &AgentId, cwd: &Path, sandbox: Option<bool>) -> Result<crate::catalog::PreparedAgent, crate::catalog::DirectoryError>` forwarding to `self.directory.prepare(id, cwd, sandbox).await`; no other line of the file changes).
Creates: `crates/dirigent-server/tests/p2_git_message.rs`.
Behaviour (D12): `git/commit-message`: resolve the agent (`agent_id` of the request, else `Settings.git.commit_message_agent`, else the agent of the most recently updated non-archived session in the same project, else 400 `no agent configured`); build the prompt from
`Repo::message_input(paths)` and `build_message_prompt` with `Settings.git.commit_message_instructions`; if there are no staged or chosen changes answer 400 `nothing to commit`. Start the agent through `state.sessions.prepare_agent(&agent, &scratch, Some(false))` (host, never a sandbox container: the scratch directory is empty and local) where `scratch` is a new empty
directory `<data_dir>/git-scratch/<request_id>` (removed afterwards, also on error and on cancel), `driver.start_session(StartSession::new(scratch))`, then `SessionCommand::PromptWith` (or `Prompt`) with the prompt text, collect `AgentMessageChunk` text until `TurnEnded`, answer every `PermissionRequest` item with `SessionCommand::AnswerPermission { option_id: None }`
(cancel), then `SessionCommand::Close`. Timeout 90 s (then `Close` and 504-style `AgentUnavailable`). `request_id` registers a `CancellationToken` in `GitService.msg_runs`; `git/commit-message/cancel` triggers it (the in-flight call answers 409 `cancelled`; unknown id: still `Ack`). No session row is created, no event is stored, nothing is logged of the diff or the answer.
The response is `GitCommitMessageResponse { message: clean_message(answer), truncated_files }`; an empty cleaned answer is 502-style `AgentUnavailable("the agent returned no message")`. Only one run per `request_id` at a time (409 otherwise); at most 2 runs at once server-wide (429 `RateLimited`).
Acceptance tests (mock driver of `tests/support/mock.rs` extended in the test file by a small `ScriptedDriver` implementing `AgentDriver` that replies with a scripted message and records the prompt):

1. Staged change in the fixture: the scripted agent receives a prompt containing the staged file name and diff text, the branch and recent subjects; the response message equals the scripted answer cleaned; no session appears in `sessions/list`; the scratch directory is gone afterwards; the scripted driver's `cwd` was the empty scratch directory, not the repository.
2. A permission request from the agent is answered cancelled (recorded) and the call still completes.
3. Cancel: a driver that never ends its turn; `git/commit-message/cancel` ends the call with 409 and the driver sees `Close`; a 91 s timeout is tested with paused time.
4. No staged changes: 400 `nothing to commit`, the driver is never started. No agent: 400.
5. Lockfile and 5,000-line changes: the prompt text length stays within the budget plus the fixed header (assert `<= 48_000 + 4_000`).
6. Third parallel run gets 429; same `request_id` twice gets 409.
7. The real index is untouched when `paths` are given (bytes of `.git/index` equal before and after).
8. `[M]` run the agent with the repository as `cwd`: test 1 fails. `[M]` skip the permission cancel: test 2 fails (the driver blocks and the call times out).
Done when: tests pass, server gates.
