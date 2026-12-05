# P3 orchestration tasks, part 1: rules, contract, store, ask-user, delegation, budgets

Design: [P3-orch.md](P3-orch.md) (decisions D1-D12, layout, API, routes, security, budgets). Task files: this one
(CO0-CO4), [tasks-2](P3-orch-tasks-2.md) (CO5-CO7), [tasks-3](P3-orch-tasks-3.md) (CO8-CO9), [tasks-4](P3-orch-tasks-4.md) (CO10-CO12), [tasks-5](P3-orch-tasks-5.md) (CO13 end-to-end proof and user docs, task table, waves, file ownership, open questions).
Phase 2 tasks cited: GIT4 (merge engine), GIT12 (worktrees), GIT18 (git service), GIT22 (worktree routes).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the builder brief (`/opt/data/projects/BUILDER-BRIEF.md`). Branch
  `feat/CO<n>-<slug>`, Conventional Commit naming the task, for example `feat(orch): budget ledger (CO4)`.
- Contract names are those of [P3-orch.md](P3-orch.md) section 4 and section 6. Shared crates (`dirigent-types`,
  `dirigent-protocol`) change only in CO0. Every later task that needs a new wire or domain type fails and reports
  instead of editing those crates.
- Every audit write goes through `OrchAudit::record` (CO1). No task writes audit rows with raw SQL.
- Tests never use the network, a real container engine, a real model or the user's git configuration. Agents are the
  scripted fake agents (`dirigent-fake-agent`, `dirigent-fake-hermes`). Containers use the fake `Engine` of the P1
  sandbox tests. Git tests use the `testkit` with `GIT_CONFIG_GLOBAL=/dev/null`, as in P2.
- Each acceptance test names setup, action and exact expectation. Tests marked `[M]` are the mutation check: the builder
  applies the stated break once, sees the named test fail, restores the code, and says so in the final answer.
- Source files stay under 300 lines, one write call under 200 lines, no `unwrap`/`expect` outside tests (use
  `// INVARIANT:` when unavoidable), every public item documented with what it guarantees.
- Sizes: S up to 300 changed lines, M up to 700, L up to 1,200; none may exceed 1,500. A task that needs a file it does
  not own stops and reports; it never edits it.
- Models: Haiku unless the task says Sonnet. Sonnet for protocol, concurrency or security-critical cores only.
- Every task that spawns or stops a session honours the halt flag (CO8) and records budget use (CO4).

## CO0 Contract additions (Sonnet; L; wave 0; needs: none)

Creates:
- `crates/dirigent-sched/Cargo.toml` (new crate; deps `dirigent-types`, `dirigent-drivers`, `dirigent-store` only. The git and diff crates are added by CO6 when `GitPort` lands, because `dirigent-git` and `dirigent-diff` do not exist on main yet)
- `crates/dirigent-types/src/orch.rs`
- `crates/dirigent-types/tests/p3_orch.rs`
- `crates/dirigent-types/tests/golden_orch/*.json` (one file per type in test 2)
- `crates/dirigent-protocol/src/api/orch.rs`
- `crates/dirigent-protocol/src/routes/orch.rs`
- `crates/dirigent-sched/src/delegation/mod.rs`, `crates/dirigent-sched/src/tasks/mod.rs`,
  `crates/dirigent-sched/src/budget.rs`, `crates/dirigent-sched/src/halt.rs`, `crates/dirigent-sched/src/source.rs`
  (skeletons: module doc comment, no items; each later task fills only its own file). `crates/dirigent-sched/src/error.rs` is the one exception: it holds the complete `OrchError` and `DelegationError` enums (see Behaviour).
- `crates/dirigent-sched/src/error.rs`

Modifies:
- `Cargo.toml` (workspace root: add `crates/dirigent-sched` to `members`)
- `crates/dirigent-types/src/lib.rs` (`pub mod orch;`)
- `crates/dirigent-protocol/src/api.rs` (`pub mod orch;`), `crates/dirigent-protocol/src/routes.rs` (`pub mod orch;`)
- `crates/dirigent-sched/src/lib.rs` (`pub mod delegation; pub mod tasks; pub mod budget; pub mod halt; pub mod source; pub mod error;`)
- `crates/dirigent-types/src/global.rs` (one event arm `OrchEvent`), `crates/dirigent-protocol/src/routes.rs` tests only if needed
- `crates/dirigent-ui/src/state.rs` (one arm `GlobalEvent::Orch(_) => {}` so the UI still compiles; CO11 replaces it)
- `docs/ARCHITECTURE.md` (crate row for `dirigent-sched` already exists; add the `delegation`, `tasks`, `halt` module list)

Behaviour: adds, and nothing else. Types: `DelegationId`, `TaskId`, `TaskRunId`, `TaskState` (`draft`, `queued`,
`running`, `needs_input`, `review`, `approved`, `rejected`, `failed`, `budget_exceeded`, `halted`, `cancelled`),
`TaskBudget { max_runtime_secs: u64, max_turns: u32, max_cost_micro: Option<u64> }` with defaults 1800, 40, None,
`AskPolicy { AskUser, FailClosed, AutoDefault }`, `SandboxPolicy { Required, Off }` (default `Required`),
`Origin { User, Agent { session: SessionId, delegation: Option<DelegationId> }, Task { task_id: TaskId, run_id: TaskRunId } }`, `Actor { User(UserId), Session(SessionId) }`,
`DelegationProgress { status, turns, last_message_excerpt, updated_at }`, `TaskSummary`, `TaskDraft { project, title,
prompt, base_branch, budget, ask, sandbox }`, `OrchEvent { DelegationProgress, TaskState, QuestionAsked, QuestionResolved,
Halted }`. Protocol: request and response bodies for the routes of P3-orch section 6, route constants.
`dirigent-sched/src/error.rs`: `OrchError { InvalidTransition { from: String, event: String }, Forbidden, NotAllowed, NotFound, Halted,
SandboxUnavailable, Delegation(DelegationError), Store(String), Git(String), Spawn(String) }` and
`DelegationError { Cycle, TooDeep { max: u32 }, Halted, Forbidden }`, both `thiserror`, both complete in CO0 so that no later task edits this file.

Acceptance tests:
1. Setup: none. Action: `cargo test -p dirigent-types --test p3_orch`. Expectation: passes.
2. Setup: golden files in `golden_orch/`. Action: serialise each listed type with `serde_json::to_string_pretty` and compare.
   Expectation: byte-identical to the golden file. Each type has a unit test named after it.
3. Setup: none. Action: `TaskBudget::default()`. Expectation: `max_runtime_secs == 1800`, `max_turns == 40`,
   `max_cost_micro == None`.
4. Setup: none. Action: `serde_json::from_str::<SandboxPolicy>("\"off\"")` and `"\"Off\""`. Expectation: first is
   `Off`, second is an error (the wire form is lowercase snake case, and only it).
5. Setup: none. Action: `Origin::Agent { session, delegation: None }` round-trip. Expectation: JSON has
   `"kind":"agent"` and no `delegation` key.
6. Setup: `crates/dirigent-ui` builds. Action: `cargo check -p dirigent-ui --target wasm32-unknown-unknown`. Expectation:
   succeeds; `dirigent-ui` does not depend on `dirigent-sched` (`cargo tree -p dirigent-ui -i dirigent-sched` prints
   nothing).
7. Setup: layering check script (from P0). Action: run it. Expectation: no new edges; `dirigent-sched` depends only on
   types, drivers, store, git and diff.
8. [M] Break: change the default `sandbox` to `Off`. Expectation: test 3-style check in test 9 fails.
9. Setup: none. Action: `TaskDraft::default_sandbox()`. Expectation: `SandboxPolicy::Required`.

Model: Sonnet (protocol contract, shared crates).

## CO1 Store schema and audit log (Haiku; M; wave 1; needs CO0)

Creates:
- `crates/dirigent-store/migrations/<next>_orch.sql` (number taken from the highest existing migration at build time)
- `crates/dirigent-store/src/orch/mod.rs`, `crates/dirigent-store/src/orch/audit.rs`, `crates/dirigent-store/src/orch/rows.rs`
- `crates/dirigent-store/tests/orch_store.rs`

Modifies:
- `crates/dirigent-store/src/lib.rs` (`pub mod orch;`)
- `crates/dirigent-store/src/sessions.rs` (read and write the two new columns; no other change)

Store API used by CO8 and CO9: `OrchStore::set_task_state(id, state)`, `set_delegation_state(id, state)`, `list_active_runs() -> Vec<ActiveRun { session, task: Option<TaskId> }>`, `load_halt()`, `save_halt(engaged, by)`. `AuditAction` enum: `Created, Delegated, Asked, Answered, Dismissed, Defaulted, BudgetExceeded, Halted, Released, Approved, Rejected, SandboxDisabled, Failed, Interrupted` (D11 list plus `Released`, `Failed`, `Interrupted`).

Schema: `delegations(id PK, parent_session_id, child_session_id NULL, target_agent, prompt_hash, state, budget_json,
ask, sandbox, created_at, ended_at NULL)`; `tasks(id PK, project, title, prompt_hash, base_branch, state, budget_json,
ask, sandbox, created_at, updated_at)`; `task_runs(id PK, task_id FK, session_id NULL, worktree_path, branch,
base_commit, started_at, ended_at NULL, outcome NULL)`; `orch_audit(seq INTEGER PRIMARY KEY AUTOINCREMENT, at, actor_kind,
actor_id, action, subject_id, payload_json)` with triggers that reject `UPDATE` and `DELETE` on `orch_audit`; `orch_halt(id
= 1 CHECK, engaged, by, at)`; sessions gain `parent_session_id TEXT NULL` and `origin TEXT NOT NULL DEFAULT 'user'`.

`OrchAudit::record(&self, actor: Actor, action: AuditAction, subject: &str, payload: serde_json::Value) -> Result<u64,
StoreError>` rejects any payload key named `prompt`, `output`, `token`, `secret` or `password` with `StoreError::Rejected`.

Acceptance tests:
1. Setup: fresh temp database. Action: run migrations. Expectation: all tables and the two session columns exist
   (`PRAGMA table_info`).
2. Setup: migrated db. Action: `record` one row. Expectation: returns `seq == 1`; a second call returns `2`.
3. Setup: one audit row. Action: `UPDATE orch_audit SET action='x'`. Expectation: error containing `append-only`.
4. Setup: one audit row. Action: `DELETE FROM orch_audit`. Expectation: error containing `append-only`.
5. Setup: migrated db. Action: `record` with payload `{"prompt":"hi"}`. Expectation: `StoreError::Rejected`, zero rows
   added.
6. Setup: migrated db. Action: `orch_halt` insert with `id = 2`. Expectation: CHECK constraint error.
7. Setup: an existing session row created before the migration. Action: read it. Expectation: `origin == "user"`,
   `parent_session_id == None`.
8. Setup: a DB with P2 migrations only. Action: run migrations twice. Expectation: second run is a no-op, no error.
9. [M] Break: remove the `DELETE` trigger. Expectation: test 4 fails.

Model: Haiku.

## CO2 Ask-user: question dialog on Hermes and ACP (Sonnet; L; wave 1; needs CO0)

Creates:
- `crates/dirigent-drivers/src/ask/mod.rs` (`AskDialog`, `AskPolicyEngine`), `crates/dirigent-drivers/src/ask/policy.rs`,
  `crates/dirigent-drivers/src/ask/resolve.rs`
- `crates/dirigent-drivers/tests/ask_user.rs`
- `crates/dirigent-fake-hermes/tests/clarify_dialog.rs`

Modifies:
- `crates/dirigent-drivers/src/lib.rs` (`pub mod ask;`)
- `crates/dirigent-drivers/src/command.rs` (new `SessionCommand::AskDialog { request_id, questions }` variant; match
  arms in every driver file updated)
- `crates/dirigent-drivers/src/hermes/actor.rs` (route the `clarify` permission to an `AskDialog` event instead of
  refusing it; answer path replaces the `Unsupported` refusal on `AnswerQuestion`)
- `crates/dirigent-drivers/src/acp/actor.rs` (same mapping for ACP `agent_request` questions)
- `crates/dirigent-drivers/src/prime/commands.rs` (arm only, behaviour unchanged)

Behaviour: an agent question becomes an `AskDialog` with 1 to 4 `QuestionRequest`s. Each request has up to 6
`QuestionOption`s and an optional free-text answer. The driver waits for `AnswerQuestion` or for a dismissal. A dismissal
yields `QuestionResolution::Dismissed`, which is returned to the agent as an explicit "no answer" result (never an
error and never an empty string). `AskPolicyEngine::decide(policy, request) -> AskDecision` returns `Dialog`, `Refuse`
(for `FailClosed`), or `Default(option)` (for `AutoDefault`, only when the request carries an explicit default; without
one the decision is `Refuse`). `AutoDefault` decisions are reported with `QuestionResolution::Defaulted`.

Acceptance tests:
1. Setup: `FakeHermes` scenario with one clarify question with two options. Action: start a session, let the scenario
   ask. Expectation: exactly one `SessionCommand::AskDialog` event with one request and two options.
2. Setup: as test 1. Action: send `AnswerQuestion` with option 2. Expectation: the scenario receives option 2 as the
   answer string, the transcript holds `QuestionResolution::Answered`.
3. Setup: as test 1. Action: send a dismissal. Expectation: the scenario receives the literal no-answer result
   `{"status":"dismissed"}`; the transcript holds `Dismissed`; the session stays alive.
4. Setup: `AskPolicy::FailClosed`, the same question. Action: `decide`. Expectation: `AskDecision::Refuse`, no dialog event
   emitted.
5. Setup: `AskPolicy::AutoDefault`, a question without a default. Action: `decide`. Expectation: `Refuse`.
6. Setup: `AskPolicy::AutoDefault`, a question with default option 1. Action: `decide`. Expectation:
   `Default(option 1)`; the audit payload written by the caller contains `"kind":"defaulted"` and no question text.
7. Setup: ACP fake agent that asks through `agent_request`. Action: answer with option 1. Expectation: same as test 2
   for the ACP path (`crates/dirigent-drivers/tests/ask_user.rs`).
8. Setup: a question with 7 options. Action: build the `AskDialog`. Expectation: error `TooManyOptions { max: 6, got: 7 }`.
9. Setup: a question with 5 requests. Action: build. Expectation: error `TooManyQuestions { max: 4, got: 5 }`.
10. [M] Break: map `Dismissed` to an empty string in `resolve.rs`. Expectation: test 3 fails.

Model: Sonnet (protocol and concurrency: the driver waits on a reply channel).

## CO3 Delegation service and progress forwarding (Sonnet; L; wave 2; needs CO1, CO2)

Creates:
- `crates/dirigent-sched/src/delegation/service.rs` (`DelegationService`, `start`, `stop`, `progress`) and the trait `HaltCheck { fn is_engaged(&self) -> bool; }` (CO8 implements it; CO3 tests use a fake)
- `crates/dirigent-sched/src/delegation/forward.rs` (child event subscription, `DelegationProgress` publication)
- `crates/dirigent-sched/src/delegation/guard.rs` (ancestor and depth checks)
- `crates/dirigent-sched/src/spawn.rs` (the `SessionSpawner` trait with `spawn`, `stop`, `subscribe` and `answer(&self, id: SessionId, request: QuestionId, resolution: QuestionResolution) -> Result<(), SpawnError>` (answer is used by CO9); types `SessionSpec`, `StopReason::{User, Budget, Halt}`, `SpawnError`)
- `crates/dirigent-sched/tests/delegation.rs`
- `crates/dirigent-sched/tests/support/fake_spawner.rs`

Modifies:
- `crates/dirigent-sched/src/delegation/mod.rs` (re-exports only; CO0 created the file)
- `crates/dirigent-sched/src/lib.rs` (`pub mod spawn;` added; CO0 declared the others)

Behaviour: `start` checks the halt flag (CO8 interface, a trait `HaltCheck` with `is_engaged`; CO3 uses a fake in
tests), checks `guard::check(parent_chain, target)` (refuses delegation to an ancestor and caps depth at 3, error
`DelegationError::TooDeep` or `Cycle`), inserts a `delegations` row in state `running`, writes audit `delegated`, then
calls `SessionSpawner::spawn(SessionSpec { origin: Agent{..}, parent, budget, ask, sandbox, prompt, target })`.
The child's events are subscribed through `SessionSpawner::subscribe`. Each child status change (turn finished, message,
state change) produces one `OrchEvent::DelegationProgress` with a bounded excerpt (max 240 characters, passed through
the existing redaction). The parent receives exactly one summary item per delegation, written when the delegation ends
(`done`, `failed`, `stopped`, `budget_exceeded`). `stop` calls `SessionSpawner::stop` with `StopReason::User`, `StopReason::Budget` or `StopReason::Halt` (the enum is declared here with all three variants). Dispatch, not progress, is the latency target: spawn is requested without awaiting the child's
first turn.

Acceptance tests:
1. Setup: fake spawner, parent id P, target agent A. Action: `start`. Expectation: `spawn` called once with
   `origin == Agent{session: P, delegation: Some(id)}`; returns `DelegationId`; one `delegated` audit row.
2. Setup: as test 1. Action: fake child emits three status changes. Expectation: three `DelegationProgress` events with
   `turns` increasing; no event for the parent transcript before the end.
3. Setup: child emits a 1,000-character message. Action: forward. Expectation: `last_message_excerpt` is at most 240
   characters and contains no value matching the redaction patterns from `dirigent-store`.
4. Setup: child ends with `done`. Action: wait. Expectation: exactly one parent summary item with `outcome == done`.
5. Setup: `start` with target equal to an ancestor of P. Action: call. Expectation: `DelegationError::Cycle`; no spawn.
6. Setup: parent chain of depth 3. Action: `start`. Expectation: `DelegationError::TooDeep { max: 3 }`; no spawn.
7. Setup: halt engaged in the fake `HaltCheck`. Action: `start`. Expectation: `DelegationError::Halted`; no spawn.
8. Setup: running delegation. Action: `stop` by `Actor::Session(child)`. Expectation: `DelegationError::Forbidden`
   (agents cannot stop what they did not create). Action again with `Actor::User`: `Ok`, spawner received
   `StopReason::User`.
9. Setup: spawn returns `SpawnError::Sandbox(Unavailable)`. Action: `start`. Expectation: delegation row in state
   `failed`, audit `failed` with the error code, and the error is returned, not swallowed.
10. [M] Break: skip the cycle check in `guard.rs`. Expectation: test 5 fails.

Model: Sonnet (concurrency: event subscription lifetime, cancellation on stop).

## CO4 Budget ledger (Haiku; M; wave 2; needs CO1)

Creates:
- `crates/dirigent-sched/src/budget.rs` (CO0 created a skeleton; this task fills it)
- `crates/dirigent-sched/tests/budget.rs`

Modifies: none outside its file (CO0 declared the module).

Behaviour: `BudgetLedger::charge(run: RunKey, usage: UsageDelta) -> BudgetVerdict` where `UsageDelta { turns: u32,
cost_micro: Option<u64>, elapsed: Duration }` and `BudgetVerdict::{Ok, Exceeded(BudgetDimension)}`. `BudgetDimension` is
`Runtime`, `Turns` or `Cost`. Runtime is measured with the injected `Clock` (no `Instant::now()` in code paths under test).
Cost is checked only when `max_cost_micro` is set and the driver reported cost; if the driver reported no cost the verdict
never says `Cost` and the ledger records `cost_unknown = true` for the run (surfaced in the UI, not an error). Ledger state
is kept in memory and written through to the `task_runs` / `delegations` row (CO1) on every change.

Acceptance tests:
1. Setup: budget 40 turns. Action: charge 40 turns in one delta. Expectation: `Ok`. Charge one more: `Exceeded(Turns)`.
2. Setup: runtime budget 1800 s, fake clock. Action: advance the clock by 1800 s then charge zero. Expectation:
   `Exceeded(Runtime)` (exactly at the limit counts as exceeded).
3. Setup: cost budget 1000 micro. Action: charge cost 999, then 2. Expectation: `Ok`, then `Exceeded(Cost)`.
4. Setup: no cost budget, driver reports no cost. Action: charge turns only. Expectation: `Ok`; ledger reports
   `cost_unknown == true`.
5. Setup: two runs. Action: charge run A to exhaustion. Expectation: run B unaffected (`Ok`).
6. Setup: ledger with persistence. Action: charge, drop the ledger, rebuild from the store. Expectation: turn count
   and elapsed are restored.
7. Setup: `Clock` returns a time earlier than the start. Action: charge. Expectation: elapsed is zero, no panic.
8. [M] Break: use `>` instead of `>=` for runtime. Expectation: test 2 fails.

Model: Haiku.
