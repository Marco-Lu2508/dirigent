-- 0009_personal: personal agents and their timeline (P3, CS9). The timeline is ordered by `seq`, which is unique per agent,
-- so a brain switch (changing `brain_agent` / `brain_profile`) never touches the rows. Memory bodies live in files, not here.

CREATE TABLE personal_agents (
    id          TEXT    PRIMARY KEY,
    name        TEXT    NOT NULL,
    persona     TEXT,
    rules       TEXT,
    brain_agent TEXT    NOT NULL,
    brain_profile TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE personal_timeline (
    id         TEXT    PRIMARY KEY,
    agent_id   TEXT    NOT NULL,
    seq        INTEGER NOT NULL,
    kind       TEXT    NOT NULL,
    body       TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (agent_id, seq)
);
