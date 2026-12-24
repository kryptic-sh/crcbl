# Editor: viewport, gizmo and layout gaps, never seen on a device

2026-09-30

- **Nothing of the editor has been looked at on a device** and no golden or
  `vk-e2e` leg covers its window: the gizmo's fills and rings, selection
  outlines, grouped add list, play strip and tooltips, variant drop-down, path
  line, recovery bar, rename and field paste, drawn meshes.
- A ring edge-on still turns by screen angle and back halves draw; a turn snaps
  relative to the press; snap steps have no panel.
- A divider drag allocates targets for every size it passes (unmeasured); only
  UI scale one is exercised; texture rectangles are bilinear and unsnapped.
- Layout moves only by dividers (no drag-to-dock, no tabs); the inspector draws
  one row of a multi-selection; the scene pane pushes environment rows below the
  fold.
- Panels add 18.5 µs headless (release, 4 entities); `Document::outline` costs
  83 µs at 3000 entities and is cached on the entity count only.
- Nothing measures a scene of thousands of entities.
- `scene.rs`'s games' components have no rotation, on purpose: add the field,
  `Placement` turning and the loader together.
- **No fly camera:** the pane has the orbit camera alone, where the design asked
  for orbit and fly (`crcbl_render::fly::Flyer` exists).
- **No orthographic views:** `OrbitCamera::new` panics on an orthographic
  projection. Front, side and top need a zoom that scales `half_height`.
