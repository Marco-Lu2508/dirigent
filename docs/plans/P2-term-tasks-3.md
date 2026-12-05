# P2 terminal tasks, part 3: log ring, log routes, terminal UI core (TERM9-TERM11)

Design: [P2-term.md](P2-term.md). Part 1 (TERM0-TERM4): [P2-term-tasks-1.md](P2-term-tasks-1.md). Part 2 (TERM5-TERM8):
[P2-term-tasks-2.md](P2-term-tasks-2.md). The wave table and file ownership are in [tasks-5](P2-term-tasks-5.md). Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md)
"Rules for every task" and the builder brief (`/opt/data/projects/BUILDER-BRIEF.md`).

Verified in the real UI code (main a067fea) before writing:

- `crates/dirigent-ui/src/state.rs`: `apply_global(&mut self, event: &GlobalEvent) -> Action` (line 297) matches on `GlobalEvent`
  arms `ProjectUpserted`, `ProjectRemoved`, `SettingsChanged`, `ScriptRun` (calls `apply_run`), `HistoryChanged`, `Catalog`, `Agent`.
  There is **no** `{}` placeholder arm today; TERM0 adds `Terminal(_) => {}` and `Logs(_) => {}`, TERM11 and TERM14 replace them.
- `crates/dirigent-ui/src/sidebar.rs` (452 lines): `Sidebar(ctx)`, `SessionList`, `session_row`, `run_menu_item`. **No panel-toggle
  function exists**; TERM17 extracts the toggles from the sidebar into the registry. The design's wording "panel toggles become
  registry commands" is correct only after TERM17 creates the toggles, not a conversion.
- `crates/dirigent-ui/src/shortcut_recorder.rs`: `on_key(shortcuts: &ShortcutSettings, action: &str, press: &KeyPress, mac: bool)
  -> Outcome` (line 90) keys actions by string. TERM17 keeps this signature and feeds the names from the registry.
- `crates/dirigent-ui/src/windowing.rs` (127 lines): `compute(heights, scroll_top, viewport, overscan) -> Window`, `block_is_complete`.
  It is a virtual list helper: TERM14 reuses it for the log list, TERM16 does not change it.
- `crates/dirigent-ui/src/run_view.rs` (273 lines): `run_header(run, now_ms)`, `RunView(ctx, run_id)`. `run_view/ansi.rs` exists
  (249 lines per the design section 1); TERM12 deletes it.
- `crates/dirigent-ui/src/act_settings.rs` (43 lines): `update(ctx, errors, key, patch)`, `error_for(errors, path)`. TERM16 uses it
  for layout errors; TERM12 for terminal settings.
- `crates/dirigent-server/src/scripts/runner.rs`: `ScriptRunner::{new, start, stop, stop_project, output, runs}` (TERM13 migrates).
- `crates/dirigent-server/src/security.rs`, `hub.rs`, `guard.rs`, `ws.rs`: verified in part 2 (TERM7).
- `pty-process` 0.5.4 has no safe pre-exec hook (part 2, TERM6). No task here uses `unsafe`.

Design corrections that these tasks depend on (applied in TERM18 to P2-term.md): the sandbox container name comes from
`SandboxManager::ensure`, not `exec` (TERM8); the rlimit decision (TERM6).

## TERM9 Log ring, tracing layer and redaction on entry (Haiku; M; wave 2; needs TERM0, TERM1)

Creates: `crates/dirigent-server/src/logs/mod.rs` (module root, `LogRing`), `logs/layer.rs` (`tracing_subscriber::Layer` impl),
`logs/format.rs` (event to `LogEntry`), `crates/dirigent-server/tests/logs_ring.rs`.
Modifies: `crates/dirigent-server/src/main.rs` (install the layer in the subscriber stack; grep `tracing_subscriber` for the place),
`crates/dirigent-server/Cargo.toml` (adds `dirigent-redact` by path; no new external crate).

Behaviour:
- `LogRing::new(max_entries: usize, max_bytes: usize)` with defaults 10,000 entries and 8 MiB (D11). Oldest dropped first. Sequence
  numbers `seq: u64` increase by 1 per accepted entry; `since(seq, limit) -> Vec<LogEntry>` for the query route.
- `format.rs`: `event_to_entry(event: &tracing::Event, seq: u64, now: DateTime) -> LogEntry`. Visits every field into
  `fields: BTreeMap<String,String>`. Each field goes through `dirigent_redact::redact_field(key, value)`; the message goes through
  `redact_text(message, &secrets)` where `secrets` is the process `SecretSet` of TERM2's `ScrubRegistry`.
- The layer never stores the unredacted value, not even temporarily: redaction happens before the push.
- Publishes `LogEvent::Appended(LogEntry)` on the global hub only for `level >= Warn` (keeps the hub quiet; the UI polls the rest).

Acceptance tests:

1. Setup: ring of 3 entries. Action: push 4 entries. Expect: `since(0, 10)` returns 3 entries, `seq` 2, 3, 4.
2. Setup: `tracing::info!(token = "ghp_0123456789abcdefghijklmnopqrstuvwxyz0123", "started")`. Expect: the stored entry has
   `fields["token"] == "[redacted]"` and the message contains no `ghp_`.
3. Setup: `tracing::warn!("url https://user:pw@example.com/x")`. Expect: stored message is `url https://***@example.com/x`.
4. Setup: 9,000 entries of 1 KiB each (8 MiB + overflow). Expect: total bytes of stored entries <= 8 MiB and the oldest dropped.
5. Setup: a `warn` event. Expect: a `LogEvent::Appended` is published; an `info` event publishes nothing.
6. Setup: an event with a field `password` set to `hunter22`. Expect: stored value `[redacted]`; the test also searches the whole
   `LogEntry` JSON for `hunter22` and expects no match.
7. `[M]` in `format.rs` skip `redact_field` for fields: test 2 and test 6 fail. Restore.

Done when: tests 1-7 pass; clippy and fmt for `dirigent-server` (`-D warnings`).

## TERM10 Log query, clear and download routes, file sink (Haiku; M; wave 5; needs TERM9)

Creates: `crates/dirigent-server/src/logs/routes.rs` (handlers for `LOG_QUERY`, `LOG_CLEAR`, `LOG_DOWNLOAD`),
`logs/file.rs` (optional JSON-lines file sink with rotation), `crates/dirigent-server/tests/logs_api.rs`.
Modifies: `crates/dirigent-server/src/app.rs` (merge the logs router into the protected router, beside the terminal router of TERM7),
`logs/mod.rs` (expose the sink).

Behaviour:
- `LOG_QUERY` `GET /api/v1/logs?q=&level=&since=&limit=` returns `LogPage { entries, next }`. `limit` 1..=500 (default 200). `q`
  matches the redacted message and field values (case-insensitive substring; a query is capped at 256 bytes). `level` filters to
  that level and more severe. `since` is a sequence number (not a time) in P2 for stable paging; `next` is the seq of the next page.
- `LOG_CLEAR` `DELETE /api/v1/logs`: clears the ring and the file sink, then writes one `info` entry `"logs cleared by <session>"`
  (the audit line, the session id only). Requires CSRF; behind the guard.
- `LOG_DOWNLOAD` `GET /api/v1/logs/download`: `application/x-ndjson` of the redacted entries in the ring. Redacted again on the
  way out (a second pass; it is a cheap check and guards future writers).
- File sink, D11: JSON lines in the data directory `logs/dirigent.log`, mode 0600 (set on create with
  `std::os::unix::fs::OpenOptionsExt::mode(0o600)`; `unsafe` is not needed), rotated at 10 MiB, 3 files kept (`.1`, `.2`, `.3`).
  Only the redacted entry is written. Write errors are logged once with the io kind and no path content.

Acceptance tests:

1. Setup: 5 entries, one `error`. Action: `GET LOG_QUERY?level=error`. Expect: one entry, `next` absent.
2. Setup: entries with message `alpha` and `beta`. Action: `GET LOG_QUERY?q=ALP`. Expect: only `alpha`.
3. Setup: 600 entries. Action: `GET LOG_QUERY?limit=501`. Expect: 400 (limit out of range); `limit=500` returns 500 and `next` set.
4. Setup: request without a cookie to each `LOG_*` route. Expect: 401 and no log content.
5. Setup: `DELETE LOG_CLEAR` with the CSRF header. Expect: 204; a following query returns exactly one entry, the audit line,
   containing the session id and not the cookie value.
6. Setup: file sink with a 10 MiB limit and 4 rotations. Expect: files `dirigent.log`, `.1`, `.2`, `.3` only, each mode `0600`
   (checked with `metadata().permissions().mode() & 0o777`).
7. `[M]` in `routes.rs` remove the `level` filter: test 1 fails. Restore.

Done when: tests 1-7 pass; clippy and fmt; `dirigent-protocol` route tests (TERM0 added the constants) still pass.

## TERM11 Terminal UI core: mirror, grid and panel (Sonnet; L; wave 6; needs TERM7, TERM8)

Reason for Sonnet: the client mirror must apply frames in `seq` order and resync on gap; that is a protocol core.

Creates: `crates/dirigent-ui/src/terminal/mod.rs` (panel component), `terminal/mirror.rs` (client grid applying `TermFrame`),
`terminal/grid.rs` (cell-grid renderer), `terminal/tabs.rs` (tab bar: new, rename, close), `crates/dirigent-ui/src/terminal/tests.rs`
(unit tests for the pure parts, `#[cfg(test)]`).
Modifies: `crates/dirigent-ui/src/state.rs` (replace the `GlobalEvent::Terminal(_) => {}` placeholder of TERM0 with a call to
`self.terminals.apply_event(event)`; adds the field `terminals: TerminalsState`), `crates/dirigent-ui/src/lib.rs` or the module
declaration file (grep `mod sidebar;`), `crates/dirigent-ui/src/sidebar.rs` is **not** touched (TERM17 owns it).

Behaviour:
- `mirror.rs`: `Mirror { cols, rows, cells: Vec<Vec<Cell>>, seq: u64, cursor, alt_screen }`. `apply_frame(&mut self, frame: TermFrame)
  -> ApplyOutcome`: `Applied` when `frame.seq == self.seq + 1`; `Gap { expected }` otherwise (no change). `Gap` sends a
  `TERM_SNAPSHOT` request (via the existing server-call helper; grep `fetch_json` or the `api` module of `dirigent-ui` for the name).
  `apply_snapshot(&mut self, snap: TermSnapshot)` replaces the grid and sets `seq`.
- `grid.rs`: renders `Mirror` as rows of runs: 256-colour and truecolour mapped to CSS colours through a palette table in the file;
  wide characters take two columns; cursor drawn as a block; selection state as a `Range` over grid points. No JavaScript: the
  rendering is Leptos views.
- `mod.rs`: panel listens to `TerminalsState`; the active terminal id is in the panel state, not in the browser storage.
- Keyboard input and copy/paste are TERM12. This task renders and receives frames only.
- Perf budget (design section 8): full repaint of a 200x50 grid with 256 colours under 16 ms, measured by a unit test that times
  `Mirror::apply_snapshot` plus the run list build (not the DOM paint); the DOM budget is measured in TERM18.

Acceptance tests:

1. Unit: frames `seq` 1, 2, 3 applied in order: `ApplyOutcome::Applied` three times; the grid shows the text of frame 3.
2. Unit: frame `seq` 5 after 2: `Gap { expected: 3 }`; the grid is unchanged.
3. Unit: `apply_snapshot` with `seq` 40 then frame 41: `Applied`.
4. Unit: a row with a wide character `漢` at column 0 occupies columns 0-1; the next run starts at column 2.
5. Unit: `Indexed(196)` maps to the expected CSS hex from the palette table (value fixed in the test).
6. UI build: `cargo check -p dirigent-ui --target wasm32-unknown-unknown` succeeds; `state.rs` compiles with no placeholder arm left
   for `Terminal`.
7. `[M]` in `mirror.rs` accept any `seq` (drop the gap check): test 2 fails. Restore.

Done when: tests 1-7 pass; `just ui-build`; clippy `-D warnings` for `dirigent-ui` on wasm; fmt.
