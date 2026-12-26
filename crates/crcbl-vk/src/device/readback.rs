//! Writes into mapped buffers, and reads back out of them.

use crcbl_hal::{
    BackendKind, BufferHandle, HalError, MemoryLocation, ReadbackDesc, ReadbackHandle,
    ReadbackState,
};

use crate::conv;
use crate::handle::lookup;

use super::{ReadbackEntry, VkDevice};

impl VkDevice {
    pub(super) fn write_buffer_impl(
        &self,
        buffer: BufferHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<(), HalError> {
        let state = self.inner.state();
        let entry = lookup(&state.buffers, "buffer", buffer, &self.inner)?;
        if entry.location != MemoryLocation::HostUpload {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer needs HostUpload memory; this one is {:?}. HostReadback is mappable \
                 but cached and write-combined for reading, so it is a copy target rather than an \
                 upload one — record a copy_buffer_to_buffer instead",
                entry.location
            )));
        }
        let end = offset.checked_add(data.len() as u64).ok_or_else(|| {
            HalError::InvalidDescriptor("write_buffer range overflows".to_string())
        })?;
        if end > entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer range {offset}..{end} exceeds the buffer's {} bytes",
                entry.size
            )));
        }
        if data.is_empty() {
            return Ok(());
        }
        // SAFETY: the mapping covers the whole allocation, the range was just
        // bounds-checked against the buffer's size, and the two regions cannot
        // overlap because `data` is a caller-owned slice and the mapping is
        // device memory.
        unsafe {
            core::ptr::copy_nonoverlapping(
                data.as_ptr(),
                entry.mapped.add(offset as usize),
                data.len(),
            );
        }
        Ok(())
    }

    pub(super) fn request_readback_impl(
        &self,
        desc: &ReadbackDesc<'_>,
    ) -> Result<ReadbackHandle, HalError> {
        let mut state = self.inner.state();
        let entry = lookup(&state.buffers, "buffer", desc.buffer, &self.inner)?;
        if entry.location != MemoryLocation::HostReadback {
            return Err(HalError::InvalidDescriptor(format!(
                "request_readback needs a HostReadback buffer; this one is {:?}",
                entry.location
            )));
        }
        let end = desc
            .offset
            .checked_add(desc.size)
            .ok_or_else(|| HalError::InvalidDescriptor("readback range overflows".to_string()))?;
        if end > entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "readback range {}..{end} exceeds the buffer's {} bytes",
                desc.offset, entry.size
            )));
        }
        // "Everything submitted to this device before this call" is exactly a
        // snapshot of the submission counter, which is what the retire timeline
        // counts — so a readback with no explicit wait needs no extra object.
        let (wait_semaphore, wait_value) = match desc.after {
            Some(wait) => {
                let semaphore =
                    lookup(&state.semaphores, "semaphore", wait.semaphore, &self.inner)?;
                if !semaphore.timeline {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Vulkan,
                        what: "ReadbackDesc::after must name a timeline semaphore",
                    });
                }
                (Some(wait.semaphore), wait.value)
            }
            None => (None, self.inner.submissions()),
        };

        Ok(self.inner.stamp(state.readbacks.insert(ReadbackEntry {
            owner: self.inner.id,
            buffer: desc.buffer,
            offset: desc.offset,
            size: desc.size,
            wait_semaphore,
            wait_value,
        })))
    }

    pub(super) fn poll_readback_impl(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        let state = self.inner.state();
        let entry = lookup(&state.readbacks, "readback", readback, &self.inner)?;
        if out.len() as u64 != entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "poll_readback needs exactly {} bytes, got {}",
                entry.size,
                out.len()
            )));
        }
        // Resolve the wait semaphore from the handle stored at request time,
        // exactly like the buffer below. A handle that passes `lookup` is live
        // in this device's pool; `None` names the retire timeline, which is
        // device-owned and never destroyed — either way the raw semaphore this
        // call dereferences is live.
        // SAFETY: the resolved semaphore is live by construction: `lookup`
        // succeeded, or it is this device's own retire timeline.
        let wait_semaphore = match entry.wait_semaphore {
            Some(handle) => lookup(&state.semaphores, "semaphore", handle, &self.inner)?.raw,
            None => self.inner.retire_timeline,
        };
        let reached = unsafe { self.inner.raw.get_semaphore_counter_value(wait_semaphore) }
            .map_err(|error| conv::hal_error("vkGetSemaphoreCounterValue", error))?;
        if reached < entry.wait_value {
            return Ok(ReadbackState::Pending);
        }
        // Whichever semaphore it waited on, a lost device wrote nothing worth
        // copying, and the retire timeline is the one this backend can bound.
        self.inner.retired(&state)?;
        if entry.size > 0 {
            // Resolve the buffer's mapped pointer from the handle stored at
            // request time. If the buffer was destroyed between request and
            // poll, the generational handle fails lookup here — rather than
            // silently dereferencing unmapped memory.
            let buffer_entry = lookup(&state.buffers, "buffer", entry.buffer, &self.inner)?;
            if buffer_entry.mapped.is_null() {
                return Err(HalError::InvalidDescriptor(
                    "buffer for readback is no longer mapped".to_string(),
                ));
            }
            // SAFETY: the mapping covers the whole allocation and the range was
            // bounds-checked at request time; the memory is `HOST_COHERENT`, so
            // the writes the GPU made before the timeline value are visible
            // without an explicit invalidate.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    buffer_entry.mapped.add(entry.offset as usize),
                    out.as_mut_ptr(),
                    out.len(),
                );
            }
        }
        Ok(ReadbackState::Ready)
    }
}
