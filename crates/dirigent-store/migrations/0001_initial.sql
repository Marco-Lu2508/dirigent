-- Sessions: one row per conversation. `state` holds the JSON of SessionState; `state_kind` is its serde tag, kept in
-- its own column so that recovery can select busy sessions without parsing JSON.
CREATE TABLE sessions (
    id            TEXT    PRIMARY KEY,
    agent_id      TEXT    NOT NULL,
    title         TEXT    NOT NULL,
    cwd           TEXT    NOT NULL,
    state         TEXT    NOT NULL,
    state_kind    TEXT    NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE INDEX sessions_updated ON sessions (updated_at_ms DESC);

-- Per-session event log. `payload` is the JSON of SessionEventKind; `seq` orders the events of one session.
CREATE TABLE events (
    session_id TEXT    NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    payload    TEXT    NOT NULL,
    PRIMARY KEY (session_id, seq)
) WITHOUT ROWID;

-- Browser sessions. Only a hash of the bearer token is stored.
CREATE TABLE auth_sessions (
    token_hash    TEXT    PRIMARY KEY,
    csrf_token    TEXT    NOT NULL,
    created_at_ms INTEGER NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    last_seen_ms  INTEGER NOT NULL
);
CREATE INDEX auth_sessions_expires ON auth_sessions (expires_at_ms);

-- Small JSON values, keyed by name.
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
