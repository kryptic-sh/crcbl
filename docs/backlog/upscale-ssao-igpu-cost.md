# Upscale and SSAO upsample on an iGPU's low tier

2026-10-30

EW measured and it was reproduced on a Raphael iGPU: at 0.75 scale the upscale
and SSAO upsample were a quarter of the low-tier frame. The upscale now fetches
nine samples. Left:

- **No GPU gate sees a wrong merged offset in `upscale.slang`**:
  `mesh_e2e/render_scale.rs` passed with it sabotaged. The CPU mirror test and a
  grep test guard it; a GPU check against a four-tap reference on noise would
  close it. The browser gates never draw below render scale 1.0, so the WGSL
  upscale is checked only by naga.
- **Half-res linear view-z from the gather, read with `GatherRed`** in the
  upsample and blur: 1.40 → 0.49 ms worst case. Needs a transient image and
  binding, `ImageGatherExtended` checked on WGSL, MSL and DXIL, and probably a
  re-bless of every AO golden.
- **A cheaper upscale filter at potato/low** by a tier key: five-tap saves 0.43
  ms and differs visibly on fine detail; bilinear saves 1.63 ms and is soft.
  Needs a `VIDEO_KEYS` row and a preset column.

Alternatives not taken: [rendering notes](../notes/rendering.md).
