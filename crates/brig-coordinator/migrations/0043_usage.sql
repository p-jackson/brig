CREATE TABLE usage_rows (
    id INTEGER PRIMARY KEY,
    worker_id INTEGER NOT NULL REFERENCES workers (id),
    requested_at_ms INTEGER NOT NULL,
    arrived_at_ms INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    model TEXT NOT NULL,
    effort TEXT,
    speed TEXT NOT NULL,
    source TEXT NOT NULL,
    skill_name TEXT,
    agent_name TEXT,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cache_write_tokens INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    estimate_usd_micros INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX usage_rows_by_request ON usage_rows (worker_id, request_id);
CREATE INDEX usage_rows_by_arrival ON usage_rows (worker_id, arrived_at_ms);

CREATE TABLE dropped_usage (
    worker_id INTEGER NOT NULL REFERENCES workers (id),
    failed TEXT NOT NULL,
    count INTEGER NOT NULL CHECK (count > 0),
    first_at_ms INTEGER NOT NULL,
    last_at_ms INTEGER NOT NULL,
    PRIMARY KEY (worker_id, failed)
) STRICT, WITHOUT ROWID;
