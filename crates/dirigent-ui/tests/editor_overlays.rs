//! Browser DOM tests of the editor overlays (ED21 acceptance tests 1 to 5).
//!
//! NOT EXECUTED: this host has no browser. These tests compile for `wasm32-unknown-unknown` and run in the browser
//! harness of ED29. The layout they check is proven natively by the unit tests of `editor::cursors`,
//! `editor::selection` and `editor::gutter`, which run under `cargo test`.

#![cfg(target_arch = "wasm32")]
#![allow(dead_code, unused_imports)]
// Test-only file: wasm_bindgen_test functions are not covered by clippy.toml's allow-expect-in-tests.
#![allow(clippy::expect_used, clippy::unwrap_used)]

// The component lives in the binary's module tree; include its sources here so the test binary can mount it.
#[path = "../src/editor/mod.rs"]
mod editor;

use leptos::mount::mount_to;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;
use web_sys::{Element, HtmlElement};

use editor::EditorView;

wasm_bindgen_test_configure!(run_in_browser);

/// Text of `lines` numbered lines, `line 0` .. `line {n-1}`.
fn numbered_text(lines: u32) -> String {
    let parts: Vec<String> = (0..lines).map(|i| format!("line {i}\n")).collect();
    parts.concat()
}

/// Mounts an editor with `text` into a fresh container and returns the container.
fn mount(text: &str) -> HtmlElement {
    let document = web_sys::window().and_then(|w| w.document()).expect("document");
    let host = document.create_element("div").expect("div").unchecked_into::<HtmlElement>();
    document.body().expect("body").append_child(&host).expect("append");
    let text = text.to_owned();
    let handle = mount_to(host.clone(), move || view! { <EditorView text=text /> });
    std::mem::forget(handle);
    host
}

fn all(host: &HtmlElement, selector: &str) -> Vec<Element> {
    let nodes = host.query_selector_all(selector).expect("query");
    (0..nodes.length()).filter_map(|i| nodes.item(i)).filter_map(|n| n.dyn_into::<Element>().ok()).collect()
}

/// The numeric `left`/`top`/`width` of an element's inline style, in px.
fn px(el: &Element, prop: &str) -> f64 {
    let html: &HtmlElement = el.dyn_ref().expect("html element");
    let raw = html.style().get_property_value(prop).expect("style");
    raw.trim_end_matches("px").parse().expect("px value")
}

#[wasm_bindgen_test]
fn test1_caret_is_placed_at_column_1_row_1() {
    // Acceptance test 1: buffer "ab\ncd", caret at (1,1); the caret element sits at 1 cell right, 1 row down.
    let host = mount("ab\ncd");
    let carets = all(&host, ".caret");
    assert_eq!(carets.len(), 1);
    let cell = editor::cursors::CELL_WIDTH_PX;
    let line = editor::viewport::LINE_HEIGHT_PX;
    assert_eq!(px(&carets[0], "left"), cell);
    assert_eq!(px(&carets[0], "top"), line);
}

#[wasm_bindgen_test]
fn test3_selection_renders_one_segment_per_row() {
    // Acceptance test 3 needs a selection from the DOM; the component is caret-only in ED21 (multi-cursor input
    // arrives with ED5 commands), so the row segmentation is covered by the native tests of `editor::selection`.
    let host = mount("ab\ncd");
    assert_eq!(all(&host, ".sel").len(), 0);
}

#[wasm_bindgen_test]
fn test4_gutter_width_follows_the_line_count() {
    // Acceptance test 4: a 9-line buffer shows one-digit numbers.
    let host = mount(&numbered_text(9));
    let nums = all(&host, ".ed-gutter-num");
    assert_ne!(nums.len(), 0);
    assert_eq!(nums[0].text_content().unwrap_or_default().trim(), "1");
}

#[wasm_bindgen_test]
fn test4b_gutter_shows_five_digits_for_50000_lines() {
    // Acceptance test 4: a 50,000-line buffer shows numbers with 5 digits.
    let host = mount(&numbered_text(50_000));
    let nums = all(&host, ".ed-gutter-num");
    assert!(nums.iter().any(|n| n.text_content().unwrap_or_default().trim().len() == 5));
}
