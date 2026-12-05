# P3 orchestration tasks, part 2: state machine, task runner, server, halt, source seam, UI, bench

Design: [P3-orch.md](P3-orch.md). Part 1: [P3-orch-tasks-1.md](P3-orch-tasks-1.md) (CO0-CO4). This file: CO5-CO7. Next: [tasks-3](P3-orch-tasks-3.md) (CO8-CO9), [tasks-4](P3-orch-tasks-4.md) (CO10-CO12), [tasks-5](P3-orch-tasks-5.md) (CO13, table, waves, ownership, questions). Rules for every task are in part 1 and apply here.
Phase 2 tasks cited: GIT4 (merge engine), GIT12 (worktrees), GIT18 (git service), GIT22 (worktree routes).

## CO5 Task state machine (Haiku; M; wave 1; needs CO0)

Creates:
- `crates/dirigent-sched/src/tasks/mod.rs` (declares `state`; later tasks add their modules here)
- `crates/dirigent-sched/src/tasks/state.rs` (`TaskState`, `TaskEvent`, `fn transition`)
- `crates/dirigent-sched/tests/task_state.rs`

Modifies: none (CO0 already declares `pub mod tasks;`).

Behaviour: `transition(from: TaskState, event: TaskEvent) -> Result<TaskState, OrchError>` is the only place where
task states change. Table (design section 5): `draft` + `Submit` -> `queued`; `queued` + `Start` -> `running`;
`running` + `AskDialog` -> `needs_input`; `needs_input` + `Answered|Dismissed` -> `running`; `running` + `Finished` ->
`review`; `running` + `Failed` -> `failed`; `running` + `BudgetExceeded(dim)` -> `budget_exceeded`; `running` + `Halt` ->
`halted`; `halted` + `Release` -> `queued` (only after the halt is released, CO8); `review` + `Approve` -> `approved`;
`review` + `Reject` -> `rejected`; any non-terminal state + `Cancel` (user only; actor check in CO6) -> `cancelled`.
Every other pair is `OrchError::InvalidTransition { from, event }`. `approved`, `rejected`, `cancelled` and `failed` and
`budget_exceeded` are terminal, except that `failed` and `budget_exceeded` allow `Submit` (re-run creates a new
`task_runs` row; the task returns to `queued`). `TaskState::as_str` / `FromStr` are the serde names used in the
`tasks.state` column (CO1).

Acceptance tests:
1. Setup: none. Action: iterate all `TaskState` x `TaskEvent` pairs (11 states x 13 events = 143 cells, generated in the test). Expectation: the result equals the table above cell by cell; every other cell is `InvalidTransition`.
2. Setup: `halted`. Action: `Start`. Expectation: `InvalidTransition`. Action: `Release` then `Start`. Expectation: `queued`
   then `running`.
3. Setup: `running`. Action: `AskDialog` then `Answered`. Expectation: `needs_input`, then `running`.
4. Setup: `approved`. Action: any event. Expectation: `InvalidTransition` for all 11 events.
5. Setup: `failed`. Action: `Submit`. Expectation: `queued`.
6. Setup: `TaskState::from_str` on each `as_str` output. Expectation: round-trip for all 11 states; `from_str("RUNNING")`
   is an error.
7. [M] Break: map `review` + `Reject` to `rejected` only when `Approve` is absent (swap the two arms). Expectation: test 1
   fails.

Model: Haiku (pure table, no concurrency).

## CO6 Task runner in an isolated worktree (Sonnet; L; wave 4; needs CO4, CO5, CO8, GIT12)

Creates:
- `crates/dirigent-sched/src/tasks/runner.rs` (`TaskService::run`, worktree creation, session start, completion, crash
  reconciliation)
- `crates/dirigent-sched/src/tasks/paths.rs` (`task_root`, `task_worktree_path`, `task_branch`, `contained_in`)
- `crates/dirigent-sched/src/tasks/service.rs` (`TaskService` struct and `create`, `cancel`; `approve` and `reject` are
  CO9)
- `crates/dirigent-sched/tests/task_runner.rs`
- `crates/dirigent-sched/tests/task_paths.rs`
- `crates/dirigent-sched/src/tasks/git_port.rs` (`GitPort` trait; the impl wraps the GIT12 functions `worktrees`, `worktree_add`,
  `worktree_dirty_files`, `worktree_remove` and the `dirigent-diff` call; verify every signature in CO6 against the GIT12 code,
  which is not on main yet)

Modifies:
- `crates/dirigent-sched/src/tasks/mod.rs` (declare `runner`, `paths`, `service`, `git_port`)

Behaviour:
- `run(id, by)`: requires `Actor::User` or the task's own queued state; transitions `queued -> running` through CO5. Order
  of side effects, each recorded before the next: (1) write `task_runs` row with `worktree_path`, `branch`, `base_commit`
  (current target branch tip, read through `GitPort`), no session yet; (2) `GitPort::worktree_add` (GIT12) at
  `DIRIGENT_HOME/tasks/<task_id>/<run_id>` on branch `dirigent/task/<task_id>-<run_id>`; (3) sandbox check: `sandbox =
  required` with no engine returns `OrchError::SandboxUnavailable` with text "enable a container engine in Settings or set
  this task to sandbox off (asks for confirmation)" and moves the task back to `queued` with no worktree created; (4)
  `SessionSpawner::spawn` with `cwd = worktree`, `origin = Origin::Task { task_id, run_id }`, budget from `TaskBudget`; (5)
  update `task_runs.session_id`; (6) audit `created`.
- Path rule (design section 7): `task_root` is `DIRIGENT_HOME/tasks`; every delete target is canonicalised and must satisfy
  `contained_in(root)`; symlinks are never followed on removal (`symlink_metadata`).
- Crash reconciliation: `reconcile(&self) -> Vec<RunRepair>` runs at start: a `task_runs` row with no `ended_at` whose
  worktree exists is marked `outcome = Interrupted` and the task goes to `failed`; a row whose worktree is missing is
  marked `Interrupted` with no delete. Nothing is removed without a DB row.
- Completion: session ends normally -> `Finished` -> `review`; diff of the worktree against `base_commit` is computed by
  `dirigent-diff` (cached in memory, not persisted).
- Branch and commit names built from task fields go through argv arrays only (design section 7).

Acceptance tests (fake agent is `dirigent-fake-agent` scripted to write one file and finish):
1. Setup: git fixture repo (testkit), a temp `DIRIGENT_HOME`, a fake spawner and a fake `GitPort`. Action: create then run.
   Expectation: worktree exists under `<home>/tasks/<id>/`; `git -C <main repo> status --porcelain` is empty (main
   worktree untouched); task in `running`.
2. Setup: as 1, agent finishes writing `out.txt`. Action: wait for `review`. Expectation: `diff()` lists `out.txt` as added;
   the main repo has no `out.txt`.
3. Setup: `sandbox = required`, fake engine unavailable. Action: run. Expectation: `SandboxUnavailable` with the exact
   text above; no `task_runs` session id; no worktree directory; task `queued`.
4. Setup: `sandbox = off` requested by an `Actor::Session`. Action: create. Expectation: `OrchError::NotAllowed`.
   Action: same with `Actor::User`. Expectation: accepted; audit row `sandbox_disabled` with the actor.
5. Setup: a `task_runs` row without `ended_at`, worktree present on disk. Action: `reconcile`. Expectation: one
   `RunRepair::MarkedInterrupted`; the worktree is still on disk.
6. Setup: a symlink inside `<home>/tasks/x` pointing to a directory outside the root, plus a cleanup of task `x`.
   Expectation: the outside directory and its files still exist; only the symlink entry is removed.
7. Setup: title `../../etc`. Action: create. Expectation: slug is `etc` after the GIT12 slug table; the path is
   contained in the root (`task_paths` test).
8. Setup: a task created with budget `max_turns = 40`. Action: run. Expectation: the spawner receives `TaskBudget` with
   40; `BudgetLedger` (CO4) charged once per turn event in the fake.
9. [M] Break: call `worktree_add` against the main repository path instead of `<home>/tasks/`. Expectation: test 1 fails.
10. [M] Break: remove the `symlink_metadata` check in cleanup. Expectation: test 6 fails.

Model: Sonnet (concurrency of the run sequence and security-critical deletion paths).

## CO7 Routes, SessionSpawner implementation, delegation API (Sonnet; L; wave 6; needs CO3, CO6, CO8, CO9)

Creates:
- `crates/dirigent-server/src/orch_spawner.rs` (impl of `SessionSpawner` over `queue.rs`, `sessions.rs`, `hub.rs`; sets
  `parent_session_id`, `origin`; the spawn checks `Halt::is_engaged` before calling the queue)
- `crates/dirigent-server/src/orch_routes.rs` (handlers for the ten routes of design section 6)
- `crates/dirigent-server/tests/orch_routes.rs`
- `crates/dirigent-protocol/src/routes/orch.rs` is created by CO0; this task only consumes it

Modifies:
- `crates/dirigent-server/src/app.rs` (one `.merge(crate::orch_routes::router())` line in the router block at `app.rs:204`)
- `crates/dirigent-server/src/lib.rs` (`mod orch_spawner; mod orch_routes;`)
- `crates/dirigent-server/src/passthrough.rs` only if the `AnswerQuestion` route needs the task-scoped answer path
  (`POST /api/v1/tasks/{id}/answer` calls `TaskService::answer`, which calls the existing dispatch; no other change)

Behaviour: implements the `answer` method that CO9 adds to `SessionSpawner` (forwards to `dispatch`); every mutating route takes an idempotency key header (`Idempotency-Key`); a replay with the same key returns
the stored response; a replay with a different body is `409`. `approve`, `reject`, `orch/halt` and sandbox `off` check
`Actor::User` from the existing session auth and the CSRF token (`dirigent-server/src/auth.rs`); requests from session
tokens get `403`. Event publication: `OrchEvent::{DelegationProgress, TaskState, QuestionAsked, QuestionResolved, Halted}`
goes to the WebSocket hub; `DelegationProgress` is produced from the child's event subscription (design D2).
Depth limit: `DelegationService::start` refuses a target that is an ancestor of the parent and depth above 3
(`DelegationError::Cycle` and `DelegationError::TooDeep`, CO3, mapped to `400`); this is enforced in CO3 and tested here through the route.

Acceptance tests:
1. Setup: authenticated user, fake Hermes parent session. Action: `POST /api/v1/delegations` with a valid body. Expectation:
   `200` with a `DelegationId`; the child session exists with `parent_session_id` equal to the parent and
   `origin = Agent{..}`.
2. Setup: same key, same body, twice. Expectation: one child session; the second response byte-equal to the first.
3. Setup: same key, different body. Expectation: `409`.
4. Setup: session-token request to `POST /api/v1/tasks/{id}/approve`. Expectation: `403`, no merge.
5. Setup: halt engaged. Action: `POST /api/v1/delegations`. Expectation: `423` with `halted` error code; no session row.
6. Setup: a chain parent -> child -> grandchild -> great-grandchild -> fourth. Action: start the fourth. Expectation:
   `DelegationError::TooDeep`, `400`.
7. Setup: delegate to an ancestor. Expectation: `400`, error `delegation_cycle`.
8. Setup: an unauthenticated request to any `/api/v1/orch/*` route. Expectation: `401`; rate-limit middleware applied
   (the existing test helper asserts the layer is present for the route group).
9. Setup: `POST /api/v1/tasks/{id}/answer` with an `Answered` body. Expectation: the agent's fake receives the answer
   string; `QuestionResolved` published once.
10. [M] Break: remove the CSRF check from `approve`. Expectation: test 4 fails with a `200` rather than `403`.

Model: Sonnet (protocol and idempotency semantics; auth-sensitive).

