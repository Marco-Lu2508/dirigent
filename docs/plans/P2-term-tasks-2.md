# P2 terminal tasks, part 2: manager, limits, server service, extract and security (TERM5-TERM8)

Design: [P2-term.md](P2-term.md). Part 1 (TERM0-TERM4): [P2-term-tasks-1.md](P2-term-tasks-1.md). Part 3 (TERM9-TERM18, UI,
layout, logs, benchmarks, wave table and file ownership): [P2-term-tasks-3.md](P2-term-tasks-3.md). Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md)
"Rules for every task" and the builder brief (`/opt/data/projects/BUILDER-BRIEF.md`). Branches and commit names as in part 1.

Verified in the real code before writing (main a067fea):

- `crates/dirigent-drivers/src/sandbox/manager.rs`: `SandboxManager::ensure(&self, workspace: &Path, install_roots: &[PathBuf]) -> Result<String, SandboxError>`
  returns the **container name**. `SandboxManager::exec(self: &Arc<Self>, workspace, spec: ExecSpec) -> Result<AttachedStream, SandboxError>`
  (`manager/exec.rs:72`) returns agent streams and marks the container busy; it is not a shell API. D8 is therefore implemented with
  `ensure()` for the name and a host PTY running `docker exec -it <name> <shell>`. The design (section 1 and D8) is corrected in TERM7.
- `crates/dirigent-server/src/scripts/runner.rs`: `ScriptRunner::{new, start, stop, stop_project, output, runs}` (lines 88-186),
  `kill_process_group` imported at line 13.
- `crates/dirigent-server/src/hub.rs`: `EventHub::{new, with_start, publish, publish_global, server_seq, replay_since, subscribe}`.
- `crates/dirigent-server/src/security.rs` (36 lines): `apply(router)` adds CSP, nosniff, no-referrer, COOP and compression.
  It has no authentication. Auth for `TERM_*` and `LOG_*` is the PLAT-02 middleware, named in TERM7 (verify its function name by grep there).
- `crates/dirigent-protocol/src/routes.rs`: `ALL` list from line 58, length assertion `assert_eq!(ALL.len(), 95)` at line 163.
- Other server routers follow `Router::new().route(routes::X, post(handler))` (e.g. `settings.rs:22`, `fork.rs:69`).

## TERM5 Terminal manager and session actor (Sonnet; L; wave 2; needs TERM1, TERM2, TERM3, TERM4)

Reason for Sonnet: concurrency core (one actor per PTY, broadcast fan-out, ring of frames, shutdown ordering).

Creates: `crates/dirigent-term/tests/manager.rs`.
Modifies: `crates/dirigent-term/src/{manager,session,scrub,lib}.rs`.

Behaviour:
- `session.rs`: `TerminalActor::spawn(id, child: PtyChild, emulator: Emulator, frames: broadcast::Sender<TerminalEvent>) -> ActorHandle`.
  One tokio task per terminal. It owns `PtyChild` and `Emulator`. Loop: read up to 16 KiB from the PTY, `feed` the emulator,
  `build_frame(seq, emulator)` with `seq` incremented by 1 per emitted frame, push it into the ring and send
  `TerminalEvent::Frame(id, frame)`. Writes arrive through an `mpsc` channel (max 64 KiB per request, checked by the caller).
  On EOF or child exit: `StateChanged(id, Exited)` with `exit_code`. Actor exits when the child exited and the command channel
  is closed.
- Ring: last 256 frames or 1 MiB of serialised frames, whichever is smaller. `frames_since(seq) -> Option<Vec<TermFrame>>` returns
  `None` when `seq` is older than the ring (caller then sends `build_snapshot`).
- `manager.rs`: `TerminalManager::new(cfg: ManagerConfig)`, `ManagerConfig { scrollback: u32, max_per_session: usize (8),
  max_total: usize (64), idle_grace: Duration (30 min), max_live_without_client: Duration (24 h) }` (D13 numbers; the
  defaults are constants in `limits.rs`, TERM6).
  - `create(req: CreateRequest) -> Result<TerminalInfo, TermError>`: enforces limits (`TermError::Limit`), resolves cwd with
    `resolve_cwd`, scrubs env with `scrubbed_env` and the `ScrubRegistry`, spawns with `spawn_pty` at the requested size
    (default 80x24, clamped 1..=500), and starts the actor. `CreateRequest { session: SessionId, project: Option<ProjectId>,
    root: PathBuf, cwd_rel: PathBuf, program: String, args: Vec<String>, sandbox: bool, title: String }`. The server builds
    `program`/`args` (TERM7); this crate never reads settings.
  - `write(id, data: &[u8])`, `resize(id, TermSize)`, `close(id)` (SIGHUP then SIGKILL to the process group, then `Closed`),
    `attach(id, client: ClientId) -> broadcast::Receiver<TerminalEvent>`, `detach(id, client)`, `snapshot(id) -> TermSnapshot`,
    `frames_since(id, seq)`, `extract_text(id, from: GridPoint, to: GridPoint) -> String` (delegates to `Emulator::text_range`).
  - All lookups check `TerminalId` and the owning `SessionId`. A terminal of another session returns `TermError::NotFound`
    (the server maps it to 404; the variant is added here: `NotFound`).
- `TermError` gains `NotFound` (edit `error.rs` in TERM5; the TERM0b list is extended, not replaced).

Acceptance tests:

1. Setup: a manager with defaults; `create` a session-1 terminal running `/bin/sh -c 'printf hi; printf there'` in a temp root,
   env scrubbed. Action: wait up to 2 s. Expect: `frames_since(id, 0)` returns frames whose rows contain `hi` and `there`;
   state becomes `Exited` with exit code 0.
2. Setup: the same terminal. Action: `write(id, b"echo $((2+3))\nexit\n")` on a `/bin/sh` terminal. Expect: a frame row contains `5`.
3. Setup: a `/bin/sh` terminal. Action: `resize(id, TermSize{cols:100,rows:30})`, then `write(b"stty size\n")`. Expect: a frame
   row contains `30 100`.
4. Setup: two subscribers (`attach` twice). Action: one terminal prints `one`. Expect: both receivers get the same `seq` for the
   same frame, in order.
5. Setup: a terminal in session 1; `create` a second terminal with session 2 id and `snapshot` it using session 1's id.
   Expect: `TermError::NotFound` for the cross-session call, and the terminal of session 1 remains listed only for session 1.
6. Setup: ring of 256 frames. Action: produce 300 frames (a loop of `printf` with `sleep 0`). Action: `frames_since(id, 1)`.
   Expect: `None`; `frames_since(id, last_seq - 5)` returns exactly 5 frames with consecutive `seq`.
7. `[M]` in `session.rs`, skip `emulator.feed` for the output of the last read before emitting the frame. Test 1 fails (no `there`
   row). Restore and record the failure in the commit body.

Done when: tests 1-7 pass on Linux (`DIRIGENT_REQUIRE_PTY` set in the run); clippy `-D warnings` and fmt for `dirigent-term`.

## TERM6 Resource limits, throttle and reaping (Haiku; M; wave 3; needs TERM5)

Creates: `crates/dirigent-term/src/limits.rs`, `crates/dirigent-term/tests/limits.rs`.
Modifies: `crates/dirigent-term/src/{manager,session,lib}.rs` (call sites only, behaviour of TERM5 unchanged).

Behaviour:
- `limits.rs` holds the constants and pure helpers: `MAX_PER_SESSION = 8`, `MAX_TOTAL = 64`, `MAX_INPUT_BYTES = 64 * 1024`,
  `READ_BUF = 16 * 1024`, `OUTPUT_CAP_BYTES_PER_SEC = 16 * 1024 * 1024`, `RING_FRAMES = 256`, `RING_BYTES = 1 << 20`,
  `IDLE_GRACE = 30 min`, `MAX_LIVE_NO_CLIENT = 24 h`, and `RLIMIT_NOFILE = 1024`, `RLIMIT_NPROC = 512` (values only; applied per
  open question 3 in the design).
- `pub fn check_create(per_session: usize, total: usize) -> Result<(), TermError>` and `pub fn check_input(len: usize) -> Result<(), TermError>`.
- `pub struct Throttle` (token bucket, `fn take(&mut self, bytes: usize, now: Instant) -> Duration`): returns the pause the
  session actor must observe before its next read. Used by the actor after each read.
- Reaping in `manager.rs`: `reap(now)` closes terminals with state `Exited` and no attached client for `IDLE_GRACE`; closes
  live terminals with no client after `MAX_LIVE_NO_CLIENT` and publishes `Closed` with reason `"no client for 24 h"` (the reason is
  a fixed string, no output bytes). A `reap` call is made by a 60-second interval task started by the server (TERM7).
- `setrlimit`: checked in `/opt/data/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/pty-process-0.5.4/src/command.rs:214`.
  `pty-process` 0.5.4 has `Command::pre_exec`, but it is declared `pub unsafe fn pre_exec<F>(self, f: F)`. Calling it needs an
  `unsafe` block in `dirigent-term`, and D6 rule 4 requires the limits route to be unsafe-free. Therefore P2 does not use
  `pre_exec`: the limits are not applied in the child; TERM6 logs one `warn` line per spawn with the terminal id and
  `reason="rlimit not applied: unsafe pre_exec"` (no secrets), and the sandboxed terminals rely on the container limits (D8).
  Open question 3 in the design is answered by this check: an unsafe pre-exec needs an ADR and is not done in P2. Record the
  decision in the commit body.

Acceptance tests:

1. `check_create(8, 0)` returns `Limit("per session")`; `check_create(7, 63)` is `Ok`; `check_create(0, 64)` returns `Limit("total")`.
2. `check_input(64 * 1024)` is `Ok`; `check_input(64 * 1024 + 1)` returns `Limit("input")`.
3. `Throttle`: 32 MiB taken at `now` returns a pause of at least 1 s when the rate is 16 MiB/s; 1 byte taken after the pause returns zero.
4. `reap` with a fake clock: an `Exited` terminal with no client, 30 min later: closed; the same terminal with a client attached: kept.
5. A live terminal (`sleep 100`) with no client, 24 h later by the fake clock: closed; a `Closed` event with reason
   `"no client for 24 h"` is published.
6. Setup: manager with defaults; create 9 terminals in one session. Expect: the ninth returns `TermError::Limit`.
7. `[M]` in `limits.rs` set `MAX_PER_SESSION = 9`: test 1 and test 6 fail. Restore.

Done when: tests 1-7 pass; clippy and fmt for `dirigent-term`.
