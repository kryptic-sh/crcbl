//! Compute passes: pipeline binding, direct and indirect dispatches.

#[cfg(doc)]
use crcbl_hal::CommandEncoder;
use crcbl_hal::{
    BufferHandle,
    ComputePassDesc,
    ComputePipelineHandle,
    HalError,
};

use crate::draw::{
    IndirectKind,
    plan_indirect,
};

use super::Dx12CommandEncoder;

impl Dx12CommandEncoder {
    /// Opens a compute *scope*, and records nothing.
    ///
    /// D3D12 has no compute encoder to create — a `DIRECT` list takes both — so
    /// the only thing a compute pass is here is the bookkeeping that makes
    /// nesting an error. Every command that would go inside one refuses.
    pub(super) fn begin_compute_pass_impl(&mut self, desc: &ComputePassDesc<'_>) {
        if self.list().is_none() {
            return;
        }
        if self.in_render_pass || self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_compute_pass inside a pass; passes do not nest".to_string(),
            ));
            return;
        }
        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.compute_pass_label = true;
        }
        self.open_pass_timestamps("begin_compute_pass", desc.timestamp_writes);
        self.open_pass_statistics("begin_compute_pass", desc.statistics_writes);
        self.in_compute_pass = true;
    }

    /// Closes the scope, and forgets the pipeline it was bound in.
    ///
    /// Forgetting matters: the state object stays set on the command list, so a
    /// dispatch in a *later* pass with nothing bound would run the previous
    /// pass's shader against the previous pass's root arguments. Clearing here
    /// makes that the refusal [`dispatch`](CommandEncoder::dispatch) already writes.
    pub(super) fn end_compute_pass_impl(&mut self) {
        self.in_compute_pass = false;
        self.compute = None;
        self.close_pass_statistics();
        self.close_pass_timestamps();
        if core::mem::take(&mut self.compute_pass_label) {
            self.end_debug_label();
        }
    }

    /// Binds a compute pipeline state object and its root signature.
    ///
    /// The compute twin of
    /// [`bind_graphics_pipeline`](CommandEncoder::bind_graphics_pipeline), and everything
    /// that method's docs say about `SetPipelineState` not setting a root
    /// signature holds here — with the extra trap that a `DIRECT` command list
    /// carries a **graphics and a compute** root signature at once, so binding
    /// the graphics one would leave the dispatch reading whatever the last draw
    /// bound.
    pub(super) fn bind_compute_pipeline_impl(&mut self, pipeline: ComputePipelineHandle) {
        if self.list().is_none() || !self.inside_a_compute_pass("bind_compute_pipeline") {
            return;
        }
        let bound = match self.device.compute_pipeline(pipeline) {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is a live command list in the recording state, and each
        // interface is one this encoder holds a reference to for the duration of
        // the call.
        unsafe {
            list.SetComputeRootSignature(&bound.root_signature);
            list.SetPipelineState(&bound.raw);
        }
        self.compute = Some(bound);
        // The mirror of `bind_graphics_pipeline`'s last line, and the same
        // reason: one command list, one pipeline state object.
        self.pipeline = None;
    }

    /// `Dispatch`, in workgroups.
    ///
    /// **A dispatch with no compute pipeline bound fails the encoder**, for the
    /// reason [`draw`](CommandEncoder::draw) gives: D3D12 runs nothing and reports
    /// nothing, and nothing is what a caller reading an unwritten buffer cannot
    /// tell from a shader that wrote nothing.
    pub(super) fn dispatch_impl(&mut self, x: u32, y: u32, z: u32) {
        if self.list().is_none() || !self.inside_a_compute_pass("dispatch") {
            return;
        }
        if self.compute.is_none() {
            self.fail(HalError::InvalidDescriptor(
                "a dispatch with no compute pipeline bound; D3D12 would run nothing and report \
                 nothing"
                    .to_string(),
            ));
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the call takes three
        // scalars.
        unsafe { list.Dispatch(x, y, z) };
    }

    /// `ExecuteIndirect` with a `DISPATCH` command signature and one command.
    ///
    /// D3D12 has no `vkCmdDispatchIndirect`. What it has is `ExecuteIndirect`,
    /// which reads *any* argument layout a command signature describes — so the
    /// seam's call is the degenerate case: one command, whose arguments are a
    /// `D3D12_DISPATCH_ARGUMENTS`, and no count buffer. See
    /// [`DeviceInner::indirect_signature`](crate::device::DeviceInner::indirect_signature)
    /// for the object, which is created once per `(kind, stride)` and cached on
    /// the device.
    ///
    /// The span is checked against the buffer's own size before the call.
    /// `ExecuteIndirect` reads twelve bytes at the offset and bounds-checks
    /// neither, so a short buffer is a GPU fault where this is an error a caller
    /// can catch — the same trade `crcbl-mtl` makes for the same reason.
    pub(super) fn dispatch_indirect_impl(&mut self, args: BufferHandle, offset: u64) {
        if self.list().is_none() || !self.inside_a_compute_pass("dispatch_indirect") {
            return;
        }
        if self.compute.is_none() {
            self.fail(HalError::InvalidDescriptor(
                "an indirect dispatch with no compute pipeline bound; D3D12 would run nothing and \
                 report nothing"
                    .to_string(),
            ));
            return;
        }
        let Some(buffer) = self.buffer(args) else {
            return;
        };
        let plan = match plan_indirect(IndirectKind::Dispatch, offset, 1, 0, buffer.size) {
            Ok(Some(plan)) => plan,
            // Unreachable through a count of one, and dropped rather than
            // refused if it ever becomes reachable: a call of no commands is not
            // an error anywhere else in this module either.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let signature = match self
            .device
            .indirect_signature(IndirectKind::Dispatch, plan.stride)
        {
            Ok(signature) => signature,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, `signature` is a live command
        // signature this device owns for exactly this layout and stride, and
        // `buffer.raw` is a live resource this encoder retained above. The
        // argument span was checked against the buffer's own size, and the count
        // buffer is `None` — legal for a signature whose command count is a
        // constant.
        unsafe {
            list.ExecuteIndirect(&signature, plan.count, &buffer.raw, offset, None, 0);
        }
    }

    /// Whether a compute command may be recorded here.
    ///
    /// The mirror of [`outside_a_pass`](Self::outside_a_pass), and the same
    /// argument: `crcbl-hal`'s `null` recorder makes a dispatch outside a
    /// compute pass a validation error, so a graph that mis-nests fails its own
    /// unit suite — and a backend that accepted it would make the two disagree.
    ///
    /// D3D12 itself would take the call: a `DIRECT` list has both bind points
    /// open at all times. That is exactly why this has to be checked here rather
    /// than left to the runtime, which reports nothing.
    fn inside_a_compute_pass(&mut self, what: &str) -> bool {
        if self.in_compute_pass {
            return true;
        }
        self.fail(HalError::InvalidDescriptor(format!(
            "{what} outside a compute pass; the seam records compute work inside one, and the \
             open scope is the only signal a backend gets about which bind point a group is for"
        )));
        false
    }
}
