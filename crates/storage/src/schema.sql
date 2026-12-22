BEGIN IMMEDIATE;
PRAGMA application_id=0x41455448;
-- Readers see a message in generation `visible` when born <= visible <= seen.
-- `generation` is the scan being staged. Only Reset raises it, so abandoned scans are never reused.
CREATE TABLE scope (
    account BLOB NOT NULL, id BLOB NOT NULL,
    revision BLOB NOT NULL, cursor TEXT, resume TEXT,
    visible INTEGER NOT NULL, generation INTEGER NOT NULL CHECK(generation >= visible),
    PRIMARY KEY(account,id)
) STRICT;
CREATE TABLE message (
    local_id INTEGER PRIMARY KEY,
    account BLOB NOT NULL, scope BLOB NOT NULL,
    remote_id TEXT NOT NULL, body TEXT NOT NULL,
    born INTEGER NOT NULL, seen INTEGER NOT NULL,
    UNIQUE(account,scope,remote_id,born),
    FOREIGN KEY(account,scope) REFERENCES scope(account,id)
) STRICT;
-- Rows with seen < visible are dead: no reader can see them again.
CREATE INDEX dead ON message(account,scope,seen);
CREATE VIRTUAL TABLE search USING fts5(body,content=message,content_rowid=rowid);
CREATE TRIGGER add_message AFTER INSERT ON message BEGIN
    INSERT INTO search(rowid,body) VALUES(new.rowid,new.body);
END;
CREATE TRIGGER remove_message AFTER DELETE ON message BEGIN
    INSERT INTO search(search,rowid,body) VALUES('delete',old.rowid,old.body);
END;
CREATE TABLE intent (
    seq INTEGER PRIMARY KEY, account BLOB NOT NULL, scope BLOB NOT NULL,
    id BLOB NOT NULL, payload BLOB NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','uncertain','blocked','done')),
    UNIQUE(account,id)
) STRICT;
CREATE INDEX intent_work ON intent(account,scope,state,seq);
-- Outgoing mail (ADR-0007). One attempt per submission at a time. `phase` is that attempt's
-- durability point and `sending` marks the recipients it holds. Recovery at unlock turns
-- `prepared` back into queued and `sending` into unknown.
CREATE TABLE submission (
    seq INTEGER PRIMARY KEY, account BLOB NOT NULL, id BLOB NOT NULL, sender TEXT NOT NULL,
    phase TEXT NOT NULL CHECK(phase IN ('idle','prepared','sending')),
    attempt INTEGER NOT NULL,
    UNIQUE(account,id)
) STRICT;
-- Frozen message bytes. Deleted once every recipient is final.
CREATE TABLE submission_chunk (
    submission INTEGER NOT NULL REFERENCES submission(seq), ordinal INTEGER NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY(submission,ordinal)
) STRICT;
CREATE TABLE submission_recipient (
    submission INTEGER NOT NULL REFERENCES submission(seq), address TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('queued','accepted','refused','deferred','unknown','canceled')),
    attempts INTEGER NOT NULL, due INTEGER NOT NULL,
    sending INTEGER NOT NULL CHECK(sending IN (0,1)),
    code INTEGER, enhanced TEXT,
    PRIMARY KEY(submission,address)
) STRICT;
-- Mail accounts (ADR-0008). An id is never used again, so nothing a removed account left behind
-- can reach a later one. 1 and 2 belong to the daemon's synthetic accounts.
CREATE TABLE account (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    address TEXT NOT NULL UNIQUE COLLATE NOCASE,
    host TEXT NOT NULL, port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),
    starttls INTEGER NOT NULL CHECK(starttls IN (0,1)),
    user TEXT NOT NULL, password TEXT NOT NULL
) STRICT;
INSERT INTO sqlite_sequence VALUES('account',2);
PRAGMA user_version=4;
COMMIT;
