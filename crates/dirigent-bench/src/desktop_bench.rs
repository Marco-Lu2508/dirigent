//! The `desktop_frame_encode` case (P5 PFM6): the JPEG encode of one 320x240 frame at the default quality.
//!
//! The budget (p95 under 16 ms) is new in P5, so the case records the numbers and exits 0. It is not gated in the first
//! release. Timings are only meaningful on an idle machine.

use std::time::Instant;

use anyhow::Context;
use dirigent_desktop::{RawFrame, jpeg};

use crate::stats;

/// Frame width in pixels.
pub const WIDTH: u32 = 320;
/// Frame height in pixels.
pub const HEIGHT: u32 = 240;
/// JPEG quality: the default of `desktop.quality` (`DesktopSettings::default()`).
pub const QUALITY: u8 = 60;
/// Encodes timed for the percentiles.
pub const SAMPLES: usize = 200;
/// Encodes run before timing, so the first sample does not pay for allocator warm-up.
pub const WARMUP: usize = 10;
/// Budget of the 95th percentile of one encode in milliseconds. Recorded, not gated, in the first release.
pub const BUDGET_P95_MS: f64 = 16.0;

/// The measured numbers of one run.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// Encodes timed.
    pub samples: usize,
    /// Median encode time in milliseconds.
    pub median_ms: f64,
    /// 95th percentile encode time in milliseconds.
    pub p95_ms: f64,
    /// Size of the JPEG of the last encode in bytes.
    pub jpeg_bytes: usize,
}

/// A deterministic synthetic 320x240 frame: a diagonal gradient with no random input, so every run encodes the same bytes.
#[must_use]
pub fn frame() -> RawFrame {
    let mut rgb = Vec::with_capacity((WIDTH * HEIGHT * 3) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            for c in 0..3u32 {
                let value = (x * 7 + y * 3 + c * 50) % 256;
                rgb.push(u8::try_from(value).unwrap_or(0));
            }
        }
    }
    RawFrame { width: WIDTH, height: HEIGHT, rgb }
}

/// Runs the case and returns the measured numbers.
///
/// # Errors
/// When the JPEG encoder refuses the synthetic frame.
pub fn run() -> anyhow::Result<Outcome> {
    let frame = frame();
    for _ in 0..WARMUP {
        jpeg::encode(&frame, QUALITY).context("warm-up encode")?;
    }
    let mut times = Vec::with_capacity(SAMPLES);
    let mut jpeg_bytes = 0;
    for _ in 0..SAMPLES {
        let start = Instant::now();
        let out = jpeg::encode(&frame, QUALITY).context("timed encode")?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        jpeg_bytes = out.len();
    }
    let p95_ms = stats::percentile(&mut times, 95.0).context("no samples")?;
    let median_ms = stats::median(&mut times).context("no samples")?;
    Ok(Outcome { samples: SAMPLES, median_ms, p95_ms, jpeg_bytes })
}

/// The human-readable report of the case, one line.
#[must_use]
pub fn render(outcome: &Outcome) -> String {
    format!(
        "desktop_frame_encode: {WIDTH}x{HEIGHT} frame at quality {QUALITY}, {} encodes, p95 {:.3} ms, median {:.3} ms, \
         {} bytes (budget p95 under {BUDGET_P95_MS} ms, recorded not gated)\n",
        outcome.samples, outcome.p95_ms, outcome.median_ms, outcome.jpeg_bytes,
    )
}
