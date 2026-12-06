//! Browser DOM test of the keystroke path (ED22 acceptance tests 1 to 3 in the DOM form).
//!
//! NOT EXECUTED: this host has no browser. The file compiles for `wasm32-unknown-unknown` and runs in the ED29 browser
//! harness. The timing it describes is NOT verified until ED29 runs it. The native equivalents (pure row computation
//! and the p95 of the pure part) are in `editor::perf` and run under `cargo test`.

#![cfg(target_arch = "wasm32")]
#![allow(dead_code, unused_imports)]
// Test-only file: wasm_bindgen_test functions are not covered by clippy.toml's allow-expect-in-tests.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/editor/mod.rs"]
mod editor;

use editor::EditorView;
use leptos::mount::mount_to;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;
use web_sys::{Element, HtmlElement, HtmlTextAreaElement};

wasm_bindgen_test_configure!(run_in_browser);

/// Text of `lines` numbered lines, `line 0` .. `line {n-1}`.
fn numbered_text(lines: u32) -> String {
    let mut text = String::new();
    for i in 0..lines {
        // Writing into a String cannot fail.
        let _ = std::fmt::Write::write_fmt(&mut text, format_args!("line {i}\n"));
    }
    text
}

fn mount(text: String) -> HtmlElement {
    let document = web_sys::window().and_then(|w| w.document()).expect("document");
    let host = document.create_element("div").expect("div").unchecked_into::<HtmlElement>();
    document.body().expect("body").append_child(&host).expect("append");
    let handle = mount_to(host.clone(), move || view! { <EditorView text=text /> });
    std::mem::forget(handle);
    host
}

fn rows(host: &HtmlElement) -> Vec<(String, Element)> {
    let nodes = host.query_selector_all(".ed-row").expect("query");
    (0..nodes.length())
        .filter_map(|i| nodes.item(i))
        .filter_map(|n| n.dyn_into::<Element>().ok())
        .map(|el| (el.get_attribute("data-line").unwrap_or_default(), el))
        .collect()
}

/// Dispatches an `input` event with the textarea value `value` (typing one character).
fn type_text(host: &HtmlElement, value: &str) {
    let ta: HtmlTextAreaElement =
        host.query_selector(".ed-input").expect("q").expect("textarea").unchecked_into();
    ta.set_value(value);
    let ev = web_sys::Event::new("input").expect("event");
    ta.dispatch_event(&ev).expect("dispatch");
}

#[wasm_bindgen_test]
fn test1_keystroke_timing_is_recorded_for_50000_lines() {
    // Acceptance test 1 (browser part): the p95 is printed by the ED29 harness; no value is asserted here.
    let host = mount(numbered_text(50_000));
    let samples = editor::perf::measure_keystroke(&host, 200);
    assert_eq!(samples.len(), 200);
}

#[wasm_bindgen_test]
fn test2_typing_keeps_the_other_row_nodes() {
    // Acceptance test 2, adapted: the editor has no caret-movement key, so the caret stays at line 0. A keystroke
    // there must keep the DOM node of every other mounted row (lines 1 and 2 are checked here).
    let host = mount(numbered_text(50_000));
    let before = rows(&host);
    let find = |rows: &[(String, Element)], line: &str| {
        rows.iter().find(|(l, _)| l == line).map(|(_, n)| n.clone()).expect("row present")
    };
    let row1 = find(&before, "1");
    let row2 = find(&before, "2");
    type_text(&host, "x");
    let after = rows(&host);
    assert!(find(&after, "0").text_content().unwrap_or_default().contains('x'));
    assert!(find(&after, "1").is_same_node(Some(&row1)), "row 1 was re-created");
    assert!(find(&after, "2").is_same_node(Some(&row2)), "row 2 was re-created");
}

#[wasm_bindgen_test]
fn test3_row_count_stays_at_most_80_after_scroll_away_and_back() {
    // Acceptance test 4 (DOM form).
    let host = mount(numbered_text(50_000));
    let viewport: HtmlElement = host.query_selector(".ed-viewport").expect("q").expect("v").unchecked_into();
    for top in [25_000 * 20, 0] {
        viewport.set_scroll_top(top);
        let ev = web_sys::Event::new("scroll").expect("event");
        viewport.dispatch_event(&ev).expect("dispatch");
    }
    assert!(rows(&host).len() <= 80);
}
