//! Agent catalog engine: secure downloads into a content-addressed cache, and safe archive unpacking.
//!
//! The download path ([`fetch`]) enforces size, time, redirect and address limits and verifies sha256 before any
//! byte is used. The unpacking path ([`archive`]) refuses traversal, link escapes, device files and zip bombs and
//! never writes outside its destination. The `testkit` feature adds a local fixture server and malicious archive
//! builders for tests; no test uses the network.

pub mod agent_env;
pub mod archive;
pub mod builtin;
pub mod confirm;
pub mod error;
pub mod fetch;
pub mod import;
pub mod install;
pub mod install_error;
pub mod jobs;
pub mod layout;
#[cfg(unix)]
pub mod login;
pub mod npm;
pub mod platform;
pub mod preflight;
pub mod range;
pub mod resolve;
pub mod runtime;
pub mod script;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod update;
pub mod uv;
pub mod validate;

pub use archive::{ArchiveFormat, UnpackLimits, UnpackReport, unpack};
pub use builtin::{Catalog, parse_jsonl};
pub use error::{ArchiveError, FetchError};
pub use fetch::{DownloadPolicy, Downloader, FetchRequest, FetchSource, Fetched, Mirror, Progress};
pub use install::{
    InstallEvents, InstallOptions, InstalledRecord, Installer, NoEvents, RuntimeUsed, Verifier,
};
pub use install_error::InstallError;
pub use jobs::{JobContext, JobHandle, JobResult, Jobs};
pub use layout::Layout;
#[cfg(unix)]
pub use login::{
    LoginCommand, LoginError, LoginHandle, LoginLimits, LoginRunner, LoginStatus, find_urls, strip_ansi,
};
pub use npm::{InstallEnv, NpmInstalled, install_npm, reinstall_offline};
pub use platform::PlatformKey;
pub use preflight::{Preflight, ProbeRunner};
pub use range::{RangeError, node_range_satisfied};
pub use resolve::{NoSecrets, ResolveError, ResolvedLaunch, Resolver, SecretResolver};
pub use runtime::{RuntimeHandle, RuntimeId, RuntimeMode, RuntimeSpec, RuntimeTarget, Runtimes};
pub use script::{ScriptInstalled, ScriptOpts, install_script};
pub use update::{UpdateCheck, UpdateChecker, UpdateError};
pub use uv::{UvInstalled, install_uv};
pub use validate::{Rules, SpecError, SpecIssue, validate_spec};
