//! Buffers, images, image views and the memory behind them.

use ash::vk;
use crcbl_hal::{
    BackendKind, BufferDesc, BufferHandle, HalError, ImageDesc, ImageHandle, ImageViewDesc,
    ImageViewHandle, MemoryLocation,
};

use crate::handle::{local_handle, lookup, take_owned};
use crate::mem::MemoryRequest;
use crate::{conv, mem};

use super::{BufferEntry, DeviceInner, ImageEntry, Trash, ViewEntry, VkDevice};

#[cfg(doc)]
use crcbl_hal::Device;

impl DeviceInner {
    /// Allocates a dedicated block for `requirements`.
    ///
    /// # Both tiers of the preference, not just the first
    ///
    /// [`MemoryRequest`] states a `preferred` set and a `required` one, and
    /// `find_memory_type` falls back from one to the other when no memory
    /// *type* matches. That is only half the story: on a discrete GPU without
    /// resizable BAR, `HostUpload`'s preferred `DEVICE_LOCAL | HOST_VISIBLE`
    /// type exists and sits on a **256 MB** heap. Once that heap fills,
    /// `vkAllocateMemory` fails while a plain host-visible type with gigabytes
    /// free satisfies `required` perfectly well — and the old code reported
    /// `OutOfDeviceMemory` with the machine barely warm.
    ///
    /// So the fallback happens on *allocation* failure too, not only on
    /// selection failure.
    fn allocate(
        &self,
        requirements: vk::MemoryRequirements,
        location: MemoryLocation,
    ) -> Result<vk::DeviceMemory, HalError> {
        let request = MemoryRequest::for_location(location);
        let preferred = mem::find_memory_type(
            &self.memory_properties,
            requirements.memory_type_bits,
            request,
        );
        let fallback = mem::find_memory_type(
            &self.memory_properties,
            requirements.memory_type_bits,
            MemoryRequest {
                required: request.required,
                preferred: request.required,
            },
        );
        let mut candidates: Vec<u32> = Vec::with_capacity(2);
        candidates.extend(preferred);
        candidates.extend(fallback.filter(|index| Some(*index) != preferred));
        if candidates.is_empty() {
            return Err(HalError::OutOfDeviceMemory);
        }

        let mut last = HalError::OutOfDeviceMemory;
        for index in candidates {
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(index);
            // SAFETY: `info` names a memory type this device reported.
            match unsafe { self.raw.allocate_memory(&info, None) } {
                Ok(memory) => return Ok(memory),
                Err(error) => {
                    crcbl_core::log::debug!(
                        "crcbl-vk: memory type {index} could not satisfy a {} byte \
                         {location:?} allocation ({error:?})",
                        requirements.size
                    );
                    last = conv::hal_error("vkAllocateMemory", error);
                }
            }
        }
        Err(last)
    }

    /// Creates an image this backend owns, with a dedicated allocation.
    ///
    /// Used by [`Device::create_image`] and by the offscreen swapchain ring,
    /// which is the reason it exists as a helper at all.
    ///
    /// The allocation is always [`MemoryLocation::DeviceLocal`]: `ImageDesc`
    /// has no memory field, and the swapchain ring's images are attachments.
    pub(crate) fn create_owned_image(
        &self,
        info: &vk::ImageCreateInfo<'_>,
        label: Option<&str>,
    ) -> Result<(vk::Image, vk::DeviceMemory), HalError> {
        // SAFETY: `info` is a fully populated descriptor with no dangling
        // chained structs.
        let image = unsafe { self.raw.create_image(info, None) }
            .map_err(|error| conv::hal_error("vkCreateImage", error))?;
        // SAFETY: `image` was just created by this device.
        let requirements = unsafe { self.raw.get_image_memory_requirements(image) };
        let memory = match self.allocate(requirements, MemoryLocation::DeviceLocal) {
            Ok(memory) => memory,
            Err(error) => {
                // SAFETY: `image` is live, unbound and unused.
                unsafe { self.raw.destroy_image(image, None) };
                return Err(error);
            }
        };
        // SAFETY: `memory` was allocated for exactly these requirements and is
        // bound once.
        if let Err(error) = unsafe { self.raw.bind_image_memory(image, memory, 0) } {
            // SAFETY: both are live and unused.
            unsafe {
                self.raw.destroy_image(image, None);
                self.raw.free_memory(memory, None);
            }
            return Err(conv::hal_error("vkBindImageMemory", error));
        }
        self.set_object_name(image, label);
        Ok((image, memory))
    }
}

impl VkDevice {
    pub(super) fn create_buffer_impl(
        &self,
        desc: &BufferDesc<'_>,
    ) -> Result<BufferHandle, HalError> {
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "BufferDesc::size must be non-zero".to_string(),
            ));
        }
        let info = vk::BufferCreateInfo::default()
            .size(desc.size)
            .usage(conv::buffer_usage(desc.usage))
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: `info` is fully populated with no chained structs.
        let raw = unsafe { self.inner.raw.create_buffer(&info, None) }
            .map_err(|error| conv::hal_error("vkCreateBuffer", error))?;
        // SAFETY: `raw` was just created by this device.
        let requirements = unsafe { self.inner.raw.get_buffer_memory_requirements(raw) };
        let memory = match self.inner.allocate(requirements, desc.memory) {
            Ok(memory) => memory,
            Err(error) => {
                // SAFETY: `raw` is live, unbound and unused.
                unsafe { self.inner.raw.destroy_buffer(raw, None) };
                return Err(error);
            }
        };
        // SAFETY: allocated for exactly these requirements, bound once.
        if let Err(error) = unsafe { self.inner.raw.bind_buffer_memory(raw, memory, 0) } {
            // SAFETY: both live and unused.
            unsafe {
                self.inner.raw.destroy_buffer(raw, None);
                self.inner.raw.free_memory(memory, None);
            }
            return Err(conv::hal_error("vkBindBufferMemory", error));
        }

        let mapped = if desc.memory.is_mappable() {
            // SAFETY: `memory` is host-visible (the memory-type request
            // required it), is not already mapped, and the mapping lives
            // exactly as long as the allocation.
            match unsafe {
                self.inner
                    .raw
                    .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            } {
                Ok(pointer) => pointer.cast::<u8>(),
                Err(error) => {
                    // SAFETY: both live and unused.
                    unsafe {
                        self.inner.raw.destroy_buffer(raw, None);
                        self.inner.raw.free_memory(memory, None);
                    }
                    return Err(conv::hal_error("vkMapMemory", error));
                }
            }
        } else {
            core::ptr::null_mut()
        };

        self.inner.set_object_name(raw, desc.label);
        Ok(self
            .inner
            .stamp(self.inner.state().buffers.insert(BufferEntry {
                owner: self.inner.id,
                raw,
                memory,
                size: desc.size,
                location: desc.memory,
                mapped,
            })))
    }

    pub(super) fn destroy_buffer_impl(&self, buffer: BufferHandle) {
        let mut state = self.inner.state();
        let Some(entry) = take_owned(&mut state.buffers, buffer, &self.inner) else {
            return;
        };
        if !entry.mapped.is_null() {
            // SAFETY: `entry.memory` was mapped once in `create_buffer` and is
            // unmapped once here, before the allocation is parked for freeing.
            unsafe { self.inner.raw.unmap_memory(entry.memory) };
        }
        self.inner
            .park(&mut state, Trash::Buffer(entry.raw, entry.memory));
    }

    pub(super) fn create_image_impl(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        // Every rule that does not need a Vulkan question asked — a zero or
        // over-large extent, the array-layer and mip-chain ceilings, a sample
        // count that is not a power of two the device serves, an empty usage.
        // They used to be spelled out here, one of three hand-maintained copies
        // of the seam's set, and had drifted: `mip_levels == 0` was checked by
        // the null backend and not by this one, so a zero reached
        // `vkCreateImage` as `VUID-VkImageCreateInfo-mipLevels-00947` rather
        // than as the descriptor error the seam promises.
        let limits = self.inner.caps.limits;
        desc.check(&limits)?;
        let is_3d = matches!(desc.image_type, crcbl_hal::ImageType::D3);
        // `conv::sample_count` is still what turns the number into a Vulkan
        // flag; the check above is what guarantees it can. A `None` here would
        // now be a disagreement between the two, not a caller bug.
        let Some(samples) = conv::sample_count(desc.samples) else {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageDesc::samples is {}, which is not a power of two in 1..=64",
                desc.samples
            )));
        };
        // **Ask the device whether it can serve this format at all**, which
        // nothing here did. `vkCreateImage` is not required to fail for a
        // format/usage pair the implementation does not support — radv returns
        // success for `D24UnormS8Uint` as a depth-stencil attachment and the
        // validation layer reports `VK_ERROR_FORMAT_NOT_SUPPORTED` from this
        // very query, then two more VUIDs at view and pipeline creation. So a
        // caller got a live-looking handle and found out much later, or not at
        // all: the seam suite's raster fixture passed on undefined behaviour
        // once before the layer output was read.
        //
        // Refused as `Unsupported` rather than `InvalidDescriptor`: the
        // descriptor is well formed and another device would serve it, which is
        // exactly the distinction the seam draws between the two.
        let format_info = vk::PhysicalDeviceImageFormatInfo2::default()
            .format(conv::format(desc.format))
            .ty(conv::image_type(desc.image_type))
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(conv::image_usage(desc.usage))
            .flags(vk::ImageCreateFlags::empty());
        let mut properties = vk::ImageFormatProperties2::default();
        // SAFETY: `format_info` borrows only locals that outlive the call, and
        // `properties` is a fresh output struct with its `sType` set by
        // `default()`.
        if let Err(error) = unsafe {
            self.inner
                .instance
                .raw
                .get_physical_device_image_format_properties2(
                    self.inner.physical,
                    &format_info,
                    &mut properties,
                )
        } {
            return Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "an image of this format, type and usage — the device does not serve the \
                       combination",
            })
            .inspect_err(|_| {
                crcbl_core::log::debug!(
                    "crcbl-vk: {:?} as {:?} with {:?} is not a servable image here ({error})",
                    desc.format,
                    desc.image_type,
                    desc.usage,
                );
            });
        }
        let extent = vk::Extent3D {
            width: desc.extent.width,
            height: desc.extent.height,
            depth: if is_3d {
                desc.extent.depth_or_layers
            } else {
                1
            },
        };
        let info = vk::ImageCreateInfo::default()
            .image_type(conv::image_type(desc.image_type))
            .format(conv::format(desc.format))
            .extent(extent)
            // No `.max(1)`: the clamp that used to be here is what let a zero
            // mip count through silently, and `ImageDesc::check` now refuses one.
            .mip_levels(desc.mip_levels)
            .array_layers(if is_3d {
                1
            } else {
                desc.extent.depth_or_layers
            })
            .samples(samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(conv::image_usage(desc.usage))
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let (raw, memory) = self.inner.create_owned_image(&info, desc.label)?;
        Ok(self
            .inner
            .stamp(self.inner.state().images.insert(ImageEntry {
                owner: self.inner.id,
                raw,
                memory,
                format: desc.format,
                mip_levels: desc.mip_levels,
                // The same reading `vk::ImageCreateInfo::array_layers` above
                // takes: `depth_or_layers` is a 3D image's *depth*, and such an
                // image has one array layer however deep it is.
                layers: if is_3d {
                    1
                } else {
                    desc.extent.depth_or_layers
                },
                swapchain_owned: false,
                // An ordinary image is reused only when the caller reuses it,
                // and the caller then owns the barrier that says so.
                ring_reuse: false,
            })))
    }

    pub(super) fn destroy_image_impl(&self, image: ImageHandle) {
        let mut state = self.inner.state();
        // Checked *before* the remove, exactly as `destroy_image_view` does. A
        // swapchain's images are named by the swapchain for as long as it
        // lives, so removing the row would leave every later `AcquiredFrame`
        // handing out a handle that no longer resolves — the swapchain would
        // be permanently unusable, from one stray call.
        if local_handle("image", image, &self.inner)
            .ok()
            .and_then(|local| state.images.get(local))
            .is_some_and(|entry| entry.swapchain_owned)
        {
            return;
        }
        let Some(entry) = take_owned(&mut state.images, image, &self.inner) else {
            return;
        };
        self.inner
            .park(&mut state, Trash::Image(entry.raw, entry.memory));
    }

    pub(super) fn create_image_view_impl(
        &self,
        desc: &ImageViewDesc<'_>,
    ) -> Result<ImageViewHandle, HalError> {
        let mut state = self.inner.state();
        // Copied out before the pool is borrowed mutably below.
        let (image_raw, image_format, mip_levels, layers) = {
            let entry = lookup(&state.images, "image", desc.image, &self.inner)?;
            (entry.raw, entry.format, entry.mip_levels, entry.layers)
        };
        // The seam's subresource rule, which nothing ran here: the range went
        // into `vkCreateImageView` as it stood, and a base or count past the
        // image's own shape is `VUID-VkImageViewCreateInfo-subresourceRange-01478`
        // — a VU the driver does not report, so the caller got a live-looking
        // view onto mips that do not exist.
        desc.check(image_format, mip_levels, layers)?;
        let info = vk::ImageViewCreateInfo::default()
            .image(image_raw)
            .view_type(conv::image_view_type(desc.view_type))
            .format(conv::format(desc.format))
            .subresource_range(conv::subresource_range(desc.range));
        // SAFETY: `image.raw` is a live image of this device and `info` borrows
        // nothing beyond this call.
        let raw = unsafe { self.inner.raw.create_image_view(&info, None) }
            .map_err(|error| conv::hal_error("vkCreateImageView", error))?;
        self.inner.set_object_name(raw, desc.label);
        Ok(self.inner.stamp(state.views.insert(ViewEntry {
            owner: self.inner.id,
            raw,
            format: desc.format,
            swapchain_owned: false,
        })))
    }

    pub(super) fn destroy_image_view_impl(&self, view: ImageViewHandle) {
        let mut state = self.inner.state();
        // A swapchain's views are handed out through `AcquiredFrame` and are
        // the swapchain's to destroy; a caller passing one here gets nothing,
        // rather than a swapchain whose attachments have been freed.
        if local_handle("image view", view, &self.inner)
            .ok()
            .and_then(|local| state.views.get(local))
            .is_some_and(|entry| entry.swapchain_owned)
        {
            return;
        }
        let Some(entry) = take_owned(&mut state.views, view, &self.inner) else {
            return;
        };
        self.inner.park(&mut state, Trash::ImageView(entry.raw));
    }
}
