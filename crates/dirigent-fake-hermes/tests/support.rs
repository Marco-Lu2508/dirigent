//! Shared helpers for the fake Hermes acceptance tests: a temp `HERMES_HOME`, a running gateway child, a ticket
//! client over the `tickets --serve` shim, and raw HTTP and WebSocket clients.
#![allow(dead_code)]
#![allow(clippy::format_push_string)]
// Test-only: panicking on setup failure is the intended behaviour here.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Path of the built fake binary.
#[must_use]
pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_dirigent-fake-hermes")
}

/// Kills the child process when dropped.
pub struct Guard(pub Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `gateway serve` in `home` and waits until its port file appears. The guard keeps it alive.
#[must_use]
pub fn start_gateway(home: &Path) -> Guard {
    let child = Command::new(bin())
        .args(["gateway", "serve"])
        .env("HERMES_HOME", home)
        .env("DIRIGENT_FAKE_HERMES_LIFETIME_SECS", "60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start gateway serve");
    let guard = Guard(child);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("gateway.port").exists() || !home.join("gateway.control").exists() {
        assert!(Instant::now() < deadline, "gateway did not record its endpoints");
        std::thread::sleep(Duration::from_millis(20));
    }
    guard
}

/// The WebSocket port of the gateway recorded in `home`.
#[must_use]
pub fn ws_port(home: &Path) -> u16 {
    std::fs::read_to_string(home.join("gateway.port"))
        .expect("port file")
        .trim()
        .parse()
        .expect("port number")
}

/// A `tickets --serve` child used to mint tickets like an external client does.
pub struct TicketClient {
    /// The `tickets --serve` child, killed when the client is dropped.
    pub guard: Guard,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl TicketClient {
    /// Starts `gateway tickets --serve` for `home` and reads its hello line.
    #[must_use]
    pub fn start(home: &Path) -> Self {
        let mut child = Command::new(bin())
            .args(["gateway", "tickets", "--serve"])
            .env("HERMES_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start tickets --serve");
        let stdin = child.stdin.take().expect("stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut hello = String::new();
        stdout.read_line(&mut hello).expect("hello line");
        let hello: Value = serde_json::from_str(&hello).expect("hello json");
        assert_eq!(hello["protocol"], json!(1));
        Self { guard: Guard(child), stdin, stdout, next_id: 1 }
    }

    /// Requests one ticket for `purpose` and returns the reply object.
    pub fn request(&mut self, purpose: &str) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let line = json!({"id": id, "purpose": purpose}).to_string();
        writeln!(self.stdin, "{line}").expect("write request");
        self.stdin.flush().expect("flush request");
        let mut reply = String::new();
        self.stdout.read_line(&mut reply).expect("reply line");
        serde_json::from_str(&reply).expect("reply json")
    }

    /// Requests one ticket and returns its value; panics if the reply is not ok.
    pub fn ticket(&mut self, purpose: &str) -> String {
        let reply = self.request(purpose);
        assert_eq!(reply["ok"], json!(true), "ticket refused: {reply}");
        reply["ticket"].as_str().expect("ticket string").to_owned()
    }
}

/// Sends one raw HTTP/1.1 GET with extra header lines and returns the status code and body.
#[must_use]
pub fn http_get(port: u16, path: &str, extra_headers: &[(&str, &str)]) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect http");
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
    for (name, value) in extra_headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).expect("send http");
    let mut response = String::new();
    std::io::Read::read_to_string(&mut stream, &mut response).expect("read http");
    let status: u16 = response.split_whitespace().nth(1).expect("status").parse().expect("status code");
    let body = response.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned();
    (status, body)
}

/// Scenario and golden directories of the fake agent crate, scanned by the fixture test.
#[must_use]
pub fn committed_fixture_dirs() -> Vec<PathBuf> {
    let agent = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dirigent-fake-agent");
    vec![agent.join("scenarios"), agent.join("tests/golden")]
}
