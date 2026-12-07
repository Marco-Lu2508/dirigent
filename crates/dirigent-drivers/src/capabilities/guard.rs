//! What the probe may run and with which environment: the allow-listed child environment, the configured-command
//! resolution and the privilege check.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::CapabilityError;

/// Names of the parent environment variables a listing command inherits. Everything else (every `DIRIGENT_*`
/// variable, API keys, tokens, cloud credentials, `SSH_AUTH_SOCK`, ...) is dropped.
pub const ALLOWED_ENV: &[&str] =
    &["PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "TZ"];

/// Variables forced for every listing command: plain text, no colours, no pager, a wide terminal so tables do not wrap.
const FORCED_ENV: &[(&str, &str)] =
    &[("TERM", "dumb"), ("NO_COLOR", "1"), ("COLUMNS", "200"), ("LINES", "50")];

/// The environment of a listing command, built from an allow-list: the [`ALLOWED_ENV`] entries of `parent`, the
/// forced plain-text variables, then `extra` (the agent configuration's own entries, for example `HERMES_HOME`).
/// An `extra` entry whose name starts with `DIRIGENT_` is dropped, so a configuration cannot smuggle one in.
#[must_use]
pub fn child_env(
    parent: impl IntoIterator<Item = (OsString, OsString)>,
    extra: &[(String, String)],
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = parent
        .into_iter()
        .filter(|(name, _)| name.to_str().is_some_and(|name| ALLOWED_ENV.contains(&name)))
        .collect();
    let mut set = |name: &str, value: &str| {
        env.retain(|(existing, _)| existing != OsStr::new(name));
        env.push((OsString::from(name), OsString::from(value)));
    };
    for (name, value) in FORCED_ENV {
        set(name, value);
    }
    for (name, value) in extra {
        if !name.starts_with("DIRIGENT_") && !name.is_empty() && !name.contains('=') && !name.contains('\0') {
            set(name, value);
        }
    }
    env
}

/// Whether `path` is a regular file (symlinks followed) with an execute bit.
fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Resolves the agent's configured command to an absolute path. A configured value with a `/` must be absolute; a bare
/// name is looked up in the absolute entries of `search_path` (relative and empty entries are ignored).
pub fn resolve_program(configured: &str, search_path: Option<&OsStr>) -> Result<PathBuf, CapabilityError> {
    if configured.is_empty() || configured.contains('\0') {
        return Err(CapabilityError::NotFound(String::new()));
    }
    if configured.contains('/') {
        let path = PathBuf::from(configured);
        if !path.is_absolute() {
            return Err(CapabilityError::Refused(
                "the configured command must be an absolute path or a bare name".into(),
            ));
        }
        return if is_executable_file(&path) {
            Ok(path)
        } else {
            Err(CapabilityError::NotFound(configured.to_owned()))
        };
    }
    if configured == "." || configured == ".." {
        return Err(CapabilityError::Refused("the configured command is not a program name".into()));
    }
    let found =
        search_path.into_iter().flat_map(std::env::split_paths).filter(|dir| dir.is_absolute()).find_map(
            |dir| {
                let candidate = dir.join(configured);
                is_executable_file(&candidate).then_some(candidate)
            },
        );
    found.ok_or_else(|| CapabilityError::NotFound(configured.to_owned()))
}

/// Allows `requested` only when it is an absolute path to the very file `configured` resolves to (compared after
/// resolving every symlink and `..`). A relative path, a symlink to another binary and a same-named binary elsewhere
/// are refused.
pub(super) fn authorize(requested: &Path, configured: &Path) -> Result<(), CapabilityError> {
    if !requested.is_absolute() {
        return Err(CapabilityError::Refused("a relative path is never run".into()));
    }
    let wanted = std::fs::canonicalize(requested)
        .map_err(|_| CapabilityError::NotFound(requested.display().to_string()))?;
    let allowed = std::fs::canonicalize(configured)
        .map_err(|_| CapabilityError::NotFound(configured.display().to_string()))?;
    if wanted == allowed {
        Ok(())
    } else {
        Err(CapabilityError::Refused(format!("{} is not the configured command", requested.display())))
    }
}

/// Refuses to run the command as root unless the operator allowed it.
pub fn check_unprivileged(is_root: bool, allow_privileged: bool) -> Result<(), CapabilityError> {
    if is_root && !allow_privileged { Err(CapabilityError::Privileged) } else { Ok(()) }
}
