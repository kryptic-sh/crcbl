//! Draw declarations: direct, indexed, indirect, count-limited and mesh.

use core::ops::Range;

use crcbl_hal::{
    DrawIndirect,
    DrawIndirectCount,
    Features,
    HalError,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBuffer,
    // `newBufferWithLength:options:` for the buffer a count-limited draw's
    // prologue packs into, which this module allocates because no seam call
    // ever names it.
    MTLDevice as _,
    // `setLabel:` on the buffer a count-limited draw's prologue packs into,
    // which is where a fault report reads a resource's name from.
    MTLResource as _,
};

use crate::conv;
use crate::device::to_ns;

use super::render::PackDispatch;
use super::replay::RenderCommand;
use super::{
    MetalCommandEncoder,
    Open,
    PACK_BUFFER,
};

/// The bound index buffer as the three arguments Metal takes at an indexed
/// draw: the buffer, its index width, and the byte offset of index zero.
///
/// A named alias because it travels between three methods — resolved once by
/// [`MetalCommandEncoder::indirect_index`], carried through
/// [`MetalCommandEncoder::record_indirect_draws`], and recorded into every
/// [`RenderCommand::DrawIndexedIndirect`] the loop emits.
type IndexArguments = (
    Retained<ProtocolObject<dyn MTLBuffer>>,
    objc2_metal::MTLIndexType,
    u64,
);

impl MetalCommandEncoder {
    /// The five-argument form always, not the three-argument one: the seam
    /// hands over an instance *range*, and the short form has no base instance
    /// to put its start in. Passing `0..1` through the long form costs nothing
    /// and keeps one code path.
    ///
    /// Metal takes the primitive type as a **draw** argument while the seam
    /// declares it on the pipeline, so this reads the value
    /// `bind_graphics_pipeline` recorded.
    pub(super) fn draw_impl(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        let Some(primitive) = self.draw_target("draw") else {
            return;
        };
        if vertices.is_empty() || instances.is_empty() {
            return;
        }
        self.record(RenderCommand::Draw {
            primitive,
            vertex_start: to_ns(u64::from(vertices.start)),
            vertex_count: to_ns(u64::from(vertices.end - vertices.start)),
            instance_count: to_ns(u64::from(instances.end - instances.start)),
            base_instance: to_ns(u64::from(instances.start)),
        });
    }

    /// The eight-argument form always, for the reason `draw` takes the
    /// five-argument one: the seam hands over a base vertex and an instance
    /// *range*, and the shorter forms have nowhere to put either.
    pub(super) fn draw_indexed_impl(
        &mut self,
        indices: Range<u32>,
        base_vertex: i32,
        instances: Range<u32>,
    ) {
        let Some(primitive) = self.draw_target("draw_indexed") else {
            return;
        };
        if indices.is_empty() || instances.is_empty() {
            return;
        }
        let Some(index) = self.index.as_ref() else {
            self.fail(HalError::InvalidDescriptor(
                "draw_indexed with no index buffer bound: Metal takes the buffer as an argument \
                 of the draw and has no nil to pass for it"
                    .to_string(),
            ));
            return;
        };
        let count = indices.end - indices.start;
        let (raw, index_type) = (index.raw.clone(), index.index_type());
        let offset = match index.draw_offset(indices.start, count) {
            Ok(offset) => offset,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        self.record(RenderCommand::DrawIndexed {
            primitive,
            index_count: to_ns(u64::from(count)),
            index_type,
            index_buffer: raw,
            index_offset: to_ns(offset),
            instance_count: to_ns(u64::from(instances.end - instances.start)),
            base_vertex: base_vertex as isize,
            base_instance: to_ns(u64::from(instances.start)),
        });
    }

    /// One `drawPrimitives:indirectBuffer:indirectBufferOffset:` per argument
    /// structure. See `crcbl_mtl::draw` for why a loop *is*
    /// multi-draw-indirect here rather than an approximation of it.
    pub(super) fn draw_indirect_impl(&mut self, draw: &DrawIndirect) {
        self.indirect(draw, false);
    }

    pub(super) fn draw_indexed_indirect_impl(&mut self, draw: &DrawIndirect) {
        self.indirect(draw, true);
    }

    /// The multi-draw loop above, with a **prologue** that reads the count.
    ///
    /// `crcbl_mtl::indirect_count` carries the design; the short of it is that
    /// a compute kernel packs the argument structures this loop will read and
    /// leaves every structure past the count with no instances, so the draws
    /// past the count render nothing.
    pub(super) fn draw_indirect_count_impl(&mut self, draw: &DrawIndirectCount) {
        self.indirect_count(draw, false);
    }

    pub(super) fn draw_indexed_indirect_count_impl(&mut self, draw: &DrawIndirectCount) {
        self.indirect_count(draw, true);
    }

    /// The two *threadgroup sizes* Metal wants beside `x`, `y` and `z` are the
    /// ones the bound pipeline was built with; `crcbl_mtl::pipeline` says why
    /// they have to travel on the pipeline at all, and MSL declaring none is
    /// the whole of it.
    ///
    /// `threadsPerObjectThreadgroup` is passed whether or not there is an
    /// object stage, because Metal documents itself as ignoring it when there
    /// is none — a branch here would be a second rule with nothing behind it.
    pub(super) fn draw_mesh_tasks_impl(&mut self, x: u32, y: u32, z: u32) {
        let Some(threads) = self.mesh_draw_target("draw_mesh_tasks") else {
            return;
        };
        // A draw of no threadgroups renders nothing, and Metal raises on a zero
        // extent — the same trade `crcbl_mtl::indirect_count` makes for a
        // dispatch of nothing.
        if x == 0 || y == 0 || z == 0 {
            return;
        }
        self.record(RenderCommand::DrawMeshTasks {
            groups: objc2_metal::MTLSize {
                width: to_ns(u64::from(x)),
                height: to_ns(u64::from(y)),
                depth: to_ns(u64::from(z)),
            },
            object: threads.object,
            mesh: threads.mesh,
        });
    }

    /// One `drawMeshThreadgroupsWithIndirectBuffer:indirectBufferOffset:…` per
    /// argument structure.
    ///
    /// The same loop the raster indirect draws take and for the same reason:
    /// Metal emits one draw per GPU-written structure and
    /// [`DrawIndirect::draw_count`] is a CPU value by definition, so N calls
    /// *are* the multi-draw rather than an approximation of it.
    /// `crcbl_mtl::draw` argues that in full; what differs here is only the
    /// structure's width — three words, which is
    /// `MTLDispatchThreadgroupsIndirectArguments` and is
    /// `VkDrawMeshTasksIndirectCommandEXT` and `D3D12_DISPATCH_MESH_ARGUMENTS`
    /// field for field, as the seam says.
    ///
    /// There is no count-limited twin because the seam has none: mesh work is
    /// culled by the amplification stage rather than by a count somebody
    /// wrote.
    pub(super) fn draw_mesh_tasks_indirect_impl(&mut self, draw: &DrawIndirect) {
        let Some(threads) = self.mesh_draw_target("draw_mesh_tasks_indirect") else {
            return;
        };
        let Some(args) = self.buffer(draw.args) else {
            return;
        };
        let plan = match crcbl_hal::plan_mesh_indirect(draw, args.length() as u64) {
            Ok(Some(plan)) => plan,
            // A draw of nothing, which the seam permits and which reads no
            // argument structure at all.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        for structure in 0..plan.count {
            self.record(RenderCommand::DrawMeshTasksIndirect {
                args: args.clone(),
                offset: to_ns(plan.offset(structure)),
                object: threads.object,
                mesh: threads.mesh,
            });
        }
    }

    /// The open render encoder and the topology a draw needs, or the failure
    /// that says which is missing.
    ///
    /// Metal takes the primitive type as a **draw** argument while the seam
    /// declares it on the pipeline, so every draw reads the value
    /// `bind_graphics_pipeline` recorded. With nothing bound there is no
    /// topology and no pipeline state, and Metal answers that by raising —
    /// which aborts the process — so it is refused here while it is still an
    /// error a caller can catch.
    fn draw_target(&mut self, what: &str) -> Option<objc2_metal::MTLPrimitiveType> {
        if !self.ok() {
            return None;
        }
        if !self.recording() {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} outside a render pass; the seam places every draw inside one"
            )));
            return None;
        }
        let Some(primitive) = self.bound_primitive else {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} with no graphics pipeline bound: Metal raises rather than reporting it, \
                 and a raise aborts the process"
            )));
            return None;
        };
        Some(primitive)
    }

    /// The threadgroup sizes a mesh draw needs, or the failure that says why
    /// there are none.
    ///
    /// [`draw_target`](Self::draw_target)'s mesh twin, and it asks a strictly
    /// stronger question: a mesh draw needs a *mesh* pipeline bound, and the
    /// seam's one handle type means a raster pipeline can be bound where one
    /// was meant. `crcbl_mtl::pipeline`'s `MeshThreadgroups` is present on
    /// exactly the pipelines built from an `MTLMeshRenderPipelineDescriptor`,
    /// so it answers both halves at once.
    fn mesh_draw_target(&mut self, what: &str) -> Option<crate::pipeline::MeshThreadgroups> {
        if !self.ok() {
            return None;
        }
        if !self.recording() {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} outside a render pass; the seam places every draw inside one"
            )));
            return None;
        }
        let Some(threads) = self.bound_mesh else {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} with no mesh pipeline bound: Metal takes both threadgroup sizes at \
                 drawMeshThreadgroups: and has neither from a raster pipeline or from nothing, \
                 and it answers the mismatch by raising — which aborts the process"
            )));
            return None;
        };
        Some(threads)
    }

    /// The shared body of the two indirect draws.
    ///
    /// One Metal call per argument structure; `crcbl_mtl::draw`'s
    /// [`plan_indirect`](crate::draw::plan_indirect) is what bounds the span
    /// they read first.
    fn indirect(&mut self, draw: &DrawIndirect, indexed: bool) {
        let Some(primitive) = self.draw_target(if indexed {
            "draw_indexed_indirect"
        } else {
            "draw_indirect"
        }) else {
            return;
        };
        let Some(args) = self.buffer(draw.args) else {
            return;
        };
        let plan = match crate::draw::plan_indirect(draw, indexed, args.length() as u64) {
            Ok(Some(plan)) => plan,
            // A draw of nothing, which the seam permits and which reads no
            // argument structure at all.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let index = self.indirect_index("draw_indexed_indirect", indexed);
        if !self.ok() {
            return;
        }
        self.record_indirect_draws(
            primitive,
            &args,
            index.as_ref(),
            (0..plan.count).map(|structure| plan.offset(structure)),
        );
    }

    /// The shared body of the two **count-limited** indirect draws.
    ///
    /// The same loop as [`indirect`](Self::indirect) with a prologue in front
    /// of it: a compute dispatch that reads the count and packs the argument
    /// structures the loop will draw from, leaving every structure at or past
    /// the count with no instances. `crcbl_mtl::indirect_count` holds the
    /// design, the ceiling and the reason the kernel copies rather than
    /// patching the caller's arguments in place.
    ///
    /// **The refusal comes first and is the device's**, matching how
    /// `crcbl-vk`'s own `indirect_count` refuses when
    /// [`Features::DRAW_INDIRECT_COUNT`] is absent: `crcbl_mtl::adapter` is
    /// where the flag is decided, and switching it off there is what turns this
    /// whole slice off.
    fn indirect_count(&mut self, draw: &DrawIndirectCount, indexed: bool) {
        let what = if indexed {
            "draw_indexed_indirect_count"
        } else {
            "draw_indirect_count"
        };
        if !self.ok() {
            return;
        }
        if !self
            .device
            .caps
            .features
            .contains(Features::DRAW_INDIRECT_COUNT)
        {
            self.fail(crate::MetalInstance::unsupported(
                crcbl_hal::METAL_NO_DRAW_INDIRECT_COUNT,
            ));
            return;
        }
        let Some(primitive) = self.draw_target(what) else {
            return;
        };
        let Some(args) = self.buffer(draw.args) else {
            return;
        };
        let Some(count) = self.buffer(draw.count_buffer) else {
            return;
        };
        let plan = match crate::indirect_count::plan_indirect_count(
            draw,
            indexed,
            args.length() as u64,
            count.length() as u64,
        ) {
            Ok(Some(plan)) => plan,
            // A `max_draw_count` of zero: no structure to pack and no draw to
            // issue, so the prologue is not recorded either.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let index = self.indirect_index(what, indexed);
        if !self.ok() {
            return;
        }
        let pipeline = match self.device.pack_pipeline() {
            Ok(pipeline) => pipeline,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(packed) = self.pack_buffer(plan.packed_bytes) else {
            return;
        };
        self.record_pack(PackDispatch {
            pipeline,
            count,
            source: args,
            packed: packed.clone(),
            params: plan.params,
            groups: to_ns(u64::from(plan.groups)),
        });
        // **The draws read `packed`, not the caller's buffer.** Reading the
        // caller's would draw the instance counts the kernel was there to
        // override.
        self.record_indirect_draws(
            primitive,
            &packed,
            index.as_ref(),
            (0..plan.draws).map(|structure| plan.offset(structure)),
        );
    }

    /// The bound index buffer's three draw arguments, resolved once for a whole
    /// multi-draw rather than once per structure.
    ///
    /// `None` is two things, and [`ok`](Self::ok) is what tells them apart — the
    /// same arrangement every recording method here uses, because a failure has
    /// nowhere to go until `finish`. Either the draw is not indexed, or it is
    /// and nothing is bound, in which case the caller has been told: Metal takes
    /// the index buffer as an argument of the draw and has no nil to pass for
    /// it.
    fn indirect_index(&mut self, what: &str, indexed: bool) -> Option<IndexArguments> {
        if !indexed {
            return None;
        }
        let Some(index) = self.index.as_ref() else {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} with no index buffer bound: Metal takes the buffer as an argument of the \
                 draw and has no nil to pass for it"
            )));
            return None;
        };
        Some((index.raw.clone(), index.index_type(), index.offset))
    }

    /// Records one indirect draw per argument structure, which is one Metal
    /// call per structure.
    ///
    /// **The loop *is* the multi-draw** — see `crcbl_mtl::draw` — so deferring
    /// it must not fold it into anything smaller. It is shared by the plain and
    /// the count-limited forms because the two differ only in which buffer the
    /// structures are in and how their number was arrived at; a second copy is a
    /// second place for the indexed arm to drift.
    fn record_indirect_draws(
        &mut self,
        primitive: objc2_metal::MTLPrimitiveType,
        args: &Retained<ProtocolObject<dyn MTLBuffer>>,
        index: Option<&IndexArguments>,
        offsets: impl Iterator<Item = u64>,
    ) {
        for offset in offsets {
            let offset = to_ns(offset);
            let command = match index {
                Some((raw, index_type, index_offset)) => RenderCommand::DrawIndexedIndirect {
                    primitive,
                    index_type: *index_type,
                    index_buffer: raw.clone(),
                    index_offset: to_ns(*index_offset),
                    args: args.clone(),
                    offset,
                },
                None => RenderCommand::DrawIndirect {
                    primitive,
                    args: args.clone(),
                    offset,
                },
            };
            self.record(command);
        }
    }

    /// Appends a packing dispatch to the open render pass's prologue.
    ///
    /// [`record`](Self::record)'s sibling, and silent for the same reason: every
    /// caller has already established that a pass is open, because
    /// [`draw_target`](Self::draw_target) said so with its own sentence.
    fn record_pack(&mut self, dispatch: PackDispatch) {
        if let Open::Render(recording) = &mut self.open {
            recording.prologue.push(dispatch);
        }
    }

    /// Allocates the buffer one count-limited draw's kernel packs into.
    ///
    /// **Private, and one per call.** Private because the CPU never reads it;
    /// one per call because a buffer shared between two draws — or between two
    /// frames — is a buffer one of them is still reading while the other packs
    /// it, and this backend has no allocator to hand back a region that is
    /// provably idle. `crcbl_mtl::indirect_count`'s ceiling is what keeps the
    /// allocation trivially small: at most eight argument structures, which is
    /// 160 bytes.
    ///
    /// It is released when the recording is dropped, and Metal keeps it alive
    /// from there: `crcbl_mtl::fault`'s command buffer is created with
    /// `retainedReferences` at its default of true, so the encoders that
    /// reference a resource retain it until the buffer completes. Every
    /// [`RenderCommand`] already depends on that.
    fn pack_buffer(&mut self, bytes: u64) -> Option<Retained<ProtocolObject<dyn MTLBuffer>>> {
        let Some(raw) = self.device.raw.newBufferWithLength_options(
            to_ns(bytes),
            conv::resource_options(crcbl_hal::MemoryLocation::DeviceLocal),
        ) else {
            // As `create_buffer`: nil is the allocation failing, and it is the
            // one failure the seam has a name for here.
            self.fail(HalError::OutOfDeviceMemory);
            return None;
        };
        raw.setLabel(Some(&NSString::from_str(PACK_BUFFER)));
        Some(raw)
    }
}
