//! Encoder state, render and compute passes, queries, and draw encoders on [`StreamWriter`].

use core::ops::Range;

use crcbl_hal::{
    BindGroupHandle, BufferHandle, CommandBufferHandle, CommandEncoderDesc, ComputePassDesc,
    ComputePipelineHandle, GraphicsPipelineHandle, IndexFormat, PipelineLayoutHandle,
    QuerySetHandle, Rect2d, RenderPassDesc, ShaderStages, Viewport,
};

use super::StreamWriter;
use crate::tag;

impl StreamWriter {
    // ── Encoder state ────────────────────────────────────────────────────────

    /// [`begin_debug_label`](crcbl_hal::CommandEncoder::begin_debug_label) — the
    /// region name, which the replayer pushes onto whichever scope is open. See
    /// [`Command::BeginDebugLabel`](crate::Command::BeginDebugLabel).
    pub fn begin_debug_label(&mut self, label: &str) -> u64 {
        let sequence = self.push_tag(tag::BEGIN_DEBUG_LABEL_TAG);
        self.bytes.put_bytes(label.as_bytes());
        sequence
    }

    /// [`end_debug_label`](crcbl_hal::CommandEncoder::end_debug_label).
    ///
    /// Body-less: it closes the region
    /// [`begin_debug_label`](Self::begin_debug_label) opened, without naming it.
    pub fn end_debug_label(&mut self) -> u64 {
        self.push_tag(tag::END_DEBUG_LABEL_TAG)
    }

    /// [`insert_debug_marker`](crcbl_hal::CommandEncoder::insert_debug_marker) —
    /// the marker name, carried exactly as
    /// [`begin_debug_label`](Self::begin_debug_label)'s is; only the tag says
    /// which of the two the replayer calls. See
    /// [`Command::InsertDebugMarker`](crate::Command::InsertDebugMarker).
    pub fn insert_debug_marker(&mut self, label: &str) -> u64 {
        let sequence = self.push_tag(tag::INSERT_DEBUG_MARKER_TAG);
        self.bytes.put_bytes(label.as_bytes());
        sequence
    }

    /// [`begin_render_pass`](crcbl_hal::CommandEncoder::begin_render_pass).
    pub fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::BEGIN_RENDER_PASS_TAG);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_count(desc.color_attachments.len());
        for attachment in desc.color_attachments {
            self.bytes.put_color_attachment(attachment);
        }
        match &desc.depth_stencil_attachment {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(attachment) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_depth_stencil_attachment(attachment);
            }
        }
        self.bytes.put_rect(desc.render_area);
        self.bytes.put_timestamp_writes(desc.timestamp_writes);
        sequence
    }

    /// [`bind_graphics_pipeline`](crcbl_hal::CommandEncoder::bind_graphics_pipeline).
    pub fn bind_graphics_pipeline(&mut self, pipeline: GraphicsPipelineHandle) -> u64 {
        let sequence = self.push_tag(tag::BIND_GRAPHICS_PIPELINE_TAG);
        self.bytes.put_handle(pipeline);
        sequence
    }

    /// [`set_viewport`](crcbl_hal::CommandEncoder::set_viewport), on the open
    /// render pass — the whole of [`Viewport`] in declaration order: the
    /// rectangle's four floats, then the depth range's two. See
    /// [`Command::SetViewport`](crate::Command::SetViewport).
    pub fn set_viewport(&mut self, viewport: &Viewport) -> u64 {
        let sequence = self.push_tag(tag::SET_VIEWPORT_TAG);
        self.bytes.put_f32(viewport.x);
        self.bytes.put_f32(viewport.y);
        self.bytes.put_f32(viewport.width);
        self.bytes.put_f32(viewport.height);
        self.bytes.put_f32(viewport.depth_min);
        self.bytes.put_f32(viewport.depth_max);
        sequence
    }

    /// [`set_scissor`](crcbl_hal::CommandEncoder::set_scissor), on the open render
    /// pass — the whole of [`Rect2d`], the same primitive `begin_render_pass`'
    /// `render_area` uses. See [`Command::SetScissor`](crate::Command::SetScissor).
    pub fn set_scissor(&mut self, rect: &Rect2d) -> u64 {
        let sequence = self.push_tag(tag::SET_SCISSOR_TAG);
        self.bytes.put_rect(*rect);
        sequence
    }

    /// [`set_stencil_reference`](crcbl_hal::CommandEncoder::set_stencil_reference),
    /// on the open render pass — the whole `u32`, which is what WebGPU's
    /// `GPUStencilValue` is too. See
    /// [`Command::SetStencilReference`](crate::Command::SetStencilReference).
    pub fn set_stencil_reference(&mut self, reference: u32) -> u64 {
        let sequence = self.push_tag(tag::SET_STENCIL_REFERENCE_TAG);
        self.bytes.put_u32(reference);
        sequence
    }

    /// [`bind_index_buffer`](crcbl_hal::CommandEncoder::bind_index_buffer), on the
    /// open render pass — the buffer, its byte offset, then the index-format code.
    /// See [`Command::BindIndexBuffer`](crate::Command::BindIndexBuffer).
    pub fn bind_index_buffer(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        format: IndexFormat,
    ) -> u64 {
        let sequence = self.push_tag(tag::BIND_INDEX_BUFFER_TAG);
        self.bytes.put_handle(buffer);
        self.bytes.put_u64(offset);
        self.bytes.put_u8(tag::index_format_code(format));
        sequence
    }

    /// [`bind_group`](crcbl_hal::CommandEncoder::bind_group).
    ///
    /// Fields go on the wire in the order the HAL call takes them, `layout`
    /// included and last, so the two cannot drift apart unnoticed.
    pub fn bind_group(
        &mut self,
        slot: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) -> u64 {
        let sequence = self.push_tag(tag::BIND_GROUP_TAG);
        self.bytes.put_u32(slot);
        self.bytes.put_handle(group);
        self.bytes.put_count(dynamic_offsets.len());
        for offset in dynamic_offsets {
            self.bytes.put_u32(*offset);
        }
        self.bytes.put_handle(layout);
        sequence
    }

    /// [`push_constants`](crcbl_hal::CommandEncoder::push_constants).
    ///
    /// `layout` is last, as in the HAL call; see [`bind_group`](Self::bind_group).
    pub fn push_constants(
        &mut self,
        stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) -> u64 {
        let sequence = self.push_tag(tag::PUSH_CONSTANTS_TAG);
        self.bytes.put_u32(stages.bits());
        self.bytes.put_u32(offset);
        self.bytes.put_bytes(data);
        self.bytes.put_handle(layout);
        sequence
    }

    /// [`Device::create_command_encoder`](crcbl_hal::Device::create_command_encoder).
    ///
    /// **No handle on the wire.** The encoder is the replayer's implicit-current
    /// one, exactly as `crcbl-hal`'s recording methods assume no encoder
    /// receiver — so nothing is allocated here, unlike every `create_*`. The
    /// command buffer it will yield is named by [`finish`](Self::finish).
    ///
    /// **`queue` crosses and selects no queue.** WebGPU has one implicit queue,
    /// so the handle is carried for a transposition to be visible and dropped by
    /// the replayer — see [`Command::CreateCommandEncoder`](crate::Command::CreateCommandEncoder).
    pub fn create_command_encoder(&mut self, desc: &CommandEncoderDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::CREATE_COMMAND_ENCODER_TAG);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_handle(desc.queue);
        sequence
    }

    /// [`end_render_pass`](crcbl_hal::CommandEncoder::end_render_pass).
    ///
    /// Body-less, on the implicit-current encoder: it closes the pass
    /// [`begin_render_pass`](Self::begin_render_pass) opened.
    pub fn end_render_pass(&mut self) -> u64 {
        self.push_tag(tag::END_RENDER_PASS_TAG)
    }

    /// [`begin_compute_pass`](crcbl_hal::CommandEncoder::begin_compute_pass).
    ///
    /// The whole of [`ComputePassDesc`], which is a label and the two queries
    /// the pass is bracketed by — compute has no attachments.
    pub fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::BEGIN_COMPUTE_PASS_TAG);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_timestamp_writes(desc.timestamp_writes);
        sequence
    }

    /// [`bind_compute_pipeline`](crcbl_hal::CommandEncoder::bind_compute_pipeline).
    pub fn bind_compute_pipeline(&mut self, pipeline: ComputePipelineHandle) -> u64 {
        let sequence = self.push_tag(tag::BIND_COMPUTE_PIPELINE_TAG);
        self.bytes.put_handle(pipeline);
        sequence
    }

    /// [`dispatch`](crcbl_hal::CommandEncoder::dispatch) — the three workgroup
    /// counts, in the order the HAL call takes them.
    pub fn dispatch(&mut self, x: u32, y: u32, z: u32) -> u64 {
        let sequence = self.push_tag(tag::DISPATCH_TAG);
        self.bytes.put_u32(x);
        self.bytes.put_u32(y);
        self.bytes.put_u32(z);
        sequence
    }

    /// [`dispatch_indirect`](crcbl_hal::CommandEncoder::dispatch_indirect), on
    /// the open compute pass — the argument buffer, then its byte offset.
    ///
    /// No count and no stride, unlike the indirect draws: WebGPU's
    /// `dispatchWorkgroupsIndirect` is a single dispatch and so is the HAL call,
    /// so there is nothing for the replayer to unroll. See
    /// [`Command::DispatchIndirect`](crate::Command::DispatchIndirect).
    pub fn dispatch_indirect(&mut self, buffer: BufferHandle, offset: u64) -> u64 {
        let sequence = self.push_tag(tag::DISPATCH_INDIRECT_TAG);
        self.bytes.put_handle(buffer);
        self.bytes.put_u64(offset);
        sequence
    }

    /// [`end_compute_pass`](crcbl_hal::CommandEncoder::end_compute_pass).
    ///
    /// Body-less, on the implicit-current encoder: it closes the pass
    /// [`begin_compute_pass`](Self::begin_compute_pass) opened.
    pub fn end_compute_pass(&mut self) -> u64 {
        self.push_tag(tag::END_COMPUTE_PASS_TAG)
    }

    // ── Queries ──────────────────────────────────────────────────────────────

    /// [`reset_query_set`](crcbl_hal::CommandEncoder::reset_query_set), on the
    /// implicit-current encoder — **the documented no-op**.
    ///
    /// The range crosses as a first index and a count rather than as a pair, so
    /// an empty range is `0` rather than something a decoder has to check for
    /// inversion, and so it is the same shape
    /// [`resolve_query_set`](Self::resolve_query_set) carries. See
    /// [`Command::ResetQuerySet`](crate::Command::ResetQuerySet) for why a
    /// command WebGPU cannot perform is still written.
    pub fn reset_query_set(&mut self, set: QuerySetHandle, range: Range<u32>) -> u64 {
        let sequence = self.push_tag(tag::RESET_QUERY_SET_TAG);
        self.bytes.put_handle(set);
        self.bytes.put_u32(range.start);
        self.bytes.put_u32(range.end.saturating_sub(range.start));
        sequence
    }

    /// [`resolve_query_set`](crcbl_hal::CommandEncoder::resolve_query_set), on
    /// the implicit-current encoder.
    ///
    /// The whole call: the set, the range as a first index and a count, then the
    /// destination and its byte offset. Nothing is checked here — the two rules
    /// WebGPU imposes on the destination are the replayer's, which is where the
    /// buffer's usage bits actually are; see
    /// [`Command::ResolveQuerySet`](crate::Command::ResolveQuerySet).
    pub fn resolve_query_set(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) -> u64 {
        let sequence = self.push_tag(tag::RESOLVE_QUERY_SET_TAG);
        self.bytes.put_handle(set);
        self.bytes.put_u32(range.start);
        self.bytes.put_u32(range.end.saturating_sub(range.start));
        self.bytes.put_handle(dst);
        self.bytes.put_u64(dst_offset);
        sequence
    }

    /// [`Device::query_results`](crcbl_hal::Device::query_results).
    ///
    /// **Answered**, so it goes through
    /// [`StreamChannel::encode_awaited`](crate::web::StreamChannel::encode_awaited)
    /// for [`poll_readback`](Self::poll_readback)'s reason: the
    /// [`Reply::QueryResults`](crate::Reply::QueryResults) naming the returned
    /// sequence is refused, whole buffer at a time, unless something is already
    /// waiting on it.
    ///
    /// `query_count` is the caller's `out.len()`. See
    /// [`Command::QueryResults`](crate::Command::QueryResults) for why the
    /// replayer needs a resolve, a copy and a map to serve it.
    pub fn query_results(
        &mut self,
        set: QuerySetHandle,
        first_query: u32,
        query_count: u32,
    ) -> u64 {
        let sequence = self.push_tag(tag::QUERY_RESULTS_TAG);
        self.bytes.put_handle(set);
        self.bytes.put_u32(first_query);
        self.bytes.put_u32(query_count);
        sequence
    }

    /// [`finish`](crcbl_hal::CommandEncoder::finish) — consumes the
    /// implicit-current encoder and produces the command buffer.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason: the [`CommandBufferHandle`] is caller-allocated, and the replayer
    /// files `encoder.finish()` under it.
    pub fn finish(&mut self, command_buffer: CommandBufferHandle) -> u64 {
        let sequence = self.push_tag(tag::FINISH_TAG);
        self.bytes.put_handle(command_buffer);
        sequence
    }

    // ── Draws ────────────────────────────────────────────────────────────────

    /// [`draw`](crcbl_hal::CommandEncoder::draw).
    pub fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) -> u64 {
        let sequence = self.push_tag(tag::DRAW_TAG);
        self.bytes.put_u32(vertices.start);
        self.bytes.put_u32(vertices.end);
        self.bytes.put_u32(instances.start);
        self.bytes.put_u32(instances.end);
        sequence
    }

    /// [`draw_indexed`](crcbl_hal::CommandEncoder::draw_indexed), on the open
    /// render pass — the index range's start and end, the signed `base_vertex`,
    /// then the instance range's start and end. `base_vertex` sits between the two
    /// ranges exactly as the HAL call takes it. See
    /// [`Command::DrawIndexed`](crate::Command::DrawIndexed).
    pub fn draw_indexed(
        &mut self,
        indices: Range<u32>,
        base_vertex: i32,
        instances: Range<u32>,
    ) -> u64 {
        let sequence = self.push_tag(tag::DRAW_INDEXED_TAG);
        self.bytes.put_u32(indices.start);
        self.bytes.put_u32(indices.end);
        self.bytes.put_i32(base_vertex);
        self.bytes.put_u32(instances.start);
        self.bytes.put_u32(instances.end);
        sequence
    }

    /// [`draw_indirect`](crcbl_hal::CommandEncoder::draw_indirect), on the open
    /// render pass — the argument buffer, its byte offset, the CPU-known
    /// `draw_count`, then the `stride`. The replayer unrolls the count into that
    /// many single-draw WebGPU calls. See
    /// [`Command::DrawIndirect`](crate::Command::DrawIndirect).
    pub fn draw_indirect(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        draw_count: u32,
        stride: u32,
    ) -> u64 {
        let sequence = self.push_tag(tag::DRAW_INDIRECT_TAG);
        self.bytes.put_handle(buffer);
        self.bytes.put_u64(offset);
        self.bytes.put_u32(draw_count);
        self.bytes.put_u32(stride);
        sequence
    }

    /// [`draw_indexed_indirect`](crcbl_hal::CommandEncoder::draw_indexed_indirect),
    /// on the open render pass — the same four fields
    /// [`draw_indirect`](Self::draw_indirect) carries, in the same order; only the
    /// argument layout the replayer's single-draw call reads differs. See
    /// [`Command::DrawIndexedIndirect`](crate::Command::DrawIndexedIndirect).
    pub fn draw_indexed_indirect(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        draw_count: u32,
        stride: u32,
    ) -> u64 {
        let sequence = self.push_tag(tag::DRAW_INDEXED_INDIRECT_TAG);
        self.bytes.put_handle(buffer);
        self.bytes.put_u64(offset);
        self.bytes.put_u32(draw_count);
        self.bytes.put_u32(stride);
        sequence
    }
}
