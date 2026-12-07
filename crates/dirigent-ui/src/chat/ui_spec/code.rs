//! `code` node: a code block as a text node, with a language class when the spec names one.

use leptos::prelude::*;

/// A code block. The language becomes a class name (the parser bounds it to 32 characters); the code is a text node.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn CodeNode(language: String, value: String) -> impl IntoView {
    let class = if language.is_empty() { String::new() } else { format!("language-{language}") };
    view! { <pre class="ui-code"><code class=class>{value}</code></pre> }
}
