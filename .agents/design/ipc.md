# Proposed IPC trial

[L1](../research/linux-integration.md). Compare a private Unix stream socket in XDG_RUNTIME_DIR with session D-Bus. Socket allows bounded paged results and attachment streams without assuming a bus but requires framing, peer checks, activation and version handling. D-Bus offers discovery, signals and service activation with bus dependency and policy complexity. Use desktop bus integrations independently.

Trial socket with owner-only directory and endpoint, peer UID checks both ways, bounded frames, deadlines, version negotiation, request UUIDs and account-scoped authorization. Reject mismatches before writes. Resume from revision or requery on event gap. Backpressure slow readers without delaying commits. Avoid direct GUI DB access because it couples migrations and bypasses policy. Same UID malware remains a risk.

## Implemented control protocol v1

[Daemon and controller](../../crates/daemon/src/main.rs) use XDG_RUNTIME_DIR/aether/control.sock. The runtime root and private subdirectory must be owned by the current effective user with no group or other permissions. Both ends verify peer UID. The socket is 0600. A directory lock prevents a second service replacing the active endpoint. Only stale socket nodes are removed. This cannot distinguish malicious programs running as the same UID.

One request per stream. Four header bytes encode version 1, command (1 status, 2 unlock, 3 lock, 4 stop) and a big-endian u16 body length. Only unlock takes a nonempty UTF-8 passphrase of at most 4096 bytes. Input deadline is two seconds for the whole frame. Invalid frames are closed. Replies are newline-terminated status text without mail or secrets. Failed unlocks reply with a fixed cause (wrong passphrase or damaged, in use, unsafe permissions, no SQLCipher, unsupported version, not found, `key.db` missing), and the controller prints it. Transient accept errors are skipped. Dropping a session locks it. Status ends with the accounts whose mail is not sent, as in `outbox=3:login-refused,4:storage-error,5:untrusted-certificate`: a server refused the account's credentials, or a step of sending could not be stored, both until the next unlock, or the server's certificate was not trusted at the last attempt. An account that synced shows `synced@N` and may add `refused-N` (changes the server refused), `review-N` (changes that are uncertain or blocked) and `no-access-N` (folders that are gone). Otherwise it shows `backoff-N`, `protocol-error-N`, `untrusted-certificate`, `storage-error`, `paused` or `login-refused`. Status can also be `locking` (the store may still be open) or `stuck` (the store is closed but old network work is still running). The controller caps replies at 4096 bytes and uses a 15-second read timeout. Recheck status after ambiguous disconnects. No protocol for durable mutations, event streams or general queries yet.

`init`, `confirm` and `recover` run locally ([design](profile-recovery.md)). The profile is `aether/profile` under XDG_DATA_HOME or ~/.local/share.

|Command|Piped lines|Does|
|---|---|---|
|`init`|passphrase|makes `aether/profile.new` and prints its recovery code. Replaces an unconfirmed profile, never a confirmed one|
|`confirm`|code|opens the new profile with the code and renames it to `profile`. No other command uses `profile.new`|
|`recover`|code, new passphrase|sets the passphrase of a locked profile, also if `key.db` is lost|

Secrets are never arguments. `aetherd serve --synthetic` adds two invented accounts, for tests.

`aetherd account list|add|password|remove` also runs locally, on a locked profile, and fails with "profile in use" otherwise ([ADR-0008](../decisions/ADR-0008-account-passwords.md)). It reads the passphrase from the first piped line, and `add` and `password` read the account's password or token from the second. Changes apply at the next unlock. `list` never shows passwords. `remove` also deletes the synced mail. `remove` and `password` delete the [copy that a migration kept](migration-copy.md), or change nothing. Do not type secrets into the shell command itself, because the shell history keeps them. Use `read -rs` or a password manager. Lock closes storage and releases the profile lock, then cancels network tasks, and replies `locked` only once both are done.

`add` takes one of these after the address:

|Servers|Arguments|
|---|---|
|SMTP only|`HOST PORT tls\|starttls [USER]`|
|IMAP and SMTP|`imap HOST PORT smtp HOST PORT tls\|starttls [IMAP_USER [SMTP_USER]]`|
|JMAP with a password|`jmap HOST PORT password [USER]`|
|JMAP with an access token|`jmap HOST PORT token`|

A user name that is left out is the address. IMAP and JMAP always use TLS from the first byte. `aetherd serve` contacts neither. `aetherd serve --sync` does, for test accounts, and then they show in the status ([why](connections.md#accounts-in-a-session)).

lock.sock sits beside control.sock with the same mode and peer checks. Connecting is the whole request, and the daemon never reads from it, so stalled control clients cannot delay a lock. `aetherd lock` uses it. Command 3 on control.sock still works. If network work outlives the two-second deadline the reply is `error stuck`, and unlock is refused until it exits. A lock that arrives during an unlock makes that unlock fail.

A screen lock and sleep lock Aether too, through logind on the system bus ([design](session-lock.md)). While logind cannot be reached, `unlock` fails with "cannot reach logind, so a screen lock would be missed". The control socket appears after the first attempt to reach it, at most 5 seconds after the start.

A killed process can leave a socket, handled at next startup.
