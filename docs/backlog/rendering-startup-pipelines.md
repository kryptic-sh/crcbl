# Start-up pipelines: what the parallel build left

2026-10-30

The forward mesh batch, grass and `DrawGen` pipelines compile in parallel on vk,
dx12 and mtl (`crate::pipeline_batch`), and post passes are built on first use.
Left, from a read-only review (measured only on radv):

- The mesh batch and `DrawGenPipelines::new`'s two batches still run one after
  the other.
- dx12 and Metal gains are unmeasured, and dx12's compile-window test covers
  only compute.
- Each view compiles its water and grass pipelines in a batch of its own, so a
  frame that first has content on several views pays one batch per view, one
  after the other.
- The null backend's `destroy_*` on a dead handle is silent, so
  `partial_builds.rs` proves nothing leaks, not that each handle is released
  once. Fix: report a dead-handle destroy, or count in the tests.
- `ForwardRenderer::build` builds `GrassScene` before the struct literal so a
  grass failure rolls back; no null-backend switch can fail its upload, so that
  order is untested.
- The serial-or-parallel choice is a `match` on the backend in
  `pipeline_batch::concurrent`; a capability would be the seam's idiom.
- Metal's jobs run with no autorelease pool.
- A lazy build that fails inside `begin_frame` now ends the game where it used
  to fail at start-up.
- `ForwardRenderer::with_scene_on_path` has no serviced form, so tide's renderer
  build does not feed a loading screen.
- Metal compiles MSL source per shader module (`create_shader_module_impl`),
  cost unrecorded (no Apple hardware here). Candidates: reuse modules, an
  `MTLBinaryArchive`, asynchronous compilation.
- A scene whose only masked material is double-sided still compiles the unused
  single-sided cutout.
