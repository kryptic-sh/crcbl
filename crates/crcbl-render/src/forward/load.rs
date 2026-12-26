//! Scene validation, geometry and material loading, and resident mesh records.

use super::*;

/// What one [`MeshDesc`](crate::scene::MeshDesc) became once it was resident.
///
/// One of these per description mesh, in description order — so a mesh's index
/// here is its index there, which is what lets the bucket table, the level
/// tables and the cluster pool all be filled in by walking one list.
pub(super) struct ResidentMesh {
    /// This mesh's table ids, finest first: one entry for a flat mesh, one per
    /// level for a DAG. Never empty.
    ///
    /// Every level is its own vertex range and so its own table entry. Level 0's
    /// id is the one the *instance* carries and the one the cull pass reads a
    /// bounding box out of; the coarser ones are named by the bucket table on a
    /// path that takes a uniform cut, and by nothing at all on the mesh path,
    /// where a cluster reaches its own level through
    /// [`vertex_bases`](Self::vertex_bases) instead.
    pub(super) levels: Vec<u32>,
    /// Per level, how far that level's vertices start past level 0's — so a flat
    /// mesh's single entry is zero.
    ///
    /// What [`crcbl_shaders::cluster_select::ClusterSelect::vertex_base`] holds,
    /// and the whole of what makes a DAG drawable from one instance: the mesh
    /// stage adds this to the instance's own `base_vertex`, so a cut spanning
    /// three levels reads three different vertex ranges out of one pool.
    pub(super) vertex_bases: Vec<u32>,
    /// Level 0's pool handle, for a mesh that can be **skinned** — and [`None`]
    /// for a [`Geometry::Dag`].
    ///
    /// A DAG is refused because its coarser levels are separate vertex runs no
    /// skinning dispatch writes: an instance drawn out of a skinned region
    /// resolves every level through [`vertex_bases`](Self::vertex_bases) added
    /// to the region's base, which for anything but level 0 is memory the
    /// dispatch never touched.
    pub(super) skinnable: Option<MeshHandle>,
}

impl ResidentMesh {
    /// The table id an instance of this mesh carries: **level 0's**, whatever
    /// the geometry path, because it is the entry `cull.slang` reads a bounding
    /// box out of and the coarser levels approximate the same surface inside the
    /// same box.
    pub(super) fn id(&self) -> u32 {
        self.levels[0]
    }
}

/// Refuses a scene description with [`HalError::InvalidDescriptor`], naming the
/// entry that is wrong and what is wrong with it.
fn refuse(what: String) -> Result<(), HalError> {
    Err(HalError::InvalidDescriptor(what))
}

impl ForwardRenderer {
    /// Everything `build` needs to be true of a description, checked **before
    /// the first device object exists**.
    ///
    /// That placement is the whole design of this function. `build` hands the
    /// geometry pool and the material table to the rollback and creates a dozen
    /// objects with `?` between them; a check that ran part way down that list
    /// would be a new early exit on the wrong side of a handover, and a rejected
    /// description would leak two device-local buffers. Run from the top of
    /// `build`, a refusal costs nothing to unwind because nothing was made.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] naming the entry that is wrong and what
    /// is wrong with it.
    pub(super) fn check_scene(scene: &SceneDesc<'_>) -> Result<(), HalError> {
        // A renderer draws meshes, and every table below is sized from them:
        // with none, the mesh table's sizing has no level to take a maximum
        // of. A scene that draws only the sky is one with meshes and no
        // instances.
        if scene.meshes.is_empty() {
            return refuse(
                "a scene description needs at least one mesh; one with meshes and no \
                 instances draws only the sky"
                    .to_owned(),
            );
        }
        // Every layer's length against its own kind's extent, and layers at no
        // extent at all. Checked by the type that owns the page rather than
        // here, because that is where a page can be built wrong and where the
        // check can be made to fail; see `PageDesc::check`.
        scene.page.check()?;
        // The probe grid's counts against the rows it carries, which is what
        // bounds the shader's fetch. Checked by the type that owns the grid, on
        // `PageDesc::check`'s terms exactly — see `ProbeGrid::check`.
        scene.probes.check()?;
        Self::check_page_references(scene)?;
        Self::check_dag_levels(scene)?;
        Self::check_clusters(scene)?;
        Self::check_capacities(scene)
    }

    /// Refuses a material row naming a layer its kind's page does not carry.
    fn check_page_references(scene: &SceneDesc<'_>) -> Result<(), HalError> {
        // A row naming a layer the page does not have is an out-of-range sample,
        // which nothing below the seam reports.
        //
        // **A column carrying `NO_PAGE` is exempt**, and it is the only exempt
        // value: it is a sentinel rather than an index — `0xFFFF`, one past
        // `mesh::MAX_PAGE_LAYER`, so no page can grow to hold it — and the
        // fragment stage never reads a page for it. Exempting it here is what
        // lets a material name no texture without the page having to carry a
        // layer for it to point at — or, since a page nothing names became one
        // texel, having to exist at all.
        //
        // **Per kind**, because the kinds are separate images with separate
        // layer lists and separate extents: a row pointed at a base-colour layer
        // number would pass a check that only counted one of them and then
        // sample past the end of the other image.
        for (row, material) in scene.materials.iter().enumerate() {
            for kind in PageKind::ALL {
                let names = match kind {
                    PageKind::BaseColor => material.base_color_texture,
                    PageKind::Normal => material.normal_texture,
                    PageKind::MetallicRoughnessOcclusion => {
                        material.metallic_roughness_occlusion_texture
                    }
                    PageKind::Emissive => material.emissive_texture,
                };
                if names == mesh::GpuMaterial::NO_PAGE {
                    continue;
                }
                let have = scene.page.layers(kind).len();
                if names as usize >= have {
                    return refuse(format!(
                        "material row {row} samples {} page layer {names}, and that page \
                         has {have}",
                        kind.label()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Refuses a DAG mesh whose vertex arrays and levels disagree on count or
    /// byte length.
    fn check_dag_levels(scene: &SceneDesc<'_>) -> Result<(), HalError> {
        for (index, desc) in scene.meshes.iter().enumerate() {
            let Geometry::Dag { levels, dag, .. } = &desc.geometry else {
                continue;
            };
            // Zipped together at upload and again at
            // `ClusterDag::selection_records`, so a short list would silently
            // leave a level's clusters reading the level below's vertices.
            if levels.len() != dag.levels.len() {
                return refuse(format!(
                    "mesh {index} ({}) carries {} vertex array(s) for a DAG of {} level(s)",
                    desc.label,
                    levels.len(),
                    dag.levels.len()
                ));
            }
            for (depth, (bytes, level)) in levels.iter().zip(&dag.levels).enumerate() {
                let want = level.positions.len() * mesh::VERTEX_STRIDE;
                if bytes.len() != want {
                    return refuse(format!(
                        "mesh {index} ({}) level {depth} carries {} vertex byte(s) for {} \
                         position(s), which is {want}",
                        desc.label,
                        bytes.len(),
                        level.positions.len()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Refuses a mesh whose clusters read past its vertex array.
    fn check_clusters(scene: &SceneDesc<'_>) -> Result<(), HalError> {
        // **Every read the mesh stage makes from a cluster array lands inside
        // it.** Checked by the type that owns the arrays, on `PageDesc::check`'s
        // terms exactly — see `MeshClusters::check`, which is where the reason
        // it cannot be checked below the seam is argued. Both variants carry
        // the same type beside a vertex count, so both are checked the same way.
        for (index, desc) in scene.meshes.iter().enumerate() {
            let levels: Vec<(usize, &MeshClusters)> = match &desc.geometry {
                Geometry::Flat {
                    vertices, clusters, ..
                } => vec![(vertices.len() / mesh::VERTEX_STRIDE, clusters)],
                Geometry::Dag { dag, .. } => dag
                    .levels
                    .iter()
                    .map(|level| (level.positions.len(), &level.clusters))
                    .collect(),
            };
            for (depth, (vertices, clusters)) in levels.into_iter().enumerate() {
                if let Err(fault) = clusters.check(vertices) {
                    return refuse(format!(
                        "mesh {index} ({}) level {depth} {fault}",
                        desc.label
                    ));
                }
            }
        }
        Ok(())
    }

    /// Refuses a description whose totals exceed the capacities it names.
    fn check_capacities(scene: &SceneDesc<'_>) -> Result<(), HalError> {
        // **Capacity, summed over the whole description**, which is the one
        // refusal no pool can make for itself. `MeshPool` and `MaterialTable`
        // do refuse their own overflow, but they refuse it part way through
        // filling something that already exists, and the pair of numbers
        // [`MeshPoolError::PoolExhausted`](crate::mesh_pool::MeshPoolError::PoolExhausted)
        // carries to tell fragmentation from a full pool says nothing *here*:
        // the pool was created empty a few lines below, nothing has been freed
        // in it, so its free list is one block and the largest block and the
        // total are the same number. At build the answer is always "raise this
        // capacity", so it is said by name and before anything is created.
        let mut vertices: u64 = 0;
        let mut indices: u64 = 0;
        for desc in &scene.meshes {
            match &desc.geometry {
                Geometry::Flat {
                    vertices: bytes,
                    indices: list,
                    ..
                } => {
                    // Bytes that are not a whole number of vertices are the
                    // pool's to refuse, and it refuses before it allocates.
                    vertices += (bytes.len() / mesh::VERTEX_STRIDE) as u64;
                    indices += list.len() as u64;
                }
                Geometry::Dag { levels, dag, .. } => {
                    for bytes in levels {
                        vertices += (bytes.len() / mesh::VERTEX_STRIDE) as u64;
                    }
                    for level in &dag.levels {
                        // The call the upload itself makes, so the two cannot
                        // disagree about what a level costs.
                        indices += level.indices().len() as u64;
                    }
                }
            }
        }
        let entries: u64 = scene
            .meshes
            .iter()
            .map(|desc| desc.geometry.levels() as u64)
            .sum();
        for (pool, needed, capacity) in [
            ("vertex pool", vertices, scene.capacities.vertices),
            ("index pool", indices, scene.capacities.indices),
            ("mesh table", entries, scene.capacities.meshes),
            (
                "material table",
                scene.materials.len() as u64,
                scene.capacities.materials,
            ),
            (
                "probe table",
                scene.probes.probes.len() as u64,
                scene.capacities.probes,
            ),
        ] {
            if needed > u64::from(capacity) {
                return refuse(format!(
                    "the {pool} holds {capacity} and the description needs {needed}"
                ));
            }
        }
        Ok(())
    }

    /// Creates the geometry pool and makes every mesh of `scene` resident in it.
    ///
    /// Separate from [`ForwardRenderer::build`] because it is **self-cleaning**:
    /// the pool is not the rollback's until this has returned, so a failure
    /// between creating it and flushing the last upload releases it here.
    pub(super) fn build_geometry(
        device: &dyn Device,
        queue: QueueHandle,
        scene: &SceneDesc<'_>,
        service: &mut dyn FnMut(),
    ) -> Result<(MeshPool, Vec<ResidentMesh>), HalError> {
        let mut pool = MeshPool::new(
            device,
            &MeshPoolDesc {
                label: Some("forward geometry"),
                vertex_capacity: scene.capacities.vertices,
                index_capacity: scene.capacities.indices,
                mesh_capacity: scene.capacities.meshes,
            },
        )?;
        match Self::residents(device, queue, &mut pool, scene, service) {
            Ok(residents) => Ok((pool, residents)),
            Err(error) => {
                pool.destroy(device);
                Err(error)
            }
        }
    }

    /// Creates the material table and fills it with `scene`'s rows, returning it
    /// and the id of each.
    ///
    /// Self-cleaning for the same reason [`ForwardRenderer::build_geometry`] is:
    /// the table is not the rollback's until this has returned.
    pub(super) fn build_materials(
        device: &dyn Device,
        scene: &SceneDesc<'_>,
    ) -> Result<(MaterialTable, Vec<u32>), HalError> {
        let mut materials = MaterialTable::new(
            device,
            &MaterialTableDesc {
                label: Some("forward"),
                capacity: scene.capacities.materials,
            },
        )?;
        match Self::material_rows(device, &mut materials, &scene.materials) {
            Ok(ids) => Ok((materials, ids)),
            Err(error) => {
                materials.destroy(device);
                Err(error)
            }
        }
    }

    /// Inserts `rows` **in order** and returns the id of each.
    ///
    /// Split out of [`ForwardRenderer::build_materials`] only so the table can
    /// be released on a failure without the borrow that filling it takes, which
    /// is the same shape [`ForwardRenderer::residents`] has.
    ///
    /// **In order, because row 0 is not this function's to choose**: it is what
    /// [`mesh::GpuInstance::default`] names, so it is what an instance written
    /// without a material id shades with. Inserting a description's rows in any
    /// other order would move that row under every caller — see
    /// [`SceneDesc::materials`], which is where it is a caller's decision.
    fn material_rows(
        device: &dyn Device,
        materials: &mut MaterialTable,
        rows: &[mesh::GpuMaterial],
    ) -> Result<Vec<u32>, HalError> {
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            let handle = materials.insert(device, row)?;
            // The id is asked for rather than assumed, because the number an
            // instance carries is this one and nothing else knows it.
            ids.push(materials.index(handle).ok_or_else(|| {
                HalError::Backend(
                    "a material inserted into an empty table did not resolve".to_string(),
                )
            })?);
        }
        Ok(ids)
    }

    /// Uploads every mesh of `scene` and returns their mesh ids — **only** once
    /// the transfers have completed.
    ///
    /// The calls are the upload path in order: the copies are recorded and
    /// submitted against timeline values, [`MeshPool::flush`] is what makes those
    /// values pass, and [`MeshPool::mesh`] is what refuses to hand out a range
    /// before they have.
    ///
    /// **In description order**, which is what makes a mesh's table id a
    /// property of the description rather than of this loop — the second mesh
    /// uploaded is the pool's first resident at a non-zero base vertex, which is
    /// what the module docs call the one thing that can tell a working base
    /// vertex from a cancelled one.
    ///
    /// A DAG is **one upload per level**. Every level was decimated separately,
    /// so a coarser level's vertices are wherever the collapses put them and
    /// belong to no vertex of the level below — a DAG is several vertex ranges,
    /// and the pool suballocates in vertices, so several ranges means several
    /// uploads. Level 0 goes first, so every other level starts past it and the
    /// offsets a cluster carries are non-negative; that is checked rather than
    /// assumed, because the pool's free list makes no promise about where a mesh
    /// lands.
    fn residents(
        device: &dyn Device,
        queue: QueueHandle,
        pool: &mut MeshPool,
        scene: &SceneDesc<'_>,
        service: &mut dyn FnMut(),
    ) -> Result<Vec<ResidentMesh>, HalError> {
        let mut uploaded: Vec<Vec<crate::mesh_pool::MeshHandle>> =
            Vec::with_capacity(scene.meshes.len());
        for desc in &scene.meshes {
            match &desc.geometry {
                Geometry::Flat {
                    vertices,
                    indices,
                    uv_range,
                    flags,
                    ..
                } => {
                    uploaded.push(vec![pool.upload(
                        device,
                        queue,
                        &MeshUpload {
                            label: &desc.label,
                            vertices,
                            indices,
                            uv_range: *uv_range,
                            flags: *flags,
                        },
                    )?]);
                    service();
                }
                Geometry::Dag {
                    levels,
                    dag,
                    uv_range,
                    flags,
                } => {
                    let mut handles = Vec::with_capacity(levels.len());
                    for (depth, (vertices, level)) in levels.iter().zip(&dag.levels).enumerate() {
                        handles.push(pool.upload(
                            device,
                            queue,
                            &MeshUpload {
                                label: &format!("{} level {depth}", desc.label),
                                vertices,
                                indices: &level.indices(),
                                // Level 0's range for every level, which is the
                                // one the mesh path reads whichever level it
                                // draws — see `Geometry::Dag::uv_range`.
                                uv_range: *uv_range,
                                // And the description's flags for every level,
                                // for the same reason: the levels are one
                                // surface, so a tangent frame either describes
                                // all of them or none.
                                flags: *flags,
                            },
                        )?);
                        service();
                    }
                    uploaded.push(handles);
                }
            }
        }

        pool.flush(device)?;
        service();
        // The table index is the only number that leaves here — where the
        // geometry actually is reaches the GPU through the mesh table, and the
        // draw arguments are built from that table by a shader. `MeshPool::mesh`
        // is still asked, because it is the call that refuses a mesh whose
        // upload has not completed, and an id for a mesh that is not there yet
        // would be a draw of nothing.
        let resolve = |handle| match (pool.mesh(handle), pool.table_index(handle)) {
            (Some(_), Some(id)) => Ok(id),
            _ => Err(MeshPoolError::NotResident { handle }),
        };
        let base_vertex = |handle| match pool.mesh(handle) {
            Some(range) => Ok(range.base_vertex),
            None => Err(MeshPoolError::NotResident { handle }),
        };

        let mut residents = Vec::with_capacity(uploaded.len());
        for (desc, handles) in scene.meshes.iter().zip(&uploaded) {
            // **Relative to level 0's base**, because that is the base the
            // instance resolves through its mesh id and the one the stage adds
            // this on top of. A level that landed *below* level 0 would make the
            // sum wrap, so it is refused here rather than drawn as another
            // mesh's vertices. A flat mesh is one level and reads zero.
            let level_zero = base_vertex(handles[0])?;
            let mut vertex_bases = Vec::with_capacity(handles.len());
            for (depth, &handle) in handles.iter().enumerate() {
                let base = base_vertex(handle)?;
                vertex_bases.push(base.checked_sub(level_zero).ok_or_else(|| {
                    HalError::InvalidDescriptor(format!(
                        "{} level {depth} landed at vertex {base}, below level 0's \
                         {level_zero}, so its clusters cannot name their own geometry",
                        desc.label
                    ))
                })?);
            }
            residents.push(ResidentMesh {
                levels: handles
                    .iter()
                    .map(|&handle| resolve(handle))
                    .collect::<Result<_, _>>()?,
                vertex_bases,
                // Matched on the description rather than counted off `handles`,
                // so a DAG decimated to a single level is still refused: what
                // makes a mesh skinnable is that every draw of it reads one
                // vertex run, and that is a property of the geometry rather than
                // of how many levels it happened to arrive with.
                skinnable: matches!(desc.geometry, Geometry::Flat { .. }).then(|| handles[0]),
            });
        }
        Ok(residents)
    }

    /// Brings the description's meshes resident and reads out the handles later
    /// stages name.
    fn build_scene_geometry(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<SceneGeometry, HalError> {
        let device = env.device;
        let queue = env.queue;
        let scene = env.scene;

        let (pool, residents) = Self::build_geometry(device, queue, scene, service)?;
        // What an `InstanceDesc::mesh` index resolves through: one id per
        // description mesh, in description order, and each of them that mesh's
        // **level 0** whatever the path — because it is the entry the cull pass
        // reads a bounding box out of, and a DAG's coarser levels approximate
        // the same surface inside the same box.
        let mesh_ids: Vec<u32> = residents.iter().map(ResidentMesh::id).collect();
        // The scene's own triangles, kept for the probe-visibility capture and
        // for nothing else — and kept at all only when the description reserves
        // a probe, so a scene without one pays no memory for this rung. Taken
        // here because `scene` is the caller's and is read once.
        let probe_occluders = crate::probe_visibility::Occluders::from_scene(scene, &mesh_ids);
        // The same list one level down: what a caller reserving a skinned region
        // names its mesh with. Read here beside the ids rather than from
        // `residents` later, because the descriptions this came from are the
        // caller's and are read once.
        let skinnable_meshes: Vec<Option<MeshHandle>> =
            residents.iter().map(|mesh| mesh.skinnable).collect();
        // The handles are `Copy`, so they can be read out before the pool
        // becomes the rollback's — which it must be before the first `?` below,
        // or a failed pipeline would leak two device-local buffers. The index
        // pool is not named here at all: it is bound at draw time rather than
        // descriptor-written, so only the vertex pool and the mesh table reach a
        // bind group.
        let vertices = pool.vertex_buffer();
        let mesh_table = pool.table_buffer();
        rollback.pool = Some(pool);

        Ok(SceneGeometry {
            residents,
            mesh_ids,
            probe_occluders,
            skinnable_meshes,
            vertices,
            mesh_table,
        })
    }

    /// Uploads the material pages and creates the page sampler both name.
    fn build_scene_pages(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ScenePages, HalError> {
        let device = env.device;
        let queue = env.queue;
        let scene = env.scene;

        // The texture side, before the table that indexes it: a material row is
        // written with a layer number, so the layer has to exist to be named.
        //
        // **One loop over [`PageKind::ALL`]**, because the kinds differ only in
        // three answers the kind itself owns — its format, its mip filter and
        // its device label — and everything else about creating a page is the
        // same code. Two hand-written copies were what let the normal page be
        // created through the colour page's filter for as long as nobody
        // compared the two, and the packed and emissive kinds are two more to
        // get wrong.
        //
        // **`Rgba8UnormSrgb` on the base-colour page, `Rgba8Unorm` on the
        // normal page, and that is the colour-space decision.** A base-colour
        // description's texels are sRGB-encoded, which is what glTF defines a
        // base-colour texture to be, so the format is what makes the sampler
        // decode them — and `mesh.slang` then multiplies a linear texel by a
        // linear `base_color` and lights in linear, exactly as it did before
        // there was a texture. A normal texel is a *number* and nothing decodes
        // it. See `PageKind::format`, and the lighting plan's rung 2
        // (`docs/rendering.md`).
        //
        // Every layer's length against its kind's extent was settled by
        // `check_scene` above, before this device object existed.
        //
        // **Every layer goes up with its mip chain**, built here on the host by
        // [`crate::mip`] — the filtering rung. The chain is what a trilinear
        // sampler needs to stop shimmering on a minified surface, and it is
        // built at upload rather than by a compute pass because the page's
        // format is what decodes it and a host chain is the same bytes on every
        // backend.
        //
        // **A kind with no layers takes one texel.** `upload_texture_mip_layers`
        // refuses a zero-layer image and every bind group has to fill both page
        // bindings, so a page nothing names is created 1×1 in its own format
        // holding [`PAGE_PLACEHOLDER_TEXEL`] — which the shader never reads,
        // and which is magenta so that a frame says so if it ever does.
        //
        // The upload itself is [`upload_page`], shared with
        // [`ForwardRenderer::replace_page`] so a page reloaded under a running
        // renderer is built exactly as this one was. A layer's chain is host
        // work proportional to its texels, so a page of many large layers is
        // serviced one layer at a time.
        let mut pages: [Option<UploadedTexture>; PageKind::ALL.len()] = [None; PageKind::ALL.len()];
        let mut page_extents = [(1, 1); PageKind::ALL.len()];
        let mut page_layers = [0; PageKind::ALL.len()];
        for kind in PageKind::ALL {
            let layers = scene.page.layers(kind);
            let (page, extent) = upload_page(
                device,
                queue,
                kind,
                scene.page.extent(kind),
                layers,
                service,
            )?;
            rollback.textures.push(page);
            page_extents[kind.index()] = (extent, extent);
            page_layers[kind.index()] = layers.len();
            pages[kind.index()] = Some(page);
            service();
        }
        let [
            Some(base_color_page),
            Some(normal_page),
            Some(mro_page),
            Some(emissive_page),
        ] = pages
        else {
            unreachable!("the loop above fills a slot for every PageKind::ALL entry");
        };

        // The page's sampler at the device's default — see `create_page_sampler`
        // for what it filters, and `set_anisotropy` for how a caller moves it.
        let anisotropy = Self::anisotropy_for(&device.caps());
        let base_color_sampler = Self::create_page_sampler(device, anisotropy)?;
        rollback.samplers.push(base_color_sampler);
        // What every slot's groups are built naming, and what each moves off
        // only at its own frame — see `ForwardRenderer::adopt_pages`.
        let page_bindings = PageBindings {
            sampler: base_color_sampler,
            views: [
                base_color_page.view,
                normal_page.view,
                mro_page.view,
                emissive_page.view,
            ],
        };

        Ok(ScenePages {
            base_color: base_color_page,
            normal: normal_page,
            mro: mro_page,
            emissive: emissive_page,
            extents: page_extents,
            layers: page_layers,
            anisotropy,
            sampler: base_color_sampler,
            bindings: page_bindings,
        })
    }

    /// Creates the probe table, fills it from the description and builds its
    /// updater where the volume asks for one.
    fn build_probe_table(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Vec<BufferHandle>, HalError> {
        let device = env.device;
        let queue = env.queue;
        let scene = env.scene;

        // The irradiance grid: the table is created here once, and
        // `crate::probe_gather`'s compute pass rewrites its rows every frame —
        // see [`crate::probe`]. **Created even for a description with no probes**, because
        // every group of this layout has to fill [`bindings::PROBE_TABLE_BINDING`] and the
        // honest filler for "no probes were authored" is the zeroed row the
        // shader's clamp lands on.
        let probe_table = ProbeTable::new(
            device,
            queue,
            &ProbeTableDesc {
                label: Some("forward"),
                capacity: scene.capacities.probes,
                frames: FRAMES_IN_FLIGHT,
            },
        )?;
        // Into the rollback before it is filled, so a copy that fails releases
        // the buffers rather than leaking them.
        rollback.probes = Some(probe_table);
        let probe_table = rollback.probes.as_ref().expect("just stored");
        probe_table.fill(device, queue, &scene.probes.probes)?;
        // Read out here, like the instance ring's below and for the same
        // reason: the handles are `Copy`, and the loop that builds the bind
        // groups mutates the rollback the table now lives in.
        let probe_buffers: Vec<BufferHandle> = (0..FRAMES_IN_FLIGHT)
            .map(|frame| probe_table.buffer(frame))
            .collect();
        // The irradiance probes' updater, built **only** for a
        // description that asked for it. A volume left at
        // [`ProbeUpdate::Authored`] gets no pipeline, no buffers and no pass, so
        // the default really is the frame every scene drew before this landed.
        let probe_gather = match scene.probes.update {
            ProbeUpdate::Authored => None,
            ProbeUpdate::EveryFrame => Some(ProbeGather::new(
                device,
                &ProbeGatherDesc {
                    label: Some("forward probes"),
                    volume: scene.probes.volume,
                    probes: &probe_buffers,
                },
            )?),
        };
        rollback.probe_gather = probe_gather;
        service();

        Ok(probe_buffers)
    }

    /// Creates the instance ring every generator and pass culls from.
    fn build_instances(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
    ) -> Result<Vec<BufferHandle>, HalError> {
        let device = env.device;
        let scene = env.scene;

        // **Empty.** Every object in the scene arrives through
        // [`ForwardRenderer::add_instance`], including the demo scene's cube: a
        // renderer that inserted one of its description's meshes here would put
        // an object in a caller's frame that the caller never asked for.
        let instances = InstancePool::new(
            device,
            &InstancePoolDesc {
                label: Some("forward instances"),
                capacity: scene.capacities.instances,
                frames_in_flight: FRAMES_IN_FLIGHT,
            },
        )?;
        // Same handle-then-hand-over dance as the geometry pool above: the
        // buffers are `Copy` and are read out before the pool becomes the
        // rollback's, which it must be before the first `?` below — after which
        // nothing needs the pool again until `begin_frame`.
        let instance_buffers: Vec<BufferHandle> = instances.buffers().to_vec();
        rollback.instances = Some(instances);

        Ok(instance_buffers)
    }

    /// Creates the scene tables that depend on the description's order and rows.
    pub(super) fn build_scene_tables(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<SceneTables, HalError> {
        let device = env.device;
        let scene = env.scene;
        let geometry = Self::build_scene_geometry(env, rollback, service)?;
        let pages = Self::build_scene_pages(env, rollback, service)?;

        // The material table, before the instances: an instance is written with
        // the material id it carries, so the row has to exist to be named.
        let (materials, material_ids) = Self::build_materials(device, scene)?;
        let material_buffer = materials.buffer();
        rollback.materials = Some(materials);

        let probe_buffers = Self::build_probe_table(env, rollback, service)?;
        let instance_buffers = Self::build_instances(env, rollback)?;
        Ok(SceneTables {
            residents: geometry.residents,
            mesh_ids: geometry.mesh_ids,
            skinnable_meshes: geometry.skinnable_meshes,
            probe_occluders: geometry.probe_occluders,
            vertices: geometry.vertices,
            mesh_table: geometry.mesh_table,
            pages,
            material_ids,
            material_buffer,
            probe_buffers,
            instance_buffers,
        })
    }
}

/// The geometry pool's handles and the description's resident-mesh mapping.
struct SceneGeometry {
    residents: Vec<ResidentMesh>,
    mesh_ids: Vec<u32>,
    probe_occluders: crate::probe_visibility::Occluders,
    skinnable_meshes: Vec<Option<MeshHandle>>,
    vertices: BufferHandle,
    mesh_table: BufferHandle,
}

/// The four material pages, their sampler and the bindings that name them.
pub(super) struct ScenePages {
    pub(super) base_color: UploadedTexture,
    pub(super) normal: UploadedTexture,
    pub(super) mro: UploadedTexture,
    pub(super) emissive: UploadedTexture,
    pub(super) extents: [(u32, u32); PageKind::ALL.len()],
    pub(super) layers: [usize; PageKind::ALL.len()],
    pub(super) anisotropy: f32,
    pub(super) sampler: SamplerHandle,
    pub(super) bindings: PageBindings,
}

/// Every scene table the renderer owns, built before the first pipeline.
pub(super) struct SceneTables {
    pub(super) residents: Vec<ResidentMesh>,
    pub(super) mesh_ids: Vec<u32>,
    pub(super) skinnable_meshes: Vec<Option<MeshHandle>>,
    pub(super) probe_occluders: crate::probe_visibility::Occluders,
    pub(super) vertices: BufferHandle,
    pub(super) mesh_table: BufferHandle,
    pub(super) pages: ScenePages,
    pub(super) material_ids: Vec<u32>,
    pub(super) material_buffer: BufferHandle,
    pub(super) probe_buffers: Vec<BufferHandle>,
    pub(super) instance_buffers: Vec<BufferHandle>,
}
