# Shadow cadence: build the low-tier row, or drop the decision?

2026-09-28

`r_shadow_cadence` and `r_shadow_faces` (`crcbl-render/src/shadow/cadence.rs`)
ship off, have no `[engine.video]` key and no preset writes them.

- **2026-09-06, decided:** the low tier ships with the cadence on, medium and
  high off, with a budget of half the tiles per frame; the lag it costs is
  measured in lantern before the number is fixed.
- **2026-09-28, declined** ([rendering notes](../notes/rendering.md)):
  `r_shadow_cadence = 2` "for tier one and up", because local lights now hold
  their maps, so a moving camera redraws two cascades at 0.005 ms p50 (RX 7900
  XTX) and every sun shadow would lag a frame. Its wording does not name the low
  tier.

The pass still costs where the low tier runs. On CI's software rasterisers
(runner figures, 256x192, run 51227357851) the same moving camera redraws 2
tiles a frame at `shadow` p50 3.761 ms on lavapipe and 1.601 ms on WARP, and six
tiles against a budget of two cost 28.469 against 9.316 ms on lavapipe. Not
measured: the visible lag, and the cadence in a browser, where an `autoexec.cfg`
in the demo's store can set both variables.

Options: build the low-tier row (a `shadow_cadence` key and the preset column);
or drop the 2026-09-06 row and keep the cadence a console variable.

Recommendation (not an answer): build the row, measuring the lag in lantern
first as the 2026-09-06 decision says: the later decline does not name the low
tier, and on a software rasteriser the pass the row would trim is still
milliseconds.
