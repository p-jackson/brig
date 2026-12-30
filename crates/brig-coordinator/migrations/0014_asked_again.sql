ALTER TABLE claims ADD COLUMN asked_again_at_ms INTEGER
    CHECK (asked_again_at_ms IS NULL OR lost_as IS NOT NULL);
