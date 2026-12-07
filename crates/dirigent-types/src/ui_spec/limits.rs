//! Size, string and link limits of the generative UI spec parser (D18). The depth and node-count limits live in
//! the parent module next to the types; this file holds the rest of the refusal rules.

use super::parse::UiSpecError;

/// Largest accepted body of a `dirigent-ui` block, in bytes.
pub const MAX_INPUT_BYTES: usize = 64 * 1024;

/// Longest accepted language token of a `code` node, in characters.
pub const MAX_LANGUAGE: usize = 32;

/// The only URL schemes a `link` node may use.
pub const ALLOWED_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// Checks a link target against the scheme allow-list.
///
/// A target with no scheme (a relative URL), a scheme outside [`ALLOWED_SCHEMES`] (compared case-insensitively), or
/// any control or whitespace character is refused as [`UiSpecError::BadScheme`]. The whitespace rule is strict on
/// purpose: browsers strip tabs and newlines inside URLs, which is how `java\tscript:` style tricks get past naive
/// checks.
///
/// # Errors
///
/// Returns [`UiSpecError::BadScheme`] when the target is refused.
pub fn check_href(href: &str) -> Result<(), UiSpecError> {
    if href.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(UiSpecError::BadScheme);
    }
    let (scheme, _) = href.split_once(':').ok_or(UiSpecError::BadScheme)?;
    let scheme = scheme.to_ascii_lowercase();
    if ALLOWED_SCHEMES.contains(&scheme.as_str()) { Ok(()) } else { Err(UiSpecError::BadScheme) }
}

/// Checks that a `code` node's language token is within [`MAX_LANGUAGE`].
///
/// # Errors
///
/// Returns [`UiSpecError::Schema`] when the token is longer than [`MAX_LANGUAGE`] characters.
pub fn check_language(language: &str) -> Result<(), UiSpecError> {
    if language.chars().count() > MAX_LANGUAGE {
        Err(UiSpecError::Schema(format!("language token longer than {MAX_LANGUAGE} characters")))
    } else {
        Ok(())
    }
}
