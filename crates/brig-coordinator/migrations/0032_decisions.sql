CREATE TABLE decisions (
    verdict_id INTEGER PRIMARY KEY REFERENCES moves (id),
    kind TEXT NOT NULL CHECK (kind IN ('send-back', 'reject')),
    door TEXT NOT NULL CHECK (door IN ('board', 'socket')),
    made_at_ms INTEGER NOT NULL,
    feedback_id INTEGER UNIQUE REFERENCES attachments (id),
    reason TEXT,
    CHECK ((kind = 'send-back') = (feedback_id IS NOT NULL))
) STRICT;

DROP VIEW claims_waiting_for_review;

CREATE VIEW claims_waiting_for_review AS
SELECT claims.id AS claim_id, claims.task_id, claims.worker_id, moves.id AS verdict_id
FROM claims JOIN moves ON moves.id =
    (SELECT max(id) FROM moves WHERE moves.claim_id = claims.id)
WHERE claims.ended_at_ms IS NULL
    AND moves.recommendation = 'review-first'
    AND moves.id NOT IN (SELECT verdict_id FROM decisions);

CREATE VIEW claims_sent_back AS
SELECT claims.id AS claim_id, decisions.feedback_id,
    decisions.verdict_id =
        (SELECT max(id) FROM moves WHERE moves.claim_id = claims.id) AS is_standing
FROM claims JOIN decisions ON decisions.verdict_id =
    (SELECT max(decisions.verdict_id) FROM decisions JOIN moves ON moves.id = decisions.verdict_id
     WHERE moves.claim_id = claims.id AND decisions.kind = 'send-back')
WHERE claims.ended_at_ms IS NULL;
