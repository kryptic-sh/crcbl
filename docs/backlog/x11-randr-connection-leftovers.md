# X11: what the RandR `Connection` left

2026-11-11

`crcbl_x11::Connection` is dsplr's RandR client.

- Not run against a server: `set_panning` and `set_crtc_transform` (Xvfb refuses
  both, seen by dsplr), `GetMonitors` with several monitors, a connection dying
  mid-`poll_event`, and the provider, resource and lease `Notify` codes.
  `InvalidTime` never comes back from X.Org. CI's Xorg dummy pass
  (`run-x11-xorg-e2e.sh`, two CRTCs) runs only `crcbl-shell`'s tests and could
  cover `Connection` too.
- **`crcbl-shell`'s `x11::monitors` still decodes RandR itself**; moving it onto
  `Connection` also retires `has_extension` in `x11::connect`, which clamps a
  long name and discards the error.
- `set_reply_timeout` leaves `connect`, `xcb_flush` and a partly sent reply in
  `xcb_poll_for_reply` without a deadline; `wait` beside another thread in
  libxcb's reader is untested.
- `poll(2)` is declared twice (`crcbl-x11` and crcbl-shell's `wayland::ffi`),
  with separate helpers; a shared libc home would serve both.
