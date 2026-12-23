# Threat model • proposal

[PROJECT §11](../../PROJECT.md), [P2–5](../research/protocols.md), [L1](../research/linux-integration.md). Protect messages, search terms, files, drafts, calendar data, credentials and metadata.

- Malicious mail or invites → bounded parse off UI, plain text fallback, HTML in an isolated renderer without a network ([how](user-interface.md#html-mail)). Disable scripts, forms, remote fonts/images including CSS trackers, local file access and navigation. Confirm external links. Treat sender and RSVP identity as untrusted.
- Attachments → opaque paths, reject traversal and symlinks, cap expansion, explicit save/open, no execution. Verify interrupted downloads before publication.
- Network attacker → validate TLS chain and hostname, refuse downgrade, restrict redirects and DAV discovery destinations. See authentication.md.
- Local users → private directories and files, scoped queries and IPC. Programs of the same user can read all mail through mail.sock while Aether is unlocked, by the user's decision ([ADR-0018](../decisions/ADR-0018-reading-mail.md)). Allowlist diagnostic fields. No subjects, addresses, URLs, bodies, credentials, calendar titles or raw protocol logs. No mandatory telemetry.
- Disk theft → permissions alone fail. Volume encryption helps powered-off devices. App encryption adds unlock and recovery cost and must include WAL, FTS, blobs, drafts, temp and backups. Required by [ADR-0002](../decisions/ADR-0002-encryption.md). Neither protects fully compromised same-user sessions.
- Retention → evict only redownloadable content. Block account purge with pending work until explicit export or informed discard. Stop workers, revoke, remove references, indexes and files on confirmed deletion. State residual risks from SSD, snapshots, editor backups and provider copies. No guaranteed secure erase.
