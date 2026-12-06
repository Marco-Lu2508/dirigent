//! Browser DOM tests of `EditorView` (ED20 acceptance tests 1 to 5).
//!
//! NOT EXECUTED: this host has no browser. These tests compile for `wasm32-unknown-unknown` and run in the browser
//! harness of ED29. The logic they describe is proven natively by the unit tests of `editor::viewport` and
//! `editor::input`, which run under `cargo test`.

#![cfg(target_arch = "wasm32")]
#![allow(dead_code, unused_imports)]
// Test-only file: wasm_bindgen_test functions are not covered by clippy.toml's allow-expect-in-tests.
#![allow(clippy::expect_used, clippy::unwrap_used)]

// The component lives in the binary's module tree; include its sources here so the test binary can mount it.
#[path = "../src/editor/mod.rs"]
mod editor;

use editor::EditorView;
use leptos::mount::mount_to;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;
use web_sys::{Element, HtmlTextAreaElement};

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

/// Mounts an editor with the given text into a fresh container and returns the container.
fn mount(text: String, read_only: bool) -> web_sys::HtmlElement {
    let document = web_sys::window().and_then(|w| w.document()).expect("document");
    let host = document.create_element("div").expect("div").unchecked_into::<web_sys::HtmlElement>();
    document.body().expect("body").append_child(&host).expect("append");
    let handle = mount_to(host.clone(), move || view! { <EditorView text=text read_only=read_only /> });
    std::mem::forget(handle);
    host
}

/// All rendered rows of `host` as `(data-line, node)` pairs.
fn rows(host: &web_sys::HtmlElement) -> Vec<(String, Element)> {
    let nodes = host.query_selector_all(".ed-row").expect("query");
    (0..nodes.length())
        .filter_map(|i| nodes.item(i))
        .filter_map(|n| n.dyn_into::<Element>().ok())
        .map(|el| (el.get_attribute("data-line").unwrap_or_default(), el))
        .collect()
}

fn textarea(host: &web_sys::HtmlElement) -> HtmlTextAreaElement {
    host.query_selector(".ed-input").expect("query").expect("textarea").unchecked_into()
}

/// Dispatches an `input` event after the textarea value was set to `value`.
fn type_text(host: &web_sys::HtmlElement, value: &str) {
    let ta = textarea(host);
    ta.set_value(value);
    let ev = web_sys::Event::new("input").expect("event");
    ta.dispatch_event(&ev).expect("dispatch");
}

#[wasm_bindgen_test]
fn test1_at_most_80_rows_for_a_50000_line_buffer() {
    // Acceptance test 1.
    let host = mount(numbered_text(50_000), false);
    assert!(rows(&host).len() <= 80);
}

#[wasm_bindgen_test]
fn test2_typing_at_line_0_keeps_other_row_nodes() {
    // Acceptance test 2: the first row contains `x`, the other rendered rows keep their DOM node.
    let host = mount(numbered_text(50), false);
    let before = rows(&host);
    type_text(&host, "x");
    let after = rows(&host);
    let first = after.iter().find(|(l, _)| l == "0").expect("row 0");
    assert!(first.1.text_content().unwrap_or_default().contains('x'));
    for (line, node) in before.iter().filter(|(l, _)| l != "0") {
        let same = after.iter().find(|(l, _)| l == line).expect("row kept");
        assert!(same.1.is_same_node(Some(node)), "row {line} was re-created");
    }
}

#[wasm_bindgen_test]
fn test3_ime_composition_commits_once() {
    // Acceptance test 3: compositionstart .. compositionend with `ü` commits one Insert.
    let host = mount(numbered_text(3), false);
    let ta = textarea(&host);
    let start = web_sys::Event::new("compositionstart").expect("event");
    ta.dispatch_event(&start).expect("dispatch");
    ta.set_value("ü");
    let end = web_sys::Event::new("compositionend").expect("event");
    ta.dispatch_event(&end).expect("dispatch");
    let row0 = rows(&host).into_iter().find(|(l, _)| l == "0").expect("row 0");
    assert!(row0.1.text_content().unwrap_or_default().contains('ü'));
}

#[wasm_bindgen_test]
fn test4_read_only_ignores_input() {
    // Acceptance test 4: the first row text does not change.
    let host = mount(numbered_text(3), true);
    type_text(&host, "x");
    let row0 = rows(&host).into_iter().find(|(l, _)| l == "0").expect("row 0");
    assert_eq!(row0.1.text_content().unwrap_or_default(), "line 0");
}

#[wasm_bindgen_test]
fn test5_scroll_to_25000_starts_at_24990() {
    // Acceptance test 5: scrolling to line 25,000 renders rows from 24,990.
    let host = mount(numbered_text(50_000), false);
    let viewport: web_sys::HtmlElement =
        host.query_selector(".ed-viewport").expect("q").expect("v").unchecked_into();
    viewport.set_scroll_top(25_000 * 20);
    let ev = web_sys::Event::new("scroll").expect("event");
    viewport.dispatch_event(&ev).expect("dispatch");
    let lines: Vec<String> = rows(&host).into_iter().map(|(l, _)| l).collect();
    assert_eq!(lines.first().map(String::as_str), Some("24990"));
}
