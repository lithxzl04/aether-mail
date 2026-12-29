# Dark mail • approved • 2026-12-29

Approved in [ADR-0032](../decisions/ADR-0032-dark-mail.md), and [built](#built). The user had chosen "darken every mail" and asked for a proposal first. It needs **no new package, no JavaScript, no new profile version and no change to the daemon**. Evidence: [G8](../research/gui-frameworks.md#g8--designed-mail-on-a-dark-page--2026-12-29).

## In short

Aether turns on a colour filter that is already in WebKit, made for Apple's mail program. It makes light areas dark and dark text light, one colour at a time, and leaves pictures alone. Mails that are dark already stay as they are. One key shows a mail in its own colours.

## Problem

Aether gives mail light text, to fit the dark window. Many senders set a white background and no colour for the text. Then the text is white on white and cannot be read. The other way round, black text without a background disappears on the dark page.

## Proposal

### 1. What happens to a mail

|Mail|Shown|
|---|---|
|No colours at all|dark, as now|
|Designed, with a light background|**darkened by the filter**|
|Coloured text without a background|**darkened by the filter,** so black text becomes white|
|Dark already, or with a dark version of its own|as the sender made it|

### 2. How a dark mail is recognised

Aether lets WebKit draw the mail before the user sees it, and measures how bright it is. That is safer than searching the HTML, where a colour can stand in many places. A mail that names no background cannot be dark, so most simple mails are not measured.

### 3. The way back

**`b`** in an open mail, and **Original colours** in the menu **…**, show it as the sender made it, on white. The same key darkens it again. Another mail starts dark.

### 4. If WebKit loses the filter

It is not documented, and an update could remove or change it. Aether asks at the start whether it is there. If not, mails with colours are shown on white, so **text can never be invisible again**. The trial with invented mails is repeated with every update of WebKit.

## What it cannot do

- **Brand colours change.** Green stays green but gets lighter. A dark bar at the top became a light one, until dark backgrounds were left alone ([ADR-0033](../decisions/ADR-0033-remote-pictures.md)).
- **The page is dark grey,** `#333333`, and not as dark as the window.
- **A black logo without a background** is hard to see. Most logos come from the internet, and those are blocked anyway.
- **Bad designs stay bad.** If a mail has too little contrast in light, it has too little in dark.
- **Measuring takes time.** In the trial 0.3 to 0.8 s beside another build. If it is more than 0.2 s on a quiet computer, I look for a faster way before it goes on.

## Other ways

|Way|Why not|
|---|---|
|Light page for every mail with colours|Shows every mail as it was meant, and is simple. The user wants them dark. It is what `b` and the way out in 4 do|
|Turning the whole picture around (`invert`)|Needs nothing special from WebKit. But yellow becomes brown, and the page pitch black|
|A script that changes the colours, like Dark Reader|Could do the most. But the reader has JavaScript switched off, which is one of the [walls](security.md) against hostile mail|
|Changing the colours in the HTML ourselves|No special feature needed. But it takes a parser for HTML and CSS that can handle everything a stranger sends|

**The strongest argument against the proposal:** it rests on a feature that nobody promises to keep. That is why 4 is part of the first step and not of a later one.

## Order of work

1. **No invisible text:** the filter, the way out without it, and the measuring. The rules for that are tested without WebKit.
2. **`b`** and **Original colours**.
3. **A check on the invisible screen** with the mails of G8, attached pictures, `v` for plain text, and a very long mail.

## Built

All three steps are done ([T81](../logs/index.md#t81--dark-mail)). The rules are in [html.rs](../../crates/window/src/html.rs), and the window applies them when a mail is loaded.

**Tried with the real window** on an invisible dwl and ten invented mails from a local Dovecot: a card like the one of the user, buttons and a gradient, black text only, no colours, dark already, a dark version by the sender, one that only swaps a picture, light text for dark windows, 4,000 rows, and an attached picture. All could be read at once, and `b` pressed twice led back to exactly the same picture.

**Different from the proposal, or found while building:**

- **The filter comes first, then the measuring.** So the usual light mail is drawn only once. A mail whose HTML names no background is not measured at all.
- **If the sender has something for dark windows,** Aether begins with that instead, and measures too. Some only swap a picture there and leave the page white. Then the filter is used after all. Looking for words was not enough to tell these cases apart.
- **While it is measured, the mail is almost transparent,** not completely. GTK does not draw what is fully transparent, and then an old, light picture was seen for 50 ms in about one of five tries. After the change it was in none of 60, a third of them beside two busy programs.
- **Links** without a colour of their own are a light blue, because the usual one was too dark on the grey card.
- **A lock ends WebKit at once,** also while a mail is measured. It took 12 to 80 ms.

|Until the mail is seen, WebKit running already|Middle of 8|
|---|---|
|before|0.03 s, twice|
|with the filter and the measuring|0.05, 0.03 and 0.01 s, at most 0.14 s|
|Mail that is dark already|about 0.2 s more|

**Without the filter** (tried with a changed name): the card and the black text were on white, the simple mail on the dark page, and nothing was invisible.

**The trial** is `.cargo/webkit-update/trials/dark/window.sh NAME APP look|time|hard`, with `PART=pics` for the attached picture. Repeat `look` and `hard` with every new WebKit.

Not tried: real newsletters, a screen reader, and mail wider than the window.
