//! Archive unpacking with traversal, link, device and bomb protection.
//!
//! Every entry is checked before anything is written. Nothing is created outside the destination root, including
//! through symlinks that were themselves created by the archive: each write re-checks its parent after resolving
//! links.

mod paths;
mod sink;
mod tar_fmt;
mod zip_fmt;

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use crate::error::ArchiveError;

/// Archive formats of registry agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    /// Gzip-compressed tar.
    TarGz,
    /// Bzip2-compressed tar.
    TarBz2,
    /// Zip with deflate entries.
    Zip,
    /// A single file, stored under the requested name with mode 0755.
    Raw,
}

/// Caps on what an archive may expand to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnpackLimits {
    /// Most entries (files, directories and links) accepted.
    pub max_entries: u64,
    /// Most bytes written across all file entries, measured on the decompressed data, not the declared sizes.
    pub max_total_bytes: u64,
}

impl Default for UnpackLimits {
    fn default() -> Self {
        Self { max_entries: 50_000, max_total_bytes: 8 << 30 }
    }
}

/// What was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnpackReport {
    /// Entries written.
    pub entries: u64,
    /// File bytes written.
    pub bytes: u64,
    /// Paths of the written regular files, relative to the destination.
    pub files: Vec<PathBuf>,
}

/// Unpacks `archive` into `dest`, creating it if needed. For [`ArchiveFormat::Raw`] the file is copied to
/// `dest/raw_name` with mode 0755 and `raw_name` must be a single safe path component.
pub fn unpack(
    archive: &Path,
    format: ArchiveFormat,
    dest: &Path,
    raw_name: &str,
    limits: UnpackLimits,
) -> Result<UnpackReport, ArchiveError> {
    let mut sink = sink::Sink::new(dest, limits)?;
    match format {
        ArchiveFormat::TarGz => {
            let reader = flate2::read::GzDecoder::new(open(archive)?);
            tar_fmt::unpack_tar(reader, &mut sink)?;
        }
        ArchiveFormat::TarBz2 => {
            let reader = bzip2::read::BzDecoder::new(open(archive)?);
            tar_fmt::unpack_tar(reader, &mut sink)?;
        }
        ArchiveFormat::Zip => zip_fmt::unpack_zip(archive, &mut sink)?,
        ArchiveFormat::Raw => {
            let rel = paths::safe_rel(raw_name)?;
            let source = open(archive)?;
            sink.write_file(&rel, source, Some(0o755))?;
        }
    }
    Ok(sink.finish())
}

fn open(path: &Path) -> Result<BufReader<File>, ArchiveError> {
    Ok(BufReader::new(File::open(path)?))
}

/// Copies `reader` into `writer`, failing as soon as the total would pass `remaining`. Used for every file entry so
/// that a zip bomb is stopped by the bytes actually produced, whatever the header says.
pub(super) fn copy_bounded(
    reader: &mut dyn Read,
    writer: &mut dyn std::io::Write,
    remaining: &mut u64,
    limit: u64,
) -> Result<u64, ArchiveError> {
    let mut buf = vec![0_u8; 64 * 1024];
    let mut written = 0_u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            return Ok(written);
        }
        let n64 = u64::try_from(n).unwrap_or(u64::MAX);
        if n64 > *remaining {
            return Err(ArchiveError::LimitExceeded { what: "unpacked size", limit });
        }
        *remaining -= n64;
        written += n64;
        writer.write_all(&buf[..n])?;
    }
}
