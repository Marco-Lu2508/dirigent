//! Where sources look for agent data: a home directory and a set of environment variables.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The home directory and environment variables a source resolves its directories from.
///
/// Agents honour relocation variables (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, ...). A source asks this value instead
/// of the process environment, so the server can pass each agent the environment it launches that agent with,
/// and tests can point sources at fixture directories without touching the real home directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceEnv {
    home: Option<PathBuf>,
    vars: HashMap<OsString, OsString>,
}

impl SourceEnv {
    /// An environment with the given home directory and no variables.
    #[must_use]
    pub fn new(home: Option<PathBuf>) -> Self {
        Self { home, vars: HashMap::new() }
    }

    /// The environment of the current process: `HOME` (or `USERPROFILE` on Windows) and every variable.
    #[must_use]
    pub fn from_process() -> Self {
        let vars: HashMap<OsString, OsString> = std::env::vars_os().collect();
        let home = ["HOME", "USERPROFILE"]
            .iter()
            .find_map(|key| vars.get(OsStr::new(key)).filter(|value| !value.is_empty()))
            .map(PathBuf::from);
        Self { home, vars }
    }

    /// The same environment with one more variable.
    #[must_use]
    pub fn with_var(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.vars.insert(key.into(), value.into());
        self
    }

    /// The home directory, if known.
    #[must_use]
    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// A variable's value. An empty value counts as unset, the way agents treat it.
    #[must_use]
    pub fn var(&self, key: &str) -> Option<&OsStr> {
        self.vars.get(OsStr::new(key)).map(OsString::as_os_str).filter(|value| !value.is_empty())
    }

    /// `~` and `~/rest` resolved against the home directory; anything else unchanged.
    #[must_use]
    pub fn expand_tilde(&self, value: &OsStr) -> PathBuf {
        let Some(home) = self.home() else { return PathBuf::from(value) };
        match value.to_str() {
            Some("~") => home.to_path_buf(),
            Some(text) => {
                text.strip_prefix("~/").map_or_else(|| PathBuf::from(value), |rest| home.join(rest))
            }
            None => PathBuf::from(value),
        }
    }

    /// The directory named by `key`, tilde-expanded, or `default` joined onto the home directory.
    /// `None` when the variable is unset and the home directory is unknown.
    #[must_use]
    pub fn dir_or_home(&self, key: &str, default: &str) -> Option<PathBuf> {
        match self.var(key) {
            Some(value) => Some(self.expand_tilde(value)),
            None => self.home().map(|home| home.join(default)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_override_the_home_default_and_empty_values_are_unset() {
        let env = SourceEnv::new(Some(PathBuf::from("/home/dev")));
        assert_eq!(env.dir_or_home("CLAUDE_CONFIG_DIR", ".claude"), Some(PathBuf::from("/home/dev/.claude")));
        let env = env.with_var("CLAUDE_CONFIG_DIR", "~/alt");
        assert_eq!(env.dir_or_home("CLAUDE_CONFIG_DIR", ".claude"), Some(PathBuf::from("/home/dev/alt")));
        let env = env.with_var("CLAUDE_CONFIG_DIR", "");
        assert_eq!(env.var("CLAUDE_CONFIG_DIR"), None);
        assert_eq!(SourceEnv::new(None).dir_or_home("X", ".x"), None);
    }

    #[test]
    fn tilde_expansion_only_touches_a_leading_tilde() {
        let env = SourceEnv::new(Some(PathBuf::from("/h")));
        assert_eq!(env.expand_tilde(OsStr::new("~")), PathBuf::from("/h"));
        assert_eq!(env.expand_tilde(OsStr::new("~/a")), PathBuf::from("/h/a"));
        assert_eq!(env.expand_tilde(OsStr::new("~other/a")), PathBuf::from("~other/a"));
        assert_eq!(env.expand_tilde(OsStr::new("/abs")), PathBuf::from("/abs"));
    }
}
