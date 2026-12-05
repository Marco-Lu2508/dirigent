# P2 editor, files and search: design, part 2

Part 1: [P2-editor.md](P2-editor.md) (findings, decisions D1-D13). Tasks: [tasks-1](P2-editor-tasks-1.md) to
[tasks-5](P2-editor-tasks-5.md). This part fixes crates, types, routes, UI files, security rules and risks.

## 1. Crate layout

| Crate | New or existing | Responsibility | May depend on | Licence |
|---|---|---|---|---|
| `dirigent-editor` | new (ED1) | rope buffer, edit commands, undo, multi-cursor, search in buffer, tree-sitter or syntect highlight spans | `dirigent-types` only | MIT (`ropey`), MIT (`tree-sitter`), MIT (`syntect`) |
| `dirigent-files` | new (ED6) | path safety, directory listing, file kind sniffing, preview preparation, Markdown sanitising, atomic save | `dirigent-types`, `dirigent-editor` (highlight only) | MIT/Apache-2.0 only |
| `dirigent-search` | new (ED8) | path index over `ignore` walks, fuzzy scorer, content search with budget, cancellation | `dirigent-types` | MIT/Apache-2.0 only |
| `dirigent-protocol` | existing (ED2) | routes and API types for files, editor save, search | `dirigent-types` | n/a |
| `dirigent-server` | existing (ED13-ED16) | axum handlers, WebSocket search stream, converter process runner | all service crates | n/a |
| `dirigent-ui` | existing (ED20-ED26) | Leptos editor view, file browser, finder, search panel | `dirigent-types`, `dirigent-protocol`, `dirigent-editor` | n/a |

Layering check: `dirigent-ui` depends on `dirigent-editor`, which depends on `dirigent-types` only. That keeps `editor`
compilable to `wasm32-unknown-unknown` without tokio, and the layering check of ARCHITECTURE section 2 passes.
`dirigent-files` and `dirigent-search` are server-side and never compile into the UI.

External crates, each to be pinned in ED0 (exact version, licence checked against `cargo deny`):

- `ropey` (MIT). Not in the registry. ED0 pins the version and records the licence.
- `tree-sitter` plus grammars `tree-sitter-rust`, `tree-sitter-typescript` (MIT). Not in the registry. ED0 spike, see D2.
- `syntect` 5.3.0 (MIT). Already in workspace, `default-features = false`, `regex-fancy`. Fallback highlighter.
- `similar` 3.2.1 (Apache-2.0/MIT). Already in workspace (reused for save diff preview).
- `ignore` 0.4.34 (MIT/Unlicense). In registry, not in workspace. Used by `dirigent-search` and `dirigent-files`.
- `globset` 0.4.21 (MIT/Unlicense). In registry, comes with `ignore`; used for include and exclude patterns.
- `regex` (MIT/Apache-2.0). Already a transitive dependency; declared as a workspace key in ED0.
- `notify` 9.0.0 and `notify-debouncer-full` 0.8.0. Already in workspace. Used to invalidate the path index.
- `pulldown-cmark` (MIT). For Markdown; not in workspace; ED0 pins it. Raw HTML events are dropped by the sanitiser.
- `ammonia` (MIT/Apache-2.0). Not in workspace; HTML sanitiser for Markdown output. ED0 pins it.
- Not added in P2: any PDF or Office parser crate (D11), any fuzzy crate (`nucleo`, `fuzzy-matcher`, D7), `grep-searcher`.

## 2. Types (`dirigent-types/src/files.rs`, `editor.rs`, `search.rs`, added by ED2)

```rust
/// Path relative to the workspace root, always `/`-separated, never absolute, never containing `..`.
pub struct WorkspacePath(pub String);

/// Identity of a file on disk at one moment. Save rejects a write whose expected version differs.
pub struct FileVersion { pub size: u64, pub modified_ms: i64, pub sha256_hex: String }

pub enum FileKind { Text, Markdown, Image, Pdf, Office, Binary, TooLarge }

pub struct DirEntry { pub name: String, pub path: WorkspacePath, pub is_dir: bool, pub size: u64, pub kind: FileKind, pub ignored: bool }

pub enum LineEnding { Lf, Crlf }

pub struct EditorSnapshot { pub text_lines: u32, pub version: FileVersion, pub line_ending: LineEnding, pub bom: bool }

pub struct HighlightSpan { pub line: u32, pub start_col: u32, pub end_col: u32, pub class: HighlightClass }

pub enum HighlightClass { Keyword, String, Comment, Number, Type, Function, Punct, Plain }

pub struct FileMatch { pub path: WorkspacePath, pub score: u32, pub match_ranges: Vec<(u32, u32)> }

pub struct ContentMatch { pub path: WorkspacePath, pub line: u32, pub col: u32, pub preview: String, pub ranges: Vec<(u32, u32)> }

pub enum SearchEvent { Batch { matches: Vec<ContentMatch> }, Progress { scanned: u64, total: u64 }, Done { truncated: bool, elapsed_ms: u64 }, Failed { message: String } }

pub struct SearchOptions { pub regex: bool, pub case_sensitive: bool, pub whole_word: bool, pub include: Vec<String>, pub exclude: Vec<String>, pub max_file_bytes: u64, pub max_results: u32 }
```

Defaults: `max_file_bytes = 2_097_152` (D8), `max_results = 10_000`, `include` and `exclude` empty. `WorkspacePath::new`
rejects an empty path, a leading `/`, a Windows drive prefix, any `..` or `.` component, a NUL byte and a backslash.

## 3. Routes (`dirigent-protocol/src/routes/files.rs`, style of `routes.rs`)

All `POST` with JSON body and the CSRF header, except the two `GET` download and preview endpoints, which carry the session cookie.

| Constant | Path | Request | Response | Notes |
|---|---|---|---|---|
| `FILES_LIST` | `files/list` | `FilesListRequest { root, path }` | `FilesListResponse { entries }` | Sorted dirs first, then names, case-insensitive. |
| `FILES_STAT` | `files/stat` | `FilesPathRequest` | `FileVersion` | Used before open and save. |
| `FILES_OPEN` | `files/open` | `FilesPathRequest` | `EditorSnapshot` plus body in `FilesOpenResponse { snapshot, text }` | Text kinds only, at most 10 MiB; larger returns `TooLarge`. |
| `FILES_PREVIEW` | `files/preview` (GET) | `?root=&path=` | bytes with server-chosen `Content-Type` | Images, PDF; see D6 for headers. |
| `FILES_MARKDOWN` | `files/markdown` | `FilesPathRequest` | `MarkdownPreview { html }` | Output is sanitised. |
| `FILES_OFFICE` | `files/office` | `FilesPathRequest` | `OfficePreview { kind, html_or_text, note }` | Empty `note` on success; `note` explains no converter. |
| `FILES_DOWNLOAD` | `files/download` (GET) | `?root=&path=` | bytes | `Content-Disposition: attachment`. |
| `FILES_SAVE` | `files/save` | `FilesSaveRequest { root, path, text, expected: FileVersion, line_ending }` | `FilesSaveResponse { version }` or `Conflict` | D10, atomic write. |
| `FILES_HIGHLIGHT` | `files/highlight` | `FilesPathRequest { ..., from_line, to_line }` | `HighlightResponse { spans }` | Server-side highlight when the browser uses the fallback (D2). |
| `SEARCH_FILES` | `search/files` | `SearchFilesRequest { root, query, limit }` | `SearchFilesResponse { matches }` | Fuzzy finder, D7. |
| `SEARCH_CONTENT_START` | `search/content` | `SearchContentRequest { root, query, options }` | `SearchStartResponse { search_id }` | Starts a stream, D8. |
| `SEARCH_CONTENT_CANCEL` | `search/content/cancel` | `SearchCancelRequest { search_id }` | `Ack` | Cancels a stream. |
| `SEARCH_INDEX_STATUS` | `search/index/status` | `SearchIndexRequest { root }` | `IndexStatus { files, building, built_at_ms }` | Progress of the path index. |
| `SEARCH_INDEX_REBUILD` | `search/index/rebuild` | `SearchIndexRequest { root }` | `Ack` | Manual rebuild. |

Search events are sent over the existing WebSocket hub as `GlobalEvent::Search { search_id, event: SearchEvent }`, one
new variant appended to `GlobalEvent` in ED2. The route names are constants in `routes/files.rs`, and `ALL` in `routes.rs`
gets the 14 new entries; the length assertion changes in ED2 and nowhere else.

## 4. Server behaviour

- `root` is an identifier of a registered project (`ENG-01`), never a client path. The server resolves it to a canonical
  directory once at registration. Every request then joins `WorkspacePath` onto that root.
- Path join: `canonicalize` of the joined path must start with the canonical root. Symlinks inside the workspace are
  listed with `is_symlink` flagged, but reads and writes through a symlink that resolves outside the root are refused with
  `PathEscapesRoot`. Hard links are not checked (documented limitation).
- The index and the content search ignore `.git/`, hidden directories by default, and any path matched by `.gitignore`.
  Option `include_ignored` is not in P2.
- Reads use `spawn_blocking` for walks, hashes and files over 1 MiB. `tokio::fs` is not used for reads on the hot path.
- Save writes `path.tmp.<random>` in the same directory, `fsync`s it, then `rename`s. Permissions are copied from the
  original file. A failed rename deletes the temp file.
- Converters (D11) are started with `tokio::process::Command` from an absolute path set in `Settings.files`, with
  `env_clear()`, a temp working directory, `kill_on_drop(true)`, and a 20 s timeout. No shell is used. Arguments are an
  array, the file path is passed as a separate argument after `--`.
- Logs record the route, the root ID and the relative path. Never the file contents, never the converter's stderr beyond
  the first 512 bytes.

## 5. UI (`dirigent-ui/src`)

New files, all owned by one of the UI tasks:

- `editor/mod.rs`: `EditorView` component, owns the `Buffer` signal and the hidden `<textarea>` for input and IME.
- `editor/viewport.rs`: visible range from scroll position, row keys by line number, renders only visible rows.
- `editor/gutter.rs`, `editor/cursors.rs`, `editor/selection.rs`: gutter, caret and selection overlays.
- `editor/keys.rs`: keymap to `EditorAction` (D12). Shortcuts are data, not hard-coded, so `shortcut_recorder.rs` can
  rebind them.
- `editor/find_bar.rs`: find and replace bar, opens with `Ctrl/Cmd+F`, `Ctrl/Cmd+H` for replace.
- `files/mod.rs`: file browser tree, lazy-loaded per directory (`FILES_LIST`), virtualised.
- `files/preview.rs`: chooses the preview component by `FileKind`; `files/preview_markdown.rs`, `files/preview_media.rs`
  (images and PDF iframe), `files/preview_office.rs`.
- `search/finder.rs`: fuzzy file finder overlay, `Ctrl/Cmd+P`.
- `search/content.rs`: content search panel, streams batches, `Ctrl/Cmd+Shift+F`.
- `panel_files.rs`: the panel that composes browser, editor and search, registered in `panels/`.

Editor rendering contract: the rope lives in WASM memory. Each edit returns a list of changed line indices; only
those rows re-render. Scrolling changes the visible range, and rows outside the range are dropped. Highlight spans are
computed in a Web Worker when the browser has one (WASM is loaded into the worker), otherwise on the main thread
in chunks of 200 lines with a yield between chunks.

## 6. Security rules

1. Previews never execute content. SVG is never inline (D6). HTML is never rendered except Markdown output that has
   passed `ammonia`, with no `script`, no event attributes, no `javascript:` or `data:` URLs in links.
2. PDF is shown in `<iframe sandbox>` (no `allow-scripts`, no `allow-same-origin`), served with
   `Content-Security-Policy: sandbox; default-src 'none'`.
3. Images are served with `X-Content-Type-Options: nosniff` and the type from the server's allowlist (`png`, `jpeg`,
   `gif`, `webp`, `bmp`, `avif`).
4. Downloads always use `attachment`, file names are sanitised (`[A-Za-z0-9._ -]`, max 200 bytes).
5. Path traversal: `WorkspacePath` validation and canonical-prefix check (section 4). Tests cover `..`, percent-encoded
   `%2e%2e`, absolute paths, NUL bytes, symlinks out of root.
6. Search and index never follow symlinks. Walk option `follow_links(false)`.
7. Converter runs without network and without the environment (`env_clear`), so no secrets leak into it.
8. No secret-looking content is special-cased in search; a note in the UI says results include any text file in the project.
9. Authentication: every route requires the session cookie and CSRF for `POST`, as the existing routes do. The GET preview
   and download routes use the cookie only and set `Cache-Control: private, no-store`.
10. Network-exposed endpoints: none new. The routes sit behind the existing auth guard of `dirigent-server`. No
    unauthenticated route is added (security awareness rule).

## 7. Budgets and benchmarks

Measured in `dirigent-bench` (scenarios added in ED29):

| Scenario | Budget | Source |
|---|---|---|
| ED-B1 keystroke to changed row render, 50,000-line rope, p95 | < 8 ms | ARCHITECTURE section 7 composer row |
| ED-B2 rope load of a 50,000-line file in WASM | < 100 ms | D13 proposal |
| ED-B3 file finder query, 100,000 paths, p95 | < 50 ms | D13 proposal, needs Q2 |
| ED-B4 content search, 100,000 files warm, first batch | < 150 ms | D8 |
| ED-B4 content search, 100,000 files warm, last batch p95 | < 1,000 ms | D8, needs Q2 |

Regression gate: CI fails above 10 % regression against the committed baseline (ARCHITECTURE section 7). The baseline
file is written by ED29 on the reference machine; estimates are not claimed until measured.

## 8. Risks

- R1 tree-sitter does not build for WASM (D2). Mitigation: ED0 spike with the syntect fallback, gate before ED2.
- R2 Leptos row rendering may not meet 8 ms for a full row update on a 50,000-line file. Mitigation: ED22 measures;
  fallback is smaller row keys and a fixed-height virtualiser without per-row signals.
- R3 IME composition in the hidden textarea differs between browsers. Mitigation: ED24 manual test matrix (Firefox,
  Chromium, Safari) recorded in the task acceptance; not automated.
- R4 Content search on slow disks exceeds 1 s on 100,000 files. Mitigation: index caches file sizes and skips binary by
  extension list; ED29 records the cold-cache number separately.
- R5 Office converter absence makes the Office preview empty for most users. Mitigation: explicit `note`, download always
  works (Q3).
- R6 Symlink escape through hard links is not detected (section 4). Documented; Q4 asks whether to allow it.
