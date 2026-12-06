-- 0006_sched: scheduling storage (P3, CS3). Automations and their fire records. A fire inserts its run row first; the
-- unique key on (automation_id, fire_at_utc) is the claim, so two claimers cannot both fire the same instant (D4).
-- Times are Unix milliseconds in UTC. States: running | succeeded | failed | interrupted.

CREATE TABLE automations (
    id            TEXT    PRIMARY KEY,
    name          TEXT    NOT NULL,
    prompt        TEXT    NOT NULL,
    agent_json    TEXT    NOT NULL,
    cwd           TEXT    NOT NULL,
    zone          TEXT    NOT NULL,                              -- IANA time zone name
    cron          TEXT,                                          -- five-field expression, NULL for a one-shot
    enabled       INTEGER NOT NULL DEFAULT 1,
    next_run_utc  INTEGER,                                       -- NULL when nothing is scheduled
    last_run_utc  INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE INDEX automations_due ON automations (enabled, next_run_utc);

CREATE TABLE sched_runs (
    id            TEXT    PRIMARY KEY,
    automation_id TEXT    NOT NULL REFERENCES automations (id) ON DELETE CASCADE,
    fire_at_utc   INTEGER NOT NULL,
    state         TEXT    NOT NULL,
    lease_owner   TEXT    NOT NULL,
    lease_until   INTEGER NOT NULL,
    started_at    INTEGER NOT NULL,
    finished_at   INTEGER,
    error         TEXT,
    UNIQUE (automation_id, fire_at_utc)
);

CREATE INDEX sched_runs_state ON sched_runs (state, lease_until);
