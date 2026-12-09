CREATE TABLE item_dependencies (
    item_id integer NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    depends_on_id integer NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, depends_on_id),
    CHECK (item_id != depends_on_id))
STRICT, WITHOUT ROWID;

CREATE INDEX item_dependencies_depends_on_id ON item_dependencies (depends_on_id);
