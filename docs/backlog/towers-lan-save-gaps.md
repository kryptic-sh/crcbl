# Towers: LAN co-op and save leftovers

2026-10-03

The engine's half is in [LAN](net-lan-real-network.md) and
[saves](save-format-and-verbs-gaps.md).

- **The exit criterion is unrecorded:** four machines, a real LAN, ten waves on
  a `--serve` found through the lobby, and whether friends find a session fun.
  `--serve`'s entry, its stdin reader and `main`'s dispatch run in no test, and
  Ctrl+C tells no player.
- A join waits over the local idle field (hiding it needs a frame with no
  forward pass), a failed `--join` exits 0, and `Gpu::set_map` has run only on
  the null backend.
- The lobby's host takes any free port; there is no port field.
- **No presence:** a player's cursor and picked kind never cross the wire, so
  nobody sees where a teammate is about to build.
- `--serve`'s stdin console is its own: `crcbl_console::Registry`'s host is a
  windowed `Loop`, so it has no place for towers' `quit` and `load`.
- A value outside `replica`'s schema drops its entity from the snapshot with one
  warning; nothing on the committed field can.
- **`Map::from_wire` and `save::decode` have no fuzz target**, on purpose
  (2026-10-03): towers' one dependency is the `crcbl` facade, so a fuzz crate
  compiles the whole engine. Unit sweeps cover every cut and bit flip. Revisit
  when the simulation is split from the drawing.
- **No in-game load** (only _Continue_ and `--resume`), no way to hand a
  player's save to a server but copying the file, and a close mid-wave loses the
  wave by decision.
- Untested: a load with joiners in the session or under real players, the save
  on a real window's close, and the OPFS save in a browser (no gate reads it).
