//! What the encoder asks the device for while recording.

use crcbl_hal::{
    BindGroupHandle, BufferHandle, ComputePipelineHandle, Extent3d, GraphicsPipelineHandle,
    HalError, ImageHandle, ImageSubresourceRange, ImageType, ImageViewHandle, PipelineLayoutHandle,
    QuerySetHandle,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_SIGNATURE_DESC, D3D12_INDIRECT_ARGUMENT_DESC,
    D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH,
    D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
    D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, ID3D12CommandSignature, ID3D12RootSignature,
};

use super::{
    AttachmentRef, BoundCompute, BoundGroup, BoundPipeline, BoundRoot, BufferRef, DeviceInner,
    ImageRef, QuerySetRef, resolve_count,
};
use crate::draw::IndirectKind;
use crate::handle;

#[cfg(doc)]
use crcbl_hal::ImageUsage;

/// The extent of one mip level of an image, in texels.
///
/// A mip halves each *spatial* dimension and rounds up to one; an array's layer
/// count is not a spatial dimension and does not change, which is the
/// distinction `depth_or_layers` folds together and this has to unfold.
///
/// A free function rather than a method because [`create_image_view`] needs it
/// while it holds an image *table entry* rather than an [`ImageRef`], and one
/// halving that both callers read is the whole point.
///
/// [`create_image_view`]: crcbl_hal::Device::create_image_view
pub(super) fn mip_extent(extent: Extent3d, image_type: ImageType, mip: u32) -> (u32, u32, u32) {
    let halve = |size: u32| (size >> mip.min(31)).max(1);
    let depth = if matches!(image_type, ImageType::D3) {
        halve(extent.depth_or_layers)
    } else {
        1
    };
    (halve(extent.width), halve(extent.height), depth)
}

/// D3D12's subresource index for a mip and array layer, in plane zero.
///
/// The plane a barrier names, and the only plane a colour format has. A copy
/// that may name another goes through [`ImageRef::subresource_in_plane`]. Free
/// for the reason [`mip_extent`] is.
pub(super) const fn subresource_index(mip: u32, layer: u32, mip_levels: u32) -> u32 {
    mip + layer * mip_levels
}

impl ImageRef {
    /// The extent of one mip level, in texels. See [`mip_extent`].
    pub(crate) fn mip_extent(&self, mip: u32) -> (u32, u32, u32) {
        mip_extent(self.extent, self.image_type, mip)
    }

    /// D3D12's subresource index for a mip and array layer, in plane zero. See
    /// [`subresource_index`].
    pub(crate) fn subresource(&self, mip: u32, layer: u32) -> u32 {
        subresource_index(mip, layer, self.mip_levels)
    }

    /// D3D12's subresource index for a mip, array layer and plane.
    ///
    /// `D3D12CalcSubresource` is `mip + layer * mip_levels + plane * mip_levels
    /// * array_size`, and a **volume's array size is one**: its slices are its
    /// depth, addressed by a copy box rather than by a subresource, so
    /// [`slices`](Self::slices) is not the multiplier there.
    pub(crate) fn subresource_in_plane(&self, mip: u32, layer: u32, plane: u32) -> u32 {
        let array_size = if matches!(self.image_type, ImageType::D3) {
            1
        } else {
            self.slices
        };
        self.subresource(mip, layer) + plane * self.mip_levels * array_size
    }

    /// Every subresource index a seam subrange covers, or the "all of them"
    /// sentinel when it covers the whole image.
    ///
    /// The sentinel is not an optimisation: a barrier on a whole image is one
    /// entry rather than `mips * layers`, and D3D12 reads the two forms
    /// identically.
    pub(crate) fn subresources(&self, range: ImageSubresourceRange) -> Vec<u32> {
        let mips = resolve_count(range.mip_count, range.base_mip, self.mip_levels);
        let layers = resolve_count(range.layer_count, range.base_layer, self.slices);
        if range.base_mip == 0
            && range.base_layer == 0
            && mips >= self.mip_levels
            && layers >= self.slices
        {
            return vec![D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES];
        }
        let mut out = Vec::with_capacity((mips * layers) as usize);
        for layer in range.base_layer..range.base_layer + layers {
            for mip in range.base_mip..range.base_mip + mips {
                out.push(self.subresource(mip, layer));
            }
        }
        out
    }
}

impl DeviceInner {
    /// Resolves a buffer handle for the encoder.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn buffer(&self, handle: BufferHandle) -> Result<BufferRef, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.buffers, "buffer", handle, self.owner)?;
        Ok(BufferRef {
            raw: entry.raw.clone(),
            size: entry.size,
            location: entry.location,
        })
    }

    /// Resolves an image handle for the encoder.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn image(&self, handle: ImageHandle) -> Result<ImageRef, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.images, "image", handle, self.owner)?;
        Ok(ImageRef {
            raw: entry.raw.clone(),
            format: entry.format,
            image_type: entry.image_type,
            extent: entry.extent,
            mip_levels: entry.mip_levels,
            slices: entry.slices,
            samples: entry.samples,
        })
    }

    /// Resolves a query set handle for the encoder.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn query_set(&self, handle: QuerySetHandle) -> Result<QuerySetRef, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.query_sets, "query set", handle, self.owner)?;
        let resolve = handle::lookup(&state.buffers, "buffer", entry.resolve, self.owner)?
            .raw
            .clone();
        Ok(QuerySetRef {
            raw: entry.raw.clone(),
            layout: entry.layout,
            query_type: entry.query_type,
            count: entry.count,
            resolve,
        })
    }

    /// Resolves a colour attachment's render target view.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`], plus [`HalError::InvalidDescriptor`] when the view
    /// has no render target descriptor — which means its image was created
    /// without [`ImageUsage::COLOR_ATTACHMENT`], since that is the only thing
    /// `create_image_view` builds one from.
    pub(crate) fn color_attachment(
        &self,
        view: ImageViewHandle,
    ) -> Result<AttachmentRef, HalError> {
        self.attachment(view, None)
    }

    /// Resolves a depth/stencil attachment's view. See
    /// [`color_attachment`](Self::color_attachment).
    ///
    /// `read_only` picks the descriptor whose flags say the pass will test
    /// depth without writing it, which is what lets the same image be sampled
    /// while it is bound.
    ///
    /// # Errors
    ///
    /// As [`color_attachment`](Self::color_attachment), naming
    /// [`ImageUsage::DEPTH_STENCIL_ATTACHMENT`] instead.
    pub(crate) fn depth_attachment(
        &self,
        view: ImageViewHandle,
        read_only: bool,
    ) -> Result<AttachmentRef, HalError> {
        self.attachment(view, Some(read_only))
    }

    /// `depth` is `None` for a colour attachment, and otherwise says whether
    /// the depth descriptor wanted is the read-only one.
    fn attachment(
        &self,
        view: ImageViewHandle,
        depth: Option<bool>,
    ) -> Result<AttachmentRef, HalError> {
        let mut state = self.state();
        let (slot, image, attached) = {
            let entry = handle::lookup(&state.views, "image view", view, self.owner)?;
            let slot = match depth {
                Some(true) => entry.descriptors.depth_stencil_read_only,
                Some(false) => entry.descriptors.depth_stencil,
                None => entry.descriptors.render_target,
            };
            (slot, entry.image.clone(), entry.attached)
        };
        let Some(slot) = slot else {
            let usage = if depth.is_some() {
                "ImageUsage::DEPTH_STENCIL_ATTACHMENT"
            } else {
                "ImageUsage::COLOR_ATTACHMENT"
            };
            return Err(HalError::InvalidDescriptor(format!(
                "this view of a {:?} image has no attachment descriptor, because its image was \
                 not created with {usage}",
                attached.format
            )));
        };
        Ok(AttachmentRef {
            descriptor: state.descriptors.cpu_handle(slot),
            image,
            attached,
        })
    }

    /// Resolves a graphics pipeline for the encoder.
    ///
    /// Cloned out from under the lock, exactly as [`buffer`](Self::buffer) is
    /// and for the same reason: the encoder resolves handles with the lock held
    /// and then records without it.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn graphics_pipeline(
        &self,
        handle: GraphicsPipelineHandle,
    ) -> Result<BoundPipeline, HalError> {
        let state = self.state();
        let entry = handle::lookup(
            &state.graphics_pipelines,
            "graphics pipeline",
            handle,
            self.owner,
        )?;
        Ok(BoundPipeline {
            raw: entry.raw.clone(),
            root_signature: entry.root_signature.clone(),
            topology: entry.topology,
            amplified: entry.amplified,
        })
    }

    /// The command signature one indirect layout and stride is executed
    /// through, created on first use.
    ///
    /// **A command signature holding only `DISPATCH`, `DRAW`, `DRAW_INDEXED` or
    /// `DISPATCH_MESH` takes no root signature.**
    /// `CreateCommandSignature`'s second argument is required only when the
    /// argument layout writes root arguments — a constant, a root CBV, a vertex
    /// or index buffer view — and none of these four writes any, so one object
    /// is valid against every pipeline this device has. That is what makes the
    /// cache key `(kind, stride)` rather than the pipeline.
    ///
    /// `DISPATCH_MESH` is named here because it arrived after this sentence did
    /// and the rule reaches it unchanged: it is the mesh stage's thread-group
    /// counts and nothing else, so it writes no root argument either. Passing a
    /// root signature for a layout that needs none is an error D3D12 rejects,
    /// which is why this is a claim about the argument kinds rather than a
    /// habit.
    ///
    /// # Errors
    ///
    /// [`HalError::Backend`] carrying D3D12's own message when creation fails.
    pub(crate) fn indirect_signature(
        &self,
        kind: IndirectKind,
        stride: u32,
    ) -> Result<ID3D12CommandSignature, HalError> {
        let mut state = self.state();
        if let Some((_, _, signature)) = state
            .signatures
            .iter()
            .find(|(cached, width, _)| *cached == kind && *width == stride)
        {
            return Ok(signature.clone());
        }
        let argument = D3D12_INDIRECT_ARGUMENT_DESC {
            Type: match kind {
                IndirectKind::Dispatch => D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH,
                IndirectKind::Draw => D3D12_INDIRECT_ARGUMENT_TYPE_DRAW,
                IndirectKind::DrawIndexed => D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
                IndirectKind::DispatchMesh => D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH,
            },
            ..Default::default()
        };
        let desc = D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: stride,
            NumArgumentDescs: 1,
            pArgumentDescs: &raw const argument,
            NodeMask: 0,
        };
        let mut created: Option<ID3D12CommandSignature> = None;
        // SAFETY: `desc` is a live local whose `pArgumentDescs` points at
        // `argument`, also a live local, and both outlive the call. The root
        // signature is `None`, which these layouts permit — see above. `created`
        // is a live local of the interface type asked for.
        unsafe {
            self.raw
                .CreateCommandSignature(&raw const desc, None, &raw mut created)
        }
        .map_err(|error| {
            HalError::Backend(format!(
                "ID3D12Device::CreateCommandSignature failed for {} at a stride of {stride}: \
                 {error}",
                kind.what()
            ))
        })?;
        let signature = created.ok_or_else(|| {
            HalError::Backend(
                "ID3D12Device::CreateCommandSignature reported success and no signature"
                    .to_string(),
            )
        })?;
        state.signatures.push((kind, stride, signature.clone()));
        Ok(signature)
    }

    /// Resolves a compute pipeline for the encoder. See
    /// [`graphics_pipeline`](Self::graphics_pipeline).
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn compute_pipeline(
        &self,
        handle: ComputePipelineHandle,
    ) -> Result<BoundCompute, HalError> {
        let state = self.state();
        let entry = handle::lookup(
            &state.compute_pipelines,
            "compute pipeline",
            handle,
            self.owner,
        )?;
        Ok(BoundCompute {
            raw: entry.raw.clone(),
            root_signature: entry.root_signature.clone(),
        })
    }

    /// Resolves a bind group against the pipeline layout it is being bound
    /// with.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`] for either handle, plus
    /// [`HalError::InvalidDescriptor`] when `index` is past the layout's sets,
    /// when the group's own layout is not the one that set declares — the case
    /// that otherwise binds a table of the wrong length, which D3D12 reads as
    /// arithmetic and never reports — or when `dynamic_offsets` cannot be
    /// applied to the set's root descriptors. See [`crate::root::apply`].
    ///
    /// `held` is how many of the group's retained references the encoder took
    /// on an earlier bind, and only the ones after them come back in
    /// [`BoundGroup::retained`]. The group's list only grows (see
    /// `BindGroupRecord::retained`), so that prefix is exactly what the encoder
    /// holds, and a group bound over and over in one encoder costs one reference
    /// per resource rather than one per resource per bind.
    pub(crate) fn bind_group(
        &self,
        index: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
        held: usize,
    ) -> Result<BoundGroup, HalError> {
        let state = self.state();
        let layout = handle::lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            layout,
            self.owner,
        )?;
        let Some(placement) = layout.sets.get(index as usize) else {
            return Err(HalError::InvalidDescriptor(format!(
                "bind group {index} is past the {} set(s) this pipeline layout declares",
                layout.sets.len()
            )));
        };
        let record = handle::lookup(&state.bind_groups, "bind group", group, self.owner)?;
        if layout.layouts.get(index as usize) != Some(&record.layout) {
            return Err(HalError::InvalidDescriptor(format!(
                "the bind group offered at set {index} was created from a different bind group \
                 layout than the one this pipeline layout declares there"
            )));
        }
        // The group's layout is the one the pipeline layout declares here, so
        // all three lists — the layout's plans, the group's addresses and the
        // placement's parameter indices — are the same length and in the same
        // ascending-binding order.
        let plans = handle::lookup(
            &state.bind_group_layouts,
            "bind group layout",
            record.layout,
            self.owner,
        )?;
        let dynamic: Vec<crate::root::Dynamic> = plans
            .roots
            .iter()
            .zip(&record.roots)
            .zip(&placement.roots)
            .map(|((plan, bound), parameter)| crate::root::Dynamic {
                binding: plan.binding,
                parameter: *parameter,
                uniform: plan.uniform(),
                address: bound.address,
                offset: bound.offset,
                size: bound.size,
                capacity: bound.capacity,
            })
            .collect();
        let roots = crate::root::apply(index, &dynamic, dynamic_offsets, &self.caps.limits)?
            .into_iter()
            .zip(&plans.roots)
            .map(|((parameter, address), plan)| BoundRoot {
                parameter,
                parameter_type: plan.parameter_type(),
                address,
            })
            .collect();

        Ok(BoundGroup {
            heaps: state.visible.bound(),
            views: placement
                .views
                .zip(record.views)
                .map(|(root, block)| (root, state.visible.gpu_views(block))),
            samplers: placement
                .samplers
                .zip(record.samplers)
                .map(|(root, block)| (root, state.visible.gpu_samplers(block))),
            roots,
            retained: record.retained.get(held..).unwrap_or_default().to_vec(),
            root_signature: layout.raw.clone(),
        })
    }

    /// Resolves one `push_constants` call against the pipeline layout it names.
    ///
    /// The layout lookup and the arithmetic are together here for the reason
    /// [`bind_group`](Self::bind_group)'s are: the encoder resolves handles with
    /// the device lock held and records without it, so everything that reads
    /// device state happens before the call returns.
    ///
    /// The layout's root signature comes back beside the write, for the reason
    /// [`BoundGroup::root_signature`] does: the write's parameter index is an
    /// index into it, and the encoder sets it when no pipeline has.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`] for the layout, plus every refusal
    /// [`crate::root::write`] makes — a layout declaring no range, a write that
    /// is not a whole number of 32-bit values, or one falling outside the range.
    pub(crate) fn push_constants(
        &self,
        layout: PipelineLayoutHandle,
        offset: u32,
        data: &[u8],
    ) -> Result<(crate::root::Write, ID3D12RootSignature), HalError> {
        let state = self.state();
        let entry = handle::lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            layout,
            self.owner,
        )?;
        let write = crate::root::write(entry.push_constants, offset, data)?;
        Ok((write, entry.raw.clone()))
    }
}
