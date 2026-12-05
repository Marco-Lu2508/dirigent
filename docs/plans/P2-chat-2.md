# P2 chat extras, part 2: routes, types, UI, security, budgets, risks

Continues [P2-chat.md](P2-chat.md) (findings and D1-D8). Tasks: [P2-chat-tasks-1.md](P2-chat-tasks-1.md), [P2-chat-tasks-2.md](P2-chat-tasks-2.md).

## 4. Routes

Style of `crates/dirigent-protocol/src/routes.rs`: one `pub const` per route, doc comment names body and response, path
`/api/v1/<path>`. New constants go in `crates/dirigent-protocol/src/routes/chat.rs` (new), appended to `ALL`.

| Const | Method and path | Body | Response |
|---|---|---|---|
| `QUICK_MESSAGES` | GET `quick-messages` | none | `QuickMessageList` |
| `QUICK_MESSAGE_CREATE` | POST `quick-messages` | `QuickMessageDraft` | `QuickMessage` |
| `QUICK_MESSAGE_UPDATE` | PATCH `quick-messages/{id}` | `QuickMessagePatch` | `QuickMessage` |
| `QUICK_MESSAGE_DELETE` | DELETE `quick-messages/{id}` | none | 204 |
| `SESSION_TAGS` | PUT `sessions/{id}/tags` | `TagSet { tags: Vec<String> }` (replaces the set) | `SessionTags` |
| `TAGS_LIST` | GET `tags` | none | `TagCounts` |
| `SESSIONS_BY_TAG` | GET `sessions?tag={tag}` | query param, see section 4.1 | `SessionList` |
| `SESSION_MENTIONS` | GET `sessions/{id}/mentions` | none | `MentionList` |
| `MENTION_CANDIDATES` | GET `sessions/mention-candidates?q={prefix}&limit={n}` | query | `MentionCandidates` |
| `SHARE_CREATE` | POST `sessions/{id}/shares` | `ShareDraft { expires_in_days }` | `ShareCreated { url, token_once, expires_at_ms }` |
| `SHARE_LIST` | GET `sessions/{id}/shares` | none | `ShareList` (no tokens) |
| `SHARE_REVOKE` | DELETE `shares/{id}` | none | 204 |
| `SHARED_VIEW` | GET `share/{token}` | none, unauthenticated | `text/html`, no-store |
| `SESSION_IMPORT` | POST `sessions/import` | multipart, one file, max 64 MiB | `ImportResult { session_id }` |

The existing `SESSION_EXPORT` (`POST sessions/export`) and `EXPORT_DOWNLOAD` stay. `ExportRequest.format` gains `markdown`.

### 4.1 Session filter

`SESSIONS_BY_TAG` uses `tag` plus optional `archived` and `limit` (default 50, max 200). The tag is validated with the
same rule as D2 before the query runs; an invalid tag is 400, not an empty list, so a typo is visible.

## 5. Types

New module `crates/dirigent-types/src/chat_extras.rs`. serde only.

```rust
pub struct QuickMessage { pub id: QuickMessageId, pub title: String, pub body: String, pub shortcut: Option<String>,
                          pub created_at_ms: i64, pub updated_at_ms: i64 }
pub struct QuickMessageDraft { pub title: String, pub body: String, pub shortcut: Option<String> }
pub struct QuickMessagePatch { pub title: Option<String>, pub body: Option<String>, pub shortcut: Option<Option<String>> }
pub struct Tag(String);            // validated: lowercase [a-z0-9_-], 1..=32, constructor returns Result
pub struct SessionTags { pub session: SessionId, pub tags: Vec<Tag> }
pub struct TagCounts { pub counts: Vec<(Tag, u32)> }
pub struct Mention { pub from: SessionId, pub to: SessionId, pub message_seq: u64, pub created_at_ms: i64 }
pub struct ShareDraft { pub expires_in_days: u8 }            // 1..=30, default 7
pub struct ShareCreated { pub id: ShareId, pub url: String, pub token_once: String, pub expires_at_ms: i64 }
pub struct ShareSummary { pub id: ShareId, pub created_at_ms: i64, pub expires_at_ms: i64, pub revoked_at_ms: Option<i64>, pub views: u32 }
pub enum ImportError { NotEnvelope, UnsupportedVersion(u32), LossyFormat(ExportFormat), Malformed { line: usize }, TooLarge }
```

`ExportFormat` (in `extras.rs`) becomes `Html | Jsonl | Markdown`. `ImportError` lives in `dirigent-types` so the UI and CLI can show it.

## 6. Storage

Migration `crates/dirigent-store/migrations/0004_chat.sql` (one file, one migration, never edits 0001-0003):

```sql
CREATE TABLE quick_messages (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, shortcut TEXT UNIQUE,
    created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL);
CREATE TABLE session_tags (session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, tag TEXT NOT NULL,
    PRIMARY KEY (session_id, tag));
CREATE INDEX session_tags_by_tag ON session_tags(tag);
CREATE TABLE session_mentions (id INTEGER PRIMARY KEY, from_session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    to_session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, message_seq INTEGER NOT NULL, created_at_ms INTEGER NOT NULL);
CREATE INDEX session_mentions_to ON session_mentions(to_session);
CREATE TABLE share_links (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    token_hash BLOB NOT NULL UNIQUE, created_at_ms INTEGER NOT NULL, expires_at_ms INTEGER NOT NULL,
    revoked_at_ms INTEGER, views INTEGER NOT NULL DEFAULT 0);
```

Deleting a session deletes its tags, mentions and shares (cascade). A mention whose target is deleted is removed by the
cascade; the message still shows "session removed" from the event text, so no dangling link renders.

## 7. UI (dirigent-ui/src)

- `quick_messages.rs`: list and editor panel in the settings area; `composer.rs` gets a snippet picker on `/` at the start of
  a line and a palette command "Insert quick message" that opens the same picker. Insertion is text only.
- `tag_chips.rs`: chips on the session header and sidebar rows; `sidebar_sessions.rs` gets a tag filter bar fed by `TAGS_LIST`.
- `mention_completion.rs`: typing `@` in `composer_input.rs` opens completion from `MENTION_CANDIDATES` (debounced 150 ms).
  Selection inserts `@s:<8-hex>`; the composer renders it as a chip.
- `share_dialog.rs`: create (shows the URL once with a copy button), list, revoke. The token is never shown after the dialog closes.
- `import_dialog.rs`: file picker, shows `ImportError` text per variant. `act_sessions.rs` holds the dispatch.
- No JavaScript. Copy-to-clipboard uses `web-sys` `Clipboard`, which is in the existing feature set (verify in CX5).

## 8. Security rules

- **Share token.** 32 bytes from the OS CSPRNG (`getrandom`), base64url, compared by hash lookup (SHA-256 of the token,
  indexed), so timing reveals nothing about a valid prefix. Never logged; the request log redacts `/share/*`.
- **Share read scope.** `SHARED_VIEW` renders exactly one session's transcript from the snapshot taken at share time.
  No route under `/share` accepts input, sets a cookie, or reaches the event stream or other sessions. Responses carry
  `Cache-Control: no-store`, the same strict CSP as the app, and `X-Robots-Tag: noindex`.
- **Rate limit.** `SHARED_VIEW` is limited per client IP: 30 requests per minute, bucket uses the server's rate limiter (the existing
  limiter module is not yet identified; CX3 names it before the route is written). A failed token lookup counts double.
- **Revocation.** Revoke is immediate: the lookup filters `revoked_at_ms IS NULL AND expires_at_ms > now`.
- **Snapshot content.** Shared HTML omits tool-call inputs and any path or env text from the store that is marked secret
  by the secrets layer. Redaction is a tested function (CX4), not a regex on output.
- **Import.** A file is read with a 64 MiB cap, parsed line by line with `serde_json`, never executed. Every record is
  checked against the envelope version; unknown fields are ignored, not trusted. Imported text is escaped on every output
  path, and HTML is never used as import input. The import creates a read-only session; no tool or driver is started.
- **Markdown and HTML export.** The HTML page escapes all text, has no script, and uses the strict CSP. Markdown output
  escapes backticks and HTML tags in message text so an export cannot inject markup when opened elsewhere.
- **Snippets and tags.** Snippet bodies are plain text, inserted, never evaluated. Tags are validated against D2 before storage.
- **Audit.** Share create, revoke and import write one audit-log row each (no token, only the share id).

## 9. Budgets (ARCHITECTURE.md section 7) and benchmarks

Budgets come from [../ARCHITECTURE.md](../ARCHITECTURE.md) section 7, measured by `dirigent-bench`; CI fails on a regression above 10 %.
Rows that apply here: search across 100,000 sessions p95 < 50 ms (tag filter and mention search must not regress it);
open a 10 MiB transcript < 300 ms (the export and import paths reuse the transcript model, so they inherit this budget);
keystroke to render in the composer p95 < 8 ms (snippet picker and mention completion must not add work per keystroke);
initial WebAssembly payload < 2 MB compressed (the new UI modules are checked against this in CX11).

Feature-specific targets not in section 7 are proposed, not yet agreed: export or import of a 5,000-message session < 2 s;
`SESSIONS_BY_TAG` p95 < 20 ms at 100,000 sessions. Open question Q4 asks whether these go into section 7.

## 10. Risks

- **Lossy JSONL across agents.** An agent's native record may not carry every field the envelope needs. Mitigation: the
  envelope stores the Dirigent transcript model, not the agent record; the agent record is embedded verbatim as a string
  field for future re-import into that agent.
- **Post-filter tag search under-fills** (D3). Mitigation: the UI shows the returned count and a "load more" control.
- **Mention semantics.** A mention that does not inject context may surprise users who expect the other session to be read.
  Mitigation: the UI label says "linked", and open question Q2 decides whether injection is added later.
- **Share exposure.** A user may share a session that contains secrets they did not notice. Mitigation: the share dialog
  shows the session title and message count before creating, and redaction (section 8) applies.
- **Dependency footprint.** `getrandom` and `sha2` are small; check whether they are already in `Cargo.lock` before adding
  (CX1 step 1).

## 11. Open product questions

See the numbered list at the end of [P2-chat-tasks-2.md](P2-chat-tasks-2.md) (Q1-Q4).
