//! Finds processes an agent left behind after its probe: the ones that detached from the probe's process group.

use std::path::Path;

/// The pids of live processes whose command line or executable lies below `dir`, sorted. Found through `/proc`, so
/// only Linux reports anything; zombies and the calling process are skipped.
#[must_use]
pub(super) fn detached_pids(dir: &Path) -> Vec<u32> {
    #[cfg(target_os = "linux")]
    {
        scan(dir)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dir;
        Vec::new()
    }
}

#[cfg(target_os = "linux")]
fn scan(dir: &Path) -> Vec<u32> {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut pids: Vec<u32> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&pid| pid != me && lives_below(pid, dir) && !is_zombie(pid))
        .collect();
    pids.sort_unstable();
    pids
}

#[cfg(target_os = "linux")]
fn lives_below(pid: u32, dir: &Path) -> bool {
    let proc_dir = Path::new("/proc").join(pid.to_string());
    let needle = dir.to_string_lossy().into_owned();
    let cmdline = std::fs::read(proc_dir.join("cmdline")).unwrap_or_default();
    if String::from_utf8_lossy(&cmdline).contains(needle.as_str()) {
        return true;
    }
    // A deleted executable reads as "<path> (deleted)", which still starts with the directory.
    std::fs::read_link(proc_dir.join("exe")).is_ok_and(|exe| exe.starts_with(dir))
}

#[cfg(target_os = "linux")]
fn is_zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| stat.rsplit_once(')').is_some_and(|(_, rest)| rest.trim_start().starts_with('Z')))
}
