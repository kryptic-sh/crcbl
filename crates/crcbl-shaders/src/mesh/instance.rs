//! The instance table record `mesh.slang` reads: its layout, flags and
//! bounds selection.

use super::mesh_entry::GpuMesh;

/// Bytes per [`GpuInstance`], and the stride of the instance storage buffer.
///
/// Two `float4x4` (64 each), six `uint` (4 each), then the six scalar `float`s
/// of [`GpuInstance::bounds_min`] and [`GpuInstance::bounds_max`]. The fields
/// sum to a multiple of the transform's 16-byte alignment, which is what makes
/// the record the same size on all four targets: `std430`, WGSL and MSL round a
/// struct up to its alignment and DXIL's structured-buffer stride does not, so
/// a record whose fields stopped short of that multiple would need its tail
/// declared as padding. Checked against the `ArrayStride` and the `Offset`
/// decorations `slangc` emits by this module's
/// `the_instance_layout_matches_the_offsets_slangc_emits`.
pub const INSTANCE_STRIDE: usize = 176;

/// One drawable object, matching `struct GpuInstance` in `shaders/mesh.slang`.
///
/// Topic 03 §3.2's instance record: "transform,
/// mesh id, material id, flags", plus the sector id its 2026-07-27 correction
/// adds. [`crcbl_render::InstancePool`] is what writes these, one storage buffer
/// element per instance, by delta upload.
///
/// # One of the five fields is reserved, and that is deliberate
///
/// [`GpuInstance::transform`] and [`GpuInstance::mesh`] are read by the vertex
/// stage, [`GpuInstance::material`] by the fragment stage the vertex stage
/// hands it to, and [`GpuInstance::flags`] by the cull pass. [`GpuInstance::sector`] is here
/// because **changing this layout after a shader, a cull pass and a draw
/// generator all index it is the expensive path**, and adding a field is the
/// cheap one now. Its own docs say which slice consumes it; it is not working
/// camera-relative rendering and should not be read as evidence that one
/// exists.
///
/// The material id was the other one until 2026-08, and what moved it was the
/// table it names: see [`GpuMaterial`](crate::mesh::GpuMaterial), which is §3.2's factors *and* the
/// base-colour texture layer they multiply.
///
/// [`crcbl_render::InstancePool`]: https://docs.rs/crcbl-render
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuInstance {
    /// Model → **sector**, column-major, the way [`glam::Mat4::to_cols_array`]
    /// produces it.
    ///
    /// **Any affine transform**: rotation, translation and scale, non-uniform
    /// scale included. There is no rigidity obligation on a caller, because the
    /// mesh shaders take a normal through this matrix's *cofactor* matrix
    /// rather than through its 3×3 part — `normal_basis`, declared in both
    /// `mesh.slang` and `mesh_cluster.slang` and held to one spelling by
    /// `every_shader_that_transforms_a_normal_builds_it_with_one_function` below.
    /// So a scaled instance shades with a normal that is still perpendicular to
    /// its surface.
    ///
    /// This field used to *require* rigidity, on the grounds that the shader
    /// transformed normals with the bare 3×3. Nothing enforced it and the
    /// engine's own scenes broke it — `crcbl::screenshot`'s `Scene::Ao` trough
    /// and `Scene::Probes` room are each an open box under a non-uniform scale
    /// — so the shader learned the transform a normal actually needs instead.
    ///
    /// Sector-local and `f32` rather than world-space and `f64` because that is
    /// what makes delta upload survive camera motion: an object that does not
    /// move has a transform that does not change, whatever the camera does.
    /// See [`GpuInstance::sector`] for the half of that which is not built.
    ///
    /// [`glam::Mat4::to_cols_array`]: https://docs.rs/glam
    pub transform: [f32; 16],
    /// Where this instance was **last frame**: [`transform`] one frame behind,
    /// so a fragment can say where it came from.
    ///
    /// [`InstancePool`](https://docs.rs/crcbl-render) owns this the way it owns
    /// [`GpuInstance::LIVE`] — it writes the value whatever a caller passed,
    /// because the pool is what already holds the record's previous contents
    /// and a caller keeping its own copy is a copy to drift. On the frame an
    /// instance moves it holds the transform the instance moved *from*; on
    /// every other frame it equals [`transform`], which is zero motion, and
    /// that includes the frame the instance is created because a spawn did not
    /// travel from anywhere.
    ///
    /// **Nothing reads it yet, and that is the point of it being here.**
    /// Topic 43 §9: temporal antialiasing, temporal
    /// reflections, temporal upscaling, per-object motion blur and screen-space
    /// global illumination all want a motion vector, and a motion vector wants
    /// this and a target to write itself into that no pass here has. Reserving
    /// the slot is smaller than any one of those and unblocks all of them,
    /// where widening the record later moves every offset below it in four
    /// shader copies and re-blesses every golden.
    ///
    /// [`transform`]: GpuInstance::transform
    pub previous_transform: [f32; 16],
    /// Which mesh to draw: an index into the mesh table, whose entries are
    /// [`GpuMesh`].
    ///
    /// The vertex stage resolves this instance's base vertex through it, so an
    /// instance's geometry is decided by data the GPU reads rather than by the
    /// draw call — which is what lets one draw cover instances of different
    /// meshes, and what §3.3's cull pass needs in order to emit draws at all.
    ///
    /// [`MeshPool`](https://docs.rs/crcbl-render) is what hands these out and
    /// what keeps the table in step with them; an id whose mesh has been freed
    /// resolves to an entry that is all zeroes, which is the empty range rather
    /// than another mesh's.
    pub mesh: u32,
    /// Which material to shade with: an index into the material table, whose
    /// rows are [`GpuMaterial`](crate::mesh::GpuMaterial).
    ///
    /// The vertex stage passes it to the fragment stage as a flat varying, and
    /// the fragment stage multiplies that row's [`GpuMaterial::base_color`](crate::mesh::GpuMaterial::base_color)
    /// into the interpolated albedo, so two instances of the same mesh
    /// differing only here are two colours in one draw — which is the whole of
    /// what an id that indexes a table buys, and what nothing could observe
    /// while this was reserved.
    ///
    /// [`MaterialTable`](https://docs.rs/crcbl-render) is what hands these out.
    /// A row nothing has written is all zeroes, which is a **black** material
    /// rather than a harmless one: unlike a mesh id, whose zero entry is the
    /// empty range and draws nothing, there is no material value that means
    /// "no material", so every instance names one it was given.
    pub material: u32,
    /// Which sector [`GpuInstance::transform`] is relative to.
    ///
    /// **Reserved and unconsumed — this is not camera-relative rendering.** The
    /// 2026-07-27 correction's other half is a per-frame f64 sector→camera
    /// offset table that the vertex and cull shaders add, and that table does
    /// not exist. Until it does, every instance is in sector 0 and `transform`
    /// is a plain model → world matrix. The field is here now because the
    /// format is cheap to extend today and expensive to extend once §3.3's
    /// shaders index it.
    pub sector: u32,
    /// Per-instance bits, low to high: [`GpuInstance::LIVE`],
    /// [`GpuInstance::BASE_VERTEX_OVERRIDE`], the two-bit material mode at
    /// [`GpuInstance::MATERIAL_MODE_SHIFT`] (with room left above it to
    /// widen), the hidden-views mask at [`GpuInstance::HIDDEN_VIEWS_SHIFT`],
    /// [`GpuInstance::CASTS_NO_SHADOW`] and [`GpuInstance::OWNS_BOUNDS`]. The
    /// bits past the last of those are reserved.
    ///
    /// A `u32` rather than a `bitflags` type, which is what
    /// [`crcbl_hal::Features`] would be the pattern to follow: this crate has
    /// **no dependencies at all**, deliberately — see its `Cargo.toml` — and
    /// `bitflags` would be the first. The field is the byte layout a shader
    /// reads either way, so the choice is about what the Rust side spells, and
    /// nothing here is willing to spend the crate's defining property on it.
    ///
    /// [`crcbl_hal::Features`]: https://docs.rs/crcbl-hal
    pub flags: u32,
    /// The pool vertex this instance's indices are relative to, read **instead
    /// of** the mesh table's when [`GpuInstance::BASE_VERTEX_OVERRIDE`] is set
    /// in [`GpuInstance::flags`] and ignored when it is not.
    ///
    /// What makes a deformed instance drawable: [`crate::skinning`]'s dispatch
    /// writes a skinned copy of a mesh's vertices into a run of the same pool,
    /// and this is how the instance drawn out of that run says where it is. The
    /// instance goes on naming its **source** mesh in [`GpuInstance::mesh`], so
    /// its bucket and level tables remain the source mesh's. Culling keeps an
    /// override instance's selected clusters because the source spheres and
    /// normal cones do not describe the deformed vertices, and keeps the
    /// instance itself unless [`GpuInstance::OWNS_BOUNDS`] gives it a box of
    /// its own — see [`GpuInstance::cull_bounds`].
    ///
    /// **The bucket stays authoritative without the bit**, which is what a
    /// `Geometry::Dag` needs: its level is chosen per instance on the GPU and
    /// the base belongs to the *selected* level, not to the entry the instance
    /// names.
    pub base_vertex: u32,
    /// The pool vertex the **previous frame's** deformation of this instance
    /// was written into, read only when [`GpuInstance::BASE_VERTEX_OVERRIDE`]
    /// is set in [`GpuInstance::flags`] and ignored when it is not.
    ///
    /// What makes a skinned instance's motion vector its own. The geometry
    /// stages take a fragment's previous clip position from
    /// [`previous_transform`](GpuInstance::previous_transform) applied to the
    /// vertex at this base; without it they apply that matrix to the vertex at
    /// [`base_vertex`](GpuInstance::base_vertex), which is the pose *this*
    /// frame's dispatch wrote — so a limb that swung reports the motion of the
    /// body it hangs off and nothing else.
    ///
    /// **It is a pool vertex and not a region half**: [`crate::skinning`]'s
    /// output region is two runs a frame alternates between, and this is
    /// whichever of them the frame before this one filled.
    /// `crcbl_render::ForwardRenderer::point_skinned_instances` is what writes
    /// it, beside the current base, and a rigid instance leaves both at zero
    /// along with the bit.
    pub previous_base_vertex: u32,
    /// Lowest corner of this instance's **own model-space** box, read only when
    /// [`GpuInstance::OWNS_BOUNDS`] is set in [`GpuInstance::flags`] and
    /// ignored when it is not.
    ///
    /// What lets a deformed instance be culled. Its mesh entry's box is the
    /// source mesh's bind pose, which says nothing about where a skinning
    /// dispatch moved the vertices, so without this the culls keep it
    /// everywhere — see [`GpuInstance::cull_bounds`]. A caller who knows a box
    /// around the pose — a character's animated bound, a ragdoll's bodies —
    /// hands it over in the space [`GpuInstance::transform`] carries into the
    /// world, and the culls test it exactly as they test a mesh's.
    ///
    /// Scalars rather than a `float3`, for [`POSITION_STRIDE`](crate::mesh::POSITION_STRIDE)'s reason: three
    /// scalars pack to twelve bytes on all four targets.
    pub bounds_min: [f32; 3],
    /// Highest corner of the same box, on [`GpuInstance::bounds_min`]'s terms.
    pub bounds_max: [f32; 3],
}

impl GpuInstance {
    /// [`GpuInstance::flags`] bit 0: this element is a **live instance**.
    ///
    /// Clear means the slot holds a removed instance's leftovers, and
    /// `cull.slang` rejects it before it reads anything else in the record —
    /// which is what makes an array walked from element zero safe to walk.
    /// [`InstancePool`](https://docs.rs/crcbl-render) owns the bit: it sets it
    /// on every write and clears it on removal, so a caller neither has to
    /// remember to set it nor can accidentally clear it.
    ///
    /// **A zeroed record is therefore dead**, which is the direction that fails
    /// safely: a slot nothing has written is a slot nothing draws.
    /// [`GpuInstance::default`] has no bit set for that reason.
    pub const LIVE: u32 = 1 << 0;

    /// [`GpuInstance::flags`] bit 1: read this record's
    /// [`base_vertex`](GpuInstance::base_vertex) instead of the base vertex of
    /// the mesh entry the draw resolved.
    ///
    /// **A bit rather than a sentinel in the field**, because zero is a legal
    /// base vertex — it is the pool's first run — so no in-range value is free
    /// to mean "no override". A sentinel would have to be [`u32::MAX`], which is
    /// not what a zeroed element holds, and a zeroed element reading as "draw
    /// out of vertex 0" is the direction that fails towards drawing something.
    /// The bit keeps [`GpuInstance::default`] all zeroes, which is the property
    /// [`GpuInstance::LIVE`] rests on.
    ///
    /// **And a bit rather than spare bits of an existing field.** Packing the
    /// base into what is left of `flags` or `sector` would cap the vertex pool
    /// at whatever those bits address, silently, at a size nothing in the code
    /// names. The record is one `uint` wider instead, which costs a whole
    /// 16-byte lane — see [`INSTANCE_STRIDE`].
    pub const BASE_VERTEX_OVERRIDE: u32 = 1 << 1;

    /// Where the **material mode** starts in [`GpuInstance::flags`]: bit 2.
    ///
    /// `draw_gen.slang`'s scatter routes an instance by mesh id *and* by this
    /// field, so a mesh drawn by an opaque material and by a cutout one lands in
    /// two buckets and the depth passes bind a pipeline per bucket. Without it
    /// the choice is per frame and every opaque mesh in a scene with one leaf
    /// pays a fragment stage in the depth prepass and the shadow atlas.
    ///
    /// **The value is [`GpuMaterial::mode`](crate::mesh::GpuMaterial::mode) of the row
    /// [`material`](GpuInstance::material) names, shifted here** — the material
    /// table is not one of that pass's bindings and cannot become one, because
    /// WebGPU guarantees eight storage buffers per stage and `draw_gen.slang`
    /// already merges five host tables into one to fit.
    ///
    /// # The precondition, which nothing enforces
    ///
    /// An instance's mode is captured when its record is written. A material
    /// rewritten afterwards does **not** re-key the instances that name it, so
    /// they keep drawing in the bucket their old mode chose. No public route
    /// does that today — `crcbl_render::ForwardRenderer` exposes no material
    /// insert or rewrite, so a scene's modes are fixed when it is built — and
    /// the shape of the fix if one appears is a `rekey_instances` over
    /// `InstancePool::live`, rewriting each record's mode from its row.
    pub const MATERIAL_MODE_SHIFT: u32 = 2;

    /// The material mode's bits in [`GpuInstance::flags`]: bits 2 and 3, two
    /// wide, and both of them are spoken for.
    ///
    /// [`GpuMaterial::MODE_MASK`](crate::mesh::GpuMaterial::MODE_MASK) is the alpha-mask bit
    /// and the double-sided one, so this field carries the mode whole and a
    /// mode comparison in the scatter is a comparison of the whole field. A
    /// third mode would widen both, which is why they are documented as one
    /// pair.
    pub const MATERIAL_MODE_MASK: u32 = 0b11 << Self::MATERIAL_MODE_SHIFT;

    /// Where the **hidden-views mask** starts in [`GpuInstance::flags`]: bit 8.
    ///
    /// One bit per render view a renderer may draw — bit `8 + n` set means view
    /// `n` does not draw this instance. `cull.slang` rejects an instance whose
    /// bit for the cull's own view is set, before it tests a bound, so a hidden
    /// instance costs a view one flag test and no survivor slot.
    ///
    /// **Hidden, not visible**, so the all-zero record every other flag relies
    /// on draws in every view: an instance nobody said anything about is drawn
    /// by all of them, and a renderer that has only ever had one view writes
    /// exactly the record it wrote before the mask existed. A cull that is no
    /// view's — a shadow cascade's, a shadowed light's — tests
    /// [`CASTS_NO_SHADOW`](Self::CASTS_NO_SHADOW) instead of any of these, so
    /// what an instance hides from a camera still casts its shadow.
    ///
    /// Bits 4 to 7 are left free, so the material mode can widen without
    /// moving this field.
    pub const HIDDEN_VIEWS_SHIFT: u32 = 8;

    /// The hidden-views mask's bits in [`GpuInstance::flags`]: bits 8 to 15,
    /// one per view — see [`GpuInstance::HIDDEN_VIEWS_SHIFT`].
    pub const HIDDEN_VIEWS_MASK: u32 = 0xff << Self::HIDDEN_VIEWS_SHIFT;

    /// [`GpuInstance::flags`] bit 16: this instance **casts no shadow**.
    ///
    /// The shadow culls' own bit on the hidden-views mask's terms: every cull
    /// that is no view's — a cascade's and a shadowed light's — hands this as
    /// the bit it rejects on, so `cull.slang` drops the instance before it
    /// tests a bound and no shadow draw, on any geometry path, ever names it.
    /// A camera's cull tests its own view bit and not this one, so the
    /// instance is still drawn and still *receives* shadows.
    ///
    /// **Set, not clear, means the exception**, for
    /// [`HIDDEN_VIEWS_SHIFT`](Self::HIDDEN_VIEWS_SHIFT)'s reason: the all-zero
    /// record every other flag relies on casts, as every instance did before
    /// the bit existed. Past the hidden-views mask rather than in bits 4 to 7,
    /// which are the material mode's room to widen.
    pub const CASTS_NO_SHADOW: u32 = 1 << 16;

    /// [`GpuInstance::flags`] bit 17: the culls test this record's own
    /// [`bounds_min`](GpuInstance::bounds_min) and
    /// [`bounds_max`](GpuInstance::bounds_max) instead of its mesh entry's box.
    ///
    /// **Set, not clear, means the exception**, for
    /// [`HIDDEN_VIEWS_SHIFT`](Self::HIDDEN_VIEWS_SHIFT)'s reason: an all-zero
    /// box would be a point at the model origin, and a record nobody gave a box
    /// has to read as "use the mesh's" — or, for a
    /// [`BASE_VERTEX_OVERRIDE`](Self::BASE_VERTEX_OVERRIDE) instance, as "keep
    /// it everywhere", which is what every skinned instance got before the bit
    /// existed. [`GpuInstance::cull_bounds`] is the rule in one place.
    pub const OWNS_BOUNDS: u32 = 1 << 17;

    /// The model-space box every cull tests this instance against, as
    /// `(min, max)`, or `None` where no box describes its vertices and the
    /// culls keep it whole.
    ///
    /// [`GpuInstance::OWNS_BOUNDS`] picks the record's own box. Otherwise a
    /// [`BASE_VERTEX_OVERRIDE`](Self::BASE_VERTEX_OVERRIDE) instance has none —
    /// its mesh entry is the source mesh, whose box is the bind pose — and any
    /// other instance has its mesh entry's. The host twin of `cull.slang`'s
    /// `has_box`, and what `crcbl_render::cull`'s reference cull, its
    /// occlusion oracle and the shadow cache's footprints all ask.
    #[must_use]
    pub const fn cull_bounds(&self, mesh: &GpuMesh) -> Option<([f32; 3], [f32; 3])> {
        if self.flags & Self::OWNS_BOUNDS != 0 {
            Some((self.bounds_min, self.bounds_max))
        } else if self.flags & Self::BASE_VERTEX_OVERRIDE != 0 {
            None
        } else {
            Some((mesh.bounds_min, mesh.bounds_max))
        }
    }

    /// This instance's material mode, unpacked from
    /// [`flags`](GpuInstance::flags).
    ///
    /// The host twin of `draw_gen.slang`'s `instance_material_mode`, and what a
    /// reader compares against a bucket's own mode.
    #[must_use]
    pub const fn material_mode(&self) -> u32 {
        (self.flags & Self::MATERIAL_MODE_MASK) >> Self::MATERIAL_MODE_SHIFT
    }

    /// The bytes one storage-buffer element holds, in `std430` order.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; INSTANCE_STRIDE] {
        let mut bytes = [0u8; INSTANCE_STRIDE];
        let mut at = 0usize;
        for value in self.transform.iter().chain(&self.previous_transform) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        for value in [
            self.mesh,
            self.material,
            self.sector,
            self.flags,
            self.base_vertex,
            self.previous_base_vertex,
        ] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        for value in self.bounds_min.iter().chain(&self.bounds_max) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        debug_assert_eq!(at, INSTANCE_STRIDE, "every byte of the record is a field");
        bytes
    }

    /// The inverse of [`GpuInstance::to_bytes`].
    ///
    /// So a producer that keeps its instances packed the way the buffer holds
    /// them — which is what makes a dirty range one contiguous upload — can
    /// still read one back without keeping a second, drifting copy.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; INSTANCE_STRIDE]) -> Self {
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
        let mut transform = [0.0f32; 16];
        for (index, value) in transform.iter_mut().enumerate() {
            *value = float_at(index * 4);
        }
        let mut previous_transform = [0.0f32; 16];
        for (index, value) in previous_transform.iter_mut().enumerate() {
            *value = float_at(64 + index * 4);
        }
        Self {
            transform,
            previous_transform,
            mesh: uint_at(128),
            material: uint_at(132),
            sector: uint_at(136),
            flags: uint_at(140),
            base_vertex: uint_at(144),
            previous_base_vertex: uint_at(148),
            bounds_min: [float_at(152), float_at(156), float_at(160)],
            bounds_max: [float_at(164), float_at(168), float_at(172)],
        }
    }
}
