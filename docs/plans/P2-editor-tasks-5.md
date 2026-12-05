# P2 editor tasks, part 5: bench, integration, docs; task table, waves, file ownership (ED27-ED30)

Design: [P2-editor.md](P2-editor.md), [P2-editor-2.md](P2-editor-2.md) (budgets section 7, risks section 8).
Task files: [tasks-1](P2-editor-tasks-1.md) (ED0-ED5), [tasks-2](P2-editor-tasks-2.md) (ED6-ED12), [tasks-3](P2-editor-tasks-3.md) (ED13-ED19),
[tasks-4](P2-editor-tasks-4.md) (ED20-ED26), this one (ED27-ED30, task table, waves, file ownership, open questions).
Rules: as in [tasks-1](P2-editor-tasks-1.md) (rules for every task, corrections, branches).

## ED27 Bench scenario scaffold for ED-B1..ED-B4 (Haiku; S; wave 2; needs: ED0)

Creates: `crates/dirigent-bench/src/scenarios/editor.rs`, `crates/dirigent-bench/tests/editor_scenarios.rs`.
Modifies: `crates/dirigent-bench/src/scenarios/mod.rs` (declares `editor`), `crates/dirigent-bench/Cargo.toml` (path dependencies `dirigent-editor` and `dirigent-search` once they exist; in ED27 only `dirigent-editor` is added, ED29 adds the search crate).

Step 0: confirm `crates/dirigent-bench` exists and check its scenario layout (`scenarios/mod.rs`, the registry). If the crate or the scenario registry is absent, stop and report; do not create a new bench crate (ARCHITECTURE section 7 names `dirigent-bench`).

Behaviour:
- `editor.rs` registers four scenarios with the budgets of [P2-editor-2.md](P2-editor-2.md) section 7: `ED-B1` keystroke to changed row, p95 < 8 ms; `ED-B2` rope load of 50,000 lines, < 100 ms (browser, measured in ED29); `ED-B3` file finder query on 100,000 paths, p95 < 50 ms; `ED-B4` content search on 100,000 files, first batch < 150 ms and last batch p95 < 1,000 ms.
  Budget constants are `pub const` values with a doc comment naming the source (section 7 row or D13).
- Deterministic input generator `gen_rust_source(lines: usize, seed: u64) -> String` (splitmix64, fixed vocabulary, no randomness from the OS) used by ED22, ED29 and the scenario tests.
- Scenarios are declared but not run here; ED29 runs them.

Acceptance tests:
1. The registry lists exactly `ED-B1`, `ED-B2`, `ED-B3`, `ED-B4` in that order, and each budget constant equals the value of section 7 (one assertion per scenario).
2. `gen_rust_source(50_000, 7)` called twice gives identical bytes (SHA-256 equal); a different seed gives different bytes.
3. `gen_rust_source(50_000, 7)` has exactly 50,000 newline-terminated lines.
4. `cargo test -p dirigent-bench --test editor_scenarios` passes; `cargo clippy -p dirigent-bench -- -D warnings` passes.
5. `[M]` change the `ED-B1` budget to 9 ms: test 1 fails (the expected constant is 8).

Done when: tests pass; gates for `dirigent-bench`.

## ED28 Server end-to-end test for the editor and search API (Sonnet; M; wave 9; needs: ED14, ED15, ED16, ED18, ED19)

Creates: `crates/dirigent-server/tests/editor_e2e.rs`.
Modifies: none (test file only; if a helper is needed it lives in the test file).

Behaviour: one test binary that drives the real router with a temp project, a session cookie and the CSRF header:
open a text file, save with the returned version, save with a stale version (409), search files, start a content search and read its batches from the WebSocket test client, preview an image, download a file, and cancel a search. It is the only test that spans ED14-ED19 together.

Acceptance tests:
1. Full flow: each step above returns the expected status and body; the on-disk bytes after the save equal the text sent.
2. CSRF matrix: each of the 14 editor routes is called without the CSRF header on POST; every POST route gives 403; the GET routes (`FILES_PREVIEW`, `FILES_DOWNLOAD`) do not require the CSRF header and give 200 with a valid session.
3. Traversal matrix: for `..`, `%2e%2e`, an absolute path, a NUL byte and a symlink out of the root, each route gives 400 `InvalidPath` or 404 `NotFound` or 400 `PathEscapesRoot`, never 200 and never outside bytes in the body.
4. Auth matrix: each of the 14 routes without the session cookie gives 401.
5. `[M]` remove the CSRF check on `FILES_SAVE`: test 2 fails (the POST without the header succeeds).

Done when: tests pass; `cargo clippy -p dirigent-server --tests -- -D warnings`; gates for `dirigent-server`.

## ED29 Benchmark runs and regression gate (Sonnet; M; wave 9; needs: ED27, ED22, ED12, ED8, ED1)

Creates: `crates/dirigent-bench/src/scenarios/editor_run.rs`, `crates/dirigent-bench/tests/editor_gate.rs`, `bench/baseline/editor.json` (written on the reference machine only; see step 3).
Modifies: `crates/dirigent-bench/src/scenarios/editor.rs` (ED27 file; runs bodies replace the declarations), `crates/dirigent-bench/Cargo.toml` (adds `dirigent-search` path dependency), `crates/dirigent-bench/src/main.rs` (subcommand `editor` only, no other change).

Behaviour:
1. `ED-B1` and `ED-B2` run in the browser harness (ED22 `measure_keystroke`, rope load in WASM). `ED-B3` and `ED-B4` run native: `dirigent-search` index over 100,000 synthetic paths (warm), finder query p95, content search first and last batch (ED12 API).
2. Output is JSON with p50, p95, p99 and the run count for each scenario, plus the machine descriptor (CPU model, OS, rustc version). No assertion on absolute numbers in CI.
3. Baseline: the first run on the reference machine writes `bench/baseline/editor.json`. Until that file exists, the gate reports `no baseline` and passes; estimates are not claimed (P2-editor-2 section 7).
4. Regression gate: a run fails when any p95 is more than 10 % above the baseline p95 for the same scenario (ARCHITECTURE section 7). The gate is a function `compare(baseline, current, threshold) -> Vec<Regression>` with threshold 0.10.
5. `ED-B4` cold-cache number is recorded separately (R4) in the output under `cold`.
6. ED-B4 `last batch p95 < 1,000 ms` and ED-B3 budgets are enforced only if Q2 is approved (section 7 rows are proposed, D13); without approval the run records the numbers and the gate prints `budget not approved`.

Acceptance tests:
1. `compare` with a baseline p95 of 10 ms and current 10.9 ms returns no regression; current 11.2 ms returns one regression for that scenario.
2. `compare` with no baseline entry returns an empty list and the `no baseline` marker.
3. ED-B3 on 100,000 synthetic paths runs and the JSON has `p95_ms` and `runs >= 50` (native run, no browser).
4. ED-B4 run output has `first_batch_ms` and `last_batch_p95_ms` keys; the test asserts the keys, not the values.
5. `[M]` use threshold 0.50: test 1 fails (the 11.2 ms regression is no longer reported).

Done when: tests pass; gates for `dirigent-bench`; the baseline file is written only by the reference-machine run, and its commit body names the machine.

## ED30 Architecture rows, third-party notices and IME test record (Haiku; S; wave 10; needs: ED26, ED28, ED29)

Creates: `docs/qa/editor-ime.md` (manual IME test record, R3; only file under `docs/qa/` created by P2 editor).
Modifies: `docs/ARCHITECTURE.md` (section 1 crate table rows for `dirigent-editor`, `dirigent-files`, `dirigent-search`; section 7 rows for ED-B3 and ED-B4 only if Q2 is approved, text from P2-editor.md D13), `docs/FEATURES.md` (status column of rows ENG-05, ENG-07, ENG-09 only; feature text is not repeated), `THIRD_PARTY_NOTICES.md` (one entry per new external crate with licence: `ropey`, `ammonia`, `ignore`, `globset`, `regex` (already present as transitive, listed as direct), `tree-sitter` and grammars only if ED0 PASS, `pulldown-cmark` if not already listed).

Behaviour:
- Rebase onto the merged P2 git docs before editing `ARCHITECTURE.md` (the git plan GIT0 edits sections 1 and 2 of the same file; section 7 rows are separate).
- The IME matrix record lists browser (Firefox, Chromium, Safari), composition input (Japanese, German umlaut, Korean), outcome per cell, and the commit hash tested. This satisfies R3 (manual, not automated).

Acceptance tests:
1. `docs/ARCHITECTURE.md` section 1 table has rows for the three new crates, each with its licence-compatible dependency list (grep for the three crate names).
2. Section 7 contains ED-B3 and ED-B4 rows if and only if Q2 is approved (check against the decision record in the commit body).
3. `THIRD_PARTY_NOTICES.md` has one entry per external crate pinned in ED0 (grep the pins from `Cargo.toml` against the notices).
4. `docs/qa/editor-ime.md` has at least one result row for each browser and each of the three composition inputs, or the cell reads `not run` with a reason.
5. Link check: every relative link in the three edited docs resolves.
6. `[M]` add a crate to `THIRD_PARTY_NOTICES.md` that is not in `Cargo.toml`: the check of test 3 fails (the notices must match the pins).

Done when: tests pass; `docs(plan)` is not used here: commit as `docs(editor): ...` naming ED30.

## Task table

| Id | Size | Model | Wave | Needs |
|---|---|---|---|---|
| ED0 | M | Sonnet | 0 | none |
| ED1 | M | Haiku | 2 | ED0, ED2 |
| ED2 | L | Sonnet | 1 | ED0 |
| ED3 | M | Haiku | 3 | ED1 |
| ED4 | L | Sonnet | 5 | ED0, ED1 |
| ED5 | M | Haiku | 4 | ED1, ED3 |
| ED6 | M | Haiku | 2 | ED2 |
| ED7 | M | Haiku | 3 | ED6 |
| ED8 | L | Sonnet | 4 | ED6, ED7 |
| ED9 | L | Sonnet | 4 | ED6, ED7 |
| ED10 | M | Sonnet | 5 | ED6, ED7 |
| ED11 | M | Sonnet | 5 | ED0, ED8 |
| ED12 | L | Sonnet | 6 | ED8, ED9, ED11 |
| ED13 | M | Sonnet | 3 | ED2, ED6 |
| ED14 | L | Sonnet | 5 | ED9, ED13, ED2, ED7 |
| ED15 | M | Sonnet | 6 | ED6, ED7, ED9, ED13 |
| ED16 | L | Sonnet | 7 | ED11, ED12, ED8, ED13, ED2 |
| ED17 | M | Sonnet | 4 | ED13, ED7, ED2 |
| ED18 | S | Haiku | 6 | ED14, ED9 |
| ED19 | M | Sonnet | 8 | ED13, ED8, ED16 |
| ED20 | L | Sonnet | 5 | ED1, ED3, ED5, ED2 |
| ED21 | M | Haiku | 6 | ED20, ED5 |
| ED22 | M | Sonnet | 8 | ED20, ED21, ED1, ED27 |
| ED23 | M | Sonnet | 7 | ED5, ED20, ED21 |
| ED24 | L | Sonnet | 7 | ED14, ED15, ED2 |
| ED25 | L | Sonnet | 8 | ED16, ED23, ED2 |
| ED26 | M | Haiku | 9 | ED24, ED25, ED20 |
| ED27 | S | Haiku | 2 | ED0 |
| ED28 | M | Sonnet | 9 | ED14, ED15, ED16, ED18, ED19 |
| ED29 | M | Sonnet | 9 | ED27, ED22, ED12, ED8, ED1 |
| ED30 | S | Haiku | 10 | ED26, ED28, ED29 |

Sizes: S = ED18, ED27, ED30; L = ED2, ED4, ED8, ED9, ED12, ED14, ED16, ED20, ED24, ED25; the rest M. No task exceeds 1,500 changed lines.

## Waves and file ownership

Wave numbers come from the task headers; checked: no two tasks of one wave share a file, and every `needs` points to an earlier wave (checked over the Creates and Modifies lists). Listed paths are the first four of each task.

- Wave 0: ED0 (`crates/dirigent-editor/Cargo.toml`, `crates/dirigent-editor/src/lib.rs`, `//!`, `Cargo.toml`…).
- Wave 1: ED2 (`crates/dirigent-types/src/{files,editor,search}.rs`, `crates/dirigent-types/tests/p2_editor.rs`, `crates/dirigent-types/tests/golden_editor/*.json`, `crates/dirigent-protocol/src/api/{files,search}.rs`…).
- Wave 2: ED1 (`crates/dirigent-editor/src/{buffer,lines,error}.rs`, `crates/dirigent-editor/tests/buffer.rs`, `crates/dirigent-editor/Cargo.toml`, `crates/dirigent-editor/src/lib.rs`…); ED6 (`crates/dirigent-files/Cargo.toml`, `crates/dirigent-files/src/{lib,path,root,error}.rs`, `crates/dirigent-files/tests/path.rs`, `crates/dirigent-files/tests/fixtures/`…); ED27 (`crates/dirigent-bench/src/scenarios/editor.rs`, `crates/dirigent-bench/tests/editor_scenarios.rs`, `crates/dirigent-bench/src/scenarios/mod.rs`, `crates/dirigent-bench/Cargo.toml`…).
- Wave 3: ED3 (`crates/dirigent-editor/src/{edit,history}.rs`, `crates/dirigent-editor/tests/edit.rs`, `crates/dirigent-editor/src/{buffer,lib}.rs`, `crates/dirigent-editor/src/{buffer,lib}.rs`); ED7 (`crates/dirigent-files/src/{list,kind}.rs`, `crates/dirigent-files/tests/list.rs`, `crates/dirigent-files/src/lib.rs`, `crates/dirigent-files/src/lib.rs`); ED13 (`crates/dirigent-server/src/files/{mod,roots}.rs`, `crates/dirigent-server/tests/files_roots.rs`, `crates/dirigent-server/src/lib.rs`, `crates/dirigent-server/src/state.rs`…).
- Wave 4: ED5 (`crates/dirigent-editor/src/{cursor,actions}.rs`, `crates/dirigent-editor/tests/cursor.rs`, `crates/dirigent-editor/src/lib.rs`, `crates/dirigent-editor/src/lib.rs`); ED8 (`crates/dirigent-search/Cargo.toml`, `crates/dirigent-search/src/{lib,index,walk,watch,error}.rs`, `crates/dirigent-search/tests/index.rs`, `Cargo.toml`…); ED9 (`crates/dirigent-files/src/{read,save,atomic}.rs`, `crates/dirigent-files/tests/{read,save}.rs`, `crates/dirigent-files/src/lib.rs`, `crates/dirigent-files/Cargo.toml`…); ED17 (`crates/dirigent-server/src/files/{office,converter}.rs`, `crates/dirigent-server/tests/files_office.rs`, `crates/dirigent-server/tests/fixtures/converter/fake_converter.sh`, `crates/dirigent-server/src/files/mod.rs`…).
- Wave 5: ED4 (`crates/dirigent-editor/src/highlight/{mod,tree_sitter,syntect,classes}.rs`, `crates/dirigent-editor/tests/highlight.rs`, `crates/dirigent-editor/tests/fixtures/highlight/*.{rs,ts,md}`, `crates/dirigent-editor/Cargo.toml`…); ED10 (`crates/dirigent-files/src/markdown.rs`, `crates/dirigent-files/tests/markdown.rs`, `crates/dirigent-files/tests/fixtures/markdown/*.md`, `crates/dirigent-files/src/lib.rs`…); ED11 (`crates/dirigent-search/src/fuzzy.rs`, `crates/dirigent-search/tests/fuzzy.rs`, `crates/dirigent-search/tests/fixtures/fuzzy/paths.txt`, `crates/dirigent-search/src/lib.rs`…); ED14 (`crates/dirigent-server/src/files/{list,open,save}.rs`, `crates/dirigent-server/tests/files_api.rs`, `crates/dirigent-server/src/files/mod.rs`, `crates/dirigent-server/src/router.rs`…); ED20 (`crates/dirigent-ui/src/editor/{mod,viewport}.rs`, `crates/dirigent-ui/tests/editor_view.rs`, `crates/dirigent-ui/src/lib.rs`, `crates/dirigent-ui/Cargo.toml`…).
- Wave 6: ED12 (`crates/dirigent-search/src/{content,budget,cancel}.rs`, `crates/dirigent-search/tests/content.rs`, `crates/dirigent-search/tests/fixtures/content/*`, `crates/dirigent-search/src/lib.rs`…); ED15 (`crates/dirigent-server/src/files/{preview,download,headers}.rs`, `crates/dirigent-server/tests/files_preview.rs`, `crates/dirigent-server/src/files/mod.rs`, `crates/dirigent-server/src/router.rs`…); ED18 (`crates/dirigent-server/tests/files_conflict.rs`, `crates/dirigent-server/src/files/save.rs`, `crates/dirigent-server/src/files/save.rs`); ED21 (`crates/dirigent-ui/src/editor/{gutter,cursors,selection}.rs`, `crates/dirigent-ui/tests/editor_overlays.rs`, `crates/dirigent-ui/src/editor/mod.rs`, `crates/dirigent-ui/src/editor/mod.rs`).
- Wave 7: ED16 (`crates/dirigent-server/src/search/{mod,files,content,stream,cancel}.rs`, `crates/dirigent-server/tests/search_api.rs`, `crates/dirigent-server/src/router.rs`, `crates/dirigent-server/src/state.rs`…); ED23 (`crates/dirigent-ui/src/editor/{keys,find_bar}.rs`, `crates/dirigent-ui/tests/editor_keys.rs`, `crates/dirigent-ui/src/editor/mod.rs`, `crates/dirigent-ui/src/editor/mod.rs`); ED24 (`crates/dirigent-ui/src/files/{mod,preview,preview_markdown,preview_media,preview_office}.rs`, `crates/dirigent-ui/tests/files_ui.rs`, `crates/dirigent-ui/src/state.rs`, `crates/dirigent-ui/src/state.rs`).
- Wave 8: ED19 (`crates/dirigent-server/src/search/index_map.rs`, `crates/dirigent-server/tests/search_index_wiring.rs`, `crates/dirigent-server/src/search/mod.rs`, `crates/dirigent-server/src/files/roots.rs`…); ED22 (`crates/dirigent-ui/src/editor/perf.rs`, `crates/dirigent-ui/tests/editor_perf.rs`, `crates/dirigent-ui/src/editor/mod.rs`, `crates/dirigent-ui/src/editor/mod.rs`); ED25 (`crates/dirigent-ui/src/search/{mod,finder,content}.rs`, `crates/dirigent-ui/tests/search_ui.rs`, `crates/dirigent-ui/src/state.rs`, `crates/dirigent-ui/src/state.rs`).
- Wave 9: ED26 (`crates/dirigent-ui/src/panel_files.rs`, `crates/dirigent-ui/tests/panel_files.rs`, `crates/dirigent-ui/src/panels/mod.rs`, `crates/dirigent-ui/src/state.rs`…); ED28 (`crates/dirigent-server/tests/editor_e2e.rs`); ED29 (`crates/dirigent-bench/src/scenarios/editor_run.rs`, `crates/dirigent-bench/tests/editor_gate.rs`, `bench/baseline/editor.json`, `crates/dirigent-bench/src/scenarios/editor.rs`…).
- Wave 10: ED30 (`docs/qa/editor-ime.md`, `docs/qa/`, `docs/ARCHITECTURE.md`, `docs/FEATURES.md`…).

`Cargo.lock` is regenerated by any task that changes dependencies and is not conflict-checked.

Cross-plan: ED2 needs GIT0 (`P2-git-tasks-1.md`), and ED30 needs the git docs rebased first (section 1 of `ARCHITECTURE.md`).

## Open product questions

1. Q1 (D2): if tree-sitter does not build for WASM (ED0 FAIL), is syntect highlighting in the browser with tree-sitter on the server for read-only and preview acceptable?
2. Q2 (D13): approve the two proposed `ARCHITECTURE.md` section 7 rows (file finder p95 < 50 ms for 100,000 paths; content search last batch p95 < 1,000 ms for 100,000 files). Without approval ED29 records numbers but enforces no budget.
3. Q3 (D11): is an operator-configured Office converter acceptable as the only Office preview path, with the download always available and no converter bundled?
4. Q4 (P2-editor-2 section 4): hard links out of the root are not detected. Accept as a documented limitation, or ban hard-linked files from preview and save?

Note on references: P2-editor.md D2 says "Open question Q1 in section 6", but P2-editor.md has no section 6. The questions above are the only Q list; the reference is wrong and should be fixed in the design file.
