# P2 terminal tasks, part 1: contracts, PTY and emulator core, sessions, server (TERM0-TERM8)

Design: [P2-term.md](P2-term.md) (decisions D1-D13, modules, routes, types, security, tests). Part 2: [P2-term-tasks-2.md](P2-term-tasks-2.md)
(TERM5-TERM8); part 3: [P2-term-tasks-3.md](P2-term-tasks-3.md) (TERM9-TERM18). Rules and task format: [P2-git-tasks-1.md](P2-git-tasks-1.md) "Rules for every task" (same rules apply here).
Builder brief: `/opt/data/projects/BUILDER-BRIEF.md` (environment prefix, batch mode, scratch `/opt/data/cache/scratch/<task-id>/`,
mutation runs, gates).

Branch per task `feat/ENG-06-<slug>` (ENG-06 terminals, ENG-08 layout, PLAT-09 logs), Conventional Commit naming the task, for
example `feat(term): redaction scanner (TERM1)`. Tests never use the network, the user's shell rc files or the host
environment: children run with `env -i` and `ENV=` unset.

Shared-file ownership (also in the wave table of tasks-2): `Cargo.toml`, `docs/ARCHITECTURE.md` section 1-2 rows and
`crates/dirigent-types/src/{lib,settings,terminal,logs,layout}.rs` and `crates/dirigent-protocol/src/routes.rs` are changed
only by TERM0 and TERM0b. `crates/dirigent-ui/src/state.rs` is changed by TERM11 and TERM14, never in the same wave.

## TERM0 Contract additions (Sonnet; L; wave 0; needs: none)

Creates: `crates/dirigent-types/src/terminal.rs`, `crates/dirigent-types/src/logs.rs`, `crates/dirigent-types/src/layout.rs`,
`crates/dirigent-types/tests/p2_term.rs`, `crates/dirigent-types/tests/golden_term/*.json` (one file per type in test 2),
`crates/dirigent-protocol/src/api/term.rs`, `crates/dirigent-protocol/src/api/logs.rs`.
Modifies: `crates/dirigent-types/src/{lib,global,settings,settings_patch}.rs`, `crates/dirigent-protocol/src/{api,routes}.rs`,
`crates/dirigent-ui/src/state.rs` (one placeholder arm each: `GlobalEvent::Terminal(_) => {}` and `GlobalEvent::Logs(_) => {}` in
`apply_global`, replaced by TERM11 and TERM14), `docs/ARCHITECTURE.md` (section 2: `dirigent-term` row text "PTY management and VT
emulation (alacritty_terminal), screen-diff streaming; depends on dirigent-types"; new row `dirigent-redact`: "secret redaction for
logs and terminals; no dependencies").

Behaviour: implement the types of [P2-term.md](P2-term.md) section 5 with the serde rules stated there (`snake_case`, `#[serde(default)]`
on every new `Settings` field). `TerminalSettings` and `LayoutState` with their defaults (`LayoutState` default: a horizontal split
of `Pane { panel: Sessions }` and `Pane { panel: Terminal }` at ratio 0.25). `Settings::validate` ranges: `scrollback` 1000..=10000,
`idle_minutes` 5..=1440, split `ratio` 0.1..=0.9 (validated in the layout patch). `GlobalEvent::Terminal(TerminalEvent)` and
`GlobalEvent::Logs(LogEvent)` appended last in `GlobalEvent`. `TerminalEvent { Created(TerminalInfo), StateChanged(TerminalId, TerminalState),
Frame(TerminalId, TermFrame), Closed(TerminalId) }` and `LogEvent { Appended(LogEntry) }`.

Routes: the 13 constants of [P2-term.md](P2-term.md) section 4 (`TERM_*` 10 constants, `LOG_QUERY`, `LOG_CLEAR`, `LOG_DOWNLOAD`) with a
doc comment per constant naming body and response, path `/api/v1/...` as in the table, added to `ALL` in `routes.rs`. Before editing,
read the current length N of `ALL` and the length assertion; the new assertion is N + 13 (both read from `routes.rs`, not assumed).
Route constants for the layout use the existing settings patch route; no new route.

Acceptance tests:

1. Every new type round-trips through `serde_json` (`p2_term.rs`, one `round_trip` call per type with a hand-built value).
2. Golden files: `TermFrame` (one row with a 256-colour run and one wide character), `TermSnapshot`, `CellRun` with `Color::Rgb`,
   `TerminalInfo` (state Exited with exit code 3), `LogEntry` (with two fields), `LayoutState` (default and a nested split),
   `AttachExcerpt` (truncated true), `TerminalEvent::Frame`: `to_string_pretty` bytes equal the committed file.
3. Compatibility: `Settings` JSON without `terminal` or `layout` keys decodes to the defaults; the P0 to P2 git golden files still pass
   (`cargo test -p dirigent-types`).
4. `Settings::validate` rejects `scrollback: 999`, `scrollback: 10001`, `idle_minutes: 4`, a layout ratio of `0.05`, and accepts the
   boundary values 1000, 10000, 5, 1440, 0.1, 0.9.
5. Routes: `routes_are_unique_and_versioned` passes with the new length; every `TERM_*` constant starts with `/api/v1/terminals`,
   every `LOG_*` constant starts with `/api/v1/logs`; a test lists the 13 constants and checks each appears in `ALL`.
6. `cargo check -p dirigent-types --target wasm32-unknown-unknown` and `cargo check -p dirigent-ui` succeed.
7. `[M]` change `#[serde(rename_all = "snake_case")]` of `LogLevel` to `camelCase`: test 2 fails. Remove `#[serde(default)]` from
   `Settings.terminal`: test 3 fails.

Done when: tests 1-7 pass; `just fmt-check`; clippy for `dirigent-types dirigent-protocol dirigent-ui` (wasm clippy for the UI) and
tests for the same crates pass.

## TERM0b Crate shells, pins and dependency check (Haiku; S; wave 0; needs: none)

Creates: `crates/dirigent-term/Cargo.toml`, `crates/dirigent-term/src/{lib,error,env,cwd,spawn,emulator,frame,manager,session,scrub}.rs`,
`crates/dirigent-redact/Cargo.toml`, `crates/dirigent-redact/src/{lib,keys,values,scan}.rs`.
Modifies: `Cargo.toml` (members; `[workspace.dependencies]` entries `dirigent-term` and `dirigent-redact` with path and version `0.0.1`;
`alacritty_terminal = "=<version>"` pinned exactly, see below), `Cargo.lock` (regenerated).

Behaviour: the shells are empty modules holding only `//!` docs, except `lib.rs` (declares modules, `#![deny(missing_docs)]`) and
`error.rs` (`TermError` enum with thiserror: `Spawn(String)`, `CwdOutsideRoot`, `CwdNotFound`, `Limit(&'static str)`, `NotRunning`,
`Io(std::io::Error)`; a `TermError::is_limit()` method). `dirigent-term` depends on `dirigent-types`, `pty-process` (`=0.5.4`, feature
`async`), `rustix` (feature `process`, `termios`), `tokio`, `thiserror`, `tracing`, `alacritty_terminal`. `dirigent-redact` has no
dependencies at all.

Dependency check, recorded in the commit body: crates.io metadata of `alacritty_terminal` (latest release with Apache-2.0 licence),
its direct dependencies and the count of crates added to `Cargo.lock`; the pinned version is the one the check approves. If the
crate is not reachable from the builder's environment, stop and report; do not guess a version. The PR sentence gives size and
build time.

Acceptance tests:

1. `cargo check -p dirigent-term -p dirigent-redact --all-targets` succeeds.
2. `cargo tree -p dirigent-redact` lists no dependencies.
3. `cargo tree -p dirigent-term -e normal` lists `alacritty_terminal` at the pinned exact version and `pty-process` at `0.5.4`.
4. `TermError::is_limit()` is true only for `Limit`.
5. `cargo clippy -p dirigent-term -p dirigent-redact --all-targets -- -D warnings` passes.
6. `[M]` add `tokio` to `dirigent-redact`'s dependencies: test 2 fails.

Done when: tests 1-6 pass; `just fmt-check`; the commit body contains the dependency check result.

## TERM1 Redaction scanner (Haiku; M; wave 1; needs TERM0b)

Creates: `crates/dirigent-redact/tests/redact.rs`, `crates/dirigent-redact/tests/fixtures/secrets.txt` (50 secret-shaped strings,
generated from format templates with random-looking fake bodies; no real key format is copied from a provider documentation page
except the public prefixes listed below).
Modifies: `crates/dirigent-redact/src/{keys,values,scan,lib}.rs`.

Behaviour (`dirigent-redact`, pure functions, no regex crate; hand-written scanner, linear time, no allocation per byte):
- `redact_text(input: &str, exact: &SecretSet) -> Cow<str>`: replaces each match with `[redacted]`; returns `Borrowed` when nothing
  matched.
- `redact_field(key: &str, value: &str) -> Cow<str>`: whole value replaced when the key contains one of `token`, `secret`, `password`,
  `passwd`, `api_key`, `apikey`, `authorization`, `cookie`, `credential`, `private_key`, or ends with `_KEY` or `_TOKEN` (case-insensitive).
- Value patterns: `Bearer <token>`, `Basic <base64>`, prefixes `sk-`, `sk_live_`, `ghp_`, `gho_`, `ghu_`, `ghs_`, `github_pat_`,
  `xoxb-`, `xoxp-`, `AKIA` followed by 16 uppercase letters or digits, `AIza` followed by 35 characters, URL userinfo
  (`scheme://user:pass@`) keeping the scheme and host, PEM blocks (`-----BEGIN ... PRIVATE KEY-----` to `-----END`), three-part
  base64url JWT shapes starting with `eyJ`.
- `SecretSet`: a set of exact values (for scrubbed environment values). Values shorter than 8 bytes are ignored and the caller is told
  by the return of `SecretSet::insert` (`Err(TooShort)`).

Acceptance tests:

1. `tests/fixtures/secrets.txt`: every one of the 50 lines, embedded in a sentence, is redacted: the output does not contain the
   secret body (`redact_text` output contains no substring of length 12 from the secret).
2. `redact_field("OPENAI_API_KEY", "x")`, `("Authorization", "y")`, `("db_password", "z")` return `[redacted]`; `("path", "/tmp/a")`
   returns the input unchanged.
3. URL `https://user:hunter2@example.com/x` becomes `https://[redacted]@example.com/x`; a URL without userinfo is unchanged.
4. A PEM block spanning three lines is replaced as one `[redacted]`; text after the END line is kept.
5. `SecretSet` with `"abc"` returns `Err(TooShort)`; with an 18-byte value, a later `redact_text` containing it redacts it.
6. Fuzz-like test: 10,000 generated inputs (random printable ASCII up to 4 KiB, seeded) never panic; per input, runtime is linear
   (2x input size takes at most 3x time over 100 repetitions, a loose check that catches quadratic code).
7. `[M]` remove the `sk-` prefix from `values.rs`: test 1 fails for the `sk-` fixture lines.

Done when: tests 1-7 pass; clippy and fmt for `dirigent-redact`; `just` redact gate.

## TERM2 Environment scrubbing and working-directory guard (Haiku; M; wave 1; needs TERM0b)

Creates: `crates/dirigent-term/tests/env.rs`, `crates/dirigent-term/tests/cwd.rs`.
Modifies: `crates/dirigent-term/src/{env,cwd,scrub}.rs`.

Behaviour:
- `scrubbed_env(host: &[(String,String)], extra: &[(String,String)], secrets: &mut SecretSet) -> Vec<(String,String)>`: starts
  empty; copies allowlist `PATH` (fallback `/usr/local/bin:/usr/bin:/bin` if unset), `HOME`, `LANG`, `LC_ALL`, `USER`, `LOGNAME`,
  `SHELL`, `TMPDIR`; adds `TERM=xterm-256color`, `COLORTERM=truecolor`; then `extra` entries whose key is not on the denylist
  (`*TOKEN*`, `*SECRET*`, `*PASSWORD*`, `*KEY*`, `*CREDENTIAL*`, `AWS_*`, `*_API_*`, `OPENAI_*`, `ANTHROPIC_*`, `GITHUB_*`, case-insensitive).
  Every dropped value is inserted into `secrets` (short values ignored as in TERM1).
- `resolve_cwd(root: &Path, requested: &Path) -> Result<PathBuf, TermError>`: canonicalises `root` and `requested` (joined to root when
  relative); rejects when the canonical result is not inside the canonical root (`CwdOutsideRoot`); rejects a missing path
  (`CwdNotFound`); symlinks resolving outside are rejected through the canonical check.
- `scrub.rs`: `ScrubRegistry` wrapping `SecretSet` behind a `Mutex`, used by the manager (TERM5).

Acceptance tests:

1. `scrubbed_env` with host `[("PATH","/bin"),("HOME","/h"),("GITHUB_TOKEN","ghp_x..."),("MY_PASSWORD","hunter22"),("FOO","1")]` and
   empty extra returns exactly `PATH`, `HOME`, `TERM`, `COLORTERM` (no `FOO`: not allowlisted).
2. `extra` with `OPENAI_API_KEY=sk-...` and `ANTHROPIC_MODEL=x` returns the second only when `ANTHROPIC_MODEL` is allowlisted; it is
   not, so the result is empty of both (assert exactly).
3. `PATH` unset in host: the result contains `PATH=/usr/local/bin:/usr/bin:/bin`.
4. Dropped values are present in `secrets` (a `redact_text` of a log line containing the value gives `[redacted]`).
5. `resolve_cwd(root, "src")` for an existing directory returns the canonical `root/src`; `"../etc"` returns `CwdOutsideRoot`;
   `"missing"` returns `CwdNotFound`; a symlink `root/link -> /tmp` returns `CwdOutsideRoot` (both in a temp dir; fixtures created by
   the test).
6. An absolute requested path inside root is accepted; the same path outside is rejected.
7. `[M]` remove `"KEY"` from the denylist: test 2 fails.

Done when: tests 1-7 pass; clippy and fmt for `dirigent-term`.

## TERM3 PTY spawn (Sonnet; M; wave 1; needs TERM0b)

Creates: `crates/dirigent-term/src/spawn.rs` is written here (replacing the shell), `crates/dirigent-term/tests/pty.rs`.
Modifies: `crates/dirigent-term/src/{lib,error}.rs`.

Behaviour: `SpawnSpec { program: String, args: Vec<String>, cwd: PathBuf, env: Vec<(String,String)>, size: TermSize }` and
`spawn_pty(spec: &SpawnSpec) -> Result<PtyChild, TermError>` using `pty-process` (async). `PtyChild` offers `read(&mut self, buf: &mut [u8])`
(async, returns 0 on EOF), `write_all(&mut self, data: &[u8])` (async), `resize(&mut self, size: TermSize)`, `signal_group(&self, sig)`
(kills the whole process group via `rustix::process::kill_process_group`), `try_wait(&mut self) -> Option<i32>` (exit code, or the
signal number + 128), `pid(&self) -> u32`. The child is a session leader (pty-process behaviour; verified in TERM0b notes). The
program is never run through a shell unless the caller passes `sh -c` explicitly. Output read buffer is 16 KiB.

Acceptance tests:

1. Spawn `/bin/sh -c 'printf hello'` with `env -i`-style env (`PATH` only); read until EOF gives `hello`; `try_wait` after EOF gives `Some(0)`.
2. `write_all(b"echo $((2+3))\nexit\n")` to `/bin/sh` yields `5` in the output.
3. `resize(TermSize{cols:100,rows:30})` then `stty size` run through `sh -c 'stty size'` prints `30 100`.
4. `signal_group(SIGTERM)` on `sleep 30` terminates it within 2 s; `try_wait` returns `Some(143)` (signal 15 + 128).
5. A child that spawns `sleep 30 &` in background: `signal_group(SIGKILL)` kills both (the background job's pid, read with `pgrep -g`
   at the child's pgid, is gone after 2 s).
6. A nonexistent program returns `Err(TermError::Spawn(_))`, never a panic.
7. `[M]` replace `kill_process_group` by killing the child pid only: test 5 fails.

Done when: tests 1-7 pass on Linux; clippy and fmt; tests skip with a printed reason only when `/bin/sh` is absent and
`DIRIGENT_REQUIRE_PTY` is unset (CI sets it).

## TERM4 Emulator and screen-diff frames (Haiku; M; wave 1; needs TERM0b)

Creates: `crates/dirigent-term/tests/emulator.rs`, `crates/dirigent-term/tests/frames.rs`, `crates/dirigent-term/tests/fixtures/vt/*.bin`
(byte captures written by the test from fixed strings: a 256-colour line, `\x1b[?1049h` alternate screen, a wide CJK line, a
cursor move sequence).
Modifies: `crates/dirigent-term/src/{emulator,frame}.rs`.

Behaviour: `Emulator::new(size: TermSize, scrollback: u32)` wraps `alacritty_terminal::Term`; `feed(&mut self, bytes: &[u8])` drives the
`vte` parser that `alacritty_terminal` exposes (exact parser type fixed by the pinned version, read from the crate source in
`~/.cargo/registry`); `resize`; `take_damage(&mut self) -> Vec<RowDamage>` (row damage since last call, then reset); `cursor()`;
`alt_screen()`; `text_range(from, to, max_bytes) -> String` (trailing spaces trimmed per row, capped, no ANSI).
`build_frame(seq, &mut Emulator) -> TermFrame` merges damaged cells of a row into `CellRun`s of equal attributes; `build_snapshot(seq,
&Emulator) -> TermSnapshot` reads the full visible grid and `history_lines`. Colour mapping: `Color::Default`, `Indexed(u8)`, `Rgb`.
Wide characters: the spacer cell is not emitted as a run of its own.

Acceptance tests:

1. Feeding `"\x1b[31mred\x1b[0m"` then `take_damage` gives one row with a run `text "red"`, `fg Indexed(1)`.
2. `\x1b[38;5;196m` yields `Indexed(196)`; `\x1b[38;2;1;2;3m` yields `Rgb(1,2,3)`.
3. A CJK line `"漢字"` yields two wide cells; the run text is `"漢字"` and the next run starts at column 4.
4. `\x1b[?1049h` sets `alt_screen()` true; `\x1b[?1049l` sets it false.
5. `take_damage` twice in a row: the second call returns an empty vec.
6. `text_range` of row 0 columns 0..5 after `"hello   world"` returns `"hello"`; `max_bytes: 3` truncates to 3 bytes at a char boundary.
7. `[M]` in `build_frame`, merge runs ignoring attribute differences: test 1 or 2 fails.

Done when: tests 1-7 pass; clippy and fmt.
