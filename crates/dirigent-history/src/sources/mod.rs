//! The built-in history sources, one module per agent.
//!
//! Adding a source: create `sources/<agent>/mod.rs` with a type that implements [`crate::HistorySource`] and a
//! `pub const AGENT_ID`, add it to [`builtin`], and give it fixture tests under `tests/` (see
//! `docs/plans/P1-history-parsers.md`, "Rules for every parser task"). [`claude`] is the reference implementation.

pub mod claude;
pub mod codex;
pub mod gemini;
pub mod pi;

pub(crate) mod pi_family;
pub mod kiro;
pub mod grok;
pub mod cline;

use std::sync::Arc;

use crate::env::SourceEnv;
use crate::source::HistorySource;

/// Every built-in source, resolved against `env`, in a stable order.
#[must_use]
pub fn builtin(env: &SourceEnv) -> Vec<Arc<dyn HistorySource>> {
    vec![Arc::new(claude::ClaudeCodeSource::new(env)), Arc::new(codex::CodexSource::new(env))]
    vec![Arc::new(claude::ClaudeCodeSource::new(env)), Arc::new(gemini::GeminiCliSource::new(env))]
    vec![Arc::new(claude::ClaudeCodeSource::new(env)), Arc::new(pi::PiSource::new(env))]
    vec![Arc::new(claude::ClaudeCodeSource::new(env)), Arc::new(kiro::KiroSource::new(env))]
    vec![Arc::new(claude::ClaudeCodeSource::new(env)), Arc::new(grok::GrokSource::new(env))]
    vec![Arc::new(claude::ClaudeCodeSource::new(env)), Arc::new(cline::ClineSource::new(env))]
}
