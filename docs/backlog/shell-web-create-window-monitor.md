# Web: should `create_window` refuse an absent monitor?

2027-01-02. `WebShell::set_mode` and every other backend's `create_window`
refuse `DisplayMode::Borderless` naming a monitor that is not connected, with
`ShellError::NoSuchMonitor`. `WebShell::create_window` does not call
`role::check_borderless_monitor`: it records the mode as asked and returns a
window.

Decide one:

- Refuse there too, so the seam answers alike everywhere. It is one call, and a
  test beside `a_mode_naming_a_monitor_that_is_not_there_is_refused`.
- Keep it, and say in `create_window`'s doc that the web shell does not refuse.
