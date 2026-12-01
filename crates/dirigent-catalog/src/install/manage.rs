//! Reading and changing what is installed: versions, the active one, uninstall, cleanup.

use std::path::Path;

use dirigent_types::ids::AgentId;

use super::record::{InstalledRecord, read_record};
use super::{Installer, check_name};
use crate::install_error::InstallError;
use crate::layout::{Active, AgentLock, STAGING_PREFIX, read_active, write_active};

impl Installer {
    /// The active version, if the agent has a managed install.
    #[must_use]
    pub fn installed(&self, id: &AgentId) -> Option<InstalledRecord> {
        let active = read_active(&self.layout, id)?;
        let mut record = read_record(&self.layout.install_dir(id, &active.version, &active.platform))?;
        record.active = true;
        Some(record)
    }

    /// Every installed version of the agent, oldest first (install time, then version text).
    #[must_use]
    pub fn versions(&self, id: &AgentId) -> Vec<InstalledRecord> {
        let active = read_active(&self.layout, id);
        let mut found = Vec::new();
        for version_dir in subdirs(&self.layout.agent_dir(id)) {
            for platform_dir in subdirs(&version_dir) {
                if let Some(mut record) = read_record(&platform_dir) {
                    record.active = active
                        .as_ref()
                        .is_some_and(|a| a.version == record.version && a.platform == record.platform);
                    found.push(record);
                }
            }
        }
        found.sort_by(|a, b| (a.installed_at_ms, &a.version).cmp(&(b.installed_at_ms, &b.version)));
        found
    }

    /// Makes an installed version the active one. `active.json` is replaced by a rename, so a reader sees the old
    /// or the new content, never a partial file.
    ///
    /// # Errors
    ///
    /// Returns [`InstallError::NotInstalled`] for an unknown version and [`InstallError::Busy`] when another
    /// operation on the agent is running.
    pub fn set_active(&self, id: &AgentId, version: &str) -> Result<(), InstallError> {
        check_name(version)?;
        let _lock = AgentLock::acquire(&self.layout, id)?;
        let record = read_record(&self.layout.install_dir(id, version, &self.platform))
            .ok_or_else(|| InstallError::NotInstalled(format!("{id} {version}")))?;
        let active = Active { version: record.version, platform: record.platform };
        write_active(&self.layout, id, &active)
    }

    /// Removes one version, or all of them (`None`). The agent's `home` (its sign-in state) stays.
    ///
    /// # Errors
    ///
    /// Returns [`InstallError::ActiveVersion`] for the active version while others exist,
    /// [`InstallError::NotInstalled`] for an unknown version and [`InstallError::Busy`] while another operation runs.
    pub fn uninstall(&self, id: &AgentId, version: Option<&str>) -> Result<(), InstallError> {
        let _lock = AgentLock::acquire(&self.layout, id)?;
        let all = self.versions(id);
        let victims: Vec<&InstalledRecord> = match version {
            Some(v) => {
                check_name(v)?;
                let record = all
                    .iter()
                    .find(|r| r.version == v)
                    .ok_or_else(|| InstallError::NotInstalled(format!("{id} {v}")))?;
                if record.active && all.len() > 1 {
                    return Err(InstallError::ActiveVersion(v.to_owned()));
                }
                vec![record]
            }
            None => all.iter().collect(),
        };
        for record in &victims {
            remove_install(&record.dir)?;
        }
        if victims.iter().any(|r| r.active) {
            let _ = std::fs::remove_file(self.layout.active_file(id));
        }
        Ok(())
    }

    /// Removes the oldest versions until `keep` remain. The active version is never removed. Returns the count.
    ///
    /// # Errors
    ///
    /// Returns [`InstallError::Busy`] while another operation runs, [`InstallError::Io`] when a removal fails.
    pub fn gc(&self, id: &AgentId, keep: usize) -> Result<usize, InstallError> {
        let _lock = AgentLock::acquire(&self.layout, id)?;
        let all = self.versions(id);
        let mut remaining = all.len();
        let mut removed = 0;
        for record in all.iter().filter(|r| !r.active) {
            if remaining <= keep.max(1) {
                break;
            }
            remove_install(&record.dir)?;
            remaining -= 1;
            removed += 1;
        }
        Ok(removed)
    }

    /// Removes leftovers of installs that never finished: `.staging-*` directories and platform directories without
    /// a record. Meant for server start; an agent whose lock is held is skipped.
    pub fn sweep_staging(&self) {
        for agent in subdirs_all(&self.layout.agents_dir()) {
            let Some(name) = agent.file_name().and_then(|n| n.to_str()) else { continue };
            let id = AgentId::new(name);
            let Ok(_lock) = AgentLock::acquire(&self.layout, &id) else { continue };
            for entry in subdirs_all(&agent) {
                let is_staging =
                    entry.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(STAGING_PREFIX));
                if is_staging {
                    let _ = std::fs::remove_dir_all(&entry);
                }
            }
            for version_dir in subdirs(&agent) {
                for platform_dir in subdirs(&version_dir) {
                    if read_record(&platform_dir).is_none() {
                        let _ = std::fs::remove_dir_all(&platform_dir);
                    }
                }
                let _ = std::fs::remove_dir(&version_dir);
            }
        }
    }
}

/// Removes an install directory and, when it is then empty, its version directory.
fn remove_install(dir: &Path) -> Result<(), InstallError> {
    std::fs::remove_dir_all(dir)?;
    if let Some(parent) = dir.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    Ok(())
}

/// Subdirectories that can hold versions: not hidden and not `home`.
fn subdirs(dir: &Path) -> Vec<std::path::PathBuf> {
    subdirs_all(dir)
        .into_iter()
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && n != "home")
        })
        .collect()
}

fn subdirs_all(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}
