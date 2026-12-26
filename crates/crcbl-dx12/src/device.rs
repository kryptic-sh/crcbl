//! [`Dx12Device`]: one `ID3D12Device`, its queue, and the resource tables this
//! slice fills.
//!
//! # What this slice implements, and what it still refuses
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
//! the present wait. **No entry point here refuses for want of a slice any
//! more** — the mesh pipeline was the last, and the valued buffer fill that had
//! moved to the encoder left with the seam verb's `value`. What still answers
//! [`HalError::Unsupported`] is what D3D12 has no object for: a binary
//! semaphore's CPU-side value and wait, a statistics query set read back
//! through the seam's one word per query, and a timeline semaphore on a device
//! opened without the feature. Nothing here is a stub that reports success.
//!
//! The presentation block is **thin on purpose**: the DXGI calls live in
//! [`crate::swapchain`] and every decision that is arithmetic lives in
//! [`crate::present`], which is the only module in this crate a non-Windows
//! `cargo test` can execute. What is left here is the pool wiring — a swapchain
//! is device-scoped while the surface it names is instance-scoped, which is
//! `crcbl-hal`'s obligation 2 and the reason the two tables sit in different
//! structs.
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
//! `crcbl-mtl` had to add one in its device slice, because `MTLBuffer` and
//! `MTLTexture` inherit from `MTLResource`, which objc2 leaves unmarked.
//! `windows-rs` declares `Send` **and** `Sync` for every interface this module
//! holds — `ID3D12Device`, `ID3D12CommandQueue`, `ID3D12Resource`,
//! `ID3D12DescriptorHeap` and `ID3D12Fence` — so the markers come from the
//! compiler rather than from an assertion written here, exactly as
//! `crcbl_dx12`'s crate docs predicted for this slice. The one Win32 type that
//! is *not* `Send` is the event `HANDLE` a fence wait uses, and
//! [`Device::wait_idle`] creates and closes it inside the call rather than
//! storing it, so it never becomes this struct's problem.
//!
//! # `destroy_*` frees on the spot, and the retire queue is why that is sound
//!
//! A D3D12 command list does **not** retain the resources it references, so
//! releasing the last reference to one with work in flight is a use-after-free
//! in the driver — the gap DX2's docs said the command slice owed. It is
//! discharged in [`crate::retire`], and the shape it took is *not* `crcbl-vk`'s:
//!
//! `crcbl_dx12::command`'s encoder takes its own reference to every resource it
//! records against, [`Device::submit`] parks that set on the retire queue keyed
//! on the fence value the submission signals, and the queue releases it once
//! `GetCompletedValue` has reached that value. So a resource stays alive because
//! the submission using it holds a reference, which is why every `destroy_*`
//! below still drops the pool's reference immediately and needs no change.
//! `crcbl-vk` cannot do that — a `VkBuffer` has no refcount to hold — so its
//! queue keeps destroyed objects and re-keys them against each submission's
//! recorded handles instead.
//!
//! What the queue also holds is the `ID3D12GraphicsCommandList` and
//! `ID3D12CommandAllocator` themselves: `ExecuteCommandLists` does not retain
//! those either, and [`Device::destroy_command_buffer`] may arrive while the
//! list is still running.

use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crcbl_core::Pool;
use crcbl_hal::{
    AcquiredFrame, BackendKind, BindGroupDesc, BindGroupEntry, BindGroupHandle,
    BindGroupLayoutDesc, BindGroupLayoutHandle, BindingResource, BufferDesc, BufferHandle,
    BufferUsage, Capability, CommandBufferHandle, CommandEncoder, CommandEncoderDesc,
    ComputePipelineDesc, ComputePipelineHandle, Device, DeviceCaps, DeviceDesc, DeviceType,
    DisplayTiming, Extent3d, Features, Format, GraphicsPipelineDesc, GraphicsPipelineHandle,
    HalError, ImageDesc, ImageHandle, ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc,
    ImageViewHandle, ImageViewType, MemoryLocation, PipelineLayoutDesc, PipelineLayoutHandle,
    PresentInfo, QuerySetDesc, QuerySetHandle, QueueHandle, QueueKind, ReadbackDesc,
    ReadbackHandle, ReadbackState, SamplerDesc, SamplerHandle, SemaphoreDesc, SemaphoreHandle,
    SemaphoreKind, ShaderModuleDesc, ShaderModuleHandle, SubmitInfo, Support, SurfaceError,
    SwapchainDesc, SwapchainHandle,
};
use windows::Win32::Foundation::{CloseHandle, E_OUTOFMEMORY, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAG_NONE,
    D3D12_COMMAND_QUEUE_PRIORITY_NORMAL, D3D12_COMMAND_SIGNATURE_DESC,
    D3D12_COMPARISON_FUNC_ALWAYS, D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    D3D12_FENCE_FLAG_NONE, D3D12_GPU_DESCRIPTOR_HANDLE, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_GPU_UPLOAD,
    D3D12_HEAP_TYPE_UPLOAD, D3D12_INDIRECT_ARGUMENT_DESC, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH,
    D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW,
    D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED, D3D12_MEMORY_POOL_UNKNOWN, D3D12_QUERY_HEAP_DESC,
    D3D12_QUERY_TYPE, D3D12_RANGE, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_RESOURCE_FLAG_NONE, D3D12_ROOT_PARAMETER_TYPE,
    D3D12_SAMPLER_DESC, D3D12_TEXTURE_LAYOUT_ROW_MAJOR, D3D12_TEXTURE_LAYOUT_UNKNOWN,
    D3D12CreateDevice, ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue,
    ID3D12CommandSignature, ID3D12DescriptorHeap, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Object, ID3D12PipelineState, ID3D12QueryHeap, ID3D12Resource,
    ID3D12RootSignature,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

use crate::adapter;
use crate::binding::{self, BindGroupLayoutRecord, BindGroupRecord, VisibleHeaps};
use crate::command::Dx12CommandEncoder;
use crate::debug;
use crate::descriptor::{Descriptors, Kind, Slot};
use crate::draw::IndirectKind;
use crate::dxil::{Dxil, ShaderModuleEntry};
use crate::handle::{self, Owned, Owner};
use crate::instance::{AdapterRecord, InstanceInner, OFFSCREEN_HWND, next_owner_id};
use crate::pipeline::{self, ComputePipelineEntry, GraphicsPipelineEntry, PipelineLayoutEntry};
use crate::present::{self, PresentWait};
use crate::query::{self, QueryLayout};
use crate::resolve;
use crate::retire::RetireQueue;
use crate::swapchain::{self, SwapchainEntry};
use crate::sync;
use crate::view::Subresource;
use crate::{buffer, conv, validate};

/// AMD's PCI vendor id, fixed by the PCI-SIG; what
/// [`DeviceInner::task_draws_end_counting`] is decided by.
const PCI_VENDOR_AMD: u32 = 0x1002;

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

impl ViewDescriptors {
    /// Every slot, so freeing cannot miss one the way a chain of `if let`s can.
    fn slots(&self) -> impl Iterator<Item = Slot> {
        [
            self.shader_resource,
            self.unordered_access,
            self.render_target,
            self.depth_stencil,
            self.depth_stencil_read_only,
        ]
        .into_iter()
        .flatten()
    }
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

impl SemaphoreEntry {
    /// Whether this is a timeline, which is the half with a CPU-visible value.
    const fn is_timeline(&self) -> bool {
        matches!(self.kind, SemaphoreKind::Timeline { .. })
    }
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
    /// Read as well as held, since the swapchain slice: obligation 2 makes a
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
    /// [`zero_source`] deliberately does not, so the guarantee comes from the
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

/// The extent of one mip level of an image, in texels.
///
/// A mip halves each *spatial* dimension and rounds up to one; an array's layer
/// count is not a spatial dimension and does not change, which is the
/// distinction `depth_or_layers` folds together and this has to unfold.
///
/// A free function rather than a method because [`create_image_view`] needs it
/// while it holds an image *table entry* rather than an [`ImageRef`], and one
/// halving that both callers read is the whole point.
///
/// [`create_image_view`]: crcbl_hal::Device::create_image_view
fn mip_extent(extent: Extent3d, image_type: ImageType, mip: u32) -> (u32, u32, u32) {
    let halve = |size: u32| (size >> mip.min(31)).max(1);
    let depth = if matches!(image_type, ImageType::D3) {
        halve(extent.depth_or_layers)
    } else {
        1
    };
    (halve(extent.width), halve(extent.height), depth)
}

/// D3D12's subresource index for a mip and array layer, in plane zero.
///
/// The plane a barrier names, and the only plane a colour format has. A copy
/// that may name another goes through [`ImageRef::subresource_in_plane`]. Free
/// for the reason [`mip_extent`] is.
const fn subresource_index(mip: u32, layer: u32, mip_levels: u32) -> u32 {
    mip + layer * mip_levels
}

impl ImageRef {
    /// The extent of one mip level, in texels. See [`mip_extent`].
    pub(crate) fn mip_extent(&self, mip: u32) -> (u32, u32, u32) {
        mip_extent(self.extent, self.image_type, mip)
    }

    /// D3D12's subresource index for a mip and array layer, in plane zero. See
    /// [`subresource_index`].
    pub(crate) fn subresource(&self, mip: u32, layer: u32) -> u32 {
        subresource_index(mip, layer, self.mip_levels)
    }

    /// D3D12's subresource index for a mip, array layer and plane.
    ///
    /// `D3D12CalcSubresource` is `mip + layer * mip_levels + plane * mip_levels
    /// * array_size`, and a **volume's array size is one**: its slices are its
    /// depth, addressed by a copy box rather than by a subresource, so
    /// [`slices`](Self::slices) is not the multiplier there.
    pub(crate) fn subresource_in_plane(&self, mip: u32, layer: u32, plane: u32) -> u32 {
        let array_size = if matches!(self.image_type, ImageType::D3) {
            1
        } else {
            self.slices
        };
        self.subresource(mip, layer) + plane * self.mip_levels * array_size
    }

    /// Every subresource index a seam subrange covers, or the "all of them"
    /// sentinel when it covers the whole image.
    ///
    /// The sentinel is not an optimisation: a barrier on a whole image is one
    /// entry rather than `mips * layers`, and D3D12 reads the two forms
    /// identically.
    pub(crate) fn subresources(&self, range: ImageSubresourceRange) -> Vec<u32> {
        let mips = resolve_count(range.mip_count, range.base_mip, self.mip_levels);
        let layers = resolve_count(range.layer_count, range.base_layer, self.slices);
        if range.base_mip == 0
            && range.base_layer == 0
            && mips >= self.mip_levels
            && layers >= self.slices
        {
            return vec![D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES];
        }
        let mut out = Vec::with_capacity((mips * layers) as usize);
        for layer in range.base_layer..range.base_layer + layers {
            for mip in range.base_mip..range.base_mip + mips {
                out.push(self.subresource(mip, layer));
            }
        }
        out
    }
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
    /// state a later `Reset` clears and this slice has no frame loop to hang the
    /// one call on.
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

    /// Resolves a queue handle against *this* device.
    ///
    /// Obligation 3 covers queues too, and the three outcomes are kept apart for
    /// the same reason they are everywhere else: a handle carrying another
    /// device's tag is [`HalError::ForeignObject`] — the caller crossed two
    /// objects that never met — while one carrying no tag at all was never
    /// issued by any device and is [`HalError::InvalidHandle`].
    pub(crate) fn check_queue(&self, queue: QueueHandle) -> Result<(), HalError> {
        if queue == handle::queue(self.owner, QueueKind::Graphics) {
            return Ok(());
        }
        Err(if handle::tag_of(queue) == 0 {
            HalError::invalid_handle("queue", queue)
        } else {
            HalError::ForeignObject {
                kind: "queue",
                bits: queue.to_bits(),
            }
        })
    }

    /// Opens an allocator and a command list recording into it.
    ///
    /// Both are `D3D12_COMMAND_LIST_TYPE_DIRECT`, the one type this device's
    /// queue accepts: an allocator's type must match the list's, and the list's
    /// must match the queue's.
    pub(crate) fn open_list(
        &self,
        label: Option<&str>,
    ) -> Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList), HalError> {
        // SAFETY: `raw` is a live `ID3D12Device` this crate owns a reference to,
        // the call takes one scalar, and `ID3D12CommandAllocator` is the IID
        // asked for.
        let allocator: ID3D12CommandAllocator = unsafe {
            self.raw
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
        }
        .map_err(|error| creation_error(&self.raw, "CreateCommandAllocator", &error))?;
        // SAFETY: `allocator` is the allocator just created, of the same type as
        // the list being asked for, and no list has been created from it yet —
        // D3D12 permits one recording list per allocator at a time. The initial
        // pipeline state is `None`, which is legal and means "no PSO bound";
        // nothing in this slice draws, and a draw is what would need one.
        let list: ID3D12GraphicsCommandList = unsafe {
            self.raw
                .CreateCommandList(FIRST_NODE, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
        }
        .map_err(|error| creation_error(&self.raw, "CreateCommandList", &error))?;
        if let Some(label) = label {
            label_object(&list, label);
        }
        Ok((allocator, list))
    }

    /// Resolves a buffer handle for the encoder.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn buffer(&self, handle: BufferHandle) -> Result<BufferRef, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.buffers, "buffer", handle, self.owner)?;
        Ok(BufferRef {
            raw: entry.raw.clone(),
            size: entry.size,
            location: entry.location,
        })
    }

    /// Resolves an image handle for the encoder.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn image(&self, handle: ImageHandle) -> Result<ImageRef, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.images, "image", handle, self.owner)?;
        Ok(ImageRef {
            raw: entry.raw.clone(),
            format: entry.format,
            image_type: entry.image_type,
            extent: entry.extent,
            mip_levels: entry.mip_levels,
            slices: entry.slices,
            samples: entry.samples,
        })
    }

    /// Resolves a query set handle for the encoder.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn query_set(&self, handle: QuerySetHandle) -> Result<QuerySetRef, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.query_sets, "query set", handle, self.owner)?;
        let resolve = handle::lookup(&state.buffers, "buffer", entry.resolve, self.owner)?
            .raw
            .clone();
        Ok(QuerySetRef {
            raw: entry.raw.clone(),
            layout: entry.layout,
            query_type: entry.query_type,
            count: entry.count,
            resolve,
        })
    }

    /// Resolves a colour attachment's render target view.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`], plus [`HalError::InvalidDescriptor`] when the view
    /// has no render target descriptor — which means its image was created
    /// without [`ImageUsage::COLOR_ATTACHMENT`], since that is the only thing
    /// `create_image_view` builds one from.
    pub(crate) fn color_attachment(
        &self,
        view: ImageViewHandle,
    ) -> Result<AttachmentRef, HalError> {
        self.attachment(view, None)
    }

    /// Resolves a depth/stencil attachment's view. See
    /// [`color_attachment`](Self::color_attachment).
    ///
    /// `read_only` picks the descriptor whose flags say the pass will test
    /// depth without writing it, which is what lets the same image be sampled
    /// while it is bound.
    ///
    /// # Errors
    ///
    /// As [`color_attachment`](Self::color_attachment), naming
    /// [`ImageUsage::DEPTH_STENCIL_ATTACHMENT`] instead.
    pub(crate) fn depth_attachment(
        &self,
        view: ImageViewHandle,
        read_only: bool,
    ) -> Result<AttachmentRef, HalError> {
        self.attachment(view, Some(read_only))
    }

    /// `depth` is `None` for a colour attachment, and otherwise says whether
    /// the depth descriptor wanted is the read-only one.
    fn attachment(
        &self,
        view: ImageViewHandle,
        depth: Option<bool>,
    ) -> Result<AttachmentRef, HalError> {
        let mut state = self.state();
        let (slot, image, attached) = {
            let entry = handle::lookup(&state.views, "image view", view, self.owner)?;
            let slot = match depth {
                Some(true) => entry.descriptors.depth_stencil_read_only,
                Some(false) => entry.descriptors.depth_stencil,
                None => entry.descriptors.render_target,
            };
            (slot, entry.image.clone(), entry.attached)
        };
        let Some(slot) = slot else {
            let usage = if depth.is_some() {
                "ImageUsage::DEPTH_STENCIL_ATTACHMENT"
            } else {
                "ImageUsage::COLOR_ATTACHMENT"
            };
            return Err(HalError::InvalidDescriptor(format!(
                "this view of a {:?} image has no attachment descriptor, because its image was \
                 not created with {usage}",
                attached.format
            )));
        };
        Ok(AttachmentRef {
            descriptor: state.descriptors.cpu_handle(slot),
            image,
            attached,
        })
    }

    /// Resolves a graphics pipeline for the encoder.
    ///
    /// Cloned out from under the lock, exactly as [`buffer`](Self::buffer) is
    /// and for the same reason: the encoder resolves handles with the lock held
    /// and then records without it.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn graphics_pipeline(
        &self,
        handle: GraphicsPipelineHandle,
    ) -> Result<BoundPipeline, HalError> {
        let state = self.state();
        let entry = handle::lookup(
            &state.graphics_pipelines,
            "graphics pipeline",
            handle,
            self.owner,
        )?;
        Ok(BoundPipeline {
            raw: entry.raw.clone(),
            root_signature: entry.root_signature.clone(),
            topology: entry.topology,
            amplified: entry.amplified,
        })
    }

    /// The command signature one indirect layout and stride is executed
    /// through, created on first use.
    ///
    /// **A command signature holding only `DISPATCH`, `DRAW`, `DRAW_INDEXED` or
    /// `DISPATCH_MESH` takes no root signature.**
    /// `CreateCommandSignature`'s second argument is required only when the
    /// argument layout writes root arguments — a constant, a root CBV, a vertex
    /// or index buffer view — and none of these four writes any, so one object
    /// is valid against every pipeline this device has. That is what makes the
    /// cache key `(kind, stride)` rather than the pipeline.
    ///
    /// `DISPATCH_MESH` is named here because it arrived after this sentence did
    /// and the rule reaches it unchanged: it is the mesh stage's thread-group
    /// counts and nothing else, so it writes no root argument either. Passing a
    /// root signature for a layout that needs none is an error D3D12 rejects,
    /// which is why this is a claim about the argument kinds rather than a
    /// habit.
    ///
    /// # Errors
    ///
    /// [`HalError::Backend`] carrying D3D12's own message when creation fails.
    pub(crate) fn indirect_signature(
        &self,
        kind: IndirectKind,
        stride: u32,
    ) -> Result<ID3D12CommandSignature, HalError> {
        let mut state = self.state();
        if let Some((_, _, signature)) = state
            .signatures
            .iter()
            .find(|(cached, width, _)| *cached == kind && *width == stride)
        {
            return Ok(signature.clone());
        }
        let argument = D3D12_INDIRECT_ARGUMENT_DESC {
            Type: match kind {
                IndirectKind::Dispatch => D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH,
                IndirectKind::Draw => D3D12_INDIRECT_ARGUMENT_TYPE_DRAW,
                IndirectKind::DrawIndexed => D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
                IndirectKind::DispatchMesh => D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH,
            },
            ..Default::default()
        };
        let desc = D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: stride,
            NumArgumentDescs: 1,
            pArgumentDescs: &raw const argument,
            NodeMask: 0,
        };
        let mut created: Option<ID3D12CommandSignature> = None;
        // SAFETY: `desc` is a live local whose `pArgumentDescs` points at
        // `argument`, also a live local, and both outlive the call. The root
        // signature is `None`, which these layouts permit — see above. `created`
        // is a live local of the interface type asked for.
        unsafe {
            self.raw
                .CreateCommandSignature(&raw const desc, None, &raw mut created)
        }
        .map_err(|error| {
            HalError::Backend(format!(
                "ID3D12Device::CreateCommandSignature failed for {} at a stride of {stride}: \
                 {error}",
                kind.what()
            ))
        })?;
        let signature = created.ok_or_else(|| {
            HalError::Backend(
                "ID3D12Device::CreateCommandSignature reported success and no signature"
                    .to_string(),
            )
        })?;
        state.signatures.push((kind, stride, signature.clone()));
        Ok(signature)
    }

    /// Resolves a compute pipeline for the encoder. See
    /// [`graphics_pipeline`](Self::graphics_pipeline).
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn compute_pipeline(
        &self,
        handle: ComputePipelineHandle,
    ) -> Result<BoundCompute, HalError> {
        let state = self.state();
        let entry = handle::lookup(
            &state.compute_pipelines,
            "compute pipeline",
            handle,
            self.owner,
        )?;
        Ok(BoundCompute {
            raw: entry.raw.clone(),
            root_signature: entry.root_signature.clone(),
        })
    }

    /// Resolves a bind group against the pipeline layout it is being bound
    /// with.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`] for either handle, plus
    /// [`HalError::InvalidDescriptor`] when `index` is past the layout's sets,
    /// when the group's own layout is not the one that set declares — the case
    /// that otherwise binds a table of the wrong length, which D3D12 reads as
    /// arithmetic and never reports — or when `dynamic_offsets` cannot be
    /// applied to the set's root descriptors. See [`crate::root::apply`].
    ///
    /// `held` is how many of the group's retained references the encoder took
    /// on an earlier bind, and only the ones after them come back in
    /// [`BoundGroup::retained`]. The group's list only grows (see
    /// `BindGroupRecord::retained`), so that prefix is exactly what the encoder
    /// holds, and a group bound over and over in one encoder costs one reference
    /// per resource rather than one per resource per bind.
    pub(crate) fn bind_group(
        &self,
        index: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
        held: usize,
    ) -> Result<BoundGroup, HalError> {
        let state = self.state();
        let layout = handle::lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            layout,
            self.owner,
        )?;
        let Some(placement) = layout.sets.get(index as usize) else {
            return Err(HalError::InvalidDescriptor(format!(
                "bind group {index} is past the {} set(s) this pipeline layout declares",
                layout.sets.len()
            )));
        };
        let record = handle::lookup(&state.bind_groups, "bind group", group, self.owner)?;
        if layout.layouts.get(index as usize) != Some(&record.layout) {
            return Err(HalError::InvalidDescriptor(format!(
                "the bind group offered at set {index} was created from a different bind group \
                 layout than the one this pipeline layout declares there"
            )));
        }
        // The group's layout is the one the pipeline layout declares here, so
        // all three lists — the layout's plans, the group's addresses and the
        // placement's parameter indices — are the same length and in the same
        // ascending-binding order.
        let plans = handle::lookup(
            &state.bind_group_layouts,
            "bind group layout",
            record.layout,
            self.owner,
        )?;
        let dynamic: Vec<crate::root::Dynamic> = plans
            .roots
            .iter()
            .zip(&record.roots)
            .zip(&placement.roots)
            .map(|((plan, bound), parameter)| crate::root::Dynamic {
                binding: plan.binding,
                parameter: *parameter,
                uniform: plan.uniform(),
                address: bound.address,
                offset: bound.offset,
                size: bound.size,
                capacity: bound.capacity,
            })
            .collect();
        let roots = crate::root::apply(index, &dynamic, dynamic_offsets, &self.caps.limits)?
            .into_iter()
            .zip(&plans.roots)
            .map(|((parameter, address), plan)| BoundRoot {
                parameter,
                parameter_type: plan.parameter_type(),
                address,
            })
            .collect();

        Ok(BoundGroup {
            heaps: state.visible.bound(),
            views: placement
                .views
                .zip(record.views)
                .map(|(root, block)| (root, state.visible.gpu_views(block))),
            samplers: placement
                .samplers
                .zip(record.samplers)
                .map(|(root, block)| (root, state.visible.gpu_samplers(block))),
            roots,
            retained: record.retained.get(held..).unwrap_or_default().to_vec(),
            root_signature: layout.raw.clone(),
        })
    }

    /// Resolves one `push_constants` call against the pipeline layout it names.
    ///
    /// The layout lookup and the arithmetic are together here for the reason
    /// [`bind_group`](Self::bind_group)'s are: the encoder resolves handles with
    /// the device lock held and records without it, so everything that reads
    /// device state happens before the call returns.
    ///
    /// The layout's root signature comes back beside the write, for the reason
    /// [`BoundGroup::root_signature`] does: the write's parameter index is an
    /// index into it, and the encoder sets it when no pipeline has.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`] for the layout, plus every refusal
    /// [`crate::root::write`] makes — a layout declaring no range, a write that
    /// is not a whole number of 32-bit values, or one falling outside the range.
    pub(crate) fn push_constants(
        &self,
        layout: PipelineLayoutHandle,
        offset: u32,
        data: &[u8],
    ) -> Result<(crate::root::Write, ID3D12RootSignature), HalError> {
        let state = self.state();
        let entry = handle::lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            layout,
            self.owner,
        )?;
        let write = crate::root::write(entry.push_constants, offset, data)?;
        Ok((write, entry.raw.clone()))
    }

    /// Files a finished command buffer and stamps its handle.
    pub(crate) fn register_command_buffer(&self, entry: CommandBufferEntry) -> CommandBufferHandle {
        let handle = self.state().command_buffers.insert(entry);
        handle::stamp(self.owner, handle)
    }

    /// Reserves the next fence value and signals it on the queue.
    ///
    /// The reservation and the signal happen together under `state`, so the
    /// queue receives the signals in increasing order — see
    /// [`DeviceState::next_fence_value`] for the deadlock the lock rules out.
    ///
    /// **The value is committed whether or not `Signal` succeeded**, and the
    /// caller parks against it either way: a fence that will never reach a value
    /// leaks whatever was parked at it, which on a lost device is the right
    /// trade against releasing memory the driver may still be reading.
    fn signal(&self, state: &mut DeviceState) -> Result<u64, HalError> {
        state.next_fence_value += 1;
        let value = state.next_fence_value;
        // SAFETY: `queue` and `fence` are live interfaces this device owns,
        // created together in `open`. `Signal` takes the fence by reference and
        // a scalar.
        unsafe { self.queue.Signal(&self.fence, value) }.map_err(|error| {
            HalError::DeviceLost(format!(
                "ID3D12CommandQueue::Signal failed: {error}{}",
                debug::diagnosis(&self.raw)
            ))
        })?;
        Ok(value)
    }

    /// Blocks until the device fence has reached `value`.
    ///
    /// The unbounded form, for the two callers that have nothing to time out
    /// against: [`Device::wait_idle`] and this struct's `Drop`. `Duration::MAX`
    /// is not literally forever — see [`present::timeout_millis`] — so a wait
    /// that outlives its clamp arrives here as the same `DeviceLost` a fence
    /// short of its value would, which is the honest reading of a queue that
    /// has not moved in seven weeks.
    fn wait_for(&self, value: u64) -> Result<(), HalError> {
        if self.wait_fence_until(&self.fence, value, Duration::MAX)? {
            // A removed device's fence reads `UINT64_MAX`, which satisfies the
            // wait at once; only the bound can tell that from finished work.
            self.completed(&self.state())?;
            return Ok(());
        }
        Err(HalError::DeviceLost(format!(
            "the wait for fence value {value} timed out at its ceiling{}",
            debug::diagnosis(&self.raw)
        )))
    }

    /// Blocks until `fence` has reached `value`, or until `timeout` elapses.
    ///
    /// `Ok(false)` is the timeout, which is a normal outcome the seam's
    /// [`Device::wait_semaphores`] contract names explicitly; every other way of
    /// not reaching the value is an error.
    ///
    /// # The wait uses a real event, and checks that it waited
    ///
    /// `SetEventOnCompletion` accepts a null handle and is documented to block
    /// until the value is reached, which would be less code. The event is used
    /// anyway because it is the version that can be *checked*:
    /// `WaitForSingleObject` reports which way it returned, so a wait that did
    /// not happen is an `Err` here rather than a wait that silently does not
    /// wait — and a silent one is worse than none, because it would be trusted
    /// at shutdown. A null handle also cannot express a timeout at all.
    ///
    /// The event is created and closed inside the call rather than kept on the
    /// device. Two reasons, and the first is enough: an auto-reset event shared
    /// between two concurrent waiters lets one consume the other's signal, and a
    /// Win32 `HANDLE` is a raw pointer that `windows-rs` declares neither `Send`
    /// nor `Sync`, so storing one would cost this module the marker impl it
    /// otherwise does not need. `wgpu-hal`'s `dx12` backend creates and drops
    /// one per timed wait for the same reasons.
    fn wait_fence_until(
        &self,
        fence: &ID3D12Fence,
        value: u64,
        timeout: Duration,
    ) -> Result<bool, HalError> {
        // SAFETY: `fence` is a live interface this device created, and
        // `GetCompletedValue` reads no pointer of ours.
        if unsafe { fence.GetCompletedValue() } >= value {
            return Ok(true);
        }
        // SAFETY: no security attributes, auto-reset, initially unsignalled,
        // unnamed. Every argument is a scalar or a null pointer the API
        // documents as optional.
        let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|error| HalError::DeviceLost(format!("CreateEventW failed: {error}")))?;
        // SAFETY: `event` is the handle just created and `fence` is live. The
        // runtime signals the event when the fence reaches the value, including
        // immediately if it already has.
        let armed = unsafe { fence.SetEventOnCompletion(value, event) };
        let waited = if armed.is_ok() {
            // SAFETY: `event` is a live event handle owned by this call.
            Some(unsafe { WaitForSingleObject(event, present::timeout_millis(timeout)) })
        } else {
            None
        };
        // SAFETY: `event` is this call's handle and is not used again. Closed on
        // both paths, so a failed `SetEventOnCompletion` leaks nothing.
        if let Err(error) = unsafe { CloseHandle(event) } {
            crcbl_core::log::debug!("crcbl-dx12: could not close a fence wait event: {error}");
        }
        armed.map_err(|error| {
            HalError::DeviceLost(format!(
                "SetEventOnCompletion failed: {error}{}",
                debug::diagnosis(&self.raw)
            ))
        })?;
        if waited == Some(WAIT_TIMEOUT) {
            return Ok(false);
        }
        if waited != Some(WAIT_OBJECT_0) {
            return Err(HalError::DeviceLost(format!(
                "waiting for fence value {value} returned {waited:?} rather than WAIT_OBJECT_0"
            )));
        }
        // SAFETY: as above.
        let completed = unsafe { fence.GetCompletedValue() };
        if completed < value {
            // The shape a device removed mid-submission takes: the wait is
            // satisfied because the runtime abandoned the fence, not because
            // the work finished. `diagnosis` is what separates that from a
            // fence this crate mis-signalled.
            return Err(HalError::DeviceLost(format!(
                "the wait returned with the fence at {completed}, short of {value}{}",
                debug::diagnosis(&self.raw)
            )));
        }
        Ok(true)
    }

    /// What the GPU has finished, refused as a removed device when the fence
    /// reads a value no signal issued — see [`sync::fence_reading`].
    ///
    /// Takes the state lock's guard because the bound is
    /// [`DeviceState::next_fence_value`], which [`Self::signal`] raises before
    /// issuing each `Signal`, under that lock. A copy of it taken earlier can
    /// be behind a value the fence has since reached, and a live device would
    /// read as a removed one.
    fn completed(&self, state: &DeviceState) -> Result<u64, HalError> {
        // SAFETY: `fence` is live and `GetCompletedValue` reads no pointer of
        // ours and returns a `u64` by value.
        let reached = unsafe { self.fence.GetCompletedValue() };
        sync::fence_reading(reached, state.next_fence_value, || {
            debug::diagnosis(&self.raw)
        })
    }

    /// What a timeline semaphore has reached, refused as a removed device when
    /// it reads a value no signal issued — see [`sync::fence_reading`].
    ///
    /// `entry` is borrowed from the locked state, which is what makes
    /// [`SemaphoreEntry::submitted`] a bound: every path that signals the fence
    /// records the value under that lock.
    fn semaphore_reached(&self, entry: &SemaphoreEntry) -> Result<u64, HalError> {
        // SAFETY: `raw` is a live fence this device created, and
        // `GetCompletedValue` reads no pointer of ours and returns a `u64` by
        // value.
        let reached = unsafe { entry.raw.GetCompletedValue() };
        sync::fence_reading(reached, entry.submitted, || debug::diagnosis(&self.raw))
    }

    /// Releases everything the fence has passed. See [`crate::retire`].
    ///
    /// A reading refused as a removed device releases nothing: the caller of
    /// whichever call swept learns of the removal from its own fence read, so
    /// this logs and returns, and what is parked stays parked rather than
    /// being freed on the word of a fence nothing signalled.
    fn poll_retire(&self, state: &mut DeviceState) {
        match self.completed(state) {
            Ok(completed) => state.retire.retire(completed),
            Err(error) => crcbl_core::log::error!(
                "crcbl-dx12: reading the device fence failed ({error}); {} payload(s) stay parked \
                 and nothing will be released until it succeeds",
                state.retire.pending()
            ),
        }
    }
}

impl Drop for DeviceInner {
    /// Waits for the queue before anything the queue may still be reading is
    /// released.
    ///
    /// Dropping this struct releases the retire queue's references *and* every
    /// live pool entry's, and D3D12 does not wait for its queue when the queue
    /// itself is released. So a device dropped with work in flight would free
    /// resources the GPU is mid-copy on — the same use-after-free the retire
    /// queue exists to prevent, arriving through the one path the queue cannot
    /// see.
    ///
    /// A failed wait is logged rather than propagated: `Drop` has nowhere to
    /// return, and a device that has already been lost has nothing left to
    /// protect.
    fn drop(&mut self) {
        let target = self.state().next_fence_value;
        if let Err(error) = self.wait_for(target) {
            crcbl_core::log::error!(
                "crcbl-dx12: a device was dropped without reaching fence {target}: {error}"
            );
        }
        let mut state = self.state();
        // **What the caller never destroyed, named.** `crcbl-vk` has reported
        // this since it was written and found four real leaks the afternoon it
        // learned to name kinds rather than count; this backend's suites had no
        // equivalent, so a leak here was invisible. Same message and same
        // shape, so a reader who knows one knows the other.
        //
        // Dropping the pools below releases the COM references regardless, so
        // this is a diagnostic and not a repair — which is why it warns rather
        // than failing anything.
        let kinds = [
            ("buffer", state.buffers.len()),
            ("image", state.images.len()),
            ("image view", state.views.len()),
            ("sampler", state.samplers.len()),
            ("command buffer", state.command_buffers.len()),
            ("readback", state.readbacks.len()),
            ("semaphore", state.semaphores.len()),
            ("query set", state.query_sets.len()),
            ("shader module", state.shader_modules.len()),
            ("bind group layout", state.bind_group_layouts.len()),
            ("bind group", state.bind_groups.len()),
            ("pipeline layout", state.pipeline_layouts.len()),
            ("graphics pipeline", state.graphics_pipelines.len()),
            ("compute pipeline", state.compute_pipelines.len()),
        ];
        let live: usize = kinds.iter().map(|(_, count)| count).sum();
        if live > 0 {
            let named = kinds
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{count} {kind}"))
                .collect::<Vec<_>>()
                .join(", ");
            crcbl_core::log::warn!(
                "crcbl-dx12: {live} object(s) still alive at device teardown ({named})"
            );
        }
        let pending = state.retire.pending();
        if pending > 0 {
            crcbl_core::log::debug!(
                "crcbl-dx12: releasing {pending} retired batches at device teardown"
            );
        }
        state.retire.drain_all();
    }
}

/// Every resource a resolved batch of bindings points into, deduplicated.
///
/// Deduplicated by interface pointer for the reason `crate::command`'s `retain`
/// is: a group binding one buffer at ten array indices should hold one
/// reference, not ten.
fn retained(resolved: &[binding::Resolved]) -> Vec<ID3D12Resource> {
    let mut out: Vec<ID3D12Resource> = Vec::new();
    for resource in resolved.iter().filter_map(binding::Resolved::resource) {
        let raw = resource.as_raw();
        if !out.iter().any(|held| held.as_raw() == raw) {
            out.push(resource.clone());
        }
    }
    out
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

#[cfg(test)]
thread_local! {
    static DURING_NEXT_COMPILE: core::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { core::cell::Cell::new(None) };
}

/// Runs `hook` inside the next pipeline compile this thread makes, once the
/// state lock has been released and before the driver call — the test hook
/// `crcbl-vk`'s `during_next_pipeline_compile` is, for this crate's own tests.
///
/// The hook stays armed until a compile runs it or the returned guard drops,
/// so a create call that fails before reaching the driver cannot leave it to
/// fire inside some later test on the same thread.
#[cfg(test)]
#[must_use = "dropping the guard disarms the hook"]
fn during_next_pipeline_compile(hook: impl FnOnce() + 'static) -> CompileHookGuard {
    DURING_NEXT_COMPILE.set(Some(Box::new(hook)));
    CompileHookGuard(core::marker::PhantomData)
}

/// Disarms [`during_next_pipeline_compile`]'s hook on drop, if no compile has
/// run it. Tied to the arming thread, whose thread-local it clears.
#[cfg(test)]
struct CompileHookGuard(core::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Drop for CompileHookGuard {
    fn drop(&mut self) {
        drop(DURING_NEXT_COMPILE.take());
    }
}

/// The unlocked window before a pipeline compile: where the hook
/// `during_next_pipeline_compile` armed runs, and nothing outside tests.
fn compile_window() {
    #[cfg(test)]
    if let Some(hook) = DURING_NEXT_COMPILE.take() {
        hook();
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

/// Creates [`DeviceInner::zero`], the zeroed resource a zero fill copies out of.
///
/// A committed resource on the default heap in `COMMON`, exactly as
/// [`create_buffer`](crcbl_hal::Device::create_buffer) makes a
/// [`MemoryLocation::DeviceLocal`] buffer — a copy source needs no flag of its
/// own, and D3D12 promotes a buffer out of `COMMON` into `COPY_SOURCE`
/// implicitly, so nothing has to barrier it. `wgpu-hal`'s dx12 backend allocates
/// the same thing at device creation for the same call.
///
/// # Errors
///
/// As every other creation here: [`HalError::OutOfDeviceMemory`] for
/// `E_OUTOFMEMORY` and [`HalError::Backend`] otherwise, through
/// [`creation_error`].
fn zero_source(device: &ID3D12Device) -> Result<ID3D12Resource, HalError> {
    let resource_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: ZERO_SOURCE_BYTES,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let properties = heap_properties(D3D12_HEAP_TYPE_DEFAULT);
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: both descriptors are live, fully initialised locals borrowed for
    // the duration of the call, and `resource` is a live `Option` the call
    // writes through. `D3D12_HEAP_FLAG_NONE` is what leaves the zeroing on,
    // since the flag that turns it off is `CREATE_NOT_ZEROED`. No optimised
    // clear value is passed, which is required for a buffer.
    unsafe {
        device.CreateCommittedResource(
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &resource_desc,
            conv::initial_state(D3D12_HEAP_TYPE_DEFAULT),
            None,
            &mut resource,
        )
    }
    .map_err(|error| {
        creation_error(device, "CreateCommittedResource (zero fill source)", &error)
    })?;
    let raw = resource.ok_or_else(|| {
        HalError::Backend(
            "CreateCommittedResource reported success and wrote no zero fill source".to_string(),
        )
    })?;
    label_object(&raw, "crcbl-dx12 zero fill source");
    Ok(raw)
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
    /// Opens a device on `record`'s adapter.
    ///
    /// `D3D12CreateDevice` at [`D3D_FEATURE_LEVEL_11_0`], the same floor
    /// enumeration used, for the same reason: which tier a device can run is
    /// decided by [`Features`], never by the feature level it was opened at, and
    /// asking for a higher one would refuse adapters this backend has already
    /// described. Both this call and `CreateCommandQueue` return before this
    /// function does, which is why
    /// [`Instance::request_device`](crcbl_hal::Instance::request_device)
    /// completes on its first poll.
    pub(crate) fn open(
        instance: Arc<InstanceInner>,
        record: &AdapterRecord,
        caps: DeviceCaps,
        desc: &DeviceDesc<'_>,
    ) -> Result<Self, HalError> {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: `record.adapter` is a live `IDXGIAdapter1` the instance owns a
        // reference to, and `device` is a live `Option<ID3D12Device>` the call
        // writes through. A failure leaves it `None`, which is why it is read
        // back rather than assumed.
        unsafe { D3D12CreateDevice(&record.adapter, D3D_FEATURE_LEVEL_11_0, &mut device) }
            .map_err(|error| {
                HalError::Backend(format!(
                    "D3D12CreateDevice failed for \"{}\": {error}",
                    record.info.name
                ))
            })?;
        // The probe already opened this adapter once, so a `None` here is not
        // a case anyone expects — but the binding's out-parameter is an `Option`
        // and a `None` would be a null pointer to call through.
        let raw = device.ok_or_else(|| {
            HalError::Backend(format!(
                "D3D12CreateDevice reported success and wrote no device for \"{}\"",
                record.info.name
            ))
        })?;
        // This device holds its adapter's D3D12 device now, so every probe
        // can go, the chosen adapter's included, and none is held from here
        // on; see `AdapterRecord::probe`.
        instance
            .opened
            .store(true, std::sync::atomic::Ordering::Release);
        for record in &instance.adapters {
            record
                .probe
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
        // Says whether this device's validation messages can be read back at
        // all, and drops whatever the info queue already held so a later
        // failure reports its own messages rather than the process's.
        // What comes back writes them to the log when this device goes.
        let teardown = debug::attach(&raw);

        let queue_desc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0,
            // `DISABLE_GPU_TIMEOUT` is the only other flag and it turns off the
            // driver's watchdog, which is how a hung shader becomes a hung
            // desktop instead of a device removal this backend can report.
            Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
            NodeMask: FIRST_NODE,
        };
        // SAFETY: `queue_desc` is a live, fully initialised descriptor borrowed
        // for the duration of the call, and `ID3D12CommandQueue` is the IID
        // asked for.
        let queue: ID3D12CommandQueue = unsafe { raw.CreateCommandQueue(&queue_desc) }
            .map_err(|error| HalError::Backend(format!("CreateCommandQueue failed: {error}")))?;

        // SAFETY: `raw` is the device just created. `CreateFence` takes only
        // scalars and writes the interface it returns.
        let fence: ID3D12Fence = unsafe { raw.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|error| HalError::Backend(format!("CreateFence failed: {error}")))?;

        // Before any command list exists, because `clear_buffer` may not fail
        // for want of it: an encoder has nowhere to report an allocation failure
        // until `finish`, and this device would then have opened successfully
        // while every clear on it refused.
        let zero = zero_source(&raw)?;

        if let Some(label) = desc.label {
            // The device object names hardware rather than something a program
            // made, so the caller's name goes on the queue — which is where PIX
            // shows it.
            label_object(&queue, label);
        }

        // **D3D12 has no `pEnabledFeatures`, and grants only what was asked
        // all the same.** An `ID3D12Device` can do whatever `CheckFeatureSupport`
        // answered, always, but a caller that declines a feature has to find it
        // off: a renderer opened without the task stage takes it wherever the
        // caps report it. So this device reports what `crcbl-vk`'s does, the
        // adapter's features intersected with the request
        // (`DeviceDesc::granted`), with the limits narrowed to match.
        // `required_features` was checked in `open_device` before this call.
        let caps = {
            let features = desc.granted(caps.features);
            DeviceCaps {
                features,
                limits: adapter::limits_of(features),
            }
        };
        // **The timestamp clock's rate is a *queue* question**, and
        // `crate::adapter` computes its caps before any device or queue exists.
        // So `Features::TIMESTAMP_QUERY` is reported there, where
        // `DeviceDesc::required_features` is checked against it, and the rate is
        // read here, where there is finally something to ask. It does not reach
        // the seam at all — `Device::query_results` spends it converting a tick
        // to the nanoseconds the seam reports.
        //
        // SAFETY: `queue` is the live `ID3D12CommandQueue` created immediately
        // above. `GetTimestampFrequency` takes no pointer of ours and writes the
        // `u64` it returns.
        let frequency = unsafe { queue.GetTimestampFrequency() }.map_err(|error| {
            HalError::Backend(format!(
                "ID3D12CommandQueue::GetTimestampFrequency failed on a DIRECT queue, which is \
                 where D3D12 defines it: {error}{}",
                debug::diagnosis(&raw)
            ))
        })?;
        let timestamp_frequency = query::timestamp_frequency(frequency)?;
        let gpu_upload_heap = adapter::gpu_upload_heap(&raw);
        let mesh_statistics = adapter::mesh_statistics(&raw);
        let task_draws_end_counting =
            record.info.vendor_id == PCI_VENDOR_AMD && record.info.device_type != DeviceType::Cpu;
        let null_pixel = if record.info.device_type == DeviceType::Cpu {
            let (_, bytes) = crcbl_shaders::NULL_PIXEL
                .dxil_containers()
                .into_iter()
                .find(|(entry, _)| *entry == "fragmentMain")
                .ok_or_else(|| {
                    HalError::Backend(
                        "crcbl-shaders carries no DXIL for null_pixel.slang's fragmentMain"
                            .to_string(),
                    )
                })?;
            Some(Dxil::parse(bytes, "null_pixel")?)
        } else {
            None
        };
        let owner = Owner::new(next_owner_id());
        let state = DeviceState {
            buffers: Pool::new(),
            images: Pool::new(),
            views: Pool::new(),
            samplers: Pool::new(),
            command_buffers: Pool::new(),
            readbacks: Pool::new(),
            semaphores: Pool::new(),
            query_sets: Pool::new(),
            shader_modules: Pool::new(),
            bind_group_layouts: Pool::new(),
            bind_groups: Pool::new(),
            pipeline_layouts: Pool::new(),
            graphics_pipelines: Pool::new(),
            compute_pipelines: Pool::new(),
            swapchains: Pool::new(),
            descriptors: Descriptors::new(&raw),
            visible: VisibleHeaps::new(),
            retire: RetireQueue::new(),
            signatures: Vec::new(),
            next_fence_value: 0,
        };
        let inner = Arc::new(DeviceInner {
            instance,
            raw,
            queue,
            fence,
            caps,
            timestamp_frequency,
            gpu_upload_heap,
            mesh_statistics,
            task_draws_end_counting,
            null_pixel,
            zero,
            owner,
            state: Mutex::new(state),
            _teardown: teardown,
        });
        crcbl_core::log::info!(
            "crcbl-dx12: opened \"{}\" (geometry {:?}, binding {:?}, lighting {:?}, upload \
             heap {})",
            record.info.name,
            caps.geometry_path(),
            caps.binding_model(),
            caps.lighting_path(),
            if gpu_upload_heap {
                "GPU_UPLOAD"
            } else {
                "UPLOAD"
            }
        );
        Ok(Self { inner })
    }

    fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.inner.state()
    }

    /// Waits for every submission naming `set`, then copies its resolved
    /// results into `out`, starting at `first_query`. `out` holds whole queries
    /// of the set's [`QueryLayout`], [`QueryLayout::counters`] words each, and
    /// the layout is returned so the caller can read them.
    ///
    /// The read under both [`Device::query_results`] and
    /// [`Device::pipeline_statistics`], which differ in the sets they accept and
    /// in what they make of the words; every bound the copy relies on is checked
    /// here rather than left to them.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`]; [`HalError::InvalidDescriptor`] for an `out` that
    /// is not whole queries or a range past the end of the set; and
    /// [`HalError::Backend`] from the wait or the map.
    fn read_resolved(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<QueryLayout, HalError> {
        let (layout, pending, resolve) = {
            let state = self.state();
            let entry = handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?;
            let counters = entry.layout.counters();
            let words = out.len() as u64;
            if !words.is_multiple_of(counters) {
                return Err(HalError::InvalidDescriptor(format!(
                    "{words} words are not whole {:?} queries of {counters} counters each",
                    entry.layout
                )));
            }
            query::check_range(entry.count, first_query, words / counters)?;
            let resolve =
                handle::lookup(&state.buffers, "buffer", entry.resolve, self.inner.owner)?
                    .raw
                    .clone();
            (entry.layout, entry.last_submission, resolve)
        };
        if out.is_empty() {
            return Ok(layout);
        }
        // Without the state lock, so other threads keep recording and
        // submitting meanwhile. Zero for a set no submission has named, which
        // the fence has reached from creation. `resolve` is this call's own
        // reference, so a set destroyed during the wait cannot free it.
        self.inner.wait_for(pending)?;

        // `out` is whole queries of this layout, checked above, so the bytes it
        // holds are exactly the span the resolve buffer has for them, and the
        // copy below cannot be told to overrun either.
        let bytes = size_of_val(out);
        let offset = query::span_bytes(layout, u64::from(first_query));

        // A `D3D12_RANGE` is expressed in `usize`; only reachable on a 32-bit
        // host, where the resolve buffer could not have existed either.
        let begin = usize::try_from(offset).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "query offset {offset} does not fit this host's address space"
            ))
        })?;
        // The read range is not decoration on a readback heap: it is what tells
        // the runtime which bytes the CPU is about to look at.
        let read = D3D12_RANGE {
            Begin: begin,
            End: begin + bytes,
        };
        let mut mapped: *mut core::ffi::c_void = core::ptr::null_mut();
        // SAFETY: `resolve` is a live buffer on the readback heap this device
        // created with the set, and subresource 0 is the only one a buffer has.
        // Both pointers name live locals.
        unsafe { resolve.Map(0, Some(&read), Some(&mut mapped)) }.map_err(|error| {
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
        // SAFETY: `mapped` points at the resolve buffer's whole allocation,
        // which `create_query_set` sized for the set's whole query count, and
        // the span was bounds-checked against that count above. The two regions
        // cannot overlap: `out` is a caller-owned slice and the source is the
        // buffer's own mapping. The fence has passed the last submission naming
        // the set, whose lists ended with the resolve, so every byte it wrote
        // is visible.
        //
        // Copied as **bytes** into `out`, rather than as `u64`s out of the
        // mapping: `Map` promises no particular alignment for the pointer it
        // returns, so a `*const u64` built from it would be an unaligned read,
        // while `out` is a `&mut [u64]` and is aligned by construction. D3D12
        // wrote the results in this machine's own byte order, so the bytes are
        // the values.
        unsafe {
            core::ptr::copy_nonoverlapping(
                mapped.cast::<u8>().add(begin),
                out.as_mut_ptr().cast::<u8>(),
                bytes,
            );
        }
        // SAFETY: the matching `Unmap`. The written range is empty because this
        // call wrote nothing.
        unsafe {
            resolve.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        }
        Ok(layout)
    }

    /// Resolves every [`BindingResource`] in a batch against this device's
    /// tables, **before** the caller takes the lock.
    ///
    /// Separate from writing them because this device has exactly one
    /// [`Mutex`], which is not reentrant: resolving inside a call that already
    /// holds the guard would deadlock. It also means a batch naming one dead
    /// handle fails before any descriptor is written, so a group is never left
    /// half-updated by a caller error.
    fn resolve_bindings(
        &self,
        entries: &[BindGroupEntry],
    ) -> Result<Vec<binding::Resolved>, HalError> {
        let mut state = self.state();
        let owner = self.inner.owner;
        entries
            .iter()
            .map(|entry| match entry.resource {
                BindingResource::Buffer {
                    buffer,
                    offset,
                    size,
                } => {
                    let record = handle::lookup(&state.buffers, "buffer", buffer, owner)?;
                    if offset > record.size {
                        return Err(HalError::InvalidDescriptor(format!(
                            "binding {} starts at {offset} of a {}-byte buffer",
                            entry.binding, record.size
                        )));
                    }
                    let remaining = record.size - offset;
                    let size = if size == BindingResource::WHOLE_BUFFER {
                        remaining
                    } else if size > remaining {
                        return Err(HalError::InvalidDescriptor(format!(
                            "binding {} binds {size} bytes at offset {offset} of a {}-byte buffer",
                            entry.binding, record.size
                        )));
                    } else {
                        size
                    };
                    // SAFETY: `record.raw` is a live buffer resource this device
                    // owns a reference to. `GetGPUVirtualAddress` reads no
                    // pointer of ours and returns an address by value.
                    let address = unsafe { record.raw.GetGPUVirtualAddress() };
                    Ok(binding::Resolved::Buffer {
                        raw: record.raw.clone(),
                        address,
                        offset,
                        size,
                        capacity: record.size,
                        allocation: record.allocation,
                        location: record.location,
                    })
                }
                BindingResource::ImageView(view) => {
                    let (slot, image) = {
                        let record = handle::lookup(&state.views, "image view", view, owner)?;
                        // A sampled binding wants the shader resource view and a
                        // storage binding the unordered access one; both are
                        // written by `create_image_view` from the image's usage,
                        // so an image created without the usage the binding
                        // needs has no descriptor and says so here rather than
                        // binding the other one.
                        let slot = record
                            .descriptors
                            .shader_resource
                            .or(record.descriptors.unordered_access);
                        (slot, record.image.clone())
                    };
                    let Some(slot) = slot else {
                        return Err(HalError::InvalidDescriptor(format!(
                            "binding {} names an image view with no shader-readable descriptor, \
                             because its image was created without ImageUsage::SAMPLED or \
                             ImageUsage::STORAGE",
                            entry.binding
                        )));
                    };
                    Ok(binding::Resolved::View {
                        raw: image,
                        descriptor: state.descriptors.cpu_handle(slot),
                    })
                }
                BindingResource::Sampler(sampler) => {
                    let slot = handle::lookup(&state.samplers, "sampler", sampler, owner)?.slot;
                    Ok(binding::Resolved::Sampler {
                        descriptor: state.descriptors.cpu_handle(slot),
                    })
                }
            })
            .collect()
    }

    /// The `ID3D12Device` underneath, for the tests that need to build
    /// something against it directly.
    #[cfg(test)]
    pub(crate) fn raw(&self) -> &ID3D12Device {
        &self.inner.raw
    }

    /// Files a swapchain's back buffers in this device's tables and gives each
    /// one a whole-image render target view.
    ///
    /// Shared by `create_swapchain` and `reconfigure_swapchain`, which need the
    /// identical work: `ResizeBuffers` invalidates every `GetBuffer` result, so
    /// a reconfigure re-registers from scratch rather than patching.
    ///
    /// **Nothing is left half-created.** A failure part-way through destroys
    /// what this call already made, so the caller is not left with orphaned
    /// descriptors in the heaps and rows in the pools that no swapchain names.
    ///
    /// # Errors
    ///
    /// `GetBuffer`'s failure through [`swapchain::surface_error`], or
    /// `create_image_view`'s — which here can only be a descriptor heap that
    /// will not grow.
    fn register_backbuffers(
        &self,
        created: &swapchain::Created,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(Vec<ImageHandle>, Vec<ImageViewHandle>), SurfaceError> {
        let mut images: Vec<ImageHandle> = Vec::with_capacity(created.buffers as usize);
        let mut views: Vec<ImageViewHandle> = Vec::with_capacity(created.buffers as usize);
        let outcome = (|| -> Result<(), SurfaceError> {
            for index in 0..created.buffers {
                // SAFETY: `created.raw` is a live swapchain this device just
                // created or resized, `index` is below its buffer count, and
                // `ID3D12Resource` is the IID asked for — which is what a
                // D3D12 swapchain's buffers are.
                let raw: ID3D12Resource =
                    unsafe { created.raw.GetBuffer(index) }.map_err(|error| {
                        swapchain::surface_error(
                            &self.inner.raw,
                            "IDXGISwapChain::GetBuffer",
                            &error,
                        )
                    })?;
                if let Some(label) = desc.label {
                    label_object(&raw, label);
                }
                let slot = self.state().images.insert(ImageEntry {
                    owner: self.inner.owner.id,
                    raw,
                    // The format the *views* carry, which is what a render pass
                    // and a later `create_image_view` are checked against. The
                    // resource underneath is `present::buffer_format` of it —
                    // see `crate::swapchain`.
                    format: desc.format,
                    image_type: ImageType::D2,
                    // `TRANSFER_SRC` beside the attachment usage so a presented
                    // frame can be copied out — `crcbl screenshot`'s shape,
                    // and the same pair `crcbl-vk` puts on its swapchain
                    // images. Neither usage adds a descriptor beyond the render
                    // target view.
                    usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                    extent: Extent3d::d2(created.extent.0, created.extent.1),
                    mip_levels: 1,
                    slices: 1,
                    samples: 1,
                });
                let image = handle::stamp(self.inner.owner, slot);
                images.push(image);
                let view = self.create_image_view(&ImageViewDesc {
                    label: desc.label,
                    image,
                    view_type: ImageViewType::D2,
                    format: desc.format,
                    range: ImageSubresourceRange::all(desc.format),
                })?;
                views.push(view);
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            for view in views {
                self.destroy_image_view(view);
            }
            for image in images {
                self.destroy_image(image);
            }
            return Err(error);
        }
        Ok((images, views))
    }

    /// The offscreen ring's images: [`register_backbuffers`](Self::register_backbuffers)
    /// with `create_image` where `GetBuffer` was.
    ///
    /// The two are deliberately **not** one function with a flag. What they
    /// share is the rollback and the loop shape; what differs is every line
    /// that matters — where the resource comes from, what usage it carries, and
    /// what format it is created with. A ring image is this backend's own
    /// texture, so it takes the caller's format directly rather than
    /// `present::buffer_format`'s linear spelling: the sRGB strip exists only
    /// because `DXGI_SWAP_EFFECT_FLIP_DISCARD` rejects an `_SRGB` back buffer,
    /// and there is no swap effect here to reject anything.
    ///
    /// The usage set is `crcbl-vk`'s for the same ring, and each bit is load
    /// bearing: `COLOR_ATTACHMENT` because a frame is rendered into it,
    /// `TRANSFER_SRC` because a screenshot copies out of it, `TRANSFER_DST`
    /// because a pass may clear it through a copy, and `SAMPLED` because a
    /// tonemap reads the previous target.
    ///
    /// # Errors
    ///
    /// `create_image`'s — a descriptor D3D12 refuses, or an allocation that
    /// failed — or `create_image_view`'s, which here can only be a descriptor
    /// heap that will not grow.
    fn register_ring_images(
        &self,
        extent: (u32, u32),
        count: u32,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(Vec<ImageHandle>, Vec<ImageViewHandle>), SurfaceError> {
        let mut images: Vec<ImageHandle> = Vec::with_capacity(count as usize);
        let mut views: Vec<ImageViewHandle> = Vec::with_capacity(count as usize);
        let outcome = (|| -> Result<(), HalError> {
            for index in 0..count {
                let label = desc.label.map(|label| format!("{label} [{index}]"));
                let image = self.create_image(&ImageDesc {
                    label: label.as_deref(),
                    image_type: ImageType::D2,
                    extent: Extent3d::d2(extent.0, extent.1),
                    format: desc.format,
                    mip_levels: 1,
                    samples: 1,
                    usage: ImageUsage::COLOR_ATTACHMENT
                        | ImageUsage::TRANSFER_SRC
                        | ImageUsage::TRANSFER_DST
                        | ImageUsage::SAMPLED,
                })?;
                images.push(image);
                let view = self.create_image_view(&ImageViewDesc {
                    label: label.as_deref(),
                    image,
                    view_type: ImageViewType::D2,
                    format: desc.format,
                    range: ImageSubresourceRange::all(desc.format),
                })?;
                views.push(view);
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            for view in views {
                self.destroy_image_view(view);
            }
            for image in images {
                self.destroy_image(image);
            }
            return Err(SurfaceError::Hal(error));
        }
        Ok((images, views))
    }

    /// Builds the ring of plain images an offscreen surface's "swapchain" is.
    ///
    /// Nothing DXGI owns is created: no `IDXGISwapChain3`, so no back buffers,
    /// no waitable object and no `MakeWindowAssociation`. See
    /// [`crate::swapchain`] for the table of what each seam call does on one of
    /// these instead.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] through `swapchain::check_offscreen` for
    /// a descriptor the caps did not offer, or
    /// [`register_ring_images`](Self::register_ring_images)'.
    fn create_offscreen_ring(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainHandle, SurfaceError> {
        let (extent, count) = swapchain::check_offscreen(desc)?;
        let (images, views) = self.register_ring_images(extent, count, desc)?;
        let entry = SwapchainEntry {
            owner: self.inner.owner.id,
            composition: None,
            // The field that decides everything else about this entry.
            raw: None,
            // Nothing to wait on, which `swapchain::wait` answers immediately.
            waitable: swapchain::Waitable::none(),
            hwnd: OFFSCREEN_HWND,
            extent,
            composite_alpha: desc.composite_alpha,
            buffers: count,
            next_offscreen: 0,
            acquired: None,
            present_mode: present::resolve_offscreen_present_mode(desc.present_mode),
            flags: swapchain::NO_SWAP_CHAIN_FLAGS,
            images,
            views,
            ledger: present::PresentLedger::default(),
        };
        crcbl_core::log::info!(
            "crcbl-dx12: offscreen ring {}x{} {:?}, {count} image(s)",
            extent.0,
            extent.1,
            desc.format,
        );
        let handle = self.state().swapchains.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    /// The fence and value each of a submission's waits becomes.
    ///
    /// Resolved before any of them reaches the queue, for the reason
    /// [`Device::submit`] resolves its command buffers first: a submission that
    /// failed halfway would leave the queue holding some of the ordering the
    /// caller asked for and not the rest.
    ///
    /// Which value each wait carries is [`sync::wait_value`]'s decision, taken
    /// away from D3D12 so it can be checked on any host.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`].
    fn resolve_waits(
        &self,
        state: &DeviceState,
        submit: &SubmitInfo<'_>,
    ) -> Result<Vec<(ID3D12Fence, u64)>, HalError> {
        let mut out = Vec::with_capacity(submit.waits.len());
        for wait in submit.waits {
            let entry = handle::lookup(
                &state.semaphores,
                "semaphore",
                wait.semaphore,
                self.inner.owner,
            )?;
            let value = sync::wait_value(entry.is_timeline(), entry.submitted, wait.value);
            out.push((entry.raw.clone(), value));
        }
        Ok(out)
    }

    /// The fence and value each of a submission's signals becomes, with the
    /// handle so the entry's floor can be moved once the queue has taken it.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`], and
    /// [`HalError::InvalidDescriptor`] for a timeline signal that does not
    /// exceed everything already submitted onto that semaphore.
    fn resolve_signals(
        &self,
        state: &DeviceState,
        submit: &SubmitInfo<'_>,
    ) -> Result<Vec<(SemaphoreHandle, ID3D12Fence, u64)>, HalError> {
        let mut out: Vec<(SemaphoreHandle, ID3D12Fence, u64)> =
            Vec::with_capacity(submit.signals.len());
        for signal in submit.signals {
            let entry = handle::lookup(
                &state.semaphores,
                "semaphore",
                signal.semaphore,
                self.inner.owner,
            )?;
            // The floor is the highest value submitted onto this semaphore so
            // far, *including* by an earlier signal in this same `SubmitInfo` —
            // otherwise two signals on one semaphore in one submission would
            // both be checked against the stale value and could take the same
            // number twice. [`sync`] owns the rule and says what that costs.
            let floor = out
                .iter()
                .filter(|(handle, _, _)| *handle == signal.semaphore)
                .map(|(_, _, value)| *value)
                .max()
                .unwrap_or(entry.submitted);
            let value = sync::signal_value(entry.is_timeline(), floor, signal.value)?;
            out.push((signal.semaphore, entry.raw.clone(), value));
        }
        Ok(out)
    }
}

impl Device for Dx12Device {
    fn backend(&self) -> BackendKind {
        BackendKind::Dx12
    }

    fn caps(&self) -> DeviceCaps {
        self.inner.caps
    }

    /// What this backend does with each seam behaviour.
    ///
    /// **This is the backend mid-build, and the reasons say so.** D3D12 has
    /// every capability below; what is missing is this crate's expression of it,
    /// and each refusal names the slice that owes it. The buffer clear is not
    /// one of them: it lands as a copy out of [`DeviceInner::zero`], and the two
    /// *valued* fills this backend once declined left with the seam verb's
    /// `value`.
    ///
    /// The honest reading of this list is that `crcbl-dx12` is the furthest from
    /// parity of the five, and the point of writing it down is that the number
    /// is now visible instead of being spread across twenty-six refusal sites.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such.
    #[deny(clippy::wildcard_enum_match_arm)]
    fn supports(&self, capability: Capability) -> Support {
        let has = self.inner.caps.features;
        let gated = |feature: Features, why: &'static str| -> Support {
            Support::granted(has, feature, why)
        };
        match capability {
            // A CopyBufferRegion in a loop; see crate::command's clear_buffer
            // and DeviceInner::zero.
            Capability::BufferFillZero => Support::Yes,
            // Both sides are subresource-index locations, which is the copy
            // `crate::command::plan_image_copy` builds — including the plane
            // slice a depth format's aspect names, since an image-to-image copy
            // needs no placed footprint at all.
            Capability::ImageToImageCopy => Support::Yes,
            // `crate::conv::copy_footprint_format` is the placed footprint's
            // fourth column and `crate::command::plan_copy` lays the rows out
            // against the plane's own texel, so a depth plane copies both ways.
            // The capability asks whether the backend has an expression for the
            // copy at all; the one pair D3D12 withholds — `D24UnormS8Uint`'s
            // depth plane, which no fully typed single-plane DXGI format
            // describes — is refused by name at the call, which is what the
            // capability's own documentation says a `Yes` still does.
            Capability::DepthImageCopy => Support::Yes,
            // `crate::command`'s `end_render_pass` records the
            // `ResolveSubresource` a resolve view asks for, one call per array
            // layer, and `crate::resolve` refuses by name every pairing the seam
            // allows and D3D12 has no such call for — a format or extent
            // mismatch, a volume, a destination that is itself multisampled.
            // The capability asks whether the backend has an expression for the
            // resolve at all, which is what those refusals leave intact.
            Capability::MsaaResolveAttachment => Support::Yes,
            Capability::StencilReference => Support::Yes,
            Capability::DrawIndirectCount => gated(
                Features::DRAW_INDIRECT_COUNT,
                "this device reports no DRAW_INDIRECT_COUNT",
            ),
            // An `ID3D12CommandSignature` is built per stride, so a padded one
            // is described rather than assumed away.
            Capability::IndirectArgumentPaddedStride => Support::Yes,
            // `pipeline::mesh` packs the subobject stream and the encoder records
            // `DispatchMesh` and its indirect twin; `adapter::features_of`
            // reports both stages where the mesh tier and the shader model are
            // there.
            Capability::MeshShading => {
                gated(Features::MESH_SHADER, "this device reports no MESH_SHADER")
            }
            Capability::TaskShaderStage => {
                gated(Features::TASK_SHADER, "this device reports no TASK_SHADER")
            }
            Capability::UpdateBindGroup => Support::Yes,
            // `create_pipeline_layout` builds a
            // `D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS` parameter at the `b`
            // register the committed DXIL puts the block at, and
            // `CommandEncoder::push_constants` sets it through
            // `SetGraphicsRoot32BitConstants` or its compute twin. Root
            // constants are core D3D12, so the gate below never fires — it is
            // the flag's own arm, not a device question.
            Capability::PushConstants => gated(
                Features::PUSH_CONSTANTS,
                "this device reports no PUSH_CONSTANTS",
            ),
            Capability::BindlessDescriptorArray => gated(
                Features::DESCRIPTOR_INDEXING,
                "this device reports no DESCRIPTOR_INDEXING, so its resource binding tier is below \
                 3",
            ),
            Capability::StorageImageBinding => Support::Yes,
            Capability::PolygonModeLine => gated(
                Features::POLYGON_MODE_LINE,
                "this device reports no POLYGON_MODE_LINE",
            ),
            Capability::DepthClamp => {
                gated(Features::DEPTH_CLAMP, "this device reports no DEPTH_CLAMP")
            }
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this device reports no SAMPLER_ANISOTROPY",
            ),
            // `CreateQueryHeap` takes all three heap types on every D3D12
            // device, so `features_of` reports the three flags unconditionally
            // — but the answer is still read off this device's own caps, for the
            // reason the semaphore arms below give. `Device::create_query_set`
            // builds the heap and the readback buffer a result comes back
            // through, `RenderPassDesc::timestamp_writes` and
            // `CommandEncoder::resolve_query_set` record `EndQuery` and
            // `ResolveQueryData`, and
            // `Device::query_results` submits a resolve of its own and reads it.
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this device reports no TIMESTAMP_QUERY",
            ),
            // **Not a device question, unlike the two query arms around it.**
            // `CreateQueryHeap` takes `D3D12_QUERY_HEAP_TYPE_OCCLUSION` on every
            // D3D12 device and `features_of` reports the flag unconditionally,
            // so a gate here would never fire; what is missing is a verb on
            // `crcbl_hal::CommandEncoder` that would put a `BeginQuery` and an
            // `EndQuery` around a draw, and no device supplies one.
            // `create_query_set` refuses the same set with the same sentence.
            Capability::OcclusionQuery => Support::No(crcbl_hal::NO_OCCLUSION_QUERY_VERB),
            Capability::PipelineStatisticsQuery => gated(
                Features::PIPELINE_STATISTICS_QUERY,
                "this device reports no PIPELINE_STATISTICS_QUERY",
            ),
            Capability::GpuClock => gated(
                Features::GPU_CLOCK,
                "this device was opened without GPU_CLOCK",
            ),
            // `CreateFence` is on every D3D12 device, so `features_of` reports
            // the flag unconditionally — but the answer is still the device's
            // rather than a constant, because a backend claiming a capability
            // its own caps deny is the lie this enum exists to catch.
            // `ID3D12Fence` carries all three: `GetCompletedValue` to read,
            // `SetEventOnCompletion` to wait, and a CPU-side `Signal` to
            // advance. One object, so one flag.
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE",
            ),
            // D3D12 has one primitive, so a binary semaphore is the same
            // `ID3D12Fence` driven one integer at a time and it is handed out
            // whatever the flag says — which is what the seam requires, since a
            // device with no timeline must still have a binary one to give.
            Capability::BinarySemaphore => Support::Yes,
            // A real `ID3D12Fence` blocks until somebody signals it, and it has
            // a CPU-side `Signal` of its own, so `ID3D12CommandQueue::Wait` may
            // be issued for a value nothing has submitted yet — which is how
            // D3D12 expresses ordering in the first place.
            Capability::TimelineWaitBeforeSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE, so there is no timeline to wait on",
            ),
        }
    }

    /// The graphics queue, and only ever the graphics queue.
    ///
    /// D3D12's command list types are exactly this enum's three variants —
    /// which is what [`QueueKind`] says is why it is not named `QueueFamily` —
    /// so [`QueueKind::Compute`] and [`QueueKind::Transfer`] are creatable and
    /// deliberately not created. The seam ties each to a feature
    /// ([`Features::ASYNC_COMPUTE_QUEUE`], [`Features::TRANSFER_QUEUE`]), this
    /// backend reports neither, and a queue handed out for a feature that is not
    /// reported is the flag-without-a-call mistake in reverse.
    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        match kind {
            QueueKind::Graphics => Some(handle::queue(self.inner.owner, kind)),
            QueueKind::Compute | QueueKind::Transfer => None,
        }
    }

    // --- resources ---

    /// Creates a buffer as a committed resource on the heap its memory location
    /// names.
    ///
    /// Committed rather than placed: a placed resource needs a suballocator over
    /// `ID3D12Heap`, which is what `gpu-allocator` is to `crcbl-vk`, and picking
    /// one is a decision with a lifetime and defragmentation story attached.
    /// **Committed is correct and slower**, which is the right direction for a
    /// slice with no frame loop to be slow in.
    ///
    /// There is no [`BufferUsage::DEVICE_ADDRESS`](crcbl_hal::BufferUsage::DEVICE_ADDRESS)
    /// check, and that is not an omission: every D3D12 buffer answers
    /// `GetGPUVirtualAddress`, which is why `crcbl_dx12::adapter` reports
    /// [`Features::BUFFER_DEVICE_ADDRESS`] unconditionally. A check against a
    /// feature that is always present is a check that cannot fail.
    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "BufferDesc::size must be non-zero".to_string(),
            ));
        }
        // **The allocation, not the requested size.** A buffer that may be bound
        // as a constant buffer is padded to a whole number of D3D12's
        // 256-byte blocks here, because the view over it has to be one and a
        // view may not run past its resource — see `crate::buffer`, which owns
        // that arithmetic and its tests. The table below keeps `desc.size`, so
        // nothing above the seam can see the difference.
        let allocation = buffer::allocation_size(desc.size, desc.usage)?;
        let resource_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            // Zero means "the default for this resource", which for a buffer is
            // the 64 KiB D3D12 requires.
            Alignment: 0,
            Width: allocation,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            // A buffer is untyped in D3D12; the format belongs to the view.
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            // The only layout a buffer may have.
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: conv::buffer_flags(desc.usage, desc.memory),
        };
        let create = |heap: D3D12_HEAP_TYPE| -> Result<ID3D12Resource, HalError> {
            let properties = heap_properties(heap);
            let mut resource: Option<ID3D12Resource> = None;
            // SAFETY: both descriptors are live, fully initialised locals
            // borrowed for the duration of the call, and `resource` is a live
            // `Option` the call writes through. The initial state is the one
            // D3D12 requires for this heap type — see `conv::initial_state`,
            // which is the only source of it — and no optimised clear value is
            // passed, which is legal for a buffer and required for one.
            unsafe {
                self.inner.raw.CreateCommittedResource(
                    &properties,
                    D3D12_HEAP_FLAG_NONE,
                    &resource_desc,
                    conv::initial_state(heap),
                    None,
                    &mut resource,
                )
            }
            .map_err(|error| {
                creation_error(&self.inner.raw, "CreateCommittedResource (buffer)", &error)
            })?;
            resource.ok_or_else(|| {
                HalError::Backend(
                    "CreateCommittedResource reported success and wrote no buffer".to_string(),
                )
            })
        };
        let heap = conv::heap_type(desc.memory, self.inner.gpu_upload_heap);
        // **Video memory full is not the end of an upload buffer**: the GPU
        // upload heap is video memory, and the upload heap in system memory
        // still has room, as `crcbl-vk` falls back from device-local to plain
        // host-visible memory for the same location.
        let raw = match create(heap) {
            Err(HalError::OutOfDeviceMemory) if heap == D3D12_HEAP_TYPE_GPU_UPLOAD => {
                crcbl_core::log::debug!(
                    "crcbl-dx12: no room on the GPU upload heap for a {allocation}-byte buffer; \
                     placing it on the upload heap"
                );
                create(D3D12_HEAP_TYPE_UPLOAD)?
            }
            created => created?,
        };
        if let Some(label) = desc.label {
            label_object(&raw, label);
        }

        let handle = self.state().buffers.insert(BufferEntry {
            owner: self.inner.owner.id,
            raw,
            size: desc.size,
            allocation,
            location: desc.memory,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        let mut state = self.state();
        drop(handle::take_owned(
            &mut state.buffers,
            buffer,
            self.inner.owner,
        ));
    }

    /// Copies `data` into a host-visible buffer.
    ///
    /// # Anything but `HostUpload` is refused, never silently dropped
    ///
    /// A [`MemoryLocation::DeviceLocal`] buffer lives on the default heap, which
    /// `ID3D12Resource::Map` rejects — D3D12's only route into one is a copy
    /// from a buffer on the upload heap, and the copy command list is the DX12
    /// command slice. So this refuses with [`HalError::InvalidDescriptor`]
    /// naming the location, which is both what the seam documents ("
    /// `InvalidDescriptor` … if the buffer is not host-visible") and what
    /// `crcbl-vk` and `crcbl-mtl` answer for the same call, so the backends
    /// disagree about nothing.
    ///
    /// [`MemoryLocation::HostReadback`] is refused beside it, and that one is
    /// worth saying out loud because D3D12 *will* map it: a readback heap is
    /// cached, CPU-readable memory a copy fills, so it is mappable and still not
    /// an upload target. This backend gated on "is it mappable" until
    /// 2026-09-03, which let the same call succeed here and fail on the
    /// reference backend. A test that wants a sentinel in a readback buffer
    /// writes it through the mapping itself — see `tests::prime`.
    ///
    /// # The map ranges are not decoration
    ///
    /// `Map` is given an empty read range and `Unmap` the exact range written.
    /// Both matter on a discrete GPU: an empty read range tells the runtime the
    /// CPU will not read what is there, and a precise written range is what
    /// keeps a write-combined upload buffer from flushing bytes nobody touched.
    /// Passing `None` to either is the "assume everything" answer and is
    /// correct, slowly — which for a staging ring written every frame is the
    /// wrong default to start from.
    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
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

    /// Records what a later [`Device::poll_readback`] has to wait for.
    ///
    /// Nothing happens on the GPU here and nothing blocks: the whole request is
    /// a completion point plus a range, which is what makes the seam's
    /// poll-shaped readback implementable in a browser and is why this backend
    /// is shaped the same way. See [`crcbl_hal::readback`].
    ///
    /// # `after` is a completion point, so it must be a timeline
    ///
    /// [`ReadbackDesc::after`] names a semaphore and a value, and the poll
    /// reads that counter instead of the device fence. A **binary** semaphore
    /// is refused rather than approximated: it has no CPU-visible value, so
    /// there is nothing for a poll to compare against and the readback would
    /// resolve against the wrong completion point — handing back whatever
    /// happened to be in the buffer. `crcbl-mtl` refuses the same case for the
    /// same reason.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`],
    /// [`HalError::InvalidDescriptor`] for a buffer that is not
    /// [`MemoryLocation::HostReadback`] or a range outside it, and
    /// [`HalError::Unsupported`] for an `after` naming a binary semaphore.
    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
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

    /// A poll, never a wait.
    ///
    /// The fence is sampled and the answer is [`ReadbackState::Pending`] if it
    /// has not arrived — no event is armed and nothing blocks, because a caller
    /// polling once per frame must not lose the frame to a readback that is one
    /// submission late.
    ///
    /// Both completion points are read the same way — a counter sampled, never
    /// an event armed. [`ReadbackWait::Submission`] reads the device fence and
    /// [`ReadbackWait::Timeline`] reads the caller's semaphore; neither blocks.
    ///
    /// The buffer and the semaphore are re-resolved from the handles stored at
    /// request time rather than kept as pointers, so either one destroyed
    /// between the request and the poll fails lookup instead of being read
    /// through a reference the caller thought they had released.
    fn poll_readback(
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

    /// Drops the tracking entry.
    ///
    /// There is no driver object: the mapping belongs to the buffer, which the
    /// caller still owns, and the completion point is a number.
    fn destroy_readback(&self, readback: ReadbackHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.readbacks, readback, self.inner.owner);
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        validate::check_image(&self.inner.caps, desc)?;
        let extent = desc.extent;
        let mip_levels = desc.mip_levels.max(1);
        let samples = desc.samples.max(1);
        // One field for two meanings, which is exactly what `depth_or_layers`
        // already is: D3D12 spells a volume's depth and an array's layer count
        // in the same 16-bit `DepthOrArraySize`, so there is nothing to choose
        // between here.
        //
        // `DepthOrArraySize` and `MipLevels` are 16-bit in the resource
        // descriptor. The limit checks above bound both, so this is the
        // conversion those checks make safe rather than a second policy.
        let depth_or_array = u16::try_from(extent.depth_or_layers).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "{} layers or slices do not fit D3D12's 16-bit DepthOrArraySize",
                extent.depth_or_layers
            ))
        })?;
        let mips = u16::try_from(mip_levels).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "{mip_levels} mip levels do not fit D3D12's 16-bit MipLevels"
            ))
        })?;

        let resource_desc = D3D12_RESOURCE_DESC {
            Dimension: conv::resource_dimension(desc.image_type),
            Alignment: 0,
            Width: u64::from(extent.width),
            Height: extent.height,
            DepthOrArraySize: depth_or_array,
            MipLevels: mips,
            Format: conv::resource_format(desc.format, desc.usage),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: samples,
                // The default pattern. A non-zero quality names a vendor
                // pattern from `CheckFeatureSupport`, which is a per-format
                // query this backend does not make — and asking for one that
                // does not exist fails resource creation.
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: conv::image_flags(desc.usage),
        };
        // An image is device-local — the default heap — and `ImageDesc` has no
        // field that could say otherwise. D3D12 is the reason: its upload and
        // readback heaps admit `D3D12_RESOURCE_DIMENSION_BUFFER` only.
        let properties = heap_properties(D3D12_HEAP_TYPE_DEFAULT);
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: as `create_buffer` — live descriptors borrowed for the call,
        // a live out-parameter, and the initial state D3D12 requires for the
        // default heap. No optimised clear value is passed: it is a hint, and a
        // wrong one costs more than none at all.
        unsafe {
            self.inner.raw.CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &resource_desc,
                conv::initial_state(D3D12_HEAP_TYPE_DEFAULT),
                None,
                &mut resource,
            )
        }
        .map_err(|error| {
            creation_error(&self.inner.raw, "CreateCommittedResource (image)", &error)
        })?;
        let raw = resource.ok_or_else(|| {
            HalError::Backend(
                "CreateCommittedResource reported success and wrote no image".to_string(),
            )
        })?;
        if let Some(label) = desc.label {
            label_object(&raw, label);
        }

        let handle = self.state().images.insert(ImageEntry {
            owner: self.inner.owner.id,
            raw,
            format: desc.format,
            image_type: desc.image_type,
            usage: desc.usage,
            extent,
            mip_levels,
            slices: extent.depth_or_layers,
            samples,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_image(&self, image: ImageHandle) {
        let mut state = self.state();
        drop(handle::take_owned(
            &mut state.images,
            image,
            self.inner.owner,
        ));
    }

    /// Creates the descriptors a view of `desc.image` needs.
    ///
    /// # The view format must equal the image's, and that is a real gap
    ///
    /// [`ImageViewDesc::format`](crcbl_hal::ImageViewDesc::format) is documented
    /// as free to differ from its image's "for sRGB reinterpretation", and
    /// `crcbl-mtl` honours that. **This backend refuses it**, because D3D12
    /// offers two ways to allow the cast and neither is free:
    ///
    /// * Create every colour image with a **typeless** format. That works
    ///   everywhere and gives up the driver's format-specific compression on
    ///   every render target in the engine, for a capability almost none of them
    ///   use.
    /// * Query `D3D12_FEATURE_DATA_D3D12_OPTIONS3::CastingFullyTypedFormatSupported`
    ///   and allow the cast where it is reported. That makes the seam's promise
    ///   hold on some machines and not others, which is the "correct on one
    ///   class of machine" failure `crcbl-mtl`'s storage-mode decision was
    ///   written to avoid.
    ///
    /// Refusing uniformly is the only one of the three that is honest on every
    /// machine, so that is what this does — with the reason in the error. The
    /// depth spelling is *not* a reinterpretation and is handled underneath: a
    /// sampled depth image is stored typeless and its shader view names the
    /// depth plane's format, both derived from the one seam format the caller
    /// passed.
    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        let mut state = self.state();
        // Everything the view needs is copied out of the entry here, so the
        // borrow of the image table ends before the descriptor heaps — in the
        // same lock — are borrowed mutably below.
        let (image, image_format, image_type, usage, extent, levels, slices, samples) = {
            let entry = handle::lookup(&state.images, "image", desc.image, self.inner.owner)?;
            (
                entry.raw.clone(),
                entry.format,
                entry.image_type,
                entry.usage,
                entry.extent,
                entry.mip_levels,
                entry.slices,
                entry.samples,
            )
        };
        if desc.format != image_format {
            return Err(HalError::InvalidDescriptor(format!(
                "a view of a {image_format:?} image cannot be created as {:?}: D3D12 permits a \
                 differing view format only on a typeless resource, and this backend stores \
                 colour images with their own format so the driver can compress them",
                desc.format
            )));
        }

        validate::check_view_type(image_type, slices, desc)?;

        let range = desc.range;
        if range.base_mip >= levels || range.base_layer >= slices {
            return Err(HalError::InvalidDescriptor(format!(
                "view starts at mip {} layer {}, and the image has {levels} mips and {slices} \
                 layers",
                range.base_mip, range.base_layer
            )));
        }
        let sub = Subresource {
            base_mip: range.base_mip,
            mip_count: resolve_count(range.mip_count, range.base_mip, levels),
            base_layer: range.base_layer,
            layer_count: resolve_count(range.layer_count, range.base_layer, slices),
            samples,
        };
        if sub.mip_count == 0 || sub.layer_count == 0 {
            return Err(HalError::InvalidDescriptor(
                "an image view covering no mip levels or no layers is not a view".to_string(),
            ));
        }
        let built = validate::build_views(image_format, usage, desc, sub)?;

        // What the attachment descriptors below address, worked out here because
        // this is the last place the image's own geometry is in hand. A render
        // target or depth stencil view covers exactly one mip — `Subresource`
        // says so — so `base_mip` is the mip, and `attached_layers` is what
        // decides how many array layers the descriptor reaches rather than how
        // many the caller's range names.
        let attached = resolve::Attachment {
            format: image_format,
            image_type,
            samples,
            subresource: subresource_index(sub.base_mip, sub.base_layer, levels),
            layer_stride: levels,
            layers: resolve::attached_layers(desc.view_type, sub.layer_count),
            extent: mip_extent(extent, image_type, sub.base_mip),
        };

        // Every slot is taken before any descriptor is written, so a heap that
        // will not grow leaves nothing half-created — and the ones already taken
        // go back rather than leaking.
        let mut descriptors = ViewDescriptors::default();
        let mut failure = None;
        for (wanted, kind, out) in [
            (
                built.shader_resource.is_some(),
                Kind::ShaderResource,
                &mut descriptors.shader_resource,
            ),
            (
                built.unordered_access.is_some(),
                Kind::ShaderResource,
                &mut descriptors.unordered_access,
            ),
            (
                built.render_target.is_some(),
                Kind::RenderTarget,
                &mut descriptors.render_target,
            ),
            (
                built.depth_stencil.is_some(),
                Kind::DepthStencil,
                &mut descriptors.depth_stencil,
            ),
            (
                built.depth_stencil_read_only.is_some(),
                Kind::DepthStencil,
                &mut descriptors.depth_stencil_read_only,
            ),
        ] {
            if !wanted || failure.is_some() {
                continue;
            }
            match state.descriptors.allocate(&self.inner.raw, kind) {
                Ok(slot) => *out = Some(slot),
                Err(error) => failure = Some(error),
            }
        }
        if let Some(error) = failure {
            for slot in descriptors.slots() {
                state.descriptors.free(slot);
            }
            return Err(error);
        }

        // Writing a descriptor cannot fail and cannot report: every one of these
        // returns `void`. That is why the whole descriptor was validated in
        // `build_views` above.
        if let (Some(view_desc), Some(slot)) = (built.shader_resource, descriptors.shader_resource)
        {
            let at = state.descriptors.cpu_handle(slot);
            // SAFETY: `image` is a live resource this device created, `view_desc`
            // is a fully initialised descriptor borrowed for the call, and `at`
            // is a descriptor this device just allocated out of a
            // `CBV_SRV_UAV` heap — which is the heap type
            // `CreateShaderResourceView` writes into.
            unsafe {
                self.inner
                    .raw
                    .CreateShaderResourceView(&image, Some(&view_desc), at);
            }
        }
        if let (Some(view_desc), Some(slot)) =
            (built.unordered_access, descriptors.unordered_access)
        {
            let at = state.descriptors.cpu_handle(slot);
            // SAFETY: as above. The counter resource is `None`, which is the
            // only legal value for a texture UAV — append/consume counters are
            // a buffer feature.
            unsafe {
                self.inner
                    .raw
                    .CreateUnorderedAccessView(&image, None, Some(&view_desc), at);
            }
        }
        if let (Some(view_desc), Some(slot)) = (built.render_target, descriptors.render_target) {
            let at = state.descriptors.cpu_handle(slot);
            // SAFETY: as above, into an `RTV` heap.
            unsafe {
                self.inner
                    .raw
                    .CreateRenderTargetView(&image, Some(&view_desc), at);
            }
        }
        for (view_desc, slot) in [
            (built.depth_stencil, descriptors.depth_stencil),
            (
                built.depth_stencil_read_only,
                descriptors.depth_stencil_read_only,
            ),
        ] {
            let (Some(view_desc), Some(slot)) = (view_desc, slot) else {
                continue;
            };
            let at = state.descriptors.cpu_handle(slot);
            // SAFETY: as above, into a `DSV` heap.
            unsafe {
                self.inner
                    .raw
                    .CreateDepthStencilView(&image, Some(&view_desc), at);
            }
        }

        let handle = state.views.insert(ViewEntry {
            owner: self.inner.owner.id,
            descriptors,
            attached,
            image,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_image_view(&self, view: ImageViewHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.views, view, self.inner.owner) else {
            return;
        };
        for slot in entry.descriptors.slots() {
            state.descriptors.free(slot);
        }
    }

    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        let cap = self.inner.caps.limits.max_sampler_anisotropy;
        if desc.anisotropy < 1.0 {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} is below 1.0, which is the value that disables it",
                desc.anisotropy
            )));
        }
        if desc.anisotropy > cap {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} exceeds max_sampler_anisotropy {cap}",
                desc.anisotropy
            )));
        }
        let Some(filter) = conv::filter(desc) else {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} with min {:?} / mag {:?} / mip {:?} is not a D3D12 filter: \
                 D3D12_FILTER_ANISOTROPIC is linear on all three, and leaving MaxAnisotropy set \
                 beside a point filter would sample one tap while claiming {}",
                desc.anisotropy, desc.min_filter, desc.mag_filter, desc.mip_filter, desc.anisotropy
            )));
        };

        // D3D12 takes an integer here; the seam's `f32` is a Vulkan-shaped
        // spelling of the same knob. Truncating rather than rounding keeps the
        // promise a limit makes: never sample with more taps than the caller
        // asked for.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let anisotropy = desc.anisotropy.min(cap) as u32;
        let sampler_desc = D3D12_SAMPLER_DESC {
            Filter: filter,
            AddressU: conv::address_mode(desc.address_mode[0]),
            AddressV: conv::address_mode(desc.address_mode[1]),
            AddressW: conv::address_mode(desc.address_mode[2]),
            // The seam has no LOD bias, and zero is "no bias" rather than a
            // value picked here.
            MipLODBias: 0.0,
            MaxAnisotropy: anisotropy.max(1),
            // A non-comparison sampler ignores this field, and `ALWAYS` is the
            // neutral filler for it. The debug layer says so out loud —
            // `CREATE_SAMPLER_COMPARISON_FUNC_IGNORED`, "This is OK, as the
            // ComparisonFunc will simply be ignored" — which is why that id is
            // in `crate::debug`'s `ALLOWED`, with the argument and with what
            // would retire it.
            ComparisonFunc: desc
                .compare
                .map_or(D3D12_COMPARISON_FUNC_ALWAYS, conv::comparison_func),
            // Transparent black, which is what the seam's `ClampToBorder`
            // documents and what a shadow atlas needs; opaque black would put a
            // black frame around every clamped sample.
            BorderColor: [0.0, 0.0, 0.0, 0.0],
            MinLOD: desc.lod_min,
            MaxLOD: desc.lod_max,
        };

        let mut state = self.state();
        let slot = state.descriptors.allocate(&self.inner.raw, Kind::Sampler)?;
        let at = state.descriptors.cpu_handle(slot);
        // SAFETY: `sampler_desc` is a fully initialised descriptor borrowed for
        // the call, and `at` is a descriptor this device just allocated out of a
        // `SAMPLER` heap — the only heap type `CreateSampler` writes into.
        unsafe { self.inner.raw.CreateSampler(&sampler_desc, at) };

        let handle = state.samplers.insert(SamplerEntry {
            owner: self.inner.owner.id,
            slot,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.samplers, sampler, self.inner.owner) else {
            return;
        };
        state.descriptors.free(entry.slot);
    }

    // --- shaders and pipelines ---

    /// Validates the caller's DXIL containers and files them.
    ///
    /// See [`crate::pipeline`] for why nothing is compiled, why the containers
    /// are parsed here rather than left to the driver, and why a module holds
    /// **one container per entry point**.
    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        let entry = crate::dxil::module(desc, self.inner.owner.id)?;
        let handle = self.state().shader_modules.insert(Arc::new(entry));
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.shader_modules, module, self.inner.owner);
    }

    /// Plans the descriptor ranges a set becomes. See [`crate::binding`].
    ///
    /// `plan_layout` runs `BindGroupLayoutDesc::check_entries` — the seam's own
    /// rules, mesh-stage visibility among them — before adding what only D3D12
    /// refuses.
    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        let record = binding::plan_layout(desc, &self.inner.caps, self.inner.owner.id)?;
        let handle = self.state().bind_group_layouts.insert(record);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.bind_group_layouts, layout, self.inner.owner);
    }

    /// Takes a block in the shader-visible heaps and writes the descriptors.
    ///
    /// The entries are applied through the same path
    /// [`update_bind_group`](Self::update_bind_group) uses, so a group created
    /// with entries and one created empty and then updated are the same object.
    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
        // Resolved before the lock is taken, because resolving takes it: a
        // `Mutex` is not reentrant and this device has exactly one.
        let resolved = self.resolve_bindings(desc.entries)?;
        let mut guard = self.state();
        // Through the guard once, so the pools and the heaps below are disjoint
        // field borrows rather than two borrows of the guard.
        let state = &mut *guard;
        let layout = handle::lookup(
            &state.bind_group_layouts,
            "bind group layout",
            desc.layout,
            self.inner.owner,
        )?;
        let (views, samplers) =
            binding::allocate_group(&self.inner.raw, &mut state.visible, layout, desc)?;
        let mut record = BindGroupRecord {
            owner: self.inner.owner.id,
            layout: desc.layout,
            views,
            samplers,
            // One slot per dynamic binding, in the layout's ascending order, so
            // the group's addresses and the layout's root plans index each
            // other. Unwritten until an entry names the binding, which a bind
            // refuses rather than reading as zero.
            roots: vec![binding::BoundBuffer::default(); layout.roots.len()],
            retained: retained(&resolved),
        };

        // The writes are one expression so their borrow of the layout table ends
        // before the error arm needs `state.visible` mutably to give the block
        // back — which it must, or a group that failed half way through would
        // leak its descriptors for the device's lifetime.
        let mut roots: Vec<(usize, binding::BoundBuffer)> = Vec::new();
        let written = desc.entries.iter().zip(&resolved).try_for_each(
            |(entry, resource)| -> Result<(), HalError> {
                let layout = handle::lookup(
                    &state.bind_group_layouts,
                    "bind group layout",
                    desc.layout,
                    self.inner.owner,
                )?;
                if let Some(bound) = binding::write_entry(
                    &self.inner.raw,
                    &state.visible,
                    layout,
                    &record,
                    entry,
                    resource,
                )? {
                    roots.push(bound);
                }
                Ok(())
            },
        );
        if let Err(error) = written {
            binding::free_group(&mut state.visible, &record);
            // The references were taken before the writes and are dropped with
            // the record, which never reaches a pool.
            record.retained.clear();
            return Err(error);
        }
        // After the loop rather than inside it, because a dynamic binding's
        // address is the record's and the loop borrows the record to reach the
        // heaps.
        for (index, bound) in roots {
            if let Some(slot) = record.roots.get_mut(index) {
                *slot = bound;
            }
        }
        let handle = state.bind_groups.insert(record);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    /// Rewrites some of a group's descriptors.
    ///
    /// The references the group holds **grow** rather than being replaced: a
    /// descriptor this call overwrote may still be recorded into a command
    /// buffer that has not been submitted, so releasing the resource behind it
    /// now would be the use-after-free the retire queue exists to prevent. The
    /// group's own destruction is what drops them.
    fn update_bind_group(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        let resolved = self.resolve_bindings(entries)?;
        let mut guard = self.state();
        let state = &mut *guard;
        // Resolved before the loop rather than inside it, so an *empty* batch
        // against a destroyed group is still the `InvalidHandle` it should be
        // rather than a silent success.
        let index = {
            let record = handle::lookup(&state.bind_groups, "bind group", group, self.inner.owner)?;
            record.layout
        };
        let mut roots: Vec<(usize, binding::BoundBuffer)> = Vec::new();
        for (entry, resource) in entries.iter().zip(&resolved) {
            let record = handle::lookup(&state.bind_groups, "bind group", group, self.inner.owner)?;
            let layout = handle::lookup(
                &state.bind_group_layouts,
                "bind group layout",
                index,
                self.inner.owner,
            )?;
            if let Some(bound) = binding::write_entry(
                &self.inner.raw,
                &state.visible,
                layout,
                record,
                entry,
                resource,
            )? {
                roots.push(bound);
            }
        }
        let slot = handle::local::<BindGroupRecord, _>("bind group", group, self.inner.owner)?;
        if let Some(record) = state.bind_groups.get_mut(slot) {
            record.retained.extend(retained(&resolved));
            // As `create_bind_group`: a root descriptor's address is state on
            // the record rather than a descriptor in a heap, so it is written
            // once the loop's borrow of the record has ended.
            for (index, bound) in roots {
                if let Some(root) = record.roots.get_mut(index) {
                    *root = bound;
                }
            }
        }
        Ok(())
    }

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        let mut state = self.state();
        let Some(record) = handle::take_owned(&mut state.bind_groups, group, self.inner.owner)
        else {
            return;
        };
        binding::free_group(&mut state.visible, &record);
    }

    /// Builds a root signature from the sets. See [`crate::pipeline`].
    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        let ceiling = self.inner.caps.limits.max_bind_groups as usize;
        if desc.bind_group_layouts.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} bind group layouts exceed this device's limit of {ceiling}",
                desc.bind_group_layouts.len()
            )));
        }
        let mut state = self.state();
        let mut sets = Vec::with_capacity(desc.bind_group_layouts.len());
        let mut placed = Vec::new();
        // Each set's registers are its binding numbers in the space its index
        // names, so no set's assignment depends on another's. See
        // `crate::binding`.
        for (index, handle) in desc.bind_group_layouts.iter().enumerate() {
            let record = handle::lookup(
                &state.bind_group_layouts,
                "bind group layout",
                *handle,
                self.inner.owner,
            )?;
            let space = crate::root::space_of(index)?;
            sets.push((*handle, binding::ranges(record, space)));
            placed.extend(crate::registers::place_set(
                &record.entries,
                space,
                &self.inner.caps.limits,
            ));
        }
        // `b0` in a space of its own, past every set's. See `crate::root`.
        let push = crate::root::plan_push_constants(desc.push_constants, &self.inner.caps)?;
        let registers = crate::registers::LayoutRegisters {
            bindings: placed,
            push_constants: push.map(|constants| (constants.space, constants.register)),
        };
        let entry = pipeline::layout(
            &self.inner.raw,
            desc,
            &sets,
            push,
            registers,
            self.inner.owner.id,
        )?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = state.pipeline_layouts.insert(Arc::new(entry));
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.pipeline_layouts, layout, self.inner.owner);
    }

    /// Builds a `D3D12_GRAPHICS_PIPELINE_STATE_DESC` and the object from it.
    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let ceiling = self.inner.caps.limits.max_color_attachments as usize;
        if desc.color_targets.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} colour targets exceed this device's limit of {ceiling}",
                desc.color_targets.len()
            )));
        }
        // Under the lock: resolve, and take a reference to each entry. See the
        // module docs on why the compile below runs without it.
        let (layout, vertex, fragment) = {
            let state = self.state();
            let layout = handle::lookup(
                &state.pipeline_layouts,
                "pipeline layout",
                desc.layout,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let vertex = handle::lookup(
                &state.shader_modules,
                "shader module",
                desc.vertex.module,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let fragment = match desc.fragment {
                Some(entry) => Some(
                    handle::lookup(
                        &state.shader_modules,
                        "shader module",
                        entry.module,
                        self.inner.owner,
                    )
                    .map(Arc::clone)?,
                ),
                None => None,
            };
            (layout, vertex, fragment)
        };
        compile_window();
        let entry = pipeline::graphics(
            &self.inner.raw,
            desc,
            &layout,
            &vertex,
            fragment.as_deref(),
            self.inner.owner.id,
        )?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = self.state().graphics_pipelines.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    /// Builds a `D3D12_PIPELINE_STATE_STREAM_DESC` and the object from it.
    ///
    /// The same lookups [`create_graphics_pipeline`](Self::create_graphics_pipeline)
    /// makes, with the vertex module replaced by a mesh module and an optional
    /// amplification one, and `ID3D12Device2::CreatePipelineState` in place of
    /// `CreateGraphicsPipelineState` — see [`crate::pipeline`]'s `mesh` for why
    /// there is no other call, and [`crate::stream`] for the packing.
    ///
    /// A device granted [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER)
    /// takes bind group layouts naming
    /// [`ShaderStages::MESH`](crcbl_hal::ShaderStages::MESH) or `TASK`; one
    /// without it is refused them by
    /// [`ShaderStages::check_supported`](crcbl_hal::ShaderStages::check_supported).
    /// A set declared `ShaderStages::ALL` reaches both stages either way,
    /// through `D3D12_SHADER_VISIBILITY_ALL`.
    fn create_mesh_pipeline(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let ceiling = self.inner.caps.limits.max_color_attachments as usize;
        if desc.color_targets.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} colour targets exceed this device's limit of {ceiling}",
                desc.color_targets.len()
            )));
        }
        // D3D12 reads the declared size out of the DXIL and takes workgroup
        // *counts* at `DispatchMesh`, so these two fields say nothing here —
        // `crcbl_hal::MeshPipelineDesc::mesh_workgroup_size` explains that they
        // exist for Metal, which has no declaration to read. What this backend
        // can still do is refuse the values no API has a field for, so a
        // descriptor that is wrong everywhere fails here too rather than only
        // on the one backend that reads it.
        desc.check_workgroup_sizes()?;
        // Under the lock, as `create_graphics_pipeline`.
        let (layout, mesh, task, fragment) = {
            let state = self.state();
            let module = |id| {
                handle::lookup(&state.shader_modules, "shader module", id, self.inner.owner)
                    .map(Arc::clone)
            };
            let layout = handle::lookup(
                &state.pipeline_layouts,
                "pipeline layout",
                desc.layout,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let mesh = module(desc.mesh.module)?;
            let task = desc.task.map(|entry| module(entry.module)).transpose()?;
            let fragment = desc
                .fragment
                .map(|entry| module(entry.module))
                .transpose()?;
            (layout, mesh, task, fragment)
        };
        compile_window();
        let entry = pipeline::mesh(
            &self.inner.raw,
            desc,
            &layout,
            &pipeline::MeshStages {
                task: task.as_deref(),
                mesh: &mesh,
                fragment: fragment.as_deref(),
                null_pixel: self.inner.null_pixel.as_ref(),
            },
            self.inner.owner.id,
        )?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = self.state().graphics_pipelines.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.graphics_pipelines, pipeline, self.inner.owner);
    }

    /// Builds a `D3D12_COMPUTE_PIPELINE_STATE_DESC` and the object from it.
    ///
    /// The workgroup size is checked twice and each check catches something the
    /// other cannot: [`ComputePipelineDesc::check_workgroup_size`] against this
    /// device's limits, which is the half every backend performs, and
    /// `crate::pipeline`'s against the `[numthreads(…)]` the container declares,
    /// which is the half only a backend that can see the artifact's own number
    /// can.
    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        desc.check_workgroup_size(&self.inner.caps.limits)?;
        // Under the lock, as `create_graphics_pipeline`.
        let (layout, module) = {
            let state = self.state();
            let layout = handle::lookup(
                &state.pipeline_layouts,
                "pipeline layout",
                desc.layout,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let module = handle::lookup(
                &state.shader_modules,
                "shader module",
                desc.compute.module,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            (layout, module)
        };
        compile_window();
        let entry =
            pipeline::compute(&self.inner.raw, desc, &layout, &module, self.inner.owner.id)?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = self.state().compute_pipelines.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.compute_pipelines, pipeline, self.inner.owner);
    }

    // --- queries ---

    /// Creates a query heap, and the readback buffer a result comes back
    /// through.
    ///
    /// The buffer is the part no other backend needs; [`QuerySetEntry`] says
    /// why. Both objects are created here so that a failure leaves neither
    /// behind — a heap filed in the pool with no destination would be a set
    /// [`Device::query_results`] could never answer for.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] for a count of zero, or
    /// [`HalError::Backend`] / [`HalError::OutOfDeviceMemory`] from
    /// `CreateQueryHeap` or the resolve buffer's creation.
    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        // Before the heap is sized, because the refusal is the seam's rather
        // than this device's: see `crcbl_hal::NO_OCCLUSION_QUERY_VERB`. The
        // occlusion arms of `conv::query_types` and `QueryLayout` are left
        // standing — `D3D12_QUERY_TYPE_OCCLUSION` is what a begin/end verb
        // would resolve, and those arms are what it would reach.
        desc.kind.check_supported(BackendKind::Dx12)?;
        let layout = QueryLayout::of(desc.kind, self.inner.mesh_statistics);
        let bytes = query::resolve_buffer_bytes(layout, desc.count)?;
        let (heap_type, query_type) = conv::query_types(layout);
        let heap_desc = D3D12_QUERY_HEAP_DESC {
            Type: heap_type,
            Count: desc.count,
            NodeMask: FIRST_NODE,
        };
        let mut heap: Option<ID3D12QueryHeap> = None;
        // SAFETY: `heap_desc` is a live, fully initialised local borrowed for
        // the duration of the call, `heap` is a live `Option` the call writes
        // through, and `ID3D12QueryHeap` is the IID asked for. A failure leaves
        // it `None`, which is why it is read back rather than assumed.
        unsafe { self.inner.raw.CreateQueryHeap(&heap_desc, &mut heap) }
            .map_err(|error| creation_error(&self.inner.raw, "CreateQueryHeap", &error))?;
        let raw = heap.ok_or_else(|| {
            HalError::Backend("CreateQueryHeap reported success and wrote no heap".to_string())
        })?;

        // A plain seam buffer, so the resolve destination is allocated,
        // labelled and released by exactly the code every other buffer is.
        // `HostReadback` is what makes it mappable *and* what leaves it
        // permanently in `COPY_DEST`, which is the state `ResolveQueryData`
        // requires of a destination — so the resolve needs no barrier.
        let resolve_label = desc.label.map(|label| format!("{label} [resolve]"));
        let resolve = self.create_buffer(&BufferDesc {
            label: resolve_label.as_deref(),
            size: bytes,
            usage: BufferUsage::QUERY_RESOLVE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })?;

        if let Some(label) = desc.label {
            label_object(&raw, label);
        }
        let handle = self.state().query_sets.insert(QuerySetEntry {
            owner: self.inner.owner.id,
            raw,
            layout,
            query_type,
            count: desc.count,
            void: if matches!(
                layout,
                QueryLayout::Statistics | QueryLayout::StatisticsWithMesh
            ) {
                vec![false; desc.count as usize]
            } else {
                Vec::new()
            },
            resolve,
            last_submission: 0,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    /// Releases the heap and its resolve buffer.
    ///
    /// **The heap is parked and the buffer is not**, which is the difference
    /// between the two objects rather than an inconsistency. The heap can be
    /// named by a command list a caller recorded and has not submitted yet, so
    /// it goes on [`crate::retire`]'s queue at the last value handed out, for
    /// the reason [`Device::destroy_command_buffer`] parks. The buffer is named
    /// only by the resolves the encoder appends to a list that wrote the set's
    /// queries, and that encoder takes its own reference to it, which the
    /// submission parks like any other resource's — so dropping this reference
    /// here is what every other `destroy_buffer` does, and it can never free a
    /// resource a running list resolves into.
    fn destroy_query_set(&self, set: QuerySetHandle) {
        let taken = {
            let mut state = self.state();
            let Some(entry) = handle::take_owned(&mut state.query_sets, set, self.inner.owner)
            else {
                return;
            };
            let at = state.next_fence_value;
            state
                .retire
                .park(at, Retired::QueryHeap { _raw: entry.raw });
            self.inner.poll_retire(&mut state);
            entry.resolve
        };
        // Outside the guard, because this takes the same lock and it is not
        // reentrant. The buffer's own reference goes here; a `query_results`
        // running concurrently holds its own clone for the length of its call,
        // and so cannot be mapping a released resource.
        self.destroy_buffer(taken);
    }

    /// Reads a query set back from the readback buffer the set's own
    /// submissions resolved into.
    ///
    /// # This is the one seam call D3D12 has no shape for
    ///
    /// The seam reads results "directly, without a resolve-to-buffer round
    /// trip", which is `vkGetQueryPoolResults` and Metal's
    /// `resolveCounterRange:`: device calls, no encoder, no queue.
    /// **`ID3D12QueryHeap` has no such call at all** — it cannot be mapped and
    /// has no `GetData`, and `ResolveQueryData` is a command list method. So the
    /// round trip is not avoidable here; it is moved into the lists that wrote
    /// the queries, each of which ends by resolving them into the set's buffer
    /// (see `crate::command::WrittenQueries`), and this call waits for the
    /// set's [`last_submission`](QuerySetEntry::last_submission) and maps.
    ///
    /// # It waits for the set, not for the queue
    ///
    /// This used to record a resolve of its own, submit it and wait for it —
    /// and on the one in-order queue that wait covered **everything submitted
    /// before the read**, so `PassTimers` reading a ring slot whose frame
    /// retired frames ago still drained the frame just submitted, on every
    /// read. Now a set whose submission has retired reads without waiting at
    /// all, which is the case the seam's portable rule — read a set whose
    /// frame is known to have retired — is written for, and a set still in
    /// flight waits for its own submission and nothing queued after it, as on
    /// `crcbl-vk`.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`],
    /// [`HalError::InvalidDescriptor`] if the range exceeds the set, and
    /// [`HalError::Unsupported`] for a
    /// [`crcbl_hal::QueryKind::PipelineStatistics`] set — see below.
    ///
    /// # A statistics set is refused rather than half-read
    ///
    /// `out` is one `u64` per query and D3D12 resolves a whole
    /// `D3D12_QUERY_DATA_PIPELINE_STATISTICS` per statistics query, so there is no
    /// `out.len()` that both names a legal query range and matches what the
    /// resolve wrote. Returning the first counter would be answering a different
    /// question in the shape of this one, so this refuses and says so.
    /// `crcbl-vk` refuses the same way. The kind's own read is
    /// [`Device::pipeline_statistics`].
    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        {
            let state = self.state();
            let entry = handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?;
            query::check_range(entry.count, first_query, out.len() as u64)?;
            // The refusal is written as "this layout does not resolve one `u64`
            // per query" rather than as "this kind is statistics", so it is the
            // shape of `out` that decides it — and a fourth query kind wider
            // than a `u64` would be refused here rather than reading whichever
            // of its counters happened to come first.
            if entry.layout.counters() != 1 {
                return Err(HalError::Unsupported {
                    backend: BackendKind::Dx12,
                    what: "query_results reads one u64 per query and D3D12 resolves a whole \
                           D3D12_QUERY_DATA_PIPELINE_STATISTICS per statistics query; use \
                           pipeline_statistics, or resolve_query_set with a destination sized \
                           for that",
                });
            }
        }
        let layout = self.read_resolved(set, first_query, out)?; // The seam reports a timestamp in nanoseconds and D3D12 resolves ticks,
        // so the queue's frequency is spent here — the one place that knows it.
        // An occlusion count is a count and has no unit to convert.
        // `resolve_query_set` writes the raw ticks instead, which its own seam
        // documentation says and which this backend cannot change:
        // `ResolveQueryData` never reaches the CPU.
        if layout == QueryLayout::Timestamp {
            for value in out.iter_mut() {
                *value = query::timestamp_nanos(*value, self.inner.timestamp_frequency);
            }
        }
        Ok(())
    }

    /// `ID3D12CommandQueue::GetClockCalibration`'s GPU half, in nanoseconds
    /// through the queue's own frequency, as
    /// [`query_results`](Device::query_results) converts a timestamp: the same
    /// queue's clock, so the two compare.
    fn gpu_clock(&self) -> Result<u64, HalError> {
        if !self.inner.caps.features.contains(Features::GPU_CLOCK) {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "gpu_clock on a device opened without Features::GPU_CLOCK",
            });
        }
        let mut gpu_ticks = 0u64;
        let mut cpu_ticks = 0u64;
        // SAFETY: `queue` is this device's live `ID3D12CommandQueue`, and both
        // pointers are to locals that outlive the call, which writes one `u64`
        // through each.
        unsafe {
            self.inner
                .queue
                .GetClockCalibration(&raw mut gpu_ticks, &raw mut cpu_ticks)
        }
        .map_err(|error| {
            HalError::Backend(format!(
                "ID3D12CommandQueue::GetClockCalibration failed: {error}{}",
                debug::diagnosis(&self.inner.raw)
            ))
        })?;
        Ok(query::timestamp_nanos(
            gpu_ticks,
            self.inner.timestamp_frequency,
        ))
    }

    /// Reads statistics queries back from the set's readback buffer, as
    /// [`query_results`](Device::query_results) reads timestamps, and decodes
    /// each through [`query::decode_statistics`].
    ///
    /// A set on a device that counts the mesh stages resolves
    /// `D3D12_QUERY_DATA_PIPELINE_STATISTICS1` and reports task and mesh counts;
    /// one on any other device resolves the plain structure and reports them as
    /// `None`. See [`QueryLayout`].
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`], and
    /// [`HalError::InvalidDescriptor`] for a set of another kind or a range past
    /// its end.
    fn pipeline_statistics(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [crcbl_hal::PipelineStatistics],
    ) -> Result<(), HalError> {
        let layout = {
            let state = self.state();
            handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?.layout
        };
        if !matches!(
            layout,
            QueryLayout::Statistics | QueryLayout::StatisticsWithMesh
        ) {
            return Err(HalError::InvalidDescriptor(format!(
                "pipeline_statistics reads a QueryKind::PipelineStatistics set, and this one is \
                 {layout:?}"
            )));
        }
        let counters = usize::try_from(layout.counters()).expect("a query's counters fit a usize");
        let mut words = vec![0u64; out.len() * counters];
        let layout = self.read_resolved(set, first_query, &mut words)?;
        let state = self.state();
        let void = &handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?.void;
        let first = first_query as usize;
        for (index, (statistics, query)) in
            out.iter_mut().zip(words.chunks_exact(counters)).enumerate()
        {
            // A void count is no count: every stage `None`, never the zeros
            // the driver resolved.
            *statistics = if void.get(first + index) == Some(&true) {
                crcbl_hal::PipelineStatistics::default()
            } else {
                query::decode_statistics(layout, query)
            };
        }
        Ok(())
    }

    // --- synchronisation ---

    /// Creates a semaphore, which is an `ID3D12Fence` for either kind.
    ///
    /// # One primitive, two seam kinds
    ///
    /// D3D12 has no binary semaphore: `ID3D12Fence` is a monotonic `u64`
    /// counter and that is the whole of its synchronisation vocabulary. So a
    /// [`SemaphoreKind::Binary`] is the same object driven one integer at a
    /// time, with the value kept in [`SemaphoreEntry::submitted`] — a signal
    /// takes the next one and a wait takes the one most recently handed out,
    /// which is the seam's "`value` is ignored for a binary semaphore" made
    /// concrete. `crcbl-mtl` reached the same arrangement from the opposite
    /// side, where the two kinds *are* two Metal types.
    ///
    /// **So a binary semaphore must be signalled by an earlier submission than
    /// the one that waits on it**, which is how the seam says they are used —
    /// the swapchain owns them, and `crcbl_dx12::swapchain` creates none: DXGI's
    /// flip model hands back a back-buffer index synchronously, so acquire and
    /// present are the implicit shape [`AcquiredFrame`] documents and neither
    /// half needs one.
    ///
    /// `initial_value` is `CreateFence`'s own first argument, so a timeline
    /// starts where the caller asked rather than at zero and then being nudged.
    ///
    /// # Errors
    ///
    /// [`HalError::Backend`] if `CreateFence` fails.
    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        // **The declaration has to be true.** `supports` answers the timeline
        // rows through `Features::TIMELINE_SEMAPHORE`, and `ID3D12Fence` is core
        // D3D12 — so without this check a device opened without the feature
        // declares timelines unsupported and then builds one anyway. The same
        // inconsistency was found and fixed on `crcbl-vk` by running the seam
        // suite with `CRCBL_SEAM_WITHHOLD=all`; this backend is held to it by
        // the same step on its own CI job.
        if matches!(desc.kind, SemaphoreKind::Timeline { .. })
            && !self
                .inner
                .caps
                .features
                .contains(Features::TIMELINE_SEMAPHORE)
        {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "a timeline semaphore on a device opened without Features::TIMELINE_SEMAPHORE",
            });
        }
        let initial = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => initial_value,
            // A binary semaphore's counter is private to this crate, so it
            // starts at zero and the first signal is one.
            SemaphoreKind::Binary => 0,
        };
        // SAFETY: `raw` is this device's live interface. `CreateFence` takes
        // only scalars and writes the interface it returns.
        let raw: ID3D12Fence =
            unsafe { self.inner.raw.CreateFence(initial, D3D12_FENCE_FLAG_NONE) }.map_err(
                |error| {
                    HalError::Backend(format!(
                        "CreateFence failed for a semaphore: {error}{}",
                        debug::diagnosis(&self.inner.raw)
                    ))
                },
            )?;
        if let Some(label) = desc.label {
            label_object(&raw, label);
        }
        let handle = self.state().semaphores.insert(SemaphoreEntry {
            owner: self.inner.owner.id,
            raw,
            kind: desc.kind,
            submitted: initial,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    /// Releases a semaphore, once the queue has passed the operations naming it.
    ///
    /// The fence goes on the retire queue rather than being dropped here, for
    /// the reason [`Device::destroy_command_buffer`] gives: the seam's rule that
    /// a caller waits first is a rule above the seam, and the cost of it being
    /// broken is the driver reading a released fence out of a queued `Wait` or
    /// `Signal`. Parking costs one queue entry.
    ///
    /// The value it is parked at is the last the device fence has handed out,
    /// and that is sufficient rather than approximate: every submission issues
    /// its semaphore operations *before* the device fence's own `Signal` on the
    /// same queue, so a device fence that has reached that value has already
    /// executed every semaphore operation submitted before this call.
    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.semaphores, semaphore, self.inner.owner)
        else {
            return;
        };
        let at = state.next_fence_value;
        state
            .retire
            .park(at, Retired::Semaphore { _raw: entry.raw });
        self.inner.poll_retire(&mut state);
    }

    /// What the GPU has reached on a timeline.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`];
    /// [`HalError::Unsupported`] for a binary semaphore, whose counter is this
    /// crate's private bookkeeping rather than a value the seam defines; and
    /// [`HalError::DeviceLost`] for a reading past every value signalled, which
    /// is what a removed device's fence gives.
    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.semaphores, "semaphore", semaphore, self.inner.owner)?;
        if !entry.is_timeline() {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "a binary semaphore has no value to read",
            });
        }
        self.inner.semaphore_reached(entry)
    }

    /// Advances a timeline from the host with `ID3D12Fence::Signal`.
    ///
    /// The CPU-side twin of the queue's `Signal`, and it goes through the same
    /// [`sync::signal_value`] rule against the same floor: the highest value
    /// *submitted*, not the highest reached. Comparing against
    /// `GetCompletedValue` instead would let the host take a number a queued
    /// `Signal` is already going to use, and the fence would then go backwards
    /// when the queue got to it — silently, which is what [`crate::sync`] exists
    /// for.
    ///
    /// The floor is moved only after `Signal` returns, for the reason the
    /// submission path gives: a failed signal that had already claimed the value
    /// would block the number a retry would use.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`];
    /// [`HalError::Unsupported`] for a binary semaphore, whose counter is this
    /// crate's private bookkeeping rather than a value the seam defines;
    /// [`HalError::InvalidDescriptor`] for a value that does not exceed the
    /// floor; and [`HalError::DeviceLost`] if `Signal` fails.
    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        let mut state = self.state();
        let entry = handle::lookup(&state.semaphores, "semaphore", semaphore, self.inner.owner)?;
        if !entry.is_timeline() {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "a binary semaphore has no value to signal; its counter is crcbl-dx12's own \
                       bookkeeping, driven one integer at a time by the submissions that use it",
            });
        }
        let signalled = sync::signal_value(true, entry.submitted, value)?;
        let fence = entry.raw.clone();
        // SAFETY: `fence` is a live fence this device created, and `Signal`
        // takes it and a `u64` by value.
        unsafe { fence.Signal(signalled) }.map_err(|error| {
            HalError::DeviceLost(format!(
                "ID3D12Fence::Signal failed for a semaphore: {error}{}",
                debug::diagnosis(&self.inner.raw)
            ))
        })?;
        handle::lookup_mut(
            &mut state.semaphores,
            "semaphore",
            semaphore,
            self.inner.owner,
        )?
        .submitted = signalled;
        Ok(())
    }

    /// Blocks until every wait is satisfied, or until the timeout runs out.
    ///
    /// # A timeout is `Ok(false)`, and that is what the event buys
    ///
    /// [`DeviceInner::wait_for`] passes `Duration::MAX` because a device idle
    /// has nothing to time out against, and treats a timeout as a lost device.
    /// Here the seam's contract is explicit that a timeout is "a normal outcome
    /// for a frame-pacing poll, not an error", so the same wait is given the
    /// caller's budget and `WAIT_TIMEOUT` becomes `Ok(false)`. Returning an
    /// error there would make a caller's pacing poll indistinguishable from a
    /// lost device.
    ///
    /// `ID3D12Fence` offers one wait per fence, so several waits are performed
    /// in sequence against a **shared deadline** — the same answer either way,
    /// because the seam's contract is that *all* of them must be reached, and
    /// the shared deadline is what stops N waits taking N times as long to time
    /// out. `crcbl-mtl` does exactly this for exactly this reason.
    ///
    /// The event is created and closed per wait, which is the arrangement
    /// `wgpu-hal`'s `dx12` backend uses for its own timed fence wait: the
    /// registration a timed-out wait leaves on the fence names a handle this
    /// call has closed, and `SetEvent` on a closed handle is the runtime's
    /// problem to shrug at rather than a wait that silently did not wait. A
    /// shared, longer-lived event would be worse in both directions — an
    /// auto-reset event lets one concurrent waiter consume another's signal,
    /// and a Win32 `HANDLE` is neither `Send` nor `Sync`.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`],
    /// [`HalError::Unsupported`] for a binary semaphore — which D3D12 can only
    /// wait on from a queue — and [`HalError::DeviceLost`] if the wait could not
    /// be armed, returned with the fence short of its value, or was satisfied
    /// by a device whose fence reads past every value signalled.
    fn wait_semaphores(
        &self,
        waits: &[crcbl_hal::SemaphoreWait],
        timeout_ns: u64,
    ) -> Result<bool, HalError> {
        if waits.is_empty() {
            return Ok(true);
        }
        let mut fences = Vec::with_capacity(waits.len());
        {
            let state = self.state();
            for wait in waits {
                let entry = handle::lookup(
                    &state.semaphores,
                    "semaphore",
                    wait.semaphore,
                    self.inner.owner,
                )?;
                if !entry.is_timeline() {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Dx12,
                        what: "a binary semaphore cannot be waited on from the CPU",
                    });
                }
                fences.push((entry.raw.clone(), wait.value));
            }
        }
        // The lock is released before blocking: holding it across a wait would
        // deadlock against the very submission that is going to signal.
        let start = Instant::now();
        for (fence, value) in fences {
            let remaining = Duration::from_nanos(
                timeout_ns
                    .saturating_sub(u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)),
            );
            if !self.inner.wait_fence_until(&fence, value, remaining)? {
                return Ok(false);
            }
        }
        // A removed device reads `UINT64_MAX` on every fence it made, which
        // satisfies each wait above at once. The device fence is the one whose
        // bound is always to hand — a semaphore destroyed during the wait has
        // none left to look up — so it is the one asked.
        self.inner.completed(&self.state())?;
        Ok(true)
    }

    /// Blocks until the device has finished everything submitted so far.
    ///
    /// D3D12 has no `vkDeviceWaitIdle`. What it has is the fence idiom, and this
    /// is it: signal the queue's fence with a value nobody else took, then wait
    /// for the fence to reach it. A queue executes in submission order, so the
    /// signal lands after everything submitted before it.
    ///
    /// The wait itself is outside the device lock — two callers block
    /// concurrently, they just do not race to signal — which is why the retire
    /// sweep afterwards takes the lock again rather than holding it across a
    /// block that can last a frame.
    fn wait_idle(&self) -> Result<(), HalError> {
        let value = {
            let mut state = self.state();
            self.inner.signal(&mut state)?
        };
        self.inner.wait_for(value)?;
        // An idle device is the cheapest possible moment to release what the GPU
        // has finished with, and at shutdown it is the only one left.
        let mut state = self.state();
        self.inner.poll_retire(&mut state);
        Ok(())
    }

    // --- commands ---

    /// Opens an encoder, which takes its command list immediately.
    ///
    /// The seam returns a bare `Box` here, so a queue handle from another device
    /// and a driver that would not open a list both become a failure the encoder
    /// carries to [`CommandEncoder::finish`]. See [`crate::command`].
    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        Box::new(Dx12CommandEncoder::new(Arc::clone(&self.inner), desc))
    }

    /// Releases a command buffer, once the GPU has finished with it.
    ///
    /// The list, the allocator and every resource the recording names go on the
    /// retire queue at the last value handed out rather than being dropped here.
    /// The seam says this call must not arrive before the submission that used
    /// the buffer completed — but "must not" is a rule above the seam, and the
    /// cost of it being broken is a driver reading a freed command list. Parking
    /// costs one queue entry.
    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.command_buffers, buffer, self.inner.owner)
        else {
            return;
        };
        let at = state.next_fence_value;
        for resource in entry.retained {
            state.retire.park(at, Retired::Resource { _raw: resource });
        }
        for heap in entry.query_heaps {
            state.retire.park(at, Retired::QueryHeap { _raw: heap });
        }
        state.retire.park(
            at,
            Retired::Recording {
                _list: entry.list,
                _allocator: entry.allocator,
            },
        );
        self.inner.poll_retire(&mut state);
    }

    /// Executes command buffers on the queue, and signals the fence they retire
    /// against.
    ///
    /// # Waits go on the queue before the lists, signals after
    ///
    /// `ID3D12CommandQueue::Wait` and `Signal` are queue operations rather than
    /// parameters of the execute, so the submission's shape is spelled out in
    /// the order they are issued: every wait, then `ExecuteCommandLists`, then
    /// every signal. A queue processes its operations in order, which is what
    /// makes that ordering the seam's "waits happen before any command buffer
    /// runs; signals happen after all of them complete".
    ///
    /// **A wait on a value nothing has signalled is accepted**, which is
    /// [`Capability::TimelineWaitBeforeSignal`] and where this backend parts
    /// company with `crcbl-mtl`. An `ID3D12Fence` is a real object with a
    /// CPU-side `Signal` of its own, so a queue wait blocks until *somebody*
    /// signals rather than until an earlier submission on this queue does —
    /// exactly `crcbl-vk`'s reading of a `VkSemaphore`. Metal has to refuse
    /// because a wait it cannot satisfy stops the queue with no diagnostic
    /// anywhere.
    ///
    /// A **timeline** signal must exceed everything already submitted onto that
    /// semaphore, including an earlier signal in this same
    /// [`SubmitInfo`]; a fence value that went backwards would leave every
    /// waiter past it asleep for good, so it is
    /// [`HalError::InvalidDescriptor`] rather than a hang. A **binary**
    /// semaphore's `value` is ignored per the seam, and takes the next integer.
    ///
    /// # An empty submission is a no-op that still moves the fence
    ///
    /// There is no work to run, but "everything submitted before this call" is a
    /// question [`Device::request_readback`] asks of the same counter, so the
    /// value advances either way. That costs one `Signal` and keeps a readback
    /// requested after an empty submit coherent with one requested before it.
    fn submit(&self, queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        // The queue check comes first: a handle from another device is a caller
        // bug with its own contract, and reporting it after a resolution failure
        // further down would lose it.
        self.inner.check_queue(queue)?;

        let mut state = self.state();
        // Everything is resolved before anything executes: a submission that
        // failed halfway would leave some of its command buffers running and
        // some not, which no caller can recover from.
        let mut lists: Vec<Option<ID3D12CommandList>> =
            Vec::with_capacity(submit.command_buffers.len());
        let mut held: Vec<Retired> = Vec::new();
        // The query heaps these lists name, so each set's `last_submission`
        // can be moved to this submission's value below. Matched by interface
        // address, which cannot be reused while `held` keeps the heap alive.
        let mut named_heaps: Vec<*mut core::ffi::c_void> = Vec::new();
        let mut counted: Vec<crate::command::CountedQuery> = Vec::new();
        for &buffer in submit.command_buffers {
            let entry = handle::lookup(
                &state.command_buffers,
                "command buffer",
                buffer,
                self.inner.owner,
            )?;
            lists.push(Some(ID3D12CommandList::from(entry.list.clone())));
            held.extend(
                entry
                    .retained
                    .iter()
                    .cloned()
                    .map(|raw| Retired::Resource { _raw: raw }),
            );
            named_heaps.extend(entry.query_heaps.iter().map(Interface::as_raw));
            counted.extend(entry.counted.iter().cloned());
            held.extend(
                entry
                    .query_heaps
                    .iter()
                    .cloned()
                    .map(|raw| Retired::QueryHeap { _raw: raw }),
            );
            held.push(Retired::Recording {
                _list: entry.list.clone(),
                _allocator: entry.allocator.clone(),
            });
        }
        let waits = self.resolve_waits(&state, submit)?;
        let signals = self.resolve_signals(&state, submit)?;

        // Every wait is issued before any list executes, which is the seam's
        // ordering rule expressed in the only place D3D12 has to express it.
        for (fence, value) in &waits {
            // SAFETY: `fence` is a live interface this device created and holds
            // a reference to for the duration of the call, and the queue is
            // externally synchronised by the state lock held here.
            unsafe { self.inner.queue.Wait(fence, *value) }.map_err(|error| {
                HalError::DeviceLost(format!(
                    "ID3D12CommandQueue::Wait failed: {error}{}",
                    debug::diagnosis(&self.inner.raw)
                ))
            })?;
        }

        if !lists.is_empty() {
            // SAFETY: every entry is a live, closed command list this device
            // created, held by the `CommandBufferEntry` it came from for the
            // duration of this call and by the retire queue below for the
            // duration of its execution. The array is a live local borrowed for
            // the call. The queue is externally synchronised by the state lock
            // held here, which is the rule `ExecuteCommandLists` imposes.
            unsafe { self.inner.queue.ExecuteCommandLists(&lists) };
        }

        // The semaphore signals go on after the lists and before the device
        // fence's own, so a caller waiting on a signalled value is waiting for
        // this submission's work and not for the next one's.
        for (semaphore, fence, value) in &signals {
            // SAFETY: as the wait above.
            unsafe { self.inner.queue.Signal(fence, *value) }.map_err(|error| {
                HalError::DeviceLost(format!(
                    "ID3D12CommandQueue::Signal failed for a semaphore: {error}{}",
                    debug::diagnosis(&self.inner.raw)
                ))
            })?;
            // Recorded only once the queue has taken it, so a failed signal
            // leaves the semaphore's floor where it was rather than blocking
            // the value a retry would use.
            handle::lookup_mut(
                &mut state.semaphores,
                "semaphore",
                *semaphore,
                self.inner.owner,
            )?
            .submitted = *value;
        }

        // Reserve and signal, then park **whatever the signal answered**: a
        // fence that will never reach the value leaks what is parked at it,
        // which is the right side to err on against releasing memory a running
        // list still names.
        let signalled = self.inner.signal(&mut state);
        let at = state.next_fence_value;
        for item in held {
            state.retire.park(at, item);
        }
        // Only once the signal is on the queue: a read waiting for a value
        // nothing will signal would block rather than report the failure,
        // which the `?` below already returns to the caller that submitted.
        if signalled.is_ok() && !named_heaps.is_empty() {
            for (_, set) in state.query_sets.iter_mut() {
                if named_heaps.contains(&set.raw.as_raw()) {
                    set.last_submission = at;
                }
            }
            // In submission order, so a later buffer's count of a query
            // replaces an earlier one's, as its resolve does.
            for mark in &counted {
                let heap = mark.heap.as_raw();
                if let Some((_, set)) = state
                    .query_sets
                    .iter_mut()
                    .find(|(_, set)| set.raw.as_raw() == heap)
                    && let Some(void) = set.void.get_mut(mark.query as usize)
                {
                    *void = mark.void;
                }
            }
        }
        signalled?;
        self.inner.poll_retire(&mut state);
        Ok(())
    }

    // --- presentation ---

    /// Configures a flip-model swapchain on a window.
    ///
    /// The surface handle is resolved through the **instance**, not this
    /// device: obligation 2 makes surfaces instance-scoped and obligation 3
    /// says they are checked against the instance id, so any device from that
    /// instance may present to them and another instance's handle is
    /// [`HalError::ForeignObject`].
    ///
    /// # The swapchain owns its images and its views
    ///
    /// D3D12 hands back plain `ID3D12Resource` back buffers, so each one is
    /// filed in this device's image table and given a whole-image render target
    /// view — which is what makes `AcquiredFrame::view` a real object a render
    /// pass can take, rather than something every caller rebuilds. They are
    /// reissued on every reconfigure and removed with the swapchain, exactly as
    /// [`crcbl_hal::swapchain`] requires.
    ///
    /// The views carry the **caller's** format, which may be sRGB while the
    /// buffer is linear; see [`crate::swapchain`] for why that is the only way
    /// to present sRGB through flip-discard, and note that it is the one place
    /// this backend performs the differing-format cast `create_image_view`
    /// refuses — legal here because a swapchain buffer is the case D3D12
    /// permits it on.
    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        let Some(window) = self.inner.instance.surface_window(desc.surface)? else {
            return self.create_offscreen_ring(desc);
        };
        let (created, composition) = swapchain::create(
            &self.inner.instance.factory,
            &self.inner.raw,
            &self.inner.queue,
            &window,
            desc,
            self.inner.instance.allow_tearing,
        )?;
        let (images, views) = self.register_backbuffers(&created, desc)?;
        let entry = SwapchainEntry {
            owner: self.inner.owner.id,
            composition,
            raw: Some(created.raw),
            waitable: created.waitable,
            hwnd: window.hwnd.0 as usize,
            extent: created.extent,
            composite_alpha: desc.composite_alpha,
            buffers: created.buffers,
            next_offscreen: 0,
            acquired: None,
            present_mode: created.present_mode,
            flags: created.flags,
            images,
            views,
            ledger: present::PresentLedger::default(),
        };
        let handle = self.state().swapchains.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    /// Resizes, reformats or re-paces an existing swapchain in place.
    ///
    /// `ResizeBuffers` is the call, and it has two preconditions this method
    /// discharges in order: **every reference to the old back buffers must be
    /// gone**, and the GPU must be finished with them. So the queue is waited
    /// on — which also lets [`crate::retire`] release the references a
    /// submission was holding — and then the views and images are destroyed,
    /// and only then does DXGI see the resize. Skipping either is
    /// `E_INVALIDARG` from `ResizeBuffers` at best and a use-after-free at
    /// worst.
    ///
    /// **One reference this cannot release is a command buffer the caller has
    /// not destroyed.** `crcbl_dx12::command`'s encoder takes its own reference
    /// to every resource it records against, and a [`CommandBufferHandle`]
    /// still in the caller's hand still holds it — so a windowed swapchain
    /// whose back buffer such a command buffer recorded against is refused with
    /// [`HalError::InvalidDescriptor`] naming that handle, before anything is
    /// destroyed, rather than reaching DXGI's anonymous `E_INVALIDARG` half-way
    /// through. Destroying finished command buffers is something the seam
    /// already asks for; this is the first call where forgetting is visible.
    /// See `crcbl_dx12::swapchain`'s `check_back_buffers_released`.
    ///
    /// The handle survives, which is the seam's promise across a resize storm —
    /// but the image and view handles do **not**: they are reissued, and a
    /// caller holding one from before this call gets
    /// [`HalError::InvalidHandle`] rather than a stale object. That is the same
    /// contract `AcquiredFrame::view` states.
    ///
    /// The present numbering starts over here, which is what
    /// [`PresentInfo::present_id`] documents: the ledger is replaced with a
    /// fresh one, so a wait for an id the old configuration presented is
    /// answered at once instead of blocking on a swapchain that has forgotten
    /// it.
    ///
    /// # The format may change; the composite alpha may not
    ///
    /// A new [`SwapchainDesc::format`] is checked against what the surface
    /// offers exactly as `create_swapchain` checks it, then handed to
    /// `ResizeBuffers` as [`present::buffer_format`] of it — so an sRGB
    /// request still gets a linear buffer under an sRGB view — or, on an
    /// offscreen ring, used for the replacement images. A new composite alpha
    /// is refused, because `ResizeBuffers` takes none.
    ///
    /// # What a failed reconfigure leaves
    ///
    /// A refusal before the queue is waited on — a different surface, a
    /// descriptor the surface did not offer, a changed composite alpha, a
    /// command buffer holding a back buffer — changes nothing. A failure after
    /// it leaves the swapchain **with no images, no views and no outstanding
    /// acquire**, so `acquire_next_frame` is an error rather than a dead view,
    /// and the handle valid for another reconfigure or a destroy. The entry
    /// records no format of its own, so it cannot claim one DXGI does not have
    /// whether `ResizeBuffers` failed (the buffers are whatever DXGI left) or
    /// succeeded and the views did not (the buffers are the new format); the
    /// next reconfigure hands `ResizeBuffers` its own descriptor's format
    /// either way.
    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        let window = self.inner.instance.surface_window(desc.surface)?;
        let hwnd = window.as_ref().map(|window| window.hwnd);
        // Which surface this descriptor names decides which rules apply, and
        // the comparison below is what refuses a descriptor that named the
        // other kind: a window is a non-zero address and a ring is zero, so
        // "move this swapchain onto an offscreen surface" fails here rather
        // than half-way through a `ResizeBuffers` on nothing.
        let offscreen = hwnd.is_none();
        let (extent, buffers) = match &window {
            None => swapchain::check_offscreen(desc)?,
            Some(window) => swapchain::check(desc, window.composition.is_some())?,
        };
        let (old_images, old_views) = {
            let state = self.state();
            let entry =
                handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
            if entry.hwnd != hwnd.map_or(OFFSCREEN_HWND, |hwnd| hwnd.0 as usize) {
                return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                    "reconfigure_swapchain cannot move a swapchain to a different surface"
                        .to_string(),
                )));
            }
            // No format comparison: a changed format is a reconfigure like a
            // changed extent. `check` and `check_offscreen` above already
            // confined it to what the surface offers, `ResizeBuffers` takes
            // the new one, and the views below are built from `desc`.
            if entry.composite_alpha != desc.composite_alpha {
                // `ResizeBuffers` takes no alpha mode at all, so a changed one
                // would be accepted and silently not applied.
                return Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
                    "reconfigure_swapchain cannot change a swapchain's composite alpha from \
                     {:?} to {:?}: ResizeBuffers keeps the alpha mode it was created with; \
                     destroy it and create another",
                    entry.composite_alpha, desc.composite_alpha
                ))));
            }
            if entry.raw.is_some() {
                // Before anything is destroyed, so a refusal leaves the
                // swapchain exactly as it was. Only a windowed swapchain has
                // back buffers DXGI counts references to; an offscreen ring
                // recreates plain images, and a command buffer still holding an
                // old one only keeps that image alive a little longer.
                let back_buffers = entry
                    .images
                    .iter()
                    .map(|&image| {
                        handle::lookup(&state.images, "image", image, self.inner.owner)
                            .map(|image| image.raw.clone())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                swapchain::check_back_buffers_released(
                    &back_buffers,
                    state.command_buffers.iter().map(|(buffer, recorded)| {
                        (
                            handle::stamp(self.inner.owner, buffer),
                            recorded.retained.as_slice(),
                        )
                    }),
                )?;
            }
            (entry.images.clone(), entry.views.clone())
        };

        // Both preconditions of `ResizeBuffers`, in the only order that works.
        self.wait_idle()?;
        for view in old_views {
            self.destroy_image_view(view);
        }
        for image in old_images {
            self.destroy_image(image);
        }
        {
            // Forgotten *now*, not when the new ones are ready. Every step
            // below can fail, and an entry left naming handles that have just
            // been destroyed would hand a dead view to the next
            // `acquire_next_frame`; empty lists make that acquire an error
            // instead, which is what a caller can act on.
            let mut state = self.state();
            let entry = handle::lookup_mut(
                &mut state.swapchains,
                "swapchain",
                swapchain,
                self.inner.owner,
            )?;
            entry.images.clear();
            entry.views.clear();
            // And the outstanding acquire, for the same reason one line up: the
            // index it holds points into the images just destroyed, so a present
            // across a reconfigure would present a dead back buffer. `crcbl-vk`
            // and the null backend get this by replacing the whole entry; this
            // one edits in place, so it has to say so. Held to it by
            // `a_present_without_an_acquire_is_refused` in
            // `crates/crcbl/tests/hal_seam_e2e.rs`, which is what found it.
            entry.acquired = None;
        }

        let (present_mode, images, views) = if offscreen {
            // There is nothing to resize: a ring is plain images, and the new
            // extent is simply what the replacements are created at. The old
            // ones are already gone, which is the same precondition
            // `ResizeBuffers` has and the reason both paths destroy first.
            let (images, views) = self.register_ring_images(extent, buffers, desc)?;
            (
                present::resolve_offscreen_present_mode(desc.present_mode),
                images,
                views,
            )
        } else {
            let present_mode =
                present::resolve_present_mode(desc.present_mode, self.inner.instance.allow_tearing);
            {
                let state = self.state();
                let entry =
                    handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
                swapchain::resize(&self.inner.raw, entry, extent, buffers, desc.format)?;
            }

            // Re-fetched after the lock was released, because `create_image_view`
            // takes it: this device has one non-reentrant `Mutex`.
            let created = {
                let state = self.state();
                let entry =
                    handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
                swapchain::Created {
                    raw: entry
                        .raw
                        .clone()
                        .unwrap_or_else(|| unreachable!("a windowed swapchain has a DXGI object")),
                    waitable: Arc::clone(&entry.waitable),
                    extent,
                    buffers,
                    present_mode,
                    flags: entry.flags,
                }
            };
            let (images, views) = self.register_backbuffers(&created, desc)?;
            (present_mode, images, views)
        };

        let mut state = self.state();
        let entry = handle::lookup_mut(
            &mut state.swapchains,
            "swapchain",
            swapchain,
            self.inner.owner,
        )?;
        entry.extent = extent;
        entry.buffers = buffers;
        entry.present_mode = present_mode;
        entry.images = images;
        entry.views = views;
        // The ring restarts at its first image for the same reason the ledger
        // restarts: a cursor left past the end of a shorter ring would index
        // out of `images` on the very next acquire.
        entry.next_offscreen = 0;
        // The numbering restarts, per `PresentInfo::present_id`.
        entry.ledger = present::PresentLedger::default();
        Ok(())
    }

    /// Destroys a swapchain and everything it owns.
    ///
    /// The queue is waited on first, for the same reason `ResizeBuffers`
    /// demands it: releasing the last reference to a back buffer the GPU is
    /// still writing is the use-after-free [`crate::retire`] exists to prevent,
    /// arriving through the one path that queue cannot see. A failed wait is
    /// logged rather than propagated — this signature returns `()`, and a
    /// device already lost has nothing left to protect.
    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        let (images, views) = {
            let state = self.state();
            let Ok(entry) =
                handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)
            else {
                return;
            };
            (entry.images.clone(), entry.views.clone())
        };
        if let Err(error) = self.wait_idle() {
            crcbl_core::log::error!(
                "crcbl-dx12: a swapchain was destroyed with the queue unfinished: {error}"
            );
        }
        for view in views {
            self.destroy_image_view(view);
        }
        for image in images {
            self.destroy_image(image);
        }
        let mut state = self.state();
        drop(handle::take_owned(
            &mut state.swapchains,
            swapchain,
            self.inner.owner,
        ));
    }

    /// The back buffer DXGI says is next, with no synchronisation attached.
    ///
    /// **This is the implicit-acquire shape the seam documents for
    /// `crcbl-webgpu` and `crcbl-mtl`, and D3D12 is a third example of it**:
    /// there is no acquire semaphore to signal and no present semaphore to
    /// wait, because `GetCurrentBackBufferIndex` is a read of state DXGI
    /// already maintains and `Present` is ordered on the queue the swapchain
    /// was created against. Both are `None`, so the renderer's splice becomes
    /// an empty slice with no tier branch.
    ///
    /// `suboptimal` is always `false`, and that is not a stub: DXGI has no
    /// notion of a swapchain that no longer matches its window — see
    /// [`crate::swapchain`] — so there is nothing to report and inventing one
    /// would put a caller into an unending reconfigure. An offscreen ring has
    /// no window to stop matching in the first place.
    ///
    /// **An offscreen ring answers from its own cursor**, and nothing else
    /// about the call changes: the same handle lookup, the same bounds check,
    /// the same two `None` semaphores. That is what makes `crcbl screenshot`
    /// exercise the path a window uses rather than a second one.
    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        let mut state = self.state();
        self.inner.poll_retire(&mut state);
        let owner = self.inner.owner;
        let entry = handle::lookup_mut(&mut state.swapchains, "swapchain", swapchain, owner)?;
        let index = match entry.raw.as_ref() {
            // SAFETY: `raw` is a live swapchain this device created. The call
            // reads no pointer of ours and returns an index by value.
            Some(raw) => unsafe { raw.GetCurrentBackBufferIndex() },
            // The offscreen ring's own cursor, which `present` bumps. Same
            // implicit-acquire shape, with the rotation kept here because there
            // is no DXGI object keeping it.
            None => entry.next_offscreen,
        };
        let slot = index as usize;
        let (Some(&image), Some(&view)) = (entry.images.get(slot), entry.views.get(slot)) else {
            let source = if entry.is_offscreen() {
                "the offscreen ring's cursor is"
            } else {
                "GetCurrentBackBufferIndex answered"
            };
            return Err(SurfaceError::Hal(HalError::Backend(format!(
                "{source} {index} for a swapchain of {} image(s)",
                entry.buffers
            ))));
        };
        // Recorded only once there is a frame to hand back, so an acquire that
        // failed does not leave a present looking matched. Overwriting an index
        // already sitting here is deliberate rather than an oversight: nothing
        // in DXGI is consumed by an acquire — `GetCurrentBackBufferIndex` is a
        // read and the ring cursor only moves on a present — so a second
        // acquire costs nothing and is simply the one the next present matches.
        entry.acquired = Some(index);
        Ok(AcquiredFrame {
            image,
            view,
            extent: entry.extent,
            index,
            acquire_semaphore: None,
            present_semaphore: None,
            suboptimal: false,
        })
    }

    /// Presents the current back buffer, and numbers it if the caller asked.
    ///
    /// **There must be an outstanding acquire**, and that is checked here
    /// rather than left to D3D12, which has nothing to check it with: the
    /// implicit-acquire shape means `Present` is handed no image at all, so a
    /// present nothing acquired is a call DXGI serves. The outstanding acquire
    /// is [`SwapchainEntry::acquired`](crate::swapchain::SwapchainEntry), taken
    /// here, and a present that finds it empty is
    /// [`HalError::InvalidDescriptor`].
    ///
    /// The id is recorded **only on a present that succeeded**, which is the
    /// half that makes [`Device::wait_until_presented`]'s "no record of this
    /// id" answer mean something: a caller that spent an id on a present DXGI
    /// refused has a number nothing will ever complete, and blocking for the
    /// whole timeout on it is the worst of the available answers.
    fn present(&self, queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        // The queue first, as `submit` does: a handle from another device is a
        // caller bug with its own contract, and reporting it after a resolution
        // failure further down would lose it.
        self.inner.check_queue(queue)?;
        if let Some(wait) = present.waits.first() {
            // `acquire_next_frame` hands out no present semaphore — the
            // implicit-acquire shape — so a caller following the seam splices an
            // empty slice here, and `DXGI_PRESENT_PARAMETERS` has nowhere to put
            // one anyway. The handle is resolved first so the two ways of
            // getting here stay apart: a handle no device issued is
            // [`HalError::InvalidHandle`], and a live semaphore this swapchain
            // never gave out is a descriptor that named the wrong object.
            // Refused either way rather than dropped, which would present a
            // frame before the work it waits on has run.
            let state = self.state();
            handle::lookup(&state.semaphores, "semaphore", *wait, self.inner.owner)?;
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "PresentInfo::waits names a semaphore, and this backend's acquire_next_frame hands \
                 none out: DXGI presents with no wait to put one in"
                    .to_string(),
            )));
        }
        let owner = self.inner.owner;
        // Resolved, then released: `Present` blocks when the frame queue is
        // full, and this device has one lock over every table.
        let (raw, mode) = {
            let mut state = self.state();
            let entry =
                handle::lookup_mut(&mut state.swapchains, "swapchain", present.swapchain, owner)?;
            // Before either shape does anything: a present with nothing behind
            // it is a caller bug, and it has to be named rather than served.
            // `Present` names no image, so DXGI would happily show the current
            // back buffer a second time and a ring would rotate onto a frame
            // nothing drew — both of which look like a rendering fault several
            // frames later instead of the mistake they are. The sentence is the
            // one `crcbl-vk` and `crcbl-mtl` already answer with; nothing
            // asserts the text, but a seam obligation reading differently on
            // each backend is a message no caller can learn.
            if entry.acquired.take().is_none() {
                return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                    "present without a matching acquire_next_frame".to_string(),
                )));
            }
            let Some(raw) = entry.raw.clone() else {
                // "Presenting" a ring image is advancing the ring. The image
                // stays valid and is reused when the cursor comes back round,
                // exactly as a back buffer is.
                //
                // The id is deliberately not recorded: nothing will ever
                // complete it, because there is no display and no waitable
                // object, and an unrecorded id is what makes
                // `wait_until_presented` answer at once instead of blocking on
                // a frame that is already as finished as it will ever be.
                entry.advance_offscreen();
                return Ok(());
            };
            (raw, entry.present_mode)
        };
        swapchain::present(&self.inner.raw, &raw, mode)?;

        let Some(id) = present.present_id else {
            return Ok(());
        };
        let mut state = self.state();
        // The frame has gone out, so a swapchain destroyed from another thread
        // while it was in flight is not a failure to report back — there is
        // nothing left to record the id on, and nothing left to wait for it.
        let Ok(entry) =
            handle::lookup_mut(&mut state.swapchains, "swapchain", present.swapchain, owner)
        else {
            crcbl_core::log::debug!(
                "crcbl-dx12: a swapchain went away during a present, so id {id} is lost"
            );
            return Ok(());
        };
        if !entry.ledger.record_present(id) {
            crcbl_core::log::debug!(
                "crcbl-dx12: present id {id} does not follow this swapchain's last, so nothing \
                 will be able to wait for it"
            );
        }
        Ok(())
    }

    /// Blocks until fewer than the swapchain's maximum frame latency presents
    /// are outstanding.
    ///
    /// # What a return actually promises here
    ///
    /// The seam's guarantee is "the numbered present is no longer waiting to
    /// happen", and it says in the same breath that it takes the **weakest** of
    /// the three platforms' answers — one of which is, in its own words, "only
    /// knows that fewer than *n* presents are still outstanding". That is
    /// exactly this one. DXGI's waitable object carries no id at all, so the id
    /// is matched against [`crate::present`]'s ledger and the *blocking* is
    /// done against a count.
    ///
    /// Two consequences worth stating rather than discovering:
    ///
    /// * The first [`present::frame_latency`] waits on a fresh swapchain return
    ///   immediately, because the object starts signalled that many times. That
    ///   is the pipeline filling, not a wait that failed.
    /// * One call blocks at most once. The seam's own advice — "ask for a frame
    ///   or more back, never the one just submitted" — is what makes that the
    ///   right cadence: a caller pacing on this calls it once per frame, which
    ///   is exactly how DXGI's object is meant to be consumed.
    ///
    /// # The seam's immediate answers
    ///
    /// Two of the three arise here. There is no "device without the
    /// capability": `crcbl_dx12::adapter` reports
    /// [`Features::PRESENT_FEEDBACK`] for every adapter and every swapchain
    /// this backend creates carries the waitable-object flag. The other two are
    /// the ledger's: an id of zero numbers nothing, and an id above the highest
    /// this swapchain **object** was given names a frame it was never asked to
    /// present — a present that failed after the caller spent the id, or one
    /// from before a `reconfigure_swapchain`, which is where `ResizeBuffers`
    /// restarts the numbering.
    ///
    /// The lock is released before the wait. Blocking with the device's one
    /// [`Mutex`] held would stall every other thread's `create_buffer` for the
    /// length of a frame.
    fn wait_until_presented(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        timeout: Duration,
    ) -> Result<(), SurfaceError> {
        let waitable = {
            let state = self.state();
            let entry =
                handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
            match entry.ledger.plan(present_id) {
                PresentWait::NothingToWaitFor => return Ok(()),
                PresentWait::Block => Arc::clone(&entry.waitable),
            }
        };
        swapchain::wait(&waitable, timeout)
    }

    /// Always [`DisplayTiming::Unknown`]: this backend does not advertise
    /// [`Features::PRESENT_TIMING`](crcbl_hal::Features::PRESENT_TIMING).
    ///
    /// # What DXGI actually offers, which is less than it looks
    ///
    /// Three things come close and none of them answers the question:
    ///
    /// * `IDXGIOutput::GetFrameStatistics` gives `SyncRefreshCount` and
    ///   `SyncQPCTime`, so differencing two samples yields an *average* vblank
    ///   period. That is a measurement of what the display did, which is what
    ///   [`DisplayTiming::Fixed`] and [`DisplayTiming::Variable`] look
    ///   identical under whenever the frame rate happens to be steady — and
    ///   telling those two apart is the whole point of the query.
    /// * `DXGI_MODE_DESC::RefreshRate`, from `IDXGIOutput::GetDisplayModeList`,
    ///   gives the mode's nominal rate. On a VRR panel that is the *maximum*,
    ///   presented as though it were the cadence.
    /// * `DXGI_FEATURE_PRESENT_ALLOW_TEARING`, which this backend already
    ///   queries at instance creation, says tearing presents are permitted.
    ///   That is a precondition for variable refresh, not an observation that
    ///   it is engaged; it is equally true on a fixed-refresh monitor.
    ///
    /// So an honest DXGI implementation could reach
    /// [`DisplayTiming::Stepped`]/[`Variable`](DisplayTiming::Variable) only by
    /// inference, and reporting [`Fixed`](DisplayTiming::Fixed) from a steady
    /// average is precisely the lie this seam exists to prevent. Windows has no
    /// equivalent of `VK_EXT_present_timing`'s `refreshInterval` — a value that
    /// states the dynamics rather than letting a caller guess at them.
    ///
    /// The handle is resolved first regardless, per the seam's obligation 3.
    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        let state = self.state();
        handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
        Ok(DisplayTiming::Unknown)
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
