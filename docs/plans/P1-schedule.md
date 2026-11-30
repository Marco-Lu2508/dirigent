# Phase 1 parallel schedule

Status: plan, 2026-11-30, written against the integration tree `fb1642a` (branch `p1-merge`). Planner: Hermes.
This file and [P1-schedule-2.md](P1-schedule-2.md) turn the five P1 plans (history, Prime, Hermes, catalog,
conversation) and the follow-ups of [P1-contracts-2.md](P1-contracts-2.md) section 9 into one dispatch order for
parallel builders. Names, routes and shapes are those of [P1-contracts.md](P1-contracts.md); behaviour and acceptance
tests stay in the plans' task files. Where this schedule moves scope between tasks, part 2 says what moved and why.
`python3 docs/plans/P1-schedule-check.py` checks every rule below against the tables.

## How to read the tables

- **ID** qualifies the plan's task id: `HI-` history, `PR-` Prime, `HM-` Hermes, `CAT-` catalog, `CV-` conversation.
  `XP-` tasks are new cross-plan tasks; `CV-01r` and `CAT-0g` are the parts of CV-01 and CAT-0 that P1-C0 left open;
  `CAT-20`, `CAT-10b` and `HI-H22b` come from decisions and splits (part 2, section 2).
- **Needs** must all be merged before the task starts. An id in parentheses is a file-order dependency: both tasks
  edit the same file, so the later one waits even though it needs nothing from the earlier one.
- **Creates / Modifies** is the exhaustive list of what the task may touch, made concrete against today's tree
  (`{a,b}` expands, a trailing `/` covers a directory). A builder that needs any other file stops and reports. A `!`
  after a path marks a file the task rewrites rather than appends to.
- **Wave** is the earliest point the task can start: every need is in an earlier wave, and no two tasks of one wave
  touch the same file except the append-only points below. Dispatch by needs, not by wave boundaries: a wave 3 task
  may start while other wave 2 tasks still run, as soon as its own needs have merged.
- **Model** is the recommended builder: Haiku by default; Sonnet or Opus where a plan names it or the task is a
  protocol or concurrency core (reasons in part 2, section 3). `running` marks work already in flight.
- **Size** is the plan's estimate (the history plan's bands: S up to 300, M up to 700, L up to 1,200 changed lines);
  every task stays under the 1,500-line split threshold of AGENTS.md.

## Preconditions before wave 1 (reviewer, on the integration tree)

1. Merge CAT-3 (`feat/P1-CAT3-fetch-archive`, `25b9269`): it creates `crates/dirigent-catalog`, which CAT-2, CAT-9
   and every later catalog task extend. Resolve root `Cargo.toml` and `Cargo.lock` by the rules below.
2. Repair the HM1 merge (`fb1642a`), which does not build: root `Cargo.toml` lists every internal `dirigent-*` key
   twice in `[workspace.dependencies]` (TOML rejects duplicate keys, so cargo cannot load the workspace; keep one
   line per crate), and three `AgentCommand` literals lack the new `env_remove_prefixes` field
   (`crates/dirigent-server/src/agents_config.rs:252`, `crates/dirigent-acp/src/session_env_tests.rs:22` and `:55`).
3. Run `just ci` on the result and branch every wave 1 worktree from it.

## Append-only registration points

Two tasks of one wave may both edit these files, and a later task may edit them without depending on an earlier
one, because the reviewer union-merges the additions. Only the additions named here are allowed; a task that edits
an existing line of such a file marks it `!` and then owns it alone in its wave.

- `Cargo.toml`: new `members` entries and new `[workspace.dependencies]` lines. A key two branches add is kept once
  with the union of its features (the HM1 merge kept it twice). P0-T13's version bumps merge the same way.
- `Cargo.lock`: never merged by hand. On conflict take the target branch's file and run `cargo update --workspace`,
  which adds the merged branches' packages and upgrades nothing else.
- `crates/*/Cargo.toml`: new lines under `[dependencies]`, `[dev-dependencies]` and `[features]`.
- `crates/*/src/lib.rs`: `mod` and `pub mod` declarations and `pub use` re-exports. In `dirigent-types` and
  `dirigent-drivers` this never touches a contract item.
- `crates/dirigent-ui/src/main.rs`: `mod` declarations.
- `crates/dirigent-server/src/main.rs`: new clap arguments copied into `ServerConfig`, new subcommand variants and
  their match arms.
- `crates/dirigent-server/src/config.rs`: new `ServerConfig` fields with their default in `ServerConfig::new`.
- `crates/dirigent-server/src/app.rs`: after CV-07, one `.merge(crate::<module>::router())` line per module and one
  `AppState` field with its initialisation per service.
- `crates/dirigent-server/src/hooks.rs`: after CV-07, one entry per hook in `all_hooks()`.
- `crates/dirigent-server/src/catalog/mod.rs`: after CAT-13, `mod` lines and the merge of each submodule's router.
- `crates/dirigent-history/src/sources/mod.rs`: one `pub mod` line and one `builtin()` line per source.
- `crates/dirigent-store/src/migrations.rs`: one `MIGRATIONS` entry per migration, numbered by contract section 7
  (2 is CV-02, 3 is CAT-13; a later one takes the next free number when it merges).
- `crates/dirigent-catalog/src/testkit/mod.rs`: `mod` and `pub use` lines.
- `justfile`: new recipes.
- `THIRD_PARTY_NOTICES.md`: a new section by the task that translates code from a project not listed yet.

## Wave 0: merged

| ID | Task | Merged as |
|---|---|---|
| P1-C0 | Unified P1 contract: types, protocol, driver interface | `9d4f7b2` |
| CV-01 | Types contract (contract part; the rest is CV-01r) | P1-C0 |
| CV-04 | Protocol and driver contract | P1-C0 |
| CAT-0 | Catalog contract additions (golden JSON is CAT-0g) | P1-C0 |
| PR-T0 | Prime contract additions | P1-C0 |
| HM-H0 | Hermes contract additions | P1-C0 |
| HI-H0 | History crate seed, registry, Claude Code source | with P1-C0 |
| HI-H1 | Shared readers: read-only SQLite, protobuf | `6283d12` |
| HI-H2 | Codex source | `bf476ba` |
| HI-H3 | Gemini CLI source | `0f42194` |
| HI-H4 | Pi family core and pi source | `42d0ae0` |
| HI-H7 | Kiro source | `361afe3` |
| HI-H8 | Grok source | `510fbb0` |
| HI-H9 | Cline source | `b5e41cf` |
| PR-T1 | Real-Prime harness, fetch script, fixtures | `0d7117d` |
| HM-H1 | `dirigent-hermes` foundation | `fb1642a` |
| CAT-3 | Fetch and archive engine, test kit | `25b9269` on main, not yet in this tree (precondition 1) |

## Wave 1

### Already running (owned until merged; do not dispatch)

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| HI-H10 | CodeBuddy source | M | running | HI-H0 | `crates/dirigent-history/src/sources/codebuddy/`, `crates/dirigent-history/tests/codebuddy_source.rs`, `crates/dirigent-history/tests/fixtures/codebuddy/` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H11 | Kimi Code source | M | running | HI-H0 | `crates/dirigent-history/src/sources/kimi_code/`, `crates/dirigent-history/tests/kimi_code_source.rs`, `crates/dirigent-history/tests/fixtures/kimi-code/` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H12 | OpenClaw source | S | running | HI-H0 | `crates/dirigent-history/src/sources/openclaw/`, `crates/dirigent-history/tests/openclaw_source.rs`, `crates/dirigent-history/tests/fixtures/openclaw/` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H13 | Qoder source | M | running | HI-H0 | `crates/dirigent-history/src/sources/qoder/`, `crates/dirigent-history/tests/qoder_source.rs`, `crates/dirigent-history/tests/fixtures/qoder/` | `crates/dirigent-history/src/sources/mod.rs`, `crates/dirigent-history/src/sources/claude/mod.rs` |
| HI-H14 | DeepSeek source | M | running | HI-H0 | `crates/dirigent-history/src/sources/deepseek/`, `crates/dirigent-history/tests/deepseek_source.rs`, `crates/dirigent-history/tests/fixtures/deepseek/` | `crates/dirigent-history/src/sources/mod.rs`, `crates/dirigent-history/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| HI-H20 | History catalog and tantivy index | L | running | HI-H0 | `crates/dirigent-history/src/{catalog,project}.rs`, `crates/dirigent-history/src/catalog/`, `crates/dirigent-history/src/index/`, `crates/dirigent-history/tests/h20_{batches,bench,catalog,index,scale,search}.rs`, `crates/dirigent-history/tests/h20_common/` | `crates/dirigent-history/src/{lib,meta}.rs`, `crates/dirigent-history/src/sources/claude/builder.rs`, `crates/dirigent-history/tests/claude_source.rs`, `crates/dirigent-history/tests/support/mod.rs`, `crates/dirigent-history/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| HM-H3 | Fake Hermes: `hermes-*` ACP scenarios, fake gateway, CLI shim | M | running | none | `crates/dirigent-fake-hermes/` | `crates/dirigent-fake-agent/src/{agent,runner,scenario,steps}.rs`, `crates/dirigent-fake-agent/scenarios/`, `Cargo.toml`, `Cargo.lock` |
| P0-T13 | Dependency refresh (`tokio-tungstenite` 0.30, `base64` 0.23, `syntect` 5.3) | S | running | none | — | `Cargo.toml`, `Cargo.lock`, `.github/workflows/{ci,release}.yml`, `crates/dirigent-server/src/{auth,highlight}.rs`, `crates/dirigent-server/tests/acceptance_{auth,flow,resume,session}.rs`, `crates/dirigent-bench/src/latency.rs`, `crates/dirigent-fake-agent/tests/e2e_server.rs` |

### Dispatch now (in this order when slots are short: the first six are needed by 16 of the 21 wave 2 tasks)

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CV-01r | Settings merge patch and validation, chord parsing (CV-01 tests 5 to 7) | S | Haiku | P1-C0 | `crates/dirigent-types/src/settings_patch.rs`, `crates/dirigent-types/tests/p1_settings.rs` | `crates/dirigent-types/src/{settings,shortcuts,settings_agents,lib}.rs` |
| CV-02 | Store schema `0002_conversation.sql` (contract section 7 columns) | S | Haiku | P1-C0 | `crates/dirigent-store/migrations/0002_conversation.sql`, `crates/dirigent-store/src/{queue,attachments,projects,scripts}.rs`, `crates/dirigent-store/tests/p1_schema.rs` | `crates/dirigent-store/src/{lib,migrations,error}.rs` |
| CV-08 | UI skeleton with every conversation slot, plus the `ControlsBar` slot for CAT-19 | M | Haiku | CV-04 | `crates/dirigent-ui/src/{composer_input,queue_view,act_queue,attach,user_message,act_attach,context,compaction,panel_activity,sidebar_sessions,act_sessions,panel_projects,run_view,act_projects,panel_settings,shortcut_recorder,theme,act_settings,message_actions,fork_banner,act_fork,controls}.rs`, `crates/dirigent-ui/style/{composer,queue,attachments,context,activity,sidebar,projects,settings,theme,fork,controls}.css` | `crates/dirigent-ui/src/{main,app,state,api,socket,items,transcript,composer}.rs`, `crates/dirigent-ui/index.html`, `crates/dirigent-ui/Cargo.toml`! |
| CAT-2 | Catalog core: validation, platform keys, built-in data | M | Haiku | CAT-3 | `crates/dirigent-catalog/src/{platform,validate,builtin,runtime}.rs`, `crates/dirigent-catalog/data/builtin.jsonl`, `crates/dirigent-catalog/tests/catalog_core.rs` | `crates/dirigent-catalog/src/lib.rs`, `crates/dirigent-catalog/Cargo.toml` |
| PR-T2 | Prime wire mirror and `pa-types` conformance | M | Haiku | PR-T1 | `crates/dirigent-prime/src/wire/{mod,command,inbound,event,message,payload}.rs`, `crates/dirigent-prime/tests/{wire_conformance,wire_fixtures}.rs` | `crates/dirigent-prime/src/lib.rs`, `crates/dirigent-prime/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, `deny.toml` |
| PR-T3 | Fake Prime daemon | M | Haiku | PR-T1 | `crates/dirigent-fake-prime/` | `Cargo.toml`, `Cargo.lock` |
| CAT-20 | Secrets module: XChaCha20-Poly1305 values, key file 0600 (decision) | S | Haiku | none | `crates/dirigent-store/src/secrets.rs`, `crates/dirigent-store/tests/secrets.rs` | `crates/dirigent-store/src/lib.rs`, `crates/dirigent-store/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| CAT-0g | Golden JSON files for the catalog types | S | Haiku | P1-C0 | `crates/dirigent-types/tests/golden/`, `crates/dirigent-types/tests/p1_catalog_golden.rs` | — |
| CAT-9 | Login runner (PTY) | M | Sonnet | CAT-0, CAT-3 | `crates/dirigent-catalog/src/login/{mod,ansi,pty}.rs`, `crates/dirigent-catalog/tests/login_runner.rs` | `crates/dirigent-catalog/src/lib.rs`, `crates/dirigent-catalog/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| CAT-10 | Sandbox manager over the Docker Engine API (`bollard`, ADR 0002) | M | Haiku | CAT-0 | `crates/dirigent-drivers/src/sandbox/{mod,config,validate,engine,manager}.rs`, `crates/dirigent-drivers/tests/sandbox.rs` | `crates/dirigent-drivers/src/lib.rs`, `crates/dirigent-drivers/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| CAT-10b | ACP session over an attached byte stream (the sandbox exec) | S | Sonnet | none | `crates/dirigent-acp/src/transport.rs`, `crates/dirigent-fake-agent/tests/acp_stream.rs` | `crates/dirigent-acp/src/{session,supervisor,lib}.rs` |
| HI-H5 | oh-my-pi source | S | Haiku | HI-H4 | `crates/dirigent-history/src/sources/oh_my_pi.rs`, `crates/dirigent-history/tests/oh_my_pi_source.rs`, `crates/dirigent-history/tests/fixtures/oh-my-pi/` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H6 | Prime Agent source (flat and per-cwd layouts) | S | Haiku | HI-H4 | `crates/dirigent-history/src/sources/prime_agent.rs`, `crates/dirigent-history/tests/prime_agent_source.rs`, `crates/dirigent-history/tests/fixtures/prime-agent/` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H15 | OpenCode source | L | Haiku | HI-H1 | `crates/dirigent-history/src/sources/opencode/`, `crates/dirigent-history/tests/opencode_source.rs`, `crates/dirigent-history/tests/support/opencode_db.rs` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H16 | Hermes Agent source (local `state.db`) | M | Haiku | HI-H1 | `crates/dirigent-history/src/sources/hermes/`, `crates/dirigent-history/tests/hermes_source.rs`, `crates/dirigent-history/tests/support/hermes_db.rs` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H17 | Cursor source | L | Haiku | HI-H1 | `crates/dirigent-history/src/sources/cursor/`, `crates/dirigent-history/tests/cursor_source.rs`, `crates/dirigent-history/tests/support/cursor_db.rs` | `crates/dirigent-history/src/sources/mod.rs` |
| HI-H18 | Antigravity source | L | Haiku | HI-H1 | `crates/dirigent-history/src/sources/antigravity/`, `crates/dirigent-history/tests/antigravity_source.rs`, `crates/dirigent-history/tests/support/antigravity_db.rs` | `crates/dirigent-history/src/sources/mod.rs` |

## Wave 2

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CV-06 | Server transport (one sequence for session and global events) and test harness | M | Haiku | CV-04, P0-T13 | `crates/dirigent-server/tests/support/ws.rs`, `crates/dirigent-server/tests/p1_transport.rs` | `crates/dirigent-server/src/{hub,ws}.rs`, `crates/dirigent-server/tests/support/{mod,mock}.rs` |
| CV-07 | Server core skeleton: hooks, prompt path, module shells, settings service | M | Haiku | CV-04, CV-01r | `crates/dirigent-server/src/{hooks,prompt,queue,attachments,lifecycle,titles,resume,fork,activity,usage,projects,scripts,settings}.rs`, `crates/dirigent-server/tests/p1_skeleton.rs` | `crates/dirigent-server/src/{lib,api,sessions,commands}.rs`, `crates/dirigent-server/src/app.rs`!, `crates/dirigent-server/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| CV-09 | Store: sessions, queue, attachments (plus `agent_binding` and `profile` accessors) | M | Haiku | CV-02 | `crates/dirigent-store/tests/p1_sessions.rs` | `crates/dirigent-store/src/{sessions,queue,attachments}.rs` |
| CV-10 | Store: projects and scripts | M | Haiku | CV-02 | `crates/dirigent-store/tests/p1_projects.rs` | `crates/dirigent-store/src/{projects,scripts}.rs` |
| XP-FA | Fake agent P1 steps: CV-03 and CAT-1 in one task | L | Haiku | HM-H3 | `crates/dirigent-fake-agent/src/login.rs`, `crates/dirigent-fake-agent/scenarios/{p1_context,p1_blocks,p1_resume,p1_title,p1_auth,p1_controls}.json`, `crates/dirigent-fake-agent/tests/{p1_steps,controls_auth}.rs` | `crates/dirigent-fake-agent/src/{agent,scenario,steps,runner,main}.rs` |
| XP-UI | UI slots for the catalog, history, Prime and Hermes panels | M | Haiku | CV-08 | `crates/dirigent-ui/src/agents/{mod,state,view,api,add,signin,console}.rs`, `crates/dirigent-ui/src/history/{mod,state,view,api}.rs`, `crates/dirigent-ui/src/panels/{mod,subagents,goal,heartbeat,refinement,factory}.rs`, `crates/dirigent-ui/src/admin/{mod,skills,memory,schedules,profiles}.rs`, `crates/dirigent-ui/src/{roster,session_controls,agent_note,question}.rs`, `crates/dirigent-ui/style/{agents,agents_signin,history,prime,admin,question}.css` | `crates/dirigent-ui/src/{app,state,socket,items,transcript,main}.rs`, `crates/dirigent-ui/index.html` |
| CV-19 | UI composer: queue, steer, shortcuts | M | Haiku | CV-08 | `docs/user/queue-and-steer.md` | `crates/dirigent-ui/src/{composer,composer_input,queue_view,act_queue}.rs`, `crates/dirigent-ui/style/{composer,queue}.css` |
| CV-20 | UI attachments | M | Haiku | CV-08 | `docs/user/attachments.md` | `crates/dirigent-ui/src/{attach,user_message,act_attach}.rs`, `crates/dirigent-ui/style/attachments.css` |
| CV-21 | UI context meter, compaction divider, activity panel | M | Haiku | CV-08 | `docs/user/context-and-activity.md` | `crates/dirigent-ui/src/{context,compaction,panel_activity}.rs`, `crates/dirigent-ui/style/{context,activity}.css` |
| CV-22 | UI sessions sidebar and session operations | M | Haiku | CV-08 | `docs/user/sessions.md` | `crates/dirigent-ui/src/{sidebar,sidebar_sessions,act_sessions,actions}.rs`, `crates/dirigent-ui/style/sidebar.css` |
| CV-23 | UI projects and run output | M | Haiku | CV-08 | `docs/user/projects.md` | `crates/dirigent-ui/src/{panel_projects,run_view,act_projects}.rs`, `crates/dirigent-ui/style/projects.css` |
| CV-24 | UI settings page | M | Haiku | CV-08 | `crates/dirigent-ui/tests/no_browser_storage.rs`, `docs/user/settings.md` | `crates/dirigent-ui/src/{panel_settings,shortcut_recorder,theme,act_settings}.rs`, `crates/dirigent-ui/style/{settings,theme}.css` |
| CV-27 | UI fork and edit actions | S | Haiku | CV-08 | `docs/user/fork.md` | `crates/dirigent-ui/src/{message_actions,fork_banner,act_fork}.rs`, `crates/dirigent-ui/style/fork.css` |
| CAT-19 | UI model, reasoning, mode and speed pickers | M | Haiku | CV-08 | — | `crates/dirigent-ui/src/controls.rs`, `crates/dirigent-ui/style/controls.css` |
| CAT-4 | Catalog import: registry, distribution JSON, command line | M | Haiku | CAT-2 | `crates/dirigent-catalog/src/import/{mod,registry,distribution,command}.rs`, `crates/dirigent-catalog/tests/fixtures/registry-sample.json`, `crates/dirigent-catalog/tests/import.rs` | `crates/dirigent-catalog/src/lib.rs`, `crates/dirigent-catalog/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| CAT-5 | npm installer and managed Node | L | Haiku | CAT-2, CAT-3 | `crates/dirigent-catalog/src/{npm,range,install_error}.rs`, `crates/dirigent-catalog/src/testkit/{registry,fake_npm}.rs`, `crates/dirigent-catalog/tests/npm_install.rs` | `crates/dirigent-catalog/src/{runtime,lib}.rs`, `crates/dirigent-catalog/src/testkit/mod.rs`, `crates/dirigent-catalog/Cargo.toml` |
| PR-T4 | Prime endpoint and daemon client (one connection actor per endpoint) | L | Sonnet | PR-T2, PR-T3 | `crates/dirigent-prime/src/{endpoint,client}.rs`, `crates/dirigent-prime/src/client/`, `crates/dirigent-prime/tests/client.rs`, `crates/dirigent-fake-prime/tests/client_spawn.rs` | `crates/dirigent-prime/src/lib.rs`, `crates/dirigent-prime/Cargo.toml`, `crates/dirigent-fake-prime/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| PR-T5 | Prime mapper and snapshot catch-up | M | Haiku | PR-T2 | `crates/dirigent-prime/src/map/{mod,events,attach,agent}.rs`, `crates/dirigent-prime/tests/{map_rows,map_golden}.rs`, `crates/dirigent-prime/tests/golden/` | `crates/dirigent-prime/src/lib.rs`, `crates/dirigent-prime/Cargo.toml` |
| HI-H21 | History service: worker thread, watcher, refresh | M | Sonnet | HI-H20 | `crates/dirigent-history/src/service.rs`, `crates/dirigent-history/src/service/{worker,watch,status}.rs`, `crates/dirigent-history/tests/h21_service.rs` | `crates/dirigent-history/src/lib.rs`, `crates/dirigent-history/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| HM-H2 | Hermes gateway clients: WebSocket JSON-RPC, native HTTP, `HermesInstance` | M | Sonnet | HM-H1, HM-H3, P0-T13 | `crates/dirigent-hermes/src/gateway/{mod,rpc,types}.rs`, `crates/dirigent-hermes/src/{native_http,instance}.rs`, `crates/dirigent-hermes/tests/gateway.rs` | `crates/dirigent-hermes/src/lib.rs`, `crates/dirigent-hermes/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| HM-H4 | `dirigent-acp` compatibility for Hermes (`AcpSessionConfig::new`, `session/load`, side prompts) | M | Sonnet | HM-H3, (CAT-10b) | `crates/dirigent-fake-agent/tests/acp_hermes.rs` | `crates/dirigent-acp/src/{config,connection,mapping,permissions,session,actor,lib}.rs`, `crates/dirigent-drivers/src/acp.rs`, `crates/dirigent-fake-agent/tests/support/acp.rs`, `crates/dirigent-fake-agent/tests/acp_client.rs` |

## Wave 3

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CV-12 | Server queue and steer | M | Haiku | CV-06, CV-07, CV-09 | `crates/dirigent-server/tests/acceptance_queue.rs` | `crates/dirigent-server/src/queue.rs` |
| CV-13 | Server attachments | M | Haiku | CV-06, CV-07, CV-09 | `crates/dirigent-server/tests/acceptance_attachments.rs` | `crates/dirigent-server/src/attachments.rs` |
| CV-14 | Server session operations (also passes `profile` and `resume` into `StartSession`) | M | Haiku | CV-06, CV-07, CV-09 | `crates/dirigent-server/tests/acceptance_session_ops.rs` | `crates/dirigent-server/src/{lifecycle,titles,sessions,commands,startup}.rs` |
| CV-15 | Server projects and scripts | M | Haiku | CV-06, CV-07, CV-10 | `crates/dirigent-server/tests/acceptance_projects.rs` | `crates/dirigent-server/src/{projects,scripts}.rs` |
| CV-16 | Server settings routes and activity | M | Haiku | CV-06, CV-07, CV-09 | `crates/dirigent-server/tests/acceptance_settings_activity.rs` | `crates/dirigent-server/src/{settings,activity}.rs` |
| CV-17 | Server context and compaction, plus the metadata hook for every `SessionDetail` event and `AgentBound` | M | Haiku | CV-06, CV-07, CV-09 | `crates/dirigent-server/tests/acceptance_context.rs` | `crates/dirigent-server/src/usage.rs` |
| XP-SV | Server pass-through routes (control, question, sub-agent, extension), `admin/*` dispatch, agent events | M | Haiku | CV-06, CV-07 | `crates/dirigent-server/src/{passthrough,admin,agent_events}.rs`, `crates/dirigent-server/tests/{acceptance_passthrough,acceptance_admin}.rs` | `crates/dirigent-server/src/{lib,app}.rs` |
| HI-H22 | History server integration: routes, `HistoryChanged`, Dirigent's own sessions (not "open") | M | Sonnet | HI-H21, CV-06, CV-07 | `crates/dirigent-server/src/history.rs`, `crates/dirigent-server/tests/acceptance_history.rs` | `crates/dirigent-server/src/{lib,app,hooks,config,main}.rs`, `crates/dirigent-server/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, `README.md`, `docker-compose.yml` |
| HI-H24 | History search benchmark | S | Haiku | HI-H21 | `crates/dirigent-bench/src/history_search.rs` | `crates/dirigent-bench/src/{lib,main,budget}.rs`, `crates/dirigent-bench/tests/smoke.rs`, `crates/dirigent-bench/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| PR-T6 | Prime driver | L | Opus | PR-T4, PR-T5 | `crates/dirigent-drivers/src/prime.rs`, `crates/dirigent-drivers/src/prime/{actor,commands,attach,admin}.rs`, `crates/dirigent-drivers/tests/prime_driver.rs` | `crates/dirigent-drivers/src/lib.rs`, `crates/dirigent-drivers/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| HM-H5 | `HermesDriver`: one driver per instance, profile per session | M | Sonnet | HM-H2, HM-H4 | `crates/dirigent-drivers/src/hermes.rs`, `crates/dirigent-drivers/src/hermes/{actor,spare,subagents}.rs`, `crates/dirigent-fake-hermes/tests/hermes_driver.rs` | `crates/dirigent-drivers/src/lib.rs`, `crates/dirigent-drivers/Cargo.toml`, `crates/dirigent-fake-hermes/Cargo.toml`, `crates/dirigent-server/src/agents_config.rs`, `Cargo.lock` |
| HM-H6 | Hermes remote transcripts and the differential fixture generator | M | Haiku | HM-H2, HI-H16 | `crates/dirigent-hermes/src/history.rs`, `scripts/hermes-fixtures/`, `crates/dirigent-hermes/tests/history.rs`, `crates/dirigent-hermes/tests/fixtures/history/` | `crates/dirigent-hermes/src/lib.rs`, `crates/dirigent-hermes/Cargo.toml` |
| CAT-6 | uv and script installers | M | Haiku | CAT-3, CAT-5 | `crates/dirigent-catalog/src/{uv,script}.rs`, `crates/dirigent-catalog/src/testkit/fake_uv.rs`, `crates/dirigent-catalog/tests/uv_script.rs` | `crates/dirigent-catalog/src/{install_error,lib}.rs`, `crates/dirigent-catalog/src/testkit/mod.rs` |
| CV-05 | ACP mapping of usage, commands and compaction, plus the handshake part of CAT-7 | L | Sonnet | XP-FA, HM-H4, P0-T13 | `crates/dirigent-fake-agent/tests/{p1_acp_context,acp_auth_start}.rs` | `crates/dirigent-acp/src/{mapping,connection,config,session}.rs`, `crates/dirigent-acp/Cargo.toml`, `Cargo.lock` |
| CAT-17 | UI agents page | M | Haiku | XP-UI | — | `crates/dirigent-ui/src/agents/{mod,state,view,api}.rs`, `crates/dirigent-ui/style/agents.css` |
| CAT-18 | UI add agent and sign-in | M | Haiku | XP-UI | — | `crates/dirigent-ui/src/agents/{add,signin,console}.rs`, `crates/dirigent-ui/style/agents_signin.css` |
| PR-T8 | UI Prime panels: sub-agents, goal, heartbeat, refinement, factory, roster, autonomy, export | L | Haiku | XP-UI | — | `crates/dirigent-ui/src/panels/{mod,subagents,goal,heartbeat,refinement,factory}.rs`, `crates/dirigent-ui/src/{roster,session_controls,agent_note}.rs`, `crates/dirigent-ui/style/prime.css` |

## Wave 4

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CV-11 | ACP prompt blocks and resume (reuses HM-H4's `session/load`, replay muted) | M | Sonnet | CV-05, XP-FA, HM-H4 | `crates/dirigent-fake-agent/tests/{p1_acp_prompt,p1_acp_resume}.rs` | `crates/dirigent-acp/src/{actor,session,connection,config,error,lib}.rs` |
| CAT-7 | ACP probe and `authenticate` (`AcpProbe`, `AcpAuth`) | M | Sonnet | CV-05, XP-FA | `crates/dirigent-acp/src/{probe,auth}.rs`, `crates/dirigent-fake-agent/tests/probe_auth.rs` | `crates/dirigent-acp/src/lib.rs` |
| CAT-11 | Installer, resolver, versions, updates, jobs | L | Sonnet | CAT-2, CAT-3, CAT-5, CAT-6 | `crates/dirigent-catalog/src/{install,layout,resolve,update,jobs}.rs`, `crates/dirigent-catalog/tests/installer.rs` | `crates/dirigent-catalog/src/{install_error,lib}.rs`, `crates/dirigent-catalog/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| PR-T7 | Prime server and store wiring: start-up re-attach, exports, `protocol = "prime"` | M | Haiku | PR-T6, XP-SV, CV-12, CV-14, CV-17, (HM-H5) | `crates/dirigent-server/src/exports.rs`, `crates/dirigent-server/tests/acceptance_prime.rs` | `crates/dirigent-store/src/sessions.rs`, `crates/dirigent-server/src/{startup,agents_config,lib,app}.rs`, `crates/dirigent-server/Cargo.toml`, `Cargo.lock` |
| HI-H23 | History UI | M | Haiku | HI-H22, XP-UI | `docs/user/history.md` | `crates/dirigent-ui/src/history/{mod,state,view,api}.rs`, `crates/dirigent-ui/style/history.css` |
| HM-H7 | Hermes admin over `agent_request`: profiles, skills, memory, schedules, models | M | Haiku | HM-H5, XP-SV | `crates/dirigent-drivers/src/hermes/admin.rs`, `crates/dirigent-fake-hermes/tests/hermes_admin.rs` | `crates/dirigent-drivers/src/hermes.rs` |
| HM-H8b | UI question dialog and a folded `hermes-*` event-stream test | S | Haiku | XP-UI, HM-H5 | `crates/dirigent-ui/tests/hermes_flow.rs`, `crates/dirigent-ui/tests/fixtures/` | `crates/dirigent-ui/src/question.rs`, `crates/dirigent-ui/style/question.css` |

## Wave 5

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CV-18 | ACP driver wiring: `PromptWith`, resume notices, metadata pass-through | M | Haiku | CV-11 | `crates/dirigent-fake-agent/tests/p1_driver.rs` | `crates/dirigent-drivers/src/acp.rs`, `crates/dirigent-drivers/src/acp/actor.rs`, `crates/dirigent-drivers/src/acp/actor/events.rs` |
| CAT-12 | Preflight and health | M | Haiku | CAT-2, CAT-7, CAT-11 | `crates/dirigent-catalog/src/preflight.rs`, `crates/dirigent-catalog/tests/preflight.rs` | `crates/dirigent-catalog/src/lib.rs`, `crates/dirigent-catalog/Cargo.toml` |
| PR-T9 | Prime real-binary suites, nightly job, native built-in agent entry, user guide | S | Haiku | PR-T6, PR-T7 | `crates/dirigent-drivers/tests/{prime_real,prime_real_kernel}.rs`, `.github/workflows/nightly-prime.yml`, `docs/agents/prime.md` | `crates/dirigent-server/src/agents_config.rs` |
| HM-H8a | UI admin pages: skills, memory, schedules, profiles | M | Haiku | XP-UI, HM-H7 | `docs/user/admin-pages.md` | `crates/dirigent-ui/src/admin/{mod,skills,memory,schedules,profiles}.rs`, `crates/dirigent-ui/style/admin.css` |
| HM-H9 | Real Hermes contract suite and `dirigent-fake-llm` | M | Haiku | HM-H5, HM-H6, HM-H7 | `crates/dirigent-fake-llm/`, `crates/dirigent-fake-hermes/tests/hermes_contract.rs`, `scripts/hermes-contract/`, `.github/workflows/hermes-contract.yml` | `Cargo.toml`, `Cargo.lock`, `justfile` |

## Wave 6

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CV-25 | Server resume, lazy and explicit, from the stored `AgentBinding` | M | Haiku | CV-12, CV-14, CV-18 | `crates/dirigent-server/tests/acceptance_session_resume.rs` | `crates/dirigent-server/src/resume.rs` |
| CV-26 | Server fork and rewind | M | Haiku | CV-09, CV-13, CV-14, CV-18 | `crates/dirigent-server/tests/acceptance_fork.rs` | `crates/dirigent-server/src/fork.rs` |
| CAT-8 | ACP controls: parsing, snapshots, set commands, driver forwarding | L | Sonnet | XP-FA, CV-11, CV-18 | `crates/dirigent-acp/src/controls.rs`, `crates/dirigent-fake-agent/tests/controls.rs` | `crates/dirigent-acp/src/{connection,mapping,session,actor,lib}.rs`, `crates/dirigent-drivers/src/acp.rs`, `crates/dirigent-drivers/src/acp/actor.rs` |
| CAT-13 | Catalog service, store and events: migration 0003, `AgentDirectory` | L | Haiku | CAT-4, CAT-11, CAT-12, CAT-20, CV-02, CV-07, CV-14, PR-T6, HM-H5, (PR-T7), (PR-T9) | `crates/dirigent-store/migrations/0003_catalog.sql`, `crates/dirigent-store/src/catalog.rs`, `crates/dirigent-server/src/catalog/{mod,service,directory,secrets,events}.rs`, `crates/dirigent-server/tests/catalog_service.rs` | `crates/dirigent-store/src/{lib,migrations}.rs`, `crates/dirigent-server/src/{sessions,startup,config,main,app,lib,agents_config}.rs`, `crates/dirigent-server/Cargo.toml`, `Cargo.toml`, `Cargo.lock` |
| HM-H10 | Remote Hermes end to end over SSH | S | Haiku | HM-H9 | `scripts/hermes-contract/ssh/`, `crates/dirigent-fake-hermes/tests/hermes_remote.rs` | `.github/workflows/hermes-contract.yml` |

## Wave 7

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CAT-14 | Catalog HTTP API | M | Haiku | CAT-13 | `crates/dirigent-server/src/catalog/{api_catalog,api_agents,api_jobs}.rs`, `crates/dirigent-fake-agent/tests/catalog_api.rs` | `crates/dirigent-server/src/catalog/mod.rs`, `crates/dirigent-fake-agent/Cargo.toml` |
| CAT-15 | Auth, controls and sandbox in sessions | L | Sonnet | CAT-7, CAT-8, CAT-9, CAT-10, CAT-10b, CAT-13, XP-SV | `crates/dirigent-server/src/catalog/{api_auth,api_logins,api_sandbox}.rs`, `crates/dirigent-fake-agent/tests/{catalog_auth,catalog_controls}.rs` | `crates/dirigent-server/src/{sessions,commands,passthrough}.rs`, `crates/dirigent-server/src/catalog/{mod,directory}.rs`, `crates/dirigent-fake-agent/Cargo.toml` |
| HI-H22b | Open a history session in Dirigent (`HISTORY_OPEN`, H22 test 9, the UI button) | S | Haiku | HI-H22, HI-H23, CV-25 | `crates/dirigent-server/tests/acceptance_history_open.rs` | `crates/dirigent-server/src/history.rs`, `crates/dirigent-ui/src/history/view.rs` |
| CV-28 | Conversation end to end and the user docs index | M | Haiku | CV-01r, CV-02, CV-05, CV-06, CV-07, CV-08, CV-09, CV-10, CV-11, CV-12, CV-13, CV-14, CV-15, CV-16, CV-17, CV-18, CV-19, CV-20, CV-21, CV-22, CV-23, CV-24, CV-25, CV-26, CV-27, XP-FA | `crates/dirigent-fake-agent/tests/e2e_p1.rs`, `crates/dirigent-fake-agent/scenarios/e2e_p1.json`, `docs/user/README.md` | `crates/dirigent-fake-agent/Cargo.toml`, `Cargo.lock` |

## Wave 8

| ID | Task | Size | Model | Needs | Creates | Modifies |
|---|---|---|---|---|---|---|
| CAT-16 | Catalog conformance suite, `dirigent agents` CLI, docs | M | Haiku | CAT-14, CAT-15 | `crates/dirigent-fake-agent/tests/catalog_conformance.rs`, `crates/dirigent-fake-agent/tests/catalog_conformance/`, `crates/dirigent-server/src/cli/agents.rs`, `docs/user/agents.md`, `scripts/sandbox-smoke.sh` | `crates/dirigent-server/src/{cli,main}.rs`, `crates/dirigent-catalog/data/builtin.jsonl`, `crates/dirigent-fake-agent/Cargo.toml`, `docs/ARCHITECTURE.md`, `justfile`, `Dockerfile` |

Critical paths (one task per wave): catalog CAT-2, CAT-5, CAT-6, CAT-11, CAT-12, CAT-13, CAT-15, CAT-16 (eight
waves, the length of the phase); conversation HM-H3, XP-FA, CV-05, CV-11, CV-18, CV-25, CV-28; Hermes HM-H3, HM-H4,
HM-H5, HM-H7, HM-H9, HM-H10; Prime PR-T2, PR-T4, PR-T6, PR-T7, PR-T9; history HI-H20, HI-H21, HI-H22, HI-H23, then
HI-H22b after CV-25. Part 2 explains how the shared modules are ordered and what moved between tasks.
