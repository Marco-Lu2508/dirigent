# P2 chat extras, tasks part 1: contract, storage, renderers, envelope

Design: [P2-chat.md](P2-chat.md) (D1-D8, findings), [P2-chat-2.md](P2-chat-2.md) (routes, types, storage, UI, security).
Part 2: [P2-chat-tasks-2.md](P2-chat-tasks-2.md) (CX6-CX13, routes, UI, tests, table, open questions).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and `/opt/data/projects/BUILDER-BRIEF.md`. Branch per feature, Conventional Commit naming the task,
  for example `feat(chat): quick message store (CX2)`.
- Tests never use the network or the user's git configuration. Fixtures are written by the test, never copied from a user's session.
- Source files under 300 lines, one write call under 200 lines, no `unwrap`/`expect` outside tests, every public item documented.
- Models: Haiku unless marked Sonnet. Sizes: S up to 300 changed lines, M up to 700, L up to 1,200; none exceeds 1,500.
- A task that needs a file it does not own stops and reports; it never edits it.
- Each acceptance test names setup, action and exact expectation. `[M]` marks the one mutation check: the builder applies the stated break once,
  sees the test fail, restores, and says so in the final answer.

## CX0 Contract additions (Sonnet; L; wave 0; needs: none)

Creates: `crates/dirigent-types/src/chat_extras.rs`, `crates/dirigent-types/tests/cx_contract.rs`, `crates/dirigent-protocol/src/routes/chat.rs`,
`crates/dirigent-protocol/src/api/chat.rs`, `crates/dirigent-types/tests/golden_chat/*.json` (one per type in test 2).
Modifies: `crates/dirigent-types/src/{lib,extras}.rs` (`ExportFormat::Markdown` appended after `Jsonl`; `ImportError` re-exported),
`crates/dirigent-protocol/src/{routes,api}.rs` (`pub mod chat;`, `ALL` extended, length assertion updated), `docs/ARCHITECTURE.md` (no change; section 4 event rows are not touched).

Behaviour: implement the types of [P2-chat-2.md](P2-chat-2.md) section 5 exactly (all serde attributes as written), the 14 route constants of section 4
with a doc comment each, `Tag::new` validation (D2: lowercase `[a-z0-9_-]`, 1..=32), `ShareDraft::expires_in_days` validation (1..=30).

Acceptance tests:

1. Every type of section 5 round-trips through `serde_json` (`cx_contract.rs`, one `round_trip` call per type).
2. Golden files exist for `QuickMessage`, `QuickMessagePatch` (with `shortcut: Some(None)`), `SessionTags`, `TagCounts`, `Mention`, `ShareCreated`,
   `ImportError` (every variant), `ExportFormat` (every variant). The serialized bytes equal the file byte for byte.
3. `Tag::new("Good-1")` returns `Err`; `Tag::new("good_1")` returns `Ok`; `Tag::new("")` and a 33-character tag return `Err`.
4. `ShareDraft { expires_in_days: 0 }` and `31` fail validation; `1` and `30` pass; a missing value defaults to 7.
5. `ALL` in `routes/chat.rs` contains 14 entries and every entry starts with `/api/v1/`.
6. `[M]` Change `Tag::new` to accept uppercase: test 3 must fail.

## CX1 Migration 0004 and store module skeleton (Haiku; S; wave 1; needs: CX0)

Creates: `crates/dirigent-store/migrations/0004_chat.sql` (text exactly as in [P2-chat-2.md](P2-chat-2.md) section 6), `crates/dirigent-store/src/chat.rs`
(module root, `pub mod quick_messages; pub mod session_tags; pub mod mentions; pub mod share_links;` declared in the next tasks).
Modifies: `crates/dirigent-store/src/lib.rs` (`mod chat;`), `crates/dirigent-store/src/migrations.rs` (register 0004).

Behaviour: the migration runs once on a fresh database and once on a database at 0003. No existing migration file changes.

Acceptance tests:

1. Setup: an empty database in the scratch directory. Action: open the store. Expectation: schema version is 4; `quick_messages`, `session_tags`,
   `session_mentions`, `share_links` exist; `session_tags_by_tag` index exists.
2. Setup: a database created by migrations 0001-0003 with one session row. Action: open the store. Expectation: the session row survives; schema version 4.
3. Setup: a session. Action: delete the session. Expectation: no rows remain in `session_tags`, `session_mentions`, `share_links` for it (cascade).
4. Action: open the store twice. Expectation: second open is a no-op; no error.
5. `[M]` Remove `ON DELETE CASCADE` from `session_tags`: test 3 must fail.

## CX2 Quick message store (Haiku; S; wave 2; needs: CX1)

Creates: `crates/dirigent-store/src/chat/quick_messages.rs` (note: `chat.rs` declares it; the directory `chat/` holds submodules), `crates/dirigent-store/tests/quick_messages.rs`.
Modifies: `crates/dirigent-store/src/chat.rs` (`pub mod quick_messages;` line only).

Behaviour: `create`, `update`, `delete`, `list` (ordered by `title` ascending, case-insensitive). D1 limits: title 1..80 chars, body 1..8,000,
at most 200 rows, shortcut unique when set and matching `[a-z0-9-]{1,16}`. `prepare_cached` statements.

Acceptance tests:

1. Create a message with title "Standup", body "Yesterday I…", shortcut "standup". Expectation: `list` returns it with equal timestamps.
2. Create a second message with shortcut "standup". Expectation: `StoreError` naming a duplicate shortcut; table still has one row.
3. Create 200 messages, then one more. Expectation: the 201st fails with a "limit reached" error.
4. Update with `shortcut: Some(None)`. Expectation: shortcut is cleared; `updated_at_ms` advances.
5. Body of 8,001 characters. Expectation: rejected; no row written.
6. `[M]` Drop the 200-row check: test 3 must fail.

## CX3 Tag store (Haiku; S; wave 2; needs: CX1)

Creates: `crates/dirigent-store/src/chat/session_tags.rs`, `crates/dirigent-store/tests/session_tags.rs`.
Modifies: `crates/dirigent-store/src/chat.rs` (`pub mod session_tags;` only).

Behaviour: `set_tags(session, &[Tag])` replaces the set in one transaction (max 16 tags, else error); `tags_of(session)`;
`counts()` returns `TagCounts`; `sessions_with_tag(tag, archived, limit)` with `limit` max 200. The tag comes in as a validated `Tag`, so SQL never receives raw input.

Acceptance tests:

1. Set `["alpha", "beta"]` on session S, then `["beta"]`. Expectation: `tags_of(S)` is `["beta"]`.
2. Set 17 tags. Expectation: error; previous set unchanged (transaction rolled back).
3. Three sessions, two tagged `alpha`, one archived. `sessions_with_tag("alpha", false, 50)` returns two; with `archived = true` returns the archived one.
4. 100,000 synthetic sessions with tags, `sessions_with_tag` p95 under 20 ms on the reference host (this is a bench target; the unit test only checks correctness on 1,000 rows).
5. `[M]` Replace the transaction with two statements and force the second to fail: test 2 must show a partial write.

## CX4 Mention and share-link store (Haiku; M; wave 2; needs: CX1)

Creates: `crates/dirigent-store/src/chat/mentions.rs`, `crates/dirigent-store/src/chat/share_links.rs`, `crates/dirigent-store/tests/mentions_shares.rs`.
Modifies: `crates/dirigent-store/src/chat.rs` (two `pub mod` lines only).

Behaviour: mentions: `add_mention(from, to, seq)` refuses when `from == to` or either session does not exist; `mentions_into(to)`.
Share links: `create_share(session, expires_at_ms, token_hash)` stores only the hash; `resolve(token_hash, now_ms)` returns the session only when
`revoked_at_ms IS NULL AND expires_at_ms > now_ms`; `revoke(id, now_ms)`; `bump_views(id)`; `list_shares(session)` returns no hash.

Acceptance tests:

1. Mention from S1 to S2. Expectation: `mentions_into(S2)` has one row; mention S1 to S1 is rejected.
2. Create a share with expiry 1,000 ms. `resolve` at 999 returns the session; at 1,000 returns `None`.
3. Revoke, then `resolve` immediately. Expectation: `None`.
4. Store a share. Inspect the raw table: `token_hash` is the 32-byte value passed in; no column holds the plain token (check by querying every TEXT column for the test token string: no match).
5. `list_shares` output has no field carrying the hash. Expectation: the returned struct has no `token_hash` member (compile-time check plus a serialized JSON test).
6. `[M]` Make `resolve` ignore `revoked_at_ms`: test 3 must fail.

## CX5 Markdown and HTML renderers (Haiku; M; wave 3; needs: CX0)

Creates: `crates/dirigent-history/src/export/mod.rs`, `export/markdown.rs`, `export/html.rs`, `crates/dirigent-history/tests/export_render.rs`,
`crates/dirigent-history/tests/fixtures/export/*.txt` (synthetic transcripts written in the test, one per case below).
Modifies: `crates/dirigent-history/src/lib.rs` (`pub mod export;`).

Behaviour: input is the `dirigent-history` `Transcript` model (read-only, no driver call). Markdown: a heading with the session title, one section per
message with role heading, tool-call cards as fenced blocks with the tool name, no tool inputs (see [P2-chat-2.md](P2-chat-2.md) section 8 redaction).
Escaping: backticks and `<`/`>` in message text are escaped. HTML: one self-contained page, all text escaped, inline CSS only, no script,
`Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'` as a meta tag.

Acceptance tests:

1. Transcript with 3 messages (user, assistant, tool call). Markdown output contains each message text once, in order.
2. Message text `<script>alert(1)</script>`. HTML output contains `&lt;script&gt;` and no `<script`.
3. Message text containing a backtick run. Markdown output escapes it; a Markdown parse (pulldown-cmark, already in workspace) of the output yields no raw HTML node.
4. Tool-call input containing `api_key=SECRET-TEST-VALUE`. Neither output contains the string.
5. Empty transcript. Both render a valid document with the title only.
6. `[M]` Remove the HTML escape call: test 2 must fail.

## CX6 Envelope writer and reader (Sonnet; M; wave 3; needs: CX0)

Creates: `crates/dirigent-history/src/export/envelope.rs`, `crates/dirigent-history/tests/export_envelope.rs`.
Modifies: `crates/dirigent-history/src/export/mod.rs` (`pub mod envelope;`).

Behaviour (D6, D7, D8): JSONL, one JSON object per line. Line 1 is the header `{"dirigent_export":1,"source_agent":...,"title":...,"exported_at":...}`.
Each following line is one transcript record (`seq`, `kind`, payload). The agent's native record, when the driver supplies it, is embedded verbatim
as a string in `native`. The reader streams line by line, enforces the 64 MiB cap, and returns `ImportError` variants from CX0.
Sonnet because it is the byte-identity contract (D8).

Acceptance tests:

1. Write a 3-record transcript; read it back. Expectation: equal `Transcript` values.
2. Round trip: export bytes A; import; export bytes B. Expectation: A and B equal after the header's `exported_at` line is removed.
3. A file whose first line lacks `dirigent_export` returns `ImportError::NotEnvelope`.
4. Header `"dirigent_export":2`. Expectation: `UnsupportedVersion(2)`.
5. Line 4 is `{bad json`. Expectation: `Malformed { line: 4 }`.
6. Unknown field `"x":1` on a record. Expectation: read succeeds, field ignored.
7. 64 MiB + 1 byte input. Expectation: `TooLarge` before any parse.
8. `[M]` Drop the `exported_at` removal in the test helper: test 2 must fail (this shows the field is really volatile).

## CX7 Import writes a read-only session (Haiku; M; wave 4; needs: CX6, CX1)

Creates: `crates/dirigent-history/src/export/import.rs`, `crates/dirigent-server/src/import_routes.rs`, `crates/dirigent-server/tests/acceptance_chat_import.rs`.
Modifies: `crates/dirigent-server/src/lib.rs` or the module root where route modules are registered (`mod import_routes;` plus router merge).

Behaviour: `SESSION_IMPORT` accepts one multipart file (cap 64 MiB), reads it through CX6, creates a session with `origin = imported`, writes the
events through `apply_detail_events`, and returns `ImportResult { session_id }`. It never starts a driver and never overwrites a session.
Markdown and HTML inputs return `ImportError::LossyFormat`.

Acceptance tests:

1. Setup: an exported JSONL file from a fixture session. Action: POST it. Expectation: 200; the new session lists with `origin = imported`; the event count equals the source.
2. Setup: a Markdown file. Action: POST it. Expectation: 400 with `LossyFormat(Markdown)`; no session created.
3. Action: POST the same JSONL twice. Expectation: two sessions with different ids; the first is unchanged.
4. Action: POST as unauthenticated. Expectation: 401; no session.
5. Action: POST without a CSRF token. Expectation: 403.
6. `[M]` Skip the CSRF check in the route: test 5 must fail.
