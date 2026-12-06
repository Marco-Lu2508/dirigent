//! Program and arguments of a terminal. TERM7 builds the host shell only; the sandbox branch is completed by TERM8.

use dirigent_term::TermError;

/// Shell used when neither the request nor the settings name one.
const DEFAULT_SHELL: &str = "/bin/sh";
/// Longest shell path accepted, in bytes.
const MAX_SHELL_BYTES: usize = 128;

/// Whether `shell` is an absolute path made of safe characters (`^/[A-Za-z0-9._/-]{1,128}$`).
fn shell_path_ok(shell: &str) -> bool {
    shell.len() <= MAX_SHELL_BYTES
        && shell.starts_with('/')
        && shell.len() > 1
        && shell.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
}

/// Program and arguments for a new terminal.
///
/// # Errors
/// [`TermError::Spawn`] for a shell path that is not absolute or contains unsafe characters, and for a sandboxed
/// terminal (TERM8 provides that branch).
pub fn program_for(sandbox: bool, shell: Option<&str>) -> Result<(String, Vec<String>), TermError> {
    if sandbox {
        // TERM8: build `docker exec -it <container> <shell>` after `SandboxManager::ensure`. Until then, refuse.
        return Err(TermError::Spawn("sandboxed terminals are not available yet".to_owned()));
    }
    let shell = shell.unwrap_or(DEFAULT_SHELL);
    if !shell_path_ok(shell) {
        return Err(TermError::Spawn("shell path is not allowed".to_owned()));
    }
    Ok((shell.to_owned(), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::program_for;

    #[test]
    fn default_host_shell_is_bin_sh_without_arguments() {
        assert_eq!(program_for(false, None).unwrap(), ("/bin/sh".to_owned(), Vec::new()));
    }

    #[test]
    fn rejects_shell_with_shell_metacharacters() {
        assert!(program_for(false, Some("/bin/sh; rm -rf /")).is_err());
        assert!(program_for(false, Some("bin/sh")).is_err());
    }
}
