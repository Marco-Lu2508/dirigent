//! Dictation UI (P5 PFM4). `logic` holds the pure state machine, the caret insert, the button visibility rule and the
//! upload body; it is tested natively. `recorder` is the `MediaRecorder` glue and `button` is the composer button. The
//! DOM glue compiles for wasm32 only.

// `logic` is also included by path in `tests/voice_state.rs`; some of its items are only used by the browser glue
// or only by the tests, so dead-code lints are silenced for the module.
#[allow(dead_code)]
pub mod logic;

pub mod button;
pub mod recorder;
