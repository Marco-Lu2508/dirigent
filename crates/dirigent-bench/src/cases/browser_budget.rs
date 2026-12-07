//! The `browser_budget` case (P4 PB22, section 7 of the P4 design): the compressed size of the `dirigent-ui` WebAssembly
//! bundle against the 2 MB budget, and the canvas cull budget of PB14.
//!
//! The bundle is read from the UI's `dist` directory. This case never builds it: a wasm build is a separate step
//! (`just ui-build`). When the directory holds no bundle, the case prints `not measured` and says why, and exits 0. It
//! does not fail the build, because the bundle is simply absent, and it does not print a number it did not measure.
//!
//! The canvas figure is the PB14 expectation (`crates/dirigent-ui/tests/canvas_bench.rs`, 200 items, 1,000 pan steps,
//! p95 under 4 ms). The case does not re-measure it: the cull code is in `dirigent-ui`, which this crate does not
//! depend on. The number is printed as a recorded expectation, never as a measurement.

use std::fmt::Write as _;
use std::path::Path;

use crate::wasm::{self, WasmSize};

/// Budget of the compressed bundle in bytes: "< 2 MB" in section 7, the same bound as `wasm_gzip_bytes` in `budget.rs`.
pub const WASM_GZIP_BUDGET_BYTES: u64 = 2_000_000;
/// Directory of the UI build, relative to the workspace root.
pub const UI_DIST: &str = "crates/dirigent-ui/dist";
/// The PB14 canvas expectation: p95 of one pan step over 200 items, in milliseconds.
pub const CANVAS_CULL_P95_LIMIT_MS: f64 = 4.0;

/// Result of the bundle check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// No bundle was found; the reason names the directory.
    NotMeasured(String),
    /// The compressed bundle is within the budget.
    Pass(WasmSize),
    /// The compressed bundle is over the budget.
    Fail(WasmSize),
}

impl Verdict {
    /// Process exit code: 1 only for a measured failure.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Fail(_) => 1,
            Self::NotMeasured(_) | Self::Pass(_) => 0,
        }
    }
}

/// Decides the verdict for a measured size. Pure, so the budget rule is tested without a build.
#[must_use]
pub fn judge(size: WasmSize) -> Verdict {
    if size.gzip_bytes < WASM_GZIP_BUDGET_BYTES { Verdict::Pass(size) } else { Verdict::Fail(size) }
}

/// Reads the bundle in `dist` and judges it. Any missing or ambiguous bundle is `NotMeasured`.
#[must_use]
pub fn check(dist: &Path) -> Verdict {
    if !dist.is_dir() {
        return Verdict::NotMeasured(format!("{} does not exist; run `just ui-build` first", dist.display()));
    }
    match wasm::find_wasm(dist).and_then(|path| wasm::measure_file(&path)) {
        Ok(size) => judge(size),
        Err(err) => Verdict::NotMeasured(format!("{err:#}")),
    }
}

/// Renders the case report: the bundle line, then the canvas expectation.
#[must_use]
pub fn render(verdict: &Verdict) -> String {
    let mut out = String::from("browser_budget\n");
    match verdict {
        Verdict::NotMeasured(reason) => {
            let _ = writeln!(out, "  wasm gzip size: not measured ({reason})");
        }
        Verdict::Pass(size) | Verdict::Fail(size) => {
            let status = if matches!(verdict, Verdict::Pass(_)) { "pass" } else { "FAIL" };
            let _ = writeln!(
                out,
                "  wasm raw: {} bytes, gzip-9: {} bytes, budget {} bytes: {status}",
                size.raw_bytes, size.gzip_bytes, WASM_GZIP_BUDGET_BYTES
            );
        }
    }
    let _ = writeln!(
        out,
        "  canvas cull p95: not measured here; PB14 expectation < {CANVAS_CULL_P95_LIMIT_MS} ms (canvas_bench.rs)"
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(gzip: u64) -> WasmSize {
        WasmSize { raw_bytes: gzip * 3, gzip_bytes: gzip }
    }

    #[test]
    fn budget_is_a_strict_upper_bound() {
        assert!(matches!(judge(size(WASM_GZIP_BUDGET_BYTES - 1)), Verdict::Pass(_)));
        assert!(matches!(judge(size(WASM_GZIP_BUDGET_BYTES)), Verdict::Fail(_)));
        assert_eq!(judge(size(WASM_GZIP_BUDGET_BYTES + 1)).exit_code(), 1);
    }

    #[test]
    fn missing_dist_is_not_measured_and_exits_zero() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let verdict = check(&dir.path().join("absent"));
        assert!(matches!(verdict, Verdict::NotMeasured(_)));
        assert_eq!(verdict.exit_code(), 0);
        assert!(render(&verdict).contains("not measured"));
        Ok(())
    }

    #[test]
    fn dist_without_wasm_is_not_measured() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("index.html"), b"<html>")?;
        assert!(matches!(check(dir.path()), Verdict::NotMeasured(_)));
        Ok(())
    }

    #[test]
    fn measured_bundle_is_judged_from_its_file() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        // Repetitive bytes compress far below the budget, so the file must pass.
        std::fs::write(dir.path().join("app_bg.wasm"), vec![b'a'; 100_000])?;
        assert!(matches!(check(dir.path()), Verdict::Pass(_)));
        Ok(())
    }
}
