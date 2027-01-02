CREATE TABLE fetched_packs (
    id INTEGER PRIMARY KEY,
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    name TEXT NOT NULL,
    modified_at_ms INTEGER NOT NULL
) STRICT;

CREATE INDEX fetched_packs_by_claim ON fetched_packs (claim_id);
