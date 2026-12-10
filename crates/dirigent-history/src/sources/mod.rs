//! The built-in history sources, one module per agent.
//!
//! Adding a source: create `sources/<agent>/mod.rs` with a type that implements [`crate::HistorySource`] and a
//! `pub const AGENT_ID`, add it to [`builtin`], and give it fixture tests under `tests/` (see
//! `docs/plans/P1-history-parsers.md`, "Rules for every parser task"). [`claude`] is the reference implementation.

pub mod antigravity;
pub mod claude;
pub mod cline;
pub mod codebuddy;
pub mod codex;
pub mod cursor;
pub mod deepseek;
pub mod gemini;
pub mod grok;
pub mod hermes;
pub mod kimi_code;
pub mod kiro;
pub mod oh_my_pi;
pub mod openclaw;
pub mod opencode;
pub mod pi;
pub mod prime_agent;
pub mod primecortex;
pub mod qoder;

pub(crate) mod pi_family;

use std::sync::Arc;

use crate::env::SourceEnv;
use crate::source::HistorySource;

/// Every built-in source, resolved against `env`, in a stable order.
#[must_use]
pub fn builtin(env: &SourceEnv) -> Vec<Arc<dyn HistorySource>> {
    vec![
        Arc::new(antigravity::AntigravitySource::new(env)),
        Arc::new(claude::ClaudeCodeSource::new(env)),
        Arc::new(cline::ClineSource::new(env)),
        Arc::new(codebuddy::CodeBuddySource::new(env)),
        Arc::new(codex::CodexSource::new(env)),
        Arc::new(cursor::CursorSource::new(env)),
        Arc::new(deepseek::DeepSeekSource::new(env)),
        Arc::new(gemini::GeminiCliSource::new(env)),
        Arc::new(grok::GrokSource::new(env)),
        Arc::new(hermes::HermesSource::new(env)),
        Arc::new(kimi_code::KimiCodeSource::new(env)),
        Arc::new(kiro::KiroSource::new(env)),
        Arc::new(oh_my_pi::OhMyPiSource::new(env)),
        Arc::new(openclaw::OpenClawSource::new(env)),
        Arc::new(opencode::OpencodeSource::new(env)),
        Arc::new(pi::PiSource::new(env)),
        Arc::new(prime_agent::PrimeAgentSource::new(env)),
        Arc::new(primecortex::PrimeCortexSource::new(env)),
        Arc::new(qoder::QoderSource::new(env)),
    ]
}
