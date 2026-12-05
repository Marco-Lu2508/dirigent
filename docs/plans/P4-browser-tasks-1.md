# P4 browser tasks, part 1: contracts, CDP core, policy, tabs (PB0-PB5)

Design: [P4-browser.md](P4-browser.md) (D1-D18). Next: [tasks-2](P4-browser-tasks-2.md) (PB6-PB11), [tasks-3](P4-browser-tasks-3.md)
(PB12-PB17), [tasks-4](P4-browser-tasks-4.md) (PB18-PB22). Format and rules: [P2-git-tasks-1.md](P2-git-tasks-1.md).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the builder brief (`/opt/data/projects/BUILDER-BRIEF.md`). Branch `feat/PB<n>-<slug>`,
  commit `feat(browser): <what> (PB<n>)`. Scratch dir `/opt/data/cache/scratch/<task-id>/`.
- Tests never use the network, never start a real Chromium unless `DIRIGENT_REQUIRE_CHROMIUM` is set (then missing Chromium fails).
  All CDP tests use the fake server of PB2.
- Source files under 300 lines, one write under 200 lines, no `unwrap`/`expect` outside tests, public items documented.
- Models: Haiku unless stated. Sizes: S up to 300 changed lines, M up to 700, L up to 1,200; none exceeds 1,500.
- `[M]` marks the single deliberate break a builder applies once, checks that the named test fails, restores, and reports.
- A task needing a file it does not own stops and reports.

## PB0 Contract additions (Sonnet; L; wave 0; needs: none)

Creates: `crates/dirigent-types/src/{browser,canvas,capabilities,mcp,skills,ui_spec}.rs`, `crates/dirigent-types/tests/p4_browser.rs`,
`crates/dirigent-types/tests/golden_p4/*.json`, `crates/dirigent-protocol/src/api/browser.rs`, `crates/dirigent-protocol/src/api/canvas.rs`,
`crates/dirigent-protocol/src/api/capabilities.rs`, `crates/dirigent-protocol/src/routes/browser.rs`, `crates/dirigent-protocol/src/routes/p4.rs`,
`crates/dirigent-browser/Cargo.toml`, `crates/dirigent-browser/src/lib.rs` (empty module with `//!` only).
Modifies: `crates/dirigent-types/src/lib.rs`, `crates/dirigent-types/src/global.rs` (append `GlobalEvent::Browser(BrowserEvent)`, `GlobalEvent::Canvas(CanvasEvent)`),
`crates/dirigent-types/src/settings.rs` (`browser: BrowserSettings`, `#[serde(default)]`), `crates/dirigent-protocol/src/{api,routes}.rs`,
`crates/dirigent-ui/src/state.rs` (one arm per new event, `=> {}`), `Cargo.toml` (member `crates/dirigent-browser`, workspace key `dirigent-browser`), `Cargo.lock`.

Types (serde, `rename_all = "snake_case"` unless noted; `Default` for `BrowserSettings`):
- `browser.rs`: `TabId(String)`, `BrowserSettings { chromium: Option<PathBuf>, max_tabs_per_session: u32 (default 4, 1..=16), frame_fps: u32 (default 10, 1..=15),
  allow_hosts: Vec<String> (max 200 entries, each exact host or `*.suffix`), download_limit_bytes: u64 (default 52_428_800) }`.
  `BrowserAction` (tagged `kind`): `Click { x: f64, y: f64 }`, `Type { text: String (max 4,000) }`, `Key { key: String }`, `Scroll { dy: i32 }`,
  `Navigate { url: String }`, `Wait { ms: u32 (max 10,000) }`. `ActionResult { ok: bool, url: String, title: String }`.
  `BrowserFrame { tab: TabId, seq: u64, width: u32, height: u32, jpeg_base64: String, cursor: Option<(f64, f64)> }`.
  `BrowserEvent` (tagged `type`): `TabOpened { tab, session }`, `TabClosed { tab }`, `Frame(BrowserFrame)`, `Takeover { session, on: bool }`, `Blocked { tab, url, reason }`.
  `Annotation { id: u64, tab: TabId, selector: String (max 512), text: String (max 500), note: String (max 2,000), rect: Rect }`, `Rect { x, y, w, h: f64 }`.
  `PageShare { tab, url, title, errors: Vec<ConsoleError (max 200)>, snapshot_base64: Option<String> (max 2 MiB decoded) }`.
- `canvas.rs`: `BoardId(String)`, `CanvasItem { id, kind: CanvasKind, x, y, w, h: f64, z: i32, ref_id: String }`, `CanvasKind` (`chat`, `file`, `terminal`, `note`),
  `CanvasEvent` (`Moved { id, x, y }`, `Added(CanvasItem)`, `Removed { id }`). Max 200 items per board (validated in the store, not types).
- `capabilities.rs`: `CapabilityKind` (`package`, `plugin`, `extension`, `skill`, `prompt`, `mcp_server`), `Capability { kind, name, version: Option<String>, source: String, enabled: bool }`,
  `CapabilityInventory { agent: String, captured_at: String, items: Vec<Capability> }`.
- `mcp.rs`: `McpTransport` (`stdio { command: String, args: Vec<String>, cwd: Option<String> }`, `http { url: String }`), `McpServer { name: String (1..=64, [a-z0-9-]), transport, env_refs: Vec<SecretRef> }`,
  `SecretRef(String)` (must start with `secret://`), `McpScanHit { agent, path, server: McpServer }`, `RegistryHit { name, description, source_url }`.
- `skills.rs`: `SkillPackManifest { name, version, agent, files: Vec<PackFile { path: String, sha256: String (64 hex) }> }`.
- `ui_spec.rs`: `UiSpec { version: u32 (must be 1), root: UiNode }`, `UiNode` tagged `kind`: `card { title, children: Vec<UiNode> }`, `table { headers: Vec<String>, rows: Vec<Vec<String>> }`,
  `chart { chart: ChartKind (bar, line, pie), labels: Vec<String>, values: Vec<f64> }`, `list { items: Vec<UiNode> }`, `text { value: String }`,
  `code { language: String (max 32), value: String }`, `badge { label: String, tone: Tone (neutral, ok, warn, error) }`, `link { label: String, href: String }`.
  Limits constants: `MAX_DEPTH = 8`, `MAX_NODES = 2_000`, `MAX_TEXT = 8_000` (per string). `UiSpec::parse(&str) -> Result<UiSpec, UiSpecError>` lives in PB20.
- Routes (`/api/v1/browser/...`, `/api/v1/canvas/...`, `/api/v1/capabilities/...`, `/api/v1/mcp/...`, `/api/v1/skills/...`) as constants with a doc comment naming body and response.
  The list is in PB14 (canvas), PB16 (capabilities), PB17 (MCP), PB19 (skills) and PB5 (browser). PB0 adds the constants for all of them so later tasks
  do not touch `routes.rs` again; the bodies of routes that do not exist yet are `Option`-free stubs (types only).

Acceptance tests:

1. Every type above round-trips through `serde_json` (one `round_trip` per type, hand-built value).
2. Golden files for `BrowserAction` (every variant), `BrowserEvent` (every variant), `Annotation`, `PageShare`, `CanvasItem`, `CanvasEvent` (every variant),
   `McpTransport` (both), `McpServer`, `CapabilityInventory`, `SkillPackManifest`, `UiSpec` (one node of every `UiNode` kind): `to_string_pretty` equals the file.
3. `BrowserSettings::default()` has `max_tabs_per_session 4`, `frame_fps 10`, `allow_hosts []`, `download_limit_bytes 52428800`.
   `Settings` JSON without a `browser` key decodes to the default; the P0-P3 golden files still pass (`cargo test -p dirigent-types`).
4. `BrowserSettings::validate` rejects `frame_fps 0`, `frame_fps 16`, 201 allow-list entries, and `allow_hosts ["a b"]`; accepts the defaults and `frame_fps 15`.
5. `SecretRef("sk-123")` is rejected by `validate`; `SecretRef("secret://github-token")` accepted. Serialised `McpServer` never contains a `secret://` value
   other than its reference (test with an env ref value containing `token=xyz`, which must be rejected at validation).
6. Routes: `routes_are_unique_and_versioned` passes with the new count; every new constant starts with `/api/v1/`; a test lists every constant and checks it is in `ALL`.
7. `cargo check -p dirigent-types --target wasm32-unknown-unknown` and `cargo check -p dirigent-ui` succeed; `cargo check -p dirigent-browser` succeeds.
8. `[M]` change `FrameRate` default to 16: test 3 fails. `[M]` remove the `secret://` prefix check: test 5 fails.

Done when: tests 1-8 pass; `just fmt-check`; clippy for `dirigent-types dirigent-protocol dirigent-browser` and the UI (wasm).

Wiring: PB0 also adds the empty declarations and mounts that feature tasks fill in, so no later task edits a shared wiring file:
`crates/dirigent-browser/src/lib.rs` (declares `cdp`, `launch`, `tabs`, `screencast`, `ssrf`, `downloads`, `annotate`, `share`, `control`, `testkit`),
`crates/dirigent-drivers/src/lib.rs` (declares `capabilities`, `mcp`, `skills`),
`crates/dirigent-server/src/routes/mod.rs` (mounts empty `browser`, `canvas`, `capabilities`, `mcp`, `skills` routers),
`crates/dirigent-ui/src/lib.rs` (declares `browser`, `canvas`, `capabilities` modules and empty panes `browser::Pane`, `canvas::Pane`, `capabilities::Page` that PB11, PB14 and PB16 fill). Feature tasks own only their own files.

## PB1 CDP client over WebSocket (Sonnet; L; wave 1; needs PB0)

Creates: `crates/dirigent-browser/src/cdp/{mod,client,frames,session}.rs`, `crates/dirigent-browser/src/error.rs`, `crates/dirigent-browser/tests/cdp.rs`.
Modifies: `crates/dirigent-browser/Cargo.toml` (adds `tokio` features `net`, `sync`, `time`, `rt`, `macros`; `tokio-tungstenite` and `serde_json`; exact versions chosen
after reading the registry sources in `/opt/data/.cargo/registry/src/*/` and recorded in the commit body), `crates/dirigent-browser/src/lib.rs`.

Behaviour: `CdpClient::connect(ws_url) -> Result<CdpClient, BrowserError>`; `send(method, params, session: Option<&str>) -> Result<Value, BrowserError>`
matches responses by `id`; events (`{method, params, sessionId}` without `id`) go to a `broadcast::Sender<CdpEvent>`. Each request has a timeout (default 10 s,
`BrowserError::Timeout`). Frames are capped at 16 MiB. A closed socket fails all pending requests with `Cdp("connection closed")`. No `unwrap`.
The reader task and writer share an `mpsc` channel; no lock is held across `.await`.

Acceptance tests:

1. Against the fake server of PB2: `send("Target.getVersion")` returns the scripted result; an event pushed by the fake arrives on `subscribe()`.
2. 500 concurrent `send` calls with ids out of order in the fake's response order: each caller receives its own result.
3. A response with an unknown id is logged and dropped; the connection stays usable.
4. A request to a fake that never answers returns `Timeout` after the configured duration (set to 200 ms in the test).
5. A fake that closes the socket: all pending requests return `Cdp` error; a new `send` returns `Cdp`.
6. A 17 MiB text frame is rejected; the connection is closed with `Cdp`.
7. Truncated or non-JSON frames do not panic; they produce `Cdp("malformed")`.
8. `[M]` match responses by position instead of id: test 2 fails.

Done when: tests pass; gates for `dirigent-browser`; `cargo check -p dirigent-browser --target wasm32-unknown-unknown` is NOT required (server crate).

## PB2 Fake CDP server testkit (Haiku; M; wave 1; needs PB0)

Creates: `crates/dirigent-browser/src/testkit/{mod,fake_cdp}.rs`, `crates/dirigent-browser/tests/fake_cdp_self.rs`.
Modifies: `Cargo.toml` (`[features] testkit = []`, dev-dependency on itself with `testkit`). The `testkit` module declaration is the PB0 stub, gated by `#[cfg(feature = "testkit")]`.

Behaviour: `FakeCdp::start() -> FakeCdp` binds `127.0.0.1:0`, serves WebSocket. `FakeCdp::script(method, handler)` where handler is `fn(Value) -> Reply`
(`Reply::Result(Value)`, `Reply::Error(String)`, `Reply::Silent`). `FakeCdp::emit(event: Value)`. `FakeCdp::close_all()`. Records every received request in order
(`FakeCdp::received() -> Vec<(String, Value)>`). Binds only loopback; the port is random per test.

Acceptance tests:

1. `FakeCdp::start()` followed by a `tokio-tungstenite` connect succeeds; a scripted `Page.navigate` returns its result.
2. `received()` lists requests in send order for 10 requests.
3. `Reply::Silent` causes the client-side timeout (verified via PB1 test 4 style call).
4. Bound address is `127.0.0.1`; a test checks `local_addr().ip().is_loopback()`.
5. `close_all` closes every connection; a second `close_all` is a no-op.
6. `[M]` bind to `0.0.0.0`: test 4 fails.

Done when: tests pass; gates.

## PB3 SSRF and URL policy (Haiku; M; wave 1; needs PB0)

Creates: `crates/dirigent-browser/src/ssrf.rs`, `crates/dirigent-browser/tests/ssrf.rs`.
Modifies: none (`pub mod ssrf;` is the PB0 stub).

Behaviour (D7): `check_url(url: &Url, policy: &UrlPolicy, resolved: &[IpAddr]) -> Result<(), BlockReason>`. Pure function, no I/O; the caller resolves DNS.
Scheme must be `http` or `https` (others: `Scheme`). Blocked IP ranges unless the host is allow-listed: IPv4 loopback, unspecified, link-local, RFC 1918, CGNAT
`100.64.0.0/10`, documentation ranges, `169.254.169.254`; IPv6 loopback, unspecified, unique-local `fc00::/7`, link-local `fe80::/10`, `fd00:ec2::254`,
IPv4-mapped forms of the above. `HostRule::parse("example.com" | "*.example.com")`; wildcard only as a leading `*.`. Allow-listed host skips the IP check only
for names that resolve to public addresses; an allow-listed name resolving to a private address is still blocked (rebinding guard).
`BlockReason` is an enum (`Scheme`, `PrivateAddress(IpAddr)`, `NoAddress`, `Userinfo`).

Acceptance tests:

1. Each blocked range in the list: an address from it returns `PrivateAddress`; one address just outside each range passes.
2. `http://user:pw@example.com` returns `Userinfo`; `file:///etc/passwd` returns `Scheme`; `ftp://` returns `Scheme`.
3. `HostRule::parse("*.example.com")` matches `a.example.com` and not `example.com`; `HostRule::parse("a.*.com")` is an error.
4. Allow-listed `example.com` resolving to `10.0.0.5` is blocked (`PrivateAddress`); resolving to `93.184.216.34` passes.
5. Empty resolved list returns `NoAddress`.
6. `[M]` remove the `169.254.169.254` entry: test 1 fails.

Done when: tests pass; gates.

## PB4 Chromium launcher and profile isolation (Haiku; M; wave 2; needs PB1, PB2)

Creates: `crates/dirigent-browser/src/launch.rs`, `crates/dirigent-browser/src/profile.rs`, `crates/dirigent-browser/tests/launch.rs`.
Modifies: `crates/dirigent-browser/src/lib.rs`, `crates/dirigent-browser/src/error.rs` (`ChromiumMissing`, `Launch(String)`).

Behaviour: `launch(cfg: &BrowserConfig, profile: &str) -> Result<Launched, BrowserError>` spawns the Chromium binary with `--headless=new`,
`--remote-debugging-port=0`, `--user-data-dir=<home>/browser/<profile>/data`, `--disable-extensions`, `--disable-background-networking`,
`--no-first-run`, `--host-resolver-rules` built from the allow-list. `--no-sandbox` is added only when `user_namespaces_available()` is false (reads
`/proc/sys/kernel/unprivileged_userns_clone` when present and `/proc/self/ns/user`), logged as a warning. The DevTools websocket URL is read from
stderr line `DevTools listening on ws://...` with a 10 s timeout. Profile names match `[a-z0-9-]{1,32}`; path validation rejects `..`, separators
and symlinks in the profile dir. Process killed on drop (`kill_on_drop`). Environment passed to the child: only `PATH`, `HOME`, `LANG`, `TMPDIR`; no `DIRIGENT_*`.

Acceptance tests:

1. `profile = "../x"` is rejected with `Launch`; `profile = "Team A"` is rejected.
2. A symlink at `<home>/browser/p` to another directory is rejected.
3. With the fake binary (a script in the testkit printing the DevTools line, PB2 fixture) `launch` returns a websocket URL and the child args contain
   `--user-data-dir=<home>/browser/p/data`.
4. Environment test: the child environment has no key starting with `DIRIGENT_` even when set in the parent (checked by the fake printing its env to a file).
5. Missing binary returns `ChromiumMissing`; with `DIRIGENT_REQUIRE_CHROMIUM` set and no binary, the test fails instead of skipping.
6. Real Chromium (only with `DIRIGENT_REQUIRE_CHROMIUM`): `Browser.getVersion` over PB1 returns a `Chrome/` product string.
7. `[M]` pass the parent environment through unfiltered: test 4 fails.

Done when: tests pass; gates; the image-level Chromium build is in P4-browser section 2 D2 and out of scope here.

## PB5 Tabs, sessions and actions (Sonnet; L; wave 3; needs PB1, PB4)

Creates: `crates/dirigent-browser/src/{service,tabs,actions}.rs`, `crates/dirigent-browser/tests/tabs.rs`.
Modifies: `crates/dirigent-browser/src/lib.rs` (re-exports `BrowserService`, `BrowserError`, `BrowserConfig`).

Behaviour: `BrowserService` owns one Chromium per profile, the CDP client and a `session -> Vec<TabId>` map under one `tokio::sync::Mutex` held only for map
updates (never across a CDP call). `open_tab` checks `max_tabs_per_session` (returns `Cdp("tab limit")` with a typed `TabLimit` variant when exceeded),
calls `Target.createTarget` (`about:blank`), `Target.attachToTarget` with `flatten: true`, then `Page.navigate` after the SSRF check of PB3 (URL resolved with
`tokio::net::lookup_host`, run through `spawn_blocking` is not needed because it is async). `act` maps `BrowserAction` to `Input.dispatchMouseEvent`,
`Input.insertText`, `Input.dispatchKeyEvent`, `Runtime.evaluate` for scroll (no page JS from the user; the scroll expression is a fixed string), `Wait` via `tokio::time::sleep`.
`Navigate` runs the SSRF check again. `close_session` closes all tabs of the session. A tab belongs to exactly one session; `act` on another session's tab
returns `UnknownTab`.

Acceptance tests:

1. Against the fake: `open_tab` for a session creates one target and attaches with `flatten: true` (asserted in `received()`).
2. Opening `max_tabs_per_session + 1` tabs returns `TabLimit` on the last one.
3. `open_tab` to `http://10.0.0.1/` returns `BlockedUrl` and sends no `Page.navigate` (asserted by `received()`).
4. `act(tab_of_session_B)` from session A returns `UnknownTab`.
5. `Click { x: 10, y: 20 }` sends `Input.dispatchMouseEvent` pressed then released with those coordinates.
6. `Type` with text longer than 4,000 is rejected at validation before any CDP call.
7. `close_session` sends `Target.closeTarget` for each tab once; a second call is a no-op.
8. `[M]` skip the SSRF check on `Navigate`: test 3 variant for `Navigate` fails (add that case; the builder writes it).

Done when: tests pass; gates.
