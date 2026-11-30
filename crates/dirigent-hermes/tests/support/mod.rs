//! Shared helpers for the Hermes tests: shell shims written to a temp directory, and instance configs that run them.
//! Nothing here starts a real Hermes, SSH host or model.

#![allow(dead_code, clippy::missing_panics_doc)]

use std::path::{Path, PathBuf};

use dirigent_hermes::{HermesInstanceConfig, ProfileFilter, Transport};

#[allow(clippy::expect_used)] // test helper: a failed shim write should panic the test
/// Writes an executable `/bin/sh` script named `name` into `dir` and returns its path.
pub fn write_shim(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write shim");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod shim");
    path
}

/// A local instance whose `program` is the given shim.
pub fn local_config(program: &Path, home: Option<PathBuf>) -> HermesInstanceConfig {
    HermesInstanceConfig {
        id: "hermes".to_owned(),
        program: program.display().to_string(),
        home,
        profiles: ProfileFilter::All,
        transport: Transport::Local,
        warm_spare: false,
    }
}
