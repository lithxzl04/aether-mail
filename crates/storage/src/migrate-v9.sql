-- Turns a v7 or v8 profile into v9 (ADR-0022), followed by mail.sql. v7 kept no sender or time, and
-- v8 none of IMAP mail, so all mail is fetched again. The rest is what Page::Reset does.
DROP VIEW IF EXISTS place;
DROP TABLE search;
DROP TABLE message_text;
DROP TABLE IF EXISTS placed;
DROP TABLE message;
DROP TABLE IF EXISTS mailbox;
UPDATE scope SET cursor=NULL,resume=NULL,generation=generation+1;
UPDATE intent SET state='blocked' WHERE state='pending';
