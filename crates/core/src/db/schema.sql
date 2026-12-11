-- Schema version 1. Later changes go in new migration steps, never here.

CREATE TABLE roots (
    id       INTEGER PRIMARY KEY,
    path     TEXT NOT NULL UNIQUE,
    added_at INTEGER NOT NULL
);

-- One row per file on disk. A row survives as 'missing' (status 3) so that a
-- file moved outside the app can be matched back by hash, keeping its tags.
CREATE TABLE files (
    id            INTEGER PRIMARY KEY,
    root_id       INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    rel_path      TEXT NOT NULL,     -- '/'-separated, relative to the root
    dir           TEXT NOT NULL,     -- parent of rel_path, '' at the root
    name          TEXT NOT NULL,
    format        INTEGER NOT NULL,  -- 1 STL, 2 3MF
    size          INTEGER NOT NULL,
    mtime_ns      INTEGER NOT NULL,
    hash          BLOB,              -- BLAKE3; NULL until processed
    status        INTEGER NOT NULL,  -- 0 pending, 1 ok, 2 error, 3 missing
    error         TEXT,
    missing_since INTEGER,
    UNIQUE (root_id, rel_path)
);
CREATE INDEX files_hash ON files(hash);
CREATE INDEX files_dir ON files(root_id, dir);
CREATE INDEX files_name ON files(name COLLATE NOCASE);

-- Derived from content, so identical files share a row.
CREATE TABLE meshes (
    hash      BLOB PRIMARY KEY,
    triangles INTEGER NOT NULL,
    size_x    REAL NOT NULL,         -- millimetres
    size_y    REAL NOT NULL,
    size_z    REAL NOT NULL,
    thumb     INTEGER NOT NULL,      -- 1 rendered, 2 embedded, 3 failed
    thumb_ver INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE tags (
    id    INTEGER PRIMARY KEY,
    name  TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color TEXT
);

CREATE TABLE file_tags (
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (file_id, tag_id)
) WITHOUT ROWID;

-- rowid = files.id; kept in sync by application code for present files only.
CREATE VIRTUAL TABLE search USING fts5(
    name, dir, tags,
    content = '', contentless_delete = 1, tokenize = 'trigram'
);
