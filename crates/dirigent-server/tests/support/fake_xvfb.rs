//! A fake `Xvfb` for the desktop tests: a shell script that logs its arguments and its pid, creates the lock file the
//! way the real server does, and then sleeps. No real X server is needed, and no process runs outside the test's
//! own directory.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_desktop::{FrameSource, RawFrame, SourceFactory, SupervisorConfig};

/// The files of one fake display.
pub struct FakeXvfb {
    /// The directory that holds the script, the lock directory and the logs.
    pub dir: tempfile::TempDir,
    /// The configuration that points the supervisor at the script.
    pub config: SupervisorConfig,
}

impl FakeXvfb {
    /// Writes the script under a fresh directory.
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let lock_dir = dir.path().join("lock");
        std::fs::create_dir(&lock_dir).unwrap();
        let script = dir.path().join("Xvfb");
        let body = format!(
            "#!/bin/sh\nmarker={d}/started\necho \"$@\" > \"$marker\"\necho $$ > {d}/pid\nn=${{1#:}}\necho $$ > {l}/.X$n-lock\nexec sleep 60\n",
            d = dir.path().display(),
            l = lock_dir.display()
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = SupervisorConfig {
            xvfb_program: script.to_string_lossy().into_owned(),
            lock_dir,
            socket_dir: dir.path().join("x11-unix"),
        };
        Self { dir, config }
    }

    /// Present once the script ran: it holds the arguments of the call.
    pub fn started(&self) -> PathBuf {
        self.dir.path().join("started")
    }

    /// The pid the script wrote, once it ran.
    pub fn pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.dir.path().join("pid")).ok()?.trim().parse().ok()
    }

    /// The lock files in the lock directory.
    pub fn locks(&self) -> Vec<String> {
        std::fs::read_dir(&self.config.lock_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }
}

/// A frame source that answers a solid colour of the given size.
pub struct Solid(pub u32, pub u32);

impl FrameSource for Solid {
    fn grab(&mut self) -> Result<RawFrame, dirigent_desktop::DesktopError> {
        Ok(RawFrame { width: self.0, height: self.1, rgb: [255, 0, 0].repeat((self.0 * self.1) as usize) })
    }
}

/// A factory of [`Solid`] sources of 64 by 64 pixels.
pub fn solid_factory() -> SourceFactory {
    Arc::new(|_display| Ok(Box::new(Solid(64, 64)) as Box<dyn FrameSource>))
}

/// True when the process directory of `pid` exists.
pub fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}
