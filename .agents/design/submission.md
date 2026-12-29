# Outgoing mail (backlog F) • approved • 2026-12-22

Approved with its six decisions in [ADR-0007](../decisions/ADR-0007-outgoing-mail.md). This turns the [submission exception](sync-engine.md#submission-exception) into a contract for storage, the daemon and adapters. Evidence: [D13–14](../research/protocol-trials.md#d13--smtp-recipient-accounting-and-lock-timing) (SMTP recipient accounting and loopback trials), [P2 and P4](../research/protocols.md) (RFC 5321 and 8621), the [ADR-0006](../decisions/ADR-0006-lock-follow-ups.md) rule for a submission in flight on lock, and the `submission` relation in the [data model](data-model.md).

## Goal and limits

A persistent outbox (R2) that never loses a send, never sends twice without the user's explicit choice, and records each recipient's outcome. It must survive a crash, a lock and a restart. Backlog F's acceptance: partial recipients and unknown outcomes never duplicate automatically.

Not part of F: composing MIME and managing drafts (backlog J), the outbox UI (J), and copying to Sent on generic IMAP servers (backlog I). The caller hands F a finished message.

## Model

Three new tables in schema v3. Everything lives in the encrypted profile.

|Table|Holds|
|---|---|
|submission|account, a 16-byte ID chosen by the caller (deduplicates a double-clicked Send), envelope sender, frozen message in 1 MiB encrypted chunk rows, size, creation time|
|submission_recipient|submission, envelope address, state, attempt count, next due time, last SMTP code and enhanced status code|
|submission_attempt|submission, attempt number, phase (`prepared`, `sending`, `done`)|

- **Frozen message.** The caller builds the MIME once, including Message-ID and Date and excluding any Bcc header, and the store keeps those exact bytes. A retry or a resend after an unknown outcome sends the same bytes. The size is checked against the server's SIZE limit before DATA, with a hard cap to be decided (see the end).
- **Recipient states.** `queued`, `accepted`, `refused` (permanent), `deferred` (retry later), `unknown` and `canceled`. Only `queued` and `deferred` recipients that are due are ever sent automatically.
- **Reply text is not stored.** SMTP reply text can echo addresses. Only the numeric code and the enhanced status code are kept.
- **Independent from the intent queue.** Flag and move intents are FIFO per scope, and an uncertain head blocks the rest. Submissions do not block each other: one unknown send must not hold back an unrelated message. Within an account, one attempt runs at a time.

## SMTP lifecycle

Nothing goes on the wire before the state it would change is durable.

|Step|Durable before the next step|
|---|---|
|1. Send (UI command)|submission and recipients `queued`, before the UI is told the message is queued|
|2. Claim|new attempt in phase `prepared` for the due recipients|
|3. Connect, EHLO, AUTH, MAIL FROM, RCPT for each, DATA|nothing, because no content has been sent|
|4. Reply 354 to DATA|**writer acknowledgement:** attempt becomes `sending` and records the recipients that got 250 to RCPT. A 5xx to RCPT becomes `refused` and a 4xx becomes `deferred` with a due time. The network task waits for this commit before sending content (D13)|
|5. Content and terminator|nothing new, because the attempt is already `sending`|
|6. Final reply|recipients become `accepted` (250), `deferred` (4xx) or `refused` (5xx), and the attempt becomes `done`|

If no recipient got 250, the client sends QUIT without DATA and the attempt is `done`. After a crash or lock, recovery runs once at unlock:

|Attempt phase at recovery|Its recipients become|Why|
|---|---|---|
|`prepared`|`queued`|no content was sent (D14: a disconnect before 354 is retryable)|
|`sending`|`unknown`|content may have been accepted (D14: a lost final reply, or a crash after 250 before the commit)|

`sending` deliberately includes attempts where the connection dropped between the acknowledgement and the first byte. Treating those as unknown costs the user a question. Treating them as unsent would risk a duplicate.

## JMAP lifecycle

1. **`prepared`:** upload the frozen bytes and create the Email in Drafts with `$draft`. A lost reply here cannot send anything. Before creating it again, look for an existing copy by its Message-ID header. If none is exactly this message, store another one ([ADR-0007](../decisions/ADR-0007-outgoing-mail.md#drafts-over-jmap--2026-12-22)).
2. **`sending`:** recorded for all recipients before the EmailSubmission/set request leaves, because one request hides the SMTP phases. Use `onSuccessUpdateEmail` to move the Email to Sent and remove `$draft`.
3. **Reply:**
   - `created` → `accepted`
   - `notCreated` → `deferred` for rateLimit; `refused` for tooLarge, forbiddenFrom, forbiddenMailFrom, forbiddenToSend, invalidRecipients or noRecipients
   - no reply → `unknown`
4. **Evidence after a lost reply** comes from EmailSubmission/query filtered by Email ID and identity, followed by EmailSubmission/get. Only one final record matching the account, Email, identity and envelope can confirm acceptance. Missing evidence leaves the outcome `unknown`, because servers may delete old submission records.

## Unknown outcomes

Never resolved automatically, except by JMAP evidence that is positive and specific. The outbox says which recipients may have received the message. The user can:
- **mark as sent**
- **cancel**
- **send again** to those recipients, after a warning that some may get it twice. The resend uses the same frozen bytes and Message-ID, so receiving systems that deduplicate by Message-ID can suppress the copy. That deduplication is reported for some providers but not verified here.

A Sent copy that the server filed itself is evidence that it accepted the message, on providers that do this (to be checked per provider). It is shown to the user, but the decision stays theirs.

## Retries

- Only `deferred` recipients are retried, each with a persisted due time using capped full jitter and the provider's delay floor ([sync-engine §6](sync-engine.md)).
- The bound is per recipient: proposed 8 attempts over about 24 hours, then "still not delivered, your decision".
- An authentication failure pauses the whole account and asks for reauthorization, so failures don't pile up.
- A 5xx is never retried automatically.

## Lock and shutdown

This is the ADR-0006 rule made concrete. It changes the ADR-0005 lock order only while an attempt is inside the commit window.
1. Lock first stops new attempts and makes the writer refuse new acknowledgements. A `prepared` attempt is cancelled at once, and its recipients stay `queued` with no content sent.
2. An attempt in `sending` gets the grace period (1–2 s to start with) for its final reply and that reply's commit. The store stays open meanwhile.
3. Then lock continues as today: set `lock_requested`, interrupt the writer, close the store, cancel the network. An attempt still waiting recovers as `unknown`.

**Writer priority.** The event queue is FIFO. A final reply queued behind 8 sync pages, each of which can take over a second, would miss the grace period. Submission events therefore go through their own channel, and the writer drains that channel first.

## Security and privacy

- Addresses and message bytes exist only in the encrypted profile. Status and diagnostics show counts and states, never addresses, subjects or reply text.
- Bcc recipients exist only in the envelope.
- **TLS:** implicit TLS on port 465 is preferred, as RFC 8314 recommends. STARTTLS on port 587 is used only when the server offers it, and is required: never fall back to plaintext. STARTTLS has had reply-injection bugs. Lettre's [RUSTSEC-2026-0560](../research/rust-ecosystem.md) is fixed in 0.11.24, and 0.11.26 is pinned.
- **TLS stack:** use rustls, which jmap-client already brings into the trial lockfile with aws-lc-rs, so there is one TLS stack for JMAP and SMTP. That is a dependency decision for step 3 below.
- **Authentication:** XOAUTH2 or OAUTHBEARER for Gmail and Microsoft. PLAIN over TLS for app passwords (iCloud, Fastmail SMTP). Credentials come from secure storage ([authentication](authentication.md)) and never reach logs or replies.

## Retention

- Once every recipient is final (`accepted`, `refused` or `canceled`), delete the message chunks (in cleanup turns since T21). On generic IMAP that waits until the Sent copy is handled. The submission row stays without content, for deduplication.
- An account cannot be purged while any of its submissions is unfinished ([security](security.md)).

## Implementation steps

Each step needs approval of this proposal. Step 3 also needs a dependency approval.
1. **Storage:** schema v3, the outbox API (queue, claim, acknowledge, finish, resolve, list) and recovery at unlock. A model test crashes at every boundary and checks that no recipient ever goes from `sending` back to `queued`.
2. **Daemon:** a submission task against the D14 loopback SMTP script, without TLS. Lock grace, the priority channel and process-exit crash tests.
3. **Transport:** lettre in the workspace with TLS, AUTH, SIZE and the 465/587 policy.
4. **JMAP submission:** after the backlog C adapter contract.

## Acceptance tests

- A crash before the acknowledgement, after it but before content, after the terminator, and after 250 but before the commit each recover to the state in the tables above.
- A lock in each phase, with the grace period both met and missed.
- Mixed 250, 450 and 550 RCPT replies and final 451 or 554 replies. Only deferred recipients are retried, the retry bound holds, and due times survive a restart.
- Sending the same ID twice queues one submission. The same ID with different content is rejected.
- No address or message byte appears on disk in plaintext (as in the existing canary test), or in status or diagnostics.
- JMAP: a lost EmailSubmission reply, followed by a query that finds the submission and one that does not.

## Decisions needed

1. Approve this model and lifecycle.
2. Schema v3: extend the synthetic-profile exception to refuse v2 profiles instead of migrating them. Only disposable profiles exist.
3. Retry bound for deferred recipients: 8 attempts over about 24 hours is proposed.
4. Hard size cap for a frozen message: 50 MiB is proposed, lower if the server's SIZE says so.
5. Undo send: optionally hold a queued message for a few seconds before claiming it. Proposed as off in F, with the delay left to the UI work in J.
6. Whether a resend after an unknown outcome reuses the same Message-ID (recommended).

## Step 1 implemented • T19 • 2026-12-22

[outbox.rs](../../crates/storage/src/outbox.rs) and schema v3. Differences from the text above:
- One attempt per submission runs at a time, so its phase and number live on the `submission` row, and a `sending` flag marks the recipients the attempt holds. That is two tables plus the chunks, not three.
- Recovery runs whenever a profile opens (create, unlock, recover), so no caller can skip it. An interrupted attempt still counts, and recovery defers a recipient that has used all 8 (T20), so the user can send again.
- The API is `queue`, `claim_submission`, `begin_content` (after 354), `end_attempt` (`Final`, `Unknown` or `NotSent`), `resolve_recipients` and `outbox`. The caller supplies time as Unix seconds. A forward clock jump makes a retry early, and a backward jump makes it late. Since [T91](../logs/index.md#t91--the-rest-of-the-audit) `limit_waits` keeps that within the longest wait that is ever asked for.
- An attempt carries at most 100 recipients (the RFC 5321 minimum). Addresses with control characters or angle brackets are refused, so they cannot inject SMTP commands.

Limits: no daemon or network integration yet (step 2). The whole frozen message is read into memory for an attempt (at most 50 MiB). Finished submissions stay listed with their recipients, without the message bytes, until a retention design exists. The cap of 1,000 recipients per message is marked `shortcut:`.

## Step 2 implemented • T21 • 2026-12-22

[outbox.rs](../../crates/daemon/src/outbox.rs) in the daemon runs one task per account on the network thread. The task asks the storage thread for each durable step (claim, begin, end) and sends content only after `begin` is committed. `Transport` is the seam for step 3: `open` covers everything through the reply to DATA, and `content` sends the message. Only tests implement it, with a small plaintext SMTP client, so no dependency was added. The daemon binary has no transport and sends nothing.

Lock, in order:
1. The writer finishes or is interrupted in its current step, then stops taking events. A prepared attempt gets no acknowledgement any more, so it cannot send content.
2. If content may have been sent, the store stays open for up to 2 s for the final reply. Otherwise it closes at once.
3. The store closes, and the network is cancelled as before.

An interrupt never hits the commit of an outcome. The lock path and that commit share a mutex.

Differences from the text above:
- Deleting the message bytes is no longer part of the outcome's commit. It took 0.95 s for 40 MiB on this host and delayed a lock by over 2 s in a test. The writer's cleanup turns now delete 1 MiB at a time, and a lock leaves the rest for the next session.
- Retries double from 15 minutes with jitter in the upper half, instead of full jitter. The 7 waits take 16 to 32 hours, 24 on average. Full jitter could use up all 8 attempts within minutes.
- A reply outside the protocol (for example 354 as the final reply) makes the outcome unknown, or deferred if no content was sent.

Limits:
- A failed connection counts as an attempt, so a laptop that stays offline for about a day uses up all 8. The user can then send again. Detecting that the host is offline is left to step 3.
- A new message wakes the task, which then knows when the next one is due. Otherwise it looks every 30 s.
- Opening is bounded at 5 minutes in total. The transport bounds the content (step 3).
- A storage error during a step shows as `outbox=storage-error` in status until the next unlock.

## Step 3 implemented • T23 • 2026-12-22

[smtp.rs](../../crates/daemon/src/smtp.rs) implements `Transport` with lettre ([dependency record](../decisions/ADR-0007-outgoing-mail.md#smtp-dependency--2026-12-22)). It sends MAIL, RCPT and DATA itself, so every recipient's reply is known before any content.

- **TLS:** implicit TLS or STARTTLS, chosen per account. Without STARTTLS on offer, or with a certificate that is untrusted or for another name, nothing but EHLO is sent. There is no plaintext mode and no option to skip verification.
- **Login:** AUTH PLAIN for app passwords and XOAUTH2 for tokens. lettre has no OAUTHBEARER.
- **Refused login:** the account's task stops until the next unlock, and status names it, as in `outbox=3:login-refused`. The message that was tried is deferred and the others keep their attempts. A temporary failure (454) is an ordinary retry.
- **SIZE** comes from a second EHLO, because lettre does not keep it. A message over the server's limit is refused without being sent.
- **Refusals by the client** use the code a server would send, so they need no new state: 552 5.3.4 too large, 554 5.6.3 needs 8BITMIME, 553 5.6.7 needs SMTPUTF8, 553 5.1.3 and 5.1.7 for something that is not an address.
- **Time limits:** 3 minutes without progress on a 64 KiB block, and 10 minutes for the final reply (RFC 5321). Giving up on either is unknown.
- **Privacy:** EHLO says `[127.0.0.1]`. Reply text is dropped after its codes are read.

Limits:
- The daemon connects for stored accounts ([ADR-0008](../decisions/ADR-0008-account-passwords.md)), but no command queues mail yet, so it still sends nothing. Token refresh waits for OAuth accounts.
- A TLS or connection failure is retried like any other and uses up one of the 8 attempts. If the certificate was the reason, status says so, as in `outbox=3:untrusted-certificate`, until a later attempt gets past it.
- lettre does not wipe its copy of the credentials from memory. The transport keeps its own copy in a wiped buffer and makes lettre's only for the AUTH command.
- An upload that breaks off before the end is unknown, although the server cannot have accepted it. This follows the lifecycle above and could be refined.
- Tested only against a scripted loopback server, never a real one.

## Step 4 • Loopback JMAP submission

Implemented for synthetic accounts in [the JMAP transport](../../crates/daemon/src/mailbox/jmap/submission.rs) and [the account task](../../crates/daemon/src/mailbox.rs). See [D29](../research/protocol-trials.md#d29--jmap-submission) and [T29](../logs/index.md). No schema change or new dependencies.

The transport looks for one matching sender identity and unambiguous Drafts and Sent roles. It uploads the frozen bytes to an address that the [login may go to](connections.md#jmap-discovery-and-login) and checks account, size and media type. The receipt for storing the draft must show the same size. It may show another blob ID, as at Stalwart ([D33](../research/protocol-trials.md#d33--the-jmap-adapter-against-stalwart)). Message-ID search narrows draft candidates. If any of them has a visible earlier submission, the attempt is deferred. Otherwise a draft with the same blob, draft keyword and mailbox is reused, and without one the message is stored again. A server may assign a different blob ID to identical bytes, so another draft can be needed for the same message.

Limits of drafts:
- Every attempt can leave one behind, so up to 8 per message, and up to 8 more each time the user sends it again. Nothing removes them, because a draft that differs may be the user's own edit. The user can see them, and could send one by hand from another client.
- More than 64 matching drafts defer the attempt.
- A server may refuse a second message with the same Message-ID ([RFC 8621 §4.8](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.8)). There the attempt is still deferred, until the user decides after 8 of them.

The writer commits `sending` before delivery. The envelope contains only the recipients in the claim, including any Bcc recipients. A successful creation counts as accepted independently of filing. A rate limit pauses the login. A specific `notCreated` rejection defers delivery. A method-level rate limit without a creation receipt leaves the outcome unknown. A lost reply permits one fresh discovery, one EmailSubmission/query and at most one EmailSubmission/get. Only a single final submission matching account, Email, identity and the exact envelope confirms acceptance. A server that normalizes the envelope or discards records can leave a send unknown. An HTTP pause during delivery leaves it unknown and stops further requests, including evidence checks.

The attempt stays in `sending` during readback. If lock grace expires or the process exits, existing recovery makes it unknown. The remote Email ID is held only in memory. No evidence lookup resumes after a restart. Never resend automatically. The fixture accepts a single unfolded Message-ID in a UTF-8 header block within 64 KiB, rejects Bcc headers and copies the bounded message once for upload. Large accounts can exceed a single Identity/get or Mailbox/get. Resolve these limitations before live use. There is no user-visible filing repair yet.
