# crcbl-image: what `Limits` counts, and JPEG block smoothing

2026-11-28

- **`resize::resize`'s scratch is counted as RGBA8.** `Limits::max_bytes` is
  what one image's RGBA8 may take, but `premultiplied` and `wide` are `f32`,
  four times that. A lossy WebP decode and an SVG filter likewise hold a
  multiple of it. Options: document the factor; check `f32` scratch against
  `max_bytes / 4`; give `Limits` a scratch allowance. Recommendation (not an
  answer): document it, because the factor is fixed and a tighter check would
  refuse resizes that work today.
- **Block smoothing** (found 2026-11-28). For a progressive frame whose first
  nine AC coefficients are not coded to their last bit, libjpeg-turbo smooths
  across blocks (`decompress_smooth_data`), so a progressive file cut before its
  last scan differs from `djpeg`: of 620 cuts, 68 matched `djpeg` and all 620
  matched libjpeg-turbo with smoothing off. Options: transcribe it; keep the
  difference, which `jpeg.rs`'s docs state. Recommendation (not an answer): keep
  it, because only truncated progressive files differ.
