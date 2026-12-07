//! `card` node: a titled section around child nodes.

use dirigent_types::ui_spec::UiNode;
use leptos::prelude::*;

use super::render_node;

/// A titled box. The title is a text node.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn CardNode(title: String, nodes: Vec<UiNode>) -> impl IntoView {
    let children = nodes.into_iter().map(render_node).collect_view();
    view! {
        <section class="ui-card">
            <h4 class="ui-card-title">{title}</h4>
            {children}
        </section>
    }
}
