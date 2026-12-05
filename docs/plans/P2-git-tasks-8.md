# P2 git tasks, part 8: benchmarks, end-to-end proof, user docs, task table, waves, file ownership

Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md). Design: [P2-git-4.md](P2-git-4.md) section 10 (budgets), [P2-git.md](P2-git.md).

## GIT33 Benchmarks and the diff budget (Haiku; M; wave 5; needs GIT3, GIT4, GIT19, GIT26)

Creates: `crates/dirigent-bench/src/{diff_render,git_server,merge_bench}.rs`, `crates/dirigent-bench/tests/p2_git_bench.rs`.
Modifies: `crates/dirigent-bench/src/{lib,main,budget,report}.rs`, `crates/dirigent-bench/Cargo.toml` (`dirigent-diff`, `dirigent-git` with `features = ["testkit"]`, `dirigent-ui` is **not** a dependency: the pure row code is in `dirigent-diff`). `just bench` already runs the binary, so no recipe changes.
Behaviour (all metric keys and limits from [P2-git-4.md](P2-git-4.md) section 10; deterministic generators with fixed seeds, same style as `history_search.rs`):

- `diff_render::run(smoke: bool) -> anyhow::Result<BTreeMap<String, f64>>`: generates a 10,000-line `FileDiff` (40 hunks, 250 changed lines each, a third of the changed lines are paired edits, so word spans are exercised), serialises it to JSON once, then 2 warm-ups and 7 timed runs of: `serde_json::from_str::<FileDiff>`, `row_count` for both modes, `window_rows(.., 0, 80, true)` and `window_rows(.., mid, 80, true)` for both modes, summing the cell text lengths; reports `diff_render_10k_ms` (median). `--smoke` uses 500 lines and 1 run.
- `git_server::run(smoke)`: builds a fixture repository (`FixtureRepo`) with one file changed in 10,000 lines, starts the in-process server (`harness::start`), registers the repository as a project, and times `git/diff/file` over HTTP (median of 7) as `diff_10k_server_ms`; a second fixture with 5,000 tracked files and 200 changes gives `git_status_5k_ms` (median of 7); also records `git_idle_rss_mb` by opening 8 watchers through 8 status calls on 8 fixtures and reading the server RSS with `cold_start::read_rss_mb`. The server needs `git`: when `git` is missing the function returns an error naming it (CI has git).
- `merge_bench::run(smoke)`: three 20,000-line variants with 100 conflicts: `merge3_20k_ms` (median of 7) and `merge_compose_us_p95` (1,000 `compose` calls after random `choose` steps, p95 in microseconds).
- `budget.rs`: `BUDGETS` becomes `[Budget; 8]` with `diff_render_10k_ms` (limit 100, "10,000-line diff render pipeline, median") and `diff_10k_server_ms` (limit 150, "server side of the same diff, median"); the existing tests are updated (a new budget in the all-pass fixture list). `main.rs`: calls the three runs after the history search (blocking parts in `spawn_blocking`) and extends `metrics`; the `Plan` struct gets a `git_runs: usize` field. `report.rs` is touched only if its rendering needs the new keys (read it first; the existing code renders any key).
Acceptance tests (`p2_git_bench.rs` plus unit tests):

1. `cargo run -p dirigent-bench -- --smoke` (or the equivalent library call in the test) returns all new keys, each finite and positive, in under 60 s.
2. `check_budgets` with all eight metrics under their limits passes; `diff_render_10k_ms = 100.0` fails (strict); a missing new metric fails (existing behaviour).
3. A full (non-smoke) run on this machine prints `diff_render_10k_ms` below 100 and the PR records the numbers (the builder runs `just bench` once and pastes the report; if the machine is loaded the PR says so, as `history_search.rs` documents).
4. Generated diff determinism: two runs of the generator produce byte-identical JSON.
5. `[M]` make `window_rows` build all rows (in the test, a wrapper that collects `0..row_count`): the 10,000-line timing exceeds its budget or the row-count assertion `rows.len() <= 80` fails.
6. Baseline: the builder runs `just bench --write-baseline` **only when Marco says so** (the baseline file belongs to the reviewer); otherwise the PR lists the numbers.
Done when: tests pass, `cargo clippy -p dirigent-bench --all-targets -- -D warnings`, `cargo test -p dirigent-bench`.

## GIT34 End-to-end proof and CLI parity matrix (Sonnet; L; wave 5; needs GIT19, GIT20, GIT21, GIT22, GIT23, GIT24)

Creates: `crates/dirigent-server/tests/{p2_git_e2e,p2_git_parity}.rs`.
Behaviour: tests only, over the real listener with `git_support` of GIT18. No product code changes; a failing test that exposes a product bug is reported, not patched here.
`p2_git_e2e.rs` is the ENG-02/03/04 workflow as one scripted session (the editor's file write is simulated by writing the file in the fixture directory, as the editor plan's save route is not part of this plan):

1. Register the fixture as a project; `git/status` clean. The test writes `src/a.rs` (new), edits `README.md`; status shows an untracked and a modified entry; a `GlobalEvent::Git` arrives within 3 s (watcher) after the write **only if** a git command ran; the test then calls `git/status` itself.
2. `git/diff/files` and `git/diff/file` for both files; `dirigent_diff::window_rows` over the returned `FileDiff` yields the expected first rows.
3. Stage `src/a.rs`, stage one hunk of `README.md`, commit with a message; `git log` (CLI) shows the commit with exactly those changes; the unstaged hunk remains.
4. `git/branch/create` `feature` with checkout, edit the same lines of `README.md` on both branches (commits through the API on `feature`, through the CLI on `main`), `git/checkout` `main`, `git/merge` `feature`: `completed:false`, two conflicts.
5. `git/conflict/model` for the file; the test composes with `dirigent_diff` (take theirs for chunk 0, custom text for chunk 1), `git/conflict/resolve`, `git/continue`: merge commit created, `git/status` clean, tree equals the CLI twin.
6. `git/worktree/add` + `git/worktree/open`: a project exists for the worktree; a session created on it has the worktree as `cwd`; `git/status` for the session reference reports the worktree branch; `git/worktree/remove` with `confirm` removes the directory and the project.
7. `git/stash/push` and `pop` around a checkout with `stash_first`.
8. Final `git fsck --strict` of the fixture exits 0 and `git status --porcelain` is empty.
9. `[M]` break the server's `fresh_status` to return a cached status: step 3 fails. `[M]` make `GIT_COMMIT` run with `paths` ignored: step 3 fails.
`p2_git_parity.rs` (ENG-02 done-when: "every operation matches the `git` CLI's result on a fixture repository"): a table test; for each row the test builds the same fixture twice (`FixtureRepo::twin`), performs the operation through the HTTP route on one and the CLI command on the other, and compares `git status --porcelain=v2 -z`, `git for-each-ref`, `git stash list`, `git worktree list --porcelain` and the content of every tracked and untracked file. Rows: stage (`git add`), unstage (`git restore --staged`), discard (`git restore --source=HEAD --staged --worktree`), commit (`git commit -m`), commit with paths, amend, stash push/apply/pop/drop, branch create/checkout/delete, reset soft/mixed/hard, worktree add/remove, merge (clean and conflicting, then abort), rebase (clean). Each row asserts equality and prints the row name on failure. 20 rows at least.
10. All rows pass; `ROWS.len() >= 20` is asserted so a deleted row fails.
11. `[M]` change the server's discard to use `git checkout` of the index instead of HEAD: the discard row fails.
Done when: tests pass, `cargo test -p dirigent-server --test p2_git_e2e --test p2_git_parity`.

## GIT35 User documentation and manual gates (Haiku; S; wave 5; needs GIT19, GIT20, GIT21, GIT22, GIT23, GIT24, GIT27, GIT28, GIT29, GIT30, GIT32)

Creates: `docs/user/git.md`, `docs/user/diff-and-merge.md`, `docs/plans/P2-git-gates.md`. Modifies: `docs/user/README.md` (two link lines).
Behaviour: `git.md` (Changes tab, staging and hunk staging, discard confirmation, commit box and message generation (names the agent and says the staged diff is sent to it), branches, stash, worktrees (where they are created, "open as project", the composer switcher), log, merge and rebase in progress banner, settings under `Settings > Git`, requirements (git 2.36 or newer in the image, `git/info` message), trust prompt for repositories whose config can run programs, limits (5,000 files, 50,000 lines, 8 MiB), no fetch/pull/push in this release with the reason). `diff-and-merge.md` (split and inline views, word highlights, whitespace toggle, truncated and binary files, image diffs, the three-pane editor: columns, take ours/theirs/both/base, accept all, undo, manual edits lock the choices, save and mark resolved, whole-file conflicts, keyboard shortcuts). Both written for users, no internal names, each claim true of the implemented UI (the builder checks labels against the component source).
`P2-git-gates.md` lists the manual gates with exact steps and the evidence the PR must contain: **G-diff** (open the 10,000-line fixture diff in a real browser, read `performance.now()` around the signal update that mounts the first window, 5 runs, p95 under 100 ms), **G-merge** (resolve the fixture merge of `FixtureRepo::conflicted_merge` in a real browser end to end, commit, `git log --graph` screenshot text), **G-git-image** (GIT17).
Acceptance tests (docs):

1. A link checker run: every relative link in the three files resolves (`python3` one-liner over `[..](..)` targets exists).
2. Every UI label quoted in the docs appears in `crates/dirigent-ui/src/git/**` (grep test written as a shell loop in the PR text).
3. `docs/user/README.md` lists both pages.
4. `[M]` quote a label that does not exist: check 2 fails.
Done when: the three checks pass; no code gates apply.

## Task table and waves

Generated from the task headings (a task starts as soon as everything in *Needs* is merged, not at a wave boundary). `none` = no dependency.

| Task | Title | Size | Model | Wave | Needs | Spec |
|---|---|---|---|---|---|---|
| GIT0 | Contract additions | L | Sonnet | 0 | none | [tasks-1](P2-git-tasks-1.md) |
| GIT0b | Crate shells for `dirigent-diff` and `dirigent-git` | S | Haiku | 0 | none | [tasks-1](P2-git-tasks-1.md) |
| GIT17 | Runtime image carries git | S | Haiku | 0 | none | [tasks-4](P2-git-tasks-4.md) |
| GIT1 | Text diff builder and line helpers | S | Haiku | 1 | GIT0, GIT0b | [tasks-1](P2-git-tasks-1.md) |
| GIT2 | Unified patch parser and hunk patch builder | M | Haiku | 1 | GIT0, GIT0b | [tasks-1](P2-git-tasks-1.md) |
| GIT3 | Word spans and row layout | M | Haiku | 1 | GIT0, GIT0b | [tasks-1](P2-git-tasks-1.md) |
| GIT4 | Three-way merge engine and composer | L | Sonnet | 1 | GIT0, GIT0b | [tasks-1](P2-git-tasks-1.md) |
| GIT5 | Runner, paths, repo open and test kit | L | Sonnet | 1 | GIT0, GIT0b | [tasks-2](P2-git-tasks-2.md) |
| GIT25 | UI shell: panel, state, API wrappers, confirm dialog, stubs | M | Sonnet | 1 | GIT0, GIT0b | [tasks-6](P2-git-tasks-6.md) |
| GIT6 | Status | M | Haiku | 2 | GIT0, GIT5 | [tasks-2](P2-git-tasks-2.md) |
| GIT7 | Diff, blobs | L | Sonnet | 2 | GIT2, GIT5 | [tasks-2](P2-git-tasks-2.md) |
| GIT8 | Stage, unstage, discard, hunk staging, ignore | M | Haiku | 2 | GIT2, GIT5 | [tasks-3](P2-git-tasks-3.md) |
| GIT9 | Commit, log, reset | M | Haiku | 2 | GIT5 | [tasks-3](P2-git-tasks-3.md) |
| GIT10 | Branches and checkout | S | Haiku | 2 | GIT5 | [tasks-3](P2-git-tasks-3.md) |
| GIT11 | Stash | S | Haiku | 2 | GIT5 | [tasks-3](P2-git-tasks-3.md) |
| GIT12 | Worktrees | M | Haiku | 2 | GIT5 | [tasks-4](P2-git-tasks-4.md) |
| GIT13 | Merge, rebase, continue, abort | M | Sonnet | 2 | GIT5 | [tasks-4](P2-git-tasks-4.md) |
| GIT15 | Commit-message prompt assembly | S | Haiku | 2 | GIT2, GIT5 | [tasks-4](P2-git-tasks-4.md) |
| GIT16 | Change watcher | S | Sonnet | 2 | GIT5 | [tasks-4](P2-git-tasks-4.md) |
| GIT26 | DiffView, image diff and the tool-card switch | M | Sonnet | 2 | GIT1, GIT3, GIT25 | [tasks-6](P2-git-tasks-6.md) |
| GIT30 | Worktrees tab and operation banner | M | Haiku | 2 | GIT25 | [tasks-7](P2-git-tasks-7.md) |
| GIT31 | Merge editor state machine and scroll sync | M | Sonnet | 2 | GIT4, GIT25 | [tasks-7](P2-git-tasks-7.md) |
| GIT14 | Conflict model and resolution | M | Sonnet | 3 | GIT4, GIT5, GIT13 | [tasks-4](P2-git-tasks-4.md) |
| GIT18 | Server skeleton: service, resolution, errors, events, hook, trust | L | Sonnet | 3 | GIT0, GIT5, GIT6, GIT12, GIT13, GIT16 | [tasks-5](P2-git-tasks-5.md) |
| GIT27 | Changes tab and commit box | M | Haiku | 3 | GIT25, GIT26 | [tasks-6](P2-git-tasks-6.md) |
| GIT28 | Log tab | M | Haiku | 3 | GIT25, GIT26 | [tasks-6](P2-git-tasks-6.md) |
| GIT29 | Branches and stash tabs | M | Haiku | 3 | GIT25, GIT26 | [tasks-6](P2-git-tasks-6.md) |
| GIT32 | Merge editor component | L | Sonnet | 3 | GIT25, GIT26, GIT31 | [tasks-7](P2-git-tasks-7.md) |
| GIT19 | Read routes: status, diff files, diff file, blob, log, commit files | M | Haiku | 4 | GIT6, GIT7, GIT9, GIT18 | [tasks-5](P2-git-tasks-5.md) |
| GIT20 | Write routes: init, stage, unstage, hunks, discard, commit, reset, ignore | L | Sonnet | 4 | GIT8, GIT9, GIT7, GIT18 | [tasks-5](P2-git-tasks-5.md) |
| GIT21 | Branch and stash routes | M | Haiku | 4 | GIT10, GIT11, GIT14, GIT18 | [tasks-5](P2-git-tasks-5.md) |
| GIT22 | Worktree routes | M | Haiku | 4 | GIT12, GIT18 | [tasks-5](P2-git-tasks-5.md) |
| GIT23 | Operation and conflict routes | M | Sonnet | 4 | GIT13, GIT14, GIT18 | [tasks-5](P2-git-tasks-5.md) |
| GIT24 | Commit-message generation | M | Sonnet | 4 | GIT15, GIT18 | [tasks-5](P2-git-tasks-5.md) |
| GIT33 | Benchmarks and the diff budget | M | Haiku | 5 | GIT3, GIT4, GIT19, GIT26 | [tasks-8](P2-git-tasks-8.md) |
| GIT34 | End-to-end proof and CLI parity matrix | L | Sonnet | 5 | GIT19, GIT20, GIT21, GIT22, GIT23, GIT24 | [tasks-8](P2-git-tasks-8.md) |
| GIT35 | User documentation and manual gates | S | Haiku | 5 | GIT19, GIT20, GIT21, GIT22, GIT23, GIT24, GIT27, GIT28, GIT29, GIT30, GIT32 | [tasks-8](P2-git-tasks-8.md) |

## File ownership and registration points

No two tasks of one wave own the same file. Files several tasks touch, and who owns them when:

| File | Owner by wave | Notes |
|---|---|---|
| `Cargo.toml` (root), `Cargo.lock` | GIT0b (wave 0) | append-only lines; later tasks add no workspace dependency |
| `crates/dirigent-ui/src/state.rs` | GIT0 (one empty arm), GIT25 (real arm, `Panel::Git`, `AppState.git`) | different waves |
| `crates/dirigent-ui/src/main.rs` | GIT25 (`mod git;`), GIT26 (removes `mod diff;`) | different waves |
| `crates/dirigent-ui/src/items.rs`, `src/diff.rs` | GIT26 | `diff.rs` is deleted there |
| `crates/dirigent-ui/src/composer.rs` | GIT30 (one registration line) | the chat plans' composer tasks edit the same file; the reviewer merges the line |
| `crates/dirigent-ui/index.html` | GIT25 | all seven stylesheet links at once |
| `crates/dirigent-ui/src/git/*` | one owner per file, named in [P2-git-4.md](P2-git-4.md) section 8 | `git/mod.rs` declares every submodule in GIT25 |
| `crates/dirigent-server/src/{lib,app,hooks,config,settings}.rs` | GIT18 | one line or call each (registration points of [P1-schedule.md](P1-schedule.md)) |
| `crates/dirigent-server/src/sessions.rs` | GIT24 | one new method |
| `crates/dirigent-server/src/git/mod.rs` | GIT18 | merges the six stub routers; GIT19 to GIT24 fill their own route file |
| `crates/dirigent-protocol/src/routes.rs` and `api.rs` | GIT0 | the length assertion of `ALL` conflicts with the other P2 plans' contracts: whichever lands last recomputes it |
| `crates/dirigent-bench/src/{lib,main,budget,report}.rs` | GIT33 | |
| `docs/ARCHITECTURE.md` | GIT0 | rows for the two crates and the wording of the git line |
| `Dockerfile` | GIT17 | |

Two P2 plans may also edit `Panel` in `state.rs` and `app.rs`, `index.html`, `Cargo.toml` and `routes.rs`; those are append-only registration points and the reviewer union-merges them.

## Contract additions in one list (GIT0)

Types (`dirigent-types`): `diff.rs` (`LineKind`, `DiffLine`, `Hunk`, `FileStatus`, `FileDiff`, `DiffFileEntry`, `DiffFiles`, `Span`), `merge.rs` (`ChunkKind`, `MergeChunk`, `MergeModel`,
`ChunkChoice`, `ResultSpan`, `Composed`, `ConflictKind`, `ConflictFile`, `ConflictList`, `ConflictModel`, `WholeFileReason`, `ConflictSide`), `git.rs` (`HeadInfo`, `StatusEntry`,
`OperationKind`, `RepoStatus`, `BranchInfo`, `BranchList`, `CommitInfo`, `LogPage`, `StashEntry`, `StashList`, `WorktreeInfo`, `WorktreeList`, `BlobContent`, `DiffScope`, `BlobRev`,
`GitAuthor`, `GitSettings`, `DiffViewMode`, `GitEvent`), `Settings.git`, `GlobalEvent::Git`. Protocol: 42 routes `GIT_*` under `/api/v1/git/`, request and response bodies of
[P2-git-3.md](P2-git-3.md) section 6. `AgentDriver` is **not** changed (the commit message run uses the existing `start_session` and `SessionCommand`s), and no `ErrorCode` is added.
Documents: `docs/ARCHITECTURE.md` rows for `dirigent-diff` and `dirigent-git`; the git line of section 1 and the `dirigent-git` row of section 2 lose "gix".
