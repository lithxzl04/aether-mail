# Proposed IPC trial

[L1](../research/linux-integration.md). Compare a private Unix stream socket in XDG_RUNTIME_DIR with session D-Bus. Socket allows bounded paged results and attachment streams without assuming a bus but requires framing, peer checks, activation and version handling. D-Bus offers discovery, signals and service activation with bus dependency and policy complexity. Use desktop bus integrations independently.

Trial socket with owner-only directory and endpoint, peer UID checks both ways, bounded frames, deadlines, version negotiation, request UUIDs and account-scoped authorization. Reject mismatches before writes. Resume from revision or requery on event gap. Backpressure slow readers without delaying commits. Avoid direct GUI DB access because it couples migrations and bypasses policy. Same UID malware remains a risk.

## Implemented control protocol v1

[Daemon and controller](../../crates/daemon/src/main.rs) use XDG_RUNTIME_DIR/aether/control.sock. The paths, the peer check and the client side of every socket are in [aether-ipc](../../crates/ipc/src/lib.rs), which the window uses too. The runtime root and private subdirectory must be owned by the current effective user with no group or other permissions. Both ends verify peer UID. The socket is 0600. A directory lock prevents a second service replacing the active endpoint. Only stale socket nodes are removed. This cannot distinguish malicious programs running as the same UID.

One request per stream. Four header bytes encode version 1, command (1 status, 2 unlock, 3 lock, 4 stop, 5 add an account, 6 remove one, 7 add a calendar, 8 remove one) and a big-endian u16 body length. Unlock takes a nonempty UTF-8 passphrase of at most 4096 bytes. 5 to 8 take [lines of at most 20 KiB in all](accounts-in-the-window.md#protocol), and the others nothing. Input deadline is two seconds for the whole frame. Invalid frames are closed. Replies are newline-terminated status text without mail or secrets. Failed unlocks reply with a fixed cause (wrong passphrase or damaged, in use, unsafe permissions, no SQLCipher, unsupported version, not found, `key.db` missing), and the controller prints it. Transient accept errors are skipped. Dropping a session locks it. Status ends with the accounts whose mail is not sent, as in `outbox=3:login-refused,4:storage-error,5:untrusted-certificate`: a server refused the account's credentials, or a step of sending could not be stored, both until the next unlock, or the server's certificate was not trusted at the last attempt. An account that synced shows `synced@N` and may add `refused-N` (changes the server refused), `review-N` (changes that are uncertain or blocked) and `no-access-N` (folders that are gone). Before that it shows `starting`, and `fetching` once the server listed its folders, which means that the login worked. Otherwise it shows `backoff-N`, `protocol-error-N`, `untrusted-certificate`, `storage-error`, `paused` or `login-refused`. A calendar shows as `calendar-N=` with its number and [state](#calendars). Status can also be `locking` (the store may still be open) or `stuck` (the store is closed but old network work is still running). The controller caps replies at 4096 bytes and uses a 15-second read timeout. Recheck status after ambiguous disconnects. No protocol for durable mutations yet. Mail is read through [mail.sock](#mailsock).

`init`, `confirm` and `recover` run locally ([design](profile-recovery.md)). The profile is `aether/profile` under XDG_DATA_HOME or ~/.local/share.

|Command|Piped lines|Does|
|---|---|---|
|`init`|passphrase|makes `aether/profile.new` and prints its recovery code. Replaces an unconfirmed profile, never a confirmed one|
|`confirm`|code|opens the new profile with the code and renames it to `profile`. No other command uses `profile.new`|
|`recover`|code, new passphrase|sets the passphrase of a locked profile, also if `key.db` is lost|

Secrets are never arguments. `aetherd serve --synthetic [COUNT]` adds two invented accounts with one message each, or COUNT, for tests.

`aetherd account list|add|password|remove` also runs locally, on a locked profile, and fails with "profile in use" otherwise ([ADR-0008](../decisions/ADR-0008-account-passwords.md)). The window [adds and removes accounts](accounts-in-the-window.md) while Aether is unlocked, with commands 5 and 6 of the control socket. It reads the passphrase from the first piped line, and `add` and `password` read the account's password or token from the second. Changes apply at the next unlock. `list` never shows passwords. `remove` also deletes the synced mail. `remove` and `password` delete the [copy that a migration kept](migration-copy.md), or change nothing. Do not type secrets into the shell command itself, because the shell history keeps them. Use `read -rs` or a password manager. Lock closes storage and releases the profile lock, then cancels network tasks, and replies `locked` only once both are done.

`aetherd calendar list`, `calendar add NAME` and `calendar remove NAME` do the same for [calendars](calendar.md#step-2--calendars-from-a-link--2026-12-30). `add` reads the secret link from the second piped line. `list` shows numbers and names, and no command shows a link.

`account add` takes one of these after the address:

|Servers|Arguments|
|---|---|
|SMTP only|`HOST PORT tls\|starttls [USER]`|
|IMAP and SMTP|`imap HOST PORT smtp HOST PORT tls\|starttls [IMAP_USER [SMTP_USER]]`|
|JMAP with a password|`jmap HOST PORT password [USER]`|
|JMAP with an access token|`jmap HOST PORT token`|

A user name that is left out is the address. IMAP and JMAP always use TLS from the first byte. `aetherd serve` contacts no server, and what is sent waits in the outbox. `aetherd serve --sync` fetches and sends, for test accounts, and then they show in the status ([why](connections.md#accounts-in-a-session)).

lock.sock sits beside control.sock with the same mode and peer checks. Connecting is the whole request, and the daemon never reads from it, so stalled control clients cannot delay a lock. `aetherd lock` uses it. Command 3 on control.sock still works. If network work outlives the two-second deadline the reply is `error stuck`, and unlock is refused until it exits. A lock that arrives during an unlock makes that unlock fail.

A screen lock and sleep lock Aether too, through logind on the system bus ([design](session-lock.md)). While logind cannot be reached, `unlock` fails with "cannot reach logind, so a screen lock would be missed". The control socket appears after the first attempt to reach it, at most 5 seconds after the start.

A killed process can leave a socket, handled at next startup.

## mail.sock

Answers questions about mail while Aether is unlocked, for [every program of the user](../decisions/ADR-0018-reading-mail.md), and takes [changes of two flags](changing-mail.md), [moves to the archive or the trash](moving-mail.md), and what is done [with the trash](deleting-for-good.md). Drafts are [written and sent](writing-mail.md) here too. It sits beside the control socket with the same mode and peer checks. The code is [reading.rs](../../crates/daemon/src/reading.rs).

Both directions carry JSON with its length in front, as four big-endian bytes. A question has at most 8 MiB, because the text of a draft can have 1 MiB and JSON writes some signs with six. It begins whenever the client likes and must then arrive within 2 seconds. A connection has one question and one answer at a time. A client that gives up waiting has to open a new connection, or the late answer would pass for the one to its next question. `Mail` in the [ipc crate](../../crates/ipc/src/mail.rs) does that by itself, unless the daemon ended the connection.

|Question|Answer|
|---|---|
|`{"ask":"mailboxes"}`|`revision`, `accounts` with `id`, `address`, the `name` that recipients see and `copies` (whether Aether files sent mail, null if the server always does), `mailboxes` with `id`, `account`, `name` and `role`, `refused` with `count` and `last` for the changes that were given up|
|`{"ask":"order","mailboxes":[1,2],"after":[time,number]}`|`revision`, `messages` as numbers, newest first and each once, at most 65,536. `next` is the `after` for the rest, or null. With `"by"` they are sorted by `unread` (those first), `sender` (the name that a list shows) or `subject` (without `Re:` and the like), and the newest first where that is the same. Then `after` is a place in the list, such as `[65536]`. With `"count":true`, `unread` counts unread messages on this page, including pending edits|
|`{"ask":"rows","messages":[5,6]}`|`rows` with `id`, `account`, `folder`, `remote`, `sender`, `subject`, `received`, `flags` and, with `"attachments":true`, `attached` (at least one locally indexed attachment). At most 200, without those that are gone|
|`{"ask":"text","message":5}`|`text`, or null if it is gone. `state` is `waiting` (not fetched yet), `whole`, `cut` or `unreadable`. If it is `waiting` or `unreadable`, `text` is the subject, or a short preview over JMAP. `html` says whether there is HTML of it too. `attachments` have `name`, `kind` and `size`, which is null for one that was cut off. Then more may follow|
|`{"ask":"html","message":5}`|`html`, exactly as the sender wrote it, so **nothing in it can be trusted**. With `"pictures":true` a number stands in the place of the address of each picture, as `aether-picture:3`, and `aether-picture:cid:…` for an attached one. Not in the folder for spam, and not for pictures that the mail makes invisible ([ADR-0033](../decisions/ADR-0033-remote-pictures.md)). Null if there is none, if the message is gone, or if it is not kept any more. In the last case `fetch` brings it back|
|`{"ask":"fetch","account":1,"folder":2,"remote":"…"}`|`{}`. Fetches more of a message that is `waiting` or `cut`, or whose HTML is not kept any more, before the others. `change` tells when it is there, unless it cannot be fetched|
|`{"ask":"change","since":7}`|`revision`, as soon as it is not 7, at most twice a second|
|`{"ask":"flag","account":1,"folder":2,"remote":"…","flag":"$seen","on":true}`|`stored`, once the change cannot get lost any more. False if the message is gone. Only `$seen` and `$flagged`|
|`{"ask":"move","account":1,"folder":2,"remote":"…","to":"trash"}`|`stored`, once the move cannot get lost any more. It is sent 10 seconds later. False if the message is gone. Also false, with the number of `folders`, if the account has no trash or more than one folder for it. `to` is `archive`, `trash` or, only for a message in one of those two, `inbox`|
|`{"ask":"destroy","account":1,"folder":2,"remote":"…"}`|`stored`, as with `move`. Deletes for good. False if the message is gone or not only in the trash|
|`{"ask":"undo","account":1,"folder":2,"remote":"…"}`|`undone`. False if the move or deletion was sent already|
|`{"ask":"dismiss","last":9}`|`{}`. Forgets the refused changes up to that `last`|
|`{"ask":"reply","message":5,"to":"sender"}`|`typed`, the beginning of a reply as in `save`, or null if the message is gone. Nothing is stored yet. `to` is `sender`, `all` or `forward`. `known` is false if Aether lacks what a reply needs. Then it goes to whom the list names and stands outside the conversation, until `fetch` brought the rest|
|`{"ask":"save","draft":3,"revision":2,"typed":{…}}`|`draft` and `revision`, once it cannot get lost any more. `typed` has `account`, `to`, `cc`, `bcc`, `subject`, `body`, `answers` and `references`. Without `draft` it is a new one. If the draft is not at that `revision` any more, this becomes a draft of its own with the same files|
|`{"ask":"drafts"}`|`revision` and `drafts` with `id`, `account`, `to`, `subject` and `edited`, last edited first|
|`{"ask":"draft","draft":3}`|`draft` as `typed` above, `revision` and `files` with `id`, `name`, `kind`, `size` and `whole`. Null if it is gone|
|`{"ask":"attach","draft":3,"name":"…","kind":"text/plain","size":9}`|`file`, a number for the next two, or null if the draft cannot be changed any more|
|`{"ask":"fill","file":4,"from":0}`, and **then the content as a second question:** its length in the same four bytes and at most 1 MiB, not JSON|`next`, the `from` for the next piece, or null if the file is gone. A file that is not complete keeps its draft from being sent|
|`{"ask":"detach","file":4}`|`done`|
|`{"ask":"discard","draft":3,"on":true}`|`done`. With `false` it comes back, for 10 seconds|
|`{"ask":"send","draft":3,"revision":2}`|`sent`, once it is in the outbox. It leaves 10 seconds later. False without `why` if the draft is not at that `revision` any more. `why` is `address` (with the `address` that is none), `nobody`, `file`, `too-large` or `other`|
|`{"ask":"outbox"}`|`revision` and `outbox`, all sent drafts that need time or the user, oldest first. Each has the fields of `drafts`, `recipients` with `address`, `state`, `sending`, `due`, the server's `code` and `stopped` (Aether does not try again by itself), `untouched` (nothing was sent yet) and `uncopied` (there is no copy in the folder for sent mail). `state` is `queued`, `accepted`, `refused`, `deferred`, `unknown` or `canceled`|
|`{"ask":"recall","draft":3}`|`undone`. The sent draft is a draft again, without recipients who have it already. False while it is being sent, or while nobody knows whether it arrived|
|`{"ask":"decide","draft":3,"how":"sent"}`|`done`. What the user knows or wants: `sent` (it did arrive), `cancel` or `again` (it may arrive twice)|
|`{"ask":"sender","account":1,"name":"…","copies":true}`|`stored`. Null leaves a value as it is|
|`{"ask":"files","account":1,"folder":2,"remote":"…"}`|`files`, all attachments as the server has them now, with `name`, `kind`, `size` as above, `part` and `most`, the most bytes it can have|
|`{"ask":"piece","account":1,"folder":2,"remote":"…","part":"…","from":0}`|`next` and `damaged`, and **then the content as a second answer:** its length in the same four bytes and at most 1000 KiB, not JSON. `next` is the `from` for the next piece, or null after the last one. `damaged` says that something in it could not be read|
|`{"ask":"picture","message":5,"number":3}`|`{}`, and **then the picture as a second answer** like a piece, at most 5 MiB. The daemon loads it from the internet within 10 seconds, so **the sender learns that somebody reads the message**. `gone` if there is no such number, and `unreachable` if there is no picture that may be loaded|

The attachment list accepts optional `"inline":true`. In response a compatible daemon adds `"inline":true` and a nullable `cid` to each file. Older daemons omit the marker and the ordinary reply keeps its original shape. The window uses the same `piece` request for [pictures that are attached](remote-pictures.md#built). The Content-ID identifies a part only within the selected message.

### Calendars

For reading only. A calendar is added and removed over the control socket, with the passphrase.

|Question|Answer|
|---|---|
|`{"ask":"days","from":1798761600,"until":1799971200}`|All dates that overlap this time, in seconds since 1970, at most 366 days. `calendars` have `id`, `name`, `state` and `checked`, when all of it was last here, or null. `dates` have `event`, `calendar`, `start`, `end` (which does not belong to it), `whole` (whole days in the zone of the daemon), `title` and `place` with at most 300 letters, and `unsure` (Aether cannot read all of the event). They are sorted by `start`, at most 1,000, and `more` says that later ones are missing. `lost` counts events without a date that Aether can read. With `from` and `until` the same there are only the calendars|
|`{"ask":"event","event":7,"start":1798794000}`|`date` as above with the whole title and place, and `text`, what else is written there. `date` is null if it is gone. A number can be used again for another event|

`state` is `starting`, `current`, `unreachable`, `untrusted-certificate`, `private-address` (the link does not lead to the public internet), `refused` (the server has nothing for this link), `too-large`, `no-calendar` (the answer is no complete calendar) or `storage-error`. `current,large-2` says that two events are too large. It is empty if the daemon runs without `--sync`. No answer has the link.

- `received` is in seconds since 1970, by the server's clock. 0 means unknown.
- `change` blocks its connection, so a window uses a second one for it. The revision starts again with every unlock.
- A number can be used again for another message. Ask again after every change. To change a message, name it with the `account`, `folder` and `remote` of its row.
- T66 adds two optional fields. Older daemons omit both. The window hides the count if any page lacks it and displays the attachment mark only on positive evidence. Follow `next` even for an empty page because pending moves can hide the whole page.
- `flags` contains changes that the server does not have yet. `order` leaves out messages that are about to leave all of its mailboxes.
- While a move of a message waits, `flag` answers that it is gone.
- `files` and `piece` ask the server and can take over a minute, so a window uses a connection of its own for them. Closing it stops the download. `part` and `from` mean nothing to the client. `from` is not a length. A piece can be empty although more follows ([design](saving-attachments.md#built)).
- Errors are `{"error":…}` with `locked` or `busy` (more than 8 connections) before the first question, and `invalid` or `storage` as an answer. `files` and `piece` can also answer `interrupted` (worth another try with the same `from`), `unreachable` (no connection to the server now), `gone` (not on the server any more) and `protocol` (an answer that makes no sense). `save` and `attach` can answer `too-large`.
- `change` also tells about the outbox and new drafts, but not about every `save`.

A lock interrupts a running question, closes the second connection to the profile and ends every client's connection before it replies `locked`.
