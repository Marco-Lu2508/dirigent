# P1 conversation: tasks CV-01 to CV-11 (waves 0 to 2)

Part of [P1-conversation.md](P1-conversation.md). Every task: own worktree, branch `feat/<ID>-CVnn-<slug>` (`<ID>` is the
FEATURES.md id below, `P1` for shared tasks), source `/opt/data/projects/dirigent-env.sh` before cargo, definition of
done = `just fmt-check`, `just clippy`, `just test` (UI tasks also `just ui-build`), no `unwrap` or `expect` outside
tests, doc comments on public items, no file over 2,500 lines, no write or patch call over about 200 lines, every new
test checked against a deliberately broken version (noted as "broken:" below). Commits: Conventional Commits with the
task id, no push; the PR text lists the feature ids. `Owns` is exhaustive: a task edits nothing else. `Needs` lists
tasks that must be merged first.

Feature ids: CV-01 to CV-04, CV-06 to CV-08 `P1` (shared); CV-05, CV-17 CHAT-05; CV-09 SES-01; CV-10, CV-15, CV-23
ENG-01; CV-11, CV-13, CV-18, CV-20 CHAT-04; CV-12, CV-19 CHAT-02; CV-14, CV-22, CV-25 SES-01; CV-16 MA-01 and PLAT-06;
CV-21 CHAT-05 and MA-01; CV-24 PLAT-06; CV-26, CV-27 CHAT-03; CV-28 all.

## Wave 0

### CV-01 Types contract (M)
**Needs:** none. **Owns:** `crates/dirigent-types/`; fix sites, edit only the lines the compiler names: `crates/dirigent-acp/src/mapping.rs`, `crates/dirigent-drivers/src/acp/actor.rs`, `crates/dirigent-store/src/sessions.rs`, `crates/dirigent-store/tests/acceptance.rs`, `crates/dirigent-server/src/sessions.rs`, `crates/dirigent-server/tests/support/mock.rs`, `crates/dirigent-bench/src/transcript.rs`, `crates/dirigent-ui/src/state.rs`, `crates/dirigent-ui/src/transcript.rs`.
Implement contract section 1 exactly. `persists_in_log` is an exhaustive `match` without a wildcard arm, so a future
variant forces a decision. `Transcript::apply` gets the new arms; `lib.rs` re-exports every new public item flat. The
PR note lists the contract diff (AGENTS.md: shared contract). The fix sites were found by compiling the proposal in a
scratch copy: `resume_session: false` in the ACP capability mapping, `attachments: Vec::new()` and the new
`SessionInfo` fields (`None`) in struct literals, and one `ItemView` arm for `TranscriptItem::Compaction` in the UI
(a placeholder row; CV-21 builds the real one). No other crate matches `SessionEventKind` exhaustively.
Tests (`tests/p1_contract.rs` and unit tests):
1. Golden JSON of every new event variant, `GlobalEvent::ProjectRemoved`, `Compaction`, `AttachmentMeta`, `QueueState`, `ActivityMark`.
2. P0 JSON still decodes: `SessionInfo` without the new fields, `user_message` without `attachments`, capabilities without `resume_session`, `SessionDetail` from `{}`.
3. Reducer: `Compaction` with a known id replaces; the seven new events leave a folded transcript unchanged.
4. `persists_in_log` over every variant: exactly the seven are false. broken: return true for `UsageUpdated`.
5. Chords: 12 valid and 8 invalid strings, canonical forms, `Mod+Enter` and `Ctrl+Enter` stay distinct.
6. `ShortcutSettings::validate`: defaults pass, queue and steer swapped pass, `steer = Enter` conflicts, `send = newline` conflicts, a bad chord names its text.
7. `Settings::apply_patch`: nested merge, `null` reset, unknown key, wrong type, non-object patch, both boundaries of each range, relative project root; the receiver is unchanged after a failure.
8. `TitleSource::accepts` for all 16 pairs.
9. `compaction_command`: `compact`, `Compact`, `/compact` match; `compactor` and the empty list do not.
10. `just ci` is green with the fix sites edited.

### CV-02 Store schema (S)
**Needs:** none. **Owns:** `crates/dirigent-store/migrations/0002_conversation.sql`, `crates/dirigent-store/src/lib.rs`, `crates/dirigent-store/src/migrations.rs`, `crates/dirigent-store/src/error.rs`, `crates/dirigent-store/src/queue.rs`, `crates/dirigent-store/src/attachments.rs`, `crates/dirigent-store/src/projects.rs`, `crates/dirigent-store/src/scripts.rs`, `crates/dirigent-store/tests/p1_schema.rs`.
The SQL is contract section 4, verbatim, registered as version 2. The four new modules are declared `pub mod` in
`lib.rs` and contain only a `//!` line; later tasks fill them. `StoreError` gets `NotFound(String)` and
`Conflict(String)` (unique violation, duplicate, cap reached).
Tests (real SQLite files in a temp dir):
1. A fresh database reports version 2, has all tables and the 13 new `sessions` columns.
2. A database created by `0001` alone with one session row opens and keeps the row with `title_source = 'default'`, `queue_paused = 0`, `activity_unhandled = 0`.
3. Deleting a session removes its queue items and attachment references but not the `attachments` row; deleting a project clears `sessions.project_id` and removes its scripts. broken: drop one `ON DELETE`.
4. The `CHECK`s refuse attachment kind `video` and script kind `other`; `(project_id, name)` and `projects.path` are unique.
5. Reopening applies nothing twice; a database at version 3 still fails with `SchemaTooNew`.

### CV-03 Fake-agent steps (M)
**Needs:** none. **Owns:** `crates/dirigent-fake-agent/src/`, `crates/dirigent-fake-agent/scenarios/p1_context.json`, `crates/dirigent-fake-agent/scenarios/p1_blocks.json`, `crates/dirigent-fake-agent/scenarios/p1_resume.json`, `crates/dirigent-fake-agent/scenarios/p1_title.json`, `crates/dirigent-fake-agent/tests/p1_steps.rs`.
Everything below is optional in a scenario; without it the agent behaves exactly as in P0.
- Top-level fields: `capabilities {image, embedded_context, load_session, resume}` (all false by default), `commands [{name, description, input_hint}]` (sent after `session/new`, `session/resume`, `session/load`), `history [{role: user|agent, text}]` (replayed by `session/load`), `fail_resume`, `title` (sent as `session_info_update` after `session/new`).
- New steps: `usage {used, size, cost {amount, currency}}` (`usage_update`), `commands [...]`, `compaction {id, status: in_progress|completed|failed, summary}` (sent only if the client advertised `session.compaction` in `initialize`), `title "..."`, `user_chunk "..."`.
- New `message` placeholders: `{blocks}` (comma list: `text`, `image:<mime>:<base64 length>`, `resource:<mime>`, `link`), `{session}`, `{resumed}` (`new`, `resume:<id>`, `load:<id>`), `{cwd}`.
- Methods `session/resume` and `session/load`: accepted only if the matching capability is set, else JSON-RPC error `-32601`; both answer like `session/new`.
Tests (raw JSON-RPC, like P0's `tests/basic.rs`):
1. A scenario without new fields yields the P0 initialize response byte for byte (golden).
2. `capabilities` appear in the initialize response (`promptCapabilities.image`, `.embeddedContext`, `loadSession`, `sessionCapabilities.resume`).
3. `{blocks}` for a prompt of text, image and resource reads `text,image:image/png:<n>,resource:text/plain`.
4. `usage` emits `usage_update` with numbers; without `cost` the key is absent.
5. Top-level `commands` arrive after `session/new`; the step form arrives mid-turn.
6. `compaction` emits ordered `compaction_update` frames when advertised and nothing when not. broken: ignore the advertisement.
7. `title` emits `session_info_update`.
8. `session/resume` with the capability: `{resumed}` is `resume:<id>`; without it error `-32601`; with `fail_resume` an error.
9. `session/load` replays `history` as `user_message_chunk` and `agent_message_chunk` frames before its response; `{resumed}` is `load:<id>`.
10. A wrongly typed new field fails scenario loading with a message that names the field; no panic.
11. All P0 fake-agent tests pass unchanged.

## Wave 1

### CV-04 Protocol and driver contract (M)
**Needs:** CV-01. **Owns:** `crates/dirigent-protocol/`, `crates/dirigent-drivers/src/lib.rs`; fix sites, edit only the lines the compiler names: `crates/dirigent-drivers/src/acp.rs`, `crates/dirigent-drivers/src/acp/actor.rs`, `crates/dirigent-server/src/api.rs`, `crates/dirigent-server/src/commands.rs`, `crates/dirigent-server/src/error.rs`, `crates/dirigent-server/src/sessions.rs`, `crates/dirigent-server/tests/support/mock.rs`, `crates/dirigent-bench/src/latency_driver.rs`, `crates/dirigent-fake-agent/tests/acp_driver.rs`, `crates/dirigent-fake-agent/tests/acp_driver/lifecycle.rs`, `crates/dirigent-ui/src/actions.rs`, `crates/dirigent-ui/src/state.rs`.
Implement contract sections 2 and 3, including `routes::attachment_path` and the module docs of the driver (event
contract items 5 to 7). Fix sites take the minimal edit: `Steer` arms answer `DriverError::Unsupported("steering")`
(the compiler reports the missing arm only after the `Prompt` pattern is fixed), `resume: None`,
`agent_session_id: None`, `attachments: vec![]`, `project_id: None`, `detail: Default::default()`, empty `projects`,
`settings` and `runs`, `ErrorCode::Unsupported` maps to 422 in the server, the UI ignores `ServerMessage::Global` for
now (CV-08 handles it). The PR note lists the contract diff.
Tests:
1. Every route constant starts with `/api/v1/` (except `HEALTH`), none repeats, all 26 new ones exist.
2. Golden JSON of each new body: snake_case, absent options omitted, `ForkAnchor` tagged by `kind`, `SteerResponse`, `QueueResponse`, `ScriptOutputResponse`.
3. Old bodies decode: `PromptRequest` without `attachments`, `CreateSessionRequest` without `project_id`, `BootstrapResponse` without the new fields, `TranscriptResponse` without `detail`, `{}` as `ListSessionsRequest`.
4. `ServerMessage::Global` golden JSON; `ErrorCode::Unsupported` serialises as `"unsupported"`; `attachment_path` result.
5. `DriverError::Unsupported` message text; `StartSession`, `ResumeSpec`, `SessionCommand::Steer` can be built and debug-printed.
6. `just ci` is green with the fix sites edited. broken: rename a route constant, test 1 fails.

### CV-05 ACP mapping of usage, commands, title and compaction (M)
**Needs:** CV-01, CV-03. **Owns:** `crates/dirigent-acp/Cargo.toml`, `crates/dirigent-acp/src/mapping.rs`, `crates/dirigent-acp/src/connection.rs`, `crates/dirigent-fake-agent/tests/p1_acp_context.rs`, `Cargo.lock`.
- `mapping.rs`: `UsageUpdate` becomes `UsageUpdated` (dropped when `used == 0` or `size == 0`; cost `amount * 1e6` rounded to `amount_micros`); `AvailableCommandsUpdate` becomes `CommandsChanged`; `SessionInfoUpdate` with a non-blank title becomes `TitleChanged`, `null` or blank is ignored; `CompactionUpdate` and `CompactionSummaryChunk` become `ItemAdded(Compaction)`: summary text chunks accumulate per id, one item is emitted per `CompactionUpdate`, chunk-only compactions flush when the turn ends, unknown statuses map to `InProgress`; `capabilities()` sets `resume_session` from `session_capabilities.resume`.
- `connection.rs`: `initialize` also advertises `ClientCapabilities::session(ClientSessionCapabilities::new().compaction(CompactionCapabilities::new()))`.
- `Cargo.toml`: `base64.workspace = true` (used by CV-11); the PR states why.
Tests (`p1_acp_context.rs`, fake agent `p1_context`):
1. `usage` step gives the exact numbers; `used: 0` gives no event; cost 0.42 USD gives 420000 micros.
2. `commands` gives `CommandsChanged`; `compaction_command` finds `compact` in it.
3. `title` gives `TitleChanged`; a blank title gives nothing.
4. The `/compact` scenario gives `ItemAdded(Compaction InProgress)` then `Completed` with the summary; folded with `Transcript::apply` it is one item. broken: do not advertise `session.compaction`, test fails.
5. A scenario with chunk-only compaction flushes one item at turn end.
6. `capabilities().resume_session` is true for a scenario with `capabilities.resume`.
7. P0 `acp_client` tests pass unchanged.

## Wave 2

### CV-06 Server transport and test harness (M)
**Needs:** CV-04. **Owns:** `crates/dirigent-server/src/hub.rs`, `crates/dirigent-server/src/ws.rs`, `crates/dirigent-server/tests/support/`, `crates/dirigent-server/tests/p1_transport.rs`.
- `hub.rs`: an `Envelope { Session(SessionEvent), Global(GlobalEvent) }` is what the ring stores and subscribers receive; `publish` (session) keeps its signature, `publish_global(GlobalEvent)` is new; both take the next number from one counter. `ws.rs` sends `ServerMessage::Event` or `::Global`; resume and `Resync` work for both.
- `tests/support`: (a) `TestServer::start_with(TestOptions { agents, settings: Option<serde_json::Value>, data_dir })` next to the existing starters, and the existing restart helper keeps working; (b) `Client::get_bytes`, `Client::post_bytes(path, headers, body)`, `Client::post_status(path, body) -> (StatusCode, Option<ApiError>)`; (c) `support/ws.rs`: `Events::open(&server, since)`, `next()`, `wait_for(pred, timeout)` with a readable timeout message; (d) `MockDriver::builder(id)` with `.capabilities(..)`, `.restores(bool)`, `.agent_session_ids(bool)`, `starts()` and `prompts()` recorders; the existing `MockDriver::new` stays.
- Mock behaviour by prompt keyword (all additive; text is matched as a substring): `long` waits 300 ms before it answers; `usage` emits `UsageUpdated{used: 4200, size: 10000}`; `usage0` emits `UsageUpdated{used: 0, size: 10000}`; `commands` emits `CommandsChanged([compact, review])`; `/compact` emits `Compaction InProgress`, `UsageUpdated{800/10000}`, `Compaction Completed` with summary `mock summary`; `title:<text>` emits `TitleChanged`; `error` emits `ItemAdded(Notice Error)` then `StateChanged(Idle)` without `TurnEnded` (the real driver's path when a prompt fails, `acp/actor.rs` `finish_turn`); `echo` answers `text=<..>;attachments=<name:mime:len,..>;context=<len|none>`; `Steer` while a turn runs emits `ItemAdded(UserMessage)` and the chunk `steered: <text>`, with no turn `NoActiveTurn`, with `steer` false `Unsupported`; a start with `resume` emits a notice (`Info` if `restores`, else `Warning`).
Tests (`p1_transport.rs`):
1. A global event reaches a WebSocket client with the next number after a session event; numbers have no gap.
2. Resume from a number returns both kinds in order; a ring overflow still ends in `Resync`.
3. Mock keyword table: each trigger gives exactly the listed events; steer in the three situations; recorders show the `StartSession` and `PromptInput` seen.
4. `Events::wait_for` fails with a message that names the predicate after the timeout.
5. All P0 server tests pass unchanged. broken: publish global events with their own counter, test 1 fails.

### CV-07 Server core skeleton (M)
**Needs:** CV-04. **Owns:** `Cargo.toml`, `Cargo.lock`, `crates/dirigent-server/Cargo.toml`, `crates/dirigent-server/src/lib.rs`, `crates/dirigent-server/src/app.rs`, `crates/dirigent-server/src/api.rs`, `crates/dirigent-server/src/sessions.rs`, `crates/dirigent-server/src/commands.rs`, `crates/dirigent-server/src/hooks.rs`, `crates/dirigent-server/src/prompt.rs`, `crates/dirigent-server/src/queue.rs`, `crates/dirigent-server/src/attachments.rs`, `crates/dirigent-server/src/lifecycle.rs`, `crates/dirigent-server/src/titles.rs`, `crates/dirigent-server/src/resume.rs`, `crates/dirigent-server/src/fork.rs`, `crates/dirigent-server/src/activity.rs`, `crates/dirigent-server/src/usage.rs`, `crates/dirigent-server/src/projects.rs`, `crates/dirigent-server/src/scripts.rs`, `crates/dirigent-server/src/settings.rs`, `crates/dirigent-server/tests/p1_skeleton.rs`.
Adds the workspace dependency `rustix` (feature `process`; already in `Cargo.lock` through other crates; used by CV-15 to
signal a process group without `unsafe`) and nothing else. No store function created in wave 2 is called here; the
settings service uses the P0 key/value functions `get_setting` and `set_setting`.
1. `hooks.rs`: `trait SessionHook { fn filter(&self, id, batch: &mut Vec<SessionEventKind>) -> BoxFuture<()>; fn after(&self, ctx: &HookCtx, id, batch: &[SessionEventKind]) -> BoxFuture<()> }` (both default to no-ops); `HookCtx { state: &AppState, turn_end: Option<TurnEnd> }` with `TurnEnd { stop_reason: Option<StopReason> }` (`None` = the turn ended in an error). `forward` keeps a `TurnTracker` per session in `Live` (pure type in `hooks.rs`, `observe(&mut self, &[SessionEventKind]) -> Option<TurnEnd>`: a turn starts at `StateChanged(Running)` or `ItemAdded(UserMessage)`, the last `TurnEnded` is remembered) and sets `turn_end` on the batch that holds the `StateChanged(Idle)` closing a turn, even if `TurnEnded` came in an earlier batch; an `Idle` without a running turn (start, resume) gives `None`. `all_hooks()` lists `titles::hook()`, `usage::hook()`, `activity::hook()`, `queue::hook()` in that order, each a no-op now. `AppState::new_with_hooks(config, store, agents, extra_hooks)` is a public test seam; `new` keeps its signature.
2. `sessions.rs`: `forward` runs the hooks per driver batch (`filter`, then `persist_and_publish`, then `after`); `persist_and_publish` appends only events with `persists_in_log` and publishes all. The existing private `start_driver` gains a `resume: Option<ResumeSpec>` parameter (`create` passes `None`) and calls `lifecycle::on_driver_started` once the handle exists. `Live` stores `caps` and `agent_session_id`. Feature modules reach a live session only through `SessionManager::live_commands(&id) -> Option<(mpsc::Sender<SessionCommand>, AgentCapabilities)>`, emit server-originated events through `SessionManager::emit(&id, Vec<SessionEventKind>)` (a `pub(crate)` wrapper of `persist_and_publish`), and call the store through the existing `sessions::blocking` helper.
3. `prompt.rs`: `send_prompt(state, id, PromptCall { text, attachments, origin: User | Queue | Compact })`: `resume::ensure_live`, then (for `User`) `queue::gate_direct_prompt`, capabilities from `Live`, `attachments::resolve`, `fork::take_pending_context`, send `SessionCommand::Prompt` and wait for acceptance, then `attachments::link_to_session` and `fork::context_delivered`. `commands::prompt` becomes a thin caller.
4. `settings.rs`: `SettingsService::new(store, hub)` loads key `app` (defaults when absent or invalid), `get() -> Arc<Settings>`, `update(&Value) -> Result<Arc<Settings>, SettingsError>` (`Settings::apply_patch`, persisted with `set_setting`, serialised by a mutex; no broadcast yet, CV-16 adds it in the route).
5. Shell signatures that wave 3 and 4 tasks fill (bodies now: no-op, `Ok(())`, empty, or the P0 behaviour):
`attachments::resolve(&AppState, &[AttachmentId], &AgentCapabilities) -> Result<Vec<PromptAttachment>, HttpError>` (non-empty input answers `Unsupported` for now), `attachments::link_to_session`, `attachments::remove_files(&AppState, Vec<String>)`, `attachments::spawn_background(&AppState)` (called from `app::router`), `fork::take_pending_context(&AppState, &SessionId) -> Option<String>`, `fork::context_delivered`, `resume::ensure_live(&AppState, &SessionId) -> Result<(), HttpError>` (P0: not found if not live), `queue::gate_direct_prompt`, `lifecycle::on_driver_started(&AppState, &SessionId, AgentCapabilities, Option<String>)`, `projects::snapshot(&AppState) -> Vec<ProjectInfo>` (empty), `scripts::snapshot(&AppState) -> Vec<ScriptRun>` (empty), and per module `pub(crate) fn router() -> Router<AppState>` (empty) merged into the guarded router in `app.rs`. `AppState` gains `settings: Arc<SettingsService>` and `scripts: Arc<ScriptRunner>` (the latter an empty struct with `new(store, hub)`).
6. `api.rs`: bootstrap fills `projects`, `settings`, `runs` from `projects::snapshot`, `settings.get()`, `scripts::snapshot`.
Tests (`p1_skeleton.rs`, P0 `MockDriver::new`):
1. A test hook's `filter` removes an event: it is neither stored nor published.
2. An ephemeral event from the mock is published and absent from `store.load_events`. broken: append it, test fails.
3. `after` hooks run after the publish, once per batch, in registration order.
4. `send_prompt` with `User` origin on an idle session works; unknown attachment ids answer 422.
5. Bootstrap JSON has `projects: []`, default `settings`, `runs: []`.
6. Settings service: defaults; `update` persists under key `app` and survives a restart; an invalid patch leaves value and store unchanged; two concurrent updates both land.
7. `emit` appends persisted kinds, only publishes ephemeral ones.
8. All P0 server tests pass unchanged (auth, flow, resume, session).
9. `TurnTracker` unit tests on synthetic batches: a normal turn gives `Some(EndTurn)`, a cancelled one `Some(Cancelled)`, a turn without `TurnEnded` (error path) `Some(None)`, the start `Idle` none, and with `TurnEnded` and `Idle` in separate batches the `Idle` batch still carries the reason. Through the server, a test hook sees `Some(None)` for the `error` keyword. broken: reset the tracker per batch, the separate-batch case fails.

### CV-08 UI skeleton (M)
**Needs:** CV-04. **Owns:** `crates/dirigent-ui/`.
New files, each declared in `main.rs`, each exporting the named component with an empty placeholder view: `composer_input.rs` (`ComposerInput`), `queue_view.rs` (`QueueView`), `act_queue.rs`, `attach.rs` (`AttachButton`, `AttachmentTray`), `user_message.rs` (`UserMessageView`, moved out of `items.rs`), `act_attach.rs`, `context.rs` (`ContextMeter`, `CompactButton`), `compaction.rs` (`CompactionItem`), `panel_activity.rs` (`ActivityPanel`), `sidebar_sessions.rs` (`SessionList`), `act_sessions.rs`, `panel_projects.rs` (`ProjectsPanel`), `run_view.rs` (`RunView`), `act_projects.rs`, `panel_settings.rs` (`SettingsPanel`), `shortcut_recorder.rs`, `theme.rs`, `act_settings.rs`, `message_actions.rs` (`MessageActions`), `fork_banner.rs`, `act_fork.rs`, and empty `style/{composer,queue,attachments,context,activity,sidebar,projects,settings,theme,fork}.css` linked from `index.html`. `composer.rs` composes the slots (queue view, tray, input, footer with meter and actions); `items.rs` and `transcript.rs` call `UserMessageView`, `CompactionItem` and, inside each message, `MessageActions`; `app.rs` shows a nav (Sessions, Activity, Projects, Settings) that switches `state.panel`. `Cargo.toml` gets every `web-sys` feature the wave 3 UI tasks need (`File`, `FileList`, `FileReader`, `Blob`, `DataTransfer`, `ClipboardEvent`, `DragEvent`, `HtmlInputElement`, `KeyboardEvent`, `Navigator`, `Selection`, `MediaQueryList`) and `api.rs` gets `post_bytes` for uploads.
`state.rs`: `details: HashMap<SessionId, SessionDetail>` (filled by the transcript load, kept current by events), `archived: Vec<SessionInfo>`, `projects`, `settings`, `runs`, `panel`, `show_archived`, `prefill: Option<String>`, `composer: ComposerState { text, attachments: Vec<AttachmentMeta>, uploads_running }` (signals shared by the composer tasks), the pure `activity_status(&SessionInfo) -> Option<ActivityStatus>` and `AppState::attention_count()` (waiting plus unhandled finished, failed, cancelled; the nav badge uses it); the reducer applies every new session event and every `GlobalEvent`; sequence continuity covers both message kinds. `act_attach.rs` also gets the stub `upload_text(name, text, kind) -> Result<AttachmentMeta, String>` (answers `Err` until CV-20), so CV-23 can call it. `Cargo.toml` changes feature lists only; `Cargo.lock` must stay unchanged (`git diff --stat Cargo.lock` in the PR).
Tests (native, in `state.rs` unit tests):
1. Queue, usage, capabilities and commands events update `details`; `ArchivedChanged(Some)` moves a loaded session from the active list to `archived`; `ActivityChanged` sets `activity`; `Deleted` removes session and detail and closes the open transcript.
2. `ProjectUpserted` and `ProjectRemoved` (removal clears `project_id` on sessions); `SettingsChanged` replaces settings.
3. Script run events: output chunks with the expected offset append; a chunk with a larger offset marks the run `needs_refetch`; a repeated chunk is ignored.
4. A sequence jump over a `Global` message triggers the same resync path as for `Event`.
5. Bootstrap fills projects, settings, runs.
6. `just ui-build` passes and the wasm size is recorded in the PR; P0 UI tests pass unchanged. broken: skip the offset check for output chunks, test 3 fails.

### CV-09 Store: sessions, queue, attachments (M)
**Needs:** CV-01, CV-02. **Owns:** `crates/dirigent-store/src/sessions.rs`, `crates/dirigent-store/src/queue.rs`, `crates/dirigent-store/src/attachments.rs`, `crates/dirigent-store/tests/p1_sessions.rs`.
`SessionInfo` rows decode the new columns; `insert_session` writes `project_id` and `forked_from`; `rename_session` sets title source `user`; `recover_after_restart` also pauses queues and marks recovered sessions with an unhandled `Failed` activity. New `Store` methods (all blocking like P0):
`list_sessions_by(archived: bool)` (`list_sessions` keeps meaning active), `set_agent_session_id`/`get_agent_session_id`, `set_archived(id, Option<i64>)` (leaves `updated_at_ms` alone), `set_project`, `set_title(id, title, TitleSource, now) -> bool` (false if the ranking refuses) and `get_title_source`, `put_detail(id, DetailPatch)` and `get_detail(id) -> SessionDetail` (patch fields are optional; the queue comes from `queue_items`), `mark_activity(id, outcome, at_ms)`, `clear_activity(&[SessionId]) -> Vec<SessionId>` (empty slice means all handled; busy sessions are skipped), `detach_idle_sessions(now) -> usize` (Idle becomes Closed), `create_fork(info, events, context, attachment_ids)` in one transaction, `pending_context`/`clear_pending_context`, `delete_session_full(id) -> Vec<String>` (hashes whose file no row references any more). `queue.rs`: `queue_load`, `queue_push` (cap 50, else `Conflict`), `queue_update`, `queue_remove`, `queue_reorder` (must be a permutation), `queue_clear`, `queue_set_paused`. `attachments.rs`: `AttachmentRecord { meta, sha256, created_at_ms }`, `attachment_insert`, `attachment_get`, `attachment_link(ids, session)` (idempotent), `attachment_gc(cutoff_ms) -> Vec<String>` (removes unreferenced rows older than the cutoff and returns hashes now unused), `attachment_sha_in_use`.
Tests (`p1_sessions.rs`, temp-dir databases):
1. New columns round-trip through insert, get and list.
2. `list_sessions` excludes archived sessions, `list_sessions_by(true)` returns only them, `set_archived` keeps `updated_at_ms`.
3. `set_title` for all 16 source pairs and `get_title_source`; `rename_session` yields `user`.
4. `put_detail` patches one field and keeps the others; a corrupt JSON column gives a `Json` error, not a panic.
5. Activity: mark sets unhandled; clear one; clear all skips busy sessions; clearing twice changes nothing.
6. `recover_after_restart`: busy sessions fail as in P0, queues pause, marks appear, idle sessions are untouched; `detach_idle_sessions` changes only idle ones.
7. `create_fork` is atomic: a duplicate id leaves no rows or events; success keeps event order, context and links.
8. `delete_session_full` removes queue and links, returns a hash only when no other row has it, unknown id is `SessionNotFound`.
9. Queue: positions, 50-item cap, update, remove, reorder permutation check, paused flag, cascade. broken: remove `ORDER BY position`.
10. Attachments: insert, get, idempotent link, gc removes only old unreferenced rows and reports orphan hashes once.
11. `list_sessions_by` with 10,000 rows takes under 100 ms (release only, `#[ignore]` in debug).

### CV-10 Store: projects and scripts (M)
**Needs:** CV-01, CV-02. **Owns:** `crates/dirigent-store/src/projects.rs`, `crates/dirigent-store/src/scripts.rs`, `crates/dirigent-store/tests/p1_projects.rs`.
`add_project(NewProject, now) -> ProjectInfo` (`Conflict` on a known path), `get_project`, `list_projects` (by `sort_order`, then creation; scripts embedded, setup first), `update_project(id, ProjectPatch, now)` (patch fields are `Option`, colour and default agent are `Option<Option<..>>` to allow clearing), `remove_project`; `save_script(project, ScriptDraft) -> ProjectInfo` (one setup script per project and unique names, else `Conflict`), `delete_script`, `get_script(id) -> Option<(ProjectId, ProjectScript)>`, `record_script_run(script, exit_code, at_ms)`. Settings need no store work: CV-07 uses the P0 key/value functions, so `settings.rs` is not touched.
Tests (`p1_projects.rs`):
1. Add, get, list ordering, duplicate path gives `Conflict`.
2. Update semantics: absent keeps, `Some(None)` clears the colour, sort order moves the project.
3. Remove cascades to scripts and clears `sessions.project_id` of an existing session row.
4. Scripts: second setup script refused, duplicate name refused, ordering setup first then `sort_order` then name, `record_script_run` shows in `ProjectScript.last_exit_code`, deleting a script keeps the others.
5. An unknown stored script kind gives an error, not a panic.
6. broken: drop the setup-uniqueness check, test 4 fails.

### CV-11 ACP prompt blocks and resume (M)
**Needs:** CV-05, CV-03. **Owns:** `crates/dirigent-acp/src/actor.rs`, `crates/dirigent-acp/src/session.rs`, `crates/dirigent-acp/src/connection.rs`, `crates/dirigent-acp/src/config.rs`, `crates/dirigent-acp/src/error.rs`, `crates/dirigent-acp/src/lib.rs`, `crates/dirigent-fake-agent/tests/p1_acp_prompt.rs`, `crates/dirigent-fake-agent/tests/p1_acp_resume.rs`.
Additive API so `dirigent-drivers` keeps compiling until CV-18 switches over: `AcpSession::prompt_input(&self, PromptInput) -> Result<StopReason, AcpError>` next to `prompt(text)`; `AcpSession::start_resuming(config, agent_session_id)` next to `start`; `agent_session_id() -> &str`; `resume_outcome() -> Option<ResumeOutcome>` with `ResumeOutcome::{Restored { via: Resume | Load }, Fresh { reason }}`; `AcpError::Unsupported(String)`.
- Blocks, in order: the hidden context as a text block if present, the text block, then each attachment. Image: `ImageContent` with base64 data if `image_prompts`, else `Unsupported("images")`. Text or terminal output: an embedded `Resource` (uri `dirigent://attachment/<id>/<name>`) if `embedded_context`, else appended to the text block between `--- attached file: <name> ---` and `--- end of <name> ---`; invalid UTF-8 gives `Unsupported("binary file")`.
- Start: with a resume id, `session/resume` if the agent announces it, else `session/load` with a mute flag on in `Shared` until the response (replayed history never reaches the event channel), else `session/new`. An error from resume or load falls back to `session/new` and `Fresh { reason }`.
Tests (fake agent `p1_blocks`, `p1_resume`):
1. P0 prompt and handshake tests pass unchanged.
2. Image block: `{blocks}` shows `text,image:image/png:<n>` with `n` the base64 length of a known PNG.
3. Text file with `embedded_context` becomes `resource:text/plain`; without it there is no resource and the delivered text holds the fenced file.
4. Context plus text arrive as `text,text`, context first.
5. Image for an agent without the capability and a non-UTF-8 text file give `Unsupported`; nothing reaches the agent.
6. `session/resume`: `{resumed}` is `resume:<id>`, `Restored { Resume }`, `agent_session_id()` is the requested id.
7. Load only: `{resumed}` is `load:<id>`, the `history` replay yields no events, `Restored { Load }`.
8. Neither capability: `session/new`, `Fresh`, `agent_session_id()` is the new id.
9. `fail_resume`: falls back to `session/new`, `Fresh` with the agent's message in `reason`. broken: skip the mute, test 7 fails.
