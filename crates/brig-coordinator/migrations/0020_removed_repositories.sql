ALTER TABLE repositories ADD COLUMN removed_at_ms INTEGER;

DROP INDEX repositories_by_name;

CREATE UNIQUE INDEX repositories_by_name ON repositories (name) WHERE removed_at_ms IS NULL;
