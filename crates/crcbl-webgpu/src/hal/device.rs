//! `impl PendingDevice`/`impl Device` — the device request's poll, and the open
//! device.
//!
//! Every method here is one of three kinds, and the kind is the honest thing to
//! know about it:
//!
//! * **Wired** — a [`StreamWriter`](crate::StreamWriter) command exists, so the
//!   call encodes it and returns the caller-allocated handle. Every `create_*`
//!   and `destroy_*` the stream carries, `submit`, the swapchain calls,
//!   `present`, `acquire_next_frame` and readback are here.
//! * **Legitimately refused** — WebGPU cannot do it and never will, so refusing
//!   is correct rather than a gap. `create_mesh_pipeline` (no mesh stage),
//!   `update_bind_group` (a `GPUBindGroup` exposes a label and nothing else, so
//!   there is no mutation to encode), and the timeline half of the semaphore
//!   calls: WebGPU orders submissions implicitly and has no counter anything
//!   could observe.
//! * **Loudly unsupported** — the stream has no command for it *yet*, so a
//!   `Result`-returning method returns [`HalError::Unsupported`] naming the gap
//!   rather than a silent success a caller would mistake for a working device.
//!   The query methods are here; a later slice wires them.
//!
//! Which of the first two a refusal is, is `crcbl_hal::DivergenceKind` —
//! `ApiAbsence` against `Unwritten` — and the parity record carries the same
//! answer for every capability this backend declines.
//!
//! The first two kinds return the **same variant**, and deliberately: a caller
//! does the same thing with either, and the sentence in `what` is what says
//! which. What none of them is any longer is a silent `Ok` — `create_semaphore`,
//! `semaphore_value` and `wait_semaphores` used to succeed while doing nothing,
//! which is the one shape a caller cannot detect at all.
//!
//! A wired method may still refuse a descriptor the stream cannot carry — see
//! the `super::bounds` module for which fields are measured, and why the refusal
//! is a [`HalError`] rather than the writer's assert.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crcbl_hal::{
    AcquiredFrame, BackendKind, BindGroupDesc, BindGroupEntry, BindGroupHandle,
    BindGroupLayoutDesc, BindGroupLayoutHandle, BindingKind, BindingResource, BufferDesc,
    BufferHandle, Capability, CommandBufferHandle, CommandEncoder, CommandEncoderDesc,
    ComputePipelineDesc, ComputePipelineHandle, Device, DeviceCaps, DeviceRequestState,
    DisplayTiming, Features, GraphicsPipelineDesc, GraphicsPipelineHandle, HalError, ImageDesc,
    ImageHandle, ImageType, ImageViewDesc, ImageViewHandle, MemoryLocation, MeshPipelineDesc,
    NO_OCCLUSION_QUERY_VERB, PendingDevice, PipelineLayoutDesc, PipelineLayoutHandle, PresentInfo,
    QueryKind, QuerySetDesc, QuerySetHandle, QueueHandle, QueueKind, ReadbackDesc, ReadbackHandle,
    ReadbackState, SamplerDesc, SamplerHandle, SemaphoreDesc, SemaphoreHandle, SemaphoreKind,
    SemaphoreWait, ShaderModuleDesc, ShaderModuleHandle, ShaderSources, SubmitInfo, Support,
    SurfaceError, SwapchainDesc, SwapchainHandle,
};

use crate::device::DeviceProbe;
use crate::reply::Reply;

use super::channel::{HandlePool, SharedChannel, refused_replies};
use super::encoder::{NO_COUNT_BUFFER_DRAW, NO_MESH_STAGE, WebGpuCommandEncoder};
use super::instance::SurfaceTable;

// ── WebGpuPendingDevice ────────────────────────────────────────────────────

/// A device request in flight: the [`DeviceProbe`] plus what building the
/// [`WebGpuDevice`] needs once it settles.
///
/// The polled half the seam was shaped for — `requestDevice` resolves on a later
/// turn of the browser's event loop and the main thread cannot block on it, so
/// [`poll`](PendingDevice::poll) drains the channel, absorbs into the probe, and
/// hands over the device the frame the answer lands.
#[derive(Debug)]
pub struct WebGpuPendingDevice {
    channel: SharedChannel,
    pool: HandlePool,
    probe: DeviceProbe,
    /// The instance's surfaces, handed to the device it opens.
    surfaces: Arc<SurfaceTable>,
    /// `true` once the device has been handed over, so a second poll is the
    /// caller bug it is rather than a second device.
    done: bool,
}

impl WebGpuPendingDevice {
    pub(crate) fn new(
        channel: SharedChannel,
        probe: DeviceProbe,
        pool: HandlePool,
        surfaces: Arc<SurfaceTable>,
    ) -> Self {
        Self {
            channel,
            pool,
            probe,
            surfaces,
            done: false,
        }
    }

    /// The sequence the request is waiting on, or `None` once it has settled —
    /// what a test feeds the [`Reply::Device`] against.
    #[must_use]
    pub fn sequence(&self) -> Option<u64> {
        self.probe.sequence()
    }
}

impl PendingDevice for WebGpuPendingDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::WebGpu
    }

    fn poll(&mut self) -> Result<DeviceRequestState, HalError> {
        if self.done {
            return Err(HalError::InvalidDescriptor(
                "this WebGPU device request already produced its device".to_string(),
            ));
        }
        // A refused buffer is the open future's arm: the device's answer may
        // have been in it, and a request left `Pending` would wait for ever.
        match self.channel.with(crate::web::StreamChannel::drain_replies) {
            Some(Ok(replies)) => {
                self.probe.absorb(&replies);
            }
            Some(Err(error)) => return Err(HalError::Backend(refused_replies(&error))),
            None => {}
        }
        match &self.probe {
            DeviceProbe::Opened { caps } => {
                let device = WebGpuDevice::new(
                    self.channel.clone(),
                    *caps,
                    self.pool.clone(),
                    self.surfaces.clone(),
                );
                self.done = true;
                Ok(DeviceRequestState::Ready(Box::new(device)))
            }
            DeviceProbe::Failed {
                reason,
                unsupported,
            } => {
                if unsupported.is_empty() {
                    Err(HalError::DeviceLost(format!(
                        "WebGPU device request failed: {reason}"
                    )))
                } else {
                    Err(HalError::UnsupportedFeatures {
                        missing: *unsupported,
                    })
                }
            }
            DeviceProbe::Unasked => Err(HalError::DeviceLost(
                "the WebGPU device request was never encoded".to_string(),
            )),
            DeviceProbe::Waiting { .. } => Ok(DeviceRequestState::Pending),
        }
    }
}

// ── readback tracking ──────────────────────────────────────────────────────

/// Where one readback has got to, polled across frames the way the browser
/// gate's readback probe is: the request is on the stream, then each poll asks
/// again until `mapAsync` resolves.
#[derive(Debug)]
enum ReadbackTracker {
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
    /// [`destroy_readback`](Device::destroy_readback) drops it — which is what
    /// `poll_readback`'s "polling again after `Ready` yields the same bytes"
    /// looks like on this side of the answer.
    Failed(String),
}

impl ReadbackTracker {
    /// Take this readback's answer out of a drained frame's replies.
    fn absorb(&mut self, replies: &[(u64, Reply)]) {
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
struct ErrorQueue {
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
    arrived: VecDeque<String>,
    /// Sequence of the ask whose answer has not arrived, or `None` when none is
    /// out.
    waiting: Option<u64>,
}

impl ErrorQueue {
    /// Take this device's errors out of a drained frame's replies.
    fn absorb(&mut self, replies: &[(u64, Reply)]) {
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

/// Why a [`QueryKind::Timestamp`] set is refused on a device that has no
/// `'timestamp-query'`, shared by [`WebGpuDevice::create_query_set`]'s refusal
/// and the device's declaration so the two cannot drift.
///
/// **The refusal is load-bearing rather than descriptive.** `crcbl-render`'s
/// `PassTimers::new` gates on the device reporting
/// [`Features::TIMESTAMP_QUERY`] and then creates a set; a set handed out
/// without the feature would put `timestampWrites` into every frame of every
/// demo, and the browser would refuse each pass. Gating both on the same flag is
/// what makes "the timers are off" and "the set cannot be created" one answer.
pub(super) const NO_TIMESTAMP_FEATURE: &str = "a GPUQuerySet of type 'timestamp' needs the browser's 'timestamp-query' feature, and this \
     device opened without it";

/// WebGPU's answer for [`Capability::PipelineStatisticsQuery`], shared for
/// [`NO_TIMESTAMP_FEATURE`]'s reason.
pub(super) const NO_STATISTICS_SET: &str = "GPUQueryType is exactly 'occlusion' and 'timestamp', so there is no pipeline-statistics query \
     set for WebGPU to create";

/// One [`Device::query_results`] exchange for one query set.
///
/// [`ErrorQueue`]'s shape, and for its reason: nothing here can block on a
/// browser, so the call pumps, hands back whatever has arrived, and encodes an
/// awaited ask when none is outstanding.
#[derive(Debug, Default)]
struct QueryReadQueue {
    /// The answer that arrived and has not been handed out, as the range it
    /// covers and the values in it.
    arrived: Option<(u32, Vec<u64>)>,
    /// Sequence of the ask whose answer has not arrived, or `None` when none is
    /// out.
    waiting: Option<u64>,
}

impl QueryReadQueue {
    /// Take this set's answer out of a drained frame's replies.
    fn absorb(&mut self, set: QuerySetHandle, replies: &[(u64, Reply)]) {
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

// ── WebGpuDevice ───────────────────────────────────────────────────────────

/// An open device: encodes resource, pass and submission commands onto the
/// shared stream, and reads the answers that come back.
#[derive(Debug)]
pub struct WebGpuDevice {
    channel: SharedChannel,
    caps: DeviceCaps,
    graphics_queue: QueueHandle,
    pool: HandlePool,
    /// Readbacks in flight, keyed by handle bits. Guarded so the device stays
    /// `Send + Sync` on native, where the seam demands it.
    readbacks: Mutex<HashMap<u64, ReadbackTracker>>,
    /// How many queries each live query set holds, keyed by handle bits.
    ///
    /// The seam documents [`HalError::InvalidDescriptor`] for a
    /// [`query_results`](Device::query_results) range that exceeds the set, and
    /// that is decidable here rather than a frame away: the browser is not
    /// needed to know how big a set this device asked for. The kind is not
    /// stored beside the count because nothing here asks it: both kinds this
    /// backend creates read back as one `u64` per query.
    query_sets: Mutex<HashMap<u64, u32>>,
    /// One [`QueryReadQueue`] per set a read has been asked of, keyed by handle
    /// bits.
    query_reads: Mutex<HashMap<u64, QueryReadQueue>>,
    /// The out-of-band errors the browser has reported, and the ask in flight
    /// for more. Guarded for [`readbacks`](Self::readbacks)'s reason.
    errors: Mutex<ErrorQueue>,
    /// What this device remembers about each live swapchain, keyed by handle
    /// bits. See [`SwapchainState`].
    swapchains: Mutex<HashMap<u64, SwapchainState>>,
    /// What each surface of the instance that opened this device accepts, so
    /// a swapchain descriptor is held to it — see [`SurfaceTable`].
    surfaces: Arc<SurfaceTable>,
    /// The size and memory location of each live buffer, keyed by handle bits.
    ///
    /// Exactly [`query_sets`](Self::query_sets)' reason, for exactly its class
    /// of question: the browser is not needed to know how big a buffer this
    /// device asked for, or where it asked for it to live. Three seam rules are
    /// decidable from those two and nothing else — a write or readback past the
    /// end, a binding range against the slot's ceiling, and a writable storage
    /// binding of host-visible memory.
    buffers: Mutex<HashMap<u64, BufferState>>,
    /// The mip and array-layer counts of each live image, keyed by handle bits.
    ///
    /// [`buffers`](Self::buffers)' reason for exactly one more rule: the
    /// browser is not needed to know what shape of image this device asked
    /// for, and the seam's subresource rule —
    /// [`ImageViewDesc::check`](crcbl_hal::ImageViewDesc::check) — is decidable
    /// from those two numbers and nothing else. Without them
    /// `create_image_view` encoded whatever range it was handed, so a view of
    /// mips the image never had was refused on `crcbl-mtl` and `crcbl-dx12` and
    /// served here.
    images: Mutex<HashMap<u64, ImageState>>,
    /// The kind of each binding in each live bind group layout, keyed by the
    /// layout's handle bits.
    ///
    /// The other half of the two binding rules: their ceilings and their
    /// memory requirement both turn on whether the *slot* is a uniform buffer,
    /// a read-only storage buffer or a writable one, and that is stated in the
    /// layout rather than in the bind group. Only the buffer kinds are kept —
    /// an image or sampler binding has no rule here to answer, so filing it
    /// would be state nothing reads.
    layouts: Mutex<HashMap<u64, Vec<(u32, BindingKind)>>>,
}

/// What this device remembers about a buffer it created.
///
/// Only the two fields a rule asks about. The usage flags are not here because
/// no rule this device can decide asks about them, and the replayer holds its
/// own copy of the whole descriptor either way.
#[derive(Clone, Copy, Debug)]
struct BufferState {
    /// [`BufferDesc::size`](crcbl_hal::BufferDesc::size), as asked for.
    size: u64,
    /// [`BufferDesc::memory`](crcbl_hal::BufferDesc::memory), as asked for.
    memory: MemoryLocation,
}

/// What this device remembers about an image it created.
///
/// Only the pair [`ImageViewDesc::check`](crcbl_hal::ImageViewDesc::check)
/// asks for. The extent and format are not here because no rule this device can
/// decide asks about them, and the replayer holds the whole descriptor anyway.
#[derive(Clone, Copy, Debug)]
struct ImageState {
    /// The image's own format, which [`ImageViewDesc::check`] holds a view's
    /// against — this seam offers no reinterpretation, and the reason is on
    /// [`ImageViewDesc::format`](crcbl_hal::ImageViewDesc::format).
    format: crcbl_hal::Format,
    /// [`ImageDesc::mip_levels`](crcbl_hal::ImageDesc::mip_levels), as asked
    /// for.
    mip_levels: u32,
    /// The **array-layer** count, which is not
    /// [`Extent3d::depth_or_layers`](crcbl_hal::Extent3d::depth_or_layers):
    /// that field is a 3D image's *depth*, and such an image has one array
    /// layer however deep it is. See `create_image`, which resolves it.
    layers: u32,
}

/// What a live swapchain leaves in this device between calls.
///
/// Both fields exist because the browser answers neither question: WebGPU's
/// acquire is synchronous and reports no size, and `getCurrentTexture` hands
/// back an object the replayer files under an id **this** side minted.
#[derive(Clone, Copy, Debug)]
struct SwapchainState {
    /// The format this device last configured the swapchain at, so a view of
    /// the acquired texture can be held to it.
    format: crcbl_hal::Format,
    /// The extent this device last configured the swapchain at.
    extent: (u32, u32),
    /// The pair the last [`acquire_next_frame`](Device::acquire_next_frame)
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
    acquired: Option<(ImageHandle, ImageViewHandle)>,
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
    presented: bool,
}

impl WebGpuDevice {
    /// Assemble an open device. Called by [`WebGpuPendingDevice::poll`] with the
    /// caps the browser reported for *that device*, and by tests.
    pub(crate) fn new(
        channel: SharedChannel,
        caps: DeviceCaps,
        pool: HandlePool,
        surfaces: Arc<SurfaceTable>,
    ) -> Self {
        let graphics_queue: QueueHandle = pool.alloc();
        Self {
            channel,
            caps,
            graphics_queue,
            pool,
            readbacks: Mutex::new(HashMap::new()),
            query_sets: Mutex::new(HashMap::new()),
            query_reads: Mutex::new(HashMap::new()),
            errors: Mutex::new(ErrorQueue::default()),
            swapchains: Mutex::new(HashMap::new()),
            surfaces,
            buffers: Mutex::new(HashMap::new()),
            images: Mutex::new(HashMap::new()),
            layouts: Mutex::new(HashMap::new()),
        }
    }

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
    fn check_swapchain_caps(&self, desc: &SwapchainDesc<'_>) -> Result<(), SurfaceError> {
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
    fn check_buffer_bindings(&self, desc: &BindGroupDesc<'_>) -> Result<(), HalError> {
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
    fn check_buffer_range(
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

    /// A clone of the channel this device encodes through, for inspecting the
    /// stream and feeding replies in a test.
    #[must_use]
    pub fn channel(&self) -> SharedChannel {
        self.channel.clone()
    }

    /// Drain the reply buffer once and dispatch it to every readback in flight.
    ///
    /// **Only one place may drain per frame**, or a reply one tracker needed is
    /// taken by another and its command waits for ever — so every poll-shaped
    /// method comes through here, and a second call in the same frame drains an
    /// empty buffer and changes nothing. A borrowed inbox is left for the next
    /// frame.
    ///
    /// **Every waiter is offered every reply**, for the same reason: the buffer
    /// is drained once, so a reply this frame carried for the error queue is
    /// gone by the time [`take_error`](Device::take_error) next runs unless it is
    /// dispatched here. Each waiter picks out the sequence it is waiting on and
    /// ignores the rest.
    ///
    /// **A refused buffer goes on the error queue**, because it belongs to no
    /// one caller: the answers that went with it may have been any waiter's,
    /// and whichever poll-shaped method drained it answers for its own. Queued,
    /// it is what the next [`take_error`](Device::take_error) hands out — and
    /// `crcbl::engine`'s `GpuContext::acquire` asks that every frame and stops
    /// recording on an answer. The waiters whose answers it carried are not
    /// re-asked: a refusal is a bug in one half of the format, not a condition
    /// to recover from.
    fn pump(&self) {
        let replies = match self.channel.with(crate::web::StreamChannel::drain_replies) {
            Some(Ok(replies)) => replies,
            Some(Err(error)) => {
                self.errors
                    .lock()
                    .expect("the device error queue was poisoned")
                    .arrived
                    .push_back(refused_replies(&error));
                return;
            }
            None => return,
        };
        if replies.is_empty() {
            return;
        }
        let mut readbacks = self
            .readbacks
            .lock()
            .expect("the readback map was poisoned");
        for tracker in readbacks.values_mut() {
            tracker.absorb(&replies);
        }
        drop(readbacks);
        let mut reads = self
            .query_reads
            .lock()
            .expect("the query-read map was poisoned");
        for (bits, queue) in reads.iter_mut() {
            let Some(set) = QuerySetHandle::from_bits(*bits) else {
                continue;
            };
            queue.absorb(set, &replies);
        }
        drop(reads);
        self.errors
            .lock()
            .expect("the device error queue was poisoned")
            .absorb(&replies);
    }
}

impl Drop for WebGpuDevice {
    /// Keeps the command stream alive until the shim has read it.
    ///
    /// **A run's last commands are its teardown, and this is the drop that
    /// would lose them.** `GpuContext::destroy` destroys the swapchain, the
    /// surface and everything the game built, all of it encoded into the
    /// channel — and then drops the device, which on the web holds the last
    /// `Rc` on that channel. The buffer went with it one call before the page's
    /// next drain, so the replayer never heard that any of it went away and
    /// went on holding every object the run had created: measured in a browser
    /// as 60 objects still filed after breakout's own stop button, with the
    /// replayed-command count unmoved across the shutdown.
    ///
    /// [`crate::web::retain`] parks a handle the shim's next
    /// `stream_release` lets go of. Off the web it does nothing, there being no
    /// shim to drain anything.
    fn drop(&mut self) {
        self.channel.retain_for_drain();
    }
}

impl Device for WebGpuDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::WebGpu
    }

    fn caps(&self) -> DeviceCaps {
        self.caps
    }

    /// What this backend does with each seam behaviour.
    ///
    /// **The answer is about behaviour, not about return codes**, and on this
    /// backend the two come apart more than anywhere else: a command crosses the
    /// stream and the browser executes it a turn later, so a method can return
    /// `Ok` here and be refused there.
    /// [`MeshShading`](Capability::MeshShading) is the shape — the HAL call
    /// [`draw_mesh_tasks`](crcbl_hal::CommandEncoder::draw_mesh_tasks) returns
    /// `()`, and no command in the stream carries it, so what a caller sees is
    /// [`finish`](crcbl_hal::CommandEncoder::finish) refusing the whole command
    /// buffer. This method reports the behaviour.
    ///
    /// The semaphores used to be the clearest case and are no longer one:
    /// [`create_semaphore`](Self::create_semaphore) handed out a handle whose
    /// [`semaphore_value`](Self::semaphore_value) answered `0` for ever, so a
    /// caller watching a counter advance never saw one whatever the `Result`
    /// said. Those three now refuse, so the declarations below and the return
    /// codes agree — a declaration is what a caller *reads*, and it was never
    /// going to stop one that did not.
    ///
    /// A consequence worth stating: several refusals below are *declarations*
    /// this crate cannot demonstrate, because the seam suite is a native binary
    /// and this backend runs in a browser. The browser gate is what holds them
    /// to it.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such.
    #[deny(clippy::wildcard_enum_match_arm)]
    fn supports(&self, capability: Capability) -> Support {
        let has = self.caps.features;
        let gated = |feature: Features, why: &'static str| -> Support {
            Support::granted(has, feature, why)
        };
        const NO_MESH: &str = NO_MESH_STAGE;
        // One sentence for the three, because they are one obstacle: there is no
        // semaphore object, so there is nothing to signal, read or wait on.
        const NO_TIMELINE: &str = "WebGPU has no semaphores. It orders submissions implicitly and its only completion \
             signal, GPUQueue.onSubmittedWorkDone(), resolves for everything submitted so far and \
             carries no value — so nothing here could advance a counter, and create_semaphore, \
             semaphore_value and wait_semaphores all refuse rather than succeed while doing \
             nothing";

        match capability {
            Capability::BufferFillZero => Support::Yes,
            Capability::ImageToImageCopy => Support::Yes,
            // The replayer's `DEPTH_STENCIL_COPY` table carries the WebGPU
            // specification's depth-stencil rows, so a copy naming
            // `ImageAspect::DEPTH` reaches `copyTextureToBuffer` with the
            // plane's own bytes-per-texel and the `'depth-only'` aspect on the
            // texture side. What that table also carries is WebGPU's own
            // narrowing, which this `Yes` does not claim away: the depth plane
            // of `D32Float`, `D32FloatS8Uint` and `D16Unorm` copies OUT to a
            // buffer, only `D16Unorm`'s copies back IN, and
            // `D24UnormS8Uint`'s copies neither way because `depth24plus` has
            // no defined memory layout at all. Each combination WebGPU forbids
            // is refused by name on the device error queue rather than
            // recorded, and `Capability::DepthImageCopy` says which of them
            // this backend answers for.
            Capability::DepthImageCopy => Support::Yes,
            Capability::MsaaResolveAttachment => Support::Yes,
            // `GPURenderPassEncoder.setStencilReference(reference)` is core
            // WebGPU with an initial value of 0, and the stream carries a
            // `SetStencilReference` tag for it. The browser gate's stencil group
            // is what holds this `Yes` to a value rather than to a survived call:
            // it clears a stencil plane to a known value, compares `Equal`
            // against a pipeline reference that never matches, and reads back
            // which of two draws survived.
            Capability::StencilReference => Support::Yes,
            Capability::DrawIndirectCount => Support::No(NO_COUNT_BUFFER_DRAW),
            // **An API with no stride parameter, and a backend that honours a
            // stride anyway.** `GPURenderPassEncoder.drawIndirect(buffer,
            // offset)` really does read one tightly packed structure, which is
            // what this arm used to refuse over; but a HAL indirect draw does
            // not become one of those calls, it becomes `draw_count` of them.
            // `stride` crosses the stream beside the count — `crate::writer`
            // writes it, `crate::reader` reads it back — and
            // `web/engine/gpu-replay.js` unrolls the draw at `offset + i *
            // stride`, so where the `i`th structure is read from is exactly
            // where the caller put it, padded or tight. The indexed sibling does
            // the same thing with the same expression.
            //
            // The browser gate's indirect group is what holds this `Yes` to a
            // value rather than to a survived call: `crate::probe` fills
            // `PROBE_INDIRECT_ARGS_BYTES` so that the structure at offset 0 and
            // the decoy a tightly packed walk would land on both draw nothing,
            // and only the structure at `PROBE_INDIRECT_STRIDE` draws the
            // triangle — so the whole target comes back the draw colour when the
            // stride was honoured and the clear when it was not.
            //
            // What this does not claim away is the alignment every backend
            // wants: `indirectOffset` must be a multiple of 4, so `offset + i *
            // stride` is one only for a stride that is one. That is
            // `Capability::IndirectArgumentPaddedStride`'s own rule rather than
            // a narrowing here — Vulkan asks for the same multiple of 4 — and
            // nothing on this side rounds or refuses a stride that breaks it;
            // the browser names it on the device error queue.
            Capability::IndirectArgumentPaddedStride => Support::Yes,
            Capability::MeshShading | Capability::TaskShaderStage => Support::No(NO_MESH),
            // The sentence `crcbl_hal::DIVERGENCES` carries for this pair, so
            // the declaration and the parity record cannot drift apart — they
            // had, and the constant is what settles it.
            Capability::UpdateBindGroup => Support::No(crcbl_hal::WEBGPU_BIND_GROUPS_ARE_IMMUTABLE),
            Capability::PushConstants => Support::No(
                "WebGPU has no push constants; the substitute is a dynamic-offset uniform buffer, \
                 which the seam already carries as bind-group dynamic offsets",
            ),
            Capability::BindlessDescriptorArray => {
                Support::No("WebGPU has no binding arrays at all")
            }
            // `GPUStorageTextureBindingLayout` requires a texel format and a
            // view dimension at layout creation, and this used to be a `No`
            // because `BindingKind::StorageImage` carried neither. The gap was
            // the seam's own descriptor rather than WebGPU's: the variant now
            // names both, `crate::StreamWriter` puts them on the wire after
            // `read_only`, and `web/engine/gpu-replay.js` builds the
            // `storageTexture` member out of them.
            //
            // **And this claims exactly what the capability defines**, which is
            // "a `BindingKind::StorageImage` entry in a bind group layout" — the
            // layout, not a shader that writes through it. The narrower claim is
            // the honest one on this backend for the same reason it is on the
            // others: nothing the seam records decides what a WGSL module
            // declares.
            //
            // A format WebGPU does not allow as a storage texture — every sRGB,
            // depth and block-compressed one — is refused by name at layout
            // creation on the far side rather than becoming a browser validation
            // error against a handle that already exists, which is
            // `webgpuTextureFormatFor`'s rule applied to a second member.
            Capability::StorageImageBinding => Support::Yes,
            Capability::PolygonModeLine => {
                Support::No("WebGPU has no core expression for a wireframe fill mode")
            }
            Capability::DepthClamp => gated(
                Features::DEPTH_CLAMP,
                "this device reports no DEPTH_CLAMP; WebGPU's depth-clip-control unclips rather \
                 than clamps",
            ),
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this device reports no SAMPLER_ANISOTROPY",
            ),
            // **A device question, not a constant.** `'timestamp-query'` is a
            // real `GPUFeatureName` and a browser may not have it, so this is
            // the flag the device actually opened with — the same gate
            // `create_query_set` applies, so a `Yes` here and a set that would
            // be refused cannot both happen. What the `Yes` claims is the whole
            // of the capability: a `GPUQuerySet` of type `'timestamp'`, the two
            // queries a pass names through
            // `GPURenderPassDescriptor.timestampWrites`, and `query_results`
            // reading them back. Probe group AF is what holds it to a value —
            // the native seam suite is a native binary and cannot open this
            // backend.
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this device reports no TIMESTAMP_QUERY, so the browser has no 'timestamp-query' \
                 feature and no GPUQuerySet of that type could be created",
            ),
            // **The comment that used to sit here made the case for refusing
            // it, and now it is refused.** `'occlusion'` needs no
            // `GPUFeatureName` and every device this backend opens would serve
            // one — but `crcbl_hal::CommandEncoder` has no begin/end query verb,
            // so nothing a caller records through this seam could ever write
            // into the set, and every other backend answers this the same way
            // for the same reason. `create_query_set` refuses it with this
            // sentence. Probe group AE still runs: what it now witnesses is that
            // the browser and the replayer serve the whole spine, so the verb is
            // the only missing piece — which is why the divergence row is
            // `Unwritten` rather than an `ApiAbsence`.
            Capability::OcclusionQuery => Support::No(NO_OCCLUSION_QUERY_VERB),
            Capability::PipelineStatisticsQuery => Support::No(NO_STATISTICS_SET),
            // No member of the API reads the GPU's clock; see the
            // `DIVERGENCES` row.
            Capability::GpuClock => Support::No(crcbl_hal::NO_GPU_CLOCK),
            // WebGPU has no semaphore of any kind. It orders submissions
            // implicitly — one queue, executed in order, hazards tracked by the
            // browser — and its only completion signal is
            // `GPUQueue.onSubmittedWorkDone()`, which resolves for everything
            // submitted so far and carries no value. So there is no counter to
            // advance, none to read, nothing for a CPU wait to block on and
            // nothing for a CPU signal to move; `create_semaphore` refuses the
            // timeline kind and the other three follow from that.
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal
            | Capability::TimelineWaitBeforeSignal => Support::No(NO_TIMELINE),
            // The one that stays. `crcbl_hal::sync` requires every device to
            // hand out a binary semaphore because WSI acquire is where they come
            // from — and `acquire_next_frame` here answers `None` for both, so
            // nothing observes it. A handle is the honest answer: it is created
            // and destroyed, and no claim about a value is made about it.
            Capability::BinarySemaphore => Support::Yes,
        }
    }

    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        // WebGPU has one implicit queue, so only `Graphics` — which always
        // exists on the seam — is answered; async compute and transfer are
        // features this device does not report.
        match kind {
            QueueKind::Graphics => Some(self.graphics_queue),
            QueueKind::Compute | QueueKind::Transfer => None,
        }
    }

    fn take_error(&self) -> Option<String> {
        // The browser's out-of-band errors, one per call, exactly as the seam
        // asks: a failure surfaces on the JS side long after the command that
        // caused it returned — through the error scope the replayer wraps each
        // flush in, or through `uncapturederror` for anything that fires with no
        // flush open — the replayer queues what it hears, and a `TakeError` on
        // the stream is what brings the queue across.
        //
        // **A frame late, and that is the seam's shape rather than a shortfall.**
        // Nothing here can block on a browser, so the answer to this frame's ask
        // lands in the next one — which is why `Gpu::acquire` calls this at the
        // top of a frame and refuses to record another when it answers `Some`.
        // The first frame after a failure therefore still records; the second
        // stops. That is what the stub could not do at all.
        self.pump();
        let mut errors = self
            .errors
            .lock()
            .expect("the device error queue was poisoned");
        if let Some(message) = errors.arrived.pop_front() {
            return Some(message);
        }
        // Nothing left, so ask for more — but only with nothing already out, and
        // only *after* the queue is empty: a reply carries the replayer's whole
        // queue, so asking again while holding messages would re-ask for what is
        // already here. A channel that cannot take the command (its buffers are
        // borrowed, or `MAX_WAITING_REPLIES` are already waiting) leaves
        // `waiting` as it was, so the next call tries again rather than waiting
        // for an answer to a command that was never encoded.
        if errors.waiting.is_none() {
            errors.waiting = self
                .channel
                .with(|channel| channel.encode_awaited(crate::StreamWriter::take_error));
        }
        None
    }

    // --- resources ---

    /// Refuses a zero-size buffer, which is the seam's rule rather than
    /// WebGPU's.
    ///
    /// `BufferDesc::size` is documented "must be non-zero" and the null, Vulkan,
    /// Metal and D3D12 backends all answer
    /// [`HalError::InvalidDescriptor`]
    /// for it. This backend answered `Ok` and encoded the command, so the one
    /// rule the seam states about this field held on four implementations and
    /// not on the fifth. Nothing downstream would have caught it either: the
    /// stream refuses malformed streams, not invalid descriptors, and a
    /// zero-size `GPUBuffer` is something a browser will make.
    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "BufferDesc::size must be non-zero".to_string(),
            ));
        }
        let handle: BufferHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_buffer(handle, desc)));
        self.buffers
            .lock()
            .expect("the buffer map was poisoned")
            .insert(
                handle.to_bits(),
                BufferState {
                    size: desc.size,
                    memory: desc.memory,
                },
            );
        Ok(handle)
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_buffer(buffer)));
        self.buffers
            .lock()
            .expect("the buffer map was poisoned")
            .remove(&buffer.to_bits());
    }

    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
        // Wired: the upload becomes `queue.writeBuffer(buffer, offset, data)` on
        // the replayer. The bytes cross as however many `WriteBuffer` commands
        // at increasing offsets the stream's field cap needs, so an upload of
        // any size goes over — see `StreamWriter::write_buffer`.
        //
        // The one thing refused here is an upload whose end address does not fit
        // a `u64`. That is the chunk arithmetic's precondition, and a caller bug
        // rather than a limit of the stream, so it comes back as an error the
        // caller can report instead of the writer's assert — which on wasm would
        // take the whole module down.
        if offset.checked_add(data.len() as u64).is_none() {
            return Err(HalError::InvalidDescriptor(format!(
                "a {} byte upload at offset {offset} runs past the end of the u64 address space",
                data.len()
            )));
        }
        // …and the range against the buffer itself, which this device knows
        // because it recorded what it asked for. `queue.writeBuffer` past the
        // end is a WebGPU validation error, so the refusal did arrive — a frame
        // later, in the browser's words, through `take_error`.
        self.check_buffer_range("Device::write_buffer", buffer, offset, data.len() as u64)?;
        self.channel
            .with(|channel| channel.encode(|stream| stream.write_buffer(buffer, offset, data)));
        Ok(())
    }

    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
        self.check_buffer_range("ReadbackDesc", desc.buffer, desc.offset, desc.size)?;
        let handle: ReadbackHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.request_readback(handle, desc)));
        self.readbacks
            .lock()
            .expect("the readback map was poisoned")
            .insert(handle.to_bits(), ReadbackTracker::Requested);
        Ok(handle)
    }

    fn poll_readback(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        // Drain first, so a reply committed since the last poll has updated this
        // tracker before we read it.
        self.pump();
        let mut readbacks = self
            .readbacks
            .lock()
            .expect("the readback map was poisoned");
        let tracker = readbacks
            .get_mut(&readback.to_bits())
            .ok_or_else(|| HalError::invalid_handle("readback", readback))?;
        match tracker {
            ReadbackTracker::Ready(bytes) => {
                if bytes.len() != out.len() {
                    return Err(HalError::InvalidDescriptor(format!(
                        "readback is {} bytes but `out` is {}",
                        bytes.len(),
                        out.len()
                    )));
                }
                out.copy_from_slice(bytes);
                Ok(ReadbackState::Ready)
            }
            // The map settled the wrong way. `ReadbackState` has no third
            // variant — `crcbl_hal::readback` says why: a `Failed` state would
            // drop the reason, which for a device lost or a map rejected is the
            // only useful part — so this is the `Err` arm `poll_readback`'s own
            // docs name, and it is what keeps a caller from polling for ever.
            ReadbackTracker::Failed(reason) => Err(HalError::DeviceLost(format!(
                "WebGPU readback failed: {reason}"
            ))),
            // A poll is already out; do not issue a second for the same sequence.
            ReadbackTracker::Waiting(_) => Ok(ReadbackState::Pending),
            // Nothing outstanding: ask again, and remember the sequence so the
            // next pump can settle it.
            ReadbackTracker::Requested | ReadbackTracker::Pending => {
                if let Some(sequence) = self
                    .channel
                    .with(|channel| channel.encode_awaited(|stream| stream.poll_readback(readback)))
                {
                    *tracker = ReadbackTracker::Waiting(sequence);
                }
                Ok(ReadbackState::Pending)
            }
        }
    }

    fn destroy_readback(&self, readback: ReadbackHandle) {
        // Quiet even when the map is still out, which is the case
        // `crcbl-render`'s culling-statistics ring is in every frame: the
        // replayer's `unmap` cancels a `mapAsync` in flight, WebGPU
        // acknowledges that by rejecting the promise with an `AbortError`, and
        // the replayer marks the request abandoned first so the rejection is
        // not filed as a device error. Before it did, releasing an outstanding
        // readback surfaced through `take_error` and stopped the frame loop.
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_readback(readback)));
        self.readbacks
            .lock()
            .expect("the readback map was poisoned")
            .remove(&readback.to_bits());
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        // The seam's own image rules, which this backend ran none of. The
        // replayer cannot stand in for them: `createTexture` throws, and what
        // comes back is the browser's sentence about a texture, one frame late
        // through `take_error`, rather than the seam's about a descriptor.
        desc.check(&self.caps.limits)?;
        let handle: ImageHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_image(handle, desc)));
        self.images
            .lock()
            .expect("the image map was poisoned")
            .insert(
                handle.to_bits(),
                ImageState {
                    format: desc.format,
                    mip_levels: desc.mip_levels,
                    // `depth_or_layers` is the *depth* of a 3D image and the
                    // array-layer count of every other type, so a volume has
                    // one array layer however deep it is. Filing the raw field
                    // would make a 64-deep volume look 64 layers deep, and
                    // every view past its first layer would be served.
                    layers: if desc.image_type == ImageType::D3 {
                        1
                    } else {
                        desc.extent.depth_or_layers
                    },
                },
            );
        Ok(handle)
    }

    fn destroy_image(&self, image: ImageHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_image(image)));
        self.images
            .lock()
            .expect("the image map was poisoned")
            .remove(&image.to_bits());
    }

    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        // The seam's subresource rule, which this device could not ask before:
        // it tracked no images at all, so the range was encoded exactly as
        // handed over. WebGPU does refuse an out-of-range
        // `createView` — but a frame later, in the browser's words about a
        // texture, through `take_error`, rather than as this call's answer.
        let state = self
            .images
            .lock()
            .expect("the image map was poisoned")
            .get(&desc.image.to_bits())
            .copied()
            .ok_or_else(|| HalError::invalid_handle("image", desc.image))?;
        desc.check(state.format, state.mip_levels, state.layers)?;
        let handle: ImageViewHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_image_view(handle, desc)));
        Ok(handle)
    }

    fn destroy_image_view(&self, view: ImageViewHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_image_view(view)));
    }

    /// Enforces the seam's anisotropy **floor**, and deliberately not its
    /// ceiling.
    ///
    /// [`SamplerDesc::check_anisotropy_floor`] is device-independent — one is
    /// the value that disables anisotropy and nothing under it means anything
    /// — so it is as true here as anywhere, and it is a rule this backend ran
    /// none of: a `0.5` or a `NAN` was allocated a handle and encoded, and the
    /// browser's `createSampler` throws about a sampler a frame later through
    /// `take_error` rather than the seam refusing a descriptor.
    ///
    /// [`SamplerDesc::check_anisotropy_ceiling`] is **not** called, and the
    /// omission is the decision rather than an oversight. WebGPU exposes no
    /// query for a device's maximum anisotropy, so `halLimitsFor` in
    /// `web/engine/gpu-replay.js` reports `max_sampler_anisotropy: 1` to mean
    /// "no ceiling this backend can guarantee" — not "more than one is
    /// refused". Running the seam's ceiling against that number would refuse
    /// every anisotropy above one and make anisotropic filtering permanently
    /// unreachable on this backend; `webgpuMaxAnisotropyFor` passes the ask to
    /// `createSampler` and lets the device clamp instead.
    /// `docs/notes/browser.md`, under "Anisotropy: the limit says one, the
    /// replayer passes more through", records that refusal as considered and
    /// declined.
    ///
    /// So an anisotropy above the reported limit is accepted here and what the
    /// device does with it is the device's answer. Nothing in this backend
    /// checks it against a maximum, because there is no maximum to check it
    /// against.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] for an anisotropy below `1.0`, a NaN
    /// included.
    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        desc.check_anisotropy_floor()?;
        let handle: SamplerHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_sampler(handle, desc)));
        Ok(handle)
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_sampler(sampler)));
    }

    // --- shaders and pipelines ---

    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        // WebGPU consumes WGSL and nothing else — `createShaderModule` has one
        // `code` member and it is WGSL text. A descriptor carrying only SPIR-V,
        // MSL or DXIL therefore compiles nothing here, and used to be encoded
        // anyway: the browser was handed a module with an empty `code`, and the
        // first pipeline built on it failed with the browser's own message
        // naming neither the module nor the format the caller actually shipped.
        if desc.wgsl.is_none() {
            return Err(desc.unusable(ShaderSources::WGSL));
        }
        // **Only the WGSL crosses**, with the label the replayer names the
        // module by. The replayer reads nothing else, and the SPIR-V, MSL and
        // DXIL are most of a module's bytes. They cost the wasm heap and not
        // just the wire: a renderer's build is recorded into one frame's
        // stream, whose buffer grows to the largest frame and never shrinks, so
        // every artifact the browser drops is linear memory the page keeps.
        // shard's build once pushed that buffer through a doubling this way.
        let wgsl_only = ShaderModuleDesc {
            label: desc.label,
            spirv: &[],
            wgsl: desc.wgsl,
            msl: None,
            dxil: &[],
        };
        // Measured against the stream's caps before anything is encoded — see
        // `super::bounds` — and only what crosses: a SPIR-V module past the
        // stream's array cap is no reason to refuse WGSL that fits.
        super::bounds::shader_module(&wgsl_only)?;
        let handle: ShaderModuleHandle = self.pool.alloc();
        self.channel.with(|channel| {
            channel.encode(|stream| stream.create_shader_module(handle, &wgsl_only))
        });
        Ok(handle)
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_shader_module(module)));
    }

    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        // The seam's own rules — a zero count, a binding declared twice, the
        // `VARIABLE_COUNT` ordering, a visibility naming a stage this device
        // has not got. `Command::CreateBindGroupLayout`'s docs already said
        // "the `impl Device` that calls this is what runs `check_entries`",
        // and this is that call: the replayer cannot make it, because most of
        // these are not things WebGPU has a rule about at all.
        desc.check_entries(&self.caps, BackendKind::WebGpu)?;
        let handle: BindGroupLayoutHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_bind_group_layout(handle, desc)));
        // Only the buffer slots: they are the ones `create_bind_group` has a
        // rule to answer about, and an image or sampler entry filed here would
        // be state nothing reads.
        self.layouts
            .lock()
            .expect("the layout map was poisoned")
            .insert(
                handle.to_bits(),
                desc.entries
                    .iter()
                    .filter(|entry| {
                        matches!(
                            entry.kind,
                            BindingKind::UniformBuffer { .. } | BindingKind::StorageBuffer { .. }
                        )
                    })
                    .map(|entry| (entry.binding, entry.kind))
                    .collect(),
            );
        Ok(handle)
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_bind_group_layout(layout)));
        self.layouts
            .lock()
            .expect("the layout map was poisoned")
            .remove(&layout.to_bits());
    }

    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
        self.check_buffer_bindings(desc)?;
        let handle: BindGroupHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_bind_group(handle, desc)));
        Ok(handle)
    }

    fn update_bind_group(
        &self,
        _group: BindGroupHandle,
        _entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        // Needed for the bindless streaming path, and not coming: a
        // `GPUBindGroup` exposes a label and nothing else, so there is no
        // mutation for a stream command to carry. A caller rebuilds the group.
        // Refuse loudly rather than drop the update.
        Err(HalError::Unsupported {
            backend: BackendKind::WebGpu,
            what: "WebGPU bind groups are immutable once created, so update_bind_group has \
                   nothing to encode; rebuild the group instead",
        })
    }

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_bind_group(group)));
    }

    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        let handle: PipelineLayoutHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_pipeline_layout(handle, desc)));
        Ok(handle)
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_pipeline_layout(layout)));
    }

    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let handle: GraphicsPipelineHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_graphics_pipeline(handle, desc)));
        Ok(handle)
    }

    fn create_mesh_pipeline(
        &self,
        _desc: &MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        // Legitimately refused, not a gap: WebGPU has no mesh or task shader
        // stage, so no device this backend opens can ever report
        // `Features::MESH_SHADER`. Refusing here is the seam's contract — an
        // absent capability is a named, loud failure at pipeline creation, not a
        // frame away at the draw.
        Err(HalError::Unsupported {
            backend: BackendKind::WebGpu,
            what: "WebGPU has no mesh-shader stage",
        })
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_graphics_pipeline(pipeline)));
    }

    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        // `workgroupSize` is dropped on the wire — WebGPU reads it from the
        // module's `@workgroup_size` — so the descriptor's copy is checked
        // here or nowhere. Nowhere is what it was: a zero or over-large size
        // reached the browser as a pipeline built from whatever the WGSL said,
        // silently disagreeing with what the caller asked for.
        desc.check_workgroup_size(&self.caps.limits)?;
        let handle: ComputePipelineHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_compute_pipeline(handle, desc)));
        Ok(handle)
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_compute_pipeline(pipeline)));
    }

    // --- queries ---

    /// Creates a **timestamp** query set, and refuses the other two kinds by
    /// name.
    ///
    /// `GPUQueryType` is exactly `'occlusion'` and `'timestamp'`, so the
    /// statistics kind has nothing to become. The timestamp kind needs
    /// `'timestamp-query'`, which is why it is gated on the flag this device
    /// actually opened with. The occlusion kind is the one WebGPU would serve
    /// and this seam will not ask for: see
    /// [`NO_OCCLUSION_QUERY_VERB`], and
    /// [`supports`](Device::supports) for why the refusal is the seam's rather
    /// than the browser's. All three refusals carry the same sentences
    /// `supports` declares — `NO_OCCLUSION_QUERY_VERB`, `NO_TIMESTAMP_FEATURE`
    /// and `NO_STATISTICS_SET` — so a refusal and a declaration cannot drift.
    ///
    /// **The gate is what keeps a frame recordable.** `crcbl-render`'s
    /// `PassTimers` builds itself on [`Features::TIMESTAMP_QUERY`] alone, so a
    /// set handed out on a device without it would put `timestampWrites` into
    /// every frame that the browser would then refuse pass by pass.
    ///
    /// # Errors
    ///
    /// [`HalError::Unsupported`] for [`QueryKind::Occlusion`], for
    /// [`QueryKind::PipelineStatistics`] and for [`QueryKind::Timestamp`]
    /// without the feature, and [`HalError::InvalidDescriptor`] for a set of no
    /// queries — WebGPU's `GPUQuerySetDescriptor.count` has a minimum of one,
    /// and a zero-length set accepted here would be a handle whose every read is
    /// out of range.
    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        // First, and before anything reaches the stream: the refusal is the
        // seam's rather than the browser's, and it is the same one every other
        // backend makes.
        desc.kind.check_supported(BackendKind::WebGpu)?;
        match desc.kind {
            QueryKind::Timestamp => {
                if !self.caps.features.contains(Features::TIMESTAMP_QUERY) {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::WebGpu,
                        what: NO_TIMESTAMP_FEATURE,
                    });
                }
            }
            QueryKind::PipelineStatistics => {
                return Err(HalError::Unsupported {
                    backend: BackendKind::WebGpu,
                    what: NO_STATISTICS_SET,
                });
            }
            // Unreachable past `check_supported` above, and left standing
            // because `'occlusion'` is what a begin/end verb would name.
            QueryKind::Occlusion => {}
        }
        if desc.count == 0 {
            return Err(HalError::InvalidDescriptor(
                "a query set of 0 queries: GPUQuerySetDescriptor.count has a minimum of 1, and \
                 every read of such a set would be out of range"
                    .to_string(),
            ));
        }
        let handle: QuerySetHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_query_set(handle, desc)));
        self.query_sets
            .lock()
            .expect("the query-set map was poisoned")
            .insert(handle.to_bits(), desc.count);
        Ok(handle)
    }

    fn destroy_query_set(&self, set: QuerySetHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_query_set(set)));
        self.query_sets
            .lock()
            .expect("the query-set map was poisoned")
            .remove(&set.to_bits());
        // The read queue goes with it. A reply still in flight for this set then
        // finds no waiter, which is the same as any answer arriving for a
        // sequence nobody kept — `pump` offers it to every waiter and no waiter
        // takes it.
        self.query_reads
            .lock()
            .expect("the query-read map was poisoned")
            .remove(&set.to_bits());
    }

    /// Reads query values back, **a frame late**.
    ///
    /// [`take_error`](Device::take_error)'s shape, and for its reason: nothing
    /// here can block on a browser, so this pumps, hands back an answer that has
    /// arrived, and otherwise encodes an awaited ask and reports that the answer
    /// is not here yet. A caller that reads every frame — which is what a
    /// profiler does — gets values from the frame before, and one that reads
    /// once gets an `Err` and has to ask again.
    ///
    /// **The seam's own bounds check is answered here rather than on the wire.**
    /// How many queries this device asked for is known locally, so a read past
    /// the end is [`HalError::InvalidDescriptor`] at the call, which is what the
    /// seam documents and what tells a caller its range is wrong rather than its
    /// timing.
    ///
    /// **An empty `out` never reaches the browser.** Reading nothing is
    /// satisfied by writing nothing, and answering it over the wire would spend
    /// a round trip to learn that — and would make the empty `values` list a
    /// failed read is answered with ambiguous. See
    /// [`Command::QueryResults`](crate::Command::QueryResults).
    ///
    /// **The values cross unconverted, and that is the conversion.** The seam
    /// reports a [`QueryKind::Timestamp`] in
    /// nanoseconds and WebGPU's `GPUQuerySet` results are specified in
    /// nanoseconds already, so this backend is the one with nothing to multiply
    /// by — where `crcbl-vk` spends a tick period and `crcbl-dx12` a queue
    /// frequency. It is worth saying rather than leaving to be inferred from an
    /// absence: a pass-through and a forgotten conversion look identical here.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] for a set this device did not create or has
    /// destroyed, [`HalError::InvalidDescriptor`] for a range that exceeds the
    /// set, and [`HalError::Backend`] while the browser has not answered — which
    /// includes a read the replayer could not serve, whose reason reaches the
    /// caller through [`take_error`](Device::take_error).
    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        let count = *self
            .query_sets
            .lock()
            .expect("the query-set map was poisoned")
            .get(&set.to_bits())
            .ok_or_else(|| HalError::invalid_handle("query set", set))?;
        let Ok(wanted) = u32::try_from(out.len()) else {
            return Err(HalError::InvalidDescriptor(format!(
                "a read of {} queries, which is more than a u32 query index holds",
                out.len()
            )));
        };
        if u64::from(first_query) + u64::from(wanted) > u64::from(count) {
            return Err(HalError::InvalidDescriptor(format!(
                "queries {first_query}..{} of a {count}-query set",
                u64::from(first_query) + u64::from(wanted)
            )));
        }
        if out.is_empty() {
            return Ok(());
        }

        self.pump();
        let mut reads = self
            .query_reads
            .lock()
            .expect("the query-read map was poisoned");
        let queue = reads.entry(set.to_bits()).or_default();
        // An answer for a different range is one this caller no longer wants —
        // it asked for something else since. Dropped rather than kept, so the
        // ask below is issued instead of waiting behind a stale reply.
        if let Some((answered, values)) = queue.arrived.take()
            && answered == first_query
            && values.len() == out.len()
        {
            out.copy_from_slice(&values);
            return Ok(());
        }
        if queue.waiting.is_none() {
            queue.waiting = self.channel.with(|channel| {
                channel.encode_awaited(|stream| stream.query_results(set, first_query, wanted))
            });
        }
        Err(HalError::Backend(format!(
            "the browser has not answered queries {first_query}..{} of query set {:#x} yet; the \
             ask is on the stream and the values arrive in a later frame",
            u64::from(first_query) + u64::from(wanted),
            set.to_bits()
        )))
    }

    // --- synchronisation ---

    /// Hands out a **binary** semaphore and refuses a **timeline** one.
    ///
    /// The two kinds get different answers because the seam asks different
    /// things of them, and only one of the two is a question WebGPU can answer:
    ///
    /// * A [`SemaphoreKind::Timeline`] is a counter a caller *observes*. WebGPU
    ///   expresses cross-submit ordering implicitly — one queue, submissions
    ///   executed in order, hazards tracked by the browser — and its only
    ///   completion signal is `GPUQueue.onSubmittedWorkDone()`, which resolves
    ///   for everything submitted so far and carries no value to compare a wait
    ///   against. So there is nothing here to advance a counter, which is what
    ///   [`Capability::TimelineSemaphore`] names. Refusing is also what
    ///   [`Device::create_semaphore`] already documents for a device without
    ///   [`Features::TIMELINE_SEMAPHORE`], and this backend never reports that
    ///   flag: no `GPUFeatureName` satisfies it, so `requestDevice` refuses the
    ///   engine's default descriptor by name rather than granting it — see
    ///   [`crate::device`].
    /// * A [`SemaphoreKind::Binary`] is the *swapchain's*, not a caller's, and
    ///   [`crcbl_hal::sync`] requires every device to hand one out because WSI
    ///   acquire is where they come from. [`acquire_next_frame`] here answers
    ///   `None` for both of its semaphores, so nothing ever observes this one;
    ///   the handle costs a pool slot and keeps a caller's book-keeping uniform.
    ///
    /// **Why this is not `Ok` for both.** It was, and the handle it returned was
    /// a counter [`semaphore_value`] answered `0` for ever: a caller polling for
    /// progress saw success and no movement, with nothing in any return code to
    /// say why. The replayer already refuses a submit-level wait or signal by
    /// name rather than dropping it — see [`Command::Submit`] — and this is that
    /// same judgement one layer up, where a caller finds out before it submits
    /// instead of a frame later on the error queue.
    ///
    /// [`acquire_next_frame`]: Self::acquire_next_frame
    /// [`semaphore_value`]: Self::semaphore_value
    /// [`Command::Submit`]: crate::Command::Submit
    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        match desc.kind {
            SemaphoreKind::Binary => Ok(self.pool.alloc()),
            SemaphoreKind::Timeline { .. } => Err(HalError::Unsupported {
                backend: BackendKind::WebGpu,
                what: "timeline semaphores: WebGPU orders submissions implicitly and its only \
                       completion signal, onSubmittedWorkDone, carries no value to observe",
            }),
        }
    }

    fn destroy_semaphore(&self, _semaphore: SemaphoreHandle) {
        // No-op: the binary semaphore `create_semaphore` hands out is a pool
        // slot and nothing else, and no timeline was ever created.
    }

    /// Refuses: every semaphore this backend hands out is binary.
    ///
    /// [`Device::semaphore_value`] documents [`HalError::Unsupported`] for a
    /// binary semaphore, which has no value to read — and `create_semaphore`
    /// here refuses the only kind that would have one.
    fn semaphore_value(&self, _semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        Err(HalError::Unsupported {
            backend: BackendKind::WebGpu,
            what: "semaphore_value: every semaphore on this backend is binary, and WebGPU has no \
                   counter behind one",
        })
    }

    /// Refuses: there is no timeline on this backend to advance.
    ///
    /// A host signal needs a [`SemaphoreKind::Timeline`], `create_semaphore`
    /// hands out none, and the binary kind the seam does require is a pool slot
    /// with no counter behind it. `Ok(())` would be the shape this backend's
    /// semaphores were built in the first time — success, and nothing anywhere
    /// moved.
    fn signal_semaphore(&self, _semaphore: SemaphoreHandle, _value: u64) -> Result<(), HalError> {
        Err(HalError::Unsupported {
            backend: BackendKind::WebGpu,
            what: "signal_semaphore: WebGPU has no timeline to advance; submissions are ordered \
                   and hazard-tracked by the browser",
        })
    }

    /// Refuses: there is no timeline on this backend to block on.
    ///
    /// A CPU wait needs a [`SemaphoreKind::Timeline`], `create_semaphore` hands
    /// out none, and the binary kind the seam does require is GPU-waitable only.
    /// `Ok(true)` stood here and meant "already satisfied", which was true of
    /// nothing — there was no counter to compare a value against.
    fn wait_semaphores(
        &self,
        _waits: &[SemaphoreWait],
        _timeout_ns: u64,
    ) -> Result<bool, HalError> {
        Err(HalError::Unsupported {
            backend: BackendKind::WebGpu,
            what: "wait_semaphores: WebGPU has no timeline to block on; submissions are ordered \
                   and hazard-tracked by the browser",
        })
    }

    fn wait_idle(&self) -> Result<(), HalError> {
        // No-op: the browser drives its own queue, and this seam has no fence to
        // block on. Shutdown does not need one.
        Ok(())
    }

    // --- commands ---

    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        Box::new(WebGpuCommandEncoder::new(
            self.channel.clone(),
            self.pool.clone(),
            desc,
        ))
    }

    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        self.channel
            .with(|channel| channel.encode(|stream| stream.destroy_command_buffer(buffer)));
    }

    fn submit(&self, _queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        self.channel
            .with(|channel| channel.encode(|stream| stream.submit(submit)));
        Ok(())
    }

    // --- presentation ---

    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        check_swapchain_extent(desc)?;
        self.check_swapchain_caps(desc)?;
        let handle: SwapchainHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_swapchain(handle, desc)));
        self.swapchains
            .lock()
            .expect("the swapchain map was poisoned")
            .insert(
                handle.to_bits(),
                SwapchainState {
                    format: desc.format,
                    extent: desc.extent,
                    acquired: None,
                    presented: false,
                },
            );
        Ok(handle)
    }

    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        check_swapchain_extent(desc)?;
        self.check_swapchain_caps(desc)?;
        self.channel
            .with(|channel| channel.encode(|stream| stream.reconfigure_swapchain(swapchain, desc)));
        let mut swapchains = self
            .swapchains
            .lock()
            .expect("the swapchain map was poisoned");
        let state = swapchains
            .entry(swapchain.to_bits())
            .or_insert(SwapchainState {
                format: desc.format,
                extent: desc.extent,
                acquired: None,
                presented: false,
            });
        state.format = desc.format;
        state.extent = desc.extent;
        // The pair a reconfigure leaves behind is the same one an acquire
        // would: last frame's, already presented and already expired. Retiring
        // it here rather than carrying it over keeps the rule one sentence long
        // — the replayer holds at most one acquired pair per swapchain.
        if let Some((image, view)) = state.acquired.take() {
            self.channel.with(|channel| {
                channel.encode(|stream| {
                    stream.destroy_image_view(view);
                    stream.destroy_image(image);
                })
            });
        }
        Ok(())
    }

    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        let acquired = self
            .swapchains
            .lock()
            .expect("the swapchain map was poisoned")
            .remove(&swapchain.to_bits())
            .and_then(|state| state.acquired);
        if let Some((image, _)) = acquired {
            // The row `acquire_next_frame` filed for that image. Left behind it
            // would outlive the swapchain that minted it, and this map would
            // grow by one entry per swapchain the session ever destroys.
            self.images
                .lock()
                .expect("the image map was poisoned")
                .remove(&image.to_bits());
        }
        self.channel.with(|channel| {
            channel.encode(|stream| {
                // Destroying the swapchain does not retire the frame it last
                // handed out: the replayer files the texture and its view in
                // tables of their own, and only their own destroys remove them.
                if let Some((image, view)) = acquired {
                    stream.destroy_image_view(view);
                    stream.destroy_image(image);
                }
                stream.destroy_swapchain(swapchain);
            })
        });
    }

    /// Acquires the canvas's frame, and never reports it stale.
    ///
    /// # Why there is no [`SurfaceError::OutOfDate`] arm
    ///
    /// **A `GPUCanvasContext` is not a swapchain bound to a size it can
    /// outgrow.** `configure()` fixes the format, the usage and the alpha mode
    /// and says nothing about the resolution: WebGPU's *Canvas Context sizing*
    /// takes that from the element's `width` and `height` attributes, and
    /// setting either runs the spec's *update the canvas size*, which replaces
    /// the drawing buffer and rebuilds the context's texture descriptor from
    /// the canvas there and then. `getCurrentTexture()` therefore hands back a
    /// texture at the canvas's size **as of the call**. There is no stale
    /// configuration for the browser to notice, and correspondingly no signal
    /// in the API — no `OutOfDate`, no `VK_SUBOPTIMAL_KHR` — for this to
    /// translate. That is why [`AcquiredFrame::suboptimal`] is `false` rather
    /// than a measurement, and why `present` cannot report one either.
    ///
    /// # What that leaves, and why the recorded extent is still the right answer
    ///
    /// `extent` comes out of `self.swapchains`, which
    /// [`create_swapchain`](Device::create_swapchain) and
    /// [`reconfigure_swapchain`](Device::reconfigure_swapchain) fill from
    /// [`SwapchainDesc::extent`] — the size the caller *asked* for.
    /// `web/engine/gpu-replay.js`'s canvas branch drops that field, because a
    /// canvas owns its own size, so a reconfigure changes the format and the
    /// alpha mode and nothing about the resolution. Reporting the request back
    /// is nevertheless the swapchain seam's obligation 2 answered exactly: a
    /// canvas has no permitted range to clamp into, so what was configured *is*
    /// what was asked for.
    ///
    /// **The request and the texture stay the same number because of how a
    /// browser frame is shaped**, and this crate can only see two of the three
    /// links:
    ///
    /// * `web/engine/shell.js`'s `syncSize` is the only writer of
    ///   `canvas.width`/`canvas.height`, and it reports those very numbers
    ///   through `__crcbl_web_resize` in the next statement — so a size the
    ///   shell delivers is one the canvas already has.
    ///   `the_shim_reports_the_canvas_size_it_just_wrote` holds that.
    /// * The extent this reports is the one the last configure carried, never a
    ///   create-time cache.
    ///   `the_acquired_extent_is_the_one_last_configured` holds that.
    /// * `crcbl::engine`'s `Loop::frame_body` pumps the shell, calls
    ///   `GpuContext::resize` — hence `reconfigure_swapchain` — and only then
    ///   runs the frame that acquires. That link lives in a crate this one
    ///   cannot see, so it is stated here and held nowhere.
    ///
    /// Nothing can slip between them: a browser frame is one
    /// `requestAnimationFrame` turn holding both the wasm step and
    /// `web/engine/demo.js`'s replay of this very command, and a
    /// `ResizeObserver` callback cannot run in the middle of one.
    ///
    /// Both guards are in `super::tests`.
    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        // Synchronous and deterministic on WebGPU — `getCurrentTexture` answers
        // in the call — so wasm allocates the image and view ids and no reply is
        // waited on. Both semaphores are `None`: acquire and present are
        // implicit, so there is nothing for a caller to wait on or signal.
        let image: ImageHandle = self.pool.alloc();
        let view: ImageViewHandle = self.pool.alloc();
        let (swapchain_format, extent, stale) = {
            let mut swapchains = self
                .swapchains
                .lock()
                .expect("the swapchain map was poisoned");
            match swapchains.get_mut(&swapchain.to_bits()) {
                Some(state) => {
                    // A fresh frame, so it has not been presented — the flag
                    // travels with the pair it describes.
                    state.presented = false;
                    (
                        state.format,
                        state.extent,
                        state.acquired.replace((image, view)),
                    )
                }
                // A handle this device never created, or one already destroyed.
                // The acquire still goes on the stream — the replayer is the
                // one that decides what an unknown swapchain is — and there is
                // no remembered pair to retire.
                // The format is unused on this path: an unknown swapchain
                // files no `ImageState`, so nothing later reads it back.
                None => (crcbl_hal::Format::Rgba8Unorm, (0, 0), None),
            }
        };
        {
            // A canvas texture is one mip of one array layer, so a view of it
            // is checked against the same shape every other backend checks it
            // against — `crcbl-vk` files its WSI images in the very pool
            // `create_image_view` looks in. Filing it here is what keeps a view
            // of an acquired frame a legal call rather than an unknown handle,
            // and retiring last frame's keeps this map one entry deep instead
            // of one per frame the session has drawn.
            let mut images = self.images.lock().expect("the image map was poisoned");
            if let Some((stale, _)) = stale {
                images.remove(&stale.to_bits());
            }
            images.insert(
                image.to_bits(),
                ImageState {
                    // The swapchain's own format, which is what a view of the
                    // acquired texture must ask for.
                    format: swapchain_format,
                    mip_levels: 1,
                    layers: 1,
                },
            );
        }
        self.channel.with(|channel| {
            channel.encode(|stream| {
                // Last frame's pair, retired before this one is filed, so the
                // replayer's tables hold one at a time instead of one per
                // frame the session has ever drawn. See `SwapchainState`.
                if let Some((image, view)) = stale {
                    stream.destroy_image_view(view);
                    stream.destroy_image(image);
                }
                stream.acquire_next_frame(swapchain, image, view)
            })
        });
        Ok(AcquiredFrame {
            image,
            view,
            extent,
            index: 0,
            acquire_semaphore: None,
            present_semaphore: None,
            // Never `true`, and there is no `OutOfDate` arm to reach it from:
            // a canvas is sized by its own attributes rather than by the
            // configure, so it has no stale state to report. See the method
            // docs for the whole of it.
            suboptimal: false,
        })
    }

    fn present(&self, _queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        // **A present needs a frame to present.** `crcbl-vk`, `crcbl-mtl` and
        // `crcbl-dx12` all answer "present without a matching acquire_next_frame"
        // and this backend answered `Ok`, so the same caller bug was a refusal
        // on three backends and an encoded command here — where the replayer
        // then presents a canvas whose texture this swapchain never handed out.
        //
        // **The pair cannot be the whole answer here.** It is retired at the
        // *next* acquire rather than at the present — see `acquire_next_frame`,
        // which is what keeps the replayer holding one pair per swapchain
        // instead of one per frame ever drawn — so `Some` alone means "an
        // acquire has happened since this swapchain was configured", not "a
        // frame is outstanding". `SwapchainState::presented` is the other half,
        // and with it this refuses everything the backends that take their slot
        // at present refuse: a present before any acquire, a present after a
        // `reconfigure_swapchain` destroyed the image behind the pair, and the
        // same frame presented twice.
        {
            let mut swapchains = self
                .swapchains
                .lock()
                .expect("the swapchain map was poisoned");
            let ready = swapchains
                .get_mut(&present.swapchain.to_bits())
                .filter(|state| state.acquired.is_some() && !state.presented);
            match ready {
                Some(state) => state.presented = true,
                None => {
                    return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                        "present without a matching acquire_next_frame".to_string(),
                    )));
                }
            }
        }
        self.channel
            .with(|channel| channel.encode(|stream| stream.present(present)));
        Ok(())
    }

    fn wait_until_presented(
        &self,
        _swapchain: SwapchainHandle,
        _present_id: u64,
        _timeout: std::time::Duration,
    ) -> Result<(), SurfaceError> {
        // No-op: this device does not advertise `Features::PRESENT_FEEDBACK`, so
        // there is nothing here to wait for — "nothing to wait for", not "this
        // call was wrong", exactly as the seam prescribes.
        Ok(())
    }

    fn display_timing(&self, _swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        // This device does not advertise `Features::PRESENT_TIMING`, so it has
        // nothing to report about the panel. `Unknown` is an arm every caller
        // already handles.
        Ok(DisplayTiming::Unknown)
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
fn check_swapchain_extent(desc: &SwapchainDesc<'_>) -> Result<(), SurfaceError> {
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
