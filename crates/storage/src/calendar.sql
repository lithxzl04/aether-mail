-- Added to a v10 profile, and at the end of a new one (ADR-0034). Nothing of v10 is touched.
-- A calendar that is read from a secret `link`. Whoever has the link can read all of it. `zones` are
-- the time zones that the calendar itself describes. `checked` is when all of it was last here, in
-- seconds since 1970. No id is used again, so what is late cannot reach another calendar.
CREATE TABLE calendar (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE, link TEXT NOT NULL,
    zones BLOB NOT NULL DEFAULT x'', checked INTEGER
) STRICT;
-- An event with its changed dates, byte for byte as the server sent it. Two versions with the same
-- `mark` differ in nothing that matters. After `ends`, in seconds since 1970, it has no date any
-- more. NULL if it never ends or if that is not known.
CREATE TABLE event (
    id INTEGER PRIMARY KEY,
    calendar INTEGER NOT NULL REFERENCES calendar(id) ON DELETE CASCADE, uid TEXT NOT NULL,
    mark INTEGER NOT NULL, ends INTEGER, raw BLOB NOT NULL,
    UNIQUE(calendar,uid)
) STRICT;
-- Most events are over and are not read again.
CREATE INDEX event_ends ON event(ends);
PRAGMA user_version=11;
