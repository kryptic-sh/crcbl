# A lost window-system connection returns no error to the program

2026-10-27

The Wayland and X11 shells report every window destroyed when their connection
goes, but `ShellError::Disconnected` and `is_fatal` reach no caller: `pump`
returns nothing. Also, the Wayland `Conn::drain` returns early on any failed
flush, not only a full socket; limiting that to `EAGAIN` changed nothing the
tests or a killed sway could observe, so it was left.
