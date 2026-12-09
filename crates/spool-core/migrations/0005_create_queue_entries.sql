CREATE TABLE queue_entries (
    item_id integer PRIMARY KEY REFERENCES items (id) ON DELETE CASCADE,
    position integer NOT NULL,
    note text,
    queued_at text NOT NULL DEFAULT (strftime ('%Y-%m-%dT%H:%M:%fZ', 'now')))
STRICT;

CREATE INDEX queue_entries_position ON queue_entries (position);

INSERT INTO queue_entries (item_id, position)
SELECT
    id,
    row_number() OVER (ORDER BY queue_pos, id)
FROM
    items
WHERE
    status != 'done';

DROP INDEX items_queue_pos;

ALTER TABLE items
    DROP COLUMN queue_pos;
