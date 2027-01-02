//! [`VkCommandEncoder`]: command recording, `sync2` barriers, and the
//! dynamic-rendering pass that makes a clear a real one.
//!
//! # A render pass, not `vkCmdClearColorImage`
//!
//! The Vulkan backend's ladder starts at a clear colour through the graph
//! (`docs/backends.md`). A `vkCmdClearColorImage` would put the same pixels on
//! the screen and prove almost nothing: it exercises no attachment, no load op,
//! no layout transition into `COLOR_ATTACHMENT_OPTIMAL`, and none of the
//! dynamic-rendering path everything later is built on. So
//! [`begin_render_pass`](crcbl_hal::CommandEncoder::begin_render_pass) really
//! does open a `vkCmdBeginRendering` scope with
//! [`LoadOp::Clear`](crcbl_hal::LoadOp), and the clear happens because the pass
//! loads that way.
//!
//! # One pool per encoder, recycled
//!
//! A `VkCommandPool` is externally synchronised, and [`CommandEncoder`] is
//! `Send` but not `Sync`, so a pool that belongs to exactly one encoder cannot
//! be raced on by construction. A pool is only ever in one place — an encoder,
//! a recorded command buffer in the device's table, or the device's free list —
//! and it moves between them under the device's state lock. What changed is
//! where it comes from: [`begin`](VkCommandEncoder::begin) takes a kept pool of
//! its queue family whose last submission the retire timeline has passed and
//! resets it, and creates one only when there is none. Destroying the command
//! buffer, or dropping an encoder that never finished, gives the pool back.
//! `crate::command_pools` has the rules and why a pool is not created per
//! frame.
//!
//! # The encoder remembers the pipeline layout, because the seam does not
//!
//! `vkCmdBindDescriptorSets` and `vkCmdPushConstants` both take a
//! The seam's [`bind_group`](crcbl_hal::CommandEncoder::bind_group) and
//! [`push_constants`](crcbl_hal::CommandEncoder::push_constants) now carry an
//! explicit [`PipelineLayoutHandle`] — the implicit layout inference from the
//! last bound pipeline is gone as of 2026-07-31.

use core::ops::Range;
use std::sync::Arc;

use ash::vk;
use ash::vk::Handle as _;

use crcbl_hal::{
    Barriers,
    BindGroupHandle,
    BufferCopy,
    BufferHandle,
    BufferImageCopy,
    CommandBufferHandle,
    CommandEncoder,
    CommandEncoderDesc,
    ComputePassDesc,
    ComputePipelineHandle,
    DrawIndirect,
    DrawIndirectCount,
    GraphicsPipelineHandle,
    HalError,
    ImageCopy,
    IndexFormat,
    PipelineLayoutHandle,
    QuerySetHandle,
    Rect2d,
    RenderPassDesc,
    ShaderStages,
    Viewport,
};

#[cfg(doc)]
use crcbl_hal::{
    PassStatisticsWrites,
    PassTimestampWrites,
};

use crate::conv;
use crate::device::{
    CommandBufferEntry,
    DeviceInner,
    KeptPool,
};

mod barriers;
mod bindings;
mod copies;
mod draws;
mod queries;
mod render;

/// A counted pass's statistics query, which a render pass splits into at
/// most two segments — see [`crate::statistics`].
#[derive(Clone, Copy, Debug)]
struct PassStatistics {
    raster: vk::QueryPool,
    mesh: Option<vk::QueryPool>,
    query: u32,
    segment: Segment,
}

/// Which pool a counted pass's query is active in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Segment {
    /// A render pass before its first draw.
    NotBegun,
    /// Active in the raster pool.
    Raster,
    /// Active in the mesh pool, until the pass ends.
    Mesh,
    /// Nothing active, and nothing more to count.
    Ended,
}

/// Records into one command buffer, from one pool it owns.
pub(crate) struct VkCommandEncoder {
    device: Arc<DeviceInner>,
    pool: vk::CommandPool,
    raw: vk::CommandBuffer,
    /// The queue family [`begin`](Self::begin) created [`pool`](Self::pool) on.
    ///
    /// Kept so `submit` can refuse a command buffer handed to a queue of
    /// another family. Vulkan requires the pool's family to match the queue's
    /// and says nothing about what happens otherwise, so without this the one
    /// misuse in this backend that is undefined behaviour rather than a
    /// [`HalError`] would reach the driver unremarked.
    family: u32,
    /// Set when something went wrong during recording. `finish` reports it
    /// rather than handing back a command buffer that is missing commands —
    /// a half-recorded frame that submits is far worse than one that does not.
    failed: Option<HalError>,
    /// Whether a render or compute scope is open, so `finish` can close it and
    /// complain rather than tripping a validation error at submit.
    in_render_pass: bool,
    in_compute_pass: bool,
    /// Debug label nesting, so an unbalanced label does not corrupt the
    /// capture tool's tree.
    label_depth: u32,
    /// Whether the open render pass pushed a label of its own.
    ///
    /// `begin_render_pass` pushes only when `desc.label.is_some()`, so popping
    /// on any non-zero `label_depth` closed the *caller's* enclosing
    /// `begin_debug_label` early and folded every later command into the wrong
    /// region of the capture tree. The pass has to remember whether it owns a
    /// label, not merely whether one is open.
    render_pass_label: bool,
    /// The same, for the open compute pass.
    compute_pass_label: bool,
    /// The pool and query the open pass's closing timestamp goes into, from
    /// [`PassTimestampWrites::end_of_pass`]. Vulkan takes a timestamp anywhere,
    /// so the seam's two pass boundaries are two ordinary
    /// `vkCmdWriteTimestamp2` calls — the descriptor is what says where they
    /// belong, and this is what carries the second one from the pass's opening
    /// to its close.
    pass_end_timestamp: Option<(vk::QueryPool, u32)>,
    /// The statistics query counting the open pass, from
    /// [`PassStatisticsWrites`].
    pass_statistics: Option<PassStatistics>,
    /// Raw device objects the recorded commands use; handed to the device at
    /// `finish` so a submission can keep destroyed-but-referenced objects parked
    /// in the deletion queue until it completes.
    references: Vec<u64>,
}

impl core::fmt::Debug for VkCommandEncoder {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VkCommandEncoder")
            .field("failed", &self.failed.is_some())
            .field("in_render_pass", &self.in_render_pass)
            .finish_non_exhaustive()
    }
}

impl VkCommandEncoder {
    pub(crate) fn new(device: Arc<DeviceInner>, desc: &CommandEncoderDesc<'_>) -> Self {
        let mut encoder = Self {
            device,
            pool: vk::CommandPool::null(),
            raw: vk::CommandBuffer::null(),
            // Replaced by `begin` before any recording; an encoder whose
            // `begin` failed has no pool and never reaches `finish`.
            family: u32::MAX,
            failed: None,
            in_render_pass: false,
            in_compute_pass: false,
            label_depth: 0,
            render_pass_label: false,
            compute_pass_label: false,
            pass_end_timestamp: None,
            pass_statistics: None,
            references: Vec::new(),
        };
        if let Err(error) = encoder.begin(desc) {
            encoder.failed = Some(error);
        }
        encoder
    }

    fn begin(&mut self, desc: &CommandEncoderDesc<'_>) -> Result<(), HalError> {
        let family = self.device.queue_family(desc.queue)?;
        self.family = family;
        if let Some(kept) = self.device.take_command_pool(family) {
            self.pool = kept.pool;
            self.raw = kept.buffer;
        } else {
            let info = vk::CommandPoolCreateInfo::default()
                .queue_family_index(family)
                // Every buffer from this pool is recorded once and the whole
                // pool reset after, so `TRANSIENT` is the honest hint and the
                // one that lets a driver use a bump allocator.
                .flags(vk::CommandPoolCreateFlags::TRANSIENT);
            // SAFETY: `family` is a queue family this device created a queue on.
            self.pool = unsafe { self.device.raw.create_command_pool(&info, None) }
                .map_err(|error| conv::hal_error("vkCreateCommandPool", error))?;

            let allocate = vk::CommandBufferAllocateInfo::default()
                .command_pool(self.pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1);
            // SAFETY: `self.pool` was just created by this device.
            let buffers = unsafe { self.device.raw.allocate_command_buffers(&allocate) }
                .map_err(|error| conv::hal_error("vkAllocateCommandBuffers", error))?;
            self.raw = buffers[0];
        }
        self.device.set_object_name(self.pool, desc.label);
        self.device.set_object_name(self.raw, desc.label);

        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: `self.raw` was just allocated and is not recording.
        unsafe { self.device.raw.begin_command_buffer(self.raw, &begin) }
            .map_err(|error| conv::hal_error("vkBeginCommandBuffer", error))
    }

    /// Whether *new* commands may be recorded: nothing has failed yet and there
    /// is a buffer to record into.
    fn ok(&self) -> bool {
        self.failed.is_none() && self.recording()
    }

    /// Whether there is a live command buffer at all.
    ///
    /// Distinct from [`ok`](Self::ok) on purpose. Once recording has failed, no
    /// further *commands* are emitted — but the scopes and labels already open
    /// must still be closed, because `vkEndCommandBuffer` with a
    /// `vkCmdBeginRendering` outstanding is itself a validation error, and
    /// because a label pop that never runs is a `while` loop in
    /// [`finish`](CommandEncoder::finish) that never terminates. That hang was
    /// real: `begin_render_pass(label)` followed by any failing call used to
    /// spin forever with no output.
    fn recording(&self) -> bool {
        self.raw != vk::CommandBuffer::null()
    }

    /// Records the first failure and drops every later command.
    fn fail(&mut self, error: HalError) {
        if self.failed.is_none() {
            crcbl_core::log::error!("crcbl-vk: command recording failed: {error}");
            self.failed = Some(error);
        }
    }

    /// Records a raw device object the recorded commands use. Deduplicated so a
    /// buffer bound or copied many times costs one queue extension.
    fn use_object(&mut self, raw: u64) {
        if !self.references.contains(&raw) {
            self.references.push(raw);
        }
    }
}

impl CommandEncoder for VkCommandEncoder {
    // --- debug ---

    fn begin_debug_label(&mut self, label: &str) {
        if !self.ok() {
            return;
        }
        let (Some(debug_ext), Ok(name)) = (
            self.device.debug_ext.as_ref(),
            std::ffi::CString::new(label),
        ) else {
            // Accepted and dropped without the feature, per the seam: debug
            // instrumentation degrades, it does not break.
            return;
        };
        let info = vk::DebugUtilsLabelEXT::default().label_name(&name);
        // SAFETY: `self.raw` is recording and `name` outlives the call.
        unsafe { debug_ext.cmd_begin_debug_utils_label(self.raw, &info) };
        self.label_depth += 1;
    }

    fn end_debug_label(&mut self) {
        if !self.recording() || self.label_depth == 0 {
            return;
        }
        // Decrement first and unconditionally: the count must reach zero even
        // when there is no `VK_EXT_debug_utils` to pop against, or `finish`
        // loops forever.
        self.label_depth -= 1;
        let Some(debug_ext) = self.device.debug_ext.as_ref() else {
            return;
        };
        // SAFETY: `self.raw` is recording and a label is open.
        unsafe { debug_ext.cmd_end_debug_utils_label(self.raw) };
    }

    fn insert_debug_marker(&mut self, label: &str) {
        if !self.ok() {
            return;
        }
        let (Some(debug_ext), Ok(name)) = (
            self.device.debug_ext.as_ref(),
            std::ffi::CString::new(label),
        ) else {
            return;
        };
        let info = vk::DebugUtilsLabelEXT::default().label_name(&name);
        // SAFETY: `self.raw` is recording and `name` outlives the call.
        unsafe { debug_ext.cmd_insert_debug_utils_label(self.raw, &info) };
    }

    // --- sync ---

    fn pipeline_barrier(&mut self, barriers: &Barriers<'_>) {
        self.pipeline_barrier_impl(barriers)
    }

    // --- copies ---

    fn copy_buffer_to_buffer(&mut self, copy: &BufferCopy) {
        self.copy_buffer_to_buffer_impl(copy)
    }

    fn copy_buffer_to_image(&mut self, copy: &BufferImageCopy) {
        self.copy_buffer_to_image_impl(copy)
    }

    fn copy_image_to_buffer(&mut self, copy: &BufferImageCopy) {
        self.copy_image_to_buffer_impl(copy)
    }

    fn copy_image_to_image(&mut self, copy: &ImageCopy) {
        self.copy_image_to_image_impl(copy)
    }

    fn clear_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        self.clear_buffer_impl(buffer, offset, size)
    }

    // --- render scope ---

    fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) {
        self.begin_render_pass_impl(desc)
    }

    fn end_render_pass(&mut self) {
        self.end_render_pass_impl()
    }

    fn set_viewport(&mut self, viewport: &Viewport) {
        self.set_viewport_impl(viewport)
    }

    fn set_scissor(&mut self, rect: &Rect2d) {
        self.set_scissor_impl(rect)
    }

    fn set_stencil_reference(&mut self, reference: u32) {
        self.set_stencil_reference_impl(reference)
    }

    fn bind_graphics_pipeline(&mut self, pipeline: GraphicsPipelineHandle) {
        self.bind_graphics_pipeline_impl(pipeline)
    }

    fn bind_index_buffer(&mut self, buffer: BufferHandle, offset: u64, format: IndexFormat) {
        self.bind_index_buffer_impl(buffer, offset, format)
    }

    // --- bindings ---

    fn bind_group(
        &mut self,
        slot: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) {
        self.bind_group_impl(slot, group, dynamic_offsets, layout)
    }

    fn push_constants(
        &mut self,
        stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) {
        self.push_constants_impl(stages, offset, data, layout)
    }

    // --- draws ---

    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        self.draw_impl(vertices, instances)
    }

    fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
        self.draw_indexed_impl(indices, base_vertex, instances)
    }

    fn draw_indirect(&mut self, draw: &DrawIndirect) {
        self.draw_indirect_impl(draw)
    }

    fn draw_indexed_indirect(&mut self, draw: &DrawIndirect) {
        self.draw_indexed_indirect_impl(draw)
    }

    fn draw_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.draw_indirect_count_impl(draw)
    }

    fn draw_indexed_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.draw_indexed_indirect_count_impl(draw)
    }

    fn draw_mesh_tasks(&mut self, x: u32, y: u32, z: u32) {
        self.draw_mesh_tasks_impl(x, y, z)
    }

    fn draw_mesh_tasks_indirect(&mut self, draw: &DrawIndirect) {
        self.draw_mesh_tasks_indirect_impl(draw)
    }

    // --- compute scope ---

    fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) {
        if !self.ok() {
            return;
        }
        if self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_compute_pass inside a compute pass; passes do not nest".to_string(),
            ));
            return;
        }
        // A compute pass has no Vulkan object: it exists in the seam purely to
        // give the pass a name and a timestamp boundary.
        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.compute_pass_label = true;
        }
        self.open_pass_timestamps("begin_compute_pass", desc.timestamp_writes);
        self.open_pass_statistics("begin_compute_pass", desc.statistics_writes, true);
        self.in_compute_pass = true;
    }

    fn end_compute_pass(&mut self) {
        if !self.in_compute_pass {
            return;
        }
        // A compute pass has no Vulkan scope to close, only a label and
        // whatever timestamp the descriptor asked for.
        self.in_compute_pass = false;
        self.close_pass_statistics();
        self.close_pass_timestamps();
        if core::mem::take(&mut self.compute_pass_label) {
            self.end_debug_label();
        }
    }

    fn bind_compute_pipeline(&mut self, pipeline: ComputePipelineHandle) {
        let Some(raw) = self.resolve_pipeline(pipeline.cast(), "compute pipeline") else {
            return;
        };
        // SAFETY: `self.raw` is recording and `raw` is a live compute pipeline
        // of this device.
        unsafe {
            self.device
                .raw
                .cmd_bind_pipeline(self.raw, vk::PipelineBindPoint::COMPUTE, raw);
        }
    }

    fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        if !self.ok() {
            return;
        }
        // SAFETY: `self.raw` is recording with a compute pipeline bound, which
        // the seam makes the caller's responsibility, as for `draw`.
        unsafe { self.device.raw.cmd_dispatch(self.raw, x, y, z) };
    }

    fn dispatch_indirect(&mut self, args: BufferHandle, offset: u64) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let Ok(raw) = self.device.buffer_raw(&state, args) else {
            drop(state);
            self.fail(HalError::invalid_handle("buffer", args));
            return;
        };
        drop(state);
        self.use_object(raw.as_raw());
        // SAFETY: `self.raw` is recording and `raw` is a live buffer.
        unsafe {
            self.device.raw.cmd_dispatch_indirect(self.raw, raw, offset);
        }
    }

    // --- queries ---

    fn reset_query_set(&mut self, set: QuerySetHandle, range: Range<u32>) {
        self.reset_query_set_impl(set, range)
    }

    fn resolve_query_set(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) {
        self.resolve_query_set_impl(set, range, dst, dst_offset)
    }

    // --- finish ---

    fn finish(mut self: Box<Self>) -> Result<CommandBufferHandle, HalError> {
        if self.in_render_pass {
            self.fail(HalError::InvalidDescriptor(
                "finish with a render pass still open".to_string(),
            ));
            // Report it *and* close it: an unclosed `vkCmdBeginRendering` makes
            // `vkEndCommandBuffer` itself illegal, which would bury the real
            // error under a second, less useful one.
            self.end_render_pass();
        }
        if self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "finish with a compute pass still open".to_string(),
            ));
            self.end_compute_pass();
        }
        while self.label_depth > 0 {
            self.end_debug_label();
        }
        if self.raw != vk::CommandBuffer::null() {
            // SAFETY: `self.raw` is recording and is ended exactly once.
            if let Err(error) = unsafe { self.device.raw.end_command_buffer(self.raw) } {
                self.fail(conv::hal_error("vkEndCommandBuffer", error));
            }
        }
        if let Some(error) = self.failed.take() {
            return Err(error);
        }

        // Ownership of the pool moves into the device's table, so `Drop` must
        // not free it as well.
        let pool = core::mem::replace(&mut self.pool, vk::CommandPool::null());
        let raw = self.raw;
        let references = core::mem::take(&mut self.references);
        Ok(self
            .device
            .stamp(
                self.device
                    .state()
                    .command_buffers_mut()
                    .insert(CommandBufferEntry {
                        owner: self.device.id,
                        raw,
                        pool,
                        family: self.family,
                        references,
                        // Recorded, not submitted: until `submit` says
                        // otherwise, this recording holds everything it
                        // references in the deletion queue.
                        submitted_at: None,
                    }),
            ))
    }
}

impl Drop for VkCommandEncoder {
    fn drop(&mut self) {
        // Only reached when `finish` was never called or failed: a successful
        // `finish` hands the pool to the device's table and nulls this one.
        if self.pool == vk::CommandPool::null() {
            return;
        }
        if self.raw == vk::CommandBuffer::null() {
            // `begin` created the pool and failed to allocate from it, so there
            // is nothing to reuse. Nothing was ever submitted from it, so
            // freeing inline is safe.
            // SAFETY: the pool was created by this device and holds nothing.
            unsafe { self.device.raw.destroy_command_pool(self.pool, None) };
            return;
        }
        // Nothing was submitted — a command buffer that never reached a queue
        // cannot be executing — so the pool may be reset at once.
        let kept = KeptPool {
            pool: self.pool,
            buffer: self.raw,
        };
        let mut state = self.device.state();
        self.device
            .keep_command_pool(&mut state, self.family, 0, kept);
    }
}

#[cfg(test)]
mod tests {
    use super::barriers::queue_transfer_failure;
    use super::*;
    use crcbl_hal::{
        BindGroupLayoutEntry,
        BindingKind,
        Limits,
        ShaderStages,
        check_dynamic_offsets,
    };

    fn dynamic(binding: u32, uniform: bool) -> BindGroupLayoutEntry {
        BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::ALL,
            kind: if uniform {
                BindingKind::UniformBuffer { dynamic: true }
            } else {
                BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: true,
                    stride: 4,
                }
            },
            count: 1,
            flags: crcbl_hal::BindingFlags::empty(),
        }
    }

    /// The two `Limits` fields `adapter.rs` populated and nothing read. A
    /// misaligned dynamic offset used to reach the driver as a VU violation
    /// instead of an `InvalidDescriptor` naming the binding.
    #[test]
    fn dynamic_offsets_are_checked_against_the_right_alignment() {
        let limits = Limits::desktop();
        assert_eq!(limits.min_uniform_buffer_offset_alignment, 64);
        assert_eq!(limits.min_storage_buffer_offset_alignment, 16);
        let slots = [dynamic(0, true), dynamic(1, false)];

        check_dynamic_offsets(&limits, &slots, &[128, 32]).expect("both are aligned");

        // 32 is a legal *storage* offset and an illegal uniform one, which is
        // exactly why one shared alignment would be wrong.
        let error = check_dynamic_offsets(&limits, &slots, &[32, 32])
            .expect_err("32 is not a multiple of 64");
        assert!(error.to_string().contains("binding 0"), "{error}");

        let error = check_dynamic_offsets(&limits, &slots, &[128, 8])
            .expect_err("8 is not a multiple of 16");
        assert!(error.to_string().contains("binding 1"), "{error}");
    }

    /// A count mismatch is a caller bug too: `dynamic_offsets` is positional,
    /// so one too few silently shifts every later offset onto the wrong slot.
    #[test]
    fn the_offset_count_must_match_the_layouts_dynamic_bindings() {
        let limits = Limits::desktop();
        let slots = [dynamic(0, true)];
        assert!(check_dynamic_offsets(&limits, &slots, &[]).is_err());
        assert!(check_dynamic_offsets(&limits, &slots, &[0, 0]).is_err());
        check_dynamic_offsets(&limits, &[], &[]).expect("no dynamic bindings, no offsets");
    }

    /// A transfer that cannot be performed must be reported, never dropped:
    /// the barrier would otherwise go out with `QUEUE_FAMILY_IGNORED` on both
    /// sides and the resource be used on the other family with undefined
    /// contents.
    #[test]
    fn a_queue_transfer_that_cannot_resolve_names_the_failure() {
        let missing = HalError::invalid_handle::<crcbl_hal::Queue>(
            "queue",
            crcbl_core::Handle::from_bits(1 << 32).expect("non-zero generation"),
        );
        let error = queue_transfer_failure("image", (Ok(0), Err(missing)));
        let text = error.to_string();
        assert!(text.contains("image"), "{text}");
        assert!(text.contains("transfer"), "{text}");
    }
}
