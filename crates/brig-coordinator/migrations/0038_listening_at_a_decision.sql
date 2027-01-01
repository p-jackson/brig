ALTER TABLE decisions ADD COLUMN was_listening INTEGER CHECK (was_listening IN (0, 1));
