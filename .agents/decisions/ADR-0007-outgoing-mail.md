# ADR-0007 • Outgoing mail queue

2026-12-22. The user approved the [outgoing mail proposal](../design/submission.md) and its six recommended decisions. Implementation proceeds in the proposal's steps. Step 3 (lettre with TLS in the workspace) needed its own dependency approval, recorded below. Step 4 (JMAP) waits for the backlog C adapter contract.

Decisions:
1. **Model and lifecycle as proposed:** frozen message bytes, a per-recipient ledger, and an attempt whose `sending` phase is committed after the 354 reply and before any content is sent. Recovery at unlock turns `prepared` into queued and `sending` into unknown. Unknown outcomes are resolved only by the user or by specific positive JMAP evidence.
2. **Schema v3 refuses v2 profiles**, extending the [ADR-0006](ADR-0006-lock-follow-ups.md) exception for disposable synthetic profiles. ADR-0003's migration trial applies again once any profile can hold real mail.
3. **Retry bound:** at most 8 automatic attempts per recipient, spread over about 24 hours by the daemon's backoff. Then the user decides.
4. **Size cap:** a frozen message is at most 50 MiB. A server's SIZE limit can only lower it.
5. **Undo send** is off in F. A hold-before-send delay is left to the UI work in J.
6. **A resend after an unknown outcome reuses the same frozen bytes and Message-ID.**

Steps 1 (storage), 2 (daemon) and 3 (SMTP transport) are implemented and verified in [T19 to T23](../logs/index.md).

## SMTP dependency • 2026-12-22

The user approved lettre with TLS through rustls the same day, by directing work on step 3 after it was described as needing that approval. The user declined a separate proposal, so the choices made within it are recorded here.

- **lettre =0.11.26** (MIT), without default features. Enabled: `smtp-transport`, `tokio1-rustls`, `aws-lc-rs` and `rustls-native-certs`. The exact pin is deliberate, because the transport relies on source behaviour reviewed in [D13](../research/protocol-trials.md#d13--smtp-recipient-accounting-and-lock-timing) and T23. Left out: the message builder, native-tls, the connection pool, `tracing` (it logs addresses) and `hostname` (it would send this machine's name).
- **aws-lc-rs, not ring:** the same provider jmap-client uses, so mail has one TLS stack. It compiles C code and needs only the C compiler the build already has. `ring` is not in the build. **Always build the crate's own copy, never link a shared AWS-LC.** SQLCipher loads OpenSSL's libcrypto, and a shared AWS-LC defines many of the same function names, so SQLCipher could end up calling the wrong library. The crate's own copy prefixes its names and exports none (checked with nm on 2026-12-22). nixpkgs asks for the shared one by default, so the flake turns that off. The cost is that AWS-LC security fixes arrive through `cargo update` and not through nixpkgs.
- **The system's certificate authorities**, through rustls-native-certs. The platform verifier jmap-client uses reads the same store on Linux. If the store is missing, every connection fails. A bundled list (webpki-roots) would ignore authorities the administrator removed or added.
- **Cost:** `Cargo.lock` grows from 31 to 111 packages. Much of it comes from `url`, which lettre requires and which brings the ICU data crates. No existing package changed version.
- **Licences:** all permissive (MIT, Apache-2.0, ISC, BSD-3-Clause, Unicode-3.0, CC0-1.0 or MIT-0 as an alternative). A binary release needs their notices, which the Nix package does not collect yet (backlog M).
- **cargo audit** found nothing in 111 packages against 1,673 advisories on 2026-12-22.
- **Tests** also use rustls directly for the loopback server. It is the same package, so nothing is added.

Rejected: writing SMTP ourselves, because TLS upgrade, reply parsing and dot-stuffing have a history of security bugs. Also rejected: lettre's high-level `send`, which hides which recipients were accepted (D13).

Not decided here: JMAP submission, the Sent copy on generic IMAP, and the outbox UI.

## Drafts over JMAP • 2026-12-22

The user approved storing a second draft when a JMAP send is tried again and no stored draft is exactly the frozen message. A server may give the same bytes another blob ID ([D33](../research/protocol-trials.md#d33--the-jmap-adapter-against-stalwart)), and until now every further attempt was then deferred. Storing a draft sends nothing. If any draft with this Message-ID was already submitted, the attempt is still deferred.

Rejected: downloading the stored draft to compare it. It leaves fewer drafts behind, but needs a rule for downloads. The cost of this choice is [leftover drafts](../design/submission.md#step-4--loopback-jmap-submission).
