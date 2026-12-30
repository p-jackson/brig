ALTER TABLE repositories ADD COLUMN watched_paths TEXT NOT NULL DEFAULT '[]';
ALTER TABLE repositories ADD COLUMN default_watched_paths_off TEXT NOT NULL DEFAULT '[]';
