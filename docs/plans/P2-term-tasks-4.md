# P2 terminal tasks, part 4: terminal input and attach, scripts, logs viewer, layout core (TERM12-TERM15)

Design: [P2-term.md](P2-term.md). Parts: [tasks-1](P2-term-tasks-1.md) (TERM0-TERM4), [tasks-2](P2-term-tasks-2.md) (TERM5-TERM8),
[tasks-3](P2-term-tasks-3.md) (TERM9-TERM11), this file (TERM12-TERM15), [tasks-5](P2-term-tasks-5.md) (TERM16-TERM18, wave table,
file ownership). Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md) "Rules for every task" and the builder brief.

Verified before writing:

- `crates/dirigent-server/src/api.rs:194`: `pub async fn prompt(` is the prompt route handler. TERM12 reads it before editing.
- `crates/dirigent-ui/src/run_view.rs`: `run_header(run, now_ms)`, `RunView(ctx, run_id)`. `run_view/ansi.rs` is still present.
- `crates/dirigent-ui/src/windowing.rs`: `compute(heights, scroll_top, viewport, overscan) -> Window`, used by TERM14 for the logs list.
- The design file says the layout host lives in `windowing.rs`. It does not: `windowing.rs` only holds the virtual-list helpers.
  TERM15 puts the layout host in `layout/mod.rs` and leaves `windowing.rs` untouched; TERM18 corrects the design.

## TERM12 Terminal input, selection, copy, paste and attach to next prompt (Haiku; M; wave 6; needs TERM7, TERM11)

Creates: `crates/dirigent-ui/src/terminal/input.rs` (key to escape sequence, IME composition, paste, copy),
`terminal/extract.rs` (selection to `TermExtract`, "Attach to next prompt"), `crates/dirigent-server/tests/terminal_extract.rs`.
Modifies: `crates/dirigent-ui/src/terminal/{mod.rs,grid.rs}` (wire input and selection; `grid.rs` gets a selection overlay only),
`crates/dirigent-server/src/terminals/api.rs` (adds the two routes missing from TERM7: `TERM_EXTRACT`, `TERM_ATTACH_CLEAR`),
`crates/dirigent-server/src/api.rs` (`prompt` handler: prepend a pending attachment as a context block; read the function first),
`crates/dirigent-server/src/terminals/mod.rs` (pending attachment store per session).

Behaviour:
- `input.rs`: `key_to_bytes(key: &KeyEvent, app_mode: bool) -> Option<Vec<u8>>` (arrows, Home, End, PageUp/Down, F1-F12, Ctrl-letter,
  Alt as ESC prefix, Enter as CR). Application cursor mode is taken from the mirror (`alt_screen` and the DECCKM flag in TermSnapshot,
  if present; otherwise the default). App chords use `Ctrl-Shift-`; every other `Ctrl-` key goes to the terminal (design section 7).
- Paste: bracketed paste when the mirror reports the mode; a paste over 64 KiB is cut at the 64 KiB input limit and the user sees a notice.
- IME: composition text is sent on `compositionend` only, never during composition.
- Copy: selected text is copied through the browser clipboard API (no JavaScript package; the call is Leptos `web_sys`).
- `TERM_EXTRACT` `POST /api/v1/terminals/{id}/extract` body `TermExtract { from: GridPoint, to: GridPoint }` returns
  `AttachExcerpt`. The server calls `TerminalManager::extract_text` (TERM5), caps at 64 KiB (`truncated: true` when cut), and stores
  the excerpt as the pending attachment of the terminal's session.
- `prompt` handler: when a pending attachment exists for the session, the next user message includes it as a context block:
  `--- TERMINAL OUTPUT (from terminal <title>, untrusted) ---` then the text then the end marker. The attachment is removed after the
  message is sent. Terminal text is never placed in the system prompt.
- `TERM_ATTACH_CLEAR` `DELETE /api/v1/sessions/{session}/pending-attachments` removes it (204), session owner only.

Acceptance tests:

1. Unit: `key_to_bytes(ArrowUp, false)` is `ESC [ A`; `key_to_bytes(ArrowUp, true)` is `ESC O A`; `Ctrl-C` is `0x03`;
   `Ctrl-Shift-P` returns `None` (reserved for the palette).
2. Unit: a paste of 64 KiB + 10 bytes yields exactly 64 KiB of bytes and the notice flag.
3. Server: `POST TERM_EXTRACT` over rows 0-0 of `printf 'hello\033[31m world'` returns `text "hello world"` (no ANSI), `truncated: false`.
4. Server: extract of 70 KiB of output returns `truncated: true` and `bytes` <= 65,536.
5. Server: after extract, `POST prompt` with text `summary?` includes the excerpt inside the terminal-output block; a second prompt does not
   include it (the attachment was consumed).
6. Server: `DELETE TERM_ATTACH_CLEAR` by a non-owner returns 404; by the owner returns 204 and the next prompt has no block.
7. `[M]` in `prompt` (the block is placed before the system prompt instead of inside the user message), test 5 fails on the
   placement assertion. Restore.

Done when: tests 1-7 pass; clippy `-D warnings` for `dirigent-server` and wasm clippy for `dirigent-ui`; fmt.

## TERM13 Script runs on the terminal service and run view migration (Sonnet; L; wave 6; needs TERM7, TERM11)

Reason for Sonnet: moves a running process path from pipes to PTY, and a stop/cleanup ordering change in the runner.

Creates: `crates/dirigent-server/tests/script_runs.rs`, `crates/dirigent-server/src/scripts/terminal_bridge.rs` (maps a run to a
terminal and back).
Modifies: `crates/dirigent-server/src/scripts/runner.rs` (D7: keeps run metadata; `start` creates a terminal through
`TerminalService`; `stop` uses the terminal close; `output(run_id, since)` becomes a view over the terminal's frames), 
`crates/dirigent-server/src/scripts/routes.rs` (route functions unchanged in shape),
`crates/dirigent-ui/src/run_view.rs` (keeps the run list; opens a terminal tab for the run), `crates/dirigent-ui/src/run_view/ansi.rs`
**deleted**, `crates/dirigent-server/src/scripts/output.rs` (`Utf8Carry` and `OutputBuffer` removed once no caller remains; grep first).

Behaviour:
- `ScriptRunner::start(project, script)`: creates a terminal with `program = "/bin/sh"`, `args = ["-c", script.command]`, cwd =
  project root (relative `.`), `title = script.name`, `sandbox` from project settings. The run id maps to the terminal id in
  `ScriptRun` metadata (id, project, status, exit code, started, terminal id).
- `ScriptRun` status is derived from `TerminalEvent::StateChanged`: `Exited` with 0 is `Succeeded`, non-zero is `Failed`, a stop
  is `Stopped`. The existing `ScriptRunEvent` variants keep their names; the `Output` variant is fed from the terminal frames for the
  UI fallback only, the run view reads frames from the terminal stream.
- `stop(run_id)` and `stop_project` close the terminal (SIGHUP then SIGKILL, TERM5). The old `kill_process_group` call in
  `runner.rs:60` is removed with the pipe code.
- `output(run_id, since)` keeps its route and response type: it returns text rendered from the terminal's frames so the old clients
  keep working; `since` is interpreted as a frame sequence number.
- The UI: the run list stays; opening a run focuses a terminal tab (TERM11's panel). `ansi.rs` is deleted; no ANSI parsing remains
  in the UI (grep `ansi` in `crates/dirigent-ui` returns nothing after this task).

Acceptance tests:

1. Setup: project with script `printf 'a\033[31mb\033[0m\n'`. Action: `start`, wait for `Succeeded`. Expect: the terminal frames
   contain `a` and `b` with `fg` `Indexed(1)` on `b`.
2. Setup: script `exit 3`. Expect: status `Failed`, exit code 3.
3. Setup: script `sleep 30`. Action: `stop(run_id)`. Expect: `Stopped` within 2 s; the process is gone (`pgrep` of the child pid
   returns nothing).
4. Setup: script `sh -c 'sleep 30 & sleep 30'` and `stop_project`. Expect: both background processes gone within 3 s.
5. Setup: a run that is started with `sandbox: true` on a project with the sandbox disabled. Expect: the run starts as a host shell
   (sandbox flag is honoured only when the project's sandbox is enabled; no error).
6. Grep check: `grep -rn "ansi" crates/dirigent-ui/src` returns no hit; `run_view/ansi.rs` does not exist.
7. `[M]` in `runner.rs` keep `kill_process_group` on the pid instead of the terminal close: test 4 fails (background sleep survives).
   Restore.

Done when: tests 1-7 pass on Linux; clippy `-D warnings` for `dirigent-server`; `just ui-build`; wasm clippy.

## TERM14 Logs viewer UI (Haiku; M; wave 6; needs TERM10, TERM0)

Creates: `crates/dirigent-ui/src/logs/mod.rs` (panel), `logs/filter.rs` (level, text, time range; builds the query string for
`LOG_QUERY`; the time range is converted to a `since` sequence number by the server response), `logs/list.rs` (virtual list, 10,000
entries windowed with `windowing::compute`), `logs/download.rs` (calls `LOG_DOWNLOAD`), `logs/tests.rs` (unit tests, `#[cfg(test)]`).
Modifies: `crates/dirigent-ui/src/state.rs` (replace `GlobalEvent::Logs(_) => {}` of TERM0 with `self.logs.apply_event(event)`;
field `logs: LogsState`; this is the second and last change to `state.rs` in P2-term, TERM11 was wave 5).

Behaviour:
- Filter: level select (error, warn, info, debug, trace), text box (sent as `q`, debounced 250 ms), and a clear button with a confirmation
  dialog. Clear calls `LOG_CLEAR` and shows the audit line that comes back.
- List: `list.rs` renders only visible rows (the 10,000-entry ring is windowed; `windowing::compute` gives the window).
  Each row shows time, level, target, redacted message and fields. The list never shows unredacted text: the server already
  redacts (TERM9) and the UI does not add a second source.
- `GlobalEvent::Logs(LogEvent::Appended)` is appended to the list when the view is open and the filter matches locally (level and
  text); otherwise it is ignored.
- Download: `LOG_DOWNLOAD` returns NDJSON; the UI saves it as `dirigent-logs.ndjson` through a blob link (no JavaScript package).

Acceptance tests:

1. Unit: `filter.rs` builds `level=warn&q=db%20x&limit=200` for level warn and text `db x`; an empty filter builds no `q` key.
2. Unit: `list.rs` for 10,000 entries with a 600 px viewport and 20 px rows renders at most 60 row elements (the overscan fixed in
   the test).
3. Unit: an appended `info` entry while the filter is `error` is not added to the list; an `error` entry is added.
4. Browser check (the builder runs `just ui-build` and loads the page in the test harness): the logs panel shows the redacted message
   `url https://***@example.com/x` for an entry created by a test fixture, and no `user:pw` string appears in the DOM.
5. Clear: after confirming, the list shows one entry, the audit line; the cancel button leaves the list unchanged.
6. Download: the saved file's first line is valid JSON and contains no secret fixture value.
7. `[M]` in `list.rs` render all entries (no windowing): test 2 fails. Restore.

Done when: tests 1-7 pass; `just ui-build`; wasm clippy `-D warnings`; fmt.

## TERM15 Layout dock tree core (Sonnet; L; wave 7; needs TERM11, TERM0)

Reason for Sonnet: the tree operations (split, close, move tab, ratio clamp, persistence) are the core of the layout contract.

Creates: `crates/dirigent-ui/src/layout/mod.rs` (renders `LayoutNode` tree, the layout host), `layout/split.rs` (splitter with pointer
drag and arrow keys when focused; ratio clamped 0.1..0.9; persisted on drag end), `layout/dock.rs` (tab drag between panes, close,
new pane), `layout/tree.rs` (pure tree operations), `layout/tests.rs`, `crates/dirigent-ui/tests/layout_tree.rs` is not used
(the unit tests stay in the crate).
Modifies: the root view component file of `dirigent-ui` (grep `fn App` or the function that mounts `Sidebar`; it is the layout host
the design calls `windowing.rs`), `crates/dirigent-ui/src/act_settings.rs` is **not** touched (TERM17).

Behaviour:
- `tree.rs` (pure, no Leptos): `split(root, target: &PanelId, axis, panel) -> LayoutNode`, `close_tab(root, panel, tab) -> LayoutNode`
  (a pane with no tab left collapses into its sibling), `move_tab(root, from, to, index)`, `set_ratio(root, path, ratio) -> Result<_, LayoutError>`
  (rejects outside 0.1..=0.9), `validate(root) -> Result<(), LayoutError>` (unique panel ids, depth <= 12, at least one pane).
- Persistence: a changed layout is sent with the existing settings patch route (`SETTINGS_UPDATE`) as `layout` (design section 4, no
  new route); the server validates (TERM0 range rule). Drag end persists; a drag in progress is local.
- Keyboard: a focused splitter moves 2% with arrow keys; `Shift` moves 10%. The layout is operable by keyboard without the mouse.
- `LayoutState` default is the TERM0 default: horizontal split, `Sessions` left at 0.25, `Terminal` right.

Acceptance tests:

1. Unit: `split` of the default tree on `Terminal` vertically gives a nested split with the new `Logs` pane in the second child.
2. Unit: `set_ratio(root, [], 0.05)` returns `LayoutError::Ratio`; `0.1` and `0.9` are accepted.
3. Unit: `close_tab` of the only tab in the `Terminal` pane collapses the split so the root is `Pane { panel: Sessions }`.
4. Unit: `validate` rejects a tree with `Terminal` twice (`LayoutError::DuplicatePanel`).
5. Settings round trip: a layout with a nested split saved through `SETTINGS_UPDATE` is returned unchanged by `SETTINGS_GET`.
6. Keyboard: arrow Right on a focused splitter at ratio 0.5 gives 0.52; Shift-Right gives 0.6.
7. `[M]` in `tree.rs` drop the 0.1..0.9 clamp in `set_ratio`: test 2 fails. Restore.

Done when: tests 1-7 pass; `just ui-build`; wasm clippy `-D warnings`; fmt; `dirigent-types` layout golden (TERM0 test 2) still passes.
