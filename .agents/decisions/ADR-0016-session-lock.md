# ADR-0016 • Locking with the desktop session

2026-12-23. Accepted. The user chose the recommended answer to all three questions of the [proposal](../design/session-lock.md).

## Decision

1. **Every screen lock and every suspend locks Aether at once.** Sleep waits for the lock, for at most the 5 seconds that logind allows. Nothing unlocks by itself.
2. **Without logind, Aether does not unlock.** If the connection to the bus or to logind is lost, it locks at once and tries again every 2 seconds. There is no option to switch this off.
3. **The library is `dbus` 0.9.12 with the system's `libdbus`.** Building also needs `pkg-config`, and the tests need `dbus-daemon`.

This ends the deferral of D-Bus triggers in [ADR-0006](ADR-0006-lock-follow-ups.md) and settles the last open point of [ADR-0011](ADR-0011-connections.md).

## Consequences

- While the screen is locked, no mail is fetched or sent. On the development laptop that starts after 4 minutes without input.
- A computer without logind or a compatible replacement cannot use Aether.
- A screen locker that does not tell logind goes unnoticed.
- C code now runs in the process that holds the key.
- No approval of real accounts. That is a separate decision of the user.

Rollback: revert the code and the Nix change. The profile is not touched.
