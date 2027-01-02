CREATE TABLE checked_bases (
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    base TEXT NOT NULL,
    was_found INTEGER NOT NULL CHECK (was_found IN (0, 1)),
    PRIMARY KEY (claim_id, base)
) STRICT;
