ALTER TABLE workers ADD COLUMN name_freed_at_ms INTEGER
    CHECK (name_freed_at_ms IS NULL OR removed_at_ms IS NOT NULL);

UPDATE workers SET name_freed_at_ms = removed_at_ms;

DROP INDEX workers_by_name;

CREATE UNIQUE INDEX workers_by_name ON workers (name) WHERE name_freed_at_ms IS NULL;
