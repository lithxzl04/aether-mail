# The copy a migration keeps • approved • 2026-12-23

Approved in [ADR-0014](../decisions/ADR-0014-migration-copy.md) and done ([T40](../logs/index.md)). It changes the [storage crate](../../crates/storage/src/profile.rs) only. No schema change and no new dependency.

## Problem

This describes the program before the change. [Opening a v6 profile](encrypted-storage.md#migration) turns it into v7 and first keeps the old file as `profile.v6.db`. Three things are wrong with that copy:

- **Nothing deletes it.** It holds the mail and passwords of that time.
- **It breaks a promise.** A removed account or a replaced password is overwritten in `profile.db`, but stays in the copy.
- **Going back can send mail twice.** Mail that was waiting in the copy, and was sent since, would be sent again.

**It does not block real accounts.** `init` only makes synthetic profiles, and the first real one will start at v7 or later, without a copy. The rule has to exist before the next schema change after that. The message list will probably need one, for sender and date.

## Design

The copy is only there in case the new version turns out to be bad. Mail can be fetched again from the server. Mail waiting to be sent, unsent flag changes and accounts cannot. So the copy is useful for a few days and a burden after that.

1. **It goes after 7 days,** at the first unlock from then on, once the profile has opened. The file's own time says when it was made, so nothing new is stored. If the clock says that it was made in the future, it goes too. If it cannot be deleted, the unlock still succeeds and the next one tries again.
2. **It goes at once when an account is removed or its password is changed.** It is deleted just before that change is committed. If it cannot be deleted, nothing is changed and the command fails. Success then means that both are gone.
3. **Going back never sends by itself.** While the copy is made, all mail in it that waits to be sent is marked as `unknown`. Aether never sends such mail on its own. The store lets the user mark it as sent, cancel it or send it again ([rules](submission.md#unknown-outcomes)), and v6 knows that state too. No command offers these choices yet, for any mail.

The next migration uses the same rules for its copy.

**Addition for v9** ([ADR-0022](../decisions/ADR-0022-message-text.md)): v8 can hold moves and deletions that wait. In the copy they are marked as given up, for the same reason as mail. Flags still go on, because a wrong one is easy to change back.

**Addition for v11** ([ADR-0034](../decisions/ADR-0034-calendar.md)): v10 can hold sent mail whose copy still has to go into the folder for sent mail. In the copy of the profile that is marked as failed, or after going back it could be filed a second time. **For the next version:** from v11 on a copy holds the secret links of calendars. Removing a calendar then has to delete the copies too, as removing an account does. Now it does not, because no copy of today has one.

## Limits

- An unlocked daemon does not check the age. The copy can stay longer than 7 days until the next unlock.
- Deleting a file does not erase it from an SSD, a file system snapshot or a backup. What is left there is encrypted, but with the key that the profile still uses. This is already so for old pages of the profile.
- Mail that was never sent also shows as `unknown` after going back. The user has to decide about each one. That is safer than guessing.
- Going back still loses everything since the migration, and there is still no command for it.

## Rejected

- **Delete it right after the migration.** Simplest, but a mistake in a migration often shows only when the program is used.
- **Keep it until the user deletes it.** Nobody remembers a file that they never see.
- **Delete it when the first message is sent.** This also avoids sending twice, but the copy could be gone after a minute.
- **Give the copy its own key, and delete the key.** This would also erase what an SSD keeps. The same old pages of the profile stay there anyway, so it helps only together with a new key for the whole profile.
- **Remove the v6 migration,** because no real v6 profile exists. Less code, but the next migration needs the same steps and tests.

## Checked before building

- The time of a copied file is the time of copying, also after renaming it. Tried on btrfs.
- Only `queued` and `deferred` recipients are ever claimed for sending, in v7 and in the last v6 version. Read in the source.

## Tests

The tests show: a copy younger than 7 days stays and an older one goes, removing an account or changing a password deletes it or changes nothing, and a restored copy sends nothing until the user decides. SQLite's journal for the change in the copy stays in memory, because after a crash a journal file would be applied to the next copy. No test covers that.

The last v6 version was also run on a restored copy. It sent nothing until the message was released by hand. Without the marking it would have sent it a second time.
