ALTER TABLE moves ADD COLUMN branch TEXT;

ALTER TABLE claims ADD COLUMN has_fetched INTEGER NOT NULL DEFAULT 0;

CREATE TABLE kept_commits (
    move_id INTEGER PRIMARY KEY REFERENCES moves (id),
    leftover_id INTEGER NOT NULL UNIQUE REFERENCES leftovers (id),
    deleted_at_ms INTEGER
) STRICT;
