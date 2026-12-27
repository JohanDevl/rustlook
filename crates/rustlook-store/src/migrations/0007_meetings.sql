-- What a message is to a calendar: message, invitation, answer or cancellation. NULL for the
-- messages cached before: their body is fetched again the next time they open, and says it.
ALTER TABLE messages ADD COLUMN kind TEXT;
-- The meeting the message is about, as JSON, once it was opened: what shows offline.
ALTER TABLE messages ADD COLUMN meeting_json TEXT;
