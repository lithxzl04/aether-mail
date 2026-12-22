-- Turns a v6 profile into v7 (ADR-0011). With migrate-v8.sql after it, it must end with the
-- tables of a new profile.
BEGIN IMMEDIATE;
CREATE TABLE server (
    account INTEGER NOT NULL REFERENCES account(id) ON DELETE CASCADE,
    protocol TEXT NOT NULL CHECK(protocol IN ('imap','smtp','jmap')),
    host TEXT NOT NULL, port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),
    starttls INTEGER NOT NULL CHECK(starttls=0 OR (starttls=1 AND protocol='smtp')),
    user TEXT NOT NULL,
    PRIMARY KEY(account,protocol)
) STRICT;
INSERT INTO server SELECT id,'smtp',host,port,starttls,user FROM account;
ALTER TABLE account RENAME COLUMN password TO secret;
ALTER TABLE account DROP COLUMN host;
ALTER TABLE account DROP COLUMN port;
ALTER TABLE account DROP COLUMN starttls;
ALTER TABLE account DROP COLUMN user;
ALTER TABLE account ADD COLUMN token INTEGER NOT NULL DEFAULT 0 CHECK(token IN (0,1));
-- v6 did not know when a pause began, so it begins now. An unreadable one (NULL) gets 15 minutes
-- and none gets more than 24 hours, as in the daemon.
ALTER TABLE pause RENAME TO pause_v6;
CREATE TABLE pause (account BLOB PRIMARY KEY, wait INTEGER NOT NULL, until INTEGER NOT NULL) STRICT;
INSERT INTO pause SELECT account, wait, wait+CAST(unixepoch('subsec')*1000 AS INTEGER)
    FROM (SELECT account, min(ifnull(wait,900000),86400000) AS wait FROM pause_v6);
DROP TABLE pause_v6;
PRAGMA user_version=7;
COMMIT;
