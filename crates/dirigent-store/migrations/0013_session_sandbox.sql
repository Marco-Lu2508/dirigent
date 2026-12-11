-- Persisted sandbox choice per session (NULL = follow sandbox.mode at start, 0 = host, 1 = container).
-- Resume and fork re-apply this stored choice instead of losing it.
ALTER TABLE sessions ADD COLUMN sandbox INTEGER;
