# Prime Agent to Dirigent: event mapping and proposed contract additions

> **Contract names:** [P1-contracts.md](P1-contracts.md) (with [part 2](P1-contracts-2.md)) is authoritative for every shared type, variant, field, route, error code and migration number; where this plan differs, the contract wins.

Companion to [P1-prime.md](P1-prime.md), section (c). Prime wire names are explained in
[P1-prime-protocol.md](P1-prime-protocol.md). Only the P0 contract exists today:
- `SessionEventKind` and `TranscriptItem` in `crates/dirigent-types`;
- `SessionCommand` and `AgentDriver` in `crates/dirigent-drivers/src/lib.rs`.

Everything in section 3 is a **proposal**. It is not applied, and builders may not apply it until task P1-PR0 is
approved and merged.

## 1. Ground rules

- **Pure mapping.** Mapping is a pure layer (`dirigent_prime::map`, no I/O). It takes one decoded frame plus
  per-session `MapState` and returns `Vec<SessionEventKind>`. Every row below becomes a unit test that feeds a
  recorded fixture.
- **Stable ids.** Ids are deterministic strings, so a re-attach never duplicates items:
  - Messages: `prime:<sessionId>:m<n>`, where `n` counts assistant messages per session. Content block `k` of message
    `n` becomes `…:m<n>.<k>`.
  - Tool calls keep Prime's `toolCallId`. User bash runs use `bash:<runId>`.
- **The driver contract still holds** (`lib.rs:7-17`):
  - The `Starting` → `Idle` handshake comes first.
  - A turn ends with `TurnEnded` then `Idle`.
  - A failure is `Notice(Error)` then `Failed`.
  - `Close` gives `Closed` then end of stream.
  - Queued agent events are drained before `TurnEnded`.

## 2. Mapping with P0 types (no contract change needed)

| Prime (frame / event) | Dirigent `SessionEventKind` | Rule |
|---|---|---|
| driver start, `create` (or `create {sessionPath}`) + `attach` succeed | `StateChanged(Starting)`, then `StateChanged(Idle)` | `Running` instead of `Idle` when `snapshot.summary.isStreaming` |
| `create` refused (`errorInfo` such as `missing_session_cwd`) | `ItemAdded(Notice{Error, error})`, `StateChanged(Failed{reason})`, end | `start_session` itself returns `Err` only for "daemon not reachable / binary missing / protocol ≠ 7" |
| our `prompt` answered `success:true` | `ItemAdded(UserMessage{id, text})`, `StateChanged(Running)`; `accepted` ← `Ok` | text is pushed onto the "own prompt" FIFO |
| our `prompt` answered `success:false` | `accepted` ← `Err(DriverError::Protocol(error))`, no items | |
| `message_start` role `user`, text = head of the own-prompt FIFO | nothing (pop the FIFO) | echo of our own prompt |
| `message_start` role `user`, any other text | `ItemAdded(UserMessage)` | heartbeat fire, another client, queued input |
| `agent_start` while not `Running` | `StateChanged(Running)` | agent-initiated turn (goal or autonomy continuation, heartbeat, post-compaction) |
| `message_update` assistant, `text_delta` | `AgentMessageChunk{id: …m<n>.<contentIndex>, text: delta}` | |
| `message_update` assistant, `thinking_delta` | `ThoughtChunk{id, text}` | |
| `message_update` without `assistantMessageEvent`, and `message_end` | chunk = full block text minus the text already emitted for that block | handles the scripted engine and missed deltas; a non-prefix change is logged and ignored |
| `message_update` `toolcall_*` | nothing | the tool appears at `tool_execution_start`, as in Prime's ACP adapter (`pa-daemon/src/acp/wire_events.rs:86-162`) |
| `message_end` assistant with `errorMessage` | `ItemAdded(Notice{Error, errorMessage})` | stop reason remembered for the turn |
| `tool_execution_start {toolCallId, toolName, args}` | `ItemAdded(ToolCall{id, title, kind, status: InProgress, raw_input: Some(args)})` | kind as in `pa-daemon/src/acp/types.rs:88-99`: `python_repl`/`python`/`ipython`/`bash` → `Execute`, `read` → `Read`, `edit`/`write` → `Edit`, else `Other`. Title is `args.command`, `args.path` or the tool name, at most 120 chars |
| `tool_execution_update {partialResult}` | `ToolCallUpdated{content: [Text]}` | text extracted from result blocks; capped at 64 KiB |
| `tool_execution_end {result, isError}` | `ToolCallUpdated{status: Completed or Failed, content}` | |
| `message_start/end` role `toolResult` | nothing live | used only for snapshot catch-up |
| `bash_start {runId, command}` / `bash_output {chunk}` / `bash_end {exitCode, cancelled}` | `ItemAdded(ToolCall{id: bash:<runId>, kind: Execute})`, `ToolCallUpdated(content)`, `ToolCallUpdated(status)` | exit code ≠ 0 or cancelled → `Failed`; output tail capped at 64 KiB (same treatment as `wire_events.rs:192-249`) |
| `auto_retry_start` / `auto_retry_end {success:false}` | `ItemAdded(Notice{Warning, "retry n/m in d ms: error"})` / `Notice{Error, finalError}` | |
| `agent_end {aborted}` | drain, `TurnEnded{stop_reason}`, `StateChanged(Idle)` | `aborted` → `Cancelled`. Otherwise the last assistant `stopReason`: `stop`/`toolUse` → `EndTurn`, `length` → `MaxTokens`, `error` → `Other("error")`, `aborted` → `Cancelled` |
| `session_closed {reason: killed or completed}` | `StateChanged(Closed)`, `Closed`, end | |
| `session_binding`, `session_replaced`, `session_closed {replaced or update}`, `daemon_closing`, socket EOF | `ItemAdded(Notice{Warning, "Prime session reconnecting"})`, then re-attach (section 2.2) | after 60 s without success: `Notice(Error)` + `Failed{reason}` |
| Dirigent `Cancel` | `abort`; the turn's `agent_end {aborted:true}` gives `TurnEnded{Cancelled}` | |
| Dirigent `Close` | `kill`, then `Closed` | the session file stays resumable (section 2.3) |
| Dirigent `AnswerPermission` | ignored with a debug log | Prime has no permission requests |

### 2.1 Capabilities reported by `SessionHandle`

| Flag | Value |
|---|---|
| `load_session` | true |
| `image_prompts` | true |
| `embedded_context` | false |
| `cancel` | true |
| `steer` | true |
| `set_model` | true when `serverCapabilities` contains `model_catalog`. It stays unusable until the contract has `SetModel` (section 3) |

### 2.2 Re-attach and snapshot catch-up (no replay exists)

1. `MapState` records `last_folded_ms`, the `timestamp` of the last message it folded (taken from
   `message_end`/`turn_end`). It also records `cursor {generation, sequence}` from each `meta`.
2. Re-attach sends `resumeCursor`. If `replay.status == "complete"`, nothing was missed and live events continue.
3. Otherwise the snapshot `messages` are used: windowed, last 512.
   - **Overlap** (the oldest snapshot message has `timestamp ≤ last_folded_ms`): emit complete items for every
     message newer than `last_folded_ms`, mapped as below. No chunks are emitted here.
   - **No overlap** (or no cursor): emit the proposed `TranscriptReplaced{items}` (section 3). Until that exists,
     emit a `Notice{Warning, "N earlier Prime messages are not shown"}` and append the window.
4. Snapshot message mapping:
   - `user` → `UserMessage`;
   - `assistant` blocks: `text` → `AgentMessage`, `thinking` → `Thought`, `toolCall` → `ToolCall{Pending}`;
   - `toolResult` → `ToolCallUpdated{Completed or Failed, content}`;
   - `bashExecution` → `ToolCall{Execute, Completed}`;
   - `custom` with `display:true` → `AgentNote` (proposal) or `Notice{Info}` today;
   - `compactionSummary` → `Compaction` (proposal) or `Notice{Info}` today;
   - `branchSummary` → `AgentNote`;
   - an unknown role is skipped and counted in a debug log.
5. If `summary.isStreaming`, emit `StateChanged(Running)`. The next `message_update` carries the full partial message,
   so the diff rule recovers the missing text.
6. **Parse per message.** Each message is decoded separately; a message that fails to decode becomes a
   `Notice{Warning}` and does not drop the frame.

### 2.3 Resume and adoption

**Resume.** `resume_session` (proposal) tries the steps in order:
1. attach to the bound `activeSessionId`;
2. on "unknown session", call `create {sessionPath: binding.session_file, config.cwd}`;
3. on `session_already_active {activeSessionId}`, attach to that id.

**Adoption.** A session started elsewhere (Prime TUI, another client) and seen in the roster can be **adopted**: the
server creates a Dirigent session with a binding to the roster row's `summary.id`/`sessionFile`, and the driver
attaches (same algorithm, initial `TranscriptReplaced`).

### 2.4 Mapping that needs the proposal (interim P0 fallback in brackets)

| Prime | Proposed Dirigent event |
|---|---|
| `goal_update {goal}`; `snapshot.state.goal` on attach | `GoalUpdated(Some(GoalInfo))`, or `None` when `status == idle` and there is no objective [`Notice{Info}` with the status] |
| custom row `autonomous_status` (`details` = `AgentAutonomousStatus`) | `AutonomyUpdated(AutonomyInfo)` plus `ItemAdded(AgentNote{kind, text})` [`Notice{Info}`] |
| custom rows with `display:true` (`session_slash_command`, `session_slash_command_result`, `goal_context`, inbox notices), `ipython_sent_agent_message` | `ItemAdded(AgentNote{kind: customType, text})`; the UI collapses `goal_context` [`Notice{Info}`] |
| `rlm_child_update {child}`; `get_rlm_children` rows after each attach | `SubagentUpserted(SubagentInfo)`, with status mapped 1:1 (`done`/`error`/`cancelled`/`running`) [none] |
| `delete_rlm_subagent` succeeded | `SubagentRemoved{id}` |
| `compaction_start {reason}` / `compaction_end` | `CompactionStarted{reason}` / `CompactionEnded(CompactionInfo)`. `aborted` → `Aborted`; `errorMessage` → `Failed{error, will_retry}`; otherwise `Done{summary}` [`Notice{Info}` with the summary length] |
| `refine` accepted / `refine_complete {result}` / `refine_failed {error}` | `RefinementUpdated{Running}` / `{Complete, summary, applied_edits}` / `{Failed, error}` |
| `set_model` or `set_thinking_level` succeeded, `thinking_level_changed`, `snapshot.state.model` / `thinkingLevel` / `availableThinkingLevels` | `ModelChanged(ModelSelection)` |
| `heartbeat_set`, `heartbeat_update` or `heartbeat_get` answers; `heartbeats_changed` (then re-read with `heartbeat_get`) | `HeartbeatUpdated(Option<HeartbeatInfo>)`; plus `AgentEvent{HeartbeatsChanged}` |
| `roster_subscribe` snapshot / `roster_update` | `AgentEvent{RosterUpdated{changed, removed, resync}}` |
| `model_catalog_changed` | `AgentEvent{ModelCatalogChanged}` |
| `daemon_hello` / connection lost | `AgentEvent{Status}` |

## 3. PROPOSAL: contract additions (not applied; approval needed as task P1-PR0)

Design rules for the proposal:
- **Additive only.** New variants and fields only, all `#[serde(default)]`, so P0 event logs still deserialize.
- **Typed.** Every UI-facing payload is a typed struct in `dirigent-types`, which stays wasm-safe.
- **Generic where it can be.** Names are generic where other agents have the concept: compaction, model and reasoning,
  goals, sub-agents. Prime-only data sits in the same typed structs, and no raw JSON reaches the UI.

### 3.1 `dirigent-types`: new `SessionEventKind` variants (`event.rs`)

```rust
AgentBound(AgentBinding),                       // driver's re-attach handle; server stores the latest per session
TranscriptReplaced { items: Vec<TranscriptItem> }, // reducer replaces all items (re-attach without overlap)
CompactionStarted { reason: CompactionReason },
CompactionEnded(CompactionInfo),                // reducer appends TranscriptItem::Compaction
ModelChanged(ModelSelection),
GoalUpdated(Option<GoalInfo>),                  // None = cleared
AutonomyUpdated(AutonomyInfo),
SubagentUpserted(SubagentInfo),                 // tree via parent_id; upsert by id
SubagentRemoved { id: String },
RefinementUpdated(RefinementInfo),
HeartbeatUpdated(Option<HeartbeatInfo>),        // the session's own heartbeat; None = none
```

### 3.2 `dirigent-types`: payload types (new module `extras.rs`; all `Debug, Clone, PartialEq, Eq, Serialize, Deserialize`)

```rust
pub struct AgentBinding { pub protocol: AgentProtocol, pub handle: String, pub agent_session_id: Option<String>,
    pub resume_path: Option<String>, pub cursor: Option<String> }     // Prime: activeSessionId, sessionId, sessionFile
pub enum CompactionReason { Manual, Threshold, Overflow, Other(String) }
pub struct CompactionInfo { pub reason: CompactionReason, pub outcome: CompactionOutcome, pub tokens_before: Option<u64> }
pub enum CompactionOutcome { Done { summary: String }, Aborted, Failed { error: String, will_retry: bool } }
pub struct ModelSelection { pub model: Option<ModelRef>, pub reasoning: Option<String>, pub reasoning_levels: Vec<String> }
pub struct ModelRef { pub provider: String, pub id: String, pub name: Option<String> }
pub struct GoalInfo { pub id: Option<String>, pub objective: String, pub status: GoalStatus,
    pub token_budget: Option<u64>, pub tokens_used: u64, pub time_used_seconds: u64, pub continuations_used: u64,
    pub last_reason: Option<String>, pub last_error: Option<String> }
pub enum GoalStatus { Idle, Active, Paused, BudgetLimited, Complete, Error }
pub struct AutonomyInfo { pub enabled: bool, pub limits: AutonomyLimits, pub continuations_used: u64,
    pub turns_used: u64, pub tokens_used: u64, pub gates: Vec<String>, pub last_gate_failure: Option<String> }
pub struct AutonomyLimits { pub max_continuations: Option<u64>, pub max_turns: Option<u64>,
    pub max_tokens: Option<u64>, pub timeout_ms: Option<u64> }        // None = unlimited (Prime: >= 2^53-1)
pub struct SubagentInfo { pub id: String, pub parent_id: Option<String>, pub name: String, pub label: Option<String>,
    pub status: SubagentStatus, pub model: Option<String>, pub duration_ms: Option<u64>,
    pub answer_preview: Option<String>, pub error: Option<String>, pub handle: Option<String> }
pub enum SubagentStatus { Running, Done, Error, Cancelled }
pub struct RefinementInfo { pub status: RefinementStatus, pub summary: Option<String>, pub applied_edits: Vec<String>,
    pub error: Option<String> }
pub enum RefinementStatus { Running, Complete, Failed }
pub struct HeartbeatInfo { pub id: String, pub schedule: String, pub prompt: String, pub delivery: HeartbeatDelivery,
    pub status: ScheduleStatus, pub next_run_at: Option<String>, pub last_run_at: Option<String>, pub run_count: u64,
    pub last_error: Option<String> }                                   // RFC 3339 strings, as Prime sends them
pub enum HeartbeatDelivery { Steer, FollowUp }
pub enum ScheduleStatus { Active, Paused, Completed, Cancelled }
// Shared by UI, protocol and driver, because the UI sends them (ExtensionCommand itself is shown in 3.5):
pub enum GoalCommand { Set { objective: String, token_budget: Option<u64> }, Pause, Resume, Clear, Status }
pub enum AutonomyCommand { On(AutonomyLimits), Off, Status }
pub enum HeartbeatCommand { Set { schedule: String, prompt: String, delivery: HeartbeatDelivery },
    Pause, Resume, Clear, Get }
pub enum ExportFormat { Html, Jsonl }
pub enum ScheduleAction { Pause, Resume, Stop }
pub struct SavedSession { pub path: String, pub id: String, pub cwd: String, pub name: Option<String>,
    pub modified: String, pub message_count: u64, pub first_message: String, pub parent_path: Option<String> }
pub struct FactoryRun { pub id: String, pub name: String, pub status: String }
```

### 3.3 `dirigent-types`: transcript and reducers (`transcript.rs`)

- `TranscriptItem::Compaction(CompactionInfo)`.
- `TranscriptItem::AgentNote { kind: String, text: String }`: an agent-originated row, such as a slash-command echo
  or result, a goal context, an autonomy status, or an agent message from Python. It is distinct from `Notice`, which
  stays "from Dirigent itself".
- `Transcript::apply` handles:
  - `TranscriptReplaced`: replace the items;
  - `CompactionEnded`: push a `Compaction` item;
  - every other new variant: no change.
- New reducer `SessionExtras { goal, autonomy, subagents: Vec<SubagentInfo>, refinement, heartbeat, model,
  compacting: bool }` with `apply(&SessionEventKind)`. It caps `subagents` at 512 and drops the oldest finished entry
  first. The server and the UI both fold it, the way they fold the transcript.

### 3.4 Daemon-wide (agent-level) state

```rust
pub struct AgentEvent { pub agent_id: AgentId, pub kind: AgentEventKind }
pub enum AgentEventKind {
    Status(AgentStatus),                                  // connected, version, capabilities
    RosterUpdated { changed: Vec<RosterEntry>, removed: Vec<String>, resync: bool },
    HeartbeatsChanged,                                    // UI refetches the catalog
    ModelCatalogChanged,
}
pub struct AgentStatus { pub connected: bool, pub version: Option<String>, pub features: Vec<String> }
pub struct RosterEntry { pub key: String, pub name: String, pub status: RosterStatus, pub activity: String,
    pub cwd: Option<String>, pub parent_key: Option<String>, pub depth: u32, pub model: Option<String>,
    pub last_activity_at: Option<String>, pub handle: Option<String>, pub resume_path: Option<String>,
    pub session: Option<SessionId> }                      // `session` = the adopted Dirigent session, if any
pub enum RosterStatus { Running, Idle, Inactive }
```

### 3.5 `dirigent-drivers` contract (`lib.rs`)

```rust
pub enum SessionCommand { /* P0 variants */
    Steer { text: String, accepted: oneshot::Sender<Result<(), DriverError>> },
    SetModel { provider: String, model: String, reply: Reply },
    SetReasoning { level: String, reply: Reply },
    Compact { instructions: Option<String>, reply: Reply },
    AbortCompaction,
    Extension { command: ExtensionCommand, reply: oneshot::Sender<Result<ExtensionResult, DriverError>> },
}
pub type Reply = oneshot::Sender<Result<(), DriverError>>;
pub enum ExtensionCommand {   // defined in dirigent-types (3.2) and re-exported here
    Goal(GoalCommand),                 // Set{objective, token_budget} | Pause | Resume | Clear | Status
    Autonomy(AutonomyCommand),         // On(AutonomyLimits) | Off | Status
    Refine { instructions: Option<String> },
    Heartbeat(HeartbeatCommand),       // Set{schedule, prompt, delivery} | Pause | Resume | Clear | Get
    Export { format: ExportFormat, path: PathBuf },   // Html | Jsonl; path chosen by the server
    CancelSubagent { id: String }, DeleteSubagent { id: String },
}
pub enum ExtensionResult { Done, Exported { path: PathBuf }, Heartbeat(Option<HeartbeatInfo>) }
pub struct ResumeSession { pub cwd: PathBuf, pub env: Vec<(String, String)>, pub binding: AgentBinding }
pub trait AgentDriver: Send + Sync + 'static {        // P0 methods unchanged
    fn resume_session(&self, _p: ResumeSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(async { Err(DriverError::Unsupported) })
    }
    fn agent_events(&self) -> Option<broadcast::Receiver<AgentEvent>> { None }
    fn agent_request(&self, _r: AgentRequest) -> BoxFuture<'_, Result<AgentResponse, DriverError>> {
        Box::pin(async { Err(DriverError::Unsupported) })
    }
}
pub enum AgentRequest { Roster, Heartbeats, ManageHeartbeat { handle: String, job_id: String, action: ScheduleAction },
    SavedSessions { cwd: Option<PathBuf>, cursor: Option<String> }, FactoryOverview { handle: String } }
pub enum AgentResponse { Roster(Vec<RosterEntry>), Heartbeats(Vec<HeartbeatInfo>), Done,
    SavedSessions { sessions: Vec<SavedSession>, next_cursor: Option<String> },
    FactoryOverview { runs: Vec<FactoryRun>, spec_count: u32 } }   // FactoryRun { id, name, status }: tolerant
pub enum DriverError { /* P0 variants */ Unsupported, Rejected(String), NeedsLogin { provider: String } }
```

`AgentCapabilities` gets new bools, all `#[serde(default)]`: `reattach`, `compact`, `set_reasoning`, `goals`,
`autonomy`, `subagents`, `heartbeats`, `refinement`, `export`, `roster`, `factory`.

### 3.6 `dirigent-protocol`

- `ServerMessage::AgentEvent { seq, event: AgentEvent }`, sharing the hub's sequence with `Event`.
- `TranscriptResponse.extras: SessionExtras`.
- `CreateSessionRequest.adopt: Option<String>`: a roster key or a saved-session path to adopt.
- New `POST` routes under `/api/v1/`:
  - `sessions/steer`, `sessions/model`, `sessions/reasoning`, `sessions/compact`, `sessions/compact/abort`;
  - `sessions/extension` (body: `ExtensionCommand`), `sessions/export` (answers a download URL);
  - `agents/roster`, `agents/heartbeats`, `agents/heartbeats/manage`, `agents/saved-sessions`, `agents/factory`.
- Error code `NeedsLogin` (maps `DriverError::NeedsLogin`).

### 3.7 Not proposed (deliberately)

- No raw `serde_json::Value` passthrough to the UI.
- No Prime-specific variant names in `SessionEventKind`.
- No permission mapping, because Prime has none.
- No new `SessionState`. Reconnecting is a `Notice`, and giving up is `Failed`.
