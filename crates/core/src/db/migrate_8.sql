-- Schema version 8: guide images for single models, like those of groups.

CREATE TABLE file_images (
    file_id  INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    image    TEXT NOT NULL,     -- stored name, see images.rs
    position INTEGER NOT NULL,
    PRIMARY KEY (file_id, image)
) WITHOUT ROWID;
