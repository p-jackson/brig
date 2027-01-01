CREATE VIEW dropped_approvals AS
SELECT decisions.verdict_id, moves.claim_id, moves.accepted_at_ms AS dropped_at_ms
FROM decisions JOIN moves ON moves.id =
    (SELECT min(later.id)
     FROM moves AS verdicts JOIN moves AS later ON later.claim_id = verdicts.claim_id
     WHERE verdicts.id = decisions.verdict_id AND later.id > verdicts.id)
WHERE decisions.kind = 'approve' AND moves.kind <> 'opened';
