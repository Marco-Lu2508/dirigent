# P2 editor tasks, part 3: server (ED13-ED19)

Design: [P2-editor.md](P2-editor.md), [P2-editor-2.md](P2-editor-2.md) (routes section 3, server behaviour section 4, security section 6).
Task files: [tasks-1](P2-editor-tasks-1.md) (ED0-ED5), [tasks-2](P2-editor-tasks-2.md) (ED6-ED12), this one (ED13-ED19),
[tasks-4](P2-editor-tasks-4.md) (ED20-ED26, UI), [tasks-5](P2-editor-tasks-5.md) (ED27-ED30, task table, waves, file ownership).
Rules: as in [tasks-1](P2-editor-tasks-1.md) (rules for every task, corrections, branches).

Server tasks live in `crates/dirigent-server/src/files/` and `crates/dirigent-server/src/search/` (new module directories) plus the
existing router file `crates/dirigent-server/src/router.rs` (route registration only). The auth guard and CSRF check of the existing server
are reused unchanged; no new unauthenticated route is added (P2-editor-2 section 6 rule 10).

## ED13 Project root registry and request guard (Sonnet; M; wave 4; needs: ED2, ED6)

Creates: `crates/dirigent-server/src/files/{mod,roots}.rs`, `crates/dirigent-server/tests/files_roots.rs`.
Modifies: `crates/dirigent-server/src/lib.rs` (module line), `crates/dirigent-server/src/state.rs` (field `files: FilesState` holding the registry and the index map).

Behaviour:
- `FilesState { roots: RwLock<HashMap<String, Arc<WorkspaceRoot>>>, indexes: RwLock<HashMap<String, Arc<IndexHandle>>> }`.
- The project identifier (`root` in every request) is resolved by `resolve_root(state, id) -> Result<Arc<WorkspaceRoot>, ApiError>`. The identifier is validated: non-empty, at most 64 bytes, `[A-Za-z0-9_-]` only. Unknown identifier gives HTTP 404 with the error code `UnknownRoot`.
- Registration: the existing project registry (ENG-01) is the only source of roots; `FilesState` is populated when a project is registered and removed when it is deleted. The client never sends a path.
- Errors map to the existing `ApiError` type: `PathEscapesRoot` and `InvalidPath` give 400 `InvalidPath`; `NotFound` gives 404; `Conflict` gives 409 with the current `FileVersion` body; `TooLarge` gives 413; `NotText` gives 415; `Io` gives 500 with the kind only.
- Logging: route, root identifier and relative path only (P2-editor-2 section 4). Never contents.

Acceptance tests:
1. Setup: test server with one registered project `proj-a` whose root is a temp directory. `resolve_root(state, "proj-a")` returns it; `resolve_root(state, "nope")` gives `UnknownRoot`.
2. Identifier validation: `"../x"`, `""`, `"a b"`, and a 65-byte identifier give `InvalidPath` (400); a valid 64-byte identifier that is unknown gives `UnknownRoot` (404).
3. Error mapping table: each `FilesError` variant maps to the status and code of section 3 above (a table test, one row per variant, asserting status code and JSON `code` field).
4. Conflict body: a 409 response carries `current` with `size`, `modified_ms`, `sha256_hex` and no `text` field.
5. No path in logs: run one request that fails with `Io`; the captured `tracing` output contains the relative path and no absolute path of the temp root.
6. Unregistered project removal: after the project is removed from the registry, its `FilesState` entry is gone (`resolve_root` gives `UnknownRoot`).
7. `[M]` return the absolute root path in the 404 body: test 1 fails (the body is compared to exact JSON). `[M]` skip identifier validation: test 2 fails.

Done when: tests pass; `cargo clippy -p dirigent-server -- -D warnings`; gates for `dirigent-server`.

## ED14 Files list, stat, open and save handlers (Sonnet; L; wave 5; needs: ED9, ED13, ED2, ED7)

Creates: `crates/dirigent-server/src/files/{list,open,save}.rs`, `crates/dirigent-server/tests/files_api.rs`.
Modifies: `crates/dirigent-server/src/files/mod.rs`, `crates/dirigent-server/src/router.rs` (registers `FILES_LIST`, `FILES_STAT`, `FILES_OPEN`, `FILES_SAVE`, all POST with CSRF).

Behaviour:
- `FILES_LIST` -> `FilesListResponse { entries }` via ED7 `list_dir`, with `ignored` from `IndexHandle::ignored` (ED8) when the index exists, else `|_| false`.
- `FILES_STAT` -> `FileVersion` via ED9 stat (`read_text` is not used: stat only, hashing included so the version is comparable).
- `FILES_OPEN` -> `FilesOpenResponse { snapshot, text }`. Text kinds only (`Text`, `Markdown`); other kinds give 415. Size above 10 MiB gives 413 `TooLarge` (D9).
- `FILES_SAVE` -> `FilesSaveResponse { version }` through ED9 `save_text`. The `expected` version and `bom` come from the request/snapshot; a `Conflict` gives 409.
- Every handler runs path resolution through ED6 `resolve`. No handler joins a client string without `WorkspacePath::new` first.
- Request bodies are capped at 12 MiB (save of a 10 MiB file plus JSON overhead); larger gives 413.

Acceptance tests:
1. Setup: a temp project with `src/a.rs` (text) and `img.png` (PNG header). `FILES_LIST` at `src` gives one entry `a.rs`, `kind Text`; at root gives `img.png` with `kind Image`, directories first.
2. `FILES_OPEN` of `src/a.rs` returns `snapshot.text_lines` equal to the line count and `text` equal to the file bytes; `FILES_OPEN` of `img.png` gives 415.
3. `FILES_SAVE` with a matching `expected` writes the file; the response `version.sha256_hex` equals the SHA-256 of the new bytes.
4. `FILES_SAVE` with a stale `expected` gives 409 and the file is unchanged (on-disk bytes compared).
5. Traversal: `FILES_OPEN` with `path "../etc/passwd"` gives 400 `InvalidPath`; with `"%2e%2e/x"` in the JSON string (a literal name, not `..`) gives 404 `NotFound`.
6. Symlink out: a symlink in the project pointing to a file outside the root: `FILES_OPEN` gives 400 `PathEscapesRoot` and the body contains no outside content.
7. CSRF: a POST without the CSRF header gives 403 (existing guard behaviour; the test asserts the same status the existing `routes` tests use).
8. Body cap: a 12 MiB + 1 byte save body gives 413 and no file write.
9. `[M]` skip the `resolve` call in `FILES_OPEN` (join the raw string): test 5 fails. `[M]` remove the `expected` comparison in `FILES_SAVE`: test 4 fails.

Done when: tests pass; `cargo clippy -p dirigent-server -- -D warnings`; gates for `dirigent-server`.

## ED15 Preview and download GET handlers (Sonnet; M; wave 5; needs: ED6, ED7, ED9, ED13)

Creates: `crates/dirigent-server/src/files/{preview,download,headers}.rs`, `crates/dirigent-server/tests/files_preview.rs`.
Modifies: `crates/dirigent-server/src/files/mod.rs`, `crates/dirigent-server/src/router.rs` (registers `FILES_PREVIEW` and `FILES_DOWNLOAD`, GET, session cookie only).

Behaviour:
- `FILES_PREVIEW` (`GET /api/v1/files/preview?root=&path=`): kind from ED7. `Image` (allowlist png, jpeg, gif, webp, bmp, avif) served inline with that content type and
  `X-Content-Type-Options: nosniff`. `Pdf` served with `Content-Type: application/pdf`, `Content-Disposition: inline`, and
  `Content-Security-Policy: sandbox; default-src 'none'` (P2-editor-2 rule 2). Any other kind gives 415 (SVG, Binary and Text are not previewed here; text goes through `FILES_OPEN`).
- `FILES_DOWNLOAD` (`GET /api/v1/files/download?root=&path=`): always `Content-Disposition: attachment; filename="<sanitised>"` where the sanitised name uses `[A-Za-z0-9._ -]`, at most 200 bytes, other characters replaced by `_`; `Content-Type: application/octet-stream`; `X-Content-Type-Options: nosniff`.
- Both: `Cache-Control: private, no-store`. Bytes are read with ED9 `read_range` in chunks of 64 KiB and streamed; the total is capped at 50 MiB (larger gives 413 for preview, download streams the whole file up to 1 GiB).
- Content type is decided by the server (ED7 kind and the image allowlist), never by a query parameter.

Acceptance tests:
1. Image preview: a PNG fixture gives `Content-Type: image/png`, `X-Content-Type-Options: nosniff`, `Cache-Control: private, no-store`, and body bytes equal the file.
2. SVG preview: a file `a.svg` with `<svg>` text gives 415 (never inline); `FILES_DOWNLOAD` of it gives `attachment`.
3. PDF preview: `%PDF-` file gives `Content-Security-Policy: sandbox; default-src 'none'`.
4. Download name: a file named `a"b;c\u00e9.txt` (non-ASCII, quote, semicolon) gives `filename="a_b_c_.txt"` (exact).
5. Long name: a 300-byte name is cut to 200 bytes with the extension kept (test asserts length and the `.txt` suffix).
6. Session only: a GET without the session cookie gives 401 (existing auth guard); the test asserts the status.
7. Traversal: `path=..%2Fsecret` gives 400 `InvalidPath` on both routes.
8. `[M]` set the preview `Content-Type` from the query string (`type=` parameter honoured): a test passing `type=text/html` on a PNG still gets `image/png`, so it fails. `[M]` drop `nosniff` on images: test 1 fails.

Done when: tests pass; `cargo clippy -p dirigent-server -- -D warnings`; gates for `dirigent-server`.

## ED16 Search endpoints and WebSocket stream (Sonnet; L; wave 5; needs: ED11, ED12, ED8, ED13, ED2)

Creates: `crates/dirigent-server/src/search/{mod,files,content,stream,cancel}.rs`, `crates/dirigent-server/tests/search_api.rs`.
Modifies: `crates/dirigent-server/src/router.rs` (registers `SEARCH_FILES`, `SEARCH_CONTENT_START`, `SEARCH_CONTENT_CANCEL`, `SEARCH_INDEX_STATUS`, `SEARCH_INDEX_REBUILD`), `crates/dirigent-server/src/state.rs` (search-stream table).

Behaviour:
- `SEARCH_FILES` -> `SearchFilesResponse { matches }` via ED11 `rank` over the index (`limit` capped at 100; default 50).
- `SEARCH_CONTENT_START` -> `SearchStartResponse { search_id }`. `search_id` is a random 128-bit value (hex). The search runs on `spawn_blocking` (ED12). A table `search_id -> CancelToken` holds it until `Done`.
  Concurrency cap per user session: 4 active searches; a fifth gives 429.
- Events are forwarded to the existing WebSocket hub as `GlobalEvent::Search { search_id, event }` (ED2). Only the session that started the search receives them (the hub's per-session filter).
- `SEARCH_CONTENT_CANCEL` -> `Ack`; sets the token; unknown or finished `search_id` gives `Ack` too (no information leak).
- `SEARCH_INDEX_STATUS` -> `IndexStatus`. `SEARCH_INDEX_REBUILD` -> `Ack`, calls `IndexHandle::rebuild()`.
- Queries are length-capped: 512 characters. Longer gives 400 `QueryTooLong`.

Acceptance tests:
1. Setup: project with `a.txt` containing `foo` twice, `b.txt` without. `SEARCH_CONTENT_START` with `query "foo"` returns a `search_id`; the WS test client receives `GlobalEvent::Search` batches with 2 matches, then `Done`.
2. Fuzzy: `SEARCH_FILES` with `query "a"` and `limit 1` gives one match, `path "a.txt"`.
3. Concurrency cap: five starts in one session: the fifth gives 429; after one finishes, a new start succeeds.
4. Cancel: start a search over 20,000 files, cancel after the first batch; no batch arrives after the `Done { truncated: true }`.
5. Cancel of unknown id gives `Ack` with status 200.
6. Query cap: 513 characters gives 400 `QueryTooLong`.
7. Other session does not receive the events: a second WS client with a different session receives no `GlobalEvent::Search` for that `search_id` within 1 s.
8. `[M]` remove the per-session filter on the hub: test 7 fails. `[M]` remove the cap in test 3: the fifth start succeeds, so the test fails.

Done when: tests pass; `cargo clippy -p dirigent-server -- -D warnings`; gates for `dirigent-server`.

## ED17 Office converter runner (D11, Sonnet; M; wave 5; needs: ED13, ED7, ED2)

Creates: `crates/dirigent-server/src/files/{office,converter}.rs`, `crates/dirigent-server/tests/files_office.rs`, `crates/dirigent-server/tests/fixtures/converter/fake_converter.sh` (test fixture, shell script used only by the test).
Modifies: `crates/dirigent-server/src/files/mod.rs`, `crates/dirigent-server/src/router.rs` (registers `FILES_OFFICE`, POST with CSRF), `crates/dirigent-server/src/settings.rs` (reads `Settings.files.office_converter`).

Behaviour:
- `FILES_OFFICE` -> `OfficePreview { kind, html_or_text, note }`. Kind from ED7 must be `Office`.
- No `office_converter` configured: `html_or_text` empty and `note` = "No Office converter is configured; download the file to open it." (the note is a fixed string; the UI shows it, D11, R5).
- Configured: `tokio::process::Command` with the absolute path from settings, `env_clear()`, `current_dir` a fresh temp directory under the scratch area, `kill_on_drop(true)`, arguments as an array: `["--to", "html", "--", <absolute path of the input copy>]` (the file is copied into the temp directory first, so the converter never sees the project path).
  Timeout 20 s, then kill. Output read from stdout up to 4 MiB. Stderr: first 512 bytes only, logged (never returned to the client).
- Output is passed through `ammonia` (ED10 policy) when HTML; plain text is HTML-escaped.
- Converter errors give `note` = "The converter failed; download the file instead." and empty output.
- The settings path is validated at save time (ED2 `FilesSettings::validate`); the server re-checks it is absolute and exists at start-up, logging a warning otherwise.

Acceptance tests:
1. No converter: `FILES_OFFICE` of a `.docx` fixture gives `html_or_text ""` and the fixed `note`.
2. Fake converter: the test writes `fake_converter.sh` (`#!/bin/sh` that prints `<p>ok</p>` after reading its last argument) into the scratch directory, marks it executable, sets it in settings; response `html_or_text` contains `<p>ok</p>` and `note ""`.
3. The converter receives no inherited environment: the fake script prints `${HOME:-unset}`; the output contains `unset`.
4. The converter receives a copy, not the project file: the fake script prints its last argument; the printed path is under the temp directory, not under the project root.
5. Timeout: a fake converter that sleeps 60 s: the response arrives within 25 s with the failure note and the process is gone (test checks with `kill -0` on the recorded pid).
6. Failure: a converter exiting 3 gives the failure note; the 512-byte stderr cap is applied to logs (test captures the log line and checks its length).
7. HTML sanitising: a converter printing `<script>x</script><p>y</p>` gives output with no `script`.
8. `[M]` pass the project path instead of the copy: test 4 fails. `[M]` drop `env_clear()`: test 3 fails.

Done when: tests pass; `cargo clippy -p dirigent-server -- -D warnings`; gates for `dirigent-server`.

## ED18 Save conflict and reload flow on the server (Haiku; S; wave 6; needs: ED14, ED9)

Creates: `crates/dirigent-server/tests/files_conflict.rs`. Protocol types are not touched here (ED2 owns `overwrite`).
Modifies: `crates/dirigent-server/src/files/save.rs` (ED14 file; this task owns the conflict branch only: adds the `current` body on 409).

Behaviour:
- A 409 from `FILES_SAVE` carries `{ "code": "Conflict", "current": FileVersion }` (no contents, D10).
- Save with `overwrite: true` in the request body (field `overwrite: bool`, `#[serde(default)]`, added to `FilesSaveRequest` in ED2 so the contract change stays in one task) skips the version check and writes; this is the only way the UI can force a write after a conflict.
- Without the field, behaviour is unchanged (ED14 test 4 still passes).

Acceptance tests:
1. Stale save gives 409 with `current` whose `sha256_hex` equals the SHA-256 of the on-disk bytes.
2. The 409 body has no `text` key (asserted by JSON key set).
3. Save with `overwrite: true` after the same stale version writes the new bytes and returns 200 with the new version.
4. Reload flow: after a 409, `FILES_OPEN` returns the on-disk text and a version that a following save accepts.
5. `[M]` return `text` in the 409 body: test 2 fails. `[M]` make `overwrite` skip the temp-file write: test 3 fails (bytes not written).

Done when: tests pass; `cargo clippy -p dirigent-server -- -D warnings`; gates for `dirigent-server`.

## ED19 Search and files integration: index wiring and rebuild on project change (Sonnet; M; wave 6; needs: ED13, ED8, ED16)

Creates: `crates/dirigent-server/src/search/index_map.rs`, `crates/dirigent-server/tests/search_index_wiring.rs`.
Modifies: `crates/dirigent-server/src/search/mod.rs`, `crates/dirigent-server/src/files/roots.rs` (ED13 file; this task adds the index creation on project registration, nothing else).

Behaviour:
- On project registration, an `IndexHandle` is created and a background build starts (`spawn_blocking`). On removal, the index and its `notify` watcher are dropped.
- The index is created lazily on first `SEARCH_*` or `FILES_LIST` call if the registration hook did not run (startup order safety); both paths use the same constructor, so there is one index per root.
- `FILES_LIST` passes `|p| handle.ignored(p)` (ED7) when the index exists.

Acceptance tests:
1. Register project; within 3 s `SEARCH_INDEX_STATUS` reports `files` equal to the number of files and `building false`.
2. Two concurrent first calls to `SEARCH_INDEX_STATUS` for the same project create one index (asserted by a counter under `cfg(test)`).
3. Remove project: the watcher is dropped (asserted by the counter of live watchers under `cfg(test)` returning 0).
4. `FILES_LIST` of a gitignored directory marks its entries `ignored true`.
5. `[M]` create one index per request instead of per root: test 2 fails.

Done when: tests pass; `cargo clippy -p dirigent-server -- -D warnings`; gates for `dirigent-server`.
