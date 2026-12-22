# Locking with the desktop session • approved • 2026-12-23

Approved in [ADR-0016](../decisions/ADR-0016-session-lock.md) and done ([T42](../logs/index.md)), except for the [try by hand](#tests). It adds [one file](../../crates/daemon/src/desktop.rs) to the daemon, one dependency and a system library, and changes the Nix build. No schema change.

## As built

Four things go beyond the proposal or are more exact than it:

- **The sender is compared with the connection that answered the request to delay sleep.** That needs no extra question to the bus. If logind's name changes hands, Aether locks and connects again.
- **Between the sleep signal and the wake-up nothing can be unlocked.** Otherwise an unlock right after the lock would let the computer sleep with an open profile.
- **The daemon takes requests only after its first attempt to reach logind,** or after 5 seconds. An unlock right after the start would be refused otherwise.
- **If the listening thread fails, the daemon locks and exits.**

## Problem

This describes the program before the change. Aether stays unlocked until someone runs `aetherd lock`. If the laptop is locked or asleep, the key and the open mail stay in memory. The [storage contract](encrypted-storage.md) says that a session lock or suspend locks the profile, but nothing tells the daemon about either. It is the last item before [real accounts](connections.md#still-open-before-a-real-account).

## Where the signals come from

`logind`, the part of systemd that manages logins, announces both on the system bus:

|Signal|Sent when|
|---|---|
|`Lock`|something asks for a session to be locked, for example `loginctl lock-session`|
|`PrepareForSleep`|the computer is about to sleep, and again when it wakes up|

A program can also ask logind to **wait before sleeping**. logind then waits until the program is done, for at most 5 seconds.

On the development laptop, the lock key, the power menu and the idle timer all use `loginctl lock-session`. Before sleep, `swaylock` is started directly and no `Lock` is sent, so both signals are needed.

**Nothing announces that the screen was unlocked.** `swaylock` does not tell logind, neither when it locks nor when it is unlocked.

## Proposal

### 1. Every screen lock and every suspend locks Aether at once

- One more thread listens for both signals and calls the same lock as `aetherd lock`.
- **Sleep waits for the lock.** Aether asks logind to wait, locks, and then lets it go on. A lock takes at most about 4 seconds: 2 for a mail that is just being sent, then 2 for the network. The store closes before the wait for the network. If 5 seconds are not enough, the computer sleeps anyway and the lock finishes after waking up.
- **Any session counts,** not only the one Aether was started from. Aether can outlive a login, and the next one has another number. If another user of the computer locks their screen, Aether locks too.
- **Only signals from logind count.** Any local program may send a signal straight to Aether, and in the trial one arrived. So the sender is compared with the owner of logind's name.
- Nothing unlocks by itself. Aether needs its passphrase again.

**The cost:** while Aether is locked it fetches and sends no mail and can show no notifications. On the development laptop the screen locks after 4 minutes without input, so new mail arrives only while someone uses the computer, and the passphrase has to be typed after every break. Frequent typing also tempts people to choose a short passphrase, which is the weakest point of the profile.

The alternative is to lock **only at suspend**. Mail then keeps arriving behind a locked screen, and the key stays in memory for that time. This laptop does not suspend when idle, so that can be all night.

A middle way, locking after 15 minutes behind a locked screen, does not work here. Aether cannot know that the screen was unlocked in the meantime, and would lock while someone is working.

The strict rule is recommended for now. It is what the contract says, and it can be relaxed once there is a window and real use shows how much it disturbs.

### 2. Without the signals, Aether does not unlock

- `unlock` fails with a clear message if Aether cannot reach logind.
- If the bus or logind goes away, Aether locks at once and tries to connect again every few seconds.

Otherwise a broken connection would look exactly like a screen that is never locked. A computer without logind or a compatible replacement cannot use Aether then. There is no option to switch this off, because nobody needs one yet.

### 3. The library is `dbus`, with the system's `libdbus`

||`dbus` 0.9.12|`zbus` 6.8.0|`zbus` 5.19.0|`rustbus` 0.19.3|
|---|---|---|---|---|
|More packages (124 now)|2|14|33|9|
|System library|`libdbus`|none|none|none|
|Known advisories|none|none|3, unmaintained parts|1, unmaintained part|
|Last release|2026-07|2026-12-19|2026-08|2023|

- `zbus` is the usual choice and written in Rust. But version 6 is two months old and has had ten releases. Its new part `zocket` is two weeks old and has about 84 lines with `unsafe`. That is too new for the process that holds the key and the mail.
- `libdbus` is written in C, and `dbus` has about 166 lines with `unsafe`, mostly to call it. So it is not safer by design, only much longer in use. It is the reference implementation of D-Bus. It works in a normal thread, without Tokio.
- Both were tried and both work. Changing later touches one file.
- `dbus` is under Apache-2.0 or MIT, `libdbus` under AFL-2.1 or GPL-2.0-or-later. The build also needs `pkg-config`, and the tests need `dbus-daemon`. In nixpkgs, `libdbus` with everything it needs is 79 MB, most of which a NixOS desktop already has.

## Rejected

- **A hook in the screen locker.** `aetherd lock` in the settings of `swayidle` works today without any code. But if the line is missing or `swayidle` has stopped, nobody notices, and Aether cannot warn. It would also change the host's configuration.
- **A D-Bus client of our own.** It means a parser for a binary format, for two signals.
- **Starting `busctl` or `systemd-inhibit` as helpers.** Aether would depend on programs of the right version being installed.

## Left out

- **Screens locked without logind.** `swaylock` typed in a terminal sends no signal. GNOME marks its session as locked (`LockedHint`), which would need one more rule. Add it before Aether is used there.
- **Logging out.** Aether does not run as a service yet. That has to be settled with the service.
- Unlocking together with the screen. Aether would have to get the login password or store its key elsewhere.

## Checked

By two small programs outside the repository, on a private bus with an invented logind:

|Check|Result|
|---|---|
|200 `Lock` signals from ten sessions|all arrived. The slowest took 0.1 ms with `zbus`, and 1.5 ms with `dbus`, where the invented logind only looked every 1 ms|
|Letting sleep go on|seen at the next look after Aether let go|
|A forged signal to everyone|did not arrive|
|A forged signal sent straight to Aether|arrived, so the sender has to be checked|
|The bus stops|noticed within 4 ms, and the program keeps running|

On the real system bus, connecting and asking logind to wait took 16 ms with `dbus` and 18 ms with `zbus`, as a normal user. logind listed the request, and it was gone after letting go. The longest wait set on this laptop is 5 s.

The source of `swayidle`, `swaylock` and GNOME's lock screen and the manual of logind were read directly.

**Not tried:** a real screen lock, a real suspend, and a restart of logind.

## Tests

The end-to-end tests get a private bus with an invented logind. They have to show: a `Lock` from any session locks, sleep waits until the store is closed, a wake-up asks logind to wait again, a forged signal does nothing, `unlock` fails without logind, a lost bus or logind locks and a new connection allows unlocking again, and a signal during an unlock wins.

All of these pass ([T42](../logs/index.md)).

**Still to do** by hand, together with the user: lock the screen once and close the lid once.

## Decided

The user chose the recommended answer to all three questions: lock at every screen lock and every suspend, refuse to unlock without logind, and use `dbus` 0.9.12.
