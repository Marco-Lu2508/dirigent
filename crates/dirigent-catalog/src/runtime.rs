//! Managed runtimes: the pinned Node.js and uv downloads that install steps may need.

use std::collections::BTreeMap;

use dirigent_types::catalog::ArchiveFormat;
use serde::{Deserialize, Serialize};

/// The runtimes Dirigent can manage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeId {
    /// Node.js, for npm-distributed agents.
    Node,
    /// uv, for Python-distributed agents.
    Uv,
}

/// A pinned runtime release with one download per platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSpec {
    /// Which runtime this is.
    pub id: RuntimeId,
    /// Exact version.
    pub version: String,
    /// The npm version bundled with it, for Node.
    #[serde(default)]
    pub npm: Option<String>,
    /// Downloads by platform key.
    pub targets: BTreeMap<String, RuntimeTarget>,
}

/// One platform's runtime download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeTarget {
    /// HTTPS URL.
    pub url: String,
    /// SHA-256, 64 lowercase hex digits.
    pub sha256: String,
    /// Archive format.
    pub format: ArchiveFormat,
    /// Path of the program inside the unpacked tree.
    pub cmd: String,
    /// Directory inside the unpacked tree that holds the binaries.
    pub bin_dir: String,
}
