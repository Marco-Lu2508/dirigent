# P2 editor tasks, part 4: UI (ED20-ED26)

Design: [P2-editor.md](P2-editor.md), [P2-editor-2.md](P2-editor-2.md) (UI section 5, rendering contract, risks R2 and R3).
Task files: [tasks-1](P2-editor-tasks-1.md) (ED0-ED5), [tasks-2](P2-editor-tasks-2.md) (ED6-ED12), [tasks-3](P2-editor-tasks-3.md) (ED13-ED19),
this one (ED20-ED26), [tasks-5](P2-editor-tasks-5.md) (ED27-ED30, task table, waves, file ownership).
Rules: as in [tasks-1](P2-editor-tasks-1.md) (rules for every task, corrections, branches).

UI rules: `dirigent-ui` depends on `dirigent-types`, `dirigent-protocol` and `dirigent-editor` only (P2-editor-2 section 1).
No JavaScript and no npm (ARCHITECTURE section 5). The only browser-side code is the WASM build of `dirigent-ui`. Highlight spans
come from the WASM editor (ED4) or from the server (ED14 `FILES_HIGHLIGHT` route when the fallback is in use, ED0 verdict).
Each component file stays under 300 lines.

## ED20 Editor view skeleton with hidden input and keyed rows (Sonnet; L; wave 7; needs: ED1, ED3, ED5, ED2)

Creates: `crates/dirigent-ui/src/editor/{mod,viewport}.rs`, `crates/dirigent-ui/tests/editor_view.rs` (wasm-bindgen-test, run in the browser harness of ED29; compiles in CI).
Modifies: `crates/dirigent-ui/src/lib.rs` (`mod editor;`), `crates/dirigent-ui/Cargo.toml` (adds `dirigent-editor` path dependency, `wasm-bindgen-test` dev-dependency pinned).

Behaviour:
- `EditorView` component: owns `RwSignal<Buffer>` (ED1) and a hidden `<textarea>` (position absolute, opacity 0) for input and IME.
  `on:input` reads the textarea value diff and sends `EditCommand::Insert` / `Delete` (ED3) through `Buffer::apply`; `on:compositionstart` / `compositionend` suspend and then commit edits (IME, R3).
- `viewport.rs`: visible range `(first, last)` from the scroll offset and a fixed row height (`line_height_px` from CSS variable, default 20); renders only rows in range plus 10 rows overscan.
  Rows keyed by line number; a row's content is a `Memo` of the line text, so an edit re-renders only the changed rows (`Changed.lines`, ED1).
- Scroll state is a `RwSignal<f64>`; no per-row signals (R2 fallback is the default: rows read from the buffer through `Memo`).
- Read-only mode flag (for D9 and the preview of ED24): edits are ignored.

Acceptance tests:
1. Setup (browser harness): mount `EditorView` with a 50,000-line buffer. The DOM contains at most 80 row elements (visible + overscan).
2. Typing `x` through the hidden textarea at line 0 updates the first row's text to contain `x` and the other rendered rows keep the same DOM node (identity check by `data-line` node reference).
3. IME: a composition from `compositionstart` to `compositionend` with text `ü` commits exactly one `Insert` (`revision` increases by 1).
4. Read-only: input events leave `revision` unchanged.
5. Scroll: setting the scroll offset to line 25,000 renders rows whose `data-line` attributes start at 24,990.
6. `[M]` key rows by index instead of line number: test 2 fails (node identity changes on insert above). `[M]` drop the overscan: test 5 fails at the boundary (the first row is missing when scrolled to exactly 25,000 with `top` offset).

Done when: `cargo check -p dirigent-ui` and `cargo check -p dirigent-ui --target wasm32-unknown-unknown` succeed; `wasm-bindgen-test` run in the browser harness passes; wasm clippy for the UI.

## ED21 Caret, selection and gutter overlays (Haiku; M; wave 7; needs: ED20, ED5)

Creates: `crates/dirigent-ui/src/editor/{gutter,cursors,selection}.rs`, `crates/dirigent-ui/tests/editor_overlays.rs`.
Modifies: `crates/dirigent-ui/src/editor/mod.rs` (mounts the three overlays; ED20 owns the file, this task adds the mount lines only).

Behaviour:
- `gutter.rs`: line numbers for the rendered rows, width grows with the digit count of `len_lines()`; no numbers for rows outside the visible range.
- `cursors.rs`: one absolutely positioned caret `<div class="caret">` per `Selection` in the `CursorSet` (ED5); caret blink is a CSS animation, not a timer. Column to pixel uses a monospace cell width from the CSS variable `--editor-cell-width` (default 8.4 px).
- `selection.rs`: one overlay `<div class="sel">` per row segment of each non-caret selection.
- Overlays do not capture pointer events (`pointer-events: none`); pointer clicks in the row area map to `Position` through `x / cell_width` and `y / line_height`.

Acceptance tests:
1. Setup: buffer `"ab\ncd"`, caret at `(1,1)`. The DOM contains one `.caret` with `left` equal to `1 * cell_width` and `top` equal to `1 * line_height`.
2. Two carets: two `.caret` elements.
3. Selection `(0,1)-(1,1)` gives one `.sel` for row 0 from column 1 to the end and one `.sel` for row 1 from 0 to 1.
4. Gutter: 50,000-line buffer shows numbers with 5 digits width; a 9-line buffer shows 1-digit numbers.
5. Click mapping: a click at `x = 2.5 * cell_width` on row 0 gives position `(0,2)` (rounding down).
6. `[M]` round click columns up instead of down: test 5 fails.

Done when: `cargo check -p dirigent-ui` and wasm32 check; browser harness tests pass; wasm clippy.

## ED22 Row rendering benchmark and keystroke path (Sonnet; M; wave 8; needs: ED20, ED21, ED1; bench harness scaffold from ED27)

Creates: `crates/dirigent-ui/src/editor/perf.rs` (`cfg(any(test, feature = "perf"))` only), `crates/dirigent-ui/tests/editor_perf.rs`.
Modifies: `crates/dirigent-ui/src/editor/mod.rs` (`on:input` path calls the changed-row update only; mount lines).

Behaviour:
- The keystroke path: `on:input` -> `Buffer::apply` -> `Changed.lines` -> the `Memo`s of those rows only. No full-buffer clone per keystroke; `to_text_body` is not called on the hot path.
- `perf.rs` exposes `measure_keystroke(n: usize) -> Vec<f64>` (milliseconds per keystroke, `performance.now()` around the input handler dispatch and one `request_animation_frame` wait) used by `dirigent-bench` in ED29 (scenario ED-B1).
- R2 decision: if p95 at 50,000 lines exceeds 8 ms in this task's measurement, the task reports it and does NOT switch designs on its own; the fallback is named in P2-editor-2 section 8 (R2) and needs an approval.

Acceptance tests:
1. Setup: 50,000-line buffer mounted; 200 keystrokes at line 25,000 via dispatched input events. `measure_keystroke(200)` returns 200 values; the p95 value is printed in the commit body (no assertion on the value).
2. Changed-row only: after one keystroke at line 25,000 only the row at 25,000 has a new text node (node identity check on rows 24,999 and 25,001).
3. No full clone: a `cfg(test)` counter of `to_text_body` calls is 0 after 200 keystrokes.
4. Scroll-away: the row count stays at most 80 after scrolling to line 0 and back.
5. `[M]` call `to_text_body` on every keystroke: test 3 fails.

Done when: tests pass (test 1 records the p95 in the commit body); wasm32 check; wasm clippy.

## ED23 Keymap, find bar and replace (Sonnet; M; wave 8; needs: ED5, ED20, ED21)

Creates: `crates/dirigent-ui/src/editor/{keys,find_bar}.rs`, `crates/dirigent-ui/tests/editor_keys.rs`.
Modifies: `crates/dirigent-ui/src/editor/mod.rs` (mounts the find bar, routes key events through `keys::dispatch`).

Behaviour:
- `keys.rs`: `KeyMap` is data (`Vec<(KeyChord, EditorAction)>`), not hard-coded; default bindings: `Ctrl/Cmd+F` `editor.find`, `Ctrl/Cmd+H` `editor.replace`, `Ctrl/Cmd+Z` `editor.undo`, `Ctrl/Cmd+Shift+Z` and `Ctrl/Cmd+Y` `editor.redo`, `Alt+Ctrl/Cmd+Down` `editor.add_cursor_below` (ED5 ids), `Ctrl/Cmd+D` `editor.select_next_occurrence`. `shortcut_recorder.rs` (ENG-08 scope) reads and rewrites this map; this task only exposes it.
- `find_bar.rs`: opens on `editor.find` / `editor.replace`; the query input is a plain `<input>`; matches are computed by the editor's regex path in chunks of 4 KiB lines with a yield between chunks (D5); `Enter` next, `Shift+Enter` previous, `Esc` closes.
- Replace: `Replace` (ED3) per match or all; "all" is one undo step (ED3 merges by a command group id: the group id is the replace-all call).
- `regex` option checkbox; case sensitivity checkbox; whole-word checkbox (defaults off).

Acceptance tests:
1. `KeyMap::default()` maps `Ctrl+F` to `editor.find`; the ids are all from `EditorAction::all()`.
2. Find `foo` in a 3-line buffer: 2 matches; `Enter` moves the caret to the second match.
3. Replace all `foo` with `bar` then `undo`: original text restored in one undo.
4. Regex `fo+` with the regex option matches; with the option off, only the literal `fo+`.
5. Chunking: find over a 50,000-line buffer yields to the event loop (test counts yields, at least 10).
6. `[M]` hard-code `Ctrl+F` in `dispatch` instead of reading the map: test 1 still passes; test 7 fails. Test 7: change the map at runtime to bind `Ctrl+G` to `editor.find`, press `Ctrl+G`, and the find bar must open (it does not with the break). `[M]` drop the yield between chunks: test 5 fails.

Done when: `cargo check -p dirigent-ui` and wasm32 check; browser harness tests pass; wasm clippy.

## ED24 Files browser and preview chooser (Sonnet; L; wave 8; needs: ED14, ED15, ED2)

Creates: `crates/dirigent-ui/src/files/{mod,preview,preview_markdown,preview_media,preview_office}.rs`, `crates/dirigent-ui/tests/files_ui.rs`.
Modifies: `crates/dirigent-ui/src/state.rs` (`apply_global` arm for file change events only if ED2 added any; the arm created in ED2 is untouched).

Behaviour:
- `files/mod.rs`: a tree with lazy-loaded directories (`FILES_LIST` per expanded directory), virtualised with a fixed row height; expanded state in a `RwSignal<HashSet<WorkspacePath>>`.
- Selecting a file: `preview.rs` picks the component by `FileKind` (ED7 list): `Text` opens the `EditorView` (ED20) with `FILES_OPEN`; `Markdown` shows `FILES_MARKDOWN` HTML in a `<div>` created from the sanitised HTML (ED10 output; the UI never adds raw HTML); `Image` `<img src="/api/v1/files/preview?...">` with `referrerpolicy="no-referrer"`; `Pdf` `<iframe sandbox src="...">` with `sandbox` attribute and no `allow-scripts`, no `allow-same-origin` (P2-editor-2 rule 2); `Office` `FILES_OFFICE` output (empty `html_or_text` shows `note` and a download button); `Binary`, `TooLarge`, `Image` of SVG show a download button only.
- Download button: link to `FILES_DOWNLOAD` (`?root=&path=`), `download` attribute set.
- Markdown `<a href>` values that the sanitiser left are kept; `target="_blank"` with `rel="noopener noreferrer"` added on load (no script).

Acceptance tests:
1. Tree: expanding a directory calls `FILES_LIST` once; a second expand does not call again (counted in a mock server).
2. Chooser: `FileKind::Image` gives an `<img>` with the preview URL; `Pdf` gives an `<iframe>` whose `sandbox` attribute is exactly `sandbox` (no tokens).
3. SVG: an `Image`-named `.svg` entry (kind `Binary`) shows no `<img>`, only a download link.
4. Markdown: the rendered HTML contains no `<script` (the UI test feeds HTML with a script tag from a mock response and asserts none is in the DOM; the real sanitiser is tested in ED10).
5. Office with empty output: the `note` text is shown and a download link exists.
6. Virtualisation: a directory with 5,000 entries renders at most 80 rows.
7. `[M]` set the iframe `sandbox` to include `allow-scripts`: test 2 fails. `[M]` remove `referrerpolicy="no-referrer"` from the `<img>`: test 2 fails (its attribute assertion covers the image too).

Done when: `cargo check -p dirigent-ui` and wasm32 check; browser harness tests pass; wasm clippy.

## ED25 Finder overlay and content search panel (Sonnet; L; wave 9; needs: ED16, ED23, ED2)

Creates: `crates/dirigent-ui/src/search/{mod,finder,content}.rs`, `crates/dirigent-ui/tests/search_ui.rs`.
Modifies: `crates/dirigent-ui/src/state.rs` (replaces the ED2 arm `GlobalEvent::Search { .. } => {}` with a dispatch to `search::apply_event`; this task owns that one arm).

Behaviour:
- `finder.rs`: overlay opened by `Ctrl/Cmd+P` (`editor.open_file_finder`); query input calls `SEARCH_FILES` debounced by 80 ms using the Leptos timer helper already used in the crate (no new JavaScript); results list keyboard-navigable (`ArrowUp/Down`, `Enter` opens the file through the ED24 preview).
- `content.rs`: panel opened by `Ctrl/Cmd+Shift+F` (`editor.search_content`); query, options (regex, case, whole word, include and exclude globs as comma-separated strings); `SEARCH_CONTENT_START` returns `search_id`; the panel appends batches from `GlobalEvent::Search` where `search_id` matches; `Progress` shows a bar; `Done` shows counts and a "truncated" note; "Stop" calls `SEARCH_CONTENT_CANCEL`.
- The UI shows the notice "Results include any text file in the project" (P2-editor-2 security rule 8).
- Results are virtualised; a batch appends rows without re-rendering existing ones.

Acceptance tests:
1. Finder: query `"a"` shows `SEARCH_FILES` results; `ArrowDown` moves the highlight; `Enter` calls the preview of ED24 for the highlighted path (mock records the call).
2. Content: starting a search creates one panel row per batch match; 250 matches in 3 batches give 250 rows.
3. Stop: pressing Stop sends `SEARCH_CONTENT_CANCEL` with the current `search_id`; after `Done` no more rows are added.
4. Other search id: an event with a different `search_id` is ignored (no row added).
5. Notice text present in the panel.
6. Virtualisation: 5,000 results render at most 80 rows.
7. `[M]` append by re-rendering all rows per batch: test 2 passes but test 6 is unaffected; the break is detected by the node identity check added in test 2 (existing row node identical after a batch). `[M]` drop the `search_id` check: test 4 fails.

Done when: `cargo check -p dirigent-ui` and wasm32 check; browser harness tests pass; wasm clippy.

## ED26 Panel composition, editor actions registry and state wiring (Haiku; M; wave 9; needs: ED24, ED25, ED20)

Creates: `crates/dirigent-ui/src/panel_files.rs`, `crates/dirigent-ui/tests/panel_files.rs`.
Modifies: `crates/dirigent-ui/src/panels/mod.rs` (registers the `files` panel with the existing panel registry), `crates/dirigent-ui/src/state.rs` (adds the `files` panel's selected-file signal only; the ED25 arm is untouched).

Behaviour:
- `panel_files.rs` composes the browser (ED24 tree on the left), the editor (ED20 with overlays ED21, find bar ED23) in the centre, and the search panel (ED25) as a drawer. Layout is CSS grid; no JavaScript layout code.
- The panel is registered under the id `files` with the panel registry; the palette (ENG-08) gets `EditorAction::all()` (ED5) through the registry, no direct dependency.
- Project switch: the panel clears the selected file and the expanded directory set, and calls `SEARCH_INDEX_STATUS` for the new root.

Acceptance tests:
1. Panel registered: the panel registry lists `files` once.
2. Project switch clears the selected file signal and the expanded set (asserted on the signals).
3. Palette list: `EditorAction::all()` ids are all present in the registry's action list.
4. Layout smoke: the root element has `display: grid` in the computed style of the test harness.
5. `[M]` skip the clear on project switch: test 2 fails.

Done when: `cargo check -p dirigent-ui` and wasm32 check; browser harness tests pass; wasm clippy; `just fmt-check`.
