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
    /// This install method is not implemented for the requested setting.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
}
