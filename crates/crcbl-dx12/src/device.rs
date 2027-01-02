//! [`Dx12Device`]: one `ID3D12Device`, its queue, and the resource tables it
//! fills.
//!
//! The types and their tables are declared here. [`Device`] is implemented
//! in `seam`, and the longer bodies it calls live in the other modules below.
//!
//! # What this implements, and what it still refuses
//!
//! Buffers, images, image views, samplers, command buffers and readbacks —
//! created, destroyed, and looked up through generational handles — plus
//! [`Device::backend`], [`Device::caps`], [`Device::queue`],
//! [`Device::write_buffer`], [`Device::create_command_encoder`],
//! [`Device::submit`], [`Device::request_readback`], [`Device::poll_readback`]
//! and [`Device::wait_idle`], the synchronisation block — both semaphore kinds,
//! the waits and signals a submission carries, and the CPU-side read and
//! deadline wait — the query block: heaps of all three kinds, and both of the
//! seam's ways of reading one back — and the presentation block: swapchains,
//! acquire, present and
//! the present wait. **No entry point here refuses for want of work still to
//! come** — the mesh pipeline was the last, and the valued buffer fill that had
//! moved to the encoder left with the seam verb's `value`. What still answers
//! [`HalError::Unsupported`] is what D3D12 has no object for: a binary
//! semaphore's CPU-side value and wait, a statistics query set read back
//! through the seam's one word per query, and a timeline semaphore on a device
//! opened without the feature. Nothing here is a stub that reports success.
//!
//! The presentation block is **thin on purpose**: the DXGI calls live in
//! [`crate::swapchain`] and every decision that is arithmetic lives in
//! [`crate::present`], which is the only module in this crate a non-Windows
//! `cargo test` can execute. What is left to `swapchains` is the pool wiring —
//! a swapchain is device-scoped while the surface it names is instance-scoped,
//! which is `crcbl-hal`'s obligation 2 and the reason the two tables sit in
//! different structs.
//!
//! # One lock over every table
//!
//! The seam takes `&self` everywhere so a device can be shared behind an `Arc`,
//! which means a backend owes its own interior synchronisation. This one uses a
//! single [`Mutex`] over the four pools *and* the descriptor heaps, which is the
//! same call `crcbl-vk` and `crcbl-mtl` made and for the same reason: the
//! traffic is a few dozen operations per frame, and a lock-per-table scheme has
//! a deadlock-ordering problem to design before it has a contention problem to
//! solve. The descriptor allocator has to be inside it either way — creating a
//! view touches the image table and a heap in one step.
//!
//! **A pipeline compile runs outside it.** `Create*PipelineState` is where the
//! driver compiles the DXIL — one forward colour pipeline was measured at
//! 361 ms cold — and holding the lock across it serialised every compile and stalled
//! every other device call behind one. So the `create_*_pipeline` calls resolve
//! the layout and the modules under the lock, take a reference to each and
//! release it, compile, and retake it to insert. The module and layout tables
//! hold their entries in an [`Arc`] for this: the compile's clone keeps the
//! root signature and the DXIL bytes alive however soon another thread's
//! `destroy_*` drops the table's, so nothing has to be pinned the way
//! `crcbl-vk` pins its raw handles.
//!
//! # No `unsafe` marker impl, and this time the crate docs were right
//!
//! `crcbl-mtl` had to add one for its device, because `MTLBuffer` and
//! `MTLTexture` inherit from `MTLResource`, which objc2 leaves unmarked.
//! `windows-rs` declares `Send` **and** `Sync` for every interface this module
//! holds — `ID3D12Device`, `ID3D12CommandQueue`, `ID3D12Resource`,
//! `ID3D12DescriptorHeap` and `ID3D12Fence` — so the markers come from the
//! compiler rather than from an assertion written here, exactly as
//! `crcbl_dx12`'s crate docs predicted for this module. The one Win32 type that
//! is *not* `Send` is the event `HANDLE` a fence wait uses, and
//! [`Device::wait_idle`] creates and closes it inside the call rather than
//! storing it, so it never becomes this struct's problem.
//!
//! # `destroy_*` frees on the spot, and the retire queue is why that is sound
//!
//! A D3D12 command list does **not** retain the resources it references, so
//! releasing the last reference to one with work in flight is a use-after-free
//! in the driver — the gap command recording had to close. It is
//! discharged in [`crate::retire`], and the shape it took is *not* `crcbl-vk`'s:
//!
//! `crcbl_dx12::command`'s encoder takes its own reference to every resource it
//! records against, [`Device::submit`] parks that set on the retire queue keyed
//! on the fence value the submission signals, and the queue releases it once
//! `GetCompletedValue` has reached that value. So a resource stays alive because
//! the submission using it holds a reference, which is why every `destroy_*`
//! still drops the pool's reference immediately and needs no change.
//! `crcbl-vk` cannot do that — a `VkBuffer` has no refcount to hold — so its
//! queue keeps destroyed objects and re-keys them against each submission's
//! recorded handles instead.
//!
//! What the queue also holds is the `ID3D12GraphicsCommandList` and
//! `ID3D12CommandAllocator` themselves: `ExecuteCommandLists` does not retain
//! those either, and [`Device::destroy_command_buffer`] may arrive while the
//! list is still running.

use std::num::NonZeroU64;
use std::sync::{
    Arc,
    Mutex,
    MutexGuard,
};

use crcbl_core::Pool;
use crcbl_hal::{
    BufferHandle,
    DeviceCaps,
    Extent3d,
    Format,
    HalError,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    MemoryLocation,
    SemaphoreHandle,
    SemaphoreKind,
};
use windows::Win32::Foundation::E_OUTOFMEMORY;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    D3D12_GPU_DESCRIPTOR_HANDLE,
    D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE,
    D3D12_MEMORY_POOL_UNKNOWN,
    D3D12_QUERY_TYPE,
    D3D12_ROOT_PARAMETER_TYPE,
    ID3D12CommandAllocator,
    ID3D12CommandQueue,
    ID3D12CommandSignature,
    ID3D12DescriptorHeap,
    ID3D12Device,
    ID3D12Fence,
    ID3D12GraphicsCommandList,
    ID3D12Object,
    ID3D12PipelineState,
    ID3D12QueryHeap,
    ID3D12Resource,
    ID3D12RootSignature,
};
use windows::core::PCWSTR;

use crate::binding::{
    BindGroupLayoutRecord,
    BindGroupRecord,
    VisibleHeaps,
};
use crate::descriptor::{
    Descriptors,
    Slot,
};
use crate::draw::IndirectKind;
use crate::dxil::{
    Dxil,
    ShaderModuleEntry,
};
use crate::handle::{
    Owned,
    Owner,
};
use crate::instance::InstanceInner;
use crate::pipeline::{
    ComputePipelineEntry,
    GraphicsPipelineEntry,
    PipelineLayoutEntry,
};
use crate::query::QueryLayout;
use crate::retire::RetireQueue;
use crate::swapchain::SwapchainEntry;
use crate::{
    debug,
    resolve,
};

#[cfg(doc)]
use crate::{
    adapter,
    buffer,
    conv,
    pipeline,
    query,
    sync,
};
#[cfg(doc)]
use crcbl_hal::{
    Capability,
    Device,
    Features,
    ReadbackDesc,
};

mod bindings;
mod open;
mod pipelines;
mod queries;
mod readback;
mod reclaim;
mod refs;
mod resources;
mod seam;
mod semaphores;
mod submit;
mod support;
mod swapchains;
mod teardown;

#[cfg(test)]
use pipelines::during_next_pipeline_compile;

/// Node mask naming the single adapter node the seam models.
///
/// `crcbl-hal` has no multi-adapter vocabulary at all, so a linked-node rig is
/// described as its first node rather than wrongly. D3D12 wants a *mask* for
/// creation and visibility, not the index `D3D12_FEATURE_DATA_ARCHITECTURE1`
/// takes, which is why this is a bit and not a zero.
const FIRST_NODE: u32 = 1;

/// How many zeroed bytes [`DeviceInner::zero`] holds.
///
/// D3D12 has no `vkCmdFillBuffer`, so
/// `crate::command`'s `clear_buffer` writes zero by copying out of that resource
/// in a loop of `ceil(size / ZERO_SOURCE_BYTES)` steps. That makes this number a
/// straight trade with two sides: every device that opens pays it once in device
/// memory whether it ever fills anything or not, and every fill longer than it
/// pays one `CopyBufferRegion` per chunk.
///
/// A quarter of a megabyte is where `wgpu-hal`'s dx12 backend settles the same
/// trade. It is a whole number of the 64 KiB blocks D3D12 aligns a committed
/// buffer to, so nothing is rounded away; and the fills this seam exists for —
/// an indirect count buffer, a handful of counter words — are one copy at any
/// size worth choosing, which is what leaves the memory side free to be the
/// modest number.
pub(crate) const ZERO_SOURCE_BYTES: u64 = 256 << 10;

macro_rules! owned {
    ($($ty:ty),+ $(,)?) => {
        $(impl Owned for $ty {
            fn owner(&self) -> u64 {
                self.owner
            }
        })+
    };
}

/// A buffer, its size and where its memory lives.
///
/// `location` is kept rather than re-derived from the resource: D3D12 will
/// answer `GetHeapProperties`, but that is a call across the ABI to learn
/// something this crate already decided, and `request_readback` will need to
/// tell the two host-visible heaps apart.
#[derive(Debug)]
struct BufferEntry {
    owner: u64,
    raw: ID3D12Resource,
    /// The size the caller asked for, which is the only size the seam knows —
    /// every bounds check a write, a copy or a binding makes is against this.
    size: u64,
    /// The bytes the resource actually occupies, which is `size` rounded up for
    /// a buffer that may be bound as a constant buffer. See
    /// [`buffer::allocation_size`]; a constant buffer view is the one descriptor
    /// allowed to read past `size`, into padding nothing else can observe.
    allocation: u64,
    location: MemoryLocation,
}

/// An image, plus everything a view of it has to be checked against.
///
/// The seam-side [`Format`] is kept rather than the `DXGI_FORMAT`, because a
/// sampled depth image's resource format is *typeless* — see
/// [`conv::resource_format`] — so comparing DXGI formats would compare a view's
/// concrete format against a storage format that deliberately has no type.
#[derive(Debug)]
struct ImageEntry {
    owner: u64,
    raw: ID3D12Resource,
    format: Format,
    image_type: ImageType,
    usage: ImageUsage,
    /// The extent at mip zero, kept because a copy's footprint and its bounds
    /// check are both derived from it and `GetDesc` is a call across the ABI to
    /// learn something this crate already decided.
    extent: Extent3d,
    mip_levels: u32,
    /// Array layers, or depth slices for a volume — the two readings of
    /// [`Extent3d::depth_or_layers`](crcbl_hal::Extent3d::depth_or_layers), kept
    /// as one number because a view addresses both through the same
    /// `FirstArraySlice`/`FirstWSlice` pair and the seam names both
    /// `base_layer`.
    slices: u32,
    samples: u32,
}

/// The descriptors one image view owns.
///
/// Several, because D3D12 has no view object: a texture that is sampled and
/// rendered to needs a shader resource view *and* a render target view, written
/// into two different heaps. See [`crate::view`].
///
/// A depth attachment owns two descriptors of the same kind, differing only in
/// their read-only flags, because those flags are part of the descriptor and
/// the render pass declares its intent only when it binds.
#[derive(Clone, Copy, Debug, Default)]
struct ViewDescriptors {
    shader_resource: Option<Slot>,
    unordered_access: Option<Slot>,
    render_target: Option<Slot>,
    depth_stencil: Option<Slot>,
    depth_stencil_read_only: Option<Slot>,
}

/// An image view: the descriptors it wrote, and the resource they point into.
#[derive(Debug)]
struct ViewEntry {
    owner: u64,
    descriptors: ViewDescriptors,
    /// What this view's attachment descriptor addresses, computed once while
    /// `create_image_view` still holds the image's geometry.
    ///
    /// Kept so a render pass can ask what the view covers without resolving the
    /// image handle it was never given: the format, so a depth-stencil clear
    /// knows whether there is a stencil plane, and the sample count, extent and
    /// subresource indices, so a colour attachment's resolve view can be turned
    /// into `ResolveSubresource` calls. See [`crate::resolve`].
    attached: resolve::Attachment,
    /// Held so the resource cannot outlive its own descriptors. The seam already
    /// obliges a caller to destroy every view before its image, but a descriptor
    /// is a raw address into a freed resource if it does not, and a refcount is
    /// cheaper than the debugging.
    image: ID3D12Resource,
}

/// A sampler: one descriptor in the sampler heap.
#[derive(Debug)]
struct SamplerEntry {
    owner: u64,
    slot: Slot,
}

/// A finished command buffer: what runs, and everything it needs alive.
#[derive(Debug)]
pub(crate) struct CommandBufferEntry {
    pub(crate) owner: u64,
    /// The allocator holding the recorded commands. Released with the list,
    /// never before it: the list's memory *is* the allocator's.
    pub(crate) allocator: ID3D12CommandAllocator,
    pub(crate) list: ID3D12GraphicsCommandList,
    /// Every resource the recorded commands name. See [`crate::retire`].
    pub(crate) retained: Vec<ID3D12Resource>,
    /// Every query heap the recorded commands name, held for the same reason
    /// and separately because it is a different interface. See
    /// [`Retired::QueryHeap`].
    pub(crate) query_heaps: Vec<ID3D12QueryHeap>,
    /// Every statistics query the recorded passes counted into, and whether
    /// each count is void; applied to the sets when this is submitted.
    pub(crate) counted: Vec<crate::command::CountedQuery>,
}

/// An in-flight readback request.
#[derive(Debug)]
struct ReadbackEntry {
    owner: u64,
    /// Stored as a handle so it is re-resolved at poll time. A buffer destroyed
    /// between the request and the poll then fails lookup rather than having its
    /// freed mapping read.
    buffer: BufferHandle,
    offset: u64,
    size: u64,
    wait: ReadbackWait,
}

/// The completion point a readback observes.
///
/// Two arms because the seam has two: [`ReadbackDesc::after`] names a caller's
/// timeline, and its absence means "everything submitted to this device before
/// the request". `crcbl-mtl` splits the same call the same way.
#[derive(Clone, Copy, Debug)]
enum ReadbackWait {
    /// The highest device-fence value handed out when
    /// [`Device::request_readback`] was called, which is exactly "everything
    /// submitted to this device before this call" and needs no synchronisation
    /// object at all.
    Submission(u64),
    /// A caller's timeline semaphore reaching a value.
    ///
    /// Stored as a handle rather than as the fence, for the reason `buffer`
    /// above is: a semaphore destroyed between the request and the poll then
    /// fails lookup instead of being observed through a reference this entry
    /// kept alive behind the caller's back.
    Timeline {
        semaphore: SemaphoreHandle,
        value: u64,
    },
}

/// Something a submission still needs, held until its fence value passes.
///
/// Release is [`Drop`], because every arm is a refcounted COM interface — which
/// is the whole reason [`crate::retire`]'s queue needs no destroy callback.
#[derive(Debug)]
pub(crate) enum Retired {
    /// A resource a recorded command names.
    ///
    /// Held rather than read — releasing it is the whole job, and the release is
    /// this value's own `Drop`. That is why the field carries the leading
    /// underscore this crate uses everywhere it keeps an interface alive without
    /// reading it back.
    Resource { _raw: ID3D12Resource },
    /// The list and the allocator its commands live in, together because
    /// neither is meaningful without the other: the list's memory *is* the
    /// allocator's.
    Recording {
        _list: ID3D12GraphicsCommandList,
        _allocator: ID3D12CommandAllocator,
    },
    /// A destroyed semaphore's fence, held until the queue has reached the
    /// operations that name it. See [`Device::destroy_semaphore`].
    Semaphore { _raw: ID3D12Fence },
    /// A query heap a recorded command names.
    ///
    /// Apart from [`Resource`](Self::Resource) because a query heap is **not**
    /// an `ID3D12Resource` — it is its own interface with no resource states, no
    /// GPU virtual address and no place in `CommandBufferEntry::retained`. It
    /// needs the same treatment all the same: `EndQuery` and `ResolveQueryData`
    /// capture the heap at record time and the list retains nothing, so a set
    /// destroyed while a submission naming it is in flight is the same
    /// use-after-free every resource here is parked against.
    QueryHeap { _raw: ID3D12QueryHeap },
}

/// A query set: the heap the GPU writes into, and the buffer a read comes back
/// through.
///
/// # Why a query set owns a buffer nothing above the seam asked for
///
/// **D3D12 has no CPU-side read of a query heap.** `ID3D12QueryHeap` cannot be
/// mapped, has no `GetData`, and exposes nothing but its own creation: the only
/// way a result leaves it is `ResolveQueryData`, which is a *command list* call
/// writing into a buffer resource. `vkGetQueryPoolResults` and
/// `MTLCounterSampleBuffer`'s `resolveCounterRange:` are both device-side calls
/// with no encoder, and [`Device::query_results`] is shaped like them — so this
/// backend is the one that has to supply the buffer and the submission
/// underneath, and this field is that buffer.
///
/// It sits on the readback heap, whose resources are created in
/// `D3D12_RESOURCE_STATE_COPY_DEST` and can never leave it — which is exactly
/// the state `ResolveQueryData` requires of a destination, so the resolve needs
/// no barrier and the map afterwards needs no copy.
///
/// **The resolve into it is recorded by the list that wrote the queries**, at
/// its end — see `crate::command::WrittenQueries` — so `query_results` has no
/// submission of its own to make. It waits for
/// [`last_submission`](Self::last_submission) and maps.
///
/// The cost is one committed resource per query set, sized by
/// [`query::resolve_buffer_bytes`]. Created with the set rather than on first
/// read: [`Capability::TimestampQuery`] names `query_results` as part of what
/// the capability *is*, so a timestamp set that is never read that way is the
/// exception rather than the case worth deferring an allocation for.
#[derive(Debug)]
struct QuerySetEntry {
    owner: u64,
    raw: ID3D12QueryHeap,
    /// What one query resolves as: the kind the set was created for, and for a
    /// statistics set which structure this device resolves it into.
    layout: QueryLayout,
    /// The type every `BeginQuery`, `EndQuery` and `ResolveQueryData` on this
    /// heap names. Kept beside `layout` rather than re-derived at each call,
    /// because [`conv::query_types`] returns it with the heap type it must agree
    /// with.
    query_type: D3D12_QUERY_TYPE,
    count: u32,
    /// Per query of a statistics set, whether the submission that last counted
    /// into it counted after a draw that ends counting on this driver, so its
    /// result is no count at all; empty for any other set. See
    /// `crate::command::CountedQuery`.
    void: Vec<bool>,
    /// The readback buffer [`Device::query_results`] resolves into.
    ///
    /// A seam handle rather than the resource, so the destination is allocated,
    /// labelled, bounds-checked and released by exactly the code every other
    /// buffer on this device is — and so a set destroyed while a read of it is
    /// in flight frees its pool slot rather than leaking one. See above for why
    /// a query set owns a buffer at all.
    resolve: BufferHandle,
    /// The device-fence value of the latest submission whose command buffers
    /// name this set, or zero if none has.
    ///
    /// What [`Device::query_results`] waits for, and all it waits for: that
    /// submission's own lists resolved its queries into
    /// [`resolve`](Self::resolve), and the queue is in order, so once the fence
    /// passes this value the buffer holds every result any submission wrote.
    /// Waiting on the fence's *latest* value instead is what made each read
    /// drain every frame submitted after the one being read. `crcbl-vk` keeps
    /// the same number, under the same name, for the same read.
    last_submission: u64,
}

/// What [`crate::command`] needs to know about a query set.
///
/// A copy of the fields rather than a borrow, for the reason [`BufferRef`] is:
/// the encoder resolves handles with the device lock held and records without
/// it.
#[derive(Debug)]
pub(crate) struct QuerySetRef {
    pub(crate) raw: ID3D12QueryHeap,
    pub(crate) layout: QueryLayout,
    pub(crate) query_type: D3D12_QUERY_TYPE,
    pub(crate) count: u32,
    /// The set's readback buffer, which the encoder resolves every query it
    /// wrote into. See `crate::command::WrittenQueries`.
    pub(crate) resolve: ID3D12Resource,
}

/// A semaphore: an `ID3D12Fence` either way, and `kind` is what tells them
/// apart.
///
/// D3D12 has one synchronisation primitive rather than Vulkan's two, so the
/// seam's binary semaphore is the same object used one-shot — the shape
/// `crcbl-mtl` arrived at from the other direction, where `MTLSharedEvent` and
/// `MTLEvent` are two types and the *timeline* half is the one with extra
/// methods.
#[derive(Debug)]
struct SemaphoreEntry {
    owner: u64,
    raw: ID3D12Fence,
    kind: SemaphoreKind,
    /// The highest value **submitted** so far, which is not the same as the
    /// highest reached: a `Signal` sits in the queue until the GPU gets to it.
    /// The monotonicity check has to compare against this, or two submissions
    /// in flight can signal the same value and the second wait is satisfied by
    /// the first submission's work.
    ///
    /// The same rule makes it the ceiling of an honest reading: a fence that
    /// reads past it was set by nothing this crate issued, which is
    /// [`sync::fence_reading`]'s device-removed case.
    ///
    /// It is also what a binary semaphore's wait and signal are *made of*: the
    /// seam says a binary semaphore's `value` field is ignored, so a signal
    /// takes the next integer and a wait takes the one most recently handed
    /// out.
    submitted: u64,
}

owned!(
    BufferEntry,
    ImageEntry,
    ViewEntry,
    SamplerEntry,
    CommandBufferEntry,
    ReadbackEntry,
    SemaphoreEntry,
    QuerySetEntry,
);

/// Every table the device owns, behind one lock.
#[derive(Debug)]
pub(crate) struct DeviceState {
    buffers: Pool<BufferEntry>,
    images: Pool<ImageEntry>,
    views: Pool<ViewEntry>,
    samplers: Pool<SamplerEntry>,
    command_buffers: Pool<CommandBufferEntry>,
    readbacks: Pool<ReadbackEntry>,
    semaphores: Pool<SemaphoreEntry>,
    query_sets: Pool<QuerySetEntry>,
    /// Shared, as `pipeline_layouts` is, so a pipeline compile can hold the
    /// entry it reads after releasing the lock; see the module docs.
    shader_modules: Pool<Arc<ShaderModuleEntry>>,
    bind_group_layouts: Pool<BindGroupLayoutRecord>,
    bind_groups: Pool<BindGroupRecord>,
    pipeline_layouts: Pool<Arc<PipelineLayoutEntry>>,
    graphics_pipelines: Pool<GraphicsPipelineEntry>,
    compute_pipelines: Pool<ComputePipelineEntry>,
    /// Swapchains are **device**-scoped while the surfaces they present to are
    /// instance-scoped, which is `crcbl-hal`'s obligation 2 and the reason this
    /// pool is here and `crate::instance`'s surface pool is not.
    swapchains: Pool<SwapchainEntry>,
    descriptors: Descriptors,
    /// The shader-visible heaps a root signature binds against, which
    /// `crate::descriptor` deliberately never creates. See `crate::binding`.
    visible: VisibleHeaps,
    retire: RetireQueue<Retired>,
    /// The command signatures `ExecuteIndirect` reads its arguments through,
    /// created on first use and keyed by what each describes.
    ///
    /// One per `(kind, stride)` rather than one per device: a signature
    /// describes an argument *layout* — a fixed structure, no root arguments —
    /// so every call sharing a layout and a stride can share the object, and a
    /// device that records no indirect work creates none. The stride is part of
    /// the key because D3D12 puts `ByteStride` on the signature rather than on
    /// the call; see [`crate::draw`].
    ///
    /// A `Vec` rather than a map: three kinds, and one stride each for every
    /// caller that packs its arguments tightly.
    signatures: Vec<(IndirectKind, u32, ID3D12CommandSignature)>,
    /// The last fence value handed out, by [`Device::submit`] or
    /// [`Device::wait_idle`].
    ///
    /// **The lock is what makes the fence monotonic, and an atomic counter is
    /// not enough.** Reserving under an atomic gives two concurrent callers two
    /// distinct values, but nothing then orders the two `Signal` calls: the one
    /// holding the higher value can reach the queue first, so the fence is set
    /// to that value and then back down to the lower one. The caller that
    /// reserved the higher value samples the fence *after* the drop, sees less
    /// than its own value, arms an event for a value nothing will signal again,
    /// and blocks on it forever.
    ///
    /// One counter for both calls rather than two, because they are the same
    /// question — how much work has been issued — and two counters on one fence
    /// would be two sequences interleaved on one monotonic number.
    next_fence_value: u64,
}

/// The device's shared state.
///
/// No `unsafe impl Send`/`Sync`: every field is either plain data or a
/// `windows-rs` interface the bindings already declare both for. See the module
/// docs.
pub(crate) struct DeviceInner {
    /// Obligation 1: a `Device` may outlive its `Instance`, so the instance's
    /// state — the DXGI factory, the enumerated adapters and the surface table
    /// — is kept alive here rather than borrowed. See [`InstanceInner`].
    ///
    /// Read as well as held, for the swapchains' sake: obligation 2 makes a
    /// surface instance-scoped, so `create_swapchain` resolves its handle
    /// through here rather than through any table of its own.
    pub(crate) instance: Arc<InstanceInner>,
    pub(crate) raw: ID3D12Device,
    /// The one queue, `D3D12_COMMAND_LIST_TYPE_DIRECT`, which accepts graphics,
    /// compute and copy work. The compute and copy queue *types* are exactly
    /// [`Features::ASYNC_COMPUTE_QUEUE`] and [`Features::TRANSFER_QUEUE`], and
    /// neither is reported, so neither is created.
    queue: ID3D12CommandQueue,
    /// The one fence every submission and every wait moves. One per device
    /// rather than one per call: a fence is a monotonic counter and reusing it
    /// is what makes each wait cheaper than the `CreateFence` it would otherwise
    /// need — and it is what lets [`crate::retire`] key on a single number.
    ///
    /// The value it is being driven towards lives in
    /// [`DeviceState::next_fence_value`], because ordering the signals needs a
    /// lock and this device already has exactly one.
    fence: ID3D12Fence,
    pub(crate) caps: DeviceCaps,
    /// Ticks per second of the timestamp clock behind [`DeviceInner::queue`],
    /// from `ID3D12CommandQueue::GetTimestampFrequency`. Never zero — see
    /// [`query::timestamp_frequency`].
    ///
    /// **Not in [`DeviceInner::caps`], because the seam has no field for it and
    /// should not.** D3D12 describes a timestamp as a frequency and Vulkan as
    /// its reciprocal, while Metal has no fixed period at all and WebGPU
    /// reports nanoseconds outright — so the number stays inside the backend
    /// that has it, and [`Device::query_results`] spends it turning a read into
    /// the nanoseconds the seam asks for.
    timestamp_frequency: NonZeroU64,
    /// Whether [`MemoryLocation::HostUpload`] buffers go on the GPU upload heap
    /// rather than the upload heap; see [`conv::heap_type`]. Asked of this
    /// device when it opens, through [`adapter::gpu_upload_heap`].
    pub(crate) gpu_upload_heap: bool,
    /// Whether a statistics set's heap is `_PIPELINE_STATISTICS1`, which counts
    /// the amplification and mesh stages too. Asked of this device when it
    /// opens, through [`adapter::mesh_statistics`]; see [`QueryLayout`].
    mesh_statistics: bool,
    /// Whether a draw through an amplification stage ends statistics counting
    /// for the rest of its command list on this adapter: AMD hardware, see
    /// `crate::command::CountedQuery`.
    pub(crate) task_draws_end_counting: bool,
    /// What a mesh pipeline with no fragment stage draws with in place of a
    /// null pixel shader, on a software adapter only: WARP removes the device
    /// for a mesh pipeline whose pixel shader is null. See
    /// [`pipeline::mesh`]. `None` on hardware, which keeps the null shader.
    /// See `docs/known-issues.md`,
    /// "WARP removes the device on a mesh pipeline with no pixel shader".
    null_pixel: Option<Dxil>,
    /// [`ZERO_SOURCE_BYTES`] of zeroes on the default heap: the source every
    /// `clear_buffer` copies out of.
    ///
    /// One per device, created here rather than per call, because a fill is on
    /// the frame path and `CreateCommittedResource` is not — and because the
    /// alternative is an allocation inside a recording method that has nowhere
    /// to report a failure.
    ///
    /// **Nothing ever writes it.** `CreateCommittedResource` zeroes a resource
    /// unless it is passed `D3D12_HEAP_FLAG_CREATE_NOT_ZEROED`, which
    /// `open::zero_source` deliberately does not, so the guarantee comes from the
    /// runtime rather than from an upload this backend would have to record —
    /// there is no CPU route into a default-heap resource anyway.
    pub(crate) zero: ID3D12Resource,
    /// Which device this is, and the tag it stamps into every handle it issues.
    /// See [`crate::handle`].
    pub(crate) owner: Owner,
    state: Mutex<DeviceState>,
    /// Writes what the debug layer stored against this device to the log once
    /// everything above has been released.
    ///
    /// **Last, and the order is the point.** Fields drop in declaration order,
    /// so by the time this one does, `raw`, the queue and every pool in
    /// `state` are gone, and only the info-queue reference this holds keeps the
    /// D3D12 device object alive — so anything the layer said about the
    /// teardown itself is in the log too. See [`debug::TeardownLog`].
    _teardown: debug::TeardownLog,
}

impl core::fmt::Debug for DeviceInner {
    /// The interfaces underneath print as raw pointers and say nothing a reader
    /// wants, so only the device's own identity is shown.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DeviceInner")
            .field("id", &self.owner.id)
            .field("geometry", &self.caps.geometry_path())
            .field("binding", &self.caps.binding_model())
            .field("lighting", &self.caps.lighting_path())
            .finish_non_exhaustive()
    }
}

/// What [`crate::command`] needs to know about a buffer.
///
/// A copy of the fields rather than a borrow of the table entry, because the
/// device lock has to be released before the encoder records: holding it across
/// a recording call would put a `MutexGuard` inside an encoder that the seam
/// says may be moved to a worker thread.
#[derive(Debug)]
pub(crate) struct BufferRef {
    pub(crate) raw: ID3D12Resource,
    pub(crate) size: u64,
    pub(crate) location: MemoryLocation,
}

/// What [`crate::command`] needs to know about an image.
#[derive(Debug)]
pub(crate) struct ImageRef {
    pub(crate) raw: ID3D12Resource,
    pub(crate) format: Format,
    pub(crate) image_type: ImageType,
    pub(crate) extent: Extent3d,
    pub(crate) mip_levels: u32,
    /// Array layers, or depth slices for a volume — see [`ImageEntry::slices`].
    pub(crate) slices: u32,
    /// Samples per texel. Read by the image-to-image copy, which D3D12 requires
    /// to name two resources of the same sample count — the differing-count copy
    /// is `ResolveSubresource` and a different call.
    pub(crate) samples: u32,
}

/// A graphics pipeline resolved to everything the command list must be told.
///
/// The root signature travels with the pipeline because `SetPipelineState` does
/// not set one — a command list carries its own — so binding a pipeline is two
/// calls, and the encoder has only the pipeline handle to reach the second from.
#[derive(Debug)]
pub(crate) struct BoundPipeline {
    pub(crate) raw: ID3D12PipelineState,
    pub(crate) root_signature: ID3D12RootSignature,
    /// `None` for a mesh pipeline; see
    /// [`GraphicsPipelineEntry::topology`](crate::pipeline::GraphicsPipelineEntry::topology).
    pub(crate) topology: Option<D3D_PRIMITIVE_TOPOLOGY>,
    /// See [`GraphicsPipelineEntry::amplified`](crate::pipeline::GraphicsPipelineEntry::amplified).
    pub(crate) amplified: bool,
}

/// A compute pipeline resolved to what the command list must be told.
///
/// The same pair as [`BoundPipeline`] and for the same reason, minus the piece
/// of graphics state D3D12 keeps outside a pipeline state object: a dispatch has
/// no topology.
#[derive(Debug)]
pub(crate) struct BoundCompute {
    pub(crate) raw: ID3D12PipelineState,
    pub(crate) root_signature: ID3D12RootSignature,
}

/// A bind group resolved to the root parameters and GPU addresses it binds.
#[derive(Debug)]
pub(crate) struct BoundGroup {
    /// The shader-visible heaps that must be bound before the table is. Set on
    /// every `bind_group` rather than once, because a command list's heaps are
    /// state a later `Reset` clears and this backend has no frame loop to hang
    /// the one call on.
    pub(crate) heaps: Vec<Option<ID3D12DescriptorHeap>>,
    /// `(root parameter index, table base)` for the CBV/SRV/UAV table.
    pub(crate) views: Option<(u32, D3D12_GPU_DESCRIPTOR_HANDLE)>,
    /// The same for the sampler table.
    pub(crate) samplers: Option<(u32, D3D12_GPU_DESCRIPTOR_HANDLE)>,
    /// One root descriptor per dynamic binding, with its offset already applied.
    pub(crate) roots: Vec<BoundRoot>,
    /// The resources the group's descriptors point into that the encoder does
    /// not already hold, so it can take a reference for the length of the
    /// submission: the group's whole list past the `held` prefix
    /// [`DeviceInner::bind_group`] was given.
    pub(crate) retained: Vec<ID3D12Resource>,
    /// The pipeline layout's root signature, which every parameter index above
    /// is an index into — set by the encoder when no pipeline has set one.
    pub(crate) root_signature: ID3D12RootSignature,
}

/// One root descriptor a bind sets: which parameter, which call, which address.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoundRoot {
    pub(crate) parameter: u32,
    /// Which of `SetGraphicsRootConstantBufferView`'s family the address goes
    /// to. A root descriptor's type is part of the signature, so setting a CBV's
    /// address through the SRV call is a mismatch D3D12's debug layer reports
    /// and a release runtime does not.
    pub(crate) parameter_type: D3D12_ROOT_PARAMETER_TYPE,
    /// The buffer's GPU virtual address, plus the entry's offset, plus the
    /// dynamic one.
    pub(crate) address: u64,
}

/// A render pass attachment: its descriptor, the resource behind it, and what
/// the descriptor addresses.
///
/// The format lives in [`attached`](Self::attached) rather than beside it, so
/// there is one copy of it and not two that can disagree.
#[derive(Debug)]
pub(crate) struct AttachmentRef {
    pub(crate) descriptor: D3D12_CPU_DESCRIPTOR_HANDLE,
    pub(crate) image: ID3D12Resource,
    pub(crate) attached: resolve::Attachment,
}

impl DeviceInner {
    pub(crate) fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Puts a debug name on a D3D12 object, for PIX and the debug layer.
///
/// A failure is logged and not propagated: a name is a diagnostic, and losing
/// the whole resource because the driver would not take one would be absurd.
fn label_object(object: &ID3D12Object, label: &str) {
    // `SetName` takes a NUL-terminated UTF-16 string and copies it, so the
    // buffer only has to outlive the call.
    let wide: Vec<u16> = label.encode_utf16().chain(core::iter::once(0)).collect();
    // SAFETY: `object` is a live COM interface this crate owns a reference to,
    // and `wide` is a NUL-terminated UTF-16 buffer that outlives the call — it
    // is dropped at the end of this function, after `SetName` has returned and
    // copied it.
    if let Err(error) = unsafe { object.SetName(PCWSTR::from_raw(wide.as_ptr())) } {
        crcbl_core::log::debug!("crcbl-dx12: could not name an object \"{label}\": {error}");
    }
}

/// The heap properties for a standard heap, one [`conv::heap_type`] chose.
fn heap_properties(heap: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: heap,
        // Both are `UNKNOWN` for every heap type except `CUSTOM`, which this
        // backend never asks for — D3D12 derives them from the heap type and
        // rejects a non-`UNKNOWN` value beside a standard one.
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: FIRST_NODE,
        VisibleNodeMask: FIRST_NODE,
    }
}

/// Turns a resource-creation failure into the seam's word for it.
///
/// Only `E_OUTOFMEMORY` becomes [`HalError::OutOfDeviceMemory`]. Everything else
/// keeps the driver's message, because the other failures here are descriptor
/// bugs — an illegal flag for a heap type, a dimension past the device's
/// ceiling — and reporting them as an allocation failure would send a reader
/// looking for memory pressure that is not there.
///
/// **The device is taken so the message can carry a diagnosis.** A creation
/// call is where a device that was broken *earlier* first reports itself, and
/// `DXGI_ERROR_DEVICE_REMOVED` alone names neither the offending call nor the
/// mistake — [`crate::debug`]'s `diagnosis` is what adds
/// `GetDeviceRemovedReason`'s answer and the debug layer's messages, and the
/// empty string when there is nothing wrong with the device at all.
fn creation_error(device: &ID3D12Device, what: &str, error: &windows::core::Error) -> HalError {
    if error.code() == E_OUTOFMEMORY {
        HalError::OutOfDeviceMemory
    } else {
        HalError::Backend(format!(
            "{what} failed: {error}{}",
            debug::diagnosis(device)
        ))
    }
}

/// The D3D12 implementation of [`Device`].
#[derive(Debug)]
pub struct Dx12Device {
    inner: Arc<DeviceInner>,
}

impl Dx12Device {
    fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.inner.state()
    }

    /// The `ID3D12Device` underneath, for the tests that need to build
    /// something against it directly.
    #[cfg(test)]
    pub(crate) fn raw(&self) -> &ID3D12Device {
        &self.inner.raw
    }
}

/// Resolves a seam subresource count against the object's real extent.
///
/// [`ImageSubresourceRange::ALL`] means "every remaining one", and a count that
/// runs past the end is clamped rather than refused — the request is
/// satisfiable, just wider than the object, and D3D12 would read the raw number
/// as a real count of levels that do not exist.
fn resolve_count(requested: u32, base: u32, total: u32) -> u32 {
    let remaining = total.saturating_sub(base);
    if requested == ImageSubresourceRange::ALL {
        return remaining;
    }
    requested.min(remaining)
}

#[cfg(test)]
pub(crate) mod tests;
