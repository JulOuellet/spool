-- How full the conversation's context is, as Claude Code last counted it: the tokens in
-- it and the size of the window they have to fit in. Both null until it has counted.
ALTER TABLE chat_sessions ADD COLUMN context_tokens integer;

ALTER TABLE chat_sessions ADD COLUMN context_window integer;
