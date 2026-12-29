CREATE TABLE claims (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks (id),
    worker_id INTEGER NOT NULL REFERENCES workers (id),
    brig_worker_version TEXT NOT NULL,
    kit_hash TEXT NOT NULL,
    claimed_at_ms INTEGER NOT NULL,
    start_confirmed_at_ms INTEGER,
    ended_at_ms INTEGER
) STRICT;

CREATE UNIQUE INDEX claims_held_by_task ON claims (task_id) WHERE ended_at_ms IS NULL;
CREATE UNIQUE INDEX claims_held_by_worker ON claims (worker_id) WHERE ended_at_ms IS NULL;

ALTER TABLE workers ADD COLUMN last_check_in_at_ms INTEGER;
