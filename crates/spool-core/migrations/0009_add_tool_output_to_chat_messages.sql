-- For 'tool' messages: Claude Code's id for the tool call, by which its result is
-- matched to it, and that result once it has arrived.
ALTER TABLE chat_messages ADD COLUMN tool_use_id text;

ALTER TABLE chat_messages ADD COLUMN tool_output text;

ALTER TABLE chat_messages ADD COLUMN tool_failed integer NOT NULL DEFAULT 0;

CREATE INDEX chat_messages_tool_use_id ON chat_messages (tool_use_id);
