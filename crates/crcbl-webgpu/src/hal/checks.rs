//! Host-side descriptor validation for [`WebGpuDevice`]: swapchain capabilities
//! and extent, bind-group buffer bindings, and buffer ranges.

use crcbl_hal::{
    BindGroupDesc, BindingKind, BindingResource, BufferHandle, HalError, MemoryLocation,
    SurfaceError, SwapchainDesc,
};

use super::device::WebGpuDevice;

impl WebGpuDevice {
    /// Holds a swapchain descriptor's format and composite-alpha mode to what
    /// its surface offers — the list [`Instance::surface_caps`] reports for
    /// it, so a caller picking from that list is never refused.
    ///
    /// The seam says [`SwapchainDesc::format`] "must be one of
    /// [`SurfaceCaps::formats`]", and `crcbl-vk`, `crcbl-dx12`, `crcbl-mtl` and
    /// the null backend refuse a descriptor outside either list on the host.
    /// This backend encoded it, and the replayer refuses only a format WebGPU
    /// cannot express, so a mappable format or mode this surface does not offer
    /// reached `context.configure`. A canvas whose capabilities the browser
    /// refused to report answers that refusal here too, as `surface_caps` did.
    ///
    /// Both the create and the reconfigure path call this.
    ///
    /// [`Instance::surface_caps`]: crcbl_hal::Instance::surface_caps
    /// [`SurfaceCaps::formats`]: crcbl_hal::SurfaceCaps::formats
    pub(super) fn check_swapchain_caps(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        let caps = self
            .surfaces
            .caps(desc.surface)
            .map_err(|reason| SurfaceError::Hal(HalError::Backend(reason)))?;
        check_offered("format", desc.format, &caps.formats)?;
        check_offered(
            "composite_alpha",
            desc.composite_alpha,
            &caps.composite_alpha,
        )
    }

    /// Holds every buffer binding in a bind group to the three rules its slot
    /// carries: the offset alignment for its kind, the range ceiling for its
    /// kind, and — for a slot a shader writes — device-local memory.
    ///
    /// All three need the slot's [`BindingKind`], which is in the *layout*; the
    /// last two also need the buffer's size and location, which are in the
    /// buffer. This device records both, so all three are decidable here;
    /// before it did, none was decidable at all and the descriptor went to the
    /// wire.
    ///
    /// A layout or a buffer this device did not issue is
    /// [`HalError::InvalidHandle`], and a binding the layout does not declare
    /// is [`HalError::InvalidDescriptor`] — a miss must not be a pass, or the
    /// rule is skipped for exactly the descriptors most likely to be wrong.
    pub(super) fn check_buffer_bindings(&self, desc: &BindGroupDesc<'_>) -> Result<(), HalError> {
        let slots = self
            .layouts
            .lock()
            .expect("the layout map was poisoned")
            .get(&desc.layout.to_bits())
            .cloned()
            .ok_or_else(|| HalError::invalid_handle("bind group layout", desc.layout))?;
        let buffers = self.buffers.lock().expect("the buffer map was poisoned");
        for entry in desc.entries {
            let BindingResource::Buffer {
                buffer,
                offset,
                size,
            } = entry.resource
            else {
                continue;
            };
            let Some((_, kind)) = slots.iter().find(|(binding, _)| *binding == entry.binding)
            else {
                return Err(HalError::InvalidDescriptor(format!(
                    "binding {} is given a buffer, and its layout declares no buffer at that \
                     binding",
                    entry.binding
                )));
            };
            // The seam's rule, and the only one of the three that needs no
            // buffer record at all: the alignment turns on the slot and the
            // offset is in the descriptor. A browser reports the violation as a
            // `GPUValidationError` on the queue, which is asynchronous and
            // names the binding index inside a sentence about `GPUBufferBinding`
            // — arriving after `create_bind_group` has already returned a
            // handle the caller went on using.
            crcbl_hal::check_binding_offset_alignment(
                &self.caps.limits,
                *kind,
                entry.binding,
                offset,
            )?;
            let state = *buffers
                .get(&buffer.to_bits())
                .ok_or_else(|| HalError::invalid_handle("buffer", buffer))?;
            let ceiling = match kind {
                BindingKind::UniformBuffer { .. } => self.caps.limits.max_uniform_buffer_range,
                BindingKind::StorageBuffer { .. } => self.caps.limits.max_storage_buffer_range,
                _ => unreachable!("only buffer kinds are filed in the layout table"),
            };
            // `WHOLE_BUFFER` is the commoner spelling and carries no number to
            // compare, so it is resolved into what it actually covers first —
            // which is the whole reason a size table was needed for this.
            let bound = if size == BindingResource::WHOLE_BUFFER {
                state.size.saturating_sub(offset)
            } else {
                size
            };
            if bound > ceiling {
                return Err(HalError::InvalidDescriptor(format!(
                    "binding {} is given {bound} bytes of a buffer, over this device's \
                     {ceiling}-byte limit for {kind:?}",
                    entry.binding
                )));
            }
            if let BindingKind::StorageBuffer {
                read_only: false, ..
            } = kind
                && !matches!(state.memory, MemoryLocation::DeviceLocal)
            {
                return Err(HalError::InvalidDescriptor(format!(
                    "binding {} is a writable storage buffer and was given a {:?} buffer; a \
                     buffer a shader writes must be MemoryLocation::DeviceLocal, because D3D12's \
                     upload and readback heaps refuse D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS \
                     at creation and pin the resource to a state a shader cannot write from. \
                     Read-only storage bindings of a host-visible buffer are unaffected",
                    entry.binding, state.memory
                )));
            }
        }
        Ok(())
    }

    /// Refuses a range that runs past the end of the buffer it names.
    ///
    /// An unknown handle is [`HalError::InvalidHandle`], not a pass: the
    /// alternative is skipping the rule for exactly the descriptors most likely
    /// to be wrong, and every other backend answers a destroyed or foreign
    /// buffer handle that way.
    ///
    /// `what` names the call, because a caller reading "128 bytes at offset
    /// 1024 of a 512-byte buffer" needs to know which of its two range-taking
    /// calls produced it.
    pub(super) fn check_buffer_range(
        &self,
        what: &str,
        buffer: BufferHandle,
        offset: u64,
        size: u64,
    ) -> Result<(), HalError> {
        let capacity = self
            .buffers
            .lock()
            .expect("the buffer map was poisoned")
            .get(&buffer.to_bits())
            .copied()
            .ok_or_else(|| HalError::invalid_handle("buffer", buffer))?
            .size;
        let end = offset.checked_add(size).ok_or_else(|| {
            HalError::InvalidDescriptor(format!(
                "{what} names {size} bytes at offset {offset}, which runs past the end of the u64 \
                 address space"
            ))
        })?;
        if end > capacity {
            return Err(HalError::InvalidDescriptor(format!(
                "{what} names {size} bytes at offset {offset} of a {capacity}-byte buffer"
            )));
        }
        Ok(())
    }
}

/// Refuses a swapchain descriptor whose extent names no surface.
///
/// The seam is explicit that "a zero extent is a caller bug — an unconfigured
/// or minimized window means 'do not create a swapchain yet', not 'pick
/// something'", and every other backend answers it in the same sentence, which
/// `crates/crcbl/tests/hal_seam_e2e.rs` holds them to. This backend answered
/// `Ok` and encoded the descriptor; the replayer then reached
/// `context.configure` or `createTexture` with a zero dimension and reported
/// the browser's own wording about a canvas or a texture, a frame later,
/// through `take_error`.
///
/// Both the create and the reconfigure path call this: a swapchain resized to
/// zero is the minimize case, which is the one the rule is about.
pub(super) fn check_swapchain_extent(desc: &SwapchainDesc<'_>) -> Result<(), SurfaceError> {
    if desc.extent.0 == 0 || desc.extent.1 == 0 {
        return Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
            "SwapchainDesc::extent is {:?}; an unconfigured or minimized window means 'do not \
             create one yet' rather than 'pick something'",
            desc.extent
        ))));
    }
    Ok(())
}

/// The refusal [`WebGpuDevice::check_swapchain_caps`] answers for each field:
/// `field` of [`SwapchainDesc`] named a value its
/// [`SurfaceCaps`](crcbl_hal::SurfaceCaps) list does not hold. The sentence
/// `crcbl-vk` answers, so the two backends read alike.
fn check_offered<T: PartialEq + core::fmt::Debug>(
    field: &str,
    value: T,
    offered: &[T],
) -> Result<(), SurfaceError> {
    if offered.contains(&value) {
        return Ok(());
    }
    Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
        "SwapchainDesc::{field} is {value:?}, which this surface does not offer; \
         SurfaceCaps::{field} has {offered:?}"
    ))))
}
