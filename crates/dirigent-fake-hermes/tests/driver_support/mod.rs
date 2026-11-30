//! Helpers of the Hermes driver tests: a temp Hermes home, a driver over the fake Hermes, process lookup and event
//! collection. Everything runs against `dirigent-fake-hermes` and the fake agent, never a real Hermes.
#![allow(dead_code)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};
use std::time::Duration;

use dirigent_drivers::hermes::{
    HermesDriver, HermesInstance, HermesInstanceConfig, ProfileFilter, Transport,
};
use dirigent_drivers::{AgentDriver, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{NoticeLevel, SessionEventKind, SessionState, TranscriptItem};
use serde_json::Value;
use tempfile::TempDir;
use tokio::time::timeout;

/// Path of the built fake Hermes.
pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_dirigent-fake-hermes")
}

/// Path of a checked-in scenario of the fake agent.
pub fn scenario(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../dirigent-fake-agent/scenarios").join(name)
}

/// Builds the fake agent next to the fake Hermes (which starts it for `-p <profile> acp`), once per test binary, so
/// that a stale binary never serves a test.
pub fn ensure_fake_agent() {
    static BUILT: Once = Once::new();
    BUILT.call_once(|| {
        let bin_dir = Path::new(bin()).parent().expect("bin dir");
        let target = bin_dir.parent().expect("target dir");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let status = std::process::Command::new(cargo)
            .args(["build", "--quiet", "-p", "dirigent-fake-agent"])
            .current_dir(root)
            .env("CARGO_TARGET_DIR", target)
            .status()
            .expect("run cargo build for the fake agent");
        assert!(status.success(), "building the fake agent failed");
        assert!(bin_dir.join("dirigent-fake-agent").is_file(), "the fake agent binary is missing");
    });
}

/// A temp Hermes home, a temp working directory and the driver over them.
pub struct Fixture {
    pub home: TempDir,
    pub cwd: TempDir,
    pub driver: HermesDriver,
}

impl Fixture {
    /// A driver for a local fake Hermes with the given profile directories under the home.
    pub fn new(profiles: &[&str], warm_spare: bool) -> Self {
        Self::with_filter(profiles, warm_spare, ProfileFilter::All)
    }

    pub fn with_filter(profiles: &[&str], warm_spare: bool, filter: ProfileFilter) -> Self {
        ensure_fake_agent();
        let home = tempfile::tempdir().expect("home");
        for name in profiles {
            std::fs::create_dir_all(home.path().join("profiles").join(name)).expect("profile dir");
        }
        let cwd = tempfile::tempdir().expect("cwd");
        let cfg = HermesInstanceConfig {
            id: "hermes".to_owned(),
            program: bin().to_owned(),
            home: Some(home.path().to_path_buf()),
            profiles: filter,
            transport: Transport::Local,
            warm_spare,
        };
        let driver = HermesDriver::new(Arc::new(HermesInstance::new(cfg)), true);
        Self { home, cwd, driver }
    }

    /// Starts a session in the temp working directory with `scenario` for the fake agent.
    pub async fn start(
        &self,
        profile: Option<&str>,
        scenario: &Path,
    ) -> Result<SessionHandle, dirigent_drivers::DriverError> {
        self.driver.start_session(self.params(profile, scenario)).await
    }

    pub fn params(&self, profile: Option<&str>, scenario: &Path) -> StartSession {
        let mut params = StartSession::new(self.cwd.path());
        params.env = vec![("DIRIGENT_FAKE_HERMES_SCENARIO".to_owned(), scenario.display().to_string())];
        params.profile = profile.map(str::to_owned);
        params
    }
}

/// Writes a scenario file into `dir`.
pub fn write_scenario(dir: &Path, name: &str, document: &Value) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec_pretty(document).expect("json")).expect("scenario file");
    path
}

/// Process ids whose command line is exactly `[bin, "-p", profile, "acp"]`.
pub fn viewers(profile: &str) -> Vec<u32> {
    let wanted: Vec<&[u8]> = vec![bin().as_bytes(), b"-p", profile.as_bytes(), b"acp"];
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").expect("proc").flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(raw) = std::fs::read(entry.path().join("cmdline")) else { continue };
        let words: Vec<&[u8]> = raw.split(|byte| *byte == 0).filter(|word| !word.is_empty()).collect();
        if words == wanted {
            found.push(pid);
        }
    }
    found
}

/// Waits until no viewer of `profile` runs; false when one is still there after `limit`.
pub async fn viewers_gone(profile: &str, limit: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    while tokio::time::Instant::now() < deadline {
        if viewers(profile).is_empty() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    viewers(profile).is_empty()
}

/// Receives events until `done` accepts one; returns everything received, the accepted event last.
pub async fn until(
    handle: &mut SessionHandle,
    done: impl Fn(&SessionEventKind) -> bool,
) -> Vec<SessionEventKind> {
    let mut seen = Vec::new();
    loop {
        let event = timeout(Duration::from_secs(20), handle.events.recv())
            .await
            .expect("no event within 20 s")
            .unwrap_or_else(|| panic!("the event channel closed early; saw {seen:?}"));
        let finished = done(&event);
        seen.push(event);
        if finished {
            return seen;
        }
    }
}

pub fn is_state(event: &SessionEventKind, state: &SessionState) -> bool {
    matches!(event, SessionEventKind::StateChanged(s) if s == state)
}

/// The notices among `events`.
pub fn notices(events: &[SessionEventKind]) -> Vec<(NoticeLevel, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text }) => {
                Some((*level, text.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Sends a prompt and waits for the acceptance.
pub async fn prompt(handle: &SessionHandle, text: &str) -> Result<(), dirigent_drivers::DriverError> {
    let (accepted, answer) = tokio::sync::oneshot::channel();
    handle
        .commands
        .send(SessionCommand::Prompt { text: text.to_owned(), accepted })
        .await
        .expect("send prompt");
    answer.await.expect("prompt answer")
}

/// The texts of agent message items among `events`.
pub fn agent_text(events: &[SessionEventKind]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEventKind::AgentMessageChunk { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Kills the child process when dropped.
pub struct Guard(pub std::process::Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `gateway serve` in `home` (living at most a minute) and waits until it has recorded its endpoints, so
/// that the instance finds it instead of starting one that outlives the test.
pub fn start_gateway(home: &Path) -> Guard {
    let child = std::process::Command::new(bin())
        .args(["gateway", "serve"])
        .env("HERMES_HOME", home)
        .env("DIRIGENT_FAKE_HERMES_LIFETIME_SECS", "60")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start gateway serve");
    let guard = Guard(child);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !home.join("gateway.port").exists() || !home.join("gateway.control").exists() {
        assert!(std::time::Instant::now() < deadline, "gateway did not record its endpoints");
        std::thread::sleep(Duration::from_millis(20));
    }
    guard
}
