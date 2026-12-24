# Towers: balance, map checks, presentation and the dev camera

2026-10-04

[Plan sample/07](../plan/sample/07-towers.md) has what is built and its exit
criteria.

- **The three tower kinds' numbers came from a sweep, not a design.** The field
  is coverage-limited: creeps die near the entry, so damage per second does not
  decide a plan. Play it, say what each kind is for, price from that.
- **The engine has no spline type**, so creeps walk straight legs and turn a
  corner in one tick.
- Nobody has followed `tower.rs`'s _Adding a tower kind_ checklist yet.
- **`Map::new` does not refuse** overlapping plots, duplicate plot labels
  (ambiguous on the HUD and in the browser gate) or legs that cross.
- **No minimap**, which milestone 4's polish pass names.
- **Audio:** every sound is a `synth` sine or burst; no held sound for a slow
  tower's hold; no `[HUD]` row, so the gate cannot see a cue.
- **Bars** neither scale with distance or DPI nor fade, and are not drawn in the
  walk camera.
- **Build menu:** no keyboard or pad navigation, does not follow a moving
  camera, no sell or stats, and the hover outline has no depth.
- **Art:** the icons are placeholders, and the creep icons, wave banner and two
  build lists are not `.crpix` (rule 11).
- **Rule 12:** no flag holds a render path below what the device offers.
- **Dev camera:** no mouse look, jump, crouch or sprint, no touch button on the
  page, the walker is not drawn, creeps are not solid to it, and no `[HUD]`
  field. It is not the engine's `Flyer`, which takes key codes; one driven by
  axes would serve towers, quarry and the rest.
- **Nothing was seen or heard on a device**, and the browser gate clicks the
  page's button row, not the canvas. Moving it needs the pad and menu-item
  pixels exposed to the page.
