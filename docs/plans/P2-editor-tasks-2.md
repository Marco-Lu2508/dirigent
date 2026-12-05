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
