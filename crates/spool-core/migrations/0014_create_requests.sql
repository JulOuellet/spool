-- A queue entry is a request: something a manager, or the user, needs from the user. It
-- replaces queue_entries, which held one row per queued item.
CREATE TABLE requests (
    id integer PRIMARY KEY,
    body text NOT NULL,
    raised_by text NOT NULL CHECK (raised_by IN ('user', 'root_manager', 'task_manager')),
    -- The task whose manager raised it.
    manager_task_id integer REFERENCES tasks (id) ON DELETE CASCADE,
    -- What it is about: a task, and possibly one of its items.
    task_id integer REFERENCES tasks (id) ON DELETE CASCADE,
    item_id integer REFERENCES items (id) ON DELETE SET NULL,
    -- Orders the queue; gaps are allowed.
    position integer NOT NULL,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK ((raised_by = 'task_manager') = (manager_task_id IS NOT NULL)))
STRICT;

-- What was queued becomes the user's own requests, in the same order. An item without a
-- task is no longer shown anywhere, so its request stands alone.
INSERT INTO requests (body, raised_by, task_id, item_id, position, created_at)
SELECT
    coalesce(nullif (trim(q.note), ''), i.title),
    'user',
    i.task_id,
    CASE WHEN i.task_id IS NOT NULL THEN i.id END,
    q.position,
    q.queued_at
FROM
    queue_entries q
    JOIN items i ON i.id = q.item_id
ORDER BY
    q.position,
    q.item_id;

DROP TABLE queue_entries;

-- Marks a user message that came through the queue: the user handled a request. Added as
-- a column because rebuilding chat_messages would delete every row of chat_images, which
-- references it with ON DELETE CASCADE.
ALTER TABLE chat_messages
    ADD COLUMN from_queue integer NOT NULL DEFAULT 0;
