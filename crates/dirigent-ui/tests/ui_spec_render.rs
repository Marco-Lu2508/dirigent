//! Browser DOM tests of the generative UI renderer (P4 PB21 acceptance tests 1, 3, 4 and 5).
//!
//! NOT EXECUTED: this host has no browser. These tests compile for `wasm32-unknown-unknown` and run in the browser
//! harness. Test 2 (the chart with a NaN value) is a pure function test and runs natively in `chat::ui_spec::chart`.

#![cfg(target_arch = "wasm32")]
#![allow(dead_code, unused_imports)]
// Test-only file: wasm_bindgen_test functions are not covered by clippy.toml's allow-expect-in-tests.
#![allow(clippy::expect_used, clippy::unwrap_used)]

// The renderer lives in the binary's module tree; include its sources so the test binary can mount it.
#[path = "../src/chat/ui_spec/mod.rs"]
mod ui_spec;

use dirigent_types::ui_spec::UiSpec;
use leptos::mount::mount_to;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;
use web_sys::{Element, HtmlElement};

use ui_spec::{RawBlock, UiSpecView};

wasm_bindgen_test_configure!(run_in_browser);

const GOLDEN_UNKNOWN_TAG: &str =
    include_str!("../../dirigent-types/tests/golden_ui_spec/invalid_unknown_tag.json");

/// Mounts a parsed spec in a fresh div appended to the body and returns the div.
fn mount_spec(json: &str) -> Element {
    let spec = UiSpec::parse(json).expect("spec parses");
    let root = spec.root;
    let host = attach_host();
    mount_to(
        host.clone().unchecked_into::<HtmlElement>(),
        move || view! { <UiSpecView root=root.clone() /> },
    )
    .forget();
    host
}

/// A new empty div at the end of the body.
fn attach_host() -> Element {
    let document = web_sys::window().expect("window").document().expect("document");
    let host = document.create_element("div").expect("div");
    document.body().expect("body").append_child(&host).expect("append");
    host
}

/// Acceptance 1: a spec with one of each kind renders the expected elements; a table with 3 rows gives 3 body rows.
#[wasm_bindgen_test]
fn one_of_each_kind_renders_expected_elements() {
    let json = r#"{"version":1,"root":{"kind":"card","title":"All kinds","children":[
        {"kind":"text","value":"hello"},
        {"kind":"code","language":"rust","value":"let x = 1;"},
        {"kind":"badge","label":"ok","tone":"ok"},
        {"kind":"link","label":"docs","href":"https://example.com/"},
        {"kind":"list","items":[{"kind":"text","value":"item"}]},
        {"kind":"table","headers":["A","B"],"rows":[["1","2"],["3","4"],["5","6"]]},
        {"kind":"chart","chart":"bar","labels":["Mon","Tue"],"values":[3.0,5.5]}
    ]}}"#;
    let host = mount_spec(json);
    assert_eq!(host.query_selector_all("tbody tr").expect("query").length(), 3);
    assert_eq!(host.query_selector_all(".ui-card").expect("query").length(), 1);
    assert_eq!(host.query_selector_all(".ui-code").expect("query").length(), 1);
    assert_eq!(host.query_selector_all(".ui-badge").expect("query").length(), 1);
    assert_eq!(host.query_selector_all(".ui-list li").expect("query").length(), 1);
    assert_eq!(host.query_selector_all(".ui-chart-bar").expect("query").length(), 2);
}

/// Acceptance 3: markup in a card title is literal text; no `img` element is created.
#[wasm_bindgen_test]
fn markup_in_a_title_is_text() {
    let json = r#"{"version":1,"root":{"kind":"card","title":"<img src=x onerror=alert(1)>","children":[]}}"#;
    let host = mount_spec(json);
    assert_eq!(host.query_selector_all("img").expect("query").length(), 0);
    let title = host.query_selector(".ui-card-title").expect("query").expect("title");
    assert_eq!(title.text_content().unwrap_or_default(), "<img src=x onerror=alert(1)>");
}

/// Acceptance 4: a hostile but allowed link target is an attribute value; no `script` element is created.
#[wasm_bindgen_test]
fn hostile_link_target_is_an_attribute_value() {
    let href = "https://example.com/?q=\"><script>";
    let json = format!(r#"{{"version":1,"root":{{"kind":"link","label":"go","href":"{href}"}}}}"#);
    let host = mount_spec(&json);
    assert_eq!(host.query_selector_all("script").expect("query").length(), 0);
    let link = host.query_selector("a.ui-link").expect("query").expect("link");
    assert_eq!(link.get_attribute("href").as_deref(), Some(href));
    assert_eq!(link.get_attribute("rel").as_deref(), Some("noopener noreferrer"));
    assert_eq!(link.get_attribute("target").as_deref(), Some("_blank"));
}

/// Acceptance 5: a refused block shows its raw text and no rendered card.
#[wasm_bindgen_test]
fn refused_block_shows_only_its_raw_text() {
    assert!(UiSpec::parse(GOLDEN_UNKNOWN_TAG).is_err());
    let host = attach_host();
    let raw = format!("```dirigent-ui\n{GOLDEN_UNKNOWN_TAG}\n```");
    let raw_for_view = raw.clone();
    mount_to(host.clone().unchecked_into::<HtmlElement>(), move || {
        view! { <RawBlock raw=raw_for_view.clone() /> }
    })
    .forget();
    assert_eq!(host.text_content().unwrap_or_default(), raw);
    assert_eq!(host.query_selector_all(".ui-card").expect("query").length(), 0);
}
