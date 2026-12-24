-- Added to a v9 profile, and at the end of a new one (ADR-0026). Nothing of v9 is lost.
-- `name` stands in From. `copies` says whether Aether files sent mail over IMAP itself, or is NULL
-- while the user has not decided.
ALTER TABLE account ADD COLUMN name TEXT NOT NULL DEFAULT '';
ALTER TABLE account ADD COLUMN copies INTEGER CHECK(copies IN (0,1));
-- The copy in the Sent folder, which is due once somebody accepted the message.
ALTER TABLE submission ADD COLUMN copy TEXT NOT NULL DEFAULT 'none'
    CHECK(copy IN ('none','wanted','failed'));
ALTER TABLE submission ADD COLUMN copy_tries INTEGER NOT NULL DEFAULT 0;
-- What a reply needs of a message. v9 did not keep it.
CREATE TABLE origin (
    content INTEGER PRIMARY KEY REFERENCES content(id) ON DELETE CASCADE,
    id TEXT NOT NULL, refs TEXT NOT NULL,
    author TEXT NOT NULL, recipients TEXT NOT NULL, copied TEXT NOT NULL
) STRICT;
-- What the user writes, as it was typed. `submission` is set once it was sent. `gone` is when it can
-- be deleted, in seconds since 1970. No id is used again, so an old window cannot hit another draft.
CREATE TABLE draft (
    id INTEGER PRIMARY KEY AUTOINCREMENT, account BLOB NOT NULL,
    revision INTEGER NOT NULL, edited INTEGER NOT NULL, gone INTEGER,
    submission INTEGER REFERENCES submission(seq),
    recipients TEXT NOT NULL, copied TEXT NOT NULL, hidden TEXT NOT NULL,
    subject TEXT NOT NULL, body TEXT NOT NULL, answers TEXT NOT NULL, refs TEXT NOT NULL
) STRICT;
-- Complete once its chunks add up to `size`.
CREATE TABLE draft_file (
    id INTEGER PRIMARY KEY AUTOINCREMENT, draft INTEGER NOT NULL REFERENCES draft(id),
    name TEXT NOT NULL, kind TEXT NOT NULL, size INTEGER NOT NULL
) STRICT;
CREATE INDEX draft_files ON draft_file(draft);
CREATE TABLE draft_chunk (
    file INTEGER NOT NULL REFERENCES draft_file(id), start INTEGER NOT NULL, data BLOB NOT NULL,
    PRIMARY KEY(file,start)
) STRICT;
PRAGMA user_version=10;
