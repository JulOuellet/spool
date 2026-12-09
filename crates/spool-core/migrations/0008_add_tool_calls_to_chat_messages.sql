-- For 'tool' messages: which tool the manager used and its input, kept as JSON text so
-- that clients can show more than the one-line body (a diff for an edit, for example).
ALTER TABLE chat_messages ADD COLUMN tool_name text;

ALTER TABLE chat_messages ADD COLUMN tool_input text;
