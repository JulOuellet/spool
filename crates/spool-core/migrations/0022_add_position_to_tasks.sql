-- The user's own order of the tasks, counted from 1. Existing tasks keep the order they
-- were listed in: by id.
ALTER TABLE tasks
    ADD COLUMN position integer NOT NULL DEFAULT 0;

UPDATE
    tasks
SET
    position = (
        SELECT
            count(*)
        FROM
            tasks earlier
        WHERE
            earlier.id <= tasks.id);
