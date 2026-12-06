-- 0007_usage: daily usage aggregate (P4, USE-01, PI21). One row per (day, project, agent, model, session). The upsert
-- replaces the row for its key, so a re-import never double counts. Every number is an INTEGER; there is no float
-- column. `day` is YYYY-MM-DD in the local time zone of the record's timestamp (Q4 open).

CREATE TABLE usage_daily (
    day            TEXT    NOT NULL,
    project        TEXT    NOT NULL,
    agent          TEXT    NOT NULL,
    model          TEXT    NOT NULL,
    session        TEXT    NOT NULL,
    input          INTEGER NOT NULL,
    output         INTEGER NOT NULL,
    cache_read     INTEGER NOT NULL,
    cache_write    INTEGER NOT NULL,
    sessions_turns INTEGER NOT NULL,
    PRIMARY KEY (day, project, agent, model, session)
);
