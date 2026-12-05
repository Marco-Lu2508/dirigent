# P2 terminals, layout and logs (ENG-06, ENG-08, PLAT-09)

Scope: ENG-06 terminals, ENG-08 layout, PLAT-09 logs and diagnostics, plus the migration of ENG-01 script runs onto the
terminal service. Task files: [P2-term-tasks-1.md](P2-term-tasks-1.md) (TERM0-TERM8, contracts, backend, server),
[P2-term-tasks-2.md](P2-term-tasks-2.md) (TERM5-TERM8, manager, limits, server, security), [P2-term-tasks-3.md](P2-term-tasks-3.md) (TERM9-TERM18, UI, layout, logs, gates). Rules of the task format: see
[P2-git-tasks-1.md](P2-git-tasks-1.md) and [../../AGENTS.md](../../AGENTS.md).

## 1. Findings (from the real code, main at a067fea)

- `crates/dirigent-server/src/scripts/runner.rs` (211 lines) runs ENG-01 scripts with `tokio::process::Command`-style spawn,
  pipes stdout/stderr, stops whole process groups through `rustix::process::kill_process_group`, and exposes
  `start`, `stop`, `stop_project`, `output(run_id, since)`, `runs`. Routes live in `scripts/routes.rs`. No PTY, so
  colour and full-screen programs do not work in scripts today.
- `crates/dirigent-ui/src/run_view/ansi.rs` (249 lines) renders ANSI for run output by string parsing. It is replaced by
  the screen-diff renderer of this plan; the run view keeps its panel but reads terminal frames.
- `Cargo.toml` already pins `pty-process = "0.5.4"` (async, session leader per child, comment P1-CAT9) and
  `rustix = "1.1.6"` with `process` and `termios`. `tracing-subscriber` 0.3 with `json` and `env-filter` is present.
  `axum` has `ws`. `tokio` has `full`.
- `alacritty_terminal` is **not** in `Cargo.toml`, not in `Cargo.lock`, and not in the local registry
  (`/opt/data/.cargo/registry/src/*/`). Its version and dependency tree must be checked before TERM0 pins it (no network check
  was made in this plan).
- `portable-pty` 0.9.0 is in the local registry only because the Codeg reference uses it. It is not a Dirigent dependency.
- `docs/ARCHITECTURE.md` section 1 already lists `terminals (PTY + VT emulation)` in `dirigent-server`, and section 2
  lists crate `dirigent-term` (PTY management and VT emulation, screen-diff streaming, depends on `dirigent-types`).
  No crate with that name exists yet.
- Sandbox: `crates/dirigent-drivers/src/sandbox/manager.rs` and `manager/exec.rs` expose `SandboxManager::exec`
  (async), `read_file`, `stop_workspace`, `containers`, `config`. Full `exec` signature is checked in the deepen step (section 9).
- Codeg (`/opt/data/projects/reference/codeg/src-tauri/src/terminal/manager.rs`) has `spawn_with_id`, `write`, `resize`,
  `snapshot`, `kill`, `kill_by_owner_window`, `kill_all`, and a shell-flavour module. Used as behavioural reference only.
  It uses `portable-pty` with blocking reads on threads, and it emits events through an emitter; Dirigent does not copy it.
- Not read yet and named in tasks as "extend": `crates/dirigent-ui/src/{sidebar.rs,windowing.rs,shortcut_recorder.rs,state.rs,
  panels/,panel_projects.rs}`, `crates/dirigent-server/src/{security.rs,hub.rs}`, `crates/dirigent-protocol/src/routes.rs`.
  The deepen step (section 9) reads them before the task files are final.

## 2. Decisions

- **D1 PTY backend: `pty-process` 0.5.4 with `rustix`.** Reuses the P1-CAT9 dependency; async on tokio; the child becomes a
  session leader; kill works on the process group. Rejected `portable-pty`: blocking reads need a thread per terminal, and
  `kill` signals one pid (both reasons already written in `Cargo.toml`). Consequence: Unix only (Linux and macOS). Windows is
  out of scope for P2 and is an open question (section 10).
- **D2 VT emulation: `alacritty_terminal`, server side only.** The grid, scrollback, alternate screen, colours, wide
  characters, mouse modes and cursor state come from the crate's `Term<T>` and `vte` parser. Rejected: `vte` alone (parser
  without grid; we would write reflow, scrollback, alternate screen, damage tracking ourselves, roughly 3,000 lines of
  risky code) and a JavaScript terminal emulator (xterm.js: JavaScript/npm needs an ADR, and the emulation would run in the
  browser, so reloads would lose state). Exact crate version and licence (expected Apache-2.0) are fixed in TERM0; the
  dependency sentence in the PR lists its transitive size and build time.
- **D3 Ownership: terminals belong to a chat session, not a browser.** Every terminal has a `SessionId` and optional
  `ProjectId`. The server keeps the PTY and the emulator, so a browser reload reattaches to the same screen. Rejected:
  browser-held state (violates PLAT-06 "server-side state").
- **D4 Streaming: screen-diff frames, sequence-numbered.** After each PTY read the server feeds bytes to `Term`, takes the
  damage (`Term::damage()`, reset after emission), and sends one `TermFrame` with the changed rows (cells in runs of equal
  attributes) and the cursor, with a monotonically increasing `seq`. The client keeps a mirror grid and applies frames in
  order. Gap or reconnect: the client sends `since_seq`; if it is older than the server ring (last 256 frames or 1 MiB), the
  server sends a full `TermSnapshot`. Rejected: replaying raw PTY bytes (client would need an emulator; reload replays
  megabytes; slow `htop` repaint).
- **D5 Attach highlighted output to the next prompt.** The user selects a range in the terminal and presses "Attach to next
  prompt". The server extracts the selected text from the emulator grid (ANSI removed, trailing spaces trimmed, at most
  64 KiB, excerpt marked as terminal output in the message) and stores it as a pending attachment on the session. The next
  user message in that session includes it as a context block. Rejected: attaching raw ANSI bytes (model receives escape
  noise) and attaching the whole scrollback (size, and leaks unrelated output).
- **D6 Terminal is a shell on the server: security first.** Rules in section 6.
- **D7 Scripts run as terminals.** A script run is a terminal tab created with `sh -c <script>` (or the saved shell
  command), in the project's working directory, labelled with the script name. `ScriptRunner` keeps run metadata
  (id, project, status, exit code, started, terminal id) and delegates I/O to the terminal service. The `output(run_id,
  since)` route becomes a view over terminal frames. Rejected: keeping the pipe-based runner next to the PTY (two code paths
  for the same job; colour and full-screen tools would still fail in scripts).
- **D8 Sandbox option.** When the project's sandbox is enabled (P1 `SandboxManager`), a terminal runs
  `docker exec -it <container> <shell>` on the host PTY, using `SandboxManager::exec`'s container name and workspace path.
  The shell inside the container has the container's environment; the host environment is not passed in. Rejected: a host
  shell for sandboxed projects (defeats the sandbox).
- **D9 Layout as a dock tree.** The layout is a binary tree: `Split { axis, ratio, a, b }` or `Pane { panel: PanelId, tabs }`.
  Ratios are clamped to 0.1..0.9. The tree is stored in `Settings.layout` (server-side, PLAT-06). Rejected: CSS-only grid
  in the browser (not persisted, not keyboard-operable by design) and a third-party docking library (JavaScript-free
  Leptos plus no npm: a custom tree is about 400 lines).
- **D10 Command palette is a registry.** Every action is a `CommandId` with a label key, default shortcut and handler; the
  palette, the shortcut table and the keyboard tests read the same registry. Test: every registered command has a keyboard
  path or is marked `palette_only` with a reason. Rejected: separate lists that drift.
- **D11 Logs: ring buffer after redaction.** A `tracing-subscriber` layer formats each event to a structured `LogEntry`,
  runs the redaction crate on message and every field, and stores it in a bounded ring (10,000 entries or 8 MiB, oldest
  dropped). Nothing reaches the ring, the file or the API unredacted. Optional JSON file in the data directory, rotated at
  10 MiB, kept 3 files, mode 0600. Rejected: redacting on read (secret copies already in memory and on disk).
- **D12 Redaction is a separate crate with no dependencies.** `dirigent-redact` holds pure functions: known key names
  (`token`, `secret`, `password`, `api_key`, `authorization`, `cookie`, `*_KEY`, `*_TOKEN`), value patterns (`Bearer <x>`,
  `sk-`, `ghp_`, `github_pat_`, `AKIA[0-9A-Z]{16}`, URL userinfo, PEM blocks, JWT-shaped three-part base64) and exact-value
  redaction of every scrubbed environment value the terminal layer registers. Written as a hand-rolled scanner: no `regex`
  dependency (size and build time). Rejected: regex crate (adds about 10 crates for a fixed set of patterns).
- **D13 Limits.** Terminals: 8 per session, 64 per server. Scrollback 10,000 lines. Input per write 64 KiB. Output read
  buffer 16 KiB per read. Idle terminal with no client for 30 minutes and exited child: reaped. Live child with no client:
  kept until its own exit, up to 24 hours, then closed with notice.

## 3. Crates and modules

| Crate | Change | Licence | Dependencies added | Already in Cargo.toml |
|---|---|---|---|---|
| `dirigent-term` (exists in ARCH, new code) | new | MIT | `pty-process`, `rustix`, `alacritty_terminal` (pinned in TERM0), `tokio`, `thiserror`, `tracing`, `dirigent-types` | `pty-process`, `rustix`, `tokio` yes; `alacritty_terminal` **no** |
| `dirigent-redact` (new, proposed) | new, size S | MIT | none | no crate needed |

Layering: `dirigent-term` depends on `dirigent-types` only (ARCH section 2). `dirigent-redact` depends on nothing, so the
log ring in `dirigent-server` and the UI can use it without breaking layering. The UI never depends on `dirigent-term`.

`dirigent-term` module layout (`crates/dirigent-term/src/`):

- `lib.rs` (re-exports, `#![deny(missing_docs)]`)
- `error.rs` `TermError` (thiserror)
- `env.rs` environment scrubbing: `scrubbed_env(host: &[(String,String)], extra: &[(String,String)]) -> Vec<(String,String)>`
- `cwd.rs` working-directory guard: `resolve_cwd(root: &Path, requested: &Path) -> Result<PathBuf, TermError>`
- `spawn.rs` PTY spawn: `spawn_pty(spec: &SpawnSpec) -> Result<PtyChild, TermError>`; `SpawnSpec { program, args, cwd, env, size }`
- `emulator.rs` wrapper over `alacritty_terminal::Term`: `Emulator::new(size, scrollback)`, `feed(&mut self, bytes: &[u8])`,
  `resize(&mut self, size)`, `take_damage(&mut self) -> Vec<RowDamage>`, `cursor(&self) -> CursorState`,
  `text_range(&self, from: GridPoint, to: GridPoint, max_bytes: usize) -> String`
- `frame.rs` `TermFrame` builder from damage: `build_frame(seq, emulator) -> TermFrame`, `build_snapshot(seq, emulator) -> TermSnapshot`
- `manager.rs` `TerminalManager` (registry, limits, reaping): `create`, `write`, `resize`, `close`, `attach`, `detach`,
  `snapshot`, `frames_since`, `extract_text`
- `session.rs` per-terminal actor task: owns `PtyChild` and `Emulator`, reads PTY, feeds emulator, pushes frames to a
  `broadcast` channel; `write` goes through an `mpsc` channel
- `scrub.rs` registry of secret values for redaction: `register_secret(value)`, used by `env.rs`

Protocol and server (`dirigent-protocol`, `dirigent-server`) are described in section 4.

## 4. Routes and API

Routes follow `crates/dirigent-protocol/src/routes.rs` style: one `pub const TERM_*: &str = "/api/v1/terminals..."` per
route, a doc comment naming body and response, all listed in `ALL`. Prefix `/api/v1/terminals`:

| Const | Method and path | Body or response |
|---|---|---|
| `TERM_LIST` | GET `/api/v1/terminals` | `Vec<TerminalInfo>` for the caller's sessions |
| `TERM_CREATE` | POST `/api/v1/terminals` | `TerminalCreate { session, project?, cwd?, shell?, sandbox: bool }` -> `TerminalInfo` |
| `TERM_GET` | GET `/api/v1/terminals/{id}` | `TerminalInfo` |
| `TERM_CLOSE` | DELETE `/api/v1/terminals/{id}` | 204 |
| `TERM_INPUT` | POST `/api/v1/terminals/{id}/input` | `TermInput { data_b64 }` (max 64 KiB) -> 204 |
| `TERM_RESIZE` | POST `/api/v1/terminals/{id}/resize` | `TermSize { cols, rows }` (1..=500 each) -> 204 |
| `TERM_SNAPSHOT` | GET `/api/v1/terminals/{id}/snapshot` | `TermSnapshot` |
| `TERM_STREAM` | GET `/api/v1/terminals/{id}/stream?since=<seq>` (WebSocket) | server sends `TermFrame` or `TermSnapshot`; client sends `TermAck { seq }` |
| `TERM_EXTRACT` | POST `/api/v1/terminals/{id}/extract` | `TermExtract { from, to }` -> `AttachExcerpt` (also stores pending attachment) |
| `TERM_ATTACH_CLEAR` | DELETE `/api/v1/sessions/{session}/pending-attachments` | 204 |

The WebSocket path is authenticated before upgrade (section 6). Frames are JSON in P2; binary encoding is a later
optimisation and is not in P2 budgets.

Logs routes: `LOG_QUERY` GET `/api/v1/logs?q=&level=&since=&limit=` returns `LogPage { entries, next }`; `LOG_CLEAR`
DELETE `/api/v1/logs` (confirmation in UI, audit line written as a log entry); `LOG_DOWNLOAD` GET `/api/v1/logs/download`
returns the redacted JSON lines.

Layout: `Settings.layout` is patched through the existing `settings_patch` route (no new route).

## 5. New types (dirigent-types, `terminal.rs`, `logs.rs`, `layout.rs`)

- `TerminalId(Uuid)`, `TerminalInfo { id, session, project, title, cwd_rel, cols, rows, state: TerminalState, exit_code: Option<i32>, sandbox: bool, created_at }`
- `TerminalState { Running, Exited, Closed }`
- `TermSize { cols: u16, rows: u16 }`
- `TermFrame { seq: u64, rows: Vec<RowDamage>, cursor: CursorState, alt_screen: bool }`
- `RowDamage { row: u16, runs: Vec<CellRun> }`, `CellRun { col: u16, text: String, fg: Color, bg: Color, flags: u16 }`
- `Color` enum: `Default`, `Indexed(u8)`, `Rgb(u8,u8,u8)`
- `TermSnapshot { seq, cols, rows, rows_content: Vec<RowDamage>, cursor, alt_screen, history_lines: u32 }`
- `AttachExcerpt { terminal: TerminalId, bytes: u32, truncated: bool, text: String }`
- `LogEntry { seq: u64, time: DateTime, level: LogLevel, target: String, message: String, fields: BTreeMap<String,String> }`
- `LogLevel { Error, Warn, Info, Debug, Trace }`
- `LayoutState { root: LayoutNode }`, `LayoutNode { Split { axis: Axis, ratio: f32, a: Box<LayoutNode>, b: Box<LayoutNode> }, Pane { panel: PanelId, tabs: Vec<String> } }`
- `Axis { Horizontal, Vertical }`, `PanelId` (string enum: `Sessions`, `Projects`, `Terminal`, `Files`, `Diff`, `Logs`, `Settings`, ...)
- `Settings.terminal: TerminalSettings { shell: Option<String>, scrollback: u32 (1000..=10000), idle_minutes: u32 (5..=1440) }`
- `Settings.layout: LayoutState` (default: `Pane { panel: Sessions }` split with `Pane { panel: Terminal }`)

Serde: `rename_all = "snake_case"`, every new `Settings` field has `#[serde(default)]`.

## 6. Security rules (terminal = shell on the server)

1. **Auth and CSRF.** All `TERM_*` and `LOG_*` routes sit behind the PLAT-02 middleware (access token or session cookie).
   Mutating routes need the CSRF header. The WebSocket upgrade checks the `Origin` header against the configured bind
   origins and the session cookie; the token is never put in a query string. Unauthenticated calls return 401 and no
   terminal data (test in the security suite, section 8).
2. **Per-session working directory.** `resolve_cwd(root, requested)` canonicalises both paths, requires the result to be
   inside the project root (or the session's root when no project), rejects `..` escapes, and rejects a path whose symlink
   resolution leaves the root. The server never accepts a cwd from the client that is not under a registered project.
3. **Environment scrubbing.** The child starts with an empty environment. Allowlist: `PATH` (fixed default if unset),
   `HOME` (project root for sandboxes, the process user's home otherwise), `LANG`, `LC_ALL`, `TERM=xterm-256color`,
   `COLORTERM=truecolor`, `SHELL`, `USER`, `LOGNAME`, `TMPDIR` (scratch directory). Everything matching the denylist
   (`*TOKEN*`, `*SECRET*`, `*PASSWORD*`, `*KEY*`, `*CREDENTIAL*`, `AWS_*`, `*_API_*`, `OPENAI_*`, `ANTHROPIC_*`, `GITHUB_*`)
   is dropped even when it appears in the allowlist. Each dropped value is registered with `dirigent-redact` for redaction.
4. **Resource limits.** Section 2 D13 numbers. Input size capped per request. Output: a terminal producing more than
   16 MiB per second is throttled (reads paused) so the emulator and the WebSocket cannot be starved. Child process limits
   through `setrlimit` (`RLIMIT_NOFILE` 1024, `RLIMIT_NPROC` 512 per user) applied in the child before exec, the only
   `unsafe`-free route is `rustix::process::setrlimit` inside the pre-exec hook; if `pty-process` does not expose a
   pre-exec hook, the limits are applied by the sandbox container or skipped with a logged warning (open question 3).
5. **No secrets in logs.** The terminal layer never logs input bytes, output bytes, environment values, or excerpt text.
   Log lines carry terminal id, session id, pid, size, exit code and reason only. Tests: section 8, logs fixtures.
6. **Sandbox option.** Section 2 D8. A sandboxed terminal cannot see host paths outside the workspace mount.
7. **Exit and cleanup.** On server shutdown all terminals receive SIGHUP then SIGKILL to their process groups
   (`kill_process_group`, as the script runner does now). On browser disconnect nothing is killed.

## 7. UI structure (crates/dirigent-ui/src)

- `terminal/` (new module directory): `mod.rs` (panel component), `tabs.rs` (tab bar, rename, close, new), `grid.rs`
  (cell-grid renderer: row elements with runs, cursor, selection, 256 colours and truecolour, wide characters),
  `input.rs` (keyboard to escape sequences, IME composition, paste, copy), `mirror.rs` (client grid applying `TermFrame`
  in `seq` order; gap triggers snapshot request), `extract.rs` (selection to `TermExtract` and "Attach to next prompt").
- `run_view/ansi.rs` is deleted in TERM12 when script output moves to the terminal grid; `run_view.rs` keeps the list of
  runs and opens a terminal tab.
- `logs/` (new): `mod.rs` (panel), `filter.rs` (level, text, time range; query string sent to the server), `list.rs`
  (virtual list, 10,000 entries rendered windowed), `download.rs`.
- Layout: `layout/mod.rs` (renders `LayoutNode` tree), `split.rs` (splitter with pointer drag and arrow keys when focused,
  ratio clamped 0.1..0.9, persisted on drag end), `dock.rs` (tab drag between panes, close, new pane).
- Palette: `palette/mod.rs` (overlay, fuzzy filter over the registry, Enter runs), `commands.rs` (`CommandId` enum and
  registry with label key, shortcut, handler, `palette_only` flag).
- Existing files extended: `sidebar.rs` (panel toggles become registry commands), `shortcut_recorder.rs` (reads the registry
  for defaults), `windowing.rs` (layout host), `state.rs` (`GlobalEvent::Terminal(TerminalEvent)` and
  `GlobalEvent::Logs(...)` arms replace the `{}` placeholders), `act_settings.rs` (terminal and layout settings).

No JavaScript or npm package is added. Keyboard focus model: one focused region at a time (palette, panel, terminal grid);
`Ctrl-Shift-` chords for app commands so the terminal can receive `Ctrl-` keys; configurable in shortcut settings.

## 8. Tests and budgets

Budgets added to `docs/ARCHITECTURE.md` section 7 (proposed, TERM16 writes them and `dirigent-bench` measures them):

| Path | Budget |
|---|---|
| Terminal output, PTY read to client frame, p95, LAN | < 16 ms |
| Full repaint of 200x50 cell grid with 256 colours (client apply) | < 16 ms |
| Log search over 10,000 entries, p95 | < 20 ms |
| Terminal create to first snapshot | < 300 ms |

Test suites: `dirigent-term/tests/{pty,emulator,frames,cwd,env,limits}.rs`; `dirigent-redact/tests/redact.rs` (fixture of
50 secret shapes; output must contain none of them); server `tests/terminal_api.rs` (auth, CSRF, origin, 404 for other
users' terminals); `tests/security_terminal.rs` (symlink escape, `..`, env leak, cwd outside project). End-to-end: `vim`,
`htop` and a 256-colour script rendered through the emulator and compared with expected cell attributes (fixture
captures generated by the test, not copied). Tests never use the network or the user's shell rc files (`env -i`, `ENV=`
unset, `bash --norc` in fixtures).

Mutation tests are listed in each task file (`[M]`).

## 9. Deepen step (not done in this file)

Before the task files are final: check `alacritty_terminal` version, licence and dependency tree on crates.io (no
local copy); read `pty-process` 0.5.4 `Command` API for pre-exec hooks; read `SandboxManager::exec` signature;
read the UI `windowing.rs`, `sidebar.rs`, `shortcut_recorder.rs`, `state.rs`; read `dirigent-server/src/{security.rs,hub.rs}`
and `dirigent-protocol/src/routes.rs`. Results go into section 1 and the task files, then commit again.

## 10. Risks and open questions

- Risk: `alacritty_terminal` API churn. Mitigation: pinned exact version, wrapper in `emulator.rs` only.
- Risk: `pty-process` lacks a pre-exec hook for `setrlimit`. Mitigation in section 6 rule 4.
- Risk: screen-diff size on full-screen apps (`htop` repaints everything each second). Mitigation: row-level damage and run
  merging; budget in section 8 measured with `htop`.
- Open 1: Windows support for terminals in P2? Assumed no (rustix and PTY are Unix).
- Open 2: Are terminals per chat session (assumed) or per project with sessions attached?
- Open 3: Is `setrlimit` in the child mandatory for P2, or are sandbox containers the only limit on Linux (decision needed if
  `pty-process` has no hook)?
- Open 4: Default shell for host terminals: `$SHELL` from the server process, or a settings value only (assumed: settings
  value, default `/bin/sh`)?
- Open 5: Attach excerpt limit of 64 KiB: acceptable for model context cost?
