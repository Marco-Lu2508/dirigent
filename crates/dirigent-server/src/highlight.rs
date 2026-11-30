//! Server-side syntax highlighting of code blocks: class-based HTML from `syntect`, with an LRU cache of results.
//!
//! Every output is HTML-escaped. Token colours are CSS classes, so themes style the markup from stylesheet tokens.

use std::num::NonZeroUsize;
use std::sync::{Mutex, MutexGuard, OnceLock};

use axum::Json;
use dirigent_protocol::api::{HighlightRequest, HighlightResponse};
use lru::LruCache;
use sha2::{Digest, Sha256};
use syntect::html::{ClassStyle, ClassedHTMLGenerator};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

/// Inputs above this size are returned escaped and unhighlighted.
pub const MAX_CODE_BYTES: usize = 256 * 1024;
/// Number of highlighted blocks kept in the cache.
pub const CACHE_ENTRIES: usize = 1_000;
/// Longest language token that is looked up; longer values are treated as unknown.
const MAX_LANGUAGE_BYTES: usize = 64;

type CacheKey = [u8; 32];

static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
static CACHE: OnceLock<Mutex<LruCache<CacheKey, String>>> = OnceLock::new();

/// The bundled syntax definitions, loaded once on first use.
fn syntaxes() -> &'static SyntaxSet {
    // INVARIANT: no panic path; the set is built from the bundled definitions and loading them does not fail.
    SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn cache() -> MutexGuard<'static, LruCache<CacheKey, String>> {
    let capacity = NonZeroUsize::new(CACHE_ENTRIES).unwrap_or(NonZeroUsize::MIN);
    let lock = CACHE.get_or_init(|| Mutex::new(LruCache::new(capacity)));
    // A poisoned lock only means another request panicked mid-update; the cache is still a valid map.
    lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Escapes text for HTML element content and double- or single-quoted attributes.
#[must_use]
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Highlights `code` as `language` and returns HTML that is safe to insert into the page.
///
/// Unknown languages and inputs above [`MAX_CODE_BYTES`] come back escaped and unhighlighted. This function does not
/// fail: any highlighter error also falls back to the escaped text.
#[must_use]
pub fn highlight(code: &str, language: &str) -> String {
    if code.len() > MAX_CODE_BYTES || language.len() > MAX_LANGUAGE_BYTES {
        return escape_html(code);
    }
    let set = syntaxes();
    let Some(syntax) = set.find_syntax_by_token(language) else {
        return escape_html(code);
    };
    let mut generator = ClassedHTMLGenerator::new_with_class_style(syntax, set, ClassStyle::Spaced);
    for line in LinesWithEndings::from(code) {
        if generator.parse_html_for_line_which_includes_newline(line).is_err() {
            return escape_html(code);
        }
    }
    generator.finalize()
}

/// Cache key: SHA-256 over the language and the code, so distinct inputs cannot share an entry.
fn cache_key(code: &str, language: &str) -> CacheKey {
    let mut hasher = Sha256::new();
    hasher.update(language.as_bytes());
    hasher.update([0u8]);
    hasher.update(code.as_bytes());
    hasher.finalize().into()
}

/// Like [`highlight`], but answers repeats of the same language and code from an LRU cache of
/// [`CACHE_ENTRIES`] entries. Inputs above [`MAX_CODE_BYTES`] are not cached.
#[must_use]
pub fn highlight_cached(code: &str, language: &str) -> String {
    if code.len() > MAX_CODE_BYTES {
        return escape_html(code);
    }
    let key = cache_key(code, language);
    if let Some(hit) = cache().get(&key) {
        return hit.clone();
    }
    let html = highlight(code, language);
    cache().put(key, html.clone());
    html
}

/// `POST /api/v1/highlight`: highlights one code block. Runs on the blocking pool because syntect is CPU-bound.
///
/// # Errors
///
/// `Internal` only if the blocking task cannot complete (it panicked or was cancelled).
pub async fn handle(
    Json(req): Json<HighlightRequest>,
) -> Result<Json<HighlightResponse>, crate::error::HttpError> {
    let html = tokio::task::spawn_blocking(move || highlight_cached(&req.code, &req.language))
        .await
        .map_err(|_| crate::error::HttpError::internal())?;
    Ok(Json(HighlightResponse { html }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_in_code_is_escaped() {
        let html = highlight("// <script>alert(1)</script>\nlet x = \"<img onerror=y>\";\n", "rust");
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
    }

    #[test]
    fn known_language_gets_class_spans_not_inline_styles() {
        let html = highlight("fn main() {}\n", "rust");
        assert!(html.contains("<span class=\""), "{html}");
        assert!(!html.contains("style="), "{html}");
    }

    #[test]
    fn unknown_language_is_escaped_and_unhighlighted() {
        let html = highlight("a < b && \"c\"\n", "no-such-language");
        assert_eq!(html, "a &lt; b &amp;&amp; &quot;c&quot;\n");
    }

    #[test]
    fn over_limit_input_is_escaped_and_unhighlighted() {
        let code = format!("<{}", "x".repeat(MAX_CODE_BYTES));
        let html = highlight_cached(&code, "rust");
        assert!(html.starts_with("&lt;"), "{}", &html[..20]);
        assert!(!html.contains("<span"));
    }

    #[test]
    fn repeat_is_served_from_cache() {
        let code = "let cache_probe_unique = 42;\n";
        let first = highlight_cached(code, "rust");
        let key = cache_key(code, "rust");
        assert!(cache().get(&key).is_some());
        assert_eq!(highlight_cached(code, "rust"), first);
    }

    #[test]
    fn language_is_part_of_the_cache_key() {
        assert_ne!(cache_key("x", "rust"), cache_key("x", "python"));
    }
}
