//! Pure helpers of the remote suite: the pinned `known_hosts` line, the identity check and the mapping of `ssh`
//! failures to errors a person can act on. The unit tests run locally; the SSH tests in `hermes_remote.rs` use the
//! same helpers in the CI container pair.

use std::fmt;
use std::path::Path;

/// Why a remote Hermes cannot be used over SSH, in terms the user can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteError {
    /// The per-run private key file does not exist.
    MissingKey(String),
    /// The host key differs from the pinned one, or was never confirmed.
    HostKeyRefused,
    /// The server does not accept any offered key.
    KeyRejected,
    /// The host or port cannot be reached.
    Unreachable,
    /// Another `ssh` failure; carries its first stderr line.
    Other(String),
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingKey(path) => {
                write!(f, "SSH key {path} does not exist; generate the per-run key pair first")
            }
            Self::HostKeyRefused => write!(
                f,
                "the remote host key is not the pinned one; confirm the host key on first connection or refuse the change"
            ),
            Self::KeyRejected => write!(
                f,
                "the remote host does not accept the SSH key; check the key and the remote authorized_keys"
            ),
            Self::Unreachable => write!(f, "the remote SSH host cannot be reached"),
            Self::Other(line) => write!(f, "ssh failed: {line}"),
        }
    }
}

/// The `known_hosts` line that pins `host_pattern` to one host key. A comment on the key is dropped.
///
/// # Errors
/// Returns [`RemoteError::Other`] when the pattern is empty or has whitespace, or the key is not `type base64`.
pub fn pinned_known_hosts(host_pattern: &str, host_key: &str) -> Result<String, RemoteError> {
    let mut fields = host_key.split_whitespace();
    let (Some(key_type), Some(blob)) = (fields.next(), fields.next()) else {
        return Err(RemoteError::Other("a host key needs a type and a base64 blob".to_owned()));
    };
    let valid_type = key_type.starts_with("ssh-") || key_type.starts_with("ecdsa-");
    let valid_blob = !blob.is_empty() && blob.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c));
    if host_pattern.is_empty() || host_pattern.chars().any(char::is_whitespace) || !valid_type || !valid_blob
    {
        return Err(RemoteError::Other(format!("invalid known_hosts entry for {host_pattern:?}")));
    }
    Ok(format!("{host_pattern} {key_type} {blob}\n"))
}

/// The port of a gateway URL such as `ws://127.0.0.1:41639/api/ws`, as `hermes gateway attach --json` prints it.
#[must_use]
pub fn port_of_gateway_url(url: &str) -> Option<u16> {
    let authority = url.split_once("://")?.1.split('/').next()?;
    authority.rsplit_once(':')?.1.parse().ok()
}

/// Checks that the per-run private key exists before `ssh` runs, so a missing key is named rather than reported as
/// a generic authentication failure.
///
/// # Errors
/// Returns [`RemoteError::MissingKey`] with the path when no file exists there.
pub fn check_identity(path: &Path) -> Result<(), RemoteError> {
    if path.is_file() { Ok(()) } else { Err(RemoteError::MissingKey(path.display().to_string())) }
}

/// Maps the stderr of a failed `ssh` call to a [`RemoteError`]. Unknown output keeps its first non-empty line.
#[must_use]
pub fn classify_ssh_failure(stderr: &str) -> RemoteError {
    const HOST_KEY: [&str; 2] = ["REMOTE HOST IDENTIFICATION HAS CHANGED", "Host key verification failed"];
    const UNREACHABLE: [&str; 4] =
        ["Could not resolve hostname", "Connection refused", "Connection timed out", "No route to host"];
    if HOST_KEY.iter().any(|marker| stderr.contains(marker)) {
        return RemoteError::HostKeyRefused;
    }
    if stderr.contains("Permission denied (publickey") {
        return RemoteError::KeyRejected;
    }
    if UNREACHABLE.iter().any(|marker| stderr.contains(marker)) {
        return RemoteError::Unreachable;
    }
    let first = stderr.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("no output");
    RemoteError::Other(first.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl dirigent-ci";

    #[test]
    fn pinned_entry_keeps_type_and_blob_and_drops_the_comment() {
        assert_eq!(
            pinned_known_hosts("[hermes-remote]:2222", KEY).unwrap(),
            "[hermes-remote]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n"
        );
    }

    #[test]
    fn pinned_entry_rejects_malformed_input() {
        assert!(pinned_known_hosts("", KEY).is_err());
        assert!(pinned_known_hosts("two words", KEY).is_err());
        assert!(pinned_known_hosts("host", "ssh-ed25519").is_err());
        assert!(pinned_known_hosts("host", "rsa AAAA").is_err());
        assert!(pinned_known_hosts("host", "ssh-ed25519 AA$A").is_err());
    }

    #[test]
    fn the_gateway_port_comes_from_the_attach_url() {
        // The shape `hermes gateway attach --json` printed on v0.23.3; the port differs on every start.
        assert_eq!(port_of_gateway_url("ws://127.0.0.1:41639/api/ws"), Some(41639));
        assert_eq!(port_of_gateway_url("ws://127.0.0.1:8/api/ws"), Some(8));
        assert_eq!(port_of_gateway_url("ws://127.0.0.1/api/ws"), None);
        assert_eq!(port_of_gateway_url("127.0.0.1:41639"), None);
        assert_eq!(port_of_gateway_url("ws://127.0.0.1:99999/api/ws"), None);
    }

    #[test]
    fn missing_key_is_named_in_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("dirigent_ed25519");
        let err = check_identity(&key).unwrap_err();
        assert!(matches!(err, RemoteError::MissingKey(_)));
        assert!(err.to_string().contains("dirigent_ed25519"));
        std::fs::write(&key, "synthetic").unwrap();
        assert!(check_identity(&key).is_ok());
    }

    #[test]
    fn ssh_failures_map_to_clear_errors() {
        let changed = "@@@@@@@@@@@\nWARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\n";
        assert_eq!(classify_ssh_failure(changed), RemoteError::HostKeyRefused);
        assert_eq!(classify_ssh_failure("Host key verification failed.\n"), RemoteError::HostKeyRefused);
        assert_eq!(
            classify_ssh_failure("dirigent@hermes-remote: Permission denied (publickey).\n"),
            RemoteError::KeyRejected
        );
        assert_eq!(
            classify_ssh_failure("ssh: connect to host 127.0.0.1 port 2222: Connection refused"),
            RemoteError::Unreachable
        );
        assert_eq!(
            classify_ssh_failure("\n  odd failure\nmore\n"),
            RemoteError::Other("odd failure".to_owned())
        );
    }
}
