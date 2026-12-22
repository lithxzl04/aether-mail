# Interaction proposal

The first [window](user-interface.md#what-is-built) has the table of commands and a single pane. The rest is open.

[Requirements](../requirements.md), [C8](../research/existing-clients.md), [G1](../research/gui-frameworks.md). One registry holds action ID, context, enabled state, binding and accessible label. Drive Ctrl+K, menus, pointer and keyboard from it. Detect overlapping contexts and chord prefixes. Keep j/k and account switching out of text fields. Support compact single-pane navigation at 1366×768. Show cached age, pending edits and uncertain sends.

External compose selects explicit editor, VISUAL, EDITOR then internal fallback. Support Neovim, Vim, Helix and configured argv without shell evaluation. Persist base revision first, create private 0700 directory and exclusive 0600 file. Revalidate owner, type and size on return. Import changes as a new revision even on failure when recoverable. Compare base on concurrent changes, offer both. Keep recovery until durable import or explicit discard. Warn about swap and backup leakage.

Semantic tokens cover surfaces, focus, selection, text, error and contrast. Provide Catppuccin, Gruvbox, Nord, Tokyo Night, Dracula, Solarized, light/dark, custom and optional system palettes after license review. Portal preference with manual override. Test screen reader, focus order and mouse parity.
