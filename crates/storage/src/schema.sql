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
PRAGMA user_version=2;
COMMIT;
