# Phase 1 plan: shared readers and history parser tasks for SQLite and binary stores

Part of the [history plan](P1-history.md). The [parser rules and common tests C1 to C8](P1-history-parsers.md#rules-for-every-parser-task)
apply to H15 to H18. Codeg references are to `/opt/data/projects/reference/codeg/src-tauri/src/parsers/<file>.rs` at
Codeg 0.50.1 (commit `c38fc4d`).

Rules for database stores, in addition:

- Open databases only through H1's `sqlite::open_read_only`; never write, never run migrations, never `VACUUM`,
  never hold a transaction longer than one query, and tolerate missing tables and columns (an older or newer agent
  version) by checking `sqlite::columns` first: a missing column reads as absent data, a missing table as "no
  sessions".
- A database is one shared file, so `locate` returns `None` (every change rescans) and `scan` is a single cheap query
  returning one `ScanEntry` per conversation with `SourceLocation { path: db, entry: Some(id) }` and
  `SourceStamp { len: message count, modified_ms: newest change }`.
- SQLite fixtures are built at test time by a helper in `tests/support/` that creates the schema and inserts
  hand-written rows (reviewable code); binary fixture files are not committed. Protobuf payloads in fixtures are
  encoded by a small test encoder written next to H1's reader.

## H1 Shared readers (`sqlite.rs`, `proto.rs`; size S)

- `sqlite::open_read_only(path) -> Result<rusqlite::Connection, HistoryError>`: URI `file:<path>?mode=ro` with
  `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX`, `busy_timeout` 2 s, `PRAGMA query_only = 1`. When
  opening or the first read fails because the directory is read-only (a read-only Docker mount of a WAL database),
  retry once with `immutable=1` and log that the data may be stale. Error mapping into `HistoryError::Io` with the
  path.
- `sqlite::columns(&conn, table) -> Option<HashSet<String>>` (None when the table is missing), and
  `sqlite::database_stamp(path) -> Option<SourceStamp>` combining the file with its `-wal` file (sum of lengths,
  newest mtime), because writes in WAL mode leave the main file's mtime untouched until a checkpoint.
- `proto::Reader<'a>` over `&'a [u8]`: `next_field() -> Option<Result<(u32, Value<'a>), ProtoError>>` with
  `Value::{Varint(u64), Fixed64(u64), Bytes(&'a [u8]), Fixed32(u32)}`; groups and malformed input are errors, never
  panics; helpers `first_bytes`, `all_bytes`, `first_str` (UTF-8 checked), `first_varint`. Port from cursor.rs
  519-700; Antigravity's prost structs (antigravity.rs 400-1019) are read through the same reader by field number.
- `rusqlite` is already a workspace dependency (bundled); no other dependency.
- **Tests:** 1 a WAL database in a directory made read-only opens and reads; 2 a missing table yields `None` columns;
  3 the stamp changes when only the `-wal` file grows; 4 hand-encoded messages (nested, repeated, every wire type)
  decode to the expected fields; 5 every prefix and 10,000 pseudo-random byte strings decode or fail without
  panicking; 6 a varint longer than 10 bytes is an error.

## H15 OpenCode (`opencode`, size L, after H1)

- **Store:** `$XDG_DATA_HOME/opencode/opencode.db` or `~/.local/share/opencode/opencode.db`; `OPENCODE_DB` names
  another file (relative to the data dir, absolute allowed, `:memory:` means none) (opencode.rs 1079-1160).
- **Format:** tables `session` (id, directory, parent id, title, created and updated times), `message` (JSON `data`:
  role, model and provider ids, times, tokens with input, output, reasoning and cache read and write, error) and
  `part` (JSON `data` of type `text`, `reasoning`, `tool` with `state { status, input, output, error, title }`,
  `file`, `step-start`, `step-finish`, `patch`, `compaction`). Codeg also merges copies of a session found in the
  older JSON storage (`session_stores` 1160-1264); port that only if the fixtures show it is needed, and say so.
- **Port:** summary rows 101-190, transcript 217-318, messages 352-509, parts 541-860, the newer message shape
  861-1058, summary SQL 1281-1405, title 1452, tool normalisation 1698-1934, errors and compaction 1935-2160, usage
  2299-2349.
- **Fixtures:** a database with a root session (text, reasoning, an edit tool part with a diff, a bash part, a
  compaction part) and a sub-agent session whose `parent_id` points at it; a database lacking the `part` table.
- **Tests:** C1 to C8, plus 9 the sub-agent's `parent`; 10 a missing `part` table lists sessions without tools;
  11 `OPENCODE_DB` relative, absolute and `:memory:`; 12 a tool part in state `error` fails its call; 13 usage sums
  every assistant message's tokens.

## H16 Hermes Agent (`hermes`, size M, after H1)

- **Store:** `$HERMES_HOME` (trimmed, used verbatim) or `~/.hermes`, then `state.db` (hermes.rs 566-632). The machine
  this plan was written on runs Hermes: tests must never open the real `~/.hermes`.
- **Format:** tables `sessions` (id, source, model, model_config JSON with `cwd`, title, parent_session_id,
  started_at and ended_at in epoch seconds, token columns, archived) and `messages` (session_id, role, content,
  tool_call_id, tool_calls JSON, tool_name, timestamp, reasoning, reasoning_content, active). Rows with
  `active = 0` and `role = 'system'` are skipped; `content` may be `\0json:` followed by an OpenAI content-part array
  (`decode_hermes_content` 742-785); archived sessions are not listed.
- **Port:** listing 103-196, transcript 197-370, stats and lineage usage 371-533, summary row 633-677, content parts
  786-876, tool calls 877-909 (arguments as a JSON string or an object).
- **Mapping:** assistant `reasoning` or `reasoning_content` is a thought; `tool_calls` are tool calls; `tool` rows
  update the call named by `tool_call_id`; `updated_at` is the newest active non-system message time, else
  `ended_at`. Coordinate with the Hermes plan (P1-A3), which may own this task (open question 3).
- **Fixtures:** a database with two sessions (one a delegate child via `parent_session_id`), an inactive message, a
  system message, a `\0json:` content array with an image part, a tool call with its result, an archived session.
- **Tests:** C1 to C8, plus 9 inactive and system rows are absent; 10 the archived session is not listed; 11 the
  child's `parent`; 12 the image part becomes `[image]`; 13 epoch-second timestamps become milliseconds.

## H17 Cursor (`cursor`, size L, after H1)

- **Store:** `CURSOR_CONFIG_DIR`, else `$XDG_CONFIG_HOME/cursor`, else `~/.cursor` (cursor.rs 27-53), then
  `chats/<md5 of cwd>/<chat id>/store.db` and `acp-sessions/<id>/{meta.json, store.db}` (54-95).
- **Format:** each `store.db` has `blobs(id, data)` and `meta(key, value)`; `meta` key `0` is hex-encoded JSON
  (`agentId`, `latestRootBlobId`, `name`, `createdAt`, `mode`, `lastUsedModel`, sub-agent info). Blobs form a DAG of
  protobuf messages from the root to turns and steps (user messages, assistant text, thinking, tool calls with
  results).
- **Port:** summary and detail 141-300, store and meta 370-476, blobs 477-518, value maps 672-772, workspace path
  773-787, state 788-851, user messages 852-924, turns 925-1148, steps 1337-1480, tool calls 1481-1864.
- **Location and stamp:** one database per conversation, so the location is the `store.db` file and
  `database_stamp` its stamp; `locate` maps a changed `store.db` or `meta.json` to it.
- **Fixtures:** two stores built at test time: a chat with a user turn, thinking, an edit tool call and an answer;
  an ACP session with `meta.json` giving the cwd; a store whose root blob is missing.
- **Tests:** C1 to C8, plus 9 the ACP session's cwd from `meta.json`; 10 a missing root blob gives an empty session,
  not an error; 11 a blob cycle terminates (visited set); 12 the model from `lastUsedModel`.

## H18 Antigravity (`antigravity`, size L, after H1)

- **Store:** `$GEMINI_HOME` (`~` expanded; it names the `.gemini` directory itself) or `~/.gemini`, then
  `antigravity-cli/conversations/<id>.db` with titles, workspaces and step counts in
  `antigravity-cli/conversation_summaries.db`; legacy `antigravity-acp/conversations/<id>.db` with a `<id>.meta`
  JSON sidecar (cwd, mode). A zero-byte database is a conversation that has not started (antigravity.rs 1-193).
- **Format:** `steps(idx, step_payload)` rows; each payload is a protobuf `gemini_coder.Step` (user input, planner
  response with text and thinking, tool calls and their outcomes, errors). Decode it with H1's reader by field
  number, following Codeg's prost definitions (400-1019).
- **Port:** list and get 1168-1288, trajectory and steps 1289-1556, cwd 1557-1680, step projection 1774-2084, tool
  and text helpers 2140-2518.
- **Fixtures:** a conversation database with five steps (prompt, thinking and text, a command tool call with output,
  a failed edit, a final answer), a summaries database naming its title and workspace, a legacy database with a
  sidecar, and an empty file.
- **Tests:** C1 to C8, plus 9 the title and cwd from the summaries database; 10 the legacy sidecar's cwd; 11 the
  empty file is listed as empty, not failed; 12 an unknown step field number is ignored.
