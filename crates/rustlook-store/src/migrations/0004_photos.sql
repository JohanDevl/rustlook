-- The photos of people, as Outlook Web shows them next to a name, by lower-case address.
-- `data` is NULL for someone known to have no photo, so that they are not asked for again
-- every time their name is drawn. `fetched_at` (Unix seconds) says when to ask again.
CREATE TABLE photos (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    address    TEXT NOT NULL,
    data       BLOB,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, address)
);
