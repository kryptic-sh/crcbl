//! The events of the recorded stream, and the rules it can break.

#[cfg(doc)]
use super::Recorder;
use super::{Command, ObjectKind};
use crate::{
    BufferHandle, CommandBufferHandle, QueueHandle, SemaphoreSignal, SemaphoreWait, SwapchainHandle,
};

/// A device-level event, interleaved with the commands in one ordered stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// An object was created.
    Created {
        /// What kind.
        kind: ObjectKind,
        /// Its label, if it had one.
        label: Option<String>,
    },
    /// An object was destroyed.
    Destroyed {
        /// What kind.
        kind: ObjectKind,
    },
    /// The host wrote into a mappable buffer.
    BufferWritten {
        /// Buffer written.
        buffer: BufferHandle,
        /// Byte offset.
        offset: u64,
        /// Bytes written.
        len: usize,
    },
    /// A readback was requested.
    ReadbackRequested {
        /// Buffer to be read.
        buffer: BufferHandle,
        /// Byte offset.
        offset: u64,
        /// Bytes requested.
        size: u64,
    },
    /// The host read from a readback buffer — emitted by the poll that
    /// completes a request.
    BufferRead {
        /// Buffer read.
        buffer: BufferHandle,
        /// Byte offset.
        offset: u64,
        /// Bytes read.
        len: usize,
    },
    /// A recorded command. Emitted when its encoder is finished, in record
    /// order, immediately before the [`Event::Finished`] for that buffer.
    Command {
        /// Command buffer it belongs to.
        command_buffer: CommandBufferHandle,
        /// The command.
        command: Command,
    },
    /// An encoder produced a command buffer.
    Finished {
        /// Encoder label.
        label: Option<String>,
        /// Resulting command buffer.
        command_buffer: CommandBufferHandle,
    },
    /// Work was submitted to a queue.
    Submitted {
        /// Queue submitted to.
        queue: QueueHandle,
        /// Command buffers, in execution order.
        command_buffers: Vec<CommandBufferHandle>,
        /// Waits performed first.
        waits: Vec<SemaphoreWait>,
        /// Signals performed on completion.
        signals: Vec<SemaphoreSignal>,
    },
    /// A swapchain image was acquired.
    Acquired {
        /// Swapchain acquired from.
        swapchain: SwapchainHandle,
        /// Image index within the ring.
        index: u32,
    },
    /// A swapchain image was presented.
    Presented {
        /// Swapchain presented.
        swapchain: SwapchainHandle,
        /// The number the caller gave this present, from
        /// [`PresentInfo::present_id`](crate::PresentInfo::present_id).
        present_id: Option<u64>,
    },
    /// The caller asked to wait for a numbered present with
    /// [`Device::wait_until_presented`](crate::Device::wait_until_presented).
    ///
    /// Recorded even though nothing is ever waited *for*: there is no display
    /// behind this backend, so the call returns without blocking whether or not
    /// the device advertises
    /// [`Features::PRESENT_FEEDBACK`](crate::Features::PRESENT_FEEDBACK). The
    /// event is the request, which is what a test of a frame loop's pacing
    /// needs to see.
    PresentWaited {
        /// Swapchain the wait named.
        swapchain: SwapchainHandle,
        /// Present the caller waited for.
        present_id: u64,
        /// Whether the wait was answered with
        /// [`SurfaceError::Timeout`](crate::SurfaceError::Timeout) instead of
        /// with the frame, which only
        /// [`Recorder::report_present_wait_timeouts`] makes true.
        ///
        /// Here because the request alone cannot carry the difference: a caller
        /// that renders the frame anyway — which is what the seam asks of one —
        /// leaves the same acquire and the same present behind it either way,
        /// so a test of that policy could not tell an injection that landed
        /// from one that silently did nothing.
        timed_out: bool,
    },
    /// A swapchain was reconfigured (resize, present-mode change).
    Reconfigured {
        /// Swapchain reconfigured.
        swapchain: SwapchainHandle,
        /// New size in pixels.
        extent: (u32, u32),
    },
    /// [`Device::wait_idle`](crate::Device::wait_idle) was called.
    WaitedIdle,
    /// [`Device::wait_semaphores`](crate::Device::wait_semaphores) was called
    /// and accepted every semaphore it named.
    ///
    /// Recorded so a test can put a host wait in order against the events
    /// around it — a caller that must wait for a submission before destroying
    /// what it wrote — which a wait leaving no trace made unobservable. A
    /// refused call (a dead handle, a binary semaphore) records nothing, as a
    /// refused submit does.
    SemaphoresWaited {
        /// The `(semaphore, value)` pairs waited for.
        waits: Vec<SemaphoreWait>,
        /// Whether every value had been reached — the call's answer.
        reached: bool,
    },
}

/// A rule the recorded stream broke.
///
/// The null backend never panics on one of these and never fails the call: it
/// records the violation and carries on, so a test sees the *whole* frame's
/// worth of problems rather than only the first. Check with
/// [`Recorder::validation_errors`] or [`Recorder::assert_valid`].
#[derive(Clone, Debug, PartialEq, Eq, crcbl_error::Error)]
pub enum ValidationError {
    /// A command legal only inside a render or compute pass was recorded
    /// outside one.
    #[error("`{command}` requires an open {expected} pass")]
    OutsidePass {
        /// Command name, from [`Command::name`].
        command: &'static str,
        /// Which pass kind it needed.
        expected: &'static str,
    },
    /// A command legal only outside a pass was recorded inside one. Copies,
    /// barriers and query writes are all in this group — Vulkan forbids them
    /// inside dynamic rendering.
    #[error("`{command}` is not allowed inside a pass")]
    InsidePass {
        /// Command name, from [`Command::name`].
        command: &'static str,
    },
    /// A pass was opened while another was open. Passes do not nest.
    #[error("`{command}` opened a pass while another was already open")]
    NestedPass {
        /// Command name, from [`Command::name`].
        command: &'static str,
    },
    /// A pass was closed that had not been opened, or closed as the wrong kind.
    #[error("`{command}` closed a pass that was not open")]
    UnopenedPass {
        /// Command name, from [`Command::name`].
        command: &'static str,
    },
    /// An encoder was finished with a pass still open.
    #[error("command buffer finished with a pass still open")]
    UnclosedPass,
    /// A command referenced a handle owned by a different device — the
    /// recorded-stream counterpart of
    /// [`HalError::ForeignObject`](crate::HalError::ForeignObject).
    #[error("`{command}` referenced a {kind} handle {bits:#x} owned by another device")]
    ForeignHandle {
        /// Command name, from [`Command::name`].
        command: &'static str,
        /// Kind expected.
        kind: ObjectKind,
        /// Packed handle bits.
        bits: u64,
    },
    /// A pass asked for both of its timestamps in the same query.
    ///
    /// WebGPU requires `beginningOfPassWriteIndex` and `endOfPassWriteIndex` to
    /// differ, and a pass that wrote both ends into one query would report the
    /// second over the first on every other backend — so the pair measures
    /// nothing wherever it is accepted. See
    /// [`PassTimestampWrites`](crate::PassTimestampWrites).
    #[error("`{command}` writes both of its timestamps into query {index}")]
    CoincidentTimestamps {
        /// Command name, from [`Command::name`].
        command: &'static str,
        /// The query both writes named.
        index: u32,
    },
    /// A pass's timestamp write named a query past the end of its set.
    #[error("`{command}` writes a timestamp into query {index} of a {count}-query set")]
    TimestampOutOfRange {
        /// Command name, from [`Command::name`].
        command: &'static str,
        /// The query the pass named.
        index: u32,
        /// How many queries the set holds.
        count: u32,
    },
    /// An indirect draw's arguments break one of the rules
    /// [`crate::indirect`] states for stepping an array of argument structures:
    /// a four-byte-aligned offset, a stride no smaller than one structure, and
    /// structures that fit inside the buffer.
    ///
    /// `message` is the seam's own refusal, verbatim, and the same string
    /// [`CommandEncoder::finish`](crate::CommandEncoder::finish) returns inside
    /// a [`HalError::InvalidDescriptor`](crate::HalError::InvalidDescriptor) —
    /// a recording method returns `()` and cannot report one inline, so this
    /// draw is both recorded here and remembered for the boundary. None of
    /// these mistakes is one an API reports usefully: a misaligned indirect
    /// offset is `VUID-vkCmdDrawIndirect-offset-02710`, which has no error code
    /// at all — the driver reads the arguments from the wrong bytes.
    #[error("`{command}` was given indirect arguments the seam refuses: {message}")]
    InvalidIndirectArguments {
        /// Command name, from [`Command::name`].
        command: &'static str,
        /// The seam's refusal, unchanged.
        message: String,
    },
    /// A bind's dynamic offsets break one of the rules
    /// [`check_dynamic_offsets`](crate::check_dynamic_offsets) states: one
    /// offset per dynamic-offset binding the layout declares, in binding
    /// order, each a multiple of the alignment its slot requires.
    ///
    /// `message` is the seam's own refusal, verbatim, and the same string
    /// [`CommandEncoder::finish`](crate::CommandEncoder::finish) returns inside
    /// a [`HalError::InvalidDescriptor`](crate::HalError::InvalidDescriptor) —
    /// [`InvalidIndirectArguments`](Self::InvalidIndirectArguments)'s
    /// arrangement, for its reason: `bind_group` returns `()` and cannot report
    /// one inline. Neither mistake is one an API reports usefully. A misaligned
    /// dynamic offset is `VUID-vkCmdBindDescriptorSets-pDynamicOffsets-01971`,
    /// and a miscounted one is not a violation at all — the offsets are
    /// positional, so one too few silently shifts every later offset onto the
    /// wrong slot and the shader reads the wrong bytes.
    #[error("`{command}` was given dynamic offsets the seam refuses: {message}")]
    InvalidDynamicOffsets {
        /// Command name, from [`Command::name`].
        command: &'static str,
        /// The seam's refusal, unchanged.
        message: String,
    },
    /// An encoder recorded a command, or was finished, after a later encoder
    /// was created on the same device.
    ///
    /// [`Device::create_command_encoder`](crate::Device::create_command_encoder)'s
    /// one-recording-encoder rule. `crcbl-webgpu` streams every command into
    /// the one encoder its browser side created last, because the seam's
    /// recording methods name no encoder, so a command recorded into an
    /// earlier one lands in the later one — or, once that is finished, in
    /// none, and the browser refuses it. Every native API allows the overlap,
    /// so nothing but this check sees it before a browser does.
    #[error(
        "`{command}` was recorded into encoder {encoder:?} after encoder {newer:?} was created \
         on the same device; at most one encoder per device may be recording at a time"
    )]
    InterleavedEncoder {
        /// Command name, from [`Command::name`], or `"Finish"`.
        command: &'static str,
        /// The earlier encoder's label.
        encoder: Option<String>,
        /// The label of the encoder created after it.
        newer: Option<String>,
    },
    /// A command referenced a handle that was never created or has been
    /// destroyed.
    #[error("`{command}` referenced a dead {kind} handle {bits:#x}")]
    DeadHandle {
        /// Command name, from [`Command::name`].
        command: &'static str,
        /// Kind expected.
        kind: ObjectKind,
        /// Packed handle bits.
        bits: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_errors_render_readably() {
        let error = ValidationError::OutsidePass {
            command: "Draw",
            expected: "render",
        };
        assert_eq!(error.to_string(), "`Draw` requires an open render pass");
        let error = ValidationError::DeadHandle {
            command: "BindGroup",
            kind: ObjectKind::BindGroup,
            bits: 0x1_0000_0002,
        };
        assert!(error.to_string().contains("bind group"), "{error}");
    }
}
