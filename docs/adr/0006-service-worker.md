# ADR 0006: Service worker for Web Push, one hand-written file

Status: accepted (2026-12-07)

## Context

Web Push delivers notifications to a browser only through a service worker. CS12 sends the push payload (`title`, `body`,
`session`, at most 4 KiB). The browser needs a worker that shows the notification and opens the app on click.

ADR 0001 forbids npm-managed JavaScript dependencies, and AGENTS.md forbids authored JavaScript without an ADR. The
worker is therefore one hand-written file with no bundler and no imports.

## Decision

- Exactly one worker file, `crates/dirigent-ui/sw.js`, copied by Trunk to the dist root and served at the site root
  scope (`/sw.js`). No other JavaScript file is added by P3.
- The worker has no `fetch` handler, no cache, and no `importScripts`. It listens only for `push` and
  `notificationclick`.
- `push`: parses the JSON payload in a `try` block and shows a notification with the payload's `title` and `body`. A
  parse failure falls back to the fixed title `Dirigent`.
- `notificationclick`: closes the notification and focuses an open app window, or opens `/`. A session id from the
  payload is put into the fragment as `#session=<id>` only when it matches `[A-Za-z0-9_-]{1,64}`.
- No `eval`, no `new Function`, no string timers, no `innerHTML`.
- The contract is checked by `crates/dirigent-server/tests/sw_contract.rs` through string search. No JavaScript runtime
  runs in tests.

## Consequences

- No offline mode: the worker does not intercept requests, so the UI loads exactly as before.
- The worker is reviewed like Rust code. Any second JavaScript file, or any new worker behaviour beyond the contract
  above, needs a new ADR.
- The contract test is a string-level check. It does not execute the worker, so the notification display is verified
  only by the manual step in P3-sched.md section 9.

## Alternatives

- Workbox, or any npm build step: adds a JavaScript toolchain, which ADR 0001 keeps out of Dirigent.
- A `fetch`-based cache: out of scope for Web Push, and it would change how the UI loads.
- A `Service-Worker-Allowed` header: not needed, because the worker sits at the site root.
