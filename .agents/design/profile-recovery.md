# A real profile with a recovery code • approved • 2026-12-23

Approved in [ADR-0015](../decisions/ADR-0015-profile-recovery.md) and done ([T41](../logs/index.md)). It changes the [commands](../../crates/daemon/src/main.rs) and the [storage crate](../../crates/storage/src/profile.rs). No schema change and no new dependency.

## Problem

This describes the program before the change.

- **`aetherd init` throws the recovery code away.** Who forgets the passphrase loses everything that is only in the profile: waiting mail, unsent changes, accounts and later drafts.
- **No command uses a code.** The storage crate can set a new passphrase with it, also if `key.db` is lost, and tests cover that. Nothing calls it.
- **Every profile is a test profile.** It is stored as `aether-synthetic-v1`, and each session adds two invented accounts to it.

## Design

### 1. The code is shown once, and a profile counts only after it was typed back

|Command|Reads from the pipe|Does|
|---|---|---|
|`aetherd init`|passphrase|makes a profile in `profile.new` and prints the code|
|`aetherd confirm`|code|opens the new profile with the code and renames the folder to `profile`|
|`aetherd recover`|code, new passphrase|sets a new passphrase, also if `key.db` is lost|

- **No other command looks at `profile.new`.** Without `confirm`, `unlock` and `account add` say that there is no profile. So no mail and no password can get into a profile whose code nobody saved. The folder's name says it all, so the profile needs no mark for it.
- **`confirm` is a real test.** It opens the profile with the code and does not just compare two texts.
- **`init` can be repeated** until then, for example if the terminal was closed too early. It replaces `profile.new`, which holds nothing yet. Once `profile` exists, `init` refuses.
- **Only the code goes to standard output,** the explanation goes to standard error. The code can then be read on the terminal or piped into a password manager.
- `recover` works on a locked profile only, like `aetherd account`. If `key.db` is missing, `unlock` says so and names `recover`. Before, it said that there is no profile.

### 2. The code is easy to copy

It was 64 hexadecimal characters in one piece. It is still the same key, shown in groups of four:

```
0a1b-2c3d-…-9f8e
```

That is 79 characters, so it fits on one line of a terminal. Hexadecimal has no letters O or l that look like a digit. When a code is read, dashes, spaces and upper case do not matter. Before, a code in upper case was refused as wrong.

systemd shows its [recovery keys](https://github.com/systemd/systemd/blob/main/src/shared/recovery-key.c) in a similar way: also 256 bits as 64 characters, in groups of eight with dashes. [Signal](https://support.signal.org/hc/en-us/articles/9708267671322) uses 64 characters too and asks the user to confirm them during the setup.

### 3. The real profile gets its own place

- **Folder:** `~/.local/share/aether/profile`, and `aether` instead of `aether-synthetic` for the sockets. A synthetic profile stays where it is and is not opened any more. There is none on this computer.
- **The two invented accounts** run only with `aetherd serve --synthetic`. The tests of the whole program need them.
- **`--sync` stays** until Aether locks with the desktop session. This does not approve real accounts.

## Limits

- **The code does not replace a backup.** It opens the files, but does not bring them back after a disk failure.
- **Nobody can check that the code was written down.** Pasting it from the terminal also confirms it.
- **The terminal keeps the code** in its history until it is closed. `init` says so.
- **A code cannot be withdrawn.** Who has seen it can open every copy of the profile, also after a new passphrase. That needs a new key for the whole profile.
- **The passphrase is the weak point.** Someone with a copy of the files can guess it offline, and Aether accepts every passphrase that is not blank. A minimum length is a decision of its own.
- A wrong code and a damaged profile look the same. The message names both.

## Left out

Both are small and can follow at any time, because `key.db` holds the code:

- showing the code again to someone who knows the passphrase
- changing the passphrase without the code

## Rejected

- **Only print the code, without confirming it.** Simpler, but a code that was never saved shows only when it is needed.
- **One command that asks on the terminal.** Nicer to use, but it needs hidden input on a terminal, and the graphical program will ask in its own way later.
- **A mark in the profile that the code is confirmed.** Needs a schema change, and every command would have to check it.
- **24 words instead of characters.** Easier on paper, but it needs a list of 2,048 words.
- **Check digits.** They would tell a typing error from a wrong code. Trying again takes a second, so they are not worth it.
- **Real and synthetic profiles side by side.** Two places and a switch in every command, only for tests.

## Checked before building

On the development laptop, release build, synthetic profile:

- `create` takes 1.0 s and `recover` 0.9 s. A code with one wrong digit is refused after 0.3 s and changes nothing.
- Renaming the folder works while the profile is open and locked by Aether. Renaming onto an existing profile fails, so `confirm` can never replace one.
- The code of systemd and the support page of Signal were read directly.

## Tests

The [end-to-end tests](../../crates/daemon/tests/daemon.rs) run the real program: init, confirm, lose `key.db`, recover. They show: nothing but `init` and `confirm` touches an unconfirmed profile, a wrong code confirms nothing and changes nothing, `init` never replaces a confirmed profile, a code with other spacing or upper case works, and the code appears nowhere in the files.

**Crashes** were tried by hand. The program was killed at 95 points during `init`, `confirm` and `recover`. Each time there was either no profile or a usable one, and after a killed `recover` exactly one passphrase worked. Lost power was not tested.
