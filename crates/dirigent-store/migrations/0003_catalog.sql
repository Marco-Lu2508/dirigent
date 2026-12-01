-- 0003_catalog: UI-managed agents and per-agent overrides (P1-CAT13). Contract: P1-catalog-contracts.md section G.
CREATE TABLE agent_defs (
    id            TEXT PRIMARY KEY,
    source        TEXT NOT NULL CHECK (source IN ('registry', 'distribution', 'command')),
    spec          TEXT NOT NULL,                  -- JSON AgentSpec
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE agent_state (
    agent_id          TEXT PRIMARY KEY,           -- built-in, file or agent_defs id
    enabled           INTEGER NOT NULL DEFAULT 1,
    pinned_version    TEXT,
    hold              INTEGER NOT NULL DEFAULT 0,
    source_preference TEXT NOT NULL DEFAULT 'auto',
    method            TEXT,
    args              TEXT,                       -- JSON array or NULL
    env               TEXT NOT NULL DEFAULT '{}', -- plain values only
    secret_names      TEXT NOT NULL DEFAULT '[]', -- values come from the secrets store or the environment
    default_picks     TEXT NOT NULL DEFAULT '{}'  -- control id -> ControlValue
);
