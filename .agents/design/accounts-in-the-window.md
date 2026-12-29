# Adding and removing accounts in the window • approved • 2026-12-24

Approved in [ADR-0025](../decisions/ADR-0025-accounts-in-the-window.md) and built ([T59](../logs/index.md)). The code is in [main.rs](../../crates/daemon/src/main.rs) (`Vault::change`), [accounts.rs](../../crates/daemon/src/accounts.rs) of the daemon and [accounts.rs](../../crates/window/src/window/accounts.rs) of the window.

## Problem

Accounts can only be added and removed in the terminal, while Aether is locked ([ADR-0008](../decisions/ADR-0008-account-passwords.md)). The window shows neither the accounts nor that a server refused a login or has an untrusted certificate. That is only in `aetherd status`.

ADR-0008 kept account passwords off the control socket and said that a window "will need another way".

## Comparison

||`mail.sock`|The window runs `aetherd account`|`control.sock` with the passphrase (chosen)|
|---|---|---|---|
|Who may change accounts|every program of the user while Aether is unlocked|who knows the passphrase|who knows the passphrase|
|New protocol|yes|none|two commands|
|Which profile|the daemon's|**that of the window's `XDG_DATA_HOME`**, which can be another one|the daemon's|
|A screen lock in the middle|safe|**the window's own unlock can come after it**|safe, because the daemon does it all in one go|

The passphrase already crosses `control.sock` and opens every stored password. So an account password beside it tells nobody more than they could get already.

## Protocol

Two commands on `control.sock`, 5 to add and 6 to remove. The body has one value per line, in the order that the terminal takes them:

|Command|Lines|
|---|---|
|5|passphrase, the account's password or token, and then the arguments of [`aetherd account add`](ipc.md), each on its own line|
|6|passphrase, address|

[Calendars](calendar.md#step-2--calendars-from-a-link--2026-12-30) are changed in the same way: 7 with passphrase, secret link and name, and 8 with passphrase and name.

The body has at most 20 KiB. No value can contain a line break, because the profile refuses control characters.

|Reply|Meaning|
|---|---|
|`unlocked`|changed, and Aether is unlocked again|
|`locked`|changed, and Aether is locked, usually because a lock came meanwhile|
|`error …`|not changed. The status says whether Aether is unlocked|

## In the daemon

1. Read the request and check everything that needs no profile. Check the passphrase with `key.db`. Up to here nothing was closed, so a typo costs nothing.
2. Close the session as a lock does. Only an unlocked Aether is changed. Otherwise a request that arrives just after a screen lock would unlock it again.
3. Open the profile, change it and close it.
4. Unlock again, also if the change was refused.

**A lock always comes last.** It interrupts the change, which then leaves the profile as it was, or it closes what was just unlocked.

The terminal and the socket use the same code for the checks and the change.

## In the window

- **`a` on the page with the mailboxes shows the accounts,** each with its state in words. While this page is open the window asks for the status every 2 seconds, because a refused login changes nothing in the profile that could tell it.
- **`a` there adds one.** The form has IMAP with SMTP, JMAP with a password and JMAP with a token. A user name that is left out is the address. An address at `gmail.com` or `googlemail.com` fills in the servers if both are empty, and another address takes them out again. What somebody typed stays.
- **`d` removes the selected one.** It says what is lost and asks for the passphrase, which is the confirmation.
- **A lock empties the form.** The passphrase is dropped after every try.
- The daemon gets one more state, `fetching`, from the first answer about the folders until everything is here. So a new account shows that its login worked long before a large mailbox is complete.

## Limits

- Every change stops downloads and ends all connections for a moment.
- Without `serve --sync` nothing is contacted, so no login is checked. A wrong SMTP password shows only when mail is sent.
- Other commands on the control socket wait while a large account is removed. A lock does not.
- Not included: changing a password, looking up servers by the address, OAuth, and accounts that only send. The terminal still does the first and the last.
