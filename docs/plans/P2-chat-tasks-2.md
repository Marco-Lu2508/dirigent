# P2 chat extras, tasks part 2: routes, share, UI, budgets

Design: [P2-chat.md](P2-chat.md) (D1-D8), [P2-chat-2.md](P2-chat-2.md) (routes section 4, types section 5, storage section 6, UI section 7, security section 8).
Part 1: [P2-chat-tasks-1.md](P2-chat-tasks-1.md) (CX0-CX7). Rules for every task are there and apply here.

Wave table is at the end. Two tasks of one wave never own the same file.

## CX8 Quick message routes (Haiku; S; wave 5; needs: CX0, CX2)

Creates: `crates/dirigent-protocol/src/routes/chat.rs` is created by CX0; this task only appends constants to it.
`crates/dirigent-server/src/quick_message_routes.rs`, `crates/dirigent-server/tests/acceptance_chat_quick.rs`.
Modifies: `crates/dirigent-protocol/src/routes/chat.rs` (the four `QUICK_MESSAGE*` and `QUICK_MESSAGES` constants only, if CX0 left them out; otherwise no change),
`crates/dirigent-server/src/lib.rs` (`mod quick_message_routes;` and router merge).

Behaviour: GET/POST `quick-messages`, PATCH/DELETE `quick-messages/{id}`. Handlers call CX2 store methods and map `StoreError` to 400 (validation, duplicate shortcut, limit) or 404.
Requests go through the existing guard (`crates/dirigent-server/src/guard.rs`), so authentication and CSRF apply to every mutating method.

Acceptance tests:

1. Setup: authenticated client, empty store. Action: POST a draft with title "Standup", body "Yesterday", shortcut "standup". Expectation: 200 with a `QuickMessage` whose `id` is non-empty; GET returns one item.
2. Action: POST a second draft with shortcut "standup". Expectation: 400; body names the duplicate shortcut; GET still returns one item.
3. Action: PATCH the first item with `{"shortcut": null}`. Expectation: 200; `shortcut` is null; `updated_at_ms` is greater than before.
4. Action: DELETE the item, then GET. Expectation: DELETE returns 204; GET returns an empty list.
5. Action: POST without an authenticated session. Expectation: 401; store unchanged.
6. Action: POST a mutating request without the CSRF token. Expectation: 403.
7. `[M]` Remove the guard layer from the POST route only: test 5 must fail.

## CX9 Tag and mention routes (Haiku; M; wave 5; needs: CX0, CX3, CX4)

Creates: `crates/dirigent-server/src/tag_routes.rs`, `crates/dirigent-server/tests/acceptance_chat_tags.rs`.
Modifies: `crates/dirigent-server/src/lib.rs` (`mod tag_routes;` and router merge). `crates/dirigent-protocol/src/routes/chat.rs` is not touched.

Behaviour: `PUT sessions/{id}/tags` (`TagSet` replaces the set; each string passes `Tag::new`, so an invalid tag is 400 and nothing is written),
`GET tags` (`TagCounts`), `GET sessions?tag=` with `archived` and `limit` (default 50, max 200; section 4.1 of P2-chat-2 governs the validation order),
`GET sessions/{id}/mentions`, `GET sessions/mention-candidates?q=&limit=` (prefix match on session id hex, at least 8 chars of `q` or 400; limit max 20).
Mention candidates never include the caller's own session and never return a session's title or messages, only id, short id and title.
Mention creation is not a route in CX9; it is written by the send path in the existing `crates/dirigent-server/src/ws.rs` only after the user picks a candidate. That send-path change is CX12 and is not part of CX9.

Acceptance tests:

1. Setup: session S with no tags. Action: PUT `["Alpha", "beta"]`. Expectation: 400, because the uppercase tag fails the D2 rule; S has no tags.
2. Action: PUT `["alpha", "beta"]`, then GET `tags`. Expectation: 200; counts include `alpha:1` and `beta:1`.
3. Action: GET `sessions?tag=alpha`. Expectation: 200; S appears once. Action: GET `sessions?tag=ALPHA`. Expectation: 400 (invalid tag is an error, not an empty list).
4. Action: GET `sessions?tag=alpha&limit=500`. Expectation: 400 (limit max 200).
5. Action: GET `sessions/mention-candidates?q=ab`. Expectation: 400 (fewer than 8 chars).
6. Setup: S1 and S2 with 8+ matching id prefix. Action: GET candidates for S1 with that prefix. Expectation: S2 present, S1 absent; no `messages` or `prompt` key anywhere in the JSON.
7. `[M]` Remove the self-exclusion filter from candidates: test 6 must fail.

## CX10 Share routes, ShareLimiter, audit (Sonnet; M; wave 5; needs: CX0, CX4, CX5)

Sonnet because it is the security surface of D5 and a concurrency-shaped limiter (section 8 of P2-chat-2).

Creates: `crates/dirigent-server/src/share_routes.rs`, `crates/dirigent-server/src/share_limiter.rs`, `crates/dirigent-server/tests/acceptance_chat_share.rs`.
Modifies: `crates/dirigent-server/src/lib.rs` (`mod share_routes; mod share_limiter;` and router merge), `crates/dirigent-server/src/logging.rs` or the request-log module that exists at that path (verify in step 1; add `/share/` to the redaction list).

Behaviour:

- `POST sessions/{id}/shares` with `ShareDraft` (1..=30 days, default 7). Generates 32 bytes with `getrandom`, base64url-encodes, stores SHA-256 via CX4 `create_share`, returns `ShareCreated` with `token_once` shown only in this response.
- `GET sessions/{id}/shares` returns `ShareList` without tokens (CX4 `list_shares` already omits the hash).
- `DELETE shares/{id}` sets `revoked_at_ms` (CX4 `revoke`). Idempotent: second revoke returns 204 without changing the timestamp.
- `GET share/{token}` is unauthenticated. It hashes the token, calls `resolve`, and on success renders the snapshot through CX5 `export::html` with redaction. It calls `bump_views`.
  No cookie, no event stream, no other session. Responses carry `Cache-Control: no-store`, the app's strict CSP, and `X-Robots-Tag: noindex`.
- `ShareLimiter` is modelled on `PairLimiter` (`crates/dirigent-server/src/auth.rs:90`, `with_capacity` at `auth.rs:101`): 30 requests per minute per client IP on `GET share/{token}`; a failed lookup costs 2 tokens.
- Audit: create, revoke each write one audit row with the share id only, never the token.

Acceptance tests:

1. Setup: session S with 2 messages. Action: POST shares with `expires_in_days: 7`. Expectation: 200; `token_once` is 43 characters of base64url; `expires_at_ms` is now + 7 days.
2. Action: GET `share/{token_once}`. Expectation: 200; `text/html`; `Cache-Control: no-store`; both message texts present; no `<script`.
3. Action: GET `share/` + 43 random characters. Expectation: 404; the limiter counts this as a failed lookup.
4. Action: DELETE the share, then GET the token. Expectation: 404 (revocation is immediate).
5. Action: POST shares with `expires_in_days: 31`. Expectation: 400.
6. Action: GET `share/{token}` 31 times within one minute from one IP. Expectation: the 31st returns 429.
7. Action: GET `sessions/{id}/shares` and search the body for `token_once`. Expectation: not found.
8. Action: inspect the audit log after create and revoke. Expectation: two rows, each with the share id, and no string equal to the token.
9. `[M]` Make the share resolve ignore `expires_at_ms` in the route: test 5 variant (create with expiry set in the past through the store) must fail.

## CX11 Markdown export and the export route change (Haiku; S; wave 5; needs: CX0, CX5, CX6)

Creates: `crates/dirigent-server/tests/acceptance_chat_export.rs`.
Modifies: `crates/dirigent-server/src/export_routes.rs` (accept `markdown`; route to CX5 renderer for `Markdown` and `Html`; keep `Jsonl` on the driver path),
`crates/dirigent-server/src/exports.rs` (no change to TTL or the 64 MiB cap; the file extension and content type map gains `.md` and `text/markdown`),
`crates/dirigent-types/src/extras.rs` (`ExportFormat::Markdown` variant; this is the only contract touch and it is already in CX0, so this task only verifies it).

Behaviour: `POST sessions/export` with `format: markdown` renders on the server from the stored transcript (D6), never through the driver. `capabilities.export` is not required for Markdown and HTML.
`Jsonl` still needs `capabilities.export` and returns the same error it returns today when the driver lacks it.

Acceptance tests:

1. Setup: session with 3 messages. Action: POST export `format: markdown`; GET the returned URL. Expectation: 200; content type `text/markdown`; every message text appears once, in order.
2. Action: POST export `format: html`. Expectation: 200; `text/html`; no `<script` in the body.
3. Action: POST export `format: jsonl` for a driver without `capabilities.export`. Expectation: the same error as before this change (unchanged behaviour; the test compares against a recorded fixture of the current response).
4. Action: GET the export URL twice. Expectation: second GET returns 404 (single-use token, unchanged).
5. Setup: session whose tool-call input contains `api_key=SECRET-TEST-VALUE`. Action: export markdown. Expectation: the string does not appear in the body.
6. `[M]` Route `Markdown` to the driver path: test 1 must fail (driver path has no transcript for a fixture driver without export).
