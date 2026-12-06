# P2 editor, files and search: design

Scope: ENG-05 code editor (rope and tree-sitter core, syntax highlighting, search and replace, multi-cursor basics),
ENG-07 files browser with previews (source, Markdown, images, PDF, Office; download), ENG-09 workspace search (fuzzy file
finder and content search). Task files: [P2-editor-tasks-1.md](P2-editor-tasks-1.md) (ED0-ED5, contracts and core),
[tasks-2](P2-editor-tasks-2.md) (ED6-ED12, files and search), [tasks-3](P2-editor-tasks-3.md) (ED13-ED19, server),
[tasks-4](P2-editor-tasks-4.md) (ED20-ED26, UI), [tasks-5](P2-editor-tasks-5.md) (ED27-ED30, task table, waves, file ownership).
Second design part: [P2-editor-2.md](P2-editor-2.md) (crates, API, routes, UI, security, budgets, risks).

Model for the format: [P2-git.md](P2-git.md) and [P2-git-tasks-1.md](P2-git-tasks-1.md).
Reference: Codeg (Apache-2.0) `src-tauri/src/commands/workspace_file_search.rs`, `commands/file_io.rs`,
`web/handlers/files.rs`, `commands/workspace_file_search/index_cache.rs`. Behaviour is specified from the contract below;
any translated piece carries the Codeg header from [../../AGENTS.md](../../AGENTS.md).

## 1. Findings that drive the design

- `docs/FEATURES.md` rows ENG-05, ENG-07, ENG-09 fix the acceptance criteria: 50,000-line file within the keystroke budget;
  previews never execute file content; search in a 100,000-file repository within budget. ENG-08 (palette) consumes the
  file finder and search actions but is planned elsewhere.
- `docs/ARCHITECTURE.md` section 7 budgets that apply here: keystroke to render p95 < 8 ms (composer, and by the same
  rule the editor); render a 10,000-line diff < 100 ms (not this plan); open a 10 MiB transcript < 300 ms (reused as the
  bar for opening large text files, see D9). Search p95 < 50 ms is set for 100,000 sessions in history; ENG-09 needs its
  own budget (D8).
- Section 5 of ARCHITECTURE: Leptos CSR, virtualised lists, heavy parsing off the main thread or on the server, no
  JavaScript without an ADR, terminal is server-rendered VT with canvas. Section 5 leaves "how far the first version goes"
  open for the editor; this plan decides it (D1, D2).
- `Cargo.toml` (workspace, `[workspace.dependencies]`) already lists `similar = "3.2.1"` (line 138), `syntect = 5.3.0`
  with `default-features = false` and `regex-fancy` (line 140), `notify = "9.0.0"` and `notify-debouncer-full = "0.8.0"`
  (lines 81-82), `tantivy` 0.27 (line 78). Not in the workspace: `ropey`, `tree-sitter` and its grammars, `ignore`,
  `globset`, `nucleo`, `grep-searcher`, `grep-regex`, `pdf`-rendering crates, Office readers.
- Registry check (`/opt/data/.cargo/registry/src/*/`): present are `ignore-0.4.34`, `globset-0.4.21`, `similar-3.2.1`,
  `syntect-5.3.0`, `notify-9.0.0`, `notify-debouncer-full-0.8.0`. **Not present** are `ropey`, `tree-sitter*`, `nucleo`,
  `grep-searcher`, `fuzzy-matcher`. Their exact signatures are therefore unverified in this plan; ED0 fetches them and
  pins them, and the task files name the signatures to check at that time.
- `docs/ARCHITECTURE.md` section 2 layering: `dirigent-ui` may depend only on `types` and `protocol`. The editor core
  is UI-side code and must be a crate that depends on `types` only, so it can compile to WASM without server crates.
- AGENTS.md: no source file above 2,500 lines (plan target 300), no `unwrap` outside tests, `spawn_blocking` for file walks
  and large-file parsing, typed errors with `thiserror`, dependencies named with a justification sentence.

## 2. Decisions

D1. **Rendering: the Rust core runs in the browser as WASM; the UI renders the viewport in the DOM.**
Alternatives considered: (a) server-side core, thin UI sends every keystroke as a message; (b) canvas-only rendering of
the whole buffer; (c) a JavaScript editor (CodeMirror, Monaco). (c) is rejected by ARCHITECTURE section 5 and AGENTS
without an ADR. (a) is rejected: a keystroke costs one round trip, which is 1-3 ms on LAN but 40-150 ms on a
remote link, so the p95 keystroke budget cannot hold outside the LAN, and every edit must be mirrored in server state.
(b) is rejected for the first version: canvas text needs a custom layout, selection and IME stack that duplicates what
the browser already does, and accessibility (screen readers, IME composition) is harder. The chosen design keeps the
buffer, edits and search in WASM (no network on keystroke) and draws only the visible lines (about 60 at 1080p) as
keyed Leptos rows; the browser handles the hidden textarea for input and IME composition.
Latency argument, from budgets not measured yet: a rope insert in a 50,000-line buffer is O(log n) (tens of
nanoseconds to low microseconds); a Leptos signal update of one visible row is well under 1 ms; the 8 ms budget is
therefore dominated by rendering the changed rows, which the plan bounds in ED22 with a bench. These are estimates until
`dirigent-bench` runs them (D13).

D2. **Syntax highlighting: tree-sitter is the target parser, with a gated fallback to syntect.**
The brief asks for a tree-sitter core. The C runtime of tree-sitter must compile for `wasm32-unknown-unknown`, which needs
a C sysroot (clang with wasm headers) that the current CI image may not have. ED0 is a spike: it builds
`dirigent-editor` for the WASM target with `tree-sitter` and two grammars (Rust, TypeScript). If it passes, tree-sitter
runs in WASM. If it fails, the editor highlights with syntect (already in the workspace, pure Rust, `regex-fancy` works
on WASM) and tree-sitter moves to the server, which returns highlight spans for a file version (non-realtime, used for
the preview and for read-only viewing). Decision gate: ED0's result, recorded in the commit body of ED0, before ED2 starts.
Open question Q1 in section 6 asks whether the fallback is acceptable.

**D2 verdict (measured, December 2026): FAIL, syntect is the highlighter.** `tree-sitter` 0.27.2 with `tree-sitter-rust` 0.24.2 and
`tree-sitter-typescript` 0.23.2 compile natively and `cargo build --target wasm32-unknown-unknown` of a library succeeds, but that
build never links: the `cc` build scripts compile the C sources with the host `gcc`, so `parser.o`, `scanner.o` and `lib.o` are
x86-64 ELF objects. Linking a binary for `wasm32-unknown-unknown` fails with `rust-lld: warning: ... archive member
'e3b1d530bc9cf22b-parser.o' is neither Wasm object file nor LLVM bitcode` followed by `undefined symbol: tree_sitter_rust` and
`ts_parser_parse_with_options`. No `clang` with a wasm32 target is installed here or in the CI image. The first spike report
(ED0, commit `1b42409`) said PASS because it only checked that the library crate built; the reviewer re-ran it with a linked
binary. `syntect` 5.3.0 (`default-features = false`, `regex-fancy`) links for the same target and produces a valid `.wasm`
(magic `00 61 73 6d`, 28 MB unoptimised). Consequence per ED0 step 3: ED4 uses syntect, ED14 uses syntect for `FILES_HIGHLIGHT`,
the tree-sitter pins are not in the workspace. Revisit when the CI image carries a wasm-capable C compiler (clang with the
wasm32 target); the decision is then a new task, not an ED4 detail.
ED4 note: syntect has no TypeScript grammar: `.ts`/`.tsx`/`.mts`/`.cts` use the bundled JavaScript grammar; type spans are a known gap; a TS grammar asset is a follow-up task.

D3. **Buffer: `ropey` rope, one owner per open document, edits via a command log.**
The rope (crate `ropey`, not yet in the workspace; ED0 pins a version and records licence MIT) stores text as UTF-8 with
line and char indexes. Edits go through one `apply(EditCommand)` function, so undo, redo and multi-cursor all replay
commands. Line endings (LF, CRLF) and a BOM are stored separately and restored on save. Rejected: `String` with
`Vec<usize>` line index (O(n) on each edit at 50,000 lines), gap buffer (no multi-cursor support without extra work).

D4. **Multi-cursor: a set of selections, each edit applied in descending offset order.**
The cursor set is a sorted `Vec<Selection>` with no overlaps (merged after every command). Multi-cursor basics means
adding a cursor above or below, typing into all cursors, and select-next-occurrence. No column-block selection in P2.
Rejected: one cursor plus macros (not what the feature row asks for).

D5. **Search and replace in the editor: literal and regex, scoped to the open buffer, run incrementally on the rope.**
Regex with the `regex` crate (already a transitive dependency of `tantivy`/`syntect`; ED0 confirms the version, and
it is a workspace key, not a new dependency). Matches are computed in chunks of 4 KiB lines so a 50,000-line file search
yields to the UI between chunks. Rejected: running the regex on a flattened `String` copy per keystroke.

D6. **Files browser: directory listing and preview through the server; previews are rendered without executing content.**
The server lists directories and streams file bytes with a content-type decided by the server (extension and magic-byte
sniff, never by client input). Preview kinds: source and text (read through the editor core, read-only mode),
Markdown (rendered by a Markdown-to-HTML step with raw HTML disabled, scripts stripped, links to `javascript:` removed),
images (served as bytes with `Content-Disposition: inline` only for an allowlist of raster types; SVG is downloaded, never
previewed inline, because SVG can carry script), PDF (the browser's built-in viewer inside a sandboxed `<iframe>` with
`sandbox` and no `allow-scripts`; the PDF is served with `Content-Security-Policy: sandbox`), Office (converted on the
server to text or HTML with a converter that has no network and no macro execution, see D11; if no converter is installed,
Office files show metadata and a download button only). Download always sends `Content-Disposition: attachment`.
Rejected: client-side Office rendering with JavaScript (no-JS rule); inline SVG.

D7. **Fuzzy file finder: an in-memory path index per workspace, built with `ignore` walks, matched with a scorer in the
core crate.**
The index is built on `spawn_blocking` from an `ignore::WalkBuilder` (respects `.gitignore`, `.ignore`, skips hidden
files by default, does not follow symlinks). It stores relative paths (as `Box<str>`) plus the basename offset. Matching
is a subsequence scorer with word-boundary and basename bonuses, computed in a background task and capped at the best 100
results. The scorer is written in the crate (about 200 lines) rather than pulling `nucleo`: nucleo is not in the registry,
and a 200-line scorer is testable against fixtures. Rejected: `fuzzy-matcher` (not in the registry; its maintenance status is unverified here, ED0 checks it before the
own-scorer decision is final).

D8. **Content search: `grep-searcher` style streaming over the same index, bounded by a budget.**
Content search walks the same `ignore` file list and reads files with a size cap (default 2 MiB per file, binary files
skipped by a NUL-byte check in the first 8 KiB). Matching uses the `regex` crate with the `ignore`-compatible literal
prefilter. Results stream as batches of 100 matches over the WebSocket hub (protocol in P2-editor-2.md, section 3). Budget:
search across 100,000 files, warm index, p95 < 1,000 ms to the last batch (first batch < 150 ms); cold index builds in the
background and reports progress. This is an explicit new budget (ENG-09 row says "within budget" but ARCHITECTURE section 7
has no file-search row; D13 adds it to section 7 as a proposed row, needing approval in Q2).

D9. **Large file handling: files above 10 MiB open read-only and load in chunks.**
A 50,000-line source file is typically under 5 MiB, so the editor loads it whole. Above 10 MiB (same bar as the transcript
budget) the browser opens a read-only chunked view with the server serving byte ranges; editing such a file needs an
explicit "open anyway" action. Rejected: streaming edits of huge files (out of scope).

D10. **Writes: atomic save with a version check.**
A save sends the buffer text, the expected file version (mtime and size plus a content hash, the same `FileVersion` type as
in P2-editor-2.md) and the line-ending mode. The server writes to a temp file in the same directory and renames it. If the
version on disk changed, the server returns `Conflict` and the UI offers reload or overwrite. Rejected: last-write-wins
(silently drops changes made by an agent in the same workspace, which is common in this product).

D11. **Converters for Office files and PDF are optional, detected at start, and never run user macros.**
Office preview uses an external converter only if the operator configures it (setting `files.office_converter`, a path to a
binary, default unset). It runs with no network, a temporary working directory, a timeout of 20 s and a memory limit where
the OS supports it. The Office converter is not a new Rust dependency in P2; the Rust crates for DOCX/XLSX parsing are
rejected for P2 because each would add a parser attack surface. Open question Q3.

D12. **Keyboard and command integration: the editor and finder expose actions, the palette (ENG-08) lists them.**
Every action is a named `EditorAction` value (`find`, `replace`, `add_cursor_below`, `open_file_finder`, `search_content`)
so ENG-08 can list them without the editor knowing about the palette.

D13. **Budgets and benchmarks.**
Measured by `dirigent-bench` (new scenarios ED-B1..ED-B4, task ED29): keystroke to render (50,000-line file, p95 < 8 ms,
same as the composer row), file-finder query on 100,000 files (p95 < 50 ms), content search first batch (< 150 ms), and
rope load of a 50,000-line file (< 100 ms in WASM, measured in the browser test harness). Section 7 of ARCHITECTURE gets
two proposed rows (file finder p95 and content search last batch); ED0 proposes the text, the owner approves it (Q2).
