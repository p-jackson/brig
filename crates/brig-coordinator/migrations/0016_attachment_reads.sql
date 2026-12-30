CREATE TABLE attachment_reads (
    claim_id INTEGER NOT NULL REFERENCES claims (id),
    attachment_id INTEGER NOT NULL REFERENCES attachments (id),
    PRIMARY KEY (claim_id, attachment_id)
) STRICT, WITHOUT ROWID;
