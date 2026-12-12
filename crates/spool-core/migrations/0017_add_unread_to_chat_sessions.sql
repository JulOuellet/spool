-- What the user has not seen yet in the conversation: that the manager finished a turn,
-- or that a turn failed. Null once seen. Only the mark of a scope's newest conversation
-- counts.
ALTER TABLE chat_sessions ADD COLUMN unread text CHECK (unread IN ('finished', 'failed'));
