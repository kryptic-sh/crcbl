//! The command stream's own [`ByteReader`] field readers.
//!
//! [`ByteReader`] and its primitives live in [`crate::bytes`], shared with the
//! reply direction. What is below is shaped by `crcbl-hal`'s descriptors and is
//! the command stream's alone, so it is an impl block here rather than one more
//! thing the reply reader has to read past.

use crcbl_hal::{
    BindGroupEntry, BindGroupLayoutEntry, BindingFlags, BindingKind, BindingResource, BlendFactor,
    BlendOp, BlendState, BufferBarrier, ClearValue, ColorAttachment, ColorTargetState, ColorWrites,
    CompareOp, CompositeAlpha, CullMode, DepthBias, DepthStencilAttachment, DepthStencilState,
    Extent3d, FilterMode, Format, FrontFace, ImageAspect, ImageBarrier, ImageSubresourceLayers,
    ImageSubresourceRange, ImageType, ImageUsage, ImageViewType, IndexFormat, LoadOp,
    MultisampleState, Offset3d, PassTimestampWrites, PolygonMode, PresentMode, PrimitiveState,
    PrimitiveTopology, PushConstantRange, QueueTransfer, Rect2d, ResourceState, SampleType,
    SamplerAddressMode, SemaphoreSignal, SemaphoreWait, ShaderStages, StencilFaceState, StencilOp,
    StencilState, StoreOp,
};

use crate::bytes::{ByteReader, DecodeError};
use crate::tag;

impl ByteReader<'_> {
    fn read_load_op(&mut self, field: &'static str) -> Result<LoadOp, DecodeError> {
        let code = self.read_u8()?;
        tag::load_op_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    pub(super) fn read_index_format(
        &mut self,
        field: &'static str,
    ) -> Result<IndexFormat, DecodeError> {
        let code = self.read_u8()?;
        tag::index_format_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_resource_state(&mut self, field: &'static str) -> Result<ResourceState, DecodeError> {
        let code = self.read_u8()?;
        tag::resource_state_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    /// A barrier's optional [`QueueTransfer`]: a presence byte, then the releasing
    /// and acquiring queue handles if present.
    fn read_queue_transfer(&mut self) -> Result<Option<QueueTransfer>, DecodeError> {
        if self.read_present("QueueTransfer")? {
            Ok(Some(QueueTransfer {
                from: self.read_handle("QueueTransfer::from")?,
                to: self.read_handle("QueueTransfer::to")?,
            }))
        } else {
            Ok(None)
        }
    }

    /// One [`BufferBarrier`]: the buffer, its `from`/`to` states, then the
    /// optional queue transfer.
    pub(super) fn read_buffer_barrier(&mut self) -> Result<BufferBarrier, DecodeError> {
        Ok(BufferBarrier {
            buffer: self.read_handle("BufferBarrier::buffer")?,
            from: self.read_resource_state("BufferBarrier::from")?,
            to: self.read_resource_state("BufferBarrier::to")?,
            queue_transfer: self.read_queue_transfer()?,
        })
    }

    /// One [`ImageBarrier`]: the image, its subresource range, its `from`/`to`
    /// states, then the optional queue transfer.
    pub(super) fn read_image_barrier(&mut self) -> Result<ImageBarrier, DecodeError> {
        Ok(ImageBarrier {
            image: self.read_handle("ImageBarrier::image")?,
            range: self.read_subresource_range()?,
            from: self.read_resource_state("ImageBarrier::from")?,
            to: self.read_resource_state("ImageBarrier::to")?,
            queue_transfer: self.read_queue_transfer()?,
        })
    }

    fn read_store_op(&mut self, field: &'static str) -> Result<StoreOp, DecodeError> {
        let code = self.read_u8()?;
        tag::store_op_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    pub(super) fn read_image_type(
        &mut self,
        field: &'static str,
    ) -> Result<ImageType, DecodeError> {
        let code = self.read_u8()?;
        tag::image_type_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    pub(super) fn read_image_view_type(
        &mut self,
        field: &'static str,
    ) -> Result<ImageViewType, DecodeError> {
        let code = self.read_u8()?;
        tag::image_view_type_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    pub(super) fn read_filter_mode(
        &mut self,
        field: &'static str,
    ) -> Result<FilterMode, DecodeError> {
        let code = self.read_u8()?;
        tag::filter_mode_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    pub(super) fn read_sampler_address_mode(
        &mut self,
        field: &'static str,
    ) -> Result<SamplerAddressMode, DecodeError> {
        let code = self.read_u8()?;
        tag::sampler_address_mode_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    /// The presence byte, then the code if there is one.
    ///
    /// The first optional enum on this stream, and it is two reads rather than a
    /// widened table: a byte that is neither presence value is refused by
    /// [`read_present`](Self::read_present) naming the field, and a code no
    /// variant claims is refused here naming the same one — two failures a
    /// reserved "absent" code inside the table could not tell apart.
    pub(super) fn read_opt_compare_op(
        &mut self,
        field: &'static str,
    ) -> Result<Option<CompareOp>, DecodeError> {
        if !self.read_present(field)? {
            return Ok(None);
        }
        let code = self.read_u8()?;
        tag::compare_op_from_code(code)
            .map(Some)
            .ok_or(DecodeError::InvalidEnum {
                field,
                code: code.into(),
            })
    }

    /// The presence byte, then a [`PushConstantRange`] if there is one.
    ///
    /// The optional-field rule applied to a struct rather than to a scalar or an
    /// enum — [`read_opt_compare_op`](Self::read_opt_compare_op)'s shape with a
    /// three-field body. Its `stages` reads through
    /// [`read_shader_stages`](Self::read_shader_stages), so a stage bit no flag
    /// claims is refused rather than truncated; the field crosses at all only so
    /// the replayer can refuse a `Some` by name — WebGPU has no push constants —
    /// which is why the strictness on the stages it carries still earns its
    /// place.
    pub(super) fn read_opt_push_constant_range(
        &mut self,
        field: &'static str,
    ) -> Result<Option<PushConstantRange>, DecodeError> {
        if !self.read_present(field)? {
            return Ok(None);
        }
        let stages = self.read_shader_stages("PushConstantRange::stages")?;
        let offset = self.read_u32()?;
        let size = self.read_u32()?;
        Ok(Some(PushConstantRange {
            stages,
            offset,
            size,
        }))
    }

    /// The optional [`PassTimestampWrites`] both pass descriptors end with.
    ///
    /// A presence byte, then the set and the two query indices. Shared by both
    /// arms so a decode that read one of them differently is impossible rather
    /// than merely unlikely.
    pub(super) fn read_timestamp_writes(
        &mut self,
        field: &'static str,
    ) -> Result<Option<PassTimestampWrites>, DecodeError> {
        if !self.read_present(field)? {
            return Ok(None);
        }
        let set = self.read_handle("PassTimestampWrites::set")?;
        let beginning_of_pass = self.read_u32()?;
        let end_of_pass = self.read_u32()?;
        Ok(Some(PassTimestampWrites {
            set,
            beginning_of_pass,
            end_of_pass,
        }))
    }

    fn read_sample_type(&mut self, field: &'static str) -> Result<SampleType, DecodeError> {
        let code = self.read_u8()?;
        tag::sample_type_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    /// A [`BindingKind`] code and that variant's own fields.
    ///
    /// **The dispatch lives here rather than in [`crate::tag`]**, and that is
    /// the shape of the type rather than a preference: every other table there
    /// answers `Option<Variant>` from a byte, and this enum's variants carry
    /// data, so there is no `BindingKind` to answer with until the body has been
    /// read. What `tag` keeps is the writer's half — the codes and
    /// [`tag::binding_kind_code`]'s exhaustive `match`, which is what stops
    /// compiling when a variant is added.
    ///
    /// The refusing arm is therefore this function's, and it refuses rather than
    /// folding for a reason particular to this table: the bodies are different
    /// lengths. A code read as its neighbour does not merely mis-name the
    /// binding — it consumes the wrong number of bytes and lands the cursor
    /// inside the next entry, so every field after it is noise that still
    /// decodes.
    fn read_binding_kind(&mut self, field: &'static str) -> Result<BindingKind, DecodeError> {
        let code = self.read_u8()?;
        match code {
            tag::BINDING_KIND_UNIFORM_BUFFER => Ok(BindingKind::UniformBuffer {
                dynamic: self.read_bool("BindingKind::dynamic")?,
            }),
            tag::BINDING_KIND_STORAGE_BUFFER => Ok(BindingKind::StorageBuffer {
                read_only: self.read_bool("BindingKind::read_only")?,
                dynamic: self.read_bool("BindingKind::dynamic")?,
                stride: self.read_u32()?,
            }),
            tag::BINDING_KIND_SAMPLED_IMAGE => Ok(BindingKind::SampledImage {
                view_type: self.read_image_view_type("BindingKind::view_type")?,
                sample_type: self.read_sample_type("BindingKind::sample_type")?,
            }),
            tag::BINDING_KIND_STORAGE_IMAGE => Ok(BindingKind::StorageImage {
                read_only: self.read_bool("BindingKind::read_only")?,
                view_type: self.read_image_view_type("BindingKind::view_type")?,
                format: self.read_format("BindingKind::format")?,
            }),
            tag::BINDING_KIND_SAMPLER => Ok(BindingKind::Sampler {
                comparison: self.read_bool("BindingKind::comparison")?,
            }),
            _ => Err(DecodeError::InvalidEnum {
                field,
                code: code.into(),
            }),
        }
    }

    /// A [`ShaderStages`] word, through `from_bits` and never
    /// `from_bits_truncate` — the rule every bitflags field on this stream
    /// follows, and here the cost of breaking it is a *narrower layout*: a
    /// binding the caller declared visible to a stage this build has no name for
    /// would arrive invisible to it, and the shader compiled against it would
    /// read whatever the slot happened to hold.
    pub(super) fn read_shader_stages(
        &mut self,
        field: &'static str,
    ) -> Result<ShaderStages, DecodeError> {
        let bits = self.read_u32()?;
        ShaderStages::from_bits(bits).ok_or(DecodeError::InvalidEnum {
            field,
            code: bits.into(),
        })
    }

    /// A [`BindingFlags`] word, on [`read_shader_stages`](Self::read_shader_stages)'s
    /// terms.
    ///
    /// `BindingFlags`'s own docs make the strictness obligatory rather than
    /// stylistic: "a backend without it must reject a layout that sets any of
    /// them rather than silently ignoring it — a bindless array quietly
    /// downgraded to a fixed one reads garbage at index 4097." Truncating an
    /// unclaimed bit here is that downgrade, one layer earlier.
    fn read_binding_flags(&mut self, field: &'static str) -> Result<BindingFlags, DecodeError> {
        let bits = self.read_u32()?;
        BindingFlags::from_bits(bits).ok_or(DecodeError::InvalidEnum {
            field,
            code: bits.into(),
        })
    }

    /// One [`BindGroupLayoutEntry`], in the order the struct declares its fields.
    ///
    /// Spelled out one field at a time rather than built inline for
    /// `CreateSampler`'s reason: `binding` and `count` are adjacent-in-meaning
    /// `u32`s that both hold small numbers, and a body that read them in the
    /// other order still decodes to an entry.
    pub(super) fn read_bind_group_layout_entry(
        &mut self,
    ) -> Result<BindGroupLayoutEntry, DecodeError> {
        let binding = self.read_u32()?;
        let visibility = self.read_shader_stages("BindGroupLayoutEntry::visibility")?;
        let kind = self.read_binding_kind("BindGroupLayoutEntry::kind")?;
        let count = self.read_u32()?;
        let flags = self.read_binding_flags("BindGroupLayoutEntry::flags")?;
        Ok(BindGroupLayoutEntry {
            binding,
            visibility,
            kind,
            count,
            flags,
        })
    }

    /// A [`BindingResource`] code and that variant's own fields.
    ///
    /// The dispatch lives here rather than in [`crate::tag`] for
    /// [`read_binding_kind`](Self::read_binding_kind)'s reason — the enum carries
    /// data, so there is no [`BindingResource`] to answer with until the body has
    /// been read — and the refusing arm is this function's for the same reason
    /// with a sharper edge: the bodies are different lengths *and* a
    /// [`BindingResource::Buffer`] and a
    /// [`BindingResource::Sampler`] both resolve a handle only the discriminant
    /// says the table for, so a folded code binds the wrong kind of object as well
    /// as landing the cursor wrong. See
    /// [`tag::binding_resource_code`].
    fn read_binding_resource(
        &mut self,
        field: &'static str,
    ) -> Result<BindingResource, DecodeError> {
        let code = self.read_u8()?;
        match code {
            tag::BINDING_RESOURCE_BUFFER => Ok(BindingResource::Buffer {
                buffer: self.read_handle("BindingResource::buffer")?,
                offset: self.read_u64()?,
                size: self.read_u64()?,
            }),
            tag::BINDING_RESOURCE_IMAGE_VIEW => Ok(BindingResource::ImageView(
                self.read_handle("BindingResource::view")?,
            )),
            tag::BINDING_RESOURCE_SAMPLER => Ok(BindingResource::Sampler(
                self.read_handle("BindingResource::sampler")?,
            )),
            _ => Err(DecodeError::InvalidEnum {
                field,
                code: code.into(),
            }),
        }
    }

    /// One [`BindGroupEntry`], in the order the struct declares its fields.
    ///
    /// Spelled out one field at a time rather than built inline for
    /// [`read_bind_group_layout_entry`](Self::read_bind_group_layout_entry)'s
    /// reason: `binding` and `array_index` are adjacent `u32`s that both hold
    /// small numbers, and a body that read them in the other order still decodes
    /// to an entry.
    pub(super) fn read_bind_group_entry(&mut self) -> Result<BindGroupEntry, DecodeError> {
        let binding = self.read_u32()?;
        let array_index = self.read_u32()?;
        let resource = self.read_binding_resource("BindGroupEntry::resource")?;
        Ok(BindGroupEntry {
            binding,
            array_index,
            resource,
        })
    }

    pub(super) fn read_format(&mut self, field: &'static str) -> Result<Format, DecodeError> {
        let code = self.read_u8()?;
        tag::format_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    pub(super) fn read_present_mode(
        &mut self,
        field: &'static str,
    ) -> Result<PresentMode, DecodeError> {
        let code = self.read_u8()?;
        tag::present_mode_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    pub(super) fn read_composite_alpha(
        &mut self,
        field: &'static str,
    ) -> Result<CompositeAlpha, DecodeError> {
        let code = self.read_u8()?;
        tag::composite_alpha_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    /// A bitflags word, through `from_bits` and never `from_bits_truncate`: a
    /// bit no flag claims is a build that knows a use this one does not, and
    /// dropping it would create an image the caller cannot bind.
    pub(super) fn read_image_usage(
        &mut self,
        field: &'static str,
    ) -> Result<ImageUsage, DecodeError> {
        let bits = self.read_u32()?;
        ImageUsage::from_bits(bits).ok_or(DecodeError::InvalidEnum {
            field,
            code: bits.into(),
        })
    }

    fn read_image_aspect(&mut self, field: &'static str) -> Result<ImageAspect, DecodeError> {
        let bits = self.read_u32()?;
        ImageAspect::from_bits(bits).ok_or(DecodeError::InvalidEnum {
            field,
            code: bits.into(),
        })
    }

    pub(super) fn read_extent(&mut self) -> Result<Extent3d, DecodeError> {
        Ok(Extent3d {
            width: self.read_u32()?,
            height: self.read_u32()?,
            depth_or_layers: self.read_u32()?,
        })
    }

    pub(super) fn read_subresource_range(&mut self) -> Result<ImageSubresourceRange, DecodeError> {
        Ok(ImageSubresourceRange {
            aspect: self.read_image_aspect("ImageSubresourceRange::aspect")?,
            base_mip: self.read_u32()?,
            mip_count: self.read_u32()?,
            base_layer: self.read_u32()?,
            layer_count: self.read_u32()?,
        })
    }

    /// One [`ImageSubresourceLayers`] — the single mip level a copy addresses,
    /// its aspect through the same strict `from_bits` path the range's is.
    pub(super) fn read_subresource_layers(
        &mut self,
    ) -> Result<ImageSubresourceLayers, DecodeError> {
        Ok(ImageSubresourceLayers {
            aspect: self.read_image_aspect("ImageSubresourceLayers::aspect")?,
            mip: self.read_u32()?,
            base_layer: self.read_u32()?,
            layer_count: self.read_u32()?,
        })
    }

    /// One [`Offset3d`], as three signed `i32` texel offsets in `x`, `y`, `z`
    /// order — the counterpart of [`put_offset`](crate::bytes::ByteWriter).
    pub(super) fn read_offset(&mut self) -> Result<Offset3d, DecodeError> {
        Ok(Offset3d {
            x: self.read_i32()?,
            y: self.read_i32()?,
            z: self.read_i32()?,
        })
    }

    /// One [`SemaphoreWait`]: the handle, then the `u64` value.
    pub(super) fn read_semaphore_wait(&mut self) -> Result<SemaphoreWait, DecodeError> {
        Ok(SemaphoreWait {
            semaphore: self.read_handle("SemaphoreWait::semaphore")?,
            value: self.read_u64()?,
        })
    }

    /// One [`SemaphoreSignal`], on [`read_semaphore_wait`](Self::read_semaphore_wait)'s
    /// terms.
    pub(super) fn read_semaphore_signal(&mut self) -> Result<SemaphoreSignal, DecodeError> {
        Ok(SemaphoreSignal {
            semaphore: self.read_handle("SemaphoreSignal::semaphore")?,
            value: self.read_u64()?,
        })
    }

    fn read_clear_value(&mut self) -> Result<ClearValue, DecodeError> {
        Ok(ClearValue {
            color: [
                self.read_f32()?,
                self.read_f32()?,
                self.read_f32()?,
                self.read_f32()?,
            ],
            depth: self.read_f32()?,
            stencil: self.read_u32()?,
        })
    }

    pub(super) fn read_rect(&mut self) -> Result<Rect2d, DecodeError> {
        Ok(Rect2d {
            x: self.read_i32()?,
            y: self.read_i32()?,
            width: self.read_u32()?,
            height: self.read_u32()?,
        })
    }

    pub(super) fn read_color_attachment(&mut self) -> Result<ColorAttachment, DecodeError> {
        Ok(ColorAttachment {
            view: self.read_handle("ColorAttachment::view")?,
            resolve: self.read_opt_handle()?,
            load: self.read_load_op("ColorAttachment::load")?,
            store: self.read_store_op("ColorAttachment::store")?,
            clear: self.read_clear_value()?,
        })
    }

    pub(super) fn read_depth_stencil_attachment(
        &mut self,
    ) -> Result<DepthStencilAttachment, DecodeError> {
        Ok(DepthStencilAttachment {
            view: self.read_handle("DepthStencilAttachment::view")?,
            read_only: self.read_bool("DepthStencilAttachment::read_only")?,
            depth_load: self.read_load_op("DepthStencilAttachment::depth_load")?,
            depth_store: self.read_store_op("DepthStencilAttachment::depth_store")?,
            stencil_load: self.read_load_op("DepthStencilAttachment::stencil_load")?,
            stencil_store: self.read_store_op("DepthStencilAttachment::stencil_store")?,
            clear: self.read_clear_value()?,
        })
    }

    fn read_compare_op(&mut self, field: &'static str) -> Result<CompareOp, DecodeError> {
        let code = self.read_u8()?;
        tag::compare_op_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_primitive_topology(
        &mut self,
        field: &'static str,
    ) -> Result<PrimitiveTopology, DecodeError> {
        let code = self.read_u8()?;
        tag::primitive_topology_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_front_face(&mut self, field: &'static str) -> Result<FrontFace, DecodeError> {
        let code = self.read_u8()?;
        tag::front_face_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_cull_mode(&mut self, field: &'static str) -> Result<CullMode, DecodeError> {
        let code = self.read_u8()?;
        tag::cull_mode_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_polygon_mode(&mut self, field: &'static str) -> Result<PolygonMode, DecodeError> {
        let code = self.read_u8()?;
        tag::polygon_mode_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_stencil_op(&mut self, field: &'static str) -> Result<StencilOp, DecodeError> {
        let code = self.read_u8()?;
        tag::stencil_op_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_blend_factor(&mut self, field: &'static str) -> Result<BlendFactor, DecodeError> {
        let code = self.read_u8()?;
        tag::blend_factor_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    fn read_blend_op(&mut self, field: &'static str) -> Result<BlendOp, DecodeError> {
        let code = self.read_u8()?;
        tag::blend_op_from_code(code).ok_or(DecodeError::InvalidEnum {
            field,
            code: code.into(),
        })
    }

    /// A [`ColorWrites`] word, through `from_bits` and never `from_bits_truncate`
    /// — the rule every bitflags field on this stream follows. A channel bit no
    /// flag claims is a build that knows a write mask this one does not, and
    /// dropping it would open a channel the caller meant closed, or close one it
    /// meant open.
    fn read_color_writes(&mut self, field: &'static str) -> Result<ColorWrites, DecodeError> {
        let bits = self.read_u32()?;
        ColorWrites::from_bits(bits).ok_or(DecodeError::InvalidEnum {
            field,
            code: bits.into(),
        })
    }

    /// One [`PrimitiveState`], in the order the struct declares its fields.
    ///
    /// Four leaf enums and a `bool`, each named for its own field so a byte read
    /// out of position is an error against the field it belongs to rather than a
    /// silently valid variant of the wrong one.
    pub(super) fn read_primitive_state(&mut self) -> Result<PrimitiveState, DecodeError> {
        Ok(PrimitiveState {
            topology: self.read_primitive_topology("PrimitiveState::topology")?,
            front_face: self.read_front_face("PrimitiveState::front_face")?,
            cull_mode: self.read_cull_mode("PrimitiveState::cull_mode")?,
            polygon_mode: self.read_polygon_mode("PrimitiveState::polygon_mode")?,
            depth_clamp: self.read_bool("PrimitiveState::depth_clamp")?,
        })
    }

    /// One [`StencilFaceState`]: compare, then the three [`StencilOp`]s in the
    /// struct's order. Spelled out because the three ops are the same table three
    /// times, and any two read in the wrong order still decodes to a face state.
    fn read_stencil_face_state(&mut self) -> Result<StencilFaceState, DecodeError> {
        Ok(StencilFaceState {
            compare: self.read_compare_op("StencilFaceState::compare")?,
            fail_op: self.read_stencil_op("StencilFaceState::fail_op")?,
            depth_fail_op: self.read_stencil_op("StencilFaceState::depth_fail_op")?,
            pass_op: self.read_stencil_op("StencilFaceState::pass_op")?,
        })
    }

    /// One [`DepthStencilState`] — the deepest optional chain on the seam.
    ///
    /// The stencil is behind a presence byte, and its `front` and `back` are read
    /// in that order so a front/back swap is visible; the two masks and the bias
    /// follow — an `i32` constant, then two floats, which is the shape
    /// [`STREAM_VERSION`](tag::STREAM_VERSION) `6` names. **No reference:** the value a draw compares
    /// against is pass state on the seam, carried by
    /// [`Command::SetStencilReference`](crate::Command::SetStencilReference) and
    /// by nothing else.
    pub(super) fn read_depth_stencil_state(&mut self) -> Result<DepthStencilState, DecodeError> {
        let format = self.read_format("DepthStencilState::format")?;
        let depth_write = self.read_bool("DepthStencilState::depth_write")?;
        let depth_compare = self.read_compare_op("DepthStencilState::depth_compare")?;
        let stencil = if self.read_present("DepthStencilState::stencil")? {
            let front = self.read_stencil_face_state()?;
            let back = self.read_stencil_face_state()?;
            let read_mask = self.read_u32()?;
            let write_mask = self.read_u32()?;
            Some(StencilState {
                front,
                back,
                read_mask,
                write_mask,
            })
        } else {
            None
        };
        let bias = DepthBias {
            constant: self.read_i32()?,
            slope_scale: self.read_f32()?,
            clamp: self.read_f32()?,
        };
        Ok(DepthStencilState {
            format,
            depth_write,
            depth_compare,
            stencil,
            bias,
        })
    }

    /// One [`MultisampleState`]: the sample count, then the coverage flag, with
    /// no sample-mask word between them — the seam has none, so neither does the
    /// wire. See [`STREAM_VERSION`](tag::STREAM_VERSION) for why removing it is
    /// a version bump.
    pub(super) fn read_multisample_state(&mut self) -> Result<MultisampleState, DecodeError> {
        Ok(MultisampleState {
            samples: self.read_u32()?,
            alpha_to_coverage: self.read_bool("MultisampleState::alpha_to_coverage")?,
        })
    }

    /// One [`BlendState`]: colour source/dest/op, then alpha source/dest/op, in
    /// the struct's order — six leaf codes any two of which read in the wrong
    /// order still decodes to a blend state.
    fn read_blend_state(&mut self) -> Result<BlendState, DecodeError> {
        Ok(BlendState {
            color_src: self.read_blend_factor("BlendState::color_src")?,
            color_dst: self.read_blend_factor("BlendState::color_dst")?,
            color_op: self.read_blend_op("BlendState::color_op")?,
            alpha_src: self.read_blend_factor("BlendState::alpha_src")?,
            alpha_dst: self.read_blend_factor("BlendState::alpha_dst")?,
            alpha_op: self.read_blend_op("BlendState::alpha_op")?,
        })
    }

    /// One [`ColorTargetState`]: format, an optional blend behind a presence
    /// byte, and the [`ColorWrites`] mask.
    pub(super) fn read_color_target_state(&mut self) -> Result<ColorTargetState, DecodeError> {
        let format = self.read_format("ColorTargetState::format")?;
        let blend = if self.read_present("ColorTargetState::blend")? {
            Some(self.read_blend_state()?)
        } else {
            None
        };
        let write_mask = self.read_color_writes("ColorTargetState::write_mask")?;
        Ok(ColorTargetState {
            format,
            blend,
            write_mask,
        })
    }
}
