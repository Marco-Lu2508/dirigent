# Phase 1 plan, track A2: native Prime Agent driver (AGT-04)

> **Contract names:** [P1-contracts.md](P1-contracts.md) (with [part 2](P1-contracts-2.md)) is authoritative for every shared type, variant, field, route, error code and migration number; where this plan differs, the contract wins.

Features: AGT-04 (native Prime Agent driver); prepares MA-07 (Prime heartbeats and goals next to Dirigent schedules,
P3). See [../FEATURES.md](../FEATURES.md).

Exit criterion (AGT-04 "Done when"): a Prime session survives a browser reload and a server restart, shows its live
sub-agent tree, and can be resumed, steered and compacted from the UI.

Companion documents. All of them are verified against the Prime source and the released binary:
- [P1-prime-protocol.md](P1-prime-protocol.md): (a) transport, discovery, authentication, versioning, and the
  messages for every capability, with file and line citations.
- [P1-prime-mapping.md](P1-prime-mapping.md): (c) the mapping from Prime messages to `SessionEventKind` and
  `TranscriptItem`, and the **proposed** contract additions.
- [P1-prime-tasks.md](P1-prime-tasks.md) and [P1-prime-tasks-2.md](P1-prime-tasks-2.md): (f) builder tasks with
  public API, behaviour and numbered acceptance tests.

Reference: Prime Agent (MIT) at `PrimeIntellect-ai/prime-agent`. The source was read at `f0b1850` (main,
2026-11-30). Behaviour was verified with release **0.10.5** (tag `v0.10.5`, commit `033eea17`), the stable channel on
2026-11-30. That binary ran in a temporary `HOME` with no provider credentials.

## Decisions at a glance

1. **Talk to the daemon, not to `--mode acp`.** Dirigent connects to the Prime supervisor's JSONL Unix socket. Only
   that socket carries the roster, heartbeat management, attach snapshots and exports. Prime's ACP adapter maps only
   goal, compaction, child and refinement events (`pa-daemon/src/acp/wire_events.rs:250-375`). The P0 ACP entry stays
   as a fallback.
2. **Mirror the wire types; use `pa-types` only as a pinned test oracle.** Section (b) has the reasons.
3. **No event replay exists.** Recovery after any gap is re-attach plus snapshot catch-up. The driver keeps a cursor
   in a server-persisted binding.
4. **One daemon per OS user and socket.** It is shared by every workspace and every Dirigent session. Prime already
   isolates each session in its own worker process. Dirigent starts the daemon only when none answers and never stops
   one.
5. **Contract changes are a separate gated task (T0).** The proposal is in
   [P1-prime-mapping.md](P1-prime-mapping.md) section 3. Everything else builds on T0's merged result.

## (a) Protocol in brief

Details and citations are in [P1-prime-protocol.md](P1-prime-protocol.md).
- **Transport.** `AF_UNIX` stream at `--daemon-socket`, then `PRIME_AGENT_DAEMON_SOCKET`, then
  `${TMPDIR:-/tmp}/prime-agent-<uid>/daemon.sock`. Messages are newline-delimited JSON. The server sends
  `daemon_hello` first.
- **Commands and replies.** Commands go in envelopes:
  `{"type":"command","id","protocol":{"name":"prime-agent.daemon","version":7},"clientId","command":{"type":…}}`.
  Replies are `response` frames correlated by `id`, with a typed `errorInfo`.
- **Events.** Sessions push `session_event` frames with a per-session gap-free `meta.sequence` and a
  `cursor.generation`. Daemon-wide frames are `roster_update`, `heartbeats_changed` and `model_catalog_changed`.
- **No auth token.** Access is controlled by an owner-only socket directory, a 0600 socket and a same-uid peer check.
  Dirigent must run as the daemon's user.
- **Versioning.** Protocol 7 is required, `schemaId` is informational (0.10.5 sends `protocol-7-schema-30-…`, main is
  at schema 31), and features are gated by `serverCapabilities`.

## (b) Dependency decision

**Measured** (`cargo tree -p pa-types -e normal` in the clone, and a probe crate under `/opt/data/cache/scratch`):
- **Weight.** `pa-types` 0.10.5 has 37 transitive dependencies (anyhow, libc, regex, serde, serde_json, socket2,
  thiserror, tokio "full" and their deps). **All 37 are already in Dirigent's `Cargo.lock`.** serde_json's
  `preserve_order` and `raw_value` features are already on via `agent-client-protocol`. The crate itself is about
  12.7k lines.
- **Toolchain.** Edition 2021, no `rust-version`. Prime's CI uses Rust 1.98.1. As a git dependency at `v0.10.5` it
  builds with Dirigent's 1.100.1 (probe built and ran).
- **Licence and size.** MIT (`Cargo.toml` workspace `license = "MIT"`). The git checkout is 110 MB in `CARGO_HOME`.
- **Name.** The crates.io name `pa-types` belongs to an unrelated bioinformatics crate, so Prime's crate can only
  ever be a git dependency.
- **Not wasm-safe.** It contains `unsafe` platform code and tokio/libc/socket2, so it may never reach
  `dirigent-types` or the UI.
- **`pa-daemon`: rejected.** It pulls 194 crates, including reqwest, hyper, rustls, ring, the whole engine
  (`pa-core`, `pa-ai`, `pa-agent`) and `pa-telemetry`. Its real client (`DaemonClient`) lives in `pa-tui`, which needs
  Prime's workspace-only `[patch.crates-io] crossterm` (that patch does not apply to git consumers).

**Why mirror instead of linking `pa-types` in production:**
1. **The useful payloads are untyped there.** The parts Dirigent maps are `serde_json::Value` in `pa-types`:
   session events, summaries and state, roster `changed` (`pa-types/src/daemon/outbound.rs:120-141,298-314`). Their
   real shapes live in `pa-daemon` and `pa-core` (`SessionSummary`, `AgentConnectionState`, `AgentCronJob`, child
   rows), so Dirigent has to mirror those anyway.
2. **Where it is typed, it is strict enough to drop real frames.** Replaying the 267 recorded frames through
   `pa-types` at `v0.10.5`:
   - 265 parse;
   - the `session_snapshot_chunk` frame fails on `missing field api`;
   - 15 of 68 embedded `AgentMessage`s from the scripted engine fail.

   AGENTS.md requires parsers that survive unknown or odd input, so Dirigent decodes **per message**, tolerantly.
3. **Version skew is normal.** Users run whatever `prime-agent` they installed. Within days the schema moved 30 → 31,
   and main's `pa-types` gained `retire_continuations`, which the 0.10.5 daemon answers with `Unknown daemon command`.
   Compile-time types for one revision do not remove the need for runtime tolerance and capability checks.
4. **A dev-dependency keeps the "correct by construction" check where it pays.** CI serialises every mirrored
   command and parses it back through `pa_types::daemon::DaemonCommandWire` at the pinned tag (task T2). The shipped
   binary carries no git source.

**Decision:**
- The wire mirror lives in `crates/dirigent-prime::wire`: about 40 commands and every inbound frame, tolerant
  (`#[serde(default)]`, catch-all variants). Each file carries the header
  `// Derived from Prime Agent (MIT), https://github.com/PrimeIntellect-ai/prime-agent -- translated to Rust and modified.`
- `pa-types = { git = "https://github.com/PrimeIntellect-ai/prime-agent", tag = "v0.10.5" }` goes in
  `[dev-dependencies]` only.
- Follow-ups in T1:
  - `deny.toml` (when P0-T11 lands) allows that git source;
  - in ARCHITECTURE, the overview diagram ("pa-types / pa-daemon"), the section 2 crate table ("May depend on: acp,
    types, `pa-types`") and section 3.2 ("pinned as a git dependency") are reworded to "mirrored,
    conformance-tested against a pinned `pa-types`";
  - the Prime entry in THIRD_PARTY_NOTICES changes from "`pa-types` and `pa-daemon` … linked as a pinned git
    dependency" to "wire types mirrored; `pa-types` is a test-only dependency".
- Bumping the pin is a small task: change the tag, run the conformance and fixture tests, and refresh the fixtures
  with the real-binary recorder (T1).

## (c) Mapping and contract proposal in brief

Details are in [P1-prime-mapping.md](P1-prime-mapping.md).
- **What maps onto P0 types today:** turns, streamed text and thinking (delta or full-text diff), tool and bash
  cards, retries, stop reasons, close and failure.
- **What needs typed additions.** The proposal (task T0) adds:
  - for re-attach: `AgentBound(AgentBinding)` and `TranscriptReplaced`;
  - for compaction: `CompactionStarted`/`CompactionEnded`, plus `TranscriptItem::Compaction`;
  - for the model: `ModelChanged`;
  - for Prime state: `GoalUpdated`, `AutonomyUpdated`, `SubagentUpserted`/`SubagentRemoved`, `RefinementUpdated`
    and `HeartbeatUpdated`;
  - the transcript item `TranscriptItem::AgentNote`;
  - a `SessionExtras` reducer;
  - daemon-wide `AgentEvent` (roster, heartbeats changed, model catalogue changed, status);
  - new `SessionCommand` variants: `Steer`, `SetModel`, `SetReasoning`, `Compact`, `AbortCompaction` and
    `Extension`;
  - new `AgentDriver` methods: `resume_session`, `agent_events` and `agent_request`;
  - new `DriverError` variants: `Unsupported`, `Rejected` and `NeedsLogin`;
  - capability flags, and the matching protocol routes and `ServerMessage::AgentEvent`.
- **Rules:** every addition is additive, typed and wasm-safe, with no raw JSON for the UI.

## (d) Driver design

### Components

| Component | Crate / module | Role |
|---|---|---|
| Wire mirror | `dirigent-prime::wire` | tolerant serde types; `parse_line` never panics |
| Endpoint | `dirigent-prime::endpoint` | socket resolution (same order as Prime), detached start when absent, same-uid peer check |
| Client | `dirigent-prime::client` | **one connection actor per endpoint**: request correlation, per-session and daemon-wide demultiplexing, reconnect |
| Mapper | `dirigent-prime::map` | pure frame → `SessionEventKind` functions, `MapState`, snapshot catch-up |
| Driver | `dirigent-drivers::prime` | `PrimeDriver: AgentDriver`; **one actor per Dirigent session**, all sharing the endpoint's client |
| Fake daemon | `dirigent-fake-prime` | scripted test daemon (section e) |

### Daemon lifecycle (per user and workspace)

- **One daemon per OS user and socket.** Prime's supervisor already runs one worker process per active session and
  restarts workers with backoff, so AGT-07's "one process per session" is met by Prime. Dirigent never starts one
  daemon per workspace or per session. A workspace is just a session `cwd`.
- **Configuration.** Each `[[agent]]` entry with `protocol = "prime"` has:
  - `command` (default `prime-agent`);
  - `prime.socket`, default: Prime's own resolution, i.e. the same daemon as the user's Prime TUI, so TUI sessions
    show up in the roster and can be adopted;
  - `prime.agent_dir`, default: Prime's own;
  - `prime.spawn` (`if_absent` | `never`) and `prime.telemetry` (`inherit` | `off`).
  - **Docker image default:** socket and agent dir under `DIRIGENT_HOME/prime/`.
- **Start.** If connecting fails with "absent" and `spawn = if_absent`, Dirigent starts the daemon:
  - command: `<command> --mode daemon --daemon-socket <socket>`, via `std::process::Command` with
    `process_group(0)` (a safe API; Dirigent forbids `unsafe`);
  - stdin and stdout go to null, stderr is appended to `DIRIGENT_HOME/logs/prime-daemon.log`;
  - environment: only `PATH`, `HOME`, `LANG`, `TMPDIR`, `PRIME_AGENT_CODING_AGENT_DIR` (when configured) and the
    agent entry's `env`;
  - **no `kill_on_drop`.** The daemon must outlive Dirigent, so sessions survive a server restart;
  - Dirigent then waits for a hello for up to 30 s, polling every 25 ms.
- **Stop.** Dirigent never sends the daemon stop command, never replaces a "stale" daemon, and never kills the
  supervisor.
- **Compatibility check.** Protocol name and version 7 are required. Otherwise `DriverError::Protocol("Prime daemon
  at <socket> speaks protocol N; Dirigent supports 7")`. Features are gated by `serverCapabilities`, and the
  `schemaRevision` is logged with a warning when it is below 30.

### Sessions

- **Start.** `create {config: {cwd}, lifecycle: "resident", launchEnv, telemetryDisabled?}`. There is no `name`.
  `launchEnv` is the agent entry's env plus `StartSession.env`: never Dirigent's own process env, never `DIRIGENT_*`,
  never `PRIME_AGENT_INTERNAL_*`.
- **Attach.** Then `attach` with `[attach_snapshot, event_sequence, slim_attach, chunked_snapshot,
  windowed_snapshot]`, and the extras reads (`heartbeat_get`, `get_rlm_children`).
- **Then the driver emits:** `AgentBound` and `Idle`, or `Running` if the session is already streaming. Driver
  errors map as in P0: `NotFound` (binary missing), `Spawn` (daemon unreachable, or the `cwd` is not a directory),
  `Protocol`.
- **One attach per Dirigent session per connection.** Browser tabs are fanned out by the hub. Another client, for
  example the Prime TUI, may attach to the same session at the same time. Its prompts appear as user messages from
  elsewhere.
- **Prompts.** A prompt always sends `streamingBehavior: "followUp"`, so admission survives `abort` and `compact`.
  A prompt while `Running` returns `Busy` (P0 contract). `Steer` sends `steer {requireBusy: true}`.
- **Close.** `Close` sends `kill`. The session file stays resumable through `list_saved_sessions` and
  `create {sessionPath}`.

### Reconnect and crash handling

- **Connection actor.**
  - On EOF or an I/O error, every pending request fails with `ConnectionLost` and is never retried. A prompt must not
    run twice; Prime's own client does the same (`pa-tui/src/daemon_client.rs:557-598`).
  - It reconnects with jittered backoff from 0.5 s to 10 s. It starts the daemon again only if Dirigent started it.
  - After reconnecting it re-subscribes to the roster and notifies every session actor.
- **Session actor.**
  - On a lost connection it emits `Notice{Warning}`.
  - On reconnect it re-attaches with `resumeCursor`. On `complete`, nothing is lost; otherwise it catches up from the
    snapshot (mapping section 2.2).
  - After 60 s without success: `Notice{Error}` and `Failed`.
  - `session_binding` swaps the handle and re-emits `AgentBound`.
  - `session_recovering` and `worker_overloaded` retry the attach up to 5 times with backoff.
- **Verified basis:**
  - a SIGKILLed supervisor leaves workers alive;
  - a new supervisor re-registers them within 2 s;
  - `attach` then returns a full snapshot.
- **Backpressure.** The client reader never blocks on one session. Each session channel holds 1024 frames. When it
  is full, frames for that session are dropped and the actor receives one `Lagged`, which triggers a re-attach and
  catch-up: never a silent gap. Other limits:
  - in-flight requests are capped at 4096 (`Busy` above that);
  - one input line is capped at 32 MiB (`chunked_snapshot` keeps snapshots at 512 KiB per line);
  - the per-session sub-agent list is capped at 512.

### Server restart (SES-01 for Prime)

- **Persist the binding.** The server persists the latest `AgentBound` per session in a new store column.
- **Do not fail resumable sessions.** `recover_after_restart` skips sessions whose agent reports `reattach`.
- **Resume.** At start-up, and on demand at the first command, the server calls `resume_session(binding)`. It
  attaches to the handle, then falls back to `create {sessionPath}`, then to the `session_already_active` id.

### Security

- **Same user only.** The Prime socket accepts any process of its user, so Dirigent's own token protects only
  Dirigent's API. The peer check refuses a socket owned by another uid.
- **Export paths.** They are chosen by the server under `DIRIGENT_HOME/exports/<session>/`, never by the browser.
- **Test seam.** `config.script`, Prime's test seam, is exposed only behind the `test-seams` cargo feature, never in
  release builds.
- **Credentials.** They stay in Prime's agent dir (AGT-08). A missing login surfaces as `NeedsLogin {provider}`, and
  the UI says "sign in with `prime-agent` once".

## (d) UI requirements

Every panel is shown only when the matching capability flag is set. The panels fold `SessionExtras` and
`AgentEvent`s, so a browser reload rebuilds them from `TranscriptResponse.extras` and the roster route.

- **Session header.** It holds:
  - a model picker (`get_available_models`) and a reasoning select (`availableThinkingLevels`);
  - **Compact** with optional instructions, and Abort while compaction runs;
  - an **Autonomy** toggle with a limits form (continuations, turns, tokens, timeout; "unlimited" when empty);
  - **Export** (HTML or JSONL download).
- **Sub-agents panel.** A live tree built from `SubagentInfo.parent_id`, with three or more levels. Each row shows
  name, status chip, model, duration and answer preview, with Cancel and Delete actions. Clicking a row adopts the
  child as a read-mostly Dirigent session.
- **Goal panel.** Shows objective, status, a tokens-used/budget progress bar, time used and continuations. Actions:
  set (objective plus optional budget), pause, resume, clear.
- **Heartbeat panel.** Shows schedule (`every 30m`, cron or once), prompt, delivery (steer or follow-up), next and
  last run, run count, status and last error. Actions: set, pause, resume, clear. A daemon-wide heartbeat list
  (`heartbeats_list`) sits on the Prime agent page.
- **Refinement panel.** Shows the latest status, summary and applied edits, and has **Refine** with instructions.
- **Roster** (one per Prime agent, in the sidebar). Lists every daemon agent (running, idle or inactive) with its
  activity label, `cwd`, parent/child nesting and usage. **Open** adopts a session started elsewhere.
- **Factory panel.** Only when the capability is present. A read-only overview, polled every 2 s while visible.
- **Transcript.** `Compaction` items show the summary collapsed with "tokens before". `AgentNote` rows are collapsed
  for `goal_context`. Bash runs render as terminal tool cards.

## (e) Test strategy (no model calls, no credentials)

| Layer | What | Runs |
|---|---|---|
| 1. Recorded fixtures | Real 0.10.5 frames, anonymised, in `crates/dirigent-prime/tests/fixtures/*.jsonl`. Recorded by the T1 harness from seven scenarios (S1–S7, below) | committed; refreshed when the pin moves |
| 2. Wire conformance | Every mirrored command round-trips through `pa_types::daemon::DaemonCommandWire` at the pinned tag. Every fixture frame parses. Fuzzed lines never panic | every PR |
| 3. Mapper goldens | fixture event streams → expected `SessionEventKind` lists (JSON goldens) | every PR |
| 4. Fake daemon | `dirigent-fake-prime` replays the recorded turns with live sequencing and scripted state, including what the real binary cannot show without its Python kernel (a 3-level sub-agent family, factory runs). It also injects faults: dropped connection, new generation, `session_binding`, `daemon_closing`, unknown command, unauthenticated model, malformed message, slow reply | every PR (client, driver, server end-to-end) |
| 5. Real binary | `#[ignore]` suites that need `DIRIGENT_PRIME_BIN`. `scripts/fetch-prime-agent.sh <version>` downloads the release tarball from the installer's channel and checks its SHA-256. It **never runs `install.sh`**, which stops running daemons and edits `~/.local/bin`. Each run uses a temp `HOME`/`TMPDIR`/agent dir with `DO_NOT_TRACK=1 PI_OFFLINE=1 PRIME_AGENT_TELEMETRY=0` and the engines `config.script` (scripted) and `{"engine":"faux"}` | locally and in a nightly CI job |
| 6. Real binary plus kernel | Sub-agent tree end to end: a faux response calls `python_repl` with `rlm.spawn`. Needs the kernel venv (`prime-agent --prime-agent-bootstrap`, one-time network). Optional, opt-in with `DIRIGENT_PRIME_KERNEL=1` | nightly, opt-in |

**What the throwaway experiment showed works model-free with the real 0.10.5 binary:** these are the seven scenarios
the recorder must reproduce.
- **S1** daemon start, hello, `list`, roster subscribe, `create`, `attach` with snapshot, a scripted turn with a tool
  call, every `get_*`;
- **S2** heartbeats set, get, list and pause, including the `heartbeats_changed` broadcasts;
- **S3** compaction with an active goal and the goal-continuation turn;
- **S4** faux streaming deltas, `/goal --budget` reaching `budget_limited`, `/autonomous on|status`, `/compact`,
  `set_thinking_level`, and `set_model` refused with `model_provider_unauthenticated`;
- **S5** exports, re-attach with the current cursor (`complete`) and with a stale one (`unavailable`), and a chunked
  snapshot;
- **S6** supervisor SIGKILL, a new supervisor, the session listed again, re-attach;
- **S7** `kill`, then `list {all}` showing `archived`.

**What it did not show:**
- a real sub-agent tree: it needs the kernel, and faking `runtimeMetadata` is ignored;
- factory runs: opt-in, and they need the kernel;
- refinement: it spawns a child;
- slash commands under the scripted engine, which ignores them.

Those paths use the fake daemon (layer 4) and the optional layer 6.

## (f) Task graph

| Task | Title | Crates | Depends on | Size | Builder |
|---|---|---|---|---|---|
| T0 | Contract additions (approved subset of the proposal) | `dirigent-types`, `dirigent-protocol`, `dirigent-drivers/src/lib.rs` | approval | M | Haiku |
| T1 | Real-Prime harness, fetch script, fixtures | `dirigent-prime` (new: skeleton and tests), `scripts/` | none | S | Haiku |
| T2 | Wire mirror and conformance | `dirigent-prime::wire` | T1 | M | Haiku |
| T3 | Fake Prime daemon | `dirigent-fake-prime` (new) | T1 | M | Haiku |
| T4 | Endpoint and daemon client | `dirigent-prime::{endpoint, client}` | T2, T3 | L | Sonnet (concurrency core) |
| T5 | Mapper and snapshot catch-up | `dirigent-prime::map` | T0, T2 | M | Haiku |
| T6 | Prime driver | `dirigent-drivers::prime` | T0, T4, T5 | L | Sonnet (protocol and concurrency core) |
| T7 | Server and store wiring | `dirigent-server`, `dirigent-store` | T0, T6 | M | Haiku |
| T8 | UI panels | `dirigent-ui` | T0 (T7 for live wiring) | L | Haiku |
| T9 | Real-binary suite, nightly CI, catalog entry, docs | `dirigent-drivers/tests`, `.github`, `docs/` | T6, T7 | S | Haiku |

**Waves:**
- Wave 0: T0 and T1.
- Wave 1: T2, T3 and T8 (T8 against T0 types).
- Wave 2: T4 and T5.
- Wave 3: T6.
- Wave 4: T7.
- Wave 5: T9, and T8's final wiring.

**Critical path:** T1 → T2 → T4 → T6 → T7 → T9.

Sizes:
- **S:** up to about 400 changed lines;
- **M:** up to about 900;
- **L:** up to about 1500, split if a first attempt stalls.

The full task specifications are in [P1-prime-tasks.md](P1-prime-tasks.md) (T0–T5) and
[P1-prime-tasks-2.md](P1-prime-tasks-2.md) (T6–T9).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the P0 rules ([P0.md](P0.md) "Rules for every task").
- Only T0 may touch `dirigent-types`, `dirigent-protocol` or `dirigent-drivers/src/lib.rs`, and only after approval.
- Files stay under about 400 lines. Derived files carry the Prime header from section (b).
- No test may need a model, credentials or network, except the opt-in layers 5 and 6.
- Never send the daemon stop command, never run Prime's `install.sh`, and never touch a real `~/.prime`.

## Open questions

1. **Shared or owned daemon by default on bare metal.** Sharing gives TUI-started sessions in the roster and
   adoption. Owning avoids a user's TUI replacing a daemon with a different `schemaId` while Dirigent uses it (the TUI
   stops idle "stale" daemons). Proposal: shared, with `owned` in the Docker image.
2. **Sandbox containers (AGT-07).** A daemon inside a per-workspace container needs a matching uid for the peer
   check, or a mounted socket directory. Alternatively, keep Prime on the host. To be decided with AGT-07.
3. **Adoption of sub-agents.** Should clicking a child open a full Dirigent session (attach to its
   `activeSessionId`), or a read-only transcript view? The proposal says read-mostly: prompts are allowed, but
   Prime's parent owns the child.
4. **Fixture refresh cadence.** Should the nightly job also run the newest stable release (`<base>/stable`) and open
   an issue on drift?
5. **`childScript` seam.** `create.config.childScript` is a durable create key (`worker_lifecycle.rs:281`), and
   spawned children inherit it as their own `script` (`rlm_children/lifecycle.rs:118-123`). Does it make layer 6
   fully deterministic? To be verified in T9.
6. **Approval of T0's subset.** In particular `TranscriptReplaced`: it rewrites history in the event log. The
   alternative is append-only catch-up with a visible gap notice.
