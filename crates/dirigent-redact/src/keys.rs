//! Secret-shaped key names whose values are redacted whole.
//!
//! A key is sensitive when, compared case-insensitively, it contains one of [`NEEDLES`] or ends
//! with one of [`SUFFIXES`]. `OPENAI_API_KEY`, `Authorization` and `db_password` all match.

/// Substrings that mark a key as sensitive wherever they appear.
const NEEDLES: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "api_key",
    "apikey",
    "authorization",
    "cookie",
    "credential",
    "private_key",
];

/// Suffixes that mark a key as sensitive (`*_KEY`, `*_TOKEN`).
const SUFFIXES: &[&str] = &["_key", "_token"];

/// Whether a field with this key must be redacted whole, regardless of its value.
pub(crate) fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    NEEDLES.iter().any(|needle| lower.contains(needle))
        || SUFFIXES.iter().any(|suffix| lower.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::is_sensitive_key;

    #[test]
    fn matches_names_case_insensitively() {
        assert!(is_sensitive_key("OPENAI_API_KEY"));
        assert!(is_sensitive_key("Authorization"));
        assert!(is_sensitive_key("db_password"));
        assert!(is_sensitive_key("GITHUB_TOKEN"));
        assert!(!is_sensitive_key("path"));
        assert!(!is_sensitive_key("keyboard"));
    }
}
