# ADR-0024 • The first account at a hosted provider

2026-12-24. Accepted. The user chose Gmail and approved connecting to its mail servers.

## Decision

1. **A new Gmail account without real mail.** Never the user's own account, and no other provider yet. Each further one needs a new approval.
2. **IMAP and an app password.** That needs two-step login at Google. OAuth stays open ([V5](../research/providers.md#v5--first-account-and-oauth--2026-12-24)).
3. **The user types the app password into their own terminal.** It never goes into the repository, a note, a log or a conversation with an agent. The address is not written down here either.
4. **A profile of its own,** apart from any other. The local script `.cargo/gmail-trial/gmail.sh` makes, starts and removes it.

This is an exception to the rule that no real mailbox is used. `aetherd serve --sync` stays the only way to contact a server.

## Changed on the same day: an existing account, for reading only

The account that was connected is not new. It has a few thousand real mails. The user was told and approved to keep using it, **for reading only**:

- Steps 2 to 4 below are not tried with it. They wait for a new account without real mail.
- An agent looks only at counts and errors, never at a sender, a subject or a text. Numbers in the notes are rounded.
- Opening a mail in the window still marks it as read at Gmail. The user knows that.

## Changed on 2026-12-26: the same account for changes too

An agent proposed a new Gmail account to try sending, moving, deleting and `IDLE`. The user decided to use the existing one instead ("use the current email address as the test subject"). This replaces "for reading only" and the wait in the section above. It needs the build with writing mail and `IDLE`, so the profile of the trial becomes v10.

The mail in it is real, so these limits stay:

- **A trial acts only on mails that it sent itself,** from the account to the same account, with a random code in the subject. A script checks the code and the sender right before every change.
- **Nothing is sent to anybody else.**
- **An agent still looks only at counts, errors and its own mails,** never at another sender, subject or text.
- **The user types the passphrase.** Without that nothing starts.
- **What stays behind** is told to the user: archiving makes a label `Archive`, which Aether cannot remove.

## Why not Fastmail first

V5 recommended it, because it has JMAP and IMAP. Gmail has only IMAP and no QRESYNC. The user wants Gmail, it costs nothing, and it has something no local server has: labels.

## What is tried

In this order. The next step starts only if the one before went well. Every result is compared with Gmail's own website.

1. **Reading:** login, the list of folders and their roles, sender and subject, text, HTML, attachments.
2. **Changes that are easy to undo:** read, unread, star.
3. **Moves:** archive, delete, `z`, and back to the inbox. Which labels does the message have afterwards?
4. **Deleting for good,** with one message made for it. Is it gone from `All Mail` too?
5. **Saving attachments,** also a long one, compared byte for byte with the original.
6. **Over a day:** new mail, a lock, a suspend, another network.

## What is expected to go wrong

- **Every message comes at least twice,** because `All Mail` contains all of them and Aether syncs every folder. Google names [2,500 MB of IMAP download a day](https://knowledge.workspace.google.com/admin/gmail/gmail-bandwidth-limits?hl=en) for Workspace. So a large mailbox has to wait until it is decided what happens with `All Mail`.
- **Archiving makes a label `Archive`** ([design](../design/moving-mail.md)).
- **What a move into the trash does to the other labels** is known from forum answers only.

Rollback: stop the daemon, remove the trial profile, revoke the app password at Google. The mail stays at Gmail as it is then.
