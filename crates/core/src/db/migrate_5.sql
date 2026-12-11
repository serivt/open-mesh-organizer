-- Schema version 5: favorite models.

ALTER TABLE files ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;

CREATE INDEX files_favorite ON files(id) WHERE favorite;
