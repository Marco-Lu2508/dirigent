-- Conversation features (P1). Applies on top of 0001_initial.sql.
-- `capabilities`, `usage` and `commands` are one JSON column `detail` (SessionDetail); the queue stays in
-- `queue_items`. `agent_binding` is the JSON of AgentBinding; `agent_session_id` is its indexed copy.
CREATE TABLE projects (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE, color TEXT, default_agent TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0, created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL);
CREATE TABLE project_scripts (
    id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('setup', 'run')), name TEXT NOT NULL, command TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0, last_exit_code INTEGER, last_run_at_ms INTEGER, UNIQUE (project_id, name));

ALTER TABLE sessions ADD COLUMN agent_session_id TEXT;      -- the agent's own id, for resume
ALTER TABLE sessions ADD COLUMN agent_binding TEXT;         -- JSON AgentBinding
ALTER TABLE sessions ADD COLUMN profile TEXT;               -- agent profile picked for this session
ALTER TABLE sessions ADD COLUMN project_id TEXT REFERENCES projects (id) ON DELETE SET NULL;
ALTER TABLE sessions ADD COLUMN archived_at_ms INTEGER;
ALTER TABLE sessions ADD COLUMN title_source TEXT NOT NULL DEFAULT 'default';   -- default | auto | agent | user
ALTER TABLE sessions ADD COLUMN forked_from TEXT;           -- JSON ForkOrigin
ALTER TABLE sessions ADD COLUMN pending_context TEXT;       -- fork replay, cleared after the first accepted prompt
ALTER TABLE sessions ADD COLUMN detail TEXT;                -- JSON SessionDetail (capabilities, commands, usage), last known
ALTER TABLE sessions ADD COLUMN queue_paused INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN activity_at_ms INTEGER;
ALTER TABLE sessions ADD COLUMN activity_outcome TEXT;      -- finished | cancelled | failed
ALTER TABLE sessions ADD COLUMN activity_unhandled INTEGER NOT NULL DEFAULT 0;
CREATE INDEX sessions_project ON sessions (project_id);
CREATE INDEX sessions_archived ON sessions (archived_at_ms);

CREATE TABLE queue_items (
    id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    position INTEGER NOT NULL, text TEXT NOT NULL, attachment_ids TEXT NOT NULL DEFAULT '[]', created_at_ms INTEGER NOT NULL);
CREATE INDEX queue_items_order ON queue_items (session_id, position);

CREATE TABLE attachments (
    id TEXT PRIMARY KEY, sha256 TEXT NOT NULL, name TEXT NOT NULL, mime TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('image', 'text', 'terminal_output')), size INTEGER NOT NULL, created_at_ms INTEGER NOT NULL);
CREATE INDEX attachments_sha ON attachments (sha256);
CREATE TABLE attachment_refs (
    attachment_id TEXT NOT NULL REFERENCES attachments (id) ON DELETE CASCADE,
    session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    PRIMARY KEY (attachment_id, session_id)) WITHOUT ROWID;
