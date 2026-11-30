//! Fixture HTTP server on 127.0.0.1 with per-path request counters and fault routes (redirect, delay, truncate,
//! status). A route is matched by exact path. The server stops when dropped.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// What the fixture answers for one path.
#[derive(Debug, Clone)]
pub enum Route {
    /// `200` with the body.
    Body(Vec<u8>),
    /// `302` to another path on this server.
    Redirect(String),
    /// Sends the headers, then waits before the body, to exercise the stall timeout.
    Stall {
        /// Body sent after the delay.
        body: Vec<u8>,
        /// Time to wait after the headers.
        delay: Duration,
    },
    /// Declares the full length but sends only the first `sent` bytes, then closes.
    Truncate {
        /// Full body the length header promises.
        body: Vec<u8>,
        /// Bytes actually sent before closing.
        sent: usize,
    },
    /// Answers with the given status code and no body.
    Status(u16),
}

/// A running fixture. Dropping it aborts the listener.
pub struct FixtureServer {
    addr: SocketAddr,
    hits: Arc<Mutex<HashMap<String, u64>>>,
    task: JoinHandle<()>,
}

impl FixtureServer {
    /// Binds an ephemeral port on 127.0.0.1 and serves `routes`. Unknown paths answer `404`.
    pub async fn start(routes: Vec<(String, Route)>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let routes: Arc<HashMap<String, Route>> = Arc::new(routes.into_iter().collect());
        let hits: Arc<Mutex<HashMap<String, u64>>> = Arc::new(Mutex::new(HashMap::new()));
        let hits_task = Arc::clone(&hits);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let routes = Arc::clone(&routes);
                let hits = Arc::clone(&hits_task);
                tokio::spawn(async move {
                    let mut buf = [0_u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = head
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .split('?')
                        .next()
                        .unwrap_or("/")
                        .to_owned();
                    if let Ok(mut map) = hits.lock() {
                        *map.entry(path.clone()).or_insert(0) += 1;
                    }
                    respond(&mut socket, routes.get(&path)).await;
                });
            }
        });
        Ok(Self { addr, hits, task })
    }

    /// Base URL, for example `http://127.0.0.1:PORT`.
    #[must_use]
    pub fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Number of requests received for `path` (query string excluded).
    #[must_use]
    pub fn hits(&self, path: &str) -> u64 {
        self.hits.lock().map_or(0, |m| m.get(path).copied().unwrap_or(0))
    }

    /// Total requests received on all paths.
    #[must_use]
    pub fn total_hits(&self) -> u64 {
        self.hits.lock().map_or(0, |m| m.values().sum())
    }
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn respond(socket: &mut tokio::net::TcpStream, route: Option<&Route>) {
    match route {
        None => write_head(socket, 404, &[], 0).await,
        Some(Route::Status(code)) => write_head(socket, *code, &[], 0).await,
        Some(Route::Redirect(to)) => {
            write_head(socket, 302, &[("Location", to.as_str())], 0).await;
        }
        Some(Route::Body(body)) => {
            write_head(socket, 200, &[], body.len()).await;
            let _ = socket.write_all(body).await;
        }
        Some(Route::Stall { body, delay }) => {
            write_head(socket, 200, &[], body.len()).await;
            tokio::time::sleep(*delay).await;
            let _ = socket.write_all(body).await;
        }
        Some(Route::Truncate { body, sent }) => {
            write_head(socket, 200, &[], body.len()).await;
            let cut = (*sent).min(body.len());
            let _ = socket.write_all(&body[..cut]).await;
        }
    }
    let _ = socket.shutdown().await;
}

async fn write_head(socket: &mut tokio::net::TcpStream, code: u16, extra: &[(&str, &str)], len: usize) {
    let mut head = format!("HTTP/1.1 {code} X\r\nConnection: close\r\nContent-Length: {len}\r\n");
    for (k, v) in extra {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let _ = socket.write_all(head.as_bytes()).await;
}
