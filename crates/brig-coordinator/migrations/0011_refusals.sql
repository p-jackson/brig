CREATE TABLE refusals (
    worker_id INTEGER NOT NULL REFERENCES workers (id),
    kind TEXT NOT NULL,
    count INTEGER NOT NULL CHECK (count > 0),
    seen_count INTEGER NOT NULL DEFAULT 0 CHECK (seen_count BETWEEN 0 AND count),
    first_at_ms INTEGER NOT NULL,
    last_at_ms INTEGER NOT NULL,
    call TEXT,
    reason TEXT,
    task_id INTEGER REFERENCES tasks (id),
    field TEXT,
    PRIMARY KEY (worker_id, kind)
) STRICT, WITHOUT ROWID;
