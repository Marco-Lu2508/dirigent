//! Canned HTTP/1.1 server on 127.0.0.1 for the poll tests. It answers each request by its endpoint (the last path
//! segment, for example `issues` or `pulls`) with that endpoint's script, in order, repeating the last answer. It
//! closes each connection after its answer and records the head of every request. Copied from the forge crate's stub
//! (`crates/dirigent-forge/tests/support/stub.rs`), because test support is not shared across crates; this copy adds
//! the per-endpoint scripts.
#![allow(dead_code)]
#![allow(clippy::expect_used)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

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
    heads: Arc<Mutex<Vec<(String, String)>>>,
}

impl Stub {
    /// Binds a free loopback port. `scripts` maps an endpoint name to its answers, in order.
    pub async fn start(scripts: Vec<(&'static str, Vec<Canned>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loopback");
        let addr = listener.local_addr().expect("local address");
        let heads = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&heads);
        let scripts: HashMap<&'static str, Vec<Canned>> = scripts.into_iter().collect();
        tokio::spawn(async move {
            let mut index: HashMap<&'static str, usize> = HashMap::new();
            while let Ok((mut socket, _)) = listener.accept().await {
                let head = read_head(&mut socket).await;
                let endpoint = endpoint_of(&head);
                recorded.lock().unwrap_or_else(PoisonError::into_inner).push((endpoint.clone(), head));
                let Some((key, answers)) = scripts.get_key_value(endpoint.as_str()) else {
                    let _ = socket.write_all(Canned::new(404, &[], "").render().as_bytes()).await;
                    let _ = socket.shutdown().await;
                    continue;
                };
                let slot = index.entry(*key).or_insert(0);
                let answer = answers.get(*slot).or(answers.last());
                *slot += 1;
                if let Some(answer) = answer {
                    let _ = socket.write_all(answer.render().as_bytes()).await;
                }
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

    /// Head (request line and headers) of every request seen so far, in order.
    #[must_use]
    pub fn heads(&self) -> Vec<String> {
        self.heads.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(_, h)| h.clone()).collect()
    }

    /// Number of requests seen so far, across all endpoints.
    #[must_use]
    pub fn request_count(&self) -> usize {
        self.heads.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Number of requests seen so far to one endpoint.
    #[must_use]
    pub fn count_for(&self, endpoint: &str) -> usize {
        self.heads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(e, _)| e == endpoint)
            .count()
    }
}

/// The endpoint of a request head: the last segment of the path, without the query.
fn endpoint_of(head: &str) -> String {
    let target = head.lines().next().and_then(|line| line.split_whitespace().nth(1)).unwrap_or("");
    let path = target.split('?').next().unwrap_or("");
    path.rsplit('/').next().unwrap_or("").to_owned()
}

/// Reads one request head up to the blank line. Requests here have no body.
async fn read_head(socket: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}
