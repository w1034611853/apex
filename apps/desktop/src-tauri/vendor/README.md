# Windows input policy

These are the crates.io sources for tao 0.38.0 and muda 0.22.3, pinned via
Cargo.toml. Following FisiFla/replayed's no-sendinput patches, tao's Windows
force_window_active only attempts normal foreground activation. Muda's Windows
EditCommand::run no longer synthesizes shortcuts, so predefined edit menu
commands do nothing. Normal keyboard shortcuts are unaffected.
Tao also keeps every show and style update of a non-focusable window
non-activating (`SW_SHOWNOACTIVATE` and `SWP_NOACTIVATE`), including shows
after the creation-time focus marker has been cleared.

When updating, compare against the new crate sources, reapply these edits,
run scripts/check-forbidden-apis.sh from the repository root and verify the
Windows executable with scripts/check-pe-imports.py. Keep both licenses.
