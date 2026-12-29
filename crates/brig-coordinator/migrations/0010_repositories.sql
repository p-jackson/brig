CREATE TABLE repositories (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    kits TEXT NOT NULL,
    setup_script TEXT,
    github_token_command TEXT,
    github_owner TEXT,
    github_name TEXT,
    CHECK ((github_owner IS NULL) = (github_name IS NULL))
) STRICT;

CREATE UNIQUE INDEX repositories_by_name ON repositories (name);

ALTER TABLE workers ADD COLUMN repository_id INTEGER REFERENCES repositories (id);
ALTER TABLE workers DROP COLUMN repository_name;

CREATE INDEX workers_by_repository ON workers (repository_id);
