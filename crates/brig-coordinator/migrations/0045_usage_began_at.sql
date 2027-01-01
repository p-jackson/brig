DROP INDEX usage_rows_by_time;
ALTER TABLE usage_rows
    ADD COLUMN began_at_ms INTEGER NOT NULL AS (requested_at_ms - duration_ms) VIRTUAL;
CREATE INDEX usage_rows_by_start ON usage_rows (worker_id, began_at_ms, requested_at_ms);
