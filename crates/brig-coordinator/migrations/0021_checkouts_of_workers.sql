ALTER TABLE workers ADD COLUMN checkout TEXT;

UPDATE workers SET checkout = (SELECT path FROM repositories WHERE id = workers.repository_id);
