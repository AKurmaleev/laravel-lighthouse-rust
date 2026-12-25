CREATE TABLE notes (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    label TEXT NULL,
    deleted_at TEXT NULL,
    tags TEXT NOT NULL
);

INSERT INTO notes (id, title, label, deleted_at, tags) VALUES
    (11, 'Active note eleven', NULL, NULL, '["rust", "php"]'),
    (22, 'Active note twenty-two', 'blue', NULL, '["php"]'),
    (33, 'Deleted note thirty-three', 'blue', '2025-03-01 09:00:00', '["rust"]'),
    (44, 'Control note forty-four', 'green', NULL, '[]'),
    (55, 'Deleted note fifty-five', NULL, '2025-03-03 11:15:00', '[]'),
    (66, 'Control note sixty-six', 'green', '2025-03-06 13:30:00', '["php"]');

CREATE TABLE comments (
    id INTEGER PRIMARY KEY,
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE
);

INSERT INTO comments (id, note_id) VALUES
    (101, 11),
    (102, 22),
    (103, 22),
    (104, 11);
