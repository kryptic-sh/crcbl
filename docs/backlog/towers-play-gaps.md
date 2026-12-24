# Towers: balance, map checks, presentation and the dev camera

2026-10-04

[The samples notes](../notes/samples.md), _What the deleted sample plan 07 left
behind_, have the scope and the exit criteria.

- **The three tower kinds' numbers came from a sweep, not a design.** The field
  is coverage-limited: creeps die near the entry, so damage per second does not
  decide a plan. Play it, say what each kind is for, price from that.
- **The engine has no spline type**, so creeps walk straight legs and turn a
  corner in one tick.
- Nobody has followed `tower.rs`'s _Adding a tower kind_ checklist yet.
- **`Map::new` does not refuse** overlapping plots, duplicate plot labels
  (ambiguous on the HUD and in the browser gate) or legs that cross.
- **No minimap** (an orthographic second view), and the rest of the polish pass:
  cheap game-feel wins.
- **No range indicators** round a tower or a plot.
- **Waves are tens of creeps**, so towers does not exercise the GPU-driven path
  at the hundreds to thousands it was meant to.
- **Audio:** every sound is a `synth` sine or burst; no held sound for a slow
  tower's hold; no `[HUD]` row, so the gate cannot see a cue. An off-screen wave
  is told apart only by distance and direction, and nothing occludes, the field
  having no terrain.
- **Bars** neither scale with distance or DPI nor fade, and are not drawn in the
  walk camera.
- **Build menu:** no keyboard or pad navigation, does not follow a moving
  camera, no sell or stats, and the hover outline has no depth.
- **Art:** the icons are placeholders, the creep icons, wave banner and two
  build lists are not `.crpix` (rule 11), and no button is skinned
  (`Button::with_skin`).
- **Rule 12:** no flag holds a render path below what the device offers.
- **Dev camera:** no mouse look, jump, crouch or sprint, no touch button on the
  page, the walker is not drawn, creeps are not solid to it, and no `[HUD]`
  field. It is not the engine's `Flyer`, which takes key codes; one driven by
  axes would serve towers, quarry and the rest.
- **Nothing was seen or heard on a device**, and the browser gate clicks the
  page's button row, not the canvas. Moving it needs the pad and menu-item
  pixels exposed to the page.
