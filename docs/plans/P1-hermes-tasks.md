# Phase 1 Hermes tasks (P1-A3): builder specifications

Design and rationale: [P1-hermes.md](P1-hermes.md). Verified Hermes facts: [P1-hermes-interfaces.md](P1-hermes-interfaces.md)
(cited below as "ref §n").

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the rules in [P0.md](P0.md). Branch `feat/AGT-05-hermes-<task>`,
  Conventional Commit naming the task, for example `feat(hermes): ticket source and tunnel (P1-H1)`.
- Never run anything against a live Hermes, never configure real model credentials, never call a model. Tests use the
  fakes from H3 or the throwaway setup of H9. Fixtures are synthetic; a test fails on absolute home paths, e-mail
  addresses or key-like strings in fixture files.
- Shared contracts change only in H0. A task marked "after H0" implements its proposal parts only once H0 is merged;
  until then it ships the rest and keeps the proposal tests `#[ignore]`d with a reason.
- Blocking work (SQLite, file scans) runs in `spawn_blocking`. Tickets never appear in logs or `Debug` output.

---

## H0 Contract additions (planner task, needs Marco's approval)

Land proposals P1-P9 from P1-hermes.md §4.2 in `dirigent-types`, `dirigent-protocol` and
`dirigent-drivers/src/lib.rs`, reconciled with the other P1 plans (AGT-04 sub-agents, AGT-08 pickers, SES-01 resume),
and update ARCHITECTURE §3.

1. Every new type round-trips through serde; JSON written before H0 still decodes (defaults fill new fields).
2. Reducer tests: `Question` items resolve through `QuestionResolved`; `Compaction` items render in order;
   `UsageUpdated`, `ConfigOptionsChanged` and `SubagentsUpdated` change session state, not the item list.
3. The P0 ACP driver compiles unchanged apart from new optional fields; `just ci` is green.

## H1 `dirigent-hermes` foundation

New crate `crates/dirigent-hermes`; add its row to ARCHITECTURE §2.

```rust
pub struct HermesInstanceConfig {
    pub id: String, pub program: String, pub home: Option<PathBuf>, pub profiles: ProfileFilter,
    pub transport: Transport, pub warm_spare: bool,
}
pub enum ProfileFilter { All, Only(Vec<String>) }
pub enum Transport { Local, Ssh(SshTarget), Docker { container: String } }
pub struct SshTarget { pub destination: String, pub program: String, pub known_hosts: PathBuf, pub control_dir: PathBuf }
pub struct ProfileInfo { pub name: String, pub is_default: bool, pub home: Option<PathBuf> }
pub fn viewer_command(cfg: &HermesInstanceConfig, profile: &str) -> dirigent_acp::AgentCommand;
pub async fn scan_profiles(cfg: &HermesInstanceConfig) -> Result<Vec<ProfileInfo>, HermesError>;
pub async fn attach(cfg: &HermesInstanceConfig, profile: &str, start: bool) -> Result<AttachVerdict, HermesError>;
pub struct TicketSource { /* `hermes gateway tickets --serve` child */ }
impl TicketSource {
    pub async fn spawn(cfg: &HermesInstanceConfig) -> Result<Self, HermesError>;
    pub async fn mint(&self, purpose: TicketPurpose, profile: Option<&str>) -> Result<Ticket, HermesError>;
}
pub enum TicketPurpose { Interactive, NativeHttp, NativeProfileCreate, NativeProfileRegistry }
pub struct Tunnel { /* ssh -O forward */ }
impl Tunnel { pub async fn open(target: &SshTarget, remote_port: u16) -> Result<Self, HermesError>; pub fn local_addr(&self) -> SocketAddr; }
pub enum HermesError { NotInstalled, Verdict { exit_code: i32, state: String, reason_code: Option<String>, message: String }, Ticket(String), Ssh(String), Io(std::io::Error), Protocol(String) }
```

- `viewer_command` always passes `-p <profile> acp`; sets `HERMES_HOME` only when `home` is configured; removes every
  inherited `HERMES_*` variable. SSH adds `-T -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=..
  -o ControlMaster=auto -o ControlPath=<control_dir>/%C -o ControlPersist=60`; Docker uses `exec -i`, never `-t`.
- `scan_profiles` lists `default` plus the directories under `<root>/profiles/` (local transport; remote and Docker
  use `profiles.list` from H2). `attach` runs `gateway attach --json [--start]` and parses the verdict (ref §3.2).
- `TicketSource` reads the hello line, sends `{"id","purpose","profile"?}` lines, matches replies by id, restarts the
  child once when it exits, and fails pending requests with `HermesError::Ticket`.

Acceptance tests (`crates/dirigent-hermes/tests/`, shims are small scripts written to a tempdir):

1. `viewer_command` argv and env for local, SSH and Docker match golden values; no `HERMES_*` leaks.
2. `scan_profiles` on a temp tree returns `default`, `a`, `b` and ignores plain files.
3. The recorded verdicts parse: `absent` with exit 5, `ready` with `url`, `protocols` and `ticket`; exit codes 2-7
   map to `HermesError::Verdict` with the right fields.
4. `TicketSource` against a `--serve` shim mints all four purposes; a shim that exits is restarted once, then errors.
5. Garbage or truncated lines from either command give errors, never panics (loop over fixture fragments).
6. `Ticket`'s `Debug` output and the crate's log lines never contain the ticket value (log capture).
7. `Tunnel::open` builds `-O forward -L 127.0.0.1:<port>:127.0.0.1:<remote>` (argv check; real SSH runs in H10).

## H2 Gateway clients

Depends on H1 and the fake gateway from H3.

```rust
pub struct GatewayClient { /* hermes-gateway-v1 over tokio-tungstenite */ }
impl GatewayClient {
    pub async fn connect(url: &str, protocols: &[String]) -> Result<Self, HermesError>;
    pub async fn call<P: Serialize, R: DeserializeOwned>(&self, method: &str, params: P) -> Result<R, RpcError>;
    pub fn events(&self) -> tokio::sync::broadcast::Receiver<GatewayEvent>;
}
pub enum RpcError { OutOfSync { method: String }, Refused { code: i64, message: String }, Timeout, Closed, Decode(String) }
pub struct NativeHttp { /* reqwest, rustls */ }
impl NativeHttp {
    pub async fn get<R: DeserializeOwned>(&self, path: &str, profile: &str) -> Result<R, HermesError>;
    pub async fn send<B: Serialize, R: DeserializeOwned>(&self, method: Method, path: &str, profile: &str, body: &B) -> Result<R, HermesError>;
}
pub struct HermesInstance { /* config, TicketSource, optional Tunnel, lazy GatewayClient, NativeHttp */ }
```

- `connect` requires the echoed subprotocol `hermes-gateway-v1` and the `gateway.ready` event; sends `gateway.ping`
  every 20 s; request timeout 30 s; JSON-RPC errors 4000 and 4001 become `OutOfSync`.
- `NativeHttp` sends `x-hermes-gateway-ticket` with a fresh `native-http` ticket per request, never an `Origin`
  header, and `?profile=`. A 401 or 403 is retried once with a new ticket.
- Typed subset with unknown fields ignored: `RuntimeDescription`, `ProfileRow`, `SessionListPage`,
  `StoredTranscriptPage`, `SubagentRow`, `ModelOptions`, `SkillRow`, `SkillContent`, `LearningGraph`,
  `MemoryNode`, `CronJob`, `CronRun` (field lists from ref §3.1 and §3.3 and the OpenRPC file).
- `HermesInstance` ensures the gateway through `attach --start`, opens the tunnel for SSH, reconnects the WebSocket
  with backoff (1 s doubling to 30 s) and exposes `rpc()` and `http()`.

Acceptance tests (against `dirigent-fake-hermes`):

1. A wrong echoed subprotocol fails `connect`; a missing `gateway.ready` times out.
2. Ten concurrent calls get their own results; a stalled call fails with `Timeout` (paused time).
3. A call with an unknown parameter key yields `OutOfSync`.
4. The fake drops the socket: pending calls fail with `Closed`; the next call reconnects with a new ticket.
5. HTTP requests carry distinct tickets and no `Origin`; a refused ticket is retried once, then the error surfaces.
6. Every typed body decodes from fixtures with extra fields; truncated bodies give `Decode`, not a panic.
7. `HermesInstance` against an absent gateway runs `attach --start` once and then succeeds.

## H3 Fake Hermes

Two parts, no dependency on other H tasks.

- **`dirigent-fake-agent` scenarios** (`hermes-*`), each a scripted reproduction of ref §2: `hermes-basic` (chunks with
  `messageId`, tool call with diff, plan, `usage_update`, `session_info_update`), `hermes-permission` (`perm-check-1`
  card plus close update; `edit-approval-1` with diff), `hermes-elicitation` (`elicitation/create` when the client
  advertises `elicitation.form`, permission fallback otherwise), `hermes-config` (`configOptions`,
  `set_config_option`, guarded model confirmation, `config_option_update`), `hermes-load` (replay with user chunks,
  `compactionSummary`, `contentRefused`), `hermes-steer` (`/steer` answered while a turn runs; with no running turn
  it becomes a normal turn), `hermes-lost-turn`
  (prompt error with the `/discard` text).
- **`dirigent-fake-hermes` binary**, a stand-in for the `hermes` CLI: `--version`; `-p <profile> acp` runs the scenario
  named by `DIRIGENT_FAKE_HERMES_SCENARIO`; `gateway attach --json [--start]` (starts the fake gateway on
  `127.0.0.1:0` and records its port under `$HERMES_HOME`); `gateway tickets --probe|--serve`. The fake gateway serves
  the WebSocket methods H2 types and the HTTP routes of ref §3.3 from an in-memory model seeded from the temp
  `HERMES_HOME`, with single-use 30 s tickets and 4001 for unknown parameter keys.

Acceptance tests:

1. Each scenario's NDJSON output matches its golden file (ids normalised).
2. The fake gateway refuses reused tickets, missing tickets, `Origin` headers and unknown parameter keys.
3. `gateway attach --json` prints `absent` with exit 5 before `--start` and `ready` with exit 0 after it.
4. The binary works offline; the fixture scanner from the rules passes over all committed fixtures.

## H4 `dirigent-acp` compatibility for Hermes

Depends on H3's scenarios. Changes only `dirigent-acp` and its call sites in `dirigent-drivers::acp`.

```rust
pub struct AgentCommand { pub program: String, pub args: Vec<String>, pub env: Vec<(String, String)>, pub env_remove_prefixes: Vec<String> }
pub struct AcpSessionConfig { pub command: AgentCommand, pub cwd: PathBuf, pub handshake_timeout: Duration, pub load_session: Option<String> }
impl AcpSession {
    pub fn agent_session_id(&self) -> &str;
    pub async fn side_prompt(&self, text: String) -> Result<StopReason, AcpError>;
}
```

- Implement the left-to-right mapping of P1-hermes.md §4.1: `messageId` grouping, `user_message_chunk` items,
  tool-call materialisation for unannounced permission cards, `TitleChanged` from `session_info_update`, the
  `_meta.hermes` notices, debug logging for updates that need P3 or P4.
- `load_session: Some(id)` sends `session/load` instead of `session/new`; updates before the response are the
  initial transcript. `side_prompt` sends `session/prompt` without the busy flag and without turn events.
- Defaults keep P0 behaviour: `handshake_timeout` 90 s, no prefixes removed, `load_session` `None`.

Acceptance tests (`crates/dirigent-fake-agent/tests/acp_hermes.rs`):

1. `hermes-basic`: two `messageId`s give two `AgentMessage` items without a kind change; without `messageId` the P0
   rule holds.
2. `hermes-permission`: a `ToolCall` item precedes the `PermissionRequest`; after the answer that card is
   `Completed` (`Failed` on deny) and no extra "Tool call" card exists; the edit card carries its diff.
3. `hermes-load`: user and agent items arrive in replay order before `Idle`; the compaction summary and the refused
   prompt produce their notices.
4. `session_info_update` yields `TitleChanged`.
5. `side_prompt` during a running turn returns `EndTurn` while the turn continues.
6. With `env_remove_prefixes = ["HERMES_"]` the child sees no `HERMES_*` variable.
7. An agent that never answers `initialize` fails with `AcpError::Initialize` after the timeout (paused time).
8. Unknown updates and unknown `_meta` keys are ignored without a panic; all P0 tests still pass.

## H5 `HermesDriver`

Depends on H1 and H4; the P1, P2, P4, P5 and P8 parts after H0. Crates: `dirigent-drivers` (module `hermes`) and the
agents configuration in `dirigent-server` (`protocol = "hermes"`, keys from P1-hermes.md §3.2).

```rust
pub struct HermesDriver { /* AgentInfo, Arc<HermesInstance>, profile, warm spare */ }
impl HermesDriver {
    pub fn for_instance(instance: Arc<HermesInstance>, profiles: &[ProfileInfo]) -> Vec<HermesDriver>;
}
impl AgentDriver for HermesDriver { /* info(), start_session() */ }
```

- `AgentInfo { id: "hermes" or "hermes:<profile>", name: "Hermes" or "Hermes (<profile>)", protocol: Hermes }`;
  `available` is false when `hermes --version` fails.
- Lifecycle exactly as the table in P1-hermes.md §3.3; failure handling as §3.6. Close while running cancels and
  waits up to 5 s. A viewer exit gives the warning notice and `Failed`.
- Warm spare: after a session starts, a replacement viewer is spawned and initialised in the background; it is
  ended when the driver is dropped.
- After H0: `SessionHandle.agent_session_id`; `StartSession.resume` → `load_session`; `SetConfigOption`; `Steer`
  via `side_prompt("/steer ..")`, reported as a turn when Hermes admits it as a prompt; `Queue` as a driver-side FIFO
  sent after `TurnEnded`; `SubagentsUpdated` from polling `subagent.list` every second while running, plus
  `SteerSubagent` and `InterruptSubagent`.

Acceptance tests (`crates/dirigent-fake-agent/tests/hermes_driver.rs`, `program` = `dirigent-fake-hermes`):

1. Start emits `Starting`, `Idle`; the spawned argv contains `-p <profile> acp`.
2. A config with `profiles = "all"` over a temp tree yields drivers `hermes` and `hermes:coder`.
3. Close during a turn sends `session/cancel`, emits `TurnEnded(Cancelled)` and `Closed`; the viewer process is gone.
4. A viewer crash mid-turn emits the warning notice and `Failed`.
5. `hermes-lost-turn` emits a `Notice { Error }` containing `/discard` and returns to `Idle`.
6. With a 2 s fake `initialize` delay and `warm_spare = true`, the second session starts in under 1 s.
7. Two sessions: crashing one leaves the other able to finish a prompt.
8. After H0: resume replays history before `Idle`; `SetConfigOption` round-trips and a guarded model asks first;
   steer during a turn gets Hermes' reply and a steer racing the turn end runs as a turn; two queued texts run in
   order after the turn; plain prompts still get `Busy`; sub-agent rows from the fake gateway arrive as
   `SubagentsUpdated`.

## H6 Hermes history

Depends on H1 (H2 types for the remote mapping). Module `dirigent_hermes::history`; if the SES-02 plan's
`dirigent-history` crate exists when the task starts, also implement its parser trait as a thin adapter.

```rust
pub struct HermesStore { /* read-only rusqlite connection */ }
impl HermesStore {
    pub fn open(path: &Path) -> Result<Self, HistoryError>;
    pub fn list_sessions(&self, filter: &SessionFilter) -> Result<Vec<HermesSessionSummary>, HistoryError>;
    pub fn transcript(&self, session_id: &str) -> Result<HermesTranscript, HistoryError>;
    pub fn children(&self, session_id: &str) -> Result<Vec<HermesSessionSummary>, HistoryError>;
}
pub struct HermesSessionSummary { pub id: String, pub title: Option<String>, pub source: String, pub started_at: f64, pub last_activity_at: Option<f64>, pub cwd: Option<String>, pub model: Option<String>, pub message_count: u64, pub parent_id: Option<String>, pub lineage: Lineage, pub resumable: bool }
pub enum Lineage { Root, Compression, Branch, Reset, Subagent }
pub struct HermesTranscript { pub items: Vec<TranscriptItem>, pub warnings: Vec<String> }
pub fn map_stored_transcript(rows: &[StoredTranscriptRow]) -> HermesTranscript;
```

- Open with `mode=ro` and a busy timeout; probe `schema_version` and columns; implement ref §4 (lineage, display
  projection, ancestors first) and the mapping table of ref §4.1; `resumable` follows P1-hermes.md §3.3.
- `scripts/hermes-fixtures/generate.py` builds the synthetic stores with Hermes' own persistence code in a throwaway
  `HERMES_HOME` (outside the Hermes Docker image) and exports Hermes' display projection as the expected JSON. The
  builder verifies the Hermes APIs it calls against `persistence/conversation/messages.py:98-103` and
  `persistence_assembly.py` and documents the Hermes version used.

Acceptance tests:

1. Reading never modifies a fixture (hash of the database and WAL before and after).
2. Listing returns every synthetic session with the right source, title, times, lineage and `resumable` flag.
3. Each transcript equals Hermes' own projection (differential): order, compacted rows, skipped model-only rows,
   skipped duplicate tool copies, compression ancestors first.
4. Every row kind maps as in ref §4.1; a `todo` result also yields a `Plan`.
5. Unknown columns, a newer `schema_version`, a missing table and malformed JSON give partial results with warnings,
   never a panic.
6. Reads succeed while another connection holds a write transaction.
7. `map_stored_transcript` on gateway fixtures equals the local mapping of the same conversation.
8. A 10,000-message session lists and maps in under 500 ms in release mode.

## H7 Admin service and routes

Depends on H0 (P9) and H2. Crate `dirigent-server` (modules `admin.rs`, `admin/hermes.rs`, each under ~350 lines).

- A server-internal `AgentAdmin` trait (profiles, skills, memory, cron jobs, model catalog) with a Hermes
  implementation over `HermesInstance`; P9 routes dispatch by `agent_id` to the profile's instance.
- Writes go through Hermes only (native HTTP); Hermes' validation errors reach the user verbatim. Logs record the
  operation and the ids, never skill, memory or prompt text.

Acceptance tests (real listener, fake gateway):

1. Profiles are listed per instance.
2. Skills: list, read, save and toggle reach the fake with the right route, `profile` and a fresh ticket each.
3. Memory: entries come from the learning graph with their ids; edit and delete work; a stale id returns a conflict
   error the UI can show.
4. Cron: list, create, update, pause, resume, run now, delete and the run list work.
5. The model catalog lists providers and models with their authentication state.
6. Gateway down: 503 with Hermes' verdict message; an unauthenticated Dirigent request: 401.
7. Captured logs contain no skill, memory or prompt text.

## H8a UI: Hermes admin pages

Depends on H7. Pages per profile agent: Skills (categories, enable toggle, editor with the CHAT-01 Markdown preview),
Memory (MEMORY and USER lists with their character budgets, edit and delete), Cron jobs (table, form, pause, resume,
run now, runs), Profiles (list, describe; create, rename and delete behind a confirmation). Tests in the P0-T6 style
against a mocked API: rendering, each edit flow, error display, keyboard navigation; no JavaScript packages.

## H8b UI: session extras

Depends on H0 and H5. Composer pickers from `ConfigOptionsChanged`, the question dialog (text, choice, multi-select;
decline and cancel), the context meter from `UsageUpdated`, `Compaction` items, the sub-agent panel with steer and
interrupt, Steer and Queue actions while running, and "Resume" on Hermes history rows. One UI test per element plus
one flow test that folds a recorded `hermes-*` event stream.

## H9 Real Hermes contract suite and fake LLM

Depends on H5, H6 and H7.

- `dirigent-fake-llm`: an OpenAI-compatible `/v1/chat/completions` (streaming, tool calls) and `/v1/models` server
  scripted by JSON files; no network access.
- CI job `hermes-contract` (`just hermes-contract`): a clean container without s6, Hermes pinned to the version in
  ref (installation method and config keys verified by the builder against `hermes_cli/runtime_provider.py` and
  `hermes_cli/config_providers.py`), a throwaway home whose `config.yaml` points a custom provider at the fake LLM
  with a dummy key.

Tests (`#[ignore]` outside that job):

1. Text reply: streamed message, `TurnEnded(EndTurn)`, title update.
2. A terminal tool call asks for approval; allow once completes the card.
3. An edit approval shows the diff; deny fails the card.
4. A clarify question works through the question dialog (with P6) or the permission fallback.
5. Switching between two fake models through the config option.
6. Close, find the session in `state.db` history, resume it with full replay.
7. Admin round trips on the real gateway: skill toggle, cron create and delete, memory edit and delete on synthetic
   entries, profile list.
8. `DIRIGENT_RECORD=1` re-records the ACP and gateway fixtures normalised; CI fails when they differ from the
   committed ones.

## H10 Remote end to end over SSH

Depends on H9. A container pair (Hermes with sshd and the fake LLM; Dirigent as client), a key pair generated per
run, the host key confirmed through the first-connection flow. Runs H9 tests 1, 2, 6 and 7 over SSH, plus: a changed
host key is refused, a missing key gives a clear error, and a dropped tunnel reconnects.

