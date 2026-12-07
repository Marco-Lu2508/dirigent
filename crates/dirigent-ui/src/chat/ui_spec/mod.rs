//! Generative UI renderer (P4 PB21): one Leptos component per node kind of the typed tree that `UiSpec::parse`
//! returns. Text reaches the DOM only as text nodes and attribute values, never as HTML built from strings.

pub mod badge;
pub mod card;
pub mod chart;
pub mod code;
pub mod link;
pub mod list;
pub mod table;
pub mod text;

use dirigent_types::ui_spec::UiNode;
use leptos::prelude::*;

pub use badge::BadgeNode;
pub use card::CardNode;
pub use chart::ChartNode;
pub use code::CodeNode;
pub use link::LinkNode;
pub use list::ListNode;
pub use table::TableNode;
pub use text::TextNode;

/// Renders a whole parsed spec.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn UiSpecView(root: UiNode) -> impl IntoView {
    render_node(root)
}

/// The raw text of a block the parser refused, shown as one text node (CHAT-07).
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn RawBlock(raw: String) -> impl IntoView {
    view! { <pre class="ui-spec-raw">{raw}</pre> }
}

/// Renders one node of the tree, whatever its kind.
#[must_use]
pub fn render_node(node: UiNode) -> AnyView {
    match node {
        UiNode::Card { title, children } => view! { <CardNode title=title nodes=children /> }.into_any(),
        UiNode::Table { headers, rows } => view! { <TableNode headers=headers rows=rows /> }.into_any(),
        UiNode::Chart { chart, labels, values } => {
            view! { <ChartNode chart=chart labels=labels values=values /> }.into_any()
        }
        UiNode::List { items } => view! { <ListNode items=items /> }.into_any(),
        UiNode::Text { value } => view! { <TextNode value=value /> }.into_any(),
        UiNode::Code { language, value } => view! { <CodeNode language=language value=value /> }.into_any(),
        UiNode::Badge { label, tone } => view! { <BadgeNode label=label tone=tone /> }.into_any(),
        UiNode::Link { label, href } => view! { <LinkNode label=label href=href /> }.into_any(),
    }
}
