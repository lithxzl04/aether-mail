# Calendar • 2026-12-29

**Steps 1 and 2 are approved** ([ADR-0034](../decisions/ADR-0034-calendar.md)) and [built](#built). The user asked for a plan and [answered its questions](#answers) on 2026-12-30. The other steps are a proposal, and each can be stopped after. It covers R3 and backlog K. [Booking links](../research/booking.md) (R4) stay separate. Evidence: [K1 to K5](../research/calendar.md).

## In short

1. **First a calendar that can only be read,** from a secret link. Google, Outlook, Fastmail and others offer one, and it needs no sign-in with Google. This is the first useful result.
2. **Then calendars with a password over CalDAV,** first reading, then writing: iCloud, Fastmail, Nextcloud, mailbox.org.
3. **Then writing at Google,** which needs a sign-in in the browser (OAuth). For personal use a client ID of the user's own is enough, without a review by Google.
4. **Microsoft last,** with a proposal of its own. It has no CalDAV.

## Problem

- **Aether knows nothing of calendars.** An invitation in a mail is just a file.
- **The provider in use is the hard one.** The only real account is at Gmail with an app password, and Google's calendar refuses passwords.
- **Losing an appointment is as bad as losing a mail.** Other programs lose changes when two devices edit the same event, or damage a series when one date is changed (K5).
- **The obvious library is gone.** `calcard` was archived in autumn, and what follows it is seven weeks old (K4).

## Proposal

### 1. Where it lives

In the same daemon and the same encrypted profile, so there is one unlock and one lock. The calendar has tasks and connections of its own: if a calendar server hangs, mail goes on, and the other way round. The profile becomes v11, which only adds tables, as v10 did.

The window gets a page **Calendar**, reached like the mailboxes. It asks through `mail.sock`. That means **every program of the user can read the calendar while Aether is unlocked,** as with mail ([ADR-0018](../decisions/ADR-0018-reading-mail.md)).

### 2. What is stored

**Every event as the server sent it, byte for byte,** with its address and version (ETag). Aether reads from it what it shows, and a change replaces only the lines that the user changed. So nothing is lost that Aether does not understand, which is where other clients do damage.

Dates of a series are calculated when they are shown, never stored as the truth. Times keep their place ("9:00 in Berlin"), because countries change their rules.

### 3. The packages

|For|Choice|Why|
|---|---|---|
|Time zones|`jiff`, new|maintained, reads the system's time zones|
|XML of CalDAV|`roxmltree`, new|small, refuses the dangerous parts of XML|
|HTTP and TLS|what JMAP uses|already here, with our limits|
|The event format|own code|the format is lines of text, and we must keep them unchanged anyway|
|Dates of a series|own code, after a trial|see below|

**The dates of a series are the riskiest part.** Own code can have limits from the start and needs no young package. But this is where others got dates wrong. So step 1 is a trial: thousands of random rules and the known hard cases, compared with `python-dateutil`, which is independent and old. `calcard-next` and `ical-rs` run in the same trial. If one of them is right everywhere and stays within its limits, it replaces our code.

### 4. Changes never get lost or doubled

The same promise as for mail:

- **A change is stored before it is shown as done,** with the event as it was before. A new event gets its ID and address before the first try, so a second try cannot create a second one.
- **After a broken connection** Aether looks first, then decides. If the change is there, it is done. If nothing changed, it tries again.
- **If somebody else changed the event too,** both changes are kept if they touch different things. If they touch the same, the user chooses. Nobody wins silently.
- **Nothing is deleted here because a list was incomplete.** Only a complete list counts, and an event with a waiting change stays.
- **One date of a series** can be changed or cancelled, and so can the whole series. "This and all following" splits a series into two and comes later.

### 5. Invitations

- **Shown first, never added by themselves.** A mail with an invitation gets a card: what, when, who, and whether the time is free. If the mail came from somebody other than the organizer, the card says so.
- **Answering** goes one way only: through the server if it sends answers itself, or else as a mail through the outbox, with its 10 seconds to take it back.
- **Inviting others** comes after that. A wrong guess here sends every guest two mails.

### 6. Reminders and the lock

**Aether forgets everything when the screen locks, after 4 minutes on this laptop.** Then it cannot know that an appointment begins.

|Way|Price|
|---|---|
|**Keep only the times of the next 24 hours** (recommended). While locked it says "An appointment begins in 10 minutes", without a name|these times stay in memory while locked|
|Nothing while locked, and a list of what was missed after the unlock|a reminder that comes too late|
|Keep names too|private content on a locked screen, against [ADR-0016](../decisions/ADR-0016-session-lock.md)|

### 7. Limits against hostile data

An event has at most 1 MiB, an answer of a server as much as with JMAP. A calculation stops after a fixed number of steps, also if a rule never fits. Links and attachments are shown and never fetched. A password goes only to the server that the user confirmed, also after a redirect. A secret link is treated like a password: encrypted, and in no message or log.

## Order of work

Each step is tested, committed and usable for the next one.

|Step|What|Checked with|
|---|---|---|
|1|The trial, then reading events and calculating dates, without a network|random rules against `python-dateutil`, damaged files, endless rules|
|2|**Calendars from a link,** and a list of the coming days in the window. The keys work as in the mail list|a local web server, then one real link if the user wants|
|3|CalDAV with a password, reading only|Radicale and Stalwart, locally|
|4|Creating, changing and deleting events, also offline|the same servers, with breaks at every point, as for [sending mail](writing-mail.md#built)|
|5|A week view, and reminders|the invisible screen|
|6|Invitations: the card, then answers|both servers, with and without their own invitations|
|7|Google with a sign-in in the browser, for reading and writing|a local stand-in, then the approved account|
|later|Microsoft, inviting others, "this and all following", tasks|own proposals|

A list comes before the week view because it is much less work, fits the keyboard and can be read by a screen reader. Steps 5, 6 and 7 do not need each other and can change places.

## Other ways

|Way|Why not|
|---|---|
|Google first|The user could write at once. But signing in, its expiry and the strictest server would all come before one event is shown correctly|
|`libdav` for CalDAV|It knows many servers already. But it brings a second HTTP client and reads answers without a limit. We can learn from it|
|The calendar of the desktop (Evolution's data server)|Little work. But then the data lies outside the encrypted profile and is not locked with it|
|A program of its own|A crash could not touch mail. But it needs a second unlock, a second lock and a second profile|

## What it costs

- **It is the largest part since mail itself.** The week view and the series are the heaviest pieces.
- **Going back:** an older Aether refuses profile v11. The copy of v10 is kept for 7 days ([ADR-0014](../decisions/ADR-0014-migration-copy.md)).
- **A calendar from a link** can be hours old. Google does not say how often it is renewed.
- **At Google with an own client ID** the user has to click through Google's console once, and sees a warning when signing in.

## Answers

From the user on 2026-12-30, to the questions below:

1. **The calendar is at Google.**
2. **Both packages may be added,** and the trial may download `calcard-next` and `ical-rs`.
3. **Every program of the user may read the calendar** while Aether is unlocked, as with mail.
4. **Reminders while locked say only the time.**

**What follows for the order** (recommended): 1, 2, **5**, then 3, 4 and **7** in a row, then 6. The week view and the reminders only need reading, so they are useful with the secret link at once. Steps 3 and 4 give this user nothing before the sign-in of step 7, because Google refuses passwords, so the three belong together.

## Questions

1. **Where is your calendar today?** With Google, the plan is as above. With iCloud, Fastmail or Nextcloud, step 2 can be left out. If nowhere, too, and step 7 can wait.
2. **May the two packages `jiff` and `roxmltree` be added?** They come from crates.io, like all others. The trial in step 1 also downloads `calcard-next` and `ical-rs`, outside the program. `python-dateutil` is on this computer already.
3. **May every program of yours read the calendar** while Aether is unlocked, as with mail?
4. **Reminders while locked:** only the time (recommended), or nothing? This can wait until step 5.

Radicale and Stalwart for step 3 have to be downloaded too. That is asked with names and sizes when it comes.

## Not known

- What Google's secret link contains and how fresh it is. Step 2 finds out.
- How iCloud and Google really behave. The local servers cannot show that.
- How fast the week view draws on this laptop.

## Built

### Step 1 • Events and their dates • 2026-12-30

In [crates/calendar](../../crates/calendar/src/lib.rs), without files and without a network.

- **The trial came first** ([K6](../research/calendar.md#k6--the-dates-of-a-series--2026-12-30)): 35,000 random rules and series, 44 hard cases, 16 hostile ones and 20,000 damaged files. No library was right everywhere, so Aether uses its own code.
- **A file is taken apart** into events, each with its changed dates, and time zones. Their bytes stay as they are. A file without its end is refused as a whole, because nobody knows what is missing.
- **Limits:** 1 MiB for an event, where each changed date of a series counts as one, 100,000 steps for all dates of an event, and 1,000 dates in one answer.
- **What Aether cannot read is said.** An event with an unknown rule, zone or date is shown as far as possible, and marked as unsure.
- **Time zones** come from the system. Those in the calendar count only if the system does not know the name, as with Outlook's. They are calculated up to the year 2100.
- **The end of an event** for step 2: a moment after which it has no date any more, so that old events need not be read again and again.

**Different from the plan:** nothing.

### Step 2 • Calendars from a link • 2026-12-30

|Part|Where|
|---|---|
|Download, commands and answers|[calendar.rs](../../crates/daemon/src/calendar.rs) of the daemon|
|Requests to the public internet only, now shared with the pictures|[reach.rs](../../crates/daemon/src/reach.rs)|
|Profile v11|[calendar.sql](../../crates/storage/src/calendar.sql) and [calendar.rs](../../crates/storage/src/calendar.rs) of the storage|
|The pages in the window|[calendar.rs](../../crates/window/src/window/calendar.rs) of the window|

**What it does:**

- **A calendar has a name and a link.** `a` on the page **Calendar** adds one, and so does `aetherd calendar add NAME` ([commands](ipc.md)). Both ask for the passphrase, as with an account. The link is typed like a password. It is stored encrypted and shown nowhere again, not even in an error.
- **`https://` and `webcal://` are taken.** A link with a port, a password or a number in the place of a server is refused. Only public addresses are asked, and each redirect is checked again, as with [pictures](remote-pictures.md).
- **Every 30 minutes** all of it is downloaded, with at most 4 MiB and 2 minutes. After a failure Aether tries again after 1, 2, 4 minutes and so on. An unlock does not start a download if the last one is younger than 30 minutes. If the server names its versions (`ETag`), an unchanged calendar is not sent again.
- **A download counts only if it is complete.** Then its events take the place of the old ones in one step. Whatever else comes, such as an error, a page for signing in or half a file, changes nothing, and the window says from when its events are.
- **Each calendar has a task of its own.** One that hangs holds up neither mail nor a lock.
- **The page Calendar** is the last line at the side. It lists the next 30 days with the keys of the mail list: `j`, `k`, `g`, `G`, `Ctrl+D`, `Ctrl+U`, and `Enter`, `l` or `o` to open an event with all that is written there. Links in it are only text. What is wrong with a calendar stands above the list.
- **The page Accounts** lists the calendars too, with their state in words, and `d` removes one.
- **A screen reader** gets each line as one sentence with its day, such as "Tomorrow, 09:00 – 09:15, Morning round, Room 5", and is told when something goes wrong.

**Different from the plan, or decided while building:**

- **The passphrase is asked for** when a calendar is added or removed. The plan did not say so. Otherwise every program of the user could do it.
- **A calendar with more than 4 MiB is not shown at all.** That is the limit of the plan, "as much as with JMAP". It holds about 7,000 events with a short text. A link brings the whole calendar in one answer, with all its past, so a long history can be too large. Then the window says so, and the number can be raised.
- **An event that Aether cannot read completely** is listed with "may be wrong".
- **Only the time of the download changed?** Some servers write it into every event (`DTSTAMP`). Aether then keeps the bytes that it has, or everything would be written again every 30 minutes.

**What it costs,** in the cloud with a release build and an invented calendar of 4 MiB with 7,335 events: 120 ms to read it, apart from all mail, 65 ms to store it the first time and 35 ms if nothing changed. The list for 30 days takes 36 ms. The worst calendar that could be made up, 30,000 events with endless rules, takes 1.3 s to read and 0.8 s for the list, and holds up nobody.

**Not checked:** a real link, and Orca itself. The laptop was [checked later](../logs/index.md#t87--the-calendar-on-the-laptop). What a screen reader gets was read over AT-SPI. See [T86](../logs/index.md#t86--calendars-from-a-link).
