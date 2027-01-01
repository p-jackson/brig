CREATE TABLE alerts (
    id INTEGER PRIMARY KEY,
    worker_id INTEGER NOT NULL REFERENCES workers (id),
    kind TEXT NOT NULL,
    episode INTEGER NOT NULL,
    recorded_at_ms INTEGER NOT NULL
) STRICT;

CREATE INDEX alerts_by_worker_and_kind ON alerts (worker_id, kind);
