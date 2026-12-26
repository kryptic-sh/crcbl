# infr's image generation needs from crcbl-image

2026-12-06

Asked for by infr (its own plan 30): turn a VAE decoder's output into a picture
and serve it. Missing at dd8833a3 and still on 2026-12-23; most needed first:

1. **Floats to pixels**, the reverse of `tensor::normalised_rgb`: f32 RGB,
   planar and interleaved, in [-1, 1], to an opaque `Rgba8Image` by diffusers'
   recipe (`(x * 0.5 + 0.5).clamp(0, 1)`, then `(x * 255).round()`, half to
   even, in f32), with a stated NaN rule, tested against diffusers' values.
2. **PNG encode without alpha** (an RGB8 encode, or `encode` choosing RGB when
   all alpha is 255).
3. **Base64 encoding** beside `data_url.rs`'s private decoder, held to RFC 4648.
4. **Encoder size and speed**: a 1024² image goes base64 in each response.
5. Later: lossy JPEG and WebP encoders, and `tEXt`/`iTXt` chunks.

Order: 2 and 4 build on the own PNG encoder of
[image without crates](image-without-crates-decisions.md); 1 and 3 can come
first.
