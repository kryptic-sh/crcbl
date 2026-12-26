# Secondary views and the overlay seam: what is missing

2026-09-15

`ForwardRenderer::create_view` and `add_passes_with_views` ship.

- **Each view builds its own post pipelines** (SSAO, SSR, bloom, FXAA and the
  rest), so `create_view` mid-play hitches, and a view made at load can still
  hitch on its first drawn frame, where the optional passes are built
  ([start-up pipelines](rendering-startup-pipelines.md)). Split each into a
  shared pipeline half and a per-view ring half.
- **A view samples the primary camera's cascades**, so a scope looking past
  `shadow::DISTANCE` sees unshadowed distance; the ADS cascade-range knob and
  the PiP LOD bias of the
  [first-person rendering](../plan/first-person-rendering.md) plan are unbuilt.
- **Timers, counters and overlays are the primary camera's alone:** view passes
  carry the primary's labels and `MAX_TIMED_PASSES` does not count them (an
  application adding overlay or view passes budgets its own timers), and debug
  draw, ground grid and atlas viewer are not recorded into a view. Render scale
  applies to every view, by choice.
- `add_skinned_passes_with_overlay` has null-backend graph coverage only: no
  real device has drawn an overlay with depth occlusion (EW's scope compositor
  was to, and does not call it yet).
- **Lantern's security monitor is still a second `ForwardRenderer`**
  (`apps/lantern/src/gpu.rs`): porting it to `create_view` would drop a second
  residency of the scene.
- A UI rectangle sampling a view (`DrawList::texture`) has drawn on Vulkan,
  D3D12 and Metal (`forward_e2e`'s `views::ui`), never in a browser: no web demo
  uses it.
- `OffscreenSetup` holds one view per run, so no screenshot path draws a
  secondary view.
- Lantern's two renderers import their pages under one label
  (`BASE_COLOR_PAGE_LABEL`), so a graph dump cannot tell them apart.
