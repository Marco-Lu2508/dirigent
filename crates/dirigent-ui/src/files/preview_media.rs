//! Media previews: the `<img>` of a raster image and the sandboxed `<iframe>` of a PDF. Both attribute sets are
//! constants so the tests can assert them exactly.

use leptos::prelude::*;

/// `sandbox` attribute of the PDF iframe: the empty token list. No `allow-scripts`, no `allow-same-origin`.
pub const PDF_SANDBOX: &str = "sandbox";
/// `referrerpolicy` of the image: the preview URL carries no referrer.
pub const IMG_REFERRER_POLICY: &str = "no-referrer";

/// Image of the preview URL. Only for raster images; the caller decides with `preview::choose`.
#[component]
pub fn ImagePreview(#[prop(into)] src: String, #[prop(into)] name: String) -> impl IntoView {
    view! {
        <img
            class="files-image"
            src=src
            alt=name
            referrerpolicy=IMG_REFERRER_POLICY
        />
    }
}

/// PDF in a sandboxed iframe. The browser's built-in viewer shows it; the server serves it with
/// `Content-Security-Policy: sandbox; default-src 'none'`.
#[component]
pub fn PdfPreview(#[prop(into)] src: String, #[prop(into)] name: String) -> impl IntoView {
    view! {
        <iframe
            class="files-pdf"
            src=src
            title=name
            sandbox=PDF_SANDBOX
        ></iframe>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Acceptance test 2 (attribute part): the sandbox value is exactly the empty-token `sandbox`.
    #[test]
    fn pdf_sandbox_has_no_tokens() {
        assert_eq!(PDF_SANDBOX, "sandbox");
        assert!(!PDF_SANDBOX.contains("allow-"));
    }

    /// Acceptance test 2 (attribute part, mutation ED24): the `<iframe>` must take its `sandbox` from the constant
    /// and the production code must name no `allow-` token. The check reads this file, because the constant alone
    /// does not prove the `<iframe>` uses it. Needles are split with `concat!` so this test's own text cannot
    /// satisfy or trip the search; only the code above the test module is scanned, comments excluded.
    #[test]
    fn pdf_iframe_uses_the_empty_sandbox_constant() {
        let source = include_str!("preview_media.rs");
        let production = source.split(concat!("#[cfg(", "test)]")).next().expect("source has a first part");
        let code: String = production
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            code.contains(concat!("sandbox=", "PDF_SANDBOX")),
            "the <iframe> view must set sandbox from the constant"
        );
        assert!(!code.contains(concat!("allow", "-")), "the iframe sandbox must carry no allow- token");
    }

    /// Acceptance test 2 (attribute part): the image never leaks the page URL as referrer. The check reads this
    /// file, because the constant alone does not prove the `<img>` uses it. The needle is split with `concat!` so
    /// this test's own text cannot satisfy the search.
    #[test]
    fn image_has_no_referrer() {
        assert_eq!(IMG_REFERRER_POLICY, "no-referrer");
        let source = include_str!("preview_media.rs");
        let needle = concat!("referrerpolicy=", "IMG_REFERRER_POLICY");
        assert!(source.contains(needle), "the <img> view must set referrerpolicy from the constant");
    }
}
