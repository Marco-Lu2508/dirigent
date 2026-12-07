//! PB14 test 5 (wasm32): an item whose reference text is markup is shown as literal text and creates no `img` element.
//! Not run on this host (no browser); it compiles under the wasm32 clippy pass.

#![cfg(target_arch = "wasm32")]
#![allow(dead_code)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/canvas/item.rs"]
mod item;
#[path = "../src/canvas/layer.rs"]
mod layer;

use dirigent_types::{CanvasItem, CanvasKind};
use leptos::mount::mount_to;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn injected_title_is_text_only() {
    let document = web_sys::window().expect("window").document().expect("document");
    let host: web_sys::HtmlElement = document.create_element("div").expect("div").unchecked_into();
    document.body().expect("body").append_child(&host).expect("append");

    let hostile = CanvasItem {
        id: 1,
        kind: CanvasKind::Chat,
        x: 0.0,
        y: 0.0,
        w: 200.0,
        h: 80.0,
        z: 0,
        ref_id: "<img src=x onerror=alert(1)>".to_string(),
    };
    let handle = mount_to(host.clone(), move || {
        let items = vec![hostile.clone()];
        view! { <layer::CanvasLayer transform=|| "none".to_string() items=move || items.clone() select=Callback::new(|_: u64| {}) /> }
    });

    let text = host.text_content().unwrap_or_default();
    assert!(text.contains("<img src=x onerror=alert(1)>"), "literal title missing: {text}");
    assert!(host.query_selector("img").expect("query").is_none(), "an img element was created");
    drop(handle);
    host.remove();
}
