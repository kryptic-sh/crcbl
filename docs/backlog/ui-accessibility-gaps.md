# Accessibility: AppKit and what the tree does not say

2026-10-16

AccessKit is wired on Win32, Wayland and X11 behind the `accesskit` features.
Left (lyr and pikr):

- **AppKit** has no adapter (`accesskit_macos`).
- **Not stored or modelled:** a slider's value, range and step; a toggled state
  on a checkbox built without `Ui::checkbox`; `labelled_by` for captions; nested
  `TreeItem`s with level and set size; a reader's text actions
  (`SetTextSelection`, `SetValue`); `Increment`, `Expand`, `ScrollIntoView`; a
  link run as a `Link` (needs a link builder).
- Every update is the whole tree; its cost on a large outliner is unmeasured.
- **Untested:** the focus state passed to any adapter, an action arriving while
  the shell sleeps on Win32, deactivation on Linux, and X11 window bounds
  (`set_root_window_bounds` is never called, so node coordinates are
  window-relative).
- A selectable list's `ListBox` roles are checked in crcbl-ui; that the platform
  then offers its selection pattern was read from `accesskit_consumer`, not
  observed. A UI Automation test in
  `crates/crcbl-shell/src/win32/shell/tests/accessibility.rs` would show it,
  with no new dependency.
- `deny.toml` ignores RUSTSEC-2026-0370/0371/0372 (zbus 5's split crates), kept
  by the owner on 2026-10-21 until `accesskit_unix` is on zbus 6; then remove
  all three.
