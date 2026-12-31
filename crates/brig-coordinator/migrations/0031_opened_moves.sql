CREATE TABLE pull_requests (
    move_id INTEGER NOT NULL REFERENCES moves (id),
    change_key TEXT NOT NULL,
    url TEXT NOT NULL,
    branch TEXT NOT NULL,
    head TEXT NOT NULL,
    PRIMARY KEY (move_id, change_key)
) STRICT, WITHOUT ROWID;
