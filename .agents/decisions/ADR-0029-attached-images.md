# ADR-0029 • Attached images in HTML mail

Accepted 2026-12-27. The user explicitly approved [Show attached images](../design/inline-images.md).

- Show PNG and JPEG parts from the open message after an explicit action. Keep normal reading and remote-content blocking under ADR-0017 and ADR-0022.
- Use the existing attachment transport under ADR-0023, with up to four parts and one bounded piece per part. Render those bytes as data images through an application stylesheet in the existing offline reader. Remove that stylesheet when leaving the message or locking.
- Add opt-in Content-ID metadata to `mail.sock`. The normal attachment list, download path, and profile schema keep their current contracts.

Rollback removes the preview action and the optional metadata. It requires no profile migration.
