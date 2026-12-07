//! PB16 tests of the capabilities page: the pure view model run natively (grouping, sorting, error rows, empty state, a
//! deterministic sort check over generated inputs), and the table component rendered in a browser for wasm32 (text
//! nodes only). The modules are included by path, as the other UI tests include theirs.
#![allow(dead_code)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/capabilities/model.rs"]
mod model;

use dirigent_types::{Capability, CapabilityInventory, CapabilityKind};
use model::{ErrorBody, View, error_view, group, sort_items, view_of};

/// A synthetic capability.
fn cap(kind: CapabilityKind, name: &str, version: &str) -> Capability {
    Capability {
        kind,
        name: name.to_owned(),
        version: Some(version.to_owned()),
        source: "fixture".to_owned(),
        enabled: true,
    }
}

/// An inventory of the given items for agent `hermes`.
fn inventory(items: Vec<Capability>) -> CapabilityInventory {
    CapabilityInventory { agent: "hermes".to_owned(), captured_at: "2026-12-07T00:00:00Z".to_owned(), items }
}

#[test]
fn rows_are_grouped_by_kind_in_kind_order() {
    let items = vec![
        cap(CapabilityKind::McpServer, "files", "1"),
        cap(CapabilityKind::Skill, "beta", "1"),
        cap(CapabilityKind::Skill, "alpha", "1"),
    ];
    let groups = group(&items);
    let kinds: Vec<CapabilityKind> = groups.iter().map(|g| g.kind).collect();
    assert_eq!(kinds, vec![CapabilityKind::Skill, CapabilityKind::McpServer]);
    let names: Vec<&str> = groups[0].rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["alpha", "beta"], "rows sorted by name inside a kind");
}

#[test]
fn an_empty_inventory_is_the_empty_state() {
    assert_eq!(view_of(&inventory(Vec::new())), View::Empty);
}

#[test]
fn an_error_becomes_one_row_with_the_kind_and_cut_stderr() {
    let body = ErrorBody {
        code: "failed".to_owned(),
        message: "the listing command failed".to_owned(),
        stderr: Some("e".repeat(700)),
    };
    let View::Error(row) = error_view(&body) else { panic!("an error view") };
    assert_eq!(row.code, "failed");
    assert_eq!(row.stderr.as_deref().map(|s| s.chars().count()), Some(500));
}

#[test]
fn sort_is_by_kind_then_name_and_stable_over_fifty_generated_inventories() {
    // A fixed linear congruential generator: the same 50 inventories on every run. Equal (kind, name) keys keep their
    // input order, which the version field records.
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let kinds = [
        CapabilityKind::Package,
        CapabilityKind::Plugin,
        CapabilityKind::Extension,
        CapabilityKind::Skill,
        CapabilityKind::Prompt,
        CapabilityKind::McpServer,
    ];
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        seed >> 33
    };
    for _ in 0..50 {
        let count = (next() % 24) as usize + 1;
        let mut items: Vec<Capability> = (0..count)
            .map(|i| {
                let kind = kinds[(next() % 6) as usize];
                let name = format!("n{}", next() % 5);
                cap(kind, &name, &i.to_string())
            })
            .collect();
        sort_items(&mut items);
        for pair in items.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let rank = |k: CapabilityKind| kinds.iter().position(|x| *x == k).expect("known kind");
            assert!(
                (rank(a.kind), a.name.as_str()) <= (rank(b.kind), b.name.as_str()),
                "sorted: {a:?} before {b:?}"
            );
            if a.kind == b.kind && a.name == b.name {
                let va: usize = a.version.as_deref().expect("version").parse().expect("number");
                let vb: usize = b.version.as_deref().expect("version").parse().expect("number");
                assert!(va < vb, "equal keys keep input order");
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[path = "../src/capabilities/table.rs"]
mod table;

#[cfg(target_arch = "wasm32")]
mod browser {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::model::{ErrorRow, View};
    use super::table::CapabilityTable;
    use leptos::mount::mount_to;
    use leptos::prelude::*;

    /// Test 4: a `<script>` in the stderr is a text node; no `script` element is created.
    #[wasm_bindgen_test]
    fn stderr_markup_is_text_not_an_element() {
        let document = web_sys::window().expect("window").document().expect("document");
        let host = document.create_element("div").expect("div");
        document.body().expect("body").append_child(&host).expect("append");
        let row = ErrorRow {
            code: "failed".to_owned(),
            message: "the listing command failed".to_owned(),
            stderr: Some("<script>alert(1)</script>".to_owned()),
        };
        let handle = mount_to(
            host.clone().unchecked_into(),
            move || view! { <CapabilityTable view=View::Error(row) /> },
        );
        let scripts = host.query_selector_all("script").expect("query");
        assert_eq!(scripts.length(), 0, "no script element");
        assert!(host.text_content().unwrap_or_default().contains("<script>alert(1)</script>"));
        drop(handle);
    }
}
