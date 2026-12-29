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
