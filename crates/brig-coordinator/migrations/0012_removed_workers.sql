ALTER TABLE workers ADD COLUMN removed_at_ms INTEGER;

DROP INDEX workers_by_name;
DROP INDEX workers_by_port;

CREATE UNIQUE INDEX workers_by_name ON workers (name) WHERE removed_at_ms IS NULL;
CREATE UNIQUE INDEX workers_by_port ON workers (port) WHERE removed_at_ms IS NULL;
