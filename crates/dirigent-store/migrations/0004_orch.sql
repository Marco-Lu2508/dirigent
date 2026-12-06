-- 0004_orch: orchestration storage (P3, CO1). Delegations, tasks and their runs, the append-only audit log and the
-- global halt. Sessions gain the parent of an agent-started session and the origin kind (user, agent or task).
-- Audit rows never hold prompts, agent output, tokens or absolute paths; the store rejects the keys it can detect.

ALTER TABLE sessions ADD COLUMN parent_session_id TEXT;      -- the session that started this one, NULL for user sessions
ALTER TABLE sessions ADD COLUMN origin TEXT NOT NULL DEFAULT 'user';   -- user | agent | task

CREATE TABLE delegations (
    id                TEXT PRIMARY KEY,
    parent_session_id TEXT    NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    child_session_id  TEXT             REFERENCES sessions (id) ON DELETE SET NULL,
    target_agent      TEXT    NOT NULL,
    prompt_hash       TEXT    NOT NULL,
    state             TEXT    NOT NULL,                        -- JSON SessionState of the child
    budget_json       TEXT    NOT NULL,
    ask               TEXT    NOT NULL,
    sandbox           TEXT    NOT NULL,
    created_at        INTEGER NOT NULL,
    ended_at          INTEGER
);

CREATE TABLE tasks (
    id          TEXT    PRIMARY KEY,
    project     TEXT    NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    title       TEXT    NOT NULL,
    prompt_hash TEXT    NOT NULL,
    base_branch TEXT    NOT NULL,
    state       TEXT    NOT NULL,                              -- snake_case TaskState
    budget_json TEXT    NOT NULL,
    ask         TEXT    NOT NULL,
    sandbox     TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE task_runs (
    id            TEXT    PRIMARY KEY,
    task_id       TEXT    NOT NULL REFERENCES tasks (id) ON DELETE CASCADE,
    session_id    TEXT             REFERENCES sessions (id) ON DELETE SET NULL,
    worktree_path TEXT    NOT NULL,
    branch        TEXT    NOT NULL,
    base_commit   TEXT    NOT NULL,
    started_at    INTEGER NOT NULL,
    ended_at      INTEGER,
    outcome       TEXT
);

-- Append-only: rows can be added, never changed or removed.
CREATE TABLE orch_audit (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,
    at           INTEGER NOT NULL,
    actor_kind   TEXT    NOT NULL,                              -- user | session
    actor_id     TEXT    NOT NULL,
    action       TEXT    NOT NULL,
    subject_id   TEXT    NOT NULL,
    payload_json TEXT    NOT NULL
);

CREATE TRIGGER orch_audit_no_update BEFORE UPDATE ON orch_audit
BEGIN
    SELECT RAISE(ABORT, 'orch_audit is append-only');
END;

CREATE TRIGGER orch_audit_no_delete BEFORE DELETE ON orch_audit
BEGIN
    SELECT RAISE(ABORT, 'orch_audit is append-only');
END;

-- The global halt: at most one row, id 1.
CREATE TABLE orch_halt (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    engaged INTEGER NOT NULL,
    by      TEXT    NOT NULL,
    at      INTEGER NOT NULL
);
