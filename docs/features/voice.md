# Voice: dictation and the realtime companion

Voice has two parts. Dictation turns a short recording into text, described in [dictation](dictation.md). The realtime
companion is a live voice session that can search the session history, discuss a task and start a task after the user
confirms it. This document covers the settings and the companion. It states what is built and what is not.

## Settings

The `voice` section of the settings. This example is the real default; a test compares it with the code
(`crates/dirigent-types/tests/doc_golden_voice.rs`).

```json
{
  "provider": "local",
  "local_model": "base.en",
  "language": null,
  "realtime": {
    "models": [],
    "voices": [],
    "idle_timeout_secs": 600,
    "max_session_secs": 1800
  }
}
```

- `provider`: the dictation provider, `local`, `openai`, `groq` or `deepgram`. Default `local`.
- `local_model`: a catalogue name, never a path. Default `base.en`.
- `language`: a BCP-47 tag of at most 16 characters, or `null` to detect it.
- `realtime.models` and `realtime.voices`: allow-lists. Both are empty by default, so a session can only start with a
  model or voice name that the operator wrote down. Each list holds at most 16 plain names.
- `realtime.idle_timeout_secs`: the session ends after this many seconds without a frame from the browser. 10 to 3600.
- `realtime.max_session_secs`: the session ends after this many seconds in any case.

## Routes

- `POST /api/v1/voice/transcribe`: dictation. See [dictation](dictation.md).
- `GET /api/v1/voice/status`: one entry per provider with `available` and, when unavailable, a `reason`.
- `GET /api/v1/voice/local-model`: whether the local model file is present, and its size.
- `POST /api/v1/voice/local-model`: answers `422` `unsupported`. No pinned download entry (URL and SHA-256) exists yet,
  so nothing is fetched and the request body is not read.
- `GET /api/v1/voice/realtime`: WebSocket upgrade for the companion. It answers `409` `not_configured` unless an OpenAI
  key is stored and a realtime provider is wired in. No vendor provider is wired in this tree, so the route answers
  `409` in every real build. A second session for the same user answers `409` `conflict`.

The routes add no authentication of their own. They sit behind the server's session cookie and CSRF check, the same as
every other route. Do not publish the server's port without its access token.

## The companion

The companion relays audio between the browser and a realtime provider. The server owns the socket and the limits. The
model can call three closed tools:

- search the session history;
- read the summary of one task;
- start a task. This runs only after the user confirms it in the UI.

Any other tool name is refused. The server does not meter companion sessions in the cost ledger; that is a gap.

## What is verified

- Dictation is described in [dictation](dictation.md) and tested there.
- The settings example above equals `VoiceSettings::default()`.
- The companion's session limits, its tool gate and its routes are tested with the scripted fake provider
  (`crates/dirigent-voice/src/realtime/fake.rs`) and the server tests `voice_realtime*.rs`. No test reaches a real
  provider.

## What is not verified

- The real realtime provider's wire protocol is not built. The only provider is the fake one.
- Nothing has been run against a real OpenAI, Groq or Deepgram account, and no real transcription has been produced by
  the local model. The local model path is behind the `voice-local` feature, which is off by default.
- The local model cannot be downloaded from the server yet (`422`).
- The companion is not metered by the cost ledger.
