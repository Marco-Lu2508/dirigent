# P1-prime builder tasks (track A2, AGT-04)

These are the task specifications T0–T5 for the graph in [P1-prime.md](P1-prime.md) section (f). T6–T9 are in
[P1-prime-tasks-2.md](P1-prime-tasks-2.md).
- Wire names: [P1-prime-protocol.md](P1-prime-protocol.md).
- Event rules and the contract proposal: [P1-prime-mapping.md](P1-prime-mapping.md).

Every task follows "Rules for every task" in P1-prime.md and P0.md. It is done when `just fmt-check`, `just clippy`,
`just test` and its own numbered tests pass. Commit messages use the form `feat(prime): <title> (P1-A2-Tn)`.

---

## T0 Contract additions (approved subset)

**Gate.** Marco or Hermes approves the subset of [P1-prime-mapping.md](P1-prime-mapping.md) section 3 first. This is
the only task that may change shared contracts.

**Scope.**
- `dirigent-types`: the new `SessionEventKind` variants, a new `extras.rs` with payload types and the
  `SessionExtras` reducer, `TranscriptItem::Compaction` and `AgentNote`, `AgentEvent`/`RosterEntry`, and the new
  `AgentCapabilities` flags with `#[serde(default)]`.
- `dirigent-protocol`: `ServerMessage::AgentEvent`, `TranscriptResponse.extras`, `CreateSessionRequest.adopt`, route
  constants and bodies for section 3.6, and `ErrorCode::NeedsLogin`.
- `dirigent-drivers/src/lib.rs`: the new `SessionCommand` variants, `ExtensionResult`, `ResumeSession`, the default
  trait methods, `AgentRequest`/`AgentResponse`, and the new `DriverError` variants.
- The P0 ACP driver and the server compile unchanged. The server answers new commands with `Unsupported` until T7.

**Acceptance tests.**
1. Every new event variant round-trips through `serde_json` against a JSON golden string (one test per variant).
2. A golden file of P0 events, one per P0 variant, still deserializes byte-identically.
3. `Transcript::apply(TranscriptReplaced{items})` replaces all items, and `CompactionEnded` appends exactly one
   `Compaction`.
4. `SessionExtras::apply` covers all of the following:
   - goal set and clear;
   - autonomy;
   - a sub-agent upsert of an existing id, which replaces it;
   - a sub-agent remove;
   - the cap of 512, which drops the oldest finished entry first and never a running one;
   - heartbeat and model.
5. `AgentCapabilities` JSON from P0 (without the new keys) deserializes with all new flags `false`.
6. A dummy `AgentDriver` that implements only P0 methods returns `Err(DriverError::Unsupported)` from
   `resume_session` and `agent_request`, and `None` from `agent_events`.
7. `just ui-build` passes, so `dirigent-types` still builds for wasm32.

## T1 Real-Prime harness, fetch script, fixtures

**Files.**
- `scripts/fetch-prime-agent.sh`.
- `crates/dirigent-prime/{Cargo.toml, src/lib.rs}`: a skeleton, `publish = false`.
- `crates/dirigent-prime/tests/support/real_prime.rs`, `tests/record_fixtures.rs` and `tests/fixtures/`.
- The docs follow-ups from P1-prime.md section (b): the ARCHITECTURE wording, the THIRD_PARTY_NOTICES line, and
  `deny.toml` if it already exists.

**`fetch-prime-agent.sh <version>`.**
- Base URL: `PRIME_AGENT_DOWNLOAD_BASE_URL`, default `https://pub-728493de92a943e2a9b2d17b4719f318.r2.dev` (the
  installer's channel, `install.sh:161-165`).
- It downloads `releases/v<v>/prime-agent-<v>-<platform>.tar.gz` and `SHA256SUMS`, verifies the checksum and
  extracts into `${DIRIGENT_CACHE:-$HOME/.cache/dirigent}/prime-agent/<v>/`.
- It prints the binary path. Platforms are `linux-x64`, `linux-arm64`, `darwin-arm64` and `darwin-x64`
  (`install.sh:784-787`).
- It never runs `install.sh`.

**Harness API** (test support, not public):

```rust
pub struct RealPrime { pub socket: PathBuf, pub agent_dir: PathBuf, pub work: PathBuf, /* child, TempDir */ }
impl RealPrime {
    pub fn binary() -> Option<PathBuf>;            // DIRIGENT_PRIME_BIN; None → caller prints "skipped" and returns
    pub async fn start() -> Option<Self>;          // temp HOME/TMPDIR/agent dir, env DO_NOT_TRACK=1 PI_OFFLINE=1
                                                   // PRIME_AGENT_TELEMETRY=0 PATH=/usr/bin:/bin; hello within 10 s
    pub async fn kill_supervisor(&mut self);       // SIGKILL; workers survive (verified)
    pub async fn restart(&mut self);               // new supervisor on the same socket
    pub fn script(&self, name: &str, json: serde_json::Value) -> PathBuf; // writes a test-seam script file
}
pub struct RawClient { /* JSONL over tokio UnixStream; records every frame with its direction */ }
impl RawClient {
    pub async fn connect(socket: &Path) -> std::io::Result<Self>;    // reads the hello
    pub async fn request(&mut self, command: serde_json::Value) -> serde_json::Value; // wraps in the envelope
    pub async fn until(&mut self, pred: impl Fn(&serde_json::Value) -> bool, timeout: Duration) -> Vec<serde_json::Value>;
    pub fn take_log(&mut self) -> Vec<(Direction, serde_json::Value)>;
}
```

`record_fixtures.rs` (`#[ignore]`) runs the scenarios S1–S7 from P1-prime.md section (e). The scripts are the ones
in [P1-prime-protocol.md](P1-prime-protocol.md) section 8. It writes `tests/fixtures/s<n>-<name>.jsonl`, one line per
`{"dir": "in" | "out", "frame": …}`. Before writing, it anonymises: temp paths become `/work`, `/agent` and `/tmp`,
and the user name and uid are replaced.

**Acceptance tests.**
1. `scripts/fetch-prime-agent.sh 0.10.5` prints a path, and `<path> --version` prints `0.10.5`. A tampered tarball
   (`PRIME_AGENT_DOWNLOAD_BASE_URL=file://…` with a modified copy) exits non-zero with "checksum mismatch".
2. Without `DIRIGENT_PRIME_BIN`, `cargo test -p dirigent-prime -- --ignored` passes and prints `skipped`.
3. With it set, all 7 fixture files are written. Every line is JSON, and every file starts with a `daemon_hello` whose
   `protocol.version == 7`.
4. No fixture contains the temp dir, `$HOME`, the user name or a credential (asserted by scanning the files).
5. After the harness drops, no process with the temp socket path in its command line is alive (`/proc` scan).
6. The agent dir has no `auth.json` content beyond `{}` after recording, so no credentials were used.

## T2 Wire mirror and conformance (`dirigent-prime::wire`)

**Public API** (`crates/dirigent-prime/src/wire/{mod,command,inbound,event,message,payload}.rs`):

```rust
pub const PROTOCOL_NAME: &str = "prime-agent.daemon";
pub const PROTOCOL_VERSION: u32 = 7;
pub const TESTED_SCHEMA_REVISION: u32 = 30;
pub fn envelope(id: &str, client_id: &str, command: &Command) -> serde_json::Value;
pub enum Command { List { all: bool }, RosterSubscribe, RosterUnsubscribe, Create(CreateCommand),
    Attach(AttachCommand), Detach { active_session_id: String }, Kill { active_session_id: String },
    Prompt(PromptCommand), Steer { active_session_id: String, message: String, require_busy: bool },
    Abort { active_session_id: String }, GetState { .. }, GetMessages { .. }, GetRlmChildren { .. },
    GetContextTree { .. }, GetSessionStats { .. }, CancelRlmChild { .. }, DeleteRlmSubagent { .. },
    SetModel { .. }, SetThinkingLevel { .. }, GetAvailableModels { .. }, GetModelCatalog, Compact { .. },
    AbortCompaction { .. }, SetAutoCompaction { .. }, Refine { .. }, HeartbeatGet { .. }, HeartbeatSet { .. },
    HeartbeatUpdate { .. }, HeartbeatsList, HeartbeatManage { .. }, ExportHtml { .. }, ExportJsonl { .. },
    ListSavedSessions { .. }, FactoryActivity { .. }, GetRlmMaxDepthStatus { .. } }
pub enum Inbound { Hello(Hello), Response(Response), SessionEvent(SessionEventFrame), RosterUpdate(RosterUpdate),
    HeartbeatsChanged, ModelCatalogChanged, SessionBinding(SessionBinding), SessionClosed(SessionClosed),
    SessionReplaced(SessionSnapshotFrame), SessionResynced(SessionSnapshotFrame), SnapshotBegin(..),
    SnapshotChunk(..), SnapshotEnd(..), SnapshotFailed(..), SessionListItem(..), SessionListProgress(..),
    DaemonClosing(DaemonClosing), Other { kind: String } }
pub fn parse_line(line: &str) -> Result<Inbound, WireError>;           // never panics
pub enum EventWire { AgentStart, AgentEnd { aborted: bool }, TurnStart, TurnEnd, MessageStart(MessageWire),
    MessageUpdate { message: MessageWire, delta: Option<DeltaWire> }, MessageEnd(MessageWire),
    ToolExecutionStart { .. }, ToolExecutionUpdate { .. }, ToolExecutionEnd { .. }, BashStart { .. },
    BashOutput { .. }, BashEnd { .. }, AutoRetryStart { .. }, AutoRetryEnd { .. }, CompactionStart { .. },
    CompactionSummaryDelta { .. }, CompactionEnd { .. }, GoalUpdate(GoalWire), RlmChildUpdate(ChildRowWire),
    RefineComplete { .. }, RefineFailed { .. }, ThinkingLevelChanged { .. }, Other { kind: String } }
pub fn parse_event(event: &serde_json::Value) -> EventWire;            // unknown or malformed → Other
pub struct MessageWire { pub role: Role, pub content: ContentWire /* Text(String) | Blocks(Vec<BlockWire>) */,
    pub timestamp: Option<i64>, pub stop_reason: Option<String>, pub error_message: Option<String>,
    pub custom_type: Option<String>, pub display: bool, pub details: Option<serde_json::Value>, /* … */ }
pub fn decode_messages(values: &[serde_json::Value]) -> Vec<Result<MessageWire, WireError>>; // per message
```

Payload mirrors, tolerant, with `#[serde(default)]` everywhere:
- `Hello` with `is_compatible()` and `compat_warning()`;
- `ErrorInfo`, with all nine codes plus `Unknown`;
- `EventMeta`, `ResumeCursor`, `ReplayInfo`;
- `SummaryWire` (fields used by the roster and the driver), `ConnectionStateWire`;
- `RosterEntryWire`, `GoalWire`, `AutonomyStatusWire`, `CronJobWire`, `ChildRowWire`, `CompactionEndWire`,
  `RefinementResultWire`, `SavedSessionWire`.

Helper: `fn limit(n: u64) -> Option<u64>`, where `n >= 9_007_199_254_740_991` means unlimited.

**Acceptance tests.**
1. **Conformance.** For each `Command` variant (table-driven, 35 cases), `envelope(..)` parses as
   `pa_types::daemon::DaemonCommandWire::Envelope` at tag `v0.10.5`. Re-serialising the parsed value gives the same
   JSON, apart from `rest`.
2. Every `dir:"in"` line of every T1 fixture parses with `parse_line`. Only frame types listed in a known-exceptions
   table may become `Other`.
3. Every `session_event` in the fixtures gives a non-`Other` `EventWire` for the event types listed in protocol
   section 6.
4. `decode_messages` accepts both the scripted engine's string-content assistant message and the faux block-content
   message. One corrupted message in a list of three yields `[Ok, Err, Ok]`.
5. 10 000 seeded random and truncated lines: `parse_line` never panics, and non-JSON gives `Err`.
6. `Hello::is_compatible`:
   - true for `prime-agent.daemon`/7;
   - false for version 6, version 8, or another name;
   - `compat_warning()` is `Some` for schema revision 29.
7. `ErrorInfo` maps the nine documented codes, and an unknown code gives `Unknown`.
8. `limit(9007199254740991) == None` and `limit(5000) == Some(5000)`.

## T3 Fake Prime daemon (`crates/dirigent-fake-prime`, bin and lib)

**Goal.** A scripted daemon that speaks the recorded protocol, so client, driver and server tests run in
milliseconds. It is built on `serde_json::Value` only and does **not** depend on `dirigent-prime`, so the fake and
the client cannot share a bug.

**API.**

```rust
pub struct FakePrime;
impl FakePrime { pub async fn start(scenario: Scenario) -> FakePrimeHandle }
pub struct FakePrimeHandle { pub socket: PathBuf, /* … */ }
impl FakePrimeHandle {
    pub fn received(&self) -> Vec<serde_json::Value>;   // every command envelope, in order
    pub async fn fault(&self, fault: Fault);
    pub async fn stop(self);
}
pub enum Fault { DropConnections, Restart { new_generation: bool }, Rebind { active_session_id: String },
    Closing { reason: String }, KillWorker { active_session_id: String }, MalformedNextMessage, SlowReplies(Duration) }
```

`Scenario` is loaded from JSON. It contains:
- hello overrides (version, capabilities);
- per-prompt turn scripts, as recorded event lists from the T1 fixtures with `{text}` placeholders;
- saved sessions;
- a sub-agent family (parent → child → grandchild);
- factory runs;
- an unauthenticated provider list.

**Behaviour.**
- **Rules copied from Prime:**
  - the hello comes first;
  - envelopes only, with protocol `[7,7]`;
  - `Unknown daemon command: <type>`;
  - per-session gap-free `meta.sequence` with `cursor.generation`;
  - replay status by Prime's rules (`create_daemon_replay_info`);
  - `streamingBehavior` admission after `abort`;
  - `steer {requireBusy}`.
- **State kept in memory:**
  - session lifecycle (`create`, `attach`, `detach`, `kill`, `list {all}`);
  - roster subscriptions and pushes;
  - heartbeats (set, get, update, list, manage), with a `heartbeats_changed` broadcast;
  - thinking level and model;
  - compaction (start, end, then a goal continuation when a goal is active);
  - `refine` (child row, then `refine_complete`);
  - `export_*` (writes a small file at `outputPath`);
  - `list_saved_sessions` (item frames, then the response);
  - `factory_activity overview` (only when the capability is on).

**Acceptance tests** (raw JSONL over `UnixStream`):
1. The hello arrives within 100 ms with version 7.
2. A bare command and an envelope with version 6 both get an error response.
3. `create` → `attach` → `prompt` plays S1's turn, with sequences 1..n and no gap.
4. The replay status is `complete` with the current cursor, `unavailable/event_replay_not_available` with an older
   one, and `event_generation_changed` with another generation.
5. `heartbeat_set` answers and broadcasts `heartbeats_changed` to two connections.
6. The roster snapshot, then a `running` and an `idle` push around a prompt.
7. The family scenario emits `rlm_child_update` at 3 levels with `parentId`; `get_rlm_children` lists them.
8. One test per `Fault` variant shows the documented frames.
9. 50 concurrent sessions each complete a turn with their own sequences.
10. A prompt right after `abort`, without `streamingBehavior`, is refused with Prime's exact message.

## T4 Endpoint and daemon client (`dirigent-prime::{endpoint, client}`)

**Public API.**

```rust
pub struct Endpoint { pub socket: PathBuf, pub binary: PathBuf, pub agent_dir: Option<PathBuf>, pub spawn: SpawnPolicy,
    pub env: Vec<(String, String)>, pub log_file: Option<PathBuf> }
pub enum SpawnPolicy { Never, IfAbsent }
impl Endpoint {
    pub fn default_socket() -> PathBuf;      // PRIME_AGENT_DAEMON_SOCKET, else ${TMPDIR:-/tmp}/prime-agent-<euid>/daemon.sock
}
#[derive(Clone)] pub struct PrimeClient { /* handle to one connection actor */ }
impl PrimeClient {
    pub async fn connect(endpoint: Endpoint, client_id: String) -> Result<Self, ClientError>;
    pub fn hello(&self) -> Hello;
    pub async fn request(&self, command: Command) -> Result<serde_json::Value, ClientError>; // data on success
    pub fn session_frames(&self, active_session_id: &str) -> mpsc::Receiver<SessionFrame>; // events, binding, closed, Lagged
    pub fn agent_frames(&self) -> broadcast::Receiver<AgentFrame>;  // roster, heartbeats, catalog, status
    pub fn state(&self) -> watch::Receiver<ConnState>;              // Connecting | Connected { generation } | Lost { since }
}
pub enum ClientError { NotInstalled(PathBuf), Unreachable(String), Incompatible(String), PeerUid { expected: u32, found: u32 },
    Rejected { error: String, info: Option<ErrorInfo> }, Timeout, ConnectionLost, Busy }
```

**Behaviour.** It implements P1-prime.md section (d), "Daemon lifecycle" and "Reconnect and crash handling".
- **Timeouts:** 30 s by default, 600 s for `prompt_and_wait`.
- **Peer check:** `UnixStream::peer_cred()` against `rustix::process::geteuid()`. `rustix` is already in
  `Cargo.lock`; enable its `process` feature.
- **Line limit:** 32 MiB per line.
- **Capacities:** session channels hold 1024 frames; the in-flight cap is 4096.
- **No retries:** requests are never retried after they were sent.

**Acceptance tests** (against T3):
1. Socket resolution order: the env variable, then `TMPDIR`, then `/tmp` (unit test with a scoped env).
2. Connecting stores the hello. A version 8 hello gives `Incompatible`. A regular file at the socket path gives
   `Unreachable`.
3. `IfAbsent` with `binary` = the fake's binary starts it, and a second connect reuses it. After the client is
   dropped, the daemon's pid is still alive.
4. 200 concurrent requests with responses answered out of order are all correlated correctly.
5. A slow reply gives `Timeout`. The late response is dropped without a panic.
6. `DropConnections` during a request gives `ConnectionLost`. `state()` goes `Lost` → `Connected`, with the
   generation bumped after `Restart`.
7. Two interleaved sessions each receive only their own frames.
8. A session receiver that never reads does not delay another session (under 50 ms). It gets exactly one `Lagged`.
9. An injected uid mismatch (a test-only `PeerCheck` hook) gives `PeerUid`.
10. The spawned daemon's env contains no `DIRIGENT_*` and no `PRIME_AGENT_INTERNAL_*`. The fake dumps its env.
11. A 40 MiB line resets the connection and gives `Lost`, without unbounded memory growth.
12. `received()` never contains the daemon stop command type.

## T5 Mapper and snapshot catch-up (`dirigent-prime::map`)

**Public API.**

```rust
pub struct MapState { /* own-prompt FIFO, assistant ordinal, per-block emitted text, tool table, last_folded_ms, cursor */ }
impl MapState {
    pub fn new(agent_session_id: &str) -> Self;
    pub fn cursor(&self) -> String;
    pub fn from_cursor(agent_session_id: &str, cursor: &str) -> Self;
}
pub fn own_prompt(state: &mut MapState, text: &str) -> Vec<SessionEventKind>;   // UserMessage + Running
pub fn map_event(state: &mut MapState, event: &EventWire) -> Vec<SessionEventKind>;
pub fn map_attach(state: &mut MapState, snapshot: &SnapshotWire, replay: &ReplayInfo) -> Vec<SessionEventKind>;
pub fn map_agent_frame(frame: &AgentFrame) -> Option<AgentEventKind>;
pub fn binding(state: &MapState, handle: &str, session_file: Option<&str>) -> AgentBinding;
```

**Acceptance tests.**
- One test per row of mapping sections 2 and 2.4 (at least 30).
- **Goldens:**
  - the S1 fixture maps to `tests/golden/s1.json`;
  - in S4, the faux deltas concatenate to the final `message_end` text;
  - in the scripted engine's stream, text with no deltas is emitted once at `message_end`.
- **Text recovery:** missed deltas are recovered from the full partial text. A non-prefix change emits nothing and
  logs once.
- **User messages:** the echo of our own prompt is suppressed; a different user text is emitted.
- **Agent-initiated turns:** `agent_start` → `Running`, then `agent_end` → `TurnEnded`, `Idle`. Two pairs after one
  prompt give two `TurnEnded`.
- **Stop reasons:** a table covering `stop`, `length`, `toolUse`, `error`, `aborted`, and `agent_end{aborted}`.
- **Catch-up:**
  - with overlap, only newer messages are emitted;
  - without overlap, the result is `TranscriptReplaced`;
  - `isStreaming` gives `Running`;
  - a malformed message gives one `Notice{Warning}`, and the rest is still mapped.
- **Ids:** the same fixture mapped twice gives identical events.
- **Cursors:** `from_cursor(cursor())` round-trips.
- **Autonomy limits:** the unlimited sentinel becomes `None`.
