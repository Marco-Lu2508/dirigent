# P2 git plan, part 4: server, UI, security, performance, risks

Part of [P2-git.md](P2-git.md). Routes: [P2-git-2.md](P2-git-2.md) section 4; types and bodies: [P2-git-3.md](P2-git-3.md).

## 7. Server module (`crates/dirigent-server/src/git/`)

Registered with one `.merge(crate::git::router())` line in `app.rs`, one `AppState` field `git: Arc<GitService>`, one entry in
`hooks.rs::all_hooks()` and one `ServerConfig` field `git: dirigent_git::GitConfig` (append-only points, see
[P1-schedule.md](P1-schedule.md)). Files (each < 300 lines):

| File | Contents |
|---|---|
| `guard.rs` | (GIT18) `pub(crate) async fn require_trusted(state: &AppState, repo: &Repo) -> Result<(), HttpError>`; `trust` handler for `GIT_TRUST` (security 4) |
| `mod.rs` | (GIT18) `pub(crate) struct GitService { runner: Arc<GitRunner>, hub: Arc<EventHub>, watchers: Mutex<HashMap<PathBuf, WatcherSlot>>, revisions: Mutex<HashMap<PathBuf, u64>>, msg_runs: Mutex<HashMap<String, CancellationToken>>, locks: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>> }`; `GitService::new(runner, hub)`; `pub(crate) fn router() -> Router<AppState>`; `pub(crate) fn hook() -> Arc<dyn SessionHook>` |
| `resolve.rs` | `pub(crate) async fn resolve(state: &AppState, repo: &RepoRef) -> Result<Repo, HttpError>` (D3) |
| `error.rs` | `impl From<GitError> for HttpError` (mapping in part 2 section 3.2); audit helper `audit(op: &str, root: &Path, detail: &str)` writing `tracing::info!(target: "audit", ..)` with paths counted, never listed |
| `routes_read.rs` | (GIT19) handlers `status`, `info`, `diff_files`, `diff_file`, `blob`, `log`, `commit_files` |
| `routes_write.rs` | (GIT20) handlers `init`, `stage`, `unstage`, `stage_hunks`, `unstage_hunks`, `discard`, `discard_hunks`, `commit`, `reset`, `ignore` |
| `routes_branch.rs` | (GIT21) handlers `branches`, `branch_create`, `checkout`, `branch_delete`, `stash_list|push|apply|pop|drop|clear` |
| `routes_worktree.rs` | (GIT22) handlers `worktrees`, `worktree_add`, `worktree_open`, `worktree_remove` |
| `routes_ops.rs` | (GIT23) handlers `merge`, `rebase`, `abort`, `continue`, `conflicts`, `conflict_model`, `conflict_resolve`, `conflict_side` |
| `message.rs` | (GIT24) `commit_message` and `commit_message_cancel` handlers and the agent run of D12 |
| `notify.rs` | `GitService::notify(root, flags)` (coalescing 200 ms, revision counter, `hub.publish_global(GlobalEvent::Git(..))`), `GitService::ensure_watcher(root)`, idle sweep every 60 s (`tokio::time::interval`), `GitService::touch` |
| `hook.rs` | `SessionHook::after`: on `ctx.turn_end.is_some()` for a session whose `cwd` is inside a watched or registered project, `notify(root, all-flags)`; ignores everything else |

Resolution rules (`resolve.rs`), the one place that turns a client reference into a path:

1. `RepoRef::Project`: `store.get_project(id)` (404 when missing) -> `PathBuf::from(project.path)`; `RepoRef::Session`: `store.get_session(id)`
   -> `session.cwd`; when the session has a project, `cwd` must be inside the project folder (same rule as `sessions.rs:356`);
   when it has none, `cwd` must lie inside a `general.project_roots` entry **or** the server's `default_cwd` (finding 6: the existing
   code does not check; this resolver does, and answers `403 forbidden` otherwise).
2. `std::fs::canonicalize` in `spawn_blocking`; must be a directory.
3. `Repo::open` (top level equals the canonical folder). Not a repository: `GitError::NotARepo` -> 400 `not a git repository`
   (the UI offers `git/init`).
4. `worktree: Some(p)`: `p` must equal (after canonicalisation) the path of an entry in `Repo::worktrees()`; the operation then
   runs with that path as root. No other path is ever accepted.
5. One `tokio::sync::Mutex` per canonical root serialises **write** calls (the index lock makes parallel writes fail anyway);
   reads run unserialised with `GIT_OPTIONAL_LOCKS=0`.

Request limits (400 on violation): section 6 of part 3 plus: `diff_file` context 0..=100; `GitDiffFilesRequest` at most 5,000
files returned; `RepoStatus` at most 20,000 entries; string fields (`path`, `heading`, ref names) at most 4,096 bytes.

Hunk staging (`stage_hunks`): the handler re-runs `diff_file` for the same scope (`WorkTree` for stage and discard, `Staged` for
unstage), compares `FileDiff.token`, calls `hunk_patch(file, &ids)`, then `git apply --cached --recount [-R]` (or
`git apply -R --recount` on the work tree for discard) with the patch on **stdin**, never in a temp file.

Commit (`commit`): `paths` empty means "what is staged"; otherwise stage those paths first (skipping paths staged as deleted,
Codeg `git_commit_core`), then `git commit -F - [--amend] [--allow-empty] [--signoff] --cleanup=strip` with the message on stdin.
Identity: the repository's configuration wins; when `git var GIT_AUTHOR_IDENT` fails, `Settings.git.author` is passed as
`-c user.name=.. -c user.email=..`; when neither exists the answer is 400 with the sentence "Set your name and e-mail in
Settings > Git". A refused commit unstages what this call staged (Codeg behaviour, tested). `GitCommitResponse.committed_files` comes from
`git diff-tree --no-commit-id --name-only -r -z HEAD`.

Checkout: `git switch --end-of-options <target>`; if the branch is checked out in another worktree, git refuses; the service
catches that case first from `worktrees()` and returns `GitCheckoutResponse.worktree_path = Some(..)` without running git (the UI
offers "Open that worktree"). Dirty tree and conflicting changes: git's error is returned as 409 with its first line; `stash_first`
runs `stash push --include-untracked -m "dirigent: before switch to <target>"` then switches, and pops on failure of the switch.
A detached target (a remote branch `origin/x`) becomes `git switch --track`.

## 8. User interface (`crates/dirigent-ui/src/git/`)

State is a `GitState` inside `AppState` (new field `git: GitState`, reducer arm in `apply_global` for `GlobalEvent::Git`), pure
and unit-tested natively like `state.rs` (the P0-T6 pattern: pure logic compiles and tests natively, browser glue in separate
modules). Panels: `Panel::Git` is added to the enum and the `Nav` (label "Changes"; the tab shows a badge with the count of changed
files of the selected repository).

| File | Contents |
|---|---|
| `mod.rs` | (GIT25, declares every submodule below with a stub file) `pub fn GitPanel(ctx: Ctx) -> impl IntoView`: repository picker (projects plus the open session's folder), tabs Changes, Log, Branches, Stash, Worktrees |
| `state.rs` | (GIT25) `GitState { repo: Option<RepoRef>, status: Option<RepoStatus>, selected: Option<Selection>, diff: LoadState<FileDiff>, tab: GitTab, revision: u64, busy: bool }`; `apply_event(&mut self, GitEvent) -> Refetch`; `Selection { scope: DiffScope, path: String }` |
| `api.rs` | (GIT25) typed wrappers `status(ctx, repo)`, `stage(ctx, ..)` ... one per route, errors to `ctx.error`; a stale-token 409 triggers one automatic refetch |
| `changes.rs` | (GIT27) grouped lists (Conflicts, Staged, Changes, Untracked) with per-file stage/unstage/discard buttons, select-all, windowed through `windowing::compute` above 200 rows |
| `commit_box.rs` | (GIT27) message textarea, amend and sign-off checkboxes, "Generate" button (spinner, cancel), Commit button disabled without staged files or message; shows the hook output on refusal |
| `diff_view.rs` | (GIT26) `DiffView(file: Signal<FileDiff>, mode: Signal<DiffViewMode>, actions: Option<HunkActions>)`: split and inline layouts over `dirigent_diff::layout`, windowed rows (fixed row height 20 CSS px, so a 10,000-line diff mounts about 60 rows), hunk headers with stage/unstage/discard when `actions` is given, word spans computed for the visible rows only, a "diff truncated" banner, binary and image cases (`image_diff.rs`) |
| `image_diff.rs` | (GIT26) two `<img>` from `data:` URLs (old, new) from `git/blob`; size and dimensions text; never SVG |
| `log.rs` | (GIT28) commit list (windowed, 100 per page, "load more"), author filter, click shows the commit's `DiffFiles` and `DiffView`; `reset` entry with the confirm dialog |
| `branches.rs` | (GIT29) local and remote lists, create, checkout, delete (confirm shows unmerged commits), "Open worktree" |
| `stash.rs` | (GIT29) list, push dialog (message, untracked, keep index), apply, pop, drop (confirm), clear (confirm), click shows the stash diff |
| `worktrees.rs` | (GIT30) list with branch, path, dirty marker; add dialog; "Open as project" (`git/worktree/open`); remove with confirm |
| `confirm.rs` | (GIT25) `ConfirmDialog` used by every destructive action: shows the server's preview list (files or commits), focus trap, Escape cancels, the confirm button is the last tab stop; sends the request with `confirm: true` only on that click |
| `operation.rs` | (GIT30) banner while `status.operation` is set: "Merge in progress, N conflicts" with Continue, Abort (confirm) and the conflict list opening the merge editor |
| `merge/mod.rs` | (GIT32) `MergeEditor(path: String, repo: RepoRef)`: loads `git/conflict/model`; whole-file-only conflicts show the three buttons of D7 |
| `merge/state.rs` | (GIT31) `MergeState` (choices, undo/redo, manual-edit lock, `can_save`), exact API in [P2-git-tasks-7.md](P2-git-tasks-7.md) GIT31 |
| `merge/panes.rs` | (GIT32) three read-only columns (ours, base optional, theirs) and the editable result column (a `<textarea>` in P2; the full code editor of ENG-05 replaces it when that plan lands, behind the `ResultPane` component boundary), per-chunk gutter buttons "take ours/theirs/both/base", synchronised scrolling by chunk anchors, conflict counter, "Save and mark resolved" disabled while `composed.unresolved` is non-empty and no manual edit exists |
| `merge/scroll.rs` | (GIT31) pure: `anchors(model, line_h) -> Vec<Anchor>`, `sync_offset(from: Pane, to: Pane, scroll_top: f64, anchors: &[Anchor]) -> f64` |

Keyboard: every action is a button reachable with Tab; `j`/`k` move between files, `[` and `]` between hunks, `n`/`p` between
conflicts, `s`/`u` stage/unstage the selected file, all registered as DOM `keydown` handlers on the panel (not global), listed in
the panel's help text. Colour is never the only marker: added and removed lines carry `+`/`-` prefixes and `aria-label`s.
CSS: seven files using the design tokens of `theme.css`, one per owning task so no two tasks share a stylesheet:
`style/git_shell.css` (GIT25: panel, tabs, lists, buttons, banners, dialogs), `style/git_changes.css` (GIT27),
`style/diff.css` (GIT26), `style/git_log.css` (GIT28), `style/git_stash.css` (GIT29: branches and stash), `style/git_ops.css` (GIT30: worktrees, operation banner), `style/merge.css` (GIT32); GIT25 adds all seven
links to `index.html` with stub files, so later tasks edit neither `index.html` nor `git/mod.rs`. The tool card in `items.rs` renders `ToolContent::Diff` through `DiffView` with `dirigent_diff::diff_texts` and
`context: 3`, collapsed above 400 lines; `diff.rs` and its two tests move to `dirigent-diff` (`build.rs`).

The file editor of the editor plan (ENG-05) opens a file from the diff header ("Open file") through an event on `Ctx`
(`open_file: RwSignal<Option<String>>`, defined by the editor plan); until that exists the button is hidden, not disabled.

## 9. Security rules

1. **Addressing (D3).** Clients name a project or session, never a path. `resolve.rs` canonicalises, checks project roots,
   requires a work-tree root, and accepts a `worktree` only from `git worktree list`. Test: `RepoRef::Session` with a `cwd`
   outside every root answers 403; a project whose folder was replaced by a symlink to `/etc` is rejected because the
   canonical path leaves the roots.
2. **Paths inside a repository.** `check_rel_path` rejects empty, absolute, `..`, `\`, NUL and over-long paths. Git itself
   refuses to touch paths outside the work tree and through symlinks that leave it (`beyond a symbolic link`); the plan relies on
   that for `add`/`restore`/`apply` and never opens work-tree files itself, **except** two places that do and must not follow a
   final symlink: `GIT_IGNORE_FILE` (writes `<root>/.gitignore`; refuses when it is a symlink, via `symlink_metadata`) and
   `resolve` (writes a conflict result: the target must be a regular file or absent, checked with `symlink_metadata` after
   `check_rel_path`, written to a temp file in the same directory and `rename`d; a symlink at the target answers 400).
3. **Command injection.** No shell, ever: `tokio::process::Command` with an argument vector. User strings reach git only as
   (a) paths after `--` with `GIT_LITERAL_PATHSPECS=1`, (b) revisions after `--end-of-options`, checked by `check_rev`
   (<= 256 bytes, no control characters or whitespace, no leading `-`), (c) branch names passed through `check_ref_name`,
   (d) commit and stash messages on stdin or as the value of `-m` (never concatenated into another option). Test: names such as
   `--upload-pack=x`, `-fq`, `a;b`, `$(x)`, `a b`, a 5,000-byte name each answer 400 and leave the repository unchanged.
4. **Repository-controlled code execution.** A repository's `.git/config`, attributes and hooks are untrusted input. The runner
   passes `-c core.fsmonitor=false -c core.pager=cat -c diff.external= -c credential.helper= -c protocol.ext.allow=never`,
   `--no-ext-diff --no-textconv`, and `GIT_CONFIG_NOSYSTEM=1`; hooks run only for `commit`, `merge`, `rebase`, `stash`
   when `git.run_hooks` is true (default true because Codeg and the CLI behave so; the UI shows the first `Settings > Git` line
   explaining it, and the operator can switch it off). Filter drivers (`clean`/`smudge`) can run on `add`/`checkout`; git runs
   them only if the repository config names them: listed as accepted risk R2. Agents already run arbitrary code in the same
   folder, so this does not widen their reach, but the browser user clicking "Stage" must not be the way to run it unseen:
   when `git config --local --get-regexp '^(filter|core\.hookspath|core\.sshcommand|diff\..*\.(command|textconv))'` is
   non-empty, the **first write operation per root per server run**
   answers `409 conflict` with the message "This repository's config can run programs (filter, hook path...). Confirm to continue" and
   the UI shows a dialog and, on consent, calls `git/trust` (`GIT_TRUST`, which records the root as trusted until the server restarts and writes an audit line) and repeats the operation. This is task GIT18; test with a fixture repo whose config sets
   `filter.x.clean = "touch /tmp/marker"` and a `.gitattributes` using it: without trust no marker file appears.
5. **Environment.** The runner clears the environment and sets only `PATH`, `HOME` (a per-server directory
   `<data_dir>/git-home`, so a user's `~/.gitconfig` aliases and credential helpers do not apply and no real secret is read),
   `LANG/LC_ALL=C`, `TMPDIR`, and the D13 variables. `DIRIGENT_*` is never inherited (ARCHITECTURE section 6). `git-home/.gitconfig`
   is written by the server: `safe.directory` entries are **not** written (D13), `init.defaultBranch=main`, `advice.*=false`.
6. **Secrets.** No network operations in P2, so no tokens. Remote URLs shown in branch upstreams are passed through
   `redact_url` (`user:pass@` removed) before they enter an error, a log line or a response. Commit messages and diffs are
   never logged; audit lines carry the operation, the root's last two components, counts and the user's session id.
7. **Destructive operations** (D8): discard (also hunks and untracked), `reset --hard`, `branch -D`, `stash drop|clear`,
   `worktree remove`, `abort`, `checkout` with `stash_first` are server-confirmed and audited. `abort` shows what it throws away.
8. **Binary and image handling.** `git/blob` returns base64 only for PNG, JPEG, GIF and WebP by magic bytes, <= 8 MiB, with
   `mime` set by the server (never from the file name); the UI uses `<img src="data:...">` which the CSP allows
   (`img-src 'self' data:`, [V] `security.rs`). SVG, HTML and PDF are never previewed here. Text is rendered by Leptos text
   nodes (escaped), never `inner_html`.
9. **Resource limits.** Per call: output caps (D13), timeouts, one process group killed on timeout and on client disconnect
   (the handler future is dropped; `Runner` uses `kill_on_drop` plus a group kill). At most 4 concurrent git processes per
   server (`tokio::sync::Semaphore`), at most 8 watchers, merge input at most 200,000 lines per side with a 2 s deadline.
10. **No JavaScript, no npm.** The merge editor and diff viewer are Leptos components; scrolling sync uses `web_sys` scroll
    events only. The result pane is a `<textarea>`; no ADR needed.

## 10. Performance budgets and measurement

From ARCHITECTURE section 7: **render a 10,000-line diff < 100 ms**. Other budgets are touched only by not regressing them:
the WebAssembly payload (< 2 MiB compressed) grows by `dirigent-diff` and the git UI; GIT33 measures the delta, and the target
for the whole git UI is under 120 KiB compressed (`similar` is already linked). Server idle RSS (< 60 MB): watchers are lazy,
no git process idles; GIT33 re-runs the idle RSS metric with the git module present.

New metrics, added to `dirigent-bench` by task GIT33 (same report format, 10 % regression gate against `bench/baseline.json`):

| Metric key | Limit | What is timed (median of 7 after 2 warm-ups) |
|---|---|---|
| `diff_render_10k_ms` | **100** (exclusive, in `BUDGETS`) | the browser-side pipeline on a synthetic 10,000-line, 40-hunk file diff as the server sends it, with `dirigent-diff` compiled natively (the code the wasm runs): JSON decode of `FileDiff`, `row_count` for both modes, then `window_rows` for the first window of 80 rows and for a window in the middle, with word spans, summing `text.len()` of every cell so the work cannot be optimised away |
| `diff_10k_server_ms` | 150 (reported budget, in `BUDGETS`) | `git/diff/file` over HTTP on a fixture repo whose single changed file has 10,000 changed lines: git process, `parse_patch`, token hash, JSON |
| `git_status_5k_ms` | 100 | `git/status` on a fixture repo with 5,000 tracked files and 200 changes |
| `merge3_20k_ms` | 200 | `merge3` on three 20,000-line variants with 100 conflicts |
| `git_idle_rss_mb` | reported only | RSS after opening 8 watchers and running 100 status calls |

`BUDGETS` grows from 6 to 8 entries (`diff_render_10k_ms`, `diff_10k_server_ms`); the others are reported metrics (the report format
already allows non-budget keys, [V] `main.rs` inserts `server_cold_start_ms_p95` and others without a budget). Honest limits:
the bench cannot drive a browser (no Chromium on this host, no CDP client in the workspace), so the DOM part of "render" is
covered by the **row count rule** instead of a timer: the viewer mounts at most 120 rows regardless of diff size (fixed row
height, window of visible rows plus 10 overscan, reusing `windowing::compute`), tested natively (`dirigent-ui` test `window_is_bounded`); the manual gate `G-diff`
(open the fixture diff in a real browser, read `performance.now()` around the signal update, recorded in the PR) is listed in the
release checklist by GIT35. The target for the native pipeline is 30 ms so DOM work has 70 ms of headroom [U: the ratio is an
estimate until G-diff is run once].

Other measured behaviour with tests, not budgets: stage/unstage a file in a 5,000-file repo under 300 ms of server time;
merge editor keystroke-to-compose under 8 ms p95 (the keystroke budget of ARCHITECTURE section 7 applies to the composer; for the
merge result pane the same number is adopted) measured natively as `compose` time over a 20,000-line model with 100 chunks
(`merge_compose_us_p95`, reported).

## 11. Risks

| # | Risk | Mitigation |
|---|---|---|
| R1 | Git is not in the runtime image or too old | D13 adds it; `git/info` reports; UI shows a clear empty state; minimum 2.36 checked at start |
| R2 | A repository's config or attributes run programs on `add`/`checkout` (filters, hooks) | confirm-first-write rule (security 4), `run_hooks` switch, documented in `docs/user/git.md` |
| R3 | Parsing `git diff` text breaks on odd input (renames with spaces, quoted paths, `\ No newline`, mode-only changes, submodules, CRLF) | `core.quotePath=false`, `-z` for lists, a fuzz-style test feeding truncated and random patches, fixtures for each oddity; the parser never panics (returns `PatchError`) |
| R4 | `merge3` differs from git for edge cases | differential test against `git merge-file` over 300 generated triples plus hand-written edge cases; where it differs by design the test names it |
| R5 | Concurrency: an agent writes to the work tree while the user stages | per-root write mutex, `index.lock` contention answers 409 "another git process is running" with one automatic retry after 200 ms; hunk tokens detect changes |
| R6 | Large repositories make `status` slow | `-unormal`, entry cap 20,000, `GIT_OPTIONAL_LOCKS=0`, untracked cache left to git; measured by `git_status_5k_ms` |
| R7 | Wasm size growth | measured by GIT33, row text helper shares code with items.rs, no syntax highlighting in P2 |
| R8 | `similar` timeout panics in wasm | no timeout in browser code, `diff_texts_with_timeout` is `cfg(not(wasm32))`; a CI check compiles `dirigent-diff` for wasm32 |
| R9 | Worktree directories confuse path-based session grouping | D10 keeps them under the data dir; `WorktreeInfo.project_id` is computed by canonical path |
| R10 | Commit-message agent leaks the diff to a model provider | it is the user's chosen agent and the user presses "Generate"; the UI says which agent will receive the staged diff; never automatic |
| R11 | Windows paths | the server is Linux/macOS container software; `check_rel_path` rejects `\`; Windows is not a P2 target (stated in the user doc) |

## 12. Open questions for Marco

1. **Network git (fetch, pull, push, remotes, credentials):** FEATURES ENG-02 does not list them but Codeg has 13 such commands and
   FORGE-01 (P4) owns tokens. Proposed: out of P2, classified "partial with an issue" in the parity audit, `Unsupported` routes not
   added. Say if push/pull must be in P2 (adds a credential design: the secrets module of P1-CAT20 plus `GIT_ASKPASS`).
2. **`git` in the runtime image:** D1 requires adding the `git` package to the Docker image (about 40 to 60 MB [U]); the alternative
   is no ENG-02 in the default image. Confirm.
3. **Hooks default:** `git.run_hooks` defaults to true (CLI parity). Confirm, or default false and hooks become opt-in.
4. **Commit-message generation sends the staged diff to the configured agent's model provider** (D12). Confirm this is acceptable
   as an explicit user click, with the agent named in the UI.
5. **Merge result pane is a plain `<textarea>` until the editor plan lands.** Confirm that is acceptable for ENG-04's
   "conflicts resolve into a committable result", or make GIT32 wait for ENG-05's editor component (delays P2 by that plan's schedule).
