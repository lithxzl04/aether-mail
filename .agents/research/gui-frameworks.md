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
