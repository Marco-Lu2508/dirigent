# P1 conversation: tasks CV-12 to CV-28 (waves 3 to 5)

Part of [P1-conversation.md](P1-conversation.md); the common rules of [tasks-1](P1-conversation-tasks-1.md) apply (own
worktree, `Owns` is exhaustive, Definition of Done, "broken:" mutation checks). Server tests use `TestServer` and the
`MockDriver` of CV-06 (keywords `long`, `slow`, `permission`, `vanish`, `usage`, `usage0`, `commands`, `/compact`,
`title:`, `echo`); fake-agent steps are only needed from CV-18 on. User documentation belongs to the UI task of each
feature (`docs/user/`, new directory, at most 60 lines per file, English, written for users).

## Wave 3: server

### CV-12 Queue and steer (M)
**Needs:** CV-06, CV-07, CV-09. **Owns:** `crates/dirigent-server/src/queue.rs`, `crates/dirigent-server/tests/acceptance_queue.rs`.
- Routes `QUEUE_ADD`, `QUEUE_UPDATE`, `QUEUE_REMOVE`, `QUEUE_REORDER`, `QUEUE_CLEAR`, `QUEUE_RESUME`, `STEER` in `router()`; every change publishes `QueueChanged` through `SessionManager::emit`.
- Add: text trimmed non-empty or attachments given (else 400), at most 100 KiB, session exists (404) and is not archived (409), attachment ids exist (404), images only if the last known capabilities allow them (422 `unsupported`), at most 50 items (409). If the session is live, idle, the queue empty and not paused, the message is sent at once and the response shows an empty queue.
- Flush hook (`queue::hook().after`): on a batch with `StateChanged(Idle)`, decided by `ctx.turn_end`: `Some(Cancelled)` pauses if `conversation.queue_pause_after_cancel` is on, else flushes; `Some(None)` (the turn ended in an error) pauses; any other reason flushes; `None` (the session just started or resumed) flushes. A batch with `Failed` or `Closed` pauses. Flushing takes the first item (`queue_load`), `send_prompt(origin: Queue)`, on acceptance `queue_remove` and emit. One flush per session at a time (process-wide map of async mutexes in this file). A failed send pauses the queue and adds an error notice.
- `queue::gate_direct_prompt`: a direct prompt while the queue is not empty and not paused answers 409 "The queue is not empty; add the message to the queue."
- Steer: needs a live session (else 409); `capabilities.steer` false answers 422 with "This agent cannot take messages while it works. Queue the message instead."; otherwise resolve attachments and send `SessionCommand::Steer`; `NoActiveTurn` falls back to `send_prompt` and answers `sent_as_prompt`; success answers `steered`.
Tests:
1. Add while busy (`long`): response has one item, `QueueChanged` arrives, after the first `TurnEnded` the second user message appears and a final `QueueChanged` with no items follows within 1 s of `Idle`; transcript order is correct.
2. Three items run in FIFO order.
3. Reorder (c, a, b), update b, remove a before the flush: runs c then b with the new text.
4. Refusals: reorder with a missing id 409, unknown item 404, empty text 400, 51st item 409, 100 KiB plus one 400, archived session 409.
5. Cancel pauses (`slow`): after `cancel` nothing is sent, `paused` is true; `QUEUE_RESUME` sends the item.
6. With `queue_pause_after_cancel = false` in the settings the queue flushes after a cancel.
7. After a restart in the middle of a turn the queue still holds its items and is paused.
8. A direct prompt with a non-empty queue answers 409; with a paused queue it is accepted.
9. Add to an idle session with an empty queue sends immediately.
10. Steer with a steering mock during `long`: answer `steered`, a `UserMessage` event arrives while the state stays `Running`, the transcript holds `steered: <text>`.
11. Steer with `steer = false`: 422 `unsupported` with the sentence above; no event, nothing queued.
12. Steer on an idle session: `sent_as_prompt`, a new turn runs.
13. Unknown attachment id on add and on steer: 404.
14. All seven routes: 401 without cookie, 403 without CSRF. broken: flush ignores `paused`, test 5 fails.
15. A turn that ends in an error (`error` keyword) pauses the queue: the second item stays queued, `paused` is true, and `QUEUE_RESUME` sends it. An item added while the session is still `Starting` is sent when it becomes idle. broken: flush on `Some(None)`, the first half fails.

### CV-13 Attachments (M)
**Needs:** CV-06, CV-07, CV-09. **Owns:** `crates/dirigent-server/src/attachments.rs`, `crates/dirigent-server/tests/acceptance_attachments.rs`.
- `POST ATTACHMENT_UPLOAD`: raw body up to 51 MiB (a route-level `DefaultBodyLimit`; real limits come from the settings), headers `x-dirigent-filename` (percent-decoded by a small helper, directories stripped, control characters removed, 120 characters at most, default `file`) and optional `x-dirigent-kind: terminal_output` (text only). The kind is decided by content: PNG, JPEG, GIF or WebP magic bytes make an image (limit `max_image_bytes`); otherwise valid UTF-8 without NUL makes a text file (limit `max_text_bytes`); anything else is 400 "unsupported file type". The file goes to `<data dir>/attachments/<sha256[0..2]>/<sha256>` (temp file, then rename; the same bytes are stored once), the row to the store, the answer is `AttachmentMeta`.
- `GET ATTACHMENT_GET`: images `inline` with the sniffed type, text as `text/plain; charset=utf-8` with `Content-Disposition: attachment`, `Cache-Control: private, max-age=31536000, immutable`, `ETag` from the hash; 404 for an unknown id or a missing file.
- `resolve`: at most `max_per_message` ids and `max_total_bytes` (400), unknown id 404, an image for an agent without `image_prompts` is 422 `unsupported` "This agent does not accept images."; bytes are read with `spawn_blocking`. `link_to_session` records the references. `remove_files` deletes files by hash if no row uses them. `spawn_background` runs a garbage collection at startup and every hour: rows older than 24 h without a reference go (`attachment_gc`), then their files.
Tests:
1. Upload a 1x1 PNG: kind `image`, mime `image/png`; GET returns the same bytes with `image/png`, `inline`, `nosniff`, immutable cache header.
2. The declared type is ignored: PNG bytes sent as `text/plain` named `a.txt` are an image; JPEG, GIF and WebP magic each detected.
3. A UTF-8 file is `text`; GET serves it as `text/plain` attachment even if it contains `<script>`.
4. Refused with 400: empty body, PDF-like bytes, text with a NUL, invalid UTF-8.
5. With limits of 2 KiB in the settings an image and a text file above them are refused and no file appears in the data directory.
6. File name `..%2F..%2Fetc%2Fpasswd` is stored as `passwd`; a 300-character name is cut to 120; no path outside the data directory is created.
7. Prompt with the image to an image-capable mock (`echo`): the bytes the mock received equal the upload; the user message item carries the metadata; after a restart GET still works.
8. Prompt with the image to a mock without image support: 422 `unsupported` with the sentence; no event; the attachment is still unreferenced.
9. Unknown id 404; 9 attachments 400; total above `max_total_bytes` 400.
10. Upload without CSRF 403; GET without cookie 401; GET of an unknown id 404.
11. Garbage collection (called directly with a fixed clock): an old unreferenced row and its file go, a referenced one stays, a file shared by two rows stays until the last row is gone.
12. Two uploads of the same bytes make two rows and one file. broken: serve the declared type, test 2 fails.

### CV-14 Session operations (M)
**Needs:** CV-06, CV-07, CV-09. **Owns:** `crates/dirigent-server/src/lifecycle.rs`, `crates/dirigent-server/src/titles.rs`, `crates/dirigent-server/src/sessions.rs`, `crates/dirigent-server/src/commands.rs`, `crates/dirigent-server/src/startup.rs`, `crates/dirigent-server/tests/acceptance_session_ops.rs`.
- `commands.rs`: rename trims and validates (1 to 200 characters, no control characters, else 400) and records source `user`; `transcript` returns `detail` from `store.get_detail`; `list` takes `ListSessionsRequest` and the default is active sessions, which also makes bootstrap list active sessions only.
- `lifecycle.rs`: routes `ARCHIVE_SESSION` (409 if Starting, Running or AwaitingPermission; closes a live agent; sets `archived_at_ms`; emits `ArchivedChanged`; idempotent), `RESTORE_SESSION`, `DELETE_SESSION` (closes a live agent and waits up to 3 s, `delete_session_full`, `attachments::remove_files`, emits `Deleted`, logs at `info` with target `audit`); `on_driver_started` stores capabilities and the agent session id and emits `CapabilitiesChanged`.
- `titles.rs`: `filter` drops a driver `TitleChanged` unless the stored source accepts `Agent`, and records it; `after` names the session from the first user message when the source is `default` and `conversation.auto_title` is on: first non-empty line, whitespace collapsed, 60 characters at most with an ellipsis.
- `sessions.rs`: `create` accepts `project_id` (unknown 404; the working directory defaults to the project folder; an explicit one must lie inside it, else 400) and stores it; `startup.rs` calls `detach_idle_sessions` after `recover_after_restart`.
Tests:
1. Rename: trimmed, `TitleChanged` published, survives a restart; empty, 201 characters and control characters give 400.
2. Auto title from "  Fix the login bug\nand more" is `Fix the login bug`, set once; a 100-character first line gives 59 characters plus an ellipsis.
3. With `auto_title = false` the title stays the agent name.
4. Agent title (`title:Better name`) applies while the source is default or auto; after a rename the same trigger changes nothing and is neither stored nor published.
5. Archive an idle live session: the mock sees `Close`, `ArchivedChanged` is published, `sessions/list {}` and bootstrap omit it, `{ "archived": true }` lists it, restore brings it back, both survive a restart.
6. Archive a running session: 409, nothing changes.
7. Delete: `Deleted` event, transcript 404, events, queue and references gone and still gone after a restart; deleting a running session stops its agent first; unknown id 404.
8. After a restart an idle session is `Closed`, a running one `Failed("server restarted")`, both listed.
9. Capabilities and the agent session id are stored: `transcript.detail.capabilities` matches the mock after a restart and `store.get_agent_session_id` is the mock's id.
10. Create in a project (row added through the store): `project_id` set, the mock saw the project folder as `cwd`; an outside `cwd` 400; unknown project 404.
11. Removing the project in the store leaves the session with no project. broken: skip the detach, test 8 fails.

### CV-15 Projects and scripts (M)
**Needs:** CV-06, CV-07, CV-10. **Owns:** `crates/dirigent-server/src/projects.rs`, `crates/dirigent-server/src/scripts.rs`, `crates/dirigent-server/tests/acceptance_projects.rs`.
- `projects.rs`: routes add, update, remove, script save and delete; the path must be absolute (else 400), existing, a directory, canonicalised, and under one of `general.project_roots` if any are set; name 1 to 80 characters, default the folder name; script name 1 to 60, command 1 to 8192 characters without NUL; every change publishes `GlobalEvent::ProjectUpserted` or `ProjectRemoved`; `snapshot` lists projects; removing stops the project's runs.
- `scripts.rs`: `ScriptRunner` keeps runs in memory (running ones and the last 5 ended per project). `SCRIPT_RUN` looks the saved command up by id (the body never carries a command) and starts `sh -c "exec 2>&1; <command>"` in the project folder: new process group (`process_group(0)`), no stdin, every `DIRIGENT_*` variable removed, `DIRIGENT_PROJECT_PATH` and `DIRIGENT_PROJECT_NAME` set, `kill_on_drop`. Output is decoded as lossy UTF-8 (a split multi-byte sequence waits for the next read), offsets count decoded bytes, chunks leave every 50 ms or 16 KiB, 256 KiB are kept (oldest dropped at a character boundary). Events `Started`, `Output`, `Ended`. Stop sends SIGTERM to the group with `rustix`, SIGKILL after 3 s. One run per script and 8 in total (else 409). `Drop` signals all groups. The exit code is saved with `record_script_run`.
Tests (commands are `echo`, `pwd`, `sleep`, `yes`):
1. Add a project: `ProjectUpserted`, bootstrap lists it, name defaults to the folder name; duplicate 409; relative, missing and file paths 400; a symlink is stored canonical.
2. With `project_roots = [<tmp>/a]`, `<tmp>/b` is refused and `<tmp>/a/x` accepted.
3. Scripts: setup plus two run scripts; a second setup 409; duplicate name 409; empty command 400; 9,000 characters 400; update by id; delete.
4. `echo hello; echo oops 1>&2`: `Started`, outputs whose text holds both lines with contiguous offsets from 0, `Ended` with `Succeeded`, `output_len` equals the text length.
5. `pwd` prints the project folder and `echo $DIRIGENT_PROJECT_NAME` the name; a unit test on the command builder shows `DIRIGENT_TOKEN` removed and `DIRIGENT_PROJECT_PATH` set.
6. `exit 3` ends `Failed` with code 3 and the code appears in the project's script; an unknown command ends `Failed` with 127.
7. Stop a `sleep 30` run: `Ended` with `Stopped` within 5 s; a background `sleep 31 &` started by the script is gone within 3 s (pid checked with `kill -0`).
8. Output replay: whole text from 0; a middle offset returns the tail; a run printing exactly 300000 bytes (`yes x | head -c 300000`) keeps at most 262144 bytes, `offset + text.len() == 300000`, `output_len == 300000`.
9. Starting a running script again 409; a ninth simultaneous run 409.
10. Removing the project stops its run, publishes `ProjectRemoved`, clears the session's project and leaves the folder.
11. After a restart projects and scripts exist, runs do not.
12. Security: a body with an extra `"command": "touch <tmp>/pwned"` runs the saved command and the file does not appear; every route 401 without cookie, 403 without CSRF. broken: run the body's command, test 12 fails.

### CV-16 Settings routes and activity (M)
**Needs:** CV-06, CV-07, CV-09. **Owns:** `crates/dirigent-server/src/settings.rs`, `crates/dirigent-server/src/activity.rs`, `crates/dirigent-server/tests/acceptance_settings_activity.rs`.
- Settings: `SETTINGS_GET`; `SETTINGS_UPDATE { patch }` calls the service (400 with the message on error) and then publishes `GlobalEvent::SettingsChanged`.
- Activity: `activity::hook().after` sets `mark_activity` and emits `ActivityChanged` when `ctx.turn_end` is set (`Some(Cancelled)` gives `Cancelled`, `Some(None)`, the turn ended in an error, gives `Failed`, other reasons `Finished`) or a batch holds `StateChanged(Failed)` (`Failed` wins over a turn end in the same batch). `ACTIVITY_CLEAR`: explicit ids must exist (404) and not be busy (409); an empty list clears every handled entry; each changed session emits `ActivityChanged` with `unhandled = false`.
Tests:
1. Get returns defaults; a patch `{"conversation":{"auto_title":false}}` is returned, a second WebSocket client receives `SettingsChanged`, a second client's bootstrap shows it, a restart keeps it.
2. Refused with 400 and the problem named, settings and event stream unchanged: unknown key, wrong type, `max_per_message: 0`, shortcut conflict, array body.
3. `null` resets a key; two concurrent patches on different keys both land.
4. A finished turn: `ActivityChanged { Finished, unhandled }` within 1 s of `TurnEnded`, visible in bootstrap; a cancelled turn gives `Cancelled`; the `error` keyword (turn ends without `TurnEnded`) and the `vanish` keyword give `Failed`.
5. Latency: from an accepted prompt to `StateChanged(Running)`, and from a permission request to `StateChanged(AwaitingPermission)`, each under 1 s.
6. Clear one: `unhandled = false` is published; clearing again is a quiet success; clear all leaves a running session alone; explicit id of a running session 409; unknown 404.
7. A cleared entry stays cleared and an uncleared one stays uncleared after a restart; a session left running gets an unhandled `Failed` mark after the restart.
8. Both route groups: 401 without cookie, 403 without CSRF. broken: mark on every batch, test 4 fails.

### CV-17 Context and compaction (S)
**Needs:** CV-06, CV-07, CV-09. **Owns:** `crates/dirigent-server/src/usage.rs`, `crates/dirigent-server/tests/acceptance_context.rs`.
- `usage::hook()`: `filter` drops `UsageUpdated` with `used == 0` or `size == 0`; `after` writes the last `UsageUpdated`, `CommandsChanged` and `CapabilitiesChanged` of a batch with `put_detail`.
- `COMPACT_SESSION`: finds `compaction_command` in the stored commands (none: 422 "This agent has no compaction command."), 409 if the session is not idle, then `send_prompt(origin: Compact, text: "/<name>")`.
Tests:
1. `usage`: `UsageUpdated` is broadcast, absent from the event log, `transcript.detail.usage` is 4200 of 10000, and still there after a restart.
2. `usage0` changes nothing stored and publishes nothing.
3. `commands` stores `compact` and `review`; a second `CommandsChanged([review])` replaces the list.
4. After `commands`, `compact` makes the transcript show the user message `/compact`, a completed `Compaction` with `mock summary`, and usage 800 of 10000.
5. No command: 422 `unsupported`; busy session 409; unknown session 404. broken: skip the zero check, test 2 fails.

## Wave 3: driver

### CV-18 ACP driver wiring (M)
**Needs:** CV-04, CV-11. **Owns:** `crates/dirigent-drivers/src/acp.rs`, `crates/dirigent-drivers/src/acp/actor.rs`, `crates/dirigent-drivers/src/acp/actor/events.rs`, `crates/dirigent-fake-agent/tests/p1_driver.rs`.
- `Prompt { input }`: build the content first (`AcpSession::prompt_input`), emit `ItemAdded(UserMessage { text: input.text, attachments: metas })` only after the content was accepted (a refused image leaves no ghost message); the hidden context never appears in the item. An `AcpError::Unsupported` answers `DriverError::Unsupported`. `Steer` always answers `DriverError::Unsupported("steering")`; `capabilities.steer` stays false.
- Start: `StartSession.resume` selects `AcpSession::start_resuming`; the handle carries `agent_session_id`; before `StateChanged(Idle)` one notice: `Info` "Session restored: the agent resumed its earlier context." or `Warning` "This agent could not restore its earlier context; the conversation continues with a fresh context." plus the reason.
- Usage, commands and title events from the ACP client pass through unchanged and do not alter the state.
Tests (`p1_driver.rs`, fake agent scenarios from CV-03):
1. Prompt with an image and a text file: the user message item has the metadata and exactly the typed text; `{blocks}` shows `text,image:image/png:<n>,resource:text/plain` for an agent with both capabilities.
2. Hidden context `CTX`: the agent receives two text blocks, the item text does not contain `CTX`. broken: put the context into the item, test fails.
3. Steer: `Unsupported`; `capabilities.steer` is false.
4. Image for an agent without image support: `accepted` is `Err(Unsupported)` and no `UserMessage` was emitted.
5. Resume with `resume` capability: events `Starting`, notice `Info`, `Idle`; `agent_session_id` is the requested id; the next prompt runs a normal turn.
6. Load only: the `history` replay produces no items or chunks; notice `Info`.
7. Neither capability: notice `Warning` with the sentence above and a new agent session id.
8. A `usage`, `commands`, `title` scenario yields `UsageUpdated`, `CommandsChanged`, `TitleChanged` in order and no state change.
9. All P0 `acp_driver` tests pass unchanged.

## Wave 3: UI

Every UI task also: `just ui-build`, a smoke test against the real server with the fake agent driven by the browser tool
(the PR lists what was clicked and seen), no `localStorage`, accessible names and keyboard operation for every new
control, and no edit to `app.rs`, `state.rs`, `main.rs`, `api.rs`, `socket.rs`, `items.rs`, `transcript.rs`,
`index.html`, `style/main.css` (stop and report instead). Pure logic gets native unit tests.

### CV-19 Composer: queue, steer, shortcuts (M)
**Needs:** CV-08. **Owns:** `crates/dirigent-ui/src/composer.rs`, `crates/dirigent-ui/src/composer_input.rs`, `crates/dirigent-ui/src/queue_view.rs`, `crates/dirigent-ui/src/act_queue.rs`, `crates/dirigent-ui/style/composer.css`, `crates/dirigent-ui/style/queue.css`, `docs/user/queue-and-steer.md`.
- `chord_matches(&Chord, &KeyInfo, mac) -> bool` (`Mod` is Meta on macOS, else Ctrl; modifiers must match exactly) and `decide_action(&ComposerCtx, &KeyInfo) -> ComposerAction { Send, Queue, Steer, Newline, Cancel, None }` from the settings' shortcuts, session state, `capabilities.steer`, text or attachments present, IME composition (Enter during composition does nothing).
- Footer: idle shows Send; busy shows Queue, Steer (disabled with the reason "This agent cannot take messages while it works. Your message is queued instead." when unsupported) and Stop. Closed or failed sessions keep the input enabled with "Sending resumes this session.". The text stays until the server accepts; an error shows inline (`unsupported` verbatim, `conflict` as "The queue is not empty."). `state.prefill` fills the input once. Attachment ids come from `state.composer.attachments` and are cleared after a send.
- `QueueView`: rows (text cut at 120 characters, attachment count), edit in place, up, down, remove, "Clear"; a paused queue shows "Queue paused. Resume or clear it." with buttons.
Tests (native):
1. `chord_matches`: `Mod+Enter` on both platforms, `Shift+Enter` does not match plain Enter, extra modifiers do not match.
2. `decide_action` table: idle Enter sends, idle Shift+Enter newline, busy Enter queues, busy `Mod+Enter` steers when supported and does nothing otherwise, swapped chords, empty input, composing, Escape cancels only while busy, paused queue plus idle Enter sends directly.
3. Queue view model: truncation, count, paused banner, move up and down give the right id order.
4. Error mapping: `unsupported` text is shown verbatim; `conflict` gives the queue message.
5. Hint and disabled reason table over state and capabilities. broken: swap the queue and steer arms, test 2 fails.

### CV-20 Attachments (M)
**Needs:** CV-08. **Owns:** `crates/dirigent-ui/src/attach.rs`, `crates/dirigent-ui/src/user_message.rs`, `crates/dirigent-ui/src/act_attach.rs`, `crates/dirigent-ui/style/attachments.css`, `docs/user/attachments.md`.
- `plan_attachments(files, current, caps, limits) -> Vec<Verdict>` (advisory; the server decides): refuses images when the agent lacks `image_prompts` ("This agent does not accept images."), too large (names the limit), too many, total too large, unsupported types (allowed: PNG, JPEG, GIF, WebP and text by MIME or extension).
- `AttachButton` (file input, multiple), paste of clipboard images, drop on the composer; uploads through `post_bytes` with percent-encoded name header; the tray shows a thumbnail (`attachment_path`) or a file chip with size, a progress or error state per file, and remove. `upload_text(name, text, kind)` replaces the stub.
- `UserMessageView`: text, then image thumbnails (160 px, open the full image in a new tab with `rel="noopener"`) and file chips linking to the GET path.
Tests (native): the verdict table, `format_size`, upload header builder (non-ASCII names, kind header only for terminal output), tray view model (order, status, removal), message view model (image versus file rows, link paths). broken: allow images when `image_prompts` is false.

### CV-21 Context meter, compaction, activity (M)
**Needs:** CV-08. **Owns:** `crates/dirigent-ui/src/context.rs`, `crates/dirigent-ui/src/compaction.rs`, `crates/dirigent-ui/src/panel_activity.rs`, `crates/dirigent-ui/style/context.css`, `crates/dirigent-ui/style/activity.css`, `docs/user/context-and-activity.md`.
- `meter_view(Option<&ContextUsage>) -> MeterView { percent, level, label, detail }`: percent rounded and clamped to 100, `Warn` from 70, `High` from 90, size 0 gives none, cost shown as `$0.42` for USD and `0.42 credits` otherwise; none gives "Context usage: not reported by this agent". A ring component with a tooltip.
- `CompactButton`: enabled when `compaction_command(&detail.commands)` exists and the session is idle; disabled reasons "This agent has no compaction command." and "Wait for the current turn to finish."; click calls `COMPACT_SESSION`. `CompactionItem`: divider "Context compacted", a spinner only while the session runs and the status is in progress, collapsible summary rendered with the existing markdown module.
- `ActivityPanel`: `activity_entries(&[SessionInfo])` (built on `activity_status`) groups waiting, running, failed, cancelled and finished entries, newest first inside a group; click opens the session; "Clear" per handled entry and "Clear all handled" call `ACTIVITY_CLEAR`.
Tests (native): meter table (0 %, 69 %, 70 %, 89 %, 90 %, 100 % and above, size 0, cost formats), `format_tokens`, compact button state table, compaction item view model per status, entry ordering and filtering (cleared excluded, running never clearable), `used > size` does not panic. broken: use `>` instead of `>=` at 70, test fails.

### CV-22 Sessions sidebar and operations (M)
**Needs:** CV-08. **Owns:** `crates/dirigent-ui/src/sidebar.rs`, `crates/dirigent-ui/src/sidebar_sessions.rs`, `crates/dirigent-ui/src/act_sessions.rs`, `crates/dirigent-ui/src/actions.rs`, `crates/dirigent-ui/style/sidebar.css`, `docs/user/sessions.md`.
- `group_sessions(sessions, projects, show_archived) -> Vec<Group>`: projects by `sort_order` (empty projects stay, so a session can be created in them), then "No project"; sessions newest first; archived ones only in the "Archived (n)" section, loaded with `{ "archived": true }` on first open.
- Per-session menu by state: rename inline (Enter confirms, Escape cancels, 1 to 200 characters), archive (disabled with "Stop the session first." while busy), restore, delete with a confirmation dialog ("Delete this session? Its transcript and attachments are removed permanently."), resume for closed or failed sessions. New session: agent and project selects preset from `general.default_agent` and `general.default_project`; `create_session` sends `project_id`.
Tests (native): `group_sessions` (ordering, ungrouped, empty project kept, archived separate), rename validation, delete confirmation state machine, menu items per state, create request builder with defaults. broken: show archived sessions in the active list.

### CV-23 Projects and run output (M)
**Needs:** CV-08. **Owns:** `crates/dirigent-ui/src/panel_projects.rs`, `crates/dirigent-ui/src/run_view.rs`, `crates/dirigent-ui/src/act_projects.rs`, `crates/dirigent-ui/style/projects.css`, `docs/user/projects.md`.
- Projects panel: list (name, path, colour, session count), add by absolute path, edit name, colour and default agent, remove with "Sessions and files stay."; script editor (one setup slot, any number of run scripts, name and command fields with the server's limits), Run and Stop, last exit code chip.
- `RunView`: header with status, elapsed time and exit code; output in a `<pre>` through `AnsiStripper` (stateful `push(&str) -> String`: removes CSI and OSC sequences, keeps an incomplete escape for the next chunk, treats a lone `\r` as "back to line start"); auto-scroll unless the user scrolled up; an offset gap triggers `SCRIPT_OUTPUT` and a merge by offset; the label "Output pane. Programs run without a terminal; keyboard input is not available."; "Attach selection to next prompt" uploads the selected text with `upload_text(..., TerminalOutput)` into `state.composer.attachments`.
Tests (native): `AnsiStripper` table (SGR, cursor moves, OSC title, progress `\r`, escape split across chunks, invalid sequences, 1,000 random inputs never panic), `merge_output` by offset (gap, duplicate, truncated start), form validation (absolute path, name and command lengths), run header formatting. broken: drop the carry-over of split escapes.

### CV-24 Settings page (M)
**Needs:** CV-08. **Owns:** `crates/dirigent-ui/src/panel_settings.rs`, `crates/dirigent-ui/src/shortcut_recorder.rs`, `crates/dirigent-ui/src/theme.rs`, `crates/dirigent-ui/src/act_settings.rs`, `crates/dirigent-ui/style/settings.css`, `crates/dirigent-ui/style/theme.css`, `crates/dirigent-ui/tests/no_browser_storage.rs`, `docs/user/settings.md`.
- Sections General, Conversation, Attachments, Shortcuts, Appearance, System (server and protocol version). Each control sends a merge patch built by `patch_for(&[&str], Value)` and shows the value from `state.settings`, which the response and `SettingsChanged` update; a rejected patch shows the server's message next to the control.
- Shortcut recorder: records a key press, canonicalises it (`chord_from_event`), checks `ShortcutSettings::validate` on the candidate before sending, Escape cancels.
- `theme::attrs(&AppearanceSettings, prefers_dark) -> ThemeAttrs { data_theme, font_size_percent }` (90, 100, 115); a component applies it to `<html>`. `style/theme.css` holds the light palette as `[data-theme="light"]` token overrides.
Tests: `patch_for`, `chord_from_event` table, recorder state machine, `attrs` table (System follows the preference), WCAG contrast of the text, muted text, accent and danger pairs of the light palette (parsed from `theme.css`) and of the existing dark tokens in `main.css` at least 4.5, `no_browser_storage.rs` fails if any `src/*.rs` mentions `local_storage`, `session_storage` or `document.cookie`. broken: add a `local_storage` call.

## Wave 4

### CV-25 Resume (M)
**Needs:** CV-12, CV-14, CV-18. **Owns:** `crates/dirigent-server/src/resume.rs`, `crates/dirigent-server/tests/acceptance_session_resume.rs`.
- `ensure_live(state, id)`: live sessions return at once. Otherwise: 404 if unknown; 409 "Restore the session first." if archived; 502 `AgentUnavailable` naming the agent if it is no longer configured. A per-session async mutex makes concurrent callers share one start. It emits `StateChanged(Starting)` and calls `start_driver` with `ResumeSpec` from the stored agent session id, or with no spec and a server notice (`Warning`, "No earlier agent session is stored; the conversation continues with a fresh context.") when none is stored. It then waits, polling the stored state every 50 ms for at most 30 s, until the state is `Idle`; `Failed` gives 502 with the driver's message.
- `RESUME_SESSION`: `ensure_live`; 409 "The session is already running." if it was live.
- Everything that sends (`send_prompt`, the queue flush, compaction) therefore resumes lazily; the queue stays paused after a restart until the user resumes it.
Tests (`MockDriver` with agent session ids):
1. Lazy resume: prompt, restart on the same data directory, prompt again: the mock's `starts()` has one entry whose `resume` is the id of the first run and whose `cwd` is unchanged; the transcript reads first turn, restore notice, second turn in order.
2. `RESUME_SESSION` on a session that was running at the restart (`Failed`): states `Starting` then `Idle`; a second call 409.
3. A mock that does not restore (`restores(false)`) gives a `Warning` notice and a working session.
4. A mock without agent session ids: no `resume` spec, the server's warning notice, a working session.
5. Archived session 409; unknown 404; an agent missing from the new configuration 502 with its name.
6. Two parallel prompts to a closed session start the agent once (`starts().len() == 1`); one prompt is accepted, the other answers 409.
7. `QUEUE_RESUME` on a closed session with queued messages resumes it and sends the first message.
8. A start failure answers 502, leaves the session `Failed` with an error notice, and a later call tries again. broken: do not pass the resume spec, test 1 fails.

### CV-26 Fork and rewind (M)
**Needs:** CV-09, CV-13, CV-14, CV-18. **Owns:** `crates/dirigent-server/src/fork.rs`, `crates/dirigent-server/tests/acceptance_fork.rs`.
- `cut_events(&[SessionEventKind], &ForkAnchor) -> Result<ForkCut, ForkError>` (pure): `AfterReply`: the first event that carries the agent message id (a chunk or an `ItemAdded`), then the next `TurnEnded` at or after it, inclusive; no `TurnEnded` yet is 409; an id that is not an agent message is 400. `BeforeMessage`: the `ItemAdded(UserMessage)` with that id, exclusive, `prefill` is its text; any other id 400; unknown id 404. Kept kinds: items, chunks, tool, plan and permission updates, `TurnEnded`; dropped: `Created`, `StateChanged`, `TitleChanged`, `Closed`.
- `build_replay(&[TranscriptItem], max_chars) -> Option<String>`: header sentence, then `<history>` with lines `[user] ...` (attachments as `[attachment: name (mime, size)]`), `[assistant] ...`, `[tool] <title> (<status>)`, `[compaction summary] ...`; thoughts, plans, notices and permission requests are left out; each message is cut at 8,000 characters; newest turns are kept first until `max_chars`, a line `[... N earlier turns omitted ...]` marks the gap; `None` for an empty history.
- `FORK_SESSION`: cut, fold the copied events into items, build the replay with `conversation.fork_replay_max_chars`, create the session through `create_fork` (title "<source title> (fork)", source `auto`, `forked_from`, state `Starting`, pending context, links for every attachment in the copied messages), append `ItemAdded(Notice Info)` "Forked from <title>. The agent receives the visible conversation as text with your first message; file changes are not reverted.", start a fresh driver, answer `ForkResponse`. `take_pending_context` and `context_delivered` use `pending_context` and `clear_pending_context`.
Tests:
1. Two turns, fork `AfterReply` of the first agent message: the new transcript is turn one plus the notice; `forked_from` names the source, anchor and kind; the source transcript is unchanged; `Created` reaches a WebSocket client within 1 s.
2. `BeforeMessage` of the second user message: history is turn one, `prefill` is the message text; of the first message: empty history, prefill, no pending context.
3. Refusals: `AfterReply` of a turn still running 409, unknown id 404, user message id for `AfterReply` 400, agent message id for `BeforeMessage` 400.
4. First prompt in the fork (`echo` mock): the mock received a context containing `[user] one` and `[assistant]`, the transcript's user message holds only the typed text, the second prompt has no context.
5. `fork_replay_max_chars = 1000` with long messages: the context stays within the cap plus the marker line, newest turns survive, the marker names the omitted count.
6. Attachments: the replay holds the placeholder, never the bytes; after deleting the source session the fork's image still downloads.
7. A fork of a fork points to its direct parent; forking an archived or closed source works.
8. The pending context is stored after creation, still there after a restart, cleared after the first accepted prompt, and kept when that prompt is refused (an image for an agent without image support gives 422).
9. No queue, usage or activity mark is copied.
10. `cut_events` unit tests: chunks before `TurnEnded`, permission events, several turns, a later `StateChanged` excluded. broken: cut one event early, test 1 fails.

### CV-27 Fork and edit actions (S)
**Needs:** CV-08. **Owns:** `crates/dirigent-ui/src/message_actions.rs`, `crates/dirigent-ui/src/fork_banner.rs`, `crates/dirigent-ui/src/act_fork.rs`, `crates/dirigent-ui/style/fork.css`, `docs/user/fork.md`.
- `fork_anchor_for(&[TranscriptItem], index) -> Option<ForkAnchor>`: an agent message with a `TurnEnded` after it gives `AfterReply`; a user message gives `BeforeMessage`; everything else, and an agent message of a running turn, gives none (the button is disabled with "Wait for the reply to finish.").
- `MessageActions`: on hover and focus "Fork from here" (agent messages) and "Edit from here" (user messages); success opens the new session and, for `BeforeMessage`, sets `state.prefill`. `ForkBanner` at the top of a fork: "Forked from “<title>” at this reply" with the tooltip "The agent receives the visible conversation as text with your first message. File changes are not reverted."
Tests (native): `fork_anchor_for` table (finished reply, running reply, user message, tool call, plan, last message without `TurnEnded`), banner text for both kinds, prefill set only for `BeforeMessage`. broken: allow forking a running turn.

## Wave 5

### CV-28 End to end and user documentation (M)
**Needs:** every other task. **Owns:** `Cargo.lock`, `crates/dirigent-fake-agent/Cargo.toml`, `crates/dirigent-fake-agent/tests/e2e_p1.rs`, `crates/dirigent-fake-agent/scenarios/e2e_p1.json`, `docs/user/README.md`.
Assumes P0-T7 has merged (its in-process server harness is reused; if it has not, the task first reuses P0-T7's code from its branch and says so). One test file runs the real server with the ACP driver and the fake agent (scenario `e2e_p1`: capabilities image, embedded context, resume, usage, commands with `compact`, a slow turn on request) over HTTP and WebSocket, in this order, each step asserting what a user sees:
1. Pair; add a project (temp folder); save a run script; run it; output events and exit code 0.
2. Create a session in the project; upload a PNG and a text file; prompt with both; the transcript shows the attachments, the agent's echo shows `image` and `resource` blocks, the image downloads.
3. A second agent without image support: the same prompt answers 422 `unsupported`.
4. Usage appears in the transcript detail; the commands include `compact`; `compact` produces a `Compaction` item and lower usage.
5. Queue two messages during a slow turn: they run in order; a cancel pauses the queue; resume sends the rest.
6. Fork after the first reply: new session; its first prompt reaches the agent with a context block (echo `text,text`).
7. Rename, archive, restore; the activity marks show finished, then are cleared.
8. Change `conversation.queue_pause_after_cancel` through the settings route; all browsers get `SettingsChanged`.
9. Stop the server and start it on the same data directory: sessions, archive flags, project and scripts, settings, usage and the paused queue are intact; a prompt to the closed session resumes it (the agent's `{resumed}` echo reads `resume:<id>`).
10. Delete the session: it is gone after another restart and its attachment files are removed from the data directory.
11. `just bench` runs; event latency and first paint stay within 10 % of `bench/baseline.json` (recorded in the PR, not a test). broken: make the driver drop the resume spec, step 9 fails.
`docs/user/README.md` indexes the user documents written by CV-19 to CV-24 and CV-27 and checks that none is missing. The PR also lists each FEATURES row (CHAT-02 to CHAT-05, SES-01, MA-01, ENG-01, PLAT-06) with the test that shows its "Done when".
