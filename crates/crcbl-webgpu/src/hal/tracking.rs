//! Host-side tracking state for [`WebGpuDevice`](super::device::WebGpuDevice):
//! readback, error and query-read queues, and per-resource state records.

use std::collections::VecDeque;

use crcbl_hal::{ImageHandle, ImageViewHandle, MemoryLocation, QuerySetHandle};

use crate::reply::Reply;

// ── readback tracking ──────────────────────────────────────────────────────

/// Where one readback has got to, polled across frames the way the browser
/// gate's readback probe is: the request is on the stream, then each poll asks
/// again until `mapAsync` resolves.
#[derive(Debug)]
pub(super) enum ReadbackTracker {
    /// The request is on the stream; no poll is out.
    Requested,
    /// A poll is out and its answer has not arrived.
    Waiting(u64),
    /// The last poll answered pending; the next re-polls.
    Pending,
    /// The bytes are in.
    Ready(Vec<u8>),
    /// The readback failed and the bytes are never coming, with the reason the
    /// replayer gave.
    ///
    /// **Terminal, like [`Ready`](Self::Ready).** A failed readback is not
    /// re-polled: the map settled, and it settled the wrong way, so re-issuing
    /// would ask the replayer about a request it has already answered. Every
    /// poll from here on reports the same failure until
    /// [`destroy_readback`](crcbl_hal::Device::destroy_readback) drops it — which is what
    /// `poll_readback`'s "polling again after `Ready` yields the same bytes"
    /// looks like on this side of the answer.
    Failed(String),
}

impl ReadbackTracker {
    /// Take this readback's answer out of a drained frame's replies.
    pub(super) fn absorb(&mut self, replies: &[(u64, Reply)]) {
        let Self::Waiting(sequence) = *self else {
            return;
        };
        let Some((_, reply)) = replies.iter().find(|(candidate, _)| *candidate == sequence) else {
            return;
        };
        *self = match reply {
            Reply::ReadbackReady { data, .. } => Self::Ready(data.clone()),
            Reply::ReadbackPending { .. } => Self::Pending,
            Reply::ReadbackFailed { reason, .. } => Self::Failed(reason.clone()),
            // A reply of another shape naming this poll is a replayer bug; drop
            // to `Pending` so the next poll re-issues rather than reporting a
            // readiness that never comes.
            _ => Self::Pending,
        };
    }
}

// ── error tracking ─────────────────────────────────────────────────────────

/// The device's out-of-band errors on this side of the seam: what has arrived
/// and not been handed out, and the ask that is in flight.
///
/// **One ask at a time**, which is what [`waiting`](Self::waiting) is for. A
/// [`Reply::DeviceErrors`] carries the replayer's whole queue, so a second
/// [`Command::TakeError`](crate::Command::TakeError) issued while the first is
/// unanswered would ask for errors already on their way and answer the caller
/// twice with the same message.
#[derive(Debug, Default)]
pub(super) struct ErrorQueue {
    /// Arrived and not yet handed to a caller, oldest first — the order the
    /// browser reported them in, which is the order that says which failure
    /// caused the rest.
    ///
    /// Bounded by [`tag::MAX_DEVICE_ERRORS`](crate::tag::MAX_DEVICE_ERRORS)
    /// without a check of its own: a reply carries at most that many, and
    /// another is only asked for once this is empty. The one other thing
    /// queued here is a refused reply buffer, one entry per buffer; the
    /// channel commits at most one buffer between drains, and every
    /// `take_error` hands one entry out, so a caller asking once a frame keeps
    /// pace with them.
    pub(super) arrived: VecDeque<String>,
    /// Sequence of the ask whose answer has not arrived, or `None` when none is
    /// out.
    pub(super) waiting: Option<u64>,
}

impl ErrorQueue {
    /// Take this device's errors out of a drained frame's replies.
    pub(super) fn absorb(&mut self, replies: &[(u64, Reply)]) {
        let Some(sequence) = self.waiting else {
            return;
        };
        let Some((_, reply)) = replies.iter().find(|(candidate, _)| *candidate == sequence) else {
            return;
        };
        // Answered, whatever it says: one command is answered exactly once, so
        // leaving this set would wait for a second reply that the channel would
        // refuse. A reply of another shape naming this ask is a replayer bug and
        // carries no errors; the next `take_error` asks again.
        self.waiting = None;
        if let Reply::DeviceErrors { messages } = reply {
            self.arrived.extend(messages.iter().cloned());
        }
    }
}

/// One [`Device::query_results`](crcbl_hal::Device::query_results) exchange for one query set.
///
/// [`ErrorQueue`]'s shape, and for its reason: nothing here can block on a
/// browser, so the call pumps, hands back whatever has arrived, and encodes an
/// awaited ask when none is outstanding.
#[derive(Debug, Default)]
pub(super) struct QueryReadQueue {
    /// The answer that arrived and has not been handed out, as the range it
    /// covers and the values in it.
    pub(super) arrived: Option<(u32, Vec<u64>)>,
    /// Sequence of the ask whose answer has not arrived, or `None` when none is
    /// out.
    pub(super) waiting: Option<u64>,
}

impl QueryReadQueue {
    /// Take this set's answer out of a drained frame's replies.
    pub(super) fn absorb(&mut self, set: QuerySetHandle, replies: &[(u64, Reply)]) {
        let Some(sequence) = self.waiting else {
            return;
        };
        let Some((_, reply)) = replies.iter().find(|(candidate, _)| *candidate == sequence) else {
            return;
        };
        // Answered, whatever it says — [`ErrorQueue::absorb`]'s rule: one command
        // is answered exactly once, so leaving this set would wait for a second
        // reply the channel would refuse.
        self.waiting = None;
        if let Reply::QueryResults {
            set: answered,
            first_query,
            values,
        } = reply
            && *answered == set
        {
            self.arrived = Some((*first_query, values.clone()));
        }
    }
}

/// What this device remembers about a buffer it created.
///
/// Only the two fields a rule asks about. The usage flags are not here because
/// no rule this device can decide asks about them, and the replayer holds its
/// own copy of the whole descriptor either way.
#[derive(Clone, Copy, Debug)]
pub(super) struct BufferState {
    /// [`BufferDesc::size`](crcbl_hal::BufferDesc::size), as asked for.
    pub(super) size: u64,
    /// [`BufferDesc::memory`](crcbl_hal::BufferDesc::memory), as asked for.
    pub(super) memory: MemoryLocation,
}

/// What this device remembers about an image it created.
///
/// Only the pair [`ImageViewDesc::check`](crcbl_hal::ImageViewDesc::check)
/// asks for. The extent and format are not here because no rule this device can
/// decide asks about them, and the replayer holds the whole descriptor anyway.
#[derive(Clone, Copy, Debug)]
pub(super) struct ImageState {
    /// The image's own format, which [`ImageViewDesc::check`](crcbl_hal::ImageViewDesc::check) holds a view's
    /// against — this seam offers no reinterpretation, and the reason is on
    /// [`ImageViewDesc::format`](crcbl_hal::ImageViewDesc::format).
    pub(super) format: crcbl_hal::Format,
    /// [`ImageDesc::mip_levels`](crcbl_hal::ImageDesc::mip_levels), as asked
    /// for.
    pub(super) mip_levels: u32,
    /// The **array-layer** count, which is not
    /// [`Extent3d::depth_or_layers`](crcbl_hal::Extent3d::depth_or_layers):
    /// that field is a 3D image's *depth*, and such an image has one array
    /// layer however deep it is. See `create_image`, which resolves it.
    pub(super) layers: u32,
}

/// What a live swapchain leaves in this device between calls.
///
/// Both fields exist because the browser answers neither question: WebGPU's
/// acquire is synchronous and reports no size, and `getCurrentTexture` hands
/// back an object the replayer files under an id **this** side minted.
#[derive(Clone, Copy, Debug)]
pub(super) struct SwapchainState {
    /// The format this device last configured the swapchain at, so a view of
    /// the acquired texture can be held to it.
    pub(super) format: crcbl_hal::Format,
    /// The extent this device last configured the swapchain at.
    pub(super) extent: (u32, u32),
    /// The pair the last [`acquire_next_frame`](crcbl_hal::Device::acquire_next_frame)
    /// minted, which the replayer's image and image-view tables are still
    /// holding.
    ///
    /// **The frame's texture expires on its own and its handle does not.** A
    /// canvas texture is invalid once the task that acquired it returns, so
    /// nothing here keeps a GPU allocation alive — but the replayer files it by
    /// index in a `Map` that only a destroy removes from, and this side mints a
    /// fresh index per frame. Left unsaid, a session grows those two tables by
    /// one entry per rendered frame for as long as it runs. Remembering the
    /// pair is what lets the next acquire retire it.
    pub(super) acquired: Option<(ImageHandle, ImageViewHandle)>,
    /// Whether the pair in [`acquired`](Self::acquired) has already been
    /// presented.
    ///
    /// **Separate from the pair because the two have different lifetimes.**
    /// Every other backend takes its acquire slot at the present, which is what
    /// lets it refuse the same frame twice; this one cannot, because the pair
    /// has a second job — the next acquire retires it, and a pair taken at the
    /// present would leave the replayer's image and image-view tables growing
    /// by one entry per frame again. So the pair stays and this flag records
    /// what happened to it.
    pub(super) presented: bool,
}
