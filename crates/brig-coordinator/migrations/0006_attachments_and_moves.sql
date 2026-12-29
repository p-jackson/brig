CREATE TABLE attachments (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks (id),
    claim_id INTEGER REFERENCES claims (id),
    label TEXT NOT NULL,
    text_hash BLOB NOT NULL CHECK (length(text_hash) = 32),
    added_at_ms INTEGER NOT NULL,
    text TEXT NOT NULL
) STRICT;

CREATE INDEX attachments_by_task ON attachments (task_id);
CREATE UNIQUE INDEX attachments_once_per_claim ON attachments (claim_id, label, text_hash);

CREATE TABLE moves (
    id INTEGER PRIMARY KEY,
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    kind TEXT NOT NULL,
    accepted_at_ms INTEGER NOT NULL
) STRICT;

CREATE INDEX moves_by_claim ON moves (claim_id);

CREATE TABLE move_attachments (
    attachment_id INTEGER PRIMARY KEY REFERENCES attachments (id),
    move_id INTEGER NOT NULL REFERENCES moves (id)
) STRICT;

CREATE INDEX move_attachments_by_move ON move_attachments (move_id);
