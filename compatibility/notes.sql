CREATE TABLE notes (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    deleted_at TEXT NULL
);

INSERT INTO notes (id, title, deleted_at) VALUES
    (11, 'Active note eleven', NULL),
    (22, 'Active note twenty-two', NULL),
    (33, 'Deleted note thirty-three', '2025-03-01 09:00:00'),
    (44, 'Control note forty-four', NULL),
    (55, 'Deleted note fifty-five', '2025-03-03 11:15:00'),
    (66, 'Control note sixty-six', '2025-03-06 13:30:00');
