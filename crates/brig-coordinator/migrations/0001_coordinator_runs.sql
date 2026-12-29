CREATE TABLE coordinator_runs (
    id INTEGER PRIMARY KEY,
    started_at_ms INTEGER NOT NULL,
    last_alive_at_ms INTEGER NOT NULL
) STRICT;
