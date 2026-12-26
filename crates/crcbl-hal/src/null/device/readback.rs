//! Buffer writes, and readback requests and polls.

use super::*;

impl NullDevice {
    pub(super) fn write_buffer_impl(
        &self,
        buffer: BufferHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<(), HalError> {
        self.check(ObjectKind::Buffer, buffer.to_bits(), "buffer")?;
        let mut state = self.recorder.lock();
        let Some(object) = state.get_mut(ObjectKind::Buffer, buffer.to_bits()) else {
            return Err(HalError::invalid_handle("buffer", buffer));
        };
        let Detail::Buffer {
            size,
            memory,
            bytes,
        } = &mut object.detail
        else {
            unreachable!("a buffer handle always carries buffer detail");
        };
        if *memory != MemoryLocation::HostUpload {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer needs HostUpload memory, buffer is {memory:?}"
            )));
        }
        let start = usize::try_from(offset)
            .map_err(|_| HalError::InvalidDescriptor("offset exceeds usize".to_string()))?;
        let end = start
            .checked_add(data.len())
            .ok_or_else(|| HalError::InvalidDescriptor("offset + len overflows".to_string()))?;
        if end as u64 > *size {
            return Err(HalError::InvalidDescriptor(format!(
                "write of {} bytes at {offset} exceeds the {size}-byte buffer",
                data.len(),
            )));
        }
        bytes[start..end].copy_from_slice(data);
        state.events.push(Event::BufferWritten {
            buffer,
            offset,
            len: data.len(),
        });
        Ok(())
    }

    pub(super) fn request_readback_impl(
        &self,
        desc: &ReadbackDesc<'_>,
    ) -> Result<ReadbackHandle, HalError> {
        self.injected_create_failure()?;
        self.check(ObjectKind::Buffer, desc.buffer.to_bits(), "buffer")?;
        if let Some(wait) = desc.after {
            self.check(ObjectKind::Semaphore, wait.semaphore.to_bits(), "semaphore")?;
        }
        // Re-resolved under a fresh lock, so a concurrent `destroy_buffer` in
        // the gap since `check` is an `InvalidHandle` rather than a panic:
        // `Device` is `&self + Send + Sync`, so that gap is reachable.
        let (memory, buffer_size) = {
            let state = self.recorder.lock();
            let Some(object) = state.get(ObjectKind::Buffer, desc.buffer.to_bits()) else {
                return Err(HalError::invalid_handle("buffer", desc.buffer));
            };
            let Detail::Buffer { size, memory, .. } = &object.detail else {
                unreachable!("a buffer handle always carries buffer detail");
            };
            (*memory, *size)
        };
        if memory != MemoryLocation::HostReadback {
            return Err(HalError::InvalidDescriptor(format!(
                "readback needs HostReadback memory, buffer is {memory:?}"
            )));
        }
        let end = desc
            .offset
            .checked_add(desc.size)
            .ok_or_else(|| HalError::InvalidDescriptor("offset + size overflows".to_string()))?;
        if end > buffer_size {
            return Err(HalError::InvalidDescriptor(format!(
                "readback of {} bytes at {} exceeds the {buffer_size}-byte buffer",
                desc.size, desc.offset
            )));
        }
        let mut state = self.recorder.lock();
        let polls_remaining = state.readback_latency;
        let handle = state.insert_owned(
            ObjectKind::Readback,
            self.device_id,
            desc.label.map(ToOwned::to_owned),
            Detail::Readback {
                buffer: desc.buffer,
                offset: desc.offset,
                size: desc.size,
                polls_remaining,
            },
        );
        state.events.push(Event::ReadbackRequested {
            buffer: desc.buffer,
            offset: desc.offset,
            size: desc.size,
        });
        Ok(handle)
    }

    pub(super) fn poll_readback_impl(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        self.check(ObjectKind::Readback, readback.to_bits(), "readback")?;
        let (buffer, offset, ready) = {
            let mut state = self.recorder.lock();
            let Some(object) = state.get_mut(ObjectKind::Readback, readback.to_bits()) else {
                return Err(HalError::invalid_handle("readback", readback));
            };
            let Detail::Readback {
                buffer,
                offset,
                size,
                polls_remaining,
            } = &mut object.detail
            else {
                unreachable!("a readback handle always carries readback detail");
            };
            // The descriptor check happens *before* the simulated latency
            // advances. A rejected poll must not consume one: a caller whose
            // slice is the wrong length would otherwise see the configured
            // latency shortened by however many times it got the length wrong,
            // which makes the latency it is being tested against a lie.
            if out.len() as u64 != *size {
                return Err(HalError::InvalidDescriptor(format!(
                    "poll_readback needs a {size}-byte slice, got {}",
                    out.len()
                )));
            }
            let ready = *polls_remaining == 0;
            if !ready {
                *polls_remaining -= 1;
            }
            (*buffer, *offset, ready)
        };
        if !ready {
            return Ok(ReadbackState::Pending);
        }
        // The source buffer may have been destroyed between request and poll,
        // which is a caller bug and must be reported rather than read.
        self.check(ObjectKind::Buffer, buffer.to_bits(), "buffer")?;
        let mut state = self.recorder.lock();
        let Some(object) = state.get(ObjectKind::Buffer, buffer.to_bits()) else {
            return Err(HalError::invalid_handle("buffer", buffer));
        };
        let Detail::Buffer { bytes, .. } = &object.detail else {
            unreachable!("a buffer handle always carries buffer detail");
        };
        let start = usize::try_from(offset)
            .map_err(|_| HalError::InvalidDescriptor("offset exceeds usize".to_string()))?;
        out.copy_from_slice(&bytes[start..start + out.len()]);
        let len = out.len();
        state.events.push(Event::BufferRead {
            buffer,
            offset,
            len,
        });
        Ok(ReadbackState::Ready)
    }
}
