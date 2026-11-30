//! Size of the browser's WebAssembly bundle: raw bytes and gzip level 9 bytes.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use flate2::Compression;
use flate2::write::GzEncoder;

/// Sizes of the `.wasm` file in the UI's dist directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasmSize {
    /// Size of the file as built.
    pub raw_bytes: u64,
    /// Size after gzip at level 9.
    pub gzip_bytes: u64,
}

/// Finds the single `.wasm` file directly inside `dist`.
///
/// # Errors
///
/// Fails if `dist` cannot be read, contains no `.wasm` file, or contains more than one.
pub fn find_wasm(dist: &Path) -> anyhow::Result<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dist).with_context(|| format!("cannot read {}", dist.display()))? {
        let path = entry.context("cannot read a directory entry")?.path();
        if path.extension().is_some_and(|ext| ext == "wasm") {
            found.push(path);
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => anyhow::bail!("no .wasm file in {}; run `just ui-build` first", dist.display()),
        n => anyhow::bail!("{n} .wasm files in {}; expected one", dist.display()),
    }
}

/// Measures the raw and gzip-9 size of `wasm`.
///
/// # Errors
///
/// Fails if the file cannot be read or compressed.
pub fn measure_file(wasm: &Path) -> anyhow::Result<WasmSize> {
    let bytes = std::fs::read(wasm).with_context(|| format!("cannot read {}", wasm.display()))?;
    Ok(WasmSize { raw_bytes: bytes.len() as u64, gzip_bytes: gzip9_len(&bytes)? })
}

/// Length in bytes of `data` compressed with gzip at level 9.
///
/// # Errors
///
/// Fails only if the in-memory encoder reports an error.
pub fn gzip9_len(data: &[u8]) -> anyhow::Result<u64> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data).context("gzip write failed")?;
    let out = encoder.finish().context("gzip finish failed")?;
    Ok(out.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repetitive_data_compresses_and_empty_is_small() -> anyhow::Result<()> {
        let data = vec![b'a'; 10_000];
        let gz = gzip9_len(&data)?;
        assert!(gz < 200, "10 kB of one byte must compress far below 200 bytes, got {gz}");
        assert!(gzip9_len(&[])? > 0, "a gzip stream has a header even for empty input");
        Ok(())
    }

    #[test]
    fn finds_exactly_one_wasm_file() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(find_wasm(dir.path()).is_err(), "empty directory has no wasm");
        std::fs::write(dir.path().join("app_bg.wasm"), b"\0asm")?;
        std::fs::write(dir.path().join("index.html"), b"<html>")?;
        assert_eq!(find_wasm(dir.path())?, dir.path().join("app_bg.wasm"));
        std::fs::write(dir.path().join("other.wasm"), b"\0asm")?;
        assert!(find_wasm(dir.path()).is_err(), "two wasm files are ambiguous");
        Ok(())
    }

    #[test]
    fn measure_file_reports_raw_and_compressed_sizes() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("x.wasm");
        std::fs::write(&path, vec![0u8; 4096])?;
        let size = measure_file(&path)?;
        assert_eq!(size.raw_bytes, 4096);
        assert!(size.gzip_bytes < size.raw_bytes);
        Ok(())
    }
}
