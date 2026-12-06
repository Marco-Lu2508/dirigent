-- 0008_forge: forge accounts (P4, PI10). The token is never stored here (D3): it lives in SecretStore under scope
-- `forge:<id>`, name `token`. `tasks.source` holds the JSON ForgeSource of a task created from a forge item; NULL for
-- every other task, so rows written before this migration stay valid.

CREATE TABLE forge_accounts (
    id                      TEXT    PRIMARY KEY,
    kind                    TEXT    NOT NULL,
    base_url                TEXT    NOT NULL,
    allow_private_hosts     TEXT    NOT NULL,                  -- JSON array of exact host names
    allow_insecure_loopback INTEGER NOT NULL,
    max_pages               INTEGER NOT NULL,
    created_at_ms           INTEGER NOT NULL
);

ALTER TABLE tasks ADD COLUMN source TEXT;
