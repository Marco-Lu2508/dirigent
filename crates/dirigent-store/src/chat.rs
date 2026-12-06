//! Chat extras storage: quick messages, session tags, session mentions and share links.
//!
//! The schema lives in migration 0004. Each submodule owns one table family; this module only declares them.

pub mod mentions;
pub mod quick_messages;
pub mod session_tags;
pub mod share_links;
