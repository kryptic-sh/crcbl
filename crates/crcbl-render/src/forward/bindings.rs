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

/// The bind-group slot §2's normal page is sampled through.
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

/// The bind-group slot topic 44's rung 5 reads its linearly
/// transformed cosine table through.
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

/// The bind-group slot topic 45's contact-shadow channel is
/// read through.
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

/// The bind-group slot topic 43 §2's packed
/// **metallic-roughness-occlusion** page is sampled through.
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

/// The bind-group slot topic 43 §2's **emissive**
/// page is sampled through.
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
    /// See [`ForwardRenderer::shadow_selection`].
    pub(super) cluster_selection: Option<BufferHandle>,
    /// Binding 19, likewise: topic 25's hysteresis state, which the
    /// draw-argument pass wrote this frame and this one only reads.
    ///
    /// **A buffer per pass** as well, because the colour pass and a cascade
    /// judge the same groups under different budgets — see
    /// [`TileBuffers::group_state`].
    pub(super) group_state: Option<BufferHandle>,
    /// Binding [`SHADOW_ATLAS_BINDING`]. The atlas for the pass that reads it,
    /// and the placeholder for the pass that writes it — see
    /// [`ForwardRenderer::shadow_placeholder`], which is where that is argued.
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
                    size: DRAW_CONSTANTS_BLOCK,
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
        // Topic 18's pair, on every path and in every group — see the layout,
        // which has no configuration that omits them either.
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
        // And §2's normal page above that, on the same ascending terms — see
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
        // And §2's other two pages above that, last of the set and on the same
        // ascending terms — see [`MRO_PAGE_BINDING`] and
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
