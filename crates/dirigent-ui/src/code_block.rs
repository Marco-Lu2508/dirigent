//! Transcript message bodies. Code blocks show as escaped text at once and are swapped for server-highlighted markup
//! once their message is complete.

use std::cell::RefCell;
use std::collections::HashMap;

use dirigent_protocol::api::{HighlightRequest, HighlightResponse};
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::{CommandError, post};
use crate::app::Ctx;
use crate::markdown::{self, Segment};

/// Entries kept in the browser's highlight cache before it is cleared.
const CACHE_LIMIT: usize = 500;

type HighlightKey = (String, String);

thread_local! {
    /// Highlighted markup of this browser session, keyed by `(language, code)`, so re-renders do not ask again.
    static HIGHLIGHTED: RefCell<HashMap<HighlightKey, String>> = RefCell::new(HashMap::new());
}

/// A Markdown message body: prose as HTML, code blocks as [`CodeBlock`]s.
// Leptos component props must be owned values, so the by-value `text` is intentional.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn MarkdownBody(ctx: Ctx, text: String, complete: bool) -> impl IntoView {
    markdown::segments(&text)
        .into_iter()
        .map(|segment| match segment {
            Segment::Prose(html) => view! { <div class="md" inner_html=html></div> }.into_any(),
            Segment::Code { language, code } => {
                view! { <CodeBlock ctx=ctx language=language code=code complete=complete /> }.into_any()
            }
        })
        .collect_view()
}

/// One code block: language label, copy button and the code. Escaped text until highlighted markup arrives.
// Leptos component props must be owned values, so the by-value `language` and `code` are intentional.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn CodeBlock(ctx: Ctx, language: String, code: String, complete: bool) -> impl IntoView {
    let markup = RwSignal::new(None::<String>);
    if complete {
        request_highlight(ctx, markup, &language, &code);
    }
    let label = if language.is_empty() { "text".to_owned() } else { language.clone() };
    let copy_text = code.clone();
    let on_copy = move |_| copy_to_clipboard(&copy_text);
    view! {
        <div class="code-block">
            <div class="code-head">
                <span class="code-lang">{label}</span>
                <button type="button" class="code-copy" aria-label="Copy code" on:click=on_copy>"Copy"</button>
            </div>
            {move || match markup.get() {
                Some(html) => view! { <pre class="code"><code class="hl" inner_html=html></code></pre> }.into_any(),
                None => view! { <pre class="code"><code>{code.clone()}</code></pre> }.into_any(),
            }}
        </div>
    }
}

/// Sets `markup` from the cache, or from the server when the block is not cached yet. Failures keep the escaped text.
fn request_highlight(ctx: Ctx, markup: RwSignal<Option<String>>, language: &str, code: &str) {
    let key: HighlightKey = (language.to_owned(), code.to_owned());
    let cached = HIGHLIGHTED.with(|cache| cache.borrow().get(&key).cloned());
    if let Some(html) = cached {
        markup.set(Some(html));
        return;
    }
    spawn_local(async move {
        if let Ok(html) = highlight(ctx, &key.1, &key.0).await {
            HIGHLIGHTED.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.len() >= CACHE_LIMIT {
                    cache.clear();
                }
                cache.insert(key, html.clone());
            });
            markup.set(Some(html));
        }
    });
}

/// Asks the server to highlight one block.
async fn highlight(ctx: Ctx, code: &str, language: &str) -> Result<String, CommandError> {
    let token = ctx.csrf.get_untracked();
    let body = HighlightRequest { code: code.to_owned(), language: language.to_owned() };
    let response: HighlightResponse = post(routes::HIGHLIGHT, Some(token.as_str()), &body).await?;
    Ok(response.html)
}

/// Puts `text` on the clipboard. A refused copy leaves the clipboard as it was, so the promise is not awaited.
fn copy_to_clipboard(text: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.navigator().clipboard().write_text(text);
    }
}
