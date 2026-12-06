CREATE TABLE quick_messages (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, shortcut TEXT UNIQUE,
    created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL);
CREATE TABLE session_tags (session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, tag TEXT NOT NULL,
    PRIMARY KEY (session_id, tag));
CREATE INDEX session_tags_by_tag ON session_tags(tag);
CREATE TABLE session_mentions (id INTEGER PRIMARY KEY, from_session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    to_session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, message_seq INTEGER NOT NULL, created_at_ms INTEGER NOT NULL);
CREATE INDEX session_mentions_to ON session_mentions(to_session);
CREATE TABLE share_links (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    token_hash BLOB NOT NULL UNIQUE, created_at_ms INTEGER NOT NULL, expires_at_ms INTEGER NOT NULL,
    revoked_at_ms INTEGER, views INTEGER NOT NULL DEFAULT 0);
