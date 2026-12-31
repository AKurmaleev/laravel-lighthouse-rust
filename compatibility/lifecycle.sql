CREATE TABLE default_notes (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    label TEXT NULL DEFAULT 'sql-default',
    deleted_at TEXT NULL
);

INSERT INTO default_notes (id, title, label, deleted_at) VALUES
    (11, 'Existing target', 'existing-label', NULL),
    (22, 'Active sentinel', 'active-sentinel', NULL),
    (33, 'Deleted sentinel', 'deleted-sentinel', '2025-03-01 09:00:00');
