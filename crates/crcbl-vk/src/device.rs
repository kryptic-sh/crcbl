//! [`VkDevice`]: the logical device, its queues, its object tables and the
//! frame loop's submit/acquire/present path.
//!
//! # One lock, and why that is enough *today*
//!
//! The seam takes `&self` everywhere so a device can be shared behind an `Arc`,
//! which means a backend owes its own interior synchronisation. This one uses a
//! single [`Mutex`] over every object table plus the queue. That is the coarsest
//! possible answer and it is deliberate for P1.1: the call rate through it is a
//! few dozen operations per frame, and a lock-per-table scheme has a
//! deadlock-ordering problem to design before it has a contention problem to
//! solve. P8's job system uploading from worker threads is the point at which
//! that stops being true, and splitting the lock is a change confined to this
//! file.
//!
//! A few driver calls are deliberately made outside it — the waits
//! (`vkDeviceWaitIdle`, a query set's `vkWaitSemaphores`), the reset of a
//! command pool already taken off the free list, and the driver's pipeline
//! compile. The compile is the costly one, hundreds of milliseconds on a cold
//! cache: holding the lock across it serialised every compile and stalled
//! every other device call behind it. `crate::pipeline` resolves and pins what
//! the compile reads under the lock, releases it for the driver call, and
//! retakes it to insert.
//!
//! # Everything a driver owns is retired, never freed inline
//!
//! `destroy_*` invalidates the handle immediately and parks the driver object in
//! [`RetireQueue`], keyed on the submission
//! counter. The one exception is [`Device::destroy_command_buffer`], which the
//! seam explicitly says "must not be called until the submission that used it
//! has completed" — so the caller has already done the waiting and the pool is
//! freed inline.
//!
//! # Where the rest of the `Device` surface lives
//!
//! Shader modules, descriptor layouts, bind groups, samplers and pipelines
//! landed at P1.2 and their bodies are in [`crate::pipeline`]; the `Device` impl
//! here forwards to them so it stays a readable index of the seam. Everything
//! else — resources, queries, sync, submission, presentation — is in this file.

use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::Duration;

use ash::{ext, khr, vk};

use crcbl_core::{Handle, Pool};
#[cfg(doc)]
use crcbl_hal::Features;
use crcbl_hal::{
    AcquiredFrame, BackendKind, BindGroupDesc, BindGroupEntry, BindGroupHandle,
    BindGroupLayoutDesc, BindGroupLayoutHandle, BufferDesc, BufferHandle, Capability,
    CommandBufferHandle, CommandEncoder, CommandEncoderDesc, ComputePipelineDesc,
    ComputePipelineHandle, Device, DeviceCaps, DisplayTiming, Format, GraphicsPipelineDesc,
    GraphicsPipelineHandle, HalError, ImageDesc, ImageHandle, ImageViewDesc, ImageViewHandle,
    MemoryLocation, PipelineLayoutDesc, PipelineLayoutHandle, PresentInfo, QueryKind, QuerySetDesc,
    QuerySetHandle, QueueHandle, QueueKind, ReadbackDesc, ReadbackHandle, ReadbackState,
    SamplerDesc, SamplerHandle, SemaphoreDesc, SemaphoreHandle, SemaphoreWait, ShaderModuleDesc,
    ShaderModuleHandle, SubmitInfo, Support, SurfaceError, SwapchainDesc, SwapchainHandle,
};

use crate::command::VkCommandEncoder;
use crate::command_pools::PoolFreeList;
#[cfg(target_os = "windows")]
use crate::conv;
use crate::debug::VALIDATION_LAYER;
use crate::deletion::{Pins, RetireQueue};
use crate::instance::InstanceInner;
use crate::loader;
use crate::pipeline::{
    BindGroupEntryRecord, BindGroupLayoutEntryRecord, PipelineEntry, PipelineLayoutEntry,
    SamplerEntry, ShaderModuleEntry,
};
use crate::present_timing;
use crate::swapchain::{FrameSync, SwapchainEntry};

#[cfg(test)]
pub(crate) use crate::handle::OWNER_TAG_COUNT;
#[cfg(doc)]
use crate::handle::local_handle;
use crate::handle::{Owned, POOL_INDEX_MASK, queue_handle, queue_index, take_owned};
pub(crate) use crate::handle::{handle_tag, lookup, owner_tag, stamp, untag};

mod open;

mod support;

mod resources;

mod readback;

mod queries;

mod semaphores;

mod submit;

mod provoke;

mod reclaim;

use reclaim::destroy_trash;

mod swapchains;

#[cfg(target_os = "windows")]
pub(crate) use crate::handle::lookup_mut;
#[cfg(target_os = "windows")]
pub(crate) use swapchains::forget_swapchain_rows;

macro_rules! owned {
    ($($ty:ty),+ $(,)?) => {
        $(impl Owned for $ty {
            fn owner(&self) -> u64 {
                self.owner
            }
        })+
    };
}

/// A buffer and its dedicated allocation.
#[derive(Debug)]
pub(crate) struct BufferEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::Buffer,
    memory: vk::DeviceMemory,
    size: u64,
    location: MemoryLocation,
    /// Persistently mapped for the two host-visible locations, null otherwise.
    /// Mapping once at creation beats a map/unmap pair per write: Vulkan allows
    /// only one mapping at a time per allocation, and the staging ring writes
    /// every frame.
    mapped: *mut u8,
}

/// An image, plus the allocation if this backend made it.
#[derive(Debug)]
pub(crate) struct ImageEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::Image,
    /// Null for a swapchain image, which the driver owns.
    memory: vk::DeviceMemory,
    pub(crate) format: Format,
    /// Mip levels the image was created with, and the **array-layer** count
    /// — never a 3D image's depth, which is one array layer however deep it is.
    ///
    /// Kept because `create_image_view` needs them: the seam's subresource rule
    /// is stated by `ImageViewDesc::check` and asks for exactly this pair, and
    /// with nowhere to read it from the range went straight into
    /// `vkCreateImageView`. That is
    /// `VUID-VkImageViewCreateInfo-subresourceRange-01478`, which a driver
    /// answers `VK_SUCCESS` to — the view then addresses mips that were never
    /// allocated.
    mip_levels: u32,
    /// See [`mip_levels`](Self::mip_levels).
    layers: u32,
    /// Whether a swapchain owns this image. Destroying such a handle drops the
    /// name without touching the `VkImage`.
    swapchain_owned: bool,
    /// Whether this image is an **offscreen ring** image, whose reuse nothing
    /// else orders.
    ///
    /// A WSI image arrives with an acquire semaphore, and the wait on it is the
    /// execution dependency separating the frame that is about to write the
    /// image from whatever last read it. An offscreen ring has no semaphore to
    /// hand out — the seam calls its acquire implicit — so that dependency has
    /// to come from somewhere, and the only thing on the queue at the right
    /// moment is the frame's own opening barrier. See
    /// [`super::command`]'s `pipeline_barrier`, which widens it.
    pub(crate) ring_reuse: bool,
}

impl ImageEntry {
    /// The row a **ring** image files, WSI or offscreen.
    ///
    /// One mip of one layer, because that is what both rings ask for:
    /// `create_swapchain` passes `imageArrayLayers: 1` and a swapchain image
    /// never has a mip chain, and `build_offscreen_ring`'s
    /// `vk::ImageCreateInfo` asks for both.
    ///
    /// **Written once so the guard reaches both rings.** The agnostic
    /// `a_view_of_an_acquired_frame_is_checked_against_the_frame` can only
    /// reach the offscreen ring — there is no window in a headless suite — so
    /// with the pair spelled out at each ring the WSI copy was watched by
    /// nothing, and two copies is where the covered one stays right and the
    /// unwatched one drifts. There is now one pair to get wrong.
    ///
    /// `ring_reuse` is the one thing the two rings do not share, and it is the
    /// parameter for that reason: a WSI image's acquire semaphore already
    /// orders its reuse, an offscreen image comes back round with none.
    fn ring(owner: u64, raw: vk::Image, format: Format, ring_reuse: bool) -> Self {
        Self {
            owner,
            raw,
            // The driver owns a ring image's memory in both cases.
            memory: vk::DeviceMemory::null(),
            format,
            mip_levels: 1,
            layers: 1,
            // Destroying such a handle drops the name and leaves the image.
            swapchain_owned: true,
            ring_reuse,
        }
    }
}

/// An image view.
#[derive(Debug)]
pub(crate) struct ViewEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::ImageView,
    /// The format the view reinterprets its image as.
    ///
    /// Kept because `begin_render_pass` needs it: whether a depth attachment
    /// gets a `pStencilAttachment` is a property of the **format**, not of the
    /// stencil ops the caller happened to set, and passing one for a depth-only
    /// view is a VU violation.
    pub(crate) format: Format,
    /// Whether a swapchain owns it. The seam hands these out through
    /// [`AcquiredFrame::view`] and nothing above ever destroys one — exactly
    /// the rule the acquire/present semaphores already follow.
    swapchain_owned: bool,
}

/// A semaphore, timeline or binary.
#[derive(Debug)]
pub(crate) struct SemaphoreEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::Semaphore,
    pub(crate) timeline: bool,
    /// Whether a swapchain owns it. The seam hands these out through
    /// [`AcquiredFrame`] and nothing above ever destroys one.
    swapchain_owned: bool,
}

/// A query pool.
#[derive(Debug)]
pub(crate) struct QuerySetEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::QueryPool,
    pub(crate) count: u32,
    pub(crate) kind: QueryKind,
    /// The counters a statistics pool enables, which are also the layout of
    /// its results (see [`crate::statistics`]); empty for the other kinds.
    pub(crate) statistics: vk::QueryPipelineStatisticFlags,
    /// A statistics set's second pool and its counters, on a device with mesh
    /// shading: what a pass counts from its first mesh draw on. See
    /// [`crate::statistics`] for why a set is two pools.
    pub(crate) mesh: Option<(vk::QueryPool, vk::QueryPipelineStatisticFlags)>,
    /// The retire-timeline value of the latest submission whose command
    /// buffers name this pool, or zero before any has. What
    /// [`Device::query_results`] waits for — see there for why.
    pub(crate) last_submission: u64,
}

/// A recorded command buffer and the pool it came from.
#[derive(Debug)]
pub(crate) struct CommandBufferEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::CommandBuffer,
    pub(crate) pool: vk::CommandPool,
    /// The queue family [`pool`](Self::pool) was created on.
    ///
    /// `submit` checks it against the family of the queue it was handed, which
    /// Vulkan requires to match and does not define the behaviour of
    /// otherwise. Every other handle misuse in this backend answers with a
    /// [`HalError`]; without this one, that one is undefined behaviour on a
    /// device whose `queue_of` really does hand out distinct graphics,
    /// async-compute and transfer families.
    pub(crate) family: u32,
    /// Raw device objects (buffers, images, views, semaphores, pools, pipelines,
    /// layouts, samplers) the recorded commands use, collected at record time. A
    /// submission extends the deletion-queue retirement of any of these that are
    /// parked, so an object destroyed after recording stays alive until the last
    /// submission referencing it completes.
    pub(crate) references: Vec<u64>,
    /// The retire-timeline value of the latest submission that carried this
    /// command buffer, or `None` while it has never been handed to a queue.
    ///
    /// Until it has, its [`references`](Self::references) are referenced by work
    /// no timeline value covers, so [`DeviceInner::poll_retire`] treats them as
    /// held and refuses to free them however far the timeline has run. `submit`
    /// sets this once the driver has taken the submission, which is the moment
    /// the retire timeline starts describing this recording instead. The value
    /// is what the pool's reuse waits for once the buffer is destroyed — see
    /// `crate::command_pools`.
    pub(crate) submitted_at: Option<u64>,
}

/// An in-flight readback request.
#[derive(Debug)]
pub(crate) struct ReadbackEntry {
    pub(crate) owner: u64,
    /// The buffer being read back, stored as a handle so it can be re-resolved
    /// at poll time. If the buffer was destroyed between request and poll, the
    /// generational handle fails lookup rather than dereferencing unmapped
    /// memory.
    buffer: BufferHandle,
    offset: u64,
    size: u64,
    /// The completion point to watch: the generational handle of an explicit
    /// timeline wait when the caller named one, otherwise `None` for this
    /// device's own retire timeline — device-owned and never destroyed — plus
    /// the value to wait for, snapshotted at request time. The handle is
    /// re-resolved at poll time like the buffer, so a destroyed semaphore fails
    /// lookup instead of dereferencing a dead `VkSemaphore`.
    wait_semaphore: Option<SemaphoreHandle>,
    wait_value: u64,
}

owned!(
    BufferEntry,
    ImageEntry,
    ViewEntry,
    SemaphoreEntry,
    QuerySetEntry,
    CommandBufferEntry,
    ReadbackEntry,
    SwapchainEntry,
    ShaderModuleEntry,
    BindGroupLayoutEntryRecord,
    BindGroupEntryRecord,
    PipelineLayoutEntry,
    PipelineEntry,
    SamplerEntry,
);

/// A driver object parked until the GPU is done with it.
#[derive(Debug)]
pub(crate) enum Trash {
    Buffer(vk::Buffer, vk::DeviceMemory),
    Image(vk::Image, vk::DeviceMemory),
    ImageView(vk::ImageView),
    Semaphore(vk::Semaphore),
    QueryPool(vk::QueryPool),
    ShaderModule(vk::ShaderModule),
    DescriptorSetLayout(vk::DescriptorSetLayout),
    /// A pool and, implicitly, the one set allocated from it — see
    /// `pipeline.rs` on why a bind group owns a whole pool.
    DescriptorPool(vk::DescriptorPool),
    PipelineLayout(vk::PipelineLayout),
    Pipeline(vk::Pipeline),
    Sampler(vk::Sampler),
    /// A command pool, with the buffer allocated from it, that the free list
    /// had no room for — see [`DeviceInner::keep_command_pool`].
    CommandPool(vk::CommandPool),
    /// A whole swapchain, including the surface reference it holds. The surface
    /// release is what lets `Instance::destroy_surface` be honoured lazily —
    /// obligation 2.
    ///
    /// **Never parked in the [`RetireQueue`].** It is a `Trash` variant only so
    /// that one `destroy_trash` covers every kind of object this device owns,
    /// including the teardown sweeps. [`DeviceInner::retire_swapchain`] builds
    /// one and destroys it immediately, after idling, because the queue is keyed
    /// on the submission timeline and `vkQueuePresentKHR` is queue work no
    /// timeline semaphore signals — see that method.
    ///
    /// Boxed anyway: it is by far the largest variant, so inlining it would pad
    /// every buffer and view that *is* parked up to its size.
    Swapchain(Box<TrashSwapchain>),
}

/// Everything a retired swapchain owns.
#[derive(Debug)]
pub(crate) struct TrashSwapchain {
    swapchain: vk::SwapchainKHR,
    surface: vk::SurfaceKHR,
    images: Vec<vk::Image>,
    /// Always ours, even when the images are the driver's.
    views: Vec<vk::ImageView>,
    memory: Vec<vk::DeviceMemory>,
    sync: Option<FrameSync>,
}

/// Every table the device owns, behind one lock.
#[derive(Debug, Default)]
pub(crate) struct DeviceState {
    buffers: Pool<BufferEntry>,
    images: Pool<ImageEntry>,
    views: Pool<ViewEntry>,
    semaphores: Pool<SemaphoreEntry>,
    query_sets: Pool<QuerySetEntry>,
    command_buffers: Pool<CommandBufferEntry>,
    readbacks: Pool<ReadbackEntry>,
    pub(crate) swapchains: Pool<SwapchainEntry>,
    // Milestone 2's tables. `pub(crate)` because `pipeline.rs` owns their
    // creation logic; the older fields stay private because everything that
    // touches them lives in this file.
    pub(crate) shader_modules: Pool<ShaderModuleEntry>,
    pub(crate) bind_group_layouts: Pool<BindGroupLayoutEntryRecord>,
    pub(crate) bind_groups: Pool<BindGroupEntryRecord>,
    pub(crate) pipeline_layouts: Pool<PipelineLayoutEntry>,
    pub(crate) pipelines: Pool<PipelineEntry>,
    pub(crate) samplers: Pool<SamplerEntry>,
    trash: RetireQueue<Trash>,
    /// The modules and layouts a pipeline compile running outside this lock is
    /// reading; [`DeviceInner::poll_retire`] frees none of them. `pub(crate)`
    /// for the same reason as the milestone 2 tables: `pipeline.rs` pins them.
    pub(crate) compile_pins: Pins,
    /// Command pools whose buffers were retired, waiting to be reset for the
    /// next encoder of their queue family.
    command_pools: PoolFreeList<KeptPool>,
}

/// A command pool kept for reuse, with the one primary buffer allocated from
/// it — `vkResetCommandPool` returns that buffer to the initial state, so it is
/// reused as well.
#[derive(Debug)]
pub(crate) struct KeptPool {
    pub(crate) pool: vk::CommandPool,
    pub(crate) buffer: vk::CommandBuffer,
}

impl DeviceState {
    /// The command-buffer table, for [`CommandEncoder::finish`] to register in.
    pub(crate) fn command_buffers_mut(&mut self) -> &mut Pool<CommandBufferEntry> {
        &mut self.command_buffers
    }
}

/// One real queue behind a [`QueueKind`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct QueueSlot {
    pub(crate) family: u32,
    pub(crate) raw: vk::Queue,
}

/// The device's shared state, held by the public device *and* by every command
/// encoder it hands out.
pub(crate) struct DeviceInner {
    /// Obligation 1: a `Device` may outlive its `Instance`, so the instance's
    /// state is kept alive here rather than borrowed.
    pub(crate) instance: Arc<InstanceInner>,
    pub(crate) raw: ash::Device,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) swapchain_ext: khr::swapchain::Device,
    /// `Some` when `VK_KHR_present_id` and `VK_KHR_present_wait` were both
    /// enabled — that is, when this device advertises
    /// [`Features::PRESENT_FEEDBACK`]. `None` is what makes
    /// [`Device::wait_until_presented`] the immediate `Ok(())` the seam
    /// documents, and what keeps `VkPresentIdKHR` off the present chain.
    pub(crate) present_wait_ext: Option<khr::present_wait::Device>,
    /// `Some` when the whole `VK_EXT_present_timing` chain was enabled and its
    /// one entry point resolved — that is, when this device advertises
    /// [`Features::PRESENT_TIMING`]. `None` is what makes
    /// [`Device::display_timing`] the `Ok(DisplayTiming::Unknown)` the seam
    /// documents.
    pub(crate) present_timing_ext: Option<present_timing::Device>,
    /// `Some` when `VK_EXT_mesh_shader` was enabled — that is, when this device
    /// advertises [`Features::MESH_SHADER`]. `vkCmdDrawMeshTasksEXT` lives in
    /// this table and nowhere else, so `None` is what makes a mesh dispatch on
    /// a device without the extension impossible rather than a call through an
    /// unresolved pointer; `create_mesh_pipeline` has already refused, so
    /// reaching a dispatch with `None` here means a pipeline was bound that
    /// this device never created.
    pub(crate) mesh_shader_ext: Option<ext::mesh_shader::Device>,
    /// `crate::win32_interop`'s tables, `Some` when the device enabled both
    /// extensions — the record that a transparent Win32 window can be
    /// presented to.
    #[cfg(target_os = "windows")]
    pub(crate) win32_interop: Option<crate::win32_interop::Win32Interop>,
    /// `VK_KHR_pipeline_executable_properties`, loaded only when
    /// `CRCBL_VK_SHADER_STATS=1` asked for it and the driver offers it; every
    /// pipeline is then created capturing its statistics and logs them. See
    /// [`crate::shader_stats`].
    pub(crate) shader_stats_ext: Option<khr::pipeline_executable_properties::Device>,
    /// Whether the device was opened with `meshShaderQueries`, so a statistics
    /// pool counts the task and mesh stages too.
    pub(crate) mesh_queries: bool,
    /// Says, once, what the display turned out to be doing.
    ///
    /// The same idiom and the same argument as [`first_present_wait`](Self::first_present_wait):
    /// a device can negotiate the whole extension chain and never be asked, and
    /// nothing else in a log distinguishes that from a query that ran and
    /// answered. Carries the resolved [`DisplayTiming`] because the arm is the
    /// fact worth having — "present timing enabled" is already said at open,
    /// and it is the *answer* that no amount of frame timing reveals.
    first_display_timing: Once,
    /// Says, once, that a wait actually reached the driver.
    ///
    /// A second fact from the line `open` logs, and not one that can be
    /// inferred from it: a device can negotiate both extensions and then never
    /// wait on anything — which is what this backend did before the wait was
    /// implemented — and **the difference is invisible in a frame time**,
    /// because `vkQueuePresentKHR` in FIFO already paces the loop to the
    /// display on its own. So the loop being genuinely closed is something
    /// only the backend can report, and this is where it reports it.
    first_present_wait: Once,
    /// Fires the deliberate violation
    /// [`PROVOKE_VALIDATION_ENV_VAR`](crate::debug::PROVOKE_VALIDATION_ENV_VAR)
    /// asks for, once, at the first present that succeeded.
    ///
    /// A [`Once`] rather than a flag because [`Device::present`] takes `&self`
    /// and two threads may well be presenting two swapchains: the point of the
    /// provocation is one violation in the log, and a race that recorded two —
    /// or none — would be a worse answer than the question deserves.
    first_validation_provocation: Once,
    pub(crate) debug_ext: Option<ext::debug_utils::Device>,
    pub(crate) caps: DeviceCaps,
    /// `VkPhysicalDeviceLimits::timestampPeriod`, the nanoseconds one tick of
    /// this device's clock is worth. `0.0` without
    /// [`Features::TIMESTAMP_QUERY`], where there is no clock to describe.
    ///
    /// Kept here rather than in [`DeviceInner::caps`] because the seam's
    /// [`Limits`](crcbl_hal::Limits) has no field for it and should not: it is
    /// Vulkan's way of describing a timestamp, D3D12 describes the same thing
    /// as a frequency, and Metal and WebGPU have no such number at all.
    /// [`Device::query_results`] spends it
    /// here and reports nanoseconds, which is a unit every backend has.
    timestamp_period_ns: f32,
    /// `VK_KHR_calibrated_timestamps`, loaded when the device was opened with
    /// [`Features::GPU_CLOCK`]; what [`Device::gpu_clock`] reads through.
    calibration_ext: Option<khr::calibrated_timestamps::Device>,
    pub(crate) id: u64,
    /// This device's stamp on every handle it issues. See
    /// [`crate::handle`]; never zero.
    pub(crate) tag: u32,
    memory_properties: vk::PhysicalDeviceMemoryProperties,
    /// The adapter's LUID, which a D3D11 device sharing this device's memory
    /// is opened on; `None` where the driver reports none (off Windows).
    #[cfg(target_os = "windows")]
    pub(crate) luid: Option<u64>,
    queues: [Option<QueueSlot>; 3],
    pub(crate) state: Mutex<DeviceState>,
    /// Signalled by every submission with a strictly increasing value. The
    /// deletion queue's clock, and the default completion point a readback
    /// without an explicit wait watches.
    retire_timeline: vk::Semaphore,
    submissions: AtomicU64,
}

// SAFETY: `ash::Device` and the extension tables are `Send + Sync`; the object
// tables are behind a `Mutex`; the two raw pointers inside `BufferEntry` and
// `ReadbackEntry` are persistent Vulkan mappings, which are valid from any
// thread and are only ever reached through that same `Mutex`.
unsafe impl Send for DeviceInner {}
// SAFETY: as above.
unsafe impl Sync for DeviceInner {}

impl core::fmt::Debug for DeviceInner {
    /// `submissions` and `retired` bracket the work in flight: the first is the
    /// last value a submission was issued to signal on the retire timeline, the
    /// second is the value the driver says that timeline has reached. A
    /// readback requested with no explicit wait is `Pending` until `retired`
    /// reaches the `submissions` it read at its request — so the pair is what a
    /// stalled readback's report needs, and the only view of it from above the
    /// seam, where a `Box<dyn Device>` offers nothing but this impl.
    ///
    /// `retired` is asked of the driver on every format rather than cached,
    /// because a cached value is exactly the stale number a stall report must
    /// not print. A failed query prints its `vk::Result` in place of the value.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // SAFETY: `retire_timeline` is a timeline semaphore of `raw`, created
        // with the device and destroyed only in `Drop`, which cannot run while
        // `&self` is borrowed here.
        let retired = unsafe { self.raw.get_semaphore_counter_value(self.retire_timeline) };
        f.debug_struct("DeviceInner")
            .field("id", &self.id)
            .field("geometry", &self.caps.geometry_path())
            .field("binding", &self.caps.binding_model())
            .field("lighting", &self.caps.lighting_path())
            .field("submissions", &self.submissions.load(Ordering::Relaxed))
            .field("retired", &retired)
            .finish_non_exhaustive()
    }
}

/// The Vulkan implementation of [`Device`].
#[derive(Debug)]
pub struct VkDevice {
    inner: Arc<DeviceInner>,
}

impl VkDevice {
    /// The shared state, for the sibling modules that implement parts of the
    /// `Device` surface — `pipeline.rs` owns everything from
    /// `create_shader_module` down.
    pub(crate) fn inner(&self) -> &Arc<DeviceInner> {
        &self.inner
    }
}

impl DeviceInner {
    pub(crate) fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Stamps this device's tag into a handle its pools just issued.
    ///
    /// Every handle that crosses the seam goes through here; every handle that
    /// comes back goes through [`local_handle`].
    pub(crate) fn stamp<A, B>(&self, handle: Handle<A>) -> Handle<B> {
        stamp(self.tag, handle, "device")
    }

    /// Attaches a debug name, if the instance has `VK_EXT_debug_utils`.
    ///
    /// Stage 2 §2.1: "names show up in RenderDoc from
    /// the first triangle onward". Wiring it at every creation site now costs
    /// one line each and is invisible to add later only in the sense that
    /// nobody ever does.
    /// `vkDeviceWaitIdle` under the state lock, for `Device::wait_idle`'s
    /// reason: the wait is on every queue, which another thread may be
    /// submitting to. The caller must not hold the lock.
    #[cfg(target_os = "windows")]
    pub(crate) fn wait_idle_raw(&self) -> Result<(), HalError> {
        let _queues = self.state();
        // SAFETY: `raw` is a live device, and the lock held above externally
        // synchronises every queue for the call.
        unsafe { self.raw.device_wait_idle() }
            .map_err(|error| conv::hal_error("vkDeviceWaitIdle", error))
    }

    /// The physical device's memory heaps and types.
    #[cfg(target_os = "windows")]
    pub(crate) const fn memory_properties(&self) -> &vk::PhysicalDeviceMemoryProperties {
        &self.memory_properties
    }

    pub(crate) fn set_object_name<T: vk::Handle>(&self, handle: T, label: Option<&str>) {
        let (Some(debug_ext), Some(label)) = (self.debug_ext.as_ref(), label) else {
            return;
        };
        let Ok(name) = std::ffi::CString::new(label) else {
            return;
        };
        // `object_handle` infers `VkObjectType` from the handle's own type, so
        // a name can never be attached with the wrong type tag.
        let info = vk::DebugUtilsObjectNameInfoEXT::default()
            .object_handle(handle)
            .object_name(&name);
        // SAFETY: `handle` names a live object created from this device, and
        // `name` outlives the call. Shared: the loader's terminator for this
        // call walks every instance's driver list, which instance creation,
        // enumeration and destruction rewrite — see `loader`.
        let _ = loader::shared(|| unsafe { debug_ext.set_debug_utils_object_name(&info) });
    }

    fn queue_slot(&self, queue: QueueHandle) -> Result<QueueSlot, HalError> {
        let tag = handle_tag(queue);
        if tag != self.tag || queue.generation() != 1 {
            return Err(if tag == 0 || queue.generation() != 1 {
                HalError::invalid_handle("queue", queue)
            } else {
                HalError::ForeignObject {
                    kind: "queue",
                    bits: queue.to_bits(),
                }
            });
        }
        self.queues
            .get((queue.index() & POOL_INDEX_MASK) as usize)
            .copied()
            .flatten()
            .ok_or_else(|| HalError::invalid_handle("queue", queue))
    }

    /// The family index behind a queue handle. The encoder needs it for its
    /// command pool and for queue-ownership transfers.
    pub(crate) fn queue_family(&self, queue: QueueHandle) -> Result<u32, HalError> {
        self.queue_slot(queue).map(|slot| slot.family)
    }

    /// The graphics queue's family; every device has that queue.
    pub(crate) fn graphics_family(&self) -> u32 {
        self.queues[0]
            .as_ref()
            .expect("every device opens a graphics queue")
            .family
    }

    /// Resolves a buffer handle for the command encoder.
    pub(crate) fn buffer_raw(
        &self,
        state: &DeviceState,
        handle: BufferHandle,
    ) -> Result<vk::Buffer, HalError> {
        lookup(&state.buffers, "buffer", handle, self).map(|entry| entry.raw)
    }

    /// Resolves a buffer handle, returning its size and memory location too.
    ///
    /// `write_descriptors` needs the size to resolve a whole-buffer binding
    /// into the length it actually covers before checking it against the slot's
    /// range limit, and the location to refuse a host-visible buffer bound
    /// where a shader will write to it. The indirect draws need the size as
    /// well, to hold an argument array inside the buffer it is read from —
    /// `crcbl_hal::indirect::plan_structures`, and
    /// `crcbl_hal::indirect::plan_count_structures` for the count word too —
    /// and read no location.
    pub(crate) fn buffer_raw_size_and_location(
        &self,
        state: &DeviceState,
        handle: BufferHandle,
    ) -> Result<(vk::Buffer, u64, MemoryLocation), HalError> {
        lookup(&state.buffers, "buffer", handle, self)
            .map(|entry| (entry.raw, entry.size, entry.location))
    }

    /// Resolves an image handle, returning its format too — the encoder needs
    /// it to fill in an aspect mask the caller left empty.
    pub(crate) fn image_raw(
        &self,
        state: &DeviceState,
        handle: ImageHandle,
    ) -> Result<(vk::Image, Format), HalError> {
        lookup(&state.images, "image", handle, self).map(|entry| (entry.raw, entry.format))
    }

    /// Whether `handle` is an offscreen ring image, whose reuse the seam orders
    /// with no semaphore of its own.
    ///
    /// A miss answers `false`: the caller has already resolved the image for
    /// its own purposes and reported the bad handle, and this only ever widens
    /// a barrier that is about to be recorded anyway.
    pub(crate) fn image_ring_reuse(&self, state: &DeviceState, handle: ImageHandle) -> bool {
        lookup(&state.images, "image", handle, self).is_ok_and(|entry| entry.ring_reuse)
    }

    /// Resolves an image-view handle, returning its format too — the encoder
    /// needs it to decide whether a depth attachment has a stencil plane.
    pub(crate) fn view_raw(
        &self,
        state: &DeviceState,
        handle: ImageViewHandle,
    ) -> Result<(vk::ImageView, Format), HalError> {
        lookup(&state.views, "image view", handle, self).map(|entry| (entry.raw, entry.format))
    }

    /// Resolves a query-set handle, returning its pool, kind and query count —
    /// the encoder bounds-checks caller-supplied ranges against the count before
    /// handing them to the driver.
    /// A query set's pools for the encoder: the set's own, and a statistics
    /// set's mesh pool where it has one.
    pub(crate) fn query_set_pools(
        &self,
        state: &DeviceState,
        handle: QuerySetHandle,
    ) -> Result<(vk::QueryPool, Option<vk::QueryPool>, QueryKind, u32), HalError> {
        lookup(&state.query_sets, "query set", handle, self).map(|entry| {
            (
                entry.raw,
                entry.mesh.map(|(pool, _)| pool),
                entry.kind,
                entry.count,
            )
        })
    }

    pub(crate) fn query_set_raw(
        &self,
        state: &DeviceState,
        handle: QuerySetHandle,
    ) -> Result<(vk::QueryPool, QueryKind, u32), HalError> {
        lookup(&state.query_sets, "query set", handle, self)
            .map(|entry| (entry.raw, entry.kind, entry.count))
    }
}

/// The "this device cannot" answer, in one place so the message is uniform.
///
/// P1.1 used this for the whole pipeline surface; P1.2 implemented it, so what
/// is left are the genuine per-device capability refusals.
fn not_yet(what: &'static str) -> HalError {
    HalError::Unsupported {
        backend: BackendKind::Vulkan,
        what,
    }
}

impl Device for VkDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Vulkan
    }

    fn supports(&self, capability: Capability) -> Support {
        self.supports_impl(capability)
    }

    fn caps(&self) -> DeviceCaps {
        self.inner.caps
    }

    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        self.inner.queues[queue_index(kind) as usize].map(|_| queue_handle(self.inner.tag, kind))
    }

    /// The validation layer's errors, one per call.
    ///
    /// A specification violation is exactly the seam's out-of-band failure: the
    /// call that committed it returns nothing at all — `vkCmdCopyBuffer` has no
    /// return value — and the message arrives later on the debug messenger, so a
    /// caller watching return values sees a healthy device. Draining them here
    /// is what puts them in front of the engine's frame loop, which asks before
    /// recording anything and fails the run on an answer; until this existed
    /// every headless sample exited 0 with the layer complaining into a log.
    ///
    /// **Errors only, and opt-in.** [`crate::debug`]'s "Failing the run on an
    /// error" has both reasons: a performance warning is a correct frame, and an
    /// unconditional version would end a developer's `cargo run` at the first
    /// violation and take away the frame that caused it.
    fn take_error(&self) -> Option<String> {
        if !self.inner.instance.fatal_validation {
            return None;
        }
        self.inner.instance.sink.take_error().map(|message| {
            format!(
                "{VALIDATION_LAYER} reported {}: {}",
                message.id, message.text
            )
        })
    }

    // --- resources ---

    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        self.create_buffer_impl(desc)
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        self.destroy_buffer_impl(buffer);
    }

    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
        self.write_buffer_impl(buffer, offset, data)
    }

    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
        self.request_readback_impl(desc)
    }

    fn poll_readback(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        self.poll_readback_impl(readback, out)
    }

    fn destroy_readback(&self, readback: ReadbackHandle) {
        // No driver object: the mapping belongs to the buffer, which the caller
        // still owns. Dropping the tracking entry is the whole of it.
        let mut state = self.inner.state();
        take_owned(&mut state.readbacks, readback, &self.inner);
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        self.create_image_impl(desc)
    }

    fn destroy_image(&self, image: ImageHandle) {
        self.destroy_image_impl(image);
    }

    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        self.create_image_view_impl(desc)
    }

    fn destroy_image_view(&self, view: ImageViewHandle) {
        self.destroy_image_view_impl(view);
    }

    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        self.create_sampler_impl(desc)
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        self.retire_from(
            |state| &mut state.samplers,
            sampler,
            |entry| Trash::Sampler(entry.raw),
        );
    }

    // --- shaders and pipelines ---
    //
    // The bodies live in `pipeline.rs`; these forward so the `Device` impl stays
    // a readable index of the seam rather than a second thousand lines.

    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        self.create_shader_module_impl(desc)
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        self.retire_from(
            |state| &mut state.shader_modules,
            module,
            |entry| Trash::ShaderModule(entry.raw),
        );
    }

    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        self.create_bind_group_layout_impl(desc)
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        self.retire_from(
            |state| &mut state.bind_group_layouts,
            layout,
            |entry| Trash::DescriptorSetLayout(entry.raw),
        );
    }

    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
        self.create_bind_group_impl(desc)
    }

    fn update_bind_group(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        self.update_bind_group_impl(group, entries)
    }

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        self.retire_from(
            |state| &mut state.bind_groups,
            group,
            |entry| Trash::DescriptorPool(entry.pool),
        );
    }

    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.create_pipeline_layout_impl(desc)
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        self.retire_from(
            |state| &mut state.pipeline_layouts,
            layout,
            |entry| Trash::PipelineLayout(entry.raw),
        );
    }

    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_graphics_pipeline_impl(desc)
    }

    fn create_mesh_pipeline(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_mesh_pipeline_impl(desc)
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        self.destroy_pipeline_handle(pipeline.cast());
    }

    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.create_compute_pipeline_impl(desc)
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        self.destroy_pipeline_handle(pipeline.cast());
    }

    // --- queries ---

    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        self.create_query_set_impl(desc)
    }

    fn destroy_query_set(&self, set: QuerySetHandle) {
        self.destroy_query_set_impl(set);
    }

    /// `vkGetCalibratedTimestampsKHR` over the device time domain alone, in
    /// nanoseconds through the period [`query_results`](Device::query_results)
    /// converts a timestamp with: the clock a timestamp query writes.
    fn gpu_clock(&self) -> Result<u64, HalError> {
        self.gpu_clock_impl()
    }

    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        self.query_results_impl(set, first_query, out)
    }

    fn pipeline_statistics(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [crcbl_hal::PipelineStatistics],
    ) -> Result<(), HalError> {
        self.pipeline_statistics_impl(set, first_query, out)
    }

    // --- synchronisation ---

    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        self.create_semaphore_impl(desc)
    }

    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        self.destroy_semaphore_impl(semaphore);
    }

    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        self.semaphore_value_impl(semaphore)
    }

    /// `vkSignalSemaphore`, with the seam's forwards-only rule checked first.
    ///
    /// Vulkan requires the rule itself — the layers answer a value at or below
    /// the counter with `VUID-VkSemaphoreSignalInfo-value-03258`, seen from this
    /// crate while red-checking the seam suite's exercise — but a validation
    /// message is not a `Result`, and on a build without layers there is nothing
    /// at all. So the counter is read and compared here,
    /// which is what makes the refusal the same *returned* error a caller sees
    /// on D3D12 and Metal, where the API would set the value backwards in
    /// silence.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`]; [`HalError::Unsupported`] for a binary
    /// semaphore, which has no value to signal; and
    /// [`HalError::InvalidDescriptor`] for a value that does not exceed the one
    /// the timeline already holds.
    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        self.signal_semaphore_impl(semaphore, value)
    }

    fn wait_semaphores(&self, waits: &[SemaphoreWait], timeout_ns: u64) -> Result<bool, HalError> {
        self.wait_semaphores_impl(waits, timeout_ns)
    }

    fn wait_idle(&self) -> Result<(), HalError> {
        self.wait_idle_impl()
    }

    // --- commands ---

    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        Box::new(VkCommandEncoder::new(Arc::clone(&self.inner), desc))
    }

    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        self.destroy_command_buffer_impl(buffer);
    }

    fn submit(&self, queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        self.submit_impl(queue, submit)
    }

    // --- presentation ---

    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        self.create_swapchain_impl(desc)
    }

    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        self.reconfigure_swapchain_impl(swapchain, desc)
    }

    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        self.destroy_swapchain_impl(swapchain);
    }

    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        self.acquire_next_frame_impl(swapchain)
    }

    fn present(&self, queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        self.present_impl(queue, present)
    }

    /// `vkWaitForPresentKHR`, on a device that has
    /// [`Features::PRESENT_FEEDBACK`](crcbl_hal::Features::PRESENT_FEEDBACK),
    /// and an immediate `Ok(())` on one that does not.
    ///
    /// Three things answer at once rather than blocking, and each is the seam's
    /// documented answer rather than a shortcut: a device without the
    /// extensions has nothing to wait on; an offscreen ring's "present" is a
    /// cursor bump with no display behind it and no `VkSwapchainKHR` to name;
    /// and an id this swapchain object was never given — one whose present
    /// failed, or one from before a reconfigure — names a frame that will never
    /// arrive, which `vkWaitForPresentKHR` would sit out the whole timeout for.
    fn wait_until_presented(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        timeout: Duration,
    ) -> Result<(), SurfaceError> {
        self.wait_until_presented_impl(swapchain, present_id, timeout)
    }

    /// `vkGetSwapchainTimingPropertiesEXT`, on a device that has
    /// [`Features::PRESENT_TIMING`](crcbl_hal::Features::PRESENT_TIMING), and
    /// `Ok(DisplayTiming::Unknown)` on one that does not.
    ///
    /// Two things answer without reaching the driver, and each is the seam's
    /// documented answer rather than a shortcut: a device without the extension
    /// chain has nothing to ask, and an offscreen ring is a set of images with
    /// no `VkSwapchainKHR` to name and no display behind it to have a cadence.
    /// The handle is resolved before either, so a foreign or destroyed
    /// swapchain is still the `ForeignObject`/`InvalidHandle` the seam's
    /// obligation 3 requires.
    ///
    /// Read under the state lock and not cached: the answer is driver-side
    /// state that changes with the panel, so it is queried afresh each call.
    ///
    /// **The lock is required, not merely convenient.** `vk.xml` marks this
    /// command's `swapchain` parameter `externsync="true"`, exactly as it marks
    /// `vkWaitForPresentKHR`'s, so the swapchain must be externally
    /// synchronised for the duration of the call — and the state lock is this
    /// backend's external synchronisation for swapchains. It is also what stops
    /// a concurrent `destroy_swapchain` or `reconfigure_swapchain` from freeing
    /// the handle underneath the query.
    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        self.display_timing_impl(swapchain)
    }
}

impl Drop for DeviceInner {
    fn drop(&mut self) {
        // Nothing may be destroyed while the device might still be using it,
        // and at this point nobody is left to have waited.
        // SAFETY: `raw` is a live device.
        let _ = unsafe { self.raw.device_wait_idle() };

        let mut state = self.state();
        // Anything the caller never destroyed is a leak worth naming, but it
        // still has to be freed — the driver's own validation reports it
        // otherwise, drowning the real signal.
        //
        // **Named by kind, because a bare count is not actionable.** This said
        // only "N object(s)" until 2026-08-19, which tells a reader that
        // something leaked and nothing about where to look; the suites that
        // trip it have hundreds of creations between them. The kind is the one
        // piece of information that narrows it, and it is free here.
        let kinds = [
            ("buffer", state.buffers.len()),
            ("image", state.images.len()),
            ("image view", state.views.len()),
            ("semaphore", state.semaphores.len()),
            ("query set", state.query_sets.len()),
            ("command buffer", state.command_buffers.len()),
            ("swapchain", state.swapchains.len()),
            ("shader module", state.shader_modules.len()),
            ("bind group layout", state.bind_group_layouts.len()),
            ("bind group", state.bind_groups.len()),
            ("pipeline layout", state.pipeline_layouts.len()),
            ("pipeline", state.pipelines.len()),
            ("sampler", state.samplers.len()),
        ];
        let live: usize = kinds.iter().map(|(_, count)| count).sum();
        if live > 0 {
            let named = kinds
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{count} {kind}"))
                .collect::<Vec<_>>()
                .join(", ");
            // Images and views carry a format and an ownership flag already, so
            // saying which costs nothing and is usually the whole diagnosis: a
            // depth format is a shadow or a prepass target, and a
            // swapchain-owned one is the ring rather than anything a caller
            // made. Only these two kinds get it because only these two have
            // anything to say — a leaked pipeline layout is just a leaked
            // pipeline layout.
            let mut shapes: Vec<String> = Vec::new();
            for (label, formats) in [
                (
                    "image",
                    state
                        .images
                        .iter()
                        .map(|(_, entry)| (entry.format, entry.swapchain_owned))
                        .collect::<Vec<_>>(),
                ),
                (
                    "image view",
                    state
                        .views
                        .iter()
                        .map(|(_, entry)| (entry.format, entry.swapchain_owned))
                        .collect::<Vec<_>>(),
                ),
            ] {
                let mut seen: Vec<((Format, bool), usize)> = Vec::new();
                for key in formats {
                    match seen.iter_mut().find(|(had, _)| *had == key) {
                        Some((_, count)) => *count += 1,
                        None => seen.push((key, 1)),
                    }
                }
                for ((format, owned), count) in seen {
                    let owner = if owned { ", swapchain-owned" } else { "" };
                    shapes.push(format!("{count} {label} {format:?}{owner}"));
                }
            }
            let shapes = if shapes.is_empty() {
                String::new()
            } else {
                format!("; {}", shapes.join(", "))
            };
            crcbl_core::log::warn!(
                "crcbl-vk: {live} object(s) still alive at device teardown \
                 ({named}{shapes}), and {} still parked in the deletion queue",
                state.trash.pending()
            );
        }

        // **Order matters, and it is views first.** A `VkImageView` must not
        // outlive the `VkImage` it views, nor the `VkSwapchainKHR` that owns
        // that image — and a caller may legitimately have made its own view of
        // a swapchain image (an sRGB reinterpretation, say) and then leaked it.
        // Sweeping views after the swapchains, as this used to, destroys them
        // in exactly the wrong order in precisely the case this teardown exists
        // to clean up.
        //
        // The *parked* views go in the same first pass, for the same reason:
        // the deletion queue is ordered by submission, not by dependency, so a
        // parked `Trash::Image` can precede a parked `Trash::ImageView` of it,
        // and a parked view can name a live image the caller leaked.
        let mut parked: Vec<Trash> = Vec::with_capacity(state.trash.pending());
        state.trash.drain_all(|item| parked.push(item));
        parked.retain(|item| match item {
            Trash::ImageView(view) => {
                // SAFETY: the device is idle, and every parked object was
                // created by this device and is destroyed exactly once.
                unsafe { self.raw.destroy_image_view(*view, None) };
                false
            }
            _ => true,
        });

        for (_, entry) in state.views.iter() {
            if entry.swapchain_owned {
                // Destroyed with its swapchain, below — one owner, one free.
                continue;
            }
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_image_view(entry.raw, None) };
        }
        state.views.clear();

        // Destroyed in place and then cleared, rather than drained by value:
        // `Pool` has no owning iterator, and nothing here needs one.
        for (_, entry) in state.swapchains.iter() {
            // SAFETY: the device is idle, so nothing references any of this,
            // and every object was created by this device.
            unsafe {
                // Views first: one must not outlive what it views.
                for view in &entry.views {
                    self.raw.destroy_image_view(*view, None);
                }
                if entry.raw == vk::SwapchainKHR::null() {
                    for image in &entry.images {
                        self.raw.destroy_image(*image, None);
                    }
                    for block in &entry.memory {
                        self.raw.free_memory(*block, None);
                    }
                } else {
                    self.swapchain_ext.destroy_swapchain(entry.raw, None);
                }
                if let Some(sync) = entry.sync.as_ref() {
                    for semaphore in sync.acquire.iter().chain(&sync.present) {
                        self.raw.destroy_semaphore(*semaphore, None);
                    }
                    for fence in &sync.acquire_fence {
                        self.raw.destroy_fence(*fence, None);
                    }
                }
            }
            self.instance.release_surface(entry.surface_raw);
        }
        state.swapchains.clear();

        for (_, entry) in state.command_buffers.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_command_pool(entry.pool, None) };
        }
        state.command_buffers.clear();
        for kept in state.command_pools.drain() {
            // SAFETY: the device is idle, and a kept pool is owned by nothing
            // else.
            unsafe { self.raw.destroy_command_pool(kept.pool, None) };
        }

        for (_, entry) in state.buffers.iter() {
            // SAFETY: mapped once in `create_buffer`, unmapped once here; the
            // device is idle.
            unsafe {
                if !entry.mapped.is_null() {
                    self.raw.unmap_memory(entry.memory);
                }
                self.raw.destroy_buffer(entry.raw, None);
                self.raw.free_memory(entry.memory, None);
            }
        }
        state.buffers.clear();

        for (_, entry) in state.images.iter() {
            if entry.swapchain_owned {
                continue;
            }
            // SAFETY: the device is idle and this image is ours.
            unsafe {
                self.raw.destroy_image(entry.raw, None);
                if entry.memory != vk::DeviceMemory::null() {
                    self.raw.free_memory(entry.memory, None);
                }
            }
        }
        state.images.clear();

        for (_, entry) in state.semaphores.iter() {
            if entry.swapchain_owned {
                continue;
            }
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_semaphore(entry.raw, None) };
        }
        state.semaphores.clear();

        // **Order matters here too**: a pipeline names its layout and a
        // descriptor set names its set layout, so the dependents go first. The
        // driver does not require it — a `VkPipelineLayout` may be destroyed
        // while pipelines built from it live — but destroying a set's pool
        // before the layout keeps the sweep readable as one direction.
        for (_, entry) in state.pipelines.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_pipeline(entry.raw, None) };
        }
        state.pipelines.clear();

        for (_, entry) in state.bind_groups.iter() {
            // SAFETY: the device is idle. Freeing the pool frees its one set.
            unsafe { self.raw.destroy_descriptor_pool(entry.pool, None) };
        }
        state.bind_groups.clear();

        for (_, entry) in state.pipeline_layouts.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_pipeline_layout(entry.raw, None) };
        }
        state.pipeline_layouts.clear();

        for (_, entry) in state.bind_group_layouts.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_descriptor_set_layout(entry.raw, None) };
        }
        state.bind_group_layouts.clear();

        for (_, entry) in state.shader_modules.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_shader_module(entry.raw, None) };
        }
        state.shader_modules.clear();

        for (_, entry) in state.samplers.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_sampler(entry.raw, None) };
        }
        state.samplers.clear();

        for (_, entry) in state.query_sets.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_query_pool(entry.raw, None) };
            if let Some((pool, _)) = entry.mesh {
                // SAFETY: as above.
                unsafe { self.raw.destroy_query_pool(pool, None) };
            }
        }
        state.query_sets.clear();
        state.readbacks.clear();

        for item in parked {
            // SAFETY: the device is idle, so nothing references any of this.
            unsafe { destroy_trash(&self.raw, &self.swapchain_ext, &self.instance, item) };
        }
        drop(state);

        // SAFETY: created in `open`, destroyed once, with the device idle.
        unsafe { self.raw.destroy_semaphore(self.retire_timeline, None) };
        // SAFETY: everything created from this device is gone.
        unsafe { self.raw.destroy_device(None) };
    }
}

#[cfg(test)]
mod tests {
    use super::reclaim::retire_reading;
    use super::swapchains::present_wait_ns;
    use super::*;
    use crate::handle::OWNER_TAG_SHIFT;

    /// The reading a lost device gave on the RX 7900 XTX is refused, and every
    /// reading a live one can give — up to and including the last value
    /// submitted — is passed through unchanged.
    #[test]
    fn a_retire_timeline_past_every_submission_is_a_lost_device() {
        assert_eq!(retire_reading(0, 0).ok(), Some(0));
        assert_eq!(retire_reading(34, 35).ok(), Some(34));
        assert_eq!(retire_reading(35, 35).ok(), Some(35));
        for (reached, submitted) in [(36, 35), (1, 0), (u64::MAX, 35)] {
            assert!(
                matches!(
                    retire_reading(reached, submitted),
                    Err(HalError::DeviceLost(_))
                ),
                "{reached} against {submitted} submitted must read as a lost device"
            );
        }
    }

    /// `vkWaitForPresentKHR` counts nanoseconds and the seam hands over a
    /// `Duration`, so the conversion is the whole contract of the timeout.
    ///
    /// The saturating end is the one worth pinning: `Duration::MAX` is
    /// ~584 billion years and its nanosecond count does not fit in a `u64`, so
    /// a wrapping conversion would turn "wait as long as it takes" into a
    /// number near zero — a caller that asked to block would return instantly
    /// and read it as the frame being up.
    #[test]
    fn a_present_timeout_becomes_nanoseconds_and_saturates_upwards() {
        assert_eq!(present_wait_ns(Duration::ZERO), 0);
        assert_eq!(present_wait_ns(Duration::from_nanos(1)), 1);
        assert_eq!(present_wait_ns(Duration::from_millis(16)), 16_000_000);
        assert_eq!(present_wait_ns(Duration::from_secs(1)), 1_000_000_000);

        // The last `Duration` that still fits, and the first that does not.
        let exact = Duration::from_nanos(u64::MAX);
        assert_eq!(present_wait_ns(exact), u64::MAX);
        assert_eq!(
            present_wait_ns(exact + Duration::from_nanos(1)),
            u64::MAX,
            "past the ceiling means 'no timeout', never a wrap to nearly none"
        );
        assert_eq!(present_wait_ns(Duration::MAX), u64::MAX);
    }

    /// Queue handles are synthesised, not pooled — so the mapping must be a
    /// bijection, or `Device::queue(Compute)` would submit to graphics.
    #[test]
    fn queue_handles_are_distinct_per_kind_and_round_trip() {
        let kinds = [QueueKind::Graphics, QueueKind::Compute, QueueKind::Transfer];
        let tag = owner_tag(1);
        let handles: Vec<QueueHandle> = kinds
            .iter()
            .copied()
            .map(|kind| queue_handle(tag, kind))
            .collect();
        for (index, handle) in handles.iter().enumerate() {
            assert_eq!((handle.index() & POOL_INDEX_MASK) as usize, index);
            assert_eq!(handle_tag(*handle), tag);
        }
        let mut bits: Vec<u64> = handles.iter().map(|handle| handle.to_bits()).collect();
        bits.sort_unstable();
        bits.dedup();
        assert_eq!(bits.len(), kinds.len(), "no two kinds may collide");
        assert_eq!(queue_index(QueueKind::Graphics), 0);
    }

    /// Two devices issue *different* handles for the same pool slot, which is
    /// the whole point: without it `entry.owner() != owner` was unreachable,
    /// `HalError::ForeignObject` was unproducible, and device A silently
    /// accepted device B's handle the moment their pools stepped in time.
    #[test]
    fn a_handle_names_the_device_that_issued_it() {
        let mut pool: Pool<u8> = Pool::new();
        let slot: Handle<u8> = pool.insert(0);

        let tags: Vec<u32> = (1..=4).map(owner_tag).collect();
        assert!(tags.iter().all(|tag| *tag != 0), "tag 0 means 'nobody'");
        assert_eq!(
            tags.iter().collect::<std::collections::HashSet<_>>().len(),
            tags.len(),
            "consecutive devices must not share a tag"
        );

        // Every stamped handle round-trips to the same pool slot, and reports
        // the device that stamped it.
        for tag in tags {
            let stamped: Handle<u8> = Handle::from_bits(
                (u64::from(slot.generation()) << 32)
                    | u64::from(slot.index() | (tag << OWNER_TAG_SHIFT)),
            )
            .expect("generation is non-zero");
            assert_eq!(handle_tag(stamped), tag);
            assert_eq!(untag::<u8, u8>(stamped), slot);
        }
    }

    /// A handle nobody stamped resolves nowhere, rather than aliasing slot 0.
    #[test]
    fn an_unstamped_handle_belongs_to_no_device() {
        let handle: Handle<u8> = Handle::from_bits((1u64 << 32) | 7).expect("non-zero generation");
        assert_eq!(handle_tag(handle), 0);
    }

    /// The refusal must name the backend and the capability, because a caller
    /// hitting it needs to know whether to branch on a tier or to file a bug.
    #[test]
    fn unimplemented_paths_name_the_slice_that_lands_them() {
        let error = not_yet("this device has no timestamp queries");
        let text = error.to_string();
        assert!(text.contains("vulkan"), "{text}");
        assert!(text.contains("timestamp"), "{text}");
    }
}
