//! Environment scrubbing: allowlist for the child environment and the denylist of secret-like keys.
//!
//! The child process never inherits the host environment. [`scrubbed_env`] starts from an
//! empty list, copies a fixed allowlist of host variables, sets the terminal variables and then
//! adds the caller's extra entries unless their key is on the denylist. Every value dropped
//! because its key is on the denylist is registered in the [`SecretSet`], so the output of a
//! session can be redacted if it echoes that value.

use dirigent_redact::SecretSet;

/// Host variables copied into the child environment, in output order.
const ALLOWLIST: &[&str] = &["PATH", "HOME", "LANG", "LC_ALL", "USER", "LOGNAME", "SHELL", "TMPDIR"];

/// PATH used when the host has none.
const FALLBACK_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// Denylist substrings, matched against the upper-cased key (`*X*`).
const DENY_CONTAINS: &[&str] = &["TOKEN", "SECRET", "PASSWORD", "KEY", "CREDENTIAL", "_API_"];

/// Denylist prefixes, matched against the upper-cased key (`X*`).
const DENY_PREFIXES: &[&str] = &["AWS_", "OPENAI_", "ANTHROPIC_", "GITHUB_"];

/// Whether `key` names a secret-like variable (case-insensitive) that must never reach a child.
#[must_use]
pub fn is_denied_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    DENY_CONTAINS.iter().any(|needle| upper.contains(needle))
        || DENY_PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
}

/// Builds the child environment from the host environment and the caller's extra entries.
///
/// Result order: allowlisted host variables (in allowlist order), `TERM`, `COLORTERM`, then the
/// accepted extra entries in input order. Values of denylisted keys, from either the host or
/// `extra`, are inserted into `secrets`; the set ignores values shorter than
/// [`dirigent_redact::MIN_SECRET_LEN`].
#[must_use]
pub fn scrubbed_env(
    host: &[(String, String)],
    extra: &[(String, String)],
    secrets: &mut SecretSet,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();

    for name in ALLOWLIST {
        match host.iter().find(|(key, _)| key.as_str() == *name) {
            Some((_, value)) => out.push(((*name).to_owned(), value.clone())),
            None if *name == "PATH" => out.push(("PATH".to_owned(), FALLBACK_PATH.to_owned())),
            None => {}
        }
    }

    out.push(("TERM".to_owned(), "xterm-256color".to_owned()));
    out.push(("COLORTERM".to_owned(), "truecolor".to_owned()));

    for (key, value) in host.iter().chain(extra.iter()) {
        if is_denied_key(key) {
            // A short value is refused by the set on purpose; the refusal is not an error here.
            let _ = secrets.insert(value);
        }
    }

    for (key, value) in extra {
        if !is_denied_key(key) {
            out.push((key.clone(), value.clone()));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::is_denied_key;

    #[test]
    fn denylist_matches_case_insensitively() {
        assert!(is_denied_key("github_token"));
        assert!(is_denied_key("SIGNING_KEY"));
        assert!(is_denied_key("OPENAI_MODEL"));
        assert!(!is_denied_key("FOO"));
    }
}
