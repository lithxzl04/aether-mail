# Research report • 2026-12-22

Review [architecture and approval questions](../architecture.md) alongside the [source ledger](references.md). All 38 named links and 22 required RFC texts returned HTTP 200 including redirects. This is a targeted source review. No exhaustive source audit, full errata analysis, dependency clearance or performance claim.

- [Clients C1–10](existing-clients.md) and [protocols P1–6](protocols.md) support separating remote identity from durable local intent. [Sync Y1–2](synchronization.md) argues against a single global cursor.
- [Providers V1–4](providers.md) constrain consent, deployment and recovery. [Calendar K1–5](calendar.md) separates sync from scheduling, and says which providers and packages are fit. [Booking B1–2](booking.md) identifies a cross-writer guarantee gap.
- [Dependencies D1–2](rust-ecosystem.md) show why exact releases matter for SMTP. [GUI G1](gui-frameworks.md) and [Linux L1–2](linux-integration.md) require hardware trials and pinned native dependency review.
- Access exceptions and substitutions are recorded under C10 and V3. S36 is a redirect page. S113 is a challenge despite HTTP success. Source links describe observed upstream behavior only.

[D3–8 protocol trials](protocol-trials.md) cover pinned library behavior, failed configurations, measured costs and provisional recommendations. [ADR-0002](../decisions/ADR-0002-encryption.md) resolves the encryption baseline.

[E2–5 encrypted storage evaluation](encrypted-storage.md) covers the pinned SQLCipher CLI, WAL recovery, FTS5, BLOBs and backup checks.

[E6 Rust linkage](encrypted-storage.md) confirms the SQLCipher build and demonstrates plaintext fallback in an unguarded SQLite control.

[E7 Rust storage implementation](encrypted-storage.md) and [ADR-0003](../decisions/ADR-0003-storage.md) supersede the trial-only status.

[D9 IMAP reconnect checkpoint boundary](protocol-trials.md#d9--imap-reconnect-checkpoint-boundary) records two passing parser probes and the remaining adapter recovery cases.

[D10 Bounding UID fallback](protocol-trials.md#d10--bounding-uid-fallback) covers parser limits, reversed ranges and sparse mailbox recovery costs.

[D11 Concurrent UID fallback changes](protocol-trials.md#d11--concurrent-changes-during-uid-fallback) records sequence-number ambiguity and proposed recovery checks.

[D12 Interrupted inventory and parser measurements](protocol-trials.md#d12--interrupted-inventory-and-parser-measurements) covers synthetic retry and stream RSS. [D13 SMTP recipient accounting](protocol-trials.md#d13--smtp-recipient-accounting-and-lock-timing) records Lettre 0.11.26 source findings and the proposed lock boundary.

[D14 SMTP loopback trials](protocol-trials.md#d14--smtp-loopback-trials) covers partial recipients, cancellation, lost replies, crash recovery and bounded retries.

[T14 inventory replacement](../design/inventory-replacement.md) compares row reuse, publication and bounded FTS cleanup.

[D15 JMAP batches and download limits](protocol-trials.md#d15--jmap-batches-and-download-limits) covers method errors, expired state, replay and unbounded buffering.

[D16 Bounded JMAP response bodies](protocol-trials.md#d16--bounded-jmap-response-bodies) tests early rejection, interruption and staging failure.

[D17 Shared accounts and small JMAP limits](protocol-trials.md#d17--shared-accounts-and-small-jmap-limits) covers split requests, account checks and nullable Mail capability loss.

[D18 JMAP session rediscovery](protocol-trials.md#d18--jmap-session-rediscovery) covers read replay after a limit change and rejection after access loss.

[D19 JMAP flag updates and partial results](protocol-trials.md#d19--jmap-flag-updates-and-partial-results) covers keyword removal, mixed receipts, stateMismatch and a lost reply.

[D20 Flag readback after a lost reply](protocol-trials.md#d20--flag-readback-after-a-lost-reply) covers uncertain writes, queued edits and delayed responses.

[D21 Bounded flag reconciliation](protocol-trials.md#d21--bounded-flag-reconciliation) covers rate limits, cancellation and review after three inconclusive reads.

[D22 Reconciliation state across restart and lock](protocol-trials.md#d22--reconciliation-state-across-restart-and-lock) covers the saved read budget, server wait and review status.

[D23 Saving the flag-write claim](protocol-trials.md#d23--saving-the-flag-write-claim) covers a lock during Email/set, a throttled write and a refused oversized request.

[D24 Chunked flag readback rounds](protocol-trials.md#d24--chunked-flag-readback-rounds) covers reads split by maxObjectsInGet, round budgets and a missing or zero limit.

[D25 One pause for the whole login](protocol-trials.md#d25--one-pause-for-the-whole-login) covers a server delay shared by sync, flag writes, flag checks and rediscovery.

[D26 Retry-After dates](protocol-trials.md#d26--retry-after-dates) covers delays given as dates, measured from the server's own Date header, and the httpdate review.

[D27 One page contract over the real store](protocol-trials.md#d27--one-page-contract-over-the-real-store) tests the adapter contract with JMAP and IMAP models under random faults, and reverses D15's notFound rule.

[D28 JMAP in the daemon tests](protocol-trials.md#d28--jmap-in-the-daemon-tests) compares the trial HTTP stack with jmap-client and exercises the adapter through the daemon and encrypted store.

[D29 JMAP submission](protocol-trials.md#d29--jmap-submission) checks frozen draft reuse, delivery versus filing, evidence after a lost reply and a shared pause across unlock.

[D30 IMAP in the daemon tests](protocol-trials.md#d30--imap-in-the-daemon-tests) covers the imap-next adapter with and without QRESYNC, random faults over sockets, and what the library costs.

[D31 Login and discovery on public servers](protocol-trials.md#d31--login-and-discovery-on-public-servers) records what eight IMAP servers and Fastmail's JMAP offer before login, and how imap-next handles a password.

[D32 The IMAP adapter against Dovecot](protocol-trials.md#d32--the-imap-adapter-against-dovecot) is the first run against a real server, on loopback, with and without QRESYNC.

[D33 The JMAP adapter against Stalwart](protocol-trials.md#d33--the-jmap-adapter-against-stalwart) is its first run against a real server, on loopback, with sync, flag changes and two sends.

[D34 The daemon against Dovecot and Stalwart](protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart) runs the real program with stored accounts at two real servers at once, on loopback.

[D35 What servers without QRESYNC offer](protocol-trials.md#d35--what-servers-without-qresync-offer) finds that iCloud lists QRESYNC after login but does not confirm it, that Gmail has only CONDSTORE, and what a comparison with stored messages costs.

[D36 Dovecot without QRESYNC](protocol-trials.md#d36--dovecot-without-qresync) compares the encrypted store with a second IMAP client, with CONDSTORE on and off.

[D37 Answers the parser rejects](protocol-trials.md#d37--answers-the-parser-rejects) measures which IMAP answers stop a folder, what a header request costs instead of ENVELOPE, and whether the UID can be read from a rejected answer.

[D38 The subject header against Dovecot](protocol-trials.md#d38--the-subject-header-against-dovecot) repeats the D36 trial with the new request, odd subjects and QRESYNC.

[D41 Moving mail](protocol-trials.md#d41--moving-mail) shows that a move sent again after a broken connection can leave two copies, and which providers have a move command.

[D42 Moves through mail.sock](protocol-trials.md#d42--moves-at-dovecot-and-stalwart-through-mailsock) runs the finished feature against both servers, with connections cut right after the move was sent.

[D43 Back from the trash](protocol-trials.md#d43--back-from-the-trash-at-dovecot-and-stalwart) moves messages out of the trash again and looks how soon Aether shows them in their new folder.

[D44 Deleting for good](protocol-trials.md#d44--deleting-for-good-at-dovecot-and-stalwart) deletes messages at both servers while another program rescues some, and with connections cut between the commands.

[D45 Parsers for message text](protocol-trials.md#d45--parsers-for-message-text) compares `mail-parser` and `mailparse` on damaged, hostile and randomly broken mail.

[D46 Fetching one attachment over IMAP](protocol-trials.md#d46--fetching-one-attachment-over-imap) compares four ways against Dovecot and shows which structure answers the parser rejects.

[D47 Attachments over JMAP](protocol-trials.md#d47--attachments-over-jmap) reads files in pieces from Stalwart, and finds that Fastmail reportedly refuses this to an API token.

[G5 The locked-down window and the desktop](gui-frameworks.md#g5--opening-links-and-saving-files-from-the-locked-down-window--2026-12-24) finds that the portal refuses Aether's window, and what that means for links, saving and light or dark.

[V5 First account and OAuth](providers.md#v5--first-account-and-oauth--2026-12-24) compares providers for the first test account and who should own the registrations.

[K6 The dates of a series](calendar.md#k6--the-dates-of-a-series--2026-12-30) compares own code with two libraries on 35,000 random rules, and finds no library that is right everywhere.
