//! Draw calls: direct, indexed, indirect, count-limited and mesh.

use core::ops::Range;

use crcbl_hal::{
    BackendKind,
    DrawIndirect,
    DrawIndirectCount,
    HalError,
};
#[cfg(doc)]
use crcbl_hal::{
    CommandEncoder,
    GraphicsPipelineHandle,
};
use windows::Win32::Graphics::Direct3D12::{
    ID3D12CommandSignature,
    ID3D12GraphicsCommandList6,
};
use windows::core::Interface;

use crate::draw::{
    IndirectKind,
    check_count,
    plan_indirect,
};
use crate::grant::{
    self,
    GatedDraw,
};

use super::Dx12CommandEncoder;
#[cfg(doc)]
use super::copies::NO_D24_DEPTH_FOOTPRINT;

/// A *permanent* refusal, on the same terms as [`NO_D24_DEPTH_FOOTPRINT`] and
/// [`crate::pipeline`]'s `NO_PIPELINE_STATE_STREAM`: no amount of work makes
/// `ID3D12GraphicsCommandList6` appear on a runtime that predates it.
///
/// Written out rather than left to an `expect` because a `QueryInterface` that
/// fails is a mismatched Windows and not a bug in this crate — and because it
/// should be unreachable in practice: the interface and the mesh stages shipped
/// together, so a caller with a mesh pipeline to bind already got one out of
/// `ID3D12Device2`.
const NO_DISPATCH_MESH: &str = "draw_mesh_tasks: DispatchMesh lives on ID3D12GraphicsCommandList6, and this runtime's \
     command list does not implement that interface";

impl Dx12CommandEncoder {
    /// `DrawInstanced`, with the seam's two ranges as D3D12's four scalars.
    ///
    /// **A draw with no pipeline bound fails the encoder rather than being
    /// dropped.** D3D12 would draw nothing with no pipeline state object set,
    /// and nothing is exactly what a caller reading a blank attachment cannot
    /// tell from a shader that wrote nothing.
    pub(super) fn draw_impl(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        if self.list().is_none() || !self.drawable("a draw") {
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the call takes four scalars.
        // `saturating_sub` is what makes an empty or inverted range a zero
        // count rather than a wrap to four billion vertices.
        unsafe {
            list.DrawInstanced(
                vertices.end.saturating_sub(vertices.start),
                instances.end.saturating_sub(instances.start),
                vertices.start,
                instances.start,
            );
        }
    }

    /// `DrawIndexedInstanced`, with the seam's two ranges and its base vertex as
    /// D3D12's five scalars.
    ///
    /// **Both bases are passed through exactly as they arrive**, and D3D12
    /// excludes both from the ids the shader sees: `SV_VertexID` is the value
    /// read out of the index buffer and `SV_InstanceID` counts from zero,
    /// neither picking up `BaseVertexLocation` or `StartInstanceLocation`. That
    /// is the lowering `crates/crcbl-shaders/shaders/mesh.slang`'s header
    /// measured, and it is why the engine's own draws pass zero for both: WGSL
    /// and MSL *include* the bases, so zero is the only value all four targets
    /// agree on. Nothing here enforces that — it is the caller's rule, and a
    /// backend that quietly zeroed a base it was handed would be lying to the
    /// one target that reads it correctly.
    ///
    /// A draw with no pipeline or no index buffer bound fails the encoder, for
    /// the reason [`draw`](CommandEncoder::draw) gives: D3D12 rasterises nothing and
    /// reports nothing, and nothing is what a caller reading a blank attachment
    /// cannot tell from a shader that wrote nothing.
    pub(super) fn draw_indexed_impl(
        &mut self,
        indices: Range<u32>,
        base_vertex: i32,
        instances: Range<u32>,
    ) {
        if self.list().is_none() || !self.drawable("an indexed draw") {
            return;
        }
        if !self.index_buffer {
            self.fail(HalError::InvalidDescriptor(
                "an indexed draw with no index buffer bound; D3D12 would read indices through no \
                 view and rasterise nothing"
                    .to_string(),
            ));
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the call takes five scalars.
        // `saturating_sub` is what makes an empty or inverted range a zero count
        // rather than a wrap to four billion indices.
        unsafe {
            list.DrawIndexedInstanced(
                indices.end.saturating_sub(indices.start),
                instances.end.saturating_sub(instances.start),
                indices.start,
                base_vertex,
                instances.start,
            );
        }
    }

    pub(super) fn draw_indirect_impl(&mut self, draw: &DrawIndirect) {
        self.indirect(draw, IndirectKind::Draw);
    }

    pub(super) fn draw_indexed_indirect_impl(&mut self, draw: &DrawIndirect) {
        self.indirect(draw, IndirectKind::DrawIndexed);
    }

    pub(super) fn draw_indirect_count_impl(&mut self, draw: &DrawIndirectCount) {
        if self.list().is_none() || !self.granted(GatedDraw::IndirectCount) {
            return;
        }
        self.indirect_count(draw, IndirectKind::Draw);
    }

    pub(super) fn draw_indexed_indirect_count_impl(&mut self, draw: &DrawIndirectCount) {
        if self.list().is_none() || !self.granted(GatedDraw::IndexedIndirectCount) {
            return;
        }
        self.indirect_count(draw, IndirectKind::DrawIndexed);
    }

    /// `DispatchMesh`, which lives on `ID3D12GraphicsCommandList6` and nowhere
    /// else.
    ///
    /// **The interface is queried per call rather than kept.** A `QueryInterface`
    /// is an atomic increment and a vtable walk beside a command list that is
    /// already recording, and keeping a second interface on the encoder would
    /// mean every `Dx12CommandEncoder` — most of which never dispatch a mesh —
    /// pays for one at construction and holds a reference to it. The refusal
    /// path is the reason it can fail at all: `ID3D12GraphicsCommandList6`
    /// arrived with the mesh stages themselves, so a runtime without it is a
    /// runtime `create_mesh_pipeline` would already have refused.
    ///
    /// A dispatch with no pipeline bound fails the encoder, for the reason
    /// [`draw`](CommandEncoder::draw) gives. The seam deliberately does **not** track
    /// whether the pipeline bound is a *mesh* one — see
    /// `crcbl_hal::MeshPipelineDesc` on why both kinds share
    /// [`GraphicsPipelineHandle`] — so that pairing is the debug layer's to
    /// catch, here as everywhere else.
    pub(super) fn draw_mesh_tasks_impl(&mut self, x: u32, y: u32, z: u32) {
        if self.list().is_none()
            || !self.granted(GatedDraw::MeshTasks)
            || !self.drawable("a mesh draw")
        {
            return;
        }
        self.note_mesh_draw();
        let Some(list) = self.list() else { return };
        match list.cast::<ID3D12GraphicsCommandList6>() {
            // SAFETY: the cast handed back an interface onto the same live,
            // recording command list, and `DispatchMesh` takes three scalars.
            Ok(list) => unsafe { list.DispatchMesh(x, y, z) },
            Err(error) => {
                crcbl_core::log::debug!(
                    "crcbl-dx12: this command list is not an ID3D12GraphicsCommandList6: {error}"
                );
                self.fail(HalError::Unsupported {
                    backend: BackendKind::Dx12,
                    what: NO_DISPATCH_MESH,
                });
            }
        }
    }

    /// `ExecuteIndirect` through a `D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH`
    /// command signature.
    ///
    /// Every bounds and stride rule is the other indirect calls', because
    /// `D3D12_DISPATCH_MESH_ARGUMENTS` is one more argument layout rather than
    /// one more call — see [`crate::draw`] on why it is its own
    /// [`IndirectKind`] despite being the same three words a compute dispatch's
    /// arguments are.
    ///
    /// There is no count-buffer twin because the seam has none: mesh work is
    /// culled by the amplification stage rather than by a count somebody wrote.
    pub(super) fn draw_mesh_tasks_indirect_impl(&mut self, draw: &DrawIndirect) {
        if self.list().is_none() || !self.granted(GatedDraw::MeshTasksIndirect) {
            return;
        }
        self.note_mesh_draw();
        self.indirect(draw, IndirectKind::DispatchMesh);
    }

    /// Whether the device was granted what this verb needs, or the refusal
    /// recorded. Asked before anything about the pass, so an ungranted call is
    /// `Unsupported` whatever else is wrong with it.
    fn granted(&mut self, draw: GatedDraw) -> bool {
        match grant::check_draw(draw, self.device.caps.features) {
            Ok(()) => true,
            Err(error) => {
                self.fail(error);
                false
            }
        }
    }

    /// Whether a draw may be recorded, or the refusal saying it may not.
    ///
    /// **A draw with no pipeline bound fails the encoder rather than being
    /// dropped.** D3D12 would draw nothing with no pipeline state object set,
    /// and nothing is exactly what a caller reading a blank attachment cannot
    /// tell from a shader that wrote nothing. Shared by every draw entry point
    /// so the five spell one rule rather than five.
    fn drawable(&mut self, what: &str) -> bool {
        if self.pipeline.is_some() {
            return true;
        }
        self.fail(HalError::InvalidDescriptor(format!(
            "{what} with no graphics pipeline bound; D3D12 would rasterise nothing and report \
             nothing"
        )));
        false
    }

    /// `ExecuteIndirect` with a `DRAW` or `DRAW_INDEXED` command signature and a
    /// count the CPU knows.
    ///
    /// The body of [`draw_indirect`](CommandEncoder::draw_indirect) and
    /// [`draw_indexed_indirect`](CommandEncoder::draw_indexed_indirect), which
    /// differ only in which argument structure the signature describes.
    ///
    /// **`MaxCommandCount` is the whole of `MULTI_DRAW_INDIRECT` here.** One
    /// call emits `draw_count` draws from `draw_count` argument structures, so
    /// this is D3D12's native multi-draw rather than a loop standing in for one
    /// — which is what `crcbl-mtl` has to do, and why its module docs argue that
    /// the loop *is* the feature there.
    fn indirect(&mut self, draw: &DrawIndirect, kind: IndirectKind) {
        if self.list().is_none() || !self.drawable(kind.what()) || !self.indexed_for(kind) {
            return;
        }
        let Some(args) = self.buffer(draw.args) else {
            return;
        };
        let plan = match plan_indirect(kind, draw.offset, draw.draw_count, draw.stride, args.size) {
            Ok(Some(plan)) => plan,
            // A draw of nothing, which the seam allows and D3D12 has no call
            // for: `MaxCommandCount` of zero is not a legal `ExecuteIndirect`.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(signature) = self.signature(kind, plan.stride) else {
            return;
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, `signature` is a live command
        // signature this device owns for exactly this layout and stride, and
        // `args.raw` is a live resource this encoder retained above. The span
        // every structure lies in was checked against the buffer's own size, and
        // the count buffer is `None` — legal for a signature whose command count
        // is a constant.
        unsafe {
            list.ExecuteIndirect(&signature, plan.count, &args.raw, draw.offset, None, 0);
        }
    }

    /// `ExecuteIndirect` with a count buffer, which is the whole of
    /// [`DRAW_INDIRECT_COUNT`](crcbl_hal::Features::DRAW_INDIRECT_COUNT).
    ///
    /// `pCountBuffer` is a parameter of the same call the CPU-count path makes,
    /// so the signature is shared and nothing about this is emulated: D3D12
    /// reads the `u32`, clamps it to `MaxCommandCount`, and executes that many.
    /// `crcbl-mtl` refuses the same two entry points because Metal has no such
    /// parameter — see `crcbl_mtl::draw` — which is the difference that puts
    /// D3D12 on [`IndirectCount`](crcbl_hal::GeometryPath::IndirectCount) and
    /// Metal on the per-batch arm.
    fn indirect_count(&mut self, draw: &DrawIndirectCount, kind: IndirectKind) {
        if self.list().is_none() || !self.drawable(kind.what()) || !self.indexed_for(kind) {
            return;
        }
        let Some(args) = self.buffer(draw.args) else {
            return;
        };
        let Some(count) = self.buffer(draw.count_buffer) else {
            return;
        };
        let plan = match plan_indirect(
            kind,
            draw.args_offset,
            draw.max_draw_count,
            draw.stride,
            args.size,
        ) {
            Ok(Some(plan)) => plan,
            // A ceiling of zero reads neither buffer, so neither is checked and
            // there is nothing to record. See `crate::draw::plan_indirect`.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        if let Err(error) = check_count(kind, draw.count_offset, count.size) {
            self.fail(error);
            return;
        }
        let Some(signature) = self.signature(kind, plan.stride) else {
            return;
        };
        let Some(list) = self.list() else { return };
        // SAFETY: as `indirect`, plus `count.raw`, a live resource this encoder
        // also retained, whose `u32` at `count_offset` was just checked to be
        // inside it.
        unsafe {
            list.ExecuteIndirect(
                &signature,
                plan.count,
                &args.raw,
                draw.args_offset,
                &count.raw,
                draw.count_offset,
            );
        }
    }

    /// Refuses an *indexed* indirect draw with no index buffer bound.
    ///
    /// The indirect twin of the check [`draw_indexed`](CommandEncoder::draw_indexed)
    /// makes, and it has to be a separate one because the argument structure is
    /// what says how many indices to read: with no view bound D3D12 reads them
    /// through nothing and rasterises nothing, which is indistinguishable from a
    /// cull pass that emitted no work.
    fn indexed_for(&mut self, kind: IndirectKind) -> bool {
        if kind != IndirectKind::DrawIndexed || self.index_buffer {
            return true;
        }
        self.fail(HalError::InvalidDescriptor(
            "an indexed indirect draw with no index buffer bound; D3D12 would read indices \
             through no view and rasterise nothing"
                .to_string(),
        ));
        false
    }

    /// The command signature for one layout and stride, or the failure recorded.
    fn signature(&mut self, kind: IndirectKind, stride: u32) -> Option<ID3D12CommandSignature> {
        match self.device.indirect_signature(kind, stride) {
            Ok(signature) => Some(signature),
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }
}
