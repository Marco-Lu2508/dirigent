# P2 git tasks, part 1: rules, contract, diff and merge engine

Design: [P2-git.md](P2-git.md) (decisions D1-D15), [P2-git-2.md](P2-git-2.md) (modules, routes), [P2-git-3.md](P2-git-3.md)
(types and bodies), [P2-git-4.md](P2-git-4.md) (server, UI, security, performance). Task files: this one (GIT0-GIT4),
[tasks-2](P2-git-tasks-2.md) (GIT5-GIT7), [tasks-3](P2-git-tasks-3.md) (GIT8-GIT11), [tasks-4](P2-git-tasks-4.md)
(GIT12-GIT17), [tasks-5](P2-git-tasks-5.md) (GIT18-GIT24, server), [tasks-6](P2-git-tasks-6.md) (GIT25-GIT29, UI),
[tasks-7](P2-git-tasks-7.md) (GIT30-GIT32, UI), [tasks-8](P2-git-tasks-8.md) (GIT33-GIT35, task table, waves, file ownership).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the builder brief (`/opt/data/projects/BUILDER-BRIEF.md`: environment prefix, batch mode,
  scratch directory `/opt/data/cache/scratch/<task-id>/`, mutation runs, gates). Branch `feat/ENG-0<n>-<slug>` (ENG-02 git, ENG-03 diff,
  ENG-04 merge), Conventional Commit naming the task, for example `feat(git): status parser (P2-GIT6)`.
- Contract names are those of [P2-git-3.md](P2-git-3.md) and [P2-git-2.md](P2-git-2.md) section 3; shared crates change only in GIT0.
- Tests never use the network or the user's git configuration: every test process runs git with `GIT_CONFIG_GLOBAL=/dev/null`,
  `GIT_CONFIG_SYSTEM=/dev/null`, fixed `GIT_AUTHOR_*`/`GIT_COMMITTER_*` dates and identity (the `testkit` does this). Fixtures are written
  by the test, never copied from a real repository. Tests that need `git` skip with a printed reason only when `git --version` fails
  AND `DIRIGENT_REQUIRE_GIT` is unset; CI sets it, so a missing git fails CI.
- Each acceptance test below names setup, action and exact expectation. **Mutation test:** a numbered test marked `[M]` states the
  deliberate break; the builder applies it once, sees the test fail, restores, and says so in the final answer.
- Source files stay under 300 lines, one write call under 200 lines, no `unwrap`/`expect` outside tests, every public item documented.
- Models: Haiku unless the task says Sonnet. Sizes: S up to 300 changed lines, M up to 700, L up to 1,200; none exceeds 1,500.
- A task that needs a file it does not own stops and reports; it never edits it.
- Codeg is a behavioural reference. Every function here is specified from observed behaviour and git probes, not from Codeg's code. A builder who nevertheless translates a piece of Codeg code (for
  example the worktree pointer logic of `git_repo.rs`) starts that file with the header of [../../AGENTS.md](../../AGENTS.md) ("Derived from Codeg (Apache-2.0)...") and the task's commit
  body says so; `THIRD_PARTY_NOTICES.md` already lists Codeg, so no new section is needed.

## GIT0 Contract additions (lands first; Sonnet; L; wave 0; needs: none)

Creates: `crates/dirigent-types/src/{diff,merge,git}.rs`, `crates/dirigent-types/tests/p2_git.rs`, `crates/dirigent-types/tests/golden_git/*.json` (one file per type listed in test 2),
`crates/dirigent-protocol/src/api/git.rs`, `crates/dirigent-protocol/src/routes/git.rs`.
Modifies: `crates/dirigent-types/src/{lib,global,settings,settings_patch}.rs`, `crates/dirigent-protocol/src/{api,routes}.rs`, `crates/dirigent-ui/src/state.rs` (one arm
`GlobalEvent::Git(_) => {}` in `apply_global`, so the UI still compiles; GIT25 replaces it), `docs/ARCHITECTURE.md` (rows for `dirigent-diff` and `dirigent-git`; the section 1 line "git (gix, git CLI
fallback)" becomes "git (git CLI)"; the section 2 `dirigent-git` row text becomes "Git operations through the git CLI, change watcher, fixture repositories; diff and merge algorithms live in
`dirigent-diff`"), `Cargo.lock` (cargo regenerates).
The two new crates are **not** created here (task GIT0b does that in parallel, wave 0), so this task builds with `-p dirigent-types -p dirigent-protocol -p dirigent-ui` only.

Behaviour: implement exactly the types of [P2-git-3.md](P2-git-3.md) section 5 (all serde attributes as written, `Default` for `GitSettings` and `DiffViewMode`; `DiffScope` and `BlobRev` have no default),
the bodies of section 6, the 42 route constants of [P2-git-2.md](P2-git-2.md) section 4 (a doc comment per constant naming body and response, path `/api/v1/<path of the table>`), re-exports at the crate
roots, `ALL` in `routes.rs` extended and its length assertion changed from 95 to 137, `Settings.git`, the `validate` ranges of part 3 section 5.3, `GlobalEvent::Git(GitEvent)` appended last.

Acceptance tests:

1. Every type of sections 5 and 6 round-trips through `serde_json` (`p2_git.rs`, one `round_trip` call per type with a hand-built value).
2. Golden files: for `FileDiff` (one hunk, one rename), `DiffFiles`, `MergeModel` (one chunk of each `ChunkKind`), `ChunkChoice` (every variant), `ConflictModel` (with model, and whole-file), `RepoStatus`,
   `GitEvent::Changed`, `DiffScope` (every variant), `BlobRev` (every variant), `GitSettings`, `RepoRef` (both), `GitCommitRequest`: the bytes of `to_string_pretty` equal the committed file (2-space indent, declaration order).
3. Compatibility: `Settings` JSON without a `git` key decodes with `GitSettings::default()`; `Settings::default()` serialises with a `git` section; the P0 and P1 golden files still pass unchanged (`cargo test -p dirigent-types`).
4. `Settings::validate` rejects `context_lines: 21`, instructions of 2,001 characters and an author email `a<b>@c`, and accepts the defaults and the boundary values 0 and 20.
5. Routes: `routes_are_unique_and_versioned` passes with 137 entries; every `GIT_*` constant starts with `/api/v1/git/`; a test lists the 42 constants and checks that each appears in `ALL`.
6. `cargo check -p dirigent-types --target wasm32-unknown-unknown` and `cargo check -p dirigent-ui` succeed.
7. `[M]` change `#[serde(rename_all = "snake_case")]` of `ChunkKind` to `camelCase`: test 2 fails. Remove `#[serde(default)]` from `Settings.git`: test 3 fails.

Done when: tests 1-7 pass; `just fmt-check`, clippy for `dirigent-types dirigent-protocol dirigent-ui` (wasm clippy for the UI) and tests for the same crates pass.

## GIT0b Crate shells for `dirigent-diff` and `dirigent-git` (Haiku; S; wave 0; needs: none)

Creates: `crates/dirigent-diff/Cargo.toml`, `crates/dirigent-diff/src/{lib,lines,build,patch,words,layout,merge3,compose}.rs`, `crates/dirigent-git/Cargo.toml`,
`crates/dirigent-git/src/{lib,error,config,runner,paths,repo,status,diff,stage,commit,branch,stash,worktree,operation,conflict,message,watch}.rs`, `crates/dirigent-git/src/testkit/mod.rs`.
Modifies: `Cargo.toml` (members `crates/dirigent-diff`, `crates/dirigent-git`; `[workspace.dependencies]` lines `dirigent-diff` and `dirigent-git` with path and version `0.0.1`), `Cargo.lock` (cargo regenerates).
Behaviour: every file is an empty module holding only its `//!` documentation, **except** `lib.rs` (declares all modules, `#![doc]`, `pub mod testkit` under `#[cfg(feature = "testkit")]`),
`error.rs` (`GitError` exactly as in [P2-git-2.md](P2-git-2.md) section 3.2 plus `impl GitError { pub fn is_conflict(&self) -> bool }`), `config.rs` (`GitConfig` and `impl Default for GitConfig`, values of part 2 including `home` and `max_concurrent`),
`runner.rs` (only the `GitRunner` type with `new`, `config` and `set_policy`, no process code) and `operation.rs` (the two structs `OperationResult { completed, conflicts: Vec<String>, message }` and `MergeSpec { rev, no_ff, squash }`, complete).
Types the dirigent-git modules need from `dirigent-types` arrive with GIT0; the shells do not mention them, so the two tasks run in parallel. `dirigent-diff/Cargo.toml` depends on `dirigent-types`, `similar`, `thiserror`, with dev-dependencies `serde_json`, `tempfile`.
`dirigent-git/Cargo.toml` depends on `dirigent-types`, `dirigent-diff`, `tokio` (features `process`, `time`, `sync`, `io-util`, `rt`, `macros`), `tokio-util`, `thiserror`, `notify`, `notify-debouncer-full`, `sha2`, `base64`, `tracing`,
`rustix` (workspace key, feature `process`), optional `tempfile` behind `[features] default = []`, `testkit = ["dep:tempfile"]`; dev-dependencies `tempfile`, `serde_json`; tests run with `--features testkit`.
Acceptance tests:

1. `cargo check -p dirigent-diff -p dirigent-git --all-targets --features dirigent-git/testkit` succeeds.
2. `cargo check -p dirigent-diff --target wasm32-unknown-unknown` succeeds, and `cargo tree -p dirigent-diff` lists no `tokio`.
3. `GitConfig::default()` has the documented values (one assertion per field); `GitError::is_conflict` is true only for `Conflict`.
4. `cargo clippy -p dirigent-diff -p dirigent-git --all-targets -- -D warnings` passes (no `missing_docs`, every module documented).
5. `[M]` add `tokio` to `dirigent-diff`'s dependencies: test 2's tree check fails.
Done when: the four tests pass; `just fmt-check`; `cargo deny check` is not required (no new external crate).

## GIT1 Text diff builder and line helpers (Haiku; S; wave 1; needs GIT0, GIT0b)

Creates: `crates/dirigent-diff/tests/build.rs`. Modifies: `crates/dirigent-diff/src/{lines,build}.rs` (shells of GIT0b).
Behaviour: `split_lines`, `join_lines`, `DiffOptions`, `diff_texts`, `diff_texts_with_timeout` (`#[cfg(not(target_arch = "wasm32"))]`) per
[P2-git-2.md](P2-git-2.md) section 3.1. `diff_texts` uses `similar::TextDiff::from_lines` and `grouped_ops(context)`; hunks get ids 0..n, 1-based
line numbers, `old_start` of a pure insertion is the line before (git convention: `@@ -3,0 +4,2 @@` has `old_start 3`, `old_lines 0`); equal texts
give `hunks: []`; `FileStatus` of `diff_texts` is `Added` when `old` is empty and `new` is not, `Deleted` for the reverse, else `Modified`; `binary: false`; `token` is the empty string;
`additions`/`deletions` are counted from the lines; a line without trailing newline at the end of its side gets `no_newline: true`;
`ignore_whitespace` compares lines after collapsing runs of spaces and tabs and trimming (display text stays original). No timeout is ever set
by `diff_texts`.
Acceptance tests:

1. `split_lines("a\nb")` is `["a\n","b"]`; `split_lines("")` is `[]`; `join_lines(&split_lines(x)) == x` for 50 generated strings incl. CRLF.
2. `diff_texts("a\nb\nc\n","a\nB\nc\n",..)` gives one hunk, `old_start 1, old_lines 3, new_start 1, new_lines 3`, lines `[ctx a, - b, + B, ctx c]`, `additions 1, deletions 1`.
3. Pure insertion at top: `old_start 0, old_lines 0`. Equal texts: no hunks. A 10,000-line text with 40 separated edits and context 3 gives 40 hunks.
4. Last line without newline on the new side only: `no_newline` true on that added line and false on the removed one.
5. Parity with git: for 30 generated pairs written to a temp repo, `git diff --no-index -U3` hunk headers (`@@ -a,b +c,d @@` list) equal ours (skips when git is absent without `DIRIGENT_REQUIRE_GIT`).
6. `ignore_whitespace: true` on `"a  b\n"` vs `"a b\n"` gives no hunks.
7. `[M]` change `grouped_ops(context)` to `grouped_ops(context + 1)`: test 2 or 5 fails.
Done when: tests pass; `cargo check -p dirigent-diff --target wasm32-unknown-unknown`; gates for `dirigent-diff`. The UI's own `diff.rs` is untouched (GIT26 removes it).

## GIT2 Unified patch parser and hunk patch builder (Haiku; M; wave 1; needs GIT0, GIT0b)

Creates: `crates/dirigent-diff/tests/patch.rs`, `crates/dirigent-diff/tests/fixtures/patches/*.patch` (hand-written, one per case in test 2).
Modifies: `crates/dirigent-diff/src/patch.rs` (shell of GIT0b).
Behaviour (`parse_patch`, `hunk_patch`, `PatchLimits`, `ParsedPatch`, `PatchError`, signatures in [P2-git-2.md](P2-git-2.md) 3.1): input is the
output of `git diff --no-color --no-ext-diff --no-textconv -M` (with `core.quotePath=false`). Per file block starting `diff --git a/<p> b/<p>`: read
`old mode`/`new mode`, `new file mode` (status Added), `deleted file mode` (Deleted), `similarity index N%`, `rename from`/`rename to` (Renamed,
`old_path`), `copy from/to` (Copied), `Binary files ... differ` and `GIT binary patch` (`binary: true`, no hunks), `Subproject commit` lines
(`submodule: true`), then `--- `/`+++ ` headers and hunks `@@ -a[,b] +c[,d] @@ heading`. Paths: strip the `a/`/`b/` prefixes; a path in
double quotes is C-unquoted (`\t`, `\n`, `\\`, `\"`, octal `\ooo`). When both `diff --git` names are needed to find a path with spaces and no
`---` header exists (rename without edits), split on ` b/` taking the unique split where both halves match the `rename from/to` lines.
Lines: `' '` context, `+` added, `-` removed, `\ No newline at end of file` sets `no_newline` on the previous line. `old_no`/`new_no`
are computed from the hunk start. Hunk ids are 0..n per file. `additions`/`deletions` counted. Limits: files beyond `max_files` are dropped and
`truncated` set; lines beyond `max_lines` in total end the current file with `FileDiff.truncated = true` and stop parsing. The `token` of each file is left
empty (the server fills it). A malformed hunk header gives `PatchError::Malformed { line }` (1-based line of the patch); the parser never panics
on any input (no indexing without bounds checks, no `unwrap`).
`hunk_patch(file, ids)`: emits `diff --git a/<old> b/<new>`, mode/rename lines **only when status is not Modified** (a renamed file's
partial staging keeps `rename from/to`), `--- a/<old>`/`+++ b/<new>` (`/dev/null` for Added/Deleted), then the chosen hunks in id order; each `@@` header's
counts are recomputed from the lines, starts are kept (the server applies with `--recount`); `no_newline` lines emit the `\ No newline` marker. Unknown id:
`UnknownHunk(id)`; `binary` file: `NotText`; empty `ids`: `UnknownHunk(u32::MAX)`.
Acceptance tests:

1. Round trip against git: a temp repo with 12 changes (modify, add, delete, rename 100%, rename with edit, mode change, binary, empty file add, file with spaces, file with a
   tab in the name, CRLF file, no-newline-at-EOF) -> `git diff` -> `parse_patch` -> list of `(path, old_path, status, additions, deletions)` equals
   the list from `git diff --numstat -z --raw -z` (skips without git unless `DIRIGENT_REQUIRE_GIT`).
2. One fixture patch per oddity (quoted path, copy, `GIT binary patch`, submodule bump, two hunks with headings, no-newline both sides): expected `FileDiff` fields asserted literally.
3. `hunk_patch(file, &[1])` of a 3-hunk file applied with `git apply --cached --recount` to a temp repo stages exactly that hunk: `git diff --cached` equals the hunk, `git diff` still has the other two.
4. Robustness: 200 truncated prefixes of the fixtures and 200 byte-mutated copies (seeded splitmix, one random byte replaced) never panic; each returns `Ok` or `Err`.
5. Limits: a patch with 6,000 files and `max_files 5000` gives 5000 files, `truncated`; a single file of 60,000 lines with `max_lines 50000` gives `FileDiff.truncated` and 50,000 lines or fewer.
6. `UnknownHunk` for id 9; `NotText` for a binary file.
7. `[M]` skip the `\ No newline` handling: test 1 (CRLF/no-newline case) or 3 fails. `[M]` drop the quoted-path unquoting: test 2 fails.
Done when: tests pass, wasm32 check, `dirigent-diff` gates.

## GIT3 Word spans and row layout (Haiku; M; wave 1; needs GIT0, GIT0b)

Creates: `crates/dirigent-diff/tests/layout.rs`. Modifies: `crates/dirigent-diff/src/{words,layout}.rs` (shells of GIT0b).
Behaviour: `word_spans(old, new)`: `similar::TextDiff::from_words(old, new)` (no timeout), collect `Delete` ranges as spans in `old` and `Insert` ranges
as spans in `new`, byte offsets via cumulative token lengths, merged when adjacent, empty when either input is longer than `WORD_DIFF_MAX_BYTES = 2000`
or equal. `paired`, `row_count`, `window_rows`, `RowView`, `Cell` as in part 2 section 3.1. Inline mode rows: one `HunkHeader` per hunk (text `@@ -a,b +c,d @@ heading`), then
one row per line; word spans are attached only to a `Removed` line and the `Added` line it pairs with (pairing per hunk by `paired`), only when `word_diff`.
Split mode: context lines appear in both cells; a removed run and the following added run are aligned row by row (`paired`), leftovers have `None` on the other side.
`row_count(file, mode)` equals the length `window_rows(file, mode, 0, usize::MAX, false)` would have, computed without building rows (O(hunks)). `window_rows` never allocates more than
`count` rows; `first` past the end gives `[]`.
Acceptance tests:

1. `word_spans("let x = 1;","let y = 1;")` marks `x` in old (`start 4,end 5`) and `y` in new; offsets are on char boundaries for `"é a"` vs `"é b"`.
2. A 2,001-byte line gives `([], [])`; equal lines too.
3. Split rows for a hunk with 2 removed and 3 added: 3 rows, third has `left: None`. Inline rows for the same hunk: 1 header + 5 lines.
4. `row_count` equals `window_rows(.., 0, usize::MAX, false).len()` for 20 generated diffs in both modes.
5. `window_rows(file, Inline, 5000, 80, true)` on a 10,000-line diff returns exactly 80 rows, each `text` equal to the source line, and runs in under 50 ms in a release-less test run (assert `< 500 ms` to stay stable; the bench measures the real number).
6. Pairing: removed `foo(a)` / added `foo(b)` gets spans on `a`/`b` only; a pure addition gets none.
7. `[M]` make `paired` pair removed run i with added run i+1: test 3 or 6 fails.
Done when: tests pass, wasm32 check, gates.

## GIT4 Three-way merge engine and composer (Sonnet; L; wave 1; needs GIT0, GIT0b)

Creates: `crates/dirigent-diff/tests/{merge3,compose,merge_git}.rs`, `crates/dirigent-diff/tests/fixtures/merge/*.txt` (triples named `<case>.base|ours|theirs`).
Modifies: `crates/dirigent-diff/src/{merge3,compose}.rs` (shells of GIT0b).
Behaviour: `merge3` exactly as the algorithm paragraph of [P2-git-2.md](P2-git-2.md) 3.1 (Myers via `similar::capture_diff_slices(Algorithm::Myers, &[&str], &[&str])` on `split_lines`
output; conflicts when ranges overlap or touch; identical changes are `Both`); `MergeError::TooLarge` when any side exceeds `opts.max_lines`; `Binary` when any input contains NUL in its first 8 KiB.
`compose(model, choices)`: `choices.len()` may be shorter than the chunk count (missing = `Auto`); text is the concatenation of each chunk's chosen lines; `Conflict` with `Auto` contributes the git-style
marker block `<<<<<<< ours\n..=======\n..>>>>>>> theirs\n` and is listed in `unresolved`; every other choice resolves the chunk (a `Custom` text is split with `split_lines`);
choosing `Ours` on a `Stable` chunk yields the base lines (storage rule of part 3 5.2); `spans` give each chunk's line range in the result (0-based, end exclusive). `default_choices` is `vec![Auto; n]`.
`conflict_markers(model, labels)` composes with every conflict unresolved and the given labels. A missing final newline on the last line of a side is preserved by construction (lines keep terminators);
when a chosen side ends without a newline and another chunk follows, no newline is invented.
Acceptance tests:

1. Hand cases (fixture triples): non-overlapping edits merge to `[Stable, OursOnly, Stable, TheirsOnly, Stable]`; adjacent edits conflict; same insertion both sides is `Both`; deletion vs edit conflicts; both delete the same line is `Both`; empty base; base only; CRLF files; no trailing newline; one side identical to base.
2. `compose` with `default_choices` on a conflict-free model equals `git merge-file -p` output byte for byte on all clean fixture triples.
3. Differential test `merge_git.rs`: 300 generated triples (seeded splitmix: base of 5-40 lines from a 12-word vocabulary, each side 0-6 random line edits/inserts/deletes): for each, `merge3` conflict count > 0 iff `git merge-file -p` exits non-zero, and when 0 the `compose` text equals git's. Any disagreement prints seed and the triple. (skips without git unless `DIRIGENT_REQUIRE_GIT`.) If the generator exposes a real divergence on a case git resolves by its zealous/"simple" heuristics, the builder reports it and adds the case as a documented exception **only with a comment naming the difference**; the target is zero exceptions.
4. `compose` choices: `Ours`, `Theirs`, `OursThenTheirs`, `TheirsThenOurs`, `Base`, `Custom` give the expected lines on a conflict chunk; `spans` partition the result without gaps; `unresolved` empty after every conflict has a choice.
5. Markers: `conflict_markers` of a one-conflict model equals the working-file text git writes for `git merge-file --diff3`-less mode with labels `ours`/`theirs` (compare to `git merge-file -p -L ours -L base -L theirs`).
6. `TooLarge` at `max_lines + 1` lines; `Binary` on NUL input; performance sanity: three 20,000-line files with 100 conflicts merge in under 1 s in a debug test run (assert `< 3 s`; the bench measures the real number).
7. Storage rule: in a 20,000-line model with 2 conflicts, the `Stable` chunks have empty `ours`/`theirs` (assert total string bytes of the model <= 1.2 x base bytes + conflict bytes).
8. `[M]` change the touch rule from `>=` to `>` (adjacent edits stop conflicting): tests 1 and 3 fail. `[M]` make `Both` chunks emit ours-then-theirs: test 2 fails.
Done when: tests pass, wasm32 check, gates.
