//! Starts the real Prime Agent daemon in throwaway directories and stops every process it started.
//!
//! The daemon gets a temporary HOME, TMPDIR and agent dir, `DO_NOT_TRACK`, `PI_OFFLINE` and
//! `PRIME_AGENT_TELEMETRY=0`, and no provider credentials. Only the scripted and faux engines are used,
//! so nothing calls a model.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;

use super::raw_client::RawClient;

/// Environment variable that names the prime-agent binary under test.
pub const BIN_ENV: &str = "DIRIGENT_PRIME_BIN";

/// How long a freshly started supervisor may take to send its hello.
const HELLO_BUDGET: Duration = Duration::from_secs(10);

/// Variables forwarded from the test process into the daemon's scrubbed environment. The kernel venv is created
/// by the nightly bootstrap step outside the harness root, so the daemon cannot find it under its throwaway HOME.
/// Nothing else is forwarded: the daemon starts from `env_clear()` so no host setting leaks into it.
const KERNEL_VENV_FORWARD: &str = "PRIME_AGENT_KERNEL_VENV";
/// Kernel interpreter the daemon's worker runs `python_repl` with: `<venv>/bin/python`, derived from the venv.
const KERNEL_PYTHON: &str = "PRIME_AGENT_KERNEL_PYTHON";

/// A running real Prime supervisor in throwaway directories.
pub struct RealPrime {
    /// Supervisor socket path.
    pub socket: PathBuf,
    /// Agent directory (`PRIME_AGENT_CODING_AGENT_DIR`).
    pub agent_dir: PathBuf,
    /// Working directory for sessions.
    pub work: PathBuf,
    /// The binary under test.
    pub binary: PathBuf,
    tmp: TempDir,
    supervisor: Option<Child>,
}

impl RealPrime {
    /// Path of the binary named by `DIRIGENT_PRIME_BIN`, if the variable is set and points at a file.
    pub fn binary() -> Option<PathBuf> {
        let path = PathBuf::from(std::env::var_os(BIN_ENV)?);
        path.is_file().then_some(path)
    }

    /// Starts a supervisor and waits for its hello. Returns `None` when no binary is configured.
    pub async fn start() -> Option<Self> {
        let binary = Self::binary()?;
        let tmp = tempfile::Builder::new()
            .prefix("prime-h-")
            .tempdir_in(std::env::temp_dir())
            .expect("create harness temp dir");
        let root = tmp.path().to_path_buf();
        let socket = root.join("tmp").join("d.sock");
        let agent_dir = root.join("agent");
        let work = root.join("work");
        for dir in
            [root.join("home"), root.join("tmp"), agent_dir.clone(), work.clone(), root.join("scripts")]
        {
            fs::create_dir_all(&dir).expect("create harness dir");
        }
        // The agent dir starts with an empty credentials file; the recordings must show no credentials were used.
        fs::write(agent_dir.join("auth.json"), "{}").expect("write empty auth.json");
        let mut prime = Self { socket, agent_dir, work, binary, tmp, supervisor: None };
        prime.supervisor = Some(prime.spawn_supervisor());
        prime.wait_for_hello().await;
        Some(prime)
    }

    /// Root of every temporary path the harness creates. Used to normalise fixtures.
    pub fn tmp_root(&self) -> &Path {
        self.tmp.path()
    }

    /// Writes a test-seam script (`create.config.script`) and returns its path.
    pub fn script(&self, name: &str, json: &Value) -> PathBuf {
        let path = self.tmp.path().join("scripts").join(format!("{name}.json"));
        let bytes = serde_json::to_vec_pretty(json).expect("serialise script");
        fs::write(&path, bytes).expect("write script");
        path
    }

    /// SIGKILLs the supervisor. Its session workers keep running, as Prime's own tests show.
    pub fn kill_supervisor(&mut self) {
        if let Some(mut child) = self.supervisor.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Starts a new supervisor on the same socket and waits for its hello.
    pub async fn restart(&mut self) {
        self.kill_supervisor();
        self.supervisor = Some(self.spawn_supervisor());
        self.wait_for_hello().await;
    }

    fn spawn_supervisor(&self) -> Child {
        let log = File::create(self.tmp.path().join("tmp").join("daemon.log")).expect("create daemon log");
        let err = log.try_clone().expect("clone daemon log");
        let root = self.tmp.path();
        let mut command = Command::new(&self.binary);
        command
            .args(["--mode", "daemon", "--daemon-socket"])
            .arg(&self.socket)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root.join("home"))
            .env("TMPDIR", root.join("tmp"))
            .env("PRIME_AGENT_CODING_AGENT_DIR", &self.agent_dir)
            .env("DO_NOT_TRACK", "1")
            // Kept on. `PI_OFFLINE` gates package network operations (`packages/mod.rs`); the kernel
            // bootstrap in `pa-core/src/kernel` does not read it, and the kernel venv already exists when
            // the nightly suite runs, so the daemon itself needs no network.
            .env("PI_OFFLINE", "1")
            .env("PRIME_AGENT_TELEMETRY", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(err));
        if let Some(venv) = std::env::var_os(KERNEL_VENV_FORWARD) {
            command.env(KERNEL_VENV_FORWARD, &venv);
            let python = PathBuf::from(&venv).join("bin").join("python");
            command.env(KERNEL_PYTHON, python);
        }
        command.spawn().expect("spawn prime-agent daemon")
    }

    /// Last `lines` lines of every `.log` file under the harness root, each under its path. Used in failure
    /// messages so a missing child shows what the daemon and its workers logged.
    pub fn log_tail(&self, lines: usize) -> String {
        let mut out = String::new();
        let mut stack = vec![self.tmp.path().to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "log") {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                let all: Vec<&str> = text.lines().collect();
                let tail = &all[all.len().saturating_sub(lines)..];
                let _ = writeln!(out, "--- {} ---\n{}", path.display(), tail.join("\n"));
            }
        }
        if out.is_empty() { "(no .log files under the harness root)".to_string() } else { out }
    }

    async fn wait_for_hello(&self) {
        let started = Instant::now();
        while RawClient::connect(&self.socket).await.is_err() {
            assert!(started.elapsed() < HELLO_BUDGET, "daemon sent no hello within 10 s");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

impl Drop for RealPrime {
    fn drop(&mut self) {
        if let Some(mut child) = self.supervisor.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Session workers outlive the supervisor. Stop every process whose command line names this harness.
        let needle = self.tmp.path().display().to_string();
        for pid in processes_mentioning(&needle) {
            let _ = Command::new("kill").arg("-KILL").arg(pid.to_string()).status();
        }
    }
}

/// PIDs of live processes whose command line or environment contains `needle`. Session workers are started
/// with the harness paths only in their environment, so both are checked. Scans `/proc`; never matches this
/// process.
pub fn processes_mentioning(needle: &str) -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let me = std::process::id();
    entries
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            if pid == me {
                return None;
            }
            let path = entry.path();
            let cmdline = fs::read(path.join("cmdline")).ok().unwrap_or_default();
            let environ = fs::read(path.join("environ")).ok().unwrap_or_default();
            let hit = String::from_utf8_lossy(&cmdline).contains(needle)
                || String::from_utf8_lossy(&environ).contains(needle);
            hit.then_some(pid)
        })
        .collect()
}

/// Waits up to two seconds for every process that names `needle` to exit. Returns the PIDs still alive.
pub fn wait_no_processes(needle: &str) -> Vec<u32> {
    let started = Instant::now();
    loop {
        let alive = processes_mentioning(needle);
        if alive.is_empty() || started.elapsed() > Duration::from_secs(2) {
            return alive;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
