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

CREATE INDEX comments_by_note ON comments (note_id, id);

CREATE TABLE replies (
    id INTEGER PRIMARY KEY,
    comment_id INTEGER NOT NULL REFERENCES comments(id) ON DELETE CASCADE,
    position INTEGER NOT NULL
);

-- Position order crosses comments and differs from ID order for note 11.
INSERT INTO replies (id, comment_id, position) VALUES
    (201, 101, 2),
    (202, 102, 1),
    (203, 104, 4),
    (204, 101, 3);

CREATE TABLE reviews (
    id INTEGER PRIMARY KEY,
    reviewable_id INTEGER NOT NULL,
    reviewable_type TEXT NOT NULL
);
CREATE INDEX reviews_by_parent ON reviews (reviewable_id, id);
INSERT INTO reviews VALUES
    (301, 11, 'note'),
    (302, 22, 'note'),
    (303, 11, 'note'),
    (304, 11, 'comment');

CREATE TABLE links (id INTEGER PRIMARY KEY);
INSERT INTO links VALUES (41), (42), (43);

CREATE TABLE link_note (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    link_id INTEGER NOT NULL REFERENCES links(id),
    caption TEXT NOT NULL
);
INSERT INTO link_note VALUES (11, 41, 'source'), (11, 42, 'follow-up'), (22, 42, 'reference');

CREATE TABLE linkables (
    linkable_id INTEGER NOT NULL,
    linkable_type TEXT NOT NULL,
    link_id INTEGER NOT NULL REFERENCES links(id)
);

-- Note 22 shares link 41 here, but bookmarks link 42 through link_note.
INSERT INTO linkables VALUES
    (11, 'note', 41),
    (11, 'note', 42),
    (22, 'note', 41),
    (33, 'note', 43),
    (11, 'comment', 43);

-- A second domain for writes, single-model relations, input directives and access checks.
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    password TEXT NOT NULL,
    remember_token TEXT NULL
);
INSERT INTO users (id, name, password) VALUES (1, 'Ada', 'x'), (2, 'Brian', 'x');

CREATE TABLE writers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, bio TEXT NULL);
INSERT INTO writers VALUES (1, 'Ada', 'Analyst'), (2, 'Brian', NULL), (3, 'Cleo', 'Poet');

CREATE TABLE profiles (id INTEGER PRIMARY KEY, writer_id INTEGER NULL, motto TEXT NULL);
INSERT INTO profiles VALUES (10, 1, 'Count on it'), (20, 2, NULL);

CREATE TABLE badges (id INTEGER PRIMARY KEY, profile_id INTEGER NULL, label TEXT NOT NULL);
INSERT INTO badges VALUES (500, 10, 'gold');

CREATE TABLE articles (
    id INTEGER PRIMARY KEY,
    writer_id INTEGER NULL,
    title TEXT NOT NULL,
    summary TEXT NULL,
    status TEXT NOT NULL DEFAULT 'draft'
);
INSERT INTO articles VALUES
    (100, 1, 'Engines', 'Gears', 'published'),
    (101, 1, 'Notes', NULL, 'draft'),
    (102, 2, 'Compilers', 'Passes', 'draft'),
    (103, NULL, 'Orphan', NULL, 'draft');

CREATE TABLE topics (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
INSERT INTO topics VALUES (1, 'math'), (2, 'history'), (3, 'poetry');

CREATE TABLE article_topic (
    article_id INTEGER NOT NULL,
    topic_id INTEGER NOT NULL,
    weight INTEGER NULL,
    UNIQUE (article_id, topic_id)
);
INSERT INTO article_topic VALUES (100, 1, 5), (100, 2, NULL), (102, 1, 1);

CREATE TABLE images (
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL,
    imageable_id INTEGER NULL,
    imageable_type TEXT NULL
);
INSERT INTO images VALUES
    (900, 'ada.png', 1, 'writer'),
    (901, 'engines.png', 100, 'article'),
    (902, 'loose.png', NULL, NULL);
