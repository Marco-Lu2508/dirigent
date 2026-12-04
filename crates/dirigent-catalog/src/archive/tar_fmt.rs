//! Tar entries (tar.gz and tar.bz2 share this code): regular files, directories and symlinks are written. Hardlinks,
//! device nodes, FIFOs and anything else are refused.

use std::io::Read;
use std::path::Path;

use tar::{Archive, EntryType};

use super::paths::{resolve_link, safe_rel};
use super::sink::Sink;
use crate::error::ArchiveError;

pub(super) fn unpack_tar<R: Read>(reader: R, sink: &mut Sink) -> Result<(), ArchiveError> {
    let mut archive = Archive::new(reader);
    archive.set_preserve_permissions(false);
    archive.set_unpack_xattrs(false);
    archive.set_preserve_mtime(false);
    let entries = archive.entries().map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
        let raw_name =
            entry.path().map_err(|e| ArchiveError::Corrupt(e.to_string()))?.to_string_lossy().into_owned();
        let rel = safe_rel(&raw_name)?;
        match entry.header().entry_type() {
            EntryType::Regular | EntryType::Continuous => {
                // The archive's own mode is kept (setuid, setgid and sticky are masked off by the sink). A header
                // without a mode falls back to 0644.
                let mode = entry.header().mode().ok().map(|m| m & 0o777);
                sink.write_file(&rel, &mut entry, Some(mode.unwrap_or(0o644)))?;
            }
            EntryType::Directory => sink.mkdir(&rel)?,
            EntryType::Symlink => {
                let target = link_target(&entry, &raw_name)?;
                // Checked lexically here; the link keeps its relative text so it resolves the same way later.
                resolve_link(&rel, &target)?;
                sink.symlink(&rel, Path::new(&target))?;
            }
            EntryType::Link => return Err(unsafe_entry(&raw_name, "hardlink")),
            EntryType::Char | EntryType::Block => return Err(unsafe_entry(&raw_name, "device file")),
            EntryType::Fifo => return Err(unsafe_entry(&raw_name, "named pipe")),
            _ => return Err(unsafe_entry(&raw_name, "unsupported entry type")),
        }
    }
    Ok(())
}

fn link_target<R: Read>(entry: &tar::Entry<'_, R>, name: &str) -> Result<String, ArchiveError> {
    let target = entry
        .link_name()
        .map_err(|e| ArchiveError::Corrupt(e.to_string()))?
        .ok_or_else(|| unsafe_entry(name, "symlink without target"))?;
    Ok(target.to_string_lossy().into_owned())
}

fn unsafe_entry(name: &str, reason: &'static str) -> ArchiveError {
    ArchiveError::UnsafeEntry { name: name.to_owned(), reason }
}
