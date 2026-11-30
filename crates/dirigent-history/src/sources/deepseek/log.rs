// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Which log file a `DeepSeek` session currently lives in, and how to read its records (Codeg
//! `src-tauri/src/parsers/deepseek.rs`, lines 423-546 and 547-570).
//!
//! A session directory holds generation-addressed logs: `session.jsonl[.zstd]` is generation 0 and
//! `session.vN.jsonl[.zstd]` is generation N. The highest generation of the encoding that wins is the live one.
//! Zstandard logs are bounded: the decoded size is capped at [`MAX_DECOMPRESSED_BYTES`], so a corrupt or hostile
//! file cannot exhaust memory.

use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::HistoryError;
use crate::jsonl::{self, JsonlStats};

/// Decoded size ceiling for one Zstandard log. A real session log is far smaller; anything above this is refused.
pub const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

/// Upstream refuses generations outside JavaScript's safe-integer range rather than saturating them.
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// How a log file is encoded on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// Concatenated Zstandard frames (`.zstd` suffix); the default for `deepseek-acp`.
    Zstd,
    /// Plain JSON Lines (no suffix), written when compression is off.
    Raw,
}

/// Parses `session[.vN].jsonl[.zstd]` into its generation and encoding. `None` for any other name.
#[must_use]
pub fn parse_generation_name(name: &str) -> Option<(u64, Encoding)> {
    let (stem, encoding) = match name.strip_suffix(".zstd") {
        Some(stem) => (stem, Encoding::Zstd),
        None => (name, Encoding::Raw),
    };
    let stem = stem.strip_suffix(".jsonl")?;
    if stem == "session" {
        return Some((0, encoding));
    }
    let digits = stem.strip_prefix("session.v")?;
    // `[1-9][0-9]*`: no `.v0`, no leading zeros, no sign.
    let mut chars = digits.chars();
    if !matches!(chars.next(), Some('1'..='9')) || !chars.all(|c| c.is_ascii_digit()) {
        return None;
    }
    let generation = digits.parse::<u64>().ok()?;
    (generation <= MAX_SAFE_INTEGER).then_some((generation, encoding))
}

/// Picks the live log from a directory listing. Encoding first, generation second; a Zstandard set wins over a
/// raw one (codeg's rule). A listing that fails part way yields nothing, since it cannot prove which generation is
/// newest.
pub fn select_log<I>(entries: I) -> Option<(PathBuf, Encoding)>
where
    I: IntoIterator<Item = std::io::Result<(OsString, PathBuf)>>,
{
    let mut best_zstd: Option<(u64, PathBuf)> = None;
    let mut best_raw: Option<(u64, PathBuf)> = None;
    for entry in entries {
        // A listing that fails part way cannot prove which generation is newest: choose nothing.
        let Ok((name, path)) = entry else {
            return None;
        };
        let Some((generation, encoding)) = name.to_str().and_then(parse_generation_name) else {
            continue;
        };
        // Follows symlinks: a directory named like a log is not one.
        if !path.is_file() {
            continue;
        }
        let slot = match encoding {
            Encoding::Zstd => &mut best_zstd,
            Encoding::Raw => &mut best_raw,
        };
        if slot.as_ref().is_none_or(|(best, _)| generation > *best) {
            *slot = Some((generation, path));
        }
    }
    match (best_zstd, best_raw) {
        (Some((_, zstd)), _) => Some((zstd, Encoding::Zstd)),
        (None, Some((_, raw))) => Some((raw, Encoding::Raw)),
        (None, None) => None,
    }
}

/// Feeds every JSON object in the log at `path` to `on_record`. Zstandard logs are decoded first, bounded by
/// [`MAX_DECOMPRESSED_BYTES`]; a truncated last frame keeps the frames before it.
pub fn for_each_record(
    path: &Path,
    encoding: Encoding,
    on_record: impl FnMut(serde_json::Value),
) -> Result<JsonlStats, HistoryError> {
    match encoding {
        Encoding::Raw => jsonl::read_file(path, on_record),
        Encoding::Zstd => {
            let bytes = decode_bounded(path)?;
            jsonl::read_from(bytes.as_slice(), on_record).map_err(|err| HistoryError::io(path, err))
        }
    }
}

/// Decodes every complete frame of the Zstandard log at `path`, stopping with an error past the cap.
fn decode_bounded(path: &Path) -> Result<Vec<u8>, HistoryError> {
    let file = File::open(path).map_err(|err| HistoryError::io(path, err))?;
    let mut stream = zstd::stream::read::Decoder::new(file).map_err(|err| HistoryError::io(path, err))?;
    let mut decoded = Vec::new();
    // Read one byte past the cap so an oversized log is detectable. On a decode error, `read_to_end` has
    // already appended every byte that decoded cleanly; that prefix is kept on purpose (a live writer may be
    // mid-frame).
    let limit = u64::try_from(MAX_DECOMPRESSED_BYTES).unwrap_or(u64::MAX).saturating_add(1);
    let _ = (&mut stream).take(limit).read_to_end(&mut decoded);
    if decoded.len() > MAX_DECOMPRESSED_BYTES {
        return Err(HistoryError::Unsupported {
            path: path.to_path_buf(),
            message: format!("decompressed log exceeds {MAX_DECOMPRESSED_BYTES} bytes"),
        });
    }
    Ok(decoded)
}
