//! Configuration of the git runner: program, policy, timeouts and limits.

use std::path::PathBuf;
use std::time::Duration;

/// Settings of one [`crate::GitRunner`]. The defaults are the values the server ships with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitConfig {
    /// Program to run, `git` from the `PATH` by default.
    pub program: PathBuf,
    /// Whether git hooks may run. Off for untrusted repositories.
    pub run_hooks: bool,
    /// Whether a repository owned by another user may be opened.
    pub trust_foreign_owner: bool,
    /// Timeout of read-only commands.
    pub read_timeout: Duration,
    /// Timeout of commands that write to the repository.
    pub write_timeout: Duration,
    /// Timeout of merge, rebase, stash and worktree-add commands.
    pub long_timeout: Duration,
    /// Maximum standard output of one command, in bytes.
    pub max_output: usize,
    /// Directory holding the generated `.gitconfig` used for every git call.
    pub home: PathBuf,
    /// Maximum number of git processes running at the same time.
    pub max_concurrent: usize,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            program: PathBuf::from("git"),
            run_hooks: true,
            trust_foreign_owner: false,
            read_timeout: Duration::from_secs(30),
            write_timeout: Duration::from_secs(120),
            long_timeout: Duration::from_secs(300),
            max_output: 16 * 1024 * 1024,
            home: PathBuf::from("git-home"),
            max_concurrent: 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_documented_values() {
        let cfg = GitConfig::default();
        assert_eq!(cfg.program, PathBuf::from("git"));
        assert!(cfg.run_hooks);
        assert!(!cfg.trust_foreign_owner);
        assert_eq!(cfg.read_timeout, Duration::from_secs(30));
        assert_eq!(cfg.write_timeout, Duration::from_secs(120));
        assert_eq!(cfg.long_timeout, Duration::from_secs(300));
        assert_eq!(cfg.max_output, 16 * 1024 * 1024);
        assert_eq!(cfg.home, PathBuf::from("git-home"));
        assert_eq!(cfg.max_concurrent, 4);
    }
}
