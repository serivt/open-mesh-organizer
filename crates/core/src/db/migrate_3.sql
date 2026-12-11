-- Schema version 3: a guide image for each group, stored by the app (see images.rs).

ALTER TABLE model_groups ADD COLUMN image TEXT;
