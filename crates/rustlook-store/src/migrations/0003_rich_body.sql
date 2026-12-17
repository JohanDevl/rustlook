-- The body of a message as its sender styled it: colours, fonts, layout, still without
-- anything that runs or loads. `body_html` stays the plain version the native rendering,
-- the search text and the quotes are made from. NULL for bodies cached before this column:
-- they are fetched again the next time their message is opened.
ALTER TABLE messages ADD COLUMN body_rich TEXT;
