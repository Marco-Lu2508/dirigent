# P4 browser tasks, part 2: screencast, takeover, annotations, share, browser UI (PB6-PB11)

Design: [P4-browser.md](P4-browser.md) (D4-D6, D10-D12). Part 1: [tasks-1](P4-browser-tasks-1.md). Next: [tasks-3](P4-browser-tasks-3.md), [tasks-4](P4-browser-tasks-4.md).
Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md) "Rules for every task" apply unchanged.

## PB6 Browser service routes and session guard (Haiku; M; wave 4; needs PB0, PB5)

Creates: `crates/dirigent-server/src/browser/{mod,routes,guard}.rs`, `crates/dirigent-server/tests/browser_routes.rs`.
Modifies: `crates/dirigent-server/src/lib.rs` (mount `browser::routes`), `crates/dirigent-server/src/state.rs` (`browser: Option<Arc<BrowserService>>`,
`None` when Chromium is missing; the routes then return `503 browser_unavailable`), `crates/dirigent-server/Cargo.toml` (`dirigent-browser`).

Behaviour: handlers for `POST /api/v1/browser/tabs` (body `{url}`), `POST /api/v1/browser/tabs/{tab}/action` (body `BrowserAction`),
`POST /api/v1/browser/tabs/{tab}/close`, `POST /api/v1/browser/takeover` (body `{session, on}`). Every state-changing route checks the CSRF token and the paired
session cookie (ARCHITECTURE.md section 6). The `session` of an agent-driven call comes from the agent's session id, never from the request body for
agent calls; the user-driven takeover route requires the paired user session. Errors map `BrowserError` to status: `BlockedUrl` 403, `TakenOver` 409,
`UnknownTab` 404, `TabLimit` 429, `Timeout` 504, others 500 with a generic message and an audit-log entry.

Acceptance tests:

1. Setup: fake CDP (PB2) wired as the browser. `POST tabs {"url":"https://example.com"}` with a valid cookie and CSRF token returns 200 with a `tab` id.
2. Same request without the CSRF header returns 403 and no target is created (`received()` empty).
3. `POST tabs {"url":"http://169.254.169.254/"}` returns 403 `blocked_url`.
4. Without Chromium (`browser: None`) every browser route returns 503 `browser_unavailable`.
5. An unpaired request returns 401.
6. The audit log has one `browser.tab.open` entry per successful open and none for the blocked one.
7. `[M]` skip the CSRF check on `/tabs`: test 2 fails.

Done when: tests pass; `dirigent-server` gates.

## PB7 Screencast fan-out to the paired user (Sonnet; L; wave 4; needs PB1, PB5, PB6)

Creates: `crates/dirigent-browser/src/screencast.rs`, `crates/dirigent-browser/tests/screencast.rs`,
`crates/dirigent-server/src/browser/stream.rs`, `crates/dirigent-server/tests/browser_stream.rs`.
Modifies: `crates/dirigent-browser/src/lib.rs`, `crates/dirigent-server/src/browser/mod.rs`, `crates/dirigent-server/src/ws.rs` (subscription message
`browser.subscribe {tab}` and `browser.unsubscribe {tab}`; the WebSocket hub filters `GlobalEvent::Browser(Frame)` to subscribers only).

Behaviour (D4, D10): `Page.startScreencast` with `format: jpeg`, `quality: 60`, `everyNthFrame` derived from `frame_fps`; each `Page.screencastFrame` is
acked with `Page.screencastFrameAck` after it is queued (back-pressure: a second frame arriving while one is unacked replaces the first; `seq` keeps increasing).
The frame is converted to `BrowserFrame` with `cursor` set from the last `Input.dispatch*` coordinates of PB5. Frames go to the `broadcast` channel of the tab.
The WebSocket hub delivers a frame only to a connection whose paired session is the owner of the tab and that subscribed to that tab. Agents have no
frame route. A subscribing connection from a different paired session, or an unpaired one, receives an error `forbidden`.

Acceptance tests:

1. Fake emits 3 `Page.screencastFrame` events; the service yields 3 `BrowserFrame` with `seq` 1, 2, 3 and each frame was acked (`received()` shows 3 acks).
2. A burst of 20 frames with no consumer keeps at most one queued unacked frame (`seq` gaps allowed, count of delivered frames is < 20).
3. `frame_fps 10` sets `everyNthFrame` to the value asserted in `Page.startScreencast`.
4. Owner connection subscribed to tab A receives frame events; a second paired session with no ownership receives none (WebSocket test client).
5. An unpaired WebSocket subscribe returns `forbidden` and no frame is sent.
6. No HTTP route in `dirigent-server` returns bytes whose content type is `image/jpeg` (test walks the router's route list; the assertion is a list of route
   patterns that contain `frame`, which must be empty).
7. `[M]` deliver frames to all subscribers regardless of owner: test 4 fails.

Done when: tests pass; gates.

## PB8 Takeover and cursor state (Sonnet; M; wave 5; needs PB5, PB7)

Creates: `crates/dirigent-browser/src/control.rs`, `crates/dirigent-browser/tests/control.rs`.
Modifies: `crates/dirigent-browser/src/service.rs` (takeover state, action gate), `crates/dirigent-server/src/browser/routes.rs` (takeover route body checked),
`crates/dirigent-server/src/browser/stream.rs` (user input message `browser.input {tab, action}` accepted only while taken over).

Behaviour (D5, D6): `takeover(session, true)` sets a per-session flag and emits `BrowserEvent::Takeover`. While set, `act` for that session returns
`BrowserError::TakenOver`; the agent's `prompt()` loop receives it as a tool error. Input from the owning user is accepted only while the flag is set and is
forwarded with `act` under the user's identity. `takeover(session, false)` clears the flag and emits the event. The cursor position is the last dispatched
point, and `Takeover` resets it to none. Releasing the takeover does not resume the agent automatically; it resumes on its next call.

Acceptance tests:

1. Setup: session A has an open tab. `takeover(A, true)`; agent `act` returns `TakenOver` and sends no `Input.dispatch*` (`received()`).
2. User input `browser.input` from the owner while taken over is forwarded (one `Input.dispatchMouseEvent` pair).
3. User input while NOT taken over is rejected with `forbidden`.
4. `takeover(A, false)`; the next agent `act` succeeds.
5. A `Takeover { on: true }` event is emitted on the broadcast channel exactly once per transition.
6. The cursor in the next frame after a takeover input is the input coordinates; after `takeover(A, true)` it is `None`.
7. `[M]` skip the flag check in `act`: test 1 fails.

Done when: tests pass; gates.

## PB9 Annotations (Haiku; M; wave 5; needs PB1, PB5)

Creates: `crates/dirigent-browser/src/annotate.rs`, `crates/dirigent-browser/tests/annotate.rs`, `crates/dirigent-server/src/browser/annotations.rs`,
`crates/dirigent-server/tests/browser_annotations.rs`.
Modifies: `crates/dirigent-browser/src/lib.rs`, `crates/dirigent-server/src/browser/mod.rs` (route `POST /api/v1/browser/tabs/{tab}/annotations`,
body `{x, y, w, h, note}`, response `Annotation`), `crates/dirigent-server/src/agent/prompt.rs` (appends the annotations of the session's pending list to the
next prompt as a typed block; the block is built by `dirigent-types`, text escaped).

Behaviour (D11): `annotate` calls `DOM.getNodeForLocation` at the rect's centre, `DOM.describeNode`, computes a selector (id if unique, else tag with
nth-child path, max 512 chars), reads `innerText` through `DOM.getOuterHTML`-free path: `Runtime.callFunctionOn` with a fixed function string that
returns `innerText` truncated to 500 chars. Note max 2,000 chars, control characters rejected. Pending annotations per session are kept in memory, max 50;
they are cleared after the prompt that carried them is sent. The prompt block has the form `Annotation {id}: selector=..., text=..., note=...`; no HTML.

Acceptance tests:

1. Setup: fake returns a node with id `buy-btn` and `innerText` "Buy now". `annotate` returns `Annotation` with `selector "#buy-btn"`, `text "Buy now"`, the note.
2. The next prompt for the session contains that annotation's selector, text and note (agent prompt test in `dirigent-server`).
3. The prompt is cleared after it is sent: a second prompt contains no annotation.
4. A note of 2,001 characters returns 400; a note with a NUL byte returns 400.
5. 51 pending annotations: the 51st returns 429.
6. A `innerText` containing `<script>` is kept as text; the rendered prompt contains `&lt;script&gt;` only in the UI, the agent block carries the raw text unchanged (asserted).
7. `[M]` do not clear pending annotations after the prompt: test 3 fails.

Done when: tests pass; gates.

## PB10 Share page and console errors (Haiku; M; wave 5; needs PB1, PB5, PB6)

Creates: `crates/dirigent-browser/src/share.rs`, `crates/dirigent-browser/tests/share.rs`, `crates/dirigent-server/src/browser/share.rs`,
`crates/dirigent-server/tests/browser_share.rs`.
Modifies: `crates/dirigent-browser/src/lib.rs`, `crates/dirigent-server/src/browser/mod.rs` (route `POST /api/v1/browser/tabs/{tab}/share`, response `PageShare`),
`crates/dirigent-server/src/agent/prompt.rs` (attaches the `PageShare` as a context entry with the same escaping rule as PB9).

Behaviour (D12): `share_page` enables `Runtime` and `Log` events, reads the buffered `Runtime.consoleAPICalled` (type `error`) and `Log.entryAdded`
(level `error`) of the last 200 events of that tab, maps them to `ConsoleError { text, url, line }`, caps at `max_errors`, and captures
`Page.captureSnapshot` (MHTML) when its decoded size is at most 2 MiB; otherwise `snapshot_base64` is `None`. One action, one context entry.

Acceptance tests:

1. Setup: fake emits 3 console errors and 1 info message; `share_page(tab, 10)` returns 3 errors, no info entry.
2. `max_errors 2` keeps the 2 most recent.
3. A snapshot of 2.5 MiB decoded yields `snapshot_base64 None`.
4. The share attaches one context entry to the next prompt of the session (server test).
5. The route returns 403 for a tab of another session.
6. Error text with `<img onerror=...>` is kept as plain text in the entry (the prompt block carries it unchanged; UI escaping is covered by PB11 test 5).
7. `[M]` keep only the first 10 events instead of the last 200: test 1 with 30 errors fails.

Done when: tests pass; gates.

## PB11 Browser UI: viewer, cursor overlay, takeover, annotate, share (Sonnet; L; wave 6; needs PB6-PB10)

Creates: `crates/dirigent-ui/src/browser/{mod,viewer,overlay,toolbar,annotate}.rs`, `crates/dirigent-ui/tests/browser_ui.rs` (wasm-bindgen-test for the pure
functions only), `docs/user/browser.md` (user documentation: enabling Chromium, allow-list, takeover, annotations, share, limits).
Modifies: `crates/dirigent-ui/src/state.rs` (replace `GlobalEvent::Browser(_) => {}` from PB0 with the frame store), `crates/dirigent-ui/src/lib.rs`
(mount the browser pane), `crates/dirigent-ui/src/chat/composer.rs` (annotation chips above the composer).

Behaviour: viewer renders the latest `BrowserFrame` as an `<img>` with a `blob:` URL created from the JPEG bytes (`web-sys` `Blob`, no JS file). Cursor overlay
is a positioned `div` at `cursor` coordinates scaled to the displayed size. Takeover button sends `POST browser/takeover`; while taken over, pointer and key
events on the viewer are sent as `browser.input` (throttled to 30 per second). Annotate mode: drag draws a rect, a note field, submit posts the annotation. Share button
posts `share` and shows the error count. All text is rendered as Leptos text nodes (`{}`), never `inner_html`. The pane is virtualised-free (one tab at a time).
Frames above 1 MiB are dropped in the UI with a notice.

Acceptance tests:

1. Pure function `scale_cursor((x,y), natural, displayed)` maps `(100,50)` on 1000x500 shown at 500x250 to `(50,25)`; zero natural size gives `None`.
2. Injected frame of 3 bytes is ignored and `frame_too_large` is not raised; a frame of 1 MiB + 1 is dropped and the notice is set.
3. Takeover button sends exactly one request; a second click while on sends `takeover on=false`.
4. Input events are throttled: 100 events in one second yield at most 31 `browser.input` messages.
5. A `PageShare` error text `<img src=x onerror=alert(1)>` renders as text: the DOM contains the literal string and no `img` element (wasm-bindgen-test).
6. `cargo check -p dirigent-ui --target wasm32-unknown-unknown` and the initial wasm payload check of ARCHITECTURE.md section 7 (< 2 MB compressed; the bench in PB22 reads it).
7. `[M]` render the error text with `inner_html`: test 5 fails.
8. End-to-end (manual gate, not automated here): an agent fills a scripted form while the user watches; takeover pauses the agent. Recorded in the PR, per FEATURES.md BRW-01.

Done when: tests 1-7 pass; `just fmt-check`; wasm clippy for `dirigent-ui`; `docs/user/browser.md` links resolve (`scripts/check-links` if present, otherwise a manual check).
