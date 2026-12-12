-- The limits of the user's Claude plan as Claude Code last reported them. They belong to
-- the account, so there is one set for the whole board.
CREATE TABLE plan_limits (
    id integer PRIMARY KEY,
    -- Claude Code's name for the limit, such as `five_hour`. The plan decides which exist.
    name text NOT NULL UNIQUE,
    -- Percent of the limit used; null when Claude Code named the limit without a figure.
    used real,
    resets_at text,
    reached integer NOT NULL CHECK (reached IN (0, 1)),
    read_at text NOT NULL)
STRICT;
