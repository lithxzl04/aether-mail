# Production connections: TLS, login and server pauses • approved • 2026-12-22

Approved in [ADR-0011](../decisions/ADR-0011-connections.md). All five steps of the [order of work](#order-of-work) are built. It turned the loopback IMAP and JMAP adapters into ones that can talk to a real server, and settled how a server's pause ends. Evidence: [D31](../research/protocol-trials.md#d31--login-and-discovery-on-public-servers), [D15 to D30](../research/protocol-trials.md), [ADR-0007](../decisions/ADR-0007-outgoing-mail.md) (TLS stack) and [ADR-0008](../decisions/ADR-0008-account-passwords.md) (passwords).

Not part of it: OAuth sign-in (backlog H, needs a registration owner), push (IDLE, EventSource), message bodies, and any use of a real account (backlog I).

## Decisions

The user approved all five as recommended.

|#|Question|Decision|
|---|---|---|
|1|Which libraries go into the installed daemon?|The ones the tests already use: imap-next, reqwest, tokio-rustls, httpdate and serde_json. Accept the chrono warning for now|
|2|Which ways to connect to IMAP?|TLS from the first byte only, with AUTHENTICATE PLAIN. No STARTTLS and no LOGIN command|
|3|Which hosts may receive a JMAP token or password?|The host in the account and its subdomains, over HTTPS on the same port|
|4|How does a pause end when the delay is unreadable or very long?|Unreadable counts as 15 minutes. Longer than 24 hours counts as 24 hours. Then one normal request is made|
|5|Accounts need more fields. Migrate the v6 schema or refuse it?|Migrate. It is the first migration, and no profile holds real mail yet|

## One TLS policy

Built in step 2 ([tls.rs](../../crates/daemon/src/tls.rs)), and used by the adapters from steps 3 and 4 on. One function builds one rustls configuration at unlock, for IMAP and JMAP: aws-lc-rs, TLS 1.2 and 1.3, and the system's certificate authorities through rustls-native-certs. That is what lettre builds for SMTP. lettre cannot take a finished configuration, so SMTP keeps its own copy of the same policy.

- There is no plaintext constructor, in tests either. The loopback tests get TLS with the certificate the SMTP tests use, so tests and production take the same path.
- There is no option to skip verification. A private authority belongs in the system's store.
- Without any authority in the store every connection fails, and the account says so.
- Revoked certificates are not detected. That is already true for SMTP, and rustls-platform-verifier would not change it on Linux.

Each address of a host gets 30 seconds for TCP and TLS together, like SMTP. **JMAP differs:** reqwest gives all addresses of a host 30 seconds together, and does not try the next one after a failed TLS handshake. The first command on a connection kept from the last round also gets 30 seconds instead of 5 minutes, because a connection that died during suspend gives no other sign.

## IMAP login

Built in step 3 ([imap.rs](../../crates/daemon/src/mailbox/imap.rs)).

1. Greeting: OK goes on, BYE is `Interrupted`, and PREAUTH is `Protocol`. No account asks for a login by other means.
2. CAPABILITY. Without `AUTH=PLAIN` the login is refused. This is what Microsoft's servers will give, because they only accept OAuth.
3. AUTHENTICATE PLAIN, in one step if the server offers SASL-IR and in two otherwise.
4. CAPABILITY again, because the list changes with the login. Try ENABLE QRESYNC if offered. Only an ENABLED reply confirms it. Use SELECT with CONDSTORE where supported without that confirmation.

|Answer to the login|Result|
|---|---|
|NO with UNAVAILABLE, INUSE, LIMIT or SERVERBUG, BYE, or a lost connection|`Interrupted`, retried with backoff|
|Any other NO, with or without a code, or BAD|`LoginRefused`, no further try until the next unlock|
|A second challenge, which the library would answer with the password again|`LoginRefused`, and nothing more is sent|

A server with a passing fault and no code therefore stops the account until the next unlock. The other choice is to repeat a wrong password, which can lock the account at the provider. The account shows `login-refused` either way.

**Why no STARTTLS.** RFC 8314 prefers TLS from the first byte. All eight public servers in D31 offer it on port 993. STARTTLS in mail clients has a history of [injection bugs](https://nostarttls.secvuln.info/), and a PREAUTH greeting can prevent it. RFC 9051 asks clients to support both, so this is a deliberate deviation. SMTP keeps STARTTLS, because iCloud needs it.

**Why no LOGIN.** RFC 3501 calls it a last resort, it is unclear for passwords outside ASCII, and every server in D31 that takes passwords offers PLAIN.

## JMAP discovery and login

Built in step 4 ([jmap.rs](../../crates/daemon/src/mailbox/jmap.rs)).

1. The user enters the host, such as `api.fastmail.com`. There is no DNS SRV lookup: it needs a resolver library, and unauthenticated DNS would then choose who gets the secret.
2. GET `/.well-known/jmap` with the credentials, following at most three redirects by hand.
3. Take the account from `primaryAccounts` for mail. A login without one cannot connect. If the server names another account later, that one syncs and sends, and the first one's mail stays as it was.
4. Resolve `apiUrl` and `uploadUrl` against the address of the session, because Cyrus sends a relative one by default.

A token is sent as `Bearer` and a password as `Basic`. Which one it is comes from the account, since Fastmail takes only tokens and self-hosted servers often take passwords.

**Where the secret may go.** A redirect, `apiUrl` or `uploadUrl` must be HTTPS, without user info, on the account's port, and on its host or a subdomain. Anything else is `Protocol` and nothing is sent. The same origin would be too strict: a Fastmail account was reported with its API on `phl.api.fastmail.com`. Downloads come from another domain there and need their own rule when message bodies are designed.

The HTTP client allows HTTPS only and has no proxy, cookies, automatic redirects or retries. A user who needs a proxy cannot connect yet.

**A session kept from the last round** may sit on a connection that died. Its first read gets 30 seconds. A flag change never goes first on it but starts a new session, because a round sends nothing before the change. A change lost that way would stay unknown, and the user might have to settle it. IMAP needs no such rule, since every round starts with LIST.

**After a lost reply to a send,** the evidence check only counts if the new session has the same account.

## Accounts in a session

Built in step 5 ([session.rs](../../crates/daemon/src/session.rs)). At unlock, one function makes the network tasks of every account:

|Account|Tasks|
|---|---|
|SMTP|one that sends|
|IMAP with SMTP|one that syncs and one that sends, each with its own login|
|JMAP|one that does both in turns, so a pause that the server asks for holds both|

One session can hold all three kinds. Before, the kind of login was fixed for a whole session.

**Off by default.** IMAP and JMAP servers are only contacted by `aetherd serve --sync`. The user chose this on 2026-12-22 over syncing every stored account. It is meant for test accounts, and goes away with backlog I. Without it an IMAP account can still send through SMTP, and a JMAP account does nothing. `aetherd account add` says so when it stores such an account.

The certificate authorities are read at every unlock, so a change in the system's store counts from the next unlock.

## Secrets

- The password or token stays in a wiped buffer for as long as the session is unlocked, because every reconnect needs it.
- imap-next and reqwest make copies that are freed without wiping, like lettre. Core dumps are off and other processes cannot attach, which limits this but does not remove it.
- **imap-next writes every line to its trace log, passwords included.** Nothing reads that log today. `tracing` with `max_level_off` therefore removes all logging through it at compile time, and the adapter does not compile without that setting.

## Failures the user can see

Built in step 2. One new failure, `Untrusted`: the certificate is invalid, expired or for another name. It is retried with backoff, because a hotel network causes it too, and shown as `untrusted-certificate`. SMTP reports it the same way, as `outbox=3:untrusted-certificate`, until a later attempt gets past it. A server that only speaks an old TLS version is not a certificate problem and still looks like a lost connection.

## How a pause ends

- **Unreadable:** 15 minutes.
- **Longer than 24 hours:** 24 hours.
- After that the next request goes out as normal. If the server still refuses, a new pause starts. The worst case is one request per 15 minutes or per day.

Built in step 1. It removed `Pause::Unreadable` and the state that nothing could end. For comparison, urllib3 cuts a delay at 6 hours, and go-retryablehttp falls back to its own backoff if it cannot read one.

**A flaw fixed with it.** A saved pause used to start again in full at every unlock, because D22 trusts no clock across a restart. Someone who locks Aether every evening would never have reached the end of a 24-hour pause. So the end is saved as wall-clock time together with the length, and the shorter wait counts. A clock set back cannot make the wait longer than the server asked, and a clock set forward costs one early request. The outbox already uses the wall clock for its retries.

Within one session the wait still uses the monotonic clock, which stands still during suspend. The pause is then longer by that time, until a lock at suspend (backlog I) ends the session.

## Accounts, schema v7

Built in step 1. An account used to have one SMTP server. It needs an IMAP server beside it, or a JMAP server that does both jobs ([schema](../../crates/storage/src/schema.sql)):

```sql
CREATE TABLE server (
    account INTEGER NOT NULL REFERENCES account(id) ON DELETE CASCADE,
    protocol TEXT NOT NULL CHECK(protocol IN ('imap','smtp','jmap')),
    host TEXT NOT NULL, port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),
    starttls INTEGER NOT NULL CHECK(starttls=0 OR (starttls=1 AND protocol='smtp')),
    user TEXT NOT NULL,
    PRIMARY KEY(account, protocol)
) STRICT;
```

- Allowed sets: `smtp`, `imap` with `smtp`, or `jmap` alone. `starttls` is only allowed for `smtp`.
- The user name belongs to the server. iCloud wants the part before the @ for IMAP and the full address for SMTP.
- `account` keeps the address and one secret, and gains whether that is a password or a token. Only a JMAP account can have a token.
- `pause` gets the end of the pause.
- Removing an account also deletes its synced mail and that mail's words in the search index.

**Migration** ([how it works and how to go back](encrypted-storage.md#migration-from-v6)). Existing SMTP settings move to `server` in one transaction. ADR-0003 asks for a verified backup, a migration and a restore trial, so the closed profile is copied first and the copy is opened before anything changes. The other choice, refusing v6 as every version did so far, saves that work once. But backlog I needs a tested migration anyway, and it is safest to try with synthetic data.

## Libraries

Third-party packages built into the daemon on Linux, counted with cargo tree before the work began:

|Added|Packages|
|---|---:|
|Today (lettre and tokio)|63|
|reqwest with TLS and serde_json|+25|
|imap-next and tokio-rustls|+16|
|All of it, with httpdate and tracing|104|

Step 5 added 41 as expected. The count used since step 2 starts at 71, so the daemon now has 112.

`ring` stays out of the build. The lockfile also gains 14 packages, mostly for Android, which are never built here. All direct ones are MIT or Apache-2.0.

- **imap-next** has had no commit since 2026-02-18, but the parser below it, imap-codec, is active (last release 2026-11-02). If imap-next is abandoned, its client part is about 1,500 lines that we could take over, and the adapter hides it from the daemon.
- **chrono** is unmaintained but has no known vulnerability. The parser uses it for message dates, which the adapter does not request. [Removing it](https://github.com/duesee/imap-codec/pull/755) is proposed upstream.
- **async-imap** is used by Delta Chat, but has no QRESYNC, and an [open bug](https://github.com/chatmail/async-imap/issues/151) lets a failed or cut-off answer look complete. For sync that means lost mail. Rejected.
- **io-imap** shares the parser and has QRESYNC, but is young and mostly used by its own authors. Second choice.
- **Plain hyper instead of reqwest** would save 13 packages and all the Android ones, but means writing connection handling again under two tested adapters. Worth another look if reqwest gets in the way.

## Order of work

Each step ends with the usual checks, and only uses loopback servers and synthetic secrets.

1. **Storage and pauses:** done ([T31](../logs/index.md)). Schema v7, the migration with its restore trial, the pause rule in storage and driver, and deleting synced mail with an account.
2. **TLS:** done ([T32](../logs/index.md)). The shared configuration, connecting with it, and `Untrusted` for IMAP, JMAP and SMTP.
3. **IMAP:** done ([T33](../logs/index.md)). TLS and login, tested with every answer above, and tried by hand against a [real server](../research/protocol-trials.md#d32--the-imap-adapter-against-dovecot) on loopback.
4. **JMAP:** done ([T34](../logs/index.md)). TLS, discovery and login, tested with redirects and API addresses inside and outside the allowed hosts, relative ones, a redirect loop, plain HTTP, and 401 in the middle of a session. Tried by hand against a [real server](../research/protocol-trials.md#d33--the-jmap-adapter-against-stalwart) on loopback, which found a bug in sending.
5. **Session:** done ([T35](../logs/index.md)). Each account's adapters are made from its stored servers, `aetherd account add` takes IMAP and JMAP servers, and the daemon [syncs them on request](#accounts-in-a-session). Tried by hand with the real program against [two real servers](../research/protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart) on loopback.

Real accounts still wait for a real profile in backlog I.

## Changes without QRESYNC

iCloud lists QRESYNC after login but does not confirm it, so the adapter works without it there ([D35](../research/protocol-trials.md#d35--what-servers-without-qresync-offer)). Gmail has none. Such folders are now [compared](uid-comparison.md) instead of scanned again (T37). The adapter uses CONDSTORE when available (T38). Only the scripted peers and [local Dovecot](../research/protocol-trials.md#d36--dovecot-without-qresync) have been tested.

## Still open before a real account

- **One message the parser rejects stops its folder.** Real servers do send such answers. The [latest report](https://github.com/duesee/imap-codec/issues/761) is about QQ Mail's dates, which the adapter does not request, but a subject or an address could cause the same. The adapter has to step over such a message and show it ([proposed](rejected-answers.md)).
- **A changed flag on a message that is not stored costs a full scan.** With CONDSTORE the server can name a message that was counted but never came with a text. The store has no row for the flag, so the daemon scans the folder again and hands its queued changes to the user, each time that flag changes. Reproduced with a scripted server on 2026-12-23. It is rare now, but stepping over rejected messages would make it common. A stored placeholder for such a message solves both.
- **The copy that a migration keeps** holds old passwords and mail, and nothing deletes it.
- The other items of backlog I: a real profile that shows its recovery code, and locking when the desktop session locks.
