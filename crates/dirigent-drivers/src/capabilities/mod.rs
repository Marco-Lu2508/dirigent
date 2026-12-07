//! Capability inventory (P4 PB15, CAP-01): what an agent has installed, read from the agent's OWN listing command.
//!
//! - Hermes: `hermes skills list` ([`parse_hermes`]); Pi: `pi list` ([`parse_pi`]); ACP agents: the metadata of the
//!   `session/new` answer ([`parse_acp`], fed through [`AcpSource`]), no extra process.
//! - [`CapabilityProbe`] runs the listing command: the environment is built from an allow-list (no `DIRIGENT_*`, no
//!   secret inheritance), a 10 s timeout kills the WHOLE process group and reaps the child, stdout is capped at
//!   1 MiB, and only the agent's configured executable is ever run.
//! - [`InventoryCache`] keeps the snapshot for 60 s; `refresh()` forces a new probe.
//!
//! The parsers are strict and bounded: every line is cleaned of ANSI escapes and control characters, lines over
//! [`MAX_LINE_BYTES`] are skipped, names must pass [`valid_name`], a repeated (kind, name) keeps the first entry and
//! at most [`MAX_CAPABILITIES`] entries come out. [`Parsed::truncated`] says more were present; the probe then fails
//! with [`CapabilityError::TooManyEntries`] instead of returning a partial inventory.

mod cache;
mod guard;
mod parse_acp;
mod parse_hermes;
mod parse_pi;
mod probe;
mod run;
mod text;

pub use self::cache::{CACHE_TTL, Clock, InventoryCache, InventorySource, SystemClock};
pub use self::guard::{ALLOWED_ENV, check_unprivileged, child_env, resolve_program};
pub use self::parse_acp::{AcpSource, parse_acp};
pub use self::parse_hermes::parse_hermes;
pub use self::parse_pi::parse_pi;
pub use self::probe::{CapabilityProbe, DEFAULT_MAX_STDOUT, DEFAULT_TIMEOUT, Flavor};
pub use self::text::{Parsed, clean_text, valid_name};

/// The most capabilities one parser returns.
pub const MAX_CAPABILITIES: usize = 1000;
/// Lines longer than this many bytes are skipped by the text parsers.
pub const MAX_LINE_BYTES: usize = 4096;
/// Longest accepted capability name, in bytes.
pub const MAX_NAME_BYTES: usize = 128;
/// Longest accepted version, in bytes.
pub const MAX_VERSION_BYTES: usize = 64;
/// Longest accepted source, in bytes.
pub const MAX_SOURCE_BYTES: usize = 512;
/// Input a parser accepts at all; larger text is refused with [`ParseError::InputTooLarge`].
pub const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;

/// Why a capability listing could not be produced. No variant carries a partial inventory.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CapabilityError {
    /// The listing command ran longer than the timeout; its process group was killed.
    #[error("the listing command timed out")]
    Timeout,
    /// The listing command printed more than the stdout cap.
    #[error("the listing command printed too much output")]
    OutputTooLarge,
    /// The requested binary is not the agent's configured command.
    #[error("refused: {0}")]
    Refused(String),
    /// The configured command does not exist or is not an executable file.
    #[error("agent executable not found: {0}")]
    NotFound(String),
    /// Dirigent runs as root; the probe refuses unless the operator allowed it.
    #[error("refusing to run an agent command as a privileged user")]
    Privileged,
    /// This agent has no listing command (remote transports, no metadata seen yet).
    #[error("not supported: {0}")]
    Unsupported(String),
    /// The process could not be started or read.
    #[error("could not run the listing command: {0}")]
    Spawn(String),
    /// The command exited with a failure; `stderr` is cleaned and at most 500 characters.
    #[error("the listing command failed (exit {code:?})")]
    Failed {
        /// Exit code; `None` when a signal ended the process.
        code: Option<i32>,
        /// Start of the command's stderr, cleaned of control characters.
        stderr: String,
    },
    /// The output did not have the documented shape.
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// The listing holds more than [`MAX_CAPABILITIES`] entries.
    #[error("the listing has more than {MAX_CAPABILITIES} entries")]
    TooManyEntries,
}

/// The output of a listing command did not have the documented shape.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    /// Hermes output without a skills table header.
    #[error("no skills table found")]
    NoTable,
    /// Pi output with neither a package heading nor the empty-list line.
    #[error("no package list found")]
    NoPackageList,
    /// ACP metadata that is not valid JSON.
    #[error("metadata is not valid JSON")]
    NotJson,
    /// ACP metadata that is JSON but not an object, or a capabilities value of the wrong type.
    #[error("metadata has an unexpected shape")]
    WrongShape,
    /// The input is larger than [`MAX_INPUT_BYTES`].
    #[error("the input is too large")]
    InputTooLarge,
}
