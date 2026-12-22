BEGIN IMMEDIATE;
PRAGMA application_id=0x41455448;
-- Readers see a message in generation `visible` when born <= visible <= seen.
-- `generation` is the scan being staged. Only Reset raises it, so abandoned scans are never reused.
-- `remote` names the folder on the server. Only synthetic scopes have none.
CREATE TABLE scope (
    account BLOB NOT NULL, id BLOB NOT NULL,
    revision BLOB NOT NULL, cursor TEXT, resume TEXT,
    visible INTEGER NOT NULL, generation INTEGER NOT NULL CHECK(generation >= visible),
    remote TEXT,
    PRIMARY KEY(account,id), UNIQUE(account,remote)
) STRICT;
CREATE TABLE message (
    local_id INTEGER PRIMARY KEY,
    account BLOB NOT NULL, scope BLOB NOT NULL,
    remote_id TEXT NOT NULL,
    flags TEXT NOT NULL, mailboxes TEXT NOT NULL, -- sorted, separated by spaces
    born INTEGER NOT NULL, seen INTEGER NOT NULL,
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
-- `generation` is the scope's when the intent was queued. `reads` and `wait` (milliseconds)
-- are the progress of checking an uncertain one.
CREATE TABLE intent (
    seq INTEGER PRIMARY KEY, account BLOB NOT NULL, scope BLOB NOT NULL,
    id BLOB NOT NULL, payload BLOB NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','uncertain','blocked','refused','done')),
    generation INTEGER NOT NULL,
    reads INTEGER NOT NULL DEFAULT 0, wait INTEGER NOT NULL DEFAULT 0,
    refusal TEXT CHECK(refusal IS NOT NULL OR state!='refused'),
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
-- can reach a later one. 1 and 2 belong to the daemon's synthetic accounts. `secret` is a
-- password, or an access token if `token` is 1.
CREATE TABLE account (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    address TEXT NOT NULL UNIQUE COLLATE NOCASE, secret TEXT NOT NULL,
    token INTEGER NOT NULL DEFAULT 0 CHECK(token IN (0,1))
) STRICT;
INSERT INTO sqlite_sequence VALUES('account',2);
-- An account has smtp, imap and smtp, or jmap alone (ADR-0011).
CREATE TABLE server (
    account INTEGER NOT NULL REFERENCES account(id) ON DELETE CASCADE,
    protocol TEXT NOT NULL CHECK(protocol IN ('imap','smtp','jmap')),
    host TEXT NOT NULL, port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),
    starttls INTEGER NOT NULL CHECK(starttls=0 OR (starttls=1 AND protocol='smtp')),
    user TEXT NOT NULL,
    PRIMARY KEY(account,protocol)
) STRICT;
-- How long a server asked for quiet and when that ends since 1970, both in milliseconds.
CREATE TABLE pause (account BLOB PRIMARY KEY, wait INTEGER NOT NULL, until INTEGER NOT NULL) STRICT;
PRAGMA user_version=7;
COMMIT;
