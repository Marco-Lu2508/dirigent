# P2 git tasks, part 2: `dirigent-git` library

Rules, GIT0-GIT4: [P2-git-tasks-1.md](P2-git-tasks-1.md). Design: [P2-git.md](P2-git.md), [P2-git-2.md](P2-git-2.md) section 3.2 (module and
function signatures: builders implement exactly those), [P2-git-3.md](P2-git-3.md) (types). All tasks below keep to their own files; the stub files
come from GIT0, so `lib.rs` is not edited again. Every test here builds repositories with `FixtureRepo` (GIT5) and compares with the `git` CLI
as the oracle (ENG-02 done-when); a test that only checks a string shape does not count. Every test of an operation also asserts a negative:
what must not change (files, index, refs) after a refused or previewed call.

## GIT5 Runner, paths, repo open and test kit (Sonnet; L; wave 1; needs GIT0, GIT0b)

Modifies (shells of GIT0b): `crates/dirigent-git/src/{runner,paths,repo,error}.rs` (`error.rs` gains `from_stderr`; `config.rs` and `lib.rs` stay as GIT0b made them), `crates/dirigent-git/src/testkit/mod.rs`.
Creates: `crates/dirigent-git/src/testkit/{fixture,rng}.rs`, `crates/dirigent-git/tests/{runner,paths,repo}.rs`, `crates/dirigent-git/tests/support/mod.rs`.
Behaviour:

- `GitRunner::new(cfg)`: creates `cfg.home` (mode 0700) and writes `<home>/.gitconfig` with `[init] defaultBranch = main`, `[advice] detachedHead = false`
  and nothing else; builds `Semaphore(cfg.max_concurrent)`. `set_policy` stores two `AtomicBool`s.
- `run`: acquires a permit; builds `tokio::process::Command::new(&cfg.program)` with `env_clear()`, then sets `PATH` (inherited), `HOME=<cfg.home>`,
  `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=<home>/.gitconfig`, `LC_ALL=C`, `LANG=C`, `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=false`, `GIT_PAGER=cat`,
  `GIT_EDITOR=true`, `GIT_LITERAL_PATHSPECS=1`, `GIT_OPTIONAL_LOCKS=0` when `spec.read_only`, `TMPDIR` (inherited); `current_dir(cwd)`; `process_group(0)`;
  `kill_on_drop(true)`; arguments `-c core.fsmonitor=false -c core.pager=cat -c diff.external= -c credential.helper= -c protocol.ext.allow=never` (and
  `-c core.hooksPath=/dev/null` when `run_hooks` is false, `-c safe.directory=<cwd>` only when `trust_foreign_owner`) before the caller's arguments.
  `spec.env` entries are applied last (only `GIT_INDEX_FILE` is accepted there, anything else is `InvalidInput`); stdin piped from `spec.stdin` or null; stdout read up to `spec.max_stdout` (then `truncated`, rest drained and dropped); stderr up to 64 KiB;
  after `spec.timeout` the whole process group gets SIGKILL (`rustix::process::kill_process_group`, add `rustix` to `dirigent-git` dependencies with feature `process`) and the call returns
  `GitError::Timeout { command }` where `command` is the first non-flag argument (`"status"`). Exit code non-zero returns `Ok(RawOutput)`; callers decide. Spawn failure `NotFound` is
  `GitError::NotInstalled`. Stderr containing `dubious ownership` is converted by the *callers* via `GitError::from_stderr(command, code, stderr)` (a public constructor in `error.rs`):
  `dubious ownership` -> `Dubious`, `not a git repository` -> `NotARepo`, `index.lock` + `File exists` -> `Conflict("another git process is running")`, else `Failed`; `redact_url` is applied to the stderr (`scheme://user:pass@host` -> `scheme://host`).
- `paths.rs`: `check_rel_path`, `check_ref_name` (the name rules; the `git check-ref-format` call is `Repo::valid_branch_name(&self, name) -> Result<(), GitError>` in `repo.rs`), `check_rev` exactly per
  [P2-git-2.md](P2-git-2.md); `pub fn redact_url(s: &str) -> String`.
- `repo.rs`: `Repo::open`, `Repo::init`, `git_version` (parse `git version 2.47.3` and `git version 2.39.5 (Apple Git-154)`; `TooOld` below 2.36), `root`, `head` (GIT6 reads the same facts from `status`; here `head` uses `rev-parse --abbrev-ref HEAD`, `symbolic-ref --short HEAD` and `rev-parse HEAD`, unborn = symbolic-ref works and rev-parse fails), `valid_branch_name`,
  `risky_config` (`git config --local --get-regexp` of `^(filter\..*\.(clean|smudge|process)|core\.(hookspath|sshcommand|fsmonitor|editor|pager|askpass)|diff\..*\.(command|textconv)|merge\..*\.driver|credential\.helper|alias\..*)$`, output
  split into the matching key names, sorted, deduplicated), `pub(crate) async fn out(&self, args: &[&str], spec: RunSpec) -> Result<RawOutput, GitError>` (adds `repo.root` as cwd and converts failures through `from_stderr`), `pub(crate) fn args(items: &[&str]) -> Vec<OsString>`.
- `testkit` (feature `testkit`, also enabled by this crate's own dev-dependency on itself): `FixtureRepo` per [P2-git-2.md](P2-git-2.md); every `git` call of the kit sets `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, identity `T <t@example.invalid>`, dates `2026-01-01T00:00:00Z + n*60s`
  (counter), and `-c commit.gpgsign=false`; `FixtureRepo::git(&self, args: &[&str]) -> String` (panics with stderr on failure, test-only code) is the oracle; `FixtureRepo::twin(&self) -> FixtureRepo` copies the whole directory (`cp -a` through `std::fs`, hooks and config included) into a new tempdir so a test can run the same operation through the CLI on the copy; `FixtureRepo::root(&self) -> &Path`; `FixtureRepo::write_bytes(&self, rel: &str, bytes: &[u8])`; `FixtureRepo::with_remote_branch(&self, name: &str)` (`git update-ref refs/remotes/origin/<name> HEAD`); `FixtureRepo::linked_worktree(&self, branch: &str) -> PathBuf` (`git worktree add -b`, inside a sibling tempdir); `conflicted_merge()` builds the ENG-04 fixture: `base` commit with `f.txt` (5 lines), `g.txt`, `h.txt`; branch `other` changes `f.txt` line 2 and
  deletes `g.txt` and edits `h.txt` line 1; `main` changes `f.txt` line 2 differently, edits `g.txt` and edits `h.txt` line 5; then `git merge other` leaves `f.txt` (UU, both modified), `g.txt` (UD, deleted by them), `h.txt` clean-merged. `Rng` = splitmix64 with `next_u64`, `below(n)`.
Acceptance tests:

1. `run` clears the environment: a shim `git` script (written to a temp dir, set as `cfg.program`) prints its environment as JSON; with `FOO_SECRET=1` and `DIRIGENT_TOKEN=x` set in the test process, the keys equal exactly the allow-list (`PATH`, `HOME`, `TMPDIR` when set, `GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_GLOBAL`, `LC_ALL`, `LANG`, `GIT_TERMINAL_PROMPT`, `GIT_ASKPASS`, `GIT_PAGER`, `GIT_EDITOR`, `GIT_LITERAL_PATHSPECS`, plus `GIT_OPTIONAL_LOCKS` for read-only calls).
2. The shim also receives the exact leading arguments in order; with `run_hooks=false` it receives `-c core.hooksPath=/dev/null`; with `trust_foreign_owner=true` it receives `-c safe.directory=<cwd>`; with both false neither.
3. Timeout: a shim that sleeps 30 s with `spec.timeout = 200 ms` returns `Timeout { command: "status" }` in under 2 s and the shim's child process is gone (check `kill(pid, 0)` fails through `rustix::process::test_kill_process`).
4. Output cap: a shim printing 10 MiB with `max_stdout = 1 MiB` returns `truncated` and `stdout.len() == 1 MiB`, without deadlock.
5. Concurrency: with `max_concurrent = 2` and 6 shims that each sleep 300 ms, total elapsed is >= 900 ms and never more than 2 run at once (shim appends to a lock-free counter file).
6. `from_stderr` maps the four texts above and `redact_url("https://u:p@h/x.git")` is `https://h/x.git`; a stderr containing a token-like `user:secret@` never appears in `GitError::Failed.stderr`.
7. `check_rel_path` accepts `src/a b.rs`, `ü/ß.txt`; rejects `""`, `/etc/passwd`, `../x`, `a/../b`, `a\b`, `a\0b`, a 4,097-byte path. `check_ref_name` rejects `-x`, `--upload-pack=x`, `a..b`, `a b`; `valid_branch_name("ok/name")` is Ok and `valid_branch_name("a..b")` is Err (real git). `check_rev` rejects `--x`, `a b`, 300 bytes; accepts `HEAD~3`, `origin/main`, `v1.0^{}`, a 40-hex oid.
8. `Repo::open` on a subdirectory of a repository is `NotARepo`; on the root is Ok; on a non-repository directory is `NotARepo`; `Repo::init` creates branch `main` (and `develop` when asked); `git_version` of the real git is >= 2.36 (the shim returning `git version 2.20.1` gives `TooOld`).
9. `head()` of a fresh `init` is `unborn: true`, after a commit `branch: Some("main")`, after `checkout --detach` `detached: true` and `oid` set.
10. `risky_config` of a fixture whose `.git/config` has `filter.x.clean = touch a`, `core.hooksPath = /tmp/h`, `alias.st = status` returns exactly `["alias.st","core.hookspath","filter.x.clean"]`; of a plain fixture `[]`.
11. `[M]` remove `env_clear()`: test 1 fails. `[M]` drop `kill_process_group`: test 3 fails. `[M]` accept a leading `-` in `check_rev`: test 7 fails.
Done when: tests pass; `cargo clippy -p dirigent-git --all-targets --features testkit -- -D warnings`; `cargo test -p dirigent-git --features testkit`.

## GIT6 Status (Haiku; M; wave 2; needs GIT0, GIT5)

Modifies: `crates/dirigent-git/src/status.rs`. Creates: `crates/dirigent-git/tests/status.rs`, `crates/dirigent-git/tests/fixtures/status/*.bin` (hand-written byte fixtures).
Behaviour: `Repo::status(untracked)` runs `status --porcelain=v2 --branch -z -unormal|-uall` (read-only spec, 30 s) and `parse_status_v2(&[u8]) -> Result<RepoStatus, GitError>` per probe 1.3 of [P2-git.md](P2-git.md):
`# branch.oid`, `# branch.head` (`(detached)`, `(unborn)` handled), `# branch.upstream`, `# branch.ab +a -b`; `1 XY sub mH mI mW hH hI path`, `2 XY ... Rscore path\0orig`, `u XY ... path` (kinds from `XY`: `UU` BothModified, `AA` BothAdded, `DD` BothDeleted,
`AU` AddedByUs, `UA` AddedByThem, `DU` DeletedByUs, `UD` DeletedByThem), `? path` (untracked), `! path` ignored (skipped). `X` is the index status, `Y` the worktree status mapped `M`,`A`,`D`,`R`,`C`,`T`; `.` is `None`. `RepoStatus.operation` is left `None` here (`operation_state()` belongs to GIT13) and the server fills it (GIT18's `fresh_status`). Entries are capped at 20,000 (then `truncated: true`) and sorted by path (bytewise); `revision` is 0 (the server sets it). A path that is not valid UTF-8 is listed through `String::from_utf8_lossy`; any later operation naming such a path fails with
`InvalidInput("path is not valid UTF-8")` (documented limitation, test 6).
Acceptance tests (each compares with `git status --porcelain=v1 -z` of the same repo, mapped by the test, as the oracle):

1. Fixture with: modified-unstaged, modified-staged, both, added, deleted-staged, deleted-unstaged, renamed (staged `git mv`) with spaces in both names, untracked file, untracked directory (`-unormal` lists the directory as `d/`, `-uall` lists files), an ignored file: the entry set (path, orig_path, index, worktree, untracked) equals the oracle's.
2. Unborn branch with a staged file: `head.unborn`, entry index `Added`. Detached HEAD: `head.detached`, `branch None`. Upstream: after `git branch --set-upstream-to` to a local branch `up`, `upstream Some("up")`, `ahead`/`behind` equal `git rev-list --left-right --count`.
3. `conflicted_merge()`: `f.txt` conflict `BothModified`, `g.txt` `DeletedByThem`, `h.txt` not listed as conflict; conflicted entries carry `conflict: Some(..)` with `index: None` and `worktree: None`.
4. 25,000 untracked files: `entries.len() == 20000`, `truncated`, completes in under 5 s.
5. `parse_status_v2` on 300 truncated or byte-mutated fixtures never panics.
6. A file named with invalid UTF-8 (create with `OsStr::from_bytes`) is listed without panic; staging it later is tested in GIT8.
7. `[M]` swap the mapping of `UD` and `DU`: test 3 fails. `[M]` forget `-z` handling of the rename's second path: test 1 fails.
Done when: tests pass, crate gates.

## GIT7 Diff, blobs (Sonnet; L; wave 2; needs GIT2, GIT5)

Modifies: `crates/dirigent-git/src/diff.rs`. Creates: `crates/dirigent-git/tests/diff.rs`.
Behaviour: signatures of [P2-git-2.md](P2-git-2.md) with `pub struct DiffQuery { pub context: u32, pub ignore_whitespace: bool }`. Scope to arguments: `WorkTree` = `diff` (index vs work tree) **plus untracked files** (GIT7 lists them with
`ls-files --others --exclude-standard -z` and shows each as an `Added` file with the text of the file read **through git**: `git diff --no-index -- /dev/null <path>` with exit code 1 accepted, probe [V] 1.3 of the plan);
`Staged` = `diff --cached` (works unborn, probe); `Head` = `diff HEAD` (unborn: falls back to `Staged`); `Commit { rev }` = `diff <rev>^1 <rev>` for a commit with parents, `diff <empty-tree> <rev>` for a root (`rev-list --parents -n1`); `Range { from, to }` = `diff <from> <to>`; `Stash { index }` =
`diff stash@{n}^1 stash@{n}` plus the untracked part `stash@{n}^3` when it exists (`git rev-parse --verify -q stash@{n}^3`; untracked files are shown as added). All with `-M --no-color --no-ext-diff --no-textconv -U<context> [-w] --end-of-options` before revisions and `--` before paths.
`diff_files`: `--raw --numstat -z -M` per probe 1.3, merged by path into `DiffFileEntry`s (binary = numstat `-`), capped at 5,000 files (`truncated`); totals. `diff_file`: the same arguments restricted to one path (for a rename the new path plus `old_path` so git sees both: pass both as pathspecs), output capped at 8 MiB (the runner's `max_stdout`; `truncated` then set on the file), parsed with `dirigent_diff::parse_patch` limits `max_files 1, max_lines 50_000`;
`token` = hex SHA-256 of the raw output (`sha2`). A path with no differences gives `InvalidInput("no changes for that path")`.
`blob`: `Index` is `git show :0:<p>`, `Head` is `git show HEAD:<p>`, `Rev` is `git show <rev>:<p>`, `Stage{n}` is `git show :<n>:<p>`; `WorkTree` is read with `std::fs` after `symlink_metadata` shows a regular file (a symlink or directory gives `InvalidInput`), the only direct file read of this crate besides conflict writing; size cap 8 MiB; classification per part 3 (UTF-8 and no NUL in 8 KiB -> text <= 2 MiB; PNG/JPEG/GIF/WebP magic and <= 8 MiB -> image base64; else binary). Base64 uses the workspace `base64` crate (add dependency).
Acceptance tests (oracle: the git CLI's own `diff --numstat` and `show`):

1. For a fixture with 8 change types (see GIT2 test 1) `diff_files(WorkTree)` entries (path, status, additions, deletions, binary) equal the oracle, untracked included; `Staged` after `git add -A` equals the same set.
2. `diff_file` of a modified file: `FileDiff` hunks reconstruct the new file: applying the hunks to the old text (test helper) equals the work-tree file; `token` equals `sha256` of `git diff` output.
3. Unborn repo: `Staged` lists the added files; `Head` equals `Staged`. Root commit: `Commit{rev: root}` lists all files as Added. Merge commit: lists the first-parent diff (equals `git diff rev^1 rev --numstat`).
4. `Range{HEAD~2,HEAD}`; `Stash{0}` of a stash with a tracked modification and an untracked file lists both (oracle: `git stash show --include-untracked --numstat`).
5. `ignore_whitespace` hides a whitespace-only change that `ignore_whitespace: false` shows.
6. Limits: a 60,000-line change gives `FileDiff.truncated`, <= 50,000 lines; 6,000 changed files give 5,000 entries and `truncated`.
7. `blob`: text file -> text; a PNG fixture (the 67-byte 1x1 file written by the test) -> `image_base64` and `mime image/png`; a file with NUL -> `binary: true` and no text; a 9 MiB file -> `binary: true` with size; a symlink in the work tree -> `InvalidInput`; `Stage{4}` -> `InvalidInput`.
8. Injection: `path = "--output=/tmp/x"` and a branch named `--stat` as `rev` do not create files nor change output: the call returns `InvalidInput` or an empty result, and `/tmp/x` does not exist.
9. A repository config with `diff.external = touch /tmp/p2git-marker` does not run it (marker absent) and the diff still works.
10. `[M]` remove `--no-ext-diff` from the arguments: test 9 fails. `[M]` use `^1` also for root commits: test 3 fails.
Done when: tests pass, crate gates.
