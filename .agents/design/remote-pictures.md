# Pictures from the internet • proposed • 2026-12-29

**Not approved, and nothing is built.** The user showed a mail whose logo and icon are missing, and chose "Always: every mail loads them", with a proposal first. It needs **no new package and no new profile version**. It does change a promise of [PROJECT.md](../../PROJECT.md), see [6](#6-what-has-to-change-in-the-rules). Evidence: [G9](../research/gui-frameworks.md#g9--a-white-logo-on-a-dark-bar--2026-12-29) and [G10](../research/gui-frameworks.md#g10--pictures-that-the-window-hands-to-webkit--2026-12-29).

## In short

When a mail is opened, its pictures are loaded without asking. The text is there at once, and the pictures appear as they arrive. The mail service loads them, and the window keeps having no network. Dark bars stay dark, so that white logos can be seen.

## What senders learn

|They learn|They do not learn|
|---|---|
|That the mail was opened, when and how often|What else is in the mailbox|
|The internet address, so roughly the place and the provider|The name of the program or the computer|
|That the address is in use, also if the mail is spam|Anything through cookies, because there are none|

Gmail loads pictures through [servers of Google](https://support.google.com/a/answer/3299041), so senders do not see where the reader is. Aether has no such server. A VPN would hide the address.

## Proposal

### 1. What is loaded

Pictures in the HTML of the **open** mail: in the text, as a background, and in styles. Nothing is loaded for mails in the list. Fonts, style sheets, videos and scripts stay blocked.

### 2. Two exceptions

- **Invisible pictures:** those that the mail itself makes 0 or 1 pixel large, or hides. They are only there to track, and nothing is missing without them. A sender can still track with a logo.
- **The spam folder:** a loaded picture tells spammers that somebody reads there. Moving the mail to the inbox shows them.

Both are a few lines, and without them the rest of the plan is the same.

### 3. How they are loaded

1. The window puts a number in the place of each address, and shows the mail.
2. WebKit asks the window for picture 3. The window asks the mail service for picture 3 of this mail.
3. The mail service looks the address up **in the mail itself** and loads it.

So the window needs no network. A hostile mail that takes over WebKit can only ask for pictures that are in the mail anyway, and has no address of its own to send a text to.

**Rules for the mail service,** because any stranger can write the addresses:

- Only HTTPS with a valid certificate. An address with `http` is tried with `https`.
- Only the public internet. Addresses at home, on this computer and in a VPN such as Tailscale are refused, also behind a name or a redirect. Otherwise a mail could reach the router.
- No cookies, no login, no word about where the request comes from, and a general name for the program.
- At most 100 pictures and 25 MB for a mail, 5 MB and 10 seconds for a picture, 6 at a time.
- Only PNG, JPEG, GIF and WebP, checked by their first bytes. WebKit decodes them in its own locked process, as now.
- A lock ends all of it. It never holds up mail, and no address is written to a log.

### 4. Where they are kept

In the memory of the window until Aether is locked or closed, at most 64 MB. Nothing is written to the profile. Until the next lock, opening a mail again asks nobody. After it, the sender is asked again.

### 5. Dark mail

The filter of [ADR-0032](../decisions/ADR-0032-dark-mail.md) turns a dark bar light, and a white logo on it nearly disappears. **Dark backgrounds therefore stay as they are,** and light boxes inside them are darkened. Buttons in a bright colour change as before.

Aether measures now whether a mail is dark once everything is loaded. It has to do that before the pictures, or one slow server would hold up the whole mail.

### 6. What has to change in the rules

Building this needs the user's yes to these words too:

|Where|Now|Then|
|---|---|---|
|PROJECT.md §11|Remote email content blocked by default.|Remote email content blocked, except pictures of an open mail.|
|PROJECT.md §11|Protection against tracking pixels.|Invisible tracking pixels are not loaded. Other pictures can tell a sender that a mail was opened.|
|AGENTS.md|Block scripts and remote mail content.|Block scripts and remote mail content except pictures (ADR-0033).|

The [threat model](security.md) and [the window's design](user-interface.md#html-mail) follow, and a new decision replaces that part of ADR-0017.

## What it cannot do

- **Pictures without HTTPS** on a server that has none stay empty.
- **Two versions of a picture:** the usual one is taken, not the one for sharp or dark screens.
- **Colours that are only in a style sheet** of the mail are not recognised as a dark bar.
- **Without a network** the frames stay empty, as now. Opening the mail again tries again.
- **No switch to turn it off,** and no choice for each sender. Aether has no place for settings yet.

## Other ways

|Way|Why not|
|---|---|
|One key for the open mail|Tells only that sender, and needs no change of the rules. The user chose always|
|Trusted senders|Aether would have to know that a sender is real|
|WebKit loads them itself|The window would need a network. That is the [wall](security.md) that keeps a hostile mail from sending anything out|
|A server between, like Google's|Somebody has to run it, and it would see every address|

**The strongest argument against the proposal:** what a sender has learned cannot be taken back, and every opened mail tells something, for the sake of the few whose logo matters. One key would show the same logo. If the user changes their mind later, the same way serves a key, and only the moment of asking changes.

## Order of work

1. **The mail service:** finds the addresses, and loads them within the rules of 3. Tests with a local server: refused addresses, redirects, too large, too slow, no picture, a wrong number, a lock.
2. **Dark bars.** Useful by itself.
3. **The window:** shows the text first and the pictures as they come, and keeps them.
4. **Attached pictures** appear by themselves in the same way, and `Shift+V` ([ADR-0029](../decisions/ADR-0029-attached-images.md)) is no longer needed. They tell nobody anything. Without this step some logos would still be missing.
5. **A check on the invisible screen** with invented mails and a local server, then the full tests.

The mail service changes, so a rollout restarts it, and the user unlocks once.
