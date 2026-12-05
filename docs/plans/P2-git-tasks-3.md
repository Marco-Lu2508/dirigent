# P2 git tasks, part 3: `dirigent-git` staging and commits

Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md). Foundation: GIT5 in [P2-git-tasks-2.md](P2-git-tasks-2.md). Signatures:
[P2-git-2.md](P2-git-2.md) section 3.2. Every task here needs GIT5 (runner, `FixtureRepo`) and edits only its own file of
`crates/dirigent-git/src/` plus its own test file. Oracle rule: after each operation the test compares the repository with the result
of the same operation performed by the `git` CLI on a twin fixture (`FixtureRepo::twin()` of GIT5 copies the directory with
`cp -a`): HEAD oid, `git status --porcelain=v2`, `git for-each-ref` and file contents must be equal.

## GIT8 Stage, unstage, discard, hunk staging, ignore (Haiku; M; wave 2; needs GIT2, GIT5)

Modifies: `crates/dirigent-git/src/stage.rs`. Creates: `crates/dirigent-git/tests/stage.rs`.
Behaviour (signatures in part 2; paths pass `check_rel_path` and must be valid UTF-8; all calls use `--` and the runner's
`GIT_LITERAL_PATHSPECS=1`; files derived from Codeg's `folders.rs` ideas carry the header of AGENTS.md):

- `stage(paths)`: `git add -- <paths>`; paths that are staged deletions (`git diff --cached --name-only --diff-filter=D -z -- <paths>`) are
  skipped (Codeg `git_commit_core`). `unstage(paths)`: `git restore --staged -- <paths>`; on an unborn branch (`head().unborn`)
  `git rm --cached -q -- <paths>` (probe: `restore --staged` fails with exit 128 there). A rename is two paths; the UI passes both.
- `stage_hunks(file, hunks, reverse)`: `dirigent_diff::hunk_patch(file, hunks)` to the stdin of
  `git apply --cached --recount --whitespace=nowarn [-R] -` (no temp file). `discard_hunks(file, hunks)`: the same patch to
  `git apply -R --recount --whitespace=nowarn -` (work tree; probe: works with context lines).
- `discard_preview(paths, include_untracked)`: `files` = tracked paths with staged or unstaged changes (`git diff HEAD --name-only -z -- <paths>`;
  on an unborn branch `git diff --cached --name-only -z`), `untracked` = `git ls-files --others --exclude-standard -z -- <paths>` when
  `include_untracked`, else empty. Nothing is modified.
- `discard(paths, include_untracked)`: tracked paths present in HEAD (`git ls-tree -r --name-only -z HEAD -- <paths>`) go through
  `git restore --source=HEAD --staged --worktree -- <those>`; paths only in the index (added, not in HEAD) through `git rm -f -q -- <those>`;
  untracked paths (re-checked with `ls-files --others --exclude-standard`, never trusting the caller) through `git clean -f -d -q -- <those>`
  when `include_untracked`. A path that is none of these is ignored silently.
- `ignore_paths(&self, paths: &[String]) -> Result<(), GitError>` (declared here, a new method of `Repo`): appends one line per path to
  `<root>/.gitignore`: `/` + the path with a backslash before each of `\ * ? [ ] #`, a leading `!` and a trailing space escaped; skips lines
  already present; creates the file when absent; refuses with `InvalidInput` when `.gitignore` is a symlink (`symlink_metadata`); writes a
  temp file in the same directory and renames it.

Acceptance tests:

1. Fixture with modified, new (untracked), deleted and renamed files: `stage` of all, then `git status --porcelain=v2` equals the twin where
   `git add -A` ran; `unstage` returns the original status. A staged-deleted path in the list does not fail the call.
2. Unborn repo: stage a file, `unstage` it, status shows it untracked again.
3. Hunk staging: a file with three hunks; `stage_hunks(.., &[1], false)` makes `git diff --cached` contain exactly hunk 1 and `git diff` the
   other two (compare `git diff --numstat` and the patch text); `stage_hunks(.., &[1], true)` returns to the start; `discard_hunks(.., &[0])`
   restores hunk 0's lines in the work tree and leaves the rest.
4. `discard_preview` modifies nothing (snapshot of all files and `git status` before and after are equal) and lists the expected sets;
   `discard(paths, false)` leaves untracked files; `discard(paths, true)` removes them; an added-only file is deleted; a tracked clean path
   passed with `include_untracked` is **not** cleaned (the file still exists).
5. Names that look like options or globs: files named `-n`, `a*b.txt`, `[x].txt`, `sp ace.txt`, `ü.txt` are staged and discarded one by one;
   no other file is touched (status of the others unchanged).
6. An invalid UTF-8 path: `stage` returns `InvalidInput`; nothing changes.
7. `ignore_paths(["a b.txt","#x","!y","dir/z"])` writes four lines as specified; `git status --porcelain` no longer lists those files as
   untracked; calling it twice leaves the file byte-identical; with `.gitignore` as a symlink to a temp file it returns `InvalidInput` and the
   target is unchanged.
8. `[M]` run `git clean` without re-checking untracked: test 4 fails. `[M]` drop `--recount`: test 3 fails on a patch whose counts changed.
   `[M]` drop `--` before the paths: test 5 fails for `-n`.

Done when: tests pass, crate gates (`cargo clippy -p dirigent-git --all-targets --features testkit -- -D warnings`, `cargo test -p dirigent-git --features testkit`).

## GIT9 Commit, log, reset (Haiku; M; wave 2; needs GIT5)

Modifies: `crates/dirigent-git/src/commit.rs`. Creates: `crates/dirigent-git/tests/commit.rs`.
Behaviour:

- `commit(spec)`: when `spec.paths` is non-empty, stage them (skipping staged deletions; a private helper in `commit.rs`, not imported from
  `stage.rs`, so the files stay independent) and remember which of them were **not** in the index before (`git ls-files -s -z -- <paths>`
  before and after); then `git commit -F - --cleanup=strip [--amend] [--allow-empty] [--signoff]` with the message on stdin. When
  `spec.author` is `Some` and `git var GIT_AUTHOR_IDENT` fails, `-c user.name=<n> -c user.email=<e>` precede the subcommand. The message is
  1..=20,000 characters without NUL (`InvalidInput`). On a refused commit (non-zero exit) the paths this call staged for the first time are
  unstaged again (`restore --staged`, or `rm --cached` on an unborn branch) and the error is `Failed` with the first 2 KiB of stderr (hook
  output included). Missing identity with no author: `InvalidInput("Set your name and e-mail in Settings > Git")`. Result: `oid` from
  `rev-parse HEAD`, `committed_files` = number of NUL-separated names of `git diff-tree --no-commit-id --name-only -r -z --root HEAD`.
- `log(q)`: records `%H%x1f%P%x1f%an%x1f%ae%x1f%ct%x1f%s%x1f%D%x1e` with `-n <limit+1> --skip <offset> --date-order`,
  `--fixed-strings --regexp-ignore-case --author=<q.author>` when given, `--end-of-options <rev or HEAD>`, `-- <path>` when given. An unborn
  branch (`rev-parse HEAD` fails and `q.rev` is `None`) returns an empty page. `refs` = `%D` split on `, `, `HEAD -> x` mapped to `x`,
  `tag: ` kept. `has_more` is true when more than `limit` records came back. Parsing is tolerant: a record with fewer than 7 fields is skipped.
- `reset_preview(rev, mode)`: `lost_commits` = `git log HEAD ^<rev>` (max 50) for every mode; `lost_files` = for `Hard` the names of
  `git diff HEAD --name-only -z` (untracked files are not touched by reset, so not listed), else empty. `reset(rev, mode)`:
  `git reset --soft|--mixed|--hard --end-of-options <rev>`; `rev` passes `check_rev`.

Acceptance tests:

1. Commit with staged changes: `oid` equals `git rev-parse HEAD` of the twin after `git commit -m`; the tree (`HEAD^{tree}`) equals the twin's;
   `committed_files` equals the count of `git show --name-only --format=`.
2. Commit with `paths = [a.txt]` while `b.txt` is also modified and unstaged: only `a.txt` is committed, `b.txt` stays modified. With a staged
   `c.txt` the commit includes it (Codeg rule) and `committed_files` is 2.
3. A `pre-commit` hook (script written into the fixture's `.git/hooks`, exit 1, printing `nope`) with `run_hooks=true` refuses: the error text
   contains `nope`, a file staged by this call is unstaged again, a file staged before stays staged. With `run_hooks=false` the commit
   succeeds and the hook did not run (marker file absent).
4. Amend changes the message and keeps the tree; `allow_empty` works; `signoff` appends `Signed-off-by:`; a message of 20,001 characters and
   one with NUL are `InvalidInput`; committing `"subject\n\n# not a comment\n"` stores exactly `"subject\n"`.
5. Identity: a fixture without `user.name` and no `author` gives the exact `InvalidInput` text; with `author` the commit succeeds with that
   author (`git log -1 --format=%an`).
6. `log` on 7 commits including a merge: `limit 3` gives 3 and `has_more`; `offset 3, limit 10` gives 4 and no `has_more`; order equals
   `git log --date-order --format=%H`; the `author` filter `A.` (fixed string) matches nothing and `A` matches; the `path` filter equals
   `git log -- path`; the merge has 2 parents; refs of the tip include `main` and a tag. Unborn: empty page.
7. `reset_preview(HEAD~2, Hard)` lists the 2 commits and the dirty files and changes nothing; `reset(.., Hard)` equals the twin's
   `git reset --hard HEAD~2`; `Soft` keeps the index; `Mixed` keeps the work tree. `rev = "--hard"` is `InvalidInput`.
8. `[M]` skip the unstage-on-refusal: test 3 fails. `[M]` use `--cleanup=whitespace`: test 4 fails.

Done when: tests pass, crate gates.

## GIT10 Branches and checkout (Haiku; S; wave 2; needs GIT5)

Modifies: `crates/dirigent-git/src/branch.rs`. Creates: `crates/dirigent-git/tests/branch.rs`.
Behaviour: `branches()` runs `git for-each-ref --format=%(refname)%00%(objectname)%00%(upstream:short)%00%(HEAD)%00%(worktreepath) refs/heads refs/remotes`
(the first four fields are verified by probe 1.3; `%(worktreepath)` [U], confirmed by this task's test 1 on the installed git); `refs/remotes/*/HEAD`
entries are skipped; `current` comes from `%(HEAD)` being `*`. `create_branch(name, start, checkout)`: `valid_branch_name`, `check_rev` for `start`,
`git branch --end-of-options <name> [<start>]` and, when `checkout`, `git switch --end-of-options <name>`.
`checkout(name) -> Result<CheckoutOutcome, GitError>` with `pub enum CheckoutOutcome { Switched, OtherWorktree(String) }`: a name that `branches()` shows
checked out in another worktree returns `OtherWorktree(path)` without running git; a remote name `origin/x` runs
`git switch --track --end-of-options origin/x`; a 7 to 40 hex oid or a tag runs `git switch --detach --end-of-options <rev>`; otherwise
`git switch --end-of-options <name>`. `check_rev` runs first. A failing switch is `Conflict(first stderr line)` when stderr contains `would be
overwritten`, else `Failed`. `delete_branch_preview(name)`: commits reachable from the branch and from no other local branch nor HEAD (max 50).
`delete_branch(name, force)`: refuses the current branch and a branch checked out in a worktree (`InvalidInput`); `git branch -d|-D --end-of-options <name>`;
a `-d` refusal (`not fully merged`) is `Conflict`.
Acceptance tests:

1. `branches()` equals `git branch -a --format=...` of the twin for 3 local branches, 1 remote-tracking (made with `git update-ref refs/remotes/origin/x HEAD`),
   one with an upstream, one checked out in a linked worktree (its `worktree` equals the path).
2. Create from `HEAD~1` with checkout: HEAD is that branch at that oid. Names `-x`, `a..b`, `a b`, `refs/heads/x` give `InvalidInput` and no ref is created
   (`git for-each-ref` unchanged).
3. Checkout with a dirty conflicting file gives `Conflict` and HEAD unchanged; a branch in another worktree gives `OtherWorktree(path)` and HEAD
   unchanged; `origin/x` creates a tracking local `x`; an oid detaches.
4. Delete: an unmerged branch with `force=false` gives `Conflict` and the branch exists; the preview lists its 2 unique commits; `force=true` deletes;
   the current branch and a worktree branch give `InvalidInput`.
5. `[M]` remove the worktree check in `checkout`: test 3 fails. `[M]` remove `check_rev` in `checkout`: `checkout("--detach")` is expected to be `InvalidInput`,
   so the test fails.
Done when: tests pass, crate gates.

## GIT11 Stash (Haiku; S; wave 2; needs GIT5)

Modifies: `crates/dirigent-git/src/stash.rs`. Creates: `crates/dirigent-git/tests/stash.rs`.
Behaviour: `stash_list()`: `git stash list --format=%H%x1f%gd%x1f%gs%x1f%ct%x1e` (probe [V]); `index` from `stash@{n}`, `branch` from the `On <branch>: ` or
`WIP on <branch>: ` prefix of `%gs`, `message` the rest; capped at 200. `stash_push(message, include_untracked, keep_index)`:
`git stash push [-m <msg>] [--include-untracked] [--keep-index]`; the message is at most 500 characters without control characters; when nothing was saved
(`stash_list` length unchanged, git prints `No local changes to save` and exits 0) the result is `Conflict("no local changes to save")`.
`stash_apply(index)` and `stash_pop(index)` run `git stash apply|pop stash@{n}` (no `--index`) and return `OperationResult { completed, conflicts, message }`, a type
that lives in `operation.rs` (GIT0b creates it complete; GIT13 does not change its shape), imported here. Exit 1 with a non-empty
`git ls-files -u -z` gives `completed: false` and the unmerged paths; a pop with conflicts keeps the stash (git does). `stash_drop(index)` runs
`git stash drop stash@{n}`, `stash_clear()` runs `git stash clear`. An index at or beyond the list length is `InvalidInput`.
Acceptance tests:

1. Push with a tracked modification, a staged file and an untracked file: `include_untracked=false` leaves the untracked file in place and removes the
   other changes from the work tree; the list equals the twin's `git stash list --format`; `include_untracked=true` also removes the untracked file;
   `keep_index` keeps the staged change in the index.
2. Apply restores the changes and keeps the entry; pop restores and drops it; after dropping entry 0 the old entry 1 is entry 0.
3. Pop onto a conflicting change returns `completed: false` with the conflicted path, and the stash is still listed.
4. Push with nothing to save gives `Conflict`; a message with a newline gives `InvalidInput`; `stash_drop(5)` with two entries gives `InvalidInput`.
5. `clear` empties the list.
6. `[M]` drop the list-length comparison in push: test 4 fails. `[M]` make apply call `pop`: test 2 fails.
Done when: tests pass, crate gates.
