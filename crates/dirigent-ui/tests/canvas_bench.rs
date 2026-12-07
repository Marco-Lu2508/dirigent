//! PB14 bench (native): 200 items, 1,000 pan steps; each step culls and computes the transform. Expectation: p95 step time
//! under 4 ms on the CI runner, recorded in the PR. The browser fps check is the PB22 manual gate.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/canvas/camera.rs"]
mod camera;
#[path = "../src/canvas/cull.rs"]
mod cull;

use std::time::Instant;

use camera::Camera;
use cull::{CULL_MARGIN, cull, viewport_world};
use dirigent_types::Rect;

#[test]
fn pan_step_p95_under_four_ms() {
    let rects: Vec<Rect> = (0..200)
        .map(|i| {
            let f = f64::from(i);
            Rect {
                x: (f * 137.0) % 10_000.0 - 5_000.0,
                y: (f * 271.0) % 10_000.0 - 5_000.0,
                w: 120.0,
                h: 80.0,
            }
        })
        .collect();
    let mut cam = Camera::default();
    let mut times = Vec::with_capacity(1_000);
    for step in 0..1_000 {
        let start = Instant::now();
        cam = cam.pan(3.0, if step % 2 == 0 { 1.5 } else { -1.5 });
        if let Some(view) = viewport_world(cam.tx, cam.ty, cam.scale, 800.0, 600.0) {
            let visible = cull(&rects, &view, CULL_MARGIN);
            std::hint::black_box(visible.len());
        }
        std::hint::black_box(cam.transform_css());
        times.push(start.elapsed());
    }
    times.sort();
    let p95 = times[(times.len() * 95) / 100];
    println!("pan step p95: {p95:?} (200 items, 1000 steps, expectation < 4 ms)");
    assert!(p95.as_micros() < 4_000, "p95 {p95:?} over the 4 ms expectation");
}
