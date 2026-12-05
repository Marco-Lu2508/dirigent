# P4 browser tasks, part 3: canvas, capabilities, MCP (PB12-PB17)

Design: [P4-browser.md](P4-browser.md) (D13 board, D14 capabilities, D15-D16 MCP). Previous: [tasks-1](P4-browser-tasks-1.md), [tasks-2](P4-browser-tasks-2.md).
Next: [tasks-4](P4-browser-tasks-4.md) (PB18-PB22, skill packs and generative UI, task table, waves, file ownership).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the builder brief (`/opt/data/projects/BUILDER-BRIEF.md`): environment prefix, batch mode,
  scratch directory `/opt/data/cache/scratch/<task-id>/`, mutation runs, gates. Branch `feat/<ENG-or-CANVAS-or-CAP>-<n>-<slug>`,
  Conventional Commit naming the task, for example `feat(canvas): board store (PB12)`.
- Contract names are those of [P4-browser-tasks-1.md](P4-browser-tasks-1.md). Shared crates (`dirigent-types`, `dirigent-protocol`,
  `dirigent-store` schema) change only in PB0. A task that needs another file stops and reports.
- Tests never use the network, the user's home, or real agent CLIs: CLI inventory and MCP config are read from fixture directories
  passed by the test (`HOME` and `DIRIGENT_HOME` set to a temp dir, `PATH` restricted to fake binaries in the scratch directory).
- Each acceptance test names setup, action and exact expectation. **Mutation test:** `[M]` states the deliberate break; the builder
  applies it once, sees the test fail, restores, and says so in the final answer.
- Source files under 300 lines, one write call under 150 lines, no `unwrap`/`expect` outside tests, every public item documented.
- Models: Haiku unless the task says Sonnet. Sizes: S up to 300 changed lines, M up to 700, L up to 1,200; none exceeds 1,500.

## PB12 Board store and item model (Haiku; M; wave 2; needs PB0)

Creates: `crates/dirigent-store/src/canvas.rs`, `crates/dirigent-store/tests/canvas_store.rs`.
Modifies: `crates/dirigent-store/src/lib.rs` (one `pub mod canvas;` line and re-export). The tables `canvas_boards` and `canvas_items`
already exist from PB0; this task does not change the schema.

Behaviour: `CanvasStore` (SQLite, same connection pool as the rest of `dirigent-store`) exposes `create_board(name) -> BoardId`,
`list_boards()`, `add_item(board, CanvasItem) -> Result<(), CanvasError>`, `move_item(board, id, x, y)`, `remove_item(board, id)`,
`items(board) -> Vec<CanvasItem>` ordered by `z, id`. `add_item` rejects the 201st item on a board with `CanvasError::BoardFull`
(cap 200, D13). Coordinates are finite `f64`; NaN or infinite values return `CanvasError::BadCoordinate`. Item `ref_id` must be a
non-empty string of at most 128 bytes.

Acceptance tests:

1. Setup: fresh in-memory store. Action: create a board, add 200 items, `items(board).len()`. Expectation: 200.
2. Action: add the 201st item. Expectation: `CanvasError::BoardFull`, count stays 200.
3. Action: `move_item` to `(f64::NAN, 0.0)`. Expectation: `BadCoordinate`, stored position unchanged.
4. Action: add items with `z` values 3, 1, 2. Expectation: `items` returns z order 1, 2, 3.
5. Action: `remove_item` of an unknown id. Expectation: `Ok(())` and no change (idempotent).
6. Action: reopen the database file after the adds. Expectation: items and positions identical.
7. `[M]` change the cap check from `>= 200` to `> 200`: test 2 fails.

Done when: tests 1-7 pass; `cargo test -p dirigent-store canvas`; `just fmt-check`.

## PB13 Board routes and events (Haiku; M; wave 3; needs PB12, PB0)

Creates: `crates/dirigent-server/src/routes/canvas.rs`, `crates/dirigent-server/tests/canvas_routes.rs`.
Modifies: `crates/dirigent-server/src/routes/mod.rs` (mount the canvas router), `crates/dirigent-server/src/events.rs` (publish
`GlobalEvent::Canvas` on every change; the enum arm was added in PB0).

Behaviour: routes from `routes/p4.rs` of PB0 (`GET/POST /api/v1/canvas/boards`, `GET /api/v1/canvas/boards/{id}/items`,
`POST /api/v1/canvas/boards/{id}/items`, `PATCH /api/v1/canvas/boards/{id}/items/{item}` for move,
`DELETE /api/v1/canvas/boards/{id}/items/{item}`). Every mutating route requires the paired session and a CSRF token (same guard as
the other mutating routes; no new auth path). A move publishes `CanvasEvent::Moved`; an add publishes `Added`; a remove publishes `Removed`.
Errors map to HTTP 409 for `BoardFull`, 422 for `BadCoordinate`, 404 for unknown board.

Acceptance tests:

1. Setup: paired session. Action: `POST` a board, `POST` an item. Expectation: 201 and 201; `GET items` returns one item.
2. Action: `POST` an item without CSRF token. Expectation: 403, store unchanged.
3. Action: `PATCH` move to `x: 1e400` (JSON cannot carry it; send `"x": "NaN"`). Expectation: 422.
4. Action: subscribe to the WebSocket, then move an item. Expectation: exactly one `GlobalEvent::Canvas(Moved{..})` frame with the new coordinates.
5. Action: add 201 items through the route. Expectation: the 201st returns 409.
6. `[M]` drop the CSRF check on `DELETE`: test 2 variant for delete fails.

Done when: tests 1-6 pass; `cargo test -p dirigent-server canvas`; `docs/user/canvas.md` is created in PB22 (not here).

## PB14 Board UI: pan, zoom, culling (Sonnet; L; wave 4; needs PB12, PB13)

Creates: `crates/dirigent-ui/src/canvas/{mod,layer,item,camera,cull}.rs`, `crates/dirigent-ui/tests/canvas_ui.rs` (wasm-bindgen-test for the
pure functions only), `crates/dirigent-ui/tests/canvas_bench.rs` (native, measures the cull and transform functions with 200 items).
Modifies: `crates/dirigent-ui/src/lib.rs` (mount the canvas pane), `crates/dirigent-ui/src/state.rs` (replace `GlobalEvent::Canvas(_) => {}`
from PB0 with the board store update).

Behaviour: one layer `div` holds all visible items, transformed with a single CSS `transform: translate(x,y) scale(s)` (D13). `camera.rs`
holds `Camera { tx, ty, scale }` with `scale` clamped to `[0.1, 4.0]`; zoom keeps the point under the pointer fixed. `cull.rs` returns
only items whose rectangle intersects the viewport plus a 128 px margin. Items are `div`s with text nodes only; `kind` selects an icon
class, no `inner_html`. Pan uses pointer events on the background, not on items. Only the layer's `transform` changes on pan (no
re-layout of items).

Sizes: `chat` and `file` items show a title; `terminal` shows the session name; `note` shows text as a text node. Text is escaped by Leptos.

Acceptance tests:

1. Pure: `clamp_scale(0.01) == 0.1`, `clamp_scale(9.0) == 4.0`, `clamp_scale(f64::NAN)` returns `1.0`.
2. Pure: zoom at pointer `(300, 200)` from scale 1 to 2 keeps the world point under the pointer at the same screen position (error < 1e-9).
3. Pure: `cull` on 200 items spread over 10,000 x 10,000 world units with a 800 x 600 viewport returns only items whose rectangle intersects the viewport plus margin; an item at `(-5000, -5000)` is not returned.
4. Bench (native, `canvas_bench.rs`): 200 items, 1,000 pan steps, each step culls and computes the transform. Expectation: p95 step time under 4 ms on the CI runner (16.7 ms frame budget minus render), recorded in the PR; the browser fps check is the PB22 manual gate.
5. Injected item with title `<img src=x onerror=alert(1)>`: the DOM contains the literal string and no `img` element (wasm-bindgen-test).
6. `cargo check -p dirigent-ui --target wasm32-unknown-unknown` succeeds; the wasm size budget of ARCHITECTURE.md section 7 still holds (checked in PB22).
7. `[M]` replace the margin-based cull with no cull: test 3 fails.

Done when: tests 1-7 pass; `just fmt-check`; wasm clippy for `dirigent-ui`.

## PB15 Capability inventory: per-agent CLI probes (Sonnet; L; wave 2; needs PB0)

Creates: `crates/dirigent-drivers/src/capabilities/{mod,probe,parse_hermes,parse_pi,parse_acp,cache}.rs`,
`crates/dirigent-drivers/tests/capabilities.rs`, `crates/dirigent-drivers/tests/fixtures/capabilities/{hermes,pi,acp}/*.txt`.
Modifies: `crates/dirigent-drivers/src/lib.rs` (one `pub mod capabilities;` line).

Behaviour: `CapabilityProbe` runs each agent's own listing command through the driver process rules (no `DIRIGENT_*` env inheritance,
unprivileged user, timeout 10 s, stdout cap 1 MiB). Listing commands per agent (D14): Hermes `hermes skills list`, Pi `pi list`, ACP
agents: the capabilities advertised in `session/new` metadata (no extra process). The output parser turns each agent's text into
`Capability { kind, name, version, source, enabled }`. `cache.rs` keeps the snapshot for 60 seconds and invalidates on demand.
The probe never executes a binary outside the agent's configured command path.

Acceptance tests:

1. Parse `tests/fixtures/capabilities/hermes/list.txt` (captured from the real CLI on a pinned version, recorded in the fixture README):
   the parser returns the same names, count and enabled flags as the table in the fixture. "Same inventory as the agent's own CLI" is
   checked by comparing the parser output with the CLI's table rows (CAP-01).
2. Same for `pi/list.txt`.
3. Setup: fake `hermes` binary on the scratch `PATH` that sleeps 30 s. Action: probe. Expectation: `Timeout` after 10 s, no zombie process.
4. Setup: `DIRIGENT_TOKEN=x` in the server environment. Action: run the fake binary that prints its environment. Expectation: the
   output contains no `DIRIGENT_` key.
5. Action: two probes within 60 s. Expectation: the binary ran once (counter file); after `refresh()` it runs again.
6. Stdout of 2 MiB from the fake binary. Expectation: `OutputTooLarge`, no partial inventory returned.
7. `[M]` skip the env filter: test 4 fails.

Done when: tests 1-7 pass; `cargo test -p dirigent-drivers capabilities`; no real agent CLI is needed for the tests.

## PB16 Capabilities page: server route and UI (Sonnet; L; wave 4; needs PB15, PB0)

Creates: `crates/dirigent-server/src/routes/capabilities.rs`, `crates/dirigent-server/tests/capabilities_routes.rs`,
`crates/dirigent-ui/src/capabilities/{mod,page,table}.rs`, `crates/dirigent-ui/tests/capabilities_ui.rs`.
Modifies: `crates/dirigent-server/src/routes/mod.rs` (mount), `crates/dirigent-ui/src/lib.rs` (mount the page route),
`crates/dirigent-ui/src/state.rs` (none beyond the PB0 arm).

Behaviour: `GET /api/v1/capabilities/{agent}` returns the snapshot from PB15 (`kinds` filter query parameter: `package`, `plugin`,
`extension`, `skill`, `prompt`, `mcp_server`). `POST /api/v1/capabilities/{agent}/refresh` forces a probe (CSRF checked). The page is a
table per kind with name, version, source and enabled flag. Text is escaped. Errors show as a row with the error kind (not the raw
stderr, which is truncated to 500 characters and escaped).

Acceptance tests:

1. Setup: fixture inventory with 3 skills and 1 MCP server. Action: `GET /capabilities/hermes?kinds=skill`. Expectation: 200, 3 rows.
2. Action: `GET` for an unknown agent. Expectation: 404.
3. Action: `POST refresh` without CSRF. Expectation: 403.
4. Setup: stderr of the fake binary contains `<script>`. Action: page render. Expectation: text node, no `script` element (wasm-bindgen-test).
5. Pure: row sort by `kind` then `name` is stable for 50 random fixtures (proptest with fixed seed).
6. `[M]` return the raw stderr unescaped in the error row: test 4 fails.

Done when: tests 1-6 pass; `cargo test -p dirigent-server capabilities`; wasm check for `dirigent-ui`.

## PB17 MCP: local scan, add and remove, secrets by reference (Sonnet; L; wave 3; needs PB0, PB15)

This is a security-sensitive task. Secrets: `SecretStore` (`dirigent-store/src/secrets.rs:53`) only.

Creates: `crates/dirigent-drivers/src/mcp/{mod,scan,config,spawn,validate}.rs`, `crates/dirigent-drivers/tests/mcp_config.rs`,
`crates/dirigent-server/src/routes/mcp.rs`, `crates/dirigent-server/tests/mcp_routes.rs`,
`crates/dirigent-drivers/tests/fixtures/mcp/{hermes,acp}/*.json`.
Modifies: `crates/dirigent-drivers/src/lib.rs` (one `pub mod mcp;` line), `crates/dirigent-server/src/routes/mod.rs` (mount).

Behaviour:
- Scan: reads each agent's MCP config file from an allow-listed path relative to the user's home (per agent; D15). The path is
  canonicalised and must stay under the home directory after resolving symlinks; a symlink escaping home is skipped with a warning.
- Add: `POST /api/v1/mcp/servers` with `{ name, transport: stdio | http, command?, args?, url?, env_refs: {KEY: "secret://name"} }`.
  stdio requires an absolute command path and no shell. http requires `https` or loopback (D15). Plain values in `env` are rejected;
  only `secret://` references are accepted.
- Confirmation: the add flow returns a preview `{ argv, cwd, env_keys, transport }` and the server stores the entry as
  `pending` until `POST /api/v1/mcp/servers/{id}/confirm` (CSRF checked). The UI shows the exact argv and cwd before confirmation.
- Spawn: secrets are resolved from `SecretStore` only at spawn time. They are never written into the config file, the audit log or
  an error message (errors name the key, not the value).
- Remove: `DELETE /api/v1/mcp/servers/{id}` removes the entry from Dirigent's index and from the agent config file, rewriting that file
  atomically (temp file then rename) and leaving every other key unchanged.

Acceptance tests:

1. Scan fixture `hermes/mcp.json` with 2 servers. Expectation: 2 entries, `env` values shown as `secret://` references or `<redacted>`.
2. Setup: config file symlinked to `/etc/hosts`. Action: scan. Expectation: skipped, warning, no read of `/etc/hosts` contents in the output.
3. Action: add stdio server with `command: "sh"` (relative). Expectation: 422 `command must be absolute`.
4. Action: add http server with `url: "http://example.com/mcp"`. Expectation: 422. With `http://127.0.0.1:8080/mcp`: 201 pending.
5. Action: add with `env: {TOKEN: "plain"}`. Expectation: 422, the response does not echo `plain`.
6. Action: confirm, then remove. Expectation: the config file equals the pre-add bytes except for the removed entry; other keys byte-identical.
7. Action: spawn with `secret://github_token` set in the test `SecretStore`. Expectation: child env contains the value; the config file and audit log do not contain it (grep the bytes).
8. `[M]` write the resolved secret into the config file on confirm: test 7 fails.

Done when: tests 1-8 pass; `cargo test -p dirigent-drivers mcp` and `-p dirigent-server mcp`; `docs/user/mcp.md` is written in PB22.
