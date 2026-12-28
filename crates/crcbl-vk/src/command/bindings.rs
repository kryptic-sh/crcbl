//! Graphics pipeline and index-buffer binding, bind groups and push constants.

use ash::vk;
use ash::vk::Handle as _;

use crcbl_core::Handle;
use crcbl_hal::{
    BindGroupHandle,
    BufferHandle,
    GraphicsPipelineHandle,
    HalError,
    IndexFormat,
    PipelineLayoutHandle,
    ShaderStages,
};

use super::VkCommandEncoder;

impl VkCommandEncoder {
    pub(super) fn bind_graphics_pipeline_impl(&mut self, pipeline: GraphicsPipelineHandle) {
        let Some(raw) = self.resolve_pipeline(pipeline.cast(), "graphics pipeline") else {
            return;
        };
        // SAFETY: `self.raw` is recording inside a rendering scope and `raw` is
        // a live graphics pipeline of this device.
        unsafe {
            self.device
                .raw
                .cmd_bind_pipeline(self.raw, vk::PipelineBindPoint::GRAPHICS, raw);
        }
    }

    pub(super) fn bind_index_buffer_impl(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        format: IndexFormat,
    ) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let Ok(raw) = self.device.buffer_raw(&state, buffer) else {
            drop(state);
            self.fail(HalError::invalid_handle("buffer", buffer));
            return;
        };
        drop(state);
        self.use_object(raw.as_raw());
        let index_type = match format {
            IndexFormat::Uint16 => vk::IndexType::UINT16,
            IndexFormat::Uint32 => vk::IndexType::UINT32,
        };
        // SAFETY: `self.raw` is recording inside a render pass and `raw` is a
        // live buffer with `INDEX` usage.
        unsafe {
            self.device
                .raw
                .cmd_bind_index_buffer(self.raw, raw, offset, index_type);
        }
    }

    pub(super) fn bind_group_impl(
        &mut self,
        slot: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) {
        if !self.ok() {
            return;
        }
        let bind_point = self.current_bind_point();
        let state = self.device.state();
        let (record, pool, group_layout) =
            match crate::device::lookup(&state.bind_groups, "bind group", group, &self.device) {
                Ok(entry) => (entry.raw, entry.pool, entry.layout),
                Err(error) => {
                    drop(state);
                    self.fail(error);
                    return;
                }
            };
        // The alignments `adapter.rs` reports and nothing used to read. A
        // dynamic offset is added to the descriptor's own offset before the
        // shader sees it, so a misaligned one is
        // `VUID-vkCmdBindDescriptorSets-pDynamicOffsets-01971` in the driver
        // rather than the descriptor error the seam promises. The seam says
        // `dynamic_offsets` is "in binding order", so the layout's own
        // dynamic-offset bindings, in that order, say which alignment each
        // offset must satisfy.
        let dynamic_kinds = match crate::device::lookup(
            &state.bind_group_layouts,
            "bind group layout",
            group_layout,
            &self.device,
        ) {
            Ok(record) => {
                let mut kinds: Vec<crcbl_hal::BindGroupLayoutEntry> = record
                    .entries
                    .iter()
                    .copied()
                    .filter(|entry| {
                        matches!(
                            entry.kind,
                            crcbl_hal::BindingKind::UniformBuffer { dynamic: true }
                                | crcbl_hal::BindingKind::StorageBuffer { dynamic: true, .. }
                        )
                    })
                    .collect();
                kinds.sort_by_key(|entry| entry.binding);
                kinds
            }
            Err(error) => {
                drop(state);
                self.fail(error);
                return;
            }
        };
        if let Err(error) = crcbl_hal::check_dynamic_offsets(
            &self.device.caps.limits,
            &dynamic_kinds,
            dynamic_offsets,
        ) {
            drop(state);
            self.fail(error);
            return;
        }
        let layout_raw = match crate::device::lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            layout,
            &self.device,
        ) {
            Ok(record) => record.raw,
            Err(error) => {
                drop(state);
                self.fail(error);
                return;
            }
        };
        drop(state);
        // The descriptor-set raw itself is never parked — `destroy_bind_group`
        // frees the pool the set came from — so the pool is the object whose
        // retirement this bind must extend, alongside the pipeline layout.
        self.use_object(pool.as_raw());
        self.use_object(layout_raw.as_raw());
        // SAFETY: `self.raw` is recording, `record` is a live descriptor set,
        // and `layout_raw` is the layout this group was created for.
        unsafe {
            self.device.raw.cmd_bind_descriptor_sets(
                self.raw,
                bind_point,
                layout_raw,
                slot,
                &[record],
                dynamic_offsets,
            );
        }
    }

    pub(super) fn push_constants_impl(
        &mut self,
        stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) {
        if !self.ok() {
            return;
        }
        if data.is_empty() {
            return;
        }
        if !data.len().is_multiple_of(4) || !offset.is_multiple_of(4) {
            self.fail(HalError::InvalidDescriptor(format!(
                "push_constants writes {} bytes at offset {offset}; both must be multiples of 4",
                data.len()
            )));
            return;
        }
        let state = self.device.state();
        let layout_entry = match crate::device::lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            layout,
            &self.device,
        ) {
            Ok(entry) => entry,
            Err(error) => {
                drop(state);
                self.fail(error);
                return;
            }
        };
        let push_constant_stages = layout_entry.push_constant_stages;
        let push_constant_size = layout_entry.push_constant_size;
        let layout_raw = layout_entry.raw;
        drop(state);

        if push_constant_stages.is_empty() {
            // The seam is explicit that a backend must fail loudly rather than
            // dropping the write.
            self.fail(HalError::InvalidDescriptor(
                "push_constants on a layout that declares no push-constant range".to_string(),
            ));
            return;
        }
        let _ = stages;
        #[allow(clippy::cast_possible_truncation)]
        let end = offset.saturating_add(data.len() as u32);
        if end > push_constant_size {
            self.fail(HalError::InvalidDescriptor(format!(
                "push_constants writes {offset}..{end}, but the pipeline layout declares only \
                 {} bytes",
                push_constant_size
            )));
            return;
        }
        self.use_object(layout_raw.as_raw());
        // The layout's stages, not the caller's: `vkCmdPushConstants` requires
        // the mask to match the declared range exactly, while the seam lets a
        // caller name a subset. Passing the caller's would be a validation error
        // for a call that is, at the seam's level, correct.
        // SAFETY: `self.raw` is recording, `layout_raw` is live, the stage
        // mask is the one the layout declared, and the range was checked to be
        // 4-byte aligned. Its upper bound was checked against
        // `max_push_constant_size` when the layout was created.
        unsafe {
            self.device.raw.cmd_push_constants(
                self.raw,
                layout_raw,
                push_constant_stages,
                offset,
                data,
            );
        }
    }

    /// Resolves a pipeline handle to its `VkPipeline`.
    ///
    /// Nothing is remembered about it any more: `bind_group` and
    /// `push_constants` take an explicit [`PipelineLayoutHandle`], so the
    /// bound-pipeline tracking that used to live here — and the
    /// `PipelineEntry::layout` it copied — had no reader left.
    pub(super) fn resolve_pipeline(
        &mut self,
        pipeline: Handle<crcbl_hal::GraphicsPipeline>,
        kind: &'static str,
    ) -> Option<vk::Pipeline> {
        if !self.ok() {
            return None;
        }
        let state = self.device.state();
        let resolved = crate::device::lookup(&state.pipelines, kind, pipeline, &self.device)
            .map(|entry| entry.raw);
        drop(state);
        match resolved {
            Ok(resolved) => {
                self.use_object(resolved.as_raw());
                Some(resolved)
            }
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// Which bind point `bind_group` and `push_constants` address.
    ///
    /// The open scope is the only signal the seam carries — see the parent
    /// module docs. Outside a compute pass this is graphics, which is also the
    /// right answer for a bind issued before `begin_render_pass`.
    fn current_bind_point(&self) -> vk::PipelineBindPoint {
        if self.in_compute_pass {
            vk::PipelineBindPoint::COMPUTE
        } else {
            vk::PipelineBindPoint::GRAPHICS
        }
    }
}
