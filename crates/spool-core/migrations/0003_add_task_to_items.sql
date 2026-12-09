ALTER TABLE items
    ADD COLUMN task_id integer REFERENCES tasks (id) ON DELETE CASCADE;

CREATE INDEX items_task_id ON items (task_id);
