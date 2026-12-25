# New mail without the wait • 2026-12-25

Approved as recommended ([ADR-0027](../decisions/ADR-0027-new-mail.md)) and [built](#built). The server tells Aether that something changed, and Aether then looks right away. It needs no new package, no new profile version and no change to [mail.sock](ipc.md#mailsock) or the window.

## Problem

Aether looks at each account every 30 seconds. An answer to a mail that was just sent takes that long to show, and [the trials of writing](../research/protocol-trials.md#d51--sending-while-things-break) stumbled over it too. IMAP has `IDLE` (RFC 2177) for this, and JMAP an event source (RFC 8620 §7.3). [ADR-0011](../decisions/ADR-0011-connections.md) left both out.

## Proposal

### 1. A hint, never a change

What the server sends only starts an ordinary look at the folder. Nothing in it is stored, and no cursor moves because of it. So the [rules for reading](provider-interface.md#reads) stay as they are, and a wrong, doubled or lost hint costs a request or up to 30 seconds, never a mail.

### 2. The choices

|Question|Choice|What it costs|
|---|---|---|
|Which IMAP connection?|The one that syncs|One round trip more before an opened message, a change or a file. A second one would need a second login per account, and Gmail reportedly allows 15 connections|
|Which folders over IMAP?|The inbox. `IDLE` tells about the open folder only|The others still take up to 30 seconds. Over JMAP the whole account is covered|
|What about the look every 30 seconds?|It stays|No traffic or battery is saved. Longer pauses can be decided once there are numbers|
|JMAP: event source or push to a web address?|Event source. A desktop has no address that a server could reach|One more open connection|

### 3. In the sync task

The [adapter contract](provider-interface.md#reads) gets one more call:

```rust
/// Waits until the server says that a folder changed, and names it. `None` once `stop` ends.
async fn listen(&mut self, stop: Pin<&mut impl Future<Output = ()>>) -> Result<Option<String>, Failure>;
```

- **It gets `stop` instead of being dropped.** A dropped `IDLE` leaves a connection that nobody can use, and every opened message would then need a new login. A lock still drops everything at once.
- **It is called only when nothing else is left to do,** so not while texts are fetched.
- **After a hint** the task waits one second for more, as after a change of the user. Then it visits that folder and those where a change waits, and fetches the texts of what is new.
- **At most ten such visits between two looks at everything.** A server that reports without end, or a very busy inbox, then falls back to the 30 seconds.
- **If listening fails,** the account shows no error. The task drops the connection and waits as before until the next look, which finds out what is wrong. So a server that cannot stand `IDLE` causes at most one login per 30 seconds and not one per second. The one exception is a pause that the server asks for. It holds the whole login as always.

### 4. IMAP

After the look, if the server lists `IDLE` once logged in:

1. `SELECT INBOX`, and compare UIDVALIDITY, UIDNEXT, the modification sequence and the number of messages with those of the last look. If one differs, that is the hint. **This closes a gap:** what arrives after the look at the inbox and before `IDLE` is already part of this `SELECT`, so the server never mentions it again. The other folders are visited in between.
2. `IDLE`, and wait for the `+`. The library ignores a `DONE` before that.
3. `EXISTS` with another number, `EXPUNGE`, `VANISHED` and `FETCH` are hints. `* OK Still here`, `RECENT` and lines that the parser rejects are not.
4. `DONE`, and wait at most 10 seconds for the end. A connection that died shows here and not after the 5 minutes that an opened message could take before.

If the server refuses `IDLE` or ends it by itself, that connection does not try it again.

RFC 2177 asks for a new `IDLE` every 29 minutes. The look every 30 seconds does that already.

### 5. JMAP

- **The address** comes from the session (`eventSourceUrl`). The login goes there only under the [rule of ADR-0011](connections.md#jmap-discovery-and-login): HTTPS, and the account's host or a subdomain.
- **One request that stays open** across the looks, with `types=Email`, `closeafter=no` and `ping=60`. What arrives while Aether is busy waits in the connection, so there is no gap as with IMAP. Only what changes between a look and the opening can take 30 seconds. That is the case at the start, and after every change of the user, because that [starts a new session](connections.md#jmap-discovery-and-login).
- **Not every change is news.** The event names the new state. If the last look ended there, nothing happens.
- **Silence for 150 seconds** means that the connection is dead. The next look opens a new one. The interval that the server names is not used, because Stalwart was [reported](https://support.stalw.art/t/jmap-event-source-reports-interval-in-ms-instead-of-seconds/887) to name milliseconds.
- **At most 64 KiB per event.** More, or something that cannot be read, ends it.
- **A server without it,** or one that refuses it, is not asked again in that session. 429 and 503 are a pause.

## Order of work

1. The call and the sync task, with a scripted adapter.
2. IMAP, against scripted connections.
3. JMAP, the same.
4. A check with a local Dovecot and a local Stalwart: how long a mail takes, broken connections, a lock while listening, and what an idle account costs before and after.

The Gmail account is not part of it. It would need the new build, which changes that profile ([handoff](../handoff.md#start-here)).

## Built

All four steps, on 2026-12-25 ([T61](../logs/index.md), [D52](../research/protocol-trials.md#d52--new-mail-over-idle-and-the-event-source)). The code is `listen` in [mailbox.rs](../../crates/daemon/src/mailbox.rs), [imap.rs](../../crates/daemon/src/mailbox/imap.rs) and [events.rs](../../crates/daemon/src/mailbox/jmap/events.rs).

|With local servers|Before|Now|
|---|---|---|
|New mail in the list, Dovecot over IMAP|up to 30 s|1.5 s|
|New mail in the list, Stalwart over JMAP|up to 30 s|1.0 s|
|A flag that another program changed|up to 30 s|the same 1.5 s and 1.0 s|
|Lock|11 to 16 ms ([D34](../research/protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart))|10 to 12 ms|

One second of that is the wait for more changes, which is on purpose. The text of a new mail is there at the same time.

What to know about it:

- **After a broken connection** the account waits for the next look, as before, so up to 30 seconds. If the connection only went silent, 10 more are needed to notice it.
- **An account that nobody writes to costs more than before,** but little: about 1.3 KB per minute more over IMAP, and one more open connection over JMAP. The processor time of the daemon was the same.
- **A change of the user over JMAP** opens the event request again, which is one request more.
- **In the real window** ([T62](../logs/index.md)) a new mail shows after 1.6 s over IMAP and 1.2 s over JMAP. The chosen line stays chosen, an open message stays open, and nothing typed is lost.
- **Behind a proxy that holds back the event stream,** new mail comes with the look every 30 seconds, as before, and the account shows no error.
- **At Gmail** `IDLE` works: three mails were in the list 1.2 to 4.2 s after Gmail had taken them ([D53](../research/protocol-trials.md#d53--changes-and-sending-at-gmail)). How it behaves there over a day is not known yet.
