# P1-A4 proposed contract changes (not applied)

> **Contract names:** [P1-contracts.md](P1-contracts.md) (with [part 2](P1-contracts-2.md)) is authoritative for every shared type, variant, field, route, error code and migration number; where this plan differs, the contract wins.

Status: proposal, 2026-11-30. **Nothing in this file is in the code.** CAT-0 applies it after review. Design: [P1-catalog.md](P1-catalog.md).

Rules for the proposal: everything is additive; every new field on an existing struct has `#[serde(default)]`; enums are `snake_case`; new `dirigent-types` modules are serde-only (no tokio, no I/O) because the UI imports them; all names start with `Catalog`, `Controls` or `Agent` to keep merges with other P1 plans mechanical. All types derive `Debug, Clone, PartialEq, Serialize, Deserialize` (plus `Eq` where no float or JSON value is inside). `BTreeMap` keeps JSON output stable.

## A. `dirigent-types/src/catalog.rs` (new)

```rust
// ---- the entry; stored in SQLite, embedded as JSON Lines, sent to the UI ----
pub struct AgentSpec {
    pub id: AgentId,
    pub name: String,
    #[serde(default)] pub description: String,
    pub protocol: AgentProtocol,                 // acp for every P1 entry
    pub source: AgentSource,
    #[serde(default)] pub registry_id: Option<String>,
    #[serde(default)] pub aliases: Vec<String>,  // registry ids folded into this built-in
    pub links: Links,
    #[serde(default)] pub license: Option<String>,
    pub trust: Trust,
    #[serde(default)] pub install: Vec<InstallSpec>,   // managed methods, preference order
    #[serde(default)] pub system: Option<SystemSpec>,  // detect a user-managed install
    pub launch: Launch,
    #[serde(default)] pub auth: AuthHints,
    #[serde(default)] pub quirks: Quirks,
    #[serde(default)] pub verified: Option<String>,    // YYYY-MM-DD of the last data review
    #[serde(default)] pub todo: Vec<String>,           // built-in data notes, never shown
}
pub enum AgentSource { Builtin, Registry, Distribution, Command, File }
pub enum Trust { Official, Vendor, Community, User }
pub enum ChecksumBy { Publisher, Maintainer }          // Default: Publisher
pub enum ArchiveFormat { #[serde(rename = "tar.gz")] TarGz, #[serde(rename = "tar.bz2")] TarBz2, Zip, Raw }
pub enum LintLevel { Warn, Error }
pub struct Links { pub docs: String, #[serde(default)] pub repository: Option<String> }
pub struct Launch {
    #[serde(default)] pub program: Option<String>,     // set for command agents; else derived from the install
    #[serde(default)] pub args: Vec<String>,
    #[serde(default)] pub env: BTreeMap<String, String>, // values may contain {install_dir}
}
pub struct SystemSpec {
    #[serde(default)] pub cmd: Option<String>,
    #[serde(default)] pub args: Option<Vec<String>>,   // default: launch.args
    #[serde(default)] pub probe_dirs: Vec<String>,     // "~" allowed
    #[serde(default)] pub install_url: Option<String>,
    #[serde(default)] pub update_args: Option<Vec<String>>,
}
#[serde(tag = "method", rename_all = "snake_case")]
pub enum InstallSpec { Binary(BinarySpec), Npm(NpmSpec), Uv(UvSpec), Script(ScriptSpec) }
pub struct BinarySpec {
    pub version: String,
    pub targets: BTreeMap<String, BinaryTarget>,       // key: linux-x86_64, linux-aarch64-musl, darwin-aarch64, ...
    #[serde(default)] pub checksum_by: ChecksumBy,     // publisher (default) | maintainer
}
pub struct BinaryTarget {
    pub url: String,
    #[serde(default)] pub sha256: Option<String>,      // 64 lowercase hex
    pub format: ArchiveFormat,                         // "tar.gz" | "tar.bz2" | "zip" | "raw"
    pub cmd: String,                                   // relative path inside the unpacked tree
    #[serde(default)] pub args: Option<Vec<String>>,   // replaces launch.args for this target
}
pub struct NpmSpec {
    pub package: String,                               // "@scope/name" or "name"
    pub version: String,                               // exact
    #[serde(default)] pub integrity: Option<String>,   // sha512-<base64> of the top-level tarball
    #[serde(default)] pub bin: Option<String>,         // default: derived from package.json "bin"
    #[serde(default)] pub node: Option<String>,        // npm "engines.node" range
    #[serde(default)] pub scripts: Vec<String>,        // package names whose install scripts may run
    #[serde(default)] pub companions: Vec<NpmCompanion>,
    #[serde(default)] pub confirm: Option<String>,     // text the user must confirm
}
pub struct NpmCompanion { pub package: String, pub version: String, #[serde(default)] pub integrity: Option<String>, pub bin: String }
pub struct UvSpec {
    pub package: String, pub version: String,
    #[serde(default)] pub python: Option<String>, #[serde(default)] pub cmd: Option<String>,
    #[serde(default)] pub allow_build: bool,
}
pub struct ScriptSpec {
    pub url: String,
    #[serde(default)] pub sha256: Option<String>,
    pub shell: String,                                 // "sh"
    #[serde(default)] pub args: Vec<String>,
    pub bin: String,                                   // relative to agents/<id>/home
    #[serde(default)] pub update_args: Option<Vec<String>>,
    #[serde(default)] pub confirm: Option<String>,
}
pub struct AuthHints {
    #[serde(default)] pub env: Vec<String>,            // API-key variable names
    #[serde(default)] pub terminal: Vec<LoginSpec>,
    #[serde(default)] pub docs: Option<String>,
}
pub struct LoginSpec {
    pub id: String, pub label: String,
    #[serde(default)] pub args: Vec<String>,
    #[serde(default)] pub replace_launch_args: bool,   // false: append to launch args
    #[serde(default)] pub tui: bool,                   // needs a full-screen terminal (ENG-06)
}
pub struct Quirks {
    #[serde(default)] pub mcp_servers: Option<bool>,   // false: never send mcpServers
    #[serde(default)] pub client_fs: Option<bool>,     // false: advertise no fs capability
    #[serde(default)] pub path_map: Option<PathMap>,   // rewrite the session cwd for wrappers
    #[serde(default)] pub requires_native: Option<NativeRequirement>,
}
pub struct PathMap { pub local: String, pub remote: String }
pub struct NativeRequirement { pub cmd: String, pub label: String, pub url: String }

// ---- status, as the UI sees it ----
pub enum InstallMethod { Binary, Npm, Uv, Script, System }
pub enum ChecksumState { Publisher, Maintainer, Recorded, None }
pub enum Availability { Ready, NeedsInstall, NeedsRuntime, Unsupported, Broken }
pub enum AuthState { Unknown, NotRequired, Authenticated, Unauthenticated }
pub enum LaunchOrigin { Managed, System, Command }
pub enum SourcePreference { Auto, Managed, System }       // Default: Auto
pub enum PreflightLevel { Local, Probe, Handshake, Session }
pub struct MethodView {
    pub method: InstallMethod, #[serde(default)] pub version: Option<String>,
    #[serde(default)] pub size_bytes: Option<u64>, pub checksum: ChecksumState,
    #[serde(default)] pub confirm: Option<String>,
}
pub struct UpdateOffer { pub version: String, pub reviewed: bool, #[serde(default)] pub channel: Option<String> }
pub enum CheckStatus { Pass, Warn, Fail, Skip }
pub struct CheckItem { pub id: String, pub status: CheckStatus, pub message: String, #[serde(default)] pub fix: Option<Fix> }
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Fix { Install, InstallRuntime { runtime: String }, OpenUrl { url: String }, SignIn, SetEnv { name: String }, Refresh }
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LoginKind { AcpAgent, AcpTerminal, Terminal, Env { name: String }, Docs { url: String } }
pub struct LoginOption {
    pub id: String, pub label: String, pub kind: LoginKind,
    #[serde(default)] pub description: Option<String>, #[serde(default)] pub tui: bool,
}
pub struct AgentStatus {
    pub agent_id: AgentId, pub availability: Availability, pub auth: AuthState,
    #[serde(default)] pub origin: Option<LaunchOrigin>,
    #[serde(default)] pub installed_version: Option<String>,
    #[serde(default)] pub pinned_version: Option<String>,      // the effective pin
    #[serde(default)] pub update: Option<UpdateOffer>,
    #[serde(default)] pub methods: Vec<MethodView>,            // runnable on this host, in order
    #[serde(default)] pub checks: Vec<CheckItem>,
    #[serde(default)] pub login: Vec<LoginOption>,
    #[serde(default)] pub checked_at_ms: Option<i64>,
}
pub struct AgentState {                                        // per-agent overrides
    pub enabled: bool, #[serde(default)] pub pinned_version: Option<String>, #[serde(default)] pub hold: bool,
    #[serde(default)] pub source_preference: SourcePreference, #[serde(default)] pub method: Option<InstallMethod>,
    #[serde(default)] pub args: Option<Vec<String>>,
    #[serde(default)] pub env: BTreeMap<String, String>,       // plain values only
    #[serde(default)] pub secret_names: Vec<String>,           // values never leave the server
}
pub struct CatalogEntry { pub info: AgentInfo, pub spec: AgentSpec, pub status: AgentStatus, pub state: AgentState, pub editable: bool }
pub struct RegistryInfo { #[serde(default)] pub fetched_at_ms: Option<i64>, pub count: usize, pub offline: bool, #[serde(default)] pub error: Option<String> }
pub struct RegistryAgentView {
    pub registry_id: String, pub name: String, pub description: String, pub version: String,
    #[serde(default)] pub license: Option<String>, #[serde(default)] pub website: Option<String>,
    pub methods: Vec<InstallMethod>, pub runs_here: bool,
    #[serde(default)] pub built_in_as: Option<AgentId>, pub added: bool, pub has_checksums: bool,
}
pub enum JobKind { Install, Update, Uninstall, Prefetch }
pub enum JobState { Queued, Running, Succeeded, Failed, Cancelled }
pub enum JobPhase { Resolve, Runtime, Download, Verify, Extract, Install, Scripts, Check }
pub struct JobView {
    pub job_id: String, pub agent_id: AgentId, pub kind: JobKind, pub state: JobState,
    #[serde(default)] pub phase: Option<JobPhase>, pub bytes_done: u64, #[serde(default)] pub bytes_total: Option<u64>,
    #[serde(default)] pub message: Option<String>, #[serde(default)] pub error: Option<String>,
    pub started_at_ms: i64, #[serde(default)] pub finished_at_ms: Option<i64>,
}
pub struct AuthMethodView { pub id: String, pub name: String, #[serde(default)] pub description: Option<String>, pub terminal: bool }
pub struct AuthInfo { pub state: AuthState, pub methods: Vec<AuthMethodView>, pub login: Vec<LoginOption>, pub can_logout: bool }
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LoginEvent {
    Output { login_id: String, text: String },
    Link { login_id: String, url: String },
    Finished { login_id: String, ok: bool, message: String },
}
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CatalogEvent { Agent(CatalogEntry), AgentRemoved { agent_id: AgentId }, Job(JobView), Registry(RegistryInfo), Login(LoginEvent), Reload }
```

`Trust` has no `Default` on purpose (data must say it). `Default` is derived for `AuthHints`, `Quirks`, `SourcePreference` (`Auto`) and `ChecksumBy` (`Publisher`). Plain enums use `#[serde(rename_all = "snake_case")]` unless a tag or rename is shown.

## B. `dirigent-types/src/controls.rs` (new)

```rust
pub struct SessionControls { pub options: Vec<ControlOption> }
pub struct ControlOption {
    pub id: String, pub name: String, #[serde(default)] pub description: Option<String>,
    pub kind: ControlKind, pub source: ControlSource, pub value: ControlValue,
    #[serde(default)] pub choices: Vec<ControlChoice>,        // empty for toggles
}
pub enum ControlKind { Model, Reasoning, Mode, Speed, ModelSetting, Other }
pub enum ControlSource { ConfigOption, Mode, LegacyModel }   // how it is read and set
pub enum ControlValue { Select(String), Toggle(bool) }        // {"select":"x"} or {"toggle":true}
pub struct ControlChoice { pub value: String, pub name: String, #[serde(default)] pub description: Option<String>, #[serde(default)] pub group: Option<String> }
```

## C. Session events and transcript

```rust
// dirigent-types/src/event.rs: new variant (kind name "controls_changed")
SessionEventKind::ControlsChanged(SessionControls),
// dirigent-types/src/transcript.rs: Transcript gains
#[serde(default)] pub controls: Option<SessionControls>,
// Transcript::apply: ControlsChanged(c) => self.controls = Some(c.clone()), no item is added.
```

## D. `dirigent-protocol` (routes, bodies, WebSocket)

All routes are `POST` with a JSON body and the CSRF header, like the existing commands; errors use `ApiError`.

```rust
// routes.rs                                                    request -> response
CATALOG_LIST      = "/api/v1/catalog/list"                      // {} -> CatalogResponse
CATALOG_REFRESH   = "/api/v1/catalog/refresh"                   // {} -> RegistryInfo (offline: Ok with offline=true)
CATALOG_REGISTRY  = "/api/v1/catalog/registry"                  // {} -> RegistryListResponse
AGENTS_VALIDATE   = "/api/v1/agents/validate"                   // AddAgentRequest -> ValidateResponse
AGENTS_ADD        = "/api/v1/agents/add"                        // AddAgentRequest -> CatalogEntry
AGENTS_UPDATE     = "/api/v1/agents/update"                     // UpdateAgentRequest -> CatalogEntry
AGENTS_REMOVE     = "/api/v1/agents/remove"                     // AgentRef -> {}   (built-ins: disable only)
AGENTS_INSTALL    = "/api/v1/agents/install"                    // InstallRequest -> JobRef
AGENTS_UNINSTALL  = "/api/v1/agents/uninstall"                  // UninstallRequest -> JobRef
AGENTS_PIN        = "/api/v1/agents/pin"                        // PinRequest -> CatalogEntry
AGENTS_UPDATES    = "/api/v1/agents/updates"                    // UpdatesRequest -> UpdatesResponse
AGENTS_PREFLIGHT  = "/api/v1/agents/preflight"                  // PreflightRequest -> AgentStatus
AGENTS_CONTROLS   = "/api/v1/agents/controls"                   // AgentRef -> SessionControls (level-3 probe)
AUTH_INFO         = "/api/v1/agents/auth/info"                  // AgentRef -> AuthInfo
AUTH_AUTHENTICATE = "/api/v1/agents/auth/authenticate"          // AuthenticateRequest -> AuthInfo
AUTH_LOGOUT       = "/api/v1/agents/auth/logout"                // AgentRef -> AuthInfo
LOGIN_START       = "/api/v1/logins/start"                      // LoginStartRequest -> LoginRef
LOGIN_INPUT       = "/api/v1/logins/input"                      // LoginInputRequest -> {}
LOGIN_CANCEL      = "/api/v1/logins/cancel"                     // LoginRef -> {}
LOGIN_STATUS      = "/api/v1/logins/status"                     // LoginRef -> LoginStatus
JOBS_LIST         = "/api/v1/jobs/list"                         // {} -> Vec<JobView>
JOBS_CANCEL       = "/api/v1/jobs/cancel"                       // JobRef -> {}
SESSION_CONTROL   = "/api/v1/sessions/control"                  // SetControlRequest -> {}
SANDBOX_STATUS    = "/api/v1/sandbox/status"                    // {} -> SandboxStatus
SANDBOX_CHECK     = "/api/v1/sandbox/check"                     // {} -> SandboxStatus (mount round trip)
SANDBOX_STOP      = "/api/v1/sandbox/stop"                      // WorkspaceRef -> {}

// api.rs: new bodies (all `#[serde(default)]` where marked optional)
pub struct AgentRef { pub agent_id: AgentId }
pub struct JobRef { pub job_id: String }
pub struct CatalogResponse { pub entries: Vec<CatalogEntry>, pub registry: RegistryInfo, pub jobs: Vec<JobView> }
pub struct RegistryListResponse { pub info: RegistryInfo, pub agents: Vec<RegistryAgentView> }
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AddAgentRequest {
    Registry { registry_id: String, method: Option<InstallMethod>, accept_unverified: bool },
    Distribution { id: AgentId, name: String, distribution: serde_json::Value, version: Option<String>, accept_unverified: bool },
    Command { id: AgentId, name: String, command_line: String, env: BTreeMap<String, String>, path_map: Option<PathMap>, client_fs: Option<bool> },
}
pub struct ValidateResponse { pub ok: bool, pub errors: Vec<String>, pub lints: Vec<Lint>, pub preview: Option<AgentSpec> }
pub struct Lint { pub level: LintLevel /* warn | error */, pub message: String }
pub struct UpdateAgentRequest {
    pub agent_id: AgentId, pub name: Option<String>, pub enabled: Option<bool>, pub args: Option<Vec<String>>,
    pub env: Option<BTreeMap<String, String>>, pub secrets: Option<BTreeMap<String, String>>, // write-only
    pub source_preference: Option<SourcePreference>, pub method: Option<InstallMethod>,
}
pub struct InstallRequest {
    pub agent_id: AgentId, pub version: Option<String>, pub method: Option<InstallMethod>,
    pub accept_unreviewed: bool, pub accept_unverified: bool,
    pub confirm: Option<String>,        // must equal the method's confirm text when it has one
}
pub struct UninstallRequest { pub agent_id: AgentId, pub version: Option<String>, pub purge_home: bool }
pub struct PinRequest { pub agent_id: AgentId, pub version: Option<String>, pub hold: bool }
pub struct UpdatesRequest { pub agent_id: Option<AgentId> }
pub struct UpdatesResponse { pub offers: Vec<UpdateRow>, pub checked_at_ms: i64, pub offline: bool }
pub struct UpdateRow { pub agent_id: AgentId, pub offer: UpdateOffer }
pub struct PreflightRequest { pub agent_id: AgentId, pub level: PreflightLevel }
pub struct AuthenticateRequest { pub agent_id: AgentId, pub method_id: String }
pub struct LoginStartRequest { pub agent_id: AgentId, pub option_id: String }   // LoginOption.id
pub struct LoginRef { pub login_id: String }
pub struct LoginInputRequest { pub login_id: String, pub text: String }         // never logged, never stored
pub struct LoginStatus { pub running: bool, pub ok: Option<bool>, pub output: String }  // last 64 KB
pub struct SetControlRequest { pub session_id: SessionId, pub control_id: String, pub value: ControlValue }
pub struct WorkspaceRef { pub cwd: String }
pub struct SandboxStatus { pub enabled: bool, pub endpoint_ok: bool, pub checks: Vec<CheckItem>, pub containers: Vec<SandboxContainer> }
pub struct SandboxContainer { pub name: String, pub workspace: String, pub sessions: usize, pub idle_secs: u64 }

// existing items that gain something
CreateSessionRequest  { ..., #[serde(default, skip_serializing_if = "Option::is_none")] pub sandbox: Option<bool> }
TranscriptResponse    { ..., #[serde(default)] pub controls: Option<SessionControls> }
ErrorCode::AgentAuthRequired     // HTTP 424; the message names the agent; the UI opens its sign-in panel
// ws.rs
ServerMessage::Catalog { event: CatalogEvent }   // not sequenced, not replayed; snapshot semantics
```

WebSocket rule: catalog messages carry state, not deltas (except `Login` output). The client reloads `catalog/list` and `jobs/list` after every `Hello` and on `CatalogEvent::Reload`, which the server sends to a receiver that lagged. A login that was running is picked up again through `logins/status`. `JobView` events are coalesced to at most four per second per job; the final state is always sent.

## E. `dirigent-drivers`

CAT-0 adds the variants; the actor answers `Rejected("not supported yet")` to `SetControl` until CAT-8.

```rust
SessionCommand::SetControl { control_id: String, value: ControlValue, accepted: oneshot::Sender<Result<(), DriverError>> }
DriverError::AuthRequired { methods: Vec<AuthMethodView> }   // #[error("sign-in required")]
DriverError::Rejected(String)                                // unknown control, or value outside the choices
```

## F. `dirigent-acp`

CAT-0 adds only `AcpError::AuthRequired` and `AcpSessionConfig::new` with its two fields. `AcpProbe`, `AcpAuth`, `ProbeOptions` and `ProbeReport` are declared here as the contract and built in CAT-7; `set_control` is built in CAT-8.

```rust
AcpError::AuthRequired(Vec<AuthMethodView>)
AcpSession::set_control(&self, control_id: &str, value: ControlValue) -> Result<(), AcpError>
AcpSessionConfig::new(command: AgentCommand, cwd: PathBuf) -> Self      // replaces literals; new fields below
//   pub client_fs: bool          (default true: false advertises no fs capability)
//   pub agent_cwd: Option<PathBuf>  (cwd sent in session/new when a wrapper sees another path)
pub struct ProbeOptions { pub timeout: Duration, pub new_session: bool }
pub struct ProbeReport {
    pub agent_name: Option<String>, pub agent_version: Option<String>,
    pub auth_methods: Vec<AuthMethodView>, pub can_logout: bool,
    pub controls: Option<SessionControls>, pub auth_required: bool, pub stderr_tail: String,
}
pub struct AcpProbe;  impl AcpProbe { pub async fn run(command: AgentCommand, cwd: PathBuf, opts: ProbeOptions) -> Result<ProbeReport, AcpError>; }
pub struct AcpAuth;   // keeps one connection open for authenticate/logout
impl AcpAuth { pub async fn connect(command: AgentCommand, cwd: PathBuf) -> Result<(AcpAuth, ProbeReport), AcpError>;
               pub async fn authenticate(&self, method_id: &str) -> Result<(), AcpError>;
               pub async fn logout(&self) -> Result<(), AcpError>;  pub async fn close(self); }
// the handshake advertises ClientCapabilities.auth.terminal = true
```

## G. `dirigent-store` migration `0002_catalog.sql`

```sql
CREATE TABLE agent_defs (
    id            TEXT PRIMARY KEY,
    source        TEXT NOT NULL CHECK (source IN ('registry', 'distribution', 'command')),
    spec          TEXT NOT NULL,                  -- JSON AgentSpec
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE TABLE agent_state (
    agent_id          TEXT PRIMARY KEY,           -- built-in, file or agent_defs id
    enabled           INTEGER NOT NULL DEFAULT 1,
    pinned_version    TEXT,
    hold              INTEGER NOT NULL DEFAULT 0,
    source_preference TEXT NOT NULL DEFAULT 'auto',
    method            TEXT,
    args              TEXT,                       -- JSON array or NULL
    env               TEXT NOT NULL DEFAULT '{}', -- plain values only
    secret_names      TEXT NOT NULL DEFAULT '[]', -- values come from the SecretResolver
    default_picks     TEXT NOT NULL DEFAULT '{}'  -- control id -> ControlValue
);
```

Settings keys (existing `settings` table, JSON values): `catalog.mirror`, `catalog.registry_url`, `catalog.update_check` (`on_open|never`), `catalog.runtimes` (`managed|system`), `catalog.keep_versions`, `catalog.cache_max_bytes`, `catalog.max_download_bytes`, `catalog.seed_dirs`, `sandbox.config`, `agents.allow_custom`.

## H. Existing P0 code that CAT-0 must touch

- `dirigent-types/src/transcript.rs`: the exhaustive match in `Transcript::apply`; `dirigent-ui/src/state.rs:109`: the session event match.
- `dirigent-protocol`: the `ErrorCode` doc list; `dirigent-server/src/error.rs:42`: the exhaustive status mapping gets 424.
- `AcpSessionConfig { .. }` literals in `dirigent-drivers/src/acp.rs:67`, `dirigent-fake-agent/tests/support/acp.rs:29`, `dirigent-fake-agent/tests/acp_client.rs:260`: switch to `AcpSessionConfig::new`.
- `SessionCommand` and `DriverError` matches in `dirigent-drivers/src/acp/actor.rs`, `dirigent-server/src/commands.rs`, `dirigent-server/tests/support/mock.rs`, `dirigent-bench/src/latency_driver.rs`, `dirigent-fake-agent/tests/acp_driver*.rs`.
- Everything else compiles unchanged because all new fields carry `#[serde(default)]` and the new enum arms are only matched where listed.
