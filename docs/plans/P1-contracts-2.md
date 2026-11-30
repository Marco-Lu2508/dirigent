# P1 shared contracts, part 2 (P1-C0)

Continues [P1-contracts.md](P1-contracts.md) (authoritative together with it).

## 5. `dirigent-protocol`

`PROTOCOL_VERSION` stays 1: every change is additive. Routes are constants in `routes.rs` (re-exported from its
submodules `conversation`, `catalog`, `history`, `admin`); bodies live in `api.rs` and its submodules of the same
names. All routes are `POST` with a JSON body and the CSRF header unless marked `GET`. A route whose task has not
landed answers `unsupported` (422) or `not_found` (404), never a fake success.

### 5.1 Changed P0 bodies

| Body | Added fields (all default) | Users |
|---|---|---|
| `BootstrapResponse` | `projects: Vec<ProjectInfo>`, `settings: Settings`, `runs: Vec<ScriptRun>` | A5-CV-15/16 |
| `CreateSessionRequest` | `project_id`, `sandbox: Option<bool>`, `profile`, `resume: Option<AgentBinding>`; `CreateSessionRequest::new(agent_id)` | A5, A4 CAT-15, A3-H5, A2-T7 |
| `TranscriptResponse` | `detail: SessionDetail` | A5-CV-07, A2-T7 |
| `PromptRequest` | `attachments: Vec<AttachmentId>` | A5-CV-13 |
| `LIST_SESSIONS` body | `ListSessionsRequest { archived }`; `{}` lists active sessions | A5-CV-14 |

### 5.2 New routes

| Constant | Path (`/api/v1/...`) | Body | Response | Owner |
|---|---|---|---|---|
| `RESUME_SESSION` | `sessions/resume` | `SessionRef` | `Ack` | A5-CV-25 |
| `ARCHIVE_SESSION`, `RESTORE_SESSION`, `DELETE_SESSION` | `sessions/archive`, `restore`, `delete` | `SessionRef` | `Ack` | A5-CV-14 |
| `FORK_SESSION` | `sessions/fork` | `ForkRequest { session_id, anchor: ForkAnchor }` | `ForkResponse { session, prefill? }` | A5-CV-26 |
| `COMPACT_SESSION` | `sessions/compact` | `CompactRequest { session_id, instructions? }` | `Ack` | A5-CV-17, A2-T7 |
| `STEER` | `sessions/steer` | `SteerRequest { session_id, text, attachments }` | `SteerResponse { mode }` | A5-CV-12 |
| `QUEUE_ADD`, `QUEUE_UPDATE`, `QUEUE_REMOVE`, `QUEUE_REORDER`, `QUEUE_CLEAR`, `QUEUE_RESUME` | `sessions/queue/{add,update,remove,reorder,clear,resume}` | `QueueAddRequest`, `QueueUpdateRequest`, `QueueItemRef`, `QueueReorderRequest`, `SessionRef`, `SessionRef` | `QueueResponse { queue }` | A5-CV-12 |
| `ATTACHMENT_UPLOAD` | `attachments/upload` | raw bytes, `ATTACHMENT_FILENAME_HEADER`, optional `ATTACHMENT_KIND_HEADER` | `AttachmentMeta` | A5-CV-13 |
| `ATTACHMENT_GET` | `GET attachments/{id}`, built by `attachment_path` | none | the bytes | A5-CV-13 |
| `ACTIVITY_CLEAR` | `activity/clear` | `ActivityClearRequest { session_ids }` | `Ack` | A5-CV-16 |
| `PROJECT_ADD`, `PROJECT_UPDATE`, `PROJECT_REMOVE` | `projects/{add,update,remove}` | `ProjectAddRequest`, `ProjectUpdateRequest`, `ProjectRef` | `ProjectInfo`, `ProjectInfo`, `Ack` | A5-CV-15 |
| `SCRIPT_SAVE`, `SCRIPT_DELETE`, `SCRIPT_RUN`, `SCRIPT_STOP`, `SCRIPT_OUTPUT` | `projects/scripts/{save,delete,run,stop,output}` | `ScriptSaveRequest`, `ScriptRef`, `ScriptRef`, `ScriptRunRef`, `ScriptOutputRequest` | `ProjectInfo`, `ProjectInfo`, `ScriptRun`, `Ack`, `ScriptOutputResponse` | A5-CV-15 |
| `SETTINGS_GET`, `SETTINGS_UPDATE` | `settings/{get,update}` | `{}`, `SettingsUpdateRequest { patch }` | `Settings` | A5-CV-16 |
| `SESSION_CONTROL` | `sessions/control` | `SetControlRequest { session_id, control_id, value }` | `Ack` | A4 CAT-15, A2-T7, A3-H7 |
| `ANSWER_QUESTION` | `sessions/question` | `QuestionAnswerRequest { session_id, request_id, answer }` | `Ack` | A3-H7 |
| `SUBAGENT_ACTION` | `sessions/subagent` | `SubagentActionRequest { session_id, subagent_id, action }` | `Ack` | A2-T7, A3-H7 |
| `SESSION_EXTENSION` | `sessions/extension` | `ExtensionRequest { session_id, command }` | `ExtensionResult` | A2-T7 |
| `SESSION_EXPORT` | `sessions/export` | `ExportRequest { session_id, format }` | `ExportResponse { url }` | A2-T7 |
| `EXPORT_DOWNLOAD` | `GET exports/{token}`, built by `export_path` | none | the file | A2-T7 |
| `CATALOG_LIST`, `CATALOG_REFRESH`, `CATALOG_REGISTRY` | `catalog/{list,refresh,registry}` | `{}` | `CatalogResponse`, `RegistryInfo`, `RegistryListResponse` | A4 CAT-14 |
| `AGENTS_VALIDATE`, `AGENTS_ADD` | `agents/{validate,add}` | `AddAgentRequest` (tagged `kind`: `registry`, `distribution`, `command`) | `ValidateResponse`, `CatalogEntry` | A4 CAT-14 |
| `AGENTS_UPDATE`, `AGENTS_REMOVE` | `agents/{update,remove}` | `UpdateAgentRequest`, `AgentRef` | `CatalogEntry`, `Ack` | A4 CAT-14 |
| `AGENTS_INSTALL`, `AGENTS_UNINSTALL`, `AGENTS_PIN`, `AGENTS_UPDATES` | `agents/{install,uninstall,pin,updates}` | `InstallRequest`, `UninstallRequest`, `PinRequest`, `UpdatesRequest` | `JobRef`, `JobRef`, `CatalogEntry`, `UpdatesResponse` | A4 CAT-14 |
| `AGENTS_PREFLIGHT`, `AGENTS_CONTROLS` | `agents/{preflight,controls}` | `PreflightRequest`, `AgentRef` | `AgentStatus`, `SessionControls` | A4 CAT-14/15 |
| `AUTH_INFO`, `AUTH_AUTHENTICATE`, `AUTH_LOGOUT` | `agents/auth/{info,authenticate,logout}` | `AgentRef`, `AuthenticateRequest`, `AgentRef` | `AuthInfo` | A4 CAT-14 |
| `LOGIN_START`, `LOGIN_INPUT`, `LOGIN_CANCEL`, `LOGIN_STATUS` | `logins/{start,input,cancel,status}` | `LoginStartRequest`, `LoginInputRequest`, `LoginRef`, `LoginRef` | `LoginRef`, `Ack`, `Ack`, `LoginStatus` | A4 CAT-14 |
| `JOBS_LIST`, `JOBS_CANCEL` | `jobs/{list,cancel}` | `{}`, `JobRef` | `JobsResponse`, `Ack` | A4 CAT-14 |
| `SANDBOX_STATUS`, `SANDBOX_CHECK`, `SANDBOX_STOP` | `sandbox/{status,check,stop}` | `{}`, `{}`, `WorkspaceRef` | `SandboxStatus`, `SandboxStatus`, `Ack` | A4 CAT-14 |
| `HISTORY_LIST`, `HISTORY_SEARCH` | `history/{list,search}` | `HistoryListRequest`, `HistorySearchRequest` | `HistoryListResponse`, `HistorySearchResponse` | A1-H22 |
| `HISTORY_TRANSCRIPT`, `HISTORY_STATUS`, `HISTORY_REFRESH`, `HISTORY_OPEN` | `history/{transcript,status,refresh,open}` | `HistoryRef`, `{}`, `HistoryRefreshRequest`, `HistoryRef` | `HistoryTranscriptResponse`, `HistoryStatusResponse`, `Ack`, `SessionInfo` | A1-H22 |
| `ADMIN_ROSTER`, `ADMIN_SAVED_SESSIONS`, `ADMIN_FACTORY` | `admin/{roster,saved-sessions,factory}` | `AdminRef`, `SavedSessionsRequest`, `FactoryRequest` | `RosterResponse`, `SavedSessionPage`, `FactoryOverview` | A2-T7 |
| `ADMIN_SCHEDULES`, `ADMIN_SCHEDULE_SAVE`, `ADMIN_SCHEDULE_ACTION`, `ADMIN_SCHEDULE_RUNS` | `admin/schedules`, `schedules/{save,action,runs}` | `AdminRef`, `ScheduleSaveRequest`, `ScheduleActionRequest`, `ScheduleRunsRequest` | `SchedulesResponse`, `ScheduledJob`, `Ack`, `ScheduleRunsResponse` | A2-T7, A3-H7 |
| `ADMIN_PROFILES`, `ADMIN_PROFILE_SAVE`, `ADMIN_PROFILE_DELETE` | `admin/profiles`, `profiles/{save,delete}` | `AdminRef`, `ProfileSaveRequest`, `ProfileDeleteRequest` | `ProfilesResponse`, `AgentProfile`, `Ack` | A3-H7 |
| `ADMIN_SKILLS`, `ADMIN_SKILL`, `ADMIN_SKILL_SAVE`, `ADMIN_SKILL_TOGGLE` | `admin/skills`, `skill`, `skill/{save,toggle}` | `AdminRef`, `SkillRef`, `SkillSaveRequest`, `SkillToggleRequest` | `SkillsResponse`, `SkillDocument`, `SkillDocument`, `Ack` | A3-H7 |
| `ADMIN_MEMORY`, `ADMIN_MEMORY_SAVE`, `ADMIN_MEMORY_DELETE` | `admin/memory`, `memory/{save,delete}` | `AdminRef`, `MemorySaveRequest`, `MemoryDeleteRequest` | `MemorySnapshot` | A3-H7 |
| `ADMIN_MODELS` | `admin/models` | `AdminRef` | `ModelCatalog` | A3-H7 |

Every `admin/*` body names `agent_id` and an optional `profile`; the server passes the request to that agent's
driver as an `AgentRequest` (section 7). `ADMIN_PROFILE_SAVE` and `ADMIN_PROFILE_DELETE` close a gap in A3: H8a
creates, renames and deletes profiles, but P9 listed no route for it.

### 5.3 WebSocket

`ServerMessage::Global { seq, event: GlobalEvent }` is the only addition. `Event` and `Global` share one sequence
counter and the hub's replay ring, so `Resume { since }` and `Resync` cover both; the client applies them in `seq`
order. There is no `ServerMessage::AgentEvent` (A2) and no `ServerMessage::Catalog` (A4): both travel as
`GlobalEvent::Agent` and `GlobalEvent::Catalog`.

### 5.4 Error codes

| Code | Status | Meaning |
|---|---|---|
| `unsupported` | 422 | the agent lacks the capability; only for capability, never for bad input |
| `agent_auth_required` | 424 | the agent needs a sign-in; the UI opens the agent's sign-in panel |

`ErrorCode::http_status()` gives every code's status (P0 codes unchanged: 400, 401, 403, 404, 409, 429, 500, 502).
A5 keeps `bad_request` for invalid input, `conflict` for state (busy, queue not empty, name taken, stale memory
entry) and `not_found` for ids.

## 6. Driver interface (`dirigent-drivers`)

```rust
pub struct StartSession { pub cwd: PathBuf, pub env: Vec<(String, String)>,
                          pub resume: Option<AgentBinding>, pub profile: Option<String> }   // Default, new(cwd)
pub struct SessionHandle { pub capabilities: AgentCapabilities, pub agent_session_id: Option<String>,
                           pub commands: mpsc::Sender<SessionCommand>, pub events: mpsc::Receiver<SessionEventKind> }
pub type Reply<T> = oneshot::Sender<Result<T, DriverError>>;
pub enum SessionCommand {
    Prompt { text, accepted }, Cancel, AnswerPermission { request_id, option_id }, Close,        // P0, unchanged
    PromptWith { input: PromptInput, accepted: Reply<()> },
    Steer { input: PromptInput, reply: Reply<SteerMode> },
    Compact { instructions: Option<String>, reply: Reply<()> },
    SetControl { control_id: String, value: ControlValue, reply: Reply<()> },
    AnswerQuestion { request_id: QuestionId, answer: QuestionResolution, reply: Reply<()> },
    Subagent { subagent_id: String, action: SubagentAction, reply: Reply<()> },
    Extension { command: ExtensionCommand, reply: Reply<ExtensionResult> },
    Export { format: ExportFormat, reply: Reply<Vec<u8>> },
}
pub trait AgentDriver: Send + Sync + 'static {
    fn info(&self) -> &AgentInfo;
    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>>;
    fn agent_events(&self) -> Option<broadcast::Receiver<AgentEvent>> { None }
    fn agent_request(&self, profile: Option<String>, request: AgentRequest)
        -> BoxFuture<'_, Result<AgentResponse, DriverError>> { /* Err(Unsupported) */ }
}
pub enum DriverError { NotFound(String), Spawn(String), Protocol(String), Exited(String), Busy, Closed,   // P0
                       Unsupported(String), NoActiveTurn, Rejected(String),
                       AuthRequired { methods: Vec<AuthMethodView>, provider: Option<String> } }
```

- `SessionCommand::refuse(error)` answers a command's reply channel (if it has one) and `name()` names it, so a driver
  refuses everything it does not support in one match arm. The ACP driver does exactly that for every new command
  until A5-CV-11/CV-18, A4 CAT-8/CAT-15 and A3-H4 land; it answers a start with `resume` with
  `Unsupported("resuming a session")` until A5-CV-11.
- `Prompt { text }` stays for text-only callers; the P1 server sends `PromptWith` (attachments, fork context).
- Server mapping of `DriverError` to `ErrorCode`: `NotFound`, `Spawn`, `Protocol`, `Exited` to
  `agent_unavailable`; `Busy`, `NoActiveTurn` to `conflict`; `Closed` to `not_found`; `Unsupported` to
  `unsupported`; `Rejected` to `bad_request`; `AuthRequired` to `agent_auth_required`.
- `AgentRequest` has one variant per `admin/*` route (`Roster`, `SavedSessions { cwd, cursor }`, `Factory { handle }`,
  `Schedules`, `SaveSchedule(ScheduleDraft)`, `ScheduleAction { job_id, owner, action }`, `ScheduleRuns { job_id }`,
  `Profiles`, `SaveProfile { name, previous_name, description }`, `DeleteProfile { name }`, `Skills`,
  `Skill { skill_id }`, `SaveSkill { skill_id, content }`, `ToggleSkill { skill_id, enabled }`, `Memory`,
  `SaveMemory { entry_id, text }`, `DeleteMemory { entry_id }`, `Models`); `AgentResponse` has the matching payloads
  plus `Done`. They are in-process types, not serialised.
- Event contract items 5 to 10 are in the module docs of `dirigent-drivers`: steer, resume notice, metadata events,
  questions with `AwaitingInput`, compaction items, and `TranscriptReplaced` only without incremental catch-up.
- `dirigent-acp` gains `AcpError::AuthRequired(Vec<AuthMethodView>)` (A4 CAT-7 produces it); the ACP driver maps it to
  `DriverError::AuthRequired`. `AcpSessionConfig::new` with `client_fs` and `agent_cwd` stays with A4 CAT-7: those
  fields need behaviour in the ACP client and are not shared contract.

## 7. Store migrations

The store tasks write the SQL; this section fixes numbers, owners and content.

| Version | File | Owner | Content |
|---|---|---|---|
| 1 | `0001_initial.sql` | P0 | unchanged |
| 2 | `0002_conversation.sql` | A5-CV-02 | A5 contract section 4 with two changes: the columns `capabilities`, `usage` and `commands` become one column `detail TEXT` (JSON `SessionDetail`; its `queue` stays in `queue_items` and is filled from there on read), and two columns are added: `agent_binding TEXT` (JSON `AgentBinding`; `agent_session_id` stays as its indexed copy) and `profile TEXT`. Still 13 new `sessions` columns. |
| 3 | `0003_catalog.sql` | A4 CAT-13 | A4 contract section G verbatim (was numbered `0002`) |

- A2-T7 needs no migration: it uses `agent_binding` from version 2 (its `set_agent_binding` and `agent_binding` store
  functions read and write that column).
- A1's history index is its own database owned by `dirigent-history`, with its own migration list starting at 1.
- Further migrations take the next free number in the order their tasks merge; the reviewer renumbers on conflict.

## 8. Proposal name to final name

| Plan | Proposal name | Final name |
|---|---|---|
| A2 | `SessionEventKind::CompactionStarted` / `CompactionEnded` | `ItemAdded(TranscriptItem::Compaction)` with the same `id`, status `in_progress`, then final |
| A2 | `SessionExtras`, `SessionExtras::apply` | `SessionDetail`, `SessionDetail::apply` |
| A2 | `AgentDriver::resume_session(binding)` | `start_session(StartSession { resume: Some(binding), .. })` |
| A2 | `SessionCommand::SetModel` / `SetReasoning` | `SessionCommand::SetControl` on the `Model` / `Reasoning` control |
| A2 | `capabilities.set_reasoning` | a `ControlKind::Reasoning` control in `ControlsChanged` |
| A2 | `capabilities.roster`, `capabilities.factory` | `AgentFeature::Roster`, `AgentFeature::Factory` in `AgentRuntimeStatus.features` |
| A2 | `DriverError::NeedsLogin { provider }`, `ErrorCode::NeedsLogin` | `DriverError::AuthRequired { methods: [], provider }`, `agent_auth_required` |
| A2 | `ServerMessage::AgentEvent { seq, event }` | `ServerMessage::Global { seq, event: GlobalEvent::Agent(..) }` |
| A2 | `TranscriptResponse.extras` | `TranscriptResponse.detail` |
| A2 | `CreateSessionRequest.adopt` | `CreateSessionRequest.resume: Option<AgentBinding>` |
| A2 | heartbeat types, `agents/heartbeats*` | `ScheduledJob`, `admin/schedules*`; a session's own heartbeat via `sessions/extension` |
| A2 | `agents/roster`, `agents/saved-sessions`, `agents/factory` | `admin/roster`, `admin/saved-sessions`, `admin/factory` |
| A2 | `sessions/model`, `sessions/reasoning` | `sessions/control` |
| A2 | `sessions/compact/abort` | `sessions/cancel` (cancels a running compaction too) |
| A2 | sessions binding column migration | column `agent_binding` in `0002_conversation.sql` |
| A3 | `SessionHandle.agent_session_id`, `SessionInfo.agent_session_id` (P1) | kept as proposed; plus `AgentBound(AgentBinding)` for later changes |
| A3 | `StartSession.resume: Option<String>`, `CreateSessionRequest.resume_agent_session_id` (P2) | `StartSession.resume: Option<AgentBinding>`, `CreateSessionRequest.resume: Option<AgentBinding>` |
| A3 | `UsageUpdated(Usage { context_used, context_size, turn })` (P3) | `UsageUpdated(ContextUsage { used, size, last_turn, cost })` |
| A3 | `ConfigOption { id, name, category, current, choices: Vec<ConfigChoice> }` (P4) | `ControlOption { id, name, description, kind, source, value, choices: Vec<ControlChoice> }` |
| A3 | `ConfigOptionsChanged(Vec<ConfigOption>)`, `SetConfigOption { id, value }`, `sessions/config` (P4) | `ControlsChanged(SessionControls)`, `SetControl { control_id, value, reply }`, `sessions/control` |
| A3 | capability `config_options` (P4) | none: a session supports controls when `ControlsChanged` lists any |
| A3 | `SessionCommand::Steer { text }` (P5) | `Steer { input: PromptInput, reply }` |
| A3 | `SessionCommand::Queue { text }`, route `/queue`, capability `queue` (P5) | none in the driver: the queue is server-side (`sessions/queue/*`, A5) and works for every agent |
| A3 | `QuestionRequest { request_id, message, kind: Text or Choice { choices, multi }, resolution }` (P6) | `QuestionRequest { id: QuestionId, message, kind: Text or Choice { options, multi }, resolution }` |
| A3 | `AnswerQuestion { request_id, answer: Accepted(..) or Declined or Cancelled }` (P6) | `AnswerQuestion { request_id, answer: QuestionResolution::Answered { answers } or Declined or Cancelled, reply }` |
| A3 | `TranscriptItem::Compaction { id, summary }` (P7) | `TranscriptItem::Compaction(Compaction { id, status, summary, .. })` |
| A3 | `SubagentInfo { id, parent_id, depth, .. }`, `SubagentsUpdated(Vec<SubagentInfo>)` (P8) | `SubagentInfo` without `depth` (derived from `parent_id`), `SubagentsUpdated { changed, removed, resync }` |
| A3 | `SteerSubagent { id, text }`, `InterruptSubagent { id }` (P8) | `Subagent { subagent_id, action: SubagentAction::Steer { text } or Cancel or Delete, reply }` |
| A3 | `CronJob`, `admin/cron`, `cron/save`, `cron/action` (P9) | `ScheduledJob`, `admin/schedules`, `schedules/save`, `schedules/action` (+ `schedules/runs`) |
| A4 | `ServerMessage::Catalog { event }` (not sequenced) | `ServerMessage::Global { seq, event: GlobalEvent::Catalog(..) }`; sequenced and replayed, harmless because each event carries full state |
| A4 | `CatalogEvent` internally tagged | adjacently tagged (`type`/`data`) |
| A4 | `Transcript.controls` set by `Transcript::apply` | `SessionDetail.controls` set by `SessionDetail::apply` |
| A4 | `SetControl { .., accepted }`, actor answers `Rejected("not supported yet")` | `SetControl { .., reply }`; drivers without controls answer `Unsupported` |
| A4 | `0002_catalog.sql` | `0003_catalog.sql` |
| A5 | `ResumeSpec { agent_session_id }` | `AgentBinding` (`AgentBinding::new(id)`) |
| A5 | `SessionCommand::Prompt { input }` | `SessionCommand::PromptWith { input, accepted }`; `Prompt { text }` kept |
| A5 | `Steer { input, accepted }` | `Steer { input, reply: Reply<SteerMode> }` |
| A5 | columns `capabilities`, `usage`, `commands` | column `detail` (JSON `SessionDetail`) |
| A1 | `TokenUsage` in `dirigent_history::meta` | `dirigent_types::TokenUsage` (re-exported at the old path) |
| A1 | wire types in `dirigent-history` | `dirigent_types::history::*` |

## 9. What the contract tasks still own

P1-C0 replaces the contract parts of A2-T0, A3-H0, A4 CAT-0, A5-CV-01 and A5-CV-04. Left for them:

- **A5-CV-01:** `Settings::apply_patch` and `validate`, `Chord::parse` and `canonical`, `ShortcutSettings::validate`
  (the types and the doc'd grammar exist). CV-04 has nothing left beyond the driver work of CV-11.
- **A4 CAT-0:** the golden JSON files under `crates/dirigent-types/tests/golden/` for the catalog types (round trips
  exist in `tests/p1_catalog.rs`).
- **A2-T0 and A3-H0:** nothing; their acceptance tests (round trips, P0 compatibility, reducers, defaults, a P0-only
  driver getting `Unsupported`) are in `crates/dirigent-types/tests/` and `crates/dirigent-drivers/src/tests.rs`.
