ALTER TABLE tasks ADD COLUMN dir text;

-- A conversation with a manager: the root manager when task_id is null, else that task's.
CREATE TABLE chat_sessions (
    id text PRIMARY KEY,
    task_id integer REFERENCES tasks (id) ON DELETE CASCADE,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')))
STRICT;

CREATE INDEX chat_sessions_task_id ON chat_sessions (task_id);

INSERT INTO chat_sessions (id, created_at)
SELECT session_id, min(created_at)
FROM chat_messages
GROUP BY session_id
ORDER BY min(id);

-- Rebuilt so that messages belong to a session and go when it goes.
CREATE TABLE chat_messages_new (
    id integer PRIMARY KEY,
    session_id text NOT NULL REFERENCES chat_sessions (id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('user', 'manager', 'tool')),
    body text NOT NULL,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')))
STRICT;

INSERT INTO chat_messages_new SELECT id, session_id, role, body, created_at FROM chat_messages;

DROP TABLE chat_messages;

ALTER TABLE chat_messages_new RENAME TO chat_messages;

CREATE INDEX chat_messages_session_id ON chat_messages (session_id);
