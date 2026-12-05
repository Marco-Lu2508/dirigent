//! A child process the fake agent leaves running, for the probe-reaping tests.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Deserialize;

/// A child that outlives the handshake and records its pid in a file.
#[derive(Debug, Clone, Deserialize)]
pub struct Grandchild {
    /// The file the child writes its pid to.
    pub pid_file: PathBuf,
    /// Text placed in the child's command line, so a scan by install directory finds the child.
    pub marker: String,
    /// Starts the child with `setsid`, so it leaves the probe's process group.
    #[serde(default)]
    pub detached: bool,
}

/// Starts the child and waits until it has written its pid. The child runs until something kills it.
///
/// # Errors
///
/// Fails when the child cannot start or does not write its pid within five seconds.
pub fn start(spec: &Grandchild) -> anyhow::Result<()> {
    const SCRIPT: &str = "echo $$ > \"$1\"; while :; do sleep 1; done";
    let mut command = if spec.detached {
        let mut setsid = Command::new("setsid");
        setsid.arg("sh");
        setsid
    } else {
        Command::new("sh")
    };
    command
        .arg("-c")
        .arg(SCRIPT)
        .arg("sh")
        .arg(&spec.pid_file)
        .arg(&spec.marker)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn()?;
    for _ in 0..500 {
        if std::fs::read_to_string(&spec.pid_file).is_ok_and(|text| !text.trim().is_empty()) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    anyhow::bail!("the grandchild did not write its pid to {}", spec.pid_file.display())
}
