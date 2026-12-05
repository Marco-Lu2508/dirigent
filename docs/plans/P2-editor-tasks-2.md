# P2 editor tasks, part 2: files and search (ED6-ED12)

Design: [P2-editor.md](P2-editor.md) (D6-D11), [P2-editor-2.md](P2-editor-2.md) (crates, types, security rules 1-5 and 6-7).
Task files: [tasks-1](P2-editor-tasks-1.md) (ED0-ED5), this one (ED6-ED12), [tasks-3](P2-editor-tasks-3.md) (ED13-ED19),
[tasks-4](P2-editor-tasks-4.md) (ED20-ED26), [tasks-5](P2-editor-tasks-5.md) (ED27-ED30, task table, waves, file ownership).
Rules: as in [tasks-1](P2-editor-tasks-1.md) (rules for every task, corrections, branches).

Crate names: `dirigent-files` (ED6, ED7, ED9, ED10) and `dirigent-search` (ED8, ED11, ED12) are created by the first task that
names them. Neither crate is compiled into the UI. Both depend on `dirigent-types` and are server-side. The
`dirigent-editor` dependency of `dirigent-files` (highlight only, P2-editor-2 section 1) is added in ED14, not here.

## ED6 Path safety and workspace root resolution (Haiku; M; wave 2; needs: ED2)

Creates: `crates/dirigent-files/Cargo.toml`, `crates/dirigent-files/src/{lib,path,root,error}.rs`, `crates/dirigent-files/tests/path.rs`,
`crates/dirigent-files/tests/fixtures/` (created by the test at run time, not committed).
Modifies: `Cargo.toml` (`members` gets `crates/dirigent-files`; `[workspace.dependencies]` gets `dirigent-files` with path and `0.0.1`),
`Cargo.lock`.

Behaviour:
- `WorkspaceRoot::register(path: &Path) -> Result<WorkspaceRoot, FilesError>`: canonicalises once; errors if the path is not a directory.
  The server (ED13) keeps the root under a project identifier; no client-supplied path is ever stored.
- `WorkspaceRoot::resolve(&self, p: &WorkspacePath) -> Result<PathBuf, FilesError>`: joins `p` onto the canonical root, canonicalises the result
  (or, for a not-yet-existing file used by save, its parent), and requires the canonical path to start with the canonical root (`Path::starts_with`
  on components, not string prefix). A symlink whose target lies outside the root gives `PathEscapesRoot`. A symlink inside the root is allowed.
- `FilesError` (`thiserror`): `PathEscapesRoot`, `NotFound`, `NotADirectory`, `NotAFile`, `Io(std::io::ErrorKind)`, `InvalidPath(PathError)`.
  The `Io` variant carries the kind only, never the OS message, so no absolute path leaks.
- Hard links are not checked (P2-editor-2 section 4, documented limitation; Q4).
- No `unwrap`/`expect`. No symlink following in listing (ED7 uses `symlink_metadata`).

Acceptance tests:
1. Setup: a temp root with `dir/a.txt`. `resolve(WorkspacePath::new("dir/a.txt"))` returns a path ending in `dir/a.txt` under the canonical root.
2. Percent-encoded `%2e%2e` in a path: the server decodes the URL before building `WorkspacePath`; `WorkspacePath::new("%2e%2e/x")` is accepted as a literal name (it is not `..`), and `resolve` of it gives `NotFound`, not an escape. The test asserts the literal file name is joined, not parent.
3. Symlink out: setup creates `root/link -> /tmp/<outside dir>/secret.txt` (the test creates the outside dir under the scratch directory). `resolve("link")` gives `PathEscapesRoot`.
4. Symlink in: `root/a -> root/dir/a.txt` resolves to a path under root (no error).
5. Non-directory root: `register` of a file path gives `NotADirectory`.
6. A new file path (`dir/new.txt`, not existing) resolves when its parent exists; with a missing parent it gives `NotFound`.
7. `[M]` replace the `starts_with` on components with a string prefix check: a sibling directory `root-evil` (root named `root`) passes the check and test 3's sibling variant fails. Add the sibling case to test 3 (a symlink to `<scratch>/root-evil/x`): it must give `PathEscapesRoot`; the break makes it pass.
8. `[M]` remove the canonicalise step in `resolve`: test 3 fails.

Done when: tests pass; `just fmt-check`; clippy with `-D warnings` for `dirigent-files`; gates for `dirigent-files`.

## ED7 Directory listing and file kind sniffing (Haiku; M; wave 3; needs: ED6)

Creates: `crates/dirigent-files/src/{list,kind}.rs`, `crates/dirigent-files/tests/list.rs`.
Modifies: `crates/dirigent-files/src/lib.rs` (module lines).

Behaviour:
- `list_dir(root: &WorkspaceRoot, dir: &WorkspacePath) -> Result<Vec<DirEntry>, FilesError>` uses `std::fs::read_dir` on the resolved path,
  `symlink_metadata` per entry (never follows symlinks, so a symlink entry is listed with `is_dir` from its target only when the target is inside root;
  otherwise `is_dir false`, kind `Binary`, `ignored` as computed). Sort: directories first, then names, case-insensitive (`to_lowercase` then byte order).
- `kind_of(path, first_bytes: &[u8], size: u64, ext: &str) -> FileKind`: `TooLarge` when size > 10 MiB (D9 bar); `Image` for `png`, `jpeg`, `gif`, `webp`, `bmp`, `avif`
  by extension and magic bytes agree (mismatch gives `Binary`); `Pdf` for `%PDF-`; `Office` for `docx`, `xlsx`, `pptx`, `doc`, `xls`, `ppt`, `odt`, `ods`, `odp` by extension;
  `Markdown` for `md`, `markdown`; `Text` for a NUL-free first 8 KiB with valid UTF-8 (or UTF-8 BOM); `Binary` otherwise. SVG is `Binary`
  (never previewed inline, D6; download only). Extension match is case-insensitive.
- `ignored` is set from the index module of ED8 when available; in ED7 it is a parameter `ignored: &dyn Fn(&WorkspacePath) -> bool`, default `|_| false` in callers until ED8 merges.
- Hidden entries (name starts with `.`) are listed (file browser shows them); `.git` is listed as a directory but its contents are never walked here.
- Entries with a non-UTF-8 name are skipped and counted; `list_dir` does not fail for them.

Acceptance tests:
1. Setup: `b.txt`, `A.md`, `dir/`, `.hidden`. Listing gives `dir`, then `.hidden`, `A.md`, `b.txt` (case-insensitive, dirs first; `.hidden` sorts by byte order among names: `.` 0x2E precedes letters).
2. Kinds by magic: a PNG header with `.png` gives `Image`; the same bytes with `.jpg` give `Binary`; `%PDF-1.7` with `.pdf` gives `Pdf`; `.svg` with valid SVG text gives `Binary`.
3. Size: a 10 MiB + 1 byte file gives `TooLarge`; exactly 10 MiB with text content gives `Text`.
4. NUL in the first 8 KiB: `Binary`. Invalid UTF-8 (`0xFF` byte, no NUL): `Binary`. A file with UTF-8 BOM and text: `Text`.
5. Symlink to `/etc/hostname` (outside root) in the listing: `is_dir false`, `kind Binary`, and no read of the target content happens (the test checks `kind_of` is not called on it; asserted via a counter under `cfg(test)`).
6. Non-UTF-8 name (created with `OsStr::from_bytes`): skipped, the rest of the listing is returned, and the test asserts the returned count.
7. `[M]` change the sort to case-sensitive: test 1 fails. `[M]` follow symlinks (`metadata` instead of `symlink_metadata`): test 5 fails.

Done when: tests pass; gates for `dirigent-files`.

## ED8 Path index with notify invalidation (Sonnet; L; wave 3; needs: ED6, ED7)

Creates: `crates/dirigent-search/Cargo.toml`, `crates/dirigent-search/src/{lib,index,walk,watch,error}.rs`, `crates/dirigent-search/tests/index.rs`.
Modifies: `Cargo.toml` (`members` gets `crates/dirigent-search`; `[workspace.dependencies]` gets `dirigent-search` path `0.0.1`),
`Cargo.lock`. `dirigent-files` is NOT changed: it must not depend on `dirigent-search` (cycle). The index is passed to ED7's
`ignored` callback by the caller (server, ED13), so the dependency points one way: `dirigent-search` -> `dirigent-files`.

Dependencies (exact pins, ED0 pins apply): `dirigent-types`, `dirigent-files`, `ignore` (`=0.4.34`), `globset` (`=0.4.21`), `notify` (workspace key, 9.0.0),
`notify-debouncer-full` (workspace key, 0.8.0), `thiserror`, `tokio` (workspace key, features `rt`, `macros`), `tracing`.

Behaviour:
- `PathIndex` per workspace root: `Box<str>` relative paths, basename offset `u32`, `size: u64` per file, sorted by path. Built by `build(root: &WorkspaceRoot) -> PathIndex`
  inside `tokio::task::spawn_blocking`, with `ignore::WalkBuilder` configured: `standard_filters(true)` (`.gitignore`, `.ignore`, global ignore), `hidden(true)` (skip hidden),
  `follow_links(false)`, `require_git(false)`, skips `.git/`. Binary files are flagged by extension list at index time (`ext` in the list of
  `png jpg jpeg gif webp bmp avif pdf zip gz tar 7z exe dll so dylib wasm mp3 mp4 mov woff woff2 ttf otf` matched case-insensitively) and skipped by content search.
- `IndexHandle` keeps `Arc<RwLock<PathIndex>>`, a `building: AtomicBool`, `built_at_ms`. `status() -> IndexStatus`. `rebuild()` starts a new build and swaps the index
  atomically when done (readers see the old index until then).
- `watch`: `notify-debouncer-full` with 500 ms debounce on the root; any event marks the index stale and triggers a rebuild at most once per 2 s.
  Events inside `.git/` are ignored.
- `IndexHandle::ignored(&self, p: &WorkspacePath) -> bool`: true when `p` was skipped by the walk because of `.gitignore`/`.ignore` rules
  or hidden-name filtering. The walk records skipped paths during the build in a `HashSet<Box<str>>` of skipped entries (directories skipped
  as a whole are recorded as the directory path and the check is a prefix match on path components). ED13 passes `|p| handle.ignored(p)` to ED7.
- No symlink following anywhere (index, watch and ED7 agree).
- Errors: `IndexError` (`thiserror`) wraps walk errors per entry; a failing entry is logged by `tracing` (path not logged, only count) and skipped.

Acceptance tests:
1. Setup: temp root with `a.txt`, `src/lib.rs`, `.gitignore` containing `target/`, `target/x.o`, `.env`, `.git/config`. `build` gives exactly `["a.txt", "src/lib.rs"]`: `.gitignore` and `.env` are hidden, `target/x.o` is gitignored, `.git/config` is skipped. `handle.ignored("target/x.o")` is true.
2. Basename offset: `src/lib.rs` has basename offset 4.
3. Symlink to a directory outside root: not in the index, the walk does not descend.
4. Binary extension: `img.png` (created as text bytes) is in the index with the binary flag and excluded from the content-search iterator (`iter_text()` does not yield it).
5. Watch: after `build`, create `new.txt` in root; within 3 s `status().files` increases by one (test sleeps in 100 ms steps, up to 3 s).
6. Atomic swap: a reader holding the old `Arc` sees the old file count after `rebuild()` starts but before it finishes (asserted by a barrier hook under `cfg(test)`).
7. Performance smoke: 100,000 synthetic paths (created by the test in a scratch tree with 100 directories of 1,000 empty files, creation time excluded) build in under 30 s in a debug run (assert `< 30 s`; ED29 measures ED-B3/ED-B4 inputs).
8. `[M]` set `follow_links(true)`: test 3 fails. `[M]` drop the `.git/` skip: test 1 fails (`.git/config` appears).

Done when: tests pass; gates for `dirigent-search` and `dirigent-files`; `cargo deny check licenses` (new pins only).

## ED9 File read, large-file guard and atomic save (Sonnet; L; wave 3; needs: ED6, ED7)

Creates: `crates/dirigent-files/src/{read,save,atomic}.rs`, `crates/dirigent-files/tests/{read,save}.rs`.
Modifies: `crates/dirigent-files/src/lib.rs` (module lines), `crates/dirigent-files/Cargo.toml` (adds `sha2` pinned to the workspace version, `rand` not used: the temp name comes from the process id and a counter, see below).

Behaviour:
- `read_text(root, path) -> Result<OpenedText, FilesError>` where `OpenedText { text: String, version: FileVersion, line_ending: LineEnding, bom: bool }`.
  Runs in `spawn_blocking` for files above 1 MiB (AGENTS.md; P2-editor-2 section 4). Files whose `FileKind` (ED7) is not `Text`/`Markdown` give
  `FilesError::NotText`. Size above 10 MiB gives `FilesError::TooLarge { size }` (D9; the browser then offers the read-only chunked view, out of P2 scope for this task).
- `FileVersion { size, modified_ms, sha256_hex }`: SHA-256 over the file bytes, computed in the same read (no second pass).
- `read_range(root, path, offset, len) -> Result<Vec<u8>, FilesError>` for the preview and chunk paths, `len` capped at 1 MiB.
- `save_text(root, path, text, expected: &FileVersion, line_ending) -> Result<FileVersion, FilesError>`:
  1. `stat` current file; if `size`, `modified_ms` or the SHA-256 differ from `expected` it returns `FilesError::Conflict { current: FileVersion }`. A missing file with `expected.size == 0` and empty hash of `""` is a valid create.
  2. Encode: convert `\n` to the chosen `line_ending`, prepend the BOM bytes if the original had one (the caller passes `bom` via `OpenedText`; the signature carries `bom: bool` too).
  3. Write `path.tmp.<pid>.<counter>` in the same directory with `create_new(true)`, `write_all`, `sync_all`, copy permissions from the original (`set_permissions`), then `rename` over the target.
  4. On any error after the temp file exists, remove the temp file and return the error; a failed rename deletes the temp file (P2-editor-2 section 4).
- The temp file name is `.<name>.tmp.<pid>.<counter>` (hidden, so the index skips it; ED8 ignores hidden).
- `FilesError::Conflict` carries the current version only, never the file contents.
- No `tokio::fs` on the hot path; `std::fs` inside `spawn_blocking`.

Acceptance tests:
1. Round trip: write `"a\nb\n"` to a new file (`expected` = empty version with size 0 and the SHA-256 of `""`), then `read_text` gives `text == "a\nb\n"`, `line_ending Lf`, `bom false`, and the version equals the version returned by `save_text`.
2. CRLF: `save_text` with `text "a\nb\n"` and `Crlf` writes `"a\r\nb\r\n"` on disk (byte check).
3. BOM preserved: `read_text` of `"\u{feff}x"` gives `bom true`; `save_text` with `bom true` writes the three BOM bytes first.
4. Conflict: the file is changed on disk after `read_text` (same size, different content): `save_text` returns `Conflict` and the file bytes are unchanged; no temp file remains in the directory (test lists the directory).
5. Mode preserved: on Unix, a file with mode `0o640` keeps `0o640` after save (test checks `permissions().mode() & 0o777`).
6. Rename failure: the target is a directory named like the file: `save_text` returns `Io` and no `.tmp.` file remains.
7. Large file: a 10 MiB + 1 byte text file gives `TooLarge { size }` with the exact size; a 2 MiB text file reads in `spawn_blocking` (asserted by the test calling it inside a current-thread runtime with a timeout of 2 s; the test is not a timing benchmark).
8. `[M]` remove the version comparison in `save_text`: test 4 fails (the write goes through). `[M]` write directly to the target (no temp + rename): test 4 with a forced write error leaves the target truncated; the test asserts the target bytes are unchanged, so it fails.

Done when: tests pass; `just fmt-check`; clippy `-D warnings` for `dirigent-files`; gates for `dirigent-files`.

## ED10 Markdown rendering with sanitising (Sonnet; M; wave 3; needs: ED6, ED7)

Creates: `crates/dirigent-files/src/markdown.rs`, `crates/dirigent-files/tests/markdown.rs`, `crates/dirigent-files/tests/fixtures/markdown/*.md`.
Modifies: `crates/dirigent-files/src/lib.rs`, `crates/dirigent-files/Cargo.toml` (adds `pulldown-cmark` as `pulldown-cmark.workspace = true`, `ammonia` (ED0 pin)).

Behaviour:
- `render_markdown(src: &str) -> String`: `pulldown_cmark::Parser::new_ext` with tables, strikethrough, task lists, footnotes; `Event::Html` and `Event::InlineHtml` are **dropped** (raw HTML disabled, P2-editor-2 security rule 1); `push_html` output then passes through `ammonia::Builder`.
- `ammonia` policy: tags allowed are the default set minus `script`, `style`, `iframe`, `object`, `embed`, `form`, `input`; attributes allowed on `a`: `href`, `title`; on `img`: `src`, `alt`, `title`, `width`, `height`; `link_rel` `noopener noreferrer`.
  URL schemes allowed: `http`, `https`, `mailto`, relative. `javascript:` and `data:` are removed. Images with `src` not relative or http(s) are removed (no remote fetching is performed by the browser: the UI sets `referrerpolicy="no-referrer"` in ED23).
- No event attributes (`on*`) survive (ammonia default).
- Output length limit: the input is truncated at 2 MiB before rendering with a trailing note paragraph `(preview truncated)`.

Acceptance tests:
1. `# Title` gives `<h1>Title</h1>` (exact output, trailing newline as pulldown-cmark emits).
2. Raw script: input `<script>alert(1)</script>` gives output that contains no `<script` and no `</script` (the raw HTML event is dropped; the text between the tags is plain text in the Markdown paragraph and is escaped by pulldown-cmark, so `alert(1)` may appear as escaped text but never as a tag).
3. Event handler: `<img src=x onerror=alert(1)>` (raw HTML) gives output with no `onerror`.
4. Link: `[x](javascript:alert(1))` gives `<a>x</a>` (href removed) or `<a>` without `href`; assert no `javascript:` substring.
5. Image: `![a](data:image/svg+xml;base64,PHN2Zz4=)` gives output with no `data:` substring.
6. Table and task list render: `| a | b |` table gives `<table>`; `- [x] done` gives a checked `input type="checkbox"` (checkbox is allowed by the policy in `input` only when `type=checkbox`; test asserts a checkbox exists, confirming the policy keeps it; if the ammonia policy removes `input`, the test asserts `[x]` marker text instead and the commit body states which).
7. Truncation: a 3 MiB input gives output with `(preview truncated)`.
8. `[M]` allow `Event::Html` through (remove the drop): test 2 and test 3 fail. `[M]` allow `javascript:` URLs in ammonia: test 4 fails.

Done when: tests pass; gates for `dirigent-files`; `cargo deny check licenses` (new pins).

## ED11 Fuzzy scorer (own scorer per ED0 decision; Sonnet; M; wave 3; needs: ED0, ED8)

Creates: `crates/dirigent-search/src/fuzzy.rs`, `crates/dirigent-search/tests/fuzzy.rs`, `crates/dirigent-search/tests/fixtures/fuzzy/paths.txt` (200 hand-written paths).
Modifies: `crates/dirigent-search/src/lib.rs` (module line). If the ED0 scorer table chose an external crate, this task instead adds that crate
as a pin (exact version) and wraps it; the behaviour and tests below stay the same. Name the choice in the commit body.

Behaviour (own scorer, D7, about 200 lines):
- `score(query: &str, path: &str, basename_offset: usize) -> Option<FileMatch-like (score: u32, ranges: Vec<(u32, u32)>)>`; `None` when `query` is not a case-insensitive subsequence of `path`.
- Query is split on whitespace into tokens; each token must match as a subsequence in order; the total score is the sum of token scores.
- Scoring per matched character: base 16; +8 when the character follows a separator (`/`, `\`, `_`, `-`, `.`, space) or is at index 0 or a camelCase boundary; +6 when it extends a consecutive run; a match inside the basename (index >= `basename_offset`) gets +12 per character; an exact basename equality +64; penalty `-1` per skipped character before the first match (capped at 20).
- Ranges: contiguous matched character indices are merged into `(start, end)` char offsets (end exclusive).
- Case-insensitive via `to_lowercase` per char; no Unicode normalisation.
- Top-N selection in `rank(query, paths: &[(path, basename_offset)], limit) -> Vec<FileMatch>`: sort by score descending, then by path length ascending, then path lexicographically; `limit` capped at 100.
- Empty query returns the first `limit` paths in index order with score 0 and no ranges.

Acceptance tests:
1. `score("lib", "src/lib.rs", 4)` is `Some`; ranges `[(4,7)]`. `score("lib", "src/cli.rs", 4)` is `None`.
2. Basename beats directory: for query `main` over `src/main/a.rs` and `main.rs`, `rank` puts `main.rs` first (exact prefix basename bonus).
3. Word boundary: `score("ff", "file_finder.rs", 0)` scores higher than `score("ff", "stuffed.rs", 0)`.
4. Consecutive run: `score("abc", "abc_x", 0)` scores higher than `score("abc", "a_b_c", 0)`.
5. Fixture ranking: for 20 queries in `tests/fixtures/fuzzy/paths.txt` expectations are written as literal top-3 lists (asserted exactly).
6. Limit: `rank` with `limit 500` returns 100 results at most.
7. Empty query gives the first `limit` paths in order with `score 0`.
8. `[M]` drop the basename bonus: test 2 fails. `[M]` remove the sort tie-break on path length: test 5 fails on at least one query (the fixture has a tie designed in).

Done when: tests pass; gates for `dirigent-search`.

## ED12 Content search with budget, cancellation and batches (Sonnet; L; wave 4; needs: ED8, ED9, ED11)

Creates: `crates/dirigent-search/src/{content,budget,cancel}.rs`, `crates/dirigent-search/tests/content.rs`, `crates/dirigent-search/tests/fixtures/content/*` (created by the test, not committed).
Modifies: `crates/dirigent-search/src/lib.rs`, `crates/dirigent-search/Cargo.toml` (adds `regex` workspace key, pinned `=1.13.2` from ED0; `dirigent-files` for `read_range`/binary check).

Behaviour:
- `search_content(index: &IndexHandle, root: &WorkspaceRoot, query: &str, opts: &SearchOptions, cancel: &CancelToken, sink: &dyn Fn(SearchEvent)) -> ()`.
  Iterates `index.iter_text()` (ED8) in index order. Per file: size cap `opts.max_file_bytes` (default 2 MiB; larger files skipped with no event),
  NUL check in the first 8 KiB (binary skipped), read via ED9 `read_range`.
- Matching: `regex::RegexBuilder` built once with `case_insensitive(!case_sensitive)`; literal queries are escaped via `regex::escape` when `opts.regex == false`;
  `whole_word` wraps with `\b`. Compile error sends `SearchEvent::Failed { message }` (message is the regex error text, no path).
- Batches of 100 `ContentMatch` (`path`, 1-based `line`, 1-based char `col`, `preview` the line trimmed to 200 chars, `ranges` char offsets inside the preview);
  `Progress { scanned, total }` every 500 files; `Done { truncated, elapsed_ms }` at the end.
- Budget: at `opts.max_results` matches the walk stops and `Done { truncated: true }` is sent.
- `CancelToken` is an `Arc<AtomicBool>`; checked per file and per 1,000 lines. A cancelled search sends `Done { truncated: true }` and no further batches.
- The search runs in `spawn_blocking`; the caller (ED16) forwards events to the WebSocket hub.
- Regex size limit `RegexBuilder::size_limit(10 MiB)` and `dfa_size_limit` so a pathological pattern fails with `Failed`.

Acceptance tests:
1. Setup: 3 files, one with `foo` on lines 2 and 5, one binary (NUL), one 3 MiB file with `foo`. Literal `foo`: batches contain exactly 2 matches for the first file with `line 2` and `line 5`, none from the binary, none from the large file; `Done { truncated: false }`.
2. Case: `FOO` with `case_sensitive false` matches the same lines; with `case_sensitive true` gives zero matches.
3. Whole word: `foo` in `foobar foo` gives 1 match at `col 8`.
4. Regex: `fo+` with `regex true` matches; the same string literal with `regex false` matches only the literal `fo+`.
5. Invalid regex `(` with `regex true`: exactly one `Failed` event, `Done` absent.
6. Budget: a file with 500 matches and `max_results 100`: exactly 100 matches total, `Done { truncated: true }`.
7. Cancel: cancel after the first batch (sink cancels in its callback); no batch after the cancelling one and `Done { truncated: true }`.
8. Performance smoke: 20,000 small files (200 bytes each, one match each in a scratch tree created by the test) produce a first batch within 3 s in a debug run (assert `< 3 s`; ED29 measures ED-B4 at 100,000 files).
9. `[M]` drop the NUL check: test 1 fails (binary file yields matches). `[M]` skip the cancel check per file: test 7 fails.

Done when: tests pass; gates for `dirigent-search`; `cargo deny check licenses`.

