# Saves: header fields, the second writer, restore and CLI saves

2026-10-05

The rules are in [the simulation notes](../notes/simulation.md) (_What the
deleted 14-persistence plan left behind_); `crcbl_store::save`, `crcbl::save`
and `crcbl save`'s modules hold the decisions.

- **Header:** no thumbnail (deferred by the owner, 2026-10-05: it needs a GPU
  capture the headless save path lacks), no per-system versions, no on-rails
  elements or extension blocks. No game writes a scene reference (the engine has
  no content hash of a scene), and nothing reads the engine version back to warn
  or refuse.
- **"One serialization path" is not yet true:** shard and towers write their own
  payload inside one `SectorSave`, not `SnapshotWriter`'s output, so there is no
  engine-wide save, load and `hash_world` test either.
- **No payload migration:** a game's `PAYLOAD_VERSION` bump orphans its saves. A
  shared payload seam was declined until a game ships a bump with players' saves
  behind it.
- **`crcbl save` shows the container only.** The owner deferred a payload
  decoder hook. `restore` is refused by name until a game keeps an
  `AutosaveRing`. No test reads a platform data directory (`--app`).
- **A named slot cannot be read back**: `save SLOT` writes one, but `--resume`,
  _Continue_ and a server's `load` read the game's own file.
- **No CLI-triggered save of a running process** (deferred): it needs a save
  command kind and a CLI that joins with a token, or an authenticated local
  endpoint.
- **Durability:** the kill-during-write tests prove ordering, not the syncs (a
  kill is not a power cut), and a killed save strands a full-size `.tmp` that
  nothing ever removes.
- Untested: a server autosave at a wave's end, shard's console save landing, and
  the browser's "storage" panel section (not seen).
