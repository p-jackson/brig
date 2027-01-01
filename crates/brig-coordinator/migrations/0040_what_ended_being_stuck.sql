ALTER TABLE stuck_reasons ADD COLUMN ended_by TEXT
    CHECK (ended_by IN ('worker', 'approval', 'send_back'));
