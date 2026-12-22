-- Turns a v7 profile into v8 (ADR-0018), followed by mail.sql. v7 kept no sender or date, so all
-- mail is fetched again. The rest is what Page::Reset does.
DROP TABLE search;
DROP TABLE message_text;
DROP TABLE message;
UPDATE scope SET cursor=NULL,resume=NULL,generation=generation+1;
UPDATE intent SET state='blocked' WHERE state='pending';
