//! The material table record `mesh.slang` reads: its layout, page columns,
//! flags and shading factors.

/// Bytes per [`GpuMaterial`], and the stride of the material-table storage
/// buffer.
///
/// One `float4` and then sixteen scalar words, no padding at all: eighty is
/// already a multiple of the `float4`'s sixteen. Checked against the
/// `ArrayStride` and the `Offset` decorations `slangc` emits by this module's
/// `the_material_layout_matches_the_offsets_slangc_emits`.
///
/// # Sixty-four was topic 43 §2's number, and the specular words are the rest
///
/// That section's table sizes the row at 64 bytes for "four page rows … plus
/// the alpha cutoff and flags", and the four page rows are what make the
/// arithmetic tight. Written as four separate `uint`s the row wants eighteen
/// words — 72, which `std430` rounds to 80 — so the four layer indices ride
/// **two per word**, sixteen bits each — `color_normal_pages` and
/// `mro_emissive_pages` as `shaders/mesh.slang` names them, four plain fields on
/// this side. A page layer index is bounded by the device's maximum array
/// layers, which no target this engine runs on reports above a few thousand, so
/// sixteen bits is not a limit anybody reaches — and it is the same trick the
/// vertex stream is built out of, with the same kind of unpack beside it in the
/// shader.
///
/// **The last sixteen bytes are glTF's dielectric specular**:
/// [`GpuMaterial::specular_f0`] and [`GpuMaterial::specular_f90`], which
/// `KHR_materials_specular` and `KHR_materials_ior` feed. The sixty-four were
/// spent, so they are **appended**, and every earlier member's offset is where
/// it was — a reader of the row that predates them reads the same bytes it
/// always did, one stride further apart.
pub const MATERIAL_STRIDE: usize = 80;

/// The largest page layer index [`GpuMaterial`] can carry, since the four
/// indices ride sixteen bits each — see [`MATERIAL_STRIDE`].
///
/// [`GpuMaterial::to_bytes`] saturates at this rather than truncating: a
/// truncated index names some *other* layer and shades a surface with a texture
/// nobody chose, where a saturated one names a layer the page almost certainly
/// does not have and is refused by
/// [`ForwardRenderer::with_scene`](https://docs.rs/crcbl-render), which checks
/// every row against the page's length.
///
/// **One short of what the half holds, and that one is
/// [`GpuMaterial::NO_PAGE`].** The saturation target has to be an index the
/// renderer's row check *refuses*, and `NO_PAGE` is the one value that check
/// exempts: were an out-of-range index to saturate onto it, a caller's mistake
/// would arrive at the device as "this material has no texture" and shade a
/// surface white instead of being reported. So the sentinel sits at the top of
/// the half and the largest real layer sits one below it.
pub const MAX_PAGE_LAYER: u32 = 0xFFFE;

/// The mask that recovers one page layer from the half of the word it rides in
/// — see [`MATERIAL_STRIDE`], which is where the pairing is argued.
///
/// Sixteen bits and **not** [`MAX_PAGE_LAYER`], which is one short of them: the
/// half has to give [`GpuMaterial::NO_PAGE`] back unchanged, and a mask of
/// `MAX_PAGE_LAYER` would clear the sentinel's low bit and decode every
/// untextured row as layer `0xFFFE`.
const PAGE_HALF_MASK: u32 = 0xFFFF;

/// One material's shading factors and its base-colour texture, matching
/// `struct GpuMaterial` in `shaders/mesh.slang`.
///
/// Topic 03 §3.2's material table:
/// [`GpuInstance::material`](crate::mesh::GpuInstance::material) indexes an array of these and the fragment stage
/// multiplies [`GpuMaterial::base_color`] and the texel
/// [`GpuMaterial::base_color_texture`] selects into the vertex albedo, then
/// shades it with the one GGX lobe [`GpuMaterial::metallic`] and
/// [`GpuMaterial::roughness`] parameterise.
/// [`MaterialTable`](https://docs.rs/crcbl-render) is what writes them.
///
/// # The texture index is an `ArrayPages` layer, not a `Bindless` slot
///
/// §3.2 pairs the table with "a bindless texture array
/// ([`BindingModel::Bindless`]) or texture array pages ([`ArrayPages`])", and
/// says the table "holds texture indices + factors". The index here is the
/// second of those: `mesh.slang` binds **one** `Texture2DArray` and the number
/// selects a layer of it. A `Bindless` slot would be an index into a runtime
/// sized array *of descriptors*, which needs
/// `Features::DESCRIPTOR_INDEXING` — a feature `crcbl-mtl` withdraws — where a
/// layer index needs nothing at all. So one column serves every device, and
/// what a bindless device gains later is capacity, not a different field.
///
/// # A zeroed row is black, and there is no empty value
///
/// [`GpuMesh`](crate::mesh::GpuMesh) has one — `index_count == 0` is an entry naming no mesh — and
/// this record deliberately has nothing equivalent. Every RGBA factor is a
/// material somebody could want, including all zeroes, so "unwritten" and
/// "black" are the same bytes and nothing can tell them apart. The consequence
/// is a contract rather than a defect: an instance names a material it was
/// given, and a row nobody wrote shades black, which is visible immediately
/// rather than plausible. **The texture columns do not change that**: a
/// `default`-constructed row names [`NO_PAGE`](Self::NO_PAGE) on all four and
/// multiplies by `1.0`, and zero times one is still black.
///
/// # `default` is not the zeroed row any more
///
/// [`Default`] is written out rather than derived, because
/// [`NO_PAGE`](Self::NO_PAGE) is `0xFFFF` and the dielectric specular's neutral
/// is glTF's default reflectance rather than zero; every other field's neutral
/// is zero. So [`to_bytes`](Self::to_bytes) of a default row is `0xFFFF_FFFF`
/// in each of its two page words, the neutral specular in its last four, and
/// zero everywhere else, and the device's own
/// zero-filled *unwritten* row is no longer the same value: it decodes to layer
/// 0 on all four columns. That row is still black — its `base_color` is
/// `[0.0; 4]` — and nothing can name it, because a material id comes from a
/// table row somebody took; `MaterialTable::remove` clears a freed row by
/// writing this `default`, which under this constant means "no page" rather
/// than "layer 0".
///
/// The shading factors do not change it either, and they are worth being
/// precise about. A [`default`](Self::default) row is `metallic 0.0` with the
/// neutral dielectric specular, so its diffuse albedo is zero and its `F0` is
/// [`DIELECTRIC_F0`](Self::DIELECTRIC_F0) — black apart from a mirror-sharp
/// highlight where a light happens to reflect off it. The device's zero-filled
/// *unwritten* row goes further: its [`specular_f0`](Self::specular_f0) and
/// [`specular_f90`](Self::specular_f90) are zero too, so it reflects nothing and
/// is black outright. Neither is anything anyone would mistake for a material
/// they authored.
///
/// `PartialEq` but not `Eq`, for [`GpuMesh`](crate::mesh::GpuMesh)'s reason: several fields are floats.
///
/// [`BindingModel::Bindless`]: https://docs.rs/crcbl-hal
/// [`ArrayPages`]: https://docs.rs/crcbl-hal
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuMaterial {
    /// Linear RGBA factor multiplied into the vertex albedo and the texel.
    ///
    /// Linear, like every other colour that reaches the scene target: the
    /// tonemap pass and the swapchain's sRGB encode are what turn this into
    /// pixels, so `[1.0; 4]` is the material that changes nothing.
    pub base_color: [f32; 4],
    /// Which layer of the pass's base-colour page this material samples, or
    /// [`NO_PAGE`](Self::NO_PAGE) for a material that samples none.
    ///
    /// **The untextured value is out of band**, not layer 0: the fragment stage
    /// tests this column against [`NO_PAGE`](Self::NO_PAGE) and multiplies by
    /// the literal `float4(1, 1, 1, 1)` rather than by a texel, so no page owner
    /// has to fill a layer with white and no layer of a page is special.
    /// `base_color_texel` in `shaders/mesh.slang` is the one reader, and
    /// [`GpuMaterial::UNTINTED`] is the row that names no page.
    pub base_color_texture: u32,
    /// How metallic the surface is: `0.0` a dielectric, `1.0` a conductor.
    ///
    /// glTF's `pbrMetallicRoughness.metallicFactor` exactly, which is what lets
    /// [`crcbl_scene::gltf_import`](https://docs.rs/crcbl-scene) assign it with
    /// no conversion. `mesh.slang` reads it twice: it is what the specular
    /// lobe's `F0` interpolates between [`specular_f0`](Self::specular_f0) and
    /// the base colour on (and its `F90` between
    /// [`specular_f90`](Self::specular_f90) and one), and it is what scales the
    /// diffuse albedo *down* — a conductor has no diffuse lobe at all.
    ///
    /// **A factor over the page, not instead of it**: where
    /// [`metallic_roughness_occlusion_texture`](Self::metallic_roughness_occlusion_texture)
    /// names a layer, `mesh.slang`'s `metallic_of` multiplies this by that
    /// texel's `b`, which is glTF 2.0 §3.9.2's own product.
    ///
    /// **A metal has no ambient term either**, because ambient scales that same
    /// diffuse albedo. What it gets instead is a reflection: `ssr.slang` marches
    /// for one, and a march that finds nothing returns the irradiance probes as
    /// its environment, so a fully metallic surface out of every light's reach
    /// is the environment rather than black. It is black only under a zeroed
    /// probe volume with nothing on screen to reflect. That is the model being
    /// right rather than the shader being wrong — see topic 44's BRDF decision
    /// in `docs/rendering.md`.
    pub metallic: f32,
    /// How rough the surface is: `0.0` a mirror, `1.0` fully diffuse.
    ///
    /// glTF's `pbrMetallicRoughness.roughnessFactor`, on
    /// [`metallic`](Self::metallic)'s terms, the packed page's `g` included:
    /// `mesh.slang` squares the product into the GGX `alpha` — the usual
    /// perceptual parameterisation, so equal steps here are roughly equal steps
    /// in the look — and clamps it away from zero, which a normal distribution
    /// divides by.
    pub roughness: f32,
    /// How the base-colour texture's sampling UV is derived: which of
    /// [`GpuMaterial::TILING_AUTHORED`] or [`GpuMaterial::TILING_PHYSICAL`] the
    /// fragment stage takes.
    ///
    /// [`TILING_AUTHORED`](Self::TILING_AUTHORED) is `0`, so a row nobody wrote
    /// — and every material authored before this field existed, which spreads
    /// [`UNTINTED`](Self::UNTINTED) and leaves this at its `0` — samples the
    /// vertex UV exactly as it always did. [`TILING_PHYSICAL`](Self::TILING_PHYSICAL)
    /// instead derives the UV from the surface's world-space extent divided by
    /// [`tile_metres`](Self::tile_metres), so a texture cell measures one
    /// [`tile_metres`](Self::tile_metres) of surface however large the face is —
    /// which is what makes a greybox grid read as a metric ruler. See
    /// `physical_tile_uv` in `shaders/mesh.slang`.
    pub tiling: u32,
    /// How many world-space metres one repeat of the texture spans under
    /// [`TILING_PHYSICAL`](Self::TILING_PHYSICAL); unread under
    /// [`TILING_AUTHORED`](Self::TILING_AUTHORED).
    ///
    /// `1.0` is one texture cell per metre, so a 2 m face shows a 2×2 grid of
    /// the tile and a 1 m face shows one. [`UNTINTED`](Self::UNTINTED) carries
    /// `1.0` so a row spread from it and switched to physical tiling gets the
    /// one-metre default without naming it. The shader clamps it off zero before
    /// dividing, so a physical row that left it at [`default`](Self::default)'s
    /// `0.0` collapses the whole surface onto one texel rather than dividing by
    /// zero.
    pub tile_metres: f32,
    /// Linear radiance this surface emits, added to the shaded colour and
    /// scaled by nothing.
    ///
    /// **`[0.0; 3]` is a surface that emits nothing**, and that is what makes
    /// this additive in the strict sense: it landed in the three words the row
    /// already padded with, so no earlier member's offset moved, and zero added
    /// to a colour is that colour exactly on every target. Not one golden in the
    /// tree moved when it arrived.
    ///
    /// **A radiance, not a factor and a strength.** glTF splits it — an
    /// `emissiveFactor` in `0..=1` and `KHR_materials_emissive_strength`'s
    /// multiplier over it — and their product is what a shader wants. The scene
    /// target is `Rgba16Float`, so a value above one is representable and is
    /// what the bloom chain reads as a glow.
    ///
    /// **And a factor over the emissive page**, where
    /// [`emissive_texture`](Self::emissive_texture) names a layer: glTF 2.0
    /// §3.9.4 multiplies the two, and a row naming no page emits this alone.
    ///
    /// Three scalars on the shader side rather than a `float3`, for the reason
    /// `shaders/mesh.slang` gives on `GpuMaterial::emissive_r`: `std430` aligns
    /// a `float3` to sixteen and would have taken the row to 64 bytes.
    pub emissive: [f32; 3],
    /// Which layer of the pass's **normal** page this material samples, on
    /// [`base_color_texture`](Self::base_color_texture)'s terms exactly.
    ///
    /// **[`NO_PAGE`](Self::NO_PAGE) means "no normal map"**, and the fragment
    /// stage selects the interpolated surface normal outright rather than
    /// perturbing it. Nothing about layer 0 is neutral, and nothing needs to
    /// be: an 8-bit unorm cannot encode `0.5` exactly, so a neutral texel
    /// decodes to a tangent-space normal about `0.22°` off `(0, 0, 1)` and a
    /// page fetch would move every golden in the tree by a last bit even where
    /// the author wrote the neutral value.
    /// `a_neutral_normal_texel_is_not_exactly_flat` is that error measured, and
    /// it is why this column has always been tested rather than trusted to a
    /// texel.
    ///
    /// glTF's `normalTexture.index` reaches it through
    /// `crcbl_scene::gltf_render`, which is what turns a document's image into a
    /// page layer.
    pub normal_texture: u32,
    /// glTF's `normalTexture.scale`: how far the sampled normal is tilted off
    /// the surface.
    ///
    /// The specification defines it as scaling the **`x` and `y`** of the
    /// decoded tangent-space normal and leaving `z` alone —
    /// `normalize((<sampled> * 2 - 1) * vec3(scale, scale, 1))`, glTF 2.0
    /// §3.9.3 — so `1.0` is the texture as authored, `0.0` is a flat surface and
    /// a value above one exaggerates. [`UNTINTED`](Self::UNTINTED) carries
    /// `1.0`; a `default`-constructed row carries `0.0`, which is a flat surface
    /// and is what a row nobody wrote should be.
    ///
    /// Read only where [`normal_texture`](Self::normal_texture) is non-zero.
    pub normal_scale: f32,
    /// Which layer of the packed metallic-roughness-occlusion page this material
    /// samples, on [`base_color_texture`](Self::base_color_texture)'s terms
    /// exactly.
    ///
    /// **glTF's own channel assignment**: occlusion in `r`, roughness in `g`,
    /// metallic in `b`, `a` unread. `mesh.slang`'s `mro_texel` is the one
    /// reader and it multiplies rather than replaces —
    /// [`roughness`](Self::roughness) times `g` and [`metallic`](Self::metallic)
    /// times `b`, which is glTF 2.0 §3.9.2, and `r` onto the *indirect* terms
    /// alone, which is §3.9.5.
    ///
    /// **[`NO_PAGE`](Self::NO_PAGE) means no packed texture**, and the fragment
    /// stage multiplies by the literal `float4(1, 1, 1, 1)` — so a row naming no
    /// page shades bit for bit as it did before this page existed.
    ///
    /// **`occlusionTexture.strength` is not carried**, and the shader applies
    /// this channel at the glTF default strength of one. The factor has no field
    /// here and the importer that would fill it is §2's next half; see
    /// `docs/backlog/scene-gltf-import-gaps.md`.
    pub metallic_roughness_occlusion_texture: u32,
    /// Which layer of the emissive page this material samples, on
    /// [`metallic_roughness_occlusion_texture`](Self::metallic_roughness_occlusion_texture)'s
    /// terms.
    ///
    /// [`emissive`](Self::emissive) is the factor half and this is the texture
    /// half; `mesh.slang`'s `emissive_texel` multiplies them, which is glTF 2.0
    /// §3.9.4. The page is **sRGB-encoded**, unlike the packed one beside it,
    /// because an emissive texel is a colour — see
    /// `crcbl_render::forward::EMISSIVE_PAGE_FORMAT`. A row carrying
    /// [`NO_PAGE`](Self::NO_PAGE) emits its factor exactly as it always did.
    pub emissive_texture: u32,
    /// The alpha below which a masked material discards, glTF's
    /// `alphaCutoff`.
    ///
    /// **Read only where [`ALPHA_MODE_MASK`](Self::ALPHA_MODE_MASK) is set in
    /// [`flags`](Self::flags)** — a cutoff with no mode selecting it is a
    /// number, not a behaviour. Where the mode is set, a fragment whose alpha is
    /// *below* this is not there at all: `shaders/mesh.slang`'s `alpha_masked`
    /// is the comparison, and the three stages that make it are the shaded one,
    /// the depth-only masked one and the reflective shadow map's.
    ///
    /// The alpha compared against it is glTF's own product —
    /// [`base_color`](Self::base_color)'s `a`, the vertex colour's and the
    /// base-colour page's — so a page with no alpha channel authored masks
    /// nothing.
    pub alpha_cutoff: f32,
    /// Per-material bits: [`ALPHA_MODE_MASK`](Self::ALPHA_MODE_MASK) and
    /// [`DOUBLE_SIDED`](Self::DOUBLE_SIDED).
    ///
    /// The word §2's table names beside the alpha cutoff, and the home glTF's
    /// alpha modes take: `OPAQUE` is the absence of every bit, `MASK` is the
    /// first bit below, and `BLEND` has no bit because the renderer has no
    /// blended pass to honour one with — see
    /// topic 43 §3. `doubleSided` is the second, and
    /// it is a mode in its own right rather than an alpha mode.
    ///
    /// **Zero is the honest default**, exactly as [`GpuMesh::flags`](crate::mesh::GpuMesh::flags) is: a
    /// material nobody marked is opaque, which is what every row written before
    /// this bit existed meant.
    pub flags: u32,
    /// The dielectric reflectance at normal incidence, linear RGB: the `F0` a
    /// non-metal's specular lobe starts from, and the end of the interpolation
    /// [`metallic`](Self::metallic) runs towards the base colour.
    ///
    /// **glTF's `dielectric_f0`, already reduced**: `KHR_materials_specular`
    /// defines it as `min(((ior - 1) / (ior + 1))^2 * specularColor, 1) *
    /// specular`, with the IOR from `KHR_materials_ior`, and every term of that
    /// is a per-material constant, so the importer multiplies it out once
    /// rather than the fragment stage doing it per pixel.
    /// [`DIELECTRIC_F0`](Self::DIELECTRIC_F0) on all three channels is what
    /// every extension's defaults reduce to, and it is the literal the lobe
    /// used before this column existed — so a row carrying it shades bit for
    /// bit as every row did before.
    ///
    /// **Also the diffuse lobe's weight**: the extension takes the diffuse
    /// term's share from what the specular layer reflects, and `mesh.slang`'s
    /// `dielectric_diffuse_weight` reads that share off this column.
    ///
    /// Three scalars on the shader side, for
    /// [`emissive`](Self::emissive)'s reason: a `float3` would be 16-aligned.
    pub specular_f0: [f32; 3],
    /// The dielectric reflectance at grazing incidence: the `F90` Schlick's
    /// Fresnel rises to, glTF's `dielectric_f90`.
    ///
    /// `KHR_materials_specular` sets it to `specularFactor`, so it is `1.0` —
    /// Schlick's own grazing limit, and what the lobe used before this column
    /// existed — unless a document turns the specular layer down, and `0.0`
    /// together with a zero [`specular_f0`](Self::specular_f0) is a surface with
    /// no specular reflection at all. A conductor's `F90` is one whatever this
    /// says: [`metallic`](Self::metallic) interpolates it there.
    pub specular_f90: f32,
}

impl Default for GpuMaterial {
    /// The black row a table holds until somebody writes it, naming
    /// [`NO_PAGE`](Self::NO_PAGE) on all four page columns.
    ///
    /// **Written out rather than derived**, and the four columns are why: every
    /// other field's neutral is zero, and `NO_PAGE` is not zero any more. The
    /// dielectric specular is not zero either — it is glTF's default
    /// reflectance, the one [`UNTINTED`](Self::UNTINTED) carries — so a black
    /// row still has the highlight a black row always had. A
    /// derived `Default` would name layer 0 on all four — a real layer of
    /// whatever the page happens to hold — where this row means "no texture",
    /// which is what a row nobody wrote has always meant. See the type's own
    /// docs for what that costs: the device's zero-filled unwritten row and this
    /// value are no longer the same bytes.
    fn default() -> Self {
        Self {
            base_color: [0.0; 4],
            base_color_texture: Self::NO_PAGE,
            metallic: 0.0,
            roughness: 0.0,
            tiling: Self::TILING_AUTHORED,
            tile_metres: 0.0,
            emissive: [0.0; 3],
            normal_texture: Self::NO_PAGE,
            normal_scale: 0.0,
            metallic_roughness_occlusion_texture: Self::NO_PAGE,
            emissive_texture: Self::NO_PAGE,
            alpha_cutoff: 0.0,
            flags: 0,
            specular_f0: Self::UNTINTED.specular_f0,
            specular_f90: Self::UNTINTED.specular_f90,
        }
    }
}

impl GpuMaterial {
    /// The material that tints nothing: a plain dielectric with a soft
    /// highlight, naming no page at all.
    ///
    /// **Not "every factor `1.0`" any more**, and the two that are not are the
    /// point. [`base_color`](Self::base_color) is still `[1.0; 4]`, because a
    /// factor of one is what a multiply into the vertex albedo has to be to
    /// change nothing. The shading factors have no such neutral value: a lobe is
    /// evaluated, not multiplied by, so *some* pair of numbers is what an
    /// instance shades with when nobody has asked. These are
    /// `metallic 0.0, roughness 0.5` — an ordinary painted surface, and roughly
    /// what the engine already looked like, since the Blinn exponent of 32 this
    /// row's lobe replaced sits near a GGX roughness of a half.
    ///
    /// Named for the same reason it always was: a table's rows are black until
    /// something writes them, and the numbers spelled at each such call site
    /// would be ones a reader has to recognise rather than read.
    /// The row's neutral: no page, on any of the four page columns.
    ///
    /// **Out of band**, and that is the whole of what it buys. It is
    /// `0xFFFF` — every bit of the sixteen a page column rides in, one past
    /// [`MAX_PAGE_LAYER`] — so it names no layer any page can have, and layer 0
    /// is an ordinary layer like every other. `shaders/mesh.slang` declares the
    /// same constant and every page read tests against it: a material naming no
    /// base colour multiplies by the literal `1.0` rather than by a white
    /// texel somebody had to remember to write, and one naming no normal map
    /// returns the interpolated surface normal, as it always did.
    ///
    /// The value in band was `0`, and what that cost was a burned layer per
    /// page — a full `extent² × 4` bytes of white on the colour page and of
    /// `(0.5, 0.5, 1.0)` on the normal one — plus an invariant every producer
    /// of a page had to keep and `crcbl_render`'s `PageDesc::check` had to
    /// police. See topic 43 §2's row (d).
    ///
    /// [`ForwardRenderer::with_scene`](https://docs.rs/crcbl-render) exempts a
    /// column carrying this from the row check it applies to every other, which
    /// is why [`MAX_PAGE_LAYER`] stops one short of it.
    pub const NO_PAGE: u32 = 0xFFFF;

    pub const UNTINTED: Self = Self {
        base_color: [1.0; 4],
        base_color_texture: Self::NO_PAGE,
        metallic: 0.0,
        roughness: 0.5,
        tiling: Self::TILING_AUTHORED,
        tile_metres: 1.0,
        emissive: [0.0; 3],
        normal_texture: Self::NO_PAGE,
        // The glTF default, and the factor that leaves an authored normal map
        // as it was authored — see `normal_scale`.
        normal_scale: 1.0,
        metallic_roughness_occlusion_texture: Self::NO_PAGE,
        emissive_texture: Self::NO_PAGE,
        // glTF's own `alphaCutoff` default, so a row spread out of this one and
        // marked `ALPHA_MODE_MASK` cuts where the specification says. Unread
        // until it is marked — see `alpha_cutoff`.
        alpha_cutoff: 0.5,
        // No bits, which is `OPAQUE`.
        flags: 0,
        // glTF's dielectric with every specular and IOR default, which is the
        // lobe this engine drew before the row carried one — see
        // `specular_f0`.
        specular_f0: [Self::DIELECTRIC_F0; 3],
        specular_f90: 1.0,
    };

    /// The dielectric reflectance at normal incidence that glTF's defaults
    /// reduce to — an IOR of `1.5`, `specularFactor` one and a white
    /// `specularColorFactor` — and the [`specular_f0`](Self::specular_f0)
    /// [`UNTINTED`](Self::UNTINTED) and [`default`](Self::default) carry.
    ///
    /// **Spelled as the literal, not computed from the IOR**, because the two
    /// are not the same `f32`: `((1.5 - 1) / (1.5 + 1))^2` evaluated in single
    /// precision rounds one step above it. This is the value `mesh.slang`
    /// shaded every dielectric with before the row carried one, and a default
    /// row reproduces those pictures bit for bit only if it carries exactly
    /// that value. `shaders/mesh.slang` declares the same constant for the
    /// diffuse weight it normalises by.
    pub const DIELECTRIC_F0: f32 = 0.04;

    /// [`tiling`](Self::tiling): sample the base-colour texture at the vertex's
    /// own UV, the way every material did before physical tiling existed.
    ///
    /// Zero, so it is what [`default`](Self::default) and every `..UNTINTED`
    /// spread that does not name a mode already carry — this mode is the added
    /// branch, not a replacement.
    pub const TILING_AUTHORED: u32 = 0;

    /// [`tiling`](Self::tiling): derive the UV from the surface's world-space
    /// extent, so the texture repeats once per [`tile_metres`](Self::tile_metres).
    ///
    /// See `physical_tile_uv` in `shaders/mesh.slang` for the projection.
    pub const TILING_PHYSICAL: u32 = 1;

    /// [`flags`](Self::flags) bit 0: glTF's `alphaMode: "MASK"`. A fragment
    /// whose alpha is below [`alpha_cutoff`](Self::alpha_cutoff) is discarded.
    ///
    /// **A cutout, not a fade**: there is no sorting, no blend state and no new
    /// pass — the surface is either there or it is not, which is what foliage,
    /// grates and chain-link want and is the whole of
    /// topic 43 §3's first step. `BLEND` has no
    /// constant beside this one because it has no pass to be drawn in; an
    /// importer that meets one records `OPAQUE` and says so.
    ///
    /// **The mask is honoured wherever the surface is drawn**, which is more
    /// than the shaded pass: `shaders/mesh.slang`'s `depthMaskedFragmentMain`
    /// carries it into the depth prepass and the shadow atlas, and
    /// `rsmFragmentMain` into the reflective shadow map. A cutout honoured in
    /// the colour pass alone casts a solid shadow and occludes itself through a
    /// hole it can see through, which is the failure this bit exists to avoid.
    pub const ALPHA_MODE_MASK: u32 = 1;

    /// [`flags`](Self::flags) bit 1: glTF's `doubleSided: true`. Back-face
    /// culling is off for this material, and a back face is shaded with its
    /// normals reversed.
    ///
    /// **Both halves, because either alone is a wrong picture** — glTF 2.0
    /// §3.9.6 states them together. Drawing the back face and shading it
    /// through the front face's normal lights a leaf card from behind as
    /// though the sun were on the other side of it, which reads as an unlit
    /// black surface under a key light; reversing the normal without drawing
    /// the face changes nothing at all. `crcbl_render::ForwardRenderer` routes
    /// the draw — the colour pass, both depth passes and the reflective shadow
    /// map each bind a `CullMode::None` twin for this mode's buckets — and
    /// `shaders/mesh.slang`'s `double_sided_normal` is the reversal.
    ///
    /// **It is a mode and `ALPHA_MODE_MASK` is a mode, so a material can carry
    /// both**: a cutout leaf card is the ordinary case, and it is the reason
    /// this bit is worth more than the mask on its own.
    pub const DOUBLE_SIDED: u32 = 1 << 1;

    /// The bits of [`flags`](Self::flags) that decide which draw **bucket** an
    /// instance of this material is routed into — the row's *mode*.
    ///
    /// [`ALPHA_MODE_MASK`](Self::ALPHA_MODE_MASK) and
    /// [`DOUBLE_SIDED`](Self::DOUBLE_SIDED), so a row's mode is one of four
    /// values and the field it travels in —
    /// [`GpuInstance::MATERIAL_MODE_MASK`](crate::mesh::GpuInstance::MATERIAL_MODE_MASK),
    /// two bits — is exactly full. A scene emits a twin of every mesh's levels
    /// per mode **its own materials carry**, not per mode that exists, so two
    /// materials of two modes are two twins whichever two they are.
    ///
    /// A bit outside this mask is not a mode: it changes how a fragment shades
    /// and nothing about which draw the fragment arrived in.
    pub const MODE_MASK: u32 = Self::ALPHA_MODE_MASK | Self::DOUBLE_SIDED;

    /// This row's mode — the [`MODE_MASK`](Self::MODE_MASK) bits of
    /// [`flags`](Self::flags).
    ///
    /// What `crcbl_render::MaterialTable::mode` hands back, and what
    /// `crcbl_render::ForwardRenderer` shifts into an instance's
    /// [`GpuInstance::flags`](crate::mesh::GpuInstance::flags) — see
    /// [`GpuInstance::MATERIAL_MODE_SHIFT`](crate::mesh::GpuInstance::MATERIAL_MODE_SHIFT).
    #[must_use]
    pub const fn mode(&self) -> u32 {
        self.flags & Self::MODE_MASK
    }

    /// The four page layer indices as the two words the row carries them in:
    /// base colour in the low half of the first and the normal page in its
    /// high half, then metallic-roughness-occlusion and emissive the same way.
    ///
    /// Saturating rather than truncating at [`MAX_PAGE_LAYER`], for the reason
    /// that constant gives: an index that wrapped would name a real layer and
    /// shade a surface with somebody else's texture, where one that saturates
    /// names a layer the page does not have and is refused before a frame is
    /// drawn.
    #[must_use]
    fn page_words(&self) -> [u32; 2] {
        // `NO_PAGE` sits one past `MAX_PAGE_LAYER` and rides through untouched:
        // it is a sentinel rather than an index, and clamping it would turn
        // every untextured row into one naming the page's last layer.
        let clamp = |layer: u32| {
            if layer == Self::NO_PAGE {
                layer
            } else {
                layer.min(MAX_PAGE_LAYER)
            }
        };
        let pair = |low: u32, high: u32| clamp(low) | (clamp(high) << 16);
        [
            pair(self.base_color_texture, self.normal_texture),
            pair(
                self.metallic_roughness_occlusion_texture,
                self.emissive_texture,
            ),
        ]
    }

    /// The bytes one material-table element holds, in `std430` order.
    ///
    /// The row has no padding: eighty is a multiple of the `float4`'s
    /// alignment already, and every word after it is spent. Two of them are the
    /// four page indices packed in pairs — see [`MATERIAL_STRIDE`], which is
    /// where that arithmetic is argued, and `page_words`, which does it.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; MATERIAL_STRIDE] {
        let mut bytes = [0u8; MATERIAL_STRIDE];
        let mut at = 0usize;
        let pages = self.page_words();
        for value in &self.base_color {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&pages[0].to_le_bytes());
        at += 4;
        for value in [self.metallic, self.roughness] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&self.tiling.to_le_bytes());
        at += 4;
        bytes[at..at + 4].copy_from_slice(&self.tile_metres.to_le_bytes());
        at += 4;
        for value in &self.emissive {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&pages[1].to_le_bytes());
        at += 4;
        for value in [self.normal_scale, self.alpha_cutoff] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&self.flags.to_le_bytes());
        at += 4;
        for value in self.specular_f0.iter().chain([&self.specular_f90]) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        debug_assert_eq!(at, MATERIAL_STRIDE);
        bytes
    }

    /// The inverse of [`GpuMaterial::to_bytes`].
    ///
    /// So a test can decode what the table actually holds rather than trusting
    /// a host-side copy of it, which is the same reason
    /// [`GpuMesh::from_bytes`](crate::mesh::GpuMesh::from_bytes) exists.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; MATERIAL_STRIDE]) -> Self {
        let float_at = |offset: usize| {
            f32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let uint_at = |offset: usize| {
            u32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let low = |word: u32| word & PAGE_HALF_MASK;
        let high = |word: u32| word >> 16;
        Self {
            base_color: [float_at(0), float_at(4), float_at(8), float_at(12)],
            base_color_texture: low(uint_at(16)),
            metallic: float_at(20),
            roughness: float_at(24),
            tiling: uint_at(28),
            tile_metres: float_at(32),
            emissive: [float_at(36), float_at(40), float_at(44)],
            normal_texture: high(uint_at(16)),
            normal_scale: float_at(52),
            metallic_roughness_occlusion_texture: low(uint_at(48)),
            emissive_texture: high(uint_at(48)),
            alpha_cutoff: float_at(56),
            flags: uint_at(60),
            specular_f0: [float_at(64), float_at(68), float_at(72)],
            specular_f90: float_at(76),
        }
    }
}
