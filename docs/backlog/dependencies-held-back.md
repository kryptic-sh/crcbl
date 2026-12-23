# Dependencies held back

2026-11-27

- **`windows`/`windows-core` 0.101 wait for `cpal`**: `cpal` 0.18.2 and
  `accesskit_windows` 0.35.3 are on 0.62, and moving `crcbl-mixer` alone puts
  two copies in the tree. Move when they do.
- **Held at the 0.23.0 cut**, each asking for a second Windows crate that
  `deny.toml` refuses (read from the lockfile, `cargo deny` not run): `async-io`
  2.6.0, `async-signal` 0.2.14, `polling` 3.11.0 (`windows-sys` 0.101), `jni`
  and `jni-macros` 0.22.4 (`windows-link` 0.100). `windows-sys` was pointed back
  with `cargo update -p windows-sys@0.101.0 --precise 0.61.2`. **A plain
  `cargo update` brings it all back.**
- **Major releases waiting:** `naga` 31 (`crcbl-shaders`), `taffy` 0.17
  (`crcbl-ui`), `windows`.
