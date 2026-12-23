# Scene format: dirty chunks, the command journal and sector sharding

2026-09-25

`crcbl_scene::scn`'s header names each.

- **Dirty tracking:** `Scene::save` rewrites every chunk; only the dirty ones
  should be, driven by replication's dirty sets. A cost, not diff noise (the
  writer is byte-stable).
- **Command journal:** an append-only `.scn.autosave.log` replayed after a crash
  and truncated by a save, over `crcbl::scene::edit::encode_op`'s wire form.
  `crcbl scene`'s `.crcbl-history` is bound to a saved scene's bytes, so it is
  not this journal, though it has the codec.
- **Sector sharding** (`sys/<name>/{sector}.ron`) waits on physics sector
  streaming.
