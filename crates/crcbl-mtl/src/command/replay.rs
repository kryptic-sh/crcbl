//! Recording render commands and replaying them into a render encoder.

use core::ptr::NonNull;

use crcbl_hal::ShaderStages;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    NSString,
    NSUInteger,
};
use objc2_metal::{
    MTLBuffer,
    MTLCommandEncoder as _,
    MTLRenderCommandEncoder,
    MTLScissorRect,
    MTLViewport,
};

#[cfg(doc)]
use crcbl_hal::{
    CommandEncoder,
    DrawIndirect,
};

use crate::bind_cache::{
    BindCache,
    Stage,
};
use crate::binding_mask::{
    BindingMask,
    Table,
};
use crate::device::to_ns;
use crate::render_arguments::{
    RenderArgument,
    RenderArguments,
};

/// One render-pass command, holding everything its Metal call will need.
///
/// **Every variant owns or retains what it references**, which is the whole
/// obligation deferral creates: a `Retained` keeps the Objective-C object alive
/// from the moment the seam call arrived until the replay, so a buffer or
/// pipeline the caller destroys in between is still there to be encoded
/// against. Nothing here borrows, and nothing here is a handle to be looked up
/// a second time — a lookup at replay could fail, and its failure would arrive
/// at the wrong call.
// Keep recording allocation-free per command: the pipeline's five-stage mask
// is inline instead of introducing a heap allocation for every pipeline bind.
#[expect(
    clippy::large_enum_variant,
    reason = "the pipeline's five-stage mask stays inline so recording allocates nothing per command"
)]
pub(super) enum RenderCommand {
    /// `pushDebugGroup:` on the encoder.
    PushDebugGroup(Retained<NSString>),
    /// `popDebugGroup` on the encoder.
    PopDebugGroup,
    /// `insertDebugSignpost:`.
    InsertDebugSignpost(Retained<NSString>),
    SetViewport(MTLViewport),
    SetScissor(MTLScissorRect),
    SetStencilReference(u32),
    /// The pipeline state **and** the rasteriser state Metal keeps on the
    /// encoder rather than in the pipeline object; see
    /// [`bind_graphics_pipeline`](CommandEncoder::bind_graphics_pipeline).
    BindPipeline(crate::pipeline::BoundPipeline),
    /// One resolved bind group, with every argument-table index already
    /// absolute and every dynamic offset already folded in.
    ///
    /// `slot` is the seam's set number, and it is here for the replay rather
    /// than for the Metal call — which takes absolute indices and knows nothing
    /// about sets. [`RenderReplay`] keys the groups in force on it, so a second
    /// bind at the same slot replaces the first instead of stacking on it.
    BindGroup {
        slot: u32,
        bindings: Vec<crate::binding::BoundBinding>,
    },
    /// The whole push-constant block as it stood when the write arrived.
    ///
    /// **A copy, not a borrow of the shadow.** `setBytes:length:atIndex:`
    /// copies the bytes it is given, so encoding straight through could point
    /// at the shadow itself; a recorded command cannot, because a later write
    /// splices the shadow in place and the two draws either side of it are
    /// meant to see different blocks.
    PushConstants {
        /// The buffer-table slot the pipeline layout placed the block at, as
        /// `crate::argument`'s `plan` computed it. Kept in the seam's own width
        /// rather than widened here: [`crate::bind_cache`] keys a slot on it,
        /// and `to_ns` is what the Metal call takes.
        slot: u32,
        bytes: Vec<u8>,
        /// Whether the pipeline layout's range declares the vertex stage. The
        /// caller's `stages` are not consulted; see
        /// [`push_constants`](CommandEncoder::push_constants).
        vertex: bool,
        /// As `vertex`, for the fragment stage.
        fragment: bool,
        object: bool,
        mesh: bool,
    },
    Draw {
        primitive: objc2_metal::MTLPrimitiveType,
        vertex_start: NSUInteger,
        vertex_count: NSUInteger,
        instance_count: NSUInteger,
        base_instance: NSUInteger,
    },
    DrawIndexed {
        primitive: objc2_metal::MTLPrimitiveType,
        index_count: NSUInteger,
        index_type: objc2_metal::MTLIndexType,
        index_buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
        index_offset: NSUInteger,
        instance_count: NSUInteger,
        base_vertex: isize,
        base_instance: NSUInteger,
    },
    /// One argument structure of an indirect draw. The multi-draw loop records
    /// one of these per structure, because that is one Metal call per
    /// structure; see `crcbl_mtl::draw`.
    DrawIndirect {
        primitive: objc2_metal::MTLPrimitiveType,
        args: Retained<ProtocolObject<dyn MTLBuffer>>,
        offset: NSUInteger,
    },
    /// `drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:`.
    ///
    /// All three sizes are `MTLSize`: the seam's `x`/`y`/`z` are the
    /// *threadgroup grid*, and the two threadgroup sizes come off the bound
    /// pipeline — see `crcbl_mtl::pipeline`'s `MeshThreadgroups`.
    DrawMeshTasks {
        groups: objc2_metal::MTLSize,
        object: objc2_metal::MTLSize,
        mesh: objc2_metal::MTLSize,
    },
    /// One argument structure of an indirect mesh draw, on
    /// [`DrawIndirect`](Self::DrawIndirect)'s terms exactly: Metal has one call
    /// per structure here too, so the multi-draw loop records one of these per
    /// structure.
    DrawMeshTasksIndirect {
        args: Retained<ProtocolObject<dyn MTLBuffer>>,
        offset: NSUInteger,
        object: objc2_metal::MTLSize,
        mesh: objc2_metal::MTLSize,
    },
    /// [`DrawIndirect`](Self::DrawIndirect) with the bound index buffer, which
    /// Metal takes as an argument of the draw.
    DrawIndexedIndirect {
        primitive: objc2_metal::MTLPrimitiveType,
        index_type: objc2_metal::MTLIndexType,
        index_buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
        index_offset: NSUInteger,
        args: Retained<ProtocolObject<dyn MTLBuffer>>,
        offset: NSUInteger,
    },
}

/// What a render pass's replay carries from one command to the next.
pub(super) struct RenderReplay<'a> {
    /// State is applied at the draw that consumes it. A setter overwritten
    /// before a draw needs no Metal call at all.
    pipeline: Option<&'a crate::pipeline::BoundPipeline>,
    applied_pipeline: Option<&'a crate::pipeline::BoundPipeline>,
    viewport: Option<MTLViewport>,
    applied_viewport: Option<MTLViewport>,
    pub(super) scissor: Option<MTLScissorRect>,
    applied_scissor: Option<MTLScissorRect>,
    stencil_reference: u32,
    applied_stencil_reference: Option<u32>,
    /// What this encoder's argument tables already hold. See
    /// [`crate::bind_cache`].
    binds: BindCache,
    /// The groups and inline bytes in force, in last-write order.
    arguments: RenderArguments<'a, crate::binding::BoundBinding>,
}

impl<'a> RenderReplay<'a> {
    pub(super) fn new() -> Self {
        Self {
            pipeline: None,
            applied_pipeline: None,
            viewport: None,
            applied_viewport: None,
            scissor: None,
            applied_scissor: None,
            stencil_reference: crcbl_hal::stencil::INITIAL_REFERENCE,
            applied_stencil_reference: None,
            binds: BindCache::default(),
            arguments: RenderArguments::new(),
        }
    }

    /// Materializes only state that differs from the preceding draw. The
    /// recording retains pipelines, and this cache lives for one encoder only.
    fn apply_draw_state(&mut self, encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>) {
        if let Some(bound) = self.pipeline {
            let previous = self.applied_pipeline;
            if previous.is_none_or(|held| !core::ptr::eq(&*held.raw, &*bound.raw)) {
                encoder.setRenderPipelineState(&bound.raw);
            }
            if previous.is_none_or(|held| held.raster.cull != bound.raster.cull) {
                encoder.setCullMode(bound.raster.cull);
            }
            if previous.is_none_or(|held| held.raster.winding != bound.raster.winding) {
                encoder.setFrontFacingWinding(bound.raster.winding);
            }
            if previous.is_none_or(|held| held.raster.fill != bound.raster.fill) {
                encoder.setTriangleFillMode(bound.raster.fill);
            }
            if previous.is_none_or(|held| held.raster.clip != bound.raster.clip) {
                encoder.setDepthClipMode(bound.raster.clip);
            }
            if previous.is_none_or(|held| held.raster.bias != bound.raster.bias) {
                let [constant, slope_scale, clamp] = bound.raster.bias;
                encoder.setDepthBias_slopeScale_clamp(constant, slope_scale, clamp);
            }
            if previous
                .is_none_or(|held| !core::ptr::eq(&*held.depth_stencil, &*bound.depth_stencil))
            {
                // Always an object: nil hangs Apple's paravirtual GPU. See
                // `crcbl_mtl::pipeline`'s `default_depth_stencil_state`.
                encoder.setDepthStencilState(Some(&bound.depth_stencil));
            }
            self.applied_pipeline = Some(bound);
        }
        if self.viewport != self.applied_viewport {
            if let Some(viewport) = self.viewport {
                encoder.setViewport(viewport);
            }
            self.applied_viewport = self.viewport;
        }
        if self.scissor != self.applied_scissor {
            if let Some(scissor) = self.scissor {
                encoder.setScissorRect(scissor);
            }
            self.applied_scissor = self.scissor;
        }
        if self.applied_stencil_reference != Some(self.stencil_reference) {
            encoder.setStencilReferenceValue(self.stencil_reference);
            self.applied_stencil_reference = Some(self.stencil_reference);
        }
    }

    /// Replaces one set's value and makes it the last effective write.
    fn remember_group(&mut self, slot: u32, bindings: &'a [crate::binding::BoundBinding]) {
        let mut slots = BindingMask::none();
        for binding in bindings {
            let table = binding.table();
            for (stage, visibility) in [
                (Stage::Vertex, ShaderStages::VERTEX),
                (Stage::Fragment, ShaderStages::FRAGMENT),
                (Stage::Object, ShaderStages::TASK),
                (Stage::Mesh, ShaderStages::MESH),
            ] {
                if binding.visibility.contains(visibility) {
                    slots.insert(stage, table, binding.index);
                }
            }
        }
        self.arguments.remember_group(slot, bindings, slots);
    }

    /// Applies the final argument-table values after the final pipeline state.
    fn apply_arguments(&mut self, encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>) {
        if !self.arguments.is_dirty() {
            return;
        }
        self.arguments.select_arguments();
        for (argument, selected) in self
            .arguments
            .entries()
            .iter()
            .zip(self.arguments.selected())
        {
            match argument {
                RenderArgument::Group { bindings, .. } => {
                    for binding in *bindings {
                        let table = binding.table();
                        let wins = selected.uses(Stage::Vertex, table, binding.index)
                            || selected.uses(Stage::Fragment, table, binding.index)
                            || selected.uses(Stage::Object, table, binding.index)
                            || selected.uses(Stage::Mesh, table, binding.index);
                        if wins {
                            crate::binding::apply(
                                core::slice::from_ref(binding),
                                encoder,
                                &mut self.binds,
                                *selected,
                            );
                        }
                    }
                }
                RenderArgument::Bytes { stage, slot, bytes } => {
                    if !selected.uses(*stage, Table::Buffer, *slot) {
                        continue;
                    }
                    if !self.binds.bytes_changed(*stage, *slot, bytes) {
                        continue;
                    }
                    let index = to_ns(u64::from(*slot));
                    let length = to_ns(bytes.len() as u64);
                    let source = NonNull::from(*bytes).cast::<core::ffi::c_void>();
                    // SAFETY: the command owns `bytes` through the whole replay,
                    // and layout planning bounded both its length and table slot.
                    match stage {
                        Stage::Vertex => unsafe {
                            encoder.setVertexBytes_length_atIndex(source, length, index);
                        },
                        Stage::Fragment => unsafe {
                            encoder.setFragmentBytes_length_atIndex(source, length, index);
                        },
                        Stage::Object => unsafe {
                            encoder.setObjectBytes_length_atIndex(source, length, index);
                        },
                        Stage::Mesh => unsafe {
                            encoder.setMeshBytes_length_atIndex(source, length, index);
                        },
                        Stage::Compute => unreachable!("render arguments have no compute stage"),
                    }
                }
            }
        }
        self.arguments.mark_applied();
    }
}

/// Makes one recorded command's Metal call.
///
/// Every value here was checked when the seam call arrived — a handle resolved,
/// a range bounded, a stage mask read off the pipeline layout — so this decides
/// nothing: it makes calls, and materializes validated state when a draw
/// consumes it. A check moved here would report its failure at
/// `end_render_pass` rather than at the call the caller made, and `crcbl_hal`'s
/// own recorder tests assert on which call failed.
pub(super) fn replay<'a>(
    encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    command: &'a RenderCommand,
    replay: &mut RenderReplay<'a>,
) {
    if matches!(
        command,
        RenderCommand::Draw { .. }
            | RenderCommand::DrawIndexed { .. }
            | RenderCommand::DrawIndirect { .. }
            | RenderCommand::DrawIndexedIndirect { .. }
            | RenderCommand::DrawMeshTasks { .. }
            | RenderCommand::DrawMeshTasksIndirect { .. }
    ) {
        replay.apply_draw_state(encoder);
        replay.apply_arguments(encoder);
    }
    match command {
        RenderCommand::PushDebugGroup(name) => encoder.pushDebugGroup(name),
        RenderCommand::PopDebugGroup => encoder.popDebugGroup(),
        RenderCommand::InsertDebugSignpost(name) => encoder.insertDebugSignpost(name),
        RenderCommand::SetViewport(viewport) => replay.viewport = Some(*viewport),
        RenderCommand::SetScissor(rect) => replay.scissor = Some(*rect),
        RenderCommand::SetStencilReference(reference) => {
            replay.stencil_reference = *reference;
        }
        RenderCommand::BindPipeline(bound) => {
            replay.pipeline = Some(bound);
            // **No `setStencilReferenceValue:` here.** The reference is pass
            // state on the seam and a pipeline carries none, so a bind leaves
            // whatever `set_stencil_reference` last set — see
            // `crcbl_hal::StencilState`. `RenderReplay` starts at the seam's
            // initial value and materializes it when a draw consumes it.
            //
            // What a bind *does* change is which of the groups in force reach
            // the argument tables: `setRenderPipelineState:` changes what those
            // tables are read as. See `RenderArguments`.
            replay.arguments.set_mask(bound.mask);
        }
        RenderCommand::BindGroup { slot, bindings } => {
            replay.remember_group(*slot, bindings);
        }
        RenderCommand::PushConstants {
            slot,
            bytes,
            vertex,
            fragment,
            object,
            mesh,
        } => {
            if *vertex {
                replay.arguments.remember_bytes(Stage::Vertex, *slot, bytes);
            }
            if *fragment {
                replay
                    .arguments
                    .remember_bytes(Stage::Fragment, *slot, bytes);
            }
            if *object {
                replay.arguments.remember_bytes(Stage::Object, *slot, bytes);
            }
            if *mesh {
                replay.arguments.remember_bytes(Stage::Mesh, *slot, bytes);
            }
        }
        RenderCommand::Draw {
            primitive,
            vertex_start,
            vertex_count,
            instance_count,
            base_instance,
        } => {
            // SAFETY: `objc2` marks this unsafe because Metal bounds-checks
            // neither count. Neither is a bound into an object here — a draw's
            // vertex count indexes whatever the vertex shader chooses to read,
            // not a buffer this call names — and `draw` recorded this only
            // after checking both ranges non-empty, which is the one value
            // (`0`) Metal's own validation layer objects to.
            unsafe {
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    *primitive,
                    *vertex_start,
                    *vertex_count,
                    *instance_count,
                    *base_instance,
                );
            }
        }
        RenderCommand::DrawIndexed {
            primitive,
            index_count,
            index_type,
            index_buffer,
            index_offset,
            instance_count,
            base_vertex,
            base_instance,
        } => {
            // SAFETY: `objc2` marks this unsafe because Metal bounds-checks
            // neither the index count nor the buffer offset. `draw_indexed`'s
            // `draw_offset` checked the whole index range against the bound
            // region's own length, which `bind_index_buffer` computed from the
            // allocation's, and the counts were checked non-empty there. The
            // buffer is kept alive by the `Retained` this command holds.
            unsafe {
                encoder.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount_baseVertex_baseInstance(
                    *primitive,
                    *index_count,
                    *index_type,
                    index_buffer,
                    *index_offset,
                    *instance_count,
                    *base_vertex,
                    *base_instance,
                );
            }
        }
        // SAFETY: `objc2` marks this unsafe because Metal bounds-checks the
        // indirect offset. `crate::draw::plan_indirect` checked every structure
        // recorded against the argument buffer's own length, and the buffer is
        // kept alive by the `Retained` this command holds.
        //
        // What Metal cannot check, and neither can this, is the *contents* of
        // the argument structures — an index count larger than the bound index
        // buffer is a GPU-side fault either way, which is the whole nature of
        // an indirect draw.
        RenderCommand::DrawIndirect {
            primitive,
            args,
            offset,
        } => unsafe {
            encoder.drawPrimitives_indirectBuffer_indirectBufferOffset(*primitive, args, *offset);
        },
        RenderCommand::DrawMeshTasks {
            groups,
            object,
            mesh,
        } => {
            encoder.drawMeshThreadgroups_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                *groups, *object, *mesh,
            );
        }
        // SAFETY: `objc2` marks this unsafe because Metal bounds-checks neither
        // the indirect offset nor the buffer's contents.
        // `crate::draw::plan_indirect` checked every structure recorded against
        // the argument buffer's own length, at the `MTLDispatchThreadgroupsIndirectArguments`
        // width, and the buffer is kept alive by the `Retained` this command
        // holds. What Metal cannot check, and neither can this, is the three
        // words themselves — a threadgroup count from GPU memory is the whole
        // nature of the call.
        RenderCommand::DrawMeshTasksIndirect {
            args,
            offset,
            object,
            mesh,
        } => unsafe {
            encoder.drawMeshThreadgroupsWithIndirectBuffer_indirectBufferOffset_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                args,
                *offset,
                *object,
                *mesh,
            );
        },
        // SAFETY: as above, plus the index buffer's offset — which
        // `bind_index_buffer` checked against its allocation.
        RenderCommand::DrawIndexedIndirect {
            primitive,
            index_type,
            index_buffer,
            index_offset,
            args,
            offset,
        } => unsafe {
            encoder.drawIndexedPrimitives_indexType_indexBuffer_indexBufferOffset_indirectBuffer_indirectBufferOffset(
                *primitive,
                *index_type,
                index_buffer,
                *index_offset,
                args,
                *offset,
            );
        },
    }
}
