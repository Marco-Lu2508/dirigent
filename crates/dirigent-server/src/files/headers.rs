//! Response headers of the preview and download routes (P2 ED15).
//!
//! The content type and the disposition are decided by the server, never by the client. Every successful response
//! carries `X-Content-Type-Options: nosniff` and `Cache-Control: private, no-store`; the CSP is set where the
//! document type needs it (D6, P2-editor-2 section 6).

use axum::http::{HeaderValue, header};
use axum::response::Response;

use crate::error::HttpError;

/// Content Security Policy of an inline image: the sandbox directive alone.
pub(crate) const CSP_SANDBOX: &str = "sandbox";

/// Content Security Policy of an inline PDF: sandbox with no resource loads.
pub(crate) const CSP_PDF: &str = "sandbox; default-src 'none'";

/// Sets the headers of a file response: type, disposition, length, `nosniff`, `no-store` and an optional CSP.
///
/// # Errors
///
/// [`HttpError::internal`] when the disposition cannot be sent as a header value; the callers only build ASCII
/// values, so this is a guard rather than an expected path.
pub(crate) fn apply(
    resp: &mut Response,
    content_type: &'static str,
    disposition: &str,
    csp: Option<&'static str>,
    len: u64,
) -> Result<(), HttpError> {
    let disposition = HeaderValue::from_str(disposition).map_err(|_| HttpError::internal())?;
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CONTENT_DISPOSITION, disposition);
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Some(policy) = csp {
        headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(policy));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use axum::body::Body;
    use axum::response::Response;

    use super::{CSP_PDF, apply};

    /// `apply` sets `nosniff` and `no-store` on its own, without the global security layer, so a handler's
    /// responses keep the headers if that layer is changed.
    #[test]
    fn apply_sets_nosniff_and_no_store_itself() {
        let mut resp = Response::new(Body::empty());
        apply(&mut resp, "image/png", "inline", None, 0).unwrap();
        assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
        assert_eq!(resp.headers()["cache-control"], "private, no-store");
        assert!(resp.headers().get("content-security-policy").is_none());
    }

    /// The CSP argument is set verbatim when given.
    #[test]
    fn apply_sets_the_given_csp() {
        let mut resp = Response::new(Body::empty());
        apply(&mut resp, "application/pdf", "inline", Some(CSP_PDF), 0).unwrap();
        assert_eq!(resp.headers()["content-security-policy"], "sandbox; default-src 'none'");
    }
}
