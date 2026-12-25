# ADR-0011 • Production connections and schema v7

2026-12-22. Accepted. The user approved all five recommendations of the [connection design](../design/connections.md) ("yes i approve all 5").

## Decision

1. **Libraries.** imap-next, reqwest, tokio-rustls, httpdate and serde_json may go into the installed daemon, and `tracing` with `max_level_off`. The warning that chrono is unmaintained is accepted for now. This replaces the limit to tests in [ADR-0009](ADR-0009-adapter-contract.md).
2. **IMAP** uses TLS from the first byte and AUTHENTICATE PLAIN. No STARTTLS and no LOGIN command.
3. **A JMAP password or token** may only go to the account's host and its subdomains, over HTTPS on the same port.
4. **A server's pause always ends.** An unreadable delay counts as 15 minutes, and a longer one than 24 hours as 24 hours. It ends on the wall clock, so locking does not make it longer, and it is never longer than the server asked. This replaces the full wait after a restart (D22, D25) for pauses of a login.
5. **Schema v7** gives an account one server per protocol, and v6 profiles are migrated. This is the first migration under [ADR-0003](ADR-0003-storage.md).

## Details settled while building v7

- An access token is only accepted for JMAP. The tokens that IMAP and SMTP take expire, and nothing renews one yet.
- The migration keeps a checked copy of the old profile as `profile.v6.db`. In this version nothing deletes it. **It holds the passwords and mail of that time, also after an account is removed.** When it may go was decided in [ADR-0014](ADR-0014-migration-copy.md).
- Removing an account also deletes its synced mail, the words of that mail in the search index, and flag changes that were not sent yet. Unfinished outgoing mail still prevents removal.

## Syncing is off by default

Settled with the user while building step 5: `aetherd serve` contacts no IMAP or JMAP server, and `aetherd serve --sync` does. The other choices were to sync every stored account from the next unlock on, or to leave it to tests. The switch goes away with backlog I.

## Consequences

- No approval of real accounts, OAuth, push or message bodies. Push was approved later in [ADR-0027](ADR-0027-new-mail.md).
- The migration took 7 s for a 153 MB profile (T31). `aetherd unlock` stops waiting after 15 s, so a profile of several hundred MB would report an error although the daemon finishes the work.
- An older Aether refuses a v7 profile.

Rollback: revert the code and [restore the v6 copy](../design/encrypted-storage.md#migration).
