//! Graphics pipeline and index-buffer binding, bind groups and push constants.

#[cfg(doc)]
use crcbl_hal::CommandEncoder;
use crcbl_hal::{
    BindGroupHandle,
    BufferHandle,
    GraphicsPipelineHandle,
    IndexFormat,
    PipelineLayoutHandle,
    ShaderStages,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_INDEX_BUFFER_VIEW,
    D3D12_ROOT_PARAMETER_TYPE_CBV,
    D3D12_ROOT_PARAMETER_TYPE_SRV,
    ID3D12GraphicsCommandList,
    ID3D12RootSignature,
};

use crate::conv;
use crate::device::BoundRoot;
use crate::draw::plan_index_binding;

use super::Dx12CommandEncoder;

impl Dx12CommandEncoder {
    /// Binds a pipeline state object, its root signature, and the two pieces of
    /// state D3D12 keeps on the command list.
    ///
    /// **`SetPipelineState` does not set a root signature.** A command list
    /// carries one of its own, and a draw whose PSO and root signature disagree
    /// is undefined behaviour the debug layer reports and a release runtime does
    /// not — so the pipeline entry carries the signature it was built against
    /// and both are set here.
    ///
    /// Setting the root signature also **resets every root argument**, so a
    /// caller must bind its groups after its pipeline. That is the order
    /// `crcbl_hal::CommandEncoder` already documents, and it is Vulkan's rule
    /// too.
    pub(super) fn bind_graphics_pipeline_impl(&mut self, pipeline: GraphicsPipelineHandle) {
        if self.list().is_none() {
            return;
        }
        let bound = match self.device.graphics_pipeline(pipeline) {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // **No `OMSetStencilRef` here.** The stencil reference is pass state on
        // the seam and a pipeline carries none, so a bind must leave whatever
        // `set_stencil_reference` last put on the list — see
        // `crcbl_hal::StencilState`. Re-applying a pipeline-side value here is
        // what made the same stream draw differently on D3D12 and Vulkan.
        //
        // SAFETY: `list` is a live command list in the recording state, and each
        // interface is one this encoder holds a reference to for the duration of
        // the call. `IASetPrimitiveTopology` takes a scalar.
        unsafe {
            list.SetGraphicsRootSignature(&bound.root_signature);
            list.SetPipelineState(&bound.raw);
            // A mesh pipeline has no topology to replay — there is no input
            // assembler behind it — and `IASetPrimitiveTopology(UNDEFINED)` is
            // a debug-layer error rather than the no-op it looks like.
            if let Some(topology) = bound.topology {
                list.IASetPrimitiveTopology(topology);
            }
        }
        self.pipeline = Some(bound);
        // **A command list has one pipeline state object, not one per bind
        // point.** Setting this one replaced whatever a compute pass left, so a
        // later dispatch that did not rebind would run *this* object as a
        // compute shader. Forgetting here is what turns that into the refusal
        // `dispatch` already writes.
        self.compute = None;
    }

    /// Sets the `D3D12_INDEX_BUFFER_VIEW` a later indexed draw reads.
    ///
    /// D3D12's view is an address, a byte count and a format rather than a
    /// buffer and an offset, so the offset is folded into
    /// `GetGPUVirtualAddress` and the size is what is left of the allocation —
    /// see [`crate::draw::plan_index_binding`] for the two rules that makes
    /// checkable, and for why `SizeInBytes` is the only bound an indexed draw
    /// needs.
    ///
    /// **The binding is command-list state and survives a pass boundary**, which
    /// is Vulkan's rule and not Metal's: `IASetIndexBuffer` is recorded here
    /// rather than replayed at the draw, so this is legal outside a render pass
    /// too. `crcbl-mtl` carries the binding across to the draw instead, because
    /// `drawIndexedPrimitives:` takes the buffer as an argument.
    pub(super) fn bind_index_buffer_impl(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        format: IndexFormat,
    ) {
        if self.list().is_none() {
            return;
        }
        let Some(resolved) = self.buffer(buffer) else {
            return;
        };
        let size = match plan_index_binding(offset, format, resolved.size) {
            Ok(size) => size,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        // SAFETY: `resolved.raw` is a live buffer resource this encoder just
        // retained, and `GetGPUVirtualAddress` takes nothing and reads no state.
        let base = unsafe { resolved.raw.GetGPUVirtualAddress() };
        let view = D3D12_INDEX_BUFFER_VIEW {
            BufferLocation: base + offset,
            SizeInBytes: size,
            Format: conv::index_format(format),
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and `view` is a live, fully
        // initialised local borrowed for the duration of the call. Its address
        // is inside an allocation this encoder holds a reference to, aligned to
        // the index width, and its size was bounded by the allocation's own.
        unsafe { list.IASetIndexBuffer(Some(&raw const view)) };
        self.index_buffer = true;
    }

    /// Binds a bind group's descriptor tables and root descriptors at the root
    /// parameters the pipeline layout put them at.
    ///
    /// **A dynamic offset reaches a root descriptor, not a table.** A descriptor
    /// table has no offset to apply, so `crcbl_dx12::binding` plans a `dynamic`
    /// binding as a root CBV/SRV/UAV — which takes a GPU virtual address rather
    /// than a handle — and the offset is added on the way to
    /// `SetGraphicsRootConstantBufferView` here. `crcbl_dx12::device::bind_group`
    /// has already checked the count, the alignment and the bounds.
    ///
    /// **Which bind point anything lands on is decided by the open scope**, and
    /// nothing else: the seam gives a backend no other signal, which is why it
    /// asks a caller to bind its groups inside the pass they are for. That is
    /// `crcbl-vk`'s rule verbatim, and here it is the difference between
    /// `SetComputeRootDescriptorTable` and its graphics twin — a `DIRECT`
    /// command list has both, and the wrong one leaves the dispatch reading the
    /// last draw's arguments.
    ///
    /// **A bind with no pipeline at its bind point sets the layout's root
    /// signature first** — see
    /// [`set_root_signature_if_unbound`](Self::set_root_signature_if_unbound).
    pub(super) fn bind_group_impl(
        &mut self,
        index: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) {
        if self.list().is_none() {
            return;
        }
        let held = self.bound_groups.get(&group).copied().unwrap_or(0);
        let bound = match self
            .device
            .bind_group(index, group, dynamic_offsets, layout, held)
        {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        self.bound_groups.insert(group, held + bound.retained.len());
        #[cfg(test)]
        {
            self.group_references += bound.retained.len();
        }
        for resource in &bound.retained {
            self.retain(resource);
        }
        self.set_root_signature_if_unbound(&bound.root_signature);
        let compute = self.in_compute_pass;
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording. `bound.heaps` is a live slice of
        // shader-visible heaps this device owns, borrowed for the call and
        // containing no null entry — `VisibleHeaps::bound` drops a heap that was
        // never created rather than passing one. Each table base is an address
        // inside one of exactly those heaps, and each root descriptor's address
        // is inside a buffer this encoder now holds a reference to; both are at
        // a root parameter index the pipeline layout's own root signature
        // declares, of the type declared there.
        unsafe {
            if !bound.heaps.is_empty() {
                list.SetDescriptorHeaps(&bound.heaps);
            }
            for (root, base) in bound.views.into_iter().chain(bound.samplers) {
                if compute {
                    list.SetComputeRootDescriptorTable(root, base);
                } else {
                    list.SetGraphicsRootDescriptorTable(root, base);
                }
            }
            for root in bound.roots {
                set_root_descriptor(list, compute, root);
            }
        }
    }

    /// Sets root constants at the parameter the pipeline layout put them at.
    ///
    /// **The caller's `stages` are not consulted, and the layout's are not
    /// re-applied either.** A `D3D12_ROOT_CONSTANTS` parameter carries its
    /// `ShaderVisibility` in the *signature*, decided when the layout was
    /// created; `SetGraphicsRoot32BitConstants` names a parameter index and
    /// nothing about stages, so there is no per-write mask to honour and none to
    /// get wrong. `crcbl-vk` passes the layout's mask rather than the caller's
    /// for the mirror-image reason — `vkCmdPushConstants` demands the declared
    /// one.
    ///
    /// **Which bind point it lands on is the open scope**, exactly as
    /// [`bind_group`](CommandEncoder::bind_group): a `DIRECT` command list carries a
    /// graphics and a compute root signature, and constants set on the wrong one
    /// leave the dispatch reading whatever the last draw put there.
    ///
    /// **A push with no pipeline at its bind point sets the layout's root
    /// signature first**, exactly as `bind_group` does — see
    /// [`set_root_signature_if_unbound`](Self::set_root_signature_if_unbound).
    pub(super) fn push_constants_impl(
        &mut self,
        _stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) {
        if self.list().is_none() {
            return;
        }
        let (write, root_signature) = match self.device.push_constants(layout, offset, data) {
            Ok(resolved) => resolved,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let words = write.words();
        if words.is_empty() {
            // Nothing was asked for. The layout was still checked above, which
            // is what keeps an empty write through a layout that declares no
            // range a refusal rather than a quiet no-op.
            return;
        }
        self.set_root_signature_if_unbound(&root_signature);
        let compute = self.in_compute_pass;
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording. `words` is a live slice this
        // encoder owns for the duration of the call and `count` is its own
        // length, so the runtime reads `count` 32-bit values out of an
        // allocation that holds at least that many. `parameter`,
        // `DestOffsetIn32BitValues` and the count all come from
        // `crate::root::write`, checked against the range `layout` declares —
        // and the seam requires a caller to name the layout its bound pipeline
        // was created with, which is the same obligation `bind_group` rests a
        // table's parameter index on.
        let count = u32::try_from(words.len()).unwrap_or(u32::MAX);
        let source = words.as_ptr().cast();
        unsafe {
            if compute {
                list.SetComputeRoot32BitConstants(write.parameter, count, source, write.dest_word);
            } else {
                list.SetGraphicsRoot32BitConstants(write.parameter, count, source, write.dest_word);
            }
        }
    }

    /// Sets `signature` at the open scope's bind point when no pipeline is bound
    /// there, so a root argument recorded before any pipeline has a root
    /// signature to index into.
    ///
    /// **A root argument is an index into the command list's current root
    /// signature**, and before any is set there is nothing for it to index —
    /// WARP records the call anyway, while AMD's driver fails the whole list at
    /// `Close` with `DXGI_ERROR_DEVICE_REMOVED`. The seam permits a bind or a
    /// push before a pipeline, as Vulkan does, so the backend supplies the
    /// signature the layout names. With a pipeline bound its signature is left
    /// alone: replacing it would reset the arguments set before this one.
    ///
    /// The pipeline bound later sets its own signature, which is this same
    /// object when it was built from the same layout. That the arguments survive
    /// it is measured rather than assumed, by
    /// `a_group_bound_before_its_pipeline_is_still_bound_at_the_dispatch` and
    /// `push_constants_recorded_before_their_pipeline_reach_the_dispatch` in
    /// `crates/crcbl/tests/hal_seam_e2e.rs`.
    fn set_root_signature_if_unbound(&self, signature: &ID3D12RootSignature) {
        let compute = self.in_compute_pass;
        let unbound = if compute {
            self.compute.is_none()
        } else {
            self.pipeline.is_none()
        };
        if !unbound {
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the signature is one this
        // device created, borrowed from the caller for the duration of the call.
        unsafe {
            if compute {
                list.SetComputeRootSignature(signature);
            } else {
                list.SetGraphicsRootSignature(signature);
            }
        }
    }
}

/// Sets one root descriptor's address, through the call its parameter type
/// names.
///
/// Six calls rather than one because D3D12 has six: a root CBV, SRV and UAV are
/// three different root parameter types, and each has a graphics and a compute
/// form because a `DIRECT` command list carries a root signature of each. All
/// six take a bare `u64` GPU virtual address, which is the property that makes a
/// dynamic offset free here — see `crcbl_dx12::root`.
fn set_root_descriptor(list: &ID3D12GraphicsCommandList, compute: bool, root: BoundRoot) {
    let (parameter, address) = (root.parameter, root.address);
    // SAFETY: `list` is live and recording. `address` is inside a buffer
    // resource the encoder holds a reference to, and `parameter` is a root
    // parameter index the bound root signature declares with exactly this
    // parameter type — both come from `crcbl_dx12::root`, which laid the
    // signature out and resolved the address against it.
    unsafe {
        match (compute, root.parameter_type) {
            (true, D3D12_ROOT_PARAMETER_TYPE_CBV) => {
                list.SetComputeRootConstantBufferView(parameter, address);
            }
            (false, D3D12_ROOT_PARAMETER_TYPE_CBV) => {
                list.SetGraphicsRootConstantBufferView(parameter, address);
            }
            (true, D3D12_ROOT_PARAMETER_TYPE_SRV) => {
                list.SetComputeRootShaderResourceView(parameter, address);
            }
            (false, D3D12_ROOT_PARAMETER_TYPE_SRV) => {
                list.SetGraphicsRootShaderResourceView(parameter, address);
            }
            // `RootPlan::parameter_type` produces exactly those two and the UAV,
            // so this is the writable storage buffer and cannot be anything
            // else.
            (true, _) => list.SetComputeRootUnorderedAccessView(parameter, address),
            (false, _) => list.SetGraphicsRootUnorderedAccessView(parameter, address),
        }
    }
}
