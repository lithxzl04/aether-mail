# The window and its toolkit • approved • 2026-12-23

Approved in [ADR-0017](../decisions/ADR-0017-user-interface.md). It adds a second program to the workspace, the GTK packages and later WebKitGTK. Steps 1 to 3 of the [order of work](#order-of-work) are [built](#what-is-built).

## Problem

Aether has no window. [PROJECT](../../PROJECT.md) names three toolkits to compare: GTK4, iced and Slint. The choice is hard to undo, so it should rest on more than their descriptions.

## Comparison

The same small program was written three times, outside the repository: 100,000 messages, `j` and `k`, a text editor and the Gruvbox colours. [G2](../research/gui-frameworks.md#g2--what-the-three-toolkits-offer--2026-12-23) has what was read, [G3](../research/gui-frameworks.md#g3--the-same-program-in-three-toolkits--2026-12-23) what was measured.

||GTK4|Slint|iced|
|---|---|---|---|
|Seen by a screen reader|list, row 3 of 100,000, selected row, draft text|the same|**nothing at all**|
|HTML mail|WebKitGTK in its own sandbox|nothing|nothing|
|Own colours|everything|the built-in editor stays grey|everything|
|First picture|0.8 to 1.0 s|0.24 s|0.47 s|
|Memory when idle|84 MB|61 MB|85 MB|
|Processor time while moving 300 rows in 5 s|1.1 to 1.4 s|1.0 s|4.6 s, and it could not keep up|
|Rust packages|58, 65 with WebKit|360|244|
|First build here|a few minutes|about 20 minutes|about 13 minutes|

## Proposal

### 1. GTK4, without libadwaita

- **iced is out** because a screen reader sees nothing in it, and nothing suggests that this changes soon.
- **Slint is the better program in small things:** it starts faster and needs less memory. But it cannot show HTML mail, and most mail is HTML. A young renderer would then run on hostile input without a sandbox, or Aether would have to build one.
- **libadwaita** brings the look of GNOME. Aether has its own colour themes, and plain GTK takes them all from one style sheet. It can still be added later.

**The cost:** GTK and WebKitGTK are large C and C++ libraries. `cargo audit` does not see their security notices, so updating nixpkgs becomes part of keeping Aether safe. The window is slower to start than with Slint.

### 2. HTML mail in WebKitGTK, and a window without a network

A made-up newsletter with 26 remote addresses was loaded, and a server on the same computer counted what arrived:

|Protection|Trackers reached|
|---|---|
|None|10|
|Scripts off|10|
|A rule that blocks everything remote|0|
|No network for the whole program, and nothing blocked|0|

So Aether should use both of the last two:

- **Block everything remote,** with scripts off and links not followed. Text and embedded pictures still show.
- **Give the window no network at all.** It only talks to the daemon over a local socket, so it never needs one. WebKit isolates the process that draws the mail, but not its own network process. If a rule has a gap one day, there is still no way out.

If the rule cannot be loaded, no HTML is shown. In the trial this happened by accident, because the first rule was invalid.

An open HTML mail takes about 220 MB for all processes together. WebKit should therefore start only when an HTML mail is opened. Plain text needs none of it.

### Order of work

1. How the window reads mail from the daemon. This is a [design of its own](reading-mail.md). Done.
2. A window with the list and plain text, for the invented accounts. Done.
3. HTML mail as described above. WebKitGTK is added only here. Done.
4. Writing mail. Its steps are in [a design of its own](writing-mail.md#built).

## What is built

The program `aether` ([source](../../crates/window/src/window.rs)). The mailboxes are at the side. Beside them is one of twelve pages: a start page that asks for the passphrase or says what is wrong, the accounts, a form that adds or removes one, another one for how it sends, the messages of one mailbox or of all inboxes together, one message, its attachments, a mail that is being written, the drafts, which are also the outbox, the coming days of the calendars, one of their events, and all keys.

- **Without a network.** Before GTK starts, the process moves into a network namespace of its own, which has no connection. If the kernel refuses, Aether does not start. Local sockets that are files still work, which covers Wayland, D-Bus and the daemon. The sockets for looking up names are files too, so the window sees empty folders in their place ([why](#html-mail)).
- **Every key and button is in [one table](../../crates/window/src/command.rs),** with the page it belongs to and a label. The page with all keys (`?`) and the row of buttons are made from it, and a test finds keys that are used twice. A command palette and own key bindings can use the same table later.
- **Questions run on other threads,** so a slow answer never holds up the window. Rows are asked for when they come into view, up to 200 at once. Those that were scrolled past meanwhile are left out.
- **`s` stars and `u` marks as read or unread,** in the list and in an open message. Opening a message marks it as read ([ADR-0019](../decisions/ADR-0019-changing-flags.md)). The window shows a change as soon as the daemon has stored it. A screen reader is told what a key did, because the change is not always where the focus is.
- **`e` archives, `d` moves to the trash and `z` takes that back,** in the list and in an open message ([ADR-0020](../decisions/ADR-0020-moving-mail.md)). The message disappears at once and the next one is selected. From an open message the window returns to the list, because opening the next one would mark it as read. A line at the bottom says for 10 seconds what happened, with a button that takes it back, and a screen reader is told too.
- **An open message** says above its text if that is not here yet, cut off, not readable or empty, and fetches more by itself ([how](message-text.md#an-opened-message)). A screen reader reads this line with the text, and is told when the rest arrives. Attachments are listed below the date, at most three lines of them.
- **`a` in an open message shows its attachments** ([ADR-0023](../decisions/ADR-0023-saving-attachments.md), [design](saving-attachments.md#built)). `Enter` saves one into the download folder, `Shift+A` all of them. A line at the bottom shows how far it is, on every page, and `x` or its button stops it. Nothing is overwritten and nothing is opened.
- **`m` or `h` gives the keys to the mailboxes** at the side, those with a use first, and `Escape` gives them back. The list has the name of what it shows above it. A mailbox is read when it is opened, so nothing is counted before.
- **`a` in the mailboxes shows the accounts** and their state in words, such as a refused login ([ADR-0025](../decisions/ADR-0025-accounts-in-the-window.md), [design](accounts-in-the-window.md#in-the-window)). There `a` adds one and `d` removes one. Both ask for the passphrase.
- **`c` writes a mail, `r` replies, `Shift+R` replies to all and `f` forwards,** in the list and in an open message ([ADR-0026](../decisions/ADR-0026-writing-mail.md), [design](writing-mail.md#built)). While writing, `Ctrl+Enter` sends, `Ctrl+O` attaches a file, `Ctrl+E` opens the text in the user's editor ([design](external-editor.md#built)) and `Escape` goes back. Below all mailboxes are **Local drafts** and **Outbox**. On the page with the accounts `e` changes the sender's name and who files the copy.
- **Coming days,** below the outbox, lists the events of the next 30 days ([ADR-0034](../decisions/ADR-0034-calendar.md), [design](calendar.md#step-2--calendars-from-a-link--2026-12-30)). The keys are those of the mail list, and `a` adds a calendar.
- **In the trash and the archive** `i` moves a message back to the inbox. In the trash `d` deletes it for good ([ADR-0021](../decisions/ADR-0021-deleting-for-good.md)). Both can be taken back with `z` for 10 seconds.
- **Changes that the server did not accept** are counted in a line at the bottom, until `x` or its button hides it. While a file is being saved, `x` stops that first. The same line counts the mail in the outbox that needs the user, for as long as it does.
- **A lock empties the window.** Its connections end, and it drops all mail and shows the start page.
- **An unlock somewhere else** is noticed when the window gets the focus. Nothing asks in regular intervals.
- **Colours** are a few names at the top of [one style sheet](../../crates/window/src/style.css). There is one theme so far.

### The look

[ADR-0028](../decisions/ADR-0028-look-and-order.md), [T64](../logs/index.md).

- **T66** implements the [approved preview](mail-preview.html). Account rows open their inbox directly and stay above the folders. One account’s folders are shown at a time. Inbox, Sent, Archive and Trash stay visible when available. More folders expands the other server mailboxes, including server drafts. Local drafts and Outbox stay separate. All inboxes keeps the previous folder group. Accounts are matched by ID, including when two addresses look alike. The window uses the actual account address and a marker in the unified list and reader.
- **Ctrl+0, Ctrl+1 and Ctrl+2** open All inboxes, the first account and the second account respectively. These work in the list, reader and mailbox selector. The preview’s Alt combinations are already taken by dwl on the target machine. Text fields retain their own keys.
- **The sidebar** is 256 pixels wide since [T89](../logs/index.md#t89--a-clearer-window). Below 800 pixels the window shows the page or the mailbox selector. With less than 760 pixels left for mail, subjects get a second line. With less than 660 left, actions get their own line. The reader and editor use a centred column on wide screens.
- **The current GTK window** keeps the layout of the T66 preview. Its dark sidebar, lighter reading surface and blue selection use the names in [style.css](../../crates/window/src/style.css). The folder name, account and unread count are separate. Long addresses in the sidebar and unified list keep both ends. The Accounts page shows sync status below each address so that an explanation can wrap.
- **Sender initials** use the first two words of the name already in the list. They are decoration, never proof of identity. No address book, picture or body lookup is involved. A subject in the reader wraps to three lines. The star stays the first separate click target. At 1366×768 with Adwaita Sans 11, the extra space for initials costs about three rows compared with T66.
- **Days** group adjacent messages in newest-first order using the local time zone. The window only compares loaded neighbours. The unread total and attachment mark depend on optional [local metadata](ipc.md#mailsock). No message bodies are requested to populate the list.
- **Whoever has the focus gets the keys.** `j` moves in the mailboxes while the focus is at the side, and in the page otherwise. While a menu is open, its own keys work and no others.
- **`Shift+S` or the menu above the list changes its order:** newest first, unread first, by sender, by subject. The daemon sorts, because the window knows only the rows in view ([question](ipc.md#mailsock)). The window forgets the order when it is closed.
- **Before the T66 unread metadata, sorting took about half a second per answer** with 100,000 invented messages, and those are two answers, because one holds 65,536. Newest first takes 0.05 to 0.1 s. The daemon reads and sorts everything for each answer, and again after each change. With a few thousand messages this does not show.
- **With unread first, a mail that was just read keeps its place.** The daemon would put it further down at once, and `j` would then go on from there. New mail comes in where it belongs. Opening the mailbox again sorts everything.
- **Icons come from the user's theme.** Each button and mailbox names one or two. If the theme has none of them, the button shows its words. Every button has its name for a screen reader and its key as a tip.
- **The icon of Aether and its entry for the launcher** are in [`crates/window/data`](../../crates/window/data), and the package installs them. The entry starts only the window. Mail opens with `mailto:` links only once the window can take an address.

Good to know:

- **GTK moves the focus late.** If a page that had it goes away, GTK picks another widget a moment later, often a button elsewhere. So a page that comes back has to be given the focus, and it does not count that a hidden page still has it. In the first version all keys went to the mailboxes after `?` was closed.
- **Headings in a list are children of it,** so the children cannot be counted to find the last row.

### The mouse

Since [T58](../logs/index.md) everything works with the mouse alone, except typing the passphrase. PROJECT asks for this, and before a mouse could hardly do more than open a line.

- **A row of buttons at the top** has what can be done on this page. A button shows its key when the pointer rests on it. A test fails if a command has neither a button nor a click or the wheel that does the same.
- **One click opens** a message or a mailbox. A click in the column of the stars sets or removes one.
- **The selection does not follow the pointer.** GTK would do that where one click opens. Then `d` would delete what the mouse happens to be over.
- **A file is saved with its button or a double-click,** because a single click is also how one looks at a line.
- **After another page came, clicks do nothing for 0.4 s.** Otherwise the second half of a double-click on a mailbox would open the message below the pointer and mark it as read.
- **A click on a button leaves the focus where it was,** so keys go on working. Tab reaches every button.

Not built: a menu with the right button, choosing several messages, dragging a message into a mailbox, filters, per-folder unread counts, and keeping the mailboxes hidden in a wide window.

### HTML mail

[T55](../logs/index.md), measured in [G4](../research/gui-frameworks.md#g4--html-mail-in-the-real-window--2026-12-24). The code is in [html.rs](../../crates/window/src/html.rs).

- **The text comes first,** and the HTML takes its place as soon as it is drawn, unless the user has scrolled already. `v` changes between the two, also for the messages after it. Whoever stays with the text never starts WebKit.
- **The HTML canvas follows the reader theme.** The WebKit view uses the surrounding surface and defaults to a dark color scheme. Designed mail is darkened by a filter of WebKit, unless it is dark already, and `b` shows its original colours ([ADR-0032](../decisions/ADR-0032-dark-mail.md), [design](dark-mail.md#built)).
- **What stops a mail from loading anything by itself,** from the inside out: scripts are off, a policy allows only its own styles and pictures, a rule blocks every address, and the window has no network. If the rule cannot be loaded, there is only the text.
- **Pictures come from the daemon,** which loads those from the internet or takes them out of the message ([ADR-0033](../decisions/ADR-0033-remote-pictures.md), [design](remote-pictures.md#built)). The text does not wait for them.
- **Name lookups were a hole.** A process without a network could still ask the system's name service, because that listens on a file. A sender who gives every mail its own host name would learn when it is opened. The folders of nscd, systemd-resolved and Avahi are now empty for the window and for WebKit. The rule alone also stopped it.
- **Keys go to the window before the mail.** A mail can hold a field that takes the focus by itself, and in the first version that took all keys away.
- **Links are not opened.** A line at the bottom shows the address. Those to another place in the same mail work.
- **A mail that needs too much ends.** If it cannot be read within 5 seconds, or beyond 1 GiB, WebKit's process is ended and the text shows. Leaving such a mail ends it at once. The rest of the window is never affected.
- **WebKit starts with the first HTML mail,** which takes most of a second, and stays until Aether is locked. Then its processes end, within about half a second ([T56](../logs/index.md)).

Limits:

- **Up to about 2 GB for some seconds** is possible, because WebKit looks at its limit only between two tasks. A limit by the kernel does not work, because WebKit reserves 70 GB of addresses at its start.
- **A mail that was cut inside a tag** and waits for a slow picture shows its text for 5 seconds and then its HTML.
- **If the rest of a long mail arrives,** its HTML starts at the top again.
- **WebKit's own faults.** `cargo audit` does not see them. [Its version has to be watched by hand](connections.md#still-open-before-a-real-account).

Not built yet: changing the password of an account in the window ([in the terminal](ipc.md#implemented-control-protocol-v1)), search, other themes, own key bindings and the command palette.

## Known limits

- **A mailbox that was renamed or removed on the server** stays in the list with its old messages. Aether only adds mailboxes and never removes one. Since [T90](../logs/index.md#t90--an-audit-and-its-first-fixes) it loses its role, so that a renamed trash or archive does not stop deleting or archiving. Only a spam folder keeps it, because the pictures in it must not be loaded.
- **The sender's name in the list can be anything,** also somebody else's address. The open message shows the real address beside it.
- **What was shown stays in the memory of the process** after a lock until something else overwrites it. Core dumps are off, and other programs of the user cannot read its memory. They can read that of WebKit's processes, which hold the HTML until the lock. Any program of the user may also ask the daemon for mail until then ([ADR-0018](../decisions/ADR-0018-reading-mail.md)).

- **The slow start comes mostly from the icon theme.** With Papirus, which is set on the development laptop, GTK needs 0.8 s. With Adwaita it needs 0.3 s. Every GTK program there pays this. Choosing another theme inside the program did not help, at two different places. This needs another idea.
- **Accessibility is switched off** for GTK programs on the development laptop (`GTK_A11Y=none`, the NixOS default). A screen reader needs the at-spi service of NixOS.
- **A screen reader can be told an old row number** for the selected message after another one appeared above it, for example after `z`. The name and the total are right. Seen on the accessibility bus, cause not examined.
- **GTK tells assistive programs a wrong position** for things in a centred box, which here is the start page. Names and order are right.
- **Traces of the line before** stay above the new one at the bottom, a pixel or two high. Seen on the invisible screen of the trials only, also before there was anything to write. With DejaVu Sans they show in other places too when a page is left, and with Adwaita Sans they have not been seen there.
- **Vulkan:** the driver for this graphics chip says that it is incomplete. In the trial both renderers drew exactly the same picture.

## Not tested

- Orca itself, only the interface that it reads
- input methods, although dwl offers what they need. `Escape` leaves the page before an input method sees it
- opening a link in the browser from a window without a network
- the mouse in an HTML mail, beyond scrolling to it
- a real mouse and a touchpad, only an invented one
- dragging files in from a real file manager, only from an invented program
- a real newsletter
- starting right after boot

## Decisions for the user

1. Use GTK4 without libadwaita for the window?
2. Show HTML mail with WebKitGTK, with everything remote blocked and no network for the window?
