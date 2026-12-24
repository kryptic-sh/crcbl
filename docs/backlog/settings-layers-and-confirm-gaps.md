# Settings: overrides a browser cannot take, and the confirm prompt's gaps

2026-10-05

`crcbl::settings::launch` and `confirm` are built; their module docs hold the
decisions.

- **The browser takes no `--set`** and `crcbl::impl_web_pending!` boots
  `Options::default()` without `Common::install_settings`, so a web sample that
  declared game defaults would not get them. None declares any yet.
- `apps/sandbox` takes no `--set` (its parser is its own), and no environment
  variable overrides a key.
- `crcbl settings list` cannot see a game's compiled-in defaults, and lists a
  value the game would refuse as the file spells it.
- **Confirm prompt:** Escape does not revert (the pause toggle in
  `Loop::frame_body` would have to yield); a second finger cannot press it; the
  options rows show the file's word, not `--fullscreen`'s or `--pacing`'s.
- No windowed run or real swapchain has shown the prompt or a kept change.
- No `resolution` row: [quality keys](rendering-quality-preset-rows.md).
- **`crcbl settings` handles scalars only:** `list` types a list or table as
  `other`, `get` refuses it and `set k "[1, 2]"` stores a string. Reading needs
  dynamic keys in the CLI's `Json`; writing needs a decided spelling.
- The default config path on Windows and macOS is exercised only by CI.
- No test relaunches `apps/options` against a platform config directory: its
  restart tests run over a scratch profile, so only a hand run twice has checked
  the platform path.
- **"Every key" is not enumerated end to end:** nothing sets each `Read` key of
  `catalogue()` through `crcbl settings`, dumps the file and checks the `Named`
  ones are refused.
