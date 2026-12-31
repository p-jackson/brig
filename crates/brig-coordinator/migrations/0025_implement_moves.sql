ALTER TABLE moves ADD COLUMN change_key TEXT;
ALTER TABLE moves ADD COLUMN base TEXT;
ALTER TABLE moves ADD COLUMN head TEXT;

ALTER TABLE changes ADD COLUMN base TEXT;
ALTER TABLE changes ADD COLUMN head TEXT;
ALTER TABLE changes ADD COLUMN fingerprint TEXT;

CREATE TABLE watched_path_matches (
    id INTEGER PRIMARY KEY,
    claim_id INTEGER NOT NULL,
    change_key TEXT NOT NULL,
    pattern TEXT NOT NULL,
    label TEXT NOT NULL,
    files TEXT NOT NULL,
    matches INTEGER NOT NULL,
    move_id INTEGER NOT NULL REFERENCES moves (id),
    FOREIGN KEY (claim_id, change_key) REFERENCES changes (claim_id, key)
) STRICT;

CREATE UNIQUE INDEX watched_path_matches_once_per_change
    ON watched_path_matches (claim_id, change_key, pattern);
CREATE INDEX watched_path_matches_by_move ON watched_path_matches (move_id);

ALTER TABLE claims ADD COLUMN tidied_at_ms INTEGER;
