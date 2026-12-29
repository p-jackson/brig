CREATE TABLE tasks (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects (id),
    kind TEXT NOT NULL CHECK (kind IN ('pull-request', 'report')),
    title TEXT NOT NULL,
    description TEXT,
    ticket TEXT,
    is_part_of_ticket INTEGER NOT NULL CHECK (is_part_of_ticket IN (0, 1)),
    minimum_risk TEXT CHECK (minimum_risk IN ('low', 'medium', 'high')),
    priority TEXT NOT NULL CHECK (priority IN ('low', 'normal', 'high')),
    completed_at_ms INTEGER,
    CHECK (description IS NOT NULL OR ticket IS NOT NULL),
    CHECK (ticket IS NOT NULL OR NOT is_part_of_ticket)
) STRICT;

CREATE INDEX tasks_by_project ON tasks (project_id);

CREATE TABLE task_dependencies (
    task_id INTEGER NOT NULL REFERENCES tasks (id),
    dependency_id INTEGER NOT NULL REFERENCES tasks (id),
    PRIMARY KEY (task_id, dependency_id)
) STRICT, WITHOUT ROWID;

ALTER TABLE host_side_changes ADD COLUMN task_id INTEGER REFERENCES tasks (id);

CREATE INDEX host_side_changes_by_task ON host_side_changes (task_id);
