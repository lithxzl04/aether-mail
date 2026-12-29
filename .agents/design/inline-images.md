# Attached images in HTML mail

**Replaced on 2026-12-29.** Attached pictures appear by themselves, without this action and its key ([ADR-0033](../decisions/ADR-0033-remote-pictures.md), [design](remote-pictures.md#built)). The Content-IDs in `mail.sock` stayed.

Approved 2026-12-27 in [ADR-0029](../decisions/ADR-0029-attached-images.md). [T68](../logs/index.md#t68--daily-use-follow-up-spam-placement-and-message-images) reproduced an empty image frame even though the reader listed the image as an attachment. [ADR-0022](../decisions/ADR-0022-message-text.md) requires a user action to download attachments.

## Behavior

In an HTML message with an apparent `cid:` reference, offer **Show attached images** in the reader through the existing command table. The action applies to that open message. Leave other messages and subsequent opens at the current default. The action may contact the configured mail provider using the existing attachment path. The window shows progress and tells the user when images are unavailable or exceed the preview limit. Saving an attachment remains a separate action.

Keep remote images, scripts, frames, and external navigation blocked under the current reader policy. Keep preview bytes in memory. Closing the reader, changing messages, or locking shuts down the preview's local socket and removes the temporary style. A provider request already sent can finish, and its result is discarded. The ordinary reader retains its plain-text fallback.

## Implementation

1. Carry an optional Content-ID in the adapter's attachment listing. Read the MIME part header in IMAP, including the existing path for parts beyond the first chunk, and request the JMAP `cid` body property. Return the ID only when requested through `mail.sock`. Keep existing replies and saves compatible in both directions. A newer window can report that previews need a newer daemon. The profile schema and dependencies stay as they are. [RFC 2392](https://www.rfc-editor.org/rfc/rfc2392.html) · [RFC 8621 §4.1.4](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.1.4)
2. Find candidate CID references in the current HTML, percent-decode each ID once, and match a unique Content-ID from this message's attachment list. Preserve case and reject malformed or ambiguous IDs. The window uses the scoped attachment request it would use for Save. An unmatched ID causes no fetch. A preview-only user stylesheet matches the original `img[src]` values, escapes selector strings, and sets the content to the corresponding validated data image. The ordinary WebKit filter and policy stay in force, including the block on `cid:` requests and on remote content. Remove the sheet before another message can be rendered. This covers literal `img src` references, including percent-encoded IDs. Entity-encoded references and `srcset` are outside the first version.
3. Start with PNG and JPEG, matching the declared type against the bytes before handing them to WebKit. Preview up to four unique parts and one existing attachment piece (at most 1000 KiB) per part, with one read in flight. Reuse each completed part for repeated references. Skip partial, damaged, oversized, or unsupported parts. WebKit decodes the images in the existing isolated renderer under its time and memory limits. This covers small attached images and leaves large images available through Save.

The daemon owns IMAP and JMAP part identity and fetches. IPC carries optional metadata and existing attachment bytes. The window owns the user action, preview budget, cancellation, and stylesheet lifetime. The code is in the mailbox adapters, `crates/daemon/src/reading.rs`, `crates/ipc/src/mail.rs`, and `crates/window/src/window/inline.rs`.

The [standalone scheme-handler probe](../logs/index.md#t69--webkit-cid-preview-probe) succeeded, but the corresponding separate Aether WebView painted white under headless dwl even after its requests completed. A standalone stylesheet test painted the image with Aether's ordinary blocked policy. The app now reuses the ordinary reader.

## Acceptance

- A synthetic message containing a data image, a same-message CID image and a remote tracker shows only the data image on open. After the action the CID image also appears, and the remote image remains blocked.
- Exercise loopback Dovecot and Stalwart, including an IMAP image part behind a long attachment. Cover percent-encoded IDs, repeated uses of one ID, malformed or duplicate IDs, another message with the same ID, unsupported image types, oversize and interrupted reads.
- Change messages and lock while a download is in progress. Confirm late bytes never display and opening the next message requires its own action. Confirm that a remote URL, local file, frame, and top-level CID navigation cannot receive attachment bytes or trigger a network request. Check both versions of the attachment-list IPC and the existing save flow.
- Check focus, error feedback, and first preview on headless dwl, then run the relevant Rust and pinned Nix checks. Use synthetic mail and measure preview startup and memory separately from the normal reader.
