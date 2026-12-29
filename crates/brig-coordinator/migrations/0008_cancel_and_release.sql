ALTER TABLE tasks ADD COLUMN cancelled_at_ms INTEGER
    CHECK (cancelled_at_ms IS NULL OR completed_at_ms IS NULL);
ALTER TABLE tasks ADD COLUMN cancel_reason TEXT
    CHECK (cancel_reason IS NULL OR cancelled_at_ms IS NOT NULL);

ALTER TABLE claims ADD COLUMN lost_as TEXT
    CHECK (lost_as IS NULL OR ended_at_ms IS NOT NULL);

CREATE INDEX claims_by_worker ON claims (worker_id);
