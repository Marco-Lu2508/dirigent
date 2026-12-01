//! Agent catalog engine: secure downloads into a content-addressed cache, and safe archive unpacking.
//!
//! The download path ([`fetch`]) enforces size, time, redirect and address limits and verifies sha256 before any
//! byte is used. The unpacking path ([`archive`]) refuses traversal, link escapes, device files and zip bombs and
//! never writes outside its destination. The `testkit` feature adds a local fixture server and malicious archive
//! builders for tests; no test uses the network.

pub mod archive;
pub mod builtin;
pub mod error;
pub mod fetch;
pub mod import;
pub mod install_error;
#[cfg(unix)]
pub mod login;
pub mod npm;
pub mod platform;
pub mod range;
pub mod runtime;
pub mod script;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod uv;
pub mod validate;

pub use archive::{ArchiveFormat, UnpackLimits, UnpackReport, unpack};
pub use builtin::{Catalog, parse_jsonl};
pub use error::{ArchiveError, FetchError};
pub use fetch::{DownloadPolicy, Downloader, FetchRequest, FetchSource, Fetched, Mirror, Progress};
pub use install_error::InstallError;
#[cfg(unix)]
pub use login::{
    LoginCommand, LoginError, LoginHandle, LoginLimits, LoginRunner, LoginStatus, find_urls, strip_ansi,
};
pub use npm::{InstallEnv, NpmInstalled, install_npm, reinstall_offline};
pub use platform::PlatformKey;
pub use range::{RangeError, node_range_satisfied};
pub use runtime::{RuntimeHandle, RuntimeId, RuntimeMode, RuntimeSpec, RuntimeTarget, Runtimes};
pub use script::{ScriptInstalled, ScriptOpts, install_script};
pub use uv::{UvInstalled, install_uv};
pub use validate::{Rules, SpecError, SpecIssue, validate_spec};
