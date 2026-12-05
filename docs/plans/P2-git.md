# Phase 2 plan: Git, diff viewer, three-pane merge editor (P2-git)

Features: ENG-02 (Git), ENG-03 (Diff viewer), ENG-04 (Three-pane merge editor); see [../FEATURES.md](../FEATURES.md) rows
and [../ROADMAP.md](../ROADMAP.md) (P2 exit: a full edit, diff, merge, commit and terminal workflow without leaving the
browser; diff budget met). Continuation: crates, modules and routes [P2-git-2.md](P2-git-2.md); shared types and request bodies (the contract
GIT0) [P2-git-3.md](P2-git-3.md); UI, security, performance, risks, open questions [P2-git-4.md](P2-git-4.md). Builder tasks: [P2-git-tasks-1.md](P2-git-tasks-1.md) (rules, GIT0 contract, diff and merge engine),
[P2-git-tasks-2.md](P2-git-tasks-2.md) to [P2-git-tasks-4.md](P2-git-tasks-4.md) (`dirigent-git`),
[P2-git-tasks-5.md](P2-git-tasks-5.md) (server), [P2-git-tasks-6.md](P2-git-tasks-6.md) and
[P2-git-tasks-7.md](P2-git-tasks-7.md) (UI), [P2-git-tasks-8.md](P2-git-tasks-8.md) (benchmarks, end-to-end, docs, task table with waves). Style and rigour follow
[P1-hermes.md](P1-hermes.md); shared-contract rules follow [P1-contracts.md](P1-contracts.md) section 1 (additive only).

Done when (FEATURES): ENG-02 every operation matches the `git` CLI's result on a fixture repository; ENG-03 a 10,000-line
diff renders within budget (< 100 ms); ENG-04 conflicts from a fixture merge resolve into a committable result.

Labels: **[V]** verified by reading the cited file or by running the command on this machine (git 2.47.3, probes in
`/opt/data/cache/scratch/p2git/`); **[U]** unverified, to be checked by the named task.

## 1. Findings that drive the design

### 1.1 Dirigent today

1. **No git code exists.** `grep` over `crates/` finds no git module; the only diff code is `crates/dirigent-ui/src/diff.rs`
   (67 lines, `diff_lines` over `similar::TextDiff::from_lines`, no hunks, no word spans), rendered by `items.rs:73-95` for
   `ToolContent::Diff` tool cards, one `<div>` per line with no windowing [V].
2. **The runtime image has no `git`.** `Dockerfile:48-49` installs only `ca-certificates` into `debian:trixie-slim`. Any plan
   that shells out to git must add the package; a plan that does not shell out cannot do stash, rebase or worktrees (1.3) [V].
3. **Workspace dependencies:** `similar = "3.2.1"` (default features `std`, `text`; used by the UI), `tokio`, `tokio-util`,
   `rustix` with features `process, termios` only, `tempfile`, `lru`, `syntect`. Not present: `gix`, `git2`, `ropey`,
   `tree-sitter`, `imara-diff` (`Cargo.toml`, `Cargo.lock` has no `gix` package) [V].
4. **Architecture table already reserves the crate:** `dirigent-git` "Git operations on gix with git CLI fallback, diff and
   merge engine", may depend on `dirigent-types` (`ARCHITECTURE.md` section 2). The UI may depend only on `types` and
   `protocol`, so a diff or merge engine inside `dirigent-git` cannot be used by the UI (wasm) [V].
5. **`similar` pitfalls for a wasm UI.** `TextDiff::configure().timeout(..)` (`similar-3.2.1/src/text/mod.rs:400`) builds a
   deadline with `std::time::Instant`; `deadline_support.rs` uses it whenever feature `std` is on and `wasm32_web_time` is
   off, which is the workspace configuration, and `Instant::now()` panics on `wasm32-unknown-unknown`. The UI must therefore
   never pass a timeout; only the server may [V reading, U runtime]. `iter_inline_changes` needs feature `inline`
   (`text/mod.rs:1157`); `diff_words` (`:502`) and `grouped_ops` (`:1062`) do not [V].
6. **Project and session folders.** `projects/paths.rs:31 resolve_folder` canonicalises and enforces
   `general.project_roots`; `sessions.rs:356 resolve_location` takes a requested `cwd` inside a project folder but, **with no
   project, accepts any `cwd`** and applies no root check. So git routes must not trust a session's `cwd` as "inside the
   roots" [V].
7. **Routes and errors:** one constant per route in `crates/dirigent-protocol/src/routes/*.rs`, listed in
   `routes.rs` `ALL` with `assert_eq!(ALL.len(), 95)` (a merge hotspot for all P2 plans); `ErrorCode` has ten codes and
   `status_for` in `dirigent-server/src/error.rs`; `ApiError` is `{ code, message }` only, so structured results must be
   response bodies, not errors [V].
8. **Events:** `GlobalEvent` (`dirigent-types/src/global.rs`) is adjacently tagged, payloads "a few KiB, bulk state is
   announced with a refetch hint"; the UI reducer matches it in `state.rs:297 apply_global` [V].
9. **Hooks:** `SessionHook::after` sees every stored batch with `HookCtx.turn_end`; `hooks.rs:89 all_hooks()` is the
   registration point [V]. This is where a "files may have changed" signal after an agent turn belongs.
10. **Process handling to reuse:** `scripts/command.rs:10,33` strips `DIRIGENT_*` and calls `process_group(0)`;
    `scripts/runner.rs:13` kills a group with `rustix::process::kill_process_group` [V].
11. **Bench:** `dirigent-bench/src/budget.rs:23` holds `BUDGETS: [Budget; 6]` (no diff budget yet), `main.rs` runs the
    measurements and writes `bench/results/*.json` [V]. `ARCHITECTURE.md` section 7 gives "Render a 10,000-line diff < 100 ms".
12. **UI constraints:** panels switch through `state.rs` `enum Panel` and `app.rs:150-215`; long lists use
    `windowing.rs::compute(heights, scroll_top, viewport, overscan)`; browser storage is forbidden
    (`tests/no_browser_storage.rs`), so view preferences live in `Settings` [V]. No JavaScript: ARCHITECTURE section 5.

### 1.2 Codeg (behavioural reference, Apache-2.0; read-only)

| What | Where | Finding |
|---|---|---|
| Git is the CLI | `src-tauri/src/commands/folders.rs` | every operation spawns `git`; `git_status` L2494 uses `--no-optional-locks -c core.quotePath=false status --porcelain=v1 -unormal|-uall`; **no gix/git2** in `Cargo.toml` (grep) [V] |
| Literal pathspecs | `folders.rs:4087` | `:(literal)<path>` on every path argument [V] |
| Commit | `git_commit_core` L2846 | stage chosen files (skipping already staged deletions), commit **without** pathspec, unstage what it staged itself when the commit is refused [V] |
| Restore | `git_rollback_file` L3113 | `git restore --source=HEAD --staged --worktree -- <file>`, falls back to `reset`+`checkout --` on old git [V] |
| Conflicts | L3945-4065 | versions via `git show :1:`/`:2:`/`:3:` (missing stage = empty), merged = working file; resolve = write file + `git add`; continue = `git commit --no-edit` (merge) or `rebase --continue` with `GIT_EDITOR=true`; abort = `merge|rebase --abort` [V] |
| Worktrees | `git_worktree_add` L2161, `parse_worktrees` L3278, `git_remove_worktree_core` L3402 | refuses an existing branch or directory; removal also drops the registered folder and re-parents conversations [V] |
| Stash | L2303-2490 | push (message, keep-index), list, show, apply, pop, drop, clear [V] |
| Commit message | `commit_message/{mod,scope,prompt}.rs` | hidden throwaway agent session, no tools; the message describes a **scratch index copy** staged like the real commit; patch budget `PATCH_BUDGET = 48_000` chars, lockfiles listed but not quoted, files over 4,000 changed lines summarised [V] |
| Merge UI | `src/components/merge/*.tsx|ts` (792-line `three-pane-merge-editor.tsx`) | base/ours/theirs line diffs by a hand-written O(m·n) LCS (`merge-diff.ts`), hunk classes left-only, right-only, conflict, per-hunk apply or ignore, synchronised scrolling [V] |
| Diff UI | `src/components/diff/unified-diff-preview.tsx` (1,245 lines) | unified and split views; image diff view [V] |
| Not git-CLI | `git_repo.rs` | `is_git_repo` = `.git` exists (file or directory); linked worktree detected from the `gitdir:` pointer and `commondir` [V] |

Codeg commands (53, `docs/parity/codeg-commands.md` L18-20) and where each lands: status, diff, diff_with_branch, show_diff,
show_file(+base64), add_files, rollback_file, commit, log, commit_files, commit_branches, current_user, search_authors, reset,
checkout, new_branch, list_branches, list_all_branches, delete_branch, stash_*, worktree_add, remove_worktree, merge, rebase,
abort, continue, list_conflicts, conflict_file_versions, resolve_conflict, has_merge_head, init, is_tracked, generate_commit_message(+cancel)
are all **in scope** (section 4 of [P2-git-2.md](P2-git-2.md) has the route for each). **Not in P2** (network and credentials,
owned by the forge plan FORGE-01 in P4, see open question 1): `git_fetch`, `git_fetch_remote`, `git_pull`,
`git_start_pull_merge`, `git_push`, `git_push_info`, `git_update_branch`, `git_delete_remote_branch`, `git_list_remotes`,
`git_add_remote`, `git_remove_remote`, `git_set_remote_url`, `git_current_user` credential helpers. The parity audit classifies
them "partial with an issue" until then.

### 1.3 Probes on git 2.47.3 (all [V], scripts re-runnable from the scratch directory)

- `git status --porcelain=v2 --branch -z -unormal`: records `1 XY ...`, renames `2 R. ... R100 <new>\0<old>`, untracked
  `? path`, unmerged `u UU ...`; headers `# branch.oid`, `# branch.head`, `# branch.upstream`, `# branch.ab`. Paths with spaces
  need no quoting under `-z`.
- `git worktree list --porcelain -z` (fields NUL-separated, an empty field ends a record), `git stash list --format=%H%x1f%gd%x1f%gs%x1f%ct`,
  `git for-each-ref --format=%(refname)%00%(objectname)%00%(upstream:short)%00%(HEAD)` parse without ambiguity.
- A merge conflict leaves stages 1/2/3 in the index (`git ls-files -u -z`); a modify/delete conflict has **no stage 3**
  (`UD`), so "theirs" is absent, not empty. `MERGE_HEAD` exists; a stopped rebase leaves `.git/rebase-merge/`.
- `git merge-file -p` conflicts when two edits are **adjacent** (lines 2 and 3 of a 5-line base) or insert at the same
  position, and merges cleanly when one unchanged line separates them: the rule the engine must reproduce (task GIT4).
- Unborn branch: `git restore --staged` fails (`could not resolve HEAD`, exit 128); `git rm --cached -q -- <p>` works.
- `GIT_LITERAL_PATHSPECS=1 git add -- 'a*.txt'` staged the file literally named `a*.txt` (no glob expansion).
  `-c core.fsmonitor=false -c core.hooksPath=/nonexistent status` runs; `GIT_OPTIONAL_LOCKS=0` is accepted;
  `--end-of-options` works (git >= 2.24). `git clean -n -- <p>` lists what `-f` would delete. `git stash create` prints an oid.
  `git commit` without identity fails with `Author identity unknown`.
- A worktree created **inside** the repository makes `git status` list its directory as untracked (`?? .dirigent/`) until
  `.git/info/exclude` names it.
- `git diff HEAD --raw --numstat -z -M` prints all raw records first (`:100644 100644 <old> <new> R100\0<old>\0<new>\0`), then all numstat
  records (`1\t1\t<path>\0`; a rename is `0\t0\t\0<old>\0<new>\0`); binary files show `-\t-\t<path>`. `git diff --cached` works on an
  unborn branch (everything is `A`). `git show --format=` of a **merge commit** prints nothing (combined diff is empty), so
  commit scopes use `<rev>^1..<rev>` for merges and `4b825dc642cb6eb9a060e54bf8d69288fbee4904` (the empty tree) for root commits.
  `git stash show --include-untracked --raw --numstat -z -M stash@{0}` lists untracked files too; `-p` needs the same flag.
  `git ls-files --others --exclude-standard -z -- <p>` finds an untracked file, `ls-files --error-unmatch` reports tracked or not.
- `git diff` patch headers use `rename from/to`, `similarity index`, `Binary files /dev/null and b/x differ`,
  `\ No newline at end of file`; with `core.quotePath=false` only special characters are C-quoted.

### 1.4 gix (cost note, nothing adopted)

`gix 0.91.0` (MIT OR Apache-2.0, rust-version 1.95, fetched to the cargo cache) offers `status`, `merge` (`merge_trees`,
`src/repository/merge.rs:133`), `worktree-mutation` and `dirwalk` behind features; its `src/` has no stash module and no
rebase [V file listing; U exhaustive]. It is a large dependency tree (57 optional features in `Cargo.toml`) that lengthens
every clean build, and the operations ENG-02 needs most (stash, rebase, worktree add/remove, restore with pathspec
semantics, hooks, `commit`) would still shell out.

## 2. Decisions

Each decision names what was rejected. Where a decision changes a document outside `docs/plans/`, the contract task
[P2-GIT0](P2-git-tasks-1.md) (or the named task) makes that edit.

- **D1 The `git` CLI is the engine; no `gix`, no `git2`.** `dirigent-git` runs `git` through one hardened runner and parses
  machine formats (`status --porcelain=v2 -z`, `diff` unified output, `for-each-ref`, `worktree list --porcelain -z`,
  `stash list --format`). Reasons: the ENG-02 acceptance test compares with the CLI, so the CLI is the oracle; stash, rebase,
  worktree add/remove, hooks and `restore` pathspec semantics are not in `gix 0.91.0` (1.4); Codeg is CLI-only and the whole
  behavioural reference is written against it (1.2). Rejected: `gix` for reads (second code path to keep equal to the CLI,
  large build cost, no gain for a server that must have `git` anyway), `git2`/libgit2 (C library, `cc` build, same gaps).
  This **overrides the wording** "gix with git CLI fallback" in ARCHITECTURE sections 1 and 2; GIT0 edits both lines. The
  runtime image gains `git` (D13).
- **D2 A pure algorithm crate `dirigent-diff`** (new; depends on `dirigent-types` and `similar` only; builds for wasm32).
  Holds the text diff builder (`FileDiff` from two texts, hunks, word spans), the unified-patch parser, the three-way merge
  engine and the merge composer. The server uses it in `dirigent-git`; the browser uses it for the tool-card diff and the
  merge composer. Rejected: putting it in `dirigent-types` (serde-only rule, contract rule 8), in `dirigent-git` (the UI must
  not depend on server crates), duplicating in the UI (two engines drift). ARCHITECTURE section 2 gains the row; it is a
  layering addition (types <- diff <- git, types <- diff <- ui).
- **D3 Addressing: `RepoRef { project_id | session_id, worktree }`.** The server derives the directory (project folder, or the
  session's `cwd`), canonicalises it, applies `general.project_roots` (finding 6), and requires the folder itself to be a work
  tree root (`git rev-parse --show-toplevel` equals the canonical folder; Codeg's strict rule, `git_repo.rs`). A `worktree`
  path must equal a path in `git worktree list` of that repository. The client never sends a free path. Rejected: free `path`
  strings (every route becomes a traversal surface), walking up to a parent repository (operations would escape the project).
- **D4 Repository diffs are parsed from `git diff`; text diffs come from `similar`.** `git diff --no-color --no-ext-diff
  --no-textconv -M -U<n> [-w] <scope> -- :(literal)<path>` is parsed by `dirigent_diff::patch::parse` into the shared
  `FileDiff`. Rename detection, mode changes, binary and submodule markers then equal git's. Word spans are added after
  parsing, in the viewer, lazily for the rows in view (`dirigent_diff::words::spans`, byte ranges on char boundaries, skipped
  for lines over 2,000 bytes and runs over 200 lines), so they cost nothing on the wire and nothing for rows never shown.
  No timeout is ever passed to `similar` in the browser (finding 5).
  Rejected: recomputing repository diffs from blobs (loses git's rename logic, `-w`, `\ No newline` handling and costs two
  blob reads per file).
- **D5 Two-step diff API.** `git/diff/files` returns the file list with counts (`--raw --numstat -z`, cheap, capped at
  5,000 files); `git/diff/file` returns one `FileDiff`, capped at 8 MiB of git output and 50,000 lines (then
  `truncated` is set and the UI says so). The 10,000-line diff is one file. Rejected: one response with every file (unbounded
  payload) and streaming (no consumer needs it).
- **D6 Merge: server builds a `MergeModel`, the browser composes.** The server reads stages 1/2/3 with `git cat-file blob
  :<n>:<path>` (stage 3 absent for `UD`/`DU`, finding 1.3), runs `dirigent_diff::merge3` with a 2 s deadline and returns the
  model; every click in the editor re-runs only `dirigent_diff::compose` (pure, microseconds) in the browser. Lines keep
  their terminators (`split_inclusive('\n')`), so CRLF and a missing final newline survive. Conflict rule equals git's
  (overlapping or touching changes conflict; identical changes merge), tested against `git merge-file` on 300 generated
  cases (task GIT4). Rejected: Codeg's O(m*n) LCS in the client (`merge-diff.ts`, quadratic on large files), conflict-marker
  parsing as the source of truth (`conflict-parser.ts` loses the base and cannot represent modify/delete).
- **D7 Whole-file conflicts** (`UD`, `DU`, `AU`, `UA`, `DD`, binary, too large) get buttons, not panes: keep ours, keep
  theirs, delete (`git checkout --ours|--theirs -- <p>` then `git add`, or `git rm`). `AA` has an empty base and uses the panes.
- **D8 Destructive operations are two-step on the server.** `discard`, `reset --hard`, `branch -D`, `stash drop|clear`,
  `worktree remove`, `clean` take `confirm: bool`. With `false` they perform nothing and return a preview (the files or
  commits that would be lost); with `true` they act and write an audit line (`tracing` target `audit`, same as
  `lifecycle.rs:140`). Rejected: a UI-only confirm dialog (a script or agent could skip it).
- **D9 Hunk staging by `git apply --cached [-R] --recount`** with a patch the server builds from its own fresh parse; the
  request carries `FileDiff.token` (hash of the parsed diff) and hunk ids, and a changed file gives `Conflict`. Discarding a
  hunk uses `git apply -R` on the work tree. Rejected: line-level staging (not required; hunk level covers GooeyPi and Codeg
  workflows) and index manipulation with `update-index` (fragile).
- **D10 Worktrees live under `<data_dir>/worktrees/<project_id>/<slug>`** unless the request gives a path inside the project
  roots. Reasons: invisible to the project tree and to agents running in it (a worktree inside the repository shows as `??` and
  doubles every search, finding 1.3), on the data volume in the container. "Open as workspace" registers the worktree path as
  a normal project through the same store call as `projects/add`; whether a worktree is registered is computed by canonical
  path (`WorktreeInfo.project_id`), no new column. Removal asks `confirm`, runs `git worktree remove` (never `--force` unless
  `force: true` is sent with `confirm`), then removes the matching project like Codeg does.
- **D11 Change notification: `GlobalEvent::Git(GitEvent::Changed)`** (hint only, no payload beyond the repo root and four
  flags). Sources: every mutating git route, a session hook after each turn end (agents change files), a watcher on the
  repository's git directory (`HEAD`, `index`, `refs/`, `MERGE_HEAD`, `rebase-merge/`; `notify` is already a workspace
  dependency, created lazily, at most 8 watchers, dropped after 10 idle minutes), and `GitService::touch(root)` for the
  editor and terminal plans to call. Work-tree edits by tools outside Dirigent are caught by a refresh on window focus and a
  30 s timer while the panel is visible. Rejected: a recursive work-tree watcher (inotify limits and cost on large trees).
- **D12 Commit message generation** runs the chosen agent through its driver directly (no stored session): `AgentDirectory::
  prepare(id, scratch_dir, Some(false))`, `start_session`, one `Prompt` carrying the staged patch (budget 48,000 characters,
  lockfiles listed not quoted, files over 4,000 changed lines summarised, Codeg's numbers), every permission request answered
  cancelled, working directory an empty temp directory so there is nothing to read or change, 90 s timeout, cancellable. The
  patch is assembled from `git diff --cached` (or the chosen paths on a scratch index like Codeg's `ScratchIndex`).
  Rejected: a visible session (clutters the sidebar), asking the agent to read the repository (tools and risk).
- **D13 Runner hardening and minimum git.** Every call: environment cleared of `GIT_*` and `DIRIGENT_*`, then `LC_ALL=C`,
  `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=false`, `GIT_PAGER=cat`, `GIT_EDITOR=true`, `GIT_OPTIONAL_LOCKS=0` for reads; flags
  `-c core.fsmonitor=false -c core.pager=cat -c credential.helper= -c protocol.ext.allow=never -c diff.external=`,
  `--no-ext-diff --no-textconv`, `--end-of-options` before user-supplied revisions, user paths only after `--` with `GIT_LITERAL_PATHSPECS=1` in the
  environment (probe [V] in 1.3; this replaces Codeg's per-argument `:(literal)` prefix and cannot be forgotten by one caller).
  A repository's own config can name commands (`core.fsmonitor`, `diff.external`, filter drivers); these flags stop the status
  and diff calls from running them. Hooks run on `commit`, `merge`, `rebase` unless `git.run_hooks` is false (then
  `-c core.hooksPath=/dev/null`). Minimum git 2.36 (`worktree list -z`); older answers `Unsupported`. Process group per call,
  killed on timeout (reads 30 s, writes 120 s, merge/rebase/stash 300 s). Stdout is capped per call, stderr at 64 KiB.
  `Dockerfile` installs `git` (`--no-install-recommends`; size of the layer is [U], measure in GIT17). Probe [V]: with a
  foreign-owned work tree git stops with `detected dubious ownership`; `-c safe.directory=<root>` on the command line lifts it.
  Dirigent never passes it unless `git.trust_foreign_owner` is true (default false; the error text then names the setting).
  Ref names from the client are checked by `git check-ref-format refs/heads/<name>` **and** rejected when they start with `-`
  (probe [V]: `refs/heads/-x` passes the former).
- **D14 UI: one `Changes` panel, reusable parts.** `Panel::Git` (tab "Changes") hosts repository picker, change lists, commit
  box, branches, stash, worktrees, log; `DiffView` and `MergeEditor` are components that take data signals, so the layout plan
  (ENG-08) can dock them. The tool-card diff in `items.rs` switches to `DiffView` (compact) and `diff.rs` is deleted. No
  syntax colouring in the P2 diff (not in the done-when; `DiffLine` leaves room for a later `class` field). Image diffs show
  both blobs side by side from base64 data URLs (PNG, JPEG, GIF, WebP only; SVG is never previewed).
- **D15 Settings, not browser storage.** View mode (split or inline), context lines, word-level on/off, whitespace flag, hook
  policy, author fallback, commit-message agent and instructions are `Settings.git` (contract), changed through the existing
  settings patch.
