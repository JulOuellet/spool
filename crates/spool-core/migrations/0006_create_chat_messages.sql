CREATE TABLE chat_messages (
    id integer PRIMARY KEY,
    session_id text NOT NULL,
    role text NOT NULL CHECK (role IN ('user', 'manager', 'tool')),
    body text NOT NULL,
    created_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')))
STRICT;

CREATE INDEX chat_messages_session_id ON chat_messages (session_id);
