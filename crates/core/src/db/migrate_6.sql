-- Schema version 6: programs the user picked to open models with (slicers and such).

CREATE TABLE apps (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE   -- an .app bundle on macOS, an executable elsewhere
);
