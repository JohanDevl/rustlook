-- Key/value settings of the cache itself (sync cursors and the like). Never a secret.
CREATE TABLE meta (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) WITHOUT ROWID;
