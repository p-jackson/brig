DROP INDEX attachments_once_per_claim;
CREATE INDEX attachments_by_text ON attachments (claim_id, label, text_hash);
