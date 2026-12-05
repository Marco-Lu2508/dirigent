# P5 media: computer use, dictation, realtime voice

Scope: BRW-04 (computer use), VOICE-01 (dictation), VOICE-02 (realtime voice companion). Task files:
[P5-media-tasks-1.md](P5-media-tasks-1.md) (PF-M0 to PF-M6). Feature rows: [FEATURES.md](../FEATURES.md) lines 102, 122-123.
Constraints: [AGENTS.md](../../AGENTS.md) (no JavaScript or npm without ADR), [ARCHITECTURE.md](../ARCHITECTURE.md) sections 2 and 7.

## 1. Findings from the real code

- `crates/dirigent-browser` (P4) already runs headless Chromium over CDP with a screencast. Computer use is not a browser:
  it needs an X display, so BRW-04 gets its own crate and does not reuse the browser screencast.
- `crates/dirigent-term` streams screen diffs over the server WebSocket hub; the same hub carries desktop frames.
- Sandbox containers are defined by the Dockerfile in the repo root. There is no existing runtime marker for "inside a sandbox";
  the design adds one (D2).
- Leptos UI cannot capture microphone audio without browser APIs. `web-sys` exposes `getUserMedia` and `MediaRecorder`
  as Rust bindings, so no authored JavaScript is needed for dictation. `AudioWorklet` needs a JavaScript module file; it is
  not used unless the ADR in PF-M0 approves it.
- Secrets: provider API keys go through `dirigent-store` secrets at rest (existing). Keys never reach the UI; the server
  calls providers.

## 2. Decisions

- **D1 Computer use is a new crate `dirigent-desktop`** (Xvfb + x11rb + XTEST input + JPEG frames). Rejected: VNC/noVNC
  (noVNC is JavaScript, blocked by AGENTS.md without ADR; a VNC server adds a second auth surface); reusing the browser
  screencast (only shows Chromium windows).
- **D2 Sandbox gate, both conditions required:** the process env `DIRIGENT_SANDBOX=1` (set in the sandbox image only) and
  the file `/.dockerenv` exists. The server refuses to start a desktop when either is missing and returns `409
  not_sandboxed`. Off by default: `settings.computer_use.enabled = false`, and the UI shows the control only when the
  server reports `enabled` and `sandboxed`. Rejected: a config flag alone (a user could enable it on the host).
- **D3 Frame transport: JPEG frames over the existing WebSocket hub**, 5 fps default, 15 fps max, quality 60. Rejected: WebRTC
  (adds a native stack and STUN/TURN config for a LAN feature); H.264 via ffmpeg (external binary, licence and patent
  questions for a sandbox image).
- **D4 Input from the agent and the human** goes through XTEST (`XTestFakeKeyEvent`, `XTestFakeMotionEvent`,
  `XTestFakeButtonEvent`) in one place, `desktop::input`, with a rate limit of 50 events/s.
- **D5 Dictation: one trait, four providers.** `dirigent-voice` defines `trait Transcriber`. Providers: `openai`
  (`POST https://api.openai.com/v1/audio/transcriptions`, model `gpt-4o-mini-transcribe`), `groq`
  (`POST https://api.groq.com/openai/v1/audio/transcriptions`, model `whisper-large-v3-turbo`), `deepgram`
  (`POST https://api.deepgram.com/v1/listen`, model `nova-3`), `local` (whisper-rs, whisper.cpp built in-process).
  Default provider: `local` when no key is configured, so dictation works with no API key.
- **D6 Local model:** `ggml-base.en.bin` (about 148 MB, MIT, from `huggingface.co/ggerganov/whisper.cpp`) or
  `ggml-base.bin` for multilingual use (about 148 MB). Downloaded by `dirigent-catalog`'s download cache with a pinned
  SHA-256 in the source, never fetched at runtime without the user's click. Offline: once downloaded, no network needed;
  if the file is missing and offline, dictation returns `model_missing` and the UI offers the download again.
  Model size choice is an open question (section 6).
- **D7 whisper-rs build:** compiles whisper.cpp (C++) through `cc`/cmake; needs a C++ toolchain and cmake. Behind the cargo
  feature `voice-local` (default off in the server binary, on in the release build). Without the feature, `local` is absent
  and the UI says so. Rejected: shelling out to a `whisper` binary (another install path, no typed errors).
- **D8 Audio capture: `MediaRecorder` (WebM/Opus) from `web-sys`,** sent to the server as `audio/webm`. The server
  decodes with `symphonia` (MIT/Apache-2.0) to 16 kHz mono PCM for `local`; the remote providers accept WebM directly.
  AudioWorklet is blocked until the ADR (PF-M0) approves a JavaScript module.
- **D9 Realtime companion (VOICE-02): server-side relay.** The browser opens a WebSocket to the server
  (`/api/v1/voice/realtime`); the server opens the OpenAI Realtime WebSocket (`wss://api.openai.com/v1/realtime`) with
  the key from the store. The key never reaches the UI or the browser. Audio frames pass through with no storage.
  Rejected: browser direct connection with an ephemeral key (ephemeral-key minting still needs a server round trip, and
  the browser would hold a live session with tool rights).
- **D10 Companion tools are a closed set,** three functions: `search_sessions(query)` (uses the existing history index),
  `discuss_task(task_id)` (returns the task summary for the model to speak), `start_task(agent_id, prompt)` (calls
  `dirigent-sched` task creation; requires the user's confirmation in the UI before the task starts). Every call is logged
  to the timeline with `source = voice`.
- **D11 Voice companion is off without a key.** `dirigent-voice` reports `realtime_unavailable` when no OpenAI key is in
  the store; the UI hides the control. Local-only users get dictation (D5) but not the companion.

## 3. Crates and layout

| Crate | New or changed | Responsibility | May depend on |
|---|---|---|---|
| `dirigent-desktop` (new) | new | Xvfb supervision, frame capture (x11rb SHM), JPEG encode, XTEST input | types |
| `dirigent-voice` (new) | new | `Transcriber` trait, four providers, audio decode, realtime relay session type | types |
| `dirigent-types` | changed in PF-M0 | `DesktopEvent`, `DesktopSettings`, `VoiceSettings`, `VoiceProvider`, `TranscriptResult` | serde |
| `dirigent-protocol` | changed in PF-M0 | routes under `/api/v1/desktop/*` and `/api/v1/voice/*` | types |
| `dirigent-server` | changed | route handlers, sandbox gate, WS hub subscription | all service crates |
| `dirigent-store` | changed | secrets for provider keys (existing API), settings | types |
| `dirigent-ui` | changed | desktop pane, dictation button in composer, companion panel | types, protocol |

Licences: `x11rb` (MIT/Apache-2.0), `jpeg-encoder` (MIT/Apache-2.0) or `image` JPEG only (MIT/Apache-2.0),
`symphonia` is MPL-2.0 and therefore NOT allowed by AGENTS.md; PF-M3 must pick an MIT/Apache-2.0 decoder or a
WebM-to-PCM path on the browser side (open question 4). `whisper-rs` and `whisper.cpp` licences are not verified in this
pass: PF-M3 checks them in the registry before adding. None of these crates is in Cargo.toml yet.

## 4. Routes (style of crates/dirigent-protocol/src/routes.rs)

| Constant | Method and path | Body | Response |
|---|---|---|---|
| `DESKTOP_STATUS` | GET `/api/v1/desktop/status` | none | `DesktopStatus { enabled, sandboxed, running, width, height }` |
| `DESKTOP_START` | POST `/api/v1/desktop/start` | `DesktopStartRequest { width, height }` | `DesktopStatus`; 409 `not_sandboxed` or `disabled` |
| `DESKTOP_STOP` | POST `/api/v1/desktop/stop` | none | 204 |
| `DESKTOP_INPUT` | POST `/api/v1/desktop/input` | `DesktopInput` (enum: key, move, button, scroll) | 204; 429 over 50/s |
| `VOICE_TRANSCRIBE` | POST `/api/v1/voice/transcribe` | multipart `audio` (WebM/Opus, max 25 MiB), `provider` | `TranscriptResult { text, language, provider }` |
| `VOICE_REALTIME` | GET (WebSocket upgrade) `/api/v1/voice/realtime` | `RealtimeClientFrame` | `RealtimeServerFrame` stream |
| `VOICE_STATUS` | GET `/api/v1/voice/status` | none | `VoiceStatus { providers: [{ id, available, reason }] }` |
| `VOICE_LOCAL_MODEL` | POST `/api/v1/voice/local-model` | `{ download: bool }` | `VoiceStatus` |

Desktop frames are not a route: they arrive as `GlobalEvent::Desktop(DesktopEvent::Frame { jpeg_b64, seq })` on the hub.
Base64 in JSON is accepted because it keeps one transport; the 5 fps budget makes it affordable (section 7).

## 5. Types (dirigent-types, PF-M0)

```rust
pub enum DesktopEvent { Frame { seq: u64, width: u32, height: u32, jpeg_b64: String }, Stopped { reason: String } }
pub struct DesktopSettings { pub enabled: bool, pub fps: u8 /* 1..=15, default 5 */, pub quality: u8 /* 30..=90, default 60 */ }
pub enum VoiceProvider { Local, OpenAi, Groq, Deepgram }
pub struct VoiceSettings { pub provider: VoiceProvider, pub local_model: String, pub language: Option<String> }
pub struct TranscriptResult { pub text: String, pub language: Option<String>, pub provider: VoiceProvider }
pub enum RealtimeClientFrame { Audio { pcm16_b64: String }, Confirm { call_id: String, ok: bool }, Stop }
pub enum RealtimeServerFrame { Transcript { role: String, text: String }, ToolCall { call_id: String, name: String, args: serde_json::Value }, Audio { pcm16_b64: String }, Error { code: String } }
```

Validation: `fps` in 1..=15, `quality` in 30..=90; `language` a BCP-47 tag of at most 16 characters; `local_model` one of the
catalog's pinned names (no path characters).

## 6. Open product questions

1. Local whisper model default: `base` (148 MB, multilingual) or `base.en` (smaller and better for English only)?
2. Should `start_task` from voice run without the confirmation click when the agent is already trusted?
3. Desktop: one shared desktop per sandbox, or one per agent?
4. Decoder for local dictation: symphonia is MPL-2.0, so pick an MIT/Apache-2.0 WebM/Opus decoder or decode in the browser (needs the ADR for JavaScript glue).
