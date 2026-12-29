# Folders that take turns • approved • 2026-12-29

Approved in [ADR-0030](../decisions/ADR-0030-folder-turns.md). All five steps are done, [with one change](#what-was-built-differently). At Gmail only the ordinary look was tried ([D58](../research/protocol-trials.md#d58--a-star-in-the-middle-of-an-ordinary-look-at-gmail), [D59](../research/protocol-trials.md#d59--opening-moving-and-a-lost-network-at-gmail)), not a full scan. It needs no new package, no new profile version, and no change to [mail.sock](ipc.md#mailsock) or the window. The signatures of the [adapter contract](provider-interface.md#reads) stay. It gets one more rule.

## Problem

One task per account looks at the folders one after the other. While it does, nothing else happens in that account: no star, move or deletion is sent unless its folder still has its turn, no opened message or file is fetched, no copy goes to Sent, and nobody listens for new mail. This hurts in two ways.

**A long scan holds up everything.** A folder is fetched to its end before the next one starts. A full scan happens when an account is added, when a server renumbers a folder, and when more than 10,000 things changed. The [contract](provider-interface.md#still-open) says to solve this before real mailboxes, and one is in use.

**An ordinary look does it too,** every time, only for a shorter while. Measured on 2026-12-29 at Gmail with T74, from the moments at which requests were on their way, two looks:

|What|Measured|
|---|---|
|Folders|8|
|Requests per look|12|
|Time of a look|5.1 and 5.5 s|
|From one look to the next|34.6 s|

So for about 15 % of the time a change of the user can wait up to 5.5 s more, and longer if its folder was already visited. Gmail needs about 0.45 s per request, although the network answers in 24 ms.

**`All Mail` makes the first case worse.** Folders come in the order of their names, so it is the first of Gmail's own ones. It has about 11,700 mails, as many as the inbox, and holds up Drafts, Important, Sent, Spam, Starred and Trash behind it.

Not measured: how long the scan of such a folder takes at Gmail. The first sync took 9 minutes with all texts ([D49](../research/protocol-trials.md#d49--the-first-sync-with-gmail)), when the account had fewer mails.

## Proposal

### 1. The order of the folders

The inbox first, `All Mail` last, the others by name as now. The adapter knows the roles and sorts its list.

### 2. What the user waits for goes first

Between two folders, and between two pages of a scan, the task asks: is something waiting? That is a flag in memory, no question to the profile. If so, it does that and then goes on where it was:

1. a message that was opened, or a file
2. a change: a star, or a move whose 10 seconds are over
3. a look at the inbox, if the last one is more than 30 seconds ago. During a long scan nobody listens for new mail

A look at one folder is the longest that a change then waits in an ordinary look, about 0.45 s instead of 5.5 s.

**The scan always goes on.** At least one page is stored between two interruptions, so a busy user slows it down and cannot stop it.

**Only a scan is interrupted.** Its position is stored with every page, and it already continues from there after a broken connection. A report of changes and a [comparison](uid-comparison.md) have no position inside, so they would start over each time. They run to their end as now.

**An interruption never starts a second scan.** If the inbox has to be scanned again, that is only noted, and it gets its turn in the round.

### 3. IMAP asks for a scan in parts

This is what makes 2 possible. Today a scan is one request for the whole rest of the folder (`UID FETCH next:end`), and the connection can do nothing else until the server has sent all of it. Another command in between fails, and the only way out is a new login.

- **One request covers 1,000 messages.** UIDs have gaps, so the adapter first asks for the UID of every 1,000th message ([changed while building](#what-was-built-differently)).
- **An interruption reads the rest of the part and drops it.** It is fetched again later, because the stored position is before it. So the longest wait in a scan is one part.
- **It costs one more request per 1,000 messages,** and one at the start. With the 0.45 s from above that is about 5 s more for a folder with 11,700 mails.

JMAP asks page by page already.

### The new rule for the contract

> 13. **A scan can be left between two pages.** The daemon may ask for anything else in between, also in another folder, and later goes on from the stored position. An adapter must not need a new login for that.

## Other ways

|Way|Why not|
|---|---|
|A second connection for long scans|No waiting at all. But two logins share one pause, and two tasks could work on the same folder, which the [rules for reading](provider-interface.md#reads) are not made for. It was left out for [new mail](new-mail.md#2-the-choices) too. It can still come later|
|Fixed turns, for example 2 seconds per folder|Every change of the folder costs a request, also when nobody waits. The user still waits for the turn of the others|
|Only the order (1)|Small, and worth doing. But a scan of the inbox or of a large label still holds up the rest|
|Smaller pages|Does not help. The request is the problem, not the page|

## `All Mail`

This proposal only moves it to the end. Whether Aether needs it is a decision of its own, and there is a number for it now: **`All Mail` has about 2 mails more than the inbox, Sent and Drafts together.** For these the whole account is stored twice, in a profile of 170 MB. Only counts were compared. A mail to oneself is in the inbox and in Sent, so a few more can be only in `All Mail`.

|Choice|For|Against|
|---|---|---|
|Keep it, as the last folder (**recommended for now**)|Nothing gets lost from view|Twice the traffic, space and first sync|
|Leave it out|About half of all that|Mail that was archived on the website or the phone disappears from Aether. What Aether archives has a label and stays|
|Keep it and recognize the same mail|Both|Gmail has an ID for that (`X-GM-MSGID`), and the IMAP library does not know it|

## Risks

- **A round has to remember where it is.** Today it is one loop. This is the part where mistakes are likely, and the random tests below are for it.
- **A change can now be sent in the middle of a scan of another folder.** Each folder has its own position and queue, so they do not touch each other. In the folder that is scanned again, changes stay blocked until it is done, as now.
- **A part that is dropped is traffic for nothing,** at most about 1,000 headers per interruption.

## What stays as it is

- A new account shows a folder only when its scan is complete, and a scan starts with the oldest mail. The [requirements](../../PROJECT.md) ask for recent mail first. That needs its own proposal.
- A look at 8 folders still takes about 5 s. It only stops being in the way.
- JMAP has one scope for the whole account. There, opened messages, files and sending gain, and changes do not.

## Order of work

Every step can be used without the next one.

1. **The order of the folders.** One test.
2. **Scans in parts,** in the IMAP adapter. Scripted connections: gaps between UIDs, an empty part, a message that arrives or goes meanwhile, and another command in the middle of a part, without a new login.
3. **What waits goes first,** in the sync task. A scripted adapter checks the exact order of calls. The random test that compares Aether with a changing server gets interruptions at every page: it has to end with the same mail, and no change may be sent twice.
4. **A trial with a local Dovecot** and 20,000 mails, before and after: a star, a move, an opened message and a new mail during the scan, a broken connection and a lock at the same time. Dovecot has to be downloaded again, it is no longer in the Nix store.
5. **Gmail,** only with the user's yes: the ordinary look, measured as above, and a star during it. A full scan there would need the account to be added again.

**It is good enough if** a star during the scan of 20,000 mails is at the local server within 3 s, the scan takes at most 10 % longer than before, and no connection is opened again because of an interruption. **All three hold** ([D57](../research/protocol-trials.md#d57--20000-mails-at-dovecot-with-a-user-who-does-not-wait)): 0.2 s at most, the same 11 s, and one connection. With slow answers the scan took 15 % longer.

## What was built differently

- **Where a part ends is asked, not guessed.** The proposal wanted to work it out from the number of messages and the next UID, and to double it over gaps. That goes wrong where the mail stands close together at one end, as in a folder whose old mail is deleted all the time: after a long gap, one doubled part would have held everything again. `FETCH 1000,2000,… UID` gives the exact ends in one small request. A server that does not answer it gets one long request, as before.
- **Mail to send goes with the changes** for an account that sends with the same login (JMAP), one message between two pages. So does the copy for the folder of sent mail.
- **During a scan, a change does not wait the second** in which more changes could come. Somebody who takes a star back at once can cause two requests.

The code is `between` in [mailbox.rs](../../crates/daemon/src/mailbox.rs), and `send` and `parts` in [imap.rs](../../crates/daemon/src/mailbox/imap.rs).
