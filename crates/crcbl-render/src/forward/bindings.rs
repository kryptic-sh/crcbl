//! The mesh layout's binding slots and the bind groups that fill them.

use super::*;

// Mesh-only resources follow the complete common fragment binding range.
// Metal assigns dense native indices by resource-table order, so inserting a
// mesh-only buffer before lights/probes would shift the layout away from the
// independently compiled fragment stage. Sparse logical bindings cost no slots.
pub(super) const CLUSTERS_BINDING: u32 = 32;
pub(super) const CLUSTER_VERTICES_BINDING: u32 = 33;
pub(super) const CLUSTER_CORNERS_BINDING: u32 = 34;
pub(super) const CLUSTER_DRAW_ARGS_BINDING: u32 = 35;
pub(super) const CLUSTER_CULL_BINDING: u32 = 36;
pub(super) const CLUSTER_CULL_STATS_BINDING: u32 = 37;
pub(super) const CLUSTER_SELECT_BINDING: u32 = 38;
pub(super) const CLUSTER_SELECTION_BINDING: u32 = 39;
pub(super) const CLUSTER_GROUP_STATE_BINDING: u32 = 40;

/// The shared fragment shader's shadow atlas slot. Historical logical gaps
/// remain reserved so the raster shader bindings stay unchanged.
pub(super) const SHADOW_ATLAS_BINDING: u32 = 15;

/// The bind-group slot the shadow atlas's **comparison** sampler is bound to.
pub(super) const SHADOW_SAMPLER_BINDING: u32 = 16;

/// The bind-group slot the base-colour page is bound to.
///
/// Named because [`ForwardRenderer::replace_page`] rewrites it in every group
/// of the mesh layout, as it does each page's binding — see
/// `pages::page_binding`.
pub(super) const BASE_COLOR_PAGE_BINDING: u32 = 7;

/// The bind-group slot the base-colour page's sampler is bound to.
///
/// Named because it is an entry [`ForwardRenderer::set_anisotropy`] rewrites
/// in every group of the mesh layout: a sampler is a resource a group holds by
/// handle, so a new sampler is a new group, and the rebuild finds the entry by
/// this number.
pub(super) const PAGE_SAMPLER_BINDING: u32 = 8;

/// The shared fragment shader's light list. Both shader modules declare it
/// before mesh-only buffers so native buffer index 7 is common to both stages.
pub(super) const LIGHT_LIST_BINDING: u32 = 20;

/// The bind-group slot the froxel grid is read through.
pub(super) const LIGHT_GRID_BINDING: u32 = 21;

/// The fragment shader's screen-space occlusion texture. Mesh-only additions
/// are buffers, so this resource does not shift their native argument table.
pub(super) const AMBIENT_OCCLUSION_BINDING: u32 = 22;

/// The shared irradiance probe table, native buffer 9 in both shader modules.
/// `mesh_cluster.slang` mirrors it before its own buffers to preserve the prefix.
pub(super) const PROBE_TABLE_BINDING: u32 = 23;

/// The mesh path's packed `DrawGen` table, read for the screen-error heatmap.
/// Its logical binding stays 24; after the shared fragment buffer prefix it is
/// native buffer 10. The raster path does not declare this storage buffer.
pub(super) const LEVEL_GROUP_TABLE_BINDING: u32 = 24;

/// The bind-group slot the split-sum `DFG` table is fetched through — how much
/// of the light arriving at a GGX lobe that lobe hands back.
///
/// No mirror is needed in `mesh_cluster.slang`: that module adds only buffers
/// after the shared prefix. The fragment shader's `specular_dfg` remains at
/// native texture 3, following `ambient_occlusion` at texture 2.
///
/// **An image rather than a storage buffer, and that is forced.** The table is
/// 4096 pairs and a buffer would carry it exactly; but the raster path's layout
/// is at the WebGPU storage-buffer ceiling in its *vertex* stage, and Slang's
/// Metal backend materialises every global into every entry point — so a row
/// bound to the fragment stage alone would be a global the vertex stage names
/// and nothing fills. See [`crcbl_hal::check_portable_storage_buffers`] and
/// binding 7's `geometry` visibility.
pub(super) const SPECULAR_DFG_BINDING: u32 = 25;

/// The bind-group slot the normal page is sampled through.
///
/// **Appended past [`SPECULAR_DFG_BINDING`], never inserted**, for
/// [`PROBE_TABLE_BINDING`]'s reason exactly: `crcbl-mtl` gives a resource the
/// next index in its Metal argument table by counting the same-table entries of
/// this layout, and Slang numbers a stage's arguments by declaration order, so
/// the two agree only while both ascend. No mirror is needed in
/// `mesh_cluster.slang`, which adds only buffers after the shared prefix.
///
/// **No sampler of its own.** The page is read through
/// [`PAGE_SAMPLER_BINDING`]'s sampler, the same trilinear anisotropic one the
/// base-colour page uses, because it is sampled at the same UV over an image of
/// the same extent. A second sampler would be a second layout entry, a second
/// index in Metal's sampler argument table, and a second thing
/// [`ForwardRenderer::set_anisotropy`] has to rebuild — for a filter that would
/// be identical.
pub(super) const NORMAL_PAGE_BINDING: u32 = 26;

/// The bind-group slot the lighting plan's rung 5 (`docs/rendering.md`) reads
/// its linearly transformed cosine table through.
///
/// **Appended past [`NORMAL_PAGE_BINDING`], never inserted**, for that
/// constant's reason exactly: `crcbl-mtl` gives a resource the next index in its
/// Metal argument table by counting the same-table entries of this layout, and
/// Slang numbers a stage's arguments by declaration order, so the two agree only
/// while both ascend. `mesh_cluster.slang` adds only buffers after this texture, so it
/// needs no mirror there and no index anything already owns moves.
///
/// **No sampler**, like the table two rows below it: four `Load`s and a bilinear
/// blend written out in the shader, because a hardware filter's weights are
/// fixed-function arithmetic four rasterisers compute independently and these
/// goldens are compared across all four.
pub(super) const LTC_TABLE_BINDING: u32 = 27;

/// The bind-group slot the contact-shadow channel is read through.
///
/// **Appended past [`LTC_TABLE_BINDING`], never inserted**, for that constant's
/// reason exactly: `crcbl-mtl` gives a resource the next index in its Metal
/// argument table by counting the same-table entries of this layout, and Slang
/// numbers a stage's arguments by declaration order, so the two agree only while
/// both ascend. `mesh_cluster.slang` adds only buffers after this texture, so it needs
/// no mirror there and no index anything already owns moves.
///
/// **No sampler**, like the occlusion channel: `mesh.slang`'s `contact_at` is a
/// clamped `Load` at `SV_Position.xy`, and the channel is exactly the size of
/// the frame on every pass that computed one.
pub(super) const CONTACT_SHADOW_BINDING: u32 = 28;

/// The bind-group slot the irradiance probes' per-probe
/// visibility maps are read through: one `Rg32Float` layer per probe.
///
/// **Appended past [`CONTACT_SHADOW_BINDING`], never inserted**, for that
/// constant's reason exactly: `crcbl-mtl` gives a resource the next index in its
/// Metal argument table by counting the same-table entries of this layout, and
/// Slang numbers a stage's arguments by declaration order, so the two agree only
/// while both ascend. `mesh_cluster.slang` adds only buffers after this texture, so it
/// needs no mirror there and no index anything already owns moves —
/// `msl/mesh.metal` puts it at `texture(7)`, the next free index of that table.
///
/// **A texture rather than a storage buffer, and that is forced**: the raster
/// path's vertex stage is already at every storage buffer a WebGPU device
/// guarantees, which is the same reason [`SPECULAR_DFG_BINDING`] is an image.
///
/// **No sampler**, like the occlusion channel and both cooked tables:
/// `mesh.slang`'s `probe_moments` is four clamped `Load`s and a blend written
/// out, because a hardware filter's weights are fixed-function arithmetic four
/// rasterisers compute independently — and because `Rg32Float` is not a
/// filterable format on WebGPU without an optional feature.
pub(super) const PROBE_VISIBILITY_BINDING: u32 = 29;

/// The bind-group slot the packed **metallic-roughness-occlusion** page is
/// sampled through.
///
/// **Appended past [`PROBE_VISIBILITY_BINDING`], never inserted**, for
/// [`NORMAL_PAGE_BINDING`]'s reason exactly: `crcbl-mtl` gives a resource the
/// next index in its Metal argument table by counting the same-table entries of
/// this layout, and Slang numbers a stage's arguments by declaration order, so
/// the two agree only while both ascend. No mirror is needed in
/// `mesh_cluster.slang`, which adds only buffers after the shared prefix.
///
/// **No sampler of its own**, for [`NORMAL_PAGE_BINDING`]'s reason: the page is
/// read at the same UV over an image of the same shape as the base-colour one,
/// so it goes through [`PAGE_SAMPLER_BINDING`]'s sampler and adds no entry to
/// Metal's sampler argument table.
pub(super) const MRO_PAGE_BINDING: u32 = 30;

/// The bind-group slot the **emissive** page is sampled through.
///
/// **Appended past [`MRO_PAGE_BINDING`], never inserted**, for that constant's
/// reason exactly, and it shares [`PAGE_SAMPLER_BINDING`]'s sampler on the same
/// terms. `mesh_cluster.slang` adds only buffers after these textures, so it needs no
/// mirror there and no index anything already owns moves.
pub(super) const EMISSIVE_PAGE_BINDING: u32 = 31;

/// What every bind group of the mesh layout names identically.
///
/// Split from [`MeshGroup`] rather than folded into it because the split *is*
/// the claim: a resource here cannot differ between the colour pass's group and
/// a cascade's, and one there must be looked at.
pub(super) struct SharedBindings<'a> {
    pub(super) vertices: BufferHandle,
    pub(super) draw_constants: BufferHandle,
    pub(super) mesh_table: BufferHandle,
    pub(super) materials: BufferHandle,
    /// Bindings [`BASE_COLOR_PAGE_BINDING`], [`NORMAL_PAGE_BINDING`],
    /// [`MRO_PAGE_BINDING`] and [`EMISSIVE_PAGE_BINDING`] — the four material
    /// pages, every one read through the sampler at [`PAGE_SAMPLER_BINDING`]
    /// beside them — as this frame slot names them, which is what
    /// [`ForwardRenderer::adopt_pages`] moves one slot at a time.
    pub(super) pages: PageBindings,
    /// `Some` on [`GeometryPath::MeshShader`] and on no other path, which is
    /// what decides whether the mesh-only bindings exist at all.
    pub(super) clusters: Option<&'a ClusterPool>,
    pub(super) shadow_sampler: SamplerHandle,
    /// Bindings [`LIGHT_LIST_BINDING`] and [`LIGHT_GRID_BINDING`], this frame's
    /// slots of the light ring.
    ///
    /// Shared rather than per-group, unlike the instance array beside them, and
    /// that is the claim: **a cascade shades nothing**, so it reads the same
    /// list and the same grid the colour pass does — the depth-only pipeline
    /// simply never looks. Two buffers per pass would be two clustering
    /// dispatches for one camera.
    pub(super) lights: BufferHandle,
    pub(super) light_grid: BufferHandle,
    /// Binding [`PROBE_TABLE_BINDING`], **this frame's slot** of the irradiance
    /// grid's ring.
    ///
    /// Shared across the *groups of one frame* rather than across frames, which
    /// is the light list's arrangement exactly: a cascade shades nothing, so it
    /// reads the same rows the colour pass does and the depth-only pipeline
    /// simply never looks. What it is not is shared across the ring — see
    /// [`crate::probe`] for why the table is per-frame at all.
    pub(super) probes: BufferHandle,
    /// Binding [`LEVEL_GROUP_TABLE_BINDING`], `DrawGen`'s packed table buffer.
    ///
    /// Shared rather than per-group for the probe grid's reason exactly: the
    /// regions are written when a mesh becomes resident and never per frame, so
    /// a cascade and the colour pass read the same words. What varies between
    /// them is the *budget* the mesh stage projects against, and that rides in
    /// each pass's own frame block.
    pub(super) tables: BufferHandle,
    /// Binding [`SPECULAR_DFG_BINDING`], the split-sum `DFG` pair — see
    /// [`ForwardRenderer::specular_dfg`].
    ///
    /// Shared rather than per-group for the probe grid's reason and more
    /// strongly: it is cooked into the binary, uploaded once at build and
    /// identical for every view this engine will ever draw. A cascade names it
    /// and never looks.
    pub(super) specular_dfg: ImageViewHandle,
    /// Binding [`LTC_TABLE_BINDING`], the area lights' fit — see
    /// [`ForwardRenderer::ltc_table`]. Shared for the table above it's reason.
    pub(super) ltc_table: ImageViewHandle,
}

/// The half of a mesh-layout bind group that differs between the colour pass and
/// each shadow cascade.
///
/// One description for both, so the two cannot drift: a cascade's group is the
/// colour pass's with six resources swapped, and swapping the wrong five of them
/// is a shadow map rendered from the camera — which looks like a shadow map.
pub(super) struct MeshGroup {
    /// Binding 0. The colour pass's frame block, or a cascade's copy whose
    /// `view_proj` is that cascade's matrix.
    pub(super) uniforms: BufferHandle,
    /// Binding 2. This frame's slot of the instance ring.
    pub(super) instances: BufferHandle,
    /// Binding 5. Whose survivors this group draws.
    pub(super) runs: BufferHandle,
    /// Binding 12, on the mesh path: the same survivors' indirect arguments,
    /// read as data.
    pub(super) args: BufferHandle,
    /// Binding 13, where there is an amplification stage: the frustum it culls
    /// clusters against.
    pub(super) cull_params: BufferHandle,
    /// Binding 14, likewise: what it counts survivors into.
    pub(super) cull_stats: BufferHandle,
    /// Binding 18, likewise: the cut the descent chose, one word per resident
    /// cluster. `None` exactly where there is no amplification stage, which is
    /// where the layout has no CLUSTER_SELECTION_BINDING either.
    ///
    /// **A buffer per pass**, not one shared: the colour pass is recorded last,
    /// so a cascade writing the camera's would leave nothing of its own to read.
    /// See [`ShadowState::shadow_selection`].
    pub(super) cluster_selection: Option<BufferHandle>,
    /// Binding 19, likewise: the LOD hysteresis state, which the draw-argument
    /// pass wrote this frame and this one only reads.
    ///
    /// **A buffer per pass** as well, because the colour pass and a cascade
    /// judge the same groups under different budgets — see
    /// [`shadow_pass::TileBuffers::group_state`].
    pub(super) group_state: Option<BufferHandle>,
    /// Binding [`SHADOW_ATLAS_BINDING`]. The atlas for the pass that reads it,
    /// and the placeholder for the pass that writes it — see
    /// [`ShadowState::shadow_placeholder`], which is where that is argued.
    pub(super) shadow_map: ImageViewHandle,
    /// Binding [`AMBIENT_OCCLUSION_BINDING`]. The blurred occlusion channel for
    /// a forward pass that computed one, and the white placeholder everywhere
    /// else — see [`ForwardRenderer::ambient_occlusion_placeholder`].
    ///
    /// **Every group built at `build` names the placeholder**, including the
    /// camera's: the occlusion image may be a graph transient whose view exists
    /// only at execute time, so the camera's group is rebuilt against whatever
    /// the frame bound inside the forward pass and cached — the shape
    /// [`View::tonemap_groups`] already has.
    pub(super) ambient_occlusion: ImageViewHandle,
    /// Binding [`CONTACT_SHADOW_BINDING`]. The contact-shadow channel for a
    /// forward pass that marched one, and the white placeholder everywhere else
    /// — see [`ForwardRenderer::contact_shadow_placeholder`].
    ///
    /// [`MeshGroup::ambient_occlusion`]'s terms exactly, including that every
    /// group built at `build` names the placeholder.
    pub(super) contact_shadow: ImageViewHandle,
    /// Binding [`PROBE_VISIBILITY_BINDING`]. The captured per-probe visibility
    /// maps for the camera's pass, and the one-texel placeholder everywhere
    /// else — see [`ForwardRenderer::probe_visibility_placeholder`].
    ///
    /// [`MeshGroup::ambient_occlusion`]'s terms, with one difference: the image
    /// is not a graph transient but an ordinary uploaded texture, so what makes
    /// this a per-frame swap is the console switch and whether a capture has
    /// happened yet — neither of which is known at `build`.
    pub(super) probe_visibility: ImageViewHandle,
}

impl MeshGroup {
    pub(super) fn entries(&self, shared: &SharedBindings<'_>) -> Vec<BindGroupEntry> {
        let mut entries = vec![
            BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::whole_buffer(self.uniforms),
            },
            BindGroupEntry {
                binding: 1,
                array_index: 0,
                resource: BindingResource::whole_buffer(shared.vertices),
            },
            BindGroupEntry {
                binding: 2,
                array_index: 0,
                // **This frame's slot of the instance ring, not a shared
                // buffer.** Binding one buffer here for every group would undo
                // the ring and reintroduce the cross-submission
                // read-after-write hazard it exists to prevent.
                resource: BindingResource::whole_buffer(self.instances),
            },
            BindGroupEntry {
                binding: 3,
                array_index: 0,
                // **One block, not the whole buffer.** The binding is dynamic,
                // so the bind's offset is added on top of this one and both
                // Vulkan and WebGPU require `offset + dynamic + size` to stay
                // inside the buffer — bound whole, the very first non-zero
                // dynamic offset would be out of range.
                resource: BindingResource::Buffer {
                    buffer: shared.draw_constants,
                    offset: 0,
                    size: DRAW_CONSTANTS_BLOCK_BYTES,
                },
            },
            BindGroupEntry {
                binding: 4,
                array_index: 0,
                // The same table in every group, unlike the instance array
                // above it: the pool writes an entry when a mesh is uploaded or
                // freed, neither of which happens between frames here.
                resource: BindingResource::whole_buffer(shared.mesh_table),
            },
            BindGroupEntry {
                binding: 5,
                array_index: 0,
                // Whose cull this group draws from. This is the binding a
                // cascade's group differs in most consequentially: it is what
                // makes the shadow pass draw what the *light* can see rather
                // than what the camera can.
                resource: BindingResource::whole_buffer(self.runs),
            },
            BindGroupEntry {
                binding: 6,
                array_index: 0,
                resource: BindingResource::whole_buffer(shared.materials),
            },
            BindGroupEntry {
                binding: BASE_COLOR_PAGE_BINDING,
                array_index: 0,
                // **One entry, `array_index: 0`**, because the page is one
                // image and the layer is chosen in the shader. A bindless array
                // would be one entry per texture at ascending array indices,
                // which is the write path `BindGroupEntry`'s own docs describe
                // and the one this pass does not take.
                resource: BindingResource::ImageView(
                    shared.pages.views[PageKind::BaseColor.index()],
                ),
            },
            BindGroupEntry {
                binding: PAGE_SAMPLER_BINDING,
                array_index: 0,
                resource: BindingResource::Sampler(shared.pages.sampler),
            },
        ];
        if let Some(clusters) = shared.clusters {
            entries.extend([
                BindGroupEntry {
                    binding: CLUSTERS_BINDING,
                    array_index: 0,
                    // The same three buffers in every group, on the mesh table's
                    // terms: clusters are written when the pool is built and
                    // never again.
                    resource: BindingResource::whole_buffer(clusters.clusters()),
                },
                BindGroupEntry {
                    binding: CLUSTER_VERTICES_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(clusters.vertices()),
                },
                BindGroupEntry {
                    binding: CLUSTER_CORNERS_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(clusters.corners()),
                },
                BindGroupEntry {
                    binding: CLUSTER_DRAW_ARGS_BINDING,
                    array_index: 0,
                    // **Arguments read as data.** The mesh path records no
                    // indirect draw at all; what it wants out of this buffer is
                    // the one word only the GPU knows — how many instances
                    // survived into each bucket.
                    resource: BindingResource::whole_buffer(self.args),
                },
            ]);
        }
        // Both mesh entry points retain these native buffer arguments even
        // when no amplification stage reads them.
        if shared.clusters.is_some() {
            entries.extend([
                BindGroupEntry {
                    binding: CLUSTER_CULL_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(self.cull_params),
                },
                BindGroupEntry {
                    binding: CLUSTER_CULL_STATS_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(self.cull_stats),
                },
            ]);
        }
        entries.push(BindGroupEntry {
            binding: SHADOW_ATLAS_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.shadow_map),
        });
        entries.push(BindGroupEntry {
            binding: SHADOW_SAMPLER_BINDING,
            array_index: 0,
            resource: BindingResource::Sampler(shared.shadow_sampler),
        });
        // Mesh-only buffers are sorted after the common fragment prefix below.
        if let Some(clusters) = shared.clusters {
            entries.push(BindGroupEntry {
                binding: CLUSTER_SELECT_BINDING,
                array_index: 0,
                // Bound with the geometry rather than with the cull, because
                // `vertex_base` *is* geometry: it is which level of a DAG a
                // cluster's vertices live in, and both mesh entry points resolve
                // a vertex through it.
                resource: BindingResource::whole_buffer(clusters.selection()),
            });
        }
        if let Some(selection) = self.cluster_selection {
            entries.push(BindGroupEntry {
                binding: CLUSTER_SELECTION_BINDING,
                array_index: 0,
                resource: BindingResource::whole_buffer(selection),
            });
        }
        if let Some(state) = self.group_state {
            entries.push(BindGroupEntry {
                binding: CLUSTER_GROUP_STATE_BINDING,
                array_index: 0,
                resource: BindingResource::whole_buffer(state),
            });
        }
        // The light list and grid, on every path and in every group — see the
        // layout, which has no configuration that omits them either.
        entries.push(BindGroupEntry {
            binding: LIGHT_LIST_BINDING,
            array_index: 0,
            resource: BindingResource::whole_buffer(shared.lights),
        });
        entries.push(BindGroupEntry {
            binding: LIGHT_GRID_BINDING,
            array_index: 0,
            resource: BindingResource::whole_buffer(shared.light_grid),
        });
        // Shared fragment textures and probes retain their raster bindings.
        entries.push(BindGroupEntry {
            binding: AMBIENT_OCCLUSION_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.ambient_occlusion),
        });
        // And the irradiance grid past it — see [`PROBE_TABLE_BINDING`].
        entries.push(BindGroupEntry {
            binding: PROBE_TABLE_BINDING,
            array_index: 0,
            resource: BindingResource::whole_buffer(shared.probes),
        });
        // Group records are present on both mesh paths, matching the layout.
        if shared.clusters.is_some() {
            entries.push(BindGroupEntry {
                binding: LEVEL_GROUP_TABLE_BINDING,
                array_index: 0,
                resource: BindingResource::whole_buffer(shared.tables),
            });
        }
        // The DFG texture is read by the fragment stage of every path.
        entries.push(BindGroupEntry {
            binding: SPECULAR_DFG_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.specular_dfg),
        });
        // And the normal page above that, on the same ascending terms — see
        // [`NORMAL_PAGE_BINDING`]. Unconditional and `array_index: 0` for
        // binding 7's reason: one image, and the layer is chosen in the shader.
        entries.push(BindGroupEntry {
            binding: NORMAL_PAGE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.pages.views[PageKind::Normal.index()]),
        });
        // And the area lights' table above that, on the same ascending terms —
        // see [`LTC_TABLE_BINDING`].
        entries.push(BindGroupEntry {
            binding: LTC_TABLE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.ltc_table),
        });
        // And the contact-shadow channel above that, last of the set and on the
        // same ascending terms — see [`CONTACT_SHADOW_BINDING`].
        entries.push(BindGroupEntry {
            binding: CONTACT_SHADOW_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.contact_shadow),
        });
        // And the probe visibility maps above that, on the same ascending terms
        // — see [`PROBE_VISIBILITY_BINDING`].
        entries.push(BindGroupEntry {
            binding: PROBE_VISIBILITY_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.probe_visibility),
        });
        // And the other two material pages above that, last of the set and on
        // the same ascending terms — see [`MRO_PAGE_BINDING`] and
        // [`EMISSIVE_PAGE_BINDING`]. Unconditional and `array_index: 0` for the
        // normal page's reason: one image apiece, and the layer is chosen in
        // the shader.
        entries.push(BindGroupEntry {
            binding: MRO_PAGE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(
                shared.pages.views[PageKind::MetallicRoughnessOcclusion.index()],
            ),
        });
        entries.push(BindGroupEntry {
            binding: EMISSIVE_PAGE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.pages.views[PageKind::Emissive.index()]),
        });
        entries.sort_by_key(|entry| entry.binding);
        entries
    }
}

impl ForwardRenderer {
    /// Creates the mesh bind group layout the scene and every view build against.
    pub(super) fn build_mesh_layout(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        let device = env.device;
        let emit = env.emit;
        let culls_clusters = env.culls_clusters;

        // --- the mesh pass ---
        //
        // No `BindingFlags` anywhere: this layout is legal on **both** tiers,
        // because a lit mesh is not a Tier A feature. The bindless shape — a
        // trailing `VARIABLE_COUNT | PARTIALLY_BOUND | UPDATE_AFTER_BIND`
        // texture array — is not built; `docs/rendering.md` says why.
        // **Which stage pulls the geometry**, and the only thing the two shapes
        // of this layout disagree about for bindings 0 to 8. `ShaderStages::MESH`
        // is outside `GRAPHICS` and `ALL`, so it is named rather than implied,
        // and every backend refuses a layout carrying it on a device without
        // `Features::MESH_SHADER` — which is exactly the device that never
        // reaches this arm.
        //
        // **`TASK` joins it when there is an amplification stage**, and the
        // union is deliberately over every binding rather than the eight
        // `taskMain` actually reads. Slang's Metal backend materialises every
        // global in every entry point of a module — the argument bindings 6 to
        // 8 already carry — so a layout that named only the task stage's own
        // reads would be a layout `msl/mesh_cluster.metal` disagrees with, on a
        // runner this team cannot debug on.
        let geometry = match (emit.is_mesh(), culls_clusters) {
            (true, true) => ShaderStages::MESH.union(ShaderStages::TASK),
            (true, false) => ShaderStages::MESH,
            (false, _) => ShaderStages::VERTEX,
        };

        let mesh_entries = Self::mesh_layout_entries(geometry, emit);

        let mesh_desc = BindGroupLayoutDesc {
            label: Some(MESH_LAYOUT_LABEL),
            entries: &mesh_entries,
        };
        // **This layout is at the guaranteed limit with no headroom on the
        // raster path, in both raster stages**: the vertex stage takes every
        // storage buffer a WebGPU device promises, and since bindings 1 to 5
        // gained FRAGMENT visibility for Metal's debug layer the fragment stage
        // takes the same number. A ninth in either is a renderer that cannot be
        // built in a browser or on SwiftShader, so it fails here rather than at
        // somebody else's `createPipelineLayout` — see
        // [`crcbl_hal::check_portable_storage_buffers`], which also says why the
        // mesh path's extra reads are outside the count.
        // `Some("mesh")`, which is the *pipeline* layout's label, not
        // `mesh_desc.label` — the error text reads "pipeline layout {label}
        // binds …", so naming the bind group layout there sends the reader to
        // the wrong object.
        check_portable_storage_buffers(Some("mesh"), &[&mesh_desc])?;
        let mesh_layout = device.create_bind_group_layout(&mesh_desc)?;
        rollback.bind_group_layouts.push(mesh_layout);

        Ok(mesh_layout)
    }

    /// Every entry of the mesh layout, in binding order.
    fn mesh_layout_entries(geometry: ShaderStages, emit: EmitTail) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Self::mesh_common_layout_entries(geometry);
        mesh_entries.extend(Self::mesh_page_layout_entries(geometry));
        mesh_entries.extend(Self::mesh_cluster_buffer_layout_entries(geometry, emit));
        mesh_entries.extend(Self::mesh_shadow_layout_entries(geometry));
        mesh_entries.extend(Self::mesh_cluster_state_layout_entries(geometry, emit));
        mesh_entries.extend(Self::mesh_scene_layout_entries(geometry));
        mesh_entries.extend(Self::mesh_level_group_layout_entries(geometry, emit));
        mesh_entries.extend(Self::mesh_material_layout_entries(geometry));
        mesh_entries.sort_by_key(|entry| entry.binding);
        mesh_entries
    }

    /// Bindings every geometry path reads: the frame block, instance ring and
    /// shared tables through the material table.
    fn mesh_common_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        vec![
            BindGroupLayoutEntry {
                binding: 0,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 1,
                // **Both stages, and here it is the FRAGMENT half that needs
                // saying** — binding 6 and 7 are the mirror image, where the
                // fragment stage plainly reads the row and the vertex half is
                // the one Slang forces. Slang's Metal backend materialises
                // every module global into every entry point, so
                // `msl/mesh.metal`'s `fragmentMain` takes this buffer whether
                // its body dereferences it or not — and Metal's debug layer
                // answers a declared-but-unbound fragment argument with
                // `missing Buffer binding at index N`, once per draw. Vulkan,
                // D3D12 and WebGPU all accept a visibility wider than the
                // shader's reads, so naming FRAGMENT costs them nothing but the
                // entry itself.
                //
                // **It does not cost a redundant bind on Metal either**, and
                // that is what makes it safe rather than a trade: `crcbl-mtl`
                // consults `MTLPipelineOption::BindingInfo` reflection and
                // issues the fragment-stage bind only where `MTLBinding::isUsed`
                // says the compiled function kept the argument. This entry is
                // the permission; the reflection is the decision.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The shader says `StructuredBuffer`, not
                    // `RWStructuredBuffer`, so this is the truth rather than a
                    // hint — and it is what lets the graph merge read-after-read.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 2,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // `StructuredBuffer` again: the vertex stage reads its
                    // instance and writes nothing. The *host* writes this one
                    // every frame, which is a mapped write rather than a shader
                    // one and does not make it read-write here.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::INSTANCE_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 3,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // `dynamic: true`, and it is the whole mechanism: it is what
                // lets a draw say where its run of instances starts without
                // `draw_indexed`'s own base instance, which the module docs and
                // `mesh.slang`'s header explain the targets disagree about.
                // Same shape, for the same reason, as `crate::sprite_pass`'s.
                kind: BindingKind::UniformBuffer { dynamic: true },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 4,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The mesh table. `StructuredBuffer` again — the vertex
                    // stage looks its mesh up and writes nothing — and one
                    // buffer shared by every frame's group, because unlike the
                    // instance array nothing rewrites it between frames.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::MESH_ENTRY_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 5,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The per-bucket runs of surviving instances. Read-only
                    // here and written by the draw-argument pass, which is a
                    // different bind group and a different pass — the graph is
                    // what orders the two.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 6,
                // **Both stages, and the union is not belt-and-braces.** The
                // fragment stage is where `mesh.slang` now reads the table, so
                // it plainly needs it — a pipeline layout that leaves it out is
                // refused outright by wgpu and reported as
                // `VUID-VkGraphicsPipelineCreateInfo-layout-07988` by Vulkan.
                // The vertex half has to stay because Slang's Metal backend
                // materialises every global in every entry point: `vertexMain`
                // in `msl/mesh.metal` still takes `materials [[buffer(6)]]`
                // whether it reads it or not, so dropping VERTEX would break
                // Metal alone, on a runner this team cannot debug on.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The material table. One buffer in every frame's group,
                    // like the mesh table above and unlike the instance ring:
                    // a material is written when it is created, not per frame.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::MATERIAL_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The base-colour page and the sampler that reads it.
    fn mesh_page_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        vec![
            BindGroupLayoutEntry {
                binding: BASE_COLOR_PAGE_BINDING,
                // Both stages, for binding 6's reason exactly: the fragment
                // stage samples it, and Slang's Metal backend materialises
                // every global in every entry point — `vertexMain` in
                // `msl/mesh.metal` takes the texture whether it reads it or
                // not, so a layout without VERTEX would break Metal alone.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // **`D2Array`, and the layout is where wgpu wants to hear it.**
                // The other three backends read the dimension off the bound
                // view and never consult this; WebGPU compares the two at
                // pipeline creation and refuses the pair, which is what a
                // layout claiming `D2` over an array view got — "expects
                // dimension = D2, but given a view with dimension = D2Array".
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                // **`count: 1`, and this is the binding-model decision.** One
                // `D2Array` image whose *layers* the material rows index is
                // `BindingModel::ArrayPages`; an array of `count` descriptors
                // indexed per fragment would be `Bindless` and would need
                // `Features::DESCRIPTOR_INDEXING`, which `crcbl-mtl` withdraws.
                // So this layout is legal on every device, exactly as the six
                // buffers above are, and no `BindingFlags` appear anywhere in
                // this file yet.
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: PAGE_SAMPLER_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::Sampler { comparison: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The mesh-only cluster buffers and the cluster-cull pair.
    fn mesh_cluster_buffer_layout_entries(
        geometry: ShaderStages,
        emit: EmitTail,
    ) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Vec::with_capacity(6);

        if emit.is_mesh() {
            // The mesh path's four extra reads, and only on the path that has
            // them. Adding them unconditionally would make every device declare
            // four buffers `mesh.slang` does not name — and WebGPU, which
            // checks a bind group against its layout entry for entry, would
            // then need four buffers created for a path that never reads them.
            //
            // `read_only: true` on all four, which is the truth rather than a
            // hint: the mesh stage indexes them and writes nothing, and it is
            // what lets the graph merge read-after-read.
            //
            // Four different element types, so four strides, in binding order:
            // the clusters (`Meshlet`), the cluster vertex and corner pools
            // (`uint` each), and the per-cluster draw arguments
            // (`DrawIndexedArgs`, the indirect layout every API agrees on).
            let cluster_strides = [
                crcbl_shaders::meshlet::MESHLET_STRIDE as u32,
                size_of::<u32>() as u32,
                size_of::<u32>() as u32,
                crcbl_hal::indirect::DRAW_INDEXED_ARGS_BYTES as u32,
            ];
            mesh_entries.extend(
                (CLUSTERS_BINDING..=CLUSTER_DRAW_ARGS_BINDING)
                    .zip(cluster_strides)
                    .map(|(binding, stride)| {
                        BindGroupLayoutEntry {
                            binding,
                            // **Not the fragment stage.** These four are the geometry
                            // stage's alone, and `mesh_cluster.slang` has no fragment entry
                            // point of its own to materialise them into — its fragment
                            // stage is `mesh.slang`'s, which does not declare mesh-only
                            // buffers.
                            visibility: geometry,
                            kind: BindingKind::StorageBuffer {
                                read_only: true,
                                dynamic: false,
                                stride,
                            },
                            count: 1,
                            flags: BindingFlags::empty(),
                        }
                    }),
            );
        }
        // Both mesh entry points retain these declarations. Omitting unused
        // task buffers would shift later native buffer indices on the plain
        // mesh path, so the layout includes them on both paths.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_CULL_BINDING,
                visibility: geometry,
                // **The same block the instance cull reads**, not a copy: one
                // camera, one frustum, and no way for the two rejections to
                // disagree about which. `dynamic: false` because there is one
                // block per frame rather than one per bucket.
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            });
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_CULL_STATS_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // **The one writable binding this pass has.** The stage adds
                    // to a counter, so `read_only: false` is the truth rather
                    // than a hint, and it is what makes the graph order this
                    // write after the draw-argument pass's read of the same
                    // buffer.
                    read_only: false,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
    }

    /// The shadow atlas and its comparison sampler.
    fn mesh_shadow_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        // The shadow cascades, read by the fragment stage and declared last —
        // above `mesh_cluster.slang`'s range rather than inside it, for the
        // reason `SHADOW_ATLAS_BINDING` gives.
        //
        // Both carry `geometry` in their visibility beside `FRAGMENT`, for
        // binding 7's reason exactly: Slang's Metal backend materialises every
        // global into every entry point, and `msl/mesh.metal`'s `vertexMain`
        // takes `shadow_atlas [[texture(1)]]` and `shadow_sampler
        // [[sampler(1)]]` whether it reads them or not.
        vec![
            BindGroupLayoutEntry {
                binding: SHADOW_ATLAS_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    // **`Depth`, and this is the field the seam grew for this
                    // pass.** WebGPU will only bind a `D32Float` view through a
                    // depth sample type, and its shader side agrees — the WGSL
                    // artifact declares `texture_depth_2d`. The other three
                    // backends take the interpretation off the view's format and
                    // never read this.
                    sample_type: SampleType::Depth,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: SHADOW_SAMPLER_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // The sampler-side twin of the line above: `sampler_comparison` in
                // the WGSL, `SamplerComparisonState` in the HLSL, and a
                // `compareEnable` on the Vulkan sampler object. The layout has to
                // say so on WebGPU and cannot on the other three.
                kind: BindingKind::Sampler { comparison: true },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The mesh-only DAG selection state buffers.
    fn mesh_cluster_state_layout_entries(
        geometry: ShaderStages,
        emit: EmitTail,
    ) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Vec::with_capacity(3);

        // DAG geometry and selection state, in the mesh-only binding range.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_SELECT_BINDING,
                visibility: geometry,
                // Read-only and read by **both** mesh entry points, unlike the
                // pair below: a cluster's `vertex_base` is which level of a DAG
                // its geometry lives in, which an un-amplified stage needs just
                // as much as an amplified one.
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::cluster_select::CLUSTER_SELECT_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }
        // Both on the whole mesh path, for the two above's reason exactly: the
        // amplification stage is the only writer and the only reader, and the
        // Metal argument table counts entries rather than reading binding
        // numbers.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_SELECTION_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // The second writable binding: the amplification stage
                    // records the cut it chose, one word per resident cluster.
                    read_only: false,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_GROUP_STATE_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // The LOD hysteresis state, and read-only here: the
                    // draw-argument pass is its only writer, which is what lets
                    // a stage with one workgroup per cluster use a decision
                    // that has to survive a frame.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
    }

    /// The fragment-stage scene tables every geometry path reads.
    fn mesh_scene_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        // The shared fragment light list and froxel grid are bound on every
        // path and in every group, unlike the four
        // conditional ranges above: `mesh.slang`'s fragment stage reads them
        // whatever geometry produced the primitive, so there is no configuration
        // in which the layout can omit them.
        //
        // `geometry` joins `FRAGMENT` in the visibility for binding 7's reason
        // exactly: Slang's Metal backend materialises every global into every
        // entry point, so the vertex and mesh stages take these buffers whether
        // they read them or not.
        vec![
            BindGroupLayoutEntry {
                binding: LIGHT_LIST_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::light::LIGHT_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: LIGHT_GRID_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // **Read-only here**, and written by the clustering pass through
                    // a layout of its own. The graph is what orders the two.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The occlusion channel, last of the set — see
            // [`AMBIENT_OCCLUSION_BINDING`] on why last is structural rather
            // than tidy.
            //
            // `geometry` beside `FRAGMENT` for binding 7's reason exactly, and
            // `msl/mesh.metal` is the proof rather than the theory: its `vertexMain`
            // takes `ambient_occlusion [[texture(2)]]` whether it reads it or not.
            BindGroupLayoutEntry {
                binding: AMBIENT_OCCLUSION_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    // **`Float`, unlike the shadow atlas above.** This one is an
                    // ordinary `R8Unorm` colour image and the WGSL artifact declares
                    // `texture_2d<f32>` for it; `Depth` here would be a layout
                    // claiming a depth format the view does not have.
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The irradiance grid, past the occlusion channel — see
            // [`PROBE_TABLE_BINDING`] on why the list only ever grows at its top.
            //
            // `geometry` beside `FRAGMENT` for binding 7's reason exactly, and
            // `msl/mesh.metal` is again the proof rather than the theory: its
            // `vertexMain` takes `probes [[buffer(9)]]` whether it reads it or not.
            BindGroupLayoutEntry {
                binding: PROBE_TABLE_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // **Read-only, and it stays read-only when the updater lands.**
                    // The rows are device-local now — see [`crate::probe`], which is
                    // where that is argued — so the seam no longer forces this;
                    // what forces it is that the shading path does not write a
                    // probe and this layout has no headroom to pretend otherwise.
                    // The raster path is at the WebGPU per-stage storage-buffer
                    // ceiling already, which the check at the end of the layout
                    // holds it to, so `read_only: false` here would buy a write
                    // nothing performs at the price of a binding budget there is
                    // none of. The irradiance probes' gather is a
                    // compute pass with a layout of its own, and that is where the
                    // writable binding of these rows belongs.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::probe::PROBE_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The mesh-only DAG group-record table.
    fn mesh_level_group_layout_entries(
        geometry: ShaderStages,
        emit: EmitTail,
    ) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Vec::with_capacity(1);

        if emit.is_mesh() {
            // DAG group records follow the common buffer prefix; the
            // remaining mesh-only buffers are sorted after them below.
            //
            // **Conditional like the mesh-only bindings**, and not for tidiness:
            // the raster path's layout is at the WebGPU storage-buffer ceiling
            // already, so a row bound unconditionally would be a renderer that
            // cannot be built in a browser. The mesh path's own reads sit outside
            // that count because `ShaderStages::MESH` is not one of the three
            // stages it sums.
            mesh_entries.push(BindGroupLayoutEntry {
                binding: LEVEL_GROUP_TABLE_BINDING,
                // Only the geometry stage reads this table: the
                // heatmap's colour is chosen where the cluster is known, and
                // `mesh.slang`'s fragment stage — which is this pipeline's —
                // does not declare this buffer.
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // Read-only and read by **both** mesh entry points, like
                    // CLUSTER_SELECT_BINDING: an un-amplified stage draws through the same
                    // `emit_cluster`, so a row present for one and absent for the
                    // other is a descriptor read out of an empty slot.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
    }

    /// The lookup tables and channels the fragment stage samples.
    fn mesh_material_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        // The `DFG` table, above everything — see [`SPECULAR_DFG_BINDING`].
        //
        // `geometry` beside `FRAGMENT` for binding 7's reason exactly: Slang's
        // Metal backend materialises every global into every entry point, so
        // `msl/mesh.metal`'s `vertexMain` takes `specular_dfg [[texture(3)]]`
        // whether it reads it or not.
        let mut mesh_entries = vec![
            BindGroupLayoutEntry {
                binding: SPECULAR_DFG_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    // `Float`, as the occlusion channel above: an `Rgba8Unorm`
                    // colour image, declared `texture_2d<f32>` by the WGSL artifact.
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The normal page, above everything — see [`NORMAL_PAGE_BINDING`].
            //
            // `geometry` beside `FRAGMENT` for binding 7's reason exactly: Slang's
            // Metal backend materialises every global into every entry point, so
            // `msl/mesh.metal`'s `vertexMain` takes the page whether it samples it
            // or not. **A sampled image and not a storage buffer**, which costs this
            // layout nothing at the WebGPU ceiling checked below — that limit counts
            // storage buffers, and this row is a texture.
            BindGroupLayoutEntry {
                binding: NORMAL_PAGE_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    // `Float`: an `Rgba8Unorm` image, declared
                    // `texture_2d_array<f32>` by the WGSL artifact — the same
                    // sample type the sRGB base-colour page reports, since both
                    // decode to floats.
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The area lights' table, above the page — see [`LTC_TABLE_BINDING`].
            //
            // `geometry` beside `FRAGMENT` for the two rows above it's reason.
            // `Float` because `Rgba16Float` is a filterable sampled format on every
            // target this engine opens, and the WGSL artifact declares it
            // `texture_2d<f32>` — the shader only ever `Load`s it, but the layout
            // has to say what the module declared.
            BindGroupLayoutEntry {
                binding: LTC_TABLE_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The contact-shadow channel, last of the set — see
            // [`CONTACT_SHADOW_BINDING`] on why last is structural rather than
            // tidy.
            //
            // `geometry` beside `FRAGMENT` and `Float` for the occlusion channel's
            // reasons exactly: it is the same `R8Unorm` shape, and Slang's Metal
            // backend materialises every global into every entry point whether that
            // stage reads it or not.
            BindGroupLayoutEntry {
                binding: CONTACT_SHADOW_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The irradiance probes' per-probe visibility maps, last
            // of the set — see [`PROBE_VISIBILITY_BINDING`] on why last is
            // structural.
            //
            // `D2Array` has to be *declared*, not merely bound: WebGPU compares the
            // dimension a layout entry claims against the view handed to it at
            // pipeline creation, which is the normal page's own note.
            // `UnfilterableFloat` for the same reason and measured the same way: the
            // image is `Rg32Float`, which is unfilterable without WebGPU's
            // `float32-filterable`, and this slot declared `Float` made Chromium
            // refuse the whole mesh bind group — "None of the supported sample types
            // (UnfilterableFloat) ... match the expected sample types (Float)" —
            // which took every 3D demo's frame to black. Reading it only with `Load`
            // does not lift that: the check is on the layout against the view's
            // format, not on how the shader gets at it.
            BindGroupLayoutEntry {
                binding: PROBE_VISIBILITY_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::UnfilterableFloat,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ];
        // The other two material pages, last of the set — see
        // [`MRO_PAGE_BINDING`] and [`EMISSIVE_PAGE_BINDING`] on why last is
        // structural rather than tidy.
        //
        // `geometry` beside `FRAGMENT`, `D2Array` and `Float` are the normal
        // page's three answers exactly, and for its reasons: Slang's Metal
        // backend materialises every global into every entry point, WebGPU
        // compares the declared dimension against the bound view, and both
        // images are `Rgba8Unorm`-family formats that decode to filterable
        // floats.
        for binding in [MRO_PAGE_BINDING, EMISSIVE_PAGE_BINDING] {
            mesh_entries.push(BindGroupLayoutEntry {
                binding,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
    }
}
