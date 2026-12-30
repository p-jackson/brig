CREATE TABLE stuck_reasons (
    id INTEGER PRIMARY KEY,
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    text TEXT NOT NULL,
    said_at_ms INTEGER NOT NULL,
    ended_at_ms INTEGER
) STRICT;

CREATE INDEX stuck_reasons_by_claim ON stuck_reasons (claim_id);
