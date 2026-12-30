CREATE TABLE follow_up_marks (
    attachment_id INTEGER PRIMARY KEY REFERENCES attachments (id),
    became_task_id INTEGER REFERENCES tasks (id)
) STRICT;
