//! Buffer and image copies and the buffer clear.

use ash::vk;
use ash::vk::Handle as _;

use crcbl_hal::{
    BufferCopy,
    BufferHandle,
    BufferImageCopy,
    HalError,
    ImageCopy,
};

use crate::conv;

use super::VkCommandEncoder;

impl VkCommandEncoder {
    pub(super) fn copy_buffer_to_buffer_impl(&mut self, copy: &BufferCopy) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let (Ok(src), Ok(dst)) = (
            self.device.buffer_raw(&state, copy.src),
            self.device.buffer_raw(&state, copy.dst),
        ) else {
            drop(state);
            self.fail(HalError::invalid_handle("buffer", copy.src));
            return;
        };
        drop(state);
        self.use_object(src.as_raw());
        self.use_object(dst.as_raw());
        let region = vk::BufferCopy {
            src_offset: copy.src_offset,
            dst_offset: copy.dst_offset,
            size: copy.size,
        };
        // SAFETY: `self.raw` is recording and both buffers are live.
        unsafe {
            self.device
                .raw
                .cmd_copy_buffer(self.raw, src, dst, &[region]);
        }
    }

    pub(super) fn copy_buffer_to_image_impl(&mut self, copy: &BufferImageCopy) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let (Ok(buffer), Ok((image, _))) = (
            self.device.buffer_raw(&state, copy.buffer),
            self.device.image_raw(&state, copy.image),
        ) else {
            drop(state);
            self.fail(HalError::invalid_handle("buffer or image", copy.buffer));
            return;
        };
        drop(state);
        self.use_object(buffer.as_raw());
        self.use_object(image.as_raw());
        let region = buffer_image_region(copy);
        // SAFETY: `self.raw` is recording, both objects are live, and the image
        // is in `TRANSFER_DST_OPTIMAL` because the graph put it there — the
        // seam is explicit that this layer never infers a barrier.
        unsafe {
            self.device.raw.cmd_copy_buffer_to_image(
                self.raw,
                buffer,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }
    }

    pub(super) fn copy_image_to_buffer_impl(&mut self, copy: &BufferImageCopy) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let (Ok(buffer), Ok((image, _))) = (
            self.device.buffer_raw(&state, copy.buffer),
            self.device.image_raw(&state, copy.image),
        ) else {
            drop(state);
            self.fail(HalError::invalid_handle("buffer or image", copy.buffer));
            return;
        };
        drop(state);
        self.use_object(image.as_raw());
        self.use_object(buffer.as_raw());
        let region = buffer_image_region(copy);
        // SAFETY: as above, with the image in `TRANSFER_SRC_OPTIMAL`.
        unsafe {
            self.device.raw.cmd_copy_image_to_buffer(
                self.raw,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer,
                &[region],
            );
        }
    }

    pub(super) fn copy_image_to_image_impl(&mut self, copy: &ImageCopy) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let (Ok((src, _)), Ok((dst, _))) = (
            self.device.image_raw(&state, copy.src),
            self.device.image_raw(&state, copy.dst),
        ) else {
            drop(state);
            self.fail(HalError::invalid_handle("image", copy.src));
            return;
        };
        drop(state);
        self.use_object(src.as_raw());
        self.use_object(dst.as_raw());
        let region = vk::ImageCopy::default()
            .src_subresource(conv::subresource_layers(copy.src_subresource))
            .src_offset(vk::Offset3D {
                x: copy.src_offset.x,
                y: copy.src_offset.y,
                z: copy.src_offset.z,
            })
            .dst_subresource(conv::subresource_layers(copy.dst_subresource))
            .dst_offset(vk::Offset3D {
                x: copy.dst_offset.x,
                y: copy.dst_offset.y,
                z: copy.dst_offset.z,
            })
            .extent(vk::Extent3D {
                width: copy.extent.width,
                height: copy.extent.height,
                depth: copy.extent.depth_or_layers,
            });
        // SAFETY: `self.raw` is recording; both images are live and in the
        // layouts the graph transitioned them to.
        unsafe {
            self.device.raw.cmd_copy_image(
                self.raw,
                src,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                dst,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }
    }

    pub(super) fn clear_buffer_impl(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        if !self.ok() {
            return;
        }
        // `vkCmdFillBuffer` requires both to be multiples of 4 — it writes
        // `u32`s. Unchecked, a misaligned zeroing of an indirect count buffer
        // is a VU violation rather than the descriptor error the seam promises.
        // `VK_WHOLE_SIZE` is the one legal non-multiple.
        if !offset.is_multiple_of(4) || (size != vk::WHOLE_SIZE && !size.is_multiple_of(4)) {
            self.fail(HalError::InvalidDescriptor(format!(
                "clear_buffer offset {offset} and size {size} must both be multiples of 4"
            )));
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
        // SAFETY: `self.raw` is recording and `raw` is live.
        unsafe {
            // Vulkan's fill takes the word this seam no longer carries, so
            // the zero is written here rather than passed in — see
            // `CommandEncoder::clear_buffer`.
            self.device
                .raw
                .cmd_fill_buffer(self.raw, raw, offset, size, 0);
        }
    }
}

/// The shared body of the two buffer↔image copies.
fn buffer_image_region(copy: &BufferImageCopy) -> vk::BufferImageCopy {
    vk::BufferImageCopy {
        buffer_offset: copy.buffer_offset,
        buffer_row_length: copy.buffer_row_length,
        buffer_image_height: copy.buffer_image_height,
        image_subresource: conv::subresource_layers(copy.image_subresource),
        image_offset: vk::Offset3D {
            x: copy.image_offset.x,
            y: copy.image_offset.y,
            z: copy.image_offset.z,
        },
        image_extent: vk::Extent3D {
            width: copy.image_extent.width,
            height: copy.image_extent.height,
            depth: copy.image_extent.depth_or_layers,
        },
    }
}
