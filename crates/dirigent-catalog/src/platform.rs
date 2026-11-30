//! Platform keys name the download targets of catalog entries (`linux-x86_64`, `darwin-aarch64`, ...).

use std::fmt;

/// The eight platform keys the ACP registry uses. Only these are accepted.
const KEYS: [&str; 8] = [
    "linux-x86_64",
    "linux-aarch64",
    "linux-x86_64-musl",
    "linux-aarch64-musl",
    "darwin-x86_64",
    "darwin-aarch64",
    "windows-x86_64",
    "windows-aarch64",
];

/// A platform key that names a download target.
///
/// A value of this type is always one of the eight accepted keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlatformKey(&'static str);

impl PlatformKey {
    /// Returns the key if `text` is one of the eight accepted keys, `None` otherwise.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        KEYS.iter().copied().find(|key| *key == text).map(Self)
    }

    /// The key of the running binary, or `None` on a platform no catalog target covers.
    #[must_use]
    pub fn host() -> Option<Self> {
        let arch = if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else {
            return None;
        };
        let os = if cfg!(target_os = "linux") {
            "linux"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            return None;
        };
        let musl = if os == "linux" && cfg!(target_env = "musl") { "-musl" } else { "" };
        Self::parse(&format!("{os}-{arch}{musl}"))
    }

    /// The key as written in catalog data.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        self.0
    }

    /// Whether the key names a musl build.
    #[must_use]
    pub fn is_musl(&self) -> bool {
        self.0.ends_with("-musl")
    }
}

impl fmt::Display for PlatformKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
