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
#[cfg(unix)]
pub mod login;
pub mod platform;
pub mod runtime;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod validate;

pub use archive::{ArchiveFormat, UnpackLimits, UnpackReport, unpack};
pub use builtin::{Catalog, parse_jsonl};
pub use error::{ArchiveError, FetchError};
pub use fetch::{DownloadPolicy, Downloader, FetchRequest, FetchSource, Fetched, Mirror, Progress};
#[cfg(unix)]
pub use login::{
    LoginCommand, LoginError, LoginHandle, LoginLimits, LoginRunner, LoginStatus, find_urls, strip_ansi,
};
pub use platform::PlatformKey;
pub use runtime::{RuntimeId, RuntimeSpec, RuntimeTarget};
pub use validate::{Rules, SpecError, SpecIssue, validate_spec};
