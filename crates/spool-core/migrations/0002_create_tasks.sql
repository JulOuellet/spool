CREATE TABLE tasks (
    id integer PRIMARY KEY,
    ref text UNIQUE,
    title text NOT NULL,
    link text,
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done', 'archived')),
    start_date text NOT NULL,
    due_date text,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')))
STRICT;
