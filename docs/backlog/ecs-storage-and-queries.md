# ECS storage, shared reads and allocations per tick

2026-11-02

Asked by the owner (contiguous storage, and whether it is used). Each
`System<T>` owns one dense `Vec<T>` plus a SipHash `HashMap<Entity, usize>`;
walking one system is as fast as a `Vec`, but joining another system's value
hashes the handle: 18–95 ns an entity against about 2 ns for a sparse `Vec<u32>`
(Ryzen 9 9950X3D scratch bench, N = 1k–1M). The design calls are in
[the ECS shape calls](ecs-shape-calls.md).

- **Swap `entity_to_index` for a sparse `Vec<u32>`** checked through
  `index_to_entity`. Confined to `System<T>`, about a day.
- **Shared reads:** add `SystemTrait::as_any` and `World::system::<T>()`, then
  drop `&mut World` from `Registry`'s read-only methods. Every implementor
  changes in one commit.
- **Editor play:** `scene_physics` `BodyPlay::tick`/`follow` allocate and
  resolve by name per body per tick; resolve at `register`.
- **Towers' `mirror`** (`game/play.rs`) is O(N²) and allocates per tick.
- **Per-snapshot allocations:** `peer::collect_systems`, towers'
  `FieldReplica::entity_count`, horde's `refresh_views`.
- `crcbl-ecs/src/lib.rs` calls the storage "SoA"; it is an array of `T`.

**The parallel schedule**, built 2026-10-06, is used only by `crcbl-cli`'s bench
and `sim`: no host turns a pool on, the bench is synthetic, towers'
`parallel_tests` cannot go red, towers' `FieldReplica`/`Readout` handles and
force providers sit outside the access seam, two `Shared` of one name are not
refused, release builds are untested, and only a harness world has a killer
test.

Not audited: horde's `PhysicsSystem` lookup cost, hecs or Bevy comparisons, the
apps that spawn nothing, the query world, `crcbl-nav`, `-inventory`, `-anim` and
wasm.

- **The churn soak runs without replication:** `churn_soak.rs` is the ECS half.
  Drive the same churn through a `Server`, an `InMemoryTransport` and a `Client`
  (`client_server_session.rs`'s fixture), and assert no baseline store keeps a
  despawned entity; skip one removal to see it go red.
