CREATE TABLE changes (
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    key TEXT NOT NULL,
    position INTEGER NOT NULL,
    declared TEXT NOT NULL,
    PRIMARY KEY (claim_id, key)
) STRICT, WITHOUT ROWID;

CREATE TABLE declarations (
    id INTEGER PRIMARY KEY,
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    change_key TEXT NOT NULL,
    added TEXT NOT NULL,
    accepted_at_ms INTEGER NOT NULL
) STRICT;

CREATE INDEX declarations_by_claim ON declarations (claim_id);

ALTER TABLE moves ADD COLUMN planned_changes TEXT;

ALTER TABLE attachments ADD COLUMN change_key TEXT;

DROP INDEX attachments_once_per_claim;
CREATE UNIQUE INDEX attachments_once_per_claim
    ON attachments (claim_id, label, text_hash, coalesce(change_key, ''));
