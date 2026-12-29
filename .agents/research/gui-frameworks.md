# G1 • GUI shortlist • 2026-12-22

High confidence descriptions from [S29–31,66–69,123](references.md), low confidence relative cost until measured.

- GTK4 Rust bindings offer native list factories and selection models. Prefer a GTK4 baseline for keyboard focus and accessibility testing. Native library versions constrain deployment. Evaluate libadwaita separately because arbitrary palettes could conflict with its styling. Binding licenses do not cover all native libraries.
- Iced's reactive messages fit centralized commands and custom themes. Ratatoskr S05 shows a comparable design exists but explicitly warns about maturity. Require screen reader, IME and software rendering parity before choosing it.
- Slint separates declarative markup from Rust logic. Additional tooling and license options warrant redistribution review against the intended project license.
- No Electron justification in hand. Compare identical virtual lists, draft edits, accessibility tree, portal changes, HTML isolation and frame stalls on dwl before commitment. No inference about RAM from language.

# G2 • What the three toolkits offer • 2026-12-23

Read, not run. A research agent collected this, mostly from primary sources through a summarising tool. The points marked "checked here" were looked up on the development laptop. Versions: gtk4 0.11.5 with GTK 4.24, iced 0.14.0, Slint 1.19.1.

||GTK4|iced|Slint|
|---|---|---|---|
|Screen readers|AT-SPI by default|[none](https://github.com/iced-rs/iced/issues/552) in the release or on master. A [proposal](https://github.com/iced-rs/iced/pull/3281) was closed unmerged in 2026-03. No AccessKit in the manifest (checked here)|[AccessKit](https://raw.githubusercontent.com/slint-ui/slint/v1.19.1/api/rs/slint/Cargo.toml) by default. Lists report their length|
|Long lists|[built in](https://raw.githubusercontent.com/GNOME/gtk/main/gtk/gtklistview.c), at most 200 row widgets|has to be written|built in|
|Editor with undo|[yes](https://docs.gtk.org/gtk4/class.TextBuffer.html)|[no undo](https://raw.githubusercontent.com/iced-rs/iced/0.14.0/widget/src/text_editor.rs)|[since 1.19](https://docs.slint.dev/latest/docs/slint/reference/std-widgets/views/textedit/)|
|HTML mail|[WebKitGTK 6](https://webkitgtk.org/reference/webkit2gtk/2.39.91/migrating-to-webkitgtk-6.0.html), whose web process is always sandboxed. No single switch for "offline" was found|none|none. Workarounds use a GTK3 window or the young Blitz|
|Own colours|CSS|palette and styles|own widgets needed, because the [standard palette](https://docs.slint.dev/latest/docs/slint/reference/std-widgets/globals/palette/) is read-only|
|License|LGPL-2.1+, bindings MIT|MIT|GPL-3.0, paid, or [royalty-free](https://raw.githubusercontent.com/slint-ui/slint/v1.19.1/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md) with a visible notice|
|Changes|C library stable within 4, bindings break per 0.x|breaks per 0.x, calls itself [experimental](https://raw.githubusercontent.com/iced-rs/iced/master/README.md)|1.x, a release every 2 to 3 months|

- WebKitGTK has [security notices](https://webkitgtk.org/security.html) often, the latest on 2026-12-18. `cargo audit` does not see them, nor those of GTK.
- On this Haswell GPU, GTK may choose an incomplete Vulkan driver. `GSK_RENDERER=gl` avoids it. To be tried.
- The agent suspected that dwl lacks the protocols for input methods. It has them: the running dwl 0.9 offers `zwp_text_input_manager_v3` and `zwp_input_method_manager_v2` (checked here). The portal also reports the dark preference (checked here).
- Not verified: Orca with any of them, and drag and drop from other programs.

# G3 • The same program in three toolkits • 2026-12-23

Measured on the development laptop (i5-4300U, Haswell graphics), outside the repository. Each program shows 100,000 invented messages that are made when needed, a selected row, `j` and `k`, and a text editor, in Gruvbox colours. They ran in a headless sway at 1366×768 and 60 Hz with the real graphics chip, one after the other. gtk4 0.11.5 with GTK 4.24.1, Slint 1.19.1, iced 0.14.0, webkit6 0.6.1 with WebKitGTK 2.54.3.

**Conditions:** a browser used more than one processor core the whole time. The programs took turns, so they can be compared with each other. The absolute times would be shorter on an idle computer.

|Program and renderer|First frame, median of 5|Idle memory (PSS)|Processor time for 300 rows in 5 s, two runs|Frames|
|---|---|---|---|---|
|GTK, OpenGL|953 ms|84 MB|1.43 and 1.05 s|about 348|
|GTK, Vulkan|1006 ms|78 MB|1.19 and 1.40 s|about 327|
|GTK, software|854 ms|52 MB|1.84 and 1.87 s|about 309|
|Slint, OpenGL|240 ms|61 MB|1.01 and 1.05 s|300|
|Slint, software|not comparable|25 MB|1.55 and 1.27 s|not counted|
|iced, wgpu|468 ms|85 MB|4.56 and 4.56 s|about 67|
|iced, software|250 ms|40 MB|4.51 and 4.65 s|about 64|

- None used the processor when idle.
- The Slint software renderer reports no frames, so its start was taken before the first picture.
- iced was not tuned. The program lays out each row again on every move, and keeping rows by their key would probably help.
- GTK started in 0.29 s with the Adwaita icon theme and in 0.78 s with Papirus-Dark (4 runs each). Setting the theme in the program, before or in `activate`, changed nothing.
- GL and Vulkan pictures of GTK had no different pixel.

**Accessibility,** read through AT-SPI: GTK and Slint show the list, each row with its position and the total, the selected row and the text of the draft. Slint does so once the program declares the count and that rows can be selected. iced does not appear. This corrects the doubt in G2 about positions in GTK lists.

**Typing** `héß日` with a virtual keyboard worked in all three, and `j` and `k` stayed letters in the editor. In GTK, `Tab` leaves a list only if that is set.

**Trackers.** A page with 26 remote addresses (style sheets, fonts, pictures, frames, media, scripts, preconnect and refresh) and a server on loopback:

|Setting|Different requests|
|---|---|
|WebKit as it comes|10|
|Scripts off|10|
|Scripts off, a content filter for everything but `data:`, `cid:` and `about:`, no navigation|0|
|As it comes, in a network namespace of its own|0|

- "As it comes" is a lower limit. Its page had not finished loading after 8 seconds.
- The filter language knows no "or". An invalid rule gives an error and no filter.
- The web process has its own user, mount, process, network and IPC namespaces. The network process has none.
- DNS lookups were not watched, because the page used an address.
- All processes together took 220 MB with the filter.

**Audit** of the trial lock files: no vulnerabilities. GTK with WebKit has no warnings, Slint has 7 for unmaintained packages, iced 5, and one for unsound code in `lru`. GTK and WebKit themselves are not covered.

# G4 • HTML mail in the real window • 2026-12-24

webkit6 0.6.1 with WebKitGTK 2.54.3 on the development laptop, in an invisible sway, without a real network. The mail had 45 kinds of remote addresses, each with a host name of its own: style sheets, fonts, pictures, frames, media, preconnect, refresh, scripts, forms and others.

**What a sender would see** if the window did have a network. A name server and a web server in the same namespace answered everything:

|Setting|Names looked up|Hosts that got a request|
|---|---|---|
|WebKit as it comes, 41 kinds without media|31|29|
|Scripts off, 41 kinds|25|24|
|Scripts off and the policy (CSP), 41 kinds|1, by `preconnect`|0, but a connection was opened|
|Scripts off and the rule, all 45 kinds|0|0|
|Scripts off, the rule and the policy, all 45 kinds|0|0|

**Without a network** a fake nscd wrote down the names it was asked for:

|Window|Names|
|---|---|
|As built|none|
|Without the rule and the policy|none|
|Also without the empty folders|some, among them `css` and `preconnect`|
|With a rule that is invalid|none, and it shows the text|

- The number of names in the third line is too low and differs between runs, for a reason that was not found. A zero counts, because the first lookup is always seen.
- With media allowed, the mail made WebKit's process crash, because GStreamer has no plugins here. Media is off.
- **Time:** the first HTML mail was drawn 0.6 to 0.9 s after it was opened. Another one in the same view took 3 to 5 ms for a small mail, and 320 to 420 ms in a new view. So the view is kept.
- **Memory:** 187 to 285 MB for the window and WebKit together.
- **Memory-hungry mail:** 12 grey pictures of 9000×6000 in 1 MB of HTML reached 1.8 GB. A grid with 9,999 rows and columns in 5 kB of HTML never finished and reached 1.1 GB. Both end with the text. 60,000 nested tables did no harm.
- **Written to disk:** nothing from the mail. Only the shader cache of the graphics driver, as with every GTK program.
- **Accessibility:** headings, paragraphs and links of the mail are on the accessibility bus.
- Smooth scrolling loses commands that arrive while it is still moving, so it is off.

**Security notices:** [WSA-2026-0008](https://webkitgtk.org/security/WSA-2026-0008.html) of 2026-12-18 names five faults that 2.54.3 still has. Two are memory corruption by crafted content. 2.54.4 corrects them. All branches of nixpkgs had 2.54.3 on 2026-12-24.

**Again with 2.54.5** ([T56](../logs/index.md)), the version that Aether uses now:

- As built, the window asked for no name and sent no request, with all 45 kinds of addresses.
- With the empty folders taken away, the rule and the policy alone also let no name through. Without all three, `css` was asked for. So both still work in this version.
- 224 MB with the mail open and 282 MB after five of them. The pictures reached 1.8 to 2.0 GB in three runs, the grid 1.1 GB, and the nested tables 210 MB.

Not covered: the mouse, a real newsletter, a faulty WebKit that breaks out of its sandbox, and other graphics drivers.

# G5 • Opening links and saving files from the locked-down window • 2026-12-24

A small program took the same steps as [main.rs](../../crates/window/src/main.rs) and called xdg-desktop-portal 1.22.1 on the development laptop under dwl. Only calls that show nothing were made. GTK 4.24.1 was read as source code, not run.

|Process|Portal calls|A program it starts|
|---|---|---|
|Ordinary|work|has the network|
|Own network, user and mount namespace|work|**has no network**|
|Not dumpable|**refused**|has the network|
|Both, as Aether's window|**refused**|**has no network**|
|A helper started by such a window|work|has no network|

- **Why:** the portal finds out who calls by opening `/proc/PID/root`. The kernel forbids that for a process that is not dumpable, which Aether sets against core dumps ([ADR-0006](../decisions/ADR-0006-lock-follow-ups.md)). Starting another program resets it, so the helper gets through. The error is `Portal operation not allowed: Unable to open /proc/…/root`.
- **The version of the portal can still be read,** so GTK believes that it can use it. From its source: a [save dialog](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.24.1/gtk/gtkfilechoosernativeportal.c) would then neither appear nor report an error, and `GtkUriLauncher` would fail.
- **Saving:** `GDK_DEBUG=no-portals`, set before GTK starts, should bring GTK's own dialog. Not tried.
- **Links:** a small helper that is given only the address and calls the portal. The portal then starts the browser, outside our namespace. The question whether it may was answered with yes (`SchemeSupported`). No browser was opened.
- **Light or dark:** the portal's settings are refused too, so the window cannot follow the desktop that way. [PROJECT](../../PROJECT.md) asks for it.
- **An external editor** started by the window has no network either. For most editors that is good, but some plugins need it.
- `systemd-run --user` works from the locked-down window and starts programs with the network. So the namespace stops a mistake, but not a window that is taken over: whoever controls it can ask systemd to start anything. Whether WebKit's processes can reach the session bus too was not tested.

High confidence for the table, medium for what follows from GTK's source.

**Checked again** on the same day by another session, for the first four rows, with the same result.

- **The order of the steps matters.** If the program is started again after it has its namespaces, the portal works although the process is not dumpable. **Do not do this:** any program of the user can then read the window's memory (`process_vm_readv` gave the text). In the order of [main.rs](../../crates/window/src/main.rs) that is refused. The kernel lets the owner of a namespace look into programs that were started inside it.

# G6 • What an editor leaves of a draft • 2026-12-24

An invented text was typed into a file with Neovim and nano, each with an empty home folder. Then the editor was closed properly, got a hangup, or was killed after more than 4 seconds. Afterwards every file was searched for the text.

|Editor|Saved and closed|Hangup|Killed|
|---|---|---|---|
|`nvim`|in `shada`|in `shada` and the swap file|in `shada` and the swap file|
|`nvim -n -i NONE --cmd 'set noundofile nobackup nowritebackup'`|nothing|nothing, text lost|nothing, text lost|
|`nano`|nothing|in `draft.eml.save` beside the file|nothing, text lost|

- Neovim's files are in `~/.local/state/nvim`. The user's own settings and plugins were not loaded, and they can write more.
- From [Vim's](https://raw.githubusercontent.com/vim/vim/master/runtime/doc/starting.txt) and [Helix's](https://raw.githubusercontent.com/helix-editor/helix/master/helix-view/src/document.rs) sources and manuals, not tried: Vim has its swap file beside the file and `~/.viminfo`. Helix has a short-lived `.bck` beside the file and a log.
- **`$XDG_RUNTIME_DIR` is in memory, but memory can be swapped out.** The development laptop has a swap file on a disk that is not encrypted. Leaving a file out of swap needs a mount option that an ordinary user cannot set. (Corrected on 2026-12-29: `ramfs` does it, see [G7](#g7--an-editor-that-leaves-nothing-on-the-disk--2026-12-29).)
- **When is the editor closed?** `xdg-terminal-exec` starts a terminal, but some terminals return at once, so its end says nothing ([README](https://raw.githubusercontent.com/Vladimir-csp/xdg-terminal-exec/master/README.md)). It is not installed on the laptop, foot and kitty are.

High confidence for the table.

# G7 • An editor that leaves nothing on the disk • 2026-12-29

Invented text, an invented empty home folder, Linux 7.3.10, Neovim 0.13.0, nano 9.3. Everything ran in a private namespace like the one that the window [makes for itself](../../crates/window/src/main.rs), without a network.

**G6 was wrong in one point: an ordinary user can keep a file out of swap.** Not with `tmpfs`, whose option for that the kernel [refuses](https://github.com/torvalds/linux/blob/master/mm/shmem.c) in a private namespace, but with `ramfs`, which it [allows there](https://github.com/torvalds/linux/blob/master/fs/ramfs/inode.c) and never swaps.

|60 MB of content, then the kernel is told to free memory|Swapped out|
|---|---|
|`tmpfs`, as in `$XDG_RUNTIME_DIR`|61.0 MB|
|`ramfs`|1.1 MB of the programs, nothing of the content|

**Side files.** With `XDG_STATE_HOME` and `XDG_CACHE_HOME` pointing into the `ramfs`:

|Ended by|Neovim, on the disk|nano, on the disk|What was typed but not saved|
|---|---|---|---|
|closing|nothing|nothing|—|
|hangup|nothing (without this: the swap file)|nothing|Neovim: in its swap file. nano: in `mail.txt.save`. Both in memory|
|kill|nothing (without this: the swap file)|nothing|Neovim: in its swap file. nano: lost|

Neovim's plugins stay usable, because `XDG_DATA_HOME` and `XDG_CONFIG_HOME` are left alone.

**Saving without `:w`.** With one `autocmd` on the command line Neovim wrote every key to the file, after 2 ms, 3 ms at worst. Undo still worked. When its terminal was taken away while typing, it was gone after 1 to 7 ms and the text was complete, five times of five.

**An ordinary terminal works.** On an invisible dwl, `foot` 1.28 and `kitty` were started from inside the namespace. Both saw the private file and returned only after Neovim had ended.

**What it does not hide.** The private folder is not visible to other programs in the usual way. But one that looks for it on purpose can read it through `/proc/PID/root` of the editor. The editor's own memory can be swapped out like that of every program.

**The name of the file matters.** For `.eml` Neovim breaks lines at 72 characters, for `.txt` it does not.

**A terminal inside the window** would be [VTE](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html): 0.84.1 in the pinned nixpkgs, LGPL-3.0-or-later, 0.6 MB to download, with the crate [vte4](https://crates.io/crates/vte4) 0.10 (MIT) for our GTK version. The NVD lists four security notices since 2003, the last from 2024. Not tried.

High confidence for what was run. Not tried: Helix, Vim, other terminals, and the user's own Neovim settings. From their sources: Helix can [save by itself](https://docs.helix-editor.com/editor.html) if its settings say so, and does not handle a hangup.

# G8 • Designed mail on a dark page • 2026-12-29

Invented mails in a small program with the reader's settings (no JavaScript, the same policy), WebKitGTK 2.54.5, on an invisible dwl. The scripts and `before-after.png` are in `.cargo/webkit-update/trials/dark`. Another build ran beside it, so times are only comparable with each other.

**The fault.** A user of T77 saw a mail with missing text. Since [T71](../logs/index.md#t71--composer-file-picker-and-html-canvas) the reader sets `color-scheme: dark`, so text without a colour is white. Many mails set a white background and rely on black text. Reproduced with the installed build. The other way round, `color:#000000` without a background is almost unreadable.

**WebKit has what Apple's mail program uses.** Two features are off and marked [`embedder`](https://github.com/WebKit/WebKit/blob/main/Source/WTF/Scripts/Preferences/UnifiedWebPreferences.yaml): `ColorFilter` and `PunchOutWhiteBackgroundsInDarkMode`. WebKitGTK's public call for features turns them on. The first allows [`-apple-color-filter: apple-invert-lightness()`](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/css/CSSProperties.json), which changes the colours of text, backgrounds and borders one by one and leaves pictures alone.

|Mail|As now|Light page|Filter of WebKit|`filter: invert(1) hue-rotate(180deg)`|
|---|---|---|---|---|
|White card, some text without a colour|**text invisible**|right|right, dark grey card|right, black card|
|Yellow button, gradient|as sent|as sent|kept, a little calmer|yellow becomes brown, gradient garish|
|Black or dark blue text, no background|**hardly readable**|right|light text, light blue|the same|
|Black logo on nothing|as sent|as sent|hardly visible|not visible|
|Dark bar at the top|as sent|as sent|becomes light|becomes light|
|Already dark|right|right|**becomes light**|**becomes light**|
|With a dark version of its own|right|light version|**becomes light**|**becomes light**|

- **Text without a colour is not filtered,** unless a style sheet of ours names one. With `color: #000` on `:root` it works.
- **Links** in the usual `#0000ee` get a contrast of only 2.5 on the dark card, `#003a9e` gets 6.4.
- **White becomes `#333333`,** not the `#101113` of the window.
- **Cost** for a mail with 4,000 coloured rows: 1.7 s of processor time instead of 1.3 to 1.6 s, and up to 15 MB more memory.
- **How to recognise a dark mail:** WebKit can draw the page and hand over the picture. Its mean brightness was 0.08 and 0.07 for the two dark mails and 0.89 for the light one. Mails without a background cover nothing of the picture. It took 0.3 to 0.8 s under load, and only works once the view is shown.

**Others.** [Thunderbird 140](https://heise.de/-10478570) darkens messages by itself and has a button that brings the light colours back. Senders can offer a dark version with a [media query](https://www.caniemail.com/features/css-at-media-prefers-color-scheme/), which Apple Mail follows and Gmail does not.

High confidence for these mails and this version. Not tried: real newsletters, `PunchOutWhiteBackgroundsInDarkMode`, printing, and a screen reader.

# G9 • A white logo on a dark bar • 2026-12-29

The user showed a mail in another mail app, with a white logo on a dark bar that stays dark. The prototype of G8 drew an invented mail like it, WebKitGTK as in G8.

- **The filter hides such a logo.** It turns the bar from `#333333` to `#d6d6d6` and leaves the picture white, a contrast of about 1.5.
- **One more rule keeps the bar:** `[style*="background-color:#333333"] { -apple-color-filter: none }`. Bar, logo and white text then stay as sent, and the rest is dark as before. The colour was written into the mail by hand here. Aether would have to find dark backgrounds in the HTML first.
- **A coloured picture** without a background looks right either way.

The pictures were part of the mail. Whether the ones in the user's mail come from the internet was not looked at, because the mail is not the agent's. Not tried: other ways to write the colour, light boxes inside a dark bar, and dark backgrounds from a style sheet.

# G10 • Pictures that the window hands to WebKit • 2026-12-29

A small program apart from Aether, WebKitGTK as in G8, on an invisible dwl in a network with nothing in it. Invented mails like the one of the user. The scripts are in the untracked `.cargo/webkit-update/trials/pictures`.

**The way works.** Addresses of pictures in the HTML were replaced by `aether-picture:0`, `:1` and so on. WebKit asked the program for each one ([register_uri_scheme](https://webkitgtk.org/reference/webkit2gtk/stable/method.WebContext.register_uri_scheme.html)), with JavaScript off, after the scheme was allowed in the blocking rules and in `img-src`.

- **Kinds:** `img`, a background in a style, and an `img` inside `picture` whose `srcset` was made ineffective. A missing picture shows its text and a small sign.
- **The text does not wait.** The mail was drawn completely at the first look, 0.3 s after the start of the load, and the pictures appeared after 1.2 s, when the program gave them out.
- **`Finished` waits for all pictures.** With one that never came, the view was still loading at the end of the trial, 5.5 s later. Aether shows a mail at `Finished` and ends WebKit after 5 s, so both have to change.
- **Dark bars:** one rule for each background colour in the HTML, `none` for dark ones and the filter for light ones. The bar and a dark box stayed, and a light box inside the dark one was darkened. This goes further than G9.

**The web library** ([reqwest 0.13.5](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html#method.dns_resolver), in use for JMAP) can be given its own lookup of names, where private addresses can be refused. A number in place of a name does not go through it (`try_parse` in hyper-util 0.1.22), so that has to be checked apart, also after each redirect.

**Others.** [Gmail](https://support.google.com/mail/answer/145919) shows pictures by default, asks first if a sender or a message looks suspicious, and says that senders may sometimes know that a mail was opened. It loads them through [servers of Google](https://support.google.com/a/answer/3299041). Thunderbird [blocks them](https://support.mozilla.org/kb/remote-content-in-messages) by default and can allow all. Its page was read only as a search result, and so was a [study of 44,449 mails](https://www.eecis.udel.edu/~hnw/paper/infocom18b.pdf) that found trackers in up to 24.7 %.

High confidence for these mails and this version. Not tried: real mails, a real server, large or animated pictures, and many at a time.
