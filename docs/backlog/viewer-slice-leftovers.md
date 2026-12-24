# Viewer: skinning, grid, slider and debug-view leftovers

2026-09-06

The exit criteria are [their own item](viewer-exit-criteria.md).

- **Skinning:** one region and dispatch per instance, not per mesh row; only the
  first skin is posed; a skin whose roots hang from different nodes is placed by
  the first; `crcbl::scene_rig::skinned_of` repeats `place_instances`' order and
  skins nothing if it disagrees (a node on `GltfInstance` would delete the
  walk); a `Vec<SkinRange>` is allocated per frame.
- **No node or mesh tree and no per-material or per-texture list:** the `I`
  panel shows totals. Audit `crcbl-ui` before adding widgets.
- **The skeleton overlay projects each joint by hand** (`anim.rs`, UI-space
  polylines), so a joint behind the mesh draws in front; `DebugDraw::line` would
  remove the copy and depth-test it.
- **Grid floor:** its pixels are checked on Vulkan only and no golden turns it
  on; the browser demo draws it unread, and Metal has not run it.
- **Exposure slider:** no keyboard of its own, and its groove is flat
  rectangles.
- **Wireframe:** the pipeline lives until `destroy`; its pixel proof is
  unmeasured on the indirect path; the browser's refusal was never run.
- **Normals view:** run on Vulkan only. `REFLECTIONS` adds a faint edge term no
  caller hits, since the viewer requests no effects.
- `load_and_report`'s `drew_nothing` branch is unreachable: `model::load`
  already answers `NoGeometry`.
- `--tick-hz` paces only the heartbeat's ticks here, while `USAGE` in `args.rs`
  still says it paces the look at the file: drop the flag, or keep it like the
  other samples and fix the text.
- **`crcbl_assets::watch`'s modification time is unpinned:** every
  `watch::tests` edit changes the length too. A same-length edit with the time
  moved by `File::set_modified` would pin it.
- The browser's `playing` and `deforming` checks read only the dropped fixture
  `riggedPairGlb()`, since the page opens on Suzanne, which has no skin. If the
  fixture loses its rig, nothing in a browser proves GPU skinning.
