# Phase 1 plan: history parser tasks for JSON and JSONL stores

Part of the [history plan](P1-history.md). Each task adds one module under `crates/dirigent-history/src/sources/`,
its fixtures under `tests/fixtures/<agent-id>/` and its tests in `tests/<agent-id>_source.rs`. Codeg references are
to `/opt/data/projects/reference/codeg/src-tauri/src/parsers/<file>.rs` at Codeg 0.50.1; line ranges are where to
read, not what to copy verbatim. The layout and format notes are summaries for orientation: where they and the Codeg
code disagree, the code wins, and the builder notes the difference in the module doc.

## Rules for every parser task

1. **Read the reference first:** `crates/dirigent-history/src/sources/claude/` and its tests. Copy the structure:
   a `pub const AGENT_ID` (the agent's catalog id, as in the task heading), a source type with `new(&SourceEnv)` and `with_<root>(path)`, `scan` through
   `scan::scan_files` (or one query for databases), `read_meta` as a summary-only pass, `load` building the transcript
   by folding `SessionEventKind`s with `Transcript::apply`. Register it in `sources::builtin` (one line, keep the
   order of the task table; merge conflicts there are expected and trivial).
2. **Port, then trim.** The Codeg file named in the task is the behaviour reference. Port what Dirigent's model can
   show (the mapping below) and list what you left out in the module doc comment, like `sources/claude/mod.rs` does. Start
   the file with `// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.`
   and cite the Codeg line ranges you ported.
3. **Fixtures are synthetic.** Write them by hand from the format description (a short Python or Rust generator is
   fine; commit its output, not the generator). Never copy a real session, not even an anonymised one, and never read
   the real home directory in tests: build sources with `with_<root>(fixture_dir)` or a `SourceEnv` that points at a
   temporary directory. Fixtures live in `crates/dirigent-history/tests/fixtures/<agent-id>/`, laid out exactly like
   the agent's store, with ids like `0b9a1c2e-…-0000000000NN`, paths under `/home/dev/…` and at most about 20 KB per file.
4. **No panics, ever.** Release builds use `panic = "abort"`, so a parser panic takes the whole server down. Read
   foreign data with `.get()`, `as_str()`, `as_u64()` and `try_from`, never `[]` indexing, `unwrap` or `as` casts on
   it. Unknown record kinds and fields are ignored; lines that do not parse count in `skipped_lines`.
5. **Common acceptance tests** (in `tests/<agent-id>_source.rs`, numbered `<task>_c1` and so on), plus the task's own:
   - C1 `scan` lists exactly the fixture sessions (not sidecars, sub-agent files or unrelated files), with stamps that
     match the files; a missing store yields an empty list, not an error.
   - C2 `read_meta` of the main fixture asserts every `SessionMeta` field: key, title, cwd, git branch, models,
     created and updated time, message count, usage, parent, location, stamp.
   - C3 `load` of the main fixture equals an expected `Vec<TranscriptItem>` exactly (`assert_eq!` on the whole list).
   - C4 an edge fixture with unknown record kinds, unknown fields, wrongly typed fields, one invalid line and a
     truncated last record loads with the expected items and `skipped_lines`.
   - C5 every byte prefix (step 13) of every fixture loads and summarises without panicking (copy `h0_9`).
   - C6 the store directory resolves from `SourceEnv`: the home default and every relocation variable the task names.
   - C7 `read_meta` and `load` agree on the summary.
   - C8 `SourceRegistry::with_builtin_sources` finds the fixtures through the relocation variable (copy `h0_15`).
6. Run each new test once against a deliberately broken parser to see it fail (AGENTS.md), and say so in the commit.
7. Clippy (1.100, pedantic, `-D warnings`) rejects `assert!(x.is_empty())` without a message showing `x`, and
   `map(f).unwrap_or_default()`; integration test files start with
   `#![allow(clippy::expect_used, clippy::unwrap_used)]` like the H0 tests. Run cargo in the background with a log
   file: the shared build queue can hold a job for many minutes.

## Mapping into the transcript model

Sources produce the same `Transcript` a live session has, by folding `SessionEventKind`s with `Transcript::apply`:

| Agent data | Events |
|---|---|
| user prompt (text blocks joined with a blank line; images as `[image]`) | `ItemAdded(UserMessage { id: record id })` |
| assistant text; adjacent text blocks of one response | `AgentMessageChunk` with one id `<response-id>#<n>`, blocks joined with a blank line |
| reasoning; adjacent fragments of one response | `ThoughtChunk`, fragments joined directly |
| tool call | `ItemAdded(ToolCall { status: Pending, title, kind, locations, raw_input, content: diffs for edits })` |
| tool result | `ToolCallUpdated { status: Completed or Failed, content: Some([Text(output, at most 64 KiB)]) }`; a successful edit keeps its diff (`content: None`) |
| todo or plan tool | `PlanUpdated { entries }` instead of a tool call |
| interrupted turn | `TurnEnded { Cancelled }` |
| explicit stop reason other than "tool use" | `TurnEnded`, after the response's last block |
| request error the agent recorded | `ItemAdded(Notice { Error, text })` |
| context compaction | `ItemAdded(Notice { Info, "Context compacted" })` |
| injected context (system reminders, environment blocks, instruction echoes), bookkeeping records | nothing |

Titles: the name the user set, then the agent's generated title, then the first prompt through
`text::title_from_text` (first line, links folded, at most 100 characters). Created and updated times are the
minimum and maximum timestamp over conversation records. Usage counts each model request once (deduplicated by
response id, keeping the largest payload). `message_count` counts `UserMessage` and `AgentMessage` items, and is
computed the same way in `read_meta` and `load` (C7).

## H2 Codex (`codex`, size L)

- **Store:** `$CODEX_HOME` or `~/.codex`. Rollouts `sessions/YYYY/MM/DD/rollout-<YYYY-MM-DDTHH-MM-SS>-<thread>.jsonl`;
  after a revert Codex writes `rollout-<ts>-<thread>_<rollout>.jsonl` and only the newest file per thread is the
  session (`RolloutFileName` 58-98, `rollout_paths` 387-632). Thread names in `session_index.jsonl`
  (`load_thread_name_index` 633-665, `is_usable_thread_name` 6887).
- **Format:** lines `{timestamp, type, payload}`. `session_meta` (id, cwd, git.branch, cli version), `turn_context`
  (model), `event_msg` (`user_message`, `agent_message`, `agent_reasoning`, `token_count` with
  `info.total_token_usage`, `turn_aborted`), `response_item` (`message`, `reasoning`, `function_call` with JSON-string
  `arguments`, `function_call_output`, `custom_tool_call`, `custom_tool_call_output`, `local_shell_call`), `compacted`.
- **Port:** summary `parse_jsonl_summary` 666-1106; transcript from `parse_conversation_detail` 3511-6012 (read the
  `event_msg` and `response_item` arms only); arguments and output 1232-1260; usage 6013-6120; injected context
  6645-6700; duplicate user messages 7031. Leave out forks, sub-agent seeds, goals, code mode, citations.
- **Mapping:** user and agent text from `event_msg`; `response_item.message` only in files without any
  `user_message` event (older CLIs). `shell`, `exec_command` and `local_shell_call` are Execute calls titled by the
  command; `apply_patch` is an Edit call whose content is the patch text and whose locations are its
  `*** Update/Add/Delete File:` paths; `update_plan` becomes a plan. Usage is the last `total_token_usage`, with
  cached input as cache reads.
- **Fixtures:** `codex/sessions/2026/03/01/rollout-2026-03-01T10-00-00-<thread>.jsonl` (meta, turn context, prompt,
  reasoning, shell call and output, apply_patch, update_plan, agent message, two token counts), a reverted thread
  (two files), `session_index.jsonl` with a name and a blank name, an edge file.
- **Tests:** C1 to C8, plus 9 only the newest rollout of a reverted thread is listed; 10 the session index name wins
  and a blank one is ignored; 11 no message appears twice; 12 usage is the last cumulative count; 13 apply_patch
  locations; 14 an older-format file without `event_msg` messages still has its prompts and replies.

## H3 Gemini CLI (`gemini-cli`, size M)

- **Store:** `$GEMINI_CLI_HOME/.gemini` or `~/.gemini` (`resolve_gemini_base_dir` 1099-1119). Sessions
  `tmp/<project>/chats/session-*.json` or `.jsonl`; sub-agents `chats/<parent-id>/<id>.jsonl`
  (`subagent_parent_id_from_chat_path` 98); the project's directory from `tmp/<project>/.project_root` or the alias map
  `projects.json` (`resolve_project_root` 451-493).
- **Format:** a JSON file `{sessionId, startTime, lastUpdated, messages: [...]}` with message types `user`, `gemini`,
  `info`, `error`; `gemini` messages carry `thoughts`, `toolCalls` (with results) and `tokens`. JSONL files hold a
  metadata line and one record per message, plus `$set` (replace the message list) and `$rewindTo` (cut after a
  message) operations (`parse_chat_value` 248-336, `parse_jsonl_chat_value` 337-424).
- **Port:** listing 425-450, summary 646-759, user blocks 597-645, assistant blocks 822-910, usage 911-941,
  transcript 942-1098.
- **Fixtures:** a JSON session with a thought, a tool call with result and tokens; a JSONL session using `$set` and
  `$rewindTo`; a sub-agent JSONL; `.project_root` for one project and `projects.json` for another.
- **Tests:** C1 to C8, plus 9 a rewind drops the messages after its target; 10 `$set` replaces the list; 11 the
  sub-agent session has `parent` set to its parent's key; 12 cwd from `.project_root` and from `projects.json`.

## H4 Pi family core and pi (`pi`, size M)

- **Store:** session dir `PI_CODING_AGENT_SESSION_DIR`, else an absolute `sessionDir` in `<agent dir>/settings.json`,
  else `<agent dir>/sessions`, where the agent dir is `PI_CODING_AGENT_DIR` (`~` expanded) or `~/.pi/agent`
  (pi.rs 50-120, 199-277). Files `<sessions>/--<cwd, / as ->--/<timestamp>_<uuid>.jsonl`; custom dirs may be flat.
- **Format:** first line `{"type":"session","version":3,"id","timestamp","cwd"}`; then entries with `id`, `parentId`
  and `type`: `message` (roles `user`, `assistant`, `toolResult`, `bashExecution`, `custom`, `branchSummary`,
  `compactionSummary`), `model_change`, `session_info` (name), `compaction`, `branch_summary`, `custom_message`.
  The file is a tree; the conversation is the path from the last entry back to the root (`active_branch` 906-948).
- **Port:** doc 278-340, `parse_session` 587-685, records 1011-1339, content 1340-1500, usage 1562-1581, title 1642.
  Put the tree walk and the entry mapping in `sources/pi_family/` with the pi specifics in `sources/pi.rs`, so H5
  and H6 reuse them.
- **Fixtures:** `pi/agent/sessions/--home-dev-demo--/2026-03-03T08-00-00-000Z_<uuid>.jsonl` with an abandoned branch,
  a tool call and result, a bash execution, a model change, a rename and per-message usage; `settings.json` cases.
- **Tests:** C1 to C8, plus 9 entries off the active branch are absent; 10 the last `session_info` name is the title;
  11 a bash execution is an Execute tool call with its output; 12 a relative `sessionDir` is ignored.

## H5 oh-my-pi (`oh-my-pi`, size S, after H4)

- **Store:** `~/.omp/agent/sessions/<encoded cwd>/*.jsonl` (cwd under home as `-<relative path>`, otherwise
  `--<path>--`). No Codeg parser: the reference is the oh-my-pi session documentation
  (`docs/session.md` and `docs/session-switching-and-recent-listing.md` in github.com/can1357/oh-my-pi); record the
  commit you read in the module doc.
- **Format:** the pi v3 tree plus a title slot at the top of the file and a `continuationOf` header link; the
  `history.db` title index is not read.
- **Fixtures:** `omp/agent/sessions/-dev-demo/<timestamp>_<uuid>.jsonl` with a title slot, and a continuation of it.
- **Tests:** C1 to C8 through `pi_family`, plus 9 the title slot wins over the first prompt; 10 a continued session
  has `parent` set to the session it continues.

## H6 Prime Agent (`prime-agent`, size S, after H4)

- **Store:** `PRIME_AGENT_CODING_AGENT_DIR` (`~` expanded) or `~/.prime/agent`, then `sessions/`: current builds write
  flat `<uuidv7>.jsonl` (`pa-core/src/session/manager/ids.rs`), older ones pi's `<encoded cwd>/<timestamp>_<uuid>.jsonl`;
  read both. Reference: `/opt/data/projects/reference/prime-agent` (MIT), `pa-types/src/session.rs` and
  `pa-core/src/session/discovery.rs`; ported code gets a header naming Prime Agent (MIT). If the Prime driver
  (P1-A2) has made `pa-types` a workspace dependency by then, deserialise its session entry types instead of
  reading `serde_json::Value`, keeping unknown entry types non-fatal.
- **Format:** pi's header plus `parentSession` and `git { branch }`; extra entry types (`tool_started`,
  `tool_progress`, `session_state`, `git_state`, `child_usage_attributed`, `service_tier_change`) are ignored.
- **Fixtures:** `prime/agent/sessions/<uuidv7>.jsonl` (with a child session naming it in `parentSession`) and one file
  in the older per-cwd layout.
- **Tests:** C1 to C8, plus 9 both layouts are listed; 10 `parentSession` sets `parent`; 11 the header's git branch.

## H7 Kiro (`kiro`, size M)

- **Store:** `KIRO_HOME` (used verbatim) or `~/.kiro`, then `sessions/cli/<id>.jsonl` (event log) with `<id>.json`
  (metadata rewritten each turn). `<id>.lock`, `.history` and the `<id>/` directory are ignored (kiro.rs 1-80).
- **Format:** records `{"version":"v1","kind","data"}` with kinds `Prompt`, `AssistantMessage`, `ToolResults`,
  `Compaction`, `Clear`, `ResetTo`, `CancelledPrompt`; only prompts carry a timestamp (epoch seconds); the model comes
  from the metadata's `rts_model_state.model_info.model_id`.
- **Port:** metadata 145-225, blocks 280-484, tool names 485-617, transcript 734-859, summary 884-920.
- **Stamp:** the log's location, with `len` the sum and `modified_ms` the newer of log and metadata; `locate` maps
  both files to the log.
- **Mapping:** `Clear` is a `/clear` user message (the history before it stays), `ResetTo` is ignored (the rewind
  forks into a new session), a `CancelledPrompt` repeating a prompt's message id is shown once, `Compaction` is the
  compaction notice (kiro.rs 760-830).
- **Fixtures:** `kiro/sessions/cli/<id>.jsonl` and `<id>.json` with a prompt, an assistant message with a tool use,
  tool results, a compaction and a clear; a second session with a cancelled prompt and a `ResetTo`; a `.lock` file.
- **Tests:** C1 to C8, plus 9 `/clear` appears as a user message and nothing is dropped; 10 a repeated cancelled
  prompt appears once; 11 changing only the metadata file changes the stamp; 12 the model from `rts_model_state`.

## H8 Grok (`grok`, size M)

- **Store:** `$GROK_HOME` or `~/.grok`, then `sessions/<percent-encoded cwd>/<session id>/` holding `summary.json`
  (cwd, times, `current_model_id`, generated title, branch, `session_kind` and parent for sub-agents) and
  `updates.jsonl` (grok.rs 68-103, 170-226).
- **Format:** `updates.jsonl` is the agent's ACP `session/update` stream, one JSON-RPC notification per line with a
  timestamp in epoch seconds: `user_message_chunk`, `agent_message_chunk`, `agent_thought_chunk`, `tool_call`,
  `tool_call_update`, plus Grok's `turn_completed`, `task_backgrounded`, `task_completed`. It maps almost one to one
  onto `SessionEventKind`; reuse the ACP mapping table of [P0.md](P0.md) task T2 for the shapes.
- **Port:** summary 262-312, `read_summary_json` 604-653, `parse_updates` 708-1117, tool status and results
  1514-1600.
- **Location and stamp:** `updates.jsonl`; stamp combines it with `summary.json` (as H7); `locate` maps both.
- **Fixtures:** one session directory with chunks split mid-word, a tool call with updates, a thought and a completed
  turn; a sub-agent session whose `summary.json` names its parent.
- **Tests:** C1 to C8, plus 9 chunks of one message join into one item; 10 tool updates merge into their call;
  11 the sub-agent's `parent`; 12 the percent-encoded directory decodes to the cwd when `summary.json` lacks it.

## H9 Cline (`cline`, size M)

- **Store:** data dir `CLINE_DATA_DIR`, else `<CLINE_DIR>/data`, else `~/.cline/data`, values trimmed (296-320).
  Version 3: `sessions/<id>/<id>.json` (manifest), `<id>.messages.json`, `<id>.compaction.json`; other
  `*.messages.json` files in the directory belong to teammates and are skipped. Legacy: `state/taskHistory.json` and
  `tasks/<id>/api_conversation_history.json`.
- **Format:** messages are Anthropic-shaped (`role`, content blocks `text`, `thinking`, `tool_use`, `tool_result`);
  user text wraps the prompt in `<task>` or `<feedback>` and appends `<environment_details>`, which is removed.
- **Port:** structures 1-140, store reading 355-461, transcript 515-672, summary 797-871, legacy 888-1143, user parts
  and content 1144-1600.
- **Location and stamp:** version 3: the manifest, stamp combined with the messages file; legacy: the conversation
  file, metadata from `taskHistory.json` (a change there maps to `None`, a rescan).
- **Fixtures:** a version 3 session with a teammate file and a compaction file; a legacy task with its history entry.
- **Tests:** C1 to C8, plus 9 teammate files are not sessions; 10 environment details are removed from prompts;
  11 a legacy task is listed with its `taskHistory.json` title; 12 a compaction becomes the compaction notice.

## H10 CodeBuddy (`codebuddy`, size M)

- **Store:** `CODEBUDDY_CONFIG_DIR` or `~/.codebuddy` (codebuddy.rs 28-54), then
  `projects/<encoded cwd>/<session id>.jsonl`, Claude Code's layout; `<session>/subagents/*.jsonl` are not listed
  (`is_subagent_transcript` 475). Reuse `scan` and `locate` logic from `sources/claude/mod.rs`, not its records.
- **Format:** OpenAI Agents SDK items: `type` `message` (`role`, `content[]` with `input_text` and `output_text`),
  `reasoning`, `function_call` and `function_call_result` with call ids, plus title and compaction records;
  timestamps in epoch milliseconds.
- **Port:** summary 95-186, transcript 187-448, records 548-760, tool names 992-1094, tool output 1095-1181,
  injected prompts 1182-1200, compaction 1201-1240.
- **Fixtures:** a main transcript with reasoning, a function call and its result, a title record and a compaction;
  a sub-agent transcript next to it.
- **Tests:** C1 to C8, plus 9 the sub-agent transcript is not listed; 10 an injected user record is not a message;
  11 a failed function call result fails the tool call.

## H11 Kimi Code (`kimi-code`, size M)

- **Store:** `KIMI_CODE_HOME` or `~/.kimi-code` (kimi_code.rs 27-91): `sessions/<bucket>/<id>/agents/main/wire.jsonl`
  (the conversation), `sessions/<bucket>/<id>/state.json` (title), `session_index.jsonl` (work directory per
  session), `logs/kimi-code.log` (model).
- **Format:** `wire.jsonl` records agent protocol messages (prompts, content parts, tool calls and results, usage per
  step); read `parse_wire` 352-608 for the record kinds.
- **Port:** index 126-154, summary 155-194, transcript 195-257, wire 352-608, prompts 705-751, tool previews 934-980,
  usage 1256-1296, title and model 1344-1403.
- **Location and stamp:** `wire.jsonl`, stamp combined with `state.json`.
- **Fixtures:** one session with `state.json`, its index line and a log line naming the model; a second session
  without an index line.
- **Tests:** C1 to C8, plus 9 cwd from `session_index.jsonl`; 10 model from the log; 11 a session without index line
  has no cwd but is listed.

## H12 OpenClaw (`openclaw`, size S)

- **Store:** `~/.openclaw/agents/<agent>/sessions/<session>.jsonl`, archives `<session>.jsonl.reset.<ts>` and a
  `sessions.json` index per agent (openclaw.rs 363-402). The native id is `<agent>/<session>`.
- **Format:** a pi-style tree (`session` header, `message` entries with `parentId`, roles `user`, `assistant`,
  `toolResult`, usage with `input`, `output`, `cacheRead`, `cacheWrite`). User text carries prefixes (sender block,
  timestamp, working directory) that are removed (20-120; write plain string code, no regex dependency).
- **Port:** tree 121-345, summaries 403-508, transcript 509-716, extraction helpers 911-1102. Codeg lists every
  branch; Dirigent lists the file once with its newest branch, like pi.
- **Fixtures:** two agents, one session with a branch and prefixed user text, one reset archive.
- **Tests:** C1 to C8, plus 9 prefixes are removed; 10 a reset archive is listed as its own session with native id
  `<agent>/<session>@reset-<ts>`; 11 the native id contains the agent directory.

## H13 Qoder (`qoder`, size M)

- **Store:** `QODER_CONFIG_DIR`, `QODER_CLI_HOME` or `~/.qoder` (qoder.rs 65-129), then
  `projects/<encoded cwd>/<session id>.jsonl`.
- **Format:** Claude Code's envelope plus records `runtime-config`, `active-leaf`, `last-prompt`, `token-stats`,
  `content-replacement`, `mode`, `tag`, `workspace-directories`; the conversation is a graph and the shown branch is
  the path from the `active-leaf` back through `parentUuid` (`active_branch` 447-593).
- **Port and reuse:** compute the active branch (447-635), then feed its records in file order to the Claude builder:
  make the needed items of `sources/claude/` `pub(crate)` and give the builder the agent id. Transcript differences
  are in 636-933; summary and detail 1353-1479.
- **Fixtures:** a session with two branches and an `active-leaf` pointing into the second; parallel tool results.
- **Tests:** C1 to C8, plus 9 records off the active branch are absent; 10 the Claude tests still pass unchanged;
  11 `token-stats` usage.

## H14 DeepSeek (`deepseek`, size M)

- **Store:** `DEEPSEEK_ACP_SESSIONS_ROOT`, else `$DSH_HOME/sessions` or `~/.dsh/sessions`, then
  `<munged cwd>/<session id>/session[.vN].jsonl[.zstd]`; the highest generation is the session (deepseek.rs 33-186,
  423-546).
- **Format:** lines `{type, seq, time, data}`: session header, user messages (only `data.source.kind == "user"`),
  assistant messages (text, reasoning, tool calls, usage with `inputTokens`, `outputTokens`, `cacheReadTokens`,
  `cacheWriteTokens`, `reasoningTokens`), tool results, `turn/start` and `turn/end`, `request/header` (model),
  `session/title`, compaction records. `.zstd` files are concatenated zstd frames; a truncated last frame is dropped
  (559-570).
- **Port:** summary and detail 227-318, log reading 547-608, usage 783-822, events 823-1318, assistant assembly
  1319-1418. Adds `zstd = "0.13"` to the workspace (the reference implementation's choice; decoder only).
- **Fixtures:** a plain generation-2 log next to an older generation-1 log; a compressed log written by a test helper
  at test time (no binary fixture files).
- **Tests:** C1 to C8, plus 9 only the newest generation is listed; 10 a compressed log reads like the plain one;
  11 a log cut inside its last frame loads the complete frames; 12 `session/title` wins over the first prompt.
