# P3 orchestration tasks, part 3: kill switch, review and answer, source seam

Design: [P3-orch.md](P3-orch.md). Part 1: [P3-orch-tasks-1.md](P3-orch-tasks-1.md) (CO0-CO4). Part 2: [P3-orch-tasks-2.md](P3-orch-tasks-2.md) (CO5-CO7). This file: CO8-CO9. Rules for every task are in part 1 and apply here.
Phase 2 tasks cited: GIT4 (merge engine), GIT12 (worktrees), GIT18 (git service).

## CO8 Kill switch: halt, release, persistence (Sonnet; M; wave 3; needs CO0, CO1, CO3)

Rationale: the halt stops concurrent sessions and writes state. Concurrency core, so Sonnet.

Creates:
- `crates/dirigent-sched/src/halt.rs` (fills the CO0 skeleton: `Halt`, `impl HaltCheck for Halt`)
- `crates/dirigent-sched/tests/halt.rs`
- `crates/dirigent-sched/tests/support/fake_spawner.rs` is owned by CO3; CO8 uses it read-only and does not edit it. Its own fake is `crates/dirigent-sched/tests/support/halt_fixture.rs`.

Modifies: none. `Halt` uses the `SessionSpawner` trait from CO3 (`spawn.rs`) and the store API of CO1; it does not edit either.

Behaviour:
- `Halt::load(store, spawner, clock) -> Result<Halt, OrchError>` reads the `orch_halt` row (CO1). An engaged flag survives a restart.
- `engage(by: Actor)`: `Actor::User` only, else `OrchError::Forbidden`. Order: (1) set the `AtomicBool` (so new work sees it at once); (2) write `orch_halt` row and audit `Halted`; (3) list active runs via `OrchStore::list_active_runs()`; (4) call `SessionSpawner::stop(id, StopReason::Halt)` for each, with at most 16 in flight (`futures::stream::iter(...).buffer_unordered(16)`); (5) move each running task to `halted` through CO5 `TaskEvent::Halt` and persist with `set_task_state`; (6) publish `OrchEvent::Halted { engaged: true }`. Worktrees are never removed.
- A failed `stop` for one session does not stop the others. Failures are collected and returned as `HaltReport { stopped, failed: Vec<SessionId> }` and recorded in the audit payload as counts plus ids (no prompt text).
- `release(by)`: `Actor::User` only. Clears the flag, writes the row, audit `Released`, publishes `Halted { engaged: false }`. It does not restart halted tasks: a `halted` task moves to `queued` only by the user's explicit `Release` event through CO5 (design section 5).
- `is_engaged()` reads the atomic only (no lock on the hot path of `DelegationService::start`).

Acceptance tests (fake spawner with an in-memory session table; latency measured with the real clock):
1. Setup: 50 running fake sessions. Action: `engage(Actor::User)`. Expectation: `HaltReport.stopped.len() == 50`, `failed` empty, call completes in under 2 s, every `stop` call carries `StopReason::Halt`, one audit row `halted`.
2. Setup: halt not engaged. Action: `engage(Actor::Session(s))`. Expectation: `OrchError::Forbidden`; no `stop` call; `is_engaged() == false`.
3. Setup: engaged, then drop the `Halt` and call `Halt::load` on the same store. Expectation: `is_engaged() == true`.
4. Setup: one running task with a worktree path on disk (fixture from CO6 test 1). Action: `engage`. Expectation: task state `halted`; the worktree directory still exists.
5. Setup: halted task. Action: `release(Actor::User)`. Expectation: `is_engaged() == false`; task still `halted`; then `TaskEvent::Release` gives `queued`; no `spawn` call happened.
6. Setup: engaged. Action: `release(Actor::Session(s))`. Expectation: `Forbidden`; flag still set.
7. Setup: 3 sessions, the fake's `stop` returns `Err` for session 2. Action: `engage`. Expectation: `stopped.len() == 2`, `failed == [session 2]`; the call returns `Ok(report)`, not an error; audit payload has `"failed":1`.
8. `[M]` Break: skip step (5), the task update to `halted`, in `halt.rs`. Expectation: test 4 fails (task still `running`).

Model: Sonnet (concurrent stop fan-out and persistence ordering).

## CO9 Review, approve and reject, answer, and the task source seam (Sonnet; L; wave 5; needs CO2, CO3, CO5, CO6, CO8, GIT4, GIT12)

Creates:
- `crates/dirigent-sched/src/tasks/review.rs` (`impl TaskService { approve, reject }`, `MergePort` trait, `MergeOutcome` re-export)
- `crates/dirigent-sched/src/tasks/merge_port.rs` (`GitMerge`, the `MergePort` impl over the GIT4 merge engine; verify the GIT4 entry point and its argument types in P2-git-tasks-1.md GIT4 and in `crates/dirigent-git/src/merge/` once it exists; do not assume the signature)
- `crates/dirigent-sched/src/tasks/answer.rs` (`impl TaskService { answer }`)
- `crates/dirigent-sched/tests/task_review.rs`
- `crates/dirigent-sched/tests/task_source.rs`
- `crates/dirigent-sched/tests/support/fake_merge.rs`

Modifies:
- `crates/dirigent-sched/src/tasks/mod.rs` (declare `review`, `merge_port`, `answer`)
- `crates/dirigent-sched/src/source.rs` (CO0 skeleton; this task fills it: `TaskSource`, `Watermark`, `SourceError`, `ManualSource`, `PickupPolicy`)

Does not modify `service.rs` (CO6 owns it): the new methods are in separate `impl` blocks.

Behaviour:
- `approve(id, by)`: `Actor::User` only, else `Forbidden`. Requires state `review` (CO5). Calls `MergePort::merge(target = base_branch, source = task branch of the latest run)`. `Clean` -> state `approved`, audit `approved` (subject task id, actor user id). `Conflicts(paths)` -> state stays `review`, returns the outcome, no audit `approved`. The merge runs in the main worktree (this is the one allowed write, and only after an explicit user action; design D6).
- `reject(id, by)`: `Actor::User` only. State `rejected` (CO5). Removes the worktree through `GitPort::worktree_remove(path, force)` (GIT12), with the CO6 path check (`contained_in`, `symlink_metadata`), then deletes the branch `dirigent/task/<task_id>-<run_id>`. Audit `rejected`.
- `answer(id, request: QuestionId, resolution: QuestionResolution, by)`: `Actor::User` only (design section 6). Checks the request belongs to the task's current `task_runs` session (else `OrchError::NotFound`). Calls `SessionSpawner::answer(session, request, resolution)` (declared in CO3 for this purpose). The state change to `running` goes through CO5 `TaskEvent::Answered` or `Dismissed`. Audit `answered` or `dismissed` with no answer text.
- `TaskSource::pickup(&self, since: Watermark) -> Result<Vec<TaskDraft>, SourceError>` with `Watermark(u64)`, `SourceError { Unavailable, Rejected }`. `ManualSource` returns an empty list and the same watermark. `PickupPolicy::{Off, OptIn}`, default `Off`; the scheduler calls `pickup` only when the project's policy is `OptIn` (per-project setting; the settings table is verified in CO9, it is a store change only if no field exists). Each draft goes through `TaskService::create` with `Actor::User` (the user opted in).
- `MergePort` is the only way approve touches git. Its `GitMerge` impl uses the GIT4 engine; no shell.

Acceptance tests (`fake_merge`, fake `GitPort` from CO6, scripted fake agent from CO6 test 2):
1. Setup: a task in `review` with source branch `dirigent/task/<id>-<run>`, `base_branch = main`. Action: `approve(Actor::User)`. Expectation: `MergePort::merge` called once with target `main` and source `dirigent/task/<id>-<run>`; `MergeOutcome::Clean`; state `approved`; one audit row `approved`.
2. Setup: as 1. Action: `approve(Actor::Session(s))`. Expectation: `OrchError::Forbidden`; merge not called; state `review`.
3. Setup: task in `running`. Action: `approve(Actor::User)`. Expectation: `OrchError::InvalidTransition { from: "running", event: "Approve" }`.
4. Setup: as 1 with a fake merge returning `Conflicts(["out.txt"])`. Action: approve. Expectation: outcome returned; state `review`; no `approved` audit row.
5. Setup: task in `review` with a real worktree from the CO6 fixture. Action: `reject(Actor::User)`. Expectation: worktree directory gone; branch deleted; state `rejected`; audit `rejected`.
6. Setup: as 5 with a symlink `<home>/tasks/<id>/link -> <outside dir>`. Action: reject. Expectation: `<outside dir>` and its files still exist; only the symlink entry removed (CO6 test 6 rule reused).
7. Setup: task `needs_input` with `AskDialog` request `q1` active on session `s1`. Action: `answer(q1, Answered(opt 2), Actor::User)`. Expectation: `SessionSpawner::answer(s1, q1, Answered(opt 2))` called once; state `running`; audit `answered`, payload has no answer text.
8. Setup: as 7. Action: `answer(q1, Dismissed, User)`. Expectation: spawner receives `Dismissed`; state `running`; audit `dismissed`; no error.
9. Setup: as 7. Action: `answer(q9, ...)` with an unknown id. Expectation: `OrchError::NotFound`; spawner not called.
10. Setup: `PickupPolicy::Off` with a source that counts calls. Action: scheduler tick. Expectation: `pickup` called 0 times.
11. Setup: `PickupPolicy::OptIn`, a fake source returning two drafts. Action: tick. Expectation: two tasks created in `draft`; watermark advances to the source's returned value.
12. Setup: `ManualSource`. Action: `pickup(Watermark(0))`. Expectation: `Ok(vec![])`, watermark unchanged.
13. `[M]` Break: point `approve` at the task's own base branch (`main`) as source instead of the task branch. Expectation: test 1 fails (merge source is `main`).

Model: Sonnet (merge into the target branch and deletion paths are security-relevant).

## Changes required in part 1 (pending: part 1 files are not yet edited)

- CO3 `SessionSpawner` must declare `async fn answer(&self, id: SessionId, request: QuestionId, resolution: QuestionResolution) -> Result<(), SpawnError>`. CO7 implements it through the existing dispatch.
- CO0 `OrchError` gains `NotFound` (done in part 1 text).
- `TaskService::answer` takes `QuestionId`, the type of `dirigent-types/src/ids.rs` (verified in the event types), not `RequestId`. The design section 4 signature is to be corrected in P3-orch.md.
