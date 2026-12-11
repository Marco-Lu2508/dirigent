//! The operator subcommands: `healthcheck` (probe the running server), `token rotate` (replace the access token) and
//! `agents` (list, check, install, prefetch and sign in the catalog's agents; see [`agents`]).

pub mod agents;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use dirigent_store::Store;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::auth::{TOKEN_HASH_SETTING, hash_token, random_token};
use crate::startup::StartupError;

/// How long the healthcheck waits for the connection and the response.
pub const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Upper bound on the bytes the healthcheck reads. A health response is a few dozen bytes.
const MAX_RESPONSE: u64 = 4096;

/// The address a healthcheck connects to for a listen address: wildcard addresses are reached through loopback.
#[must_use]
pub fn probe_address(listen: SocketAddr) -> SocketAddr {
    let ip = match listen.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        other => other,
    };
    SocketAddr::new(ip, listen.port())
}

/// Whether a raw HTTP response is a `200 OK` status line.
#[must_use]
pub fn is_ok_status(response: &[u8]) -> bool {
    let line_end = response.iter().position(|b| *b == b'\r' || *b == b'\n').unwrap_or(response.len());
    let line = &response[..line_end];
    line.starts_with(b"HTTP/1.1 200 ") || line.starts_with(b"HTTP/1.0 200 ")
}

/// GETs `/healthz` on the server at `listen` and returns whether it answered `200 OK` within the timeout.
///
/// Uses a plain TCP connection and HTTP/1.1 with `Connection: close`, so no HTTP client is needed.
pub async fn healthcheck(listen: SocketAddr) -> bool {
    let target = probe_address(listen);
    let attempt = async {
        let mut stream = tokio::net::TcpStream::connect(target).await.ok()?;
        let request = format!("GET /healthz HTTP/1.1\r\nHost: {target}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut buf = Vec::new();
        stream.take(MAX_RESPONSE).read_to_end(&mut buf).await.ok()?;
        Some(is_ok_status(&buf))
    };
    matches!(tokio::time::timeout(HEALTHCHECK_TIMEOUT, attempt).await, Ok(Some(true)))
}

/// Replaces the stored access token with a new random one and returns it. Only its Argon2 hash is stored.
///
/// Every browser session paired with the old credential is revoked in the same step: the 30-day sessions are
/// bound to the token fingerprint that this rotation replaces, so none of them stays usable afterwards.
///
/// # Errors
///
/// Fails if the token cannot be hashed or the store cannot be written.
pub fn rotate_token(store: &Store) -> Result<String, StartupError> {
    let token = random_token();
    let phc = hash_token(&token)?;
    store.set_setting(TOKEN_HASH_SETTING, &serde_json::Value::String(phc))?;
    let revoked = store.delete_all_auth_sessions()?;
    tracing::info!(target: "audit", op = "token.rotate", revoked_sessions = revoked, "access token rotated; browser sessions revoked");
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_listen_is_probed_through_loopback() {
        let v4: SocketAddr = "0.0.0.0:3080".parse().expect("addr");
        assert_eq!(probe_address(v4), "127.0.0.1:3080".parse().expect("addr"));
        let v6: SocketAddr = "[::]:3080".parse().expect("addr");
        assert_eq!(probe_address(v6), "[::1]:3080".parse().expect("addr"));
    }

    #[test]
    fn specific_listen_address_is_kept() {
        let addr: SocketAddr = "127.0.0.1:4000".parse().expect("addr");
        assert_eq!(probe_address(addr), addr);
    }

    #[test]
    fn only_200_status_line_counts_as_healthy() {
        assert!(is_ok_status(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"));
        assert!(!is_ok_status(b"HTTP/1.1 503 Service Unavailable\r\n\r\n"));
        assert!(!is_ok_status(b"HTTP/1.1 2000\r\n"));
        assert!(!is_ok_status(b""));
        assert!(!is_ok_status(b"garbage"));
    }

    #[tokio::test]
    async fn healthcheck_is_false_when_nothing_listens() {
        // Bind and drop to get a port that is very likely closed.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        drop(listener);
        let ok = tokio::time::timeout(Duration::from_secs(15), healthcheck(addr)).await.expect("timeout");
        assert!(!ok);
    }

    #[tokio::test]
    async fn healthcheck_is_true_for_a_200_health_endpoint() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut req = [0u8; 512];
            let _ = socket.read(&mut req).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        });
        let ok = tokio::time::timeout(Duration::from_secs(15), healthcheck(addr)).await.expect("timeout");
        assert!(ok);
        server.await.expect("server task");
    }

    #[test]
    fn rotate_replaces_the_stored_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(&dir.path().join("t.sqlite3")).expect("store");
        let first = rotate_token(&store).expect("rotate");
        let stored = store.get_setting(TOKEN_HASH_SETTING).expect("read").expect("present");
        let phc = stored.as_str().expect("string").to_owned();
        assert!(crate::auth::verify_token(&first, &phc));
        let second = rotate_token(&store).expect("rotate again");
        assert_ne!(first, second);
        let stored = store.get_setting(TOKEN_HASH_SETTING).expect("read").expect("present");
        let phc = stored.as_str().expect("string").to_owned();
        assert!(!crate::auth::verify_token(&first, &phc));
        assert!(crate::auth::verify_token(&second, &phc));
    }

    /// Rotation is the incident response to a stolen cookie: a live browser session must die with the old token.
    #[test]
    fn rotate_revokes_browser_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(&dir.path().join("t.sqlite3")).expect("store");
        store.create_auth_session("digest-of-session", "csrf", 1_000, 86_400_000).expect("session");
        assert!(
            store.get_auth_session("digest-of-session", 2_000).expect("read").is_some(),
            "session is valid before the rotation"
        );
        rotate_token(&store).expect("rotate");
        assert!(
            store.get_auth_session("digest-of-session", 2_000).expect("read").is_none(),
            "the 30-day session of the old credential must be dead after the rotation"
        );
    }
}
