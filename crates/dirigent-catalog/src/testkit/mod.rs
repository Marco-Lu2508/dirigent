//! Test kit: a local HTTP fixture server and archive builders, including malicious archives.
//!
//! The fixture server binds 127.0.0.1 only and counts requests per path, so tests can prove that a cache or seed
//! hit made no network request. Nothing here touches the real network.

mod archives;
mod fake_npm;
mod fake_uv;
mod registry;
mod server;

pub use archives::{Entry, MaliciousKind, build_raw_zip_entry, build_tar_bz2, build_tar_gz, build_zip};
pub use fake_npm::FakeNpm;
pub use fake_uv::FakeUv;
pub use registry::{FixturePackage, FixtureRegistry, sri};
pub use server::{FixtureServer, Route};
