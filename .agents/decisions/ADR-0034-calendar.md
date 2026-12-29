# ADR-0034 • A calendar that can be read

2026-12-30. Accepted for the first two steps. The user was offered "Build steps 1 and 2" of the [plan](../design/calendar.md) and answered "i want to build it in the cloud". Their [answers](../design/calendar.md#answers) to its questions are part of this decision.

## Decision

1. **Step 1:** Aether reads events (iCalendar, RFC 5545) and calculates their dates, after a trial against `python-dateutil`.
2. **Step 2:** a calendar from a secret link, for reading only, and a page with the coming days.
3. **`jiff` and `roxmltree` may be added.** `jiff` came with step 1. `roxmltree` comes only when something needs it, which is CalDAV in step 3.
4. **Own code for the dates.** The plan wanted a library instead if one is right everywhere and stays within its limits. [Neither is](../research/calendar.md#k6--the-dates-of-a-series--2026-12-30). `calcard-next`, `ical-rs` and `python-dateutil` were used in the trial only.
5. **Every program of the user may read the calendar** while Aether is unlocked, through `mail.sock`, as with mail ([ADR-0018](ADR-0018-reading-mail.md)).
6. **The link is treated like a password.** Whoever has it can read the whole calendar.
7. **Profile v11** only adds tables.

Steps 3 to 7 are not approved.

## Settled while building

- **Adding and removing a calendar needs the passphrase,** in the terminal and in the window, like an account ([ADR-0025](ADR-0025-accounts-in-the-window.md)). The control socket has two more commands for it. Reading needs none.
- **`aetherd serve` contacts no calendar server,** and `aetherd serve --sync` does, as for mail ([ADR-0011](ADR-0011-connections.md#syncing-is-off-by-default)).
- **The rules for pictures hold for links too** ([ADR-0033](ADR-0033-remote-pictures.md)): HTTPS on the public internet, the usual port, no cookies, and a check after each redirect. A calendar server at home cannot be used this way.
- **A calendar has at most 4 MiB,** as much as one answer over JMAP, and is downloaded every 30 minutes. Both numbers are judgments.

## Consequences

- One package more is compiled in, `jiff` with its part `jiff-core`. It reads the time zones of the system, and Aether has no copy of its own.
- An older Aether refuses a v11 profile. The copy of v10 stays for 7 days ([ADR-0014](ADR-0014-migration-copy.md)).
- The server of a calendar learns when Aether runs and the user's internet address, every 30 minutes.
- An event that repeats every second, or that Aether cannot read completely, is shown as far as possible and marked.

Rollback: revert the commits, and go back to the copy of v10.
