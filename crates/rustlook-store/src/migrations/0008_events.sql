-- What is in the calendar, for the weeks that were looked at. Times are Unix milliseconds.
-- One line per occurrence of a recurring event. Nothing says that the server gives each
-- occurrence an id of its own, so `remote_id` is not unique here.
CREATE TABLE events (
    id         INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    remote_id  TEXT NOT NULL,
    start_at   INTEGER NOT NULL,
    end_at     INTEGER NOT NULL,
    -- The rest of the event, as JSON: nothing is looked up by it.
    event_json TEXT NOT NULL
);

CREATE INDEX events_by_time ON events (account_id, start_at);
CREATE INDEX events_by_remote_id ON events (account_id, remote_id);

-- Who attends an event and what it is about, as JSON, once it was opened.
CREATE TABLE event_details (
    account_id   INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    remote_id    TEXT NOT NULL,
    details_json TEXT NOT NULL,
    PRIMARY KEY (account_id, remote_id)
);

-- When each stretch of the calendar was read last: it tells a free week from an unknown one.
CREATE TABLE event_ranges (
    account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    start_at   INTEGER NOT NULL,
    end_at     INTEGER NOT NULL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, start_at, end_at)
);
