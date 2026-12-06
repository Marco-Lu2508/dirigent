# ADR 0003: Browser audio capture through web-sys MediaRecorder, no JavaScript glue

Status: accepted (2026-12-06)

## Context

Dictation (VOICE-01) needs the browser to capture microphone audio. The Leptos UI is Rust compiled to WebAssembly, so
capture has to go through browser APIs. Two candidates exist:

- `MediaRecorder` on a `getUserMedia` stream, exposed to Rust through `web-sys` bindings. It produces WebM/Opus chunks
  and needs no authored JavaScript.
- `AudioWorklet`, which runs a JavaScript module on the audio thread and yields raw PCM. It needs a JavaScript file in
  the repository.

AGENTS.md forbids JavaScript or npm without an ADR.

## Decision

- The browser uses `web-sys` `MediaRecorder` from Rust. No JavaScript is authored.
- The browser sends the recording to the server as `audio/webm`. The server decodes it for the local provider and
  passes it through to the remote providers (P5 decision D8).
- `AudioWorklet` is rejected for now. The first real-time PCM path uses server-side decoding, in PFM3.

## Reversal condition

If MediaRecorder WebM chunks cannot be decoded server-side with an MIT or Apache-2.0 decoder, this ADR is reopened. In
that case a JavaScript glue file is proposed as a separate ADR, and the decoder choice (open question 4 of
`docs/plans/P5-media.md`) is made again.

## Consequences

- No JavaScript file and no npm dependency enter the UI for dictation.
- Chunks arrive at the server in WebM format. The decoder choice in PFM3 is constrained by licence: `symphonia` is
  MPL-2.0 and is not allowed by AGENTS.md.
