# P1-A4 builder tasks, part 1 (CAT-0 to CAT-10)

Design: [P1-catalog.md](P1-catalog.md). Contracts: [P1-catalog-contracts.md](P1-catalog-contracts.md). Part 2: [P1-catalog-tasks-2.md](P1-catalog-tasks-2.md). Rules for every task: section 10 of the design (done means fmt, clippy, test for the whole workspace plus the task's tests; no network, no model; one deliberate break per new test).

Notation: `CAT-n/Tk` is test k of task n. "Fixture server" and "test kit" are the helpers built in CAT-3 (`dirigent-catalog` feature `testkit`). Model: Haiku unless a task says "watch". Builders must not change anything outside the listed files except compile fixes the task names.

## CAT-0 Contract additions (M, no dependencies)

Apply [the contracts file](P1-catalog-contracts.md) verbatim. Files: `dirigent-types/src/{catalog,controls,lib,event,transcript}.rs`; `dirigent-protocol/src/{routes,api,ws,lib}.rs`; `AcpError::AuthRequired` and `AcpSessionConfig::new` (+ `client_fs`, `agent_cwd`) in `dirigent-acp`; `SessionCommand::SetControl`, `DriverError::{AuthRequired, Rejected}` in `dirigent-drivers`; the call-site fixes of contracts section H. New arms that nothing handles yet answer `DriverError::Rejected("not supported yet")` or are ignored; the UI state reducer ignores `ControlsChanged` until CAT-19.

Tests:
1. Golden JSON per new top-level type in `crates/dirigent-types/tests/golden/*.json`: parse then serialise equals the file (one file per type named in the contracts).
2. `AgentSpec` parses every agent line of `docs/plans/data/p1-catalog-builtin.jsonl` (22), skipping `kind: "runtime"` lines; unknown extra fields are ignored.
3. `SessionEventKind::ControlsChanged` serialises as `{"type":"controls_changed","data":{...}}`; `Transcript::apply` stores it in `controls`, adds no item, and applying the same snapshot twice changes nothing.
4. Old JSON without the new fields still parses (`TranscriptResponse` without `controls`, `CreateSessionRequest` without `sandbox`, `AgentState` without `hold`).
5. `ErrorCode::AgentAuthRequired` serialises as `agent_auth_required` and the server maps it to 424 (unit test in `error.rs`).
6. `ControlValue` is `{"select":"x"}` / `{"toggle":true}`; `ServerMessage::Catalog` round-trips; all existing WebSocket tests pass unchanged.
7. Break `#[serde(default)]` on one new field: test 4 must fail.

## CAT-1 Fake agent: auth, modes, options, login (M, no dependencies)

Goal: the fake agent can act out every behaviour later tasks must handle. Files: `crates/dirigent-fake-agent/src/{agent,scenario,main,login}.rs`, new scenarios under `scenarios/`, tests `tests/controls_auth.rs`.

Scenario additions (all optional): `auth{methods[{id,name,type:"agent"|"terminal",args,env}], required, state_file, logout, expire_after_turns}`, `controls{modes{current,available[]}, config_options[{id,name,category,kind:"select"|"boolean",current,options[{value,name,group}]}], legacy_models{current,available[{id,name}]}, resend_every_turn, echo_state_in_reply}`, `initialize_delay_ms`, `crash_on_start`.

Behaviour:
- `initialize` lists `auth.methods`; terminal methods only when the client sent `auth.terminal = true`; `agentCapabilities.auth.logout` when `logout`.
- `authenticate{methodId}` on an agent method writes `state_file`; an unknown id is `invalid_params`. While `required` and not authenticated, `session/new` and `prompt` fail with JSON-RPC code -32000.
- `session/new` returns `modes` and `config_options`; with `legacy_models` it answers through an untyped responder that adds the `models` field. `session/set_mode`, `session/set_config_option` (answers with the full list) and untyped `session/set_model` change the state; `resend_every_turn` pushes a `config_option_update` after each turn; `echo_state_in_reply` appends `[model=<v> mode=<v> effort=<v>]` to every agent message.
- `dirigent-fake-agent --login` prints `Open https://example.test/login?code=ABC123`, reads one line, exits 0 and writes `state_file` when the line is `ABC123`, otherwise exits 1.

Tests (raw JSON-RPC helper so the wire is visible):
1. `initialize` lists two methods; the terminal one only when the client advertised `auth.terminal`.
2. `required=true`: `session/new` fails with -32000; after `authenticate("api-key")` it works.
3. `--login`: stdin `ABC123` gives exit 0 and the state file; `WRONG` gives exit 1.
4. `session/new` returns modes and options in declared order with groups.
5. `set_config_option(model=deep-1)` then a prompt: the reply ends with `[model=deep-1`.
6. Legacy: the raw `session/new` result has `models`; untyped `session/set_model` changes it; a typed SDK client ignores `models` without error.
7. `resend_every_turn` sends one `config_option_update` per turn.
8. All existing fake-agent tests pass unchanged. 9. Break `set_config_option` (state not updated): test 5 fails.

## CAT-2 Catalog core: validation, platform keys, built-in data (M, no dependencies)

Goal: new crate `dirigent-catalog` with the entry helpers and the embedded data. Files: root `Cargo.toml` (member), `crates/dirigent-catalog/{Cargo.toml,src/{lib,platform,validate,builtin,runtime}.rs,data/builtin.jsonl}`. Copy (do not move) `docs/plans/data/p1-catalog-builtin.jsonl` to `data/builtin.jsonl`; the docs copy stays as the dated snapshot that CAT-0 test 2 reads. Dependencies: `serde`, `serde_json`, `thiserror`, `dirigent-types` (already in the workspace).

```rust
pub struct PlatformKey(String);  // parse(&str), host(), as_str(), is_musl()
pub struct Catalog;              // builtin() -> &'static Catalog; agents(); get(&AgentId); by_registry_id(&str) (id or alias); runtime(RuntimeId)
pub struct RuntimeSpec { pub id: RuntimeId, pub version: String, pub npm: Option<String>, pub targets: BTreeMap<String, RuntimeTarget> }
pub fn parse_jsonl(text: &str) -> Result<(Vec<AgentSpec>, Vec<RuntimeSpec>), SpecError>;
pub struct Rules { pub allow_http_loopback: bool, pub reserved_ids: Vec<String> }
pub fn validate_spec(spec: &AgentSpec, rules: &Rules) -> Vec<SpecIssue>;   // SpecIssue{level, path, message}
```

Behaviour: the rules of design section 2.3 (https, 64-hex sha256, `sha512-` integrity, safe relative `cmd`, exact versions, platform keys, env names, no id/alias/registry-id collisions, `scripts` names inside the entry, `confirm` present for community npm with scripts and for unpinned scripts). `host()` uses `target_os`, `target_arch` and `target_env = "musl"`.

Tests:
1. Embedded data parses: 22 agents in the AGT-02 order of FEATURES.md, 2 runtimes.
2. `validate_spec` reports no errors for any built-in.
3. At least 15 negative cases, one assertion each: http URL, 63-char sha256, uppercase hex, `cmd` with `..`, absolute `cmd`, npm `^1.2.3`, `latest`, `github:x/y`, lowercase env name, duplicate id, id equal to an alias, bad platform key, `scripts` naming a foreign package, unpinned script without `confirm`, integrity without `sha512-`.
4. `PlatformKey::parse` accepts the eight registry keys and rejects `linux` and `freebsd-x86_64`; `host()` returns an accepted key.
5. `by_registry_id("opencode-v2")` is `opencode`; `"claude-acp"` is `claude-code`; unknown is `None`.
6. Every built-in binary target has sha256; Cursor has `checksum_by = Maintainer`; every npm entry has `integrity`.
7. Serialise then parse of each built-in is the identity. 8. Shorten one sha256 in the data: test 2 fails.

## CAT-3 Fetch and archive engine, test kit (L, no dependencies; watch)

Files: `crates/dirigent-catalog/src/{fetch,archive}.rs`, `src/testkit.rs` (feature `testkit`, also enabled for dev). New dependencies, each justified in the commit: `reqwest` (`default-features = false`, features `rustls`, `stream`, `system-proxy`; move it from dev-only to normal; if `aws-lc-rs` breaks the musl build use `rustls-no-provider` with `ring` and say so), `tar`, `bzip2`, `zip` (archive formats of the registry), `sha2` and `flate2` already exist.

```rust
pub struct DownloadPolicy { pub max_bytes: u64, pub connect_timeout: Duration, pub stall_timeout: Duration, pub max_redirects: u8, pub allow_insecure_loopback: bool, pub block_private: bool }
pub struct Mirror { pub rewrites: Vec<(String, String)>, pub allow_http: bool }
pub struct Downloader;  // new(cache_dir, policy, mirror, seed_dirs: Vec<PathBuf>) -> Self
impl Downloader { pub async fn fetch(&self, req: FetchRequest, progress: &dyn Fn(Progress)) -> Result<Fetched, FetchError>; }
pub struct FetchRequest { pub url: String, pub sha256: Option<String>, pub label: String }
pub struct Fetched { pub path: PathBuf, pub sha256: String, pub bytes: u64, pub source: FetchSource /* Cache | Seed | Network */ }
pub fn unpack(archive: &Path, format: ArchiveFormat, dest: &Path, raw_name: &str, limits: UnpackLimits) -> Result<UnpackReport, ArchiveError>;
// testkit: FixtureServer::start(routes) with redirect/delay/truncate/status/request counters; build_tar_gz/tar_bz2/zip(entries); malicious builders
```

Behaviour: design 3.2 (binary) and 3.5. Without an expected sha256 the computed one is returned (trust on first use is decided by the caller). Errors never include URL query strings.

Tests (fixture server with request counters):
1. Fetch stores `cache/downloads/<sha256>`, progress is monotonic and ends at the total.
2. Second fetch of the same hash makes zero requests (`Cache`); a file found only in a seed dir is used with zero requests (`Seed`).
3. Hash mismatch gives `ChecksumMismatch` and leaves no `.part` and no cache file.
4. Redirects: 2 hops work, 6 give `TooManyRedirects`, a hop to `file://` gives `BlockedUrl`.
5. Over `max_bytes` gives `TooLarge`; a truncated body gives `Incomplete`; a stalled body gives `Timeout` (200 ms stall limit).
6. Default policy refuses `127.0.0.1` and `169.254.169.254` (`BlockedAddress`); the flag allows the fixture.
7. Mirror rewrite changes the URL but the hash is still checked; an error string contains no `token=` from a query.
8. Unpack: `.tar.gz`, `.tar.bz2`, `.zip` keep the tree; `raw` is stored under `cmd` with mode 0755.
9. Malicious archives (absolute path, `../escape`, symlink to `/etc`, hardlink outside, zip-slip name, device node) each give `UnsafeEntry` and write nothing outside `dest`.
10. Entry-count and unpacked-size caps stop a zip bomb (`LimitExceeded`); setuid bits are stripped.
11. Remove the hash check: test 3 fails.

## CAT-4 Import: registry, distribution JSON, command line (M, needs CAT-2)

Files: `crates/dirigent-catalog/src/import/{mod,registry,distribution,command}.rs`, `tests/fixtures/registry-sample.json` (about 8 real registry entries copied from the live file plus hand-made edge cases; public data only).

```rust
pub fn parse_registry(json: &str) -> Result<RegistryDoc, ImportError>;        // tolerant; RegistryDoc{version, agents, warnings}
pub fn registry_to_spec(a: &RegistryAgent, host: &PlatformKey, cat: &Catalog) -> Result<ImportedSpec, ImportError>; // {spec, unpinned, missing_checksums}
pub fn registry_views(doc: &RegistryDoc, host: &PlatformKey, cat: &Catalog, added: &HashSet<String>) -> Vec<RegistryAgentView>;
pub struct RegistryClient;  // new(Arc<Downloader>, cache_dir, url); refresh() -> RegistryInfo; snapshot() -> Option<RegistryDoc>
pub fn spec_from_distribution(id: &AgentId, name: &str, dist: &serde_json::Value, version: Option<&str>, host: &PlatformKey) -> Result<AgentSpec, ImportError>;
pub fn spec_from_command_line(id: &AgentId, name: &str, line: &str, env: BTreeMap<String, String>, opts: CommandOptions) -> Result<(AgentSpec, Vec<Lint>), ImportError>;
```

Behaviour: design 2.2 and 2.3. `refresh` sends `If-None-Match`, stores `registry.json` and `.etag` in the cache dir, and on any network error returns `offline = true` while `snapshot()` keeps serving the last file. The command-line parser is POSIX shell-words (add `shell-words`, MIT, 1 file, as the dependency; never a shell). `client_fs` defaults to false for `ssh|docker|podman|nerdctl|kubectl`.

Tests:
1. The sample parses; an unknown top-level field is ignored; an agent with a broken `distribution` is skipped with a warning and the rest survive.
2. `claude-acp` converts to binary (host targets only) plus npm; a musl host keeps only `-musl` targets.
3. npx `@scope/name@1.2.3` splits correctly; `name` and `name@latest` land in `unpinned`; uvx `pkg==1.0` and `pkg@1.0` both give version `1.0`.
4. A target without sha256 is counted in `missing_checksums` and stays `None`.
5. Views: `claude-acp` is `built_in_as = claude-code`; `opencode-v2` maps to `opencode`; an added id has `added = true`; a Windows-only agent has `runs_here = false`.
6. `refresh`: first call 200 stores snapshot and etag; second sends `If-None-Match` and gets 304 with the count unchanged; with the server stopped it returns `offline = true` and the snapshot still works.
7. Distribution JSON: valid npx, uvx and binary objects convert; rejects http URL, `../cmd`, `^1.0.0`, `git+https://...`, missing archive, an id equal to a built-in alias.
8. Command lines: `ssh -T host -- agent acp` and `docker exec -i c agent acp` pass; `docker exec -it c agent`, `docker exec c agent`, `kubectl exec c -- agent` and `ssh -tt host agent` are errors; `ssh host agent` and `sh -c 'x'` warn; `"a b"` stays one argument; an unbalanced quote and an empty line are errors; env names are validated.
9. Remove the `-i` rule: test 8 fails.

## CAT-5 npm installer and managed Node (L, needs CAT-2, CAT-3; watch)

Prerequisite: the npm-agents ADR (design section 10) is merged; the builder does not write it.

Files: `crates/dirigent-catalog/src/{runtime,npm,range}.rs`, test kit additions (`FixtureRegistry`, `FakeNpm`).

```rust
pub struct Runtimes;  // new(root, Arc<Catalog>, Arc<Downloader>, RuntimeMode); ensure(RuntimeId, &dyn Fn(Progress)) -> RuntimeHandle; find(RuntimeId) -> Option<RuntimeHandle>
pub struct RuntimeHandle { pub version: String, pub bin_dir: PathBuf, pub program: PathBuf }
pub struct InstallEnv { pub data_dir: PathBuf, pub registry: String, pub runtimes: Arc<Runtimes>, pub npm_program: Option<PathBuf> }
pub async fn install_npm(env: &InstallEnv, spec: &NpmSpec, dest: &Path, progress: &dyn Fn(Progress)) -> Result<NpmInstalled, InstallError>;
pub async fn reinstall_offline(env: &InstallEnv, dest: &Path) -> Result<(), InstallError>;   // npm ci --offline --ignore-scripts
pub fn node_range_satisfied(range: &str, version: &str) -> Result<bool, RangeError>;
```

Behaviour: design 3.2 (npm) and 3.4 exactly: generated `package.json`, the `npm install` flags, two distinct empty config files, `npm rebuild` only for `scripts`, integrity check against the lockfile, bin check. `node_range_satisfied` supports `||`, space-AND, `>= > <= < =`, partial versions, `^`, `~`, `x`/`*`.

Tests:
1. Range table of at least 20 rows, including `>=24.16.0 <25 || >=26.1.0` (24.22.3 yes, 25.0.0 no, 26.0.9 no, 26.1.0 yes), `>=22.19 <23 || >=24 <27` (22.18 no, 22.19.0 yes, 23.1.0 no, 24.22.3 yes, 27.0.0 no), `>=20`, `>=22.19.0`; malformed input is `Err`.
2. `Runtimes::ensure` installs a fixture Node archive (a shell stub `bin/node` printing `v24.22.3`) through fixture server and mirror; a second call makes no request; a wrong checksum installs nothing.
3. With `FakeNpm` (a script that logs argv and env to JSON and creates `node_modules/<pkg>`, `.bin/<bin>`, `package-lock.json`): the argv list equals the one in design 3.2; the two `NPM_CONFIG_*` files differ and are empty; PATH starts with the Node bin dir; `package.json` has exact versions, companions, and `allowScripts` only for `scripts`.
4. `scripts = []` makes no `rebuild` call; `scripts = ["x"]` makes exactly one `npm rebuild x --foreground-scripts` after the install.
5. A lockfile integrity different from the pin gives `Integrity` and removes `dest`; a missing bin gives `BinMissing`; an unsatisfied `node` range gives `NeedsRuntime` before any npm call.
6. `reinstall_offline` runs `npm ci --offline --ignore-scripts` from the saved lockfile; no lockfile is an error.
7. Real npm (skipped with a printed reason when `node`/`npm` are absent): `FixtureRegistry` serves `fake-agent` and `fake-dep`, each with a postinstall marker, SRI computed at test time. With `scripts = ["fake-agent"]` the agent's marker exists, the dependency's does not, `.bin/fake-acp` runs; a tampered tarball gives `Integrity`.
8. Real npm with a hostile `HOME/.npmrc` (`registry=http://127.0.0.1:1/`, `ignore-scripts=true`, `omit=optional`): the install still succeeds.
9. Point both config variables at one file: tests 7 and 8 fail ("double-loading config").

## CAT-6 uv and script installers (M, needs CAT-3, CAT-5)

Files: `crates/dirigent-catalog/src/{uv,script}.rs`; test kit `FakeUv`.

```rust
pub async fn install_uv(env: &InstallEnv, spec: &UvSpec, dest: &Path, progress: &dyn Fn(Progress)) -> Result<UvInstalled, InstallError>;   // {program, version}
pub async fn install_script(env: &InstallEnv, spec: &ScriptSpec, agent: &AgentId, dest: &Path, opts: ScriptOpts, progress: &dyn Fn(Progress)) -> Result<ScriptInstalled, InstallError>;
pub struct ScriptOpts { pub confirm: Option<String>, pub accept_unverified: bool, pub timeout: Duration }
```

Behaviour: design 3.2 (uv, script). The script's environment is built from scratch: `HOME`, a minimal `PATH`, proxy variables, nothing else.

Tests:
1. uv argv and env exactly as designed (`--no-config --no-build`, `--python` only when set, `allow_build` drops `--no-build`, the four `UV_*` variables).
2. Program resolution: `cmd` given; one executable in `uv/bin`; several give `AmbiguousCommand`; none give `BinMissing`. Version parsing for `==` and `@`.
3. The uv runtime is ensured through `Runtimes` from a fixture archive.
4. Script with a wrong pinned sha256 is refused before it runs (its marker file is absent).
5. No sha256 and no confirmation gives `ConfirmationRequired{text}`; with `confirm == text` it runs; with `accept_unverified` the sha256 is returned for recording.
6. A secret variable set in the test process is not visible to the script (it dumps `env` to a file); `HOME` is `agents/<id>/home`; a proxy variable is passed.
7. The timeout kills the script and its child (limit 300 ms, script sleeps).
8. Success needs an executable at `bin` below HOME, else `BinMissing`; script output lines reach the progress callback.
9. Pass the full parent env: test 6 fails.

## CAT-7 ACP probe, `authenticate`, auth errors (M, needs CAT-0, CAT-1; watch: protocol)

Files: `dirigent-acp/src/{probe,auth,connection,mapping,error}.rs`; tests in `dirigent-fake-agent/tests/probe_auth.rs`.

```rust
pub struct AcpProbe;  impl AcpProbe { pub async fn run(command: AgentCommand, cwd: PathBuf, opts: ProbeOptions) -> Result<ProbeReport, AcpError>; }
pub struct AcpAuth;   impl AcpAuth { pub async fn connect(command: AgentCommand, cwd: PathBuf) -> Result<(AcpAuth, ProbeReport), AcpError>;
                                      pub async fn authenticate(&self, method_id: &str) -> Result<(), AcpError>;
                                      pub async fn logout(&self) -> Result<(), AcpError>;  pub async fn close(self); }
```

Behaviour: the handshake advertises `auth.terminal = true` and maps `init.auth_methods` to `AuthMethodView` (`Agent` is `terminal: false`, `Terminal` is `true`) and `agentCapabilities.auth.logout` to `can_logout`. A `session/new` error with code -32000 becomes `AcpError::AuthRequired(methods)`; every other error keeps its mapping. `AcpProbe::run` uses the same spawn, supervisor and stderr tail as sessions, optionally calls `session/new`, then kills the process; the whole call is bounded by `opts.timeout`.

Tests (fake agent):
1. Probe reports both methods with the right `terminal` flags and `can_logout`.
2. `required = true` with `new_session`: `auth_required = true`, methods present, no error.
3. `AcpSession::start` against a required-auth fake returns `AuthRequired(methods)`.
4. `AcpAuth::authenticate("api-key")` then `AcpSession::start` succeeds; an unknown method is `Protocol`.
5. After `logout`, `session/new` is refused again.
6. `initialize_delay_ms` beyond the timeout: the probe returns an error within `timeout + 1 s` and the child process no longer exists.
7. `crash_on_start`: the error carries the stderr tail.
8. Twenty probes in a loop leave no child process behind.
9. Do not advertise `auth.terminal`: test 1 fails.

## CAT-8 Controls: parsing, snapshots, set commands (L, needs CAT-0, CAT-1; watch: protocol)

Files: `dirigent-acp/src/{controls,connection,mapping,session}.rs`, `dirigent-drivers/src/{lib.rs,acp/actor.rs}`; tests in `dirigent-fake-agent/tests/controls.rs`.

```rust
pub(crate) fn normalise(modes: Option<&SessionModeState>, options: Option<&[SessionConfigOption]>, legacy: Option<&LegacyModels>) -> SessionControls;
pub(crate) fn parse_legacy_models(raw: &serde_json::Value) -> Option<LegacyModels>;      // tolerant, never panics
impl AcpSession { pub async fn set_control(&self, control_id: &str, value: ControlValue) -> Result<(), AcpError>; pub fn controls(&self) -> Option<SessionControls>; }
pub fn apply_picks(picks: &BTreeMap<String, ControlValue>, current: &SessionControls) -> Vec<(String, ControlValue)>;
```

Behaviour: design section 6. `session/new` is sent as an `UntypedMessage` so the typed fields and the legacy `models` come from one response. `config_option_update` and `current_mode_update` fold into the snapshot; `ControlsChanged` is emitted after the handshake and before `StateChanged(Idle)`, then only when the snapshot differs. `set_control` validates id and value against the snapshot before sending; routing by `source`. The driver forwards `SessionCommand::SetControl` and sets `AgentCapabilities.set_model`.

Tests:
1. `normalise` table: each category maps to the right kind; `Other("speed")` is Speed; id fallback when the category is missing; groups survive; booleans are toggles.
2. Dedupe: modes plus a `mode` option show only the option; legacy models plus a `model` option show only the option.
3. `parse_legacy_models` on 200 generated JSON values (seeded) never panics; partial entries are skipped.
4. End to end: `ControlsChanged` arrives before `Idle` with the expected options.
5. `set_control(model, deep-1)` updates the snapshot and the next reply shows `[model=deep-1`.
6. Unknown id or value outside the choices gives `Rejected` and the fake agent sees no request.
7. Mode goes through `session/set_mode`, a legacy model through `session/set_model`.
8. A `resend_every_turn` agent gives one `ControlsChanged` for N turns and another after a real change.
9. `apply_picks` drops vanished ids and values and keeps order. 10. `set_model` capability matches the presence of a Model control.
11. Skip the choice validation: test 6 fails.

## CAT-9 Login runner (M, needs CAT-0; watch: concurrency)

Files: `crates/dirigent-catalog/src/login/{mod,ansi,pty}.rs`. New dependency `portable-pty` (login CLIs need a TTY; it is also what ENG-06 will use).

```rust
pub struct LoginRunner;  impl LoginRunner { pub fn new(limits: LoginLimits) -> Self; pub async fn start(&self, cmd: LoginCommand, events: mpsc::Sender<LoginEvent>) -> Result<LoginHandle, LoginError>; }
pub struct LoginCommand { pub login_id: String, pub program: PathBuf, pub args: Vec<String>, pub env: Vec<(String, String)>, pub cwd: PathBuf }
impl LoginHandle { pub async fn send_line(&self, text: &str) -> Result<(), LoginError>; pub async fn cancel(&self); pub fn status(&self) -> LoginStatus; pub async fn wait(&self) -> bool; }
pub fn strip_ansi(input: &str) -> String;  pub fn find_urls(text: &str) -> Vec<String>;
```

Behaviour: design section 5. PTY reads run in `spawn_blocking`; the child gets only `PATH`, `HOME`, `TERM=xterm-256color`, `LANG`, proxy variables and the given env; cancel and timeout kill the whole process group; the last 64 KB are kept.

Tests (shell scripts and the fake agent's `--login`):
1. `strip_ansi` table of 20 inputs: colours, OSC titles, cursor moves, carriage returns.
2. `find_urls`: https URL inside a sentence, trailing punctuation trimmed, two URLs, no false positive.
3. A script prints a URL, reads a line, answers `ok` only for `ABC`: events are Output, Link, then `Finished{ok:true}` after `send_line("ABC")`.
4. A wrong code gives `Finished{ok:false}` with the exit code in the message.
5. Cancel kills a `sleep 60` child within 1 s. 6. A 300 ms timeout ends the run with "timed out" and no process remains.
7. A secret variable of the test process is invisible to the child.
8. Two MB of output do not block; `status().output` holds at most 64 KB.
9. `send_line` after exit gives `NotRunning`; the typed text appears in no event and no captured log line.
10. `tty` in the child prints a device path. 11. Stop scrubbing the env: test 7 fails.

## CAT-10 Sandbox runtime (M, no dependencies)

Prerequisite: the sandbox-endpoint ADR (design section 10) is accepted, or Marco confirmed the CLI approach of question 2.

Files: `dirigent-drivers/src/sandbox/{mod,config,validate,cli,manager}.rs`; tests with a fake CLI script written at test time (logs argv and env to a file, answers `ps`, `inspect`, `create`, `exec`).

```rust
pub fn validate_endpoint(ep: &str, allow_plain_tcp: bool) -> Result<Endpoint, SandboxError>;
pub fn validate_mount(src: &Path, data_dir: &Path) -> Result<(), SandboxError>;
pub fn create_args(cfg: &SandboxConfig, name: &str, mounts: &Mounts) -> Vec<String>;   // pure
pub fn exec_args(container: &str, cwd: &Path, env_names: &[String], program: &str, args: &[String]) -> Vec<String>;   // pure
pub struct SandboxManager;  // new(cfg, instance_id, data_dir); wrap(cmd, cwd, &Mounts) -> AgentCommand; reap_idle(); sweep_orphans(&HashSet<PathBuf>); check(probe_dir) -> Vec<CheckItem>; status()
```

Behaviour: design section 7. `wrap` ensures the container (`ps` by label, `create` and start when absent or exited) and returns `AgentCommand{program: cli, args: exec_args(..), env: [DOCKER_HOST, TLS vars, the agent env values by name]}`.

Tests:
1. Endpoints: accept `unix:///run/user/1000/podman/podman.sock`, `tcp://127.0.0.1:2375`, `ssh://u@h`; reject `unix:///var/run/docker.sock`, `unix:///run/docker.sock`, a symlink resolving to them, any `docker.sock` name, and `tcp://evil:2375` without TLS or `allow_plain_tcp`.
2. Mounts: reject `/`, `/proc`, `/sys`, `/dev`, `/etc`, `/run`, `/var/run`, the data dir and its parents, a path holding a unix socket, a symlink to `/etc`; accept a workspace in a temp dir.
3. `create_args` equals a golden vector: `--init`, `--cap-drop ALL`, `--security-opt no-new-privileges`, `--read-only`, limits, labels, workspace rw mount at its own path, install roots ro, `--tmpfs /tmp`, `--network bridge`; `host` network is rejected; podman adds `--userns=keep-id`; no argument mounts a socket.
4. `exec_args`: `exec -i -w <cwd> -e NAME <container> program args`; never `-t`; no argument contains an env value.
5. `wrap` with the fake CLI: first call `ps`, `create`, `start`; second call for the same workspace makes no second create; another workspace creates another container.
6. An exited container is recreated once; a failing create returns `Create{stderr}`.
7. `reap_idle` with an injected clock stops and removes after `idle_minutes` and spares busy containers; `sweep_orphans` removes only containers labelled with this instance.
8. `check` passes when the fake CLI makes the mounted file visible, fails with a fix text when not.
9. `DOCKER_HOST`, `DOCKER_TLS_VERIFY` and `DOCKER_CERT_PATH` reach the CLI environment.
10. Remove the socket check: tests 1 and 2 fail.
