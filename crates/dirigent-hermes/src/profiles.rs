//! Profile discovery for local instances: `default` plus the directories under `<root>/profiles/`.

use std::path::{Path, PathBuf};

use crate::config::{HermesInstanceConfig, Transport};
use crate::error::HermesError;

/// A Hermes profile found on an instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInfo {
    /// Profile name as passed to `-p`.
    pub name: String,
    /// True for the root profile (`default`).
    pub is_default: bool,
    /// The profile's home directory, when known locally.
    pub home: Option<PathBuf>,
}

/// Lists the profiles of a local instance that pass its filter, `default` first, then sorted by name.
///
/// Only local transports are scanned from disk; remote and container instances need `profiles.list` from the
/// gateway, which arrives with H2. Plain files under `profiles/` are ignored.
pub async fn scan_profiles(cfg: &HermesInstanceConfig) -> Result<Vec<ProfileInfo>, HermesError> {
    if cfg.transport != Transport::Local {
        return Err(HermesError::Protocol(
            "profile scan needs a local instance; remote profiles come from the gateway".into(),
        ));
    }
    let root = match &cfg.home {
        Some(root) => root.clone(),
        None => default_root(),
    };
    let names = tokio::task::spawn_blocking(move || read_profile_dirs(&root))
        .await
        .map_err(|error| HermesError::Protocol(format!("profile scan task failed: {error}")))??;
    let mut profiles =
        vec![ProfileInfo { name: "default".to_owned(), is_default: true, home: cfg.home.clone() }];
    for name in names {
        if cfg.profiles.allows(&name) {
            profiles.push(ProfileInfo {
                name: name.clone(),
                is_default: false,
                home: cfg.home.as_ref().map(|root| root.join("profiles").join(&name)),
            });
        }
    }
    Ok(profiles)
}

/// Directory names under `<root>/profiles/`, sorted. A missing `profiles/` directory means no named profiles.
fn read_profile_dirs(root: &Path) -> Result<Vec<String>, HermesError> {
    let dir = root.join("profiles");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(HermesError::Io(error)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        if let Ok(name) = entry.file_name().into_string()
            && !name.starts_with('.')
        {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Hermes' default root when the instance configures none: `~/.hermes`.
fn default_root() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from);
    home.join(".hermes")
}
