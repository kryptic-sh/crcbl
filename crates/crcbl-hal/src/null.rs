//! `NullBackend` — a complete, recording implementation of the seam that talks
//! to no GPU.
//!
//! It exists for three jobs, in increasing order of usefulness:
//!
//! 1. **Prove the seam compiles and leaks nothing.** If a trait method could
//!    not be implemented without naming a backend type, this module would not
//!    build. The foundations stage named exactly this as its deliverable
//!    check (`docs/backends.md`).
//! 2. **Be the substrate for the graph-compile suite.** `docs/process.md`
//!    assigns `crcbl-hal`/`crcbl-vk`/`crcbl-webgpu` a "graph-compile unit suite on
//!    NullBackend"; the render graph that lands at P1 compiles its pass list
//!    against this backend in CI, with no GPU and no window.
//! 3. **Answer questions about a frame.** Every call is recorded, so a test can
//!    assert which passes ran in which order, which barriers separated them,
//!    and that nothing leaked. See [`Recorder`].
//!
//! # It can also be slow on purpose
//!
//! Two things the seam defers — readback and device creation — are instant
//! here, which would leave every caller's *poll loop* untested. [`Recorder`]
//! therefore takes a latency for each:
//! [`set_readback_latency`](Recorder::set_readback_latency) and
//! [`set_device_latency`](Recorder::set_device_latency) make N polls report
//! `Pending` before completing, which is what a browser's `mapAsync` and
//! `requestDevice` promises do and what no amount of native hardware will
//! reproduce.
//!
//! # And it can fail on purpose
//!
//! For the same reason, one step further: this backend never fails on its own,
//! so a caller's *error* paths would never run either.
//! [`report_device_error`](Recorder::report_device_error) queues an out-of-band
//! failure, [`fail_next_reconfigures`](Recorder::fail_next_reconfigures) refuses
//! a swapchain rebuild, [`fail_next_submit`](Recorder::fail_next_submit)
//! refuses a batch, [`fail_create_after`](Recorder::fail_create_after)
//! fails one object creation part way through a constructor,
//! [`fail_next_device_request`](Recorder::fail_next_device_request) rejects a
//! device request after accepting it,
//! [`report_swapchain_out_of_date`](Recorder::report_swapchain_out_of_date)
//! resizes the window out from under the frame loop,
//! [`report_suboptimal_acquires`](Recorder::report_suboptimal_acquires) hands
//! out a frame the surface has outgrown but will still take,
//! [`report_present_wait_timeouts`](Recorder::report_present_wait_timeouts)
//! leaves a pacing wait unanswered until its deadline passes — on a device that
//! claims [`Features::PRESENT_FEEDBACK`], which is what
//! [`NullInstance::with_present_feedback`] is for — and
//! [`lose_device`](Recorder::lose_device) kills the device for good. The
//! swapchain ones and the loss exist because the conditions they model — a
//! resize, a stale extent, a stalled compositor and a TDR — are otherwise
//! reachable only on a real driver at a moment nobody can schedule.
//!
//! # Always compiled
//!
//! Not behind a feature. See the crate docs for the argument — briefly: other
//! crates' *tests* depend on it, so a feature gate would have to be turned on
//! from their dev-dependencies, and feature unification would then make
//! `cargo test -p x` and `cargo build -p x` disagree.
//!
//! # It validates
//!
//! The backend checks pass nesting, that commands appear in the right scope, and
//! that every handle a command names is still alive. Violations are *recorded*,
//! not panicked on, so a failing test reports the whole frame's problems at once.
//! See [`ValidationError`] and [`Recorder::assert_valid`].
//!
//! # Two presets
//!
//! [`NullInstance::gpu_driven`] reports a full desktop device holding
//! [`Features::GPU_DRIVEN`] and most of what sits beside it;
//! [`NullInstance::portable`] reports the WebGPU-shaped floor — no bindless, no
//! `draw_indirect_count`, no buffer device address, no push constants, no
//! timeline semaphores, and an implicit swapchain acquire. They are two points
//! in the capability space rather than two tiers, and running the same renderer
//! code against both is how degradation gets tested before `crcbl-webgpu` runs
//! in a browser.
//!
//! ```
//! use crcbl_hal::null::{NullInstance, Recorder};
//! use crcbl_hal::{BindingModel, GeometryPath, Instance};
//!
//! let recorder = Recorder::new();
//! let instance: Box<dyn Instance> =
//!     Box::new(NullInstance::portable().with_recorder(recorder.clone()));
//!
//! let adapter = instance.adapters()[0].clone();
//! let caps = instance.adapter_caps(adapter.id)?;
//! assert_eq!(caps.binding_model(), BindingModel::ArrayPages);
//! assert_eq!(caps.geometry_path(), GeometryPath::IndirectPerBatch);
//! assert_eq!(recorder.total_live_objects(), 0);
//! # Ok::<(), crcbl_hal::HalError>(())
//! ```

mod device;
mod encoder;
mod instance;
mod record;

pub use instance::NullInstance;
pub use record::{
    Command,
    Event,
    ObjectKind,
    PipelineRecord,
    Recorder,
    StageRecord,
    ValidationError,
};

use record::Detail;

use core::ops::Range;
use core::time::Duration;

use crcbl_core::{
    Handle,
    SurfaceTarget,
};

use crate::indirect::{
    IndirectPlan,
    plan_count_structures,
    plan_mesh_indirect,
    plan_structures,
    structure_bytes,
};
use crate::{
    AcquiredFrame,
    AdapterId,
    AdapterInfo,
    BackendKind,
    Barriers,
    BindGroupDesc,
    BindGroupEntry,
    BindGroupHandle,
    BindGroupLayoutDesc,
    BindGroupLayoutEntry,
    BindGroupLayoutHandle,
    BindingKind,
    BufferCopy,
    BufferDesc,
    BufferHandle,
    BufferImageCopy,
    Capability,
    CommandBufferHandle,
    CommandEncoder,
    CommandEncoderDesc,
    CompositeAlpha,
    ComputePassDesc,
    ComputePipelineDesc,
    ComputePipelineHandle,
    Device,
    DeviceCaps,
    DeviceDesc,
    DeviceRequestState,
    DeviceType,
    DisplayTiming,
    DrawIndirect,
    DrawIndirectCount,
    Features,
    Format,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
    HalError,
    ImageCopy,
    ImageDesc,
    ImageHandle,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewHandle,
    IndexFormat,
    Instance,
    Limits,
    MemoryLocation,
    MeshPipelineDesc,
    PassTimestampWrites,
    PendingDevice,
    PipelineLayoutDesc,
    PipelineLayoutHandle,
    PresentInfo,
    PresentMode,
    QueryKind,
    QuerySetDesc,
    QuerySetHandle,
    QueueHandle,
    QueueKind,
    ReadbackDesc,
    ReadbackHandle,
    ReadbackState,
    Rect2d,
    RenderPassDesc,
    SamplerDesc,
    SamplerHandle,
    SemaphoreDesc,
    SemaphoreHandle,
    SemaphoreKind,
    SemaphoreWait,
    ShaderModuleDesc,
    ShaderModuleHandle,
    ShaderSources,
    ShaderStages,
    SubmitInfo,
    Support,
    SurfaceCaps,
    SurfaceError,
    SurfaceHandle,
    SwapchainDesc,
    SwapchainHandle,
    Viewport,
};

/// Formats a null surface reports, and therefore the only ones a swapchain on
/// one may be configured with. `SwapchainDesc::format` says it must be one of
/// [`SurfaceCaps::formats`], so the two lists are one constant rather than two
/// that drift.
const SURFACE_FORMATS: &[Format] = &[Format::Bgra8UnormSrgb, Format::Bgra8Unorm];

/// Composite-alpha modes a null surface reports unless a test has given its
/// adapter others ([`Recorder::offer_composite_alpha_on`]). Nothing composites
/// a null surface, so it offers what an offscreen ring on every other backend
/// offers.
const SURFACE_COMPOSITE_ALPHA: &[CompositeAlpha] = &[CompositeAlpha::Opaque];

/// Fewest images a null swapchain ring holds — [`SurfaceCaps::min_image_count`].
const RING_MIN_IMAGES: u32 = 2;
/// Most images a null swapchain ring holds — [`SurfaceCaps::max_image_count`].
const RING_MAX_IMAGES: u32 = 3;

/// Low bits of a synthesised queue handle that name the queue kind. The rest
/// carry the owning device's tag — see [`queue_handle`].
const QUEUE_KIND_BITS: u32 = 8;

/// The owning device's identity, squeezed into a queue handle's index field.
///
/// Queue handles are not pooled, so nothing else can record who issued one. 24
/// bits is more device identity than a process will ever use and leaves the low
/// byte for the kind.
fn queue_tag(device_id: u64) -> u32 {
    (device_id % (1 << 24)) as u32
}

/// Deterministic queue handles.
///
/// Queues are not pooled objects — they exist for the device's lifetime and
/// carry no state — so their handles are synthesised rather than allocated.
/// They still carry the **issuing device's tag**, because obligation 3 applies
/// to every handle and a queue handle from another device would otherwise be
/// indistinguishable from this device's own.
fn queue_handle(device_id: u64, index: u32) -> QueueHandle {
    let raw = (queue_tag(device_id) << QUEUE_KIND_BITS) | index;
    Handle::from_bits((1u64 << 32) | u64::from(raw)).expect("generation 1 is non-zero")
}

/// The queue-kind index behind a handle *this* device issued, or `None` if the
/// handle came from somewhere else.
fn queue_index_of(device_id: u64, queue: QueueHandle) -> Option<u32> {
    let raw = queue.index();
    (queue.generation() == 1 && (raw >> QUEUE_KIND_BITS) == queue_tag(device_id))
        .then_some(raw & ((1 << QUEUE_KIND_BITS) - 1))
}

/// A no-op, recording [`Device`].
///
/// Reached through `dyn Device` from [`Instance::request_device`] — and from
/// `Instance::create_device`, which wraps it and does not exist on `wasm32`;
/// there is no reason for a test to name this type.
#[derive(Debug)]
struct NullDevice {
    recorder: Recorder,
    /// The adapter this device was opened on, whose surface offer its
    /// swapchains are held to.
    adapter: AdapterId,
    /// Id of the instance that created this device. Surfaces are checked
    /// against this, so any device from that instance may use them.
    instance_id: u64,
    /// Id stamped into every object this device creates.
    device_id: u64,
    caps: DeviceCaps,
    /// Everything the adapter can do, which may exceed what this device
    /// enabled. Used to decide which queues exist.
    adapter_features: Features,
    implicit_acquire: bool,
    geometry_preference: Option<crate::GeometryPath>,
}

/// The refusal both signalling paths share: a timeline only moves forwards.
///
/// One wording for [`Device::signal_semaphore`] and [`Device::submit`], because
/// the rule is the semaphore's rather than either call's — a caller that learns
/// it from the host signal meets the same rule the moment a submission carries
/// one, and two spellings of it would read as two different rules.
fn timeline_goes_backwards(value: u64, held: u64) -> HalError {
    HalError::InvalidDescriptor(format!(
        "a timeline semaphore signalled with {value} already holds {held}; a timeline only moves \
         forwards and a waiter on the higher value would never wake"
    ))
}

/// The index a queue kind occupies in a synthesised handle.
const fn queue_kind_index(kind: QueueKind) -> u32 {
    match kind {
        QueueKind::Graphics => 0,
        QueueKind::Compute => 1,
        QueueKind::Transfer => 2,
    }
}

/// Which pass, if any, is currently open on an encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Outside,
    Render,
    Compute,
}

/// A no-op, recording [`CommandEncoder`].
#[derive(Debug)]
struct NullEncoder {
    recorder: Recorder,
    /// Which encoder this is, against the device's newest in the recorder.
    serial: u64,
    /// Whether a later encoder on this device has already been reported, so
    /// an overtaken encoder is one [`ValidationError::InterleavedEncoder`]
    /// rather than one per command.
    overtaken: bool,
    /// Owner id every handle a recorded command names must match.
    device_id: u64,
    /// This device's [`Limits`], copied at creation.
    ///
    /// The seam's two `min_*_buffer_offset_alignment` fields are the only thing
    /// read out of it, and they are what
    /// [`crate::check_dynamic_offsets`] measures a bind's offsets against — a
    /// rule that arrives at `bind_group` rather than at bind-group creation, so
    /// the device that knows the numbers is not in the room by then. Copied
    /// rather than reached through the recorder because [`Limits`] is `Copy`
    /// and an encoder outlives no device it was made by.
    limits: Limits,
    label: Option<String>,
    commands: Vec<Command>,
    scope: Scope,
    /// The first hard failure, reported by [`CommandEncoder::finish`]. Distinct
    /// from a [`ValidationError`], which is recorded and carried past.
    failed: Option<HalError>,
}

#[cfg(test)]
mod tests;
