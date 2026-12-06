//! Secret redaction: the public entry points and the exact-value set.
//!
//! Pure functions with no dependencies: a hand-written, linear-time scanner for secret-shaped
//! text, a key-name rule for sensitive field values, and an exact-value set for scrubbed
//! environment values. The scanner works on bytes and allocates only for its output.

#![deny(missing_docs)]

use std::borrow::Cow;
use std::fmt;

mod keys;
mod scan;
mod values;

/// Replacement text for every redacted span or field value.
pub const REDACTED: &str = "[redacted]";

/// Shortest exact secret that [`SecretSet::insert`] accepts. Shorter values match too often to be useful.
pub const MIN_SECRET_LEN: usize = 8;

/// Reason a value was refused by [`SecretSet::insert`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretError {
    /// The value is shorter than [`MIN_SECRET_LEN`] bytes.
    TooShort,
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => write!(f, "secret value is shorter than {MIN_SECRET_LEN} bytes"),
        }
    }
}

impl std::error::Error for SecretError {}

/// A set of exact secret values, for example the scrubbed environment values of a terminal.
///
/// `Debug` prints only the count: the values never appear in logs.
#[derive(Clone, Default)]
pub struct SecretSet {
    values: Vec<String>,
}

impl SecretSet {
    /// Creates an empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `value`. Values shorter than [`MIN_SECRET_LEN`] bytes are refused with [`SecretError::TooShort`].
    /// Adding a value already in the set is a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`SecretError::TooShort`] when `value` has fewer than [`MIN_SECRET_LEN`] bytes.
    pub fn insert(&mut self, value: &str) -> Result<(), SecretError> {
        if value.len() < MIN_SECRET_LEN {
            return Err(SecretError::TooShort);
        }
        if !self.values.iter().any(|known| known == value) {
            self.values.push(value.to_owned());
        }
        Ok(())
    }

    /// Number of distinct values in the set.
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Whether the set holds no values.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// The stored values, for the scanner.
    fn as_slice(&self) -> &[String] {
        &self.values
    }
}

impl fmt::Debug for SecretSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretSet").field("len", &self.values.len()).finish()
    }
}

/// Replaces every secret-shaped span and every exact value in `input` with [`REDACTED`].
///
/// Returns `Cow::Borrowed` when nothing matched. The value patterns are bearer tokens, `Basic`
/// credentials, provider token prefixes, AWS and Google key shapes, URL userinfo (the password
/// becomes `***`, the scheme and host stay), PEM private key blocks and JWTs.
#[must_use]
pub fn redact_text<'a>(input: &'a str, exact: &SecretSet) -> Cow<'a, str> {
    let mut spans = values::find(input);
    spans.extend(scan::exact_spans(input, exact.as_slice()));
    scan::apply(input, spans)
}

/// Redacts a field value by its key.
///
/// The whole value becomes [`REDACTED`] when `key` names a secret (see the key rules in the
/// crate docs). Otherwise the value is passed through the value patterns of [`redact_text`].
#[must_use]
pub fn redact_field<'a>(key: &str, value: &'a str) -> Cow<'a, str> {
    if keys::is_sensitive_key(key) {
        return Cow::Borrowed(REDACTED);
    }
    redact_text(value, &SecretSet::new())
}
