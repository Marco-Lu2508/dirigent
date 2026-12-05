# P1 Hermes reference: verified machine interfaces of Hermes Agent

Companion to [P1-hermes.md](P1-hermes.md). Verified on 2026-11-30 against Hermes Agent **v0.23.3** (upstream
`caafe538`, MIT, Copyright (c) 2025 Nous Research) installed at `/opt/hermes`. The contract suite pins this build by
git tag `v0.23.3` plus a commit check (`caafe5389ae585ef77387a962aee05b1bcf17029`), and installs it editable from the
checkout with a Pillow override: PyPI's `hermes-agent` is another release line, and the project refuses wheel builds. Paths are relative to the Hermes source
root; re-check line numbers whenever the pinned Hermes version changes (`hermes --version`). "Recorded" marks facts
observed by running Hermes in a throwaway `HERMES_HOME` with a scrubbed environment, no credentials and no prompts.

## 1. Architecture that shapes every decision

- **`hermes acp` is a viewer, not the agent.** `HermesACPAgent()` without a session manager returns a
  `GatewayACPAgent` (`acp_adapter/server.py:284-288`), the "ACP projection of the profile gateway; never constructs an
  execution owner" (`acp_adapter/gateway_server.py:1`). It dials the profile's gateway daemon over a WebSocket
  (`gateway_server.py:155-177`, `hermes_cli/gateway_client.py:329-393`) and starts an unmanaged gateway with idle exit
  when none runs (`gateway_client.py:357-370`, `hermes_cli/gateway_runtime.py:414-536`).
- **Turns run in the gateway.** Killing the viewer does not cancel a turn; the last viewer leaving an idle ACP session
  ends it (`gateway/session_acp_lifecycle.py:1-33`, `acp_adapter/entry.py:230-232`). A new viewer re-attaches, replays
  the transcript and re-offers pending approvals (`gateway_server.py:179-202, 348-395`). A turn lost in a gateway
  restart becomes `unknown` and blocks the session until `/discard <admission_id>` (`gateway_server.py:870-885`).
- **One gateway per profile root.** Named profiles live in `<root>/profiles/<name>/` and are served by the root's
  gateway (multiplexer); `-p <name>` selects one (`hermes_cli/main.py:431-496`, `hermes_cli/profiles.py:294, 441`).
  Without `-p`, a sticky `<root>/active_profile` file wins unless `HERMES_HOME` already points into `profiles/`
  (`main.py:441-463`).
- **Docker-image pitfall (recorded).** Under s6 (the official Hermes image) a client may only start or attach to the
  gateway of the container's `HERMES_HOME` or one of its profiles; any other home fails with `profile_mismatch`
  (`hermes_cli/gateway_runtime_service.py:169-191`). Gateway experiments therefore need a Hermes install outside that
  image (CI container without s6), never a machine whose live Hermes they could reach.
- **Cost (recorded).** `hermes acp` answers `initialize` after 11-20 s on this host (plugin discovery) with about
  120 MB RSS; `session/new` additionally waits for the gateway (cold start up to 60 s, `gateway_runtime.py:16-20`).

## 2. ACP adapter (`hermes acp`)

### 2.1 Handshake (recorded)

- Runs `acp.run_agent(agent, use_unstable_protocol=True)`; stdout carries only JSON-RPC, logs go to stderr
  (`acp_adapter/entry.py:71-84, 212-221`). Liveness probes such as `ping` answer `-32601` (recorded; `entry.py:36-42`).
- `initialize` → `protocolVersion: 1`, `agentInfo {name: "hermes-agent", version: "0.23.3"}`, capabilities
  `loadSession`, `promptCapabilities.image`, `sessionCapabilities {fork, list, resume}`, **no `close`**
  (`gateway_server.py:140-149`). `authMethods`: `{id: <provider>}` (agent auth) when credentials resolve, plus
  `{id: "hermes-setup", type: "terminal", args: ["--setup"]}` (`acp_adapter/auth.py:8-51`). Recorded without
  credentials: only `hermes-setup`. `session/list` on an empty home: `{"sessions": []}`.
- The viewer reads `clientCapabilities.elicitation.form` from the raw `initialize` params
  (`gateway_server.py:126-138`, `acp_adapter/elicitation.py:17-28`).

### 2.2 Session methods and the gateway verbs behind them

| ACP method | Behaviour (source) |
|---|---|
| `session/new` | Requires `runtime.describe` to list source `acp` and capability `acp-editor-policy-v1`; `session.create {source: "acp", cwd, editor: {mcp_servers, edit_approval_policy: "ask"}}`; reply carries `modes`, `configOptions`, unstable `models`, `_meta.hermes.sessionProvenance` (`gateway_server.py:271-322`) |
| `session/load`, `session/resume` | Maps a held id to the logical id (`acp_adapter/catalog.py:51-61`), adopts sessions other surfaces wrote (`gateway_server.py:335-346`), moves the workspace when the cwd differs (`:397-408`), `session.resume`, then **replays the live transcript before answering** and re-offers pending approvals (`:348-395`, `:416-420`) |
| `session/list` | Only sessions created through ACP (`source = acp`) of this profile, 50 per page, cursor = last id (`gateway_server.py:645-654`, `catalog.py:15-29, 64-82`) |
| `session/fork` | `session.mutate operation=branch` (`gateway_server.py:459-478`) |
| `session/prompt` | Text and image blocks; registered slash commands are answered first (`:656-679, 763-779`); otherwise `prompt.submit` and wait for that admission's terminal: `cancelled` → stop reason `cancelled`, `failed` → error `admitted_turn_failed`, `unknown` → error with the `/discard` recovery text (`:680-739`). A prompt while a turn runs is **queued by the owner**, not refused |
| `session/cancel` | `prompt.cancel` of its own admission, falling back to `session.interrupt` (`:422-457`) |
| `session/set_mode` | Modes `default`, `accept_edits`, `dont_ask` = edit-approval policies `ask`, `workspace_session`, `session` (`acp_adapter/modes.py:8-18`, `gateway_server.py:573-580`) |
| `session/set_config_option` | `edit_approval_policy`, `model` (ids `provider:model`, `acp_adapter/model_catalog.py:146-152`), `reasoning_effort` (`default`, `none`, levels), `service_tier`; answers the full option list (`gateway_server.py:582-616`, `acp_adapter/gateway_session_meta.py:76-125`) |
| `session/set_model` (unstable) | `session.mutate model`; deferred while a turn runs; guarded models ask "Switch anyway" through a permission request (`gateway_server.py:480-565`) |

### 2.3 Session updates Hermes sends

- `agent_message_chunk` and `agent_thought_chunk` carry **`messageId`** from one allocator per session, so thought
  and text of one reply share an id; a tool start ends the message and the text after it gets a new id
  (`acp_adapter/gateway_reply.py:19-36, 64-74`). The viewer turns on the session's
  `show_reasoning` flag at every attach so reasoning streams (`gateway_server.py:218-232`). The final reply text is
  sent exactly once (`gateway_reply.py:100-129`).
- `tool_call` / `tool_call_update` from the owner's `tool.start` / `tool.complete`: titles, ACP kinds
  (`acp_adapter/tools.py:18-31`), diffs for `patch`/`write_file`, locations, `failed` for calls that never completed
  (`tools.py:778-851`, `gateway_reply.py:46-62`). `plan` from `todo.updated` (`gateway_reply.py:76-93`).
- `usage_update {size: context window, used}` and `PromptResponse.usage` (`gateway_server.py:736-739, 1124-1129`);
  `session_info_update {title}` (`:1131-1139`); `current_mode_update` and `config_option_update` when another surface
  changes mode, model, effort or tier (`:1086-1122`); `available_commands_update` after attach (`:324-333`,
  `gateway_session_meta.py:27-50`).
- History replay on load emits `user_message_chunk`, `agent_message_chunk`, `agent_thought_chunk` and tool start and
  complete pairs, re-emitting the plan for `todo` results (`acp_adapter/server.py:166-207`).
- Status texts arrive as plain agent message chunks: deferred model picks, changed editor MCP tools, lost turns,
  attaching without a cwd (`gateway_server.py:360-362, 496-500, 1057-1068`).

### 2.4 Hermes-specific extensions over ACP

- **`_meta.hermes.sessionProvenance`** on session responses and `session_info_update`: `acpSessionId`,
  `currentHermesSessionId`, `rootHermesSessionId`, `parentHermesSessionId`, `sessionKind` (`root`|`continuation`),
  `compressionDepth`, `previousHermesSessionId`, `reason`/`creatorKind` `compression` (`acp_adapter/provenance.py:32-88`).
  The ACP session id stays the stable logical id; compression rotates only the internal head.
- **`_meta.hermes.compactionSummary`** (a whole summary chunk) and **`containsCompactionSummary`** (real content plus
  summary) on replayed chunks (`server.py:86-101`); **`_meta.hermes.contentRefused`** on a refused user row, followed by
  the refusal notice as an agent message (`server.py:147-164`).
- **Elicitation:** with `elicitation.form` advertised, a clarify question arrives as the agent-to-client request
  `elicitation/create {sessionId, mode: "form", message, requestedSchema: {answer: string | enum | array of enum}}`;
  the client answers `{action: accept|decline|cancel, content: {answer}}` (`elicitation.py:13-52`,
  `gateway_server.py:1160-1189`). Without it the question becomes a permission request with one `allow_once` option per
  choice plus `skip` (`reject_once`): a free-text question then offers only Skip (`elicitation.py:55-71`).
- **Edit approval:** an approval with an `edit` proposal becomes a permission request whose `toolCall`
  (`edit-approval-N`, kind `edit`) carries a diff (`path`, `oldText`, `newText`) and the options `allow_once` and
  `deny` (`acp_adapter/edit_approval.py:234-246`, `gateway_server.py:1191-1223`). Modes auto-allow workspace or session
  edits except sensitive paths (`modes.py:11-16`, `edit_approval.py:145-206`).
- **Command approval:** `toolCall` `perm-check-N`, kind `execute`; options `allow_once`, `allow_session` (kind
  `allow_always`), `allow_always`, `deny`, `deny_always`, mapped to `approval.respond` choices `once`, `session`,
  `always`, `deny` (`acp_adapter/permissions.py:14-64`).
- **Synthetic cards:** a permission's `toolCall` id is never announced with `tool_call`; after the answer Hermes sends a
  `tool_call_update` with status `completed` or `failed` for it (`gateway_reply.py:131-144`). A dismissed request is not
  a denial: the owner keeps waiting and another viewer may still answer (`gateway_server.py:1209-1223`).
- **No custom JSON-RPC methods** besides `elicitation/create`. Slash commands are the extension channel: `/steer`,
  `/queue`, `/discard`, `/title`, `/undo`, `/retry`, `/compress`, `/new` and `/clear`, `/model`, `/tools`, `/branch`,
  `/help` (`acp_adapter/gateway_commands.py:281-294`). `/steer <text>` steers the viewer's own started turn and is
  answered at once; with no such turn the text is submitted as a normal prompt. `/queue <text>` is a normal prompt
  the owner queues behind the running turn, so its `session/prompt` stays open until that turn ends
  (`gateway_commands.py:42-46, 158-185`).
- **Rust SDK fit** (agent-client-protocol 5.6.1, schema 1.22.0, protocol v1): `CreateElicitationRequest`/`Response`
  and `ClientCapabilities.elicitation` exist ungated (`src/v1/elicitation.rs:1588, 1872`, `src/v1/client.rs:4001`);
  `ContentChunk.message_id` (`client.rs:2478`); `SessionUpdate` has `UsageUpdate`, `SessionInfoUpdate`,
  `ConfigOptionUpdate`, `CurrentModeUpdate`, `AvailableCommandsUpdate` (`client.rs:100-131`);
  `SetSessionConfigOptionRequest` (`src/v1/agent.rs:4121`). There is no `session/set_model` in v1: use
  `set_config_option` with id `model`, which Hermes routes to the same switch (`gateway_server.py:599-602`).

## 3. Other machine interfaces

### 3.1 Gateway WebSocket JSON-RPC (`hermes-gateway-v1`)

- **Transport:** `ws://127.0.0.1:<port>/api/ws` with subprotocols `["hermes-gateway-v1",
  "hermes-gateway-ticket.<ticket>"]`; the server echoes `hermes-gateway-v1` (`gateway/session_contract.py:9`,
  `hermes_cli/gateway_client.py:39-45, 384-387`). First frame: event `gateway.ready` (`tui_gateway/ws.py:658-664`);
  `gateway.ping` is answered inline (`ws.py:710-714`). Events are `{"method": "event", "params": {type, session_id,
  payload, replay_epoch, seq, execution_generation?, admission_id?}}` (schema `CanonicalReplayEvent`).
- **Contract:** a typed catalogue in `tui_gateway/contracts/` (`registry.py:1-7`) rendered to
  `apps/shared/src/gateway-contract.openrpc.json` (OpenRPC 1.3.2): 263 methods, 54 canonical session-authority verbs
  (`x-canonical-methods`), 16 server-to-client requests, 79 notifications. Unknown parameter keys are refused with
  "client and backend out of sync" (`registry.py:120-166`). Canonical event payloads are untyped (`payload: object`);
  Hermes' own consumer of them is the ACP projection (`acp_adapter/gateway_server.py:973-1027`,
  `gateway_reply.py:20-93`); approval and clarify payloads: `gateway/session_pending_controls.py:18-50`.
- **Feature detection:** `runtime.describe` → `capabilities` (`durable-admission-v1`, `event-replay-v1`,
  `local-cli-create-v1`, `acp-editor-policy-v1`, `acp-session-mcp-v1`, `clarify-batch-v1`, `plugin-rpc-v1`,
  `session-client-v1`, `session-transcript-v1`, `session-list-picker-v1`, `session-list-cursor-v1`) and
  `session_create.sources` (`gateway/session_controls.py:578-590`).
- **Routing:** the session authority serves canonical verbs plus Desktop projections (`session_controls.py:239-311`,
  `gateway/session_ancillary.py:24-35`: `subagent.list`, `subagent.tail`, `subagent.steer`, `subagent.interrupt`,
  `approval.pending`, `process.list`). Other methods fall back to the legacy handlers only for interactive grants and
  never for `session.`/`prompt.`/`message.` or process-global verbs (`tui_gateway/ws.py:389-411`,
  `tui_gateway/ws_legacy_fallback.py:27-62`).
- **Methods Dirigent uses:** `runtime.describe`, `profiles.list` (canonical), `session.list {scope: stored, cursor}`,
  `session.info`, `session.stats`, `session.transcript`, `subagent.list|tail|steer|interrupt`, `delegation.status`,
  `model.options` (providers, models, auth state), `config.get`, `skills.manage {action: list|search|browse|inspect|
  install}`, `cron.manage {action: list|add|remove|pause|resume}` (`tui_gateway/methods_tools.py:1311-1335, 1404-1414`).
  Sub-agent progress events (`subagent.start|tool|progress|complete|spawn_requested`) are published on the session's
  canonical stream for local-viewer turns, background delegations included (`gateway/local_viewer_events.py:105-140`);
  the ACP projection drops them (`gateway_server.py:973-1027`).

### 3.2 Bootstrap and tickets (supported for external clients)

- `hermes gateway ensure --json` and `hermes gateway attach --json [--start|--recover]` print one JSON verdict:
  `state`, `endpoint {profile_id, instance_id, authority_epoch, api_origin, capabilities, code_sha, ...}`,
  `client_code_sha`, and once attachable `url`, `protocol`, `protocols`, `ticket` (`hermes_cli/subcommands/
  gateway.py:121-148`, `hermes_cli/gateway_runtime_cli.py:20-29, 51-89`). Exit codes: 0 ready, 2 invalid invocation,
  3 incompatible, 4 authorization or profile mismatch, 5 absent/starting/deadline, 6 draining, 7 inaccessible or
  conflict (`gateway_runtime_cli.py:11-17`). Recorded: no gateway → `state: absent`, exit 5.
- `hermes gateway tickets --probe` (recorded: `{"protocol":1,"purposes":["native-http","native-profile-create",
  "native-profile-registry","interactive"],...}`) and `--serve`: a `hello` line with the endpoint, then one reply per
  stdin line `{"id", "purpose", "profile"?}` → `{"id", "ok": true, "ticket", "expires_in": 30}`. It never starts a
  gateway and is meant for clients that forward the gateway's loopback port over SSH
  (`hermes_cli/gateway_runtime_tickets.py:1-30, 74-166`).
- Tickets are single-use with a 30 s TTL (`gateway/runtime_bootstrap.py:25-75`). Grants: `interactive` =
  `session:create|read|submit|control|approve|respond` (host scope: every served profile); `native-http` =
  `http:owner` (`runtime_bootstrap.py:9-20`). Minting needs the same-user control socket `<home>/gateway.sock` or the
  pointer `gateway.sock.path` (`hermes_cli/gateway_runtime_discovery.py:124-171`).

### 3.3 Native HTTP on the gateway listener (the routes Desktop and the dashboard use)

- Header `x-hermes-gateway-ticket: <native-http ticket>`, no browser `Origin`, one ticket per request; `?profile=`
  selects a served profile (`hermes_cli/dashboard_auth/native_http.py:1-16, 18-25`; dashboard mounted lazily on the
  gateway listener, `gateway/run_api.py:1-13`).
- **Skills:** `GET /api/skills`, `GET|PUT /api/skills/content`, `PUT /api/skills/toggle`, `PUT /api/skills/lock`,
  `POST /api/skills` (`hermes_cli/web_routers/skills.py:360-489`).
- **Memory:** `GET /api/learning/graph` (skills and memory chunks), `GET|PUT|DELETE /api/learning/node`
  (`web_routers/status.py:782-827`); memory node ids are `memory:<source>:<index>:<fingerprint>` with source `memory`
  (MEMORY.md) or `profile` (USER.md), index over MEMORY.md entries first, fingerprint = first 12 hex of SHA-256 of the
  stripped entry; edits and deletes run under the memory tool's lock (`agent/learning_mutations.py:1-12, 189-206`,
  `agent/learning_graph.py:143-158`). `GET /api/memory` (provider and file sizes), `PUT /api/memory/provider`,
  `POST /api/memory/reset` (`web_routers/ops.py:513-560`). There is no route that **adds** a memory entry.
- **Cron:** `GET|POST /api/cron/jobs`, `GET|PUT|DELETE /api/cron/jobs/{id}`, `.../runs`, `.../pause`, `.../resume`,
  `.../trigger`, `.../cancel` (`web_routers/cron.py:778-854`).
- **Profiles:** `GET|POST /api/profiles`, `PATCH|DELETE /api/profiles/{name}` (tickets `native-profile-create` and
  `native-profile-registry`), `PUT .../soul|description|model`, export and import (`web_routers/profiles.py:760-1072`,
  `gateway_runtime_tickets.py:19-25`). **Models:** `GET /api/model/options|info`, `POST /api/model/set`
  (`web_routers/models.py:113-400`).

### 3.4 API server platform (OpenAI-compatible, opt-in)

- Platform `api_server` on `127.0.0.1:8642`; refuses to start without `API_SERVER_KEY` of at least 16 characters;
  bearer auth (`gateway/platforms/api_server.py:171, 3874-3903`). `GET /v1/capabilities` is "the stable,
  machine-readable API surface for external UIs" (`:2357-2382`): sessions (CRUD, messages, fork, chat, chat/stream),
  `/v1/runs` with SSE events, approval, clarify, steer, stop and resolve-unknown, `/api/jobs`, `/v1/skills`,
  `/v1/toolsets`, `/api/model/options`, `/p/{profile}/` mirrors (`:1565-1607, 3938-3946`,
  `api_server_runs.py:285-292`). Advertised as unavailable: `admin_config_rw`, `jobs_admin`, `memory_write_api`
  (`api_server.py:47-56`).

### 3.5 CLI and files on disk

- The CLI prints human text for `skills list`, `cron list`, `profile list`, `memory status`; JSON exists only for
  `skills search`, `config get`, `sessions pinned`, `usage`, `plugins list` and the gateway bootstrap commands
  (`hermes_cli/subcommands/*.py`, `add_json_flag` in `_shared.py:24-26`).
- Profile home (`HERMES_HOME`): `config.yaml`, `.env`, `SOUL.md`, `skills/<category>/<name>/SKILL.md`,
  `memories/MEMORY.md` and `USER.md` (entries separated by `\n§\n`, `flock` on `<file>.lock`, atomic replace, limits
  `memory.memory_char_limit` 2200 and `memory.user_char_limit` 1375: `tools/memory_tool.py:1-5, 38-40, 56`,
  `tools/memory_tool_store.py:26, 262-301`), `cron/jobs.json` with `.jobs.lock` and fire fences (`cron/jobs.py:2,
  19-20, 99, 259-261`), `state.db` (`persistence_assembly.py:182-183`). Direct writes bypass Hermes' content scans and
  cron invariants: read-only fallback only.

### 3.6 Chosen interface per capability

| Capability | Interface | Why |
|---|---|---|
| Conversation, approvals, edit approval, clarify, modes, model/effort/tier pickers | `hermes acp` (ACP v1) | Open standard; Hermes maintains the projection, its replay, exactly-once text and lost-turn handling (1,238 lines in `gateway_server.py`) |
| Sub-agents and delegation | Gateway WS: `subagent.*`, `delegation.status` | ACP drops `subagent.*`; the authority serves these without a subscription |
| Skills | Native HTTP `/api/skills*`; WS `skills.manage` for the hub | Full CRUD, profile-scoped, same path as Desktop |
| Memory | Native HTTP `/api/learning/*`, `/api/memory` | Only interface that edits entries under Hermes' lock; works remotely over the tunnel |
| Cron jobs | Native HTTP `/api/cron/jobs*` | Full CRUD plus run history; WS `cron.manage` lacks edit and runs |
| Profiles | WS `profiles.list` (canonical, typed); native HTTP `/api/profiles*` for changes | Canonical verb for reads; Desktop's grants for writes |
| Provider and model catalog | ACP `configOptions` per session; WS `model.options` for the inventory | ACP pick is stable v1; inventory needs auth state |
| History, listing, search | `state.db`, read-only SQLite | Works with no gateway running, across profiles, fast enough to index (SES-02/03) |
| Bootstrap and auth | `hermes gateway attach|tickets --serve` | Documented for external clients; never touches credentials |

## 4. Session database (`<profile home>/state.db`)

- SQLite in WAL mode, `schema_version` 33 (`persistence/sqlite/_schema_ddl.py:74`; v32/v33 needed no column change,
  drift is detected by probes, `:68-73`). Verified on a backup-API copy of a live store: version 33, 36 tables,
  `sessions` 66 columns, `messages` 30 columns. No data from it is recorded anywhere.
- **`sessions`** (`_schema_ddl.py:126-195`): `id` (`YYYYMMDD_HHMMSS_<6 hex>`, `session_rules/session_ids.py:51-58`;
  the TUI's `local-<16 hex>` abbreviation resolves on resume, `session_controls.py:674-681`), `source` and
  `created_source` (`local`, `cli`, `tui`, `desktop`, `acp`, `cron`, `subagent`, messaging platforms;
  `persistence/authority/vocabulary.py:39-45`),
  `parent_session_id`, `started_at`/`ended_at`/`last_activity_at` (Unix seconds, REAL), `end_reason`, `title`,
  `title_source`, `model`, `model_config` (JSON with markers `_branched_from`, `_reset_from`, `_delegate_from`,
  `_subagent_id`), `cwd`, `git_branch`, token and cost counters, `profile_name`, `archived`, `hidden`, `pinned`.
- **`messages`** (`:197-228`): `id`, `session_id`, `role` (`user`, `assistant`, `tool`, `session_meta`), `content`
  (text or JSON content parts), `tool_calls` (JSON list of `{id, call_id, type, function {name, arguments},
  response_item_id}`), `tool_call_id`, `tool_name`, `timestamp`, `finish_reason`, `reasoning`, `reasoning_content`,
  `active`, `compacted`, `_compressed_summary`, `display_kind` (observed: `process_complete`, `internal_notification`,
  `failed_turn`, `async_delegation_complete`, `hidden`, `steer`, `content_refused`), `display_metadata` (JSON),
  `display_order`, `message_uid`, `tool_call_uid(s)`.
- **Lineage** (`_schema_ddl.py:32-65`): a compression child's parent ended with `end_reason = 'compression'`; a branch
  child has `model_config._branched_from` (or a parent that ended `branched`); a reset child has `_reset_from` (or the
  legacy same-key rule); every other child is a sub-agent run (`source = subagent`, `_delegate_from`). Durable
  sub-agent records: `resumable_subagents`, `async_delegations` (`:384-429`).
- **Display projection** (what Hermes replays on load, `acp_adapter/session.py:309-323`): rows with `active = 1 OR
  compacted = 1`, minus rows whose `display_metadata.model_only` is truthy, minus a tool row that is a later copy of a
  compacted tool row with the same `message_uid` and `timestamp`, ordered by `display_order`, ancestors of the
  compression lineage first (`persistence/sqlite/conversation/_store/messages_sql.py:52-56`,
  `_store/compaction_display.py:14-20`, `persistence/conversation/messages.py:98-103`).
- **Rules for Dirigent:** open with `mode=ro` (never `immutable`, which would ignore the WAL); never write; tolerate
  unknown columns and values; treat a missing table or a newer `schema_version` as "show what parses, warn once".

### 4.1 Mapping rows to Dirigent transcripts

| Row | `TranscriptItem` |
|---|---|
| `user` (plain) | `UserMessage { id: "hermes:<row id>", text }` (content parts flattened to text, images as `[image]`) |
| `user`, `display_kind = content_refused` | `UserMessage` then `Notice { Warning, refusal notice }` (`server.py:129-164`) |
| `user`/`assistant` with `_compressed_summary` | `Notice { Info, "Earlier conversation summarized" }` + the summary as `AgentMessage` (proposal: `Compaction`) |
| `assistant` reasoning (`reasoning_content`, else `reasoning`) | `Thought` before the message (`server.py:76-83`) |
| `assistant` content | `AgentMessage { id: "hermes:<row id>" }` |
| `assistant.tool_calls[i]` | `ToolCall { id: tool call id, title, kind, status: Pending, raw_input: arguments }` |
| `tool` row | `ToolCallUpdated { status: Completed or Failed, content: [Text(result, truncated to 64 KiB)] }`; a `todo` result also yields `Plan` (`server.py:193-207`) |
| `display_kind` `hidden`, `internal_notification`, `session_meta` rows | skipped |
| `failed_turn`, `process_complete`, `async_delegation_complete`, `steer` | `Notice { Info or Error, text }` |
| sub-agent sessions | not inlined; listed as children of the parent (proposal: sub-agent tree) |

