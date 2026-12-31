ALTER TABLE moves ADD COLUMN round INTEGER;
ALTER TABLE moves ADD COLUMN checks_result TEXT;
ALTER TABLE moves ADD COLUMN reviewed_fingerprint TEXT;
ALTER TABLE moves ADD COLUMN reviewed_values TEXT;

CREATE TABLE reviews (
    move_id INTEGER NOT NULL REFERENCES moves (id),
    reviewer TEXT NOT NULL,
    result TEXT NOT NULL,
    attachment_id INTEGER NOT NULL REFERENCES attachments (id),
    PRIMARY KEY (move_id, reviewer)
) STRICT, WITHOUT ROWID;
