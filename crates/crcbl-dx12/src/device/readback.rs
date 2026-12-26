//! Writing a buffer from the host, and reading one back.

use crcbl_hal::{
    BackendKind, BufferHandle, HalError, MemoryLocation, ReadbackDesc, ReadbackHandle,
    ReadbackState,
};
use windows::Win32::Graphics::Direct3D12::D3D12_RANGE;

use super::{Dx12Device, ReadbackEntry, ReadbackWait};
use crate::{debug, handle};

impl Dx12Device {
    pub(super) fn write_buffer_impl(
        &self,
        buffer: BufferHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<(), HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.buffers, "buffer", buffer, self.inner.owner)?;
        if entry.location != MemoryLocation::HostUpload {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer needs HostUpload memory; this one is {:?}, which D3D12 reaches \
                 through a copy from an upload buffer (the DX12 command slice). A readback heap \
                 is mappable and still not an upload target",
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
        // A `D3D12_RANGE` is expressed in `usize`, so a 64-bit offset that does
        // not fit one is refused rather than truncated. Only reachable on a
        // 32-bit host, where the allocation could not have existed either.
        let begin = usize::try_from(offset).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "write_buffer offset {offset} does not fit this host's address space"
            ))
        })?;
        // The exact range written, unconditionally: the only location that
        // reaches here is the upload heap, which the GPU does read.
        let written = D3D12_RANGE {
            Begin: begin,
            End: begin + data.len(),
        };
        // Begin == End says "the CPU read nothing", which is what this call
        // does.
        let read_nothing = D3D12_RANGE { Begin: 0, End: 0 };
        let mut mapped: *mut core::ffi::c_void = core::ptr::null_mut();
        // SAFETY: `entry.raw` is a live buffer on a host-visible heap — checked
        // above — and subresource 0 is the only one a buffer has. Both range
        // pointers name live locals, and `mapped` is a live pointer the call
        // writes through.
        unsafe { entry.raw.Map(0, Some(&read_nothing), Some(&mut mapped)) }.map_err(|error| {
            // A failed Map is where a removed device surfaces on this
            // backend — the readback is the first call that touches
            // memory the GPU was writing — so it is the one place the
            // breadcrumbs are worth most. Without this the caller gets
            // 0x887A0005 and no diagnosis, which is what a CI run
            // reproducing a device removal actually printed.
            // Still `Backend`, not `DeviceLost`: a Map can fail for reasons
            // that are not a removal, and `debug::diagnosis` returns the
            // empty string on a healthy device, so the variant must not be
            // decided by the diagnostic being attached.
            HalError::Backend(format!(
                "ID3D12Resource::Map failed: {error}{}",
                debug::diagnosis(&self.inner.raw)
            ))
        })?;
        if mapped.is_null() {
            return Err(HalError::Backend(
                "ID3D12Resource::Map reported success and wrote no pointer".to_string(),
            ));
        }
        // SAFETY: `mapped` points at `entry.size` bytes of this buffer's
        // storage, the range `begin..begin + data.len()` was bounds-checked
        // against that size immediately above, and the two regions cannot
        // overlap because `data` is a caller-owned slice and the destination is
        // the buffer's own mapping. The pointer does not escape this block, and
        // the device lock is held across the whole map/copy/unmap.
        unsafe {
            core::ptr::copy_nonoverlapping(
                data.as_ptr(),
                mapped.cast::<u8>().add(begin),
                data.len(),
            );
        }
        // SAFETY: the matching `Unmap` for the `Map` above, on the same
        // subresource of the same live resource, with a range inside the
        // allocation.
        unsafe { entry.raw.Unmap(0, Some(&written)) };
        Ok(())
    }

    pub(super) fn request_readback_impl(
        &self,
        desc: &ReadbackDesc<'_>,
    ) -> Result<ReadbackHandle, HalError> {
        let mut state = self.state();
        let entry = handle::lookup(&state.buffers, "buffer", desc.buffer, self.inner.owner)?;
        if !matches!(entry.location, MemoryLocation::HostReadback) {
            return Err(HalError::InvalidDescriptor(format!(
                "request_readback needs a HostReadback buffer; this one is {:?}, and D3D12 will \
                 not map anything else for reading",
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
        let wait = match desc.after {
            Some(after) => {
                let semaphore = handle::lookup(
                    &state.semaphores,
                    "semaphore",
                    after.semaphore,
                    self.inner.owner,
                )?;
                if !semaphore.is_timeline() {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Dx12,
                        what: "ReadbackDesc::after must name a timeline semaphore",
                    });
                }
                ReadbackWait::Timeline {
                    semaphore: after.semaphore,
                    value: after.value,
                }
            }
            // "Everything submitted to this device before this call" is exactly
            // the highest fence value handed out, so an unqualified request
            // needs no synchronisation object at all.
            None => ReadbackWait::Submission(state.next_fence_value),
        };
        let handle = state.readbacks.insert(ReadbackEntry {
            owner: self.inner.owner.id,
            buffer: desc.buffer,
            offset: desc.offset,
            size: desc.size,
            wait,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn poll_readback_impl(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        let mut state = self.state();
        let (buffer, offset, size, wait) = {
            let entry = handle::lookup(&state.readbacks, "readback", readback, self.inner.owner)?;
            (entry.buffer, entry.offset, entry.size, entry.wait)
        };
        if out.len() as u64 != size {
            return Err(HalError::InvalidDescriptor(format!(
                "poll_readback needs exactly {size} bytes, got {}",
                out.len()
            )));
        }
        // Both readings are bounded by what was signalled, so a removed
        // device is an error here rather than a frame the GPU never wrote.
        let reached = match wait {
            ReadbackWait::Submission(after) => self.inner.completed(&state)? >= after,
            ReadbackWait::Timeline { semaphore, value } => {
                let entry =
                    handle::lookup(&state.semaphores, "semaphore", semaphore, self.inner.owner)?;
                self.inner.semaphore_reached(entry)? >= value
            }
        };
        if !reached {
            return Ok(ReadbackState::Pending);
        }
        // The work is done, so this is also a natural moment to sweep — a caller
        // that only ever polls still drains the retire queue.
        self.inner.poll_retire(&mut state);
        if size == 0 {
            return Ok(ReadbackState::Ready);
        }
        let entry = handle::lookup(&state.buffers, "buffer", buffer, self.inner.owner)?;
        // A `D3D12_RANGE` is expressed in `usize`; only reachable on a 32-bit
        // host, where the allocation could not have existed either.
        let begin = usize::try_from(offset).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "readback offset {offset} does not fit this host's address space"
            ))
        })?;
        // The read range is not decoration on a readback heap: it is what tells
        // the runtime which bytes the CPU is about to look at, and a `None`
        // means "all of them".
        let read = D3D12_RANGE {
            Begin: begin,
            End: begin + out.len(),
        };
        let mut mapped: *mut core::ffi::c_void = core::ptr::null_mut();
        // SAFETY: `entry.raw` is a live buffer on the readback heap — checked at
        // request time and re-resolved above — and subresource 0 is the only one
        // a buffer has. Both pointers name live locals.
        unsafe { entry.raw.Map(0, Some(&read), Some(&mut mapped)) }.map_err(|error| {
            // A failed Map is where a removed device surfaces on this
            // backend — the readback is the first call that touches
            // memory the GPU was writing — so it is the one place the
            // breadcrumbs are worth most. Without this the caller gets
            // 0x887A0005 and no diagnosis, which is what a CI run
            // reproducing a device removal actually printed.
            // Still `Backend`, not `DeviceLost`: a Map can fail for reasons
            // that are not a removal, and `debug::diagnosis` returns the
            // empty string on a healthy device, so the variant must not be
            // decided by the diagnostic being attached.
            HalError::Backend(format!(
                "ID3D12Resource::Map failed: {error}{}",
                debug::diagnosis(&self.inner.raw)
            ))
        })?;
        if mapped.is_null() {
            return Err(HalError::Backend(
                "ID3D12Resource::Map reported success and wrote no pointer".to_string(),
            ));
        }
        // SAFETY: `mapped` points at the buffer's whole allocation, the range
        // `begin..begin + out.len()` was bounds-checked against its size at
        // request time and the buffer is the same one — the generational handle
        // saw to that. The two regions cannot overlap: `out` is a caller-owned
        // slice and the source is the buffer's own mapping. The fence has passed
        // `after`, so every write the submission made is complete.
        unsafe {
            core::ptr::copy_nonoverlapping(
                mapped.cast::<u8>().add(begin),
                out.as_mut_ptr(),
                out.len(),
            );
        }
        // SAFETY: the matching `Unmap`. The written range is empty because this
        // call wrote nothing.
        unsafe {
            entry.raw.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        }
        Ok(ReadbackState::Ready)
    }
}
