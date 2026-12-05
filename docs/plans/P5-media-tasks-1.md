# P5 media tasks: computer use, dictation, realtime voice

Design: [P5-media.md](P5-media.md) (D1-D11, routes, types). Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md) "Rules for every task"
apply unchanged (tests never use the network, `[M]` mutation check, files under 300 lines, one write under 200 lines).
Branch `feat/<ID>-<slug>`, commit `feat(media): <summary> (PF-M<n>)`. Model Haiku unless marked Sonnet.

Task ids: PF-M0 contract and ADR, PF-M1 to PF-M6 features.

## PF-M0 Contract additions and ADR (Sonnet; M; wave 0; needs: none)

Creates: `crates/dirigent-types/src/media.rs`, `crates/dirigent-types/tests/pf_media.rs`,
`crates/dirigent-types/tests/golden_media/*.json` (one per type in test 2), `crates/dirigent-protocol/src/api/media.rs`,
`crates/dirigent-protocol/src/routes/media.rs`, `docs/adr/ADR-0009-browser-audio-glue.md`.
Modifies: `crates/dirigent-types/src/{lib,global,settings}.rs`, `crates/dirigent-protocol/src/{api,routes}.rs`,
`crates/dirigent-ui/src/state.rs` (arm `GlobalEvent::Desktop(_) | GlobalEvent::Voice(_) => {}` in `apply_global`),
`docs/ARCHITECTURE.md` (crate rows for `dirigent-desktop` and `dirigent-voice`).

Behaviour: implement the types of [P5-media.md](P5-media.md) section 5 and the routes of section 4 as constants
(`DESKTOP_STATUS`, `DESKTOP_START`, `DESKTOP_STOP`, `DESKTOP_INPUT`, `VOICE_TRANSCRIBE`, `VOICE_REALTIME`, `VOICE_STATUS`,
`VOICE_LOCAL_MODEL`; path prefix `/api/v1/desktop/` or `/api/v1/voice/`). `Settings.desktop` and `Settings.voice` with
`#[serde(default)]`; `DesktopSettings::default()` has `enabled: false`. `validate` ranges of section 5.
`GlobalEvent::Desktop(DesktopEvent)` and `GlobalEvent::Voice(VoiceEvent)` appended last; `VoiceEvent` is a stub enum with
`LocalModelProgress { percent: u8 }` only.

ADR-0009 (text, written here, decided): the browser needs microphone capture for dictation. Decision: use `web-sys`
`MediaRecorder` from Rust (no JavaScript authored). AudioWorklet (requires a JavaScript module) is rejected for now; the
first real-time PCM path uses the server-side decode (see PF-M3). Reversal condition: if MediaRecorder WebM chunks cannot be
decoded server-side with an MIT/Apache-2.0 decoder, this ADR is reopened and a JavaScript glue file is proposed as a separate ADR.

Acceptance tests:

1. Every new type round-trips through `serde_json` (`pf_media.rs`, one `round_trip` per type).
2. Golden files for `DesktopSettings` (defaults), `DesktopEvent::Frame` (seq 1, a 2x2 JPEG as base64), `VoiceSettings` (defaults),
   `TranscriptResult`, `RealtimeClientFrame` (every variant), `RealtimeServerFrame` (every variant): the bytes of
   `to_string_pretty` equal the committed file.
3. `Settings` JSON without `desktop` or `voice` keys decodes; the P0 to P4 golden files still pass (`cargo test -p dirigent-types`).
4. `Settings::validate` rejects `fps: 0`, `fps: 16`, `quality: 29`, `language` of 17 characters, `local_model` "../x";
   accepts `fps: 1`, `fps: 15`, `quality: 30`, `quality: 90`.
5. `routes_are_unique_and_versioned` passes with the new constants; every `DESKTOP_*` starts with `/api/v1/desktop/`,
   every `VOICE_*` with `/api/v1/voice/`.
6. `cargo check -p dirigent-types -p dirigent-protocol -p dirigent-ui` and `cargo check -p dirigent-ui --target wasm32-unknown-unknown` pass.
7. `[M]` change `DesktopSettings::default().enabled` to `true`: test 2 fails (golden) and a new test
   `desktop_off_by_default` fails. Restore before finishing.

Done when: tests 1-7 pass; `just fmt-check`, clippy and tests for the three crates pass.

## PF-M1 Sandbox gate and desktop capture (Sonnet; L; wave 1; needs: PF-M0)

Creates: `crates/dirigent-desktop/Cargo.toml`, `crates/dirigent-desktop/src/{lib,error,sandbox,xvfb,capture,jpeg,supervisor}.rs`,
`crates/dirigent-desktop/tests/{gate,capture}.rs`, `crates/dirigent-server/src/routes/desktop.rs`, `docs/features/computer-use.md`.
Modifies: `Cargo.toml` (member, workspace dep), `crates/dirigent-server/src/routes/mod.rs`, `crates/dirigent-server/src/main.rs`
(state wiring only), `Dockerfile` (sets `ENV DIRIGENT_SANDBOX=1`, installs `xvfb` and `x11-utils`, sandbox target only).

Behaviour:
- `sandbox::is_sandboxed(env: &dyn Fn(&str)->Option<String>, exists: &dyn Fn(&Path)->bool) -> bool`: true only when
  `DIRIGENT_SANDBOX == "1"` and `/.dockerenv` exists. Injected functions make it testable.
- `Supervisor::start(width, height)` spawns `Xvfb :<n>` with `-screen 0 WxH24 -nolisten tcp`, display number chosen from a
  free lock file `/tmp/.X<n>-lock`. Refuses with `DesktopError::NotSandboxed` or `Disabled` before spawning anything.
- Capture: x11rb `GetImage` on the root window through SHM when available; falls back to plain `GetImage`. Frames are encoded
  to JPEG at the configured quality and emitted at `fps` on a tokio interval inside `spawn_blocking` for the encode.
- Server: `GET /api/v1/desktop/status`, `POST /api/v1/desktop/start`, `POST /api/v1/desktop/stop`. Frames go to the hub.
  Stopping kills the Xvfb child and removes its lock file.

Acceptance tests:

1. Gate unit test: env `DIRIGENT_SANDBOX=1` and exists true gives true; env missing gives false; env "0" gives false;
   exists false gives false.
2. Server, outside a sandbox (test sets env to nothing): `POST /api/v1/desktop/start` returns 409 with body code `not_sandboxed`
   and no `Xvfb` process exists (checked with `pgrep -f Xvfb` in the test, which must be empty).
3. Server, `settings.desktop.enabled = false` but sandboxed: start returns 409 `disabled`.
4. Server, enabled and sandboxed (fake `Xvfb` binary on PATH that creates a lock file and sleeps): start returns 200 with
   `running: true`; status returns the same width and height; stop returns 204 and the lock file is gone.
5. Capture: against an Xvfb fixture (skipped with a printed reason only when `Xvfb` is absent AND `DIRIGENT_REQUIRE_XVFB`
   is unset; CI sets it), a solid red 320x240 root window produces a JPEG that decodes to a mean red channel above 200.
6. Frame rate: with `fps: 5` the hub receives between 4 and 6 frames in 1 second (tolerance for CI jitter).
7. `[M]` remove the `DIRIGENT_SANDBOX` check from `is_sandboxed`: test 1 and test 2 fail. Restore.

Security: the Xvfb listen flag `-nolisten tcp` is required; the display socket is in `/tmp/.X11-unix` with mode 0700 (test:
`stat` mode check). No endpoint runs outside the sandbox gate; the server has no authentication change here, so the
existing server auth covers these routes (flag this in the PR: routes are network-exposed only behind the server auth).

Done when: tests 1-7 pass; `just ci` green in a sandbox image build (run locally with the `just` target; if Docker is not
available in CI, state that in the PR).

## PF-M2 Desktop input and streaming UI (Haiku; M; wave 2; needs: PF-M1)

Creates: `crates/dirigent-desktop/src/input.rs`, `crates/dirigent-desktop/tests/input.rs`,
`crates/dirigent-server/src/routes/desktop_input.rs`, `crates/dirigent-ui/src/desktop/{mod,pane,frame}.rs`.
Modifies: `crates/dirigent-server/src/routes/mod.rs`, `crates/dirigent-ui/src/layout/pane_registry.rs` (one new pane kind
`Desktop`; the pane is hidden unless the server reports `enabled && sandboxed`), `crates/dirigent-ui/src/state.rs` (replace
the PF-M0 stub arm for `GlobalEvent::Desktop`).

Behaviour: `input::Action` (key press/release with keysym, pointer move, button, scroll). Each maps to XTEST calls in one
function. Rate limit: token bucket of 50 events/s per session; over the limit returns 429 with `rate_limited`. The UI
draws the latest frame on a `<canvas>` via `web-sys` (no JavaScript), converts pointer and key events to `DesktopInput`.
Frame decode: `createImageBitmap` is not used; the UI decodes JPEG through `web-sys` `ImageData` from an `HtmlImageElement`
blob URL, revoked after draw.

Acceptance tests:

1. Key mapping table: `Action::Key { keysym: 0x61, down: true }` calls `XTestFakeKeyEvent(keycode_of(a), true)`; verified with a
   recording fake (trait `XTestSink`).
2. Token bucket: 50 actions in the same instant pass; the 51st returns `RateLimited`; after 100 ms, 5 more pass.
3. Route: POST input without a running desktop returns 409 `not_running`.
4. UI: the pane shows the "computer use is off" message when status says `enabled: false`, with no canvas element (checked by
   a `wasm-bindgen-test` in headless browser or, where that is unavailable, by a pure function `pane_state(status) -> PaneState`
   with a unit test over all four status combinations).
5. Frame sequence: frames with seq 3 after seq 5 are dropped by the UI reducer (`apply_frame` returns false).
6. `[M]` drop the rate limiter's refill: test 2 fails. Restore.

Done when: tests 1-6 pass; `cargo check -p dirigent-ui --target wasm32-unknown-unknown` passes; clippy clean.

## PF-M3 Dictation: transcriber trait and providers (Haiku; L; wave 1; needs: PF-M0)

Creates: `crates/dirigent-voice/Cargo.toml`, `crates/dirigent-voice/src/{lib,error,transcriber,openai,groq,deepgram,local,decode,model}.rs`,
`crates/dirigent-voice/tests/{providers,local,decode}.rs`, `crates/dirigent-voice/tests/fixtures/{hello-16k.wav,hello.webm}`
(fixtures are generated by the test from a sine tone; no recorded voice is committed), `crates/dirigent-server/src/routes/voice.rs`.
Modifies: `Cargo.toml` (member, workspace dep), `crates/dirigent-server/src/routes/mod.rs`, `crates/dirigent-catalog/src/cache.rs`
(model download entry, pinned SHA-256; no logic change), `docs/features/dictation.md`.

Behaviour:
- `trait Transcriber { async fn transcribe(&self, audio: &AudioInput, opts: &Opts) -> Result<TranscriptResult, VoiceError>; }`
  (async-trait pinned version; boxed futures keep the trait object-safe).
- Providers: OpenAI (multipart `file`, `model=gpt-4o-mini-transcribe`), Groq (`model=whisper-large-v3-turbo`), Deepgram
  (`POST /v1/listen?model=nova-3`, `Content-Type: audio/webm`). Keys from `dirigent-store` secrets; key never in logs (`Debug`
  impl redacts). Timeout 30 s; one retry on 429/5xx with backoff.
- `local`: whisper-rs (feature `voice-local`), model path from the catalog cache; if missing: `VoiceError::ModelMissing`.
  Runs in `spawn_blocking`.
- Decode: WebM/Opus to 16 kHz mono PCM for `local` only; decoder choice is per the PF-M0 ADR and the licence check in this task.
- Default provider: `local` when no provider key exists in the store and the feature is compiled; otherwise the first provider with a key.
- Route: `POST /api/v1/voice/transcribe` (multipart, 25 MiB cap, `audio/webm` or `audio/wav` only; others 415).
  `GET /api/v1/voice/status`.

Acceptance tests:

1. Provider request shape: each remote provider posted to a local `wiremock`-style fake server (test-only dev-dependency, MIT/Apache-2.0)
   receives the documented path, model parameter and content type; the fake returns canned JSON, parsed into `TranscriptResult`.
2. Redaction: `format!("{:?}", provider_with_key)` does not contain the key string.
3. Timeout: a fake server that sleeps 40 s causes `VoiceError::Timeout` within 31 s.
4. Retry: fake returns 503 then 200; result is Ok and the fake saw 2 requests.
5. No key and no local model: `default_provider()` returns `VoiceError::NoProvider`; with a key present it returns that provider.
6. Local dictation with no API key: with the `voice-local` feature and a fixture model (a 1 MB dummy model file used by the
   test `local_is_selected_without_key`; the test checks selection, not transcription quality), `default_provider()` returns `Local`.
7. Local transcription of the generated sine fixture (a real whisper run needs the real model; the test is marked `#[ignore]`
   and runs in the nightly job; the normal suite checks `ModelMissing` when the file is absent).
8. Route: POST with `audio/mp3` returns 415; POST with a 26 MiB body returns 413.
9. `[M]` make `Debug` print the key: test 2 fails. Restore.

Done when: tests 1-6, 8, 9 pass; test 7 runs in nightly with the real model, result recorded in the PR; clippy clean.

## PF-M4 Dictation UI (Haiku; M; wave 2; needs: PF-M3)

Creates: `crates/dirigent-ui/src/voice/{mod,recorder,button}.rs`, `crates/dirigent-ui/tests/voice_state.rs`.
Modifies: `crates/dirigent-ui/src/composer/mod.rs` (dictation button; inserts text at the caret), `crates/dirigent-ui/src/settings/voice.rs`
(provider picker, local model download button), `crates/dirigent-ui/src/state.rs` (VoiceEvent arm).

Behaviour: `MediaRecorder` from `web-sys` (`getUserMedia({audio:true})`), chunks every 250 ms, WebM/Opus. The button is hidden
when `voice/status` reports no available provider. Pressing it toggles recording; stop posts the blob. The text is inserted at
the caret; the composer keeps undo. Microphone permission denial shows a message, not a crash.

Acceptance tests:

1. Pure state machine `RecState::{Idle, Recording, Uploading, Done, Failed}`: transitions table tested (8 cases).
2. Insert at caret: `insert_at(text="abc", caret=1, add="X") == "aXbc"`; caret moves to 2.
3. Status with no providers: button not rendered (checked via the pure `button_visible(status) -> bool`, all combinations).
4. Permission denied: `RecState::Failed(MicDenied)` produces the message key `voice.mic_denied` (must exist in the i18n catalog from P5-platform).
5. `[M]` make `button_visible` ignore status: test 3 fails. Restore.

Done when: tests 1-5 pass; `cargo check ... wasm32` passes.

## PF-M5 Realtime companion relay (Sonnet; L; wave 2; needs: PF-M0, PF-M3)

Creates: `crates/dirigent-voice/src/realtime/{mod,session,tools,relay}.rs`, `crates/dirigent-voice/tests/realtime.rs`,
`crates/dirigent-server/src/routes/voice_realtime.rs`, `crates/dirigent-ui/src/voice/companion.rs`.
Modifies: `crates/dirigent-voice/src/lib.rs`, `crates/dirigent-server/src/routes/mod.rs`, `crates/dirigent-sched/src/tasks.rs`
(a new `create_from_voice` entry point that calls the existing task creation; no change to existing functions),
`crates/dirigent-ui/src/state.rs` (VoiceEvent companion arms).

Behaviour: the server opens `wss://api.openai.com/v1/realtime` with the key from the store; the browser connects to
`/api/v1/voice/realtime`. Relay forwards audio frames both ways and never stores them. Tool calls are restricted to the three
closed functions of [P5-media.md](P5-media.md) D10. `start_task` emits `RealtimeServerFrame::ToolCall` and waits for
`RealtimeClientFrame::Confirm { ok: true }` (the UI click) before calling `create_from_voice`. Each executed call writes a
timeline entry with `source = voice`. Session ends after 10 minutes of idle or on `Stop`.

Acceptance tests:

1. Without an OpenAI key, `/api/v1/voice/realtime` upgrade is refused with 409 `realtime_unavailable`.
2. Relay test against a fake realtime WebSocket server: audio frames forwarded unchanged in both directions (byte compare).
3. `start_task` without confirmation: the fake sees no task created after 2 s; after `Confirm { ok: true }` exactly one task exists
   in the test store.
4. `Confirm { ok: false }` creates no task.
5. Unknown tool name from the model (`delete_project`) gets an error frame `unknown_tool` and no side effect.
6. Idle timeout: with the clock injected, the session closes at 600 s and not before 599 s.
7. Timeline: after a `search_sessions` call the store has one entry with `source == "voice"`.
8. `[M]` skip the confirmation gate: test 3 fails. Restore.
9. The API key does not appear in any log line captured during tests (grep of the captured output for the fake key string).

Security: the relay is network-exposed; it uses the server auth on the upgrade request; a missing auth header returns 401 (test
added to this task). Rate limit: 1 realtime session per user at a time.

Done when: tests 1-9 pass; clippy clean; a short manual check (with a real key, not in CI) recorded in the PR as "not run in CI".

## PF-M6 Media docs and budget check (Haiku; S; wave 3; needs: PF-M1 to PF-M5)

Creates: `docs/features/voice.md`, `docs/features/computer-use.md` (finalised), `docs/security/sandbox-gate.md`.
Modifies: `docs/FEATURES.md` (rows BRW-04, VOICE-01, VOICE-02 marked with the PR link, not reworded), `crates/dirigent-bench/src/`
(one benchmark `desktop_frame_encode`: 320x240 frame, p95 under 16 ms; the budget is new, so it is recorded, not gated, in the first release).

Acceptance tests:

1. `cargo test -p dirigent-bench -- --list` shows the new benchmark.
2. Link check: every relative link in the three docs resolves (`lychee` or the repo's existing link check in `just ci`).
3. Docs contain no hard-coded secret or private hostname (grep for `sk-`, `gsk_`, `.internal`, returns nothing).
4. `[M]` rename the `DesktopSettings` key in the docs only: the link/grep check does not catch it, so test 4 is a golden
   comparison of the doc's JSON example against `DesktopSettings::default()`, which fails. Restore.

Done when: tests 1-4 pass.

## Waves and file ownership

| Wave | Tasks | Notes |
|---|---|---|
| 0 | PF-M0 | contract and ADR; everything waits |
| 1 | PF-M1, PF-M3 | disjoint crates (`dirigent-desktop` vs `dirigent-voice`); both touch `routes/mod.rs` only by one `mod` line each, merged in order |
| 2 | PF-M2, PF-M4, PF-M5 | M2 owns `dirigent-desktop/src/input.rs`; M4 owns `voice/` UI; M5 owns `voice/realtime/` |
| 3 | PF-M6 | docs and bench, after all features |

Shared files (`routes/mod.rs`, `state.rs`, `Cargo.toml`, `docs/FEATURES.md`) are touched by at most one task per wave;
conflicts are resolved by the wave order, not by editing the same line from two branches.

Open questions for the media area (also in [P5-media.md](P5-media.md) section 6): the local model default and whether voice
task starts need confirmation every time.
