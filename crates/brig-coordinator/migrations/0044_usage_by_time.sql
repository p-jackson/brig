CREATE INDEX usage_rows_by_time ON usage_rows (worker_id, requested_at_ms);
CREATE INDEX claims_by_task ON claims (task_id);
