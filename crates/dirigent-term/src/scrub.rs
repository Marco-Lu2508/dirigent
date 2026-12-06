//! Scrub registry: shared exact-secret set used to redact terminal output.
//!
//! [`ScrubRegistry`] wraps a [`SecretSet`] behind a mutex so the session manager can share one
//! registry between the environment builder and the output path of every session.

use std::borrow::Cow;
use std::sync::{Mutex, MutexGuard, PoisonError};

use dirigent_redact::{SecretError, SecretSet, redact_text};

use crate::env::scrubbed_env;

/// Shared, thread-safe set of exact secret values for output redaction.
#[derive(Debug, Default)]
pub struct ScrubRegistry {
    inner: Mutex<SecretSet>,
}

impl ScrubRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `value`. Short values are refused with [`SecretError::TooShort`].
    ///
    /// # Errors
    ///
    /// Returns [`SecretError::TooShort`] when `value` is shorter than
    /// [`dirigent_redact::MIN_SECRET_LEN`] bytes.
    pub fn insert(&self, value: &str) -> Result<(), SecretError> {
        self.lock().insert(value)
    }

    /// Number of distinct registered values.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether no value is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Returns `input` with every registered value and every secret-shaped span redacted.
    /// The result borrows `input` when nothing matched.
    #[must_use]
    pub fn redact<'a>(&self, input: &'a str) -> Cow<'a, str> {
        let guard = self.lock();
        match redact_text(input, &guard) {
            Cow::Borrowed(_) => Cow::Borrowed(input),
            Cow::Owned(owned) => Cow::Owned(owned),
        }
    }

    /// Copies the current set, for code that needs a plain [`SecretSet`].
    #[must_use]
    pub fn snapshot(&self) -> SecretSet {
        self.lock().clone()
    }

    /// Builds the child environment with [`scrubbed_env`]; values dropped by the denylist are registered here.
    #[must_use]
    pub fn scrub_env(&self, host: &[(String, String)], extra: &[(String, String)]) -> Vec<(String, String)> {
        let mut guard = self.lock();
        scrubbed_env(host, extra, &mut guard)
    }

    /// Locks the set. A poisoned lock still yields the data: a panic in another thread must not
    /// stop redaction of output.
    fn lock(&self) -> MutexGuard<'_, SecretSet> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
