//! A raw socket server for behaviour the fake does not produce: answers out of order and oversized lines.

use std::path::PathBuf;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

/// The hello frame a protocol-7 daemon sends first.
pub fn hello() -> String {
    json!({"type": "daemon_hello", "protocol": {"name": "prime-agent.daemon", "version": 7},
        "schemaRevision": 30, "appVersion": "0.10.5", "serverCapabilities": []})
    .to_string()
}

/// Binds a stub socket in a fresh temp dir.
pub fn bind() -> (tempfile::TempDir, PathBuf, UnixListener) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stub.sock");
    let listener = UnixListener::bind(&path).unwrap();
    (dir, path, listener)
}

/// Accepts one connection, reads `count` requests, then answers all of them in reverse order. The answer data
/// echoes the request's `activeSessionId`.
pub async fn answer_reversed(listener: UnixListener, count: usize) {
    let (stream, _) = listener.accept().await.unwrap();
    let (read, mut write) = stream.into_split();
    write.write_all(format!("{}\n", hello()).as_bytes()).await.unwrap();
    let mut lines = BufReader::new(read).lines();
    let mut seen: Vec<Value> = Vec::new();
    while seen.len() < count {
        let line = lines.next_line().await.unwrap().unwrap();
        seen.push(serde_json::from_str(&line).unwrap());
    }
    for request in seen.iter().rev() {
        let frame = json!({"type": "response", "id": request["id"], "command": "get_state", "success": true,
            "data": {"echo": request["command"]["activeSessionId"]}});
        write.write_all(format!("{frame}\n").as_bytes()).await.unwrap();
    }
    write.flush().await.unwrap();
    // Keep the connection open until the client goes away.
    let _ = lines.next_line().await;
}

/// Accepts connections forever. The first one gets a hello and then one `bytes`-long line without a break in
/// it; later ones only the hello.
pub async fn oversized_once(listener: UnixListener, bytes: usize) {
    let mut first = true;
    loop {
        let Ok((stream, _)) = listener.accept().await else { return };
        let oversize = std::mem::take(&mut first);
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let _ = write.write_all(format!("{}\n", hello()).as_bytes()).await;
            if oversize {
                let chunk = vec![b'x'; 1024 * 1024];
                let mut sent = 0;
                while sent < bytes {
                    if write.write_all(&chunk).await.is_err() {
                        return;
                    }
                    sent += chunk.len();
                }
                let _ = write.write_all(b"\n").await;
            }
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(_)) = lines.next_line().await {}
        });
    }
}

/// Accepts connections forever; each gets a hello, and is closed as soon as a request arrives.
pub async fn close_on_request(listener: UnixListener) {
    loop {
        let Ok((stream, _)) = listener.accept().await else { return };
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let _ = write.write_all(format!("{}\n", hello()).as_bytes()).await;
            let mut lines = BufReader::new(read).lines();
            let _ = lines.next_line().await;
        });
    }
}
