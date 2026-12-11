-- Schema version 2: groups of models that belong together, such as the parts of one
-- print. A model is in at most one group.

CREATE TABLE model_groups (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL
);

ALTER TABLE files ADD COLUMN group_id INTEGER REFERENCES model_groups(id) ON DELETE SET NULL;
CREATE INDEX files_group ON files(group_id);

-- Group names are searchable: rebuild the full-text table with a column for them.
DROP TABLE search;
CREATE VIRTUAL TABLE search USING fts5(
    name, dir, tags, grp,
    content = '', contentless_delete = 1, tokenize = 'trigram'
);
INSERT INTO search (rowid, name, dir, tags, grp)
SELECT f.id, f.name, f.dir,
       coalesce((SELECT group_concat(t.name, ' ') FROM file_tags ft
                 JOIN tags t ON t.id = ft.tag_id WHERE ft.file_id = f.id), ''),
       ''
FROM files f WHERE f.status != 3;
