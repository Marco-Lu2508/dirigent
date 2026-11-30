# P1 conversation and session features (design P1-A5)

Status: design only. Nothing in `crates/` changes until the tasks below run. Scope: CHAT-02, CHAT-03, CHAT-04,
CHAT-05, SES-01, MA-01, ENG-01, PLAT-06 (core) from `docs/FEATURES.md`, written against `main` at `47fb2c9`.

| File | Content |
|---|---|
| this file | verified facts, decisions, per feature behaviour and fallback, contract summary (g), task graph (h) |
| [P1-conversation-contract.md](P1-conversation-contract.md) | every proposed type, event, route, driver change and SQL statement, as code |
| [P1-conversation-tasks-1.md](P1-conversation-tasks-1.md) | tasks CV-01 to CV-11: contracts, skeletons, store, ACP client (waves 0 to 2) |
| [P1-conversation-tasks-2.md](P1-conversation-tasks-2.md) | tasks CV-12 to CV-28: features, UI, resume, fork, end to end (waves 3 to 5) |

## 0. Verified facts

Checked in this worktree and in the ACP crates pinned by `Cargo.lock` (`agent-client-protocol` 5.6.1, schema 1.22.0,
paths below are relative to the schema crate's `src/v1/`).

| # | Fact | Source |
|---|---|---|
| F1 | ACP v1 has no request to queue, steer, rewind or interrupt-and-replace. `session/fork`, `session/archive`, `session/set_title` exist only behind `unstable_*` features that the workspace does not enable. | grep of the schema sources; `agent.rs:6927-6942` |
| F2 | Context usage is stable: `SessionUpdate::UsageUpdate { used, size, cost }`. Compaction is agent-initiated: `CompactionUpdate` is sent only if the client advertises `session.compaction`. No request makes an agent compact. | `client.rs:131,141,2360,4141` |
| F3 | Prompts may carry `Text`, `Image` (base64 data and MIME type), `Audio`, `ResourceLink` and embedded `Resource` blocks; `PromptCapabilities { image, audio, embedded_context }` says which the agent accepts. | `content.rs:32,127`; `agent.rs:6629` |
| F4 | `session/resume` (no replay) and `session/load` (agent replays the history as `session/update`) are stable, announced by `sessionCapabilities.resume` and `loadSession`. | `agent.rs:1967,6912,6944` |
| F5 | `available_commands_update` and `session_info_update { title }` are stable. Slash commands are ordinary prompt text. | `client.rs:121,129` |
| F6 | Our ACP client sends one text block, never calls resume or load, hides the agent's session id, drops usage, commands, title and compaction updates, and advertises no `session` capability. | `dirigent-acp/src/actor.rs` (`start_prompt`), `connection.rs`, `mapping.rs` fallback arm |
| F7 | The server throws away `SessionHandle.capabilities`, keeps no live handle after a restart (a prompt to a stored session answers 404), and `recover_after_restart` only touches busy sessions. | `dirigent-server/src/sessions.rs`, `dirigent-store/src/sessions.rs` |
| F8 | The hub numbers session events only, JSON bodies stop at axum's 2 MiB default (no custom limit in the server), and `0001_initial.sql` is the only migration. | `hub.rs`, `docs/plans/P0.md:458`, `migrations.rs` |
| F9 | Codeg (Apache-2.0) queues client-side (`src/lib/queue-flush.ts`), steers with the vendor request `_session/steering` plus a pull tool (`src-tauri/src/acp/feedback.rs`, `manager.rs:4369-4433`), rewinds with the vendor request `_session/rewind` (`acp/rewind.rs`), forks with `session/fork` plus a vendor anchor (`acp/fork.rs`), types `/compact` as a slash command, ignores `used = 0` in its meter (`components/chat/composer-context-usage.tsx`), and stores folder scripts (`db/entities/folder_command.rs`). | files named |
| F10 | The library calls the tasks rely on exist in the pinned versions: `ClientCapabilities::session`, `ClientSessionCapabilities::compaction`, `LoadSessionRequest::new`, `ResumeSessionRequest::new`; `tokio::process::Command::process_group` (tokio 1.54.1); `rustix::process::kill_process_group` (rustix 1.1.6, already in `Cargo.lock`). | `client.rs:4038,4206`, `agent.rs:1537,1780`, `tokio-1.54.1/src/process/mod.rs:790`, `rustix-1.1.6/src/process/kill.rs:35` |

Not verified: which real agents send `usage_update` (Codeg handles Claude and Codex adapters) and which name their
compaction command (`/compact` is in Codeg; Gemini's `compress` is from memory and left out of the default list).

## 1. Decisions that apply to every feature

- **D1 Honest gating.** A control is enabled by a capability or by an observed event. The server enforces it and
  answers `422 unsupported` with a human sentence. Nothing is simulated: no estimated token counts, no steering that
  is really a cancel.
- **D2 Server state.** Queue, archive, project, activity, settings and scripts are server state. The browser keeps
  none (no `localStorage`). All of it is back after a server restart.
- **D3 One writer.** Session metadata (title, capabilities, usage, commands, activity, archive, queue) is written by
  the server in one hook point after each driver event batch. These events are broadcast but not stored in the event
  log (`SessionEventKind::persists_in_log`); their state lives in session columns.
- **D4 Small lists.** `SessionInfo` only grows by four small fields. Anything heavy goes into `SessionDetail`, which
  the transcript request returns for the one open session.
- **D5 Dumb drivers.** A driver receives `PromptInput` (text, resolved attachments, hidden context) and reports
  events. Queueing, attachment storage, forking and settings never enter a driver.
- **D6 Layered tasks.** P0 cut tasks by crate; so does P1. Two tasks of one wave never edit the same file. Shared
  files (router, session manager, UI state, CSS, test support) are wired once in skeleton tasks that add empty,
  named slots; feature tasks fill their own files.
- **D7 Limits are settings.** Upload limits, replay size and similar numbers are `Settings` fields with defaults.

## 2. CHAT-02 Queue and steer

**Behaviour.** While a turn runs, Enter queues the message. The queue is shown above the composer; items can be
edited, reordered and removed. When the turn ends normally the server sends the next item by itself. A cancelled
turn pauses the queue (setting `conversation.queue_pause_after_cancel`, default on) and the user resumes it; so does a
turn that ends in an error. Steer
puts a message into the running turn.

**Supported.** Queue works for every agent: it lives in the server (`queue_items` table), survives reload and
restart, and is flushed by a hook on `StateChanged(Idle)` after `TurnEnded`. Steer works where the driver sets
`capabilities.steer` and implements `SessionCommand::Steer`; the transcript shows the message at the point it
arrived. If the turn ended before delivery, the server sends it as an ordinary prompt and says so
(`mode: sent_as_prompt`).

**Fallback.** The generic ACP driver cannot steer (F1), so `steer` is false there: the steer control is disabled
with the reason "This agent cannot take messages while it works. Your message is queued instead.", and the route
answers `422`. There is no "stop and send" shortcut: Stop followed by a new message is the honest equivalent.

**Server and store.** `queue_items`, `sessions.queue_paused` (migration `0002`). New: `queue.rs` (routes, flush
hook), steer route, `prompt.rs` gate: a direct prompt while the queue is not empty and not paused is refused with
`409`. After a restart every non-empty queue is paused.

**UI.** Composer actions by situation (`decide_action`, pure and tested): idle Enter sends; busy Enter queues; busy
Mod+Enter steers if supported. Chords come from settings (swappable). Queue list with edit, up, down, remove,
"Resume queue" banner.

## 3. CHAT-03 Fork and rewind

**Behaviour.** "Fork from here" on any finished agent reply opens a new session whose transcript is the source up to
and including that turn. "Edit from here" on a user message opens a new session with the history before it and puts
its text into the composer. The source is never changed. FEATURES.md calls the pair "fork and rewind": rewind is "Edit
from here". The source is not truncated in place, because the agent still remembers the later turns and a shortened
transcript would misdescribe its state (ACP has no rewind, F1).

**Supported.** For every agent, in the same way: the server copies the cut part of the event log into a new session
(atomic transaction) and stores a replay of the visible conversation as hidden context. The first prompt of the fork
carries it (`PromptInput.context`); the transcript never shows it. The first item of the fork is a notice that says
so. Replay is capped by `conversation.fork_replay_max_chars` (default 60,000); the oldest turns are dropped with a
marker. Attachments become placeholders. Compaction summaries are kept.

**Fallback.** There is no native fork in P1: `session/fork` is unstable (F1) and Dirigent runs one process per
session, so a native fork would need a second session inside the source's process. The user is told that the agent
sees the conversation as text, not its original internal state, and that file changes are not reverted.

**Server and store.** `sessions.forked_from`, `sessions.pending_context` (kept until the first prompt is accepted),
`attachment_refs` rows copied so images survive deletion of the source. New: `fork.rs`, store `create_fork`.

**UI.** Hover actions on messages (`message_actions.rs`); fork banner "Forked from X at <reply>" with the replay size.
Fork points are computed locally: an agent message that is followed by `TurnEnded`.

## 4. CHAT-04 Attachments

**Behaviour.** Paste or drop PNG, JPEG, GIF or WebP images, pick text files, or attach selected script output. A
tray under the composer shows thumbnails and names with a remove button; sent messages show them in the transcript.
Defaults: image up to 10 MiB, text file up to 256 KiB, 8 per message, 25 MiB per message (settings).

**Supported.** Upload first (`POST /api/v1/attachments/upload`, raw body, own size limit), then reference the ids in
`prompt`, `queue/add` or `steer`. The server decides the kind from the content (magic bytes, UTF-8 check), never from
the declared type, and stores the bytes under `attachments/<sha256>` in the data directory. The ACP driver maps an
image to an `Image` block if `promptCapabilities.image`; a text file to an embedded `Resource` block if
`embedded_context`. Served back by `GET /api/v1/attachments/{id}` with the sniffed type and `nosniff`; images inline,
text as `attachment`. Unreferenced uploads older than 24 hours are removed at startup and hourly.

**Fallback.** An image for an agent without image support is refused before anything is sent: `422 unsupported`,
"This agent does not accept images." and the UI disables the attach button for images with the same sentence. A text
file for an agent without `embedded_context` is inlined into the prompt as a fenced block with its name, and the
message says "inlined as text". Other binary files are refused (`400`). No silent drop in any case.

**Server and store.** `attachments`, `attachment_refs` (migration `0002`); new `attachments.rs`; `prompt.rs` resolves
ids to `PromptAttachment` and enforces the capability check.

**UI.** `attach.rs` (file input, paste, drop, tray, upload progress), thumbnails in `user_message.rs`; "attach
selection" in the script output view makes a `terminal_output` attachment (the terminal tab of ENG-06 reuses it).

## 5. CHAT-05 Context meter and compaction

**Behaviour.** A ring in the composer footer shows tokens used of the window, with percent and, if reported, cost;
amber from 70 %, red from 90 %. A "Compact" button sends the agent's own compaction command. Compactions the agent
performs appear in the transcript as a divider with the summary.

**Supported.** Usage comes only from the agent's `usage_update` (F2); updates with `used = 0` or `size = 0` are
dropped (agents send them for local commands). Compaction requires an advertised command named `compact`
(`available_commands_update`): `POST /sessions/compact` sends `/compact` as a normal prompt, which therefore shows
in the transcript. The client advertises `session.compaction`, so agents that report compaction send
`CompactionUpdate` and the mapper emits `ItemAdded(Compaction)`.

**Fallback.** An agent that never reports usage shows "Context usage: not reported by this agent". We never estimate.
An agent without a compaction command gets a disabled button with "This agent has no compaction command", and the
route answers `422`.

**Server and store.** `sessions.usage`, `sessions.commands`, `sessions.capabilities` (JSON, migration `0002`), a hook
that writes them from the ephemeral events, new `usage.rs`, `SessionDetail` in the transcript response.

**UI.** `context.rs` (meter, compact button), `compaction.rs` (divider), pure `meter_view` with tests.

## 6. SES-01 Session operations

**Behaviour.** Sessions can be resumed, renamed, archived, restored and deleted, and are grouped by project. Everything
survives a server restart.

**Supported.**
- *Resume.* Sending a message to a session without a live agent resumes it first (lazy resume); a "Resume" button does
  the same without a message. Order tried: `session/resume` if `capabilities.resume_session`, else `session/load`
  with the replayed history muted (the transcript is already ours), else `session/new`. The first two need the
  agent's session id, which the server now stores (`sessions.agent_session_id`). The transcript gets a notice either
  way.
- *Rename.* Title sources rank default < auto < agent < user. The first prompt names the session (first line, 60
  characters); an agent title (`session_info_update`) replaces auto and default titles; a user rename is final.
- *Archive and restore.* Archive stops the agent, sets `archived_at_ms` and removes the session from the active
  list; busy sessions answer `409`. Restore clears it. `sessions/list` takes `{ "archived": true }`.
- *Delete.* Stops the agent, removes events, queue and attachment references, then the files nobody references.
  Permanent; the UI asks first. The deletion is logged at `info` (target `audit`), which the log viewer of PLAT-09 will show.
- *Restart.* Busy sessions become `Failed("server restarted")` (as in P0); idle ones become `Closed`, because their
  agent is gone. Both can be resumed.

**Fallback.** An agent that cannot restore its context starts fresh with a warning notice "This agent could not
restore its earlier context; the conversation continues with a fresh context." The transcript stays complete. If
the stored `cwd` no longer exists the resume fails with the driver's message and the session stays `Failed`.

**Server and store.** Columns `agent_session_id`, `project_id`, `archived_at_ms`, `title_source` (`0002`); store
functions for each; `lifecycle.rs`, `resume.rs`; `startup.rs` detaches idle sessions.

**UI.** Sidebar groups by project with an "Archived" section; per-session menu (rename inline, archive, restore,
delete with confirmation, resume); composer enabled on closed sessions with the hint "Sending resumes this session".

## 7. MA-01 Activity view

**Behaviour.** One list of work across all agents: running, waiting for input (a permission request), finished, failed
and cancelled. Handled entries (finished, failed, cancelled) can be cleared one by one or all at once; running and
waiting entries cannot. Cleared entries stay cleared after a reload or a restart. The sidebar shows the count of
entries that need attention (waiting, failed, uncleared finished).

**Supported.** Nothing agent-specific: the status of a session is derived from its state (`Running`,
`AwaitingPermission`) and its `ActivityMark { at_ms, outcome, unhandled }`, which the server sets when a turn ends (also
when it ends in an error) and on `Failed`, and persists in three session columns. State changes already stream within
one frame; the mark is broadcast
right after the batch that caused it (`ActivityChanged`). After a restart, sessions that were busy get a `Failed`
mark. `POST /activity/clear` with a list of sessions, or an empty list for all handled entries.

**Fallback.** None needed. Agents that never ask for input never show "waiting"; there is no guessing from output.

**Server and store.** `sessions.activity_at_ms`, `activity_outcome`, `activity_unhandled` (`0002`); `activity.rs`
(hook, clear route).

**UI.** `panel_activity.rs`: groups waiting, running, failed, finished; click opens the session; clear buttons. Pure
`activity_entries(sessions)` with tests.

## 8. ENG-01 Projects with setup and run scripts

**Behaviour.** A project is a registered folder. Sessions created in a project start in its folder and are grouped
under it. A project has saved scripts: at most one *setup* script and any number of *run* scripts, each a shell command
line with a name. Running one opens an output view; Stop ends it (the whole process group, 3 s grace, then kill). The
output can be attached to the next prompt.

**Supported.** The server runs `sh -c` in the project folder with a scrubbed environment (every `DIRIGENT_*` variable,
the access token among them, is removed; `DIRIGENT_PROJECT_PATH` and `DIRIGENT_PROJECT_NAME` are added), stderr merged
into stdout, output in 50 ms batches, 256 KiB kept per run, each chunk carrying its offset so a reloaded browser
fetches the buffer and then continues without gaps. One run per script, 8 runs at once. The command always comes from
the saved script, never from the request. Paths are canonicalised; `general.project_roots` (default empty = no
restriction) limits where projects may live.

**Fallback.** FEATURES says "integrated terminal"; the terminal crate (ENG-06) is phase 2. P1 therefore ships a
read-only output pane fed by pipes and says so in the UI ("Output pane, no keyboard input"). Programs that need a
TTY (colours, prompts) run but behave as when piped. ENG-06 later swaps the runner for a PTY; ids, events and the
output view stay.

**Server and store.** `projects`, `project_scripts` (`0002`); `projects.rs`, `scripts.rs` (runner, in-memory runs,
`GlobalEvent::ScriptRun`). Runs do not survive a restart; the last exit code is saved on the script.

**UI.** `panel_projects.rs` (list, add by path, colour, default agent, script editor), `run_view.rs` (pane with ANSI
stripped, offset-gap handling), project choice in the new-session control.

## 9. PLAT-06 Settings core

**Behaviour.** One settings page with General (default agent and project, allowed project roots), Conversation
(auto title, pause queue after cancel, fork replay size), Attachments (limits), Shortcuts (send, newline, queue,
steer, cancel, with a recorder and conflict messages), Appearance (theme system/light/dark, text size) and System
(read-only: server and protocol version). Changes apply to every open tab at once.

**Supported.** A typed `Settings` document with defaults in `dirigent-types`, stored under one key in the existing
`settings` table, changed only by JSON merge patch (`POST /settings/update`) that the server validates (unknown keys,
types, ranges, shortcut conflicts) and broadcasts as `GlobalEvent::SettingsChanged`. `bootstrap` carries the current
settings. The document holds no secrets: agent API keys and forge tokens belong in the encrypted `secrets/` store of
`docs/ARCHITECTURE.md` (never sent to the browser after entry), which no feature here needs.

**Fallback.** Not applicable. A test fails the build if the UI crate touches `localStorage`, `sessionStorage` or
cookies for preferences: "never browser-only" is enforced, not promised.

**UI.** `panel_settings.rs`, `shortcut_recorder.rs`, `theme.rs` (sets `data-theme` and the root font size; light
palette in `style/theme.css` with a contrast test on the text/background pairs).

## (g) Proposed contract changes (NOT applied)

Full definitions are in [the contract file](P1-conversation-contract.md); the code there compiles in a scratch copy
of this worktree (see its header). `AGENTS.md` makes `dirigent-types`, `dirigent-protocol` and the `AgentDriver`
interface shared contracts, so CV-01 and CV-04 are the PRs that carry the change notes. Other P1 design plans may touch
the same files (not visible from this worktree); the integrator must reconcile them before wave 0.

| Area | Change |
|---|---|
| Types, ids | `ProjectId`, `QueueItemId`, `AttachmentId`, `ScriptId`, `ScriptRunId`, `CompactionId`. |
| Types, session | `SessionInfo` +`project_id`, `archived_at_ms`, `forked_from`, `activity` (all optional, serde default). New `SessionDetail` (capabilities, commands, usage, queue), `ForkOrigin`, `ActivityMark`, `TitleSource`. `AgentCapabilities.resume_session`. |
| Types, transcript | `UserMessage.attachments` (default empty). `TranscriptItem::Compaction` and `CompactionStatus`; same-id replace rule in `Transcript::apply`. |
| Types, events | Seven session events that are broadcast but not logged: `QueueChanged`, `UsageUpdated`, `CapabilitiesChanged`, `CommandsChanged`, `ArchivedChanged`, `ActivityChanged`, `Deleted`; `SessionEventKind::persists_in_log`. New `GlobalEvent` (project, script run, settings). |
| Types, new modules | `attachment` (also `PromptInput`, the driver input), `queue`, `context`, `project`, `settings`, `shortcuts`, `global`. |
| Protocol | 26 routes, `ErrorCode::Unsupported` (422), `PromptRequest.attachments`, `CreateSessionRequest.project_id`, `TranscriptResponse.detail`, `BootstrapResponse` +`projects`, `settings`, `runs`, `ListSessionsRequest`, `ServerMessage::Global`. |
| Driver | `SessionCommand::Prompt { input: PromptInput }` (was `text`), `SessionCommand::Steer`, `StartSession.resume`, `SessionHandle.agent_session_id`, `DriverError::{Unsupported, NoActiveTurn}`, event-contract items 5 to 7. |
| Store | Migration `0002_conversation.sql`: 13 columns on `sessions`; tables `projects`, `project_scripts`, `queue_items`, `attachments`, `attachment_refs`. Settings reuse the `settings` table. |
| Hub | `Global` envelopes share the sequence with session events; ephemeral events are published but not appended. |

## (h) Builder tasks

Sizes: S up to about 300 changed lines, M up to about 700, both including tests. Each task is one Claude Haiku agent in
its own worktree and branch `feat/<ID>-CVnn-<slug>` (feature id per task: header of tasks-1); the full spec of every
task is in the two task files. A task never edits a file it does not own, and the wave rule is: no file is owned by two
tasks of the same wave. AGENTS.md describes a task as one slice of a feature; as in P0 these tasks are cut by crate
instead, so that no two tasks of a wave share a file and each fits one session. A feature is a slice once its server
task, its UI task (which carries the user documentation) and its row in CV-28 have merged.

Test tooling. Server acceptance tests (CV-12 to CV-17, CV-25, CV-26) use `TestServer` and the `MockDriver` that CV-06
extends with keywords (`long`, `slow`, `usage`, `commands`, `/compact`, `title:`, `echo` and more); only the real ACP
path (CV-05, CV-11, CV-18, CV-28) uses the fake agent. Steps CV-03 adds to `dirigent-fake-agent`, all optional so P0
scenarios stay byte-identical: top-level `capabilities` (`image`, `embedded_context`, `load_session`, `resume`),
`commands`, `history`, `fail_resume`, `title`; steps `usage`, `commands`, `compaction` (only if the client advertised
`session.compaction`), `title`, `user_chunk`; `message` placeholders `{blocks}`, `{session}`, `{resumed}`, `{cwd}`;
methods `session/resume` and `session/load`. No step steers, because ACP cannot; steering is tested with the mock.

| Wave | Tasks (size) | Needs |
|---|---|---|
| 0 contracts | CV-01 types (M), CV-02 store schema (S), CV-03 fake-agent steps (M) | none |
| 1 | CV-04 protocol and driver contract (M), CV-05 ACP mapping of usage, commands, title, compaction (M) | wave 0 |
| 2 skeletons and layers | CV-06 server transport and test harness (M), CV-07 server core skeleton (M), CV-08 UI skeleton (M), CV-09 store sessions, queue, attachments (M), CV-10 store projects and scripts (M), CV-11 ACP prompt blocks and resume (M) | wave 1 |
| 3 features | server: CV-12 queue and steer (M), CV-13 attachments (M), CV-14 session operations (M), CV-15 projects and scripts (M), CV-16 settings and activity (M), CV-17 context and compaction (S); driver: CV-18 ACP wiring (M); UI: CV-19 composer, queue, shortcuts (M), CV-20 attachments (M), CV-21 context meter and activity (M), CV-22 sessions sidebar (M), CV-23 projects and runs (M), CV-24 settings (M) | wave 2 |
| 4 | CV-25 server resume (M), CV-26 server fork (M), CV-27 UI fork and edit (S) | wave 3 |
| 5 | CV-28 end to end and user docs (M) | all |

The critical path is CV-01, CV-04, CV-07, CV-14, CV-25, CV-28 (six sequential tasks); the widest wave is wave 3 with 13
tasks, of which at most three run at once on this machine. The exact `Needs` of every task are in the task files; the
listing at the end of this section is derived from them, and the checker described under Verification enforces that
every `Needs` points to an earlier wave.

Rules that keep waves conflict free:
1. Cargo manifests and `Cargo.lock` change only in CV-05 (acp `base64`), CV-07 (server `rustix`), CV-28 (fake-agent dev
   dependencies) and, for `web-sys` feature lists only, CV-08. The attachment filename decoder is hand written.
2. Shared files are owned by a skeleton task in wave 2 and frozen for waves 3 and 4: server `lib.rs`, `app.rs`,
   `hooks.rs`, `prompt.rs`, `api.rs`, `tests/support/`; UI `app.rs`, `state.rs`, `main.rs`, `api.rs`, `socket.rs`,
   `items.rs`, `transcript.rs`, `index.html`, `style/main.css`. A feature task that needs a change there stops and reports.
3. The skeleton shells fix the signatures that feature tasks fill (list in CV-07 and CV-08). Shells never call a
   function that a task of the same wave creates.
4. Tests go into new files named after the task; `tests/support` is extended only by CV-06. A task that needs a special
   mock builds it inside its own test file (`#[path]` includes, as P0's `acp_driver.rs` does).
5. User documentation (`docs/user/<topic>.md`, a new directory) is written by the UI task of the feature, so every
   file has one owner; CV-28 adds the index.
6. Inside a wave start the tasks that unblock the next wave first (CV-06, CV-07, CV-09 before the UI tasks).

`Needs` per task (numbers are `CV-nn`; derived from the task files):

```
wave 0: 01-03 need none
wave 1: 04 <- 01; 05 <- 01, 03
wave 2: 06-08 <- 04; 09-10 <- 01, 02; 11 <- 03, 05
wave 3: 12-14 <- 06, 07, 09; 15 <- 06, 07, 10; 16-17 <- 06, 07, 09; 18 <- 04, 11; 19-24 <- 08
wave 4: 25 <- 12, 14, 18; 26 <- 09, 13, 14, 18; 27 <- 08
wave 5: 28 <- all
```

Where each "Done when" of `docs/FEATURES.md` is shown (test numbers are those in the task files):

| Row | Shown by |
|---|---|
| CHAT-02 | CV-12 tests 1, 2 (queued message runs after the turn), 10 to 12 (steer: delivered, refused, idle); CV-28 step 5. No real agent steers in P1 (risk 1). |
| CHAT-03 | CV-26 tests 1, 2, 4; CV-27 anchor table; CV-28 step 6. |
| CHAT-04 | CV-13 tests 7, 8; CV-18 tests 1, 4 (image reaches the agent, refusal instead of a silent drop); CV-20; CV-28 steps 2, 3. |
| CHAT-05 | CV-05 tests 1, 4; CV-17 tests 1 to 5; CV-21 meter table; CV-28 step 4. |
| SES-01 | CV-14 tests 5, 7 to 9; CV-25 tests 1 to 3; CV-28 steps 7, 9, 10 (all across a restart). |
| MA-01 | CV-16 tests 4 to 7 (within one second, cleared stays cleared after a restart); CV-21; CV-28 step 7. |
| ENG-01 | CV-15 tests 4, 5, 7, 8, 12; CV-23. Gap: runs in an output pane, not a terminal (open question 1). |
| PLAT-06 | CV-01 test 7; CV-16 tests 1 to 3; CV-24 `no_browser_storage`; CV-28 step 8. |

## Not in P1, and why

- Native `session/fork`, rewind and steering for generic ACP agents: not in stable ACP (F1). Codeg's vendor requests
  (`_session/steering`, `_session/rewind`) belong to specific adapters; a catalog or driver plan may add them as
  capability flags without touching this design.
- Reverting files on fork or edit: needs git integration (ENG-02, phase 2). The fork notice says so.
- A PTY terminal and stdin for scripts (ENG-06, phase 2).
- Token estimation, automatic compaction triggers, queue drag and drop (buttons only), moving a session to another
  project (grouping is fixed at creation), session search (SES-03) and `@session` mentions (SES-04).
- A log viewer (PLAT-09) and an encrypted secrets store (`docs/ARCHITECTURE.md`); nothing in this plan needs either.
- The theme gallery and custom CSS (PLAT-08) and translations (PLAT-07): Appearance has the theme mode and the text
  size only, and new UI strings are English literals for now.

## Risks

1. No driver can steer yet: generic ACP cannot, and the native Prime, Hermes and Pi drivers are other plans. CHAT-02's
   steer criterion is proven with the mock driver here and with each native driver when it lands.
2. Fork replay is text only (no tool results, no reasoning), so an agent may answer differently than the source would.
   The notice says so and the cap bounds the cost; real agents are not measured.
3. Agents that never send `usage_update` leave the meter empty. Which real agents do is unverified (see section 0).
4. Wave 3 has 13 tasks; with three cargo slots it runs as about five batches. Start the server tasks CV-12 to CV-14 first.
5. P0 behaviour changes: idle sessions become `Closed` after a restart; bootstrap and `sessions/list` hide archived
   sessions. P0's store test for `recover_after_restart` stays valid because the new function is separate.
6. P0's ACP driver passes the server's whole environment to agents, access token included. The script runner scrubs
   it; the driver should too (owner: the catalog plan).
7. Other P1 plans touch the same contract files (`Settings` sections, `AgentCapabilities`, `SessionInfo`,
   `SessionEventKind`, `routes.rs`); wave 0 starts only after the integrator merges the proposals.

## Open questions

1. ENG-01 says "integrated terminal" but ENG-06 is phase 2. Is the read-only output pane acceptable for P1 (default
   here), or should a PTY come earlier?
2. Steering on generic ACP agents stays "not supported". Should the catalog plan add the Codex adapter's vendor request
   as an opt-in capability?
3. Delete is permanent, without a trash (Codeg soft-deletes). Keep?
4. Only `/compact` is a known compaction command. Add Gemini's `/compress` once checked against its adapter?
5. Attachment defaults are 10 MiB per image, 8 files, 25 MiB per message (Codeg allows 20 and 40 MiB). Adjust?
6. FEATURES.md CHAT-03 should say that the agent sees the forked history as replayed text; proposed wording: "A fork
   opens as its own session with the history up to the chosen reply; the agent receives that history as context."

## Verification

Run by the author of this plan; nothing was applied to `crates/` and no builder task was executed.

- **Contract compiles.** The proposal was written into a scratch copy of this worktree (`/opt/data/cache/scratch`, never
  committed). `cargo test -p dirigent-types`: the 8 P0 unit tests and 5 scratch contract tests (log policy and reducer,
  JSON shapes and back-compat, shortcut parsing and conflicts, settings patch, title rank and compaction command) pass.
  `cargo check --workspace --all-targets --keep-going` (re-run three times because errors in a lower crate hide the
  crates above it) reported 32 error sites in 18 files, all of three kinds: struct literals missing a new field, one
  non-exhaustive `match` each on `TranscriptItem` (UI), `ServerMessage` (UI), `ErrorCode` (server) and `SessionCommand`
  (driver, mock, bench). They are the fix-site lists of CV-01 (9 files) and CV-04 (12 files); no `match` on
  `SessionEventKind` outside `dirigent-types` breaks. After patching the scratch copy, `dirigent-store`,
  `dirigent-protocol`, `dirigent-drivers` and the server library compile. Not compiled: the UI crate beyond its error list,
  `dirigent-fake-agent` steps, any task body.
- **SQL.** Section 4 of the contract ran on SQLite 3.53.1 after `0001_initial.sql` with a P0 row: 13 new columns, defaults,
  both cascades, the `SET NULL`, the `CHECK`s and the unique keys behave as the plan says (the script is a scratch file).
- **Task graph.** `python3 docs/plans/P1-conversation-check.py` parses the two task files: 28 tasks (25 M, 3 S) in waves of
  3, 2, 6, 13, 3, 1; every `Needs` points to an earlier wave; no path, directory or fix site is owned by two tasks of one
  wave; waves 3 and later own none of the frozen shared files and only files that exist or that CV-07 and CV-08 create.
  A copy with four deliberate breakages (a double owner, a same-wave need, a frozen file, an undeclared file) is
  rejected with all four reported.
- **Facts.** Section 0 names the source of every claim about ACP, Codeg and P0; the library calls the tasks use (F10) and
  Codeg's attachment limits were looked up in the pinned crate sources and in Codeg.
- **Not verified.** Task sizes (S and M are line budgets, see section (h); no builder has tried them), real-agent
  behaviour (which agents send `usage_update`, advertise `compact`, support `session/resume`), and the browser flows.
