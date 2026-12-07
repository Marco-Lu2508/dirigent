//! `text` node: plain text, always a text node.

use leptos::prelude::*;

/// A paragraph of plain text. The value is inserted as a text node; markup in it stays literal.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn TextNode(value: String) -> impl IntoView {
    view! { <p class="ui-text">{value}</p> }
}
