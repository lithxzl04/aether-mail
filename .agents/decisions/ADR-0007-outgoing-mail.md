# ADR-0007 • Outgoing mail queue

2026-12-22. The user approved the [outgoing mail proposal](../design/submission.md) and its six recommended decisions. Implementation proceeds in the proposal's steps. Step 3 (lettre with TLS in the workspace) still needs a dependency approval, and step 4 (JMAP) waits for the backlog C adapter contract.

Decisions:
1. **Model and lifecycle as proposed:** frozen message bytes, a per-recipient ledger, and an attempt whose `sending` phase is committed after the 354 reply and before any content is sent. Recovery at unlock turns `prepared` into queued and `sending` into unknown. Unknown outcomes are resolved only by the user or by specific positive JMAP evidence.
2. **Schema v3 refuses v2 profiles**, extending the [ADR-0006](ADR-0006-lock-follow-ups.md) exception for disposable synthetic profiles. ADR-0003's migration trial applies again once any profile can hold real mail.
3. **Retry bound:** at most 8 automatic attempts per recipient, spread over about 24 hours by the daemon's backoff. Then the user decides.
4. **Size cap:** a frozen message is at most 50 MiB. A server's SIZE limit can only lower it.
5. **Undo send** is off in F. A hold-before-send delay is left to the UI work in J.
6. **A resend after an unknown outcome reuses the same frozen bytes and Message-ID.**

Steps 1 (storage) and 2 (daemon) are implemented and verified in [T19 to T21](../logs/index.md).

Not decided here: the TLS dependency and its features, JMAP submission, the Sent copy on generic IMAP, and the outbox UI.
