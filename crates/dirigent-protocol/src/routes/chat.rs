//! Routes of the chat extras (P2 plan CX0): quick messages, session tags, `@session` mentions, share links and
//! session import. Bodies and responses are in [`crate::api::chat`] or are named in each doc comment. Query
//! parameters are named in the doc comment; the constants hold only the path.

/// `GET`: all quick messages. Body: none. Response: [`crate::api::QuickMessageList`].
pub const QUICK_MESSAGES: &str = "/api/v1/quick-messages";
/// `POST`: create a quick message. Body: [`dirigent_types::QuickMessageDraft`]. Response: [`dirigent_types::QuickMessage`].
pub const QUICK_MESSAGE_CREATE: &str = "/api/v1/quick-messages";
/// `PATCH` on `{id}`: change a quick message. Body: [`dirigent_types::QuickMessagePatch`]. Response:
/// [`dirigent_types::QuickMessage`].
pub const QUICK_MESSAGE_UPDATE: &str = "/api/v1/quick-messages/{id}";
/// `DELETE` on `{id}`: remove a quick message. Body: none. Response: 204.
pub const QUICK_MESSAGE_DELETE: &str = "/api/v1/quick-messages/{id}";
/// `PUT` on a session's `{id}`: replace the whole tag set. Body: [`crate::api::TagSet`]. Response:
/// [`dirigent_types::SessionTags`].
pub const SESSION_TAGS: &str = "/api/v1/sessions/{id}/tags";
/// `GET`: tags with the number of sessions carrying each. Body: none. Response: [`dirigent_types::TagCounts`].
pub const TAGS_LIST: &str = "/api/v1/tags";
/// `GET`: sessions with one tag. Query: `tag` (required, validated as a tag), `archived`, `limit` (default 50,
/// max 200). Response: [`crate::api::SessionsResponse`]. An invalid tag is 400.
pub const SESSIONS_BY_TAG: &str = "/api/v1/sessions";
/// `GET` on a session's `{id}`: the mentions that name this session. Body: none. Response: [`crate::api::MentionList`].
pub const SESSION_MENTIONS: &str = "/api/v1/sessions/{id}/mentions";
/// `GET`: sessions whose title starts with a prefix, for the `@` picker. Query: `q` (prefix), `limit`. Response:
/// [`crate::api::MentionCandidates`].
pub const MENTION_CANDIDATES: &str = "/api/v1/sessions/mention-candidates";
/// `POST` on a session's `{id}`: create a share link. Body: [`dirigent_types::ShareDraft`]. Response:
/// [`dirigent_types::ShareCreated`], the only response that carries the token.
pub const SHARE_CREATE: &str = "/api/v1/sessions/{id}/shares";
/// `GET` on a session's `{id}`: the share links of a session. Body: none. Response: [`crate::api::ShareList`]
/// (no tokens).
pub const SHARE_LIST: &str = "/api/v1/sessions/{id}/shares";
/// `DELETE` on a share's `{id}`: revoke a share link. Body: none. Response: 204.
pub const SHARE_REVOKE: &str = "/api/v1/shares/{id}";
/// `GET` on a share's `{token}`: the shared view. Unauthenticated; the response is `text/html` with `no-store`.
pub const SHARED_VIEW: &str = "/api/v1/share/{token}";
/// `POST`: import a session file. Body: multipart with one file, at most 64 MiB. Response:
/// [`crate::api::ImportResult`].
pub const SESSION_IMPORT: &str = "/api/v1/sessions/import";

#[cfg(test)]
mod tests {
    use super::*;

    /// The fourteen chat routes.
    const ALL: &[&str] = &[
        QUICK_MESSAGES,
        QUICK_MESSAGE_CREATE,
        QUICK_MESSAGE_UPDATE,
        QUICK_MESSAGE_DELETE,
        SESSION_TAGS,
        TAGS_LIST,
        SESSIONS_BY_TAG,
        SESSION_MENTIONS,
        MENTION_CANDIDATES,
        SHARE_CREATE,
        SHARE_LIST,
        SHARE_REVOKE,
        SHARED_VIEW,
        SESSION_IMPORT,
    ];

    #[test]
    fn chat_routes_are_complete_and_versioned() {
        assert_eq!(ALL.len(), 14);
        for route in ALL {
            assert!(route.starts_with("/api/v1/"), "unversioned route {route}");
        }
    }
}
