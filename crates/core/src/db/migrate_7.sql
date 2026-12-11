-- Schema version 7: models inside archives. `rel_path` runs through the archive
-- ('pack.zip/inner/model.stl') and `entry` is the part inside it ('inner/model.stl').

ALTER TABLE files ADD COLUMN entry TEXT;
