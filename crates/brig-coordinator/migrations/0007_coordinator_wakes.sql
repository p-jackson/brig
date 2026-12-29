CREATE TABLE coordinator_wakes (
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL REFERENCES coordinator_runs (id),
    woke_at_ms INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX coordinator_wakes_once ON coordinator_wakes (run_id, woke_at_ms);
