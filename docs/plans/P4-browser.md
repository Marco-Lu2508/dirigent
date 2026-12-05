# P4 browser and integrations, part B: design

Scope: BRW-01, BRW-02, BRW-03 (browser), CANVAS-01 (board), CAP-01, CAP-02, CAP-03 (capabilities), CHAT-07 (generative UI).
Task files: [P4-browser-tasks-1.md](P4-browser-tasks-1.md) (PB0-PB5, contracts and browser core), [P4-browser-tasks-2.md](P4-browser-tasks-2.md)
(PB6-PB11, browser UI and annotations), [P4-browser-tasks-3.md](P4-browser-tasks-3.md) (PB12-PB17, canvas, capabilities, MCP),
[P4-browser-tasks-4.md](P4-browser-tasks-4.md) (PB18-PB22, skill packs and generative UI).
Model: [P2-git.md](P2-git.md) and [P2-git-tasks-1.md](P2-git-tasks-1.md). Architecture: [../ARCHITECTURE.md](../ARCHITECTURE.md) sections 2, 6, 7.
Feature rows: [../FEATURES.md](../FEATURES.md) lines for BRW-01..03, CANVAS-01, CAP-01..03, CHAT-07.

## 1. Findings

- Crate `dirigent-browser` is planned in ARCHITECTURE.md section 2 (may depend on `dirigent-types` only). Not yet in the tree.
- The browser must be headless Chromium driven over CDP. Dirigent has no JavaScript by default (ARCHITECTURE.md section 5);
  the browser runs server-side, so the UI only gets frames, never page JavaScript.
- Reference: `/opt/data/projects/reference/codeg/browser-agent/` (`src/`, `probe.mjs`, `README.md`). It is a Node probe, so it is a
  behavioural reference for the agent-side flow only. Nothing is translated; no header is needed unless a file is derived.
- Security baseline is ARCHITECTURE.md section 6: path validation, unprivileged agent user, audit log, secrets encrypted at rest.
- CAP-02 needs the same process rules as the ACP driver (`dirigent-drivers`): no `DIRIGENT_*` env inheritance, unprivileged user.

## 2. Decisions

- **D1 CDP client: own thin client** over `tokio-tungstenite` (JSON-RPC over WebSocket, about 400 lines, owned by `dirigent-browser`).
  Rejected: `chromiumoxide` (large generated protocol surface, many transitive deps, its own event loop model) and
  `headless_chrome` (blocking, sync threads, conflicts with the async runtime rule). Crate sources are **unverified**: the
  registry check is step 3 below.
- **D2 Chromium in the image:** a Debian `chromium` package in a separate build stage, not the Dirigent runtime image's default.
  Size, licence and sandbox flags are **unverified** (step 3). Default flags: `--headless=new --no-sandbox` only when user namespaces
  are unavailable; otherwise the sandbox stays on. Browser runs as the agent user, `--user-data-dir` under `DIRIGENT_HOME/browser/<profile>`.
- **D3 Tests without Chromium:** a fake CDP server in `crates/dirigent-browser/src/testkit/` (a scripted WebSocket server that replays
  canned `Target.*`, `Page.*`, `Input.*` responses). Real-Chromium tests are gated behind `DIRIGENT_REQUIRE_CHROMIUM` like git tests.
- **D4 Streaming:** `Page.startScreencast` frames, JPEG, re-encoded as the UI's `GlobalEvent::Browser(BrowserFrame)` over the existing WebSocket;
  ack frames with `Page.screencastFrameAck`. Frame rate capped at 10 fps. Rejected: a second WebSocket (one per tab rule).
- **D5 Agent operates its own tabs:** each agent session owns a set of targets (`Target.createTarget` tagged with the session id).
  The user sees the cursor position (last `Input.dispatch*` coordinates drawn as an overlay in the UI) and can take over.
- **D6 Takeover:** `BrowserControl::Takeover` sets a per-session flag; the driver's `prompt()` loop refuses new browser actions with
  `BrowserError::TakenOver` until released. Input from the UI is forwarded through `Input.dispatchMouseEvent` only while taken over.
- **D7 SSRF policy:** every navigation URL is checked before `Page.navigate` and on every `Fetch.requestPaused` (with `Fetch` domain on).
  Default deny: loopback, link-local, RFC 1918, unique-local IPv6, CGNAT, metadata addresses (169.254.169.254, fd00:ec2::254).
  Allow-list is per profile (`browser.allow_hosts`, exact host or `*.suffix`). DNS is resolved by the server and the resolved address is
  checked (to catch rebinding); Chromium gets `--host-resolver-rules` that map allow-listed names to the checked addresses.
- **D8 Downloads:** `Browser.setDownloadBehavior` with `behavior: deny` by default; allowed downloads land in
  `DIRIGENT_HOME/browser/<profile>/downloads/`, size-capped (50 MiB), never executed, never previewed as HTML.
- **D9 Cookies and credentials isolation:** one Chromium profile directory per browser profile; no sharing across agent sessions
  unless the profile is marked shared. Cookies are never sent to the UI. Form credentials are referenced through the secrets store
  (`secret://name`), never typed into the page by the model.
- **D10 Screencast access:** frames are sent only to the browser session of the paired user (the pairing session cookie, CSRF-checked
  subscription). An agent cannot read frames; no route returns a frame over HTTP other than the WebSocket subscription.
- **D11 Annotations (BRW-02):** the UI overlay sends a rect and a click point in frame coordinates; the server maps them to a DOM node
  with `DOM.getNodeForLocation` and `DOM.describeNode`, captures selector, visible text (max 500 chars) and the note (max 2,000 chars).
  The annotations are attached to the next prompt as a typed `Annotation` list. Rejected: sending DOM from the UI (the UI never parses HTML).
- **D12 Share page and errors (BRW-03):** one action collects `Runtime.consoleAPICalled` (level error) and `Log.entryAdded` entries from the
  last 200 events plus a `Page.captureSnapshot` (MHTML, size-capped at 2 MiB) and attaches them as a context entry.
- **D13 Board (CANVAS-01):** items are positioned in world coordinates; the UI renders only the visible items inside the viewport (culling),
  pan and zoom use CSS transforms on one layer, no per-item re-layout on pan. Item kinds: chat, file, terminal, note. The board state is stored
  in SQLite (`canvas_items`, `canvas_boards`, owned by `dirigent-store`).
- **D14 Capabilities (CAP-01):** the inventory comes from each agent's own CLI (`hermes skills list`, `pi list`, ACP `session/new` metadata),
  run through the driver's process rules. The inventory is a snapshot cached for 60 s and refreshed on demand. Mismatch with the CLI output is a test failure.
- **D15 MCP management (CAP-02):** the local scan reads the agent's MCP config files (paths allow-listed per agent, never outside the user's home).
  Before enabling a server, the UI shows the exact command, argv and working directory, and asks for confirmation. Secrets are stored as references
  (`secret://name`) and resolved only at spawn time; they are never written to the config file or logs.
  Registry search queries a configured registry URL (default: none; user configures it). HTTP MCP servers require https or loopback.
- **D16 Per-session MCP passthrough (CAP-02):** the ACP `session/new` request carries `mcpServers` built from the installed set, selected per session in the UI.
  Acceptance: an installed server is callable in the next session.
- **D17 Skill packs (CAP-03):** a pack is a directory with a manifest (`pack.toml`: name, version, agent, files with SHA-256). Install copies
  files under the agent's own skill directory after a path check; removal deletes exactly the manifest's files and nothing else; "adopt" registers
  existing skills in the pack index without moving them; "backup" writes a tarball under `DIRIGENT_HOME/backups/skills/`.
- **D18 Generative UI (CHAT-07):** agents emit a fenced block `dirigent-ui` containing a JSON spec (`UiSpec { version: 1, root: UiNode }`).
  `UiNode` is a tagged enum: `card`, `table`, `chart` (bar, line, pie), `list`, `text`, `code`, `badge`, `link` (allowed schemes http, https, mailto).
  The UI renders via Leptos components with escaped text (no `inner_html`, no raw HTML node). Parsing is server-side in `dirigent-types`
  (`UiSpec::parse`); an invalid spec (unknown tag, schema error, depth > 8, more than 2,000 nodes) renders as plain text of the block.
  Rejected: markdown-embedded HTML (XSS surface) and a JS-based renderer (needs ADR).

## 3. Crates and layout

| Crate | Status | Size | Licence | In Cargo.toml |
|---|---|---|---|---|
| `dirigent-browser` (planned, ARCHITECTURE.md section 2) | new, S | ~3,000 lines | Apache-2.0 or MIT (own code) | no, added by PB0 |
| `tokio-tungstenite` | external, dependency of the CDP client | pinned at the version chosen in PB0 | MIT | check in PB0 |
| `chromiumoxide` / `headless_chrome` | rejected (D1) | n/a | n/a | no |

Module layout of `dirigent-browser` (files under 300 lines):
`src/{lib,error,cdp/{mod,client,frames,session},launch,tabs,screencast,ssrf,downloads,annotate,share,control}.rs`,
`src/testkit/{mod,fake_cdp}.rs` behind `testkit` feature.

Other crates touched: `dirigent-types` (contracts, PB0), `dirigent-protocol` (routes, PB0), `dirigent-store` (canvas tables, PB0),
`dirigent-server` (route handlers, WebSocket fan-out), `dirigent-drivers` (MCP passthrough, skill-pack install paths, capability inventory),
`dirigent-ui` (components under `crates/dirigent-ui/src/browser/`, `canvas/`, `capabilities/`, `chat/ui_spec/`).

## 4. Public API (`dirigent-browser`)

```rust
pub struct BrowserConfig { pub chromium: PathBuf, pub home: PathBuf, pub max_tabs_per_session: u32, pub frame_fps: u32,
                           pub allow_hosts: Vec<HostRule>, pub download_limit_bytes: u64 }
pub struct BrowserService { /* owns Chromium process, CDP connection, session->targets map */ }
impl BrowserService {
    pub async fn start(cfg: BrowserConfig) -> Result<Self, BrowserError>;
    pub async fn open_tab(&self, session: SessionId, url: &Url) -> Result<TabId, BrowserError>;
    pub async fn navigate(&self, tab: TabId, url: &Url) -> Result<(), BrowserError>;
    pub async fn act(&self, tab: TabId, action: BrowserAction) -> Result<ActionResult, BrowserError>;
    pub fn subscribe_frames(&self, tab: TabId) -> broadcast::Receiver<BrowserFrame>;
    pub async fn takeover(&self, session: SessionId, on: bool) -> Result<(), BrowserError>;
    pub async fn share_page(&self, tab: TabId, max_errors: usize) -> Result<PageShare, BrowserError>;
    pub async fn annotate(&self, tab: TabId, a: AnnotationInput) -> Result<Annotation, BrowserError>;
}
#[derive(Debug, thiserror::Error)]
pub enum BrowserError { ChromiumMissing, Cdp(String), BlockedUrl(String), TakenOver, UnknownTab(TabId), Timeout, Io(std::io::Error) }
```

Full signatures and wire types are fixed in PB0 (`dirigent-types/src/browser.rs`) and in the task files.
