# Phase 1 plan: native Hermes Agent driver (P1-A3)

> **Contract names:** [P1-contracts.md](P1-contracts.md) (with [part 2](P1-contracts-2.md)) is authoritative for every shared type, variant, field, route, error code and migration number; where this plan differs, the contract wins.

Features: AGT-05 (native Hermes driver) plus the Hermes parts of AGT-02 (detection), AGT-08 (model and effort
pickers), CHAT-02 (steer and queue), CHAT-05 (usage meter, compaction), SES-01 and SES-02 (resume, history). See
[../FEATURES.md](../FEATURES.md). Verified facts with source citations: [P1-hermes-interfaces.md](P1-hermes-interfaces.md).
Builder task specifications: [P1-hermes-tasks.md](P1-hermes-tasks.md).

Done when (AGT-05): conversations work over `hermes acp`; skills, memory entries, cron jobs and profiles of a Hermes
instance are listed and editable; a Hermes session started elsewhere appears in history and can be resumed; all of it
also for a remote instance; every test runs without a model.

## 1. Findings that drive the design

1. `hermes acp` is a thin viewer of the profile's gateway daemon. Turns run in the gateway, so killing the viewer
   neither cancels a turn nor loses it, and many surfaces (CLI, TUI, Desktop, ACP, Dirigent) can view one session
   (reference §1).
2. The ACP projection is complete for conversations: streaming with `messageId`, tool cards with diffs, plans, command
   and edit approval, clarify by elicitation or permission fallback, modes, `configOptions` for model, reasoning
   effort and service tier, usage, titles, load with replay, fork, list (reference §2). Hermes' only non-standard
   additions are `_meta.hermes.*` fields, `elicitation/create` and slash commands.
3. ACP does not carry skills, memory, cron jobs, profiles, the model inventory or sub-agent progress. Hermes exposes
   them through the same gateway: WebSocket JSON-RPC `hermes-gateway-v1` and the native HTTP routes Desktop uses, both
   authenticated by single-use tickets that `hermes gateway attach` and `hermes gateway tickets --serve` mint
   (reference §3).
4. History lives in one SQLite `state.db` per profile (schema 33) with a documented display projection and lineage
   rules (reference §4). `session/list` over ACP returns only ACP-created sessions, so history must come from the
   store or the gateway.
5. Startup is slow: 11-20 s until `initialize` answers and up to 60 s more for a cold gateway; about 120 MB per viewer.
6. In the official Hermes Docker image a throwaway `HERMES_HOME` cannot start a gateway (`profile_mismatch`); real
   Hermes tests need their own container.

## 2. Decisions

- **D1 Conversation over ACP.** The driver reuses `dirigent-acp` against `hermes -p <profile> acp`. No reimplementation
  of the gateway's admission, replay and exactly-once logic in Rust.
- **D2 Extensions over a control channel.** One `HermesInstance` per configured Hermes installation holds a ticket
  source, a WebSocket client and an HTTP client for the gateway. It serves admin pages (skills, memory, cron jobs,
  profiles, model inventory) and session extras (sub-agents) without subscribing to sessions.
- **D3 History from the store, read-only.** Local instances: `state.db` opened `mode=ro`. Remote instances: the
  canonical `session.list` and `session.transcript` verbs. Both feed one mapping to `TranscriptItem`s.
- **D4 Profiles are agents.** Each Hermes profile appears as its own agent entry (`hermes` for the default profile,
  `hermes:<profile>` otherwise). Every launch passes `-p <profile>` explicitly; the sticky `active_profile` is never
  relied on.
- **D5 Remote means SSH.** ACP runs through `ssh -T`, the control channel through an SSH port forward plus
  `tickets --serve` over SSH. The API server platform stays an optional later mode (open question Q1).
- **D6 Hermes owns its gateway.** Dirigent never starts `hermes gateway run` itself, never writes Hermes files and
  never touches credentials. It uses `attach --start`, which starts an unmanaged gateway with idle exit when needed.
- **D7 No contract change without approval.** Section 4.2 lists the additions this feature needs; the parts that work
  without them ship first.

## 3. Driver design

### 3.1 Components

```text
dirigent-server ──AgentDriver──▶ HermesDriver (dirigent-drivers::hermes), one per profile
   │                                ├─ per Dirigent session: AcpSession (dirigent-acp) over a viewer process
   │                                │     local:  hermes -p <profile> acp
   │                                │     ssh:    ssh -T <target> -- hermes -p <profile> acp
   │                                │     docker: docker exec -i <container> hermes -p <profile> acp
   │                                └─ Arc<HermesInstance> (shared, crate dirigent-hermes)
   └─admin routes──▶ HermesInstance ├─ TicketSource: `hermes gateway tickets --serve` child (local or over ssh)
                                    ├─ Tunnel: ssh ControlMaster and a -L forward of the gateway port (remote only)
                                    ├─ GatewayClient: WebSocket JSON-RPC, interactive ticket, reconnects
                                    ├─ NativeHttp: one native-http ticket per request, `?profile=`
                                    └─ HistorySource: state.db reader (local) or session.transcript (remote)
```

A new crate `dirigent-hermes` (depends on `dirigent-types`, `tokio`, `serde_json`, `tokio-tungstenite`, `reqwest`
with rustls, `rusqlite`) keeps the Hermes clients out of the generic driver crate; `dirigent-drivers` depends on it.
Task H1 adds the crate row to ARCHITECTURE §2.

### 3.2 Instances, profiles and HERMES_HOME

Configuration extends the agents file from P0-T7 (sketch; H5 finalises the keys):

```toml
[[agents]]
id = "hermes"                     # profile agents become "hermes" and "hermes:<profile>"
protocol = "hermes"
program = "hermes"                # or an absolute path
home = "/srv/hermes"              # optional HERMES_HOME root; default: Hermes' own default
profiles = "all"                  # or ["default", "coder"]
warm_spare = false                # keep one initialised viewer per profile
[agents.remote]                   # optional; absent means local
ssh = "dirigent@hermes.example.org"
program = "/home/dirigent/.local/bin/hermes"
```

- Profile discovery: `profiles.list` when a gateway answers, otherwise a scan of `<root>/profiles/*/` plus `default`.
  The agent list refreshes at startup and after profile edits.
- Launch environment: inherited variables minus every `HERMES_*` (a process started by Hermes inherits 39 of them,
  such as `HERMES_SESSION_ID` and `HERMES_GATEWAY_PROFILE_PIN`) and minus Dirigent's own secrets, plus
  `HERMES_HOME=<root>` when configured, plus the session's `env`. Arguments: `-p <profile> acp`. The session's cwd is
  the Dirigent session cwd (Hermes moves the workspace on load if it differs).
- A session's Hermes state (memory, skills, cron jobs, `state.db`) is the profile home's. Dirigent stores the Hermes
  session id with the Dirigent session (proposal P1) so history, resume and admin pages link up.

### 3.3 Session lifecycle

| Dirigent | Hermes driver |
|---|---|
| Start | Take the warm spare or spawn a viewer; `initialize` (timeout 90 s; advertises fs read/write and, with P6, `elicitation.form`); `session/new {cwd}` (timeout 120 s); keep `sessionId`, `configOptions`, `modes`; `StateChanged(Idle)` |
| Resume (P2) | Same, but `session/load {sessionId, cwd}`; the replay arrives before the response and becomes the initial transcript of a **new** Dirigent session. Only `local`, `cli`, `tui`, `desktop` and `acp` sessions are resumable; messaging, cron and sub-agent sessions are read-only history |
| Prompt | As P0. Hermes would queue a second prompt itself; Dirigent keeps answering `Busy` and offers Steer and Queue instead |
| Steer (P5) | `/steer <text>` as an extra `session/prompt` that does not mark the session busy; answered at once while the turn runs. If the turn ended meanwhile, Hermes runs the text as a new turn and the driver reports it like a prompt |
| Queue (P5) | A Dirigent-side FIFO: each queued text is sent as the next prompt after `TurnEnded`. Hermes' `/queue` would keep a second `session/prompt` open for the whole queued turn |
| Cancel | `session/cancel` |
| Model, effort, mode, tier (P4) | `session/set_config_option`; a guarded model answers with a permission request first |
| Answer permission | As P0; a dismissed request leaves the Hermes approval pending for other viewers |
| Answer question (P6) | Reply to `elicitation/create` with `accept` and the answer, or `decline`/`cancel` |
| Close | Running: `session/cancel`, wait up to 5 s for the turn end; then end the viewer. The Hermes session stays in history and can be resumed |
| Viewer exit | `Notice { Warning }` explaining the turn may still run in Hermes, `Failed { reason }`; the UI offers Resume, which creates a new Dirigent session bound to the same Hermes id |
| Lost turn | The prompt error text contains `/discard <admission id>`: `Notice { Error }` with that text; sending it as a prompt clears the session |
| Sub-agents (P8) | While a turn runs and the instance's control channel is up: poll `subagent.list` every second; steer and interrupt via `subagent.steer` and `subagent.interrupt` |

### 3.4 Process isolation and resources

- One viewer process per Dirigent session (AGT-07 rule): a viewer crash affects only its session, and the Hermes turn
  survives it. Execution isolation between profiles is Hermes' own (one gateway per root, one agent per session).
- Each viewer costs about 120 MB and 11-20 s of startup. `warm_spare = true` keeps one initialised viewer per
  profile, so a new session pays only `session/new`. The spare is replaced after use and ended when the profile
  disappears.
- Containers (AGT-03, AGT-07 P1 part): `docker exec -i` (never `-t`) wraps the same command; the gateway then runs in
  that container.

### 3.5 Remote instances and authentication

- System OpenSSH with keys only: `BatchMode=yes`, `StrictHostKeyChecking=yes` against a Dirigent-managed
  `known_hosts` (the first connection shows the host key fingerprint for confirmation), one ControlMaster per
  instance (`ControlPath=<data dir>/ssh/%C`, `ControlPersist=60`). Dirigent stores only the SSH target; keys stay in
  the user's SSH agent or key files.
- ACP: `ssh -T <target> -- <program> -p <profile> acp`; NDJSON over stdin and stdout, as locally.
- Control channel: `ssh <target> -- <program> -p <profile> gateway attach --start --json` ensures the gateway and
  yields `endpoint.api_origin`; `ssh -O forward -L 127.0.0.1:<free port>:127.0.0.1:<remote port>`; a long-lived
  `ssh <target> -- <program> gateway tickets --serve` mints tickets; WebSocket and HTTP go to the local forward.
  Tickets are single-use and expire after 30 s, so nothing reusable crosses the wire.
- Local instances use the same-user control socket: Dirigent must run as the Hermes user, or reach Hermes through
  `docker exec` or SSH.

### 3.6 Failure handling

| Condition | Handling |
|---|---|
| `attach` exit 5 (absent or starting) | Retry once with `--start`; then report "Hermes gateway did not start" |
| exit 3 or `endpoint.code_sha` ≠ `client_code_sha` | Notice "Hermes was updated; its gateway must restart"; admin calls fail with a clear error; sessions keep working through new viewers |
| exit 4, 6, 7 | Admin pages show the verdict's `reason_code` and `message` |
| WebSocket closed | Reconnect with backoff (1 s doubling to 30 s) and a fresh ticket; sub-agent polling pauses |
| Ticket refused or expired | Mint a new one and retry the request once |
| JSON-RPC error 4000 or 4001 ("out of sync") | Disable that capability for the instance and log the method once |
| `state.db` newer than schema 33 or a missing table | Show what parses and warn once per profile |

## 4. Event mapping

### 4.1 Without contract changes (tasks H4 and H5)

| Hermes over ACP | Dirigent today (P0) | After H4/H5 |
|---|---|---|
| `agent_message_chunk` / `agent_thought_chunk` with `messageId` | new item when the chunk kind changes | new item when the kind **or** Hermes' `messageId` changes (thought and text of one reply share an id) |
| `user_message_chunk` (load replay) | ignored | `ItemAdded(UserMessage)` |
| `tool_call`, `tool_call_update`, `plan` | mapped | unchanged |
| permission whose `toolCall` id was never announced (`perm-check-N`, `edit-approval-N`, `clarify-*`) | `PermissionRequest` only; Hermes' later close update creates a stray "Tool call" card (`transcript.rs:356-376`) | first `ItemAdded(ToolCall)` from the request's `toolCall` (title, kind, diff content, raw input), then `PermissionRequest`; the close update completes that card |
| `session_info_update.title` | ignored | `TitleChanged` (existing variant); the server stores it |
| `_meta.hermes.contentRefused` | plain message | message plus `Notice { Warning }` |
| `_meta.hermes.compactionSummary` | plain message | `Notice { Info, "Earlier conversation summarized" }` plus the message (until P7) |
| prompt error with `/discard <id>` | generic error notice | `Notice { Error }` with Hermes' recovery text |
| `usage_update`, `config_option_update`, `current_mode_update`, `available_commands_update` | ignored | debug log until P3 and P4 land |

`dirigent-acp` additions (its own API, not a shared contract): `AgentCommand::env_remove_prefixes`, configurable
handshake timeouts, `AcpSession::agent_session_id()`, `AcpSession::load(..)` for `session/load`,
`AcpSession::side_prompt(text)` that does not take the busy flag, and `load_session` in the mapped capabilities.

### 4.2 PROPOSAL: contract additions (not approved; builders must not implement them before H0 lands)

All additions are additive; serialised fields use `#[serde(default)]` so stored events and old clients keep working.

| Id | Change | Needed for (Hermes evidence) |
|---|---|---|
| P1 | `SessionHandle.agent_session_id: Option<String>` (drivers) and `SessionInfo.agent_session_id` (types, stored) | Link Dirigent sessions to Hermes ids for history, resume, sub-agents (`gateway_server.py:271-294`) |
| P2 | `StartSession.resume: Option<String>` (drivers) and `CreateSessionRequest.resume_agent_session_id` (protocol) | Resume a session started elsewhere through `session/load` (`gateway_server.py:348-420`) |
| P3 | `SessionEventKind::UsageUpdated(Usage { context_used, context_size, turn: Option<TokenUsage> })` | Context meter (CHAT-05) from `usage_update` and `PromptResponse.usage` (`:736-739, 1124-1129`) |
| P4 | `ConfigOption { id, name, category, current, choices: Vec<ConfigChoice> }`, `SessionEventKind::ConfigOptionsChanged(Vec<ConfigOption>)`, `SessionCommand::SetConfigOption { id, value }`, route `POST /api/v1/sessions/config`, capability `config_options` | Model, reasoning effort, edit mode and service tier pickers (AGT-08; `gateway_session_meta.py:76-125`) |
| P5 | `SessionCommand::Steer { text }` and `SessionCommand::Queue { text }`, routes `/api/v1/sessions/steer` and `/queue`, capability `queue` (`steer` exists) | CHAT-02: Hermes' `/steer` (`gateway_commands.py:42-46, 158-185`); the queue is Dirigent's own, so it works for every agent |
| P6 | `TranscriptItem::Question(QuestionRequest { request_id, message, kind: Text or Choice { choices, multi }, resolution })`, `SessionEventKind::QuestionResolved`, `SessionCommand::AnswerQuestion { request_id, answer: Accepted(Vec<String>) or Declined or Cancelled }`, state `AwaitingInput` | Hermes clarify via `elicitation/create`, including free text (`elicitation.py:13-52`) |
| P7 | `TranscriptItem::Compaction { id, summary }` | Compaction summaries in live replay and history (`server.py:86-101`) |
| P8 | `SubagentInfo { id, parent_id, depth, goal, model, status, tool_count, last_tool, accepting_steer }`, `SessionEventKind::SubagentsUpdated(Vec<SubagentInfo>)`, `SessionCommand::SteerSubagent { id, text }` and `InterruptSubagent { id }` | Delegation tree (`session_ancillary.py:16-19, 38-60`); shared with AGT-04 (Prime): reconcile with that plan |
| P9 | Module `dirigent_types::admin` (`AgentProfile`, `SkillSummary`, `SkillDocument`, `MemoryEntry`, `CronJob`, `ModelCatalog`) and `dirigent_protocol` routes `POST /api/v1/admin/{profiles, skills, skill, skill/save, skill/toggle, memory, memory/save, memory/delete, cron, cron/save, cron/action, models}` keyed by `agent_id` | AGT-05 admin pages; generic enough for later agents (CAP-01, MA-05) |

## 5. Test strategy (model-free)

No test talks to the live instance, uses real credentials or calls a model. Every new test is checked once against a
deliberately broken implementation (AGENTS.md).

1. **Unit and fixture tests.** Mappers and parsers run on fixture files: the exchanges recorded for this plan
   (`initialize`, `session/list`, `ping`, `gateway tickets --probe`, `gateway attach` verdicts) plus synthetic Hermes
   updates, gateway frames and HTTP bodies. Unknown fields, unknown variants and truncated input must not panic.
2. **Hermes-flavoured fake ACP agent.** `dirigent-fake-agent` gains `hermes-*` scenarios that reproduce the cited
   behaviours: `messageId` chunks, synthetic permission cards with close updates, edit diffs, `elicitation/create`,
   `configOptions` and their updates, `usage_update`, `session_info_update`, load replay, queued `/steer` replies and
   the lost-turn error text.
3. **Fake gateway.** A `dirigent-fake-hermes` binary serves the `hermes-gateway-v1` subset Dirigent uses (WebSocket),
   the native HTTP routes with ticket checks, and a CLI shim for `--version`, `gateway attach --json` and
   `gateway tickets --serve`, backed by a temporary profile tree. It refuses unknown parameter keys with 4001 like
   Hermes, so drift shows up in tests.
4. **History fixtures, differential.** A Python generator (`scripts/hermes-fixtures/`) runs Hermes' own persistence
   code in a throwaway `HERMES_HOME`, outside the Hermes Docker image, with synthetic conversations covering every
   row kind in reference §4.1. It writes `state.db` plus the display projection Hermes itself computes; the Rust
   reader must reproduce that projection. Only synthetic data is committed.
5. **Real Hermes contract suite** (`#[ignore]`, separate CI job). A pinned Hermes version installed with `uv` in a
   clean container without s6, a throwaway home whose `config.yaml` names a custom OpenAI-compatible provider at a
   local `dirigent-fake-llm` server (scripted streaming replies and tool calls, dummy key). It runs the AGT-05
   acceptance flow end to end and can re-record fixtures with ids, paths and timestamps normalised.

## 6. Tasks

Sizes: S below ~400 changed lines, M ~400-1,200. Specifications and acceptance tests are in
[P1-hermes-tasks.md](P1-hermes-tasks.md).

| Task | Title | Crates | Size | Depends on | Wave |
|---|---|---|---|---|---|
| H0 | Approve and land contract additions P1-P9 (planner) | types, protocol, drivers `lib.rs` | M | none | 0 |
| H1 | `dirigent-hermes` foundation: instances, profiles, commands, bootstrap, tickets, SSH tunnel | `dirigent-hermes` | M | none | 1 |
| H3 | Fake Hermes: ACP scenarios and fake gateway with CLI shim | `dirigent-fake-agent`, `dirigent-fake-hermes` | M | none | 1 |
| H2 | Gateway clients: WebSocket JSON-RPC and native HTTP | `dirigent-hermes` | M | H1, H3 | 2 |
| H4 | `dirigent-acp` compatibility for Hermes | `dirigent-acp` | M | H3 | 2 |
| H6 | Hermes history: `state.db` reader, remote transcripts, fixture generator | `dirigent-hermes` | M | H1 (H2 types for the remote part) | 2 |
| H5 | `HermesDriver` | `dirigent-drivers`, agents config in `dirigent-server` | M | H2, H4 (P1, P2, P4, P5, P8 parts after H0) | 3 |
| H7 | Admin service and routes | `dirigent-server` | M | H0, H2 | 3 |
| H8a | UI: Hermes admin pages | `dirigent-ui` | M | H7 | 4 |
| H8b | UI: session extras (pickers, questions, usage, compaction, sub-agents, steer and queue) | `dirigent-ui` | M | H0, H5 | 4 |
| H9 | Real Hermes contract suite and fake LLM | `dirigent-fake-llm`, tests | M | H5, H6, H7 | 4 |
| H10 | Remote end to end over SSH | tests | S | H9 | 5 |

```text
H0 ──▶ H5 (proposal parts), H7, H8b
H1 ──▶ H2, H6
H3 ──▶ H2, H4
H2 ──▶ H5, H6 (remote part), H7
H4 ──▶ H5
H5 ──▶ H8b, H9
H6 ──▶ H9
H7 ──▶ H8a, H9
H9 ──▶ H10
```

## 7. Open questions

- **Q1** FEATURES says "optional remote Hermes over its API server". The API server needs a user-configured
  `API_SERVER_KEY` and cannot edit memory or config (`api_server.py:47-56`). This plan makes SSH the remote path and
  leaves the API server as a later reduced mode. Agree, and reword AGT-05?
- **Q2** Hermes has no interface that adds a memory entry (only edit and delete, reference §3.3). Accept edit and
  delete for P1, write locally under Hermes' lock protocol, or ask Hermes upstream for an add route?
- **Q3** Profiles as separate agent entries (D4) or one Hermes agent with a profile picker on the new-session form?
- **Q4** After a viewer crash, P1 resumes into a new Dirigent session. In-place reconnect would need replay
  de-duplication, because Hermes' replayed history has no stable message ids. Later or never?
- **Q5** Supported Hermes versions: pin the contract suite to v0.23.3 and accept newer gateways only by
  `runtime.describe` capabilities? Hermes changes its gateway contract often. The pin is the git tag `v0.23.3` plus a
  commit check: the clone must resolve to `HERMES_REF` caafe538…, and `hermes --version` must print the label 0.23.3.
  It is installed editable from the checkout with a Pillow 13.0.0 override, because PyPI's `hermes-agent` is a
  different release line (newest 0.19.0), v0.23.3 carries version 0.0.0 in its pyproject, and the project refuses
  wheel builds, so a `git+https` install cannot work.
- **Q6** Sub-agents: poll `subagent.list` (P1 choice) or attach the control channel to the session's event stream as a
  second viewer for push updates?
- **Q7** If H4 or H6 translate Hermes code (for example the history replay mapping), Hermes Agent (MIT) must be added
  to THIRD_PARTY_NOTICES.md; it is not listed today. Translate, or reimplement from the documented behaviour?
- **Q8** Until P6 lands, Dirigent does not advertise elicitation, so a free-text clarify question offers only "Skip".
  Acceptable for the first H5 release?

