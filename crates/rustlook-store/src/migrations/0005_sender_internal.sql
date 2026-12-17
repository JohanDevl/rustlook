-- Whether the sender is a member of the mailbox's own organization, as the server says
-- (a mailbox of the directory, not an outside address). Their remote pictures, such as
-- the pictures of a signature, load without asking, as in Outlook. 0 for the messages
-- cached before: the next sync of their folder sets it.
ALTER TABLE messages ADD COLUMN sender_internal INTEGER NOT NULL DEFAULT 0;
