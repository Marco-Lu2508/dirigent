//! Connecting: spawn if allowed, peer check, `daemon_hello` and the compatibility rule.

use tokio::net::unix::OwnedWriteHalf;

use super::lines::LineReader;
use super::{ClientError, ClientOptions, PeerCheck};
use crate::endpoint::Endpoint;
use crate::wire::{Hello, Inbound, PROTOCOL_VERSION, parse_line};

/// An established connection: both halves and the hello that opened it.
pub(crate) struct Link {
    pub(crate) reader: LineReader,
    pub(crate) writer: OwnedWriteHalf,
    pub(crate) hello: Hello,
}

/// Connects, checks the peer and reads a compatible hello. Returns the link and whether the daemon was started.
pub(crate) async fn establish(
    endpoint: &Endpoint,
    options: &ClientOptions,
    may_spawn: bool,
) -> Result<(Link, bool), ClientError> {
    let (stream, spawned) = endpoint.open(may_spawn, options.spawn_timeout).await?;
    let found = stream
        .peer_cred()
        .map_err(|e| ClientError::Unreachable(format!("cannot read the daemon's credentials: {e}")))?
        .uid();
    let expected = match options.peer_check {
        PeerCheck::SameUser => rustix::process::geteuid().as_raw(),
        PeerCheck::ExpectUid(uid) => uid,
    };
    if found != expected {
        return Err(ClientError::PeerUid { expected, found });
    }
    let (read, writer) = stream.into_split();
    let mut reader = LineReader::new(read);
    let line = match tokio::time::timeout(options.hello_timeout, reader.next_line()).await {
        Err(_) => return Err(ClientError::Unreachable("no daemon_hello in time".into())),
        Ok(Err(_) | Ok(None)) => {
            return Err(ClientError::Unreachable("connection closed before daemon_hello".into()));
        }
        Ok(Ok(Some(line))) => line,
    };
    let Ok(Inbound::Hello(hello)) = parse_line(&line) else {
        return Err(ClientError::Incompatible("the first frame was not daemon_hello".into()));
    };
    if !hello.is_compatible() {
        return Err(ClientError::Incompatible(format!(
            "Prime daemon at {} speaks protocol {}; Dirigent supports {PROTOCOL_VERSION}",
            endpoint.socket.display(),
            hello.protocol.version
        )));
    }
    if let Some(warning) = hello.compat_warning() {
        tracing::warn!(app = ?hello.app_version, schema = ?hello.schema_id, "{warning}");
    } else {
        tracing::debug!(app = ?hello.app_version, schema = ?hello.schema_id, "connected to Prime daemon");
    }
    Ok((Link { reader, writer, hello }, spawned))
}
