# Block-compressed pages: KTX2 and Basis at the bake

2026-09-06

Every texture page is uncompressed `Rgba8Unorm`/`Rgba8UnormSrgb`, four times its
BC7 size. The device half exists (`Format::Bc7RgbaUnormSrgb`, `Bc5RgUnorm`,
`Bc4RUnorm` behind `Features::TEXTURE_COMPRESSION_BC`) and neither
`crcbl-render` nor `crcbl-scene` asks for it. This is the bandwidth rung: four
to six times less texture traffic.

The design is decided, in [rendering notes](../notes/rendering.md) under _What
the deleted 43-render-standards plan left behind_: KTX2 with supercompressed
UASTC, a pinned `basisu` encoder run by the bake with a `--check`, transcode at
load, and `KHR_texture_basisu` read by hand in `gltf_import`. The
`basis-universal` (transcoder only) and `ktx2` dependencies are agreed and land
with the slice. Not chosen yet: the `basisu` version.

Owes: the bake step, the load-time transcode choice (ETC2 and ASTC need
`Features` bits and `Format` variants when a device without BC is targeted), the
importer branch, per-kind BC formats in `PageKind::format`, and a price on the
three tiers. The survey expected the mip chains to ship inside the asset rather
than be built by `crcbl_render::mip` at load.
