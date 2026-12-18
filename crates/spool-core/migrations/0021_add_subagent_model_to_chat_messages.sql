-- On the row of a subagent's end: the model it ran on, as its agent named it. Null when
-- that was never known, and on the rows from before this column.
ALTER TABLE chat_messages
    ADD COLUMN subagent_model text;
