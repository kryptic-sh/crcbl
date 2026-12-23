# Debug console and autoexec: gaps

2026-09-24

- A client's console shows a `SIM` variable's default, not the host's value (no
  replication or query), and `toggle` and `reset` refuse one instead of sending
  a set.
- Two peers' sets in one tick are ordered by admission, not arrival, and no cap
  beyond the inbound rate limit.
- `bind` writes `Binding::Key` only; a mouse, axis, `Wasd`, chord or pad binding
  can be listed and cleared, not written back.
- A pasted newline joins two lines (control characters are dropped). Running
  each line needs a queue drained one submit at a time.
- Of the `HostedGame::actions` overrides only asteroids' and breach's are driven
  by a typed `bind`; the rest would compile if they forwarded the wrong map.
- No dedicated server takes a variable set at its console: `towers --serve` and
  `crcbl edit --serve` read their own commands only, and
  `Host::submit_console_set` is the seam.
- Untested: the sandbox's copy of the session's cube in `HostedGame::tick`.
- `autoexec.cfg`: CI observes `Loop::new` running it on X11 and in a browser
  only (`run-samples-windowed.ps1` covers Windows by hand); nothing covers
  Wayland or AppKit, or the `Autoexec::Nowhere` arm. `Autoexec` is public with
  no outside consumer.
