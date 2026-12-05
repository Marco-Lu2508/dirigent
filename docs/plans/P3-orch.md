# P3 orchestration: delegation, agent-to-agent sessions, tasks, ask-user

Scope: MA-02 (delegation), MA-03 (agent-created sessions), MA-04 (tasks), MA-08 (ask-user). MA-01 activity view, MA-05
automations, MA-06 personal agent and MA-07 heartbeats share the same scheduler and kill switch but are planned elsewhere
in phase 3. Task files: [P3-orch-tasks-1.md](P3-orch-tasks-1.md) (CO0-CO4), [P3-orch-tasks-2.md](P3-orch-tasks-2.md)
(CO5-CO7), [P3-orch-tasks-3.md](P3-orch-tasks-3.md) (CO8-CO9), [P3-orch-tasks-4.md](P3-orch-tasks-4.md) (CO10-CO12),
[P3-orch-tasks-5.md](P3-orch-tasks-5.md) (CO13, task table, waves, file ownership, open questions). Model of format: [P2-git.md](P2-git.md) and [P2-git-tasks-1.md](P2-git-tasks-1.md).
Dependencies on phase 2 are cited by task id: worktrees GIT12, worktree routes GIT22, merge engine GIT4, git service GIT18.

## 1. Findings from the code (paths checked in this worktree)

- `docs/FEATURES.md:61-67,93`: MA-02 needs a Codex sub-task reporting into a Claude Code parent; MA-03 needs
  attributable, stoppable agent-created sessions; MA-04 needs changes that never touch the main worktree before approval;
  MA-08 needs answers that reach the agent and a clean "no answer" on dismiss.
- `docs/ARCHITECTURE.md:2` (crate table): `dirigent-sched` owns "automations, tasks (kanban), personal agent timeline,
  heartbeats" and may depend on drivers and store. The UI never imports server crates. Drivers never touch the store.
- `docs/ARCHITECTURE.md:112-124` (section 7): render a 10,000-line diff < 100 ms; session list with 10,000 entries at
  60 fps; added latency from agent token to screen p95 < 16 ms; server idle RSS < 60 MB.
- `crates/dirigent-drivers/src/command.rs:73`: `SessionCommand::AnswerQuestion { request_id, answer, reply }` already
  exists. Its category at `command.rs:138` is `"questions"`.
- `crates/dirigent-types/src/transcript/extra.rs:81,91,107,121`: `QuestionOption`, `QuestionKind`, `QuestionResolution`,
  `QuestionRequest` already exist as transcript types.
- `crates/dirigent-protocol/src/api/conversation.rs:240`: `QuestionAnswerRequest` is the wire body for answers.
- `crates/dirigent-server/src/passthrough.rs:124`: the server forwards answers via `dispatch(... SessionCommand::AnswerQuestion)`.
- `crates/dirigent-fake-hermes/tests/hermes_contract.rs:209` (comment): the Hermes driver has no question dialog and
  refuses `AnswerQuestion` as `Unsupported`. The Hermes elicitation path (`clarify` permission) is therefore not wired to
  a user dialog today. CO2 fixes this. `crates/dirigent-drivers/src/hermes/actor.rs:214` and
  `crates/dirigent-drivers/src/acp/actor.rs:109` both route `AnswerQuestion` in their match arms.
- `crates/dirigent-drivers/src/lib.rs:104` and `crates/dirigent-drivers/src/request.rs`: `AgentDriver::agent_request` is the
  existing seam for agent-owned state (used by Prime and Hermes admin). Orchestration does not use it; it uses sessions.
- `crates/dirigent-drivers/src/sandbox/manager.rs:50`: `SandboxManager<E: Engine, C: Clock>` keeps one container per
  workspace (P1 sandbox). `sandbox/mod.rs:3` says the engine is reached only through the trait, never the host socket.
- `crates/dirigent-server/src/queue.rs`, `sessions.rs`, `hub.rs`, `ws.rs`, `lifecycle.rs`: session creation, the command
  queue, the WebSocket hub and session stop live here. Exact signatures are deepened in the tasks (see section 8).
- Reference projects: codeg (`/opt/data/projects/reference/codeg`) has a task/kanban board; prime-agent
  (`/opt/data/projects/reference/prime-agent`) has RLM children and goals. Both are behavioural references only.
  Nothing is translated, so no third-party header is required.

## 2. Decisions

D1 Delegation is a child session, not a nested call inside the parent driver. The child is a normal session with
`parent_session_id` and `delegation_id` columns. Rejected: an in-process sub-agent call inside one driver. It is opaque to
the user, cannot be stopped separately, and ties two agents to one process lifetime.

D2 Progress streams into the parent through the existing event hub. The delegation service subscribes to the child's
session events and publishes a `DelegationProgress` item (status, last message, turn count) on the parent's event stream.
Parent transcript gets one summary item per delegation; the full child transcript stays in the child. Rejected: copying every child event into the parent (doubles the 16 ms path, bloats transcripts) and polling.

D3 Agent-created sessions (MA-03) use the same creation path as user sessions, with `origin = Agent{session_id,
delegation_id}`. They appear in the session list with an "agent" badge and have a stop button. The user can always stop them;
an agent cannot stop a session it did not create. Rejected: hidden child sessions. Requirement: "visible, attributable, stoppable".

D4 `dirigent-sched` owns delegation and tasks state. It depends on drivers and store only. The session creation and stop
calls are injected as a `SessionSpawner` trait implemented by `dirigent-server`. This keeps `dirigent-sched` free of axum and
keeps the layering rule. Rejected: `dirigent-sched` calling server code, which would invert the dependency graph.

D5 A task (MA-04) runs in a worktree created by GIT12 `worktree_add` under `DIRIGENT_HOME/tasks/<task_id>/` on a branch
`dirigent/task/<task_id>` based on the target branch recorded at task creation. The agent's cwd is that worktree. The main
worktree is not written to by any step before approval. Rejected: running in the main worktree with a dedicated branch
(one stray write breaks the MA-04 acceptance test) and copying the repository (slow for large repos, loses history).

D6 Approval is a merge through the GIT4 merge engine into the target branch, run by an explicit user action only. Before
approval the review view shows the diff from `dirigent-diff` against the recorded base commit. Reject deletes the worktree
and the branch after the user confirms. Rejected: auto-merge on success.

D7 Tasks are unattended. Any question from the agent during a task goes through the ask-user policy of D9 and never waits
for a human. Default policy for tasks is `fail_closed`: the task moves to `needs_input`, the agent gets "no answer", and the
user can answer later and resume. Rejected: blocking the run indefinitely (it holds a worktree and a sandbox forever).

D8 Budgets and kill switch. Every delegation and task has `max_runtime` (default 30 min), `max_turns` (default 40), and an
optional `max_cost` in driver-reported units when the driver reports usage. Exceeding any budget stops the session and records
`budget_exceeded`. A global kill switch (`orch.halt`) stops all orchestration sessions, refuses new delegations and task runs,
and leaves worktrees intact for inspection. It is an admin-only command and a visible banner in the UI. Rejected: per-session
stop only (a runaway parent can spawn faster than a user can stop children).

D9 Ask-user (MA-08) generalises the existing question path. A `QuestionDialog` carries 1 to 4 `QuestionRequest`s (reusing
the transcript types of D-findings above), each with up to 6 `QuestionOption`s and an optional free-text answer. Dismiss
produces `QuestionResolution` as "dismissed", which the agent receives as an explicit "no answer" result. Policy per
session: `ask_user` (default for interactive sessions), `fail_closed` (default for tasks and delegations), `auto_default`
(only when the question carries an explicit default, recorded in audit). Rejected: free-form chat as the answer channel
(ambiguous, cannot be dismissed cleanly).

D10 Sandbox. A task or delegation runs through the P1 `SandboxManager` when a container engine is available. Default
`sandbox = required` for tasks: if no engine is available, the task is refused with an actionable error. The user may
set `sandbox = off` per task after a confirmation; that choice is audited. Rejected: silent fallback to the host, which
would give an unattended agent the user's full rights without a visible decision.

D11 Audit trail. An append-only `orch_audit` table in `dirigent-store` records: created, delegated, asked, answered,
dismissed, budget_exceeded, halted, approved, rejected, sandbox_disabled. Each row carries actor (user or session id),
time, and a payload with no secrets (the prompt text is stored as a hash plus the transcript link). Rejected: logging only
to files (not queryable from the UI, lost on rotation).

D12 Forge seam (for P4 FORGE-01). Task creation goes through a `TaskSource` trait with a single method
`fn pickup(&self, since: Watermark) -> Result<Vec<TaskDraft>, SourceError>`. CO9 implements `ManualSource` only. P4 adds
`ForgeSource` implementations behind the same trait. Auto-pickup is off by default and needs an explicit per-project opt-in.
The seam is documented in CO9 and tested with a fake source. Rejected: forge-specific code paths inside the kanban service.

## 3. Crate and module layout

| Crate | New or changed | Content |
|---|---|---|
| `dirigent-types` | changed (CO0) | `orch.rs`: `DelegationId`, `TaskId`, `TaskState`, `TaskBudget`, `AskPolicy`, `SandboxPolicy`, `Origin`, `OrchEvent` |
| `dirigent-protocol` | changed (CO0) | `api/orch.rs`, `routes/orch.rs` (style of `routes/git.rs` from GIT0) |
| `dirigent-store` | changed (CO1) | migration `orch_*`: `delegations`, `tasks`, `task_runs`, `orch_audit`, columns `parent_session_id`, `origin` on sessions |
| `dirigent-drivers` | changed (CO2) | question dialog plumbing in `hermes/actor.rs`, `acp/actor.rs`; `command.rs` gets `AskDialog` variant |
| `dirigent-sched` | changed (CO3-CO6, CO8, CO9) | `delegation/`, `tasks/` (state machine, runner, review), `budget.rs`, `halt.rs`, `source.rs` |
| `dirigent-server` | changed (CO3, CO6, CO7) | `SessionSpawner` impl in `orch_spawner.rs`, route handlers in `orch_routes.rs` |
| `dirigent-ui` | changed (CO10, CO11) | `tasks/` board, `delegation.rs` progress card, `question.rs` dialog |
| `dirigent-bench` | changed (CO12) | `orch_bench.rs`: dispatch latency and progress-to-screen latency |

Layering: `dirigent-sched` depends on `dirigent-types`, `dirigent-drivers`, `dirigent-store`, `dirigent-git`, `dirigent-diff`
only. `dirigent-server` implements `SessionSpawner` and the `GitService` calls. No cycles.

## 4. Public API (signatures, final names fixed in CO0)

```rust
// dirigent-sched::delegation
pub struct DelegationRequest { pub parent: SessionId, pub target: AgentRef, pub prompt: String, pub budget: TaskBudget, pub ask: AskPolicy, pub sandbox: SandboxPolicy }
pub struct DelegationService<S: SessionSpawner, C: Clock> { /* store, spawner, halt, clock */ }
impl<S: SessionSpawner, C: Clock> DelegationService<S, C> {
    pub async fn start(&self, req: DelegationRequest) -> Result<DelegationId, OrchError>;
    pub async fn stop(&self, id: DelegationId, by: Actor) -> Result<(), OrchError>;
    pub async fn progress(&self, id: DelegationId) -> Result<DelegationProgress, OrchError>;
}

// dirigent-sched::tasks
pub struct TaskService<G: GitPort, S: SessionSpawner, C: Clock> { /* ... */ }
impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    pub async fn create(&self, draft: TaskDraft, by: Actor) -> Result<TaskId, OrchError>;
    pub async fn run(&self, id: TaskId, by: Actor) -> Result<TaskRunId, OrchError>;
    pub async fn approve(&self, id: TaskId, by: Actor) -> Result<MergeOutcome, OrchError>; // only user actor
    pub async fn reject(&self, id: TaskId, by: Actor) -> Result<(), OrchError>;
    pub async fn answer(&self, id: TaskId, request: RequestId, answer: QuestionResolution, by: Actor) -> Result<(), OrchError>;
}

// dirigent-sched::source
pub trait TaskSource: Send + Sync {
    fn name(&self) -> &'static str;
    fn pickup(&self, since: Watermark) -> Result<Vec<TaskDraft>, SourceError>;
}

// dirigent-sched::halt
pub struct Halt { /* AtomicBool + store row */ }
impl Halt { pub fn engage(&self, by: Actor) -> Result<(), OrchError>; pub fn release(&self, by: Actor) -> Result<(), OrchError>; pub fn is_engaged(&self) -> bool; }

// dirigent-server
#[async_trait] pub trait SessionSpawner: Send + Sync {
    async fn spawn(&self, spec: SessionSpec) -> Result<SessionId, SpawnError>;
    async fn stop(&self, id: SessionId, reason: StopReason) -> Result<(), SpawnError>;
    fn subscribe(&self, id: SessionId) -> EventStream;
}
```

`OrchError` is a `thiserror` enum in `dirigent-sched`. `Actor` is `User(UserId) | Session(SessionId)`. Only `Actor::User` may call
`approve`, `reject`, `halt.release`, or change a sandbox policy to `off`.

## 5. Task state machine

States: `draft -> queued -> running -> review`, with `running -> needs_input -> running`, `running -> failed`,
`running -> budget_exceeded`, `review -> approved | rejected`, any non-terminal state `-> cancelled` (user only).
Transitions are validated in one function `fn transition(from, event) -> Result<TaskState, OrchError>` so the table is tested
exhaustively (CO5). `approved`, `rejected`, `cancelled` are terminal. A halt moves running tasks to `halted`, a state that
allows `queued` only after the user releases the halt.

## 6. Routes

Style of `crates/dirigent-protocol/src/routes/git.rs` (GIT0): typed POST bodies, idempotency key on every mutating route.

| Method | Path | Body or response |
|---|---|---|
| POST | `/api/v1/delegations` | `DelegationRequest` -> `DelegationId` |
| POST | `/api/v1/delegations/{id}/stop` | empty -> 204 |
| GET | `/api/v1/tasks?project=` | `Vec<TaskSummary>` |
| POST | `/api/v1/tasks` | `TaskDraft` -> `TaskId` |
| POST | `/api/v1/tasks/{id}/run` | empty -> `TaskRunId` |
| GET | `/api/v1/tasks/{id}/diff` | `DiffSummary` (dirigent-diff) |
| POST | `/api/v1/tasks/{id}/approve` | `MergeOutcome` |
| POST | `/api/v1/tasks/{id}/reject` | empty -> 204 |
| POST | `/api/v1/tasks/{id}/answer` | `QuestionAnswerRequest` (existing type) |
| POST | `/api/v1/orch/halt` | `{engaged: bool}` (admin) |

Events on the WebSocket hub: `OrchEvent::{DelegationProgress, TaskState, QuestionAsked, QuestionResolved, Halted}`.

## 7. Security rules

- Paths: task worktrees are created only under `DIRIGENT_HOME/tasks/`; the target path is canonicalised and must be inside
  that directory before any delete. Reject path traversal in `TaskDraft.title` slugs (reuse the GIT12 slug table).
- Symlinks: worktree removal never follows symlinks; the cleanup test plants a symlink to a directory outside the root.
- Secrets: the task prompt and agent output are never written to audit payloads, only hashes. Logs redact tokens with the
  existing redaction in `dirigent-store`.
- Injection: branch names and commit messages built from task fields go through `git` argv arrays, never a shell.
- SSRF: none in P3. `TaskSource` implementations in P4 must use an allow-list of forge hosts.
- Authorisation: approve, reject, halt release and sandbox `off` require `Actor::User` and the existing session auth (CSRF
  token on POST, per `dirigent-server/src/auth.rs`). Agents never receive these routes.
- Network-exposed routes: all `/api/v1/orch/*` routes sit behind the same auth and rate limit as the rest of the API; no
  unauthenticated endpoint is added.
- No JavaScript or npm package. The UI remains Leptos/WASM.

## 8. Budgets and how they are measured

| Path | Budget | Measured by |
|---|---|---|
| Delegation dispatch, request to child session spawned | < 150 ms p95 | `dirigent-bench` `orch_bench::dispatch` (CO12) |
| Child progress event to parent card, p95 | < 16 ms | `orch_bench::progress_path` (CO12) |
| Task board with 1,000 tasks | 60 fps scrolling | UI test in CO10 with fixture |
| Review diff of 10,000 lines | < 100 ms | existing `dirigent-diff` bench, reused |
| Halt engaged to all sessions stopped | < 2 s for 50 sessions | CO8 test with fake agents |

Benchmarks run on the 4-core, 8 GB machine of ARCHITECTURE section 7; CI fails on a regression above 10 %.

## 9. Risks

- Hermes elicitation is currently `Unsupported` (see section 1). CO2 is on the critical path for MA-08 and for any Hermes task.
- Sandbox availability varies; `sandbox = required` makes tasks fail on hosts without an engine. This is intended, and the
  error text must say how to enable it.
- Parent-child event forwarding can loop if a child delegates back to the parent. CO3 rejects delegation to an ancestor and
  caps depth at 3.
- Worktree cleanup after crash: CO6 records the worktree path in `task_runs` before creation, so a restart can reconcile.
- Budget accuracy depends on driver-reported usage; drivers without usage reporting rely on `max_runtime` and `max_turns` only.

## 10. Open product questions

See the numbered list at the end of [P3-orch-tasks-5.md](P3-orch-tasks-5.md#open-product-questions).
