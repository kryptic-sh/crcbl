//! Render passes: dynamic rendering, viewport, scissor and stencil state.

use ash::vk;
use ash::vk::Handle as _;

use crcbl_hal::{
    CommandEncoder,
    HalError,
    Rect2d,
    RenderPassDesc,
    Viewport,
};

use crate::conv;

use super::VkCommandEncoder;

impl VkCommandEncoder {
    pub(super) fn begin_render_pass_impl(&mut self, desc: &RenderPassDesc<'_>) {
        if !self.ok() {
            return;
        }
        if self.in_render_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_render_pass inside a render pass; passes do not nest".to_string(),
            ));
            return;
        }

        let state = self.device.state();
        let mut colors = Vec::with_capacity(desc.color_attachments.len());
        for attachment in desc.color_attachments {
            let Ok((view, _)) = self.device.view_raw(&state, attachment.view) else {
                drop(state);
                self.fail(HalError::invalid_handle("image view", attachment.view));
                return;
            };
            let resolve = match attachment.resolve {
                Some(handle) => match self.device.view_raw(&state, handle) {
                    Ok((raw, _)) => Some(raw),
                    Err(_) => {
                        drop(state);
                        self.fail(HalError::invalid_handle("image view", handle));
                        return;
                    }
                },
                None => None,
            };
            let mut info = vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(conv::load_op(attachment.load))
                .store_op(conv::store_op(attachment.store))
                .clear_value(vk::ClearValue {
                    color: vk::ClearColorValue {
                        float32: attachment.clear.color,
                    },
                });
            if let Some(resolve) = resolve {
                info = info
                    .resolve_mode(vk::ResolveModeFlags::AVERAGE)
                    .resolve_image_view(resolve)
                    .resolve_image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
            colors.push(info);
        }

        let depth_stencil = match desc.depth_stencil_attachment {
            Some(attachment) => match self.device.view_raw(&state, attachment.view) {
                Ok((view, format)) => Some((view, format, attachment)),
                Err(_) => {
                    drop(state);
                    self.fail(HalError::invalid_handle("image view", attachment.view));
                    return;
                }
            },
            None => None,
        };
        drop(state);

        // The views went into the rendering info above; read them back for the
        // reference list, plus the depth/stencil view if the pass has one.
        for info in &colors {
            self.use_object(info.image_view.as_raw());
            if !info.resolve_image_view.is_null() {
                self.use_object(info.resolve_image_view.as_raw());
            }
        }
        if let Some((view, _, _)) = &depth_stencil {
            self.use_object(view.as_raw());
        }

        // **The layout must match the one the image is actually in.** The graph
        // transitions a read-only depth attachment to
        // `DEPTH_STENCIL_READ_ONLY_OPTIMAL` (`conv::state_masks` for
        // `ResourceState::DepthStencilRead`, which `PassBuilder::depth_read`
        // emits), and hardcoding `DEPTH_STENCIL_ATTACHMENT_OPTIMAL` here began
        // rendering with an attachment layout that did not match — a VU
        // violation that breaks the "zero validation errors" gate and leaves
        // the attachment contents undefined. `DepthStencilAttachment::read_only`
        // is how the seam says which of the two states it declared.
        let depth_layout = |read_only: bool| {
            if read_only {
                vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
            } else {
                vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL
            }
        };
        let depth_info = depth_stencil.map(|(view, _, attachment)| {
            vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(depth_layout(attachment.read_only))
                .load_op(conv::load_op(attachment.depth_load))
                .store_op(conv::depth_store_op(
                    attachment.read_only,
                    attachment.depth_store,
                ))
                .clear_value(vk::ClearValue {
                    depth_stencil: vk::ClearDepthStencilValue {
                        // Reversed-Z: the seam's default is `depth::CLEAR`, and
                        // this backend passes it through untouched. Clearing to
                        // 1.0 with a `Greater` compare renders nothing at all.
                        depth: attachment.clear.depth,
                        stencil: attachment.clear.stencil,
                    },
                })
        });
        let stencil_info = depth_stencil
            // Keyed off the **format**, not the ops. A `D32Float` attachment
            // has no stencil plane to load or store however the caller set
            // `stencil_load`/`stencil_store`, and handing `pStencilAttachment`
            // a depth-only view is a VU violation — which is exactly what a
            // caller filling the stencil fields unconditionally used to get.
            .filter(|(_, format, _)| format.has_stencil())
            .map(|(view, _, attachment)| {
                vk::RenderingAttachmentInfo::default()
                    .image_view(view)
                    .image_layout(depth_layout(attachment.read_only))
                    .load_op(conv::load_op(attachment.stencil_load))
                    .store_op(conv::depth_store_op(
                        attachment.read_only,
                        attachment.stencil_store,
                    ))
                    .clear_value(vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue {
                            depth: attachment.clear.depth,
                            stencil: attachment.clear.stencil,
                        },
                    })
            });

        let mut info = vk::RenderingInfo::default()
            .render_area(vk::Rect2D {
                offset: vk::Offset2D {
                    x: desc.render_area.x,
                    y: desc.render_area.y,
                },
                extent: vk::Extent2D {
                    width: desc.render_area.width,
                    height: desc.render_area.height,
                },
            })
            .layer_count(1)
            .color_attachments(&colors);
        if let Some(depth) = depth_info.as_ref() {
            info = info.depth_attachment(depth);
        }
        if let Some(stencil) = stencil_info.as_ref() {
            info = info.stencil_attachment(stencil);
        }

        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.render_pass_label = true;
        }
        self.open_pass_timestamps("begin_render_pass", desc.timestamp_writes);
        self.open_pass_statistics("begin_render_pass", desc.statistics_writes, false);
        // SAFETY: `self.raw` is recording outside any pass, every view is live,
        // and the attachments are in the layouts the graph transitioned them to
        // — which the seam makes the caller's responsibility explicitly.
        unsafe { self.device.raw.cmd_begin_rendering(self.raw, &info) };
        self.in_render_pass = true;
        // Every pipeline this backend builds declares
        // `VK_DYNAMIC_STATE_STENCIL_REFERENCE` (see `crcbl_vk::pipeline`), which
        // leaves the reference *undefined* until something sets it — so a pass
        // that never calls `set_stencil_reference` would draw against whatever
        // the command buffer happened to hold. The seam promises
        // `stencil::INITIAL_REFERENCE` instead, which the other three backends
        // get from their own pass defaults, and this is where Vulkan earns it.
        self.set_stencil_reference(crcbl_hal::stencil::INITIAL_REFERENCE);
    }

    pub(super) fn end_render_pass_impl(&mut self) {
        // `recording`, not `ok`: an already-failed encoder still has to close
        // its rendering scope before `vkEndCommandBuffer`.
        if !self.recording() || !self.in_render_pass {
            return;
        }
        self.close_pass_statistics();
        // SAFETY: `self.raw` is recording inside a rendering scope.
        unsafe { self.device.raw.cmd_end_rendering(self.raw) };
        self.in_render_pass = false;
        self.close_pass_timestamps();
        if core::mem::take(&mut self.render_pass_label) {
            self.end_debug_label();
        }
    }

    pub(super) fn set_viewport_impl(&mut self, viewport: &Viewport) {
        if !self.ok() {
            return;
        }
        // Negative height flips Y so the seam's coordinate convention survives
        // Vulkan's inverted clip space. `depth_min`/`depth_max` are passed
        // through unchanged: reversed-Z comes from the *projection matrix*, and
        // inverting the viewport range here would apply it twice.
        let raw = vk::Viewport {
            x: viewport.x,
            y: viewport.y + viewport.height,
            width: viewport.width,
            height: -viewport.height,
            min_depth: viewport.depth_min,
            max_depth: viewport.depth_max,
        };
        // SAFETY: `self.raw` is recording.
        unsafe { self.device.raw.cmd_set_viewport(self.raw, 0, &[raw]) };
    }

    pub(super) fn set_scissor_impl(&mut self, rect: &Rect2d) {
        if !self.ok() {
            return;
        }
        let raw = vk::Rect2D {
            offset: vk::Offset2D {
                x: rect.x,
                y: rect.y,
            },
            extent: vk::Extent2D {
                width: rect.width,
                height: rect.height,
            },
        };
        // SAFETY: `self.raw` is recording.
        unsafe { self.device.raw.cmd_set_scissor(self.raw, 0, &[raw]) };
    }

    pub(super) fn set_stencil_reference_impl(&mut self, reference: u32) {
        if !self.ok() {
            return;
        }
        // SAFETY: `self.raw` is recording.
        unsafe {
            self.device.raw.cmd_set_stencil_reference(
                self.raw,
                vk::StencilFaceFlags::FRONT_AND_BACK,
                reference,
            );
        }
    }
}
