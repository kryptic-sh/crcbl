# Sprites: swappable arguments and uneven texels

2026-08-03

- **`Sprite::new` takes `rect` and `uv` as adjacent `[f32; 4]`**, so only a
  golden or a test of the constructor's own byte layout sees a swap; a sample
  call site no golden covers has neither. The fix is a `WorldRect` and a
  `SheetUv`, which ripples through the samples' helpers: take it when something
  else touches them.
- **A `.crpix` texel does not land on whole screen pixels** (1.286 screen pixels
  in horde's view at 720 pixels high), so nearest sampling drops and doubles
  rows as the camera moves. Every sample has it; the fix is an integer-scaled
  render target, which nobody has asked for.
