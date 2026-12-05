# P2 chat extras: quick messages, tags and mentions, sharing, export

Scope: CHAT-06 (quick messages), SES-04 (tags, `@session` mentions, sharing), SES-05 (export as Markdown, JSONL and HTML
with lossless re-import). Task files: [P2-chat-tasks-1.md](P2-chat-tasks-1.md) (CX0-CX5), [P2-chat-tasks-2.md](P2-chat-tasks-2.md)
(CX6 onwards). Prefix for tasks: `CX`. Branch per task: `feat/CHAT-06-quick-messages`, `feat/SES-04-tags`, `feat/SES-05-export`.

## 1. Findings from the code (main at a067fea)

- `crates/dirigent-types/src/extras.rs:221` defines `ExportFormat { Html, Jsonl }`. There is no Markdown variant and no
  import type.
- `crates/dirigent-drivers/src/command.rs:97` has `Export { format }`, which asks the live driver for the document. It is
  gated by `capabilities.export`. Dirigent does not render or parse any transcript format itself on this path.
- `crates/dirigent-server/src/export_routes.rs` (97 lines): `POST sessions/export` returns a URL; `GET exports/{token}`
  redeems it. Tokens are single-use and compared in constant time (`exports.rs:103 redeem`, a test asserts the helper).
- `crates/dirigent-server/src/exports.rs` (214 lines): `ExportStore` writes files under a root with a TTL (`with_ttl`),
  a 64 MiB cap (`ExportError::TooLarge`), and a sweeper. Export is one-way: no import path exists.
- `crates/dirigent-store/migrations/` holds `0001_initial.sql`, `0002_conversation.sql`, `0003_catalog.sql`. The `sessions`
  table (0001:3) and the event log (`session_events`-like table with `seq` and `payload TEXT`, 0001:17) are the sources an
  import writes into. No tags, quick messages, mentions or share tables exist.
- `crates/dirigent-store/src/sessions.rs` (536 lines): `insert_session`, `rename_session`, `list_sessions_by(archived)`,
  `get_detail`, `apply_detail_events`. Tags will be a new module, not new methods here (the file is near its budget).
- `crates/dirigent-store/src/queue.rs` is the store for queued messages. Quick messages reuse its shape for ids and
  timestamps; they are not queue items.
- `crates/dirigent-history`: `service.rs:177 list`, `:189 search(&SearchQuery)`, `:204 load(&SessionKey)`; the tantivy
  index is in `index/` (`writer.rs put_session`, `query.rs`, `search.rs`). Tag filtering must be added to the index
  schema (`index/schema.rs`, which has a schema version) or applied after the hit list. See D3.
- UI: `crates/dirigent-ui/src/composer.rs`, `composer_input.rs`, `sidebar.rs`, `sidebar_sessions.rs`, `act_sessions.rs` and
  `act_queue.rs` are the places a snippet picker, tag chips and mention completion attach to.
- `crates/dirigent-server/src/fork.rs` (164 lines) and `fork/replay.rs` show how an existing transcript is replayed into a
  new session. Import reuses the same "write history into a new session" step.

## 2. Decisions

- **D1 Quick messages are global, not per project.** Table `quick_messages(id, title, body, shortcut NULL unique, created_at_ms,
  updated_at_ms)`. Limits: title 1..80 chars, body 1..8,000 chars, at most 200 rows. Insertion is a client-side text insert
  in the composer at the cursor; the server sends nothing when a snippet is used. Rejected: putting snippets in settings
  JSON, because it has no id and no update semantics and the settings patch would rewrite all of it.
- **D2 Tags are a normalised table, not a JSON column.** `session_tags(session_id REFERENCES sessions ON DELETE CASCADE,
  tag, PRIMARY KEY(session_id, tag))`, index on `tag`. Tag = lowercase, `[a-z0-9_-]`, 1..32 chars, max 16 per session.
  Rejected: a comma string on `sessions`, which makes "all sessions with tag X" a LIKE scan.
- **D3 Tag filter in search: post-filter on the hit list, no index change in CX.** The hit list is capped at the query limit
  (default 50). Filtering after the search can return fewer rows than the limit. The UI shows the count it actually got.
  The index change (tags stored as a tantivy facet) is listed as a follow-up with a measured trigger: a tag filter is
  applied to more than 100,000 sessions and returns under 50 rows. Rejected for now: a schema bump, because schema
  version changes force a full reindex of every user's history.
- **D4 `@session` mention is a stored link, parsed once on send.** Syntax `@s:<session id prefix, >= 8 hex chars>`, shown in the
  composer as a chip after the user picks it from completion. Table `session_mentions(from_session, to_session, message_seq,
  created_at_ms)`, both ends must exist, `to_session` may be archived. A mention does not inject the other session's
  content into the agent prompt; that would be a cross-session data flow and needs its own decision (open question Q2).
  Rejected: resolving mentions on every render by parsing messages, because it is O(messages) per paint.
- **D5 Sharing for a self-hosted single-user server is a read-only snapshot link with a token.** Share = a frozen HTML
  rendering of the session at share time (not a live view, so no event stream is exposed). Table
  `share_links(token_hash BLOB PRIMARY KEY, session_id, created_at_ms, expires_at_ms, revoked_at_ms NULL, views INTEGER)`.
  Token: 32 random bytes from `getrandom`, base64url, shown once; only SHA-256 is stored. Default expiry 7 days, max 30.
  Revoke sets `revoked_at_ms`. Rejected: live share (exposes the event stream and tool output that the user may not
  want public), and a plain export bundle only (SES-05 already covers it; it does not give the link a reader can open).
- **D6 Export formats.** `ExportFormat` gains `Markdown`. Markdown and HTML are rendered by the server from the stored
  transcript (`dirigent-history` model), never by the driver. JSONL stays the driver's native record for drivers with
  `capabilities.export`, wrapped in a Dirigent envelope (section 5.2) so that re-import knows the source agent. Rejected:
  making the driver render Markdown, because it would fork the output between agents.
- **D7 Re-import is JSONL-envelope only, and creates a new session.** Markdown and HTML are display formats and are
  refused on import with a typed error naming the reason (lossy). Re-import never overwrites an existing session. It
  creates a read-only history session (`origin = imported`) whose events come from the envelope. Resuming it in an agent
  requires the driver's `resume_session` and is out of scope (open question Q3).
- **D8 Lossless means byte-identical records, not identical rendering.** A round trip test asserts that
  `export(jsonl) -> import -> export(jsonl)` gives the same record bytes (after the envelope's own `exported_at` field is
  removed). Markdown and HTML are checked for content (every message text present) but not byte equality.

## 3. Crates and modules

| Change | Crate | Files |
|---|---|---|
| Quick messages store | `dirigent-store` | `src/quick_messages.rs` (new), migration `0004_chat.sql` |
| Tags, mentions, share links store | `dirigent-store` | `src/session_tags.rs`, `src/mentions.rs`, `src/share_links.rs` (new) |
| Markdown and HTML rendering, JSONL envelope, import parser | `dirigent-history` | `src/export/markdown.rs`, `src/export/html.rs`, `src/export/envelope.rs`, `src/export/import.rs` (new), `src/export/mod.rs` |
| Routes and handlers | `dirigent-server` | `src/quick_message_routes.rs`, `src/tag_routes.rs`, `src/share_routes.rs`, `src/import_routes.rs` (new); `src/export_routes.rs`, `src/exports.rs` (modified) |
| Shared contract | `dirigent-types`, `dirigent-protocol` | `src/chat_extras.rs` (new); `extras.rs` (modified for `ExportFormat::Markdown`) |
| UI | `dirigent-ui` | `src/quick_messages.rs`, `src/tag_chips.rs`, `src/mention_completion.rs`, `src/share_dialog.rs`, `src/import_dialog.rs` (new); `src/composer.rs`, `src/sidebar_sessions.rs`, `src/act_sessions.rs`, `src/command_palette` (modified) |

No new crate is proposed. No new dependency is proposed except `getrandom` and `sha2`; both are MIT/Apache-2.0 and must be
checked in `Cargo.toml` first (see the task file for the check). Markdown rendering reuses the existing `pulldown-cmark`
use in the UI if it is already there; otherwise the Markdown exporter writes plain text (no parser needed to write Markdown).
