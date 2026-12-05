# P2 editor tasks, part 1: contracts and core (ED0-ED5)

Design: [P2-editor.md](P2-editor.md) (D1-D13), [P2-editor-2.md](P2-editor-2.md) (crates, types, routes, UI, security, budgets).
Task files: this one (ED0-ED5), [tasks-2](P2-editor-tasks-2.md) (ED6-ED12), [tasks-3](P2-editor-tasks-3.md) (ED13-ED19),
[tasks-4](P2-editor-tasks-4.md) (ED20-ED26), [tasks-5](P2-editor-tasks-5.md) (ED27-ED30, task table, waves, file ownership).
Format model: [P2-git-tasks-1.md](P2-git-tasks-1.md).

## Corrections to the design (binding for every task)

- **Workspace keys.** `regex`, `ignore`, `globset`, `ropey`, `ammonia`, `tree-sitter` and its grammars are NOT in
  `[workspace.dependencies]` (checked: `Cargo.toml` has no such lines). ED0 adds them. `pulldown-cmark` is already a key
  (`version = "0.13.6"`, `default-features = false`, `features = ["html"]`, `Cargo.toml` line 137); ED0 reuses it and does not add it again.
- **`ALL` length.** The git plan (GIT0) changes `routes::ALL` from 95 to 137 entries. The editor adds 14 routes, so ED2
  asserts **151**. The design text "95 to 109" is stale. ED2 needs GIT0 merged first.
- **Scorer decision (D7) is decided by a rule, not by registry presence.** ED0 step 5 applies the rule.
- Branches: `feat/ENG-05-<slug>` (editor: ED0-ED5, ED20-ED23), `feat/ENG-07-<slug>` (files: ED6-ED9, ED13-ED15, ED24-ED25),
  `feat/ENG-09-<slug>` (search: ED10-ED12, ED16-ED17, ED26). Shared-contract task ED2 uses `feat/ENG-05-contracts`.
  Commit names the task, e.g. `feat(editor): rope buffer (P2-ED1)`.

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and `/opt/data/projects/BUILDER-BRIEF.md` (environment prefix, batch mode, scratch
  directory `/opt/data/cache/scratch/<task-id>/`, mutation runs, gates).
- Tests never use the network (except ED0's registry and crates.io metadata lookups) and never read the user's git configuration.
  Fixtures are written by the test, never copied from a real repository.
- Each acceptance test names setup, action and exact expectation. `[M]` marks the one deliberate-break check per task:
  the builder applies it once, sees the named test fail, restores, and says so in the final answer.
- Source files stay under 300 lines, one write call under 200 lines, no `unwrap`/`expect` outside tests, every public item documented.
- Models: Haiku unless the task says Sonnet. Sizes: S up to 300 changed lines, M up to 700, L up to 1,200; none exceeds 1,500.
- A task that needs a file it does not own stops and reports; it never edits it.

## ED0 Dependency pins, WASM spike and scorer decision (Sonnet; M; wave 0; needs: none)

Creates: `crates/dirigent-editor/Cargo.toml`, `crates/dirigent-editor/src/lib.rs` (stub: `//!` docs only).
Modifies: `Cargo.toml` (`members` gets `crates/dirigent-editor`; `[workspace.dependencies]` gets exact pins `ropey`, `regex`,
`ignore`, `globset`, `ammonia`; `tree-sitter`, `tree-sitter-rust`, `tree-sitter-typescript` only if step 3 passes), `Cargo.lock` (cargo regenerates).
Spike code lives in `/opt/data/cache/scratch/ED0/` and is not committed.

Behaviour:
1. Pin exact versions with `=` (`regex = "=1.13.2"`, `ignore = "=0.4.34"`, `globset = "=0.4.21"`, and the latest release of
   `ropey` and `ammonia` at pin date, recorded in the commit body). Licence of each must be MIT or Apache-2.0 (or both) per `deny.toml`.
2. `dirigent-editor` stub depends on `dirigent-types` and `ropey` only; `wasm32-unknown-unknown` must compile.
3. Spike (D2): in the scratch crate, build `tree-sitter` with the Rust and TypeScript grammars for native and for
   `wasm32-unknown-unknown`. Verdict PASS or FAIL, plus the first compiler error line verbatim on FAIL. PASS: ED4 uses tree-sitter
   and the pins go in `Cargo.toml`. FAIL: ED4 uses syntect only, tree-sitter is not added to the workspace, and ED14 uses
   syntect for `FILES_HIGHLIGHT`. Verdict goes in the commit body. This gate is decided before ED2 starts.
4. Dependency counts: `cargo tree -p dirigent-editor -e normal` before and after adding `ropey` records the transitive crates added.
5. **D7 scorer rule.** Candidates `nucleo` and `fuzzy-matcher`. An external scorer crate is adopted only if all hold:
   licence MIT or Apache-2.0 (or both); latest release within 24 months of the pin date (crates.io API `https://crates.io/api/v1/crates/<name>`,
   read only, no project data sent); at most 5 transitive crates not already in `Cargo.lock`, counted by the `cargo tree` diff.
   Otherwise ED11 writes an own scorer. The table (crate, version, licence, release date, added crates, verdict) goes in the commit body.

Acceptance tests:
1. `cargo metadata --format-version 1` lists `ropey`, `regex`, `ignore`, `globset` and `ammonia` with `=` pins (exact versions above);
   `cargo deny check licenses` passes.
2. `cargo check -p dirigent-editor --target wasm32-unknown-unknown` succeeds on the stub.
3. Spike: native test parses a 50-line Rust file and a 50-line TypeScript file with tree-sitter and gets a root node with more than 0 children;
   WASM result recorded as PASS or FAIL in the commit body with the verbatim first error line on FAIL.
4. Scorer table present in the commit body for both candidates, every column filled, and a verdict per candidate.
5. Pin consistency: `cargo tree -p dirigent-editor -i regex` shows one `regex` version (no duplicate from another path).
6. `[M]` change the `ropey` pin from `=x.y.z` to a range such as `"0.10"`: test 1 fails (the pin check requires `=`).
7. `just fmt-check` passes.

Done when: tests 1-7 pass; the commit body holds the spike verdict and the scorer table; ED2 and ED4 may start.

## ED1 Rope buffer and line model (Haiku; M; wave 1; needs: ED0, ED2)

Creates: `crates/dirigent-editor/src/{buffer,lines,error}.rs`, `crates/dirigent-editor/tests/buffer.rs`.
Modifies: `crates/dirigent-editor/Cargo.toml` (deps `dirigent-types`, `ropey` (ED0 pin), `thiserror`), `crates/dirigent-editor/src/lib.rs` (module lines and crate docs).

Behaviour:
- `Buffer::from_text(text: &str) -> Buffer`. A leading `\u{feff}` is stripped and sets `bom = true`. `line_ending` is `Crlf` when the first line break is `\r\n`, else `Lf`. The rope stores the text verbatim (mixed endings are kept byte for byte; `line_ending` only decides the terminator of lines the editor inserts).
- `Position { line: u32, col: u32 }`, `col` in chars. `len_lines() -> u32` counts as `ropey` does (a trailing newline gives an empty last line).
- `line(idx) -> Option<String>` returns the line without its terminator.
- `to_text_body() -> String` (rope content) and `to_file_text() -> String` (BOM prepended when set).
- `insert(at, text) -> Result<Changed, EditorError>` and `delete(range) -> Result<Changed, EditorError>`; `Changed { lines: Range<u32> }` lists changed line indices.
- `revision: u64` increments on each successful mutation; a failed call changes nothing. `is_dirty()` compares with the revision at the last `mark_saved()`.
- `snapshot(version: FileVersion) -> EditorSnapshot`, type `EditorSnapshot` from `dirigent-types`. ED1 therefore needs ED2 merged (ED2 is wave 1 too: ED1 starts after ED2 merges, not in parallel; the wave table in tasks-5 orders them).
- `EditorError::OutOfRange { pos: Position }`.

Acceptance tests:
1. `from_text("a\r\nb")` gives `Crlf`, `len_lines() == 2`, `line(0) == "a"`. Round trip `to_file_text()` equals the input for 50 generated strings (LF, CRLF, BOM, no trailing newline, empty string).
2. `from_text("\u{feff}x").bom == true` and `to_file_text() == "\u{feff}x"`.
3. Mixed endings: `from_text("a\nb\r\nc").to_file_text()` equals `"a\nb\r\nc"`.
4. Insert `"X"` at `(1,0)` into `"a\nb"` gives `"a\nXb"`, `changed.lines == 1..2`. Deleting the range from `(0,1)` to `(1,0)` in `"a\nb"` gives `"ab"` and `len_lines` drops by 1.
5. `insert` at `(9,0)` on a 2-line buffer returns `Err(OutOfRange)`; text and `revision` unchanged.
6. `revision` is 0 after `from_text`, and increases by 1 per successful mutation only (failed op excluded).
7. Smoke: 50,000-line buffer, 1,000 seeded inserts at random lines complete in under 3 s in a debug run (assert `< 3 s`; ED29 measures the real number).
8. `[M]` make `from_text` keep the BOM in the rope: test 2 fails. `[M]` make `to_file_text` drop `\r` for `Crlf` buffers: test 1 fails.

Done when: tests pass; `cargo check -p dirigent-editor --target wasm32-unknown-unknown`; gates for `dirigent-editor`.

## ED2 Contract additions: files, editor and search types, routes (Sonnet; L; wave 1; needs: ED0, GIT0)

Creates: `crates/dirigent-types/src/{files,editor,search}.rs`, `crates/dirigent-types/tests/p2_editor.rs`,
`crates/dirigent-types/tests/golden_editor/*.json` (one file per type listed in test 2), `crates/dirigent-protocol/src/api/{files,search}.rs`,
`crates/dirigent-protocol/src/routes/files.rs`.
Modifies: `crates/dirigent-types/src/{lib,global,settings,settings_patch}.rs` (`GlobalEvent::Search { search_id, event }` appended
after `Git`; `Settings.files: FilesSettings` with `#[serde(default)]`; `SettingsPatch` gets the matching optional field),
`crates/dirigent-protocol/src/{api,routes}.rs` (14 route constants and `ALL` entries, length assertion 151), `crates/dirigent-ui/src/state.rs`
(one arm `GlobalEvent::Search { .. } => {}` in `apply_global`, so the UI compiles; ED25/ED26 replace it), `Cargo.lock`.

Behaviour:
- Types exactly as [P2-editor-2.md](P2-editor-2.md) section 2, with `FileKind`, `DirEntry`, `LineEnding`, `EditorSnapshot`, `HighlightSpan`, `HighlightClass`, `FileMatch`, `ContentMatch`, `SearchEvent`, `SearchOptions` and `FileVersion` as written there.
- `WorkspacePath::new(s: &str) -> Result<WorkspacePath, PathError>` rejects an empty string, a leading `/`, a drive prefix (`X:`), any `.` or `..` component, a NUL byte and a backslash. `PathError` is a `thiserror` enum.
- `SearchOptions::default()` gives `max_file_bytes 2_097_152`, `max_results 10_000`, `include` and `exclude` empty, `regex`, `case_sensitive`, `whole_word` false.
- `FilesSettings { office_converter: Option<String> }`, default `None`. `validate`: if set, the path is absolute and at most 4096 characters.
- Request and response structs in `api/files.rs` and `api/search.rs`: `FilesListRequest { root, path }`, `FilesPathRequest { root, path }`,
  `FilesListResponse { entries }`, `FilesOpenResponse { snapshot, text }`, `FilesSaveRequest { root, path, text, expected, line_ending, overwrite }` (`overwrite: bool`, `#[serde(default)]`, used by ED18),
  `FilesSaveResponse { version }`, `FilesHighlightRequest { root, path, from_line, to_line }`, `HighlightResponse { spans }`,
  `MarkdownPreview { html }`, `OfficePreview { kind, html_or_text, note }`, `SearchFilesRequest { root, query, limit }`,
  `SearchFilesResponse { matches }`, `SearchContentRequest { root, query, options }`, `SearchStartResponse { search_id }`,
  `SearchCancelRequest { search_id }`, `SearchIndexRequest { root }`, `IndexStatus { files, building, built_at_ms }`.
  `root` is a `String` (project identifier, validated non-empty and at most 64 bytes by the server, not here).
  `Ack` is the existing type; the builder checks it exists before reusing it.
- `routes/files.rs`: the 14 constants of [P2-editor-2.md](P2-editor-2.md) section 3 (`FILES_*`, `SEARCH_*`), each with a doc comment naming request and response, path `/api/v1/<path of the table>`.

Acceptance tests:
1. Every new type round-trips through `serde_json` (`p2_editor.rs`, one `round_trip` call per type with a hand-built value).
2. Golden files: `FileVersion`, `FileKind` (every variant), `DirEntry`, `EditorSnapshot` (LF and Crlf), `HighlightSpan`, `HighlightClass` (every variant),
   `FileMatch`, `ContentMatch`, `SearchEvent` (every variant), `SearchOptions::default()`, `FilesSettings::default()`. `to_string_pretty` bytes equal the committed file.
3. `WorkspacePath::new` rejects `""`, `"/a"`, `"a/../b"`, `"./a"`, `"a\\b"`, `"C:/x"`, `"a\u{0}b"`, `"a/./b"`; accepts `"a/b.txt"` and `"dir with space/ü.md"`.
4. `Settings` JSON without a `files` key decodes with `FilesSettings::default()`; the P0, P1 and GIT golden files still pass (`cargo test -p dirigent-types`).
5. `validate` rejects `office_converter = Some("relative/conv")` and a 4097-character path; accepts `None` and an absolute 4096-character path.
6. `routes_are_unique_and_versioned` passes with 151 entries; a test lists the 14 constants and checks each appears in `ALL`; every `FILES_*` and `SEARCH_*` constant starts with `/api/v1/files/` or `/api/v1/search/`.
7. `cargo check -p dirigent-types --target wasm32-unknown-unknown` and `cargo check -p dirigent-ui` succeed.
8. `[M]` change the `FileKind::Binary` serde name to `"bin"`: test 2 fails. `[M]` remove the NUL check from `WorkspacePath::new`: test 3 fails.

Done when: tests 1-8 pass; gates for `dirigent-types dirigent-protocol dirigent-ui`, clippy with `-D warnings`, wasm clippy for the UI.

## ED3 Edit commands, undo and redo (Haiku; M; wave 2; needs: ED1)

Creates: `crates/dirigent-editor/src/{edit,history}.rs`, `crates/dirigent-editor/tests/edit.rs`.
Modifies: `crates/dirigent-editor/src/{buffer,lib}.rs` (`Buffer::apply` and the module lines).

Behaviour:
- `EditCommand` enum: `Insert { at: Position, text: String }`, `Delete { range: Range<Position> }`, `Replace { range, text }`.
  Single entry point `Buffer::apply(&mut self, cmd: EditCommand) -> Result<Changed, EditorError>`. `insert` and `delete` of ED1 call it.
- `History` stores inverse commands: applying `Insert` records `Delete` of the inserted range; applying `Delete` records `Insert` of the removed text.
  Consecutive `Insert` commands on the same line within 500 ms (caller passes `now_ms`) merge into one undo step (typing a word is one step).
- `undo() -> Result<Option<Changed>, EditorError>` and `redo()` replay inverses; redo stack clears on any new command.
- `history_depth` limit 10,000 steps; oldest are dropped.
- Saving does not clear history; `mark_saved` only moves the dirty marker (ED1).

Acceptance tests:
1. Insert `"ab"` at `(0,0)` then `undo()` gives the original text; `redo()` restores `"ab"`; `revision` increases by 1 per apply, undo and redo.
2. Five insertions of single characters within 500 ms on one line undo in one step.
3. Two insertions 600 ms apart undo in two steps.
4. `Replace` over a multi-line range then `undo()` gives the exact original (CRLF buffer included).
5. Any new command after `undo()` clears redo: `redo()` returns `Ok(None)`.
6. 10,001 commands leave 10,000 history steps; the first undo restores state after command 2, not 1.
7. `[M]` make `redo` not clear on new commands: test 5 fails. `[M]` drop the merge window check: test 2 fails.

Done when: tests pass; `cargo check -p dirigent-editor --target wasm32-unknown-unknown`; gates for `dirigent-editor`.

## ED4 Syntax highlight spans (Sonnet; L; wave 2; needs: ED0, ED1; spike result from ED0 decides the backend)

Creates: `crates/dirigent-editor/src/highlight/{mod,tree_sitter,syntect,classes}.rs`, `crates/dirigent-editor/tests/highlight.rs`,
`crates/dirigent-editor/tests/fixtures/highlight/*.{rs,ts,md}`.
Modifies: `crates/dirigent-editor/Cargo.toml` (tree-sitter path only if ED0 PASS, else syntect only), `crates/dirigent-editor/src/lib.rs`.

Behaviour:
- `highlight_lines(buf: &Buffer, lang: Language, lines: Range<u32>) -> Vec<HighlightSpan>` (type from `dirigent-types`, ED2).
  `Language` enum: `Rust`, `TypeScript`, `Markdown`, `Plain` plus detection `Language::from_path(&WorkspacePath)` by extension.
- Backend chosen by the ED0 verdict: PASS uses `tree-sitter` with the Rust and TypeScript grammars and a `highlights.scm` query mapping captures to `HighlightClass`;
  FAIL uses `syntect` (`default-features = false`, `regex-fancy`, already a workspace key) with the bundled syntax set. Both produce `HighlightSpan`s with the same class vocabulary.
- Incremental: the backend re-parses from the first changed line reported by `Changed` (tree-sitter `edit` API when PASS; syntect state restart at the nearest cached checkpoint every 200 lines when FAIL).
- Lines outside `lines` are not returned. Spans never cross a line (split at line ends; `end_col` exclusive, char columns).
- Work is chunked: `highlight_lines` never processes more than 200 lines per call; callers loop (D1, rendering contract in P2-editor-2.md section 5).
- `Plain` and unknown extensions return an empty vector.

Acceptance tests:
1. Rust fixture: `fn main() {}` on line 0 gives a `Keyword` span over `fn` (`start_col 0, end_col 2`) and a `Function` or `Plain` span over `main`; `"hi"` gives a `String` span.
2. TypeScript fixture: `const x: number = 1;` gives `Keyword` on `const`, `Type` on `number`, `Number` on `1`.
3. Markdown and Plain: `Plain` returns no spans; Markdown headings give at least one span on a `#` line.
4. Edit then highlight: insert `"\"x"` at line 3 of a 10-line Rust fixture, re-highlight lines 0..10; the spans of lines 0-2 are unchanged and line 3 reports a `String` span.
5. Chunking: `highlight_lines(buf, 0..5000)` of a 5000-line buffer returns spans for all lines and each call processes at most 200 lines (assert via an internal counter exposed under `cfg(test)`).
6. Performance smoke: 50,000-line Rust buffer, `highlight_lines` of the first 200 lines after one edit at line 25,000 in under 100 ms in a debug run (assert `< 500 ms`; ED29 measures real numbers).
7. Backend record: the commit body names the backend (`tree-sitter` or `syntect`) and the ED0 verdict it follows.
8. `[M]` make the backend re-parse ignore the changed line range (always re-parse from line 0): test 4 still passes but test 6 fails (assert the re-parse start is at most `changed.lines.start`). `[M]` change `Language::from_path` to match `.RS` case-sensitively: fixture test for `.RS` fails.

Done when: tests pass; wasm32 check of `dirigent-editor`; gates for `dirigent-editor`.

## ED5 Multi-cursor selections and keymap actions (Haiku; M; wave 2; needs: ED1, ED3)

Creates: `crates/dirigent-editor/src/{cursor,actions}.rs`, `crates/dirigent-editor/tests/cursor.rs`.
Modifies: `crates/dirigent-editor/src/lib.rs`.

Behaviour:
- `Selection { anchor: Position, head: Position }` (`anchor == head` is a caret). `CursorSet` is a sorted `Vec<Selection>` with no overlaps; `normalise()` merges overlapping or touching selections after every command (D4).
- `CursorSet::add_above` and `add_below` add a caret on the adjacent line at the same column (clamped to the line length), skipping lines that would duplicate a caret.
- `select_next_occurrence(buf, needle)` adds a selection on the next match after the last selection, wrapping once.
- Edits from `Buffer::apply` fan out: for a multi-cursor insert, each command applies in descending offset order and the set is updated by the shift each edit caused.
- `EditorAction` enum (D12): `Find`, `Replace`, `AddCursorAbove`, `AddCursorBelow`, `SelectNextOccurrence`, `Undo`, `Redo`, `OpenFileFinder`, `SearchContent`. Each variant has a stable string `id()` (`"editor.find"`, ...) that ENG-08 lists. `EditorAction::all() -> &'static [EditorAction]`.

Acceptance tests:
1. Caret at `(1,3)` in a 3-line buffer; `add_below` gives two carets at `(1,3)` and `(2,3)`; `add_below` on the last line adds nothing.
2. Clamp: `add_below` from `(0,9)` onto a 2-char line gives column 2.
3. Overlapping selections `(0,0)-(0,4)` and `(0,3)-(0,6)` merge into one `(0,0)-(0,6)` after `normalise()`.
4. Typing `"x"` with carets at `(0,0)` and `(1,0)` on `"a\nb"` gives `"xa\nxb"`, both carets advanced by 1.
5. `select_next_occurrence("foo")` on `"foo bar foo"` with the caret at `(0,0)` adds the second `foo`; a second call wraps to the first and reports that it wrapped.
6. `EditorAction::all()` has 9 entries, all `id()` values unique and starting with `editor.`.
7. `[M]` change the descending-order fan-out to ascending: test 4 fails (the second insert shifts the first caret). `[M]` drop the `normalise` call after `add_below`: test 3 fails when selections are added via that path.

Done when: tests pass; wasm32 check of `dirigent-editor`; gates for `dirigent-editor`.
