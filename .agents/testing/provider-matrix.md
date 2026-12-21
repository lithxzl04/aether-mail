# Proposed contracts • no live tests

[Provider evidence V1–4](../research/providers.md) and [P1–6](../research/protocols.md).

|Account|Read / submit|Calendar|Auth|Required fixture|
|---|---|---|---|---|
|Gmail|API labels/history / send|Google syncToken|native OAuth|404, 410, scope refusal, multi-label removal|
|Outlook/M365|Graph folder delta / sendMail|Graph range delta|delegated OAuth|cross-folder move, tenant denial, throttling|
|Fastmail|JMAP changes / submission|CalDAV|OAuth or personal token per service|partial SetError, stale state|
|iCloud|IMAP / SMTP|CalDAV candidate unverified|app password candidate|revocation, missing extensions|
|Generic|IMAP / SMTP|optional DAV|negotiated SASL over TLS|UID reset, lost final reply|
|Other JMAP|session capabilities / submission if offered|discover separately|server dependent|missing capability, paging|

Record supported, degraded and unsupported separately per feature. Never silently switch credentials or submit through another account.
