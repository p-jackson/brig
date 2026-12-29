CREATE TABLE board_sessions (
    id INTEGER PRIMARY KEY,
    secret_hash BLOB NOT NULL UNIQUE CHECK (length(secret_hash) = 32),
    started_at_ms INTEGER NOT NULL,
    last_used_at_ms INTEGER NOT NULL,
    ended_at_ms INTEGER
) STRICT;
