//! Barriers: memory, buffer and image transitions in one `sync2` call.

use ash::vk;
use ash::vk::Handle as _;

use crcbl_hal::{
    Barriers,
    HalError,
    ResourceState,
};

use crate::conv;

use super::VkCommandEncoder;

impl VkCommandEncoder {
    pub(super) fn pipeline_barrier_impl(&mut self, barriers: &Barriers<'_>) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let mut buffer_barriers = Vec::with_capacity(barriers.buffers.len());
        for barrier in barriers.buffers {
            let Ok(raw) = self.device.buffer_raw(&state, barrier.buffer) else {
                drop(state);
                self.fail(HalError::invalid_handle("buffer", barrier.buffer));
                return;
            };
            let from = conv::state_masks(barrier.from);
            let to = conv::state_masks(barrier.to);
            let mut vk_barrier = vk::BufferMemoryBarrier2::default()
                .src_stage_mask(from.stage)
                .src_access_mask(from.access)
                .dst_stage_mask(to.stage)
                .dst_access_mask(to.access)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(raw)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            if let Some(transfer) = barrier.queue_transfer {
                let families = (
                    self.device.queue_family(transfer.from),
                    self.device.queue_family(transfer.to),
                );
                let (Ok(from_family), Ok(to_family)) = families else {
                    drop(state);
                    self.fail(queue_transfer_failure("buffer", families));
                    return;
                };
                vk_barrier = vk_barrier
                    .src_queue_family_index(from_family)
                    .dst_queue_family_index(to_family);
            }
            buffer_barriers.push(vk_barrier);
        }

        let mut image_barriers = Vec::with_capacity(barriers.images.len());
        for barrier in barriers.images {
            let Ok((raw, format)) = self.device.image_raw(&state, barrier.image) else {
                drop(state);
                self.fail(HalError::invalid_handle("image", barrier.image));
                return;
            };
            let mut from = conv::state_masks(barrier.from);
            let to = conv::state_masks(barrier.to);
            // `Undefined` normally means "wait for nothing": the contents are
            // being discarded, and on a WSI image the acquire semaphore is what
            // separates this write from whatever read the image last. An
            // offscreen ring image has no such semaphore — the seam hands one
            // back with an implicit acquire — so with `NONE` here nothing at all
            // orders this layout transition against the previous trip round the
            // ring, whose last act is typically the copy a headless caller reads
            // its pixels back with. That is a write-after-read, and validation
            // reports it as one with `read_barriers: 0`, which is this mask.
            //
            // A barrier's first synchronisation scope covers everything
            // submitted earlier to the same queue, so widening the *stage* to
            // `ALL_COMMANDS` is exactly the missing dependency and nothing more:
            // the access mask stays empty, because a write-after-read needs
            // execution ordering and no cache flush, and the contents are still
            // discarded.
            if barrier.from == ResourceState::Undefined
                && self.device.image_ring_reuse(&state, barrier.image)
            {
                from.stage = vk::PipelineStageFlags2::ALL_COMMANDS;
            }
            // The range's aspect comes from the caller, but a caller that used
            // `ImageSubresourceRange::all(swapchain_format)` and a backend that
            // knows the real format must not disagree — so the image's own
            // format wins when the caller left the default in place.
            let mut range = conv::subresource_range(barrier.range);
            if range.aspect_mask.is_empty() {
                range.aspect_mask = conv::aspect(crcbl_hal::ImageAspect::of(format));
            }
            let mut vk_barrier = vk::ImageMemoryBarrier2::default()
                .src_stage_mask(from.stage)
                .src_access_mask(from.access)
                .dst_stage_mask(to.stage)
                .dst_access_mask(to.access)
                .old_layout(from.layout)
                .new_layout(to.layout)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(raw)
                .subresource_range(range);
            if let Some(transfer) = barrier.queue_transfer {
                let families = (
                    self.device.queue_family(transfer.from),
                    self.device.queue_family(transfer.to),
                );
                let (Ok(from_family), Ok(to_family)) = families else {
                    drop(state);
                    self.fail(queue_transfer_failure("image", families));
                    return;
                };
                vk_barrier = vk_barrier
                    .src_queue_family_index(from_family)
                    .dst_queue_family_index(to_family);
            }
            image_barriers.push(vk_barrier);
        }
        drop(state);

        // The raw values were moved into the barriers above, so read them back
        // for the reference list — this is the last point before the driver
        // call where every resolved object is still named by this command.
        for barrier in &buffer_barriers {
            self.use_object(barrier.buffer.as_raw());
        }
        for barrier in &image_barriers {
            self.use_object(barrier.image.as_raw());
        }

        // The sledgehammer the seam documents: a dependency the graph knows
        // exists but cannot attribute to a resource.
        let memory_barriers = if barriers.global {
            vec![
                vk::MemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .dst_access_mask(
                        vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE,
                    ),
            ]
        } else {
            Vec::new()
        };
        if memory_barriers.is_empty() && buffer_barriers.is_empty() && image_barriers.is_empty() {
            // An empty `Barriers` is legal and does nothing, says the seam.
            return;
        }

        let dependency = vk::DependencyInfo::default()
            .memory_barriers(&memory_barriers)
            .buffer_memory_barriers(&buffer_barriers)
            .image_memory_barriers(&image_barriers);
        // SAFETY: `self.raw` is recording, and every handle in `dependency` was
        // resolved against this device's tables above.
        unsafe { self.device.raw.cmd_pipeline_barrier2(self.raw, &dependency) };
    }
}

/// The error a barrier reports when a requested queue-ownership transfer names
/// a queue this device does not have.
///
/// Dropping it silently is the one outcome that must not happen. The barrier
/// would go out with `QUEUE_FAMILY_IGNORED` on both sides — no transfer at all
/// — and the resource would then be used on the other family with **undefined
/// contents**, which is a corruption bug that reproduces on exactly the
/// machines that have a transfer queue. Every other resolution failure in this
/// file calls `fail`; so does this one now.
pub(super) fn queue_transfer_failure(
    what: &'static str,
    families: (Result<u32, HalError>, Result<u32, HalError>),
) -> HalError {
    match families {
        (Err(error), _) | (_, Err(error)) => HalError::InvalidDescriptor(format!(
            "a {what} barrier asked for a queue-family transfer this device cannot perform: \
             {error}"
        )),
        (Ok(_), Ok(_)) => unreachable!("only called when one of the two failed"),
    }
}
