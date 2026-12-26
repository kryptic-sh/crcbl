//! Dropping a device, in order.

use super::DeviceInner;

impl Drop for DeviceInner {
    /// Waits for the queue before anything the queue may still be reading is
    /// released.
    ///
    /// Dropping this struct releases the retire queue's references *and* every
    /// live pool entry's, and D3D12 does not wait for its queue when the queue
    /// itself is released. So a device dropped with work in flight would free
    /// resources the GPU is mid-copy on — the same use-after-free the retire
    /// queue exists to prevent, arriving through the one path the queue cannot
    /// see.
    ///
    /// A failed wait is logged rather than propagated: `Drop` has nowhere to
    /// return, and a device that has already been lost has nothing left to
    /// protect.
    fn drop(&mut self) {
        let target = self.state().next_fence_value;
        if let Err(error) = self.wait_for(target) {
            crcbl_core::log::error!(
                "crcbl-dx12: a device was dropped without reaching fence {target}: {error}"
            );
        }
        let mut state = self.state();
        // **What the caller never destroyed, named.** `crcbl-vk` has reported
        // this since it was written and found four real leaks the afternoon it
        // learned to name kinds rather than count; this backend's suites had no
        // equivalent, so a leak here was invisible. Same message and same
        // shape, so a reader who knows one knows the other.
        //
        // Dropping the pools below releases the COM references regardless, so
        // this is a diagnostic and not a repair — which is why it warns rather
        // than failing anything.
        let kinds = [
            ("buffer", state.buffers.len()),
            ("image", state.images.len()),
            ("image view", state.views.len()),
            ("sampler", state.samplers.len()),
            ("command buffer", state.command_buffers.len()),
            ("readback", state.readbacks.len()),
            ("semaphore", state.semaphores.len()),
            ("query set", state.query_sets.len()),
            ("shader module", state.shader_modules.len()),
            ("bind group layout", state.bind_group_layouts.len()),
            ("bind group", state.bind_groups.len()),
            ("pipeline layout", state.pipeline_layouts.len()),
            ("graphics pipeline", state.graphics_pipelines.len()),
            ("compute pipeline", state.compute_pipelines.len()),
        ];
        let live: usize = kinds.iter().map(|(_, count)| count).sum();
        if live > 0 {
            let named = kinds
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{count} {kind}"))
                .collect::<Vec<_>>()
                .join(", ");
            crcbl_core::log::warn!(
                "crcbl-dx12: {live} object(s) still alive at device teardown ({named})"
            );
        }
        let pending = state.retire.pending();
        if pending > 0 {
            crcbl_core::log::debug!(
                "crcbl-dx12: releasing {pending} retired batches at device teardown"
            );
        }
        state.retire.drain_all();
    }
}
