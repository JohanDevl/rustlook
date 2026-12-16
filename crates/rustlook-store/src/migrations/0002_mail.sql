-- Accounts, folders, messages, attachments, full-text index and the outbox of local actions.
-- Times are Unix milliseconds (UTC). Nothing here is ever a credential.

CREATE TABLE accounts (
    id            INTEGER PRIMARY KEY,
    address       TEXT NOT NULL UNIQUE,
    display_name  TEXT NOT NULL DEFAULT '',
    session_state TEXT NOT NULL DEFAULT 'signed_out',
    created_at    INTEGER NOT NULL
);

CREATE TABLE folders (
    id               INTEGER PRIMARY KEY,
    account_id       INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    remote_id        TEXT NOT NULL,
    parent_remote_id TEXT,
    name             TEXT NOT NULL,
    -- inbox, sent, drafts, archive, deleted, junk or custom
    kind             TEXT NOT NULL DEFAULT 'custom',
    total_count      INTEGER NOT NULL DEFAULT 0,
    unread_count     INTEGER NOT NULL DEFAULT 0,
    -- The order the server lists the folders in.
    position         INTEGER NOT NULL DEFAULT 0,
    sync_cursor      TEXT,
    synced_at        INTEGER,
    UNIQUE (account_id, remote_id)
);

CREATE TABLE messages (
    id              INTEGER PRIMARY KEY,
    account_id      INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    folder_id       INTEGER NOT NULL REFERENCES folders (id) ON DELETE CASCADE,
    remote_id       TEXT NOT NULL,
    conversation_id TEXT,
    sender_name     TEXT NOT NULL DEFAULT '',
    sender_address  TEXT NOT NULL DEFAULT '',
    -- JSON arrays of {"name", "address"}
    to_json         TEXT NOT NULL DEFAULT '[]',
    cc_json         TEXT NOT NULL DEFAULT '[]',
    bcc_json        TEXT NOT NULL DEFAULT '[]',
    subject         TEXT NOT NULL DEFAULT '',
    preview         TEXT NOT NULL DEFAULT '',
    received_at     INTEGER,
    sent_at         INTEGER,
    is_read         INTEGER NOT NULL DEFAULT 0,
    is_flagged      INTEGER NOT NULL DEFAULT 0,
    is_draft        INTEGER NOT NULL DEFAULT 0,
    -- low, normal or high
    importance      TEXT NOT NULL DEFAULT 'normal',
    -- JSON array of category names
    categories_json TEXT NOT NULL DEFAULT '[]',
    has_attachments INTEGER NOT NULL DEFAULT 0,
    size            INTEGER NOT NULL DEFAULT 0,
    -- What the server uses to tell that the message changed.
    change_key      TEXT,
    -- Loaded when the message is opened; body_text is derived from it for the search.
    body_html       TEXT,
    body_text       TEXT,
    body_fetched_at INTEGER,
    UNIQUE (account_id, remote_id)
);

CREATE INDEX messages_by_folder ON messages (folder_id, received_at DESC, id DESC);
CREATE INDEX messages_by_conversation ON messages (account_id, conversation_id);

CREATE TABLE attachments (
    id         INTEGER PRIMARY KEY,
    message_id INTEGER NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    remote_id  TEXT NOT NULL,
    name       TEXT NOT NULL DEFAULT '',
    mime_type  TEXT NOT NULL DEFAULT '',
    size       INTEGER NOT NULL DEFAULT 0,
    is_inline  INTEGER NOT NULL DEFAULT 0,
    -- The `cid:` an inline picture is referenced by in the body.
    content_id TEXT,
    -- Where the downloaded file is cached, if it is.
    local_path TEXT,
    UNIQUE (message_id, remote_id)
);

-- rowid is messages.id. The store keeps it in step with the messages.
CREATE VIRTUAL TABLE messages_fts USING fts5 (
    subject,
    sender,
    recipients,
    body,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- Local actions waiting to be sent to the server (mark read, move, delete, send...).
CREATE TABLE outbox (
    id              INTEGER PRIMARY KEY,
    account_id      INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    kind            TEXT NOT NULL,
    -- The arguments of the action and what is needed to undo it locally.
    payload_json    TEXT NOT NULL,
    -- pending, in_flight or failed
    state           TEXT NOT NULL DEFAULT 'pending',
    attempts        INTEGER NOT NULL DEFAULT 0,
    last_error      TEXT,
    created_at      INTEGER NOT NULL,
    next_attempt_at INTEGER
);

CREATE INDEX outbox_by_account ON outbox (account_id, id);
