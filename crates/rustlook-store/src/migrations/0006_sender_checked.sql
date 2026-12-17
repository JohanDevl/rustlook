-- When the message itself said whether its sender is a colleague. The message list of
-- Outlook Web calls every sender an outside address; only the message, fetched with its
-- body, tells. Once it did, a sync of the list leaves `sender_internal` alone. NULL for
-- the messages not opened since: their body is fetched again the next time they open.
ALTER TABLE messages ADD COLUMN sender_checked_at INTEGER;
