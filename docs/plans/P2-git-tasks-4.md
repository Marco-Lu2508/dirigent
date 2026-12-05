# P2 git tasks, part 4: `dirigent-git` worktrees, operations, conflicts, message prompt, watcher, image

Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md). Foundation GIT5: [P2-git-tasks-2.md](P2-git-tasks-2.md). Signatures:
[P2-git-2.md](P2-git-2.md) section 3.2. Same oracle rule as [P2-git-tasks-3.md](P2-git-tasks-3.md) (twin fixture compared with the CLI).
All tasks here need GIT5; each edits only its own source file and test file.

## GIT12 Worktrees (Haiku; M; wave 2; needs GIT5)

Modifies: `crates/dirigent-git/src/worktree.rs`. Creates: `crates/dirigent-git/tests/worktree.rs`.
Behaviour: `worktrees()` runs `git worktree list --porcelain -z` (probe [V]: NUL-separated lines, an empty field ends a record; keys `worktree`, `HEAD`,
`branch refs/heads/x`, `detached`, `bare`, `locked [reason]`, `prunable [reason]`); the first record is the main work tree (`main: true`); `project_id` is
always `None` here (the server fills it). `worktree_add(spec)` with `pub struct WorktreeAddSpec { pub branch: String, pub new_branch: bool, pub start: Option<String>, pub path: PathBuf }`:
the branch name passes `valid_branch_name`; `path` must be absolute, must not exist, and its parent must exist (`InvalidInput` otherwise; the server creates the
parent under `<data_dir>/worktrees` first); an existing branch with `new_branch` is `Conflict("branch already exists")` (Codeg rule); a branch already checked
out elsewhere is `Conflict`; runs `git worktree add [-b <branch>] -- <path> [<start>]` (`start` via `check_rev`, only with `new_branch`) and returns the new entry
from `worktrees()`. `worktree_dirty_files(path)`: `git -C <path> status --porcelain=v2 -z -uall` names (the path must be one of `worktrees()` and not the main one,
`InvalidInput` otherwise). `worktree_remove(path, force)`: same path check, then `git worktree remove [--force] -- <path>`; a dirty tree without `force` is
`Conflict` (git refuses). `default_worktree_dir(data_dir, project, slug)` = `<data_dir>/worktrees/<project>/<slug>` where `slug` keeps `[A-Za-z0-9._-]`, maps every other
character to `-`, collapses repeats, strips leading `.`/`-`, at most 60 characters, empty becomes `wt`.
Acceptance tests:

1. `worktrees()` on a fixture with the main tree, one worktree on a new branch, one detached, one locked (`git worktree lock`): four entries equal to the oracle
   `git worktree list --porcelain`, `main` only on the first, `locked`/`detached` flags right; a path with spaces and a non-ASCII name parses.
2. Add with `new_branch` creates branch and directory; HEAD of the new tree is `start`; adding the same branch again is `Conflict`; an existing target directory is
   `InvalidInput` and nothing is created; a branch name `-x` is `InvalidInput`.
3. `worktree_dirty_files` lists a modified and an untracked file of the linked tree and refuses the main tree path and an unrelated path.
4. Remove of a dirty tree without `force` is `Conflict` and the directory remains; with `force` it is gone and `worktrees()` no longer lists it; removing the main tree is `InvalidInput`.
5. `default_worktree_dir` for slugs `feat/login page`, `..`, `---`, 100 `a` characters.
6. `[M]` allow removing the main tree: test 4 fails. `[M]` omit the existing-directory check: test 2 fails.
Done when: tests pass, crate gates.

## GIT13 Merge, rebase, continue, abort (Sonnet; M; wave 2; needs GIT5)

Modifies: `crates/dirigent-git/src/operation.rs`. Creates: `crates/dirigent-git/tests/operation.rs`.
Behaviour: GIT0 created in the stub `pub struct OperationResult { pub completed: bool, pub conflicts: Vec<String>, pub message: String }` and
`pub struct MergeSpec { pub rev: String, pub no_ff: bool, pub squash: bool }`; this task implements:
`operation_state()`: `git rev-parse --absolute-git-dir`, then `Merge` when `MERGE_HEAD` exists, `Rebase` when `rebase-merge/` or `rebase-apply/` exists, else `None` (probe [V]).
`merge(spec)`: refuses while an operation is in progress (`Conflict`), `check_rev`, `git merge --no-edit [--no-ff] [--squash] --end-of-options <rev>` (editor off by the runner's `GIT_EDITOR=true`); exit 0
gives `completed: true` with git's stdout; exit 1 with unmerged paths (`git diff --name-only --diff-filter=U -z`) gives `completed: false` and the paths; any other failure is `Failed`.
`rebase(onto)`: same shape with `git rebase --end-of-options <onto>`; refuses a dirty work tree with git's own message (`Conflict`). `continue_op(kind)`: `Merge` -> `git commit --no-edit`
(errors with `Conflict` when unmerged paths remain: checked first with `diff --diff-filter=U`), `Rebase` -> `git rebase --continue`; returns `OperationResult` (a rebase can stop again with new conflicts).
`abort(kind)`: `git merge --abort` or `git rebase --abort`; with no operation in progress `InvalidInput`.
Acceptance tests:

1. Clean merge of a fixture branch: HEAD tree equals the twin's `git merge --no-edit`; `no_ff` makes a merge commit when a fast-forward was possible; `squash` leaves staged changes and no `MERGE_HEAD`.
2. `conflicted_merge()` (GIT5): `completed: false`, `conflicts` = `["f.txt","g.txt"]` (bytewise order), `operation_state()` is `Some(Merge)`; a second `merge` is `Conflict`.
3. `continue_op(Merge)` with unresolved paths is `Conflict` and nothing changes; after the test resolves both with `git add`, `continue_op` creates the merge commit (two parents) and `operation_state()` is `None`.
4. `abort(Merge)` restores HEAD, index and work tree to the pre-merge state (`git status --porcelain` empty, files equal the twin's); aborting with nothing in progress is `InvalidInput`.
5. Rebase: a fixture where `feature` conflicts with `main` on one file: `rebase("main")` returns `completed: false`, `operation_state()` is `Some(Rebase)`; after resolving and `git add`, `continue_op(Rebase)` completes; a second conflict in a later commit is reported as `completed: false` again. `abort(Rebase)` returns to the original branch tip.
6. A `rev` of `--abort` or `a b` is `InvalidInput` and no state changes. A pre-merge-commit hook failing gives `Failed` with its output.
7. `[M]` drop the unmerged check in `continue_op`: test 3 fails. `[M]` treat exit 1 as plain failure: test 2 fails.
Done when: tests pass, crate gates.

## GIT14 Conflict model and resolution (Sonnet; M; wave 3; needs GIT4, GIT5, GIT13)

Modifies: `crates/dirigent-git/src/conflict.rs`. Creates: `crates/dirigent-git/tests/conflict.rs`.
Behaviour: `conflicts()` = `git ls-files -u -z` parsed (`<mode> <oid> <stage>\t<path>`), grouped by path into `ConflictKind` from the set of stages present (1+2+3 both modified, 2+3 both added, 1+2 deleted by them (`UD`),
1+3 deleted by us, 2 only added by us, 3 only added by them, 1 only both deleted), with `operation_state()`. `conflict_model(path)`: `path` must be unmerged (`InvalidInput` otherwise); each present stage is read with
`git cat-file blob <oid>` (oid from `ls-files -u`; at most 20 MiB each, more gives `whole_file_only: TooLarge`); NUL in the first 8 KiB gives `Binary`, invalid UTF-8 `NotUtf8`; kinds `DeletedByUs`, `DeletedByThem` give
`DeleteConflict`; a missing stage is an empty text; `crlf` is true when the work-tree or ours text contains `\r\n`; `final_newline` is true when ours ends with `\n`; otherwise `model = Some(dirigent_diff::merge3(base, ours, theirs, ..))`
(`MergeError::TooLarge` maps to `whole_file_only: TooLarge`). `token` = hex SHA-256 over the three stage oids (missing = 40 zeros) joined with `:`. Labels: ours = current branch name or short oid; theirs = for `Merge`
`git name-rev --name-only --no-undefined MERGE_HEAD` else its short oid, for `Rebase` ours and theirs are swapped as git does (ours = onto, theirs = the commit being applied: read `rebase-merge/head-name` and `rebase-merge/onto`);
base = `"base"`.
`resolve(path, text, token)`: token must equal the current token (`Conflict("the conflict changed")`), `text` at most 20 MiB without NUL; the target `<root>/<path>` is checked with `symlink_metadata`: absent or a regular file, else
`InvalidInput`; the parent directory must exist inside the root (`check_rel_path` already forbids `..`); writes a temp file in the same directory, `rename`s it over the target, then `git add -- <path>`.
`resolve_side(path, side)`: `Ours` or `Theirs`: if that side deleted the file (`DeletedByUs` with `Ours`, `DeletedByThem` with `Theirs`) `git rm -q -- <path>`, else `git checkout --ours|--theirs -- <path>` then `git add -- <path>`; `Delete` runs `git rm -q -- <path>`.
Acceptance tests:

1. `conflicted_merge()`: `conflicts()` gives `f.txt` `BothModified` and `g.txt` `DeletedByThem` (stage 1+2) and `operation` `Some(Merge)`; a clean-merged `h.txt` is absent.
2. `conflict_model("f.txt")`: `whole_file_only` is `None`, `model` has one `Conflict` chunk with ours `OURS`, theirs `THEIRS` lines of the fixture and `Stable` chunks around it; `compose` of the model with `Ours` for the chunk equals `git show :2:f.txt`; labels `main`/`other`; token stable across two calls and different after the test changes a stage.
3. `conflict_model("g.txt")`: `whole_file_only == Some(DeleteConflict)`, `model` is `None`. A binary conflict (fixture with NUL) gives `Binary`. A 21 MiB file gives `TooLarge`.
4. `resolve("f.txt", text, token)` writes the text, stages the file: `git ls-files -u` no longer lists it, `git diff --cached` shows the text; a wrong token is `Conflict` and the file is unchanged; a `text` with NUL is `InvalidInput`.
5. Symlink at the target (the test replaces `f.txt` by a symlink to a temp file) gives `InvalidInput` and the symlink target is unchanged.
6. After resolving both files, `continue_op(Merge)` (GIT13) creates the commit: the end-to-end ENG-04 fixture proof; the resulting tree equals the twin's tree where the same texts were resolved with the CLI.
7. `resolve_side`: `Theirs` on `f.txt` gives the theirs content staged; `Ours` on `g.txt` (DeletedByThem: our side kept it) keeps our version; `Theirs` on `g.txt` (they deleted) removes the file; `Delete` removes it. Equal to `git checkout --ours|--theirs`/`git rm` on the twin.
8. Rebase conflict: `conflict_model` labels are swapped as described and ours text is the `onto` side.
9. `[M]` skip the token check: test 4 fails. `[M]` follow a final symlink: test 5 fails.
Done when: tests pass, crate gates.

## GIT15 Commit-message prompt assembly (Haiku; S; wave 2; needs GIT2, GIT5)

Modifies: `crates/dirigent-git/src/message.rs`. Creates: `crates/dirigent-git/tests/message.rs`.
Behaviour (pure parts plus one git read): `pub const PATCH_BUDGET_CHARS: usize = 48_000; pub const MAX_PATCH_LINES: u32 = 4_000;`
`pub struct MessageFile { pub path: String, pub status: FileStatus, pub additions: u32, pub deletions: u32, pub patch: Option<String> }`,
`pub struct MessageInput<'a> { pub branch: Option<&'a str>, pub files: &'a [MessageFile], pub recent_subjects: &'a [String], pub instructions: &'a str }`,
`pub struct MessagePrompt { pub text: String, pub truncated_files: Vec<String> }`, `pub struct MessageInputOwned { pub branch: Option<String>, pub files: Vec<MessageFile>, pub recent_subjects: Vec<String> }`.
`build_message_prompt`: the text states the task ("Write one git commit message for the staged changes: an imperative subject of at most 72 characters, a blank line, an optional short body. Answer with the message only."), the optional `instructions` (at most 2,000 characters), the branch, the last up to 20 subjects as style examples, a table of files with counts, then patches. Budget: generated files (names `Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `poetry.lock`, `uv.lock`, `go.sum`, `flake.lock`, `Gemfile.lock`, `composer.lock`, and `*.min.js`, `*.min.css`) and files with more than `MAX_PATCH_LINES` changed lines are listed with counts only; the others share `PATCH_BUDGET_CHARS` (small files whole first, the remainder split equally among the large ones, each cut at a hunk boundary, never inside a hunk header); a cut file is named in `truncated_files`. `clean_message(raw)`: strips a wrapping code fence, a leading `Commit message:` line, surrounding quotes and whitespace, collapses 3+ newlines to 2, limits to 20,000 characters.
`Repo::message_input(paths: Option<&[String]>)`: reads `git diff --cached` (or, with `paths`, the diff of those paths against HEAD for tracked files and the whole file for untracked ones: **without touching the real index**: it uses `GIT_INDEX_FILE=<temp copy of .git/index>` set through `RunSpec::env` (set after the cleared environment, only `GIT_INDEX_FILE` is allowed there)) and `git log -20 --format=%s`.
Acceptance tests:

1. A 100-line lockfile change and a 10-line source change: the prompt lists the lockfile in the table without patch and quotes the source patch.
2. Total patch text never exceeds `PATCH_BUDGET_CHARS` (assert `<=`) for inputs of 1, 5 and 50 large files; `truncated_files` lists exactly the cut ones; each cut ends at a hunk boundary (the last quoted line starts a complete hunk's end: assert the quoted patch parses with `dirigent_diff::parse_patch`).
3. `message_input(Some(paths))` leaves the real index untouched: `git status --porcelain=v2` before and after are equal and `.git/index` bytes are equal.
4. `clean_message` on a fenced answer, a quoted answer and a 3-blank-line answer.
5. Instructions of 2,001 characters are truncated to 2,000 in the prompt; control characters in instructions are replaced by spaces.
6. `[M]` ignore the line limit: test 1 variant with a 5,000-line source change fails. `[M]` use the real index in `message_input`: test 3 fails.
Done when: tests pass, crate gates.

## GIT16 Change watcher (Sonnet; S; wave 2; needs GIT5)

Modifies: `crates/dirigent-git/src/watch.rs`. Creates: `crates/dirigent-git/tests/watch.rs`.
Behaviour: `pub struct GitChange { pub head: bool, pub index: bool, pub refs: bool, pub operation: bool }`; `GitWatcher::start(root, on_change)` resolves the git directory with `git rev-parse --absolute-git-dir`
(a linked worktree's private dir) and the common dir (`--git-common-dir`), watches both **non-recursively** plus `<common>/refs` recursively, with `notify_debouncer_full::new_debouncer(Duration::from_millis(300), None, handler)`
(the same crates and call shape as `dirigent-history/src/service/watch.rs`, already in the workspace). The handler classifies paths by file name: `HEAD` -> head; `index` -> index; anything under `refs/`
or `packed-refs` -> refs; `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `rebase-merge`, `rebase-apply` -> operation; `index.lock` and other `*.lock` files are ignored; it calls `on_change` once per debounce window with the
union of flags (never with all flags false). `Drop` drops the debouncer. A root that is not a repository gives `GitError::NotARepo`; a watch failure gives `GitError::Io`. No thread other than notify's own is created.
Acceptance tests:

1. `git commit` in the fixture produces one callback within 2 s with `head` or `refs` and `index` set; ten rapid `git add` calls produce at most 3 callbacks.
2. `git branch x` sets `refs`; `git merge` with conflicts sets `operation` and `index`; `git merge --abort` sets `operation`.
3. Writing a plain work-tree file produces no callback within 1.5 s; creating `.git/index.lock` alone produces none.
4. After dropping the watcher, a commit produces no callback (counter unchanged after 1 s).
5. A linked worktree root works: a commit inside it calls back.
6. `[M]` classify `*.lock` files as index changes: test 3 fails. `[M]` watch the work tree recursively (replace the roots): test 3 fails.
Done when: tests pass (timing assertions use generous windows and retry the whole wait once), crate gates.

## GIT17 Runtime image carries git (Haiku; S; wave 0; needs none)

Modifies: `Dockerfile` (the runtime stage `apt-get install -y --no-install-recommends ca-certificates git`; nothing else), Creates: `scripts/git-image-check.sh` (executable).
Behaviour: the script takes an image name (`$1`), runs `docker run --rm --entrypoint git "$1" --version` and `... git config --system --list` (must not fail), prints the git version and the size of the image in MiB, and exits 1 when the version is below 2.36
or `git config --system --list` fails. The size difference to the previous image is written into the task's pull request text (not a file); the plan's estimate "about 40 to 60 MB" is [U] until measured.
Acceptance tests (manual gate **G-git-image**, because CI has no Docker build step in this task; the builder runs it when a container engine exists and otherwise says so):

1. `scripts/git-image-check.sh <image>` prints `git version 2.4x` or newer (Debian trixie ships 2.47) and exits 0.
2. `shellcheck scripts/git-image-check.sh` passes; `actionlint` is unaffected.
3. `git diff --stat` shows only the files listed above.
4. `[M]` remove `git` from the package line: the script exits 1.
Done when: the above; no cargo gates apply (no Rust file changes); the commit message names the measured size or states that it could not be measured.
