//! `link` node. The scheme check of PB20 is repeated here (defence in depth): a target outside http, https and mailto,
//! or with whitespace or control characters, is never put in an `href`; its label shows as text.

use leptos::prelude::*;

/// Whether a link target may be used as an `href`. Same rule as the parser: only http, https and mailto, with no
/// whitespace or control characters anywhere in the target.
#[must_use]
pub fn is_safe_href(href: &str) -> bool {
    if href.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, _)) = href.split_once(':') else {
        return false;
    };
    matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "mailto")
}

/// A link that opens in a new tab with `noopener noreferrer`. A refused target renders its label only.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn LinkNode(label: String, href: String) -> impl IntoView {
    if is_safe_href(&href) {
        view! { <a class="ui-link" href=href target="_blank" rel="noopener noreferrer">{label}</a> }
            .into_any()
    } else {
        view! { <span class="ui-link-refused">{label}</span> }.into_any()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_list_accepts_http_https_and_mailto() {
        assert!(is_safe_href("https://example.com/?q=1"));
        assert!(is_safe_href("http://127.0.0.1:8080/"));
        assert!(is_safe_href("mailto:someone@example.com"));
        assert!(is_safe_href("HTTPS://example.com"));
    }

    #[test]
    fn refuses_other_schemes_relative_and_whitespace_targets() {
        assert!(!is_safe_href("javascript:alert(1)"));
        assert!(!is_safe_href("JaVaScRiPt:alert(2)"));
        assert!(!is_safe_href("java\tscript:alert(3)"));
        assert!(!is_safe_href("/relative/path"));
        assert!(!is_safe_href("data:text/html,x"));
        assert!(!is_safe_href("https://example.com/ with space"));
    }
}
