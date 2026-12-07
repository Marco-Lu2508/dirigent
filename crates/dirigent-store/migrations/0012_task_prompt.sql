-- 0012_task_prompt: the task prompt survives a restart (P3, CO9). `TaskService::create` stores the instruction text so
-- that `run` can start a task after the server restarted. The column is bounded by the store on insert (32 KiB); rows
-- made before this migration, and tasks made from a forge item, hold the empty string and cannot be run. The audit log
-- never holds the prompt.

ALTER TABLE tasks ADD COLUMN prompt TEXT NOT NULL DEFAULT '';
