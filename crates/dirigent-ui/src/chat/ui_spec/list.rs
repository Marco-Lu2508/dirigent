//! `list` node: an unordered list of child nodes.

use dirigent_types::ui_spec::UiNode;
use leptos::prelude::*;

use super::render_node;

/// A list whose items are rendered nodes.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn ListNode(items: Vec<UiNode>) -> impl IntoView {
    let rows = items.into_iter().map(|item| view! { <li>{render_node(item)}</li> }).collect_view();
    view! { <ul class="ui-list">{rows}</ul> }
}
