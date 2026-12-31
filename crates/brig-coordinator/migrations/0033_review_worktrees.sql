CREATE TABLE leftovers (
    id INTEGER PRIMARY KEY,
    kept_at_ms INTEGER NOT NULL
) STRICT;

CREATE TABLE review_worktrees (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks (id),
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    head TEXT,
    next_head TEXT,
    opened_at_ms INTEGER NOT NULL,
    leftover_id INTEGER UNIQUE REFERENCES leftovers (id),
    deleted_at_ms INTEGER
) STRICT;

CREATE UNIQUE INDEX review_worktrees_of_task ON review_worktrees (task_id)
    WHERE deleted_at_ms IS NULL;
