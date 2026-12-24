# Simulation and sample draws: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md).

- **Particles** redraw each live particle's size and spin every step; caching
  them costs particle storage (65,536 particles step in 0.31 ms).
- **Broadphase pruning** after the layer union: the contact path (`query_path`,
  `find_new_pairs`) is unpruned, a subtree of only triggers is not skipped, and
  statics mixed into crowd subtrees cost 2,621 Ir a ray (callgrind, 2026-11-01).
- **Physics placements:** `PhysicsWorld::set` refits the query BVH for an
  unchanged collider.
- **Pool scheduling** against horde's steering is unpriced (`crcbl bench jobs`).
- **Tumble's debug reading** hashes the whole world every draw (0.28 ms at 320
  balls); a cache must invalidate on every mutation.
- **Sparks and tumble** rewrite live instances on draws between simulation
  ticks.
- **Viewer's `Player::sample`** recomputes the deviation probes' rest positions
  every advance.
- **Puppet's `probes`** collects a vector each advance, though `Animator`'s docs
  say a frame allocates nothing; streaming it matched bit for bit in a copy.
- **Bracket** sorts the whole ladder every draw; **hud** builds its ability
  status strings twice; **orbit** re-propagates the trajectory on draws with no
  tick; **towers** sets every instance slot each draw.
- **`Gpu::set_world`** in asteroids and horde replaces its vectors through
  `clone_from`. Retained-copy prototypes were slower on horde.
- **Inventory** `find_slot` recomputes the rotated shape per cell; shard clones
  the grid each frame while the panel is open.
- **Enabled tracing** clones records into a snapshot under its locks.
- **Wind** evaluates gusts at zero amplitude; a shortcut must keep today's NaN
  results for infinite inputs. `Weather::gust_wavelength` is a public field, so
  zero set past `set_gust` gives NaN wind; tightening that is a contract
  decision of its own.
- **Logging** renders an accepted record once for the console ring and again for
  the sink.
- Horde's `SceneStats` asks `batch_count` for the batching
  `SpriteRenderer::begin_frame` then redoes.
