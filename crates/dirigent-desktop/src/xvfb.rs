//! The Xvfb child: display number, socket directory, argument array, spawn and readiness. No shell is involved: the
//! program and each argument are separate strings handed to the operating system.

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep};

use crate::error::DesktopError;

/// First display number tried.
pub const DISPLAY_FIRST: u32 = 99;
/// Last display number tried.
pub const DISPLAY_LAST: u32 = 199;
/// Mode of the display socket directory: only the server's own user.
pub const SOCKET_DIR_MODE: u32 = 0o700;
/// Mode of a system-owned shared X11 socket directory (`root`, sticky world-writable `drwxrwxrwt`).
const SYSTEM_SOCKET_DIR_MODE: u32 = 0o1777;
/// How long the display may take to create its lock file.
const READY_TIMEOUT: Duration = Duration::from_secs(5);

/// `<lock_dir>/.X<n>-lock`, the file Xvfb creates for display `n`.
#[must_use]
pub fn lock_path(lock_dir: &Path, display: u32) -> PathBuf {
    lock_dir.join(format!(".X{display}-lock"))
}

/// `<socket_dir>/X<n>`, the unix socket of display `n`.
#[must_use]
pub fn socket_path(socket_dir: &Path, display: u32) -> PathBuf {
    socket_dir.join(format!("X{display}"))
}

/// The first display number whose lock file and socket do not exist (a dangling link counts as existing).
///
/// # Errors
/// [`DesktopError::NoDisplay`] when every number of the range is taken.
pub fn pick_display(lock_dir: &Path, socket_dir: &Path) -> Result<u32, DesktopError> {
    let taken = |path: PathBuf| fs::symlink_metadata(path).is_ok();
    (DISPLAY_FIRST..=DISPLAY_LAST)
        .find(|n| !taken(lock_path(lock_dir, *n)) && !taken(socket_path(socket_dir, *n)))
        .ok_or(DesktopError::NoDisplay)
}

/// Makes sure the socket directory exists, is a real directory (not a link), and is safe for X11 sockets:
/// - created as `0700` when missing;
/// - owned by this user and tightened to `0700` when wider;
/// - or an existing system directory owned by `root` with sticky mode `1777` (as created by `systemd-tmpfiles`).
///
/// # Errors
/// [`DesktopError::SocketDir`] when the directory cannot be made safe.
pub fn ensure_socket_dir(dir: &Path) -> Result<(), DesktopError> {
    let uid = rustix::process::getuid().as_raw();
    match fs::symlink_metadata(dir) {
        Err(err) if err.kind() == ErrorKind::NotFound => DirBuilder::new()
            .recursive(true)
            .mode(SOCKET_DIR_MODE)
            .create(dir)
            .map_err(|_| DesktopError::SocketDir)?,
        Err(_) => return Err(DesktopError::SocketDir),
        Ok(meta) => {
            if !meta.is_dir() {
                return Err(DesktopError::SocketDir);
            }
            if meta.uid() == uid {
                if meta.mode() & 0o7077 != 0 {
                    fs::set_permissions(dir, fs::Permissions::from_mode(SOCKET_DIR_MODE))
                        .map_err(|_| DesktopError::SocketDir)?;
                }
            } else if is_safe_system_socket_dir(true, meta.uid(), meta.mode()) {
                return Ok(());
            } else {
                return Err(DesktopError::SocketDir);
            }
        }
    }
    let meta = fs::symlink_metadata(dir).map_err(|_| DesktopError::SocketDir)?;
    if meta.is_dir()
        && ((meta.uid() == uid && meta.mode() & 0o7777 == SOCKET_DIR_MODE)
            || is_safe_system_socket_dir(true, meta.uid(), meta.mode()))
    {
        Ok(())
    } else {
        Err(DesktopError::SocketDir)
    }
}

/// True only for a real directory owned by `root` (`uid == 0`) with sticky `1777` permissions.
const fn is_safe_system_socket_dir(is_dir: bool, owner_uid: u32, mode: u32) -> bool {
    is_dir && owner_uid == 0 && (mode & 0o7777) == SYSTEM_SOCKET_DIR_MODE
}

/// The arguments after the program name: `:<n> -screen 0 <w>x<h>x24 -nolisten tcp`. The display never listens on TCP.
#[must_use]
pub fn argv(display: u32, width: u32, height: u32) -> Vec<String> {
    vec![
        format!(":{display}"),
        "-screen".to_owned(),
        "0".to_owned(),
        format!("{width}x{height}x24"),
        "-nolisten".to_owned(),
        "tcp".to_owned(),
    ]
}

/// Starts the child in its own process group, with no input and no output, and only `PATH` in its environment.
///
/// # Errors
/// [`DesktopError::Spawn`] when the program cannot be started.
pub async fn spawn(program: &str, display: u32, width: u32, height: u32) -> Result<Child, DesktopError> {
    for attempt in 0..3 {
        let mut command = Command::new(program);
        command
            .args(argv(display, width, height))
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .process_group(0);
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        match command.spawn() {
            Ok(child) => return Ok(child),
            // A script written a moment ago can still be open in another thread's fork; try again briefly.
            Err(err) if err.kind() == ErrorKind::ExecutableFileBusy && attempt < 2 => {
                sleep(Duration::from_millis(25)).await;
            }
            Err(_) => return Err(DesktopError::Spawn),
        }
    }
    Err(DesktopError::Spawn)
}

/// Waits until the display has created its lock file.
///
/// # Errors
/// [`DesktopError::Spawn`] when the child exits first or the lock file does not appear in time.
pub async fn wait_ready(lock: &Path, child: &mut Child) -> Result<(), DesktopError> {
    let deadline = Instant::now() + READY_TIMEOUT;
    while Instant::now() < deadline {
        if fs::symlink_metadata(lock).is_ok() {
            return Ok(());
        }
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(DesktopError::Spawn);
        }
        sleep(Duration::from_millis(20)).await;
    }
    Err(DesktopError::Spawn)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The argument array carries the TCP ban and the size, one argument each.
    #[test]
    fn argv_is_an_array_with_nolisten_tcp() {
        let args = argv(7, 320, 240);
        assert_eq!(args, [":7", "-screen", "0", "320x240x24", "-nolisten", "tcp"]);
    }

    /// A taken lock file moves the choice to the next number; a taken socket does too.
    #[test]
    fn display_comes_from_a_free_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(pick_display(dir.path(), dir.path()).unwrap(), DISPLAY_FIRST);
        fs::write(lock_path(dir.path(), DISPLAY_FIRST), b"1").unwrap();
        assert_eq!(pick_display(dir.path(), dir.path()).unwrap(), DISPLAY_FIRST + 1);
        fs::write(socket_path(dir.path(), DISPLAY_FIRST + 1), b"").unwrap();
        assert_eq!(pick_display(dir.path(), dir.path()).unwrap(), DISPLAY_FIRST + 2);
    }

    /// A new directory gets mode 0700, a wide one of ours is tightened, a link is refused.
    #[test]
    fn socket_dir_is_private() {
        let root = tempfile::tempdir().unwrap();
        let fresh = root.path().join("fresh/.X11-unix");
        ensure_socket_dir(&fresh).unwrap();
        assert_eq!(fs::metadata(&fresh).unwrap().mode() & 0o7777, 0o700);
        let wide = root.path().join("wide");
        fs::create_dir(&wide).unwrap();
        fs::set_permissions(&wide, fs::Permissions::from_mode(0o1777)).unwrap();
        ensure_socket_dir(&wide).unwrap();
        assert_eq!(fs::metadata(&wide).unwrap().mode() & 0o7777, 0o700);
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&wide, &link).unwrap();
        assert_eq!(ensure_socket_dir(&link), Err(DesktopError::SocketDir));
    }

    /// A system-owned directory is accepted only when it is a real directory owned by `root` with sticky mode `1777`.
    #[test]
    fn system_socket_dir_requires_root_and_sticky_bit() {
        assert!(is_safe_system_socket_dir(true, 0, 0o41777));
        assert!(!is_safe_system_socket_dir(false, 0, 0o41777));
        assert!(!is_safe_system_socket_dir(true, 1000, 0o41777));
        assert!(!is_safe_system_socket_dir(true, 0, 0o40777));
        assert!(!is_safe_system_socket_dir(true, 0, 0o40755));
    }
}
