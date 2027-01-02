//! [`MetalDevice`]: one `MTLDevice`, its queue, and its resource tables.
//!
//! The types and their tables are declared here. [`Device`] is implemented
//! in `seam`, and the longer bodies it calls live in the other modules below.
//!
//! # What is implemented, and what is still refused
//!
//! Buffers, images, image views and samplers are created, destroyed and looked
//! up in `resources` through generational handles; command encoding, pipelines,
//! bind groups and the swapchain have modules of their own. What the backend
//! does not do refuses with [`HalError::Unsupported`] whose `what` says what is
//! missing, in the same voice `MetalInstance` established. Nothing here is a
//! stub that reports success.
//!
//! # One lock over every table
//!
//! The seam takes `&self` everywhere so a device can be shared behind an `Arc`,
//! which means a backend owes its own interior synchronisation. This one uses a
//! single [`Mutex`] over all the pools, which is the same call the Vulkan
//! backend made and for the same reason: the traffic is a few dozen operations
//! per frame, and a lock-per-table scheme has a deadlock-ordering problem to
//! design before it has a contention problem to solve.
//!
//! # There is no deletion queue here, and that is not an oversight
//!
//! `crcbl-vk` parks every destroyed object on a timeline-keyed retire queue,
//! because `vkDestroyBuffer` while the GPU is reading is undefined behaviour.
//! Metal does not have that hazard: an `MTLCommandBuffer` retains every
//! resource it references, so releasing the last handle to a buffer the GPU is
//! still reading frees it *after* the command buffer completes, not during.
//! `destroy_*` therefore drops the `Retained` and is done. When the command
//! slice adds `commandBufferWithUnretainedReferences` — the opt-out — it
//! reintroduces the hazard and must reintroduce the queue with it.

use std::collections::VecDeque;
use std::sync::{
    Arc,
    Condvar,
    Mutex,
    MutexGuard,
    Once,
};

use crcbl_core::{
    Handle,
    Pool,
};
use crcbl_hal::{
    BufferHandle,
    DeviceCaps,
    Format,
    HalError,
    ImageHandle,
    ImageType,
    ImageViewHandle,
    MemoryLocation,
    QueryKind,
    SemaphoreHandle,
};
#[cfg(doc)]
use crcbl_hal::{
    Device,
    QueueKind,
    ReadbackDesc,
};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    NSString,
    NSUInteger,
};
use objc2_metal::{
    MTLBuffer,
    MTLCommandBuffer,
    MTLCommandQueue,
    // The four `pack_pipeline` needs, and nothing else: this device compiles
    // one internal kernel — `crcbl_mtl::indirect_count`'s — and every other
    // pipeline in this backend is built by `crcbl_mtl::pipeline`.
    MTLComputePipelineDescriptor,
    MTLComputePipelineState,
    MTLCounterSampleBuffer,
    MTLDepthStencilState,
    MTLDevice,
    MTLEvent,
    MTLLibrary,
    MTLPipelineOption,
    MTLSamplerState,
    MTLSharedEvent,
    MTLTexture,
};

use crate::held::HeldQueue;
use crate::instance::InstanceInner;

pub(crate) use crate::handle::{
    device_tag,
    local_handle,
    lookup,
    lookup_mut,
    remove_owned,
    stamp,
    take_owned,
};

mod open;
mod queries;
mod readback;
mod resources;
mod seam;
mod semaphores;
mod submit;
mod support;
mod teardown;

/// Largest anisotropy `MTLSamplerDescriptor::maxAnisotropy` accepts.
///
/// Fixed by the Metal API rather than by any device — the property is
/// documented as taking a value in `1...16` and Metal raises outside it — which
/// is why it is a constant here and why
/// [`Limits::max_sampler_anisotropy`](crcbl_hal::Limits::max_sampler_anisotropy)
/// reports it wherever `SAMPLER_ANISOTROPY` is granted.
pub(crate) const MAX_SAMPLER_ANISOTROPY: f32 = 16.0;

/// Why a [`QueryKind::Timestamp`] set is refused on a device that has one.
///
/// [`Device::supports`] and [`Device::create_query_set`] are gated on the same
/// flag, and only `supports` says what the flag takes.
///
/// **This is now a device answer rather than a blanket one.** The set is built
/// where the device can carry it — an `MTLCounterSampleBuffer` over
/// `MTLCommonCounterSetTimestamp`, sampled at the boundaries a pass descriptor's
/// `sampleBufferAttachments` name. What a device can withhold is either half,
/// and `crate::adapter`'s `features_of` asks for both before reporting
/// [`Features::TIMESTAMP_QUERY`](crcbl_hal::Features::TIMESTAMP_QUERY): the
/// counter set has to be in `MTLDevice::counterSets`, because
/// `MTLCounterSampleBufferDescriptor::setCounterSet:` takes one, *and*
/// `supportsCounterSampling:` has to answer yes at
/// [`TIMESTAMP_SAMPLING_POINT`](crate::adapter::TIMESTAMP_SAMPLING_POINT),
/// because that is where the seam's two timestamps go and Metal documents a
/// sample index set on a device without it as failing render-pass creation.
///
/// The Mac this backend's CI runs on withholds both — `counterSets=0` and
/// `AtStageBoundary=false`, measured by `crate::adapter`'s
/// `a_device_reports_its_counter_sampling_gpu_families_and_timestamp_correlation`
/// — so this is what it reports, and every path degrades rather than lying. A
/// device also lacks the flag where its caller did not ask for it, so the
/// refusal names the flag and gives no reason.
const WITHOUT_TIMESTAMP_QUERY: &str = "timestamp queries on a device without TIMESTAMP_QUERY";

/// Why a [`QueryKind::PipelineStatistics`] set is refused on a device that has
/// one.
///
/// The sibling of [`WITHOUT_TIMESTAMP_QUERY`], and **one term shorter on
/// purpose**: this kind is gated on the counter set alone. The seam's
/// [`PassStatisticsWrites`](crcbl_hal::PassStatisticsWrites) exists, but
/// `crcbl_mtl::command` refuses it with `crcbl_hal::NO_PIPELINE_STATISTICS`
/// because this backend does not count a pass's work, so no line of this crate
/// asks `supportsCounterSampling:` on this kind's behalf, and gating it on an
/// answer nothing reads would be a check that decides nothing.
/// [`Device::supports`] says what the capability does and does not claim.
const WITHOUT_PIPELINE_STATISTICS_QUERY: &str =
    "pipeline-statistics queries on a device without PIPELINE_STATISTICS_QUERY";

/// Why [`Device::query_results`] will not read a statistics set.
///
/// `out` is one `u64` per query and Metal resolves a whole
/// `MTLCounterResultStatistic` — [`STATISTIC_COUNTERS`](crate::query::STATISTIC_COUNTERS)
/// of them — so there is no `out.len()` that both names a legal query range and
/// matches what the resolve wrote. Returning the first counter would be
/// answering a different question in the shape of this one, so this refuses and
/// says so. `crcbl-dx12` meets the identical wall with
/// `D3D12_QUERY_DATA_PIPELINE_STATISTICS` and refuses in the same words. The
/// kind's own read is [`Device::pipeline_statistics`], which this backend does
/// not fill yet.
const STATISTICS_ARE_WIDER_THAN_A_U64: &str = "query_results reads one u64 per query and Metal \
     resolves a whole MTLCounterResultStatistic per pipeline-statistics query; use \
     resolve_query_set with a destination sized for that";

/// Anything the object tables hold, so one lookup helper serves them all.
pub(crate) trait Owned {
    /// Id of the device that created it, per `crcbl-hal`'s obligation 3.
    fn owner(&self) -> u64;
}

/// Anything that owns an object table: a device, or the instance, which owns
/// the surfaces.
///
/// Obligation 3 splits ownership two ways, checking surfaces against the
/// *instance* and everything else against the *device*, and both halves need
/// the same two facts and the same three-way answer (mine, somebody else's,
/// nobody's). This is that pair, so [`lookup`] and friends are written once
/// rather than once per owner.
pub(crate) trait Owner {
    /// The id every entry in this owner's tables is stamped with.
    fn owner_id(&self) -> u64;
    /// The tag this owner stamps into the handles it issues. Never zero; see
    /// the handle-tagging docs in [`crate::handle`].
    fn tag(&self) -> u32;
}

impl Owner for DeviceInner {
    fn owner_id(&self) -> u64 {
        self.id
    }

    fn tag(&self) -> u32 {
        self.tag
    }
}

macro_rules! owned {
    ($($ty:ty),+ $(,)?) => {
        $(impl Owned for $ty {
            fn owner(&self) -> u64 {
                self.owner
            }
        })+
    };
}
pub(crate) use owned;

/// A buffer, its size and where its memory lives.
///
/// `location` is kept rather than re-derived from `raw.storageMode()` because
/// the seam's three locations do not round-trip through Metal's two storage
/// modes — `HostUpload` and `HostReadback` are both `Shared` — and
/// `request_readback` will need to tell them apart.
#[derive(Debug)]
struct BufferEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLBuffer>>,
    size: u64,
    location: MemoryLocation,
}

/// A texture, plus the seam-side facts Metal cannot answer from the object.
///
/// The format is kept because `create_image_view` needs to compare against it,
/// and comparing `MTLPixelFormat`s would answer a subtly different question:
/// two seam formats never share a Metal format (`conv`'s injectivity test), but
/// the reverse direction is what the view check is about. `image_type` is kept
/// because [`Extent3d::depth_or_layers`](crcbl_hal::Extent3d::depth_or_layers)
/// is a depth for a volume and a layer count for everything else, and a copy
/// region has to be built the right way round.
///
/// `swapchain_owned` is what stops [`Device::destroy_image`] freeing a row the
/// swapchain still hands out. The seam says an
/// [`AcquiredFrame::image`](crcbl_hal::AcquiredFrame::image) is the swapchain's,
/// and a caller that destroys one anyway must get a no-op rather than a ring
/// with a hole in it — `crcbl_mtl::swapchain` owns both the flag and every path
/// that removes such a row.
#[derive(Debug)]
struct ImageEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLTexture>>,
    format: Format,
    image_type: ImageType,
    swapchain_owned: bool,
}

/// A texture view, and the format it reinterprets its image as.
///
/// The format is what tells `begin_render_pass` whether a depth/stencil
/// attachment has a stencil plane to attach at all — a question the view's own
/// `MTLPixelFormat` could answer too, but only by a second mapping table
/// running backwards.
///
/// `swapchain_owned` is [`ImageEntry`]'s flag, for the same reason: the seam
/// says "do not destroy it" about [`AcquiredFrame::view`](crcbl_hal::AcquiredFrame::view)
/// too.
#[derive(Debug)]
struct ViewEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLTexture>>,
    format: Format,
    swapchain_owned: bool,
}

/// A sampler state.
#[derive(Debug)]
struct SamplerEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

/// A finished command buffer, waiting to be submitted.
#[derive(Debug)]
pub(crate) struct CommandBufferEntry {
    pub(crate) owner: u64,
    pub(crate) raw: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    /// Set by [`Device::submit`]. **Metal raises on a second `commit`**, and a
    /// raise aborts the process, so a handle submitted twice has to be refused
    /// before it reaches the driver rather than after.
    pub(crate) committed: bool,
    /// The query sets this recording named, retained so that submission can
    /// move each live set's [`QuerySetEntry::last_submission`] to the last
    /// naming command buffer of the submission. Matched by Metal object
    /// address, as `crcbl-dx12` matches its heaps and `crcbl-vk` its query
    /// pools.
    pub(crate) query_sets: Vec<QuerySetRaw>,
}

/// A semaphore: an `MTLSharedEvent` for a timeline, a plain `MTLEvent` for a
/// binary one.
///
/// Both are held as [`MTLEvent`], which is the protocol
/// `encodeWaitForEvent:value:` and `encodeSignalEvent:value:` take, with the
/// shared one kept beside it because `signaledValue` and
/// `waitUntilSignaledValue:timeoutMS:` — the two calls the CPU side of the seam
/// needs — exist only on [`MTLSharedEvent`].
struct SemaphoreEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLEvent>>,
    /// `None` for a binary semaphore, which has no CPU-visible value.
    shared: Option<Retained<ProtocolObject<dyn MTLSharedEvent>>>,
    /// The highest value **encoded** so far, which is not the same as the
    /// highest signalled: a signal sits in a committed command buffer until the
    /// GPU reaches it. The monotonicity check has to compare against this, or
    /// two submissions in flight can encode the same value and the second wait
    /// is satisfied by the first submission's work.
    encoded: u64,
    /// Each timeline value a submission signals, lowest first, until the
    /// command buffer that carries the signal is complete. A held submission's
    /// is here too. See [`SemaphoreEntry::reached`].
    signalling: VecDeque<PendingSignal>,
}

/// A value on its way to a timeline.
struct PendingSignal {
    value: u64,
    /// The submission's place in the queue. See
    /// [`HeldQueue::blocks`](crate::held::HeldQueue::blocks).
    ticket: u64,
    /// The command buffer that carries the signal.
    command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
}

/// What a readback is waiting for.
#[derive(Debug)]
enum ReadbackWait {
    /// "Everything submitted to this device before the request" — the seam's
    /// meaning for [`ReadbackDesc::after`] of `None`, expressed as the last
    /// command buffer of the last submission. Metal runs a queue's command
    /// buffers in commit order, so that one completing means every earlier one
    /// has. `None` inside means nothing had been submitted at all, whose
    /// completion point is now.
    Submission(Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>),
    /// An explicit timeline point the caller named.
    Timeline {
        semaphore: SemaphoreHandle,
        value: u64,
    },
}

/// An in-flight readback request.
#[derive(Debug)]
struct ReadbackEntry {
    owner: u64,
    buffer: BufferHandle,
    offset: u64,
    size: u64,
    wait: ReadbackWait,
}

/// The Metal object behind a query set, which is a different one per kind.
///
/// `crate::query` argues the split: an occlusion pool is ordinary device memory
/// a render pass names through `visibilityResultBuffer`, while the two
/// counter-sampled kinds are opaque `MTLCounterSampleBuffer`s built over a set
/// from `MTLDevice::counterSets`. Nothing about the two objects is
/// interchangeable — one is filled by a `fillBuffer:` and copied with a blit,
/// the other is sampled by a pass descriptor and resolved with
/// `resolveCounters:` — so the seam's one handle carries an enum rather than a
/// pointer both could be cast to.
#[derive(Clone, Debug)]
pub(crate) enum QuerySetRaw {
    /// [`QueryKind::Occlusion`]: the visibility-result buffer itself.
    Visibility(Retained<ProtocolObject<dyn MTLBuffer>>),
    /// [`QueryKind::Timestamp`] and [`QueryKind::PipelineStatistics`].
    Counters(Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>),
}

impl QuerySetRaw {
    /// Whether two handles name the same Metal query-set object.
    ///
    /// Address equality is stable while either side retains the object, and
    /// `crcbl-dx12` and `crcbl-vk` use the same identity for their heaps and
    /// pools.
    pub(crate) fn same_object(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Visibility(left), Self::Visibility(right)) => core::ptr::eq(&**left, &**right),
            (Self::Counters(left), Self::Counters(right)) => core::ptr::eq(&**left, &**right),
            _ => false,
        }
    }
}

/// A query set: its Metal object, what it measures, and how many queries it
/// holds.
///
/// The kind is kept because it decides everything downstream — which object was
/// built, how wide a resolved query is (`crate::query`'s `result_bytes`), and
/// whether a pass may name the set for its timestamps at all. The count is kept
/// because neither object will answer it: a visibility buffer is
/// `count * result_bytes` bytes of ordinary memory, so dividing its `length()`
/// back down would be re-deriving the descriptor rather than reading it, and an
/// `MTLCounterSampleBuffer`'s `sampleCount` is the same number arriving the long
/// way round.
#[derive(Debug)]
struct QuerySetEntry {
    owner: u64,
    kind: QueryKind,
    raw: QuerySetRaw,
    count: u32,
    /// The last command buffer that named this set, in commit order, or `None`
    /// if none has.
    ///
    /// [`Device::query_results`] waits for this completion point; `crcbl-vk`
    /// and `crcbl-dx12` keep a submission completion value under the same
    /// field name. The retained command buffer stays here until a later naming
    /// submission replaces it or the query set is destroyed, bounded per set
    /// and matching [`DeviceState::last_submission`].
    last_submission: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
}

/// A query set resolved to what an encoder needs: the object, the kind that
/// decides how to use it, and the bound every range is checked against.
pub(crate) struct ResolvedQuerySet {
    pub(crate) kind: QueryKind,
    pub(crate) raw: QuerySetRaw,
    pub(crate) count: u32,
}

owned!(
    BufferEntry,
    ImageEntry,
    ViewEntry,
    SamplerEntry,
    CommandBufferEntry,
    SemaphoreEntry,
    ReadbackEntry,
    QuerySetEntry,
);

/// A semaphore resolved to what a GPU-side wait needs: the event, and the value
/// to wait for.
pub(crate) type ResolvedWait = (Retained<ProtocolObject<dyn MTLEvent>>, u64);

/// Every table the device owns, behind one lock.
#[derive(Debug, Default)]
pub(crate) struct DeviceState {
    buffers: Pool<BufferEntry>,
    images: Pool<ImageEntry>,
    views: Pool<ViewEntry>,
    samplers: Pool<SamplerEntry>,
    pub(crate) command_buffers: Pool<CommandBufferEntry>,
    semaphores: Pool<SemaphoreEntry>,
    readbacks: Pool<ReadbackEntry>,
    query_sets: Pool<QuerySetEntry>,
    /// The pipeline tables; `crcbl_mtl::pipeline` owns their
    /// entries and every call that touches them.
    pub(crate) shader_modules: Pool<crate::pipeline::ShaderModuleEntry>,
    pub(crate) pipeline_layouts: Pool<crate::pipeline::PipelineLayoutEntry>,
    pub(crate) graphics_pipelines: Pool<crate::pipeline::GraphicsPipelineEntry>,
    pub(crate) compute_pipelines: Pool<crate::pipeline::ComputePipelineEntry>,
    /// The binding tables; `crcbl_mtl::binding` owns their entries
    /// and every call that touches them.
    pub(crate) bind_group_layouts: Pool<crate::binding::BindGroupLayoutRecord>,
    pub(crate) bind_groups: Pool<crate::binding::BindGroupRecord>,
    /// The swapchain table; `crcbl_mtl::swapchain` owns its entries
    /// and every call that touches them.
    pub(crate) swapchains: Pool<crate::swapchain::SwapchainEntry>,
    /// The last command buffer of the most recent submission, retained.
    ///
    /// It is one object rather than a queue because Metal's own ordering does
    /// the rest: a command buffer completing implies every buffer committed
    /// before it has. A readback clones it, so a later submission replacing it
    /// here does not take the completion point out from under a request already
    /// in flight. Query sets and timeline semaphores track their own
    /// completion points instead of sharing this field.
    last_submission: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    /// The submissions enqueued and not yet committed, because a timeline
    /// value they wait on is the host's to signal. See [`crate::held`].
    ///
    /// Their command buffers are not in [`in_flight`](Self::in_flight) until
    /// they are committed. Anything that would send one `waitUntilCompleted`
    /// first waits on [`DeviceInner::released`], as Metal asserts on that
    /// message to an uncommitted buffer.
    pub(crate) held: HeldQueue<Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>>>,
    /// Every command buffer this device has committed and not yet seen finish.
    ///
    /// Separate from [`last_submission`](Self::last_submission), which is one
    /// object and exists to give a readback something to wait on. This is the
    /// set, and it exists because **a failed `MTLCommandBuffer` reports through
    /// nothing but its own `status`**: no callback, no exception, no later call
    /// that fails because of it. A submission whose result nobody reads fails in
    /// total silence, and until this there was no path on which one was noticed.
    ///
    /// It does not grow without bound: [`crate::fault::sweep`] empties every
    /// entry that has finished, and runs before each submission, so what is
    /// retained is what is genuinely still running.
    pub(crate) in_flight: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    /// The ones that failed. See [`crate::fault::FaultLog`].
    pub(crate) faults: crate::fault::FaultLog,
    /// `crcbl_mtl::indirect_count`'s packing kernel, compiled on first use.
    ///
    /// **Create-on-first-use rather than eager**, which is the opposite call to
    /// [`DeviceInner::default_depth_stencil`] above and for the reason that
    /// field states in reverse: this is a `newLibraryWithSource:` compile of a
    /// whole MSL program rather than one message send, and a caller that never
    /// records a count-limited draw — every offscreen probe and every test in
    /// this crate that opens a device to ask it something — should not pay for
    /// one at open. It is the same shape as `crcbl-dx12`'s
    /// `indirect_signature`.
    ///
    /// `None` means "not built yet", never "cannot be built": a compile that
    /// fails is reported to the caller that asked and nothing is cached, so the
    /// next call tries again and reports again rather than silently doing
    /// nothing.
    pack_pipeline: Option<Retained<ProtocolObject<dyn MTLComputePipelineState>>>,
    /// A timed empty compute pass needs a dispatch or Metal drops its samples.
    /// Compiled only when such a pass is actually closed.
    timestamp_noop: Option<Retained<ProtocolObject<dyn MTLComputePipelineState>>>,
}

impl DeviceState {
    /// Files every command buffer that has finished, and every failure among
    /// them. See [`crate::fault::sweep`].
    ///
    /// A method on the state rather than a call at each site, because
    /// `fault::sweep` borrows two of its fields at once and a `MutexGuard` will
    /// not split a borrow the way a `&mut DeviceState` does.
    pub(crate) fn sweep(&mut self) {
        crate::fault::sweep(&mut self.in_flight, &mut self.faults);
    }

    /// Adds one committed command buffer to the in-flight set, sweeping first.
    pub(crate) fn track(&mut self, command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>) {
        self.sweep();
        self.in_flight.push(command_buffer);
    }
}

/// A buffer handle resolved to everything a binding or a copy needs from it.
pub(crate) struct ResolvedBuffer {
    pub(crate) raw: Retained<ProtocolObject<dyn MTLBuffer>>,
    pub(crate) size: u64,
    pub(crate) location: MemoryLocation,
}

/// An image handle resolved to everything a copy or a pass needs from it.
pub(crate) struct ResolvedImage {
    pub(crate) raw: Retained<ProtocolObject<dyn MTLTexture>>,
    pub(crate) format: Format,
    pub(crate) image_type: ImageType,
}

/// The device's shared state.
pub(crate) struct DeviceInner {
    /// Obligation 1: a `Device` may outlive its `Instance`, so the instance's
    /// state — on Metal, the enumerated `MTLDevice` objects and the surface
    /// table — is kept alive here rather than borrowed. See [`InstanceInner`].
    ///
    /// It stopped being write-only with surfaces: `create_swapchain` resolves a
    /// [`SurfaceHandle`](crcbl_hal::SurfaceHandle) through it, which is how
    /// obligation 3's instance half — a surface from another instance is
    /// [`HalError::ForeignObject`] — is checked at all.
    pub(crate) instance: Arc<InstanceInner>,
    pub(crate) raw: Retained<ProtocolObject<dyn MTLDevice>>,
    /// The one queue. Metal has a single `MTLCommandQueue` type and no queue
    /// families, which is exactly why the seam's enum is named
    /// [`QueueKind`] rather than `QueueFamily`.
    pub(crate) queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    /// The always-pass, never-write `MTLDepthStencilState` that stands in for
    /// nil, and the reason `setDepthStencilState:` has no nil path at all:
    /// passing nil hangs Apple's paravirtual GPU. `crcbl_mtl::pipeline`'s
    /// [`default_depth_stencil_state`](crate::pipeline::default_depth_stencil_state)
    /// builds it and argues both halves — the hang, and why the substitution
    /// cannot change an image.
    ///
    /// **One object per device, created at open.** It is immutable, it is
    /// `Send + Sync` on its own (`objc2-metal` declares `MTLDepthStencilState`
    /// so), and every pipeline that needs it holds a `Retained` clone — so it
    /// outlives every encoder that binds it without living under `state`'s
    /// `Mutex` the way the tables do. Eager rather than `crcbl-dx12`'s
    /// create-on-first-use `indirect_signature`, because that cache is keyed on
    /// `(kind, stride)` and this is a single object with no key: there is
    /// nothing for a lazy path to decide, and the one message send belongs
    /// where its failure can still be reported as device creation failing.
    pub(crate) default_depth_stencil: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    pub(crate) caps: DeviceCaps,
    /// Says, once, that a present wait actually reached a drawable.
    ///
    /// Not inferable from anything else this device logs. `PRESENT_FEEDBACK` is
    /// unconditional on Metal, so its being advertised says nothing about
    /// whether a handler ever fired — and a `CAMetalLayer` with
    /// `displaySyncEnabled` already paces the loop to the display on its own,
    /// so a closed loop and a wait that answers immediately forever have the
    /// same frame time. `crcbl_mtl::swapchain`'s `wait_until_presented_impl` is
    /// where it is said, and `crcbl-vk` keeps the identical fact.
    pub(crate) first_present_wait: Once,
    /// The CPU/GPU clock pair this device opened with.
    ///
    /// Metal states no tick period — `sampleTimestamps:gpuTimestamp:` correlates
    /// the two clocks at the moment of asking rather than promising a rate — so
    /// a rate is what two correlations *differ* by, and this is the fixed end of
    /// that pair. `crate::query`'s `timestamp_nanos` takes the other end at the
    /// read and argues the arithmetic; taking this one at open is what makes the
    /// window every nanosecond the device has been alive, which is what makes
    /// the ratio accurate, and what makes two timestamps read in different calls
    /// comparable.
    pub(crate) timestamp_baseline: crate::query::Correlation,
    pub(crate) id: u64,
    /// This device's stamp on every handle it issues; see [`crate::handle`]
    /// for the handle tagging. Never zero.
    tag: u32,
    state: Mutex<DeviceState>,
    /// Notified, with `state` as its mutex, when held submissions are
    /// committed. See [`DeviceState::held`].
    released: Condvar,
}

// SAFETY: this is the marker impl the crate docs used to say a device slice
// would not need, and the reason it does is narrower than "Objective-C is not
// thread-safe".
//
// `MTLDevice`, `MTLCommandQueue`, `MTLDepthStencilState`, `MTLSamplerState`,
// `MTLLibrary`, `MTLFunction`, `MTLRenderPipelineState`,
// `MTLComputePipelineState`, `MTLEvent` and its subclass `MTLSharedEvent` are
// all declared `NSObjectProtocol + Send + Sync` in `objc2-metal` 0.3.2, so
// those values carry the markers themselves and are not why this impl exists.
// `MTLBuffer`, `MTLTexture`, `MTLCommandBuffer`, `MTLCounterSampleBuffer`,
// `CAMetalLayer` and `CAMetalDrawable` are not.
//
// **`MTLBuffer` and `MTLTexture`** inherit from `MTLResource`, which `objc2`
// leaves unmarked because `MTLBuffer::contents` hands out a raw pointer into
// the allocation and a binding cannot know what a user will do with it. This
// crate keeps that pointer under the state `Mutex`: `write_buffer`, readback
// polling, the visibility query read, the bindless table refill and the
// tests that read or poison a buffer in the state all use `contents` with
// the lock held, and the pointer never escapes. Bind group resolution and the
// table refill call `gpuAddress` with the lock held too. `create_buffer_impl`
// and `create_image_impl` build and label each object locally before inserting
// it into the state. Retained clones taken under the lock then leave it for
// encoder arguments (`set*Buffer:*`, `set*Texture:*`, pass attachments,
// `useResource:...`, copy and fill calls), for `MTLBuffer::length`, and for
// texture dimension, slice and kind getters in command recording and swapchain
// acquire (`width`, `height`, `depth`, `mipmapLevelCount`, `arrayLength`).
// `create_image_view` reads its source texture's properties and builds its
// view under the lock. Apple's `MTLTexture` overview says most of its
// characteristics, such as its size, type and pixel format, are immutable and
// only its pixel data is mutable; neither Apple page promises thread safety
// for these two objects, and `objc2-metal` 0.3.2 leaves both unmarked. That
// concurrent getter reads and encoder references on clones are sound beside
// other threads' reference to the same object is an assumption. Retain and
// release are atomic in the Objective-C runtime, so moving a `Retained`
// between threads and dropping it on another is sound on its own.
//
// **`MTLCommandBuffer`** is held in the command-buffer table, in
// `DeviceState::last_submission`, in `in_flight`, in
// `SemaphoreEntry::signalling`, in `ReadbackWait::Submission`, in
// `QuerySetEntry::last_submission` and in `DeviceState::held`. For those
// buffers every access — `enqueue`, `commit`, `status`, `error`,
// `encodeWaitForEvent:value:` and `encodeSignalEvent:value:` — happens with
// the `Mutex` held, so no two threads touch one at once. A held one is
// committed by whichever thread calls `signal_semaphore`, under that lock.
// `waitUntilCompleted` is the exception: `wait_semaphores_impl` and
// `wait_for_query_set` call it without the lock, on clones taken under it,
// because holding the lock would block the threads that submit and signal.
// Both first sleep on `DeviceInner::released` until the buffer is committed,
// as Metal asserts on that message to an uncommitted one. A command buffer
// being *recorded* lives in `MetalCommandEncoder` instead and never enters
// this table until `finish`, and that type carries its own marker impl with
// its own argument. Fresh local buffers outside the state are a separate case:
// `wait_idle_impl` in `device/submit.rs` commits and waits on its own command
// buffer, the present path in `swapchain.rs` commits a local one before
// `state.track` takes it, test-only `fault::Validated::drain` does the same as
// `wait_idle_impl`, and `submit_impl` makes its waits and signals buffers
// before taking the lock. No other thread can reach one of these until it is
// tracked or recorded, so it needs no lock. Apple's archived Metal Programming
// Guide says "Only one CPU thread can access a command buffer at time"
// (<https://developer.apple.com/library/archive/documentation/Miscellaneous/Conceptual/MetalProgrammingGuide/Cmd-Submiss/Cmd-Submiss.html>),
// which speaks against calling `waitUntilCompleted` beside those calls from
// another thread; `objc2-metal` 0.3.2 marks `MTLCommandQueue`
// `NSObjectProtocol + Send + Sync` and `MTLCommandBuffer` only
// `NSObjectProtocol`. It is an assumption this crate already made in
// `wait_semaphores_impl`, and `wait_for_query_set` now shares it.
//
// **`MTLCounterSampleBuffer`** is unmarked in `objc2-metal` too, like
// `MTLBuffer` and `MTLTexture`. It lives in the counter-sampled query-set
// entries. `query_results` calls `resolveCounterRange:` on it with the state
// `Mutex` held, as the visibility arm's `contents` copy does. Encoder-side
// uses run outside that lock on clones: a pass keeps one in `PassSamples` and
// names it in its pass descriptor's sample-buffer attachment, and
// `resolve_query_set_impl` passes a clone to the blit encoder's
// `resolveCounters:inRange:destinationBuffer:destinationOffset:`.
// `&mut self` on `MetalCommandEncoder` keeps one encoder's own recording on
// one thread, but it does not exclude a `query_results` on another thread
// resolving the same buffer, or a second encoder's pass or resolve naming it.
// Apple promises no thread safety for this object and `objc2-metal` leaves it
// unmarked, so that separation is an assumption. Creation builds the object
// locally before inserting it into the state. Retain and release are atomic.
//
// The swapchain's two Core Animation objects, unmarked in
// `objc2-quartz-core` 0.3.2, are used outside the state `Mutex` on purpose:
//
// * **`CAMetalLayer`** lives in `InstanceInner`'s surface table and every
//   swapchain entry. A clone is taken under the instance or state lock and
//   then `nextDrawable` — which can block — is called on it with the lock
//   released. `layer_surface_caps` reads `drawableSize` without the state
//   `Mutex`: `surface_caps_impl` calls it under the instance `surfaces` lock,
//   and `build_swapchain` calls it with no lock. Configuring the layer
//   (`setDevice:`, pixel format, framebuffer-only, opacity, drawable count,
//   display sync, size, name) happens before the swapchain is inserted or
//   rebuilt, outside the state lock too.
// * **`CAMetalDrawable`** is held between an acquire and its present. After
//   the lock is dropped, the acquire calls `texture`, then `width` and
//   `height` on that texture, and the present calls `addPresentedHandler:` on
//   the drawable and `presentDrawable:` on the fresh local command buffer,
//   passing the drawable. The presented handler itself runs later on Core
//   Animation's thread and touches only the Rust `PresentLedger`, as
//   `swapchain.rs`'s `attach_presented_handler` argues.
//
//   Apple's Swift interface marks `CAMetalLayer` `Sendable`, so its concurrent
//   use is not an assumption; `objc2-quartz-core` leaves it unmarked, so this
//   impl supplies the marker, and the thread-affinity limits below remain.
//   Apple's `CAMetalDrawable` and `MTLDrawable` pages list no such promise and
//   `objc2-quartz-core` leaves them unmarked: concurrent drawable messages —
//   the acquire's `texture` and dimension reads against
//   `addPresentedHandler:` and the handler's later run — are an assumption.
//   `crcbl-hal` promises nothing about two threads acquiring one swapchain,
//   or a reconfigure beside an acquire and two presents: its `Device` is
//   `Send + Sync` and its methods take `&self`, but `acquire_next_frame`
//   states no concurrency rule, and the 2026-09-06 decision to say an acquire
//   is not exclusive is unbuilt.
//
//   The thread-affinity half is discharged by what this crate does not do:
//   the only messages it ever sends a layer are the Metal-facing ones —
//   `setDevice:`, `setPixelFormat:`, `setFramebufferOnly:`, `setOpaque:`,
//   `setMaximumDrawableCount:`, `setDisplaySyncEnabled:`, `setDrawableSize:`,
//   `setName:`, `drawableSize` and `nextDrawable` — plus `texture` and
//   `addPresentedHandler:` on a drawable and `presentDrawable:` on a command
//   buffer. **No `NSView`, `NSWindow` or `NSScreen` is ever reached**, and
//   nothing walks a layer's `superlayer` or `delegate` to find one; those
//   are the genuinely main-thread-only objects, and touching one off the main
//   thread is what `crcbl_core::surface`'s thread-safety note is about.
//   Rendering to a `CAMetalLayer` from a thread other than the main one is
//   the ordinary Metal arrangement, and `wgpu-hal`'s Metal backend makes the
//   same assertion about the same object for the same reason.
//
//   The claim is deliberately **not** widened past that: the seam still
//   requires `create_surface` to be called from the window's own thread
//   (`Instance::create_surface` obligation 3), because retaining the layer is
//   a message send to an object the shell may still be constructing, and
//   nothing here can know that it is not.
//
// The two impls below rest on the state `Mutex` above and on the
// assumptions named above — the `waitUntilCompleted` call, buffer and
// texture clones outside the lock, counter sample buffer encoder uses, and the
// drawable messages outside the lock (with `CAMetalDrawable` unmarked where
// Apple's Swift marks the layer `Sendable`). The open questions and what
// would settle each are in `docs/backlog/gpu-metal-thread-safety-assumptions.md`.
unsafe impl Send for DeviceInner {}
// SAFETY: as above.
unsafe impl Sync for DeviceInner {}

impl core::fmt::Debug for DeviceInner {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DeviceInner")
            .field("id", &self.id)
            .field("geometry", &self.caps.geometry_path())
            .field("binding", &self.caps.binding_model())
            .field("lighting", &self.caps.lighting_path())
            .finish_non_exhaustive()
    }
}

/// The Metal implementation of [`Device`].
#[derive(Debug)]
pub struct MetalDevice {
    pub(crate) inner: Arc<DeviceInner>,
}

impl MetalDevice {
    pub(crate) fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.inner.state()
    }

    /// Stamps this device's tag into a handle its pools just issued.
    pub(crate) fn stamp<A, B>(&self, handle: Handle<A>) -> Handle<B> {
        stamp(&*self.inner, handle)
    }

    /// Registers the drawable a `nextDrawable` just handed back as an image and
    /// a whole-image view, and hands their two handles to the swapchain.
    ///
    /// **The view's texture is the drawable's own.** Metal has no separate view
    /// object — `newTextureViewWithPixelFormat:…` returns another `MTLTexture` —
    /// and the seam wants "a whole-image view of the image, in the swapchain's
    /// format", which the drawable's texture already is. Cutting a view would
    /// allocate an object per frame and additionally require
    /// `MTLTextureUsagePixelFormatView` on a texture Core Animation, not this
    /// backend, created.
    pub(crate) fn insert_drawable_rows(
        &self,
        state: &mut DeviceState,
        texture: &Retained<ProtocolObject<dyn MTLTexture>>,
        format: Format,
    ) -> (ImageHandle, ImageViewHandle) {
        let image = state.images.insert(ImageEntry {
            owner: self.inner.id,
            raw: texture.clone(),
            format,
            image_type: ImageType::D2,
            swapchain_owned: true,
        });
        let view = state.views.insert(ViewEntry {
            owner: self.inner.id,
            raw: texture.clone(),
            format,
            swapchain_owned: true,
        });
        (self.stamp(image), self.stamp(view))
    }

    /// Marks a ring image and its view as the swapchain's, so
    /// [`Device::destroy_image`] and [`Device::destroy_image_view`] leave them
    /// alone.
    pub(crate) fn mark_swapchain_owned(&self, image: ImageHandle, view: ImageViewHandle) {
        let mut state = self.state();
        if let Ok(local) = local_handle::<ImageEntry, _>("image", image, &*self.inner)
            && let Some(entry) = state.images.get_mut(local)
        {
            entry.swapchain_owned = true;
        }
        if let Ok(local) = local_handle::<ViewEntry, _>("image view", view, &*self.inner)
            && let Some(entry) = state.views.get_mut(local)
        {
            entry.swapchain_owned = true;
        }
    }

    /// Removes an image and its view, both of which the swapchain owns.
    ///
    /// This and the two below are the only paths that free a `swapchain_owned`
    /// row, which is what makes the flag a guard rather than a leak:
    /// `destroy_image` refuses, and none of these consults the flag at all.
    pub(crate) fn remove_swapchain_rows(
        &self,
        state: &mut DeviceState,
        rows: (ImageHandle, ImageViewHandle),
    ) {
        self.remove_swapchain_view(state, rows.1);
        self.remove_swapchain_image(state, rows.0);
    }

    /// [`remove_swapchain_rows`](Self::remove_swapchain_rows) for the image
    /// alone — the state a ring build is in when the *view* is what failed.
    pub(crate) fn remove_swapchain_image(&self, state: &mut DeviceState, image: ImageHandle) {
        remove_owned(&mut state.images, image, &*self.inner);
    }

    /// [`remove_swapchain_rows`](Self::remove_swapchain_rows) for the view
    /// alone.
    pub(crate) fn remove_swapchain_view(&self, state: &mut DeviceState, view: ImageViewHandle) {
        remove_owned(&mut state.views, view, &*self.inner);
    }
}

impl DeviceInner {
    /// Makes an otherwise empty timed compute encoder execute its timestamps.
    pub(crate) fn timestamp_noop(
        &self,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, HalError> {
        let mut state = self.state();
        if let Some(pipeline) = &state.timestamp_noop {
            return Ok(pipeline.clone());
        }
        // Backend-internal work with no resources or externally visible output.
        // Metal elides an encoder with no dispatch, even if it has timestamp
        // attachments or memory barriers. One thread preserves those writes.
        let source = NSString::from_str("kernel void crcbl_timestamp_noop() {}");
        let library = self
            .raw
            .newLibraryWithSource_options_error(&source, None)
            .map_err(|error| HalError::ShaderCompilation(error.to_string()))?;
        let function = library
            .newFunctionWithName(&NSString::from_str("crcbl_timestamp_noop"))
            .ok_or_else(|| HalError::ShaderCompilation("timestamp no-op entry missing".into()))?;
        let descriptor = MTLComputePipelineDescriptor::new();
        descriptor.setComputeFunction(Some(&function));
        descriptor.setLabel(Some(&NSString::from_str("crcbl timestamp no-op")));
        let pipeline = self
            .raw
            .newComputePipelineStateWithDescriptor_options_reflection_error(
                &descriptor,
                MTLPipelineOption::None,
                None,
            )
            .map_err(|error| HalError::PipelineCreation(error.to_string()))?;
        Ok(state.timestamp_noop.insert(pipeline).clone())
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Stamps this device's tag into a handle its pools just issued. See
    /// [`stamp`].
    pub(crate) fn stamp<A, B>(&self, handle: Handle<A>) -> Handle<B> {
        stamp(self, handle)
    }

    /// The compute pipeline `crcbl_mtl::indirect_count`'s packing kernel runs
    /// as, compiled on first use and kept for the device's life.
    ///
    /// See [`DeviceState::pack_pipeline`] for why it is lazy, and why a failure
    /// caches nothing.
    ///
    /// # Errors
    ///
    /// [`HalError::ShaderCompilation`] if Metal will not compile the embedded
    /// MSL or the kernel is not in the library it produced, and
    /// [`HalError::PipelineCreation`] if the pipeline state will not build or
    /// the kernel's own `maxTotalThreadsPerThreadgroup` is below the workgroup
    /// size the shader declares.
    pub(crate) fn pack_pipeline(
        &self,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, HalError> {
        let mut state = self.state();
        if let Some(pipeline) = state.pack_pipeline.as_ref() {
            return Ok(pipeline.clone());
        }
        let pipeline = build_pack_pipeline(&self.raw)?;
        Ok(state.pack_pipeline.insert(pipeline).clone())
    }
}

/// The refusal for work this backend does not serve, in one place so the voice
/// is uniform across the whole trait.
fn not_yet(what: &'static str) -> HalError {
    crate::MetalInstance::not_yet(what)
}

/// The other spelling of that [`HalError::Unsupported`] refusal; see
/// [`MetalInstance::unsupported`](crate::MetalInstance::unsupported).
fn unsupported(what: &'static str) -> HalError {
    crate::MetalInstance::unsupported(what)
}

/// Saturating `u64` → `NSUInteger`, for a length already bounds-checked against
/// a device limit.
pub(crate) fn to_ns(value: u64) -> NSUInteger {
    NSUInteger::try_from(value).unwrap_or(NSUInteger::MAX)
}

/// The label `crcbl_mtl::indirect_count`'s library and pipeline carry.
///
/// One string for both, because a GPU capture shows them together and "which
/// object is this" is answered by the class beside the name.
const PACK_LABEL: &str = "crcbl indirect-count args";

/// Compiles [`crate::indirect_count::PACK_MSL`] into the pipeline
/// [`DeviceInner::pack_pipeline`] caches.
///
/// **The descriptor form rather than `newComputePipelineStateWithFunction:`**,
/// for `crcbl_mtl::pipeline`'s reason: only the descriptor carries a label, and
/// this backend labels every object it can because a fault report names the
/// culprit by its label.
///
/// The last check is the one the seam's own compute pipelines get and this one
/// would otherwise skip: Metal derives a kernel's
/// `maxTotalThreadsPerThreadgroup` from its register use, and a dispatch that
/// exceeds it **raises** — which aborts the process rather than returning
/// something a caller could handle. The shader's workgroup size is 64, so no
/// device is expected to fail this; it is checked because "expected" is not
/// "enforced" and the failure mode is a dead process.
fn build_pack_pipeline(
    device: &ProtocolObject<dyn MTLDevice>,
) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, HalError> {
    let source = NSString::from_str(crate::indirect_count::PACK_MSL);
    let library = device
        .newLibraryWithSource_options_error(&source, None)
        .map_err(|error| {
            HalError::ShaderCompilation(format!(
                "MTLDevice::newLibraryWithSource:options:error: rejected the indirect-count \
                 packing kernel: {error}"
            ))
        })?;
    library.setLabel(Some(&NSString::from_str(PACK_LABEL)));
    let entry = crate::indirect_count::PACK_ENTRY;
    let function = library
        .newFunctionWithName(&NSString::from_str(entry))
        .ok_or_else(|| {
            HalError::ShaderCompilation(format!(
                "the indirect-count packing library has no function named `{entry}`; Metal \
                 resolves an entry point by name, and crcbl_mtl::indirect_count's own \
                 the_embedded_kernel_is_the_committed_artifact is what pins that name to the \
                 committed MSL"
            ))
        })?;
    let descriptor = MTLComputePipelineDescriptor::new();
    descriptor.setComputeFunction(Some(&function));
    descriptor.setLabel(Some(&NSString::from_str(PACK_LABEL)));
    let raw = device
        .newComputePipelineStateWithDescriptor_options_reflection_error(
            &descriptor,
            MTLPipelineOption::None,
            None,
        )
        .map_err(|error| {
            HalError::PipelineCreation(format!(
                "MTLDevice::newComputePipelineStateWithDescriptor:options:reflection:error: \
                 rejected the indirect-count packing kernel: {error}"
            ))
        })?;
    let declared = u64::from(crate::indirect_count::WORKGROUP_SIZE);
    let allowed = raw.maxTotalThreadsPerThreadgroup() as u64;
    if declared > allowed {
        return Err(HalError::PipelineCreation(format!(
            "the indirect-count packing kernel declares {declared} threads per threadgroup and \
             this device's maxTotalThreadsPerThreadgroup for it is {allowed} — Metal raises at \
             the dispatch rather than reporting it, and a raise aborts the process"
        )));
    }
    Ok(raw)
}

#[cfg(test)]
pub(crate) mod tests;
