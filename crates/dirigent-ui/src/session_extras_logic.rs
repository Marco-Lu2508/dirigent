//! Pure rules of the session extras (tags, mentions, shares): path builders, tag-set edits, the trailing
//! `@prefix` token of the composer draft and the share status. No signals or browser calls, so every rule is
//! tested natively. The bodies are [`dirigent_protocol::api::TagSet`] / [`dirigent_types::ShareDraft`]; the
//! server validates tags (`dirigent_types::Tag::new`) and the share lifetime (1 to 30 days) again.

use dirigent_protocol::routes;
use dirigent_types::{SessionId, ShareId, ShareSummary, Tag};

/// Shortest `@` prefix the mention-candidates route accepts (the server answers 400 below it).
pub const MIN_MENTION_PREFIX: usize = 8;

/// Most candidates the picker asks for (the server allows 1 to 20).
pub const MENTION_LIMIT: usize = 10;

/// Percent-escapes every byte outside the unreserved set, for query values built from user text.
#[must_use]
pub fn query_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// `PUT /api/v1/sessions/{id}/tags` path of one session.
#[must_use]
pub fn session_tags_path(session: &SessionId) -> String {
    routes::SESSION_TAGS.replace("{id}", &query_escape(session.as_str()))
}

/// `POST`/`GET /api/v1/sessions/{id}/shares` path of one session.
#[must_use]
pub fn session_shares_path(session: &SessionId) -> String {
    routes::SHARE_CREATE.replace("{id}", &query_escape(session.as_str()))
}

/// `DELETE /api/v1/shares/{id}` path of one share link.
#[must_use]
pub fn share_revoke_path(share: &ShareId) -> String {
    routes::SHARE_REVOKE.replace("{id}", &query_escape(share.as_str()))
}

/// `GET /api/v1/sessions/{id}/mentions` path of one session.
#[must_use]
pub fn session_mentions_path(session: &SessionId) -> String {
    routes::SESSION_MENTIONS.replace("{id}", &query_escape(session.as_str()))
}

/// `GET /api/v1/sessions?tag=<tag>` path (active sessions, at most 200 — the server maximum).
#[must_use]
pub fn sessions_by_tag_path(tag: &str) -> String {
    format!("{}?tag={}&limit=200", routes::SESSIONS_BY_TAG, query_escape(tag))
}

/// `GET /api/v1/sessions/mention-candidates?q=<prefix>&from=<session>&limit=10` path.
#[must_use]
pub fn mention_candidates_path(prefix: &str, from: &SessionId) -> String {
    format!(
        "{}?q={}&from={}&limit={MENTION_LIMIT}",
        routes::MENTION_CANDIDATES,
        query_escape(prefix),
        query_escape(from.as_str())
    )
}

/// Parses a tag input (comma- or whitespace-separated) into validated, de-duplicated tags in input order.
///
/// # Errors
/// Returns a fixed message when a part is not a valid tag (`a-z`, `0-9`, `_`, `-`, 1 to 32 chars).
pub fn parse_tag_input(input: &str) -> Result<Vec<String>, &'static str> {
    let mut tags: Vec<String> = Vec::new();
    for part in input.split(|c: char| c == ',' || c.is_whitespace()).filter(|part| !part.is_empty()) {
        let tag = Tag::new(part.to_owned()).map_err(|_| "A tag is 1-32 characters: a-z, 0-9, '_' or '-'.")?;
        let text = tag.as_str().to_owned();
        if !tags.contains(&text) {
            tags.push(text);
        }
    }
    Ok(tags)
}

/// The set with `tag` added (unchanged when already present).
#[must_use]
pub fn add_tag(set: &[String], tag: &str) -> Vec<String> {
    let mut next = set.to_vec();
    if !next.iter().any(|t| t == tag) {
        next.push(tag.to_owned());
    }
    next
}

/// The set with `tag` removed.
#[must_use]
pub fn remove_tag(set: &[String], tag: &str) -> Vec<String> {
    set.iter().filter(|t| t.as_str() != tag).cloned().collect()
}

/// Toggles `tag` in the set: present removes it, absent adds it.
#[must_use]
pub fn toggle_tag(set: &[String], tag: &str) -> Vec<String> {
    if set.iter().any(|t| t == tag) { remove_tag(set, tag) } else { add_tag(set, tag) }
}

/// The share lifetime the server accepts: `Some(days)` only for 1 to 30.
///
/// # Errors
/// Returns a fixed message outside that range.
pub fn valid_expiry(days: u8) -> Result<u8, &'static str> {
    if (1..=30).contains(&days) { Ok(days) } else { Err("A share link must last 1 to 30 days.") }
}

/// Text of a share row: `revoked` wins over `expired`, both over `active`.
#[must_use]
pub const fn share_status(share: &ShareSummary, now_ms: i64) -> &'static str {
    if share.revoked_at_ms.is_some() {
        "revoked"
    } else if share.expires_at_ms <= now_ms {
        "expired"
    } else {
        "active"
    }
}

/// The trailing `@prefix` token of a composer draft: the byte offset of `@` and the prefix after it.
/// The token must start the draft or follow whitespace, and reach the end of the draft — a picker applies
/// only to the word being typed. Prefixes shorter than [`MIN_MENTION_PREFIX`] give `None` (the server
/// refuses them), as does a prefix with characters outside session-id text.
#[must_use]
pub fn mention_token(draft: &str) -> Option<(usize, String)> {
    let start = draft.rfind('@')?;
    let before_ok = start == 0 || draft[..start].ends_with(|c: char| c.is_whitespace());
    if !before_ok {
        return None;
    }
    let prefix = &draft[start + 1..];
    let id_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if prefix.chars().count() < MIN_MENTION_PREFIX || !prefix.chars().all(id_char) {
        return None;
    }
    Some((start, prefix.to_owned()))
}

/// Replaces the trailing `@prefix` (from byte offset `start`) with `@<candidate>`.
#[must_use]
pub fn insert_mention(draft: &str, start: usize, candidate: &SessionId) -> String {
    let mut next = draft[..start.min(draft.len())].to_owned();
    next.push('@');
    next.push_str(candidate.as_str());
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> SessionId {
        SessionId::new(id)
    }

    #[test]
    fn paths_fill_the_placeholders_and_escape_query_values() {
        assert_eq!(session_tags_path(&session("s1")), "/api/v1/sessions/s1/tags");
        assert_eq!(session_shares_path(&session("s1")), "/api/v1/sessions/s1/shares");
        assert_eq!(share_revoke_path(&ShareId::new("sh1")), "/api/v1/shares/sh1");
        assert_eq!(session_mentions_path(&session("s1")), "/api/v1/sessions/s1/mentions");
        assert_eq!(sessions_by_tag_path("my-tag"), "/api/v1/sessions?tag=my-tag&limit=200");
        assert_eq!(
            mention_candidates_path("abcd1234", &session("s1")),
            "/api/v1/sessions/mention-candidates?q=abcd1234&from=s1&limit=10"
        );
        assert_eq!(query_escape("a b&c"), "a%20b%26c");
    }

    #[test]
    fn tag_input_splits_dedupes_and_validates() {
        assert_eq!(parse_tag_input("alpha, beta  alpha").unwrap(), vec!["alpha", "beta"]);
        assert_eq!(parse_tag_input("  ").unwrap(), Vec::<String>::new());
        assert!(parse_tag_input("BadUpper").is_err());
        assert!(parse_tag_input("has space!.").is_err());
        assert!(parse_tag_input(&"x".repeat(33)).is_err());
    }

    #[test]
    fn tag_edits_add_remove_and_toggle() {
        let set = vec!["alpha".to_owned(), "beta".to_owned()];
        assert_eq!(add_tag(&set, "alpha"), set);
        assert_eq!(add_tag(&set, "gamma"), vec!["alpha", "beta", "gamma"]);
        assert_eq!(remove_tag(&set, "alpha"), vec!["beta"]);
        assert_eq!(toggle_tag(&set, "alpha"), vec!["beta"]);
        assert_eq!(toggle_tag(&set, "gamma"), vec!["alpha", "beta", "gamma"]);
    }

    #[test]
    fn share_expiry_and_status_follow_the_server_bounds() {
        assert_eq!(valid_expiry(7), Ok(7));
        assert!(valid_expiry(0).is_err());
        assert!(valid_expiry(31).is_err());
        let share = |revoked: Option<i64>, expires: i64| ShareSummary {
            id: ShareId::new("sh1"),
            created_at_ms: 0,
            expires_at_ms: expires,
            revoked_at_ms: revoked,
            views: 0,
        };
        assert_eq!(share_status(&share(None, 2_000), 1_000), "active");
        assert_eq!(share_status(&share(None, 1_000), 1_000), "expired");
        assert_eq!(share_status(&share(Some(500), 2_000), 1_000), "revoked");
    }

    #[test]
    fn mention_token_needs_a_trailing_word_with_eight_id_characters() {
        assert_eq!(mention_token("hi @abcd1234"), Some((3, "abcd1234".to_owned())));
        assert_eq!(mention_token("@abcd1234"), Some((0, "abcd1234".to_owned())));
        assert_eq!(mention_token("hi @short"), None);
        assert_eq!(mention_token("mail a@abcd1234"), None);
        assert_eq!(mention_token("hi @abcd1234 later"), None);
        assert_eq!(mention_token("no mention"), None);
    }

    #[test]
    fn inserting_a_candidate_replaces_only_the_token() {
        assert_eq!(insert_mention("hi @abcd1234", 3, &session("abcd1234-xyz")), "hi @abcd1234-xyz");
        assert_eq!(insert_mention("@abcd1234", 0, &session("abcd1234-xyz")), "@abcd1234-xyz");
    }
}
