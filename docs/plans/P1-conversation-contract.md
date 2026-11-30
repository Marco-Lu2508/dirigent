# P1 conversation: proposed contract (not applied)

> **Contract names:** [P1-contracts.md](P1-contracts.md) (with [part 2](P1-contracts-2.md)) is authoritative for every shared type, variant, field, route, error code and migration number; where this plan differs, the contract wins.

Part of [P1-conversation.md](P1-conversation.md), section (g). Everything here is a proposal for the integrator and for
tasks CV-01 (types), CV-02 (SQL), CV-04 (protocol and driver). Items are shortened: every public item gets a doc
comment (`missing_docs` is on), derives follow the surrounding code (`Debug, Clone, PartialEq, Eq, Serialize,
Deserialize`, plus `Copy` and `Default` where shown). The definitions were compiled in a scratch copy of the worktree
(never committed): `cargo test -p dirigent-types` passed with the types, and `cargo check --workspace --all-targets`
gave the list of fix sites named in CV-01 and CV-04. Details: section Verification in
[P1-conversation.md](P1-conversation.md).

Wire rules that apply to all of it: new fields on existing structs are `#[serde(default)]` (and
`skip_serializing_if` for options and vectors), so P0 data and old browsers keep working; settings structs use
`deny_unknown_fields`; every enum keeps the adjacent tag `{"type": ..., "data": ...}` already used by events.

## 1. `dirigent-types`

New files: `attachment.rs`, `queue.rs`, `context.rs`, `project.rs`, `settings.rs`, `shortcuts.rs`, `global.rs`; changed:
`ids.rs`, `agent.rs`, `session.rs`, `event.rs`, `transcript.rs`, `lib.rs` (flat re-exports of every new public item).

```rust
// ids.rs: id_type! (existing macro) for
ProjectId, QueueItemId, AttachmentId, ScriptId, ScriptRunId, CompactionId

// agent.rs: AgentCapabilities (Copy, Default) gets one field
#[serde(default)] pub resume_session: bool,   // ACP session/resume

// attachment.rs
pub enum AttachmentKind { Image, Text, TerminalOutput }                 // snake_case
pub struct AttachmentMeta { pub id: AttachmentId, pub name: String, pub mime: String, pub kind: AttachmentKind, pub size: u64 }
pub struct PromptAttachment { pub meta: AttachmentMeta, pub data: Arc<Vec<u8>> }    // not serde
pub struct PromptInput { pub text: String, pub attachments: Vec<PromptAttachment>, pub context: Option<String> } // not serde, Default

// queue.rs
pub struct QueuedMessage { pub id: QueueItemId, pub text: String, pub attachments: Vec<AttachmentMeta>, pub created_at_ms: i64 }
pub struct QueueState { pub items: Vec<QueuedMessage>, pub paused: bool }   // Default

// context.rs
pub struct UsageCost { pub amount_micros: i64, pub currency: String }        // micros keep SessionEventKind: Eq
pub struct ContextUsage { pub used: u64, pub size: u64, pub cost: Option<UsageCost> }
pub struct AgentCommandInfo { pub name: String, pub description: String, pub input_hint: Option<String> }
pub const COMPACTION_COMMANDS: &[&str] = &["compact"];
pub fn compaction_command(commands: &[AgentCommandInfo]) -> Option<&AgentCommandInfo>;  // case-insensitive, strips '/'
```

```rust
// session.rs: SessionInfo gets four optional fields (all #[serde(default, skip_serializing_if = "Option::is_none")])
pub project_id: Option<ProjectId>,  pub archived_at_ms: Option<i64>,
pub forked_from: Option<ForkOrigin>, pub activity: Option<ActivityMark>,

pub enum ForkKind { AfterReply, BeforeMessage }                               // snake_case
pub struct ForkOrigin { pub session_id: SessionId, pub title: String, pub anchor: MessageId, pub kind: ForkKind }
pub enum ActivityOutcome { Finished, Cancelled, Failed }                      // snake_case
pub struct ActivityMark { pub at_ms: i64, pub outcome: ActivityOutcome, pub unhandled: bool }
pub enum TitleSource { Default, Auto, Agent, User }                           // Copy, snake_case
impl TitleSource { pub fn accepts(self, new: Self) -> bool }  // new == User || (self != User && rank(new) >= rank(self))
pub struct SessionDetail { pub capabilities: AgentCapabilities, pub commands: Vec<AgentCommandInfo>,
                           pub usage: Option<ContextUsage>, pub queue: QueueState }   // Default, every field #[serde(default)]
```

```rust
// event.rs: SessionEventKind gets seven variants (JSON: {"type": "...", "data": ...}; unit variant has no data)
QueueChanged(QueueState), UsageUpdated(ContextUsage), CapabilitiesChanged(AgentCapabilities),
CommandsChanged(Vec<AgentCommandInfo>), ArchivedChanged { archived_at_ms: Option<i64> },
ActivityChanged(ActivityMark), Deleted,
impl SessionEventKind {
    /// false for exactly the seven variants above: they are broadcast, never appended to the event log.
    pub fn persists_in_log(&self) -> bool
}

// transcript.rs
TranscriptItem::UserMessage { id, text, #[serde(default, skip_serializing_if = "Vec::is_empty")] attachments: Vec<AttachmentMeta> }
TranscriptItem::Compaction { id: CompactionId, status: CompactionStatus, #[serde(default, skip_serializing_if = "Option::is_none")] summary: Option<String> }
pub enum CompactionStatus { InProgress, Completed, Failed, Cancelled }       // Copy, snake_case
// Transcript::apply: the seven new events change nothing; ItemAdded(Compaction) with a known id replaces that item.
```

```rust
// project.rs
pub enum ScriptKind { Setup, Run }                                            // snake_case
pub struct ProjectScript { pub id: ScriptId, pub kind: ScriptKind, pub name: String, pub command: String,
                           pub sort_order: i64, pub last_exit_code: Option<i32> }
pub struct ProjectInfo { pub id: ProjectId, pub name: String, pub path: String, pub color: Option<String>,
                         pub default_agent: Option<AgentId>, pub sort_order: i64,
                         pub scripts: Vec<ProjectScript>, pub created_at_ms: i64 }
pub enum ScriptRunStatus { Running, Succeeded, Failed, Stopped }             // Copy, snake_case
pub struct ScriptRun { pub id: ScriptRunId, pub project_id: ProjectId, pub script_id: ScriptId, pub name: String,
                       pub status: ScriptRunStatus, pub started_at_ms: i64, pub ended_at_ms: Option<i64>,
                       pub exit_code: Option<i32>, pub output_len: u64 }
pub enum ScriptRunEvent { Started(ScriptRun), Output { run_id: ScriptRunId, offset: u64, text: String }, Ended(ScriptRun) }

// global.rs: events that belong to no session; adjacent tag like SessionEventKind
pub enum GlobalEvent { ProjectUpserted(ProjectInfo), ProjectRemoved { id: ProjectId },
                       ScriptRun(ScriptRunEvent), SettingsChanged(Settings) }
```

```rust
// shortcuts.rs: chord grammar "Mod+Enter": modifiers Mod|Ctrl|Alt|Shift|Meta (aliases Control, Option, Cmd, Command),
// one key: Enter Escape Tab Space Backspace Delete Arrow* Home End PageUp PageDown, F1..F12, or one character.
pub struct Chord { pub modkey: bool, pub ctrl: bool, pub alt: bool, pub shift: bool, pub meta: bool, pub key: String }
impl Chord { pub fn parse(text: &str) -> Result<Self, ShortcutError>;   // case-insensitive, spaces around '+' allowed
             pub fn canonical(&self) -> String; }                       // "Mod+Ctrl+Alt+Shift+Meta+Key" order
pub enum ShortcutError { Invalid(String), Conflict(String) }            // Display + std::error::Error by hand (types has no thiserror)
pub struct ShortcutSettings { pub send: String, pub newline: String, pub queue: String, pub steer: String, pub cancel: String }
// defaults: Enter, Shift+Enter, Enter, Mod+Enter, Escape
impl ShortcutSettings { pub fn validate(&self) -> Result<(), ShortcutError> }
// validate: every chord parses; no duplicates within {send, newline} or within {queue, steer, newline, cancel}
// (send and queue may be equal: they apply in different situations).

// settings.rs: every struct #[serde(default, deny_unknown_fields)]
pub struct Settings { pub general: GeneralSettings, pub conversation: ConversationSettings, pub attachments: AttachmentSettings,
                      pub shortcuts: ShortcutSettings, pub appearance: AppearanceSettings }
pub struct GeneralSettings { pub default_agent: Option<AgentId>, pub default_project: Option<ProjectId>, pub project_roots: Vec<String> }
pub struct ConversationSettings { pub auto_title: bool /*true*/, pub queue_pause_after_cancel: bool /*true*/,
                                  pub fork_replay_max_chars: u32 /*60_000*/, pub expand_thoughts: bool /*false*/ }
pub struct AttachmentSettings { pub max_image_bytes: u64 /*10 MiB*/, pub max_text_bytes: u64 /*256 KiB*/,
                                pub max_per_message: u32 /*8*/, pub max_total_bytes: u64 /*25 MiB*/ }
pub struct AppearanceSettings { pub theme: ThemeMode /*System*/, pub text_size: TextSize /*Medium*/ }
pub enum ThemeMode { System, Light, Dark }   pub enum TextSize { Small, Medium, Large }      // Copy, snake_case
pub struct SettingsError(pub String);                                                       // Display + Error by hand
impl Settings {
    /// RFC 7386 merge patch: objects merge, null resets a key to its default, other values replace.
    pub fn apply_patch(&self, patch: &serde_json::Value) -> Result<Settings, SettingsError>;
    /// Ranges: image 1 KiB..=50 MiB, text 1 KiB..=2 MiB, per message 1..=20, total >= image and <= 100 MiB,
    /// replay 1_000..=500_000, at most 32 project roots, each absolute; then ShortcutSettings::validate.
    pub fn validate(&self) -> Result<(), SettingsError>;
}
```

## 2. `dirigent-protocol`

`routes.rs` gets 26 constants (all `POST` with a JSON body except where noted); `attachment_path(&AttachmentId)` builds
the `GET` path. Request and response bodies live in `api.rs`.

| Route | Body | Response | Task |
|---|---|---|---|
| `/api/v1/sessions/resume`, `archive`, `restore`, `delete`, `compact`, `queue/clear`, `queue/resume` | `SessionRef` | `Ack` (queue routes: `QueueResponse`) | CV-25, CV-14, CV-17, CV-12 |
| `/api/v1/sessions/steer` | `SteerRequest { session_id, text, attachments }` | `SteerResponse { mode: steered \| sent_as_prompt }` | CV-12 |
| `/api/v1/sessions/queue/add`, `update`, `remove`, `reorder` | `QueueAddRequest`, `QueueUpdateRequest { session_id, item_id, text }`, `QueueItemRef`, `QueueReorderRequest { session_id, order }` | `QueueResponse { queue }` | CV-12 |
| `/api/v1/sessions/fork` | `ForkRequest { session_id, anchor }`, `ForkAnchor` tagged `kind`: `after_reply \| before_message`, each `{ message_id }` | `ForkResponse { session, prefill }` | CV-26 |
| `/api/v1/attachments/upload` | raw bytes; headers `x-dirigent-filename` (percent-encoded), optional `x-dirigent-kind: terminal_output` | `AttachmentMeta` | CV-13 |
| `GET /api/v1/attachments/{id}` | none | the bytes | CV-13 |
| `/api/v1/activity/clear` | `ActivityClearRequest { session_ids }` (empty = all handled) | `Ack` | CV-16 |
| `/api/v1/projects/add`, `update`, `remove` | `ProjectAddRequest { path, name }`, `ProjectUpdateRequest { project_id, name, color, default_agent, sort_order }` (empty string clears), `ProjectRef` | `ProjectInfo`, `ProjectInfo`, `Ack` | CV-15 |
| `/api/v1/projects/scripts/save`, `delete`, `run`, `stop`, `output` | `ScriptSaveRequest { project_id, script_id?, kind, name, command }`, `ScriptRef { project_id, script_id }`, `ScriptRef`, `ScriptRunRef { run_id }`, `ScriptOutputRequest { run_id, since }` | `ProjectInfo`, `ProjectInfo`, `ScriptRun`, `Ack`, `ScriptOutputResponse { run, offset, text }` | CV-15 |
| `/api/v1/settings/get`, `update` | `{}`, `SettingsUpdateRequest { patch }` | `Settings` | CV-16 |

Constants in `routes.rs`, in this order: `RESUME_SESSION`, `ARCHIVE_SESSION`, `RESTORE_SESSION`, `DELETE_SESSION`,
`FORK_SESSION`, `COMPACT_SESSION`, `STEER`, `QUEUE_ADD`, `QUEUE_UPDATE`, `QUEUE_REMOVE`, `QUEUE_REORDER`,
`QUEUE_CLEAR`, `QUEUE_RESUME`, `ATTACHMENT_UPLOAD`, `ATTACHMENT_GET` (`/api/v1/attachments/{id}`), `ACTIVITY_CLEAR`,
`PROJECT_ADD`, `PROJECT_UPDATE`, `PROJECT_REMOVE`, `SCRIPT_SAVE`, `SCRIPT_DELETE`, `SCRIPT_RUN`, `SCRIPT_STOP`,
`SCRIPT_OUTPUT`, `SETTINGS_GET`, `SETTINGS_UPDATE`. `SteerResponse.mode` is `SteerMode { Steered, SentAsPrompt }`.

Changed bodies: `PromptRequest.attachments: Vec<AttachmentId>`; `CreateSessionRequest.project_id: Option<ProjectId>`;
`TranscriptResponse.detail: SessionDetail`; `BootstrapResponse` +`projects: Vec<ProjectInfo>`, `settings: Settings`,
`runs: Vec<ScriptRun>`; `LIST_SESSIONS` accepts `ListSessionsRequest { archived: bool }` and `{}` still means active
sessions only (bootstrap lists active sessions only, a change from P0 that CV-14 makes). `ErrorCode::Unsupported`
maps to HTTP 422, code string `unsupported`. `ServerMessage::Global { seq, event: GlobalEvent }`.

## 3. `dirigent-drivers`

```rust
pub struct ResumeSpec { pub agent_session_id: String }
pub struct StartSession { pub cwd: PathBuf, pub env: Vec<(String, String)>, pub resume: Option<ResumeSpec> }
pub enum SessionCommand {
    Prompt { input: PromptInput, accepted: oneshot::Sender<Result<(), DriverError>> },   // was text: String
    Steer  { input: PromptInput, accepted: oneshot::Sender<Result<(), DriverError>> },   // only if capabilities.steer
    Cancel, AnswerPermission { request_id: PermissionRequestId, option_id: Option<String> }, Close,
}
pub struct SessionHandle { pub capabilities: AgentCapabilities, pub agent_session_id: Option<String>,
                           pub commands: mpsc::Sender<SessionCommand>, pub events: mpsc::Receiver<SessionEventKind> }
pub enum DriverError { /* existing */ Unsupported(String), NoActiveTurn }
```

Event contract items 5 to 7 (module docs): steer emits `ItemAdded(UserMessage)` while the state stays `Running`; a
resumed start emits one notice (`Info` restored, `Warning` fresh) before `Idle`; metadata arrives as `UsageUpdated`,
`CommandsChanged`, `TitleChanged` and never changes the state.

## 4. `dirigent-store`: `migrations/0002_conversation.sql`

Checked with SQLite 3.53.1 (Python `sqlite3`, `foreign_keys = ON` as in `store.rs:51`) by running the SQL below after
`0001_initial.sql` with a P0 session row present: the row survives with defaults, the 13 new columns exist, deleting a
project clears `sessions.project_id` and removes its scripts, deleting a session removes its queue items and attachment
references (the `attachments` row and the file stay until the garbage collection of CV-13), an unknown attachment or
script kind is refused, and `(project_id, name)` and `projects.path` are unique. `MIGRATIONS` in `migrations.rs` gets
the second entry (CV-02).

```sql
CREATE TABLE projects (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE, color TEXT, default_agent TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0, created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL);
CREATE TABLE project_scripts (
    id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('setup', 'run')), name TEXT NOT NULL, command TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0, last_exit_code INTEGER, last_run_at_ms INTEGER, UNIQUE (project_id, name));

ALTER TABLE sessions ADD COLUMN agent_session_id TEXT;      -- the agent's own id, for resume
ALTER TABLE sessions ADD COLUMN project_id TEXT REFERENCES projects (id) ON DELETE SET NULL;
ALTER TABLE sessions ADD COLUMN archived_at_ms INTEGER;
ALTER TABLE sessions ADD COLUMN title_source TEXT NOT NULL DEFAULT 'default';   -- default | auto | agent | user
ALTER TABLE sessions ADD COLUMN forked_from TEXT;           -- JSON ForkOrigin
ALTER TABLE sessions ADD COLUMN pending_context TEXT;       -- fork replay, cleared after the first accepted prompt
ALTER TABLE sessions ADD COLUMN capabilities TEXT;          -- JSON AgentCapabilities, last known
ALTER TABLE sessions ADD COLUMN usage TEXT;                 -- JSON ContextUsage, last reported
ALTER TABLE sessions ADD COLUMN commands TEXT;              -- JSON Vec<AgentCommandInfo>
ALTER TABLE sessions ADD COLUMN queue_paused INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN activity_at_ms INTEGER;
ALTER TABLE sessions ADD COLUMN activity_outcome TEXT;      -- finished | cancelled | failed
ALTER TABLE sessions ADD COLUMN activity_unhandled INTEGER NOT NULL DEFAULT 0;
CREATE INDEX sessions_project ON sessions (project_id);
CREATE INDEX sessions_archived ON sessions (archived_at_ms);

CREATE TABLE queue_items (
    id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    position INTEGER NOT NULL, text TEXT NOT NULL, attachment_ids TEXT NOT NULL DEFAULT '[]', created_at_ms INTEGER NOT NULL);
CREATE INDEX queue_items_order ON queue_items (session_id, position);

CREATE TABLE attachments (
    id TEXT PRIMARY KEY, sha256 TEXT NOT NULL, name TEXT NOT NULL, mime TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('image', 'text', 'terminal_output')), size INTEGER NOT NULL, created_at_ms INTEGER NOT NULL);
CREATE INDEX attachments_sha ON attachments (sha256);
CREATE TABLE attachment_refs (
    attachment_id TEXT NOT NULL REFERENCES attachments (id) ON DELETE CASCADE,
    session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    PRIMARY KEY (attachment_id, session_id)) WITHOUT ROWID;
```

Files live at `<data dir>/attachments/<sha256[0..2]>/<sha256>`; several `attachments` rows may share one file; a file is
deleted when no row with its hash remains. Settings use the existing key/value `settings` table, key `app`.

## 5. Rules that tie the contract together

- **Event log.** The forwarder appends only events with `persists_in_log()`. The seven others update session columns
  through the hooks of CV-07 and are broadcast with their normal sequence number. A browser that reloads gets their
  state from `SessionInfo`, `SessionDetail` and `BootstrapResponse`, never by replaying them.
- **Sequence.** `ServerMessage::Event` and `ServerMessage::Global` draw from one counter; resume after a gap works for
  both. The hub ring stores both kinds.
- **Sizes.** `SessionInfo` stays about 250 bytes; `SessionDetail` (commands, usage, queue) is loaded per open session.
- **Defaults.** Old rows and old clients decode: every added field has a serde default; the `0002` columns have
  defaults or allow NULL.
- **Errors.** `Unsupported` is for missing agent capability only; `BadRequest` for invalid input; `Conflict` for state
  (queue not empty, session busy, name taken); `NotFound` for ids; `AgentUnavailable` when a driver cannot start.
