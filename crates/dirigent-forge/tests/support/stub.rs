//! Canned HTTP/1.1 server on 127.0.0.1 for the client tests. It answers requests in order, repeats the last answer when
//! the script runs out, closes each connection after its answer, and records the head of every request.
#![allow(clippy::expect_used)]

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// One scripted answer.
#[derive(Debug, Clone)]
pub struct Canned {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Canned {
    /// An answer with the given status, headers and body.
    #[must_use]
    pub fn new(status: u16, headers: &[(&str, &str)], body: &str) -> Self {
        Self {
            status,
            headers: headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            body: body.to_owned(),
        }
    }

    /// The answer as bytes on the wire.
    fn render(&self) -> String {
        let mut out = format!(
            "HTTP/1.1 {} Test\r\nContent-Length: {}\r\nConnection: close\r\n",
            self.status,
            self.body.len()
        );
        for (k, v) in &self.headers {
            let _ = write!(out, "{k}: {v}\r\n");
        }
        out.push_str("\r\n");
        out.push_str(&self.body);
        out
    }
}

/// A running stub. Dropping it stops nothing: the task ends with the test runtime.
pub struct Stub {
    addr: SocketAddr,
    heads: Arc<Mutex<Vec<String>>>,
}

impl Stub {
    /// Binds a free loopback port and starts answering with `script`.
    pub async fn start(script: Vec<Canned>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loopback");
        let addr = listener.local_addr().expect("local address");
        let heads = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&heads);
        tokio::spawn(async move {
            let mut index = 0;
            while let Ok((mut socket, _)) = listener.accept().await {
                let head = read_head(&mut socket).await;
                recorded.lock().expect("stub lock").push(head);
                let Some(answer) = script.get(index).or(script.last()) else {
                    return;
                };
                index += 1;
                let _ = socket.write_all(answer.render().as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        Self { addr, heads }
    }

    /// The address the stub listens on.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The head (request line and headers) of every request seen so far, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<String> {
        self.heads.lock().expect("stub lock").clone()
    }

    /// Number of requests seen so far.
    #[must_use]
    pub fn request_count(&self) -> usize {
        self.requests().len()
    }
}

/// Reads one request head, up to the blank line. GET requests have no body, so nothing else is read.
async fn read_head(socket: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    while !buf.ends_with(b"\r\n\r\n") {
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}
