-- What a server can send again. Used for a new profile and by the migration to v9 (ADR-0022).
-- `received` is the server's time in seconds since 1970. The date in the mail is the sender's.
CREATE TABLE message (
    local_id INTEGER PRIMARY KEY,
    account BLOB NOT NULL, scope BLOB NOT NULL,
    remote_id TEXT NOT NULL,
    flags TEXT NOT NULL, mailboxes TEXT NOT NULL, -- sorted, separated by spaces
    born INTEGER NOT NULL, seen INTEGER NOT NULL,
    received INTEGER NOT NULL, sender TEXT NOT NULL, subject TEXT NOT NULL,
    fetched INTEGER NOT NULL CHECK(fetched IN (0,1)), -- whether `content` has this ID
    UNIQUE(account,scope,remote_id,born),
    FOREIGN KEY(account,scope) REFERENCES scope(account,id)
) STRICT;
-- Rows with seen < visible are dead: no reader can see them again.
CREATE INDEX dead ON message(account,scope,seen);
-- Only what still needs its text, newest last.
CREATE INDEX textless ON message(account,scope,received) WHERE fetched=0;
-- What came with the list, such as the subject. Apart from `message`, so that a flag change
-- rewrites neither the text nor its index.
CREATE TABLE message_text (
    message INTEGER PRIMARY KEY REFERENCES message(local_id) ON DELETE CASCADE,
    body TEXT NOT NULL
) STRICT;
CREATE VIRTUAL TABLE search USING fts5(body,content=message_text,content_rowid=message);
CREATE TRIGGER add_text AFTER INSERT ON message_text BEGIN
    INSERT INTO search(rowid,body) VALUES(new.message,new.body);
END;
CREATE TRIGGER remove_text AFTER DELETE ON message_text BEGIN
    INSERT INTO search(search,rowid,body) VALUES('delete',old.message,old.body);
END;
-- What was fetched later. It belongs to an ID and not to a row of `message`, so that a full scan
-- keeps it. `head` is sender and subject, for the search. `body` is NULL if the message cannot be
-- read. `html` says whether it has an HTML version, kept or not.
CREATE TABLE content (
    id INTEGER PRIMARY KEY,
    account BLOB NOT NULL, scope BLOB NOT NULL, remote_id TEXT NOT NULL,
    head TEXT NOT NULL, body TEXT,
    html INTEGER NOT NULL CHECK(html IN (0,1)), cut INTEGER NOT NULL CHECK(cut IN (0,1)),
    UNIQUE(account,scope,remote_id),
    FOREIGN KEY(account,scope) REFERENCES scope(account,id)
) STRICT;
-- `expires` is in seconds since 1970.
CREATE TABLE content_html (
    content INTEGER PRIMARY KEY REFERENCES content(id) ON DELETE CASCADE,
    expires INTEGER NOT NULL, body TEXT NOT NULL
) STRICT;
CREATE INDEX expiring ON content_html(expires);
-- `size` is -1 if the message was cut off inside it.
CREATE TABLE attachment (
    content INTEGER NOT NULL REFERENCES content(id) ON DELETE CASCADE, ordinal INTEGER NOT NULL,
    name TEXT NOT NULL, kind TEXT NOT NULL, size INTEGER NOT NULL,
    PRIMARY KEY(content,ordinal)
) STRICT, WITHOUT ROWID;
CREATE VIRTUAL TABLE search_text USING fts5(head,body,content=content,content_rowid=id);
CREATE TRIGGER add_content AFTER INSERT ON content BEGIN
    INSERT INTO search_text(rowid,head,body) VALUES(new.id,new.head,new.body);
END;
CREATE TRIGGER remove_content AFTER DELETE ON content BEGIN
    INSERT INTO search_text(search_text,rowid,head,body) VALUES('delete',old.id,old.head,old.body);
END;
CREATE TRIGGER content_gone AFTER DELETE ON message WHEN NOT EXISTS(SELECT 1 FROM message
    WHERE account=old.account AND scope=old.scope AND remote_id=old.remote_id) BEGIN
    DELETE FROM content WHERE account=old.account AND scope=old.scope AND remote_id=old.remote_id;
END;
-- `remote` is a name in message.mailboxes, or empty where the scope itself is the mailbox.
CREATE TABLE mailbox (
    id INTEGER PRIMARY KEY,
    account BLOB NOT NULL, scope BLOB NOT NULL, remote TEXT NOT NULL,
    name TEXT NOT NULL, role TEXT,
    UNIQUE(account,scope,remote),
    FOREIGN KEY(account,scope) REFERENCES scope(account,id)
) STRICT;
-- The messages of each mailbox by time, with all that decides whether a reader sees them. A list
-- that had to open the messages it skips would take a second for a large mailbox.
CREATE TABLE placed (
    mailbox INTEGER NOT NULL, received INTEGER NOT NULL, message INTEGER NOT NULL,
    born INTEGER NOT NULL, seen INTEGER NOT NULL,
    PRIMARY KEY(mailbox,received,message)
) STRICT, WITHOUT ROWID;
-- What `placed` has to hold. Only these triggers write it. No name contains a space.
CREATE VIEW place AS SELECT b.id AS mailbox, m.received, m.local_id AS message, m.born, m.seen
    FROM message m JOIN mailbox b ON b.account=m.account AND b.scope=m.scope
    AND instr(' '||m.mailboxes||' ',' '||b.remote||' ');
CREATE TRIGGER placed_new AFTER INSERT ON message BEGIN
    INSERT INTO placed SELECT * FROM place WHERE message=new.local_id;
END;
CREATE TRIGGER placed_seen AFTER UPDATE OF seen ON message BEGIN
    UPDATE placed SET seen=new.seen WHERE received=new.received AND message=new.local_id
        AND mailbox IN (SELECT mailbox FROM place WHERE message=new.local_id);
END;
CREATE TRIGGER placed_from BEFORE UPDATE OF mailboxes ON message
WHEN old.mailboxes!=new.mailboxes BEGIN
    DELETE FROM placed WHERE received=old.received AND message=old.local_id
        AND mailbox IN (SELECT mailbox FROM place WHERE message=old.local_id);
END;
CREATE TRIGGER placed_to AFTER UPDATE OF mailboxes ON message
WHEN old.mailboxes!=new.mailboxes BEGIN
    INSERT INTO placed SELECT * FROM place WHERE message=new.local_id;
END;
CREATE TRIGGER placed_gone BEFORE DELETE ON message BEGIN
    DELETE FROM placed WHERE received=old.received AND message=old.local_id
        AND mailbox IN (SELECT mailbox FROM place WHERE message=old.local_id);
END;
PRAGMA user_version=9;
