-- The model each manager runs on: the root manager's when task_id is null, else that task's.
CREATE TABLE manager_models (
    task_id integer REFERENCES tasks (id) ON DELETE CASCADE,
    -- What the user asked for, such as `opus`; null while Claude Code decides.
    chosen text,
    -- The full name of the model Claude Code last said it runs on.
    reported text)
STRICT;

-- One row per manager. A unique index on task_id alone would allow several rows for the
-- root manager, since nulls never equal each other; task ids start at 1, so 0 stands for it.
CREATE UNIQUE INDEX manager_models_manager ON manager_models (coalesce(task_id, 0));
