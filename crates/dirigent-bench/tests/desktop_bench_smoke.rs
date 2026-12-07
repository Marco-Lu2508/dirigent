//! Shape test of the `desktop_frame_encode` report (P5 PFM6 acceptance test 1). It asserts the report's shape, never its
//! timing: the numbers depend on the machine, so the test only checks that they exist and are ordered.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, clippy::print_stdout)]

use dirigent_bench::desktop_bench::{self, SAMPLES};

#[test]
fn report_has_the_documented_shape() {
    let outcome = desktop_bench::run().expect("the synthetic frame must encode");
    print!("{}", desktop_bench::render(&outcome));
    assert_eq!(outcome.samples, SAMPLES);
    assert!(outcome.jpeg_bytes > 0, "the encode must produce bytes");
    assert!(outcome.median_ms.is_finite() && outcome.p95_ms.is_finite(), "timings must be finite");
    assert!(outcome.p95_ms >= outcome.median_ms, "the 95th percentile cannot be below the median");
    let line = desktop_bench::render(&outcome);
    assert!(line.starts_with("desktop_frame_encode: 320x240 frame"), "unexpected report: {line}");
    assert!(line.contains("p95 ") && line.contains("median ") && line.ends_with('\n'));
}
