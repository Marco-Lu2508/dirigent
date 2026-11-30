//! Zip entries: directories, deflated files, and no symlinks. Zip stores a link as a file with a mode bit, so the
//! mode is read and symlink, device and FIFO modes are refused.

use std::fs::File;
use std::path::Path;

use zip::ZipArchive;

use super::paths::safe_rel;
use super::sink::Sink;
use crate::error::ArchiveError;

const S_IFMT: u32 = 0o170_000;
const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;

pub(super) fn unpack_zip(archive_path: &Path, sink: &mut Sink) -> Result<(), ArchiveError> {
    let file = File::open(archive_path)?;
    let mut zip = ZipArchive::new(file).map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
        let name = entry.name().map_err(|e| ArchiveError::Corrupt(e.to_string()))?.into_owned();
        let rel = safe_rel(name.trim_end_matches('/'))?;
        let kind = entry.unix_mode().map(|m| m & S_IFMT);
        match kind {
            Some(S_IFLNK_MODE) => return Err(unsafe_entry(&name, "symlink")),
            Some(S_IFCHR_MODE | S_IFBLK_MODE) => return Err(unsafe_entry(&name, "device file")),
            Some(S_IFIFO_MODE | S_IFSOCK_MODE) => return Err(unsafe_entry(&name, "special file")),
            _ => {}
        }
        if entry.is_dir() || kind == Some(S_IFDIR) {
            sink.mkdir(&rel)?;
        } else if kind.is_none() || kind == Some(S_IFREG) {
            let mode = entry.unix_mode().map(|m| m & 0o777);
            sink.write_file(&rel, &mut entry, Some(mode.unwrap_or(0o644)))?;
        } else {
            return Err(unsafe_entry(&name, "unsupported entry type"));
        }
    }
    Ok(())
}

const S_IFLNK_MODE: u32 = 0o120_000;
const S_IFCHR_MODE: u32 = 0o020_000;
const S_IFBLK_MODE: u32 = 0o060_000;
const S_IFIFO_MODE: u32 = 0o010_000;
const S_IFSOCK_MODE: u32 = 0o140_000;

fn unsafe_entry(name: &str, reason: &'static str) -> ArchiveError {
    ArchiveError::UnsafeEntry { name: name.to_owned(), reason }
}
