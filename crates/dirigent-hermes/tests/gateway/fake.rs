//! Helpers that run the fake Hermes (`dirigent-fake-hermes`) for the gateway tests: the binary lookup, a temp
//! `HERMES_HOME` with a `hermes` shim in front of the fake, and a proxy that can hold and cut connections.
//! Nothing here touches a real Hermes: the home is a temp directory and every listener is on 127.0.0.1.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use dirigent_hermes::{HermesInstanceConfig, attach};
use serde_json::Value;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::AbortHandle;

use crate::support::local_config;

/// The built fake: the one next to the test executable's profile directory when it is newer than its sources (a
/// `cargo test -p dirigent-hermes -p dirigent-fake-hermes` gate has just built it), otherwise cargo builds it and
/// says where the executable is.
pub fn fake_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| find_fresh().unwrap_or_else(build))
}

fn find_fresh() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bin =
        exe.ancestors().skip(1).map(|dir| dir.join("dirigent-fake-hermes")).find(|path| path.is_file())?;
    let built = std::fs::metadata(&bin).ok()?.modified().ok()?;
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dirigent-fake-hermes");
    (newest_change(&fake.join("src"))?.max(newest_change(&fake.join("Cargo.toml"))?) <= built).then_some(bin)
}

/// The latest modification time of a file or of anything below a directory.
fn newest_change(path: &Path) -> Option<SystemTime> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let children = std::fs::read_dir(path).into_iter().flatten().filter_map(Result::ok);
    Some(children.filter_map(|entry| newest_change(&entry.path())).fold(modified, SystemTime::max))
}

fn build() -> PathBuf {
    let output = Command::new(env!("CARGO"))
        .args(["build", "--quiet", "-p", "dirigent-fake-hermes", "--message-format=json"])
        .stderr(Stdio::inherit())
        .output()
        .expect("run cargo build");
    assert!(output.status.success(), "building dirigent-fake-hermes failed");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact" && message["target"]["name"] == "dirigent-fake-hermes"
        })
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .expect("cargo reported no dirigent-fake-hermes executable")
}

/// A temp `HERMES_HOME` and the `hermes` program for it: the fixed script `hermes-shim.sh` in front of the fake. The
/// script drops the global `-p <profile>` that the fake's CLI does not accept, writes one line per `gateway attach`
/// call to a log, and can point the verdict's URL at a proxy. Its settings are the files of this home, because a script
/// written by a test and run at once can fail with "Text file busy" while another test thread forks.
pub struct FakeHome {
    dir: TempDir,
    log: PathBuf,
    absent: bool,
}

impl FakeHome {
    pub fn new() -> Self {
        Self::build(false)
    }

    /// A home whose `hermes` has no gateway and cannot start one: `gateway attach` exits 5.
    pub fn absent() -> Self {
        Self::build(true)
    }

    fn build(absent: bool) -> Self {
        let dir = tempfile::tempdir().expect("temp home");
        let home = Self { log: dir.path().join("attach.log"), dir, absent };
        home.write_settings(None);
        home
    }

    /// From now on the verdict printed by `gateway attach` names `127.0.0.1:<port>` instead of the gateway.
    pub fn route_through(&self, port: u16) {
        self.write_settings(Some(port));
    }

    fn write_settings(&self, proxy: Option<u16>) {
        let fake = if self.absent { String::new() } else { fake_bin().display().to_string() };
        let settings = format!(
            "FAKE_BIN='{fake}'\nATTACH_LOG='{}'\nPROXY_PORT='{}'\nABSENT='{}'\n",
            self.log.display(),
            proxy.map_or_else(String::new, |port| port.to_string()),
            if self.absent { "1" } else { "" }
        );
        let (scratch, target) = (self.dir.path().join("shim.env.tmp"), self.dir.path().join("shim.env"));
        std::fs::write(&scratch, settings).expect("write the shim settings");
        std::fs::rename(&scratch, &target).expect("replace the shim settings");
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn config(&self) -> HermesInstanceConfig {
        let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gateway/hermes-shim.sh");
        local_config(&shim, Some(self.dir.path().to_path_buf()))
    }

    /// The arguments of every `gateway attach` call so far.
    pub fn attach_calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    /// Starts the fake gateway through `attach --start` and returns its WebSocket URL and the verdict's ticket.
    pub async fn start_gateway(&self) -> (String, String) {
        let verdict = attach(&self.config(), "default", true).await.expect("attach --start");
        let ticket = verdict.ticket.expect("attach ticket").expose().to_owned();
        (verdict.url.expect("gateway url"), ticket)
    }

    pub fn gateway_port(&self) -> u16 {
        std::fs::read_to_string(self.path().join("gateway.port"))
            .expect("port file")
            .trim()
            .parse()
            .expect("port")
    }

    /// Ends the gateway process the way an idle exit would.
    pub fn kill_gateway(&self) {
        if let Ok(pid) = std::fs::read_to_string(self.path().join("gateway.pid")) {
            let _ = Command::new("kill").arg(pid.trim()).status();
        }
    }
}

impl Drop for FakeHome {
    fn drop(&mut self) {
        self.kill_gateway();
    }
}

/// A TCP proxy to the fake gateway that can stop forwarding (`hold`) and drop every open connection (`cut`).
pub struct CutProxy {
    pub port: u16,
    held: Arc<AtomicBool>,
    connections: Arc<Mutex<Vec<AbortHandle>>>,
}

impl CutProxy {
    pub async fn start(upstream: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind proxy");
        let port = listener.local_addr().expect("proxy address").port();
        let held = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(Mutex::new(Vec::new()));
        let (held_task, connections_task) = (held.clone(), connections.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let held = held_task.clone();
                let connection = tokio::spawn(async move {
                    let Ok(server) = TcpStream::connect(("127.0.0.1", upstream)).await else { return };
                    let ((client_read, client_write), (server_read, server_write)) =
                        (client.into_split(), server.into_split());
                    tokio::select! {
                        () = pump(client_read, server_write, held.clone()) => {}
                        () = pump(server_read, client_write, held) => {}
                    }
                });
                connections_task.lock().expect("connections").push(connection.abort_handle());
            }
        });
        Self { port, held, connections }
    }

    /// Stops forwarding in both directions: bytes that arrive wait at the proxy.
    pub fn hold(&self) {
        self.held.store(true, Ordering::SeqCst);
    }

    /// Drops every open connection together with the bytes held back. New connections are forwarded again.
    pub fn cut(&self) {
        for connection in self.connections.lock().expect("connections").drain(..) {
            connection.abort();
        }
        self.held.store(false, Ordering::SeqCst);
    }
}

async fn pump(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, held: Arc<AtomicBool>) {
    let mut buffer = [0_u8; 4096];
    loop {
        let Ok(read @ 1..) = from.read(&mut buffer).await else { return };
        while held.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        if to.write_all(&buffer[..read]).await.is_err() {
            return;
        }
    }
}
