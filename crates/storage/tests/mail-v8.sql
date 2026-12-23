-- What a server can send again. Used for a new profile and by the migration from v7 (ADR-0018).
-- `received` is the server's time in seconds since 1970. The date in the mail is the sender's.
CREATE TABLE message (
    local_id INTEGER PRIMARY KEY,
    account BLOB NOT NULL, scope BLOB NOT NULL,
    remote_id TEXT NOT NULL,
    flags TEXT NOT NULL, mailboxes TEXT NOT NULL, -- sorted, separated by spaces
    born INTEGER NOT NULL, seen INTEGER NOT NULL,
    received INTEGER NOT NULL, sender TEXT NOT NULL, subject TEXT NOT NULL,
    UNIQUE(account,scope,remote_id,born),
    FOREIGN KEY(account,scope) REFERENCES scope(account,id)
) STRICT;
-- Rows with seen < visible are dead: no reader can see them again.
CREATE INDEX dead ON message(account,scope,seen);
-- Apart from `message`, so that a flag change rewrites neither the text nor its index.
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
PRAGMA user_version=8;
