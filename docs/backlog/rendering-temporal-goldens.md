# Temporal passes: may a frame depend on the frames before it?

2026-09-24

The rule today is that a frame is a function of its own inputs (survey
constraint C2, [rendering notes](../notes/rendering.md)). It holds back TAA,
temporal SSR, temporal upscaling, a temporal blend in ray-traced GI and a
denoiser for the AO banding ([temporal passes](rendering-temporal-passes.md)).
The banding is the price of bit-exact goldens: `ssao.slang` takes its noise from
fixed 4x4 tables and filters it spatially only. Raised when the owner asked
(2026-09-01) why older engines draw SSAO without banding.

Options, decided once for all of them since they share jitter and history:

- Keep the rule: none of them is built, and the tile stays.
- Allow history, with every golden drawn with the temporal passes off (jitter is
  zero whenever the history is off, so those frames do not change).
- Allow history, with golden fixtures drawing a fixed number of warm-up frames
  under a fixed jitter sequence, re-blessed once.

Recommendation (not an answer): keep the rule until TAA is scheduled, because
TAA is after the MVP ([rendering notes](../notes/rendering.md), _What the
deleted 18-render-features plan left behind_) and no scheduled rung needs a
history.
