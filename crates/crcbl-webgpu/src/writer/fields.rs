//! The command stream's own [`ByteWriter`] field writers.
//!
//! [`ByteWriter`] and its primitives live in [`crate::bytes`], shared with the
//! reply direction; these are shaped by `crcbl-hal`'s descriptors and belong to
//! the command stream alone. Each is the exact counterpart of a `read_*` in
//! [`crate::reader`], which is the pairing the round-trip suite exists to hold.

use crcbl_hal::{
    BindGroupEntry, BindGroupLayoutEntry, BindingKind, BindingResource, BlendState, BufferBarrier,
    ClearValue, ColorAttachment, ColorTargetState, DepthStencilAttachment, DepthStencilState,
    Extent3d, ImageBarrier, ImageSubresourceLayers, ImageSubresourceRange, MultisampleState,
    Offset3d, PassTimestampWrites, PrimitiveState, QueueTransfer, Rect2d, SemaphoreSignal,
    SemaphoreWait, StencilFaceState,
};

use crate::bytes::ByteWriter;
use crate::tag;

impl ByteWriter {
    fn put_clear_value(&mut self, clear: ClearValue) {
        for channel in clear.color {
            self.put_f32(channel);
        }
        self.put_f32(clear.depth);
        self.put_u32(clear.stencil);
    }

    pub(super) fn put_rect(&mut self, rect: Rect2d) {
        self.put_i32(rect.x);
        self.put_i32(rect.y);
        self.put_u32(rect.width);
        self.put_u32(rect.height);
    }

    pub(super) fn put_extent(&mut self, extent: Extent3d) {
        self.put_u32(extent.width);
        self.put_u32(extent.height);
        self.put_u32(extent.depth_or_layers);
    }

    pub(super) fn put_subresource_range(&mut self, range: ImageSubresourceRange) {
        self.put_u32(range.aspect.bits());
        self.put_u32(range.base_mip);
        self.put_u32(range.mip_count);
        self.put_u32(range.base_layer);
        self.put_u32(range.layer_count);
    }

    /// One [`ImageSubresourceLayers`] — a single mip level across a layer range,
    /// which is what a copy addresses, distinct from the full range above. The
    /// aspect rides the same `bits()` primitive every bitflags field on this
    /// stream uses, so a plane no aspect claims is refused by the reader rather
    /// than truncated.
    pub(super) fn put_subresource_layers(&mut self, layers: ImageSubresourceLayers) {
        self.put_u32(layers.aspect.bits());
        self.put_u32(layers.mip);
        self.put_u32(layers.base_layer);
        self.put_u32(layers.layer_count);
    }

    /// One [`Offset3d`], as three signed texel offsets — `x`, `y`, `z` — through
    /// [`put_i32`](Self::put_i32), the same primitive [`put_rect`](Self::put_rect)
    /// uses for a rectangle's origin.
    pub(super) fn put_offset(&mut self, offset: Offset3d) {
        self.put_i32(offset.x);
        self.put_i32(offset.y);
        self.put_i32(offset.z);
    }

    /// One [`SemaphoreWait`]: the handle, then the `u64` value. Shared by
    /// [`SubmitInfo::waits`](crcbl_hal::SubmitInfo::waits) and
    /// [`ReadbackDesc::after`](crcbl_hal::ReadbackDesc::after), which carry the
    /// same pair. The replayer refuses any of these WebGPU cannot express, but
    /// the pair still crosses whole so it round-trips in Rust.
    pub(super) fn put_semaphore_wait(&mut self, wait: SemaphoreWait) {
        self.put_handle(wait.semaphore);
        self.put_u64(wait.value);
    }

    /// One [`SemaphoreSignal`], on [`put_semaphore_wait`](Self::put_semaphore_wait)'s
    /// terms — a handle and a `u64` value, its own writer only because the HAL
    /// keeps `SemaphoreSignal` and `SemaphoreWait` distinct.
    pub(super) fn put_semaphore_signal(&mut self, signal: SemaphoreSignal) {
        self.put_handle(signal.semaphore);
        self.put_u64(signal.value);
    }

    /// A barrier's optional [`QueueTransfer`]: a presence byte, then the
    /// releasing and acquiring queue handles if present. The house rule for an
    /// optional field that is not a handle — a `Some` names a queue-family
    /// transfer WebGPU has no queue to honour, but it crosses whole so the batch
    /// round-trips, exactly as a [`ReadbackDesc::after`](crcbl_hal::ReadbackDesc::after)
    /// semaphore does.
    fn put_queue_transfer(&mut self, transfer: Option<QueueTransfer>) {
        match transfer {
            None => self.put_u8(tag::ABSENT),
            Some(transfer) => {
                self.put_u8(tag::PRESENT);
                self.put_handle(transfer.from);
                self.put_handle(transfer.to);
            }
        }
    }

    /// One [`BufferBarrier`]: the buffer, its `from`/`to` states as codes, then
    /// the optional queue transfer.
    pub(super) fn put_buffer_barrier(&mut self, barrier: &BufferBarrier) {
        self.put_handle(barrier.buffer);
        self.put_u8(tag::resource_state_code(barrier.from));
        self.put_u8(tag::resource_state_code(barrier.to));
        self.put_queue_transfer(barrier.queue_transfer);
    }

    /// One [`ImageBarrier`]: the image, the subresource range it covers, its
    /// `from`/`to` states as codes, then the optional queue transfer. The range
    /// rides the same [`put_subresource_range`](Self::put_subresource_range) every
    /// image command on this stream uses.
    pub(super) fn put_image_barrier(&mut self, barrier: &ImageBarrier) {
        self.put_handle(barrier.image);
        self.put_subresource_range(barrier.range);
        self.put_u8(tag::resource_state_code(barrier.from));
        self.put_u8(tag::resource_state_code(barrier.to));
        self.put_queue_transfer(barrier.queue_transfer);
    }

    pub(super) fn put_color_attachment(&mut self, attachment: &ColorAttachment) {
        self.put_handle(attachment.view);
        self.put_opt_handle(attachment.resolve);
        self.put_u8(tag::load_op_code(attachment.load));
        self.put_u8(tag::store_op_code(attachment.store));
        self.put_clear_value(attachment.clear);
    }

    /// One [`BindingKind`]: its code, then that variant's own fields.
    ///
    /// A code plus a body rather than a code alone, because this is the one HAL
    /// enum on this stream whose variants carry data — and the bodies are
    /// different lengths, which is what makes the code byte load-bearing for the
    /// *cursor* and not only for the meaning. A reader that folded two codes
    /// together would go on to read the wrong number of bytes and land inside
    /// the next entry.
    fn put_binding_kind(&mut self, kind: BindingKind) {
        self.put_u8(tag::binding_kind_code(kind));
        match kind {
            BindingKind::UniformBuffer { dynamic } => self.put_bool(dynamic),
            BindingKind::StorageBuffer {
                read_only,
                dynamic,
                stride,
            } => {
                self.put_bool(read_only);
                self.put_bool(dynamic);
                self.put_u32(stride);
            }
            BindingKind::SampledImage {
                view_type,
                sample_type,
            } => {
                self.put_u8(tag::image_view_type_code(view_type));
                self.put_u8(tag::sample_type_code(sample_type));
            }
            BindingKind::StorageImage {
                read_only,
                view_type,
                format,
            } => {
                self.put_bool(read_only);
                self.put_u8(tag::image_view_type_code(view_type));
                self.put_u8(tag::format_code(format));
            }
            BindingKind::Sampler { comparison } => self.put_bool(comparison),
        }
    }

    /// One [`BindGroupLayoutEntry`], in the order the struct declares its fields.
    ///
    /// **`count` and `flags` cross verbatim**, sentinel and all. `count`'s
    /// [`u32::MAX`] means "as many as this device can" and is resolved through
    /// [`BindGroupLayoutEntry::resolved_count`](crcbl_hal::BindGroupLayoutEntry::resolved_count)
    /// against a device's own limits — which is the far side's, not this one's,
    /// exactly as `docs/browser.md` requires of every sentinel.
    pub(super) fn put_bind_group_layout_entry(&mut self, entry: &BindGroupLayoutEntry) {
        self.put_u32(entry.binding);
        self.put_u32(entry.visibility.bits());
        self.put_binding_kind(entry.kind);
        self.put_u32(entry.count);
        self.put_u32(entry.flags.bits());
    }

    /// One [`BindingResource`]: its code, then that variant's own fields.
    ///
    /// A code plus a body, and the second such shape on this stream after
    /// [`BindingKind`] — the codes are load-bearing for the *cursor* as well as
    /// for the meaning, because [`BindingResource::Buffer`] carries sixteen bytes
    /// the other two do not. See [`tag::binding_resource_code`].
    fn put_binding_resource(&mut self, resource: BindingResource) {
        self.put_u8(tag::binding_resource_code(resource));
        match resource {
            BindingResource::Buffer {
                buffer,
                offset,
                size,
            } => {
                self.put_handle(buffer);
                self.put_u64(offset);
                self.put_u64(size);
            }
            BindingResource::ImageView(view) => self.put_handle(view),
            BindingResource::Sampler(sampler) => self.put_handle(sampler),
        }
    }

    /// One [`BindGroupEntry`], in the order the struct declares its fields.
    ///
    /// `array_index` crosses beside `binding` and is not folded into it: it is the
    /// bindless write path, and two entries that share a binding and differ only
    /// in it are two distinct assignments the wire must keep apart.
    pub(super) fn put_bind_group_entry(&mut self, entry: &BindGroupEntry) {
        self.put_u32(entry.binding);
        self.put_u32(entry.array_index);
        self.put_binding_resource(entry.resource);
    }

    /// The optional [`PassTimestampWrites`] a pass descriptor ends with.
    ///
    /// A presence byte then, when present, the set and the two query indices —
    /// the convention every other optional non-handle field on this wire uses.
    /// Shared by both pass commands so the two cannot encode it differently.
    pub(super) fn put_timestamp_writes(&mut self, writes: Option<PassTimestampWrites>) {
        match writes {
            None => self.put_u8(tag::ABSENT),
            Some(writes) => {
                self.put_u8(tag::PRESENT);
                self.put_handle(writes.set);
                self.put_u32(writes.beginning_of_pass);
                self.put_u32(writes.end_of_pass);
            }
        }
    }

    pub(super) fn put_depth_stencil_attachment(&mut self, attachment: &DepthStencilAttachment) {
        self.put_handle(attachment.view);
        self.put_bool(attachment.read_only);
        self.put_u8(tag::load_op_code(attachment.depth_load));
        self.put_u8(tag::store_op_code(attachment.depth_store));
        self.put_u8(tag::load_op_code(attachment.stencil_load));
        self.put_u8(tag::store_op_code(attachment.stencil_store));
        self.put_clear_value(attachment.clear);
    }

    /// One [`PrimitiveState`], in the order the struct declares its fields.
    ///
    /// Four leaf enums and a `bool`, all leaf codes: the topology, the winding,
    /// the cull mode and the fill mode each go over as their own table's code, so
    /// a byte read out of position lands on a real variant of the wrong field
    /// rather than on an error — which is what makes the field order load-bearing
    /// and why it is spelled out one line at a time.
    pub(super) fn put_primitive_state(&mut self, primitive: &PrimitiveState) {
        self.put_u8(tag::primitive_topology_code(primitive.topology));
        self.put_u8(tag::front_face_code(primitive.front_face));
        self.put_u8(tag::cull_mode_code(primitive.cull_mode));
        self.put_u8(tag::polygon_mode_code(primitive.polygon_mode));
        self.put_bool(primitive.depth_clamp);
    }

    /// One [`StencilFaceState`]: its compare op, then its three
    /// [`StencilOp`](crcbl_hal::StencilOp)s in
    /// the order the struct declares them — `fail_op`, `depth_fail_op`, `pass_op`.
    ///
    /// The three ops are the same table three times in a row, so their order is
    /// pinned here the way the sampler's three filters are: any two read in the
    /// wrong order still decodes to a face state that writes the stencil buffer
    /// the wrong way.
    fn put_stencil_face_state(&mut self, face: &StencilFaceState) {
        self.put_u8(tag::compare_op_code(face.compare));
        self.put_u8(tag::stencil_op_code(face.fail_op));
        self.put_u8(tag::stencil_op_code(face.depth_fail_op));
        self.put_u8(tag::stencil_op_code(face.pass_op));
    }

    /// One [`DepthStencilState`], in the order the struct declares its fields.
    ///
    /// **The deepest optional chain on the seam.** The stencil rides a presence
    /// byte — the house rule for an optional field that is not a handle — and,
    /// when present, its `front` and `back` faces go over in that order, distinct
    /// so a front/back swap is visible, followed by the three masks. The bias
    /// closes it out: an `i32` constant — the count `GPUDepthBias` is, see
    /// [`DepthBias::constant`](crcbl_hal::DepthBias::constant) — and then its
    /// two floats, as bit patterns through [`f32::to_le_bytes`] like every float
    /// on this stream. The constant was an `f32` until
    /// [`STREAM_VERSION`](tag::STREAM_VERSION) `6`, which is why that word moved
    /// with it: the four bytes stay four bytes and mean something else, so
    /// nothing but the version could refuse an older decoder's reading of them.
    ///
    /// **There is no stencil `reference` on the wire.** WebGPU has no such
    /// pipeline member and neither does the seam — the value a draw compares
    /// against is pass state, and
    /// [`set_stencil_reference`](super::StreamWriter::set_stencil_reference) is the only thing
    /// that carries it. The stencil block therefore ends at `write_mask`, and
    /// the bias follows immediately; see
    /// [`STREAM_VERSION`](tag::STREAM_VERSION), which this moved.
    pub(super) fn put_depth_stencil_state(&mut self, state: &DepthStencilState) {
        self.put_u8(tag::format_code(state.format));
        self.put_bool(state.depth_write);
        self.put_u8(tag::compare_op_code(state.depth_compare));
        match &state.stencil {
            None => self.put_u8(tag::ABSENT),
            Some(stencil) => {
                self.put_u8(tag::PRESENT);
                self.put_stencil_face_state(&stencil.front);
                self.put_stencil_face_state(&stencil.back);
                self.put_u32(stencil.read_mask);
                self.put_u32(stencil.write_mask);
            }
        }
        self.put_i32(state.bias.constant);
        self.put_f32(state.bias.slope_scale);
        self.put_f32(state.bias.clamp);
    }

    /// One [`MultisampleState`], in the order the struct declares its fields.
    ///
    /// A `u32` count and a coverage flag, with **no sample mask between them**:
    /// the seam dropped that word, so the replayer fills
    /// `GPUMultisampleState.mask` with every bit itself. An older decoder would
    /// read the count's four bytes and then take the `alpha_to_coverage` byte
    /// and three bytes of the next field as a mask, which is why
    /// [`STREAM_VERSION`](tag::STREAM_VERSION) moved with it.
    pub(super) fn put_multisample_state(&mut self, multisample: &MultisampleState) {
        self.put_u32(multisample.samples);
        self.put_bool(multisample.alpha_to_coverage);
    }

    /// One [`BlendState`]: colour source/dest/op, then alpha source/dest/op.
    ///
    /// Four [`BlendFactor`](crcbl_hal::BlendFactor) codes and two
    /// [`BlendOp`](crcbl_hal::BlendOp) codes interleaved, all from tables whose
    /// unclaimed codes the reader refuses. The order is the struct's, and it is
    /// load-bearing for the same reason the sampler's is: every one of the six is
    /// a value the other five could hold, so the *colour* half read as the
    /// *alpha* half still builds a target that blends with the wrong equation.
    fn put_blend_state(&mut self, blend: &BlendState) {
        self.put_u8(tag::blend_factor_code(blend.color_src));
        self.put_u8(tag::blend_factor_code(blend.color_dst));
        self.put_u8(tag::blend_op_code(blend.color_op));
        self.put_u8(tag::blend_factor_code(blend.alpha_src));
        self.put_u8(tag::blend_factor_code(blend.alpha_dst));
        self.put_u8(tag::blend_op_code(blend.alpha_op));
    }

    /// One [`ColorTargetState`]: format, an optional blend, and the write mask.
    ///
    /// The blend rides a presence byte — the house rule — so `None` (blending
    /// disabled) is a distinct, shorter body than a `Some` and cannot be confused
    /// with an all-zero [`BlendState`]. `write_mask` crosses as its
    /// [`ColorWrites`](crcbl_hal::ColorWrites) bits, the way every bitflags field
    /// on this stream does, so a bit no channel claims is refused rather than
    /// truncated.
    pub(super) fn put_color_target_state(&mut self, target: &ColorTargetState) {
        self.put_u8(tag::format_code(target.format));
        match &target.blend {
            None => self.put_u8(tag::ABSENT),
            Some(blend) => {
                self.put_u8(tag::PRESENT);
                self.put_blend_state(blend);
            }
        }
        self.put_u32(target.write_mask.bits());
    }
}
