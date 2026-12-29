CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
) STRICT;

CREATE TABLE host_side_changes (
    id INTEGER PRIMARY KEY,
    at_ms INTEGER NOT NULL,
    door TEXT NOT NULL CHECK (door IN ('board', 'socket')),
    change TEXT NOT NULL
) STRICT;
