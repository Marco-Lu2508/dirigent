//! Archive builders for the test kit: honest archives and malicious ones, one per refused case.
//!
//! Each malicious builder writes raw bytes that the standard libraries refuse to produce on purpose (a `..` name,
//! an absolute name, a device node), so the unpacker is tested against what an attacker would send.

use std::io::Write;

use flate2::Compression;
use flate2::write::GzEncoder;

/// One file or link inside a test archive.
#[derive(Debug, Clone)]
pub enum Entry {
    /// Regular file with contents and a unix mode.
    File {
        /// Path inside the archive.
        name: String,
        /// File contents.
        data: Vec<u8>,
        /// Unix mode bits, including any type bits.
        mode: u32,
    },
    /// Directory.
    Dir {
        /// Path inside the archive.
        name: String,
    },
    /// Symbolic link.
    Symlink {
        /// Path inside the archive.
        name: String,
        /// Link target as written.
        target: String,
    },
    /// Hard link (tar only; zip has no hard links). `target` is the archive path it points at.
    Hardlink {
        /// Path inside the archive.
        name: String,
        /// Archive path the link points at.
        target: String,
    },
}

/// Malicious archive shapes. Each one must be refused with a typed error and must write nothing outside `dest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaliciousKind {
    /// Absolute path such as `/tmp/pwned`.
    AbsolutePath,
    /// `../escape` relative path.
    ParentDir,
    /// Symlink whose target is `/etc`.
    SymlinkToEtc,
    /// Symlink `a -> ..` followed by a file `a/../../x`, which climbs out.
    SymlinkEscape,
    /// Hardlink pointing outside the archive.
    HardlinkOutside,
    /// Zip entry whose name climbs out (zip-slip).
    ZipSlip,
    /// Character device node.
    DeviceNode,
}

/// Builds a `.tar.gz` of `entries`.
#[must_use]
pub fn build_tar_gz(entries: &[Entry]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&tar_bytes(entries)).unwrap_or(());
    enc.finish().unwrap_or_default()
}

/// Builds a `.tar.bz2` of `entries`.
#[must_use]
pub fn build_tar_bz2(entries: &[Entry]) -> Vec<u8> {
    let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    enc.write_all(&tar_bytes(entries)).unwrap_or(());
    enc.finish().unwrap_or_default()
}

/// Builds a `.zip` of `entries` with deflate.
#[must_use]
pub fn build_zip(entries: &[Entry]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut out);
        let opts =
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for e in entries {
            match e {
                Entry::File { name, data, mode } => {
                    // `unix_permissions` keeps only 0o777, so a full mode with type bits goes in the attributes.
                    let o = if mode & 0o170_000 != 0 {
                        opts.unix_permissions(0o777).external_attributes(mode << 16)
                    } else {
                        opts.unix_permissions(*mode)
                    };
                    if zip.start_file(name, o).is_ok() {
                        let _ = zip.write_all(data);
                    }
                }
                Entry::Dir { name } => {
                    let _ = zip.add_directory(name, opts);
                }
                Entry::Symlink { name, target } => {
                    // Zip stores a link as a file whose mode says symlink and whose body is the target.
                    let o = opts.unix_permissions(0o777).external_attributes(0o120_777 << 16);
                    if zip.start_file(name, o).is_ok() {
                        let _ = zip.write_all(target.as_bytes());
                    }
                }
                // Zip has no hard links; the entry is skipped rather than silently turned into a file.
                Entry::Hardlink { .. } => {}
            }
        }
        let _ = zip.finish();
    }
    out.into_inner()
}

/// A zip with one file `name` carrying `mode` as its unix mode. Used for device and special-mode cases.
#[must_use]
pub fn build_raw_zip_entry(name: &str, mode: u32) -> Vec<u8> {
    build_zip(&[Entry::File { name: name.to_owned(), data: b"x".to_vec(), mode }])
}

/// Serialises entries as a ustar stream. Names and link targets are written verbatim, so malicious names reach the
/// unpacker unchanged.
fn tar_bytes(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    for e in entries {
        match e {
            Entry::File { name, data, mode } => {
                push_header(&mut out, name, data.len() as u64, *mode, b'0', "");
                out.extend_from_slice(data);
                pad(&mut out, data.len());
            }
            Entry::Dir { name } => push_header(&mut out, name, 0, 0o755, b'5', ""),
            Entry::Symlink { name, target } => push_header(&mut out, name, 0, 0o777, b'2', target),
            Entry::Hardlink { name, target } => push_header(&mut out, name, 0, 0o644, b'1', target),
        }
    }
    out.extend_from_slice(&[0_u8; 1024]);
    out
}

/// Writes one 512-byte ustar header, with an explicit typeflag and link name.
fn push_header(out: &mut Vec<u8>, name: &str, size: u64, mode: u32, typeflag: u8, link: &str) {
    let mut h = [0_u8; 512];
    put(&mut h[0..100], name.as_bytes());
    put(&mut h[100..108], format!("{mode:07o}").as_bytes());
    put(&mut h[108..116], b"0000000");
    put(&mut h[116..124], b"0000000");
    put(&mut h[124..136], format!("{size:011o}").as_bytes());
    put(&mut h[136..148], b"00000000000");
    h[148..156].copy_from_slice(b"        ");
    h[156] = typeflag;
    put(&mut h[157..257], link.as_bytes());
    put(&mut h[257..263], b"ustar");
    h[263..265].copy_from_slice(b"00");
    let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
    put(&mut h[148..156], format!("{sum:06o}\0 ").as_bytes());
    out.extend_from_slice(&h);
}

fn put(field: &mut [u8], value: &[u8]) {
    let n = value.len().min(field.len());
    field[..n].copy_from_slice(&value[..n]);
}

fn pad(out: &mut Vec<u8>, len: usize) {
    let rem = len % 512;
    if rem != 0 {
        out.extend(std::iter::repeat_n(0_u8, 512 - rem));
    }
}
