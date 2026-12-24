# Loading, import and cooking: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md). Only `AssetRegistry::poll` runs on a frame;
each wants a large real asset to price it, and must keep output bytes and error
text.

- **glTF import:** formats diagnostic labels on success (`read_clips`,
  `check_views`, `check_accessors`, `check_meshes`, `check_skins`); walks
  materials once per texture slot; does not reserve primitive vectors; `flatten`
  builds a child vector per node; repeated external buffer and image URIs are
  read twice.
- **Meshlets and LOD:** `OpenCluster` reallocates per cluster (reuse priced no
  real gain); the decimator builds neighbour sets for every candidate collapse,
  perhaps the largest; DAG building copies decoded cluster indices.
- **Textures:** `upload` pads each mip into its own buffer before copying into
  staging; `pack_page`'s lookups are linear.
- **Cooking:** `ltc`, `dfg`, `sky_prefilter` and `atmosphere` hold typed tables
  and bytes at once; `cook-wind-layers --check` encodes a PNG nobody reads.
- **Sprites:** `Parser::finish` builds the whole RGBA strip only to validate,
  then `bake` builds it again.
- **Scenes and assets:** `Scene::save` sorts through a `BTreeMap`;
  `AssetRegistry::poll` collects waiting handles and clones each key before a
  read while any are pending (its one consumer, the viewer's texture watch, is
  unpriced; a delayed source with many pending assets is the workload that would
  tell); `FetchSource` reads are copies, and `MemorySource::read` builds
  `NotFound` even on a hit.
- **Greybox primitives:** `MeshBuilder::finish` creates UV, encoded-vertex and
  cluster output at scene construction; price large authored primitives before
  changing the owned geometry APIs.
- **Capture and compare:** `Image::from_readback` copies an owned readback
  before swizzling; `worst_pixels` collects every differing pixel before
  truncating.
- **Memory, not time:** shard's wasm heap grew from 10.9 MiB (2026-09-07) to
  18.6 MiB (2026-09-16), reads 16.9 MiB in the Pages run of 2026-12-23, and the
  growth is not attributed (part is the start-up frame's command-stream buffer,
  never released). `ImageAtlas` keeps a CPU page and `GlyphAtlas` one per open
  page for the renderer's life. The threaded build's heap was not measured.
