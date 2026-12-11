//! Typed errors of the install engine for npm agents. Messages never carry URL query strings or env values.

use std::path::PathBuf;

use thiserror::Error;

use crate::error::{ArchiveError, FetchError};
use crate::range::RangeError;

/// Why an npm install could not be completed.
#[derive(Debug, Error)]
pub enum InstallError {
    /// The lockfile entry for the pinned package does not carry the pinned integrity. The install was removed.
    #[error("integrity mismatch for {package}: expected {expected}, lockfile has {actual}")]
    Integrity {
        /// The package whose entry differs.
        package: String,
        /// The pinned `sha512-` integrity.
        expected: String,
        /// The integrity found in the lockfile, or `missing`.
        actual: String,
    },
    /// The installed package does not provide the expected program under `node_modules/.bin`.
    #[error("package {package} does not provide the program {bin:?}")]
    BinMissing {
        /// The package that was installed.
        package: String,
        /// The program that was expected.
        bin: String,
    },
    /// A Node.js runtime is required and its version does not satisfy the package's `node` range.
    #[error("needs Node.js {range} (have {have})")]
    NeedsRuntime {
        /// The `engines.node` range the package declares.
        range: String,
        /// The version that was checked, or `none` when no Node is on the search path.
        have: String,
    },
    /// A program that system mode needs is not on the search path.
    #[error("{program} is not on PATH (runtimes.node=system)")]
    SystemMissing {
        /// The program that was searched for: `node` or `npm`.
        program: &'static str,
    },
    /// The install cannot proceed without the network: these pieces are not in the cache or a seed directory.
    #[error("offline: missing {missing:?}")]
    Offline {
        /// Human-readable names of what is missing.
        missing: Vec<String>,
    },
    /// `npm` exited with a failure. `stderr` is trimmed to its last lines and holds no secrets from the environment.
    #[error("npm {step} failed: {stderr}")]
    Npm {
        /// Which npm invocation failed, such as `install` or `rebuild`.
        step: &'static str,
        /// The last lines of npm's standard error.
        stderr: String,
    },
    /// `uv` exited with a failure. `stderr` is trimmed to its last lines and holds no secrets from the environment.
    #[error("uv {step} failed: {stderr}")]
    Uv {
        /// Which uv invocation failed, such as `tool install`.
        step: &'static str,
        /// The last lines of uv's standard error.
        stderr: String,
    },
    /// Several programs were installed and the entry names none of them.
    #[error("package {package} installed several programs {candidates:?} and the entry has no `cmd`")]
    AmbiguousCommand {
        /// The package that was installed.
        package: String,
        /// The executables found, sorted.
        candidates: Vec<String>,
    },
    /// An unpinned install script needs the user's confirmation of this text first. Nothing was run.
    #[error("confirmation required: {text}")]
    ConfirmationRequired {
        /// The text the user must confirm.
        text: String,
    },
    /// A version other than the catalog pin was requested without `accept_unreviewed`. Nothing was installed.
    #[error(
        "version {requested:?} is not reviewed (the catalog pins {pinned:?}); pass accept_unreviewed to install it anyway"
    )]
    UnreviewedVersion {
        /// The requested version.
        requested: String,
        /// The version the catalog pins.
        pinned: String,
    },
    /// The requested version cannot be installed from this entry: it carries no artifact for it. Nothing was
    /// activated — the installer never reports the pinned version as the requested one.
    #[error("cannot install version {requested:?} from this entry (it provides {pinned:?})")]
    VersionUnavailable {
        /// The requested version.
        requested: String,
        /// What the entry provides instead.
        pinned: String,
    },
    /// The install built a different version than the one that was asked for. Nothing was activated.
    #[error("installed version {actual:?} does not match the requested version {requested:?}")]
    VersionMismatch {
        /// The requested version.
        requested: String,
        /// The version that was actually built.
        actual: String,
    },
    /// The install script exited with a failure.
    #[error("install script failed (exit {code:?}): {tail}")]
    Script {
        /// The exit code, `None` when a signal ended it.
        code: Option<i32>,
        /// The last lines of the script's output.
        tail: String,
    },
    /// The install script ran out of time and was killed with its children.
    #[error("install script timed out after {secs} s")]
    Timeout {
        /// The limit that was exceeded, in seconds.
        secs: u64,
    },
    /// Reinstall from the saved lockfile was requested, but none exists.
    #[error("no saved lockfile at {0}")]
    NoLockfile(PathBuf),
    /// A runtime or a tarball could not be fetched.
    #[error(transparent)]
    Fetch(#[from] FetchError),
    /// A runtime archive was refused or could not be unpacked.
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    /// The unpacked runtime does not look like an executable of its platform.
    #[error("runtime {id} is not a valid executable: {reason}")]
    RuntimeInvalid {
        /// The runtime's name, such as `node`.
        id: &'static str,
        /// What is wrong with the program.
        reason: &'static str,
    },
    /// A `node` range could not be read.
    #[error(transparent)]
    Range(#[from] RangeError),
    /// A local file-system failure in the install prefix.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Another install, update or uninstall of this agent holds the lock, possibly in another process.
    #[error("another operation on this agent is running")]
    Busy,
    /// The new version started but failed its check. It was removed and the previous version stays active.
    #[error("the new version failed its check: {0}")]
    VerifyFailed(String),
    /// The active version cannot be removed while others are installed.
    #[error("version {0} is active; activate another version first")]
    ActiveVersion(String),
    /// The agent, or this version of it, has no managed install.
    #[error("not installed: {0}")]
    NotInstalled(String),
    /// The job was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// A version or agent name is not one plain path component.
    #[error("invalid name: {0:?}")]
    InvalidName(String),
    /// This install method is not implemented for the requested setting.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
}
