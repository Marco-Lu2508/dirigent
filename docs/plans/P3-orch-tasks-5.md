# P3 orchestration tasks, part 5: end-to-end proof, task table, waves, file ownership, open questions

Design: [P3-orch.md](P3-orch.md). Parts: [tasks-1](P3-orch-tasks-1.md) (CO0-CO4), [tasks-2](P3-orch-tasks-2.md) (CO5-CO7),
[tasks-3](P3-orch-tasks-3.md) (CO8-CO9), [tasks-4](P3-orch-tasks-4.md) (CO10-CO12). This file: CO13, the table, waves and
ownership, and the open questions. Rules for every task are in [tasks-1](P3-orch-tasks-1.md).

## CO13 End-to-end proof and user documentation (Sonnet; L; wave 9; needs CO7, CO9, CO10, CO11, CO12)

Rationale: the design's acceptance is end to end (a Codex sub-task reports into a Claude Code parent, an agent-created
session is stoppable, a task never touches the main worktree before approval, a dismissed question returns "no answer").
Each earlier task proves its own part; CO13 proves the chain through the real server, UI-independent. Sonnet because the
test drives concurrent sessions.

Creates:
- `crates/dirigent-server/tests/p3_orch_e2e.rs` (in-process server, fake agents only; no network, no real model, no container engine)
- `crates/dirigent-server/tests/support/orch_fixture.rs` (builds a git repo with testkit, `GIT_CONFIG_GLOBAL=/dev/null`, and a temp `DIRIGENT_HOME`)
- `docs/user/orchestration.md` (user guide: delegation, agent sessions, tasks and review, ask-user policies, sandbox setting, halt; written in the user's language per the house rule; English here)

Modifies:
- none outside the new files. The user docs index file, if one exists under `docs/user/`, gets one link line; verify with `ls docs/user` before the edit.

Behaviour (what the test proves, not new code):
- Chain 1 (MA-02): a Claude Code parent session (scripted fake agent) delegates to a Codex fake child; the parent transcript receives exactly one summary item after the child finishes; the child transcript is not copied into the parent.
- Chain 2 (MA-03): an agent-created session shows `origin = Agent{..}`; the user stop works; an agent stop attempt is `Forbidden`.
- Chain 3 (MA-04): a task runs in a worktree under `DIRIGENT_HOME/tasks/`; the main repository status is clean until approve; approve merges; reject removes the worktree and branch.
- Chain 4 (MA-08): an agent question during a task moves the task to `needs_input`; dismiss returns the literal no-answer result to the agent; the task resumes.
- Chain 5 (kill switch): halt with three running sessions (two delegations, one task) stops all three within 2 s; release does not restart them.

Acceptance tests (each names setup, action and exact expectation):
1. Setup: `orch_fixture` with the chains above scripted. Action: `cargo test -p dirigent-server --test p3_orch_e2e`. Expectation: all five chain tests pass.
2. Setup: chain 1. Action: child finishes with `done`. Expectation: parent transcript has exactly one `DelegationSummary` item with `outcome == done`; the child's message count does not appear in the parent.
3. Setup: chain 3. Action: after `run`, check `git -C <repo> status --porcelain` before approve. Expectation: empty output.
4. Setup: chain 3, after approve. Expectation: `git -C <repo> log --oneline -1` shows the merge; `out.txt` exists in the main worktree only after approve.
5. Setup: chain 4. Action: dismiss. Expectation: the fake agent's received value is the literal `{"status":"dismissed"}`; the task state sequence in the audit is `running -> needs_input -> running`.
6. Setup: chain 5. Action: halt; wait up to 2 s. Expectation: all three sessions stopped; release; the task is `halted` still until `Release` is sent through CO5.
7. Setup: `docs/user/orchestration.md` exists. Action: `grep -c` for each of the five headings (Delegation, Agent sessions, Tasks and review, Ask-user, Halt). Expectation: each heading present once.
8. `[M]` Break: remove the parent-summary write in `delegation/forward.rs` (CO3). Expectation: test 2 fails.
9. `[M]` Break: in `tasks/review.rs` (CO9), merge into the worktree instead of the target branch. Expectation: test 3 fails.

Model: Sonnet (concurrent multi-session chains and the halt timing).

## Task table

| id | size | model | wave | needs |
|---|---|---|---|---|
| CO0 contract additions | L | Sonnet | 0 | none |
| CO1 store schema and audit log | M | Haiku | 1 | CO0 |
| CO2 ask-user dialog on Hermes and ACP | L | Sonnet | 1 | CO0 |
| CO5 task state machine | M | Haiku | 1 | CO0 |
| CO3 delegation service and progress forwarding | L | Sonnet | 2 | CO1, CO2 |
| CO4 budget ledger | M | Haiku | 2 | CO1 |
| CO8 kill switch: halt, release, persistence | M | Sonnet | 3 | CO0, CO1, CO3 |
| CO6 task runner in an isolated worktree | L | Sonnet | 4 | CO4, CO5, CO8, GIT12 |
| CO9 review, approve and reject, answer, source seam | L | Sonnet | 5 | CO2, CO3, CO5, CO6, CO8, GIT4, GIT12 |
| CO7 routes, SessionSpawner impl, delegation API | L | Sonnet | 6 | CO3, CO6, CO8, CO9 |
| CO10 task board UI | L | Haiku | 7 | CO7, CO9, GIT18 |
| CO12 orchestration benchmarks | M | Haiku | 7 | CO3, CO7, CO8 |
| CO11 ask-user dialog, delegation card, halt banner | L | Sonnet | 8 | CO2, CO7, CO8, CO10 (shares `state.rs`) |
| CO13 end-to-end proof and user docs | L | Sonnet | 9 | CO7, CO9, CO10, CO11, CO12 |

Sizes: S up to 300 changed lines, M up to 700, L up to 1,200; none above 1,500 (rule in tasks-1). CO12 is M and CO5 is M.

## Waves and file ownership

Two tasks of one wave never own the same file. Each file below lists its owner and its wave; a file with two owners
appears twice with different waves.

| file | owner | wave |
|---|---|---|
| `Cargo.toml` (workspace members) | CO0 | 0 |
| `crates/dirigent-types/src/orch.rs`, `global.rs`, `lib.rs` | CO0 | 0 |
| `crates/dirigent-protocol/src/api/orch.rs`, `routes/orch.rs`, `api.rs`, `routes.rs` | CO0 | 0 |
| `crates/dirigent-sched/Cargo.toml`, `src/lib.rs` (declarations) | CO0 | 0 |
| `crates/dirigent-sched/src/error.rs` | CO0 | 0 |
| `crates/dirigent-sched/src/{delegation,tasks}/mod.rs` (skeleton) | CO0 | 0 |
| `crates/dirigent-sched/src/{budget,halt,source}.rs` (skeleton) | CO0 | 0 |
| `crates/dirigent-ui/src/state.rs` (placeholder arm) | CO0 | 0 |
| `docs/ARCHITECTURE.md` (module list) | CO0 | 0 |
| `crates/dirigent-store/migrations/<n>_orch.sql`, `src/orch/*`, `src/lib.rs`, `src/sessions.rs` | CO1 | 1 |
| `crates/dirigent-drivers/src/ask/*`, `lib.rs`, `command.rs`, `hermes/actor.rs`, `acp/actor.rs`, `prime/commands.rs` | CO2 | 1 |
| `crates/dirigent-sched/src/tasks/state.rs`, `tasks/mod.rs` (declare `state`) | CO5 | 1 |
| `crates/dirigent-sched/src/delegation/{service,forward,guard}.rs`, `delegation/mod.rs` (re-exports), `spawn.rs`, `lib.rs` (`pub mod spawn;`) | CO3 | 2 |
| `crates/dirigent-sched/src/budget.rs` | CO4 | 2 |
| `crates/dirigent-sched/src/halt.rs` | CO8 | 3 |
| `crates/dirigent-sched/src/tasks/{runner,paths,service,git_port}.rs`, `tasks/mod.rs` (add modules) | CO6 | 4 |
| `crates/dirigent-sched/src/tasks/{review,merge_port,answer}.rs`, `tasks/mod.rs` (add modules), `source.rs` | CO9 | 5 |
| `crates/dirigent-server/src/orch_spawner.rs`, `orch_routes.rs`, `lib.rs` (`mod orch_*`), `app.rs` (one merge line), `passthrough.rs` | CO7 | 6 |
| `crates/dirigent-ui/src/tasks/*`, `state.rs` (task arm), `app.rs` (`/tasks` route), `sidebar.rs` | CO10 | 7 |
| `crates/dirigent-bench/src/orch_bench.rs`, `lib.rs`, `main.rs`, `report.rs`, `baselines/orch-baseline.json` | CO12 | 7 |
| `crates/dirigent-ui/src/delegation.rs`, `halt_banner.rs`, `ask_state.rs`, `question.rs`, `state.rs` (orch arms), `run_view/` | CO11 | 8 |
| `crates/dirigent-server/tests/p3_orch_e2e.rs`, `tests/support/orch_fixture.rs`, `docs/user/orchestration.md` | CO13 | 9 |

Checks on this table: `state.rs` is touched by CO0 (w0), CO10 (w7) and CO11 (w8), all different waves; `tasks/mod.rs` by
CO0 (w0), CO5 (w1), CO6 (w4), CO9 (w5); `lib.rs` (sched) by CO0 (w0) and CO3 (w2); `app.rs` by CO7 (server, w6) and
CO10 (ui, w7), two different crates.

## Open product questions

1. Interactive sessions default to `ask_user`. May a user change a session's ask policy after it starts, or only at creation?
2. Is the UI confirmation enough for `sandbox = off`, or should it need a fresh login or CSRF re-check?
3. Auto-pickup opt-in (`PickupPolicy::OptIn`): per project, or global with per-project override?
4. A delegation from a Codex parent to a Claude child in the same project: does the child run in the parent's worktree or in a new one?
5. After a restart with the halt still engaged, must `halted` tasks stay halted until an explicit release (as designed) or be re-queued automatically?
6. Is the delegation depth cap of 3 fixed, or a setting? Design fixes it at 3 for now.
7. Which budget dimensions are shown by default: runtime and turns only, with cost shown only when the driver reports it?
