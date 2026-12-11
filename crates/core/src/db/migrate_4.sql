-- Schema version 4: a group can have several guide images, in the order they were added.

CREATE TABLE group_images (
    group_id INTEGER NOT NULL REFERENCES model_groups(id) ON DELETE CASCADE,
    image    TEXT NOT NULL,     -- stored name, see images.rs
    position INTEGER NOT NULL,
    PRIMARY KEY (group_id, image)
) WITHOUT ROWID;

INSERT INTO group_images (group_id, image, position)
SELECT id, image, 0 FROM model_groups WHERE image IS NOT NULL;

ALTER TABLE model_groups DROP COLUMN image;
