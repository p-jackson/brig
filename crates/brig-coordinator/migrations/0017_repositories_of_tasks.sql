ALTER TABLE tasks ADD COLUMN repository_id INTEGER REFERENCES repositories (id)
    CHECK (kind = 'report' OR repository_id IS NOT NULL);

CREATE INDEX tasks_by_repository ON tasks (repository_id);
