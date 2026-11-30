# P1 shared contracts (P1-C0)

Status: **authoritative**. This document and [P1-contracts-2.md](P1-contracts-2.md) define the final names and JSON
shapes of everything the five P1 plans add to the shared crates `dirigent-types`, `dirigent-protocol` and the driver
interface in `dirigent-drivers`, and the numbering of the store migrations. Where a plan's contract section differs,
this document wins; the plans keep their behaviour, tests and task split. The code landed with task P1-C0 on branch
`feat/P1-C0-contracts`: every type, variant, route and trait method below exists, and every new command is answered
with `Unsupported` until the task that implements it lands.

Plans: A1 history ([P1-history.md](P1-history.md) section 3), A2 Prime ([P1-prime.md](P1-prime.md),
[P1-prime-mapping.md](P1-prime-mapping.md) section 3, task T0), A3 Hermes ([P1-hermes.md](P1-hermes.md) P1 to P9,
task H0), A4 catalog ([P1-catalog-contracts.md](P1-catalog-contracts.md), task CAT-0), A5 conversation
([P1-conversation-contract.md](P1-conversation-contract.md), tasks CV-01 and CV-04). Task ids are qualified by plan
where they collide: `A1-H22` is history task H22, `A3-H6` is Hermes task H6.

## 1. Compatibility rules

1. **Additive only.** Existing names, fields and JSON shapes stay. Nothing is renamed or removed; where a type moved
   (`TokenUsage` from `dirigent-history` to `dirigent-types`) the old path re-exports it.
2. **New fields default.** Every field added to an existing type is `#[serde(default)]` (or `Option`), so P0 JSON
   (event logs, bodies, settings) still decodes. Optional fields are skipped when empty, so P0 values serialise
   byte-identically (tested with P0 samples).
3. **Variants only added.** Event and item enums gain variants at the end; existing tags never change.
4. **Tolerant enums where data comes from agents or is stored.** Status enums fed by agents end in
   `#[serde(other)] Other` (`CompactionStatus`, `SubagentStatus`, `ScheduleStatus`, `ScheduleRunStatus`,
   `GoalStatus`, `RefinementStatus`, `RosterStatus`, `ControlKind`, `ControlSource`, `AgentFeature`,
   `MemoryScope`); `CompactionReason` keeps unknown strings in `Other(String)`; `TranscriptItem` has
   `#[serde(other)] Unknown`, which every reducer ignores.
5. **Session events are not catch-all.** `SessionEventKind` is adjacently tagged; serde cannot skip the `data` of an
   unknown adjacent tag (checked: `#[serde(other)]` fails on a payload). So there is no `Unknown` event; a store or
   client that meets an event it cannot decode skips that one event with a warning instead of failing the session
   (rule for A5-CV-09 and the UI socket).
6. **JSON tagging.** Event enums: `#[serde(tag = "type", content = "data", rename_all = "snake_case")]`; unit
   variants carry no `data`. Items, statuses and requests with struct variants: internally tagged by `type` (or by
   the field named in the table). Plain string enums are `snake_case`.
7. **Not supported is not faked.** Capabilities an agent lacks are `false`; commands it lacks answer
   `DriverError::Unsupported` (HTTP 422 `unsupported`); the UI hides or disables the control.
8. **`dirigent-types` stays serde-only** and builds for wasm32; types that hold bytes (`PromptAttachment`,
   `PromptInput`) are never serialised.

## 2. Reconciliation decisions

| Topic | Proposals | Decision |
|---|---|---|
| Compaction | A2 `CompactionStarted/Ended` events, A3 `Compaction` item, A5 notice | One item `TranscriptItem::Compaction(Compaction)` with stable `id: CompactionId` and `status`; start and end are two `ItemAdded` with the same id (the second replaces the first). A2's events map onto it. |
| Steer | A2 `Steer`, A3 `Steer`, A5 `Steer { input }` | `SessionCommand::Steer { input: PromptInput, reply: Reply<SteerMode> }`; route `sessions/steer`; `SteerMode { Steered, SentAsPrompt }`; `NoActiveTurn` when no turn runs. Capability flag `steer` (P0 name kept). |
| Agent's session id | A3/A5 `agent_session_id`, A2 `AgentBinding` column | `AgentBinding { agent_session_id, handle, resume_path, cursor }`, reported by `SessionEventKind::AgentBound`; `SessionInfo.agent_session_id` mirrors its id for lists and history links; `SessionHandle.agent_session_id` when known at start. |
| Resume | A2 `resume_session(binding)`, A3/A5 `StartSession.resume` | `StartSession.resume: Option<AgentBinding>`; no separate trait method. Re-attach (A2) and lazy resume (A5) are both a start with a binding. |
| Session controls | A4 `SessionControls`/`SetControl`/`ControlsChanged`, A3 `ConfigOption`/`SetConfigOption`, A2 `SetModel`/`SetReasoning` | A4's model is the one: `SessionControls { options: Vec<ControlOption> }`, `ControlKind { Model, Reasoning, Mode, Speed, ModelSetting, Other }`, `ControlSource { ConfigOption, Mode, LegacyModel, Native, Other }`, `ControlValue { Select, Toggle }`. Model and reasoning are controls; `SessionCommand::SetControl`, route `sessions/control`, event `ControlsChanged`. `set_model` capability = a settable `Model` control exists. |
| Usage | A3 `UsageUpdated`, A5 context meter, A1 `TokenUsage` in history | `TokenUsage` (moved to `dirigent-types`, re-exported by `dirigent-history`) counts tokens; `ContextUsage { used, size, cost: Option<UsageCost>, last_turn: Option<TokenUsage> }` is the meter; one event `UsageUpdated(ContextUsage)`. History sessions keep `usage: TokenUsage`. |
| Global events | A1/A5 `GlobalEvent` + `ServerMessage::Global`, A2 `AgentEvent` + `ServerMessage::AgentEvent`, A4 `ServerMessage::Catalog` | One channel: `ServerMessage::Global { seq, event: GlobalEvent }`, same counter and replay ring as session events. Agent service events are `GlobalEvent::Agent(AgentEvent)`, catalog events `GlobalEvent::Catalog(CatalogEvent)`. No other `ServerMessage` variants. |
| Sub-agents | A2 roster children, A3 P8 delegate tree | `SubagentInfo { id, parent_id, name, label, goal, status, model, duration_ms, tool_count, last_tool, answer_preview }` as a flat list linked by `parent_id`; event `SubagentsUpdated { changed, removed, resync }`; cap `SUBAGENT_LIMIT = 512`, dropping the oldest finished entry first, never a running one. Actions through `SessionCommand::Subagent` and `SubagentAction { Steer, Cancel, Delete }`. |
| Questions | A3 P6 clarify/elicitation | `TranscriptItem::Question(QuestionRequest)` with `QuestionKind { Text, Choice { options, multi } }`, state `AwaitingInput`, `QuestionResolved` event, `SessionCommand::AnswerQuestion`, route `sessions/question`. |
| Session extras | A2 `SessionExtras` with own reducer | Folded into `SessionDetail` (with A5's capabilities, commands, usage, queue) and its reducer `SessionDetail::apply`; one detail per open session in `TranscriptResponse.detail`. |
| Driver errors | A2 `Unsupported/Rejected/NeedsLogin`, A4 `AuthRequired/Rejected`, A5 `Unsupported/NoActiveTurn` | `Unsupported(String)`, `NoActiveTurn`, `Rejected(String)`, `AuthRequired { methods, provider }` (A2's `NeedsLogin { provider }` is `AuthRequired` with a provider). |
| Error codes | A4 `AgentAuthRequired` 424, A5 `Unsupported` 422, A2 `NeedsLogin` | `unsupported` (422) and `agent_auth_required` (424); A2's `NeedsLogin` is `agent_auth_required`. `ErrorCode::http_status` is the single mapping. |
| `TranscriptReplaced` | A2 snapshot catch-up | Approved as an appended event (decisions): stored events are never rewritten; the reducer replaces the derived items and appends `TRANSCRIPT_RESYNC_NOTICE`. Drivers use it only when they cannot catch up incrementally. |
| Agent-owned admin data | A2 roster, saved sessions, factory, heartbeats; A3 profiles, skills, memory, cron, models | One driver method `agent_request(profile, AgentRequest) -> AgentResponse`, routes under `/api/v1/admin/*`. A2 heartbeats and A3 cron jobs are one type `ScheduledJob`. |
| History types | A1 section 3 (types in `dirigent-history`) | Wire types (`HistorySession`, `HistoryFilter`, `HistoryHit`, `HistorySnippet`, `HistorySourceStatus`) live in `dirigent-types::history` so the UI can use them without server crates; `dirigent-history` keeps its internal index types. |
| Profiles | A3 profile per session | `CreateSessionRequest.profile`, `StartSession.profile`, `SessionInfo.profile`; `AgentProfile` from `admin/profiles`. |
| Protocols | A2 `Prime`, A3 `Hermes`, A4 pi | `AgentProtocol { Acp, Prime, Hermes, PiRpc }`. |
| Settings | A5 `Settings`, A4 catalog and sandbox keys | One `Settings` document; A4's keys are its `catalog` and `sandbox` sections. Changed only by a validated JSON merge patch, broadcast as `GlobalEvent::SettingsChanged`. Secrets never enter it. |

## 3. `dirigent-types`

Every item is re-exported at the crate root. "Users" names the tasks that build on it; "Replaces" the proposal names
it supersedes (full map in [P1-contracts-2.md](P1-contracts-2.md) section 9).

### 3.1 Identifiers (`ids.rs`)

`String` newtypes with `#[serde(transparent)]`, `new`, `as_str`, `Display`, `From<&str>`/`From<String>`. New in P1:
`ProjectId`, `AttachmentId`, `QueueItemId`, `ScriptId`, `ScriptRunId` (A5), `CompactionId` (A2, A3, A5),
`QuestionId` (A3). P0 ids are unchanged.

### 3.2 Agents (`agent.rs`, `agent_event.rs`)

| Type | Shape | Users |
|---|---|---|
| `AgentProtocol` | `acp`, `prime`, `hermes`, `pi_rpc` | A2-T6, A3-H5, A4 CAT-2 |
| `AgentInfo` | P0 fields + `runtime: Option<AgentRuntimeStatus>` (default `None`) | A2-T8, A3-H8a |
| `AgentCapabilities` | P0 flags + `resume_session`, `reattach`, `compact`, `goals`, `autonomy`, `subagents`, `heartbeats`, `refinement`, `export`; struct-level `#[serde(default)]` | all drivers |
| `AgentRuntimeStatus` | `{ connected, version?, features: Vec<AgentFeature>, message? }` | A2-T7, A3-H7 |
| `AgentFeature` | `roster`, `schedules`, `saved_sessions`, `factory`, `profiles`, `skills`, `memory`, `models`, `other` | gates the `admin/*` pages |
| `AgentEvent` | `{ agent_id, kind: AgentEventKind }` | A2-T6/T7, A3-H7 |
| `AgentEventKind` | adjacent: `status(AgentRuntimeStatus)`, `roster_updated { changed, removed, resync }`, `schedules_changed`, `model_catalog_changed` | idem |
| `RosterEntry`, `RosterStatus` | one session of the agent's service; `running`, `idle`, `inactive`, `other` | A2-T7/T8 |

Per-agent features that are not per-session (roster, factory, profiles, ...) are `AgentFeature`s on the agent,
not `AgentCapabilities` flags: A2's `roster` and `factory` flags moved there.

### 3.3 Sessions (`session.rs`, `detail.rs`)

| Type | Shape | Users |
|---|---|---|
| `SessionState` | P0 + `awaiting_input` (a question waits); `is_busy()` is true for `Running`, `AwaitingPermission`, `AwaitingInput` | A3-H5, UI |
| `SessionInfo` | P0 + `project_id`, `archived_at_ms`, `forked_from: ForkOrigin`, `activity: ActivityMark`, `agent_session_id`, `profile`, all optional | A5-CV-09/14/15/16/26, A1-H22, A3-H5 |
| `ForkOrigin`, `ForkKind` | `{ session_id, title, anchor: MessageId, kind }`; `after_reply`, `before_message` | A5-CV-26 |
| `ActivityMark`, `ActivityOutcome` | `{ at_ms, outcome, unhandled }`; `finished`, `cancelled`, `failed` | A5-CV-16 |
| `TitleSource` | `default`, `auto`, `agent`, `user`; `accepts(new)` decides whether a title may replace another | A5-CV-14 |
| `AgentBinding` | `{ agent_session_id, handle?, resume_path?, cursor? }` | A2-T6/T7, A3-H5, A5-CV-11/25 |
| `SessionDetail` | `{ capabilities, commands, usage?, queue, controls?, goal?, autonomy?, subagents, refinement?, heartbeat? }`, `#[serde(default)]`; `apply(&SessionEventKind)` folds the metadata events | server, UI |

### 3.4 Transcript (`transcript/`)

`TranscriptItem` stays internally tagged by `type`. Additions:

| Item / type | Shape | Users |
|---|---|---|
| `UserMessage` | P0 + `attachments: Vec<AttachmentMeta>` (omitted when empty, so P0 JSON is byte-identical) | A5-CV-13 |
| `Compaction(Compaction)` | `{ id: CompactionId, status, reason?, summary?, tokens_before?, error?, will_retry }` | A2-T5, A3-H5, A5-CV-05/17 |
| `CompactionStatus` | `in_progress`, `completed`, `failed`, `cancelled`, `other` | idem |
| `CompactionReason` | `manual`, `threshold`, `overflow`, any other string kept | idem |
| `AgentNote` | `{ kind, text }`: a row the agent produced that is neither reply nor tool call (slash-command echo, goal context, autonomy status); `Notice` stays Dirigent's own | A2-T5/T8 |
| `Question(QuestionRequest)` | `{ id: QuestionId, message, kind: QuestionKind, resolution? }` | A3-H5/H8b |
| `QuestionKind` | tagged `type`: `text`, `choice { options: [QuestionOption { id, name }], multi }` | idem |
| `QuestionResolution` | tagged `outcome`: `answered { answers }`, `declined`, `cancelled` | idem |
| `Unknown` | `#[serde(other)]`: an item type from a newer build; ignored | all readers |

`TRANSCRIPT_RESYNC_NOTICE` is the fixed text of the notice the reducer appends after `TranscriptReplaced`.

### 3.5 Conversation features (`attachment.rs`, `queue.rs`, `context.rs`, `project.rs`)

| Type | Shape | Users |
|---|---|---|
| `AttachmentKind`, `AttachmentMeta` | `image`, `text`, `terminal_output`; `{ id, name, mime, kind, size }` | A5-CV-13/20 |
| `PromptAttachment`, `PromptInput` | bytes in `Arc<Vec<u8>>`; `{ text, attachments, context? }`; not serialisable | drivers |
| `QueuedMessage`, `QueueState` | `{ id, text, attachments, created_at_ms }`; `{ items, paused }` | A5-CV-09/12/19 |
| `SteerMode` | `steered`, `sent_as_prompt` | A5-CV-12, A2-T6, A3-H5 |
| `TokenUsage` | `{ input_tokens, output_tokens, cache_read_tokens, cache_write_tokens }`, `total()`, `add()` | A1, A5-CV-17/21 |
| `ContextUsage`, `UsageCost` | `{ used, size, cost?, last_turn? }`; `{ amount_micros, currency }` | A5-CV-05/21, A3-H5, A2-T5 |
| `AgentCommandInfo` | `{ name, description, input_hint? }`; `compaction_command(&[..])` finds `compact` | A5-CV-05/17 |
| `ProjectInfo`, `ProjectScript`, `ScriptKind` | A5 contract section 1 | A5-CV-10/15/23 |
| `ScriptRun`, `ScriptRunStatus`, `ScriptRunEvent` | runs in memory; events `started`, `output { run_id, offset, text }`, `ended` | idem |

### 3.6 Controls and extras (`controls.rs`, `subagent.rs`, `extras.rs`, `schedule.rs`, `admin.rs`)

| Type | Shape | Users |
|---|---|---|
| `SessionControls`, `ControlOption`, `ControlChoice` | `{ options }`; `{ id, name, description?, kind, source, value, choices }`; `get(id)` | A4 CAT-8/15/19, A2-T6, A3-H5 |
| `ControlKind`, `ControlSource`, `ControlValue` | see section 2; `ControlValue` is externally tagged: `{"select": "id"}`, `{"toggle": true}` | idem |
| `SubagentInfo`, `SubagentStatus`, `SubagentAction` | section 2; status `running`, `done`, `error`, `cancelled`, `other`; action tagged `type`: `steer { text }`, `cancel`, `delete` | A2-T5/T8, A3-H5/H8b |
| `GoalInfo`, `GoalStatus`, `GoalCommand` | A2 goals; commands `set { objective, token_budget? }`, `pause`, `resume`, `clear`, `status` | A2-T6/T8 |
| `AutonomyInfo`, `AutonomyLimits`, `AutonomyCommand` | A2 autonomy; `on { limits }`, `off`, `status` | idem |
| `RefinementInfo`, `RefinementStatus` | A2 refinement | idem |
| `HeartbeatCommand` | `set { schedule, prompt, delivery }`, `pause`, `resume`, `clear`, `get` | idem |
| `ExtensionCommand`, `ExtensionResult` | adjacent: `goal`, `autonomy`, `refine { instructions? }`, `heartbeat`; result `done`, `heartbeat(ScheduledJob?)` | idem |
| `ExportFormat` | `html`, `jsonl` | A2-T6, A3 later |
| `ScheduledJob`, `ScheduleDraft`, `ScheduleAction`, `ScheduleRun` | one type for A2 heartbeats and A3 cron jobs; actions `pause`, `resume`, `run_now`, `stop`, `delete` | A2-T7/T8, A3-H7/H8a |
| `AgentProfile`, `SkillSummary`, `SkillDocument`, `Memory*`, `Model*` | A3 P9 admin data | A3-H7/H8a |
| `SavedSession`, `SavedSessionPage`, `FactoryRun`, `FactoryOverview` | A2 saved sessions and factory | A2-T7/T8 |

### 3.7 Catalog, settings, history, global events

- `catalog::*` is A4 contract sections A to D verbatim, except `CatalogEvent`, which is adjacently tagged
  (`{"type", "data"}`) because its `login` payload `LoginEvent` uses the `type` key itself (internal tagging would
  emit `type` twice).
- `Settings` (`settings.rs`, `settings_agents.rs`, `shortcuts.rs`): sections `general`, `conversation`,
  `attachments`, `shortcuts`, `appearance` (A5) and `catalog`, `sandbox` (A4). `#[serde(default)]` everywhere and
  `deny_unknown_fields` per section. Parsing chords and `Settings::apply_patch`/`validate` are logic for A5-CV-01.
- `history::*`: `HistorySession`, `HistoryFilter`, `HistoryHit`, `HistorySnippet`, `HistorySourceStatus`, the wire
  types of A1 section 3.
- `GlobalEvent` (adjacent): `project_upserted(ProjectInfo)`, `project_removed { id }`, `script_run(ScriptRunEvent)`,
  `settings_changed(Box<Settings>)`, `history_changed { revision }` (at most one per second), `catalog(CatalogEvent)`,
  `agent(AgentEvent)`.

## 4. Session events (`event.rs`)

New `SessionEventKind` variants, in declaration order after the P0 ones. "Log" says whether the server appends the
event to the session's event log (`persists_in_log()`); events marked "no" update the session row and are broadcast
with their sequence number, and a reloading client reads their state from `SessionInfo` or `SessionDetail`.

| Variant | Payload | Log | Reducer | Emitted by |
|---|---|---|---|---|
| `QuestionResolved` | `{ id: QuestionId, resolution }` | yes | sets the question's resolution | drivers (A3-H5) |
| `TranscriptReplaced` | `{ items: Vec<TranscriptItem> }` | yes | replaces the items, appends the resync notice | A2-T5/T6 |
| `AgentBound` | `AgentBinding` | no | `SessionInfo.agent_session_id` (server) | drivers |
| `CapabilitiesChanged` | `AgentCapabilities` | no | `SessionDetail.capabilities` | drivers, server after start |
| `CommandsChanged` | `Vec<AgentCommandInfo>` | no | `SessionDetail.commands` | A5-CV-05, A2, A3 |
| `UsageUpdated` | `ContextUsage` | no | `SessionDetail.usage` | A5-CV-05, A2, A3 |
| `ControlsChanged` | `SessionControls` | no | `SessionDetail.controls` | A4 CAT-8, A2, A3 |
| `QueueChanged` | `QueueState` | no | `SessionDetail.queue` | server (A5-CV-12) |
| `ArchivedChanged` | `{ archived_at_ms: Option<i64> }` | no | `SessionInfo.archived_at_ms` (server, UI) | server (A5-CV-14) |
| `ActivityChanged` | `ActivityMark` | no | `SessionInfo.activity` | server (A5-CV-16) |
| `Deleted` | none | no | clients drop the session | server (A5-CV-14) |
| `SubagentsUpdated` | `{ changed, removed, resync }` | no | `SessionDetail.subagents`, capped at 512 | A2-T5, A3-H5 |
| `GoalUpdated` | `Option<GoalInfo>` | no | `SessionDetail.goal` | A2-T5 |
| `AutonomyUpdated` | `AutonomyInfo` | no | `SessionDetail.autonomy` | A2-T5 |
| `RefinementUpdated` | `RefinementInfo` | no | `SessionDetail.refinement` | A2-T5 |
| `HeartbeatUpdated` | `Option<ScheduledJob>` | no | `SessionDetail.heartbeat` | A2-T5 |

Item events reuse `ItemAdded`: a `Compaction` or `Question` whose id is already in the transcript replaces that item
in place; otherwise it is appended. `Transcript::apply` handles every variant (metadata variants leave the transcript
unchanged); `SessionDetail::apply` handles the metadata variants. Both are exhaustive matches, so a new variant cannot
be forgotten. `StateChanged(AwaitingInput)` accompanies an open question exactly as `AwaitingPermission` accompanies a
permission request.

Continued in [P1-contracts-2.md](P1-contracts-2.md): protocol, driver interface, store migrations, name map, and what
each track still has to build.
