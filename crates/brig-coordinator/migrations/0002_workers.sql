CREATE TABLE workers (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    repository_name TEXT,
    token_hash BLOB NOT NULL CHECK (length(token_hash) = 32),
    port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    brig_worker_version TEXT NOT NULL,
    kit_hash TEXT NOT NULL,
    confirmed_at_ms INTEGER
) STRICT;

CREATE UNIQUE INDEX workers_by_name ON workers (name);
CREATE UNIQUE INDEX workers_by_port ON workers (port);
