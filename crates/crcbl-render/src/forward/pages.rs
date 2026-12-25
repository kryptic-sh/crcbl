//! The material pages and their sampler as each frame slot binds them, and a
//! page replaced under a running renderer.
//!
//! ```text
//! replace_page ──upload whole──▶ new image ──▶ ForwardRenderer::<kind>_page
//!                                                  │
//! begin_frame (slot k) ──adopt_pages──▶ slot k's groups rebuilt naming it
//!                                                  │
//!                     the last slot moves off ──▶ old image destroyed
//! ```
//!
//! # A replaced page is a new image, never a write into the old one
//!
//! A frame already submitted samples the page its groups name, and a copy into
//! that image while it does is the half-uploaded frame: some texels old, some
//! new, and on a backend with no hazard tracking of its own a read racing a
//! write. So [`ForwardRenderer::replace_page`] uploads the whole page into a new
//! image — every layer and its chain, through the same [`upload_page`] the
//! renderer was built with — and nothing a frame in flight reads is touched.
//! A changed extent therefore costs nothing extra: it is a new allocation
//! either way.
//!
//! # Each slot moves at its own frame, and the old page dies after the last
//!
//! [`PageBindings`] is what one slot's mesh-layout groups name: the sampler and
//! one view per [`PageKind`]. A slot moves onto the renderer's current answer
//! at its own `begin_frame`, which is the moment the ring guarantees the slot's
//! previous submission has retired — so its groups can be destroyed and
//! rebuilt — and a replaced page or sampler is destroyed once no slot names it.
//! That is the retirement [`set_anisotropy`](ForwardRenderer::set_anisotropy)
//! already had for the sampler, widened to the pages: one rule for every
//! resource these groups hold by handle, and one rebuild when several change
//! between two frames of a slot.
//!
//! **Counted in slots, not in frames.** A frame counter would free the old
//! page `FRAMES_IN_FLIGHT` frames later whether or not every slot had moved —
//! and a slot whose rebuild was refused has not, and goes on drawing with the
//! old page until its next `begin_frame` tries again. Retiring on "no slot
//! names it" is the condition itself rather than a count that usually implies
//! it. What happens to the device object after that is the HAL's
//! `destroy_image` contract: the handle is dead at once, and a backend that
//! keeps a deletion queue (`crcbl-vk`, `crcbl-dx12`) holds the free behind the
//! submissions that used it.
//!
//! # Material rows are not touched
//!
//! A replacement keeps the kind's layer count, so every row's layer index still
//! names the same texture in the new image: a material referencing a reloaded
//! texture needs no rewrite. A replacement that would add or drop layers is
//! refused — it changes which layer a row's number means, and that is a new
//! scene rather than a reload.

use super::*;

/// What one frame slot's mesh-layout groups name of the material pages: the
/// sampler at [`PAGE_SAMPLER_BINDING`] and, per [`PageKind`] in
/// [`PageKind::ALL`] order, the view at that kind's binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PageBindings {
    pub(super) sampler: SamplerHandle,
    pub(super) views: [ImageViewHandle; PageKind::ALL.len()],
}

impl PageBindings {
    /// `entries` with the page sampler and every page view rewritten to these.
    ///
    /// # Panics
    ///
    /// If `entries` lacks one of the bindings, which every group of the mesh
    /// layout carries — `label` names the group.
    fn write_into(&self, entries: &mut [BindGroupEntry], label: &str) {
        let mut written = 0;
        for entry in entries.iter_mut() {
            let resource = if entry.binding == PAGE_SAMPLER_BINDING {
                Some(BindingResource::Sampler(self.sampler))
            } else {
                PageKind::ALL
                    .into_iter()
                    .find(|kind| page_binding(*kind) == entry.binding)
                    .map(|kind| BindingResource::ImageView(self.views[kind.index()]))
            };
            if let Some(resource) = resource {
                entry.resource = resource;
                written += 1;
            }
        }
        assert_eq!(
            written,
            1 + PageKind::ALL.len(),
            "{label}: every mesh-layout group names the page sampler and every page"
        );
    }
}

/// The mesh-layout binding `kind`'s page view sits at.
pub(super) const fn page_binding(kind: PageKind) -> u32 {
    match kind {
        PageKind::BaseColor => BASE_COLOR_PAGE_BINDING,
        PageKind::Normal => NORMAL_PAGE_BINDING,
        PageKind::MetallicRoughnessOcclusion => MRO_PAGE_BINDING,
        PageKind::Emissive => EMISSIVE_PAGE_BINDING,
    }
}

/// A sampler or a page some slot's groups may still name, waiting for the last
/// slot to move off it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RetiredPage {
    /// A page sampler [`set_anisotropy`](ForwardRenderer::set_anisotropy)
    /// replaced.
    Sampler(SamplerHandle),
    /// A page [`replace_page`](ForwardRenderer::replace_page) replaced.
    Page(UploadedTexture),
}

impl RetiredPage {
    /// Whether a slot binding `bindings` still names this.
    fn named_by(&self, bindings: &PageBindings) -> bool {
        match self {
            Self::Sampler(sampler) => bindings.sampler == *sampler,
            Self::Page(page) => bindings.views.contains(&page.view),
        }
    }

    /// Releases it. No slot may name it.
    pub(super) fn destroy(self, device: &dyn Device) {
        match self {
            Self::Sampler(sampler) => device.destroy_sampler(sampler),
            Self::Page(page) => page.destroy(device),
        }
    }
}

/// Uploads one kind's page — `layers` at `extent` texels a side, each with the
/// mip chain its kind's filter builds — and returns the image and the extent it
/// was created at.
///
/// **A kind with no layers takes one texel**: see [`PAGE_PLACEHOLDER_TEXEL`].
/// The layers' lengths against `extent` are the caller's to have checked —
/// `PageDesc::check` — before this is reached.
///
/// `service` is called once per layer chain built, for
/// [`ForwardRenderer::with_scene_serviced`]'s reason: a chain is host work
/// proportional to its texels.
pub(super) fn upload_page(
    device: &dyn Device,
    queue: QueueHandle,
    kind: PageKind,
    extent: u32,
    layers: &[std::borrow::Cow<'_, [u8]>],
    service: &mut dyn FnMut(),
) -> Result<(UploadedTexture, u32), HalError> {
    let chains: Vec<Vec<Vec<u8>>> = layers
        .iter()
        .map(|texels| {
            let chain = kind.chain(texels, extent);
            service();
            chain
        })
        .collect();
    let levels: Vec<Vec<&[u8]>> = layers
        .iter()
        .zip(&chains)
        .map(|(level0, below)| {
            std::iter::once(level0.as_ref())
                .chain(below.iter().map(Vec::as_slice))
                .collect()
        })
        .collect();
    let placeholder: [&[u8]; 1] = [&PAGE_PLACEHOLDER_TEXEL[..]];
    let (extent, uploading): (u32, Vec<&[&[u8]]>) = if levels.is_empty() {
        (1, vec![&placeholder[..]])
    } else {
        (extent, levels.iter().map(Vec::as_slice).collect())
    };
    let page = upload_texture_mip_layers(
        device,
        queue,
        kind.upload_label(),
        kind.format(),
        extent,
        extent,
        &uploading,
    )?;
    Ok((page, extent))
}

/// What the renderer needs of a [`PageKind`] to create and fill its image.
///
/// Written here rather than in [`crate::scene`] because the two answers are the
/// device's: the format is the one [`base_color_page_import`] and
/// [`normal_page_import`] have to declare, and the filter is the one
/// [`crate::mip`] builds the chain with. A kind added by
/// topic 43 §2's rung 3 is a new arm in each.
///
/// [`base_color_page_import`]: ForwardRenderer::base_color_page_import
/// [`normal_page_import`]: ForwardRenderer::normal_page_import
impl PageKind {
    /// The format this kind's image is created with.
    ///
    /// The sRGB in one and its absence in the other is the whole colour-space
    /// decision — see [`BASE_COLOR_PAGE_FORMAT`] and [`NORMAL_PAGE_FORMAT`],
    /// which is where each is argued.
    pub(super) const fn format(self) -> Format {
        match self {
            Self::BaseColor => BASE_COLOR_PAGE_FORMAT,
            Self::Normal => NORMAL_PAGE_FORMAT,
            Self::MetallicRoughnessOcclusion => MRO_PAGE_FORMAT,
            Self::Emissive => EMISSIVE_PAGE_FORMAT,
        }
    }

    /// Every mip level below `level0`, built on the host with this kind's own
    /// filter.
    ///
    /// [`crate::mip::normal_chain`] averages the decoded vectors plainly and
    /// renormalises, where [`crate::mip::chain`] decodes an sRGB curve and
    /// weights by alpha. A normal map mipped through the colour filter leans
    /// further off vertical at every level than the map it was built from, and
    /// nothing in a frame reports it.
    fn chain(self, level0: &[u8], extent: u32) -> Vec<Vec<u8>> {
        match self {
            Self::BaseColor | Self::Emissive => crate::mip::chain(level0, extent),
            Self::Normal => crate::mip::normal_chain(level0, extent),
            Self::MetallicRoughnessOcclusion => crate::mip::linear_chain(level0, extent),
        }
    }

    /// The device label this kind's image is created under.
    pub(super) const fn upload_label(self) -> &'static str {
        match self {
            Self::BaseColor => "material base colour",
            Self::Normal => "material normals",
            Self::MetallicRoughnessOcclusion => "material metallic-roughness-occlusion",
            Self::Emissive => "material emissive",
        }
    }
}

impl ForwardRenderer {
    /// Replaces `kind`'s material page with `page`'s layers of that kind, in
    /// force from each frame slot's next [`begin_frame`](Self::begin_frame).
    ///
    /// Texture hot reload's device half: an edited texture is re-decoded, its
    /// page rebuilt on the host, and handed here. The whole page goes up into
    /// a **new image**, because a copy into the image a frame in flight
    /// samples is a frame that reads some texels old and some new — and each
    /// slot's groups move onto it at that slot's own frame, the replaced image
    /// living until the last slot has left it. `page`'s extent for `kind` may differ from the
    /// one in force; its layer count may not, because every material row names
    /// a layer by number and those numbers have to go on meaning the same
    /// textures.
    ///
    /// `page`'s other kinds are not read beyond the length check every layer
    /// gets. A kind the renderer was built with no layers of has nothing to
    /// replace, and replacing it with none is accepted and creates nothing.
    ///
    /// **A startup-path upload**, as [`with_scene`](Self::with_scene)'s is:
    /// [`crate::texture`] records its own barriers and waits for the device to
    /// go idle, which is legal here because it runs between frames, outside
    /// any graph, and blocks until the copy has landed — so no frame can bind
    /// an image whose upload has not finished. See this crate's docs on the
    /// one rule.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] for a layer of the wrong length (the
    /// check [`with_scene`](Self::with_scene) makes) or a layer count that is
    /// not the one in force, and [`HalError`] from the upload. Either way the
    /// renderer is unchanged: the page in force stays in force.
    pub fn replace_page(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        kind: PageKind,
        page: &crate::scene::PageDesc<'_>,
    ) -> Result<(), HalError> {
        page.check()?;
        let layers = page.layers(kind);
        let have = self.page_layers[kind.index()];
        if layers.len() != have {
            return Err(HalError::InvalidDescriptor(format!(
                "the {} page in force has {have} layer(s) and the replacement carries {}; a \
                 replacement keeps the count, so every material row's layer still names the \
                 same texture",
                kind.label(),
                layers.len()
            )));
        }
        if layers.is_empty() {
            return Ok(());
        }
        let (fresh, extent) =
            upload_page(device, queue, kind, page.extent(kind), layers, &mut || {})?;
        let stale = std::mem::replace(self.page_mut(kind), fresh);
        self.page_extents[kind.index()] = (extent, extent);
        self.retired_pages.push(RetiredPage::Page(stale));
        Ok(())
    }

    /// The page of `kind` in force.
    fn page_mut(&mut self, kind: PageKind) -> &mut UploadedTexture {
        match kind {
            PageKind::BaseColor => &mut self.base_color_page,
            PageKind::Normal => &mut self.normal_page,
            PageKind::MetallicRoughnessOcclusion => &mut self.mro_page,
            PageKind::Emissive => &mut self.emissive_page,
        }
    }

    /// What a slot's groups name once it has moved onto everything in force:
    /// [`ForwardRenderer::base_color_sampler`] and the four pages.
    pub(super) const fn page_bindings(&self) -> PageBindings {
        PageBindings {
            sampler: self.base_color_sampler,
            views: [
                self.base_color_page.view,
                self.normal_page.view,
                self.mro_page.view,
                self.emissive_page.view,
            ],
        }
    }

    /// Moves this frame's slot onto [`page_bindings`](Self::page_bindings),
    /// where [`set_anisotropy`](Self::set_anisotropy) or
    /// [`replace_page`](Self::replace_page) changed it since the slot last drew.
    ///
    /// Every group of the mesh layout the slot holds — the camera's, the depth
    /// prepass's and each shadow view's — is rebuilt from the entries it was
    /// built from with the page sampler and the four page views rewritten, and
    /// the occlusion cache is dropped, since it was built from the camera's
    /// entries and names the old ones too. **Every replacement is created
    /// before any group is destroyed**, so a refusal leaves the slot whole on
    /// what it had and the next `begin_frame` tries again. A replaced sampler
    /// or page is destroyed here the moment no slot names it.
    ///
    /// Called from `begin_frame_body` once the ring has rotated: that is the
    /// point at which this slot's previous submission has retired, which is
    /// what makes destroying its groups sound.
    pub(super) fn adopt_pages(&mut self, device: &dyn Device) -> Result<(), HalError> {
        let frame = self.frame;
        let bindings = self.page_bindings();
        if self.slot_pages[frame] == bindings {
            return Ok(());
        }
        let layout = self.mesh_layout;
        let mut fresh =
            Vec::with_capacity(2 * (1 + self.views.len()) + self.shadow.shadow_groups[frame].len());
        // Every view's pair — the primary camera's and each secondary view's —
        // then the shadow views, in the order the swap below walks them.
        let lists = std::iter::once(&mut self.primary)
            .chain(self.views.iter_mut().flatten())
            .flat_map(|view| {
                [
                    (&mut view.mesh_group_entries[frame], "mesh frame"),
                    (&mut view.prepass_group_entries[frame], "depth prepass"),
                ]
            })
            .chain(
                self.shadow.shadow_group_entries[frame]
                    .iter_mut()
                    .map(|entries| (entries, "shadow view")),
            );
        for (entries, label) in lists {
            match rebuilt_with_pages(device, layout, &bindings, entries, label) {
                Ok(group) => fresh.push(group),
                Err(error) => {
                    for group in fresh {
                        device.destroy_bind_group(group);
                    }
                    return Err(error);
                }
            }
        }
        let mut fresh = fresh.into_iter();
        let mut swap = |slot: &mut BindGroupHandle| {
            let stale = std::mem::replace(
                slot,
                fresh
                    .next()
                    .unwrap_or_else(|| unreachable!("one fresh group per entry list")),
            );
            device.destroy_bind_group(stale);
        };
        for view in std::iter::once(&mut self.primary).chain(self.views.iter_mut().flatten()) {
            swap(&mut view.mesh_groups[frame]);
            swap(&mut view.prepass_groups[frame]);
            if let Some((_, stale)) = view.screen_channel_groups[frame].take() {
                device.destroy_bind_group(stale);
            }
        }
        for group in &mut self.shadow.shadow_groups[frame] {
            swap(group);
        }
        self.slot_pages[frame] = bindings;
        let named = &self.slot_pages;
        self.retired_pages.retain(|retired| {
            if named.iter().any(|slot| retired.named_by(slot)) {
                true
            } else {
                retired.destroy(device);
                false
            }
        });
        Ok(())
    }

    /// The base-colour page every material row samples through
    /// [`GpuMaterial::base_color_texture`](crcbl_shaders::mesh::GpuMaterial::base_color_texture),
    /// as the image and the view [`crate::texture`] uploaded.
    ///
    /// **What a render-to-texture view copies into.** A second camera drawing
    /// into an image is only half of a monitor: the surface that *shows* it
    /// samples a page layer, and nothing above this crate can name the image
    /// that layer lives in.
    ///
    /// A caller that wants to *write* it wants
    /// [`base_color_page_import`](Self::base_color_page_import) instead: the
    /// graph can only order a copy against the draws that sample the page while
    /// both are declared, and the two declarations have to agree field for
    /// field. This one is the raw handles, for a caller that binds or reads them
    /// outside a graph.
    ///
    /// It is created with
    /// [`ImageUsage::TRANSFER_DST`](crcbl_hal::ImageUsage::TRANSFER_DST),
    /// because the upload that filled it is a copy, so a per-frame copy into it
    /// needs no new usage flag. Its extent is
    /// [`PageDesc::extent`](crate::scene::PageDesc::extent) of
    /// [`PageKind::BaseColor`] squared and it has one layer per
    /// [`PageDesc::layers`](crate::scene::PageDesc::layers) entry of that kind;
    /// the description is the caller's, so the caller already knows both. A
    /// description naming no base-colour layer gets a 1×1 placeholder instead —
    /// see this module's `PAGE_PLACEHOLDER_TEXEL`.
    #[must_use]
    pub const fn base_color_page(&self) -> UploadedTexture {
        self.base_color_page
    }

    /// What [`add_passes`](Self::add_passes) names the base-colour page in the
    /// graph.
    ///
    /// [`RenderGraph::import_image`] keeps the label of whichever import ran
    /// first, so a caller importing the page too passes this rather than a
    /// string of its own — otherwise every barrier record and
    /// [`dump`](crate::CompiledGraph::dump) line would name the page differently
    /// depending on which subsystem got there first.
    pub const BASE_COLOR_PAGE_LABEL: &'static str = "base-colour-page";

    /// The base-colour page **as this renderer declares it to a graph**.
    ///
    /// [`add_passes`](Self::add_passes) imports exactly this value under
    /// [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL) and declares a read
    /// of it on every pass whose bind group names the page, so a caller that
    /// writes the page — a render-to-texture view copied into one layer — gets
    /// the graph to order its write against those draws.
    ///
    /// **A caller that writes it imports this value rather than one of its
    /// own.** [`RenderGraph::import_image`] hands the second importer the id the
    /// first got, which is what puts the write and the reads on one state
    /// tracker, and it does that only while the two declarations agree in every
    /// field — a disagreement is [`GraphError::ImportDeclarationConflict`] at
    /// [`compile`](RenderGraph::compile). Reading the declaration off the
    /// renderer that owns the page is what makes them one answer instead of two
    /// constants that have to be kept equal by hand.
    ///
    /// [`InitialClaim::Tracked`] with [`ResourceState::ShaderRead`] both ways:
    /// [`crate::texture`] leaves an uploaded page in that state, and the
    /// trailing barrier the `final_state` asks for puts it back there at the end
    /// of every frame — so the pool's ledger and this declaration are the same
    /// answer, which is what `Tracked` has the graph check.
    ///
    /// [`GraphError::ImportDeclarationConflict`]: crate::graph::GraphError::ImportDeclarationConflict
    #[must_use]
    pub const fn base_color_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.base_color_page.image,
            view: self.base_color_page.view,
            format: BASE_COLOR_PAGE_FORMAT,
            extent: self.page_extents[PageKind::BaseColor.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }

    /// Topic 43 §2's **normal** page, the raw handles.
    ///
    /// [`base_color_page`](Self::base_color_page)'s counterpart, on every one of
    /// its terms: one `D2Array` image, one layer per
    /// [`PageDesc::layers`](crate::scene::PageDesc::layers) entry of
    /// [`PageKind::Normal`], at **that kind's own extent**, and created with
    /// [`ImageUsage::TRANSFER_DST`](crcbl_hal::ImageUsage::TRANSFER_DST) so a
    /// per-frame copy into a layer needs no new usage flag. What it is *not* is
    /// the same format: it is `Rgba8Unorm`, where the base-colour page is
    /// `Rgba8UnormSrgb`, and topic 44's rung 2 is where that
    /// is argued.
    #[must_use]
    pub const fn normal_page(&self) -> UploadedTexture {
        self.normal_page
    }

    /// What [`add_passes`](Self::add_passes) names the normal page in the graph,
    /// on [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL)'s terms.
    pub const NORMAL_PAGE_LABEL: &'static str = "normal-page";

    /// The normal page **as this renderer declares it to a graph**, on
    /// [`base_color_page_import`](Self::base_color_page_import)'s terms exactly
    /// — including that a caller writing a layer imports *this* value rather
    /// than one of its own, so the write and the draws land on one state
    /// tracker.
    #[must_use]
    pub const fn normal_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.normal_page.image,
            view: self.normal_page.view,
            format: NORMAL_PAGE_FORMAT,
            extent: self.page_extents[PageKind::Normal.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }

    /// Topic 43 §2's packed
    /// **metallic-roughness-occlusion** page, the raw handles.
    ///
    /// [`normal_page`](Self::normal_page)'s counterpart, on every one of its
    /// terms and at the same `Rgba8Unorm` format: a layer of it is glTF's
    /// occlusion, roughness and metallic in `r`, `g` and `b`, which are numbers
    /// rather than a colour — see this module's `MRO_PAGE_FORMAT`.
    #[must_use]
    pub const fn mro_page(&self) -> UploadedTexture {
        self.mro_page
    }

    /// What [`add_passes`](Self::add_passes) names the
    /// metallic-roughness-occlusion page in the graph, on
    /// [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL)'s terms.
    pub const MRO_PAGE_LABEL: &'static str = "metallic-roughness-occlusion-page";

    /// The metallic-roughness-occlusion page **as this renderer declares it to a
    /// graph**, on [`base_color_page_import`](Self::base_color_page_import)'s
    /// terms exactly.
    #[must_use]
    pub const fn mro_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.mro_page.image,
            view: self.mro_page.view,
            format: MRO_PAGE_FORMAT,
            extent: self.page_extents[PageKind::MetallicRoughnessOcclusion.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }

    /// Topic 43 §2's **emissive** page, the raw
    /// handles.
    ///
    /// [`base_color_page`](Self::base_color_page)'s counterpart down to the
    /// format: an emissive texel is a colour, so this image is
    /// `Rgba8UnormSrgb` and the sampler decodes it — see this module's
    /// `EMISSIVE_PAGE_FORMAT`.
    #[must_use]
    pub const fn emissive_page(&self) -> UploadedTexture {
        self.emissive_page
    }

    /// What [`add_passes`](Self::add_passes) names the emissive page in the
    /// graph, on [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL)'s terms.
    pub const EMISSIVE_PAGE_LABEL: &'static str = "emissive-page";

    /// The emissive page **as this renderer declares it to a graph**, on
    /// [`base_color_page_import`](Self::base_color_page_import)'s terms exactly.
    #[must_use]
    pub const fn emissive_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.emissive_page.image,
            view: self.emissive_page.view,
            format: EMISSIVE_PAGE_FORMAT,
            extent: self.page_extents[PageKind::Emissive.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }
}

/// `entries` with the page sampler and every page view rewritten to
/// `bindings`, as a new group of `layout` — [`ForwardRenderer::adopt_pages`]'s
/// one step.
///
/// The entries are rewritten in place as well as built from, so the list stays
/// the one the slot's group was built from for the next rebuild.
fn rebuilt_with_pages(
    device: &dyn Device,
    layout: BindGroupLayoutHandle,
    bindings: &PageBindings,
    entries: &mut [BindGroupEntry],
    label: &str,
) -> Result<BindGroupHandle, HalError> {
    bindings.write_into(entries, label);
    device.create_bind_group(&BindGroupDesc {
        label: Some(label),
        layout,
        entries,
        variable_count: None,
    })
}
