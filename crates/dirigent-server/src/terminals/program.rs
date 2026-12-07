//! Program and arguments of a terminal: the host shell, or `docker exec -it` into the session's sandbox container.
//!
//! # Descriptor hygiene
//!
//! The server opens its own files with `O_CLOEXEC`, so a terminal's shell only inherits descriptors that the launcher
//! handed to the server (systemd socket activation starts at fd 3, for example). [`wrap_closing_fds`] runs the program
//! through a small shell wrapper that closes those inherited descriptors before it `exec`s the program, so the program
//! keeps its pid and the PTY child is the shell afterwards.
//!
//! - With bash present (`/bin/bash` or `/usr/bin/bash`), every descriptor above 2 is closed.
//! - Otherwise the wrapper is POSIX `sh` and closes descriptors 3 to 9 only: dash accepts single-digit descriptor
//!   numbers in redirections, so it cannot close fd 10 and above. That is a shell limitation; this crate allows no
//!   `unsafe` code and no extra dependency to close them another way.

use std::path::Path;

use dirigent_term::TermError;

/// Shell used when neither the request nor the settings name one.
const DEFAULT_SHELL: &str = "/bin/sh";
/// Longest shell path accepted, in bytes.
const MAX_SHELL_BYTES: usize = 128;
/// The container engine client a sandboxed terminal runs through.
const DOCKER: &str = "docker";
/// Bash candidates for the full descriptor sweep, in preference order.
const BASH_PATHS: &[&str] = &["/bin/bash", "/usr/bin/bash"];
/// Wrapper script for bash: closes every descriptor above 2 that is open. `/proc/self/fd` is read by bash itself.
const SWEEP_SCRIPT: &str = r#"for f in /proc/self/fd/*; do n=${f##*/}; case $n in 0|1|2) ;; *) eval "exec $n>&-" ;; esac; done; exec "$@""#;
/// Wrapper script for dash: closes descriptors 3 to 9. Each close is guarded, so a descriptor that is not open is no error.
const DASH_SCRIPT: &str = "{ exec 3>&-; } 2>/dev/null; { exec 4>&-; } 2>/dev/null; { exec 5>&-; } 2>/dev/null; \
{ exec 6>&-; } 2>/dev/null; { exec 7>&-; } 2>/dev/null; { exec 8>&-; } 2>/dev/null; { exec 9>&-; } 2>/dev/null; \
exec \"$@\"";

/// Whether `shell` is an absolute path made of safe characters (`^/[A-Za-z0-9._/-]{1,128}$`).
fn shell_path_ok(shell: &str) -> bool {
    shell.len() <= MAX_SHELL_BYTES
        && shell.starts_with('/')
        && shell.len() > 1
        && shell.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
}

/// Fails with [`TermError::Spawn`] unless `shell` is an absolute path made of safe characters.
pub(crate) fn check_shell(shell: &str) -> Result<(), TermError> {
    if shell_path_ok(shell) { Ok(()) } else { Err(TermError::Spawn("shell path is not allowed".to_owned())) }
}

/// The first bash that exists on this host, if any.
fn find_bash() -> Option<&'static str> {
    BASH_PATHS.iter().copied().find(|path| Path::new(path).is_file())
}

/// Wraps `program args...` so that inherited descriptors above 2 are closed before it runs. Returns the wrapper program
/// and its arguments: `sh -c <script> <name> <program> <args...>`, with each argument a separate argv entry, so no
/// argument is re-quoted or re-parsed by a shell.
///
/// The bash path is used when bash exists; otherwise the dash path (fds 3 to 9 only) with `/bin/sh`.
#[must_use]
pub fn wrap_closing_fds(program: &str, args: &[String]) -> (String, Vec<String>) {
    match find_bash() {
        Some(bash) => wrap_closing_fds_with(bash, SWEEP_SCRIPT, program, args),
        None => wrap_closing_fds_with(DEFAULT_SHELL, DASH_SCRIPT, program, args),
    }
}

/// Wraps `program args...` with an explicit wrapper `shell` and `script`. Used by [`wrap_closing_fds`]; exposed so the
/// dash fallback can be tested on a host that also has bash.
#[must_use]
pub fn wrap_closing_fds_with(
    shell: &str,
    script: &str,
    program: &str,
    args: &[String],
) -> (String, Vec<String>) {
    let mut full = vec!["-c".to_owned(), script.to_owned(), shell.to_owned(), program.to_owned()];
    full.extend(args.iter().cloned());
    (shell.to_owned(), full)
}

/// Program and arguments of the host shell: `settings_shell` or `/bin/sh`, wrapped to close inherited descriptors.
///
/// # Errors
/// [`TermError::Spawn`] when the shell path is not absolute or contains unsafe characters.
pub fn host_shell(settings_shell: Option<&str>) -> Result<(String, Vec<String>), TermError> {
    let shell = settings_shell.unwrap_or(DEFAULT_SHELL);
    check_shell(shell)?;
    Ok(wrap_closing_fds(shell, &[]))
}

/// Program and arguments of one script run: `/bin/sh -c <command>` on the host, or the same inside the sandbox
/// container through `docker exec`. The command is one argv entry and is never joined into a shell string here.
#[must_use]
pub(crate) fn script_command(container: Option<&str>, command: &str) -> (String, Vec<String>) {
    match container {
        None => wrap_closing_fds(DEFAULT_SHELL, &["-c".to_owned(), command.to_owned()]),
        Some(container) => {
            let args = vec![
                "exec".to_owned(),
                "-it".to_owned(),
                container.to_owned(),
                DEFAULT_SHELL.to_owned(),
                "-c".to_owned(),
                command.to_owned(),
            ];
            wrap_closing_fds(DOCKER, &args)
        }
    }
}

/// Program and arguments of a shell inside the sandbox container `container`: `docker exec -it <container> <shell>`,
/// with the `docker` client wrapped to close inherited descriptors.
///
/// # Errors
/// [`TermError::Spawn`] when `shell` is not a safe absolute path.
pub fn sandbox_shell(container: &str, shell: &str) -> Result<(String, Vec<String>), TermError> {
    check_shell(shell)?;
    let args = vec!["exec".to_owned(), "-it".to_owned(), container.to_owned(), shell.to_owned()];
    Ok(wrap_closing_fds(DOCKER, &args))
}

#[cfg(test)]
mod tests {
    use super::{DASH_SCRIPT, DEFAULT_SHELL, host_shell, sandbox_shell, wrap_closing_fds_with};
    use std::fmt::Write as _;

    #[test]
    fn host_shell_is_wrapped_and_keeps_the_shell_as_the_program() {
        let (program, args) = host_shell(Some("/bin/bash")).unwrap();
        assert_eq!(args[0], "-c");
        assert_eq!(args[2], "/bin/bash");
        assert_eq!(args[3], "/bin/bash");
        assert_eq!(args.len(), 4);
        assert_ne!(program.len(), 0);
    }

    #[test]
    fn rejects_shell_with_shell_metacharacters() {
        assert!(host_shell(Some("/bin/sh; rm -rf /")).is_err());
        assert!(host_shell(Some("bin/sh")).is_err());
    }

    #[test]
    fn sandbox_shell_runs_docker_exec_with_a_tty_inside_the_wrapper() {
        let (_, args) = sandbox_shell("dirigent-ws-1", "/bin/sh").unwrap();
        // The wrapper argv ends with: docker exec -it dirigent-ws-1 /bin/sh.
        let tail: Vec<&str> = args[args.len() - 5..].iter().map(String::as_str).collect();
        assert_eq!(tail, ["docker", "exec", "-it", "dirigent-ws-1", "/bin/sh"]);
        assert!(sandbox_shell("dirigent-ws-1", "/bin/sh; rm -rf /").is_err());
    }

    #[test]
    fn wrapper_passes_program_and_args_through_as_separate_argv_entries() {
        let args: Vec<String> =
            ["a b", "it's", "$HOME", "x\"y", ""].iter().map(|s| (*s).to_owned()).collect();
        let (program, full) = wrap_closing_fds_with("/bin/sh", "SCRIPT", "/usr/bin/tool", &args);
        assert_eq!(program, "/bin/sh");
        assert_eq!(full[0], "-c");
        assert_eq!(full[1], "SCRIPT");
        assert_eq!(full[2], "/bin/sh");
        assert_eq!(full[3], "/usr/bin/tool");
        assert_eq!(&full[4..], args.as_slice());
    }

    /// Descriptor numbers open in process `pid`, read from outside the process.
    fn fds_of(pid: u32) -> Vec<u32> {
        let mut fds: Vec<u32> = std::fs::read_dir(format!("/proc/{pid}/fd"))
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
            .collect();
        fds.sort_unstable();
        fds
    }

    /// Dash fallback (fds 3 to 9 only): the outer process opens descriptors 3 to 11, then runs the dash wrapper around
    /// a child that writes its pid and sleeps. Asserts that 3 to 9 are closed, and that 10 and 11 stay open, because
    /// the dash wrapper cannot reach them: that is the documented limit of the fallback. Skipped when `/bin/sh` is not dash.
    #[test]
    fn dash_fallback_closes_3_to_9_and_leaves_10_and_above() {
        let sh_is_dash =
            std::fs::canonicalize("/bin/sh").is_ok_and(|p| p.file_name().is_some_and(|n| n == "dash"));
        if !sh_is_dash {
            println!("SKIP dash fallback test: /bin/sh is not dash on this host");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let child_script = format!("echo $$ > {}; exec sleep 30", pid_file.display());
        let (program, argv) = wrap_closing_fds_with(
            DEFAULT_SHELL,
            DASH_SCRIPT,
            DEFAULT_SHELL,
            &["-c".to_owned(), child_script],
        );
        // Outer script opens 3 to 11 (inherited by the wrapper), then execs the wrapper with its argv.
        let mut opens = String::new();
        for n in 3..=11 {
            let _ = write!(opens, " {n}>/dev/null");
        }
        let outer = format!("exec{opens}; exec \"$@\"");
        let opener = ["/bin/bash", "/usr/bin/bash"].into_iter().find(|p| std::path::Path::new(p).is_file());
        let Some(opener) = opener else {
            println!("SKIP dash fallback test: bash is absent, needed to open fds 10 and 11 (dash cannot)");
            return;
        };
        let mut cmd = std::process::Command::new(opener);
        cmd.arg("-c").arg(outer).arg("outer").arg(&program).args(&argv);
        let mut child = cmd.spawn().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let pid: u32 = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_file).ok().and_then(|t| t.trim().parse().ok()) {
                break pid;
            }
            assert!(std::time::Instant::now() < deadline, "dash fallback child pid file never written");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let fds = fds_of(pid);
        let _ = child.kill();
        let _ = child.wait();
        println!("dash fallback child pid {pid}: open descriptors {fds:?}");
        let closed_range_open: Vec<u32> = fds.iter().copied().filter(|fd| (3..=9).contains(fd)).collect();
        assert!(closed_range_open.is_empty(), "dash wrapper left fds 3 to 9 open: {closed_range_open:?}");
        assert!(
            fds.contains(&10) && fds.contains(&11),
            "dash fallback is limited to fds 3 to 9: fds 10 and 11 were expected to stay open, got {fds:?}"
        );
    }
}
