//! Recorded commands: each encoder call, with what it borrowed owned.

use core::ops::Range;

use crate::{
    BindGroupHandle, BufferBarrier, BufferCopy, BufferHandle, BufferImageCopy,
    ComputePipelineHandle, DepthStencilAttachment, DrawIndirect, DrawIndirectCount,
    GraphicsPipelineHandle, ImageBarrier, ImageCopy, IndexFormat, QuerySetHandle, Rect2d,
    ShaderStages, Viewport,
};

/// One recorded command, with every borrowed field owned.
///
/// Mirrors [`CommandEncoder`](crate::CommandEncoder) one-to-one. Slices and
/// `&str`s become `Vec`s and `String`s so the stream outlives the descriptors
/// that produced it; `push_constants` keeps only the byte count, because a test
/// asserting on push-constant *contents* is asserting on shader ABI, not on the
/// command stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// [`begin_debug_label`](crate::CommandEncoder::begin_debug_label).
    BeginDebugLabel(String),
    /// [`end_debug_label`](crate::CommandEncoder::end_debug_label).
    EndDebugLabel,
    /// [`insert_debug_marker`](crate::CommandEncoder::insert_debug_marker).
    DebugMarker(String),
    /// [`pipeline_barrier`](crate::CommandEncoder::pipeline_barrier).
    Barrier {
        /// Buffer transitions.
        buffers: Vec<BufferBarrier>,
        /// Image transitions.
        images: Vec<ImageBarrier>,
        /// Whether a global barrier was requested.
        global: bool,
    },
    /// [`copy_buffer_to_buffer`](crate::CommandEncoder::copy_buffer_to_buffer).
    CopyBufferToBuffer(BufferCopy),
    /// [`copy_buffer_to_image`](crate::CommandEncoder::copy_buffer_to_image).
    CopyBufferToImage(BufferImageCopy),
    /// [`copy_image_to_buffer`](crate::CommandEncoder::copy_image_to_buffer).
    CopyImageToBuffer(BufferImageCopy),
    /// [`copy_image_to_image`](crate::CommandEncoder::copy_image_to_image).
    CopyImageToImage(ImageCopy),
    /// [`fill_buffer`](crate::CommandEncoder::clear_buffer).
    ClearBuffer {
        /// Buffer zeroed.
        buffer: BufferHandle,
        /// Byte offset.
        offset: u64,
        /// Byte length.
        size: u64,
    },
    /// [`begin_render_pass`](crate::CommandEncoder::begin_render_pass).
    BeginRenderPass {
        /// Pass label, if the caller gave one.
        label: Option<String>,
        /// Colour attachments.
        color_attachments: Vec<crate::ColorAttachment>,
        /// Depth/stencil attachment.
        depth_stencil_attachment: Option<DepthStencilAttachment>,
        /// Region rendered.
        render_area: Rect2d,
        /// Timestamps bracketing the pass, if the caller asked for them.
        timestamp_writes: Option<crate::PassTimestampWrites>,
        /// The statistics query counting the pass, if the caller asked for one.
        statistics_writes: Option<crate::PassStatisticsWrites>,
    },
    /// [`end_render_pass`](crate::CommandEncoder::end_render_pass).
    EndRenderPass,
    /// [`set_viewport`](crate::CommandEncoder::set_viewport).
    SetViewport(Viewport),
    /// [`set_scissor`](crate::CommandEncoder::set_scissor).
    SetScissor(Rect2d),
    /// [`set_stencil_reference`](crate::CommandEncoder::set_stencil_reference).
    SetStencilReference(u32),
    /// [`bind_graphics_pipeline`](crate::CommandEncoder::bind_graphics_pipeline).
    BindGraphicsPipeline(GraphicsPipelineHandle),
    /// [`bind_index_buffer`](crate::CommandEncoder::bind_index_buffer).
    BindIndexBuffer {
        /// Buffer bound.
        buffer: BufferHandle,
        /// Byte offset.
        offset: u64,
        /// Index width.
        format: IndexFormat,
    },
    /// [`bind_group`](crate::CommandEncoder::bind_group).
    BindGroup {
        /// Set index.
        slot: u32,
        /// Group bound.
        group: BindGroupHandle,
        /// Dynamic offsets supplied.
        dynamic_offsets: Vec<u32>,
    },
    /// [`push_constants`](crate::CommandEncoder::push_constants).
    PushConstants {
        /// Stages written.
        stages: ShaderStages,
        /// Byte offset within the block.
        offset: u32,
        /// Bytes written.
        len: usize,
    },
    /// [`draw`](crate::CommandEncoder::draw).
    Draw {
        /// Vertex range.
        vertices: Range<u32>,
        /// Instance range.
        instances: Range<u32>,
    },
    /// [`draw_indexed`](crate::CommandEncoder::draw_indexed).
    DrawIndexed {
        /// Index range.
        indices: Range<u32>,
        /// Value added to each index.
        base_vertex: i32,
        /// Instance range.
        instances: Range<u32>,
    },
    /// [`draw_indirect`](crate::CommandEncoder::draw_indirect).
    DrawIndirect(DrawIndirect),
    /// [`draw_indexed_indirect`](crate::CommandEncoder::draw_indexed_indirect).
    DrawIndexedIndirect(DrawIndirect),
    /// [`draw_indirect_count`](crate::CommandEncoder::draw_indirect_count).
    DrawIndirectCount(DrawIndirectCount),
    /// [`draw_indexed_indirect_count`](crate::CommandEncoder::draw_indexed_indirect_count).
    DrawIndexedIndirectCount(DrawIndirectCount),
    /// [`draw_mesh_tasks`](crate::CommandEncoder::draw_mesh_tasks).
    DrawMeshTasks {
        /// Workgroups on X.
        x: u32,
        /// Workgroups on Y.
        y: u32,
        /// Workgroups on Z.
        z: u32,
    },
    /// [`draw_mesh_tasks_indirect`](crate::CommandEncoder::draw_mesh_tasks_indirect).
    ///
    /// The workgroup counts are **not** here, because they are not the CPU's:
    /// what a test can assert is the buffer and the offset the driver would
    /// read them from, and the contents are the producing pass's to check.
    DrawMeshTasksIndirect(DrawIndirect),
    /// [`begin_compute_pass`](crate::CommandEncoder::begin_compute_pass).
    BeginComputePass {
        /// Pass label, if the caller gave one.
        label: Option<String>,
        /// Timestamps bracketing the pass, if the caller asked for them.
        timestamp_writes: Option<crate::PassTimestampWrites>,
        /// The statistics query counting the pass, if the caller asked for one.
        statistics_writes: Option<crate::PassStatisticsWrites>,
    },
    /// [`end_compute_pass`](crate::CommandEncoder::end_compute_pass).
    EndComputePass,
    /// [`bind_compute_pipeline`](crate::CommandEncoder::bind_compute_pipeline).
    BindComputePipeline(ComputePipelineHandle),
    /// [`dispatch`](crate::CommandEncoder::dispatch).
    Dispatch {
        /// Workgroups on X.
        x: u32,
        /// Workgroups on Y.
        y: u32,
        /// Workgroups on Z.
        z: u32,
    },
    /// [`dispatch_indirect`](crate::CommandEncoder::dispatch_indirect).
    DispatchIndirect {
        /// Argument buffer.
        args: BufferHandle,
        /// Byte offset.
        offset: u64,
    },
    /// [`reset_query_set`](crate::CommandEncoder::reset_query_set).
    ResetQuerySet {
        /// Query set.
        set: QuerySetHandle,
        /// Query range.
        range: Range<u32>,
    },
    /// [`resolve_query_set`](crate::CommandEncoder::resolve_query_set).
    ResolveQuerySet {
        /// Query set.
        set: QuerySetHandle,
        /// Query range.
        range: Range<u32>,
        /// Destination buffer.
        dst: BufferHandle,
        /// Byte offset in the destination.
        dst_offset: u64,
    },
}

impl Command {
    /// A stable variant name.
    ///
    /// Lets a test assert the *shape* of a frame — `["BeginComputePass",
    /// "Dispatch", "EndComputePass", "BeginRenderPass", …]` — without spelling
    /// out every handle and descriptor, which is usually the assertion worth
    /// making.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::BeginDebugLabel(_) => "BeginDebugLabel",
            Self::EndDebugLabel => "EndDebugLabel",
            Self::DebugMarker(_) => "DebugMarker",
            Self::Barrier { .. } => "Barrier",
            Self::CopyBufferToBuffer(_) => "CopyBufferToBuffer",
            Self::CopyBufferToImage(_) => "CopyBufferToImage",
            Self::CopyImageToBuffer(_) => "CopyImageToBuffer",
            Self::CopyImageToImage(_) => "CopyImageToImage",
            Self::ClearBuffer { .. } => "ClearBuffer",
            Self::BeginRenderPass { .. } => "BeginRenderPass",
            Self::EndRenderPass => "EndRenderPass",
            Self::SetViewport(_) => "SetViewport",
            Self::SetScissor(_) => "SetScissor",
            Self::SetStencilReference(_) => "SetStencilReference",
            Self::BindGraphicsPipeline(_) => "BindGraphicsPipeline",
            Self::BindIndexBuffer { .. } => "BindIndexBuffer",
            Self::BindGroup { .. } => "BindGroup",
            Self::PushConstants { .. } => "PushConstants",
            Self::Draw { .. } => "Draw",
            Self::DrawIndexed { .. } => "DrawIndexed",
            Self::DrawIndirect(_) => "DrawIndirect",
            Self::DrawIndexedIndirect(_) => "DrawIndexedIndirect",
            Self::DrawIndirectCount(_) => "DrawIndirectCount",
            Self::DrawIndexedIndirectCount(_) => "DrawIndexedIndirectCount",
            Self::DrawMeshTasks { .. } => "DrawMeshTasks",
            Self::DrawMeshTasksIndirect(_) => "DrawMeshTasksIndirect",
            Self::BeginComputePass { .. } => "BeginComputePass",
            Self::EndComputePass => "EndComputePass",
            Self::BindComputePipeline(_) => "BindComputePipeline",
            Self::Dispatch { .. } => "Dispatch",
            Self::DispatchIndirect { .. } => "DispatchIndirect",
            Self::ResetQuerySet { .. } => "ResetQuerySet",
            Self::ResolveQuerySet { .. } => "ResolveQuerySet",
        }
    }

    /// The pass this command opens, if it opens one.
    ///
    /// `("render" | "compute", label)`.
    #[must_use]
    pub fn opens_pass(&self) -> Option<(&'static str, Option<&str>)> {
        match self {
            Self::BeginRenderPass { label, .. } => Some(("render", label.as_deref())),
            Self::BeginComputePass { label, .. } => Some(("compute", label.as_deref())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crcbl_core::Handle;

    /// One of every [`Command`] variant.
    ///
    /// The `match` at the end is what keeps the list honest: it is exhaustive,
    /// so a variant added to `Command` stops this module compiling until
    /// someone comes here — which is the point at which the list beside it is
    /// impossible to miss. A sampled list has no such moment; this one used to
    /// hold five of them.
    fn every_command_variant() -> Vec<Command> {
        fn handle<T>() -> Handle<T> {
            Handle::from_bits(1 << 32).expect("generation 1 is a real generation")
        }
        let layers = crate::ImageSubresourceLayers {
            aspect: crate::ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        };
        let region = BufferImageCopy {
            buffer: handle(),
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image: handle(),
            image_subresource: layers,
            image_offset: crate::Offset3d::default(),
            image_extent: crate::Extent3d::d2(1, 1),
        };
        let indirect = DrawIndirect {
            args: handle(),
            offset: 0,
            draw_count: 1,
            stride: 16,
        };
        let indirect_count = DrawIndirectCount {
            args: handle(),
            args_offset: 0,
            count_buffer: handle(),
            count_offset: 0,
            max_draw_count: 1,
            stride: 16,
        };

        let samples = vec![
            Command::BeginDebugLabel("label".into()),
            Command::EndDebugLabel,
            Command::DebugMarker("marker".into()),
            Command::Barrier {
                buffers: Vec::new(),
                images: Vec::new(),
                global: true,
            },
            Command::CopyBufferToBuffer(BufferCopy {
                src: handle(),
                src_offset: 0,
                dst: handle(),
                dst_offset: 0,
                size: 4,
            }),
            Command::CopyBufferToImage(region),
            Command::CopyImageToBuffer(region),
            Command::CopyImageToImage(ImageCopy {
                src: handle(),
                src_subresource: layers,
                src_offset: crate::Offset3d::default(),
                dst: handle(),
                dst_subresource: layers,
                dst_offset: crate::Offset3d::default(),
                extent: crate::Extent3d::d2(1, 1),
            }),
            Command::ClearBuffer {
                buffer: handle(),
                offset: 0,
                size: 4,
            },
            Command::BeginRenderPass {
                label: None,
                color_attachments: Vec::new(),
                depth_stencil_attachment: None,
                render_area: Rect2d::from_size(1, 1),
                timestamp_writes: None,
                statistics_writes: None,
            },
            Command::EndRenderPass,
            Command::SetViewport(Viewport::default()),
            Command::SetScissor(Rect2d::from_size(1, 1)),
            Command::SetStencilReference(0),
            Command::BindGraphicsPipeline(handle()),
            Command::BindIndexBuffer {
                buffer: handle(),
                offset: 0,
                format: IndexFormat::Uint32,
            },
            Command::BindGroup {
                slot: 0,
                group: handle(),
                dynamic_offsets: Vec::new(),
            },
            Command::PushConstants {
                stages: ShaderStages::VERTEX,
                offset: 0,
                len: 4,
            },
            Command::Draw {
                vertices: 0..3,
                instances: 0..1,
            },
            Command::DrawIndexed {
                indices: 0..3,
                base_vertex: 0,
                instances: 0..1,
            },
            Command::DrawIndirect(indirect),
            Command::DrawIndexedIndirect(indirect),
            Command::DrawIndirectCount(indirect_count),
            Command::DrawIndexedIndirectCount(indirect_count),
            Command::DrawMeshTasks { x: 1, y: 1, z: 1 },
            Command::DrawMeshTasksIndirect(indirect),
            Command::BeginComputePass {
                label: None,
                timestamp_writes: Some(crate::PassTimestampWrites {
                    set: handle(),
                    beginning_of_pass: 0,
                    end_of_pass: 1,
                }),
                statistics_writes: None,
            },
            Command::EndComputePass,
            Command::BindComputePipeline(handle()),
            Command::Dispatch { x: 1, y: 1, z: 1 },
            Command::DispatchIndirect {
                args: handle(),
                offset: 0,
            },
            Command::ResetQuerySet {
                set: handle(),
                range: 0..1,
            },
            Command::ResolveQuerySet {
                set: handle(),
                range: 0..1,
                dst: handle(),
                dst_offset: 0,
            },
        ];

        for command in &samples {
            match command {
                Command::BeginDebugLabel(_)
                | Command::EndDebugLabel
                | Command::DebugMarker(_)
                | Command::Barrier { .. }
                | Command::CopyBufferToBuffer(_)
                | Command::CopyBufferToImage(_)
                | Command::CopyImageToBuffer(_)
                | Command::CopyImageToImage(_)
                | Command::ClearBuffer { .. }
                | Command::BeginRenderPass { .. }
                | Command::EndRenderPass
                | Command::SetViewport(_)
                | Command::SetScissor(_)
                | Command::SetStencilReference(_)
                | Command::BindGraphicsPipeline(_)
                | Command::BindIndexBuffer { .. }
                | Command::BindGroup { .. }
                | Command::PushConstants { .. }
                | Command::Draw { .. }
                | Command::DrawIndexed { .. }
                | Command::DrawIndirect(_)
                | Command::DrawIndexedIndirect(_)
                | Command::DrawIndirectCount(_)
                | Command::DrawIndexedIndirectCount(_)
                | Command::DrawMeshTasks { .. }
                | Command::DrawMeshTasksIndirect(_)
                | Command::BeginComputePass { .. }
                | Command::EndComputePass
                | Command::BindComputePipeline(_)
                | Command::Dispatch { .. }
                | Command::DispatchIndirect { .. }
                | Command::ResetQuerySet { .. }
                | Command::ResolveQuerySet { .. } => {}
            }
        }
        samples
    }

    /// A duplicated name would make every `command_names()` assertion in the
    /// suite ambiguous — two different commands would read as the same one, and
    /// an expected stream would match a wrong one.
    #[test]
    fn command_names_are_unique_per_variant() {
        let samples = every_command_variant();
        let mut names: Vec<_> = samples.iter().map(Command::name).collect();
        let count = names.len();
        assert!(names.iter().all(|name| !name.is_empty()));
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "two variants share a name");
    }

    /// The other half of the same claim: a variant that opens a pass says so,
    /// and every other variant says it does not.
    #[test]
    fn only_the_two_begin_commands_open_a_pass() {
        for command in every_command_variant() {
            let expected = match command.name() {
                "BeginRenderPass" => Some("render"),
                "BeginComputePass" => Some("compute"),
                _ => None,
            };
            assert_eq!(
                command.opens_pass().map(|(kind, _)| kind),
                expected,
                "{}",
                command.name()
            );
        }
    }
}
