# Engine features no game can build on yet

2026-10-30

From a read-only review of the tree; each was searched for and is absent.
Priorities: P1 blocks a typical game, P2 a genre, P3 nice to have.

- **Video playback** (P2, large): no decoder or platform route. Builds on
  `upload_texture` and a streamed voice. The decoder (the platform's, or a codec
  crate such as dav1d) is chosen when video is planned.
- **2D tilemaps, Tiled or LDtk import** (P2 for 2D): `crcbl-sprite` stops at
  sheets and clips. Builds on `Sheet`, static shapes and `crcbl-nav`'s grid.
- **Terrain** (P2 for outdoor): no heightmap LOD, splat blending or streaming;
  only `crcbl_greybox::heightfield_tiles`. No plan owns the renderer.
- **Local split-screen** (P3): secondary views exist but nothing composites them
  into one swapchain, the mixer has one listener and UI has no per-player root.
- **Cinematic tooling** (P3): no camera shake, blend or sequencer.
- **AI decisions** (P3): no behaviour tree, utility or state machine;
  `apps/breach/src/bots.rs` is hand-written.
