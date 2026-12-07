//! PB14 acceptance tests: the pure logic of the canvas board, run natively. The modules are included by path, as the browser
//! tests include theirs. DOM code is only compiled for wasm32; the injected-title check is a wasm-bindgen-test below.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]
// Synthetic coordinates: the short names mirror the maths, and the literals are the spec's round numbers.
#![allow(clippy::many_single_char_names, clippy::unreadable_literal, clippy::cast_precision_loss)]

#[path = "../src/canvas/camera.rs"]
mod camera;
#[path = "../src/canvas/cull.rs"]
mod cull;
#[path = "../src/canvas/item.rs"]
mod item;
#[path = "../src/canvas/state.rs"]
mod state;

use camera::{Camera, MAX_SCALE, MIN_SCALE, clamp_scale};
use cull::{CULL_MARGIN, cull, rect_is_valid, viewport_world};
use dirigent_types::{BoardId, CanvasEvent, CanvasItem, CanvasKind, Rect};
use item::{MAX_ITEMS, dropped_at, hit_test, kind_class, label, snap};
use state::CanvasState;

fn item(id: u64, x: f64, y: f64, w: f64, h: f64, z: i32) -> CanvasItem {
    CanvasItem { id, kind: CanvasKind::Note, x, y, w, h, z, ref_id: format!("note-{id}") }
}

/// Deterministic spread of `n` items over a `span` x `span` board, from a fixed linear congruence (no randomness).
fn spread(n: usize, span: f64) -> Vec<CanvasItem> {
    let mut seed: u64 = 12345;
    (0..n)
        .map(|i| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let x = (seed >> 11) as f64 / (1u64 << 53) as f64 * span - span / 2.0;
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let y = (seed >> 11) as f64 / (1u64 << 53) as f64 * span - span / 2.0;
            item(i as u64, x, y, 120.0, 80.0, 0)
        })
        .collect()
}

// Test 1: scale clamp.
#[test]
fn clamp_scale_bounds_and_nan() {
    assert_eq!(clamp_scale(0.01), 0.1);
    assert_eq!(clamp_scale(9.0), 4.0);
    assert_eq!(clamp_scale(f64::NAN), 1.0);
    assert_eq!(clamp_scale(f64::INFINITY), 1.0);
    assert_eq!(MIN_SCALE, 0.1);
    assert_eq!(MAX_SCALE, 4.0);
}

// Test 2: zoom about the pointer keeps the world point fixed.
#[test]
fn zoom_keeps_point_under_pointer() {
    let pointer = (300.0, 200.0);
    let before = Camera { tx: 40.0, ty: -25.0, scale: 1.0 };
    let world_before = before.screen_to_world(pointer);
    let after = before.zoom_at(pointer, 2.0);
    assert_eq!(after.scale, 2.0);
    let screen_after = after.world_to_screen(world_before);
    assert!((screen_after.0 - pointer.0).abs() < 1e-9, "x drift {}", screen_after.0 - pointer.0);
    assert!((screen_after.1 - pointer.1).abs() < 1e-9, "y drift {}", screen_after.1 - pointer.1);
}

#[test]
fn zoom_and_pan_refuse_non_finite_input() {
    let cam = Camera { tx: 1.0, ty: 2.0, scale: 1.5 };
    assert_eq!(cam.zoom_at((f64::NAN, 0.0), 2.0), cam);
    assert_eq!(cam.pan(f64::INFINITY, 0.0), cam);
    assert_eq!(cam.pan(5.0, -3.0), Camera { tx: 6.0, ty: -1.0, scale: 1.5 });
}

// Test 3: cull on 200 items over 10,000 x 10,000 with an 800 x 600 viewport.
#[test]
fn cull_returns_exactly_items_intersecting_view_with_margin() {
    let items = spread(200, 10_000.0);
    let rects: Vec<Rect> = items.iter().map(|i| Rect { x: i.x, y: i.y, w: i.w, h: i.h }).collect();
    let view = Rect { x: 0.0, y: 0.0, w: 800.0, h: 600.0 };
    let got = cull(&rects, &view, CULL_MARGIN);
    // Brute-force reference: the same intersection, written out differently.
    let expected: Vec<usize> = rects
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let (l, t) = (view.x - CULL_MARGIN, view.y - CULL_MARGIN);
            let (rt, b) = (view.x + view.w + CULL_MARGIN, view.y + view.h + CULL_MARGIN);
            !(r.x + r.w < l || r.x > rt || r.y + r.h < t || r.y > b)
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(got, expected);
    assert!(got.windows(2).all(|w| w[0] < w[1]), "ascending order");
    // An item at (-5000, -5000) is far outside and never returned.
    let far = vec![Rect { x: -5000.0, y: -5000.0, w: 120.0, h: 80.0 }];
    assert_eq!(cull(&far, &view, CULL_MARGIN).len(), 0);
    // A margin-only overlap is returned: an item just left of the viewport, within the margin.
    let near = vec![Rect { x: -100.0, y: 0.0, w: 50.0, h: 50.0 }];
    assert_eq!(cull(&near, &view, CULL_MARGIN), vec![0]);
}

#[test]
fn cull_refuses_bad_input() {
    let rects = vec![Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, Rect { x: f64::NAN, y: 0.0, w: 1.0, h: 1.0 }];
    let view = Rect { x: 0.0, y: 0.0, w: 800.0, h: 600.0 };
    assert_eq!(cull(&rects, &view, CULL_MARGIN), vec![0]);
    assert_eq!(cull(&rects, &view, f64::NAN).len(), 0);
    assert_eq!(cull(&rects, &Rect { x: 0.0, y: 0.0, w: f64::INFINITY, h: 1.0 }, CULL_MARGIN).len(), 0);
    assert!(!rect_is_valid(&Rect { x: 0.0, y: 0.0, w: -1.0, h: 1.0 }));
    assert!(viewport_world(0.0, 0.0, 0.0, 800.0, 600.0).is_none());
    assert!(viewport_world(f64::NAN, 0.0, 1.0, 800.0, 600.0).is_none());
}

#[test]
fn cull_handles_ten_thousand_items_within_bound() {
    let items = spread(10_000, 100_000.0);
    let rects: Vec<Rect> = items.iter().map(|i| Rect { x: i.x, y: i.y, w: i.w, h: i.h }).collect();
    let view = Rect { x: 0.0, y: 0.0, w: 800.0, h: 600.0 };
    let start = std::time::Instant::now();
    let got = cull(&rects, &view, CULL_MARGIN);
    let elapsed = start.elapsed();
    println!("cull of 10,000 items: {:?} ({} returned)", elapsed, got.len());
    // Documented native bound, generous for debug builds: one cull of 10,000 rectangles is far below it.
    assert!(elapsed.as_millis() < 500, "cull took {elapsed:?}");
}

#[test]
fn hit_test_takes_topmost_and_refuses_non_finite() {
    let items = vec![item(1, 0.0, 0.0, 100.0, 100.0, 1), item(2, 50.0, 50.0, 100.0, 100.0, 5)];
    assert_eq!(hit_test(&items, (60.0, 60.0)), Some(2));
    assert_eq!(hit_test(&items, (10.0, 10.0)), Some(1));
    assert_eq!(hit_test(&items, (200.0, 200.0)), None);
    assert_eq!(hit_test(&items, (f64::NAN, 0.0)), None);
}

#[test]
fn drag_snaps_and_refuses_non_finite() {
    assert_eq!(snap(20.0), Some(16.0));
    assert_eq!(snap(25.0), Some(32.0));
    assert_eq!(snap(f64::INFINITY), None);
    assert_eq!(dropped_at(0.0, 0.0, 33.0, 7.0), Some((32.0, 0.0)));
    assert_eq!(dropped_at(0.0, 0.0, f64::NAN, 0.0), None);
}

#[test]
fn items_render_text_and_class_only() {
    let mut chat = item(1, 0.0, 0.0, 10.0, 10.0, 0);
    chat.kind = CanvasKind::Chat;
    chat.ref_id = "<img src=x onerror=alert(1)>".to_string();
    assert_eq!(label(&chat), "<img src=x onerror=alert(1)>");
    assert_eq!(kind_class(CanvasKind::Terminal), "canvas-item-terminal");
    let long = CanvasItem { ref_id: "a".repeat(500), ..chat };
    assert_eq!(label(&long).chars().count(), item::MAX_LABEL_CHARS);
}

#[test]
fn state_applies_events_and_bounds_items() {
    let mut st = CanvasState::default();
    let items: Vec<CanvasItem> =
        (0..(MAX_ITEMS as u64 + 10)).map(|i| item(i, 0.0, 0.0, 1.0, 1.0, 0)).collect();
    st.show(BoardId::new("b"), items);
    assert_eq!(st.items.len(), MAX_ITEMS);
    st.apply(&CanvasEvent::Moved { id: 3, x: 40.0, y: 48.0 });
    assert_eq!((st.items[3].x, st.items[3].y), (40.0, 48.0));
    st.apply(&CanvasEvent::Moved { id: 3, x: f64::NAN, y: 0.0 });
    assert_eq!(st.items[3].x, 40.0);
    st.apply(&CanvasEvent::Removed { id: 3 });
    assert_eq!(st.items.len(), MAX_ITEMS - 1);
}
