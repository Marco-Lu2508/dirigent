//! Loopback control channel of a running fake gateway: line-based ticket requests, the same reply shape as `tickets --serve`.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::cli;
use crate::gateway::Gateway;

/// Binds the control listener on `127.0.0.1:0` and serves ticket requests until the process exits.
///
/// # Errors
/// Returns an error if the listener cannot be bound.
pub async fn bind(gateway: Arc<Gateway>) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let gateway = gateway.clone();
            tokio::spawn(async move {
                let _ = serve(stream, gateway).await;
            });
        }
    });
    Ok(addr)
}

/// Answers each request line with one reply line until the client disconnects.
async fn serve(stream: TcpStream, gateway: Arc<Gateway>) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Some(line) = lines.next_line().await? {
        let reply = cli::ticket_reply(&line, |purpose| gateway.tickets.mint(purpose));
        write.write_all(format!("{reply}\n").as_bytes()).await?;
    }
    Ok(())
}

/// Asks a running control channel for one ticket. Returns the ticket value, or `None` on any failure.
pub async fn request_ticket(control: SocketAddr, purpose: &str) -> Option<String> {
    let stream = TcpStream::connect(control).await.ok()?;
    let (read, mut write) = stream.into_split();
    let request = serde_json::json!({"id": 1, "purpose": purpose}).to_string();
    write.write_all(format!("{request}\n").as_bytes()).await.ok()?;
    let mut lines = BufReader::new(read).lines();
    let reply: serde_json::Value = serde_json::from_str(&lines.next_line().await.ok()??).ok()?;
    if reply.get("ok") == Some(&serde_json::Value::Bool(true)) {
        reply.get("ticket")?.as_str().map(str::to_owned)
    } else {
        None
    }
}
