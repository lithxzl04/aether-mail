# Calendar • 2026-12-22

K1 Medium, [S11–13,117](references.md). Radicale advertises CalDAV/CardDAV and plugins, a candidate synthetic fixture server. DAVx5 separates DAV and calendar processing libraries on Android. EteSync points to Etebase, which advertises end-to-end encryption. Neither Android lifecycle nor an encrypted backend establishes interoperable provider scheduling. Verify discovery, sync-token support and scheduling independently. No reuse of copyleft code.

K2 Proposed from [P6](protocols.md). Preserve UID, organizer, SEQUENCE, original recurrence ID, TZID, VTIMEZONE, floating and date-only values. Expand bounded windows from DTSTART with RRULE and RDATE minus EXDATE, apply detached overrides including moved instances. Recompute after zone changes. Detect stale invites before emitting RSVP, reconcile schedule tags and server-generated replies. Test DST gaps/folds, all-day exclusive ends, cancelled exceptions and simultaneous organizer edits.

## K3 • Which calendars can be reached • 2026-12-29

Three research agents read the providers' pages, the crates' pages, and the standards with the trackers of other clients. Lines marked ✓ were read a second time on the original page. No account was used.

|Provider|CalDAV|Login|Link for reading only|
|---|---|---|---|
|Google|yes|[OAuth only, a password gets 401 ✓](https://developers.google.com/workspace/calendar/caldav/v2/guide)|[secret address ✓](https://support.google.com/calendar/answer/37648)|
|iCloud|[yes](https://www.davx5.com/tested-with/icloud)|app password|public link, not confirmed|
|Fastmail|[yes](https://www.fastmail.com/help/articles/1500000278342)|app password|[yes](https://www.fastmail.com/help/calendar/share.html)|
|Nextcloud|[yes](https://docs.nextcloud.com/server/stable/user_manual/en/groupware/sync_thunderbird.html)|password or app password|[yes](https://docs.nextcloud.com/server/stable/user_manual/en/groupware/calendar.html)|
|mailbox.org|[yes](https://kb.mailbox.org/en/private/addressbook-articles/caldav-cardav-review-article/)|app password|[yes](https://kb.mailbox.org/de/privat/adressbuch-und-kalender/kalender-als-ical-link-teilen/)|
|Posteo|yes, not confirmed|password, not confirmed|not confirmed|
|Outlook.com, Microsoft 365|none found|OAuth with Microsoft Graph|[yes](https://support.microsoft.com/en-US/Outlook/share-your-calendar-in-outlook-com), companies can block it|

- **Google's calendar is easier than its mail.** Reading events is Google's own [example ✓](https://developers.google.com/identity/protocols/oauth2/production-readiness/sensitive-scope-verification) of a *sensitive* scope, not a *restricted* one like full Gmail access. That page asks for a home page, a privacy policy and a video, and does not mention the yearly security assessment ✓. The class of each single calendar scope was not found.
- **For personal use no review is needed ✓** (same page): the user makes an own project and client ID, and sees a warning when signing in. The [limit of 7 days ✓](https://developers.google.com/identity/protocols/oauth2) applies to projects in "Testing", not to those "In production". An unverified one may have [100 new users ✓](https://support.google.com/cloud/answer/15549945) in total.
- **Microsoft at work** usually needs the consent of an administrator: the standard policy [names `Calendars.ReadWrite` ✓](https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/manage-app-consent-policies) among the permissions that a user cannot give alone.
- **JMAP for calendars** is [not an RFC yet ✓](https://datatracker.ietf.org/doc/draft-ietf-jmap-calendars/). It waits at the RFC Editor. Fastmail [points to CalDAV](https://www.fastmail.com/dev/).

Not confirmed: what Google's secret address contains (series, exceptions, guests) and how fresh it is.

## K4 • Rust packages for calendars • 2026-12-29

Dates and licences ✓ from crates.io, archived state ✓ from GitHub. Nothing was downloaded or run.

|Package|State|Verdict|
|---|---|---|
|[calcard](https://github.com/stalwartlabs/calcard) 0.3.14|archived ✓. Goes on inside the Stalwart server under AGPL or a licence of its own|no|
|[calcard-next](https://crates.io/crates/calcard-next) 4.0.0|first release 2026-11-09, six since, one person, 2 stars ✓|only if a trial speaks for it|
|[icalendar](https://github.com/hoodie/icalendar) 0.17 and 0.18-rc|old and used, in the middle of a rewrite that drops typed recurrence|no|
|[ical-rs](https://crates.io/crates/ical-rs) 0.7.3|since August 2026. Says that it keeps every byte|compare in the trial|
|[rrule](https://github.com/fmeringdal/rust-rrule/issues) 0.14|no release since April 2025 ✓, needs `chrono`, open faults with DST and with rules that silently give nothing|no|
|[jiff](https://github.com/BurntSushi/jiff) 1.1.1|maintained, one required dependency ✓, reads the time zones of the system, also NixOS' `/etc/zoneinfo`|yes|
|[roxmltree](https://crates.io/crates/roxmltree) 0.21.3|maintained ✓, refuses DTDs, can limit the nodes|yes|
|[libdav](https://docs.rs/libdav/0.12.0/libdav/) 0.12|ISC, active, the best of the CalDAV clients. Brings another HTTP client and reads an answer without a limit|no, but a source of knowledge|
|fast-dav-rs, minicaldav|LGPL, GPL|no|

`chrono` is [unmaintained](https://github.com/rustsec/advisory-db/blob/main/crates/chrono/RUSTSEC-2026-0543.md) and is here only through the IMAP parser. Nothing new should need it. GTK's own [calendar](https://docs.gtk.org/gtk4/class.Calendar.html) only picks a date. GNOME Calendar draws its own week under the GPL, so nothing can be taken from it.

## K5 • What goes wrong with CalDAV • 2026-12-29

From the standards and other clients' trackers, read by an agent, not tried. "Hints" is the [list of server faults](https://raw.githubusercontent.com/python-caldav/caldav/master/caldav/compatibility_hints.py) of python-caldav.

- **Tokens expire** (Radicale after 30 days, Nextcloud after 10,000 changes), and some servers do not say so (Hints: Stalwart 0.16). An answer can also be cut short without a word (Hints: Nextcloud). So: a full comparison now and then, and nothing is deleted before a list is complete. [RFC 6578 §3](https://www.rfc-editor.org/rfc/rfc6578.txt).
- **A server may change what it stores.** Then it must not send a strong ETag, and the client has to read the event again. [RFC 4791 §5.3.4](https://www.rfc-editor.org/rfc/rfc4791.txt).
- **Conflicts:** DAVx5 lets the [server win](https://manual.davx5.com/technical_information.html) and drops the local change. That is not good enough for Aether.
- **Google** knows [`If-Match` but not `If-None-Match` ✓](https://developers.google.com/workspace/calendar/caldav/v2/guide). A second try of a new event has to look first whether it is there.
- **iCloud** answers a duplicate UID, and a search for a UID, with a bare 412 (Hints).
- **Series are where clients break data:** exceptions shift when a series moves, and a change to one date replaces all of them ([Nextcloud](https://github.com/nextcloud/server/issues/60159), [Thunderbird](https://bugzilla.mozilla.org/show_bug.cgi?id=2016998)).
- **Double invitations:** many servers send them by themselves. They say so with `calendar-auto-schedule` ([RFC 6638 §2](https://www.rfc-editor.org/rfc/rfc6638.txt)). Whether iCloud, Fastmail and Google do is not confirmed.
- **An invitation proves nothing about its sender** ([RFC 6047 §2.2](https://www.rfc-editor.org/rfc/rfc6047.txt)). Never put one into the calendar without the user.
- **Endless rules** have stopped servers ([CVE-2026-77399](https://osv.dev/vulnerability/CVE-2026-77399)). Every calculation needs a limit.
- **Reminders:** a clock that stops during sleep is the wrong one. Linux has [timers](https://man7.org/linux/man-pages/man2/timerfd_create.2.html) for the time of day that also report when the clock is set.

## K6 • The dates of a series • 2026-12-30

The trial of step 1 ([program](../../experiments/calendar/README.md)). Aether's own code, `calcard-next` 4.0.0 and `ical-rs` 0.7.3 were asked for the dates of the same invented calendars. `python-dateutil` 2.9.0 says which are right. "Right" means every date in the time asked for, and no other.

|Right|Cases|Own code|calcard-next|ical-rs|
|---|---|---|---|---|
|Random rules|20,000 with 2.3 million dates|19,919|19,693|19,946|
|Rules whose start does not fit them|5,000|4,986|1,170|4,130|
|Series in ten real zones, with dates left out, added and moved|10,000|9,987|9,925|9,962|
|Hard cases, worked out by hand|44|44|37|38|
|Damaged calendars without a panic or a hang|20,000|20,000|20,000|20,000|
|Hostile calendars that take longer than 3 seconds|16|0|2|1|

**Where the own code differs from `dateutil`:**

- 45 of the 81 rules repeat every second or two for days. Aether gives up there and says so.
- The other 36, and all 14 of the second row, have `BYSETPOS` in a weekly rule or week numbers around New Year. There `dateutil` is [wrong or the standard is open](../../experiments/calendar/README.md). A second calculation in Python, which tries every day, agreed with the own code in all 50. The 13 series of the third row are of the same two kinds and were not tried in that way.

The hard cases follow Aether's reading where the standard is open (below), and that is so for three of those that `ical-rs` has wrong. The limit of steps also stops one thing that both libraries get right: a daily event with 900,000 dates since the year 1.

**calcard-next** gives an error for a rule with "the fifth last" weekday of a month, because most months have only four (223 rules). In a rule that repeats every some minutes or seconds, but only in some hours, it begins each of these hours anew (84 rules). A start that does not fit its rule is not shown at all, so an appointment is missing. It ran for more than 3 seconds twice, once with 1.2 GB of memory.

**ical-rs** is much better and keeps every byte. But:

- **One date too many** if a series has a number of dates and its start does not fit the rule (nearly all of the 870).
- **A date is missing** if the clocks leave out its time, as 02:30 in the night of the change. Aether shows it an hour later, like the others.
- **The rules that a calendar brings along win** over those of the system. An event in São Paulo is shown an hour early, because its calendar still has the summer time that Brazil gave up.
- **An end that is only a day** cuts off the last date. Not allowed by the standard, but it exists.
- **One rule can block it for more than 3 seconds,** with nothing to stop it, and another one took 364 MB of memory.

**So no library replaces the own code.** The plan asked for one that is right everywhere and stays within its limits, and neither is.

**Where the standard can be read in two ways,** and what Aether does. The text of RFC 5545 could not be opened from the computer of the trial, so this is from the libraries' own notes and from memory. [Compared with it later](#k7--the-four-readings-in-the-standard--2026-12-30):

|Question|Aether|Others|
|---|---|---|
|A time that the clocks leave out|as if they had not changed yet, so an hour later|`calcard-next` the same, `ical-rs` leaves it out|
|A start that does not fit its rule|is the first date, and counts|`dateutil` and `calcard-next` leave it out, `ical-rs` shows it without counting|
|A week number without a weekday|the weekday of the start|all others: all seven days|
|Days of week 1 that lie in December|belong to the year on the calendar|`dateutil` the same, `ical-rs` counts them to the next one|

**Not checked:** the calendars of real servers, calendars other than the Gregorian one (Aether says that it cannot read them), and the time on the user's laptop. In the cloud a rule took 42 µs at the median and 18 ms at most.

## K7 • The four readings in the standard • 2026-12-30

Read on the laptop, in a copy of the sections of RFC 5545 and in its [errata](https://errata.rfc-editor.org/rfc5545), by a research agent.

- **A time that the clocks leave out:** Aether is right. [§3.3.10](https://icalendar.org/iCalendar-RFC-5545/3-3-10-recurrence-rule.html) once said to ignore such a date. Erratum 4271, verified, moves it as [§3.3.5](https://icalendar.org/iCalendar-RFC-5545/3-3-5-date-time.html) says, so an hour later. Whether it counts for a number of dates is not said.
- **A start that does not fit its rule:** the start "always counts as the first occurrence", as in Aether. What the rest of such a series is, [§3.8.5.3](https://icalendar.org/iCalendar-RFC-5545/3-8-5-3-recurrence-rule.html) calls undefined.
- **A week number without a weekday:** still open. What a rule leaves out comes from the start, which speaks for Aether, but the list there does not name week numbers.
- **Days of week 1 in December:** still open.

High confidence for the first two. The last two are rare.
