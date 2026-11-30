# Prime Agent daemon protocol: verified reference for P1-prime

Companion to [P1-prime.md](P1-prime.md), section (a) of the design. Facts were read from the Prime Agent source and
then checked against the released binary.

- **Source:** `/opt/data/projects/reference/prime-agent`, clone of `PrimeIntellect-ai/prime-agent` at `f0b1850`
  (main, 2026-11-30). Paths below are relative to `crates/` unless they start with another top-level folder. Line
  numbers refer to that commit.
- **Release checked:** `prime-agent 0.10.5` (stable channel on 2026-11-30, tag `v0.10.5` = commit `033eea17`),
  linux-x64 tarball from the installer's R2 channel, SHA-256 verified against `SHA256SUMS`. It ran in a temporary
  `HOME`, `TMPDIR` and agent dir with `DO_NOT_TRACK=1 PI_OFFLINE=1` and **no provider credentials**. A Python client
  sent about 50 commands and recorded 267 frames (throwaway, under `/opt/data/cache`). "Verified" below means that
  run observed it.
- **Main is ahead of the release:** main has schema revision 31 and commands such as `retire_continuations` that the
  0.10.5 daemon answers with `Unknown daemon command: retire_continuations` (verified).

## 1. Finding, starting and connecting to the daemon

| Topic | Fact | Source |
|---|---|---|
| Topology | One **supervisor** per user and socket. It runs one **worker process per active session** and restarts workers with backoff. Clients talk to the supervisor. Workers also listen on their own sockets for an optional "direct attach" | `pa-daemon/README.md:6`, `pa-daemon/src/platform/paths.rs:56-66` |
| Socket path | In order: the `--daemon-socket` flag, then env `PRIME_AGENT_DAEMON_SOCKET`, then `${TMPDIR:-/tmp}/prime-agent-<uid>/daemon.sock`. Windows uses the pipe `\\.\pipe\prime-agent-daemon` (out of scope) | `pa-cli/src/config.rs:17,23-35`, `pa-daemon/src/platform/paths.rs:9-54` |
| Agent dir | Env `PRIME_AGENT_CODING_AGENT_DIR`, else `~/.prime/agent`. It holds `auth.json` (credentials), `sessions/*.jsonl`, `session-artifacts/`, `session-leases/`, `daemon-workers/`, `logs/` (verified layout) | `pa-cli/src/config.rs:7-9,108-115` |
| Start | `prime-agent --mode daemon --daemon-socket <path>`, detached (`setsid`, stdio to null). Then probe every 1 ms until a current hello arrives, with a 30 s budget. **Verified:** listening after 0.2 s in a fresh `HOME` without credentials | `pa-cli/src/interactive_mode/daemon.rs:8,62-112,173-195`, `pa-cli/src/daemon_mode.rs:8-20` |
| Probe | Connect, read `daemon_hello`. The Prime TUI treats protocol 7 **plus an identical `schemaId`** as current. Anything else is "stale", and an idle stale daemon gets the stop command. **Dirigent must never stop a daemon it did not start** | `pa-cli/src/interactive_mode/daemon.rs:31-52,114-157` |
| Socket hygiene | The socket directory is created owner-only and refused unless owned by the current uid. The socket file is mode 0600. A stale socket file is unlinked only after a refused connect | `pa-daemon/src/socket.rs:78-127,264-266` |
| Worker env | A session's worker gets the client's `launchEnv` from `create`: its process env minus `PRIME_AGENT_INTERNAL_*`. The daemon re-filters it on receipt | `pa-types/src/daemon/launch_env.rs:1-49`, `pa-types/src/daemon/command.rs:278-283` |

## 2. Transport, framing, envelopes

- **Transport:** `AF_UNIX` stream to the supervisor socket. JSONL: one UTF-8 JSON object per line, `\n` terminated,
  in both directions (`pa-tui/src/daemon_client.rs:1-4,362-411`). Direct worker links use a different codec: an 8-byte
  big-endian length prefix, a JSON header and a binary payload (`pa-types/src/daemon/framing.rs:1-3,8`). **Dirigent
  uses only the supervisor socket.** The supervisor relays every session-plane command and event (verified).
- **Server speaks first:** `daemon_hello` arrives immediately after connect. The TUI waits up to 15 s for it
  (`pa-tui/src/daemon_client.rs:41-43,418-432`).
- **Commands:** the supervisor accepts only envelopes; a bare command gets the protocol error
  (`pa-daemon/src/protocol.rs:368-387`). Shape: `DaemonCommandEnvelope` =
  `{"type":"command","id":"<unique>","protocol":{"name":"prime-agent.daemon","version":7},"clientId":"<optional>","command":{"type":"<snake_case>",...camelCase fields}}`
  (`pa-types/src/daemon/command.rs:54-79`). The envelope protocol version must lie in `[7, 7]`
  (`pa-daemon/src/protocol.rs:19,217-293`). Each command variant also carries a `rest` catch-all for unknown fields
  (`command.rs:128-136`).
- **Responses:** `DaemonResponse` = `{"type":"response","id":<envelope id>,"command":"<type>","success":bool,"data"?,"error"?,"errorInfo"?}`,
  matched by envelope id (`pa-types/src/daemon/outbound.rs:14-28,227-230`). `errorInfo` is the typed refusal
  `DaemonErrorInfo` with `code` in: `missing_session_cwd`, `session_import_file_not_found`,
  `session_already_active {sessionPath, activeSessionId}`, `session_recovering`, `update_restarting`,
  `command_result_uncertain`, `update_prepare_refused`, `model_provider_unauthenticated {provider}` (verified on
  `set_model`), `worker_overloaded`. An unknown code parses as `Unknown` (`outbound.rs:43-91`). An unknown command type
  answers `success:false, error:"Unknown daemon command: <type>"` (verified).
- **Timeouts used by Prime's own client:** 30 s by default, 600 s for `prompt_and_wait` and `wait_for_idle`. A request
  that timed out after it was sent is never retried, so a prompt cannot run twice
  (`pa-tui/src/daemon_client.rs:36-39,557-598`).
- **Other server frames:** `DaemonOutbound` (`outbound.rs:219-415`) contains `daemon_hello`, `daemon_closing`,
  `heartbeats_changed`, `model_catalog_changed`, `roster_update`, `session_event`, `side_question_event`,
  `session_replaced`, `session_resynced`, `session_attached`, `session_snapshot_begin`, `session_snapshot_chunk`,
  `session_snapshot_end`, `session_snapshot_failed`, `session_detached`, `session_binding`, `session_closed`,
  `session_list_item` and `session_list_progress`.

## 3. Authentication

The client socket carries **no token**. Access control is the filesystem:
- an owner-only directory (`pa-daemon/src/socket.rs:107-127`);
- a 0600 socket file (`socket.rs:264-266`);
- a client-side check that the peer's uid (`SO_PEERCRED`, or `getpeereid` on other Unix systems) equals the
  client's own euid (`pa-types/src/platform/transport.rs:160-224`).

Worker tokens authenticate only worker-to-supervisor commands. A forged `worker_roster_delta` is rejected with
"Worker authentication failed" (`pa-daemon/tests/agents_view_roster_e2e.rs:318-335`). Direct attach uses single-use
tickets with a 10 s TTL (`pa-daemon/README.md:6`, `outbound.rs:172-190`). Consequences for Dirigent:
- Dirigent must run as **the same OS user** as the daemon.
- Any process of that user can drive every Prime session.

## 4. Versioning and capabilities

- Constants (`pa-types/src/daemon/mod.rs:12-17`):
  - `DAEMON_PROTOCOL_NAME = "prime-agent.daemon"` and `DAEMON_PROTOCOL_VERSION = 7`.
  - `DAEMON_SCHEMA_REVISION` and `DAEMON_SCHEMA_ID`: 31 on main; 30 and `protocol-7-schema-30-8e4b17c2a9f5` in 0.10.5
    (verified in the hello and in `pa-types` at the tag).
- **Hello** (`DaemonOutbound::DaemonHello`, `outbound.rs:252-281`), verified fields:
  - `socketPath`, `protocol`, `schemaId`, `schemaRevision`, `appVersion` (`0.10.5`);
  - `runtime {buildId: "pa-daemon-rs-0.10.5", executablePath}`;
  - `supervisorGeneration`, `supervisorPid`, `supervisorOwnerToken`, `supervisorProcessStartId`,
    `supervisorSocketPath`;
  - `updateResume {complete}`, `clientId`, `serverCapabilities` (27 entries).
- **Client capabilities** a client may announce on `attach`: `attach_snapshot`, `event_sequence`, `slim_attach`,
  `chunked_snapshot`, `client_owned_sessions`, `elide_snapshot_images`, `windowed_snapshot`. The default is the first
  two (`pa-daemon/src/protocol.rs:314-330`).
- **Server capabilities** add `delete_rlm_subagent`, `heartbeat_catalog`, `heartbeat_management`, `model_catalog`,
  `side_question_transcript`, `transient_bash`, `kernel_bash_activity`, `persistent_shells`, `session_content_search`,
  `session_input_admission`, `prompt_admission_cancellation`, `owned_prompt_cancellation`, `queue_message_mutation`,
  `authoritative_child_roster`, `owned_session_recovery_context`, `rlm_quiescence_barrier`, `session_input_pause`,
  `acp_mcp_servers`, `abort_and_send_queued`, `background_cell_abort`, `agent_roster` and `direct_peer_transport`
  (`protocol.rs:332-366`).
  - `factory_activity` is advertised only while the opt-in setting `factory.enabled` is on
    (`pa-daemon/src/factory_activity.rs:18-31`). It was absent in the verified run.
  - `background_cell_abort` is in main's list but was missing from the 0.10.5 hello.
- **Rule for Dirigent:**
  - Accept any hello with protocol name `prime-agent.daemon` and version 7.
  - Gate each feature on `serverCapabilities`.
  - Log `schemaId` and `appVersion`; never require an exact schema match.
  - Treat `Unknown daemon command` as "unsupported by this daemon".

## 5. Session lifecycle: create, attach and detach, snapshots, resume, crashes

**Create.** `DaemonCommand::Create` (`command.rs:258-285`, handled in
`pa-daemon/src/supervisor/worker_lifecycle.rs:185-299`) takes:
- `config {cwd, sessionDir?, provider?, model?, thinking?, autonomous?, script?}`;
- `sessionPath?`: reopen a saved file;
- `name?`: must be unique daemon-wide (`supervisor/sessions.rs:676-680`);
- `lifecycle?`: unset or `resident` means unowned; `client_owned` stops after its owner's last connection closes
  (`sessions.rs:681-690`);
- `telemetryDisabled?`, `env?`, `launchEnv?`, `runtimeMetadata?`.

The response `data` is the session summary (`pa-daemon/src/types.rs:47-158`). Verified:
- `id` = `activeSessionId`, a 12-hex worker id such as `18044f95dd60`;
- `sessionId` = a UUIDv7;
- `sessionFile` = `<sessionDir>/<sessionId>.jsonl`;
- `lifecycle` moves from `draft` to `live`, and to `archived` after `kill`;
- `activity`, `isStreaming`, `isCompacting`, `isRunningTools`, `hasRunningSubagents`, `rlmDepth`, `thinkingLevel`,
  `workerPid`, `runtimeKind` and `usage`.

**Attach** (`command.rs:286-306`, `pa-daemon/src/worker/connection.rs:781-930`) takes
`{activeSessionId, clientId?, capabilities?, resumeCursor? {generation, sequence}}`. Verified response `data` keys:
- `protocol`, `activeSessionId`, `client`, `replay`, `lastEventSequence`, `lastEventCursor`;
- `snapshot {activeSessionId, summary, state, messages, lastEventSequence, lastEventCursor, children}`;
- `state` and `messages` duplicated at the top level unless the client announced `slim_attach`.

`snapshot.state` is the `AgentConnectionState` (`types.rs:216-253`). Verified keys:
- `model`, `thinkingLevel`, `availableThinkingLevels`, `serviceTier`;
- `isStreaming`, `isCompacting`, `autoCompactionEnabled`, `compactionCount`;
- `goal`, `sessionActions`, `sessionFile`, `sessionId`, `leafId`, `steeringMode`, `followUpMode`, `messageCount`;
- `contextUsage` when the daemon knows it.

Snapshot options:
- **Windowed:** with `windowed_snapshot` the snapshot holds only the last 512 messages plus `historyBeforeEntryId`
  (`connection.rs:778,851-906`). Older pages come from `get_messages {page: {from:"end", before, limit}}`
  (`command.rs:24-44,715-725`).
- **Chunked:** with `chunked_snapshot` the messages travel as `session_snapshot_begin`, `session_snapshot_chunk`
  (512 KiB each) and `session_snapshot_end`, with `session_snapshot_failed` on error
  (`pa-daemon/src/snapshot_stream.rs:1-59`, `outbound.rs:353-389`). Verified.

**No event replay.** `create_daemon_replay_info` (`pa-daemon/src/protocol.rs:419-476`) gives:
- `complete` when the resume cursor equals the session's last sequence;
- `unavailable` with reason `event_replay_not_available` when it is older, `resume_cursor_ahead_of_session` when it
  is newer, and `event_generation_changed` when the generation differs.

Both the complete and the older case were verified. **Recovery is always: re-attach and take the snapshot.**

**Live events.** `session_event {activeSessionId, event, meta}` with
`meta {id:"<activeSessionId>:<n>", protocol, activeSessionId, sequence, cursor {generation, sequence}, emittedAt}`
(`outbound.rs:307-314`, `protocol.rs:396-415`). Verified: one attached session numbered its events 1..52 with no gap
and one generation. Events go to attached clients.

**Detach, kill, close.** `detach {activeSessionId}` stops delivery; the session keeps running. `kill {activeSessionId}`
stops the worker and emits `session_closed {reason: "killed"}` (verified). The file stays, with lifecycle `archived`.
`DaemonSessionClosedReason` is one of `killed | shutdown | completed | replaced | update` (`outbound.rs:162-170`).

**Rebinding and replacement.** After a worker replacement, `session_binding {previousActiveSessionId,
activeSessionId, sessionId?, sessionFile?}` tells the client to re-attach to the new id (`outbound.rs:395-406`).
`session_replaced` and `session_resynced {snapshot}` carry fresh state (`outbound.rs:321-339`).

**Daemon going away.** `daemon_closing {reason: shutdown|update, payload? {resume, updateId, sessions}}`
(`outbound.rs:282-286`, `pa-tui/src/daemon_client.rs:166-188`). After an update restart, `hello.updateResume` tells
whether the restore pass is done, and attaches queue behind it (`pa-daemon/README.md:18`).

**Crashes (verified).**
- SIGKILL of the supervisor leaves the session worker alive.
- A new supervisor on the same socket listens after 1.2 s.
- The worker re-registers, `list` shows the session again within 2 s, and `attach` returns the full snapshot.

**Resuming saved sessions.**
- `list_saved_sessions {cwd?, sessionDir?, limit?, cursor?}` streams `session_list_item {session}` and
  `session_list_progress {loaded, total}`, then answers `{sessions, remaining, nextCursor?}` (`command.rs:151-171`,
  `pa-daemon/src/supervisor/sessions.rs:385-425`, `outbound.rs:93-118,231-251`).
- `create {sessionPath}` reopens a saved session.
- If another worker already holds that session, the refusal `session_already_active {activeSessionId}` names it, so
  the client attaches there instead.

## 6. Turns and session events

**Prompt.** `prompt {activeSessionId, message, images?, streamingBehavior?, queueIfBusy?, ...}` (`PromptInput`,
`command.rs:95-126,372-381`) answers at once; the turn runs asynchronously (verified). Pitfalls:
- **Busy session:** a prompt on a busy session is queued in the follow-up lane, not refused
  (`pa-daemon/src/worker/input.rs:108-124`).
- **Suspended input:** after `abort` or a manual `compact`, a plain prompt on an idle session is **rejected** with
  "Cannot admit a session action while queued session input is suspended." A prompt that carries a
  `streamingBehavior` resumes admission (`input.rs:55-76`, `worker/queue.rs:28-29`).

**Other turn controls.**
- `steer {message, requireBusy:true}` queues only into a running turn, otherwise it answers `{queued:false}`
  (`command.rs:403-416`, `pa-daemon/README.md:8`).
- `follow_up`, `abort` (`command.rs:503-516`), `abort_and_clear_queue`, `get_queue` (verified
  `{steering:[], followUp:[]}`) and `clear_queue`.
- `prompt_and_wait` waits for the turn.

**No permission prompts.** The daemon protocol has no permission request: a grep for `request_permission`,
`ask_user`, `elicitation` and `approval` in `pa-daemon/src` and `pa-core/src` finds nothing. Tools run without
approval.

**Event order** of one scripted turn with one tool call (verified):

```text
response(prompt) agent_start turn_start message_start/end(user) goal_update message_update(assistant)
message_end(assistant) tool_execution_start tool_execution_end message_start/end(toolResult) turn_end agent_end
```

**Streaming.**
- The scripted engine sends `message_update` **without** `assistantMessageEvent` and the final text only in
  `message_end`. Its assistant content is a string, not blocks (verified).
- The real engine (faux provider) sends `message_update` with `assistantMessageEvent.type` set to `text_start`,
  `text_delta` or `text_end` (verified). The full set of delta types is: `text_*`, `thinking_*`, `toolcall_*`, each
  with `contentIndex`, plus `delta`, `content` or `toolCall` (`pa-core/src/session_engine/session_events.rs:14-100`).
- Every `message_update` carries the **full partial message** (`pa-daemon/README.md:10`), so a client that missed
  deltas can diff.

**Event catalogue** (wire shapes: `session_events.rs:119-200`; consumers: `pa-tui/src/snapshot/decoder.rs:160-450`,
`pa-daemon/src/acp/wire_events.rs:68-375`):
- **Run and turn:** `agent_start`; `agent_end {messages, aborted?}`; `turn_start`;
  `turn_end {message, toolResults, error?}`.
- **Messages:** `message_start`, `message_update` and `message_end {message, assistantMessageEvent?}`.
- **Tools:** `tool_execution_start {toolCallId, toolName, args}`, `tool_execution_progress {elapsedMs}`,
  `tool_execution_update {partialResult}`, `tool_execution_end {toolCallId, result, isError}`.
- **User bash:** `bash_start {command, runId}`, `bash_output {chunk}`, `bash_end {exitCode, cancelled, runId}`.
- **Retries:** `auto_retry_start {attempt, maxAttempts, delayMs, errorMessage}`, `auto_retry_end {success,
  finalError?}`.
- **Compaction:** `compaction_start`, `compaction_summary_delta`, `compaction_end`.
- **State:** `goal_update {goal}`, `session_action_update {actions}`, `session_info_changed {name}`,
  `service_tier_changed`, `thinking_level_changed`.
- **Sub-agents and refinement:** `rlm_child_update {child}`, `rlm_progress_note`, `refine_complete {result}`,
  `refine_failed {error}`.
- **Other:** `ipython_sent_agent_message`, `child_usage_attributed`.
- The roster-triggering subset is listed in `pa-daemon/src/roster_activity.rs:17-35`.

**Message shapes** (`pa-types/src/session.rs:66-161`, `pa-types/src/ai/mod.rs:396-470,545-590`). `AgentMessage` is
tagged by `role`:
- `user`: content is a string or text and image blocks;
- `assistant`: `content` holds `text`, `thinking` and `toolCall {id, name, arguments}` blocks, plus `usage`,
  `stopReason` (`stop | length | toolUse | error | aborted`) and `errorMessage?`;
- `toolResult {toolCallId, toolName, content, isError}`;
- `bashExecution`;
- `custom {customType, content, display, details?}`;
- `branchSummary`;
- `compactionSummary {summary, tokensBefore}`.

## 7. Messages per AGT-04 capability

`pa-types` type names are given in `Type::Variant` form; `(V)` marks shapes verified against the 0.10.5 binary.

**Attach and detach with snapshots.**
- Commands: `DaemonCommand::Attach`, `Detach` and `Reattach` (`command.rs:286-336`).
- Frames: `DaemonResponse.data.snapshot`, `DaemonSessionSnapshot` (`outbound.rs:120-141`),
  `DaemonOutbound::SessionSnapshotBegin`, `Chunk`, `End` and `Failed`, `DaemonReplayInfo`, `DaemonResumeCursor`,
  `DaemonEventMeta` (`mod.rs:34-94`). (V)

**Agents roster.**
- Commands: `RosterSubscribe` and `RosterUnsubscribe` (`command.rs:200-205,252-257`). The answer is
  `data.roster: [AgentRosterEntry]`.
- Frame: `DaemonOutbound::RosterUpdate {changed, removed?, resync?}` (`outbound.rs:298-306`).
- `AgentRosterEntry {agentId, summary, status: AgentRosterStatus (running|idle|inactive), statusLabel?,
  lastHeardFromAt?, workerId?, queuedChild?}` (`pa-types/src/daemon/agent_roster.rs:205-229`).
- The `agentId` is `sessionId` for top-level sessions and `parentSessionPath#rlmChildId` for sub-agents
  (`agent_roster.rs:78-122`).
- A stopped session stays in the roster as an `inactive` row (`pa-daemon/tests/agents_view_roster_e2e.rs:265-316`).
- (V) for top-level rows: snapshot, running/idle pushes and passivation.

**Sub-agent tree.** The RLM spawn ledger (`<agent-dir>/rlm-ledger/*.jsonl`) is daemon-internal and is never read by
clients (`pa-daemon/src/rlm_ledger.rs:1-16,50`). Clients see the family through four channels:
1. Roster rows whose `summary` carries `runtimeKind:"subagent"`, `parentSessionPath`, `parentActiveSessionId`,
   `rlmChildId` and `rlmDepth` (`pa-daemon/src/types.rs:60,109-119,142`).
2. Per parent:
   - `GetRlmChildren` answers `{children: [row], eventSequence}` (V, empty without the kernel);
   - live `rlm_child_update {child}`, where `child` is `{id, activeSessionId, sessionName, label,
     status (running|done|error|cancelled), durationMs, sessionDir, model?, answerPreview?, error?, parentId?}`
     (`pa-daemon/src/rlm_children.rs:216-236`, `rlm_children/run_state.rs:177-184`, `worker/create.rs:648-658`).
3. `GetContextTree`: a usage tree with `ownUsage`, `totalUsage` and `children` (V, root only).
4. Controls: `CancelRlmChild {childId}`, `DeleteRlmSubagent {childId}` (`command.rs:655-670`),
   `GetRlmMaxDepthStatus` (V: `{maxDepth:2, source:"default"}`) and `SetRlmMaxDepth {maxDepth, global?}`.

Children are spawned only by the agent itself, from Python (`rlm.spawn(prompt, name=..., model=, thinking=, cwd=,
kind=)`, `prime-agent-runtime/src/rlm/__init__.py:264-283`). That needs the kernel runtime. A client `create` that
fakes `runtimeMetadata {runtimeKind:"subagent", ...}` still yields a `top-level` row (V). So a real sub-agent tree
cannot be produced through client commands.

**Goals.** There is no dedicated command. The client sends the session slash command as prompt text:
`/goal [status|clear|stop|pause|resume|[--budget <tokens>] <objective>]` (`pa-types/src/slash_commands.rs:8,73`,
`pa-core/src/slash_command_args.rs:12-32`). Session-executed slash commands (`compact`, `refine`, `goal`,
`autonomous`) travel as prompt text; `/heartbeat` is client-executed and maps to the heartbeat commands
(`slash_commands.rs:71-76`).
- Result: custom rows `session_slash_command` and `session_slash_command_result`, then a `goal_update {goal:
  GoalState}` event and a `goal_context` row, then continuation turns (V).
- `GoalState {active, status: GoalStatus (idle|active|paused|budget_limited|complete|error), goalId?, objective?,
  tokenBudget?, tokensUsed, timeUsedSeconds, continuationsUsed, createdAt?, updatedAt?, lastReason?, lastError?}`
  (`pa-types/src/goal.rs:7-68`). Verified: the faux run exceeded `--budget 5000` and went to `budget_limited`.
- The current goal is in `snapshot.state.goal` (`types.rs:248`).
- `RetireContinuations` exists on main only (`command.rs:1078-1086`); 0.10.5 rejects it.

**Heartbeats.**
- Per session: `HeartbeatGet` returns `{heartbeat: job|null}` (V); `HeartbeatSet {schedule, prompt, deliveryMode?:
  steer|follow_up}` returns `{heartbeat}` (V); `HeartbeatUpdate {action}` pauses, resumes or (any other value)
  clears (V pause) (`command.rs:924-951`, `pa-daemon/src/scheduled_jobs/arms.rs:236-395`).
- Daemon-wide: `HeartbeatsList` returns `{heartbeats:[{job, ...}]}` (V); `HeartbeatManage {activeSessionId, jobId,
  action: pause|resume|stop}` (`arms.rs:90-130`); `CronList`, `CronAdd {schedule, prompt}` and `CronCancel`
  (`command.rs:877-923`).
- Broadcast `DaemonOutbound::HeartbeatsChanged` after every change (V).
- Job shape `AgentCronJob` (pa-core, not in `pa-types`): `{id, status: active|paused|completed|cancelled, source:
  heartbeat|rlm_heartbeat, deliveryMode?, activeSessionId, sessionId, sessionFile, cwd, label?, prompt, schedule
  {kind: once|cron|interval, expression, intervalMs?}, createdAt, updatedAt, nextRunAt?, lastRunAt?, lastSkippedAt?,
  lastError?, runCount}` (`pa-core/src/cron/mod.rs:19-91`). Verified: `every 1h` parses to kind `interval` with
  `intervalMs 3600000`.

**Autonomous mode and budgets.** Session slash command `/autonomous [status|off|on [--max-continuations <n>]
[--max-turns <n>] [--max-tokens <n>] [--timeout-ms <n>] [--gate <cmd>] ...]` (`pa-core/src/slash_command_args.rs:8,
99-103`).
- Result: a custom row `autonomous_status` whose `details` is `AgentAutonomousStatus {enabled, continuationsUsed,
  turnsUsed, tokensUsed, startedAt?, limits {maxContinuations, maxTurns, maxTokens, timeoutMs}, gates {commands,
  maxRetries, timeoutMs}, gateAttempts, lastGateFailure?, subagentKeepAliveMs?}` (`pa-core/src/autonomous/
  mod.rs:43-106`) (V).
- "Unlimited" is sent as `9007199254740991` (V).
- `create.config.autonomous` sets it at start (`worker_lifecycle.rs:274-299`).
- Goal token budgets use `/goal --budget`.

**Refinement.**
- Command: `Refine {instructions?, rollbackId?, global?}` (`command.rs:1044-1056`). It spawns the refinement child
  and answers `{refinementChildSpawned, rlmChildId}`; a rollback answers inline
  (`pa-daemon/src/session_custom.rs:298-370`).
- Outcome events: `refine_complete {result}` or `refine_failed {error}` (`pa-daemon/src/worker.rs:1070-1077`).
- `RefinementResult {id, summary, rationale, expectedOutcome, appliedEdits [{action, kind, id, applied, ...}],
  harnessStatePath, rollbackOf?, scope?}` (`pa-core/src/refinement/mod.rs:370-381`).
- The `/refine` slash command is equivalent.

**Compaction.**
- Commands: `Compact {customInstructions?}` returns `{summary, firstKeptEntryId, tokensBefore, details}` (V);
  `AbortCompaction`, which the TUI sends via the supervisor (`pa-tui/src/daemon_client.rs:600-614`);
  `SetAutoCompaction {enabled}` (`command.rs:1019-1063`).
- Events: `compaction_start {reason, customInstructions?}`, `compaction_summary_delta {delta}` and
  `compaction_end {reason, result?, aborted, willRetry, errorMessage?, errorSeverity?}` (V). `reason` is `manual`,
  `threshold` or `overflow` (`pa-daemon/src/compaction.rs:287,382-383`).
- With an active goal, a successful compaction starts a goal-continuation turn (V, `pa-daemon/README.md:12`).

**Live model and thinking-level switch.**
- Commands: `SetModel {provider, modelId}`, `CycleModel`, `SetThinkingLevel {level}`, `CycleThinkingLevel`,
  `SetServiceTier`, `GetAvailableModels` (V: `{models:[]}` without credentials) and `GetModelCatalog`
  (`command.rs:815-994`).
- Refusal: `model_provider_unauthenticated {provider}` (V).
- `SetThinkingLevel` succeeded on the faux engine, `availableThinkingLevels [off, minimal, low, medium, high]` (V).
  The scripted engine answers "This session does not support thinking levels" (V).
- Frames: `thinking_level_changed`, `service_tier_changed`, and the broadcast `DaemonOutbound::ModelCatalogChanged`.

**Exports.**
- `ExportHtml {outputPath?}` and `ExportJsonl {outputPath?}` return `{path}`; the daemon writes the file (V).
- `ImportJsonl {inputPath, cwdOverride?}` (`command.rs:1147-1174`).

**Factory activity.**
- Command: `FactoryActivity {activeSessionId, action: overview|graph|status|watch|run|stop|resume|peek, runId?,
  specId?, timeoutMs?}` (`command.rs:632-654`). `overview` is answered by the supervisor for all sessions.
- The feature is opt-in (capability above). Without a running kernel the answer is `KERNEL_NOT_RUNNING_MESSAGE`
  (`outbound.rs:35-41`).
- Prime polls every `ACTIVITY_POLL_INTERVAL` = 2 s (`command.rs:12-22`).

**Session resume.** `ListSavedSessions` with `DaemonSavedSessionInfo` (`outbound.rs:93-118`), then `Create
{sessionPath}`; refusal `session_already_active` (section 5).

**Usage and context meter.** `GetSessionStats` (V: message counts, tokens, cost), `GetContextTree`, `contextUsage`
in the connection state, `usage` on summaries.

## 8. Test seams in the shipped binary (model-free)

- `create.config.script = "<path to JSON>"` reaches the worker through env `PRIME_AGENT_INTERNAL_DAEMON_WORKER_SCRIPT`
  (`pa-daemon/src/supervisor/worker_lifecycle.rs:197-200`, `worker/env.rs:59`, `worker/config.rs:62-67`). It is
  plain production code, not behind `cfg(test)`, and is labelled "verification harness only".
- **Scripted engine** (`pa-daemon/src/engine/scripted.rs:11-26,267-456`):
  - format `{responses: [text | {text, delayMs, toolCalls:[{toolCallId, toolName, args, result, isError, delayMs}]}],
    compaction: {responses:[{summary}|{error, skipped?}]}, goal: {status, objective, emitUpdateOnPrompt}}`;
  - deterministic; slash commands are not executed (V).
- **Faux engine:** a script `{"engine":"faux", responses, tokensPerSecond, reasoning, repeatLastResponse}` runs the
  **real agent engine** over the scripted faux provider (`pa-daemon/src/worker.rs:457-497`,
  `pa-ai/src/providers/faux/script.rs:17-104`). It streams real deltas and executes `/goal`, `/autonomous` and
  `/compact` (V). Tool calls to `python_repl` (`pa-types/src/ai/mod.rs:269-274`) need the Python kernel, so they
  were not exercised.
- Prime's own end-to-end tests use the same seam: `pa-daemon/tests/agents_view_roster_e2e.rs:167-316`.

## 9. Pitfalls for the driver

1. Send `streamingBehavior:"followUp"` on every prompt. Otherwise a prompt after `abort` or `compact` is refused
   (section 6).
2. Never pass the Dirigent title as `create.name`: names must be unique daemon-wide. Create with
   `lifecycle:"resident"`.
3. Parse each message separately and tolerantly. A strict `Vec<AgentMessage>` rejects real frames (see the
   dependency decision in `P1-prime.md`).
4. The scripted engine's assistant content is a plain string, and its final text arrives only in `message_end`. Diff
   full text, not only deltas.
5. The prompt's own user message is echoed back as `message_start(user)`; de-duplicate it. User rows that Dirigent
   did not send (heartbeat fires, goal and autonomy continuations, other clients) start agent-initiated turns.
6. One prompt can produce several `agent_start`/`agent_end` pairs (goal continuation, autonomy, post-compaction
   resume) (V).
7. Do not forward Dirigent's own environment in `launchEnv`, and never `PRIME_AGENT_INTERNAL_*`.
8. Do not copy the TUI's stale-daemon replacement: it stops idle daemons with another `schemaId`.
