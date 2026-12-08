CREATE TABLE items (
    id integer PRIMARY KEY,
    title text NOT NULL,
    status text NOT NULL DEFAULT 'todo' CHECK (status IN ('todo', 'in_progress', 'blocked', 'done')),
    queue_pos integer NOT NULL,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')))
STRICT;

CREATE INDEX items_queue_pos ON items (queue_pos);
