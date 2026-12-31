ALTER TABLE moves ADD COLUMN recommendation TEXT;
ALTER TABLE moves ADD COLUMN verdict_changes TEXT;
ALTER TABLE moves ADD COLUMN causes TEXT;

CREATE VIEW claims_waiting_for_review AS
SELECT claims.id AS claim_id, claims.task_id, claims.worker_id
FROM claims
WHERE claims.ended_at_ms IS NULL
    AND (SELECT recommendation FROM moves WHERE moves.claim_id = claims.id
         ORDER BY moves.id DESC LIMIT 1) = 'review-first';
