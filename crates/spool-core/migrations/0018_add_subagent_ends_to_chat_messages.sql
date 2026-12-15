-- A subagent of the manager ended: a 'peer' row whose subagent_end says how, with the
-- subagent's report as its body. Told by columns, as from_queue is, because a new value
-- in the role CHECK would need chat_messages rebuilt, which deletes every row of
-- chat_images.
ALTER TABLE chat_messages
    ADD COLUMN subagent_end text CHECK (subagent_end IN ('finished', 'failed', 'stopped'));

-- The agent's id for the subagent: on the row of its end, and on the 'tool' row of the
-- call that started it.
ALTER TABLE chat_messages
    ADD COLUMN subagent_id text;

ALTER TABLE chat_messages
    ADD COLUMN subagent_description text;

-- The item the subagent worked on, when that was known.
ALTER TABLE chat_messages
    ADD COLUMN subagent_item_id integer REFERENCES items (id) ON DELETE SET NULL;

-- Marks the first thing the manager said or did in a turn its agent started by itself,
-- which no message of anyone's comes before.
ALTER TABLE chat_messages
    ADD COLUMN starts_turn integer NOT NULL DEFAULT 0;
