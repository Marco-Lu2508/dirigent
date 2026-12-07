# Dirigent architecture

Status: proposal for review. Decisions that are still open are marked **Open** and become ADRs in `docs/adr/`
before the phase that depends on them starts.

## 1. Overview

```
 Browser (Leptos UI, WebAssembly)
   │  HTTPS: typed JSON commands          WebSocket: one multiplexed event stream
   ▼                                       (snapshot + deltas + resume cursor)
 dirigent-server (axum, tokio)
   ├── auth, sessions, CSRF, rate limits
   ├── agent runtime ──► drivers ──► agent processes (one per session)
   │                       ├─ ACP (stdio NDJSON)            any ACP agent
   │                       ├─ Prime (daemon socket)        pa-types / pa-daemon
   │                       ├─ Hermes (ACP + Hermes APIs)   local or remote
   │                       └─ Pi / oh-my-pi (JSONL RPC)
   │                     └─ optional sandbox container per workspace (container endpoint, never the host socket)
   ├── history: per-agent parsers ──► unified transcripts ──► tantivy index
   ├── git (git CLI), terminals (PTY + VT emulation), headless browser (CDP)
   ├── scheduler: automations, tasks, personal agent, Prime heartbeats
   └── store: SQLite (WAL) + files under DIRIGENT_HOME
```

## 2. Crates

A Cargo workspace with a one-way dependency graph that CI enforces (`cargo deny` plus a layering check).

| Crate | Responsibility | May depend on |
|---|---|---|
| `dirigent-types` | Domain types shared by server, UI and CLI; serde only, no tokio | serde |
| `dirigent-protocol` | Versioned client-server API: commands, responses, event stream, resume cursors | types |
| `dirigent-acp` | ACP client: transport, session lifecycle, permissions, fs/terminal client capabilities | types |
| `dirigent-drivers` | `AgentDriver` trait and drivers: `acp`, `prime`, `hermes`, `pi`; catalog, install, preflight | acp, types, `pa-types` |
| `dirigent-catalog` | Agent catalog: built-in specs, download cache and mirrors, archive unpacking, npm, uv and script installers, resolver, preflight, terminal sign-in runner, update checks; the `testkit` feature holds local fixtures | types, acp |
| `dirigent-history` | Session-store parsers per agent, unified transcript model, tantivy index | types |
| `dirigent-diff` | Pure text algorithms: text diff, unified-patch parser, hunk patch builder, word spans, row layout, three-way merge, merge composer; builds for wasm32 | types, similar |
| `dirigent-git` | Git operations through the git CLI, change watcher, fixture repositories; diff and merge algorithms live in `dirigent-diff` | types, dirigent-diff |
| `dirigent-forge` | Forge clients (GitHub, GitLab, Gitea, Forgejo): base URL validation, tokens, paging, adapters to the forge item types | types |
| `dirigent-term` | PTY management and VT emulation (alacritty_terminal), screen-diff streaming; depends on dirigent-types | types |
| `dirigent-redact` | Secret redaction for logs and terminals; no dependencies | none |
| `dirigent-browser` | Headless Chromium over CDP, screencast, annotations; SSRF policy; testkit with fake CDP server | types |
| `dirigent-desktop` | Computer use: Xvfb supervision, frame capture, JPEG encode, XTEST input (P5 PFM1 to PFM2) | types |
| `dirigent-voice` | Dictation: `Transcriber` trait and providers, audio decode, realtime relay (P5 PFM3, PFM5) | types |
| `dirigent-sched` | Automations, tasks (kanban), personal agent timeline, heartbeats | drivers, store |
| `dirigent-store` | SQLite schema and migrations, settings, secrets at rest | types |
| `dirigent-server` | axum app, auth, routing, WebSocket hub, static assets | all service crates |
| `dirigent-ui` | Leptos app compiled to WebAssembly | types, protocol |
| `dirigent-cli` | Command-line client for scripts and CI | protocol |
| `dirigent-bench` | Benchmarks and the performance gate | everything |

`dirigent-cli` builds the binary `dirigent-cli`, not `dirigent`: the server crate `dirigent-server` owns the `dirigent`
name (D8). Operator commands (token, agents) stay on the server binary; the client has none. See [cli.md](cli.md).

`dirigent-sched` modules: `delegation` (child sessions of a parent agent), `tasks` (kanban state machine, runner, review), `budget` (run limits), `halt` (global kill switch), `source` (task source seam), `error` (`OrchError`, `DelegationError`).

`dirigent-sched` also holds the scheduling modules: `cron`, `zone`, `automation`, `store`, `runner`, `history` (CS0).

Forge clients live in `dirigent-forge`; the server owns the polling tasks, the token secret scope and the routes.

Rules: no source file above 2,500 lines; the UI never imports server crates; drivers never touch the store directly.

## 3. Protocols

### 3.1 Browser and server
- **Commands:** HTTPS POST with typed JSON bodies generated from `dirigent-protocol`. Every command is idempotent or
  carries an idempotency key.
- **Events:** one WebSocket per tab. The server sends a snapshot of the subscribed views, then ordered deltas with a
  sequence number. On reconnect the client sends its last sequence; the server replays from a bounded buffer or sends a
  fresh snapshot. This is the same model Prime's daemon uses for attach and detach.
- **Wire format:** JSON first. **Open:** a binary encoding (CBOR or MessagePack) if benchmarks show JSON on the hot path.

### 3.2 Server and agents
- **ACP v1** over stdio for every ACP agent. Use `docker exec -i`, never `-t`, when wrapping an agent in a container:
  a TTY breaks newline-delimited JSON.
- **Prime Agent:** the daemon protocol over its supervisor socket. Dirigent mirrors the wire types in
  `dirigent-prime::wire`; Prime's `pa-types`, pinned as a git dependency, is a dev-dependency used only by
  conformance tests, so production code never links Prime's crates. Gives what ACP cannot carry: sub-agent tree,
  roster, goals, heartbeats, refinement, attach and detach with snapshots, session resume.
- **Hermes Agent:** `hermes acp` for conversations plus Hermes' own interfaces for skills, memory, cron jobs,
  profiles and the provider catalog; history from its session database; remote instances through its API server.
- **Pi and oh-my-pi:** their JSONL RPC mode, which carries more than their ACP adapters (child-agent history, plugins,
  approval controls).

### 3.3 Driver contract
`AgentDriver` exposes: `capabilities()`, `start_session()`, `resume_session()`, `prompt()`, `steer()`, `cancel()`,
`set_model()`, `answer_permission()`, `events()` (a stream of typed updates), `history()`. Capabilities an agent lacks
are reported, never faked; the UI hides or disables the matching controls.

## 4. Data

- **SQLite in WAL mode** for app state: projects, session index, tasks, automations, settings, usage, audit log.
  Embedded migrations, `prepare_cached` statements, retention purges at startup.
- **Agent transcripts stay in each agent's own store.** Dirigent reads them through `dirigent-history` and keeps only
  an index plus its own transcripts for sessions it drives.
- **Full-text search** in a tantivy index, updated incrementally from file-change notifications.
- **Layout:** everything under `DIRIGENT_HOME` (default `/data` in the container): `dirigent.db`, `index/`, `logs/`,
  `secrets/` (encrypted), `workspaces/`.

## 5. User interface

- **Leptos** with client-side rendering, compiled to WebAssembly and embedded in the server binary. Fine-grained
  signals instead of a virtual DOM. **Open:** server-side rendering with hydration if the first-paint budget needs it.
- **Virtualised lists** everywhere (conversations, history, diffs, logs). Heavy parsing and highlighting run in a
  Web Worker (WebAssembly) or on the server, never on the main thread.
- **Terminal:** VT emulation on the server, a canvas renderer in the UI that applies screen diffs.
- **Code editor:** rope and tree-sitter core in Rust, rendered by the UI. **Open:** how far the first version goes
  (see ENG-05), decided in the P2 plan.
- **JavaScript:** none by default. A browser API that cannot be reached through `wasm-bindgen` and `web-sys` needs an
  ADR naming the API, the size of the glue and the exit plan.
- **Design tokens** in CSS custom properties, so themes, recolouring and custom CSS (PLAT-08) need no rebuild.

## 6. Security

- Access token pairing, then an HttpOnly, SameSite=Strict session cookie; CSRF tokens on state-changing requests;
  strict Content-Security-Policy; origin checks on the WebSocket; rate limits on authentication.
- Secrets (agent API keys, forge tokens) encrypted at rest; never logged, never sent to the browser after entry.
- Agent processes never inherit `DIRIGENT_*` environment variables (the pairing token and Dirigent's settings); the
  agent's own configured environment is applied after the filter, so an operator can still pass one explicitly.
- Agents run as an unprivileged user. Sandbox containers are created through a configured container endpoint with
  resource limits and an explicit mount list. Dirigent never mounts or requires the host's Docker socket.
- Path validation on every file operation (no traversal, no symlink escape); file previews never execute content.
- An audit log records authentication, permission answers, approvals and destructive operations.

## 7. Performance budgets

Measured by `dirigent-bench` on a 4-core, 8 GB machine; CI fails on a regression above 10 %.

| Path | Budget |
|---|---|
| Server cold start to listening | < 50 ms |
| Server idle memory (RSS) | < 60 MB |
| First paint, warm cache, LAN | < 150 ms |
| Initial WebAssembly payload, compressed | < 2 MB |
| Keystroke to render in the composer, p95 | < 8 ms |
| Added latency from agent token to screen, p95 | < 16 ms |
| Open a 10 MiB transcript | < 300 ms, scrolling at 60 fps |
| Search across 100,000 sessions, p95 | < 50 ms |
| Render a 10,000-line diff | < 100 ms |
| Session list with 10,000 entries | 60 fps scrolling |
| Scheduler tick with 1,000 automations, p95 (`sched_tick_1000_automations`) | < 5 ms; measured p95 on the reference machine: not yet measured |
| Next-run computation, 10,000 cron expressions (`cron_next_after`) | regression gate 10 % against the previous recorded value |
| Idle server RSS with the scheduler running and zero automations (`sched_idle_rss`) | < 60 MB |

The regression gate for all three new cases is 10 % (`REGRESSION_TOLERANCE` in `dirigent-bench`).

After feature parity, a performance loop runs like Prime Agent's: profile, form hypotheses, test each change against the
baseline on the same machine, merge only improvements that keep every parity and regression test green.

## 8. Quality bars

- Rust 2024 edition, `clippy::pedantic` with `-D warnings`, `rustfmt` enforced.
- No `unwrap` or `expect` outside tests unless an `// INVARIANT:` comment explains why it cannot fail.
- Libraries return typed errors (`thiserror`); binaries may use `anyhow`.
- `unsafe` is forbidden except in crates that declare and document why they need it.
- Blocking work goes through `spawn_blocking`; no blocking calls on the async runtime.
- Release profile: `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.

## 9. Testing

- **Fake agents:** a scripted ACP agent and scripted Prime, Hermes and Pi endpoints make end-to-end tests
  deterministic and free of model costs.
- **Parser fixtures:** synthetic session files per agent and format version, written by hand from the real formats (never
  copied user data); a parser must never panic on unknown data.
- **Browser end-to-end:** flows driven by a Rust WebDriver/CDP client against a release build.
- **Differential parity:** where Codeg or GooeyPi define behaviour, fixtures record their observable output and Dirigent
  must match it or document the deliberate difference.
- **Regression rule:** every bug fix lands with a test that fails without the fix.

## 10. Open decisions

| Topic | Options | Decide before |
|---|---|---|
| Event wire format | JSON, CBOR, MessagePack | P0 benchmark baseline |
| UI rendering mode | CSR only, SSR with hydration | P0 first-paint measurement |
| Code editor scope | full editor in P2, or viewer plus light editing first | P2 plan |
| ~~Sandbox endpoint~~ | Decided in [ADR 0002](adr/0002-sandbox-endpoint.md): the Docker Engine API through `bollard`, against a rootless Podman or Docker socket or a remote engine over TLS; never the host's Docker socket. In Compose, a sidecar engine shares the data volume at the same path ([user guide](user/agents.md)). Verified by the manual gate G2 (`scripts/sandbox-smoke.sh`) | decided |
