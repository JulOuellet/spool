-- Rebuilt for the 'peer' role: a message from another manager. from_task_id says which
-- task's manager said it; null on a peer message means the root manager.
CREATE TABLE chat_messages_new (
    id integer PRIMARY KEY,
    session_id text NOT NULL REFERENCES chat_sessions (id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('user', 'manager', 'tool', 'peer')),
    body text NOT NULL,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')),
    tool_name text,
    tool_input text,
    tool_use_id text,
    tool_output text,
    tool_failed integer NOT NULL DEFAULT 0,
    from_task_id integer REFERENCES tasks (id) ON DELETE SET NULL)
STRICT;

INSERT INTO chat_messages_new (id, session_id, role, body, created_at, tool_name, tool_input, tool_use_id, tool_output, tool_failed)
SELECT id, session_id, role, body, created_at, tool_name, tool_input, tool_use_id, tool_output, tool_failed
FROM chat_messages;

DROP TABLE chat_messages;

ALTER TABLE chat_messages_new RENAME TO chat_messages;

CREATE INDEX chat_messages_session_id ON chat_messages (session_id);

CREATE INDEX chat_messages_tool_use_id ON chat_messages (tool_use_id);
