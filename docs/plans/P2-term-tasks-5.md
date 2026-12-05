# P2 terminal tasks, part 5: commands and palette, settings, benchmarks, end-to-end, docs, wave table (TERM16-TERM18)

Design: [P2-term.md](P2-term.md). Parts: [tasks-1](P2-term-tasks-1.md) (TERM0-TERM4), [tasks-2](P2-term-tasks-2.md) (TERM5-TERM8),
[tasks-3](P2-term-tasks-3.md) (TERM9-TERM11), [tasks-4](P2-term-tasks-4.md) (TERM12-TERM15), this file (TERM16-TERM18, wave table,
file ownership). Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md) "Rules for every task" and the builder brief.

Verified: `crates/dirigent-ui/src/app.rs:56` is `pub fn App()` (the root view, not `windowing.rs`; TERM15 names it).
`crates/dirigent-ui/src/sidebar.rs:51` is `Sidebar(ctx)`; it has no panel-toggle function, so TERM16 creates the toggle commands.

## TERM16 Command registry, palette and keyboard navigation (Sonnet; L; wave 9; needs TERM15, TERM14)

Reason for Sonnet: focus model (one focused region at a time) and the registry contract that the palette, shortcuts and tests share.

Creates: `crates/dirigent-ui/src/palette/mod.rs` (overlay, fuzzy filter, Enter runs), `palette/commands.rs` (`CommandId` enum and
registry: label key, default shortcut, handler, `palette_only` flag with reason), `palette/focus.rs` (focus regions: palette, panel,
terminal grid, splitter; one at a time), `palette/tests.rs`.
Modifies: `crates/dirigent-ui/src/sidebar.rs` (panel toggles move to the registry: the sidebar renders from `commands`, the toggle
buttons call `CommandId::TogglePanel(PanelId)`), `crates/dirigent-ui/src/shortcut_recorder.rs` (defaults come from the registry;
`on_key` signature unchanged), `crates/dirigent-ui/src/app.rs` (mounts the palette overlay; key listener at the root),
`crates/dirigent-ui/src/act_settings.rs` (shortcut settings only; terminal and layout settings were TERM12/TERM15).

Behaviour:
- Registry: `pub enum CommandId { OpenPalette, TogglePanel(PanelId), NewTerminal, CloseTerminal, NextTerminal, PrevTerminal,
  FocusSplitter, SplitVertical, SplitHorizontal, ClosePane, ShowLogs, ClearLogs, ... }` (the full list is written in this task and
  must be complete for all actions in TERM11, TERM14 and TERM15). Every entry: `label_key`, `default_shortcut: Option<&'static str>`,
  `palette_only: Option<&'static str>` (reason string, required when there is no shortcut).
- Palette: `Ctrl-Shift-P` opens it (D10); a fuzzy filter over the registry labels; Enter runs the command; Esc closes and returns focus
  to the region that had it.
- Focus: one region is focused at a time; the palette traps focus while open; Tab cycles inside the panel only when the panel is focused.
  App chords use `Ctrl-Shift-`; every other `Ctrl-` goes to the terminal grid when it is focused.
- Shortcut settings: the recorder reads defaults from the registry; a user override is stored in `Settings.shortcuts` (existing field).

Acceptance tests:

1. Unit (`palette/tests.rs`): every `CommandId` in the registry has either a `default_shortcut` or a non-empty `palette_only` reason;
   the test fails if either is missing.
2. Unit: fuzzy filter `"tlg"` ranks `Toggle Logs` above `Toggle Terminal`; empty query returns all commands in registry order.
3. Unit: `Ctrl-Shift-P` maps to `OpenPalette`; `Ctrl-P` (no shift) maps to no app command (it reaches the terminal).
4. Unit: no two commands share a default shortcut (duplicate check over the registry).
5. Focus: with the palette open, Tab keeps the focus inside the palette; Esc restores the previous region (checked by the focus model
   value, not the DOM).
6. Keyboard reachability: every panel in `PanelId` can be toggled from the palette (test iterates `PanelId` and runs each command).
7. `[M]` in `commands.rs` give `ShowLogs` no default shortcut and no `palette_only` reason: test 1 fails. Restore.

Done when: tests 1-7 pass; `just ui-build`; wasm clippy `-D warnings`; fmt.

## TERM17 Settings for terminal and layout, sidebar integration and migration of the run view (Haiku; M; wave 10; needs TERM16, TERM13)

Creates: `crates/dirigent-ui/src/settings/terminal.rs` (shell, scrollback 1000..=10000, idle minutes 5..=1440 fields with the TERM0
ranges shown as form errors through `act_settings::error_for`), `crates/dirigent-ui/src/settings/layout_reset.rs` (reset layout to
default, one command), `crates/dirigent-ui/tests/` is not used (unit tests in the file).
Modifies: `crates/dirigent-ui/src/act_settings.rs` (adds the terminal settings key and error mapping; `update` signature unchanged),
the settings page component (grep `SettingsPage` or `settings/` in `crates/dirigent-ui/src` for the page that lists sections; add the
Terminal section), `crates/dirigent-ui/src/run_view.rs` (the run list opens the run in a terminal tab; TERM13 left the run list in
place).

Behaviour:
- Shell setting: `Settings.terminal.shell`, default empty (the design open question 4 is answered by this task: the settings value,
  default `/bin/sh`; `$SHELL` of the server is not used). Validation by the server (TERM8 `host_shell`).
- Layout reset: `CommandId::ResetLayout` (added to the registry by this task) sends the default `LayoutState` through the settings patch.
- Sidebar: the session list and the terminal panel toggle use the same registry as TERM16; no duplicate toggle code remains
  (grep `TogglePanel` in `sidebar.rs`: one definition).

Acceptance tests:

1. Unit: scrollback `999` shows the error text from `error_for`; `1000` and `10000` show no error.
2. Unit: idle minutes `4` error; `5` no error.
3. Server (`tests/terminal_api.rs` of TERM7 extended): `POST settings` with `terminal.shell = "/bin/sh; rm"` returns 400.
4. Action `ResetLayout` through the palette: the settings patch body contains the default `LayoutState` (checked in the wasm test or a
   unit that inspects the built patch value).
5. Grep: `grep -rn "fn TogglePanel\|fn toggle_panel" crates/dirigent-ui/src` returns exactly one definition.
6. Run view: opening a run creates or focuses a terminal tab with the run title (browser check in the TERM18 end-to-end harness).
7. `[M]` in `settings/terminal.rs` accept scrollback `999`: test 1 fails. Restore.

Done when: tests 1-7 pass; `just ui-build`; wasm clippy; fmt.

## TERM18 Benchmarks, end-to-end, budgets, docs and gates (Sonnet; L; wave 11; needs all of TERM0-TERM17)

Reason for Sonnet: the end-to-end tests run real `vim`, `htop` and 256-colour fixtures through the emulator; they are judgement-heavy
and the budgets must be measured, not assumed.

Creates: `crates/dirigent-bench/benches/terminal.rs` (or the existing bench layout; grep `dirigent-bench` in
`/opt/data/projects/dirigent-wt/plan-p2-term/crates` for the harness used by ARCHITECTURE section 7), `crates/dirigent-term/tests/e2e.rs`
(vim, htop, 256-colour fixtures, generated at test time; skip with a printed reason only when `vim` or `htop` is absent and
`DIRIGENT_REQUIRE_PTY` is unset), `crates/dirigent-server/tests/logs_search_bench.rs`, `docs/terminal.md` (user guide: shortcuts from
the registry, security notes, limits from section 6 and D13).
Modifies: `docs/ARCHITECTURE.md` section 7 (the four budgets of design section 8, marked proposed until measured), `docs/FEATURES.md`
(ENG-06, ENG-08, PLAT-09 rows updated with status and the test names), `docs/plans/P2-term.md` (section 1 corrections: the sandbox
container name from `SandboxManager::ensure`, not `exec`; `windowing.rs` is not the layout host, `app.rs` is; section 9 deepen results:
`alacritty_terminal` pin from TERM0b, `pty-process` pre-exec unsafe finding from TERM6; open questions 1-5 answered in section 10 with
the decisions taken in tasks: Unix only, per-chat-session terminals, rlimit not applied in the child (unsafe pre-exec), settings shell
default `/bin/sh`, excerpt cap 64 KiB kept), `Justfile` (one gate line `just term` running the `dirigent-term` and `dirigent-redact`
suites and the e2e tests with `DIRIGENT_REQUIRE_PTY=1`).

Behaviour:
- Benchmarks: measure the four budgets (design section 8): PTY read to client frame p95 on LAN (loopback in the bench, labelled as such),
  full 200x50 repaint apply, log search 10,000 entries p95, terminal create to first snapshot. Results are written into the task commit
  body with the machine description. A budget that is not met stays in ARCHITECTURE as `proposed` with the measured number; it is not
  silently relaxed.
- End-to-end: a 256-colour script fixture, `vim` opened on a fixture file (`:q!` sent), `htop` for 2 seconds; the test compares the
  emulator's cell attributes at fixed points with expected values written by the test (the capture is generated at test time, not copied).
  Shells are started with `env -i`, `ENV=` unset and `bash --norc`.
- Docs: `docs/terminal.md` contains no secret values or example keys that match the redaction patterns (the redaction fixture file is
  referenced by path only).

Acceptance tests:

1. `cargo bench -p dirigent-bench terminal` runs; the four results are printed; each is recorded in the commit body.
2. Log search: 10,000 entries, `q` matching 3 entries; p95 over 200 runs < 20 ms (`logs_search_bench` assertion).
3. E2E `vim`: after `:q!` the terminal state is `Exited` with code 0; the alternate-screen flag was true during the session.
4. E2E `htop`: the frame count over 2 s is greater than 0; the damage size per frame is recorded (no assertion beyond > 0; it is the
   open risk of design section 10).
5. E2E 256-colour: the cell at row 0, column 0 has `Indexed(196)`, and the cell at column 1 has `Rgb(1,2,3)` (from the generated fixture).
6. `docs/terminal.md` passes the redaction scan: no line matches `dirigent_redact::redact_text` output change (a test in
   `dirigent-redact/tests/redact.rs` loads the doc and asserts no change).
7. `[M]` in `e2e.rs` assert the alternate-screen flag false for `vim`: test 3 fails. Restore.

Done when: tests 1-7 pass; `just term` green on Linux with `DIRIGENT_REQUIRE_PTY=1`; `just fmt-check`; `just ui-build`; the budgets
section of ARCHITECTURE lists measured numbers.

## Wave table and file ownership

| Id | Size | Model | Wave | Needs | Files (main ones) |
|---|---|---|---|---|---|
| TERM0 | L | Sonnet | 0 | none | shared contracts: `dirigent-types`, `dirigent-protocol`, `state.rs` placeholder arms, ARCH rows |
| TERM0b | S | Haiku | 0 | none | `dirigent-term` and `dirigent-redact` shells, `Cargo.toml` members and pins |
| TERM1 | M | Haiku | 1 | TERM0b | `dirigent-redact` only |
| TERM2 | M | Haiku | 1 | TERM0b | `dirigent-term/src/{env,cwd,scrub}.rs` |
| TERM3 | M | Sonnet | 1 | TERM0b | `dirigent-term/src/{spawn,error,lib}.rs` |
| TERM4 | M | Haiku | 1 | TERM0b | `dirigent-term/src/{emulator,frame}.rs` |
| TERM9 | M | Haiku | 2 | TERM0, TERM1 | `dirigent-server/src/logs/*`, `main.rs` (tracing install) |
| TERM5 | L | Sonnet | 2 | TERM1-TERM4 | `dirigent-term/src/{manager,session,scrub,lib,error}.rs` |
| TERM6 | M | Haiku | 3 | TERM5 | `dirigent-term/src/limits.rs`, call sites in manager and session |
| TERM7 | L | Sonnet | 4 | TERM0, TERM5, TERM6 | `dirigent-server/src/terminals/*`, `app.rs` (router merge) |
| TERM8 | M | Haiku | 5 | TERM5-TERM7 | `terminals/program.rs`, `dirigent-term/src/manager.rs` (shutdown only) |
| TERM10 | M | Haiku | 5 | TERM9, TERM7 (for `app.rs`) | `dirigent-server/src/logs/{routes,file}.rs`, `app.rs` (logs router merge) |
| TERM11 | L | Sonnet | 6 | TERM7, TERM8 | `dirigent-ui/src/terminal/*`, `state.rs` (first change) |
| TERM12 | M | Haiku | 7 | TERM7, TERM11 | `dirigent-ui/src/terminal/{input,extract,mod,grid}.rs`, `dirigent-server/src/api.rs` (prompt), `terminals/api.rs` |
| TERM13 | L | Sonnet | 7 | TERM7, TERM11 | `scripts/*`, `run_view.rs`, `run_view/ansi.rs` (deleted) |
| TERM14 | M | Haiku | 7 | TERM10, TERM0 | `dirigent-ui/src/logs/*`, `state.rs` (second change) |
| TERM15 | L | Sonnet | 8 | TERM11, TERM0 | `dirigent-ui/src/layout/*`, `app.rs` (host) |
| TERM16 | L | Sonnet | 9 | TERM15, TERM14 | `dirigent-ui/src/palette/*`, `sidebar.rs`, `shortcut_recorder.rs`, `app.rs` |
| TERM17 | M | Haiku | 10 | TERM16, TERM13 | `settings/terminal.rs`, `act_settings.rs`, settings page, `run_view.rs` |
| TERM18 | L | Sonnet | 11 | TERM0-TERM17 | `dirigent-bench`, `dirigent-term/tests/e2e.rs`, `docs/*`, `Justfile` |

Ownership rules: `Cargo.toml`, `docs/ARCHITECTURE.md` section 1-2 rows and the shared `dirigent-types`/`dirigent-protocol` files are
changed only by TERM0 and TERM0b (both wave 0; they do not touch the same file, and both may regenerate `Cargo.lock`, which is merged
by cargo). `state.rs` is changed by TERM11 (wave 6) and TERM14 (wave 7). `app.rs` is changed by TERM7 (wave 4), TERM10 (wave 5),
TERM15 (wave 8) and TERM16 (wave 9). `run_view.rs` is changed by TERM13 (wave 7) and TERM17 (wave 10). The `Justfile` is owned by
TERM18 only. No two tasks of one wave own the same file, and every task's dependencies are in an earlier wave.
