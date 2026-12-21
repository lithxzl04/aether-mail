# G1 • GUI shortlist • 2026-12-22

High confidence descriptions from [S29–31,66–69,123](references.md), low confidence relative cost until measured.

- GTK4 Rust bindings offer native list factories and selection models. Prefer a GTK4 baseline for keyboard focus and accessibility testing. Native library versions constrain deployment. Evaluate libadwaita separately because arbitrary palettes could conflict with its styling. Binding licenses do not cover all native libraries.
- Iced's reactive messages fit centralized commands and custom themes. Ratatoskr S05 shows a comparable design exists but explicitly warns about maturity. Require screen reader, IME and software rendering parity before choosing it.
- Slint separates declarative markup from Rust logic. Additional tooling and license options warrant redistribution review against the intended project license.
- No Electron justification in hand. Compare identical virtual lists, draft edits, accessibility tree, portal changes, HTML isolation and frame stalls on dwl before commitment. No inference about RAM from language.
