-- 0011_push: Web Push subscriptions (P3, CS12). One row per browser push endpoint. The endpoint is unique, so a browser
-- that subscribes twice keeps one row. Keys are the subscriber's public key and auth secret, both base64url.

CREATE TABLE push_subscriptions (
    id            TEXT    PRIMARY KEY,
    endpoint      TEXT    NOT NULL UNIQUE,
    p256dh        TEXT    NOT NULL,
    auth          TEXT    NOT NULL,
    created_at_ms INTEGER NOT NULL
);
