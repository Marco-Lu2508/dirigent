# P1-A4 builder tasks, part 2 (CAT-11 to CAT-19)

Design: [P1-catalog.md](P1-catalog.md). Part 1: [P1-catalog-tasks-1.md](P1-catalog-tasks-1.md). Rules and notation as in part 1. "Fake npm", "fixture server" and "fake docker" are the helpers from CAT-3, CAT-5, CAT-6 and CAT-10.

## CAT-11 Installer, resolver, versions, updates (L, needs CAT-2, CAT-3, CAT-5, CAT-6; watch)

Files: `crates/dirigent-catalog/src/{install,layout,resolve,update,jobs}.rs`.

```rust
pub struct Layout { pub data_dir: PathBuf }   // agent_dir, install_dir(id, ver, platform), active_file, home, cache dirs
impl Installer {
    pub async fn install(&self, spec: &AgentSpec, opts: InstallOptions, verify: Option<&dyn Verifier>, ev: &dyn InstallEvents) -> Result<InstalledRecord, InstallError>;
    pub fn uninstall(&self, id: &AgentId, version: Option<&str>) -> Result<(), InstallError>;
    pub fn installed(&self, id: &AgentId) -> Option<InstalledRecord>;  pub fn versions(&self, id: &AgentId) -> Vec<InstalledRecord>;
    pub fn set_active(&self, id: &AgentId, version: &str) -> Result<(), InstallError>;
    pub fn gc(&self, id: &AgentId, keep: usize) -> Result<usize, InstallError>;  pub fn sweep_staging(&self);
}
pub trait Verifier: Send + Sync { fn verify(&self, launch: &ResolvedLaunch) -> BoxFuture<'_, Result<(), String>>; }   // handshake in production
pub trait SecretResolver: Send + Sync { fn get(&self, agent: &AgentId, name: &str) -> Option<String>; }
impl Resolver { pub fn resolve(&self, spec: &AgentSpec, state: &AgentState, installed: Option<&InstalledRecord>, secrets: &dyn SecretResolver) -> Result<ResolvedLaunch, ResolveError>; }
pub struct ResolvedLaunch { pub command: AgentCommand, pub origin: LaunchOrigin, pub version: Option<String>, pub client_fs: bool, pub path_map: Option<PathMap> }
impl UpdateChecker { pub async fn check(&self, spec: &AgentSpec, installed: Option<&InstalledRecord>) -> Result<UpdateCheck, UpdateError>; }  // {offer: Option<UpdateOffer>, offline: bool}
pub struct Jobs;   // single-flight per agent, global limit 2, cancel tokens, progress fan-out
```

Behaviour: design 3.1, 3.2, 3.6, 3.7. Method choice: the first `install` entry runnable on this host unless `state.method` forces another; a `script` method runs only when chosen or when it is the only one. The resolver builds PATH (`<node bin>`, `<install>/npm/node_modules/.bin`, then the inherited PATH), expands `{install_dir}`, merges env as spec < state < secrets, and falls back to `system` only when the preference allows. `Debug` of `ResolvedLaunch` redacts env values. `active.json` is written to a temp file and renamed. Versions are compared with the `semver` crate (MIT/Apache, needed for pins and update offers; calver such as `2026.11.12` parses as semver); a version that does not parse is offered as an update only when the strings differ.

Tests (fake npm, archives from the fixture server, no network):
1. Binary install: layout, `.dirigent-install.json`, `active.json`; the resolved program lies inside the install dir with the spec's args.
2. npm install via fake npm: PATH starts with the managed Node bin; a Pi-style `{install_dir}` env value is expanded.
3. Two versions installed; `set_active` swaps atomically (200 concurrent reads never see a partial file); uninstalling the active version is refused unless it is the only one; `gc(keep = 1)` removes the oldest.
4. A failing `Verifier` removes the new version and the previous one stays active.
5. A leftover `.staging-x` is swept; a second process holding the lock (child holding `flock`) gives `Busy`.
6. Two concurrent installs of one agent run once and return the same record; a third agent waits while two jobs run.
7. Offline: a missing artifact gives `Offline{missing}` naming the exact files; with a seed dir and the server stopped the install works.
8. System fallback: no managed install and `cmd` on PATH gives origin System with the `--version` string; preference `managed` gives `NotInstalled`.
9. `UpdateChecker`: a newer npm latest is `reviewed = false`; a catalog pin newer than the installed version is `reviewed = true`; offline gives `offline = true` and no offer; prereleases are ignored.
10. A secret from the resolver reaches the env but never the `Debug` output.
11. Skip the rollback in `install`: test 4 fails.

## CAT-12 Preflight and health (M, needs CAT-2, CAT-7, CAT-11)

Files: `crates/dirigent-catalog/src/preflight.rs`.

```rust
pub trait ProbeRunner: Send + Sync { fn probe(&self, cmd: AgentCommand, cwd: PathBuf, opts: ProbeOptions) -> BoxFuture<'_, Result<ProbeReport, AcpError>>; }   // AcpProbe in production
impl Preflight { pub fn new(installer: Arc<Installer>, resolver: Arc<Resolver>, runtimes: Arc<Runtimes>, probe: Arc<dyn ProbeRunner>) -> Self;
                 pub async fn run(&self, spec: &AgentSpec, state: &AgentState, level: PreflightLevel) -> AgentStatus; }
```

Behaviour: design section 4 and the login-option order of section 5: announced methods first, then declared terminal specs, then env names, then the docs link; never an empty list. Disk space comes from an injected function.

Tests:
1. Level 0 failure modes each give exactly one failing check with the right id and fix: not installed (`Install`), runtime missing (`InstallRuntime`), unsupported platform, `requires_native` missing (`OpenUrl`), `cmd` not executable, low disk.
2. Level 1: a fake executable prints a version and `installed_version` is set; a hanging one gives a warning after the timeout.
3. Level 2 with a scripted `ProbeRunner`: success is `Ready`; an error with a stderr tail is `Broken` and the message contains the tail.
4. Level 3: `auth_required` gives `Unauthenticated` and the login order above; with nothing announced or declared the list holds the docs option only.
5. A `tui` spec is listed with `tui = true`.
6. `claude-code` with `claude` on PATH but no adapter: the `installed` check explains the difference.
7. Level 0 for all 22 built-ins finishes in under 250 ms on a warm temp dir and starts no process.
8. An unmet `node` range gives `NeedsRuntime` and the message contains the range.
9. Swallow the probe error: test 3 fails.

## CAT-13 Catalog service, store, events (L, needs CAT-0, CAT-4, CAT-11, CAT-12)

Files: `dirigent-store/{migrations/0002_catalog.sql,src/{catalog,migrations}.rs}`, `dirigent-server/src/catalog/{mod,service,directory,secrets,events}.rs`, `startup.rs`, `config.rs` (`DIRIGENT_SEED_DIR`), `hub.rs` (a second broadcast channel for `CatalogEvent`).

```rust
impl Store { pub fn list_agent_defs(&self) -> Result<Vec<AgentDefRow>>; pub fn put_agent_def(&self, row: &AgentDefRow) -> Result<()>; pub fn delete_agent_def(&self, id: &AgentId) -> Result<()>;
             pub fn agent_state(&self, id: &AgentId) -> Result<Option<AgentState>>; pub fn put_agent_state(&self, id: &AgentId, s: &AgentState) -> Result<()>;
             pub fn default_picks(&self, id: &AgentId) -> Result<BTreeMap<String, ControlValue>>; pub fn put_default_picks(&self, id: &AgentId, p: &BTreeMap<String, ControlValue>) -> Result<()>; }
pub struct CatalogService;  // new(&ServerConfig, Store, Arc<EventHub>) -> Arc<Self>; one method per route of contracts section D
pub trait AgentDirectory: Send + Sync { fn list(&self) -> Vec<AgentInfo>; fn prepare<'a>(&'a self, id: &'a AgentId, cwd: &'a Path, sandbox: Option<bool>) -> BoxFuture<'a, Result<PreparedAgent, DirectoryError>>; }
pub struct PreparedAgent { pub driver: Arc<dyn AgentDriver>, pub start: StartSession }
```

Behaviour: sources are the embedded built-ins, `agents.toml` entries (`source = file`, `editable = false`) and `agent_defs` rows, with overrides from `agent_state`. After the server listens, one background task runs level 0 for every entry and publishes `CatalogEvent::Agent` on change. Job events are coalesced to four per second per job, the final one always sent. A lagging catalog receiver gets `Reload`. `SessionManager` takes `Arc<dyn AgentDirectory>` instead of the fixed map; this task provides a directory without sandbox or picks (CAT-15 adds them). `SecretResolver` reads `DIRIGENT_SECRET_<AGENT>_<NAME>` (upper case, `-` becomes `_`).

Tests (in-memory store, fixture server):
1. Migration 0002 applies to a copy of a P0 database that holds sessions; old tables and rows are intact.
2. Store CRUD round trips for defs, state and picks.
3. Start: 22 built-ins plus file entries, unique ids; the file entry is `editable = false`.
4. Add a command agent, rebuild the service on the same database: it is still listed.
5. Adding a built-in id or an alias is `BadRequest`.
6. `AgentDirectory::list` reports `available` from the last level-0 status; unknown is `NotFound`; a disabled agent is unavailable.
7. An install job emits phases in order with at most four events per second (fake clock) and always the final one; a lagging receiver gets `Reload`.
8. The service constructor returns in under 100 ms with 22 entries; preflight finishes afterwards.
9. A secret value never appears in `entries()` serialised to JSON.
10. `catalog.update_check = never` returns no offers and makes no request.
11. Remove the collision check: test 5 fails.

## CAT-14 Catalog HTTP API (M, needs CAT-13)

Files: `dirigent-server/src/api/{catalog,agents,jobs}.rs`, router in `app.rs`, WebSocket forwarding of `CatalogEvent` in `ws.rs`, `tests/acceptance_catalog.rs`.

Behaviour: handlers for `catalog/*`, `agents/validate|add|update|remove|install|uninstall|pin|updates|preflight`, `jobs/list|cancel` with the same auth, CSRF and error mapping as the P0 commands. Body limits: distribution JSON 64 KB, command line 4 KB. `agents.allow_custom = false` answers `Forbidden` to distribution and command adds. An install of a method that has `confirm` text needs `InstallRequest.confirm` equal to it.

Tests (real server on `127.0.0.1:0`, fixture registry and artifacts, fake agent):
1. `catalog/list` returns the 22 built-ins with status; no cookie gives 401, no CSRF header gives 403.
2. A command-line-only agent (a `command` entry running the fake agent) completes a full turn through sessions create, prompt and transcript.
3. Registry flow: `catalog/refresh`, `catalog/registry` (with `runs_here`), `agents/add{registry}`, `agents/install`, job events over WebSocket, status `Ready`, then a session turn. Two requests, which the UI sends from one click.
4. `agents/validate` returns the lint errors for `docker exec c agent` and persists nothing.
5. An install without the required `confirm` is 400 and quotes the text; with it the job starts.
6. Registry server down: `catalog/refresh` is 200 with `offline = true`, the snapshot is used.
7. Pin, uninstall and updates: happy paths plus 409 for uninstalling the active version while another version is installed (the only version can go: 200).
8. Oversized bodies are rejected; `allow_custom = false` gives 403.
9. A client connected before the install sees `Catalog{Job}` messages; a client connecting later sees none replayed and reloads through `catalog/list`.
10. `UpdateAgentRequest.secrets` never comes back: responses show `secret_names` only.
11. Drop the CSRF check on `agents/install`: test 1 style check fails.

## CAT-15 Auth, controls and sandbox in sessions (L, needs CAT-7, CAT-8, CAT-9, CAT-10, CAT-13; watch)

Files: `dirigent-server/src/{sessions,commands}.rs`, `src/api/{auth,logins,sandbox,controls}.rs`, `src/catalog/directory.rs`, `tests/acceptance_catalog_auth.rs` and `tests/acceptance_controls.rs` (the P0 file `acceptance_auth.rs` covers pairing and stays untouched).

Behaviour:
- `SessionManager::create` calls `directory.prepare(agent, cwd, sandbox)`: resolve the launch, wrap with the sandbox when the request override (`CreateSessionRequest.sandbox`) or `sandbox.config.mode` says so, start the driver, then send the stored `default_picks` as `SetControl` commands once the session is Idle (skipping values the agent no longer offers). A driver `AuthRequired` becomes `ErrorCode::AgentAuthRequired`.
- `agents/auth/info` runs a level-3 probe and returns `AuthInfo`; `authenticate` and `logout` use `AcpAuth`; both refresh the agent snapshot.
- `logins/start{agent_id, option_id}`: resolve the option (announced terminal method or declared `LoginSpec`) to a command with the Resolver, start the runner, forward its events as `CatalogEvent::Login`; on `Finished{ok}` re-probe and publish the agent snapshot. `tui` options answer `BadRequest("needs the terminal")`. `logins/input` text is never logged. `logins/status` returns the kept output.
- `sessions/control` sends `SetControl`, waits for `accepted`, returns `{}`, and on success stores the pick in `agent_state.default_picks`; the new snapshot arrives as `ControlsChanged`. `TranscriptResponse.controls` is filled from the last snapshot. `agents/controls` is a level-3 probe.
- Sandbox routes use `SandboxManager`; saving `sandbox.config` runs `validate_endpoint`, so a host-socket endpoint is rejected with 400.

Tests (acceptance style, fake agent, fake docker):
1. Required-auth fake: `sessions/create` gives 424 `agent_auth_required` naming the agent; `auth/info` lists the methods; `authenticate` succeeds and create works.
2. Terminal login end to end with the fake's `--login`: WebSocket shows Output and Link, `logins/input` with `ABC123` ends `Finished{ok:true}`, `auth/info` says authenticated; the request body is absent from the captured server logs.
3. Controls: the create response's transcript carries `controls`; `sessions/control{model, deep-1}` yields `ControlsChanged`; the next reply shows `[model=deep-1`; a reload still shows the snapshot; a new session of the same agent starts with `deep-1`.
4. A value outside the choices is 400, an unknown session 404, a pick during a running turn is accepted.
5. Sandbox on with the fake docker (it runs the program after `--`): the log shows create and exec with the expected mounts, a prompt works; `sandbox = false` in the request overrides; a host-socket endpoint is refused at save.
6. Container creation fails: session create is 502 with the CLI's message and no process is left.
7. `sandbox/check` reports pass and fail from the fake CLI. 8. A `tui` login option is 400. 9. `logout` returns the agent to unauthenticated.
10. Skip the pick validation: test 4 fails.

## CAT-16 Conformance suite, CLI, docs (M, needs CAT-14, CAT-15)

Files: `crates/dirigent-fake-agent/tests/catalog_conformance.rs` (+ `support/`), `crates/dirigent-server/src/cli/{mod,agents}.rs` (`dirigent agents ...`), `docs/user/agents.md`, `docs/ARCHITECTURE.md` (crate table row for `dirigent-catalog`, section 10 sandbox decision), `scripts/sandbox-smoke.sh`, `justfile` (`catalog-live`, not part of `ci`).

Conformance suite (the CI form of the AGT-02 done condition): for each of the 22 built-in specs, build a fixture for its method (npm: fake npm whose bin execs the fake agent; binary: an archive holding a launcher script; script: a local install script), patch the in-memory spec so URLs go through the mirror and sha256/integrity match the fixtures, then install, resolve, pass preflight level 2, create a session through `AcpDriver`, send a prompt and see the streamed reply and `TurnEnded`. A second pass sets the fake to `auth.required` and asserts level 3 gives `Unauthenticated` with login options that include the entry's declared flows or its docs link.

CLI (a new `agents` subcommand next to P0-T7's `healthcheck` and `token`; re-check the clap enum after T7 merges): `dirigent agents list [--json]`, `check [--install] [--all|<id>...] [--level n]`, `install <id> [--version v]`, `prefetch <id>...|--all --to <dir>`, `login <id>` (runner on the local terminal). Exit code 1 when any check fails.

Docs: `docs/user/agents.md` covers the catalog, adding agents, pins and updates, offline and seed dirs, mirrors, sign-in, pickers, the compose example with a sandbox sidecar that shares the data volume at the same path, and troubleshooting.

Tests:
1. 22 cases `conformance::<id>::install_and_turn`, each naming its id on failure.
2. 22 cases `conformance::<id>::shows_login`.
3. `prefetch` fills a seed dir; with the fixture server stopped, a following `install` works from it.
4. `check --all` prints 22 rows and exits 0 on the fixture setup; one broken fixture exits 1 and names the entry.
5. `just --list` shows `catalog-live`; `just ci` does not run it.
6. Change one fixture checksum: only that entry's case fails, with `ChecksumMismatch`.
7. Manual gates G1 to G3 of design section 10 are run once and the results are pasted into the PR; pins and `scripts` lists are corrected from G1.

## CAT-17 UI: agents page (M, needs CAT-0; wire after CAT-14)

Files: `dirigent-ui/src/agents/{mod,state,view,api}.rs`, route and sidebar link in `app.rs`. Pure state in `state.rs`, native-testable like the P0 reducers.

```rust
impl AgentsState { pub fn load(&mut self, r: CatalogResponse); pub fn apply(&mut self, e: CatalogEvent) -> Option<AgentsAction>; pub fn cards(&self) -> Vec<CardVm>; }
pub fn actions_for(card: &CardVm) -> Vec<CardAction>;   // Install, Update, UpdateUnreviewed, Pin, Uninstall, Check, SignIn
```

Behaviour: one card per entry (name, trust badge, source badge, version and pin, status chip, managed or system, size), progress bar from `Job` events (phase and bytes), dialogs for unreviewed updates and for `confirm` text (shown in full, checkbox, echoed back in the request), offline banner from `RegistryInfo`, "Check for updates", a filter by status, keyboard access. `Reload` triggers a refetch.

Tests (native):
1. `load` of a 22-entry snapshot gives 22 cards in name order with the expected chips.
2. `Job` events move the progress bar; a final `Agent` event refreshes the card.
3. `actions_for`: NeedsInstall gives Install; Ready with a reviewed update gives Update, Pin, Uninstall, Check; an unreviewed update gives `UpdateUnreviewed` (needs confirmation); a community entry's install needs the echoed text; Unauthenticated adds SignIn.
4. `Reload` returns `AgentsAction::Refetch`. 5. An offline registry shows the banner.
6. `just ui-build` passes. 7. Ignore `Reload`: test 4 fails.

## CAT-18 UI: add agent and sign-in (M, needs CAT-0; wire after CAT-14, CAT-15)

Files: `dirigent-ui/src/agents/{add,signin,console}.rs`.

Behaviour: the add dialog has three tabs. Registry: search, rows from `RegistryAgentView` (unsupported rows disabled, "Available as Claude Code" for built-ins, a warning chip and an `accept_unverified` checkbox when there is no checksum), "Add and install". Distribution JSON: textarea, validation through `agents/validate` after 400 ms of quiet, errors, lints and the preview spec. Command line: command and env rows, the same validation, lint messages inline, errors disable Add. The sign-in panel lists announced methods, declared terminal flows, an API-key option (write-only field sent as `secrets`), and the docs link; a banner when the page host is not loopback; `tui` options disabled with the reason. The console shows ANSI-free output, renders `Link` as an anchor (`http` and `https` only, `rel="noopener noreferrer"`), has one input line (Enter sends, the text is not kept in state), Cancel and an exit chip.

Tests (native):
1. Five keystrokes within 400 ms give one validate request; an older response is ignored by sequence number.
2. Registry rows: unsupported disabled, alias shown as built-in, missing checksum needs the checkbox.
3. Command tab: lints map to inline messages; an error disables Add.
4. Sign-in ordering: announced, declared, API key, docs; `tui` disabled; `is_remote("localhost")` false, `is_remote("agents.example.com")` true.
5. Console reducer: Output appends, `Link` with `javascript:` is dropped, `Finished` sets the chip, the sent line is not in state.
6. After saving an API key the field is empty and only `secret_names` shows. 7. Allow `javascript:` links: test 5 fails.

## CAT-19 UI: pickers (M, needs CAT-0; wire after CAT-15)

Files: `dirigent-ui/src/{controls,composer,state}.rs`.

```rust
pub struct ControlsVm { pub items: Vec<PickerVm> }   // ordered Model, Reasoning, Mode, Speed, ModelSetting, Other
impl ControlsVm { pub fn from(c: &SessionControls, pending: &PendingPicks, state: SessionState) -> Self; }
pub fn filter_choices(choices: &[ControlChoice], query: &str) -> Vec<ChoiceVm>;   // name, description, group; headers kept
```

Behaviour: the composer toolbar shows Model, Reasoning, Mode and Fast, plus "More" for the rest. Selects with more than 12 choices become a searchable list; booleans are switches. A pick sends `sessions/control`, shows the value dimmed with "applies from your next message" until a snapshot contains it, follows the agent if the snapshot disagrees, and reverts with a toast after 10 s or on error. The toolbar is read-only while the session is Starting, Failed or Closed. `SessionState.controls` comes from `ControlsChanged` and from `TranscriptResponse.controls`.

Tests (native):
1. Ordering and hiding: absent controls are hidden; empty controls give an empty toolbar.
2. `filter_choices`: case-insensitive over name, description and group; no match gives an empty list; group headers stay.
3. Pending lifecycle: pick, pending, confirming snapshot clears it; a contradicting snapshot wins; the timeout reverts and adds the toast.
4. A reload fills controls from the transcript response; a later event replaces them.
5. Read-only states. 6. A toggle pick sends `ControlValue::Toggle(true)`.
7. Ignore the confirming snapshot: test 3 fails.
