# No entity hierarchy, attachments or prefabs

2026-10-30

- `crcbl-ecs` has no parent/child link and glTF hierarchies are flattened at
  import: a weapon in a hand, a rider on a platform, a turret on a vehicle. A
  parent system resolved before render extraction would build on
  `crcbl::scene_rig` and `System`'s arrays. P2.
- Nothing spawns a reusable bundle (components and children) with per-instance
  overrides; `.scn/` holds flat rows. Builds on `scn::Scene`, `crcbl::registry`,
  Reflect and the editor's id-reminting paste. Excluded from the MVP editor
  ([editor notes](../notes/editor.md)). P2.
