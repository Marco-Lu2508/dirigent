//! Server configuration: what the operator can set and the defaults.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

/// Default lifetime of a browser session: 30 days.
pub const DEFAULT_SESSION_TTL: Duration = Duration::from_hours(30 * 24);

/// Runtime configuration of the server.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct ServerConfig {
    /// Address the HTTP listener binds to.
    pub listen: SocketAddr,
    /// Directory holding the SQLite database and other durable state.
    pub data_dir: PathBuf,
    /// Access token configured by the operator. `None` means: use the stored hash, or generate one on first start.
    pub access_token: Option<String>,
    /// Whether the session cookie carries the `Secure` attribute. Default `true`; the only way back is the
    /// explicit loopback development exception in [`secure_cookies_for`].
    pub secure_cookies: bool,
    /// Whether new catalog ACP sessions run sandboxed by default whenever a sandbox endpoint is configured
    /// (`DIRIGENT_SANDBOX_DEFAULT=0` turns the default off; an explicit per-session choice and `sandbox.mode=on`
    /// still win). When the default cannot be met, the session runs on the host with a loud warning instead of
    /// failing silently.
    pub sandbox_default: bool,
    /// Whether the client address is taken from the first `X-Forwarded-For` entry.
    pub trust_proxy: bool,
    /// Working directory for sessions that do not name one.
    pub default_cwd: PathBuf,
    /// How long a browser session stays valid after it was last issued.
    pub session_ttl: Duration,
    /// Whether the cross-agent history (list, search, Dirigent's own sessions) runs. `DIRIGENT_HISTORY=0` turns it off.
    pub history_enabled: bool,
    /// How long a session-export download token stays valid.
    pub export_token_ttl: Duration,
    /// Where history sources look for the agents' session stores. `None` means the process's own home and
    /// environment; tests give a synthetic one.
    pub history_env: Option<dirigent_history::SourceEnv>,
    /// Read-only directories that offline installs of catalog agents may take artifacts from (`DIRIGENT_SEED_DIR`).
    pub seed_dirs: Vec<PathBuf>,
    /// Runtime settings of the git service: program, hook policy, timeouts and limits.
    pub git: dirigent_git::GitConfig,
    /// Longest allowed delegation chain (1..=8, clamped), see
    /// `dirigent_sched::delegation::guard`. Default 1: a session may delegate, a
    /// delegated child may not delegate further.
    pub delegation_depth: u32,
}

impl ServerConfig {
    /// A configuration for `data_dir` with local defaults: listen on `127.0.0.1:3080`, no configured token,
    /// `Secure` cookies on, no proxy trust, the data directory as default working directory and a 30-day TTL.
    #[must_use]
    pub fn new(data_dir: PathBuf) -> Self {
        let git =
            dirigent_git::GitConfig { home: data_dir.join("git-home"), ..dirigent_git::GitConfig::default() };
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 3080)),
            git,
            default_cwd: data_dir.clone(),
            data_dir,
            access_token: None,
            secure_cookies: true,
            sandbox_default: true,
            trust_proxy: false,
            session_ttl: DEFAULT_SESSION_TTL,
            history_enabled: true,
            export_token_ttl: crate::exports::TOKEN_TTL,
            history_env: None,
            seed_dirs: Vec::new(),
            delegation_depth: dirigent_sched::delegation::guard::MAX_DEPTH,
        }
    }

    /// Directory of the history catalog and full-text index: `<data_dir>/index`.
    #[must_use]
    pub fn history_dir(&self) -> PathBuf {
        self.data_dir.join("index")
    }

    /// Path of the SQLite database inside `data_dir`.
    #[must_use]
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("dirigent.sqlite3")
    }
}

/// Whether the session cookie is `Secure` for a listener on `listen`.
///
/// `Secure` is the default. The single documented exception is loopback development without TLS:
/// `DIRIGENT_ALLOW_INSECURE_COOKIE=1` on a loopback listen address. On any non-loopback address the
/// exception does not apply, so a LAN deployment can never silently drop the attribute by setting it.
#[must_use]
pub fn secure_cookies_for(listen: SocketAddr, allow_insecure_cookie: bool) -> bool {
    !(allow_insecure_cookie && listen.ip().is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_cookie_is_the_default() {
        let config = ServerConfig::new(PathBuf::from("/tmp/data"));
        assert!(config.secure_cookies, "the constructor default must be Secure");
    }

    #[test]
    fn insecure_cookie_exception_is_loopback_only() {
        let loopback: SocketAddr = "127.0.0.1:3080".parse().expect("addr");
        let lan: SocketAddr = "192.168.1.10:3080".parse().expect("addr");
        let any: SocketAddr = "0.0.0.0:3080".parse().expect("addr");
        assert!(!secure_cookies_for(loopback, true), "explicit loopback dev exception applies");
        assert!(secure_cookies_for(loopback, false));
        assert!(secure_cookies_for(lan, true), "the exception must not apply off loopback");
        assert!(secure_cookies_for(any, true), "a wildcard listener is not loopback-only");
    }
}
