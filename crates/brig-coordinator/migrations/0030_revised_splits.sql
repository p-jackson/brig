ALTER TABLE changes ADD COLUMN built_as_lowest INTEGER NOT NULL DEFAULT 0;
ALTER TABLE changes ADD COLUMN dropped_by INTEGER REFERENCES moves (id);

UPDATE changes SET built_as_lowest = 1
WHERE head IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM changes AS below
                    WHERE below.claim_id = changes.claim_id
                        AND below.position < changes.position);
