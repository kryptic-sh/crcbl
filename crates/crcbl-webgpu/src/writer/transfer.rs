//! Copies, barriers, queue submission, and readback encoders on [`StreamWriter`].

use crcbl_hal::{
    Barriers, BufferCopy, BufferHandle, BufferImageCopy, ImageCopy, ReadbackDesc, ReadbackHandle,
    SubmitInfo,
};

use super::StreamWriter;
use crate::tag;

impl StreamWriter {
    // ── Copies ─────────────────────────────────────────────────────────────────

    /// [`copy_image_to_buffer`](crcbl_hal::CommandEncoder::copy_image_to_buffer),
    /// on the implicit-current encoder.
    ///
    /// The whole of [`BufferImageCopy`] in the order the struct declares it, and
    /// **the direction is the method, never a field**: the same struct serves
    /// both directions and the opcode is what says which, so the two cannot
    /// disagree.
    ///
    /// **`buffer_row_length` crosses in texels, `0` included, and is not
    /// resolved.** WebGPU's `bytesPerRow` is bytes and must be 256-aligned, so
    /// turning texels into bytes — and refusing a misalignment — is the
    /// replayer's, for the sentinel rule's reason: only it has the texture's
    /// format to multiply by. See
    /// [`Command::CopyImageToBuffer`](crate::Command::CopyImageToBuffer) and
    /// `web/engine/gpu-replay.js`.
    pub fn copy_image_to_buffer(&mut self, copy: &BufferImageCopy) -> u64 {
        let sequence = self.push_tag(tag::COPY_IMAGE_TO_BUFFER_TAG);
        self.bytes.put_handle(copy.buffer);
        self.bytes.put_u64(copy.buffer_offset);
        self.bytes.put_u32(copy.buffer_row_length);
        self.bytes.put_u32(copy.buffer_image_height);
        self.bytes.put_handle(copy.image);
        self.bytes.put_subresource_layers(copy.image_subresource);
        self.bytes.put_offset(copy.image_offset);
        self.bytes.put_extent(copy.image_extent);
        sequence
    }

    /// [`copy_buffer_to_buffer`](crcbl_hal::CommandEncoder::copy_buffer_to_buffer),
    /// on the implicit-current encoder.
    ///
    /// The whole of [`BufferCopy`] in the order the struct declares it — source
    /// and its offset, destination and its offset, then the size. It is the only
    /// way a dispatch's storage-buffer output is observed: a storage buffer cannot
    /// be `MAP_READ`, so it is copied here into a host-readable buffer the readback
    /// then maps.
    pub fn copy_buffer_to_buffer(&mut self, copy: &BufferCopy) -> u64 {
        let sequence = self.push_tag(tag::COPY_BUFFER_TO_BUFFER_TAG);
        self.bytes.put_handle(copy.src);
        self.bytes.put_u64(copy.src_offset);
        self.bytes.put_handle(copy.dst);
        self.bytes.put_u64(copy.dst_offset);
        self.bytes.put_u64(copy.size);
        sequence
    }

    /// [`copy_buffer_to_image`](crcbl_hal::CommandEncoder::copy_buffer_to_image),
    /// on the implicit-current encoder — the upload counterpart of
    /// [`copy_image_to_buffer`](Self::copy_image_to_buffer).
    ///
    /// The whole of [`BufferImageCopy`] in the same field order that method
    /// writes, since the HAL uses one struct for both directions; the opcode is
    /// what says which way the copy runs. `buffer_row_length` crosses in texels,
    /// `0` included, and is not resolved — the texel→byte conversion is the
    /// replayer's, exactly as for [`copy_image_to_buffer`](Self::copy_image_to_buffer).
    pub fn copy_buffer_to_image(&mut self, copy: &BufferImageCopy) -> u64 {
        let sequence = self.push_tag(tag::COPY_BUFFER_TO_IMAGE_TAG);
        self.bytes.put_handle(copy.buffer);
        self.bytes.put_u64(copy.buffer_offset);
        self.bytes.put_u32(copy.buffer_row_length);
        self.bytes.put_u32(copy.buffer_image_height);
        self.bytes.put_handle(copy.image);
        self.bytes.put_subresource_layers(copy.image_subresource);
        self.bytes.put_offset(copy.image_offset);
        self.bytes.put_extent(copy.image_extent);
        sequence
    }

    /// [`copy_image_to_image`](crcbl_hal::CommandEncoder::copy_image_to_image),
    /// on the implicit-current encoder.
    ///
    /// The whole of [`ImageCopy`] in the order the struct declares it — source,
    /// its subresource and offset, destination, its subresource and offset, then
    /// the shared extent — composed from the same subresource/offset/extent
    /// primitives every image copy on this stream uses.
    pub fn copy_image_to_image(&mut self, copy: &ImageCopy) -> u64 {
        let sequence = self.push_tag(tag::COPY_IMAGE_TO_IMAGE_TAG);
        self.bytes.put_handle(copy.src);
        self.bytes.put_subresource_layers(copy.src_subresource);
        self.bytes.put_offset(copy.src_offset);
        self.bytes.put_handle(copy.dst);
        self.bytes.put_subresource_layers(copy.dst_subresource);
        self.bytes.put_offset(copy.dst_offset);
        self.bytes.put_extent(copy.extent);
        sequence
    }

    /// [`clear_buffer`](crcbl_hal::CommandEncoder::clear_buffer), on the
    /// implicit-current encoder — the buffer, its offset and size, then the
    /// `u32` value.
    ///
    /// The value crosses verbatim even though WebGPU can only express a zero
    /// fill: the replayer refuses a non-zero value at the target, so it must be
    /// told what the value was. See
    /// [`Command::ClearBuffer`](crate::Command::ClearBuffer).
    pub fn clear_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) -> u64 {
        let sequence = self.push_tag(tag::CLEAR_BUFFER_TAG);
        self.bytes.put_handle(buffer);
        self.bytes.put_u64(offset);
        self.bytes.put_u64(size);
        sequence
    }

    /// [`Device::write_buffer`](crcbl_hal::Device::write_buffer) — a host→buffer
    /// upload: the buffer, its byte offset, then the bytes.
    ///
    /// Not an encoder command — `write_buffer` is a [`Device`](crcbl_hal::Device)
    /// method, and the replayer submits it to the queue rather than recording it
    /// on the implicit-current encoder. See
    /// [`Command::WriteBuffer`](crate::Command::WriteBuffer).
    ///
    /// # An upload past the field cap crosses as several commands
    ///
    /// This is the one command whose payload is caller *data* rather than
    /// program text: a scene's vertex, index or instance upload is routinely
    /// larger than [`tag::MAX_FIELD_BYTES`], which bounds one length-prefixed
    /// field. Raising that cap would only move the wall — any fixed number is a
    /// scene size waiting to exceed it — so the upload is **split** instead.
    /// Each chunk is a whole `WriteBuffer` naming `offset` plus the bytes
    /// already sent, and the replayer's `queue.writeBuffer` applies them in
    /// order with no notion that they were ever one call. So the stream this
    /// crate encodes stays one it can decode, and neither half ever holds the
    /// whole upload as a single field.
    ///
    /// Every chunk consumes a sequence number of its own; the one returned is
    /// the **first**, so an upload occupies the consecutive run starting there.
    /// An empty upload is still one command carrying a zero-length field, which
    /// is what keeps `write_buffer(b, o, &[])` distinguishable from no call at
    /// all.
    ///
    /// # Panics
    ///
    /// If `offset + data.len()` would run past the end of the `u64` address
    /// space, which is the chunk arithmetic's precondition and no buffer is
    /// large enough to reach. It is a caller bug rather than a stream limit, and
    /// [`WebGpuDevice::write_buffer`](crate::hal::WebGpuDevice) refuses it with
    /// a [`HalError`](crcbl_hal::HalError) before it can get here.
    pub fn write_buffer(&mut self, buffer: BufferHandle, offset: u64, data: &[u8]) -> u64 {
        assert!(
            offset.checked_add(data.len() as u64).is_some(),
            "a {} byte upload at offset {offset} runs past the end of the u64 address space",
            data.len()
        );
        // `chunks` yields nothing for an empty slice, and an empty upload is
        // still one command — so the head is written unconditionally and the
        // rest of the split follows it.
        let (head, rest) = data.split_at(data.len().min(tag::MAX_FIELD_BYTES));
        let first = self.put_write_buffer(buffer, offset, head);
        let mut next_offset = offset + head.len() as u64;
        for chunk in rest.chunks(tag::MAX_FIELD_BYTES) {
            self.put_write_buffer(buffer, next_offset, chunk);
            next_offset += chunk.len() as u64;
        }
        first
    }

    /// One `WriteBuffer` command — the buffer, its byte offset, then the bytes.
    ///
    /// `data` is at most [`tag::MAX_FIELD_BYTES`]; splitting an upload that is
    /// longer is [`write_buffer`](Self::write_buffer)'s job.
    fn put_write_buffer(&mut self, buffer: BufferHandle, offset: u64, data: &[u8]) -> u64 {
        let sequence = self.push_tag(tag::WRITE_BUFFER_TAG);
        self.bytes.put_handle(buffer);
        self.bytes.put_u64(offset);
        self.bytes.put_bytes(data);
        sequence
    }

    /// [`pipeline_barrier`](crcbl_hal::CommandEncoder::pipeline_barrier), on the
    /// implicit-current encoder — the documented no-op.
    ///
    /// The whole [`Barriers`] batch crosses for wire fidelity: the counted
    /// buffer and image lists, each element with its `from`/`to` states and its
    /// optional queue transfer, then the `global` flag. WebGPU tracks resource
    /// state itself, so the replayer records nothing — but a barrier is a faithful
    /// transposition, so it must carry what it was told rather than resolve it
    /// away. See [`Command::PipelineBarrier`](crate::Command::PipelineBarrier).
    pub fn pipeline_barrier(&mut self, barriers: &Barriers<'_>) -> u64 {
        let sequence = self.push_tag(tag::PIPELINE_BARRIER_TAG);
        self.bytes.put_count(barriers.buffers.len());
        for barrier in barriers.buffers {
            self.bytes.put_buffer_barrier(barrier);
        }
        self.bytes.put_count(barriers.images.len());
        for barrier in barriers.images {
            self.bytes.put_image_barrier(barrier);
        }
        self.bytes.put_bool(barriers.global);
        sequence
    }

    // ── Submission and readback ──────────────────────────────────────────────

    /// [`Device::submit`](crcbl_hal::Device::submit).
    ///
    /// The whole of [`SubmitInfo`]: the command buffers in order, then the
    /// counted `waits` and `signals`.
    ///
    /// **The wait and signal lists cross whole, empty or not.** WebGPU has no
    /// semaphores, so a non-empty list is what the replayer refuses by name — a
    /// dropped wait is a synchronisation bug, and the engine's real frame will
    /// carry them. The writer carries what the caller gives; the replayer refuses
    /// what WebGPU can't do, exactly as a `Some` push-constant range is handled.
    pub fn submit(&mut self, submit: &SubmitInfo<'_>) -> u64 {
        let sequence = self.push_tag(tag::SUBMIT_TAG);
        self.bytes.put_count(submit.command_buffers.len());
        for command_buffer in submit.command_buffers {
            self.bytes.put_handle(*command_buffer);
        }
        self.bytes.put_count(submit.waits.len());
        for wait in submit.waits {
            self.bytes.put_semaphore_wait(*wait);
        }
        self.bytes.put_count(submit.signals.len());
        for signal in submit.signals {
            self.bytes.put_semaphore_signal(*signal);
        }
        sequence
    }

    /// [`Device::request_readback`](crcbl_hal::Device::request_readback), with the
    /// handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow [`ReadbackDesc`]'s declaration order behind the
    /// handle.
    ///
    /// **`after` rides a presence byte and crosses whole.** `None` is WebGPU's
    /// `mapAsync`; `Some` names a semaphore wait the replayer refuses — WebGPU
    /// cannot express it — so it is carried by name rather than resolved, the
    /// house rule for an optional field that is not a handle. See
    /// [`Command::RequestReadback`](crate::Command::RequestReadback).
    pub fn request_readback(&mut self, readback: ReadbackHandle, desc: &ReadbackDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::REQUEST_READBACK_TAG);
        self.bytes.put_handle(readback);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_handle(desc.buffer);
        self.bytes.put_u64(desc.offset);
        self.bytes.put_u64(desc.size);
        match desc.after {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(wait) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_semaphore_wait(wait);
            }
        }
        sequence
    }

    /// [`Device::poll_readback`](crcbl_hal::Device::poll_readback).
    ///
    /// **The one command here whose answer comes back**, so — like
    /// [`enumerate_adapters`](Self::enumerate_adapters) — it must go through
    /// [`StreamChannel::encode_awaited`](crate::web::StreamChannel::encode_awaited)
    /// so something is waiting on the returned sequence before the frame ends,
    /// or the [`Reply::ReadbackReady`](crate::Reply::ReadbackReady) naming it is
    /// refused as an answer to a command nobody asked — and refused for the whole
    /// buffer.
    pub fn poll_readback(&mut self, readback: ReadbackHandle) -> u64 {
        let sequence = self.push_tag(tag::POLL_READBACK_TAG);
        self.bytes.put_handle(readback);
        sequence
    }

    /// [`Device::take_error`](crcbl_hal::Device::take_error).
    ///
    /// Body-less — the call takes nothing — and **answered**, so it goes through
    /// [`StreamChannel::encode_awaited`](crate::web::StreamChannel::encode_awaited)
    /// for [`poll_readback`](Self::poll_readback)'s reason: the
    /// [`Reply::DeviceErrors`](crate::Reply::DeviceErrors) naming the returned
    /// sequence is refused, whole buffer at a time, unless something is already
    /// waiting on it.
    ///
    /// **One at a time.** The reply carries the whole queue, so a second poll
    /// while the first is unanswered would ask for errors the first is already
    /// bringing; [`WebGpuDevice::take_error`](crate::hal::WebGpuDevice) is what
    /// holds to that.
    pub fn take_error(&mut self) -> u64 {
        self.push_tag(tag::TAKE_ERROR_TAG)
    }
}
