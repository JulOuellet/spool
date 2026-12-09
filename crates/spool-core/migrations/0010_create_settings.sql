-- One row per setting that has a value; a setting without a row is unset.
CREATE TABLE settings (
    key   text PRIMARY KEY CHECK (key IN ('default_task_dir')),
    value text NOT NULL
) STRICT;
