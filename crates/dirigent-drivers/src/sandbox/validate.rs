//! Endpoint and mount validation (ADR 0002). Every check runs before the engine is contacted.

use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use super::SandboxError;
use super::config::{Endpoint, SandboxConfig};

/// Well-known host socket paths. Refused unless the operator sets the explicit override.
const HOST_SOCKETS: [&str; 2] = ["/var/run/docker.sock", "/run/docker.sock"];

/// Host paths a workspace may never be or sit inside.
const REFUSED_ROOTS: [&str; 7] = ["/", "/proc", "/sys", "/dev", "/etc", "/run", "/var/run"];

/// Symlink hops followed before the endpoint is refused.
const MAX_LINKS: usize = 40;

/// Validates the configured endpoint and returns its parsed form.
///
/// Accepts `unix://` sockets (rootless Podman or Docker), `tcp://` with TLS client certificates (or plain TCP when
/// `allow_plain_tcp` is set) and `ssh://`. Refuses the well-known host sockets, and any path named `docker.sock`,
/// including a symlink that resolves to one, unless `allow_host_socket_override` is set.
pub fn validate_endpoint(cfg: &SandboxConfig) -> Result<Endpoint, SandboxError> {
    let ep = cfg.endpoint.trim();
    if let Some(path) = ep.strip_prefix("unix://") {
        if !path.starts_with('/') {
            return Err(SandboxError::Endpoint("unix endpoint must be an absolute path".to_owned()));
        }
        check_socket_path(Path::new(path), cfg.allow_host_socket_override)?;
        return Ok(Endpoint::Unix(PathBuf::from(path)));
    }
    if let Some(addr) = ep.strip_prefix("tcp://") {
        if addr.is_empty() {
            return Err(SandboxError::Endpoint("tcp endpoint has no address".to_owned()));
        }
        if cfg.tls.is_none() && !cfg.allow_plain_tcp {
            return Err(SandboxError::Endpoint(
                "tcp endpoint needs TLS client certificates or an explicit plain-TCP allowance".to_owned(),
            ));
        }
        return Ok(Endpoint::Tcp { addr: addr.to_owned(), tls: cfg.tls.clone() });
    }
    if let Some(target) = ep.strip_prefix("ssh://") {
        if target.is_empty() {
            return Err(SandboxError::Endpoint("ssh endpoint has no host".to_owned()));
        }
        return Ok(Endpoint::Ssh(target.to_owned()));
    }
    Err(SandboxError::Endpoint("scheme must be unix://, tcp:// or ssh://".to_owned()))
}

/// Refuses a socket path that is, or resolves through symlinks to, a host Docker socket.
fn check_socket_path(path: &Path, allow_override: bool) -> Result<(), SandboxError> {
    if allow_override {
        return Ok(());
    }
    let mut current = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        if is_refused_socket(&current) {
            return Err(SandboxError::Endpoint(format!(
                "{} is a host Docker socket; use a rootless Podman or Docker socket",
                current.display()
            )));
        }
        match fs::read_link(&current) {
            Ok(target) => {
                current = if target.is_absolute() {
                    target
                } else {
                    current.parent().map_or_else(|| PathBuf::from(&target), |p| p.join(&target))
                };
            }
            Err(_) => break,
        }
    }
    if let Ok(resolved) = fs::canonicalize(path)
        && is_refused_socket(&resolved)
    {
        return Err(SandboxError::Endpoint(format!("{} resolves to a host Docker socket", path.display())));
    }
    Ok(())
}

/// True for the well-known host sockets and any path whose file name is `docker.sock`.
fn is_refused_socket(path: &Path) -> bool {
    let literal = path.to_string_lossy();
    HOST_SOCKETS.contains(&literal.as_ref()) || path.file_name().is_some_and(|n| n == "docker.sock")
}

/// Validates a host path to be mounted into a sandbox container.
///
/// Refuses relative paths, the root and system directories (`/`, `/proc`, `/sys`, `/dev`, `/etc`, `/run`,
/// `/var/run`) and everything under them, the data directory and its parents, and any directory that holds a unix
/// socket. Symlinks are resolved first, so a link to `/etc` is refused.
pub fn validate_mount(src: &Path, data_dir: &Path) -> Result<(), SandboxError> {
    if !src.is_absolute() {
        return Err(SandboxError::Mount(format!("{} is not absolute", src.display())));
    }
    let resolved = fs::canonicalize(src)
        .map_err(|e| SandboxError::Mount(format!("{} cannot be resolved: {e}", src.display())))?;
    for root in REFUSED_ROOTS {
        let r = Path::new(root);
        if resolved == r || (root != "/" && resolved.starts_with(r)) {
            return Err(SandboxError::Mount(format!("{} is a system path", resolved.display())));
        }
    }
    let data = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    if data == resolved || data.starts_with(&resolved) {
        return Err(SandboxError::Mount(format!("{} holds the Dirigent data directory", resolved.display())));
    }
    if holds_socket(&resolved, 3) {
        return Err(SandboxError::Mount(format!("{} holds a unix socket", resolved.display())));
    }
    Ok(())
}

/// True when `dir` or a directory under it, up to `depth` levels, contains a unix socket.
fn holds_socket(dir: &Path, depth: usize) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_socket() {
            return true;
        }
        if ft.is_dir() && depth > 0 && holds_socket(&entry.path(), depth - 1) {
            return true;
        }
    }
    false
}
