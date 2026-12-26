# Jobs: the pipeline topology and pool features are unbuilt

2026-08-27

The [jobs and threading](../plan/jobs.md) plan holds the design and rules. Only
the pool's workers start through `crcbl_jobs::spawn`.

- **Threads:** no input, sim, net or io thread (only pool workers are spawned
  and named), no timeline view, convergence report or ring and mailbox counters.
  cpal owns the DSP thread.
- **Input:** `InputTickState` is a flat `Vec` with no accumulate-then-swap, edge
  list or last-N ring, so a 3 ms tap can be lost in a 16 ms tick and the
  [prediction and lag compensation](../plan/prediction.md) plan's rollback has
  no ring to replay.
- **Pool:** only `par_for`. No `scope`, tree-ordered reductions (the first to
  want: a parallel sum in sim code fails the determinism test without one),
  relaxed mode, per-stage bump arenas or job handle.
- **Adoption:** `crcbl-phys`, `-anim` and `-vfx` do not depend on `crcbl-jobs`;
  horde and the sandbox's stress crowd drive `par_for` themselves.
- **Checks:** Miri only; no loom or TSAN. A targeted stress harness with a
  failure counter is the instrument if weak-ordering coverage is wanted.
- **Sweeps and queries for jobs:** `sweep_body` has no shared-borrow mirror, and
  the `&mut` side of `PhysicsWorld` has no `overlap_aabb_into`.
- Horde's `STEER_CHUNK` was chosen by argument and wants a release-build sweep.
  The pool's lost-wakeup window, which a worker's second search closes, has no
  test (none found in `pool.rs` on 2026-12-24).
