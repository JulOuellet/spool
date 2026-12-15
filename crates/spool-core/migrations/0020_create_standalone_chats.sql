-- A chat that belongs to no task: Claude Code running in a folder the user chose.
CREATE TABLE standalone_chats (
    id integer PRIMARY KEY,
    name text NOT NULL,
    -- The folder its Claude Code runs in, an absolute path.
    dir text NOT NULL,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')),
    -- Set while the chat is closed: kept, but not shown and running nothing.
    closed_at text)
STRICT;

-- Whose conversation: a standalone chat's when standalone_id is set, a task's manager's
-- when task_id is, the root manager's when neither is.
ALTER TABLE chat_sessions
    ADD COLUMN standalone_id integer REFERENCES standalone_chats (id) ON DELETE CASCADE
    CHECK (standalone_id IS NULL OR task_id IS NULL);

CREATE INDEX chat_sessions_standalone_id ON chat_sessions (standalone_id);

ALTER TABLE manager_models
    ADD COLUMN standalone_id integer REFERENCES standalone_chats (id) ON DELETE CASCADE
    CHECK (standalone_id IS NULL OR task_id IS NULL);

-- One row per chat. The index on task_id alone would take a standalone chat's row for the
-- root manager's. Ids start at 1, so 0 stands for "not this kind".
DROP INDEX manager_models_manager;

CREATE UNIQUE INDEX manager_models_manager ON manager_models (coalesce(task_id, 0), coalesce(standalone_id, 0));

-- Rebuilt for the 'standalone_chat' raiser, which a CHECK cannot be altered to allow.
-- Nothing references requests, so dropping the old table deletes nothing else.
CREATE TABLE requests_new (
    id integer PRIMARY KEY,
    body text NOT NULL,
    raised_by text NOT NULL CHECK (raised_by IN ('user', 'root_manager', 'task_manager', 'standalone_chat')),
    -- The task whose manager raised it.
    manager_task_id integer REFERENCES tasks (id) ON DELETE CASCADE,
    -- The standalone chat that raised it.
    standalone_id integer REFERENCES standalone_chats (id) ON DELETE CASCADE,
    -- What it is about: a task, and possibly one of its items.
    task_id integer REFERENCES tasks (id) ON DELETE CASCADE,
    item_id integer REFERENCES items (id) ON DELETE SET NULL,
    -- Orders the queue; gaps are allowed.
    position integer NOT NULL,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK ((raised_by = 'task_manager') = (manager_task_id IS NOT NULL)),
    CHECK ((raised_by = 'standalone_chat') = (standalone_id IS NOT NULL)))
STRICT;

INSERT INTO requests_new (id, body, raised_by, manager_task_id, task_id, item_id, position, created_at)
SELECT id, body, raised_by, manager_task_id, task_id, item_id, position, created_at
FROM requests;

DROP TABLE requests;

ALTER TABLE requests_new RENAME TO requests;
