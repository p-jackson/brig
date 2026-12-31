ALTER TABLE claims ADD COLUMN fetched_bytes INTEGER NOT NULL DEFAULT 0;

ALTER TABLE watched_path_matches ADD COLUMN all_files TEXT NOT NULL DEFAULT '[]';
ALTER TABLE watched_path_matches ADD COLUMN all_matches INTEGER NOT NULL DEFAULT 0;
