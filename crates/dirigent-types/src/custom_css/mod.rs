//! Custom CSS sanitiser (P5 look, PFL8, D10), shared by the server (authoritative, before storage) and the UI (preview).
//!
//! The grammar is an allow-list in `grammar`; the rule writer and the refusal kinds are in `rules`. Both crates call the
//! same [`sanitise`] function, so they can never disagree about what is accepted.

mod grammar;
mod rules;

pub use rules::{INPUT_MAX, RULES_MAX, SCOPE_CLASS, SanitiseError, sanitise};
