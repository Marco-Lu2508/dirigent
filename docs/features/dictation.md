# Dictation

Dictation turns a short recording into text. The browser records with `MediaRecorder` (ADR 0003) and sends the
result to the server; the server transcribes it with one provider and returns the text.

## Providers

- Remote: OpenAI (`gpt-4o-mini-transcribe`), Groq (`whisper-large-v3-turbo`), Deepgram (`nova-3`). Each needs an API
  key in the server's secret store under scope `voice`, name `openai`, `groq` or `deepgram`.
- Local: a whisper model in the data directory under `voice-models/`, named by the setting `voice.local_model`
  (default `base.en`). It needs the `voice-local` cargo feature, which is off by default because it needs a C++
  toolchain.

If no provider is chosen or the chosen one has no key, the first remote provider with a key is used; without any key,
the local model is used when it is ready.

## Routes

- `POST /api/v1/voice/transcribe`: multipart form with one `file` field. Accepted types are `audio/webm` and
  `audio/wav`; anything else is refused with 415. Recordings over 25 MiB are refused with 413.
- `GET /api/v1/voice/status`: one entry per provider with `available` and, when unavailable, a `reason` such as
  `no_key`, `model_missing` or `not_compiled`.

## Limits

- Each remote request times out after 30 seconds and is retried once after a 429 or 5xx answer.
- WebM is not decoded on the server. Remote providers receive the recording unchanged. The local provider needs WAV
  input; WebM for the local provider answers "not supported" until a licence-compatible decoder is chosen (ADR 0003).

## What is verified

- Request shape, redaction, timeout, retry and provider selection are tested against a local stub server
  (`crates/dirigent-voice/tests/providers.rs`). No test reaches a real provider.
- The route's type and size refusals are tested (`crates/dirigent-server/tests/voice_routes.rs`).
- Nothing has been run against a real provider, and no real transcription has been produced by the local model.
  The local model path is not built in the default build.
