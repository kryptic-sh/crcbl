//! Placing, rewriting and removing rigid and skinned instances.

use super::*;

/// One skinned object the renderer re-points every frame: the instance, and the
/// base vertex it draws out of under each parity.
///
/// The bases are copied out of the [`SkinnedMesh`] rather than borrowed from it,
/// so placing an object does not tie the renderer's lifetime to the caller's
/// reservation — the renderer never needs the region again, only the two
/// numbers.
#[derive(Clone, Copy, Debug)]
pub(super) struct SkinnedInstance {
    pub(super) handle: InstanceHandle,
    /// Indexed by parity, in [`crate::skinning::SkinnedRegion::base`]'s
    /// indexing — so the half a frame of parity `p` draws out of is
    /// `bases[p & 1]` and the half the frame before it filled is
    /// `bases[(p ^ 1) & 1]`, which is
    /// [`SkinnedRegion::previous_base`](crate::skinning::SkinnedRegion::previous_base)'s
    /// answer for the same `p`.
    pub(super) bases: [u32; 2],
    /// Whether a frame has already pointed this entry at a half of the region
    /// it now names.
    ///
    /// **What makes the previous base meaningful.** The half a frame did not
    /// write holds whatever its reservation came with until a dispatch fills
    /// it, so an object's first frame out of a region has no previous
    /// deformation to point at — naming that half would give it a motion vector
    /// against undefined vertices. Such an entry is put at rest instead, which
    /// is the rule [`InstancePool::insert`](crate::instance_pool::InstancePool::insert)
    /// applies to `previous_transform` for the same reason: a spawn did not
    /// travel from anywhere.
    ///
    /// **Cleared again by a frame whose skinning cull skipped its region**,
    /// whose halves then hold poses from before the skip — see
    /// [`ForwardRenderer::cull_skinned_regions`]. So an object coming back
    /// into view is at rest for one frame, exactly as a fresh one is.
    pub(super) pointed: bool,
}

/// [`SkinnedInstanceDesc::bounds`] as the record carries it: the
/// [`OWNS_BOUNDS`](mesh::GpuInstance::OWNS_BOUNDS) bit and the box's two
/// corners, or no bit and a zeroed box the culls do not read.
///
/// # Errors
///
/// [`InstancePoolError::InvalidBounds`] for a box with a non-finite corner or
/// with `min` past `max` on any axis — see [`SkinnedInstanceDesc::bounds`].
fn bounds_fields(bounds: Option<Aabb>) -> Result<(u32, [f32; 3], [f32; 3]), InstancePoolError> {
    let Some(bounds) = bounds else {
        return Ok((0, [0.0; 3], [0.0; 3]));
    };
    // `min <= max` is false for a NaN lane as well as for an inverted one, and
    // `is_finite` is what refuses an infinity, which orders but cannot be
    // carried through a transform without becoming one.
    if !(bounds.min.is_finite() && bounds.max.is_finite() && bounds.min.cmple(bounds.max).all()) {
        return Err(InstancePoolError::InvalidBounds {
            min: bounds.min.to_array(),
            max: bounds.max.to_array(),
        });
    }
    Ok((
        mesh::GpuInstance::OWNS_BOUNDS,
        bounds.min.to_array(),
        bounds.max.to_array(),
    ))
}

/// [`bounds_fields`] for [`ForwardRenderer::set_skinned_instance`], which has
/// no `Result` to return it through: the renderer's answer to a description it
/// cannot use is a panic naming it, as for a material index past the end of the
/// scene.
fn bounds_fields_or_panic(bounds: Option<Aabb>) -> (u32, [f32; 3], [f32; 3]) {
    bounds_fields(bounds).unwrap_or_else(|error| panic!("{error}"))
}

/// The two base vertices an object drawn out of `mesh` alternates between, in
/// [`SkinnedInstance::bases`]' indexing.
fn skinned_bases(mesh: &SkinnedMesh) -> [u32; 2] {
    mesh.region().halves()
}

impl ForwardRenderer {
    /// Puts an object in the scene and returns the handle that names it.
    ///
    /// An instance in the pool **is** an object in the scene: the frame records
    /// a fixed number of draws and the cull pass decides which instances they
    /// walk, so adding one costs a slot in an array and not a command. It is
    /// drawn from the next [`ForwardRenderer::begin_frame`], which is what
    /// uploads it.
    ///
    /// # The index it lands at is not decoration
    ///
    /// `draw_gen.slang` keys topic 25's hysteresis state by the
    /// instance's **array index**, at `instance_index * group_stride`, and
    /// `mesh_cluster.slang`'s amplification stage reads the same address. So the
    /// record of which of a DAG's groups an object had expanded belongs to the
    /// *slot*, not to the object — and a slot that [`remove_instance`] freed is
    /// handed to the next `add_instance`, which inherits it. What that costs is
    /// one frame selected against a history that is not this object's, and the
    /// next frame's own judgement replaces it; it is never a wrong picture,
    /// because every group is judged afresh whatever the state said.
    ///
    /// That inheritance is inert while the scene holds **one** instance of a DAG
    /// mesh, which is every frame the engine has drawn so far — one instance's
    /// run has no previous occupant, and a flat mesh's
    /// [`MeshLevels`](level_select::MeshLevels) record names no groups at all, so
    /// nothing indexes the state for it. It stops being inert the moment an
    /// application places a second.
    ///
    /// [`remove_instance`]: ForwardRenderer::remove_instance
    ///
    /// # A DAG mesh needs a device that can choose a level
    ///
    /// One device shape cannot draw a [`Geometry::Dag`] mesh: a mesh stage with
    /// **no** amplification stage in front of it emits every cluster of the
    /// bucket, which for a DAG is every level at once — several overlapping
    /// copies of one surface. This does not refuse it, because it has no
    /// vocabulary for that refusal; a caller placing a DAG asks
    /// [`ForwardRenderer::selects_levels`] first, and places it only where that
    /// says yes. A flat mesh is unaffected on every path.
    ///
    /// # Errors
    ///
    /// [`InstancePoolError::PoolFull`] when the instance pool is full. It never
    /// grows — [`Capacities::instances`](crate::scene::Capacities::instances) is
    /// what a caller sizes it with.
    ///
    /// # Panics
    ///
    /// If [`InstanceDesc::mesh`] or [`InstanceDesc::material`] is past the end of
    /// the description this renderer was built from. Both are indices a caller
    /// wrote against a description it holds, so an out-of-range one is a mistake
    /// in the calling code rather than a condition the frame can be in — and the
    /// alternative is an object silently drawn as some other mesh, in some other
    /// colour.
    pub fn add_instance(
        &mut self,
        desc: &InstanceDesc,
    ) -> Result<InstanceHandle, InstancePoolError> {
        let instance = self.gpu_instance(desc);
        self.instances.insert(&instance)
    }

    /// Rewrites the object `handle` names — its mesh, its material and its
    /// transform, all three.
    ///
    /// A stale handle — one [`ForwardRenderer::remove_instance`] retired — writes
    /// nothing, rather than overwriting whatever took its slot.
    ///
    /// Takes effect at the next [`ForwardRenderer::begin_frame`], which uploads
    /// the element and nothing else: an object that did not move costs no
    /// transfer at all.
    ///
    /// # Panics
    ///
    /// On [`ForwardRenderer::add_instance`]'s terms, for the same reason.
    pub fn set_instance(&mut self, handle: InstanceHandle, desc: &InstanceDesc) {
        let mut instance = self.gpu_instance(desc);
        instance.flags |= self.kept_flags(handle);
        self.instances.set(handle, &instance);
    }

    /// The bits of `handle`'s record a rewrite of it keeps: its hidden views
    /// and whether it casts — see [`ForwardRenderer::set_instance_views`] and
    /// [`ForwardRenderer::set_instance_casts_shadow`]. Zero for a stale
    /// handle, whose rewrite writes nothing anyway.
    fn kept_flags(&self, handle: InstanceHandle) -> u32 {
        self.instances.get(handle).map_or(0, |record| {
            record.flags
                & (mesh::GpuInstance::HIDDEN_VIEWS_MASK | mesh::GpuInstance::CASTS_NO_SHADOW)
        })
    }

    /// Sets whether `handle` casts a shadow. Every instance starts casting.
    ///
    /// **Every shadow map and nothing else**: an instance that casts none is
    /// rejected by the cull of the sun's cascades and of every shadowed light,
    /// on every geometry path, so it lands in no tile of the atlas — and in no
    /// reflective shadow map, which draws those same culls' survivors, so it
    /// bounces no light into the probes either. Every camera still draws it,
    /// and it still receives the shadows the rest of the scene casts.
    ///
    /// What a model drawn for an icon wants, placed where the scene's sun can
    /// see it: see [`ViewBackground::Transparent`] and
    /// [`set_instance_views`](Self::set_instance_views).
    ///
    /// A change redraws every shadow map whose cull the instance could be kept
    /// by, because it is a write [`InstancePool::take_written`] names. Not a
    /// move, on
    /// [`set_instance_views`](Self::set_instance_views)' terms, and a stale
    /// handle is ignored.
    pub fn set_instance_casts_shadow(&mut self, handle: InstanceHandle, casts: bool) {
        if let Some(record) = self.instances.get(handle) {
            let flags = if casts {
                record.flags & !mesh::GpuInstance::CASTS_NO_SHADOW
            } else {
                record.flags | mesh::GpuInstance::CASTS_NO_SHADOW
            };
            self.instances.set_flags(handle, flags);
        }
    }

    /// Whether `handle` casts a shadow, or `None` for a stale handle.
    #[must_use]
    pub fn instance_casts_shadow(&self, handle: InstanceHandle) -> Option<bool> {
        self.instances
            .get(handle)
            .map(|record| record.flags & mesh::GpuInstance::CASTS_NO_SHADOW == 0)
    }

    /// Takes the object `handle` names back out of the scene, freeing its slot.
    ///
    /// **A removal is a cleared live bit, not a skipped draw**, because the frame
    /// no longer records a draw per object: `cull.slang` asks whether an instance
    /// is live before it reads anything else, so removing an object and culling
    /// it off screen take the same path out of the frame. An instance left in the
    /// pool would be drawn wherever its transform put it.
    ///
    /// A stale handle removes nothing. Takes effect at the next
    /// [`ForwardRenderer::begin_frame`], on
    /// [`ForwardRenderer::set_instance`]'s terms.
    pub fn remove_instance(&mut self, handle: InstanceHandle) {
        self.instances.remove(handle);
    }

    /// Resolves a description's mesh and material indices into the table ids the
    /// GPU reads.
    ///
    /// The whole record every time, because [`InstancePool::set`] writes the
    /// whole record: an instance that lost either id would name entry 0 of that
    /// table, which is a mesh and a material rather than an absence.
    fn gpu_instance(&self, desc: &InstanceDesc) -> mesh::GpuInstance {
        mesh::GpuInstance {
            transform: desc.transform.to_cols_array(),
            mesh: self.mesh_ids[desc.mesh],
            material: self.material_ids[desc.material],
            flags: self.material_mode_bits(desc.material),
            ..mesh::GpuInstance::default()
        }
    }

    /// The material mode of description material `material`, in the bits an
    /// instance record carries it in.
    ///
    /// **Read out of the table rather than out of the description**, because the
    /// table is what a `set` would move and the row is what the shader shades
    /// through. It is the other half of the record's routing key: `draw_gen`
    /// buckets an instance by [`mesh`](mesh::GpuInstance::mesh) and by this,
    /// which is how a masked material costs a fragment stage in the depth passes
    /// for its own mesh alone.
    ///
    /// The mode is captured **here**, when the record is written — see
    /// [`GpuInstance::MATERIAL_MODE_SHIFT`](mesh::GpuInstance::MATERIAL_MODE_SHIFT)
    /// for what that means for a material rewritten afterwards.
    fn material_mode_bits(&self, material: usize) -> u32 {
        self.materials.mode(self.material_ids[material]) << mesh::GpuInstance::MATERIAL_MODE_SHIFT
    }

    // --- skinning: reserving the region, placing the object, ordering the
    // dispatch ---

    /// The vertex pool every mesh here is resident in — what
    /// [`SkinningDesc::vertices`](crate::skinning::SkinningDesc::vertices)
    /// takes.
    ///
    /// The skinning pass reads a bind pose out of this buffer and writes the
    /// deformed vertices back into another run of it, which is what makes a
    /// skinned draw an ordinary draw. It must be *this* pool's buffer: a
    /// [`Skinning`] built against any other writes vertices no draw here can
    /// reach.
    #[must_use]
    pub const fn vertex_buffer(&self) -> BufferHandle {
        self.pool.vertex_buffer()
    }

    /// Where that pool's **attribute** region begins, in words — what
    /// [`SkinningDesc::attribute_base`](crate::skinning::SkinningDesc::attribute_base)
    /// takes.
    ///
    /// The buffer holds two streams, so a pass that writes it needs the
    /// boundary as well as the handle; a [`Skinning`] built with the wrong one
    /// writes a mesh's attributes over another mesh's positions. See
    /// [`MeshPool::attribute_base`](crate::MeshPool::attribute_base).
    #[must_use]
    pub const fn attribute_base(&self) -> u32 {
        self.pool.attribute_base()
    }

    /// Reserves a skinned region for description mesh `mesh`.
    ///
    /// The whole of what a caller needs to skin something, in one value: hand
    /// [`SkinnedMesh::skin_range`] a palette and a set of bindings to get the
    /// frame's [`SkinRange`], hand the result to
    /// [`begin_skinned_frame`](Self::begin_skinned_frame), and place it with
    /// [`add_skinned_instance`](Self::add_skinned_instance). The bases and the
    /// parity never have to be spelled by the caller at all — see
    /// [`crate::skinning::SkinnedMesh`], where the ping-pong lives.
    ///
    /// **The mesh keeps its own entry and the region takes none**, so the same
    /// description mesh can be drawn skinned through this and in its bind pose
    /// through [`add_instance`](Self::add_instance) in the same frame, both
    /// resolving through the one table entry it already had.
    ///
    /// Give it back with [`release_skinned`](Self::release_skinned).
    ///
    /// # Errors
    ///
    /// Whatever [`SkinnedMesh::reserve`] refuses: a vertex pool with no room for
    /// both halves. **Two vertex runs per skinned primitive** is what a scene's
    /// [`Capacities`](crate::scene::Capacities) has to have been sized for.
    ///
    /// # Panics
    ///
    /// If `mesh` is past the end of the description this renderer was built
    /// from, on [`add_instance`](Self::add_instance)'s terms — and if it names a
    /// [`Geometry::Dag`], which cannot be drawn out of a skinned region at all.
    /// A DAG is refused rather than skinned wrongly: its coarser levels are
    /// separate vertex runs no dispatch writes, so a cut that descended past
    /// level 0 would draw whatever the pool happened to be holding there.
    pub fn reserve_skinned(&mut self, mesh: usize) -> Result<SkinnedMesh, MeshPoolError> {
        let source = self.skinnable_meshes[mesh].unwrap_or_else(|| {
            panic!(
                "description mesh {mesh} is a Geometry::Dag, whose coarser levels are vertex \
                 runs no skinning dispatch writes; only a flat mesh can be skinned"
            )
        });
        SkinnedMesh::reserve(&mut self.pool, source)
    }

    /// Gives `skinned`'s region back to the vertex pool.
    ///
    /// The device must not still be drawing it: this records no barrier, on
    /// [`SkinnedMesh::release`]'s terms. Objects placed through it are **not**
    /// removed — [`remove_instance`](Self::remove_instance) is what does that,
    /// and an instance left behind goes on drawing its source mesh's geometry
    /// out of vertices the pool has handed back. Remove the objects first.
    pub fn release_skinned(&mut self, skinned: SkinnedMesh) {
        skinned.release(&mut self.pool);
    }

    /// Places a skinned object in the scene.
    ///
    /// [`add_instance`](Self::add_instance) with a reserved region in place of a
    /// description mesh. The renderer keeps the object in a list of its own and
    /// **re-points it every [`begin_skinned_frame`](Self::begin_skinned_frame)**
    /// at the half of the region that frame's dispatch fills, so the parity is
    /// never something a caller writes.
    ///
    /// A skinned object driven by plain [`begin_frame`](Self::begin_frame) is
    /// therefore left pointing wherever it last was, which after the first frame
    /// is the pose of the frame before — the reason the two entry points are
    /// separate calls rather than a flag.
    ///
    /// # Errors
    ///
    /// [`InstancePoolError::PoolFull`], on
    /// [`add_instance`](Self::add_instance)'s terms, and
    /// [`InstancePoolError::InvalidBounds`] for a
    /// [`SkinnedInstanceDesc::bounds`] the culls could not read, before
    /// anything is written.
    ///
    /// # Panics
    ///
    /// If [`SkinnedInstanceDesc::material`] is past the end of the description
    /// this renderer was built from, on
    /// [`add_instance`](Self::add_instance)'s terms.
    pub fn add_skinned_instance(
        &mut self,
        desc: &SkinnedInstanceDesc<'_>,
    ) -> Result<InstanceHandle, InstancePoolError> {
        let bounds = bounds_fields(desc.bounds)?;
        // Parity zero, and it never reaches the GPU as such: the instance pool
        // uploads by delta at `begin_skinned_frame`, which re-points every entry
        // of the list below before it flushes. What this writes is the rest of
        // the record.
        let instance = self.skinned_gpu_instance(desc, bounds, 0);
        let handle = self.instances.insert(&instance)?;
        self.skinned_instances.push(SkinnedInstance {
            handle,
            bases: skinned_bases(desc.mesh),
            pointed: false,
        });
        Ok(handle)
    }

    /// Rewrites the skinned object `handle` names — its region, its material and
    /// its transform.
    ///
    /// [`set_instance`](Self::set_instance) for an object placed by
    /// [`add_skinned_instance`](Self::add_skinned_instance), and the call a
    /// character's transform changes through. A stale handle writes nothing.
    ///
    /// Passing a handle this renderer has never seen skinned adopts it: the
    /// object joins the re-pointed list from here on. That is what lets a caller
    /// swap a bind-pose instance over to a region without removing and replacing
    /// it.
    ///
    /// **The description's box replaces whatever box the object had**,
    /// including one [`set_skinned_bounds`](Self::set_skinned_bounds) wrote: the
    /// record is rebuilt from `desc`, and [`SkinnedInstanceDesc::bounds`] is
    /// part of it, so a `None` here takes the object's box away. A caller that
    /// both places an object and moves its box — a ragdoll — passes the box in
    /// this description, or calls `set_skinned_bounds` after this call.
    ///
    /// # Panics
    ///
    /// On [`add_skinned_instance`](Self::add_skinned_instance)'s terms, and on
    /// a [`SkinnedInstanceDesc::bounds`] that call would refuse with
    /// [`InstancePoolError::InvalidBounds`]: this call has no `Result`, so a
    /// description it cannot use is a panic naming it, as an out-of-range
    /// material is. A box that changes every frame belongs in
    /// [`set_skinned_bounds`](Self::set_skinned_bounds), which returns the
    /// refusal instead.
    pub fn set_skinned_instance(&mut self, handle: InstanceHandle, desc: &SkinnedInstanceDesc<'_>) {
        let bounds = bounds_fields_or_panic(desc.bounds);
        let mut instance = self.skinned_gpu_instance(desc, bounds, 0);
        instance.flags |= self.kept_flags(handle);
        if !self.instances.set(handle, &instance) {
            return;
        }
        let bases = skinned_bases(desc.mesh);
        match self
            .skinned_instances
            .iter_mut()
            .find(|entry| entry.handle == handle)
        {
            // **A different region is a fresh entry.** The half this object has
            // never been drawn out of holds whatever its reservation came with,
            // so the next pointing owes it rest rather than a previous
            // deformation — see [`SkinnedInstance::pointed`]. The pair of bases
            // is what "different" means here: two calls naming one region give
            // the same two runs, so rewriting an object's material or transform
            // is not a change of region.
            Some(entry) => {
                entry.pointed &= entry.bases == bases;
                entry.bases = bases;
            }
            None => self.skinned_instances.push(SkinnedInstance {
                handle,
                bases,
                pointed: false,
            }),
        }
    }

    /// A skinned object's record, at one parity — [`gpu_instance`](Self::gpu_instance)
    /// with the region's base vertex carried in the record and the bit that says
    /// to read it.
    ///
    /// The mesh id is the **source** mesh's, not a second entry's, so the bucket
    /// this instance is scattered into, the levels it selects through and the
    /// box it is culled against are the ones the undeformed mesh already had.
    ///
    /// `bounds` is [`bounds_fields`]' answer for `desc.bounds`, which the caller
    /// has already checked.
    fn skinned_gpu_instance(
        &self,
        desc: &SkinnedInstanceDesc<'_>,
        (bounds_flag, bounds_min, bounds_max): (u32, [f32; 3], [f32; 3]),
        parity: u32,
    ) -> mesh::GpuInstance {
        let base_vertex = desc.mesh.region().base(parity);
        mesh::GpuInstance {
            transform: desc.transform.to_cols_array(),
            mesh: desc.mesh.mesh_id(),
            material: self.material_ids[desc.material],
            // The override bit **and** the material mode: a skinned instance is
            // routed by the same key as a rigid one, so a skinned cutout lands
            // in its mesh's masked bucket rather than in the opaque twin.
            flags: mesh::GpuInstance::BASE_VERTEX_OVERRIDE
                | self.material_mode_bits(desc.material)
                | bounds_flag,
            base_vertex,
            // At rest, which is what a record this call writes has to be: the
            // object has not been drawn out of this region yet, so the other
            // half holds whatever its reservation came with. A frame that runs
            // [`point_skinned_instances`](Self::point_skinned_instances) is
            // what starts pointing this at the half before.
            previous_base_vertex: base_vertex,
            bounds_min,
            bounds_max,
            ..mesh::GpuInstance::default()
        }
    }

    /// Replaces the model-space box the skinned object `handle` names is culled
    /// by, and **nothing else** — see [`SkinnedInstanceDesc::bounds`], whose
    /// terms this writes on. `None` puts it back in every cull.
    ///
    /// The call a pose that travels makes once a frame: a ragdoll's bodies
    /// drift metres from the object's origin while its transform stays where it
    /// fell, and [`set_skinned_instance`](Self::set_skinned_instance) would
    /// rewrite the whole record as a move to change the box. This is not a
    /// move, on [`set_instance_views`](Self::set_instance_views)' terms: the
    /// transform history is left alone, so the motion target sees no travel the
    /// object did not make. It is still a write
    /// [`InstancePool::take_written`] names, so a shadow map the box reached
    /// before or after it is redrawn.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame) or
    /// [`begin_skinned_frame`](Self::begin_skinned_frame), which uploads the
    /// element. A stale handle writes nothing and is not an error. On a rigid
    /// instance the box replaces its mesh's until the next
    /// [`set_instance`](Self::set_instance) rewrites the record.
    ///
    /// **A later [`set_skinned_instance`](Self::set_skinned_instance) replaces
    /// this box with its description's**, `None` included — the description
    /// is authoritative. Call this after placing the object, or pass the box in
    /// the description.
    ///
    /// # Errors
    ///
    /// [`InstancePoolError::InvalidBounds`] for a box with a non-finite corner
    /// or with `min` past `max` on any axis, and the record is left as it was.
    /// **An error rather than a panic**, unlike
    /// [`set_skinned_instance`](Self::set_skinned_instance)'s: this is the
    /// per-frame path a simulated pose's box takes, and a body that goes `NaN`
    /// for a frame is a condition a game can be in, not a mistake in its code.
    pub fn set_skinned_bounds(
        &mut self,
        handle: InstanceHandle,
        bounds: Option<Aabb>,
    ) -> Result<(), InstancePoolError> {
        let (flag, min, max) = bounds_fields(bounds)?;
        self.instances.set_bounds(handle, flag, min, max);
        Ok(())
    }

    /// Points every skinned object at the half of its region a frame of this
    /// parity fills **and at the half the frame before it filled**, and forgets
    /// the ones whose instance has gone.
    ///
    /// Called between the instance ring's rotation and its upload, which is the
    /// whole reason those two are separate calls — see
    /// [`InstancePool::rotate`](crate::instance_pool::InstancePool::rotate).
    ///
    /// The second base is what a skinned fragment's motion vector is subtracted
    /// against — see
    /// [`GpuInstance::previous_base_vertex`](mesh::GpuInstance::previous_base_vertex).
    /// **A region this frame's `ranges` left out was not skinned this frame**,
    /// so the half this points at as the current one already holds an earlier
    /// frame's pose. That is pre-existing — it is what a caller driving a
    /// skinned object through plain [`begin_frame`](Self::begin_frame) gets, and
    /// it predates this second base — and the previous half is then no worse off
    /// than the current one.
    ///
    /// # What the shadow cache reads from it
    ///
    /// **Every re-point is an instance write**, whether or not the entry's
    /// region was in this frame's `ranges`: the parity alternates on every
    /// skinned frame, so each entry draws out of the other half from the frame
    /// before, and a region left out of the plan holds an older pose there.
    /// [`InstancePool::take_written`] names each element, and
    /// [`note_caster_writes`](Self::note_caster_writes) turns it into a
    /// footprint, so a skinned caster's frame redraws every shadow group its box
    /// reaches before or after it — and every group when it has no box, whose
    /// footprint is [`shadow_inputs::CasterFootprint::Everywhere`]. **A
    /// conservative superset**, not the exact set: the footprint carries slack,
    /// a point light is tested against its whole-light box rather than per face,
    /// and the cadence can defer a group it marks to a later frame. That
    /// write is the whole of what keeps a held map from showing a pose the
    /// object has left, so a re-point that skipped an unchanged entry would
    /// have to be a shadow-cache decision too.
    pub(super) fn point_skinned_instances(&mut self, parity: u32) {
        let Self {
            instances,
            skinned_instances,
            ..
        } = self;
        skinned_instances.retain_mut(|entry| {
            // `SkinnedRegion::base`'s indexing and `SkinnedRegion::previous_base`'s,
            // applied to the entry's own copy of the pair — see
            // [`SkinnedInstance::bases`].
            let base_vertex = entry.bases[(parity & 1) as usize];
            let previous_base_vertex = if entry.pointed {
                entry.bases[((parity ^ 1) & 1) as usize]
            } else {
                // Nothing has been written into the other half for this object,
                // so it is put at rest — see [`SkinnedInstance::pointed`].
                base_vertex
            };
            entry.pointed = true;
            // The two bases and nothing else: the transform, the material and
            // the mesh the caller last set survive, and so does the transform
            // the record moved *from* — which
            // [`InstancePool::set`](crate::instance_pool::InstancePool::set)
            // would overwrite with this frame's, leaving a skinned object's own
            // travel out of the motion target. See
            // [`InstancePool::set_bases`](crate::instance_pool::InstancePool::set_bases).
            // Its answer is also what says the instance is still there, so an
            // object a caller removed drops out of the list here.
            instances.set_bases(entry.handle, base_vertex, previous_base_vertex)
        });
    }
}
