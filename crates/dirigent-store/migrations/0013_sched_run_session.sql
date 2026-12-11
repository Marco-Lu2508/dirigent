-- 0013_sched_run_session: the agent session a automation fire ran in, so the run history can link to the
-- transcript and the global halt can see (and stop) running fires through list_active_runs.
ALTER TABLE sched_runs ADD COLUMN session_id TEXT;
