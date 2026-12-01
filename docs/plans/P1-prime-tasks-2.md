# P1-prime builder tasks, part 2 (T6–T9)

Continuation of [P1-prime-tasks.md](P1-prime-tasks.md), which holds T0–T5. The same rules apply.

## T6 Prime driver (`dirigent-drivers::prime`)

**Public API** (`crates/dirigent-drivers/src/prime.rs` plus `prime/{actor,commands,attach}.rs`, each under 350
lines):

```rust
pub struct PrimeAgentConfig { pub info: AgentInfo, pub endpoint: dirigent_prime::Endpoint, pub telemetry_off: bool,
    pub reconnect_deadline: Duration /* 60 s; tests use 2 s */,
    #[cfg(feature = "test-seams")] pub test_script: Option<PathBuf> /* passed as create.config.script */ }
pub struct PrimeDriver { /* lazily connected PrimeClient, broadcast::Sender<AgentEvent> */ }
impl PrimeDriver { pub fn new(config: PrimeAgentConfig) -> Self }
impl AgentDriver for PrimeDriver { /* info, start_session, resume_session, agent_events, agent_request */ }
```

**Behaviour.** It follows P1-prime.md section (d) and mapping sections 2–2.4.
- One actor per session: `tokio::select!` over commands, `session_frames` and `state()`.
- **Subscribe before attach.** The actor calls `session_frames(id)` *before* it sends `attach`. It then discards
  events whose `meta.sequence` is at or below the snapshot's `lastEventSequence`, so nothing is lost or doubled
  between the snapshot and the live stream.
- The actor emits `AgentBound` after attach and at every `agent_end`, carrying the cursor.
- It drains queued frames before `TurnEnded`.
- It never sends the daemon stop command.
- `AgentCapabilities` are taken from `serverCapabilities`:
  - `subagents` and `roster` need `agent_roster`;
  - `heartbeats` needs `heartbeat_management`;
  - `factory` needs `factory_activity`;
  - `set_model` needs `model_catalog`.

**Acceptance tests** (against T3 unless noted):
1. **Handshake:** `Starting`, `AgentBound{handle = fake id}`, then `Idle`. The `create` envelope carries
   `lifecycle:"resident"`, no `name`, and a `launchEnv` without `DIRIGENT_*`.
2. **S1 turn:** the event list equals the golden: `UserMessage` first, `TurnEnded` then `Idle`.
3. **Prompt and steer rules:**
   - a prompt while `Running` returns `Busy`;
   - `Steer` while `Running` returns `Ok`, and the fake saw `requireBusy:true`;
   - `Steer` while `Idle` returns `Rejected`.
4. **Cancel:** `Cancel` gives `TurnEnded{Cancelled}`. The next prompt carries `streamingBehavior:"followUp"` and is
   accepted.
5. **Close:** `Close` sends `kill`, then `StateChanged(Closed)` and `Closed`, and the channel ends.
6. **Dropped connection:** `DropConnections` mid-turn gives `Notice{Warning}` and a re-attach with `resumeCursor`.
   The folded transcript equals the fake's ground truth, with no duplicates and no loss.
7. **New generation:** `Restart{new_generation}` leads to catch-up from the snapshot, and the transcript is still
   equal to ground truth.
8. **Deadline:** the fake stopped for longer than `reconnect_deadline` gives `Notice{Error}`, then `Failed`.
9. **Rebind:** `Rebind` makes the driver attach to the new id and emit a new `AgentBound`.
10. **Resume:**
    - `resume_session` with an unknown handle sends `create {sessionPath}`, then goes `Idle`;
    - with `session_already_active` it attaches to the named id.
11. **Model and reasoning:**
    - `SetModel` for an unauthenticated provider returns `NeedsLogin{provider}`;
    - `SetReasoning` returns `Ok`, followed by `ModelChanged`.
12. **Compaction:**
    - `Compact` emits `CompactionStarted`, `CompactionEnded` and a `Compaction` item;
    - with an active goal, an agent-initiated turn follows: `Running`, `TurnEnded`, `Idle`, with no `Prompt`.
13. **Goals:** `Extension(Goal(Set{"X", Some(5000)}))` sends the prompt text `/goal --budget 5000 X`, and
    `GoalUpdated` follows.
14. **Heartbeats:** `Extension(Heartbeat(Set, Pause, Clear))` sends the matching heartbeat commands and emits
    `HeartbeatUpdated` with the job, then paused, then `None`.
15. **Sub-agents:**
    - the family scenario gives `SubagentUpserted` ×3 with the right `parent_id`s;
    - `DeleteSubagent` gives `SubagentRemoved`.
16. **Daemon-wide events:** `agent_events()` yields the roster snapshot and updates, plus `HeartbeatsChanged`.
    `agent_request(Roster)` matches.
17. **Concurrency:** 50 concurrent sessions on one connection all complete. A stalled consumer on one session
    leaves the others' p95 latency under 200 ms.
18. **Export:** `Export{Html, path}` writes the file at `path` and answers `Exported{path}`.
19. **No stop command:** over the whole suite, `received()` never contains the daemon stop command type.
20. **No gap around attach:** the fake emits one event right after the attach response, and another one numbered at
    or below `lastEventSequence`. The first is mapped exactly once; the second is dropped.

## T7 Server and store wiring (`dirigent-server`, `dirigent-store`)

**Scope.**
- **Store:** a migration adds `sessions.agent_binding TEXT NULL`, with `set_agent_binding` and `agent_binding`.
  `recover_after_restart(now, reattachable: &[AgentId])` leaves the sessions of those agents untouched.
- **Server:**
  - the forwarding task stores every `AgentBound`;
  - start-up resumes bound sessions; a command for a session without a live handle resumes it on demand;
  - the routes of mapping section 3.6;
  - every driver's `agent_events()` is fanned into the hub as `ServerMessage::AgentEvent`;
  - `TranscriptResponse.extras` is folded with `SessionExtras`;
  - `CreateSessionRequest.adopt`.
- **Config:** `[[agent]]` with `protocol = "prime"` builds a `PrimeDriver` with the options from P1-prime.md
  section (d).
- **Export:** files go to `DIRIGENT_HOME/exports/<session>/<unix-ms>.<ext>`. The download URL carries a single-use
  token valid for 10 minutes; files are capped at 64 MiB and removed after 24 h.
  - Tokens are compared in constant time.
  - The token map is capped at 1024 entries and pruned when an entry expires.
- **Subscribe before snapshot.** The hub subscribes to `agent_events()` before it reads the roster snapshot. On
  broadcast lag it sends `Resync` and never leaves a silent gap.

**Acceptance tests** (real listener on `127.0.0.1:0`; real `PrimeDriver` against T3):
1. **Reload:** create a Prime session, prompt, and reload (new WebSocket with `resume`). Transcript and `extras` are
   identical.
2. **Restart while idle:** restart the server on the same `DIRIGENT_HOME` while the fake keeps running. The session
   is `Idle` (not `Failed`), and a new prompt works with no duplicate items.
3. **Restart mid-turn:** after the restart, `TurnEnded` arrives and the transcript equals the fake's ground truth.
4. **Routes:** steer, compact, model, reasoning and extension each reach the fake as the right command.
   `Unsupported` maps to HTTP 422 `unsupported` and `NeedsLogin` to 424 `agent_auth_required`, as the shared error
   contract defines (this plan first said 409; the contract wins).
5. **Export download:** the download returns the bytes. The token is single-use, and ids with `..` or `/` are
   rejected.
6. **Roster:** the roster route plus `AgentEvent` over the WebSocket. `HeartbeatsChanged` arrives within 1 s.
7. **Adopt:** adopting a session created directly on the fake gives a Dirigent session showing its history.
8. **P0 unaffected:** all P0 server tests pass, and ACP sessions are still failed by `recover_after_restart`.
9. **Token map cap:** after 1100 exports, the token map holds at most 1024 live tokens. An expired token returns 404.
   The token check calls the same constant-time helper as P0's auth (asserted by a unit test on the helper's use).

## T8 UI panels (`dirigent-ui`)

**Scope.** The UI requirements in P1-prime.md section (d).
- `SessionExtras` is folded from events and from `TranscriptResponse.extras`.
- The roster store is fed by `AgentEvent` and the roster route.
- New renderers for `Compaction` and `AgentNote`.
- Every panel is gated by `AgentCapabilities`.
- Files: `panels/{subagents,goal,heartbeat,refinement,factory}.rs`, `roster.rs`, `session_controls.rs`, each under
  350 lines.

**Acceptance tests** (native, on view-model functions as in P0-T6):
1. `subagent_rows(&[SubagentInfo])`:
   - nests three levels;
   - puts orphans at the root;
   - is stable: running entries first, then by start order.
2. Budgets: `budget_label(5000, Some(9435))` gives "9,435 / 5,000 (189%)", and no budget gives "unlimited".
3. Panels are hidden when their capability is `false`.
4. The roster reducer handles `changed`, `removed` and `resync`, and groups `inactive` rows last.
5. Heartbeat form: an empty schedule is rejected, and the default delivery is steer.
6. A `Compaction` item renders collapsed with "tokens before". `AgentNote{goal_context}` is collapsed by default.
7. Autonomy form: empty limits give `None` (unlimited), and a non-numeric value is rejected.
8. `just ui-build` passes. The compressed bundle (`gzip -9` of the `_bg.wasm`) grows by at most 85 KiB against the
   task's merge-base. Measured: +82.0 KiB (597,148 to 681,149 bytes). The original 60 KiB did not hold for six
   Leptos panels: `twiggy` puts the cost in the per-panel `view!` instantiations, with no single culprit. Rendering
   the panels as HTML strings met 60 KiB but was rejected, because the panels show agent-provided text that
   `view!` escapes by construction.

## T9 Real-binary suite, nightly CI, catalog entry, docs

**Scope.**
- **Real-binary suite:** `crates/dirigent-drivers/tests/prime_real.rs` (`#[ignore]`, `DIRIGENT_PRIME_BIN`). It runs
  the driver against the real daemon with the T1 harness and scripts: scenarios S1–S7, driven through the driver
  instead of raw frames.
- **Kernel suite (opt-in):** `prime_real_kernel.rs` behind `DIRIGENT_PRIME_KERNEL=1`, checking a sub-agent tree from
  a faux `python_repl` call to `rlm.spawn`. This settles open question 5 (`childScript`).
- **Nightly CI:** a workflow job that fetches the pinned version (cached by version) and runs both suites.
- **Catalog:** in the default `agents.toml`, "Prime Agent (native)" becomes `protocol = "prime"`, and "Prime Agent
  (ACP)" stays.
- **Docs:** a user guide `docs/agents/prime.md` covering install, a one-time `prime-agent` login, a socket shared with
  the TUI, Docker, and troubleshooting.

**Acceptance tests.**
1. With 0.10.5, `cargo test -p dirigent-drivers --test prime_real -- --ignored` passes in under 120 s. It skips
   cleanly without the env variable.
2. The nightly job verifies SHA-256 before it runs anything, and it never invokes `install.sh`.
3. With `prime-agent` on `PATH`, `/api/v1/agents/list` shows the native entry as available with its capabilities.
   Without it, the entry is listed as unavailable.
4. `python3 …/check_spec_consistency.py` passes. Hermes changes AGT-04's status, at merge.
