//! Interface message catalogues for Dirigent (ADR 0005).
//!
//! Ten languages, flat keys, English as the source of truth. The catalogues are embedded in the binary with
//! `include_str!`, so the crate compiles for `wasm32` and never touches the file system at run time.

mod catalogue;
mod direction;
mod lookup;

pub use catalogue::Catalogue;
pub use direction::Direction;
mod format;

pub use format::{CalendarDate, format_date, format_iso_date, format_number};
pub use lookup::{Locale, t};

/// Errors of the locale catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum I18nError {
    /// The tag is not one of the ten supported tags. The tag is deliberately not part of the message.
    #[error("unknown locale")]
    UnknownLocale,
    /// A bundled catalogue file is not valid TOML or holds a value that is not a string. Carries the language tag.
    #[error("catalogue for {0} is malformed")]
    Malformed(&'static str),
}
