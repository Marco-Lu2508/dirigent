//! Read-only exports of a transcript: Markdown and one self-contained HTML page (P2 chat extras, CX5).
//!
//! Both renderers take the [`dirigent_types::Transcript`] model and return a `String`. They never call a driver
//! or touch the store. Tool-call inputs and every raw field the transcript holds beyond the text shown are left
//! out, so a shared file cannot leak them.

pub mod envelope;
pub mod html;
pub mod import;
pub mod markdown;

pub use envelope::{Envelope, read_envelope, write_envelope};
pub use html::render_html;
pub use markdown::render_markdown;
