# Grid inventory: what the kit does not have yet

2026-10-06

`crcbl-inventory`'s grids, move protocol and stash are built, with shard and
breach as consumers. The [inventory](../plan/inventory.md) plan carries the
unbuilt features: nesting and the rollup through it, mounts and coverage, items
as entities, the commands' wire form and access grants, client optimism, weight
caps, the 3D inspect view, contested-loot hooks, container types and the icon
bake. What it does not carry:

- **A container cannot be removed** from an `Inventory` (a despawned corpse, an
  ended match); what happens to its contents is decided with it.
- **The stash is saved only when a caller asks**, has no migration chain (the
  first version bump adds one), and no sample server keeps one.
- **A deserialised `Grid`'s occupancy map is not re-derived**, so a tampered
  file can disagree with its placements. Either `Grid::relink(&Catalog)` at the
  load site, or a `LoadedGrid` type that only becomes a `Grid` through it. Only
  the crate's own tests deserialise one today.
- **`Stack` carries no per-instance data** (shard re-derives rarity from the
  loot seed), and **`ItemDef` has no room for a game's numbers** (breach's
  `RANGE_M`): an opaque value per item, a generic on `Catalog`, or side tables.
- Asking a grid "how many of tag X" walks its slots (breach's `is_armed`); add
  the method when a third consumer wants it.
- No consumer for `Grid::filter`, `split`, `merge`, `Grid::rotate`, or a turn
  mid-drag (`Held::refit`, `turn_quarter`).
- Commands need a fuzz target once they have a wire decoder; a `despawn`ed
  adopted id can be seen again (only minted ids are never reused).
- **EW will not adopt `GridDrag` for now** (EW's decision): revisit if EW moves
  its UI input onto `UiState`.
- Shard's pickup is a distance with no line of sight, so a stack can be taken
  through a doorpost (`apps/shard`'s `LOOT_REACH_M`).
