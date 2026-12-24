//! [`Dx12CommandEncoder`] — an `ID3D12GraphicsCommandList`, the allocator
//! behind it, and the render pass that clears the first pixel.
//!
//! # What records, and what fails the encoder
//!
//! Barriers, buffer↔buffer, buffer↔image and image↔image copies, render passes
//! with a real `ClearRenderTargetView`/`ClearDepthStencilView` and a real
//! `ResolveSubresource` behind a resolve attachment, viewport,
//! scissor and stencil reference — plus pipelines, bind groups, index buffers,
//! every draw the seam has (direct, indexed, indirect and indirect-count),
//! dispatches both direct and indirect, and the query verbs — a timestamp
//! written with `EndQuery` and a range resolved into a buffer with
//! `ResolveQueryData`. [`finish`](CommandEncoder::finish) closes the list and
//! hands back a pooled [`CommandBufferHandle`] the device can submit.
//!
//! A buffer clear is here too, and D3D12 has no `vkCmdFillBuffer` to record
//! it with: the seam's [`clear_buffer`](CommandEncoder::clear_buffer) writes
//! zero, so it is a `CopyBufferRegion` out of the device's zeroed resource. See
//! the method for the whole argument.
//!
//! What this backend will not do — a mesh dispatch on a
//! runtime whose command list is not an `ID3D12GraphicsCommandList6` —
//! **fails the encoder** rather than
//! recording nothing, so `finish` returns the refusal instead of a command
//! buffer that submits and draws nothing. That is `crcbl-mtl`'s rule in its
//! command slice, and it is the failure
//! [`Device::take_error`](crcbl_hal::Device::take_error) exists to catch on
//! WebGPU.
//!
//! The indirect path's arithmetic — offsets, strides, spans and the
//! index-buffer view's size — lives in [`crate::draw`], which holds no `windows`
//! type and is therefore the one part of it a non-Windows host can test. Which
//! subresources a resolve attachment names lives in [`crate::resolve`] for the
//! same reason. The
//! query path's arithmetic lives in [`crate::query`] for the same reason, and it
//! carries the one bound D3D12 will not report: `ResolveQueryData` writes the
//! width its query type defines and takes no stride, so a destination sized at
//! the seam's one `u64` per query is a buffer overrun on a statistics set.
//!
//! # Failures are recorded and reported at `finish`
//!
//! Every recording method returns `()`, so an unresolvable handle or a region
//! D3D12 cannot express has nowhere to go until `finish`. The first failure is
//! kept in [`Dx12CommandEncoder::failed`] and every later command is dropped,
//! exactly as `crcbl-vk` and `crcbl-mtl` do: a command buffer that submits with
//! commands silently missing is far worse than one that refuses to be built.
//!
//! The command list is taken at construction rather than at `finish`, so a
//! queue handle from another device is a failure recorded in
//! [`Device::create_command_encoder`](crcbl_hal::Device::create_command_encoder)
//! — which returns a bare `Box` and has no way to refuse — and reported at the
//! first call that can carry one.
//!
//! # The encoder holds a reference to everything it records against
//!
//! **A D3D12 command list retains nothing.** So every resource a recorded
//! command names is cloned into [`Dx12CommandEncoder::retained`], moves into the
//! command buffer, and is parked on [`crate::retire`]'s queue for the length of
//! each submission. That is what makes `destroy_buffer` mean "this handle is
//! dead now" without freeing memory the GPU is still reading; see the module
//! docs there for why `crcbl-vk` needs a more elaborate scheme for the same
//! guarantee and Metal needs none.
//!
//! # A render pass, not a blit clear
//!
//! The deliverable of this slice is a *cleared pixel read back*, and the cheap
//! way to fake it would be a copy that fills a texture from a host buffer. A
//! pass opened and immediately closed is the real thing: `OMSetRenderTargets`
//! binds the attachments, `ClearRenderTargetView` clears them, and the output
//! merger is the stage that wrote the bytes.
//!
//! **A clear here honours [`RenderPassDesc::render_area`], which is Vulkan's
//! semantic and not Metal's.** D3D12's clears take a rectangle list, so the
//! area is passed through; `crcbl-mtl` documents the opposite divergence,
//! because a Metal `loadAction` clears the whole attachment.
//!
//! # Store ops are honoured as [`StoreOp::Store`](crcbl_hal::StoreOp::Store), always
//!
//! `OMSetRenderTargets` has no store op — the render-pass API that does is
//! `ID3D12GraphicsCommandList4::BeginRenderPass`, and reaching for it means
//! requiring that interface and handling its absence. So
//! [`StoreOp::Discard`](crcbl_hal::StoreOp::Discard) writes the attachment out
//! like every other. Storing when the caller said it did not need to is slower
//! and never wrong, which is the direction a slice with no frame loop should
//! err in; `docs/backlog/gpu-d3d12-backend-gaps.md` carries it.

use core::mem::ManuallyDrop;
use core::ops::Range;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crcbl_hal::{
    BackendKind, Barriers, BindGroupHandle, BufferCopy, BufferHandle, BufferImageCopy,
    CommandBufferHandle, CommandEncoder, CommandEncoderDesc, ComputePassDesc,
    ComputePipelineHandle, DrawIndirect, DrawIndirectCount, Extent3d, Format,
    GraphicsPipelineHandle, HalError, ImageAspect, ImageCopy, ImageHandle, ImageSubresourceLayers,
    ImageType, IndexFormat, LoadOp, MemoryLocation, Offset3d, PassStatisticsWrites,
    PassTimestampWrites, PipelineLayoutHandle, QuerySetHandle, QueueTransfer, Rect2d,
    RenderPassDesc, ShaderStages, Viewport,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BOX, D3D12_CLEAR_FLAG_DEPTH, D3D12_CLEAR_FLAG_STENCIL, D3D12_CLEAR_FLAGS,
    D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_INDEX_BUFFER_VIEW, D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    D3D12_QUERY_TYPE, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0,
    D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_BARRIER_FLAG_NONE,
    D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_BARRIER_TYPE_UAV,
    D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_DEST,
    D3D12_RESOURCE_STATE_RESOLVE_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    D3D12_RESOURCE_STATES, D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_RESOURCE_UAV_BARRIER,
    D3D12_ROOT_PARAMETER_TYPE_CBV, D3D12_ROOT_PARAMETER_TYPE_SRV, D3D12_SUBRESOURCE_FOOTPRINT,
    D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
    D3D12_TEXTURE_DATA_PITCH_ALIGNMENT, D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, D3D12_VIEWPORT,
    ID3D12CommandAllocator, ID3D12CommandSignature, ID3D12GraphicsCommandList,
    ID3D12GraphicsCommandList6, ID3D12QueryHeap, ID3D12Resource, ID3D12RootSignature,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface;

use crate::conv;
use crate::device::{
    AttachmentRef, BoundCompute, BoundPipeline, BoundRoot, BufferRef, CommandBufferEntry,
    DeviceInner, ImageRef, QuerySetRef, ZERO_SOURCE_BYTES,
};
use crate::draw::{IndirectKind, check_count, plan_index_binding, plan_indirect};
use crate::query::QueryLayout;
use crate::{query, resolve};

/// A batch of resource-state transitions, and the references they borrowed.
///
/// # This type exists because the binding hands over a refcount and never takes
/// it back
///
/// `D3D12_RESOURCE_TRANSITION_BARRIER::pResource` is a
/// `ManuallyDrop<Option<ID3D12Resource>>`, so a barrier built with a cloned
/// interface owns a reference that nothing will release. Making this the *only*
/// way one is built, and releasing in `Drop`, is what turns "remember to
/// release each barrier's resource" from a rule into something the type
/// enforces — including on the path where a later barrier fails to resolve and
/// the batch is abandoned half-built.
///
/// `TRANSITION` barriers and per-resource `UAV` barriers live here, and `Drop`
/// reads each entry's `Type` to name the union member holding its reference.
/// The global barrier [`Barriers::global`] asks for is a `UAV` barrier with a
/// null resource, built inline where there is no reference to release.
struct Transitions(Vec<D3D12_RESOURCE_BARRIER>);

impl Transitions {
    const fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds one transition, taking a reference to `resource` for the call.
    fn push(
        &mut self,
        resource: &ID3D12Resource,
        subresource: u32,
        before: D3D12_RESOURCE_STATES,
        after: D3D12_RESOURCE_STATES,
    ) {
        self.0.push(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            // `BEGIN_ONLY`/`END_ONLY` split a transition across a gap the driver
            // may overlap work in. Nothing here has a gap to split.
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: ManuallyDrop::new(Some(resource.clone())),
                    Subresource: subresource,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        });
    }

    /// Adds one `UAV` barrier on `resource`, taking a reference to it for the
    /// call: every unordered access to it recorded before the barrier finishes
    /// before any recorded after it starts.
    ///
    /// **This is the barrier a storage-to-storage transition needs, and a
    /// `TRANSITION` cannot be it.** The seam's `ShaderWrite` and
    /// `ShaderReadWrite` are both `UNORDERED_ACCESS`, so a graph's barrier
    /// between two passes writing one storage resource collapses to a
    /// transition whose two states are equal — which the debug layer rejects
    /// and which orders nothing. D3D12 does not order unordered accesses
    /// across dispatches or draws on its own: WARP runs them one after another
    /// and hides the gap, while a hardware queue overlaps them and the second
    /// pass reads what the first has not finished writing.
    fn push_uav(&mut self, resource: &ID3D12Resource) {
        self.0.push(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                    pResource: ManuallyDrop::new(Some(resource.clone())),
                }),
            },
        });
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn as_slice(&self) -> &[D3D12_RESOURCE_BARRIER] {
        &self.0
    }
}

impl Drop for Transitions {
    fn drop(&mut self) {
        for barrier in &mut self.0 {
            if barrier.Type == D3D12_RESOURCE_BARRIER_TYPE_UAV {
                // SAFETY: `push_uav` is the only constructor of a `UAV` entry
                // and always writes the `UAV` member, so that is the live one.
                let uav = unsafe { &mut barrier.Anonymous.UAV };
                // SAFETY: `pResource` holds the reference `push_uav` cloned, and
                // this is its matching release. The entry is not read again.
                unsafe { ManuallyDrop::drop(&mut uav.pResource) };
                continue;
            }
            // SAFETY: `push` above is the only constructor of every other entry
            // and always writes the `Transition` member, so that is the live
            // one here. Reading the union field is the whole of what needs the
            // block; the deref through `ManuallyDrop` below is ordinary safe
            // code.
            let transition = unsafe { &mut barrier.Anonymous.Transition };
            // SAFETY: `pResource` is the `ManuallyDrop<Option<ID3D12Resource>>`
            // holding the reference `push` cloned, and this is its matching
            // release. The entry is not read again: the loop visits each once
            // and the `Vec` is dropped immediately afterwards.
            unsafe { ManuallyDrop::drop(&mut transition.pResource) };
        }
    }
}

/// One colour attachment's MSAA resolve, held from `begin_render_pass` until
/// the pass ends.
///
/// The pass is where the seam says a resolve is asked for and the only place the
/// two views are named; the calls belong after the pass's own commands, so what
/// [`begin_render_pass`](CommandEncoder::begin_render_pass) can do is resolve
/// the handles, refuse a pairing D3D12 has no call for, and put the rest here.
///
/// Both resources are also in [`Dx12CommandEncoder::retained`], which is what
/// keeps them alive for the submission; these are the references the calls
/// themselves name.
#[derive(Debug)]
struct PendingResolve {
    /// The multisampled attachment, read from.
    source: ID3D12Resource,
    /// The single-sampled resolve target, written to.
    target: ID3D12Resource,
    /// The format both resources carry — [`crate::resolve`] refuses a pair that
    /// does not agree on one, so there is a single answer to give here.
    format: DXGI_FORMAT,
    /// Source and destination subresource index, one pair per array layer.
    subresources: Vec<(u32, u32)>,
}

/// One `CopyTextureRegion` a buffer↔image copy expands into.
///
/// A copy of several array layers is several calls, because a D3D12 texture
/// copy names exactly one subresource — which is also why the buffer offset is
/// per region rather than taken from the descriptor once.
///
/// The box is **not** stored, because the two directions need it in two
/// different coordinate spaces: copying out of an image, it names the region of
/// the image's subresource; copying into one, it names the region of the
/// *footprint*, which is where a `buffer_row_length` wider than the copy puts
/// the padding. Storing one box and using it for both is how a padded upload
/// writes the wrong texels.
#[derive(Clone, Copy, Debug)]
struct CopyRegion {
    /// Subresource index in the image: mip, array layer, and the plane the
    /// copy's aspect names.
    subresource: u32,
    /// Where in the buffer this layer's rows sit, and how they are laid out.
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    /// Where in the image's subresource the region sits, in texels.
    image_offset: (u32, u32, u32),
    /// The region's size, in texels.
    size: (u32, u32, u32),
}

/// The D3D12 command list implementation of [`CommandEncoder`].
pub(crate) struct Dx12CommandEncoder {
    device: Arc<DeviceInner>,
    /// The allocator the list records into. One per encoder: an allocator's
    /// memory cannot be reset while any list recorded from it is in flight, so
    /// sharing one across encoders needs the reset schedule a frame loop has and
    /// this slice does not.
    allocator: Option<ID3D12CommandAllocator>,
    /// `None` only when construction failed, in which case `failed` says why.
    list: Option<ID3D12GraphicsCommandList>,
    /// Every resource a recorded command names. See the module docs.
    retained: Vec<ID3D12Resource>,
    /// The interface address of every entry in [`retained`](Self::retained),
    /// so [`retain`](Self::retain)'s duplicate check is one lookup rather than
    /// a scan of the whole list. An address cannot be reused while it is here:
    /// the reference beside it in `retained` keeps the object alive.
    retained_addresses: HashSet<usize>,
    /// For each bind group this encoder has bound, how many of the group's own
    /// retained references it has already taken — a prefix of that list, which
    /// only grows. [`bind_group`](CommandEncoder::bind_group) passes it to the
    /// device, so a group bound again hands back only what an
    /// `update_bind_group` added since rather than its whole list once per
    /// bind.
    bound_groups: HashMap<BindGroupHandle, usize>,
    /// How many references [`DeviceInner::bind_group`] has handed this encoder
    /// in total, for the test that pins a group bound repeatedly being retained
    /// once.
    #[cfg(test)]
    group_references: usize,
    /// Every query heap a recorded command names, held for the same reason and
    /// separately because `ID3D12QueryHeap` is not an `ID3D12Resource`.
    query_heaps: Vec<ID3D12QueryHeap>,
    /// The first failure. Every later command is dropped and `finish` returns
    /// this.
    failed: Option<HalError>,
    /// The graphics pipeline currently bound, if any.
    ///
    /// Held so `draw` can refuse when nothing is bound. Not read for its
    /// contents: the pipeline's own state was replayed onto the command list at
    /// bind time, which is where D3D12 keeps it.
    pipeline: Option<BoundPipeline>,
    /// The compute pipeline currently bound, if any. Held for the reason
    /// [`pipeline`](Self::pipeline) is, and separately from it because a
    /// `DIRECT` command list carries both bind points at once.
    compute: Option<BoundCompute>,
    /// Whether an index-buffer view has been set on this list.
    ///
    /// Held so an indexed draw can refuse when none has, for the reason
    /// [`pipeline`](Self::pipeline) is held. Not cleared at a pass boundary:
    /// `IASetIndexBuffer` is command-list state, so the binding genuinely
    /// survives one — which is Vulkan's rule and the seam's.
    index_buffer: bool,
    in_render_pass: bool,
    in_compute_pass: bool,
    /// The resolves the open render pass asked for, emptied by
    /// [`end_render_pass`](CommandEncoder::end_render_pass) as it records them.
    /// See [`PendingResolve`].
    resolves: Vec<PendingResolve>,
    /// The heap, query type and index the open pass's closing timestamp goes
    /// into, from [`PassTimestampWrites::end_of_pass`]. D3D12 takes a timestamp
    /// anywhere — `EndQuery` with no `BeginQuery` — so the seam's two pass
    /// boundaries are two ordinary calls, and this carries the second one from
    /// the pass's opening to its close.
    pass_end_timestamp: Option<(ID3D12QueryHeap, D3D12_QUERY_TYPE, u32)>,
    /// The heap, query type and index of the open pass's statistics query,
    /// from [`PassStatisticsWrites`]: begun as the pass opens and ended as it
    /// closes. D3D12 counts every draw and dispatch in between in the one
    /// query, mesh draws included, so a pass needs no more than this.
    pass_statistics: Option<(ID3D12QueryHeap, D3D12_QUERY_TYPE, u32)>,
    /// Every statistics query counted into, for the command buffer to carry;
    /// see [`CountedQuery`].
    counted: Vec<CountedQuery>,
    /// Whether a draw through an amplification stage has been recorded on
    /// this list, after which some drivers count nothing; see
    /// [`CountedQuery`].
    task_drawn: bool,
    /// Every query this encoder wrote, by set, for
    /// [`finish`](CommandEncoder::finish) to resolve into each set's own
    /// readback buffer. See [`WrittenQueries`].
    written_queries: Vec<WrittenQueries>,
    /// Debug-event nesting, so an unbalanced
    /// [`end_debug_label`](CommandEncoder::end_debug_label) is dropped rather
    /// than closing an event nobody opened, and so `finish` can close what is
    /// still open. `crcbl-vk` keeps the same count for the same reasons.
    label_depth: u32,
    /// Whether the open render pass opened an event of its own, so its close
    /// pops that one rather than a caller's enclosing label. See `crcbl-vk`'s
    /// field of the same name for the defect that shape prevents.
    render_pass_label: bool,
    /// The same, for the open compute pass.
    compute_pass_label: bool,
}

/// The queries one encoder wrote into one set, and where they are resolved to.
///
/// # Why an encoder resolves timestamps nobody asked it to
///
/// **D3D12 has no CPU-side read of a query heap** — see
/// `crate::device::QuerySetEntry` — so [`Device::query_results`] reads each
/// set through a readback buffer the set owns. That buffer used to be filled
/// by a resolve `query_results` recorded, submitted and waited for itself, and
/// on this backend's one in-order queue that wait covered everything
/// submitted before it: a profiler reading a frame that retired long ago still
/// drained the frame just submitted, on every read.
///
/// So the resolve moves here, to the end of the command list that wrote the
/// queries: [`finish`](CommandEncoder::finish) records one `ResolveQueryData`
/// per contiguous run of written queries into the set's buffer, at the offset
/// the query has there. The results reach that buffer when the list that
/// produced them completes, and `query_results` waits for exactly that
/// submission and nothing after it — which is what `crcbl-vk`'s
/// `vkGetQueryPoolResults` read already did.
///
/// Only queries this encoder *wrote* are resolved: a query never ended since
/// its heap was created has no value to resolve. The set's buffer keeps
/// whatever an earlier list resolved for the others, which is what the heap
/// itself still holds for them — D3D12 has no query reset.
///
/// [`Device::query_results`]: crcbl_hal::Device::query_results
struct WrittenQueries {
    heap: ID3D12QueryHeap,
    query_type: D3D12_QUERY_TYPE,
    layout: QueryLayout,
    /// The set's readback buffer, also held in [`Dx12CommandEncoder::retained`]
    /// because the resolve names it.
    resolve: ID3D12Resource,
    /// Every query written, in recording order, repeats included.
    queries: Vec<u32>,
}

/// A statistics query a recorded pass counted into, carried by the command
/// buffer to the set at submission, and whether the count is void.
///
/// # Why a count can be void
///
/// **AMD's D3D12 driver counts nothing after a draw through an amplification
/// stage, for the rest of the command list.** Every statistics query begun
/// after such a draw resolves as all zeros — the RX 7900 XTX on 25.10.36 and
/// the Raphael iGPU on 25.10.42, measured 2026-10-28 by
/// `a_pass_counted_after_a_mesh_draw_in_the_same_list`, direct and indirect
/// alike — while a mesh draw without one leaves counting alone and WARP
/// counts everything. A zero is "no work", which
/// [`PipelineStatistics`](crcbl_hal::PipelineStatistics) promises never to say
/// for a stage it cannot speak for, so such a count is marked void and read as
/// every stage `None`. The pass that holds the draw is counted correctly.
#[derive(Clone, Debug)]
pub(crate) struct CountedQuery {
    pub(crate) heap: ID3D12QueryHeap,
    pub(crate) query: u32,
    pub(crate) void: bool,
}

/// `WINPIX_EVENT_UNICODE_VERSION` — the `Metadata` value that says an event's
/// payload is a NUL-terminated UTF-16 string.
///
/// This is the encoding PIX defined before `WinPixEventRuntime` existed, and
/// the one PIX and RenderDoc both still decode from a bare
/// `ID3D12GraphicsCommandList::BeginEvent`, so no library is needed to emit a
/// named region.
const PIX_EVENT_UNICODE_VERSION: u32 = 0;

/// The most UTF-16 code units of a label an event carries, NUL excluded.
///
/// A capture tool shows a region's name on one line, so nothing is lost by
/// the cap; what it buys is that the payload's byte length always fits the
/// `u32` `BeginEvent` takes, by construction rather than by a check at every
/// call.
const PIX_EVENT_MAX_UNITS: usize = 1 << 16;

/// `label` as the payload [`PIX_EVENT_UNICODE_VERSION`] describes: UTF-16 with
/// a terminating NUL, cut at [`PIX_EVENT_MAX_UNITS`].
fn pix_event_payload(label: &str) -> Vec<u16> {
    label
        .encode_utf16()
        .take(PIX_EVENT_MAX_UNITS)
        .chain(core::iter::once(0))
        .collect()
}

/// The byte length `BeginEvent` and `SetMarker` are told a payload has.
fn pix_payload_bytes(payload: &[u16]) -> u32 {
    u32::try_from(core::mem::size_of_val(payload))
        .expect("PIX_EVENT_MAX_UNITS keeps every payload's byte length inside a u32")
}

impl core::fmt::Debug for Dx12CommandEncoder {
    /// The interfaces underneath print as raw pointers and say nothing a reader
    /// wants; what a reader wants is whether this encoder can still produce a
    /// command buffer.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Dx12CommandEncoder")
            .field("failed", &self.failed.is_some())
            .field("in_render_pass", &self.in_render_pass)
            .field("retained", &self.retained.len())
            .finish_non_exhaustive()
    }
}

impl Dx12CommandEncoder {
    /// Opens an allocator and a command list, or records why it could not.
    ///
    /// `CreateCommandList` hands back a list already in the *recording* state,
    /// which is why nothing here has to open it.
    pub(crate) fn new(device: Arc<DeviceInner>, desc: &CommandEncoderDesc<'_>) -> Self {
        let mut encoder = Self {
            device,
            allocator: None,
            list: None,
            retained: Vec::new(),
            retained_addresses: HashSet::new(),
            bound_groups: HashMap::new(),
            #[cfg(test)]
            group_references: 0,
            query_heaps: Vec::new(),
            failed: None,
            pipeline: None,
            compute: None,
            index_buffer: false,
            in_render_pass: false,
            in_compute_pass: false,
            resolves: Vec::new(),
            pass_end_timestamp: None,
            pass_statistics: None,
            counted: Vec::new(),
            task_drawn: false,
            written_queries: Vec::new(),
            label_depth: 0,
            render_pass_label: false,
            compute_pass_label: false,
        };
        // The queue check comes first and is the one failure here that is a
        // caller bug rather than a driver refusal — a queue from another device
        // is `ForeignObject`, and building the list first would hide it behind
        // whatever the driver said.
        if let Err(error) = encoder.device.check_queue(desc.queue) {
            encoder.fail(error);
            return encoder;
        }
        match encoder.device.open_list(desc.label) {
            Ok((allocator, list)) => {
                encoder.allocator = Some(allocator);
                encoder.list = Some(list);
            }
            Err(error) => encoder.fail(error),
        }
        encoder
    }

    /// Closes every debug event the caller left open, so the list a capture
    /// tool reads is balanced whatever the caller did. `finish` calls it.
    ///
    /// Its own method because nothing in D3D12 would notice it missing: the
    /// debug layer does not check `BeginEvent` against `EndEvent` — measured by
    /// removing this loop, which left every validated test green — so the depth
    /// it drives to zero is what the test reads instead.
    pub(crate) fn close_open_labels(&mut self) {
        while self.label_depth > 0 {
            self.end_debug_label();
        }
    }

    /// How many debug events are open, for the test that holds the bookkeeping
    /// the debug layer does not check.
    #[cfg(test)]
    pub(crate) const fn label_depth(&self) -> u32 {
        self.label_depth
    }

    /// The list, or `None` once something has failed.
    ///
    /// Every recording method goes through this, so "the encoder has failed"
    /// and "there is nothing to record into" are one check rather than two that
    /// can drift.
    fn list(&self) -> Option<&ID3D12GraphicsCommandList> {
        if self.failed.is_some() {
            return None;
        }
        self.list.as_ref()
    }

    /// Records the first failure and drops every later command.
    fn fail(&mut self, error: HalError) {
        if self.failed.is_none() {
            crcbl_core::log::error!("crcbl-dx12: command recording failed: {error}");
            self.failed = Some(error);
        }
    }

    /// Takes a reference to a resource a recorded command names.
    ///
    /// Deduplicated by interface pointer, so a buffer copied a hundred times
    /// costs one reference rather than a hundred — and so the set parked at
    /// submission is the set of distinct resources.
    fn retain(&mut self, resource: &ID3D12Resource) {
        if self.retained_addresses.insert(resource.as_raw().addr()) {
            self.retained.push(resource.clone());
        }
    }

    /// How many references the device has handed this encoder from bind
    /// groups, across every bind.
    #[cfg(test)]
    pub(crate) const fn group_references(&self) -> usize {
        self.group_references
    }

    /// Whether this encoder holds a reference to `resource`.
    #[cfg(test)]
    pub(crate) fn holds(&self, resource: &ID3D12Resource) -> bool {
        self.retained
            .iter()
            .any(|held| held.as_raw() == resource.as_raw())
    }

    /// Resolves a buffer and takes a reference to it, or records the failure.
    fn buffer(&mut self, handle: BufferHandle) -> Option<BufferRef> {
        match self.device.buffer(handle) {
            Ok(buffer) => {
                self.retain(&buffer.raw);
                Some(buffer)
            }
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// Resolves a query set and takes a reference to its heap, or records the
    /// failure.
    ///
    /// The reference is what a query heap needs for the reason a resource does:
    /// `EndQuery` and `ResolveQueryData` capture the heap at record time and the
    /// list retains nothing, so a set destroyed before the submission completes
    /// would be freed under a running list.
    fn query_set(&mut self, handle: QuerySetHandle) -> Option<QuerySetRef> {
        match self.device.query_set(handle) {
            Ok(set) => {
                let raw = set.raw.as_raw();
                if !self.query_heaps.iter().any(|held| held.as_raw() == raw) {
                    self.query_heaps.push(set.raw.clone());
                }
                Some(set)
            }
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// Opens a pass's timestamps: writes the first and remembers the second.
    ///
    /// `EndQuery` with no `BeginQuery` is how D3D12 spells a timestamp — a
    /// timestamp is the one query type that is an *instant* rather than an
    /// interval, so `D3D12_QUERY_TYPE_TIMESTAMP` is ended without ever being
    /// begun, and `wgpu-hal`'s dx12 backend records exactly this call. The seam
    /// names the two boundaries in the pass descriptor, so both calls sit
    /// outside the pass: one here, before the scope opens, and one in the
    /// matching `end_*_pass`.
    ///
    /// **A set of another kind fails the encoder rather than being written.**
    /// `EndQuery` with a mismatched type is a debug-layer error and silence in a
    /// release runtime, and the value a later read produced would be a number
    /// from a pool nobody wrote — which is worse than a refusal a caller can
    /// see.
    fn open_pass_timestamps(&mut self, what: &'static str, writes: Option<PassTimestampWrites>) {
        self.pass_end_timestamp = None;
        let Some(writes) = writes else { return };
        if self.list().is_none() {
            return;
        }
        let Some(resolved) = self.query_set(writes.set) else {
            return;
        };
        if !matches!(resolved.layout, QueryLayout::Timestamp) {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} names a {:?} query set for its timestamps; a timestamp is written into a \
                 QueryKind::Timestamp set and D3D12 would end a query of the wrong type in it",
                resolved.layout
            )));
            return;
        }
        if writes.beginning_of_pass == writes.end_of_pass {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} writes both of its timestamps into query {}; the two must be distinct \
                 queries or the pass measures nothing",
                writes.beginning_of_pass
            )));
            return;
        }
        for index in [writes.beginning_of_pass, writes.end_of_pass] {
            // One query, so the seam's own bound is the whole check.
            if let Err(error) = query::check_range(resolved.count, index, 1) {
                self.fail(error);
                return;
            }
        }
        let heap = resolved.raw.clone();
        let query_type = resolved.query_type;
        self.note_written(&resolved, [writes.beginning_of_pass, writes.end_of_pass]);
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, `heap` is a live query heap this
        // device created and this encoder retained in `query_set` above, the
        // type is the one the heap was created for, and the index was
        // bounds-checked against the heap's own query count.
        unsafe {
            list.EndQuery(&heap, query_type, writes.beginning_of_pass);
        }
        self.pass_end_timestamp = Some((heap, query_type, writes.end_of_pass));
    }

    /// Opens a pass's statistics query: begins it, and remembers it for
    /// [`close_pass_statistics`](Self::close_pass_statistics) to end.
    ///
    /// Begun outside the scope, after the pass's opening timestamp, and ended
    /// before its closing one, so the two timestamps bracket the count.
    ///
    /// **A set of another kind fails the encoder rather than being begun**, for
    /// [`open_pass_timestamps`](Self::open_pass_timestamps)' reason: D3D12
    /// would take a statistics query on a timestamp heap as a debug-layer
    /// error and silence in a release runtime.
    fn open_pass_statistics(&mut self, what: &'static str, writes: Option<PassStatisticsWrites>) {
        self.pass_statistics = None;
        let Some(writes) = writes else { return };
        if self.list().is_none() {
            return;
        }
        let Some(resolved) = self.query_set(writes.set) else {
            return;
        };
        if !matches!(
            resolved.layout,
            QueryLayout::Statistics | QueryLayout::StatisticsWithMesh
        ) {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} names a {:?} query set for its statistics; a pass is counted into a \
                 QueryKind::PipelineStatistics set",
                resolved.layout
            )));
            return;
        }
        if let Err(error) = query::check_range(resolved.count, writes.query, 1) {
            self.fail(error);
            return;
        }
        let heap = resolved.raw.clone();
        let query_type = resolved.query_type;
        // Twice, because `note_written` takes a pass's pair; the resolve
        // dedups, so the one query is resolved once.
        self.note_written(&resolved, [writes.query, writes.query]);
        self.counted.push(CountedQuery {
            heap: heap.clone(),
            query: writes.query,
            void: self.task_drawn && self.device.task_draws_end_counting,
        });
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, `heap` is a live query heap this
        // device created and this encoder retained in `query_set` above, the
        // type is the one the heap was created for, and the index was
        // bounds-checked against the heap's own query count.
        unsafe {
            list.BeginQuery(&heap, query_type, writes.query);
        }
        self.pass_statistics = Some((heap, query_type, writes.query));
    }

    /// Notes a mesh draw through the bound pipeline: one through an
    /// amplification stage ends counting for the rest of the list on some
    /// drivers. See [`CountedQuery`].
    fn note_mesh_draw(&mut self) {
        if self.pipeline.as_ref().is_some_and(|bound| bound.amplified) {
            self.task_drawn = true;
        }
    }

    /// Ends the query [`open_pass_statistics`](Self::open_pass_statistics)
    /// began. A no-op for a pass nothing counts.
    fn close_pass_statistics(&mut self) {
        let Some((heap, query_type, index)) = self.pass_statistics.take() else {
            return;
        };
        let Some(list) = self.list() else { return };
        // SAFETY: as for the begin — heap, type and index were all checked
        // there, and the heap is retained in `query_heaps`.
        unsafe {
            list.EndQuery(&heap, query_type, index);
        }
    }

    /// Records that `queries` of `set` are written by this list, so
    /// [`resolve_written_queries`](Self::resolve_written_queries) resolves
    /// them, and takes a reference to the set's readback buffer.
    fn note_written(&mut self, set: &QuerySetRef, queries: [u32; 2]) {
        self.retain(&set.resolve);
        let raw = set.raw.as_raw();
        if let Some(written) = self
            .written_queries
            .iter_mut()
            .find(|written| written.heap.as_raw() == raw)
        {
            written.queries.extend(queries);
            return;
        }
        self.written_queries.push(WrittenQueries {
            heap: set.raw.clone(),
            query_type: set.query_type,
            layout: set.layout,
            resolve: set.resolve.clone(),
            queries: queries.to_vec(),
        });
    }

    /// Resolves every query this list wrote into its set's readback buffer.
    /// See [`WrittenQueries`] for why, and `finish` for where.
    fn resolve_written_queries(&mut self) {
        let written = core::mem::take(&mut self.written_queries);
        let Some(list) = self.list() else { return };
        for mut set in written {
            set.queries.sort_unstable();
            set.queries.dedup();
            for run in set.queries.chunk_by(|a, b| a.checked_add(1) == Some(*b)) {
                let first = run[0];
                // Bounded by the set's own `u32` query count: every index in
                // the run was checked against it when it was written, and the
                // run holds each index once.
                let count = u32::try_from(run.len())
                    .expect("a run of distinct u32 query indices fits a u32");
                // SAFETY: `list` is live and recording; `set.heap` and
                // `set.resolve` are live interfaces this encoder holds
                // references to, in `query_heaps` and `retained`; the type is
                // the one the heap was created for; every index in the run was
                // bounds-checked against the heap's query count when it was
                // written, and the set's buffer is sized for that whole count
                // (`query::resolve_buffer_bytes`), so the destination span is
                // in bounds. The offset is a multiple of the result width,
                // which is what `AlignedDestinationBufferOffset` requires, and
                // the buffer is on the readback heap and so permanently in
                // `COPY_DEST`.
                unsafe {
                    list.ResolveQueryData(
                        &set.heap,
                        set.query_type,
                        first,
                        count,
                        &set.resolve,
                        query::span_bytes(set.layout, u64::from(first)),
                    );
                }
            }
        }
    }

    /// Writes the closing half of [`open_pass_timestamps`](Self::open_pass_timestamps),
    /// after the scope has closed. A no-op for an untimed pass.
    fn close_pass_timestamps(&mut self) {
        let Some((heap, query_type, index)) = self.pass_end_timestamp.take() else {
            return;
        };
        let Some(list) = self.list() else { return };
        // SAFETY: as for the opening write — heap, type and index were all
        // checked there, and the heap is retained in `query_heaps`.
        unsafe {
            list.EndQuery(&heap, query_type, index);
        }
    }

    /// Resolves an image and takes a reference to it, or records the failure.
    fn image(&mut self, handle: ImageHandle) -> Option<ImageRef> {
        match self.device.image(handle) {
            Ok(image) => {
                self.retain(&image.raw);
                Some(image)
            }
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// Whether a copy or a barrier may be recorded here.
    ///
    /// The seam says copies, barriers and query writes are legal only outside a
    /// pass, and this is where that becomes an error rather than an assumption:
    /// `crcbl-hal`'s `null` backend records a validation error for it, so a
    /// graph that mis-nests fails its own unit suite, and a backend that
    /// accepted it silently would make the two disagree.
    fn outside_a_pass(&mut self, what: &str) -> bool {
        if self.in_render_pass || self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} inside a pass; the seam places copies and barriers between passes"
            )));
            return false;
        }
        true
    }

    /// Whether a compute command may be recorded here.
    ///
    /// The mirror of [`outside_a_pass`](Self::outside_a_pass), and the same
    /// argument: `crcbl-hal`'s `null` recorder makes a dispatch outside a
    /// compute pass a validation error, so a graph that mis-nests fails its own
    /// unit suite — and a backend that accepted it would make the two disagree.
    ///
    /// D3D12 itself would take the call: a `DIRECT` list has both bind points
    /// open at all times. That is exactly why this has to be checked here rather
    /// than left to the runtime, which reports nothing.
    fn inside_a_compute_pass(&mut self, what: &str) -> bool {
        if self.in_compute_pass {
            return true;
        }
        self.fail(HalError::InvalidDescriptor(format!(
            "{what} outside a compute pass; the seam records compute work inside one, and the \
             open scope is the only signal a backend gets about which bind point a group is for"
        )));
        false
    }

    /// Whether a draw may be recorded, or the refusal saying it may not.
    ///
    /// **A draw with no pipeline bound fails the encoder rather than being
    /// dropped.** D3D12 would draw nothing with no pipeline state object set,
    /// and nothing is exactly what a caller reading a blank attachment cannot
    /// tell from a shader that wrote nothing. Shared by every draw entry point
    /// so the five spell one rule rather than five.
    fn drawable(&mut self, what: &str) -> bool {
        if self.pipeline.is_some() {
            return true;
        }
        self.fail(HalError::InvalidDescriptor(format!(
            "{what} with no graphics pipeline bound; D3D12 would rasterise nothing and report \
             nothing"
        )));
        false
    }

    /// Sets `signature` at the open scope's bind point when no pipeline is bound
    /// there, so a root argument recorded before any pipeline has a root
    /// signature to index into.
    ///
    /// **A root argument is an index into the command list's current root
    /// signature**, and before any is set there is nothing for it to index —
    /// WARP records the call anyway, while AMD's driver fails the whole list at
    /// `Close` with `DXGI_ERROR_DEVICE_REMOVED`. The seam permits a bind or a
    /// push before a pipeline, as Vulkan does, so the backend supplies the
    /// signature the layout names. With a pipeline bound its signature is left
    /// alone: replacing it would reset the arguments set before this one.
    ///
    /// The pipeline bound later sets its own signature, which is this same
    /// object when it was built from the same layout. That the arguments survive
    /// it is measured rather than assumed, by
    /// `a_group_bound_before_its_pipeline_is_still_bound_at_the_dispatch` and
    /// `push_constants_recorded_before_their_pipeline_reach_the_dispatch` in
    /// `crates/crcbl/tests/hal_seam_e2e.rs`.
    fn set_root_signature_if_unbound(&self, signature: &ID3D12RootSignature) {
        let compute = self.in_compute_pass;
        let unbound = if compute {
            self.compute.is_none()
        } else {
            self.pipeline.is_none()
        };
        if !unbound {
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the signature is one this
        // device created, borrowed from the caller for the duration of the call.
        unsafe {
            if compute {
                list.SetComputeRootSignature(signature);
            } else {
                list.SetGraphicsRootSignature(signature);
            }
        }
    }

    /// Records one batch of transitions, if there is anything to record.
    fn barrier(&mut self, transitions: &Transitions) {
        if transitions.is_empty() {
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is a live command list in the recording state, and the
        // slice is a live, fully initialised barrier array borrowed for the
        // duration of the call. Every entry is a `TRANSITION` or a `UAV` barrier
        // naming a resource `Transitions` holds a reference to until after this
        // returns.
        unsafe { list.ResourceBarrier(transitions.as_slice()) };
    }

    /// Expands one [`Barriers`] batch into D3D12 transitions.
    ///
    /// Split out so the rules read as one list: what is skipped, what is
    /// refused, and what becomes a transition.
    fn plan_barriers(&mut self, barriers: &Barriers<'_>) -> Option<Transitions> {
        let mut transitions = Transitions::new();
        for barrier in barriers.buffers {
            if let Err(error) = check_queue_transfer(barrier.queue_transfer) {
                self.fail(error);
                return None;
            }
            let buffer = self.buffer(barrier.buffer)?;
            // **A host-visible buffer has no transitions to make.** D3D12 pins a
            // resource on the upload heap to `GENERIC_READ` and one on the
            // readback heap to `COPY_DEST` for its whole lifetime — see
            // `conv::initial_state`, which is where creation gets the same rule
            // — so a barrier on one is not merely redundant, it is illegal. One
            // on the GPU upload heap starts in `COMMON` and promotes into each
            // read implicitly, so it needs none either. The seam has no
            // vocabulary for that, so the backend absorbs it.
            if !matches!(buffer.location, MemoryLocation::DeviceLocal) {
                continue;
            }
            let before = conv::resource_state(barrier.from);
            let after = conv::resource_state(barrier.to);
            if before == after {
                // Both storage states: a hazard with no state change, which is
                // what a `UAV` barrier is for — see `Transitions::push_uav`.
                if before == D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
                    transitions.push_uav(&buffer.raw);
                }
                continue;
            }
            transitions.push(
                &buffer.raw,
                D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                before,
                after,
            );
        }
        for barrier in barriers.images {
            if let Err(error) = check_queue_transfer(barrier.queue_transfer) {
                self.fail(error);
                return None;
            }
            let image = self.image(barrier.image)?;
            let before = conv::resource_state(barrier.from);
            let after = conv::resource_state(barrier.to);
            // A transition whose two states are the same D3D12 state is not a
            // no-op to the debug layer, it is an error — so the seam pairs that
            // collapse (`Undefined` to `Present`, both `COMMON`) are dropped
            // rather than recorded — except the two storage states, whose
            // hazard a `UAV` barrier orders (see `Transitions::push_uav`). It
            // names the whole resource, so the barrier's range cannot narrow it.
            if before == after {
                if before == D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
                    transitions.push_uav(&image.raw);
                }
                continue;
            }
            for subresource in image.subresources(barrier.range) {
                transitions.push(&image.raw, subresource, before, after);
            }
        }
        Some(transitions)
    }

    /// Records the `ResolveSubresource` calls the closing pass asked for, with
    /// the state excursion each one needs around it.
    ///
    /// # Who owns the resolve target's resource state
    ///
    /// **This seam's graph owns resource states and this backend tracks none of
    /// them**: a transition is a caller's command, and between two of them the
    /// backend knows only what the seam obliges. `wgpu-hal`'s dx12 backend does
    /// the same three steps here and its own comment admits it *assumes* both
    /// resources are in `RENDER_TARGET`.
    ///
    /// The assumption is the seam's rule rather than a guess:
    /// [`ColorAttachment::view`](crcbl_hal::ColorAttachment::view) must already
    /// be in [`ResourceState::ColorAttachment`](crcbl_hal::ResourceState::ColorAttachment),
    /// and `crcbl-vk` reads the resolve view the same way — it names
    /// `COLOR_ATTACHMENT_OPTIMAL` as the resolve image's layout, which is the
    /// Vulkan spelling of the same requirement on the same handle.
    ///
    /// **The excursion is the encoder's business, not the caller's**, because it
    /// is closed: both subresources leave `RENDER_TARGET`, are resolved, and are
    /// put back before the encoder records anything else. Every barrier the
    /// caller writes around the pass is true before this runs and true after, so
    /// there is nothing here for a graph to have asked for. The alternative
    /// would be `ResourceState::ResolveSource` and `ResolveDest` in the seam's
    /// enum for every caller to name — a pair of D3D12 words that Vulkan and
    /// Metal have no counterpart for, since both resolve inside the pass, and
    /// which a caller omitting them would be told about by a debug-layer message
    /// on one backend rather than by an error anywhere.
    fn record_resolves(&mut self) {
        let resolves = core::mem::take(&mut self.resolves);
        // `list()` rather than `self.list`: a pass that failed records no
        // resolve, exactly as it records no draw.
        if resolves.is_empty() || self.list().is_none() {
            return;
        }
        let mut out = Transitions::new();
        let mut back = Transitions::new();
        for resolve in &resolves {
            for &(source, target) in &resolve.subresources {
                out.push(
                    &resolve.source,
                    source,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                );
                out.push(
                    &resolve.target,
                    target,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_RESOLVE_DEST,
                );
                back.push(
                    &resolve.source,
                    source,
                    D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                );
                back.push(
                    &resolve.target,
                    target,
                    D3D12_RESOURCE_STATE_RESOLVE_DEST,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                );
            }
        }
        // One batch rather than a barrier per resolve: a `ResourceBarrier` is a
        // synchronisation point, and every transition here is independent of
        // every other.
        self.barrier(&out);
        let Some(list) = self.list() else { return };
        for resolve in &resolves {
            for &(source, target) in &resolve.subresources {
                // SAFETY: both resources are live, are retained by this encoder
                // for the submission's length, and are in the states the batch
                // above put them in. `crate::resolve::plan` held the two views to
                // one format — which is what `resolve.format` names — to the same
                // resource type, extent and layer count, and produced each index
                // pair from the images' own geometry.
                unsafe {
                    list.ResolveSubresource(
                        &resolve.target,
                        target,
                        &resolve.source,
                        source,
                        resolve.format,
                    );
                }
            }
        }
        self.barrier(&back);
    }
}

/// The seam's one-queue answer to an ownership transfer.
///
/// This backend creates a single `DIRECT` queue — see `crate::device`'s `queue`
/// — so a transfer naming two different queues names one that does not exist.
/// Recording nothing would be the silent version: the graph believes it
/// released ownership and the acquire it pairs with never arrives.
fn check_queue_transfer(transfer: Option<QueueTransfer>) -> Result<(), HalError> {
    match transfer {
        None => Ok(()),
        Some(transfer) if transfer.from == transfer.to => Ok(()),
        Some(_) => Err(HalError::InvalidDescriptor(
            "a queue-family ownership transfer needs two queues, and this backend creates one \
             DIRECT queue (Features::ASYNC_COMPUTE_QUEUE and Features::TRANSFER_QUEUE are \
             unreported)"
                .to_string(),
        )),
    }
}

/// A scissor or render area as D3D12 spells it.
///
/// The seam's rectangle carries a signed origin and an unsigned size; D3D12's
/// is four signed edges and rejects a negative one. Both failures are real
/// rather than theoretical — a scissor derived from a window that moved
/// off-screen is negative, and one derived from a swapchain extent can overflow
/// when added to an origin.
fn rect(area: &Rect2d) -> Result<RECT, HalError> {
    let refuse = || {
        HalError::InvalidDescriptor(format!(
            "the rectangle {area:?} is not a D3D12 rectangle: its edges must be non-negative and \
             must fit an i32"
        ))
    };
    if area.x < 0 || area.y < 0 {
        return Err(refuse());
    }
    let width = i32::try_from(area.width).map_err(|_| refuse())?;
    let height = i32::try_from(area.height).map_err(|_| refuse())?;
    Ok(RECT {
        left: area.x,
        top: area.y,
        right: area.x.checked_add(width).ok_or_else(refuse)?,
        bottom: area.y.checked_add(height).ok_or_else(refuse)?,
    })
}

/// The texture side of a copy: one subresource of one image.
fn texture_location(image: &ID3D12Resource, subresource: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(image.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: subresource,
        },
    }
}

/// The buffer side of a copy: rows at a stride, at an offset.
fn buffer_location(
    buffer: &ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(buffer.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: footprint,
        },
    }
}

/// Releases the reference a copy location borrowed.
///
/// The two constructors above clone into a `ManuallyDrop`, for the same reason
/// [`Transitions`] does; unlike a barrier batch there are exactly two of these
/// per call and they are released on the next line, so a type is more machinery
/// than the problem needs.
fn release_location(location: &mut D3D12_TEXTURE_COPY_LOCATION) {
    // SAFETY: `pResource` is the `ManuallyDrop<Option<ID3D12Resource>>` the
    // constructor above cloned into, and this is its matching release. The
    // location is not used again by any caller.
    unsafe { ManuallyDrop::drop(&mut location.pResource) };
}

/// The one buffer↔image copy D3D12 has no expression for, refused by name.
///
/// A *permanent* refusal and deliberately not an unwritten slice's voice, for
/// the reason `crate::instance::create_surface` gives about the window-system
/// targets: no slice of work makes it arrive. No fully typed
/// single-plane DXGI format has 24-bit unorm elements, so nothing can describe
/// the buffer side of this copy — [`conv::copy_footprint_format`] carries the
/// enumeration, and `wgpu-hal` and WebGPU both withhold the same pair.
///
/// It names the format and the aspect because it is the *only* pair
/// [`conv::copy_footprint_format`] has no answer for; `conv`'s
/// `the_depth_plane_of_d24_unorm_s8_uint_is_the_only_copy_with_no_footprint`
/// is what holds that to being true rather than remembered.
const NO_D24_DEPTH_FOOTPRINT: &str = "a buffer copy of the DEPTH plane of a D24UnormS8Uint image: DXGI has no fully typed \
     single-plane format with 24-bit unorm elements — the plane's own spellings, \
     R24_UNORM_X8_TYPELESS and R24G8_TYPELESS, are typeless — so there is no placed footprint to \
     lay the buffer's rows out with and this backend refuses the pair rather than reinterpreting \
     the plane's bits. Its STENCIL plane copies, and so does every plane of D16Unorm, D32Float \
     and D32FloatS8Uint";

/// A *permanent* refusal, on the same terms as [`NO_D24_DEPTH_FOOTPRINT`] and
/// [`crate::pipeline`]'s `NO_PIPELINE_STATE_STREAM`: no slice of work makes
/// `ID3D12GraphicsCommandList6` appear on a runtime that predates it.
///
/// Written out rather than left to an `expect` because a `QueryInterface` that
/// fails is a mismatched Windows and not a bug in this crate — and because it
/// should be unreachable in practice: the interface and the mesh stages shipped
/// together, so a caller with a mesh pipeline to bind already got one out of
/// `ID3D12Device2`.
const NO_DISPATCH_MESH: &str = "draw_mesh_tasks: DispatchMesh lives on ID3D12GraphicsCommandList6, and this runtime's \
     command list does not implement that interface";

/// Which plane of one image an aspect names, and how wide that plane's texel is.
///
/// One question rather than two: a plane a format does not have has no width,
/// and a width taken from a format that has two planes is the wrong one for
/// either. `None` when the format does not have that plane or the set names
/// more than one.
///
/// Depth and colour are both plane zero because a format has only one of them;
/// stencil is plane one, which is the mapping `wgpu-hal`'s dx12 backend makes in
/// `calc_subresource_for_copy`.
/// [`Format::texel_size`](crcbl_hal::Format::texel_size) is the arbiter of both
/// halves — and is **not** [`Format::block_size`](crcbl_hal::Format::block_size)
/// for a combined depth-stencil format, whose planes are narrower than the
/// element the format as a whole occupies — so the answer is the seam's, given
/// once for every backend rather than re-derived here.
fn plane_slice(format: Format, aspect: ImageAspect) -> Option<(u32, u32)> {
    let texel_size = format.texel_size(aspect)?;
    Some((u32::from(aspect.contains(ImageAspect::STENCIL)), texel_size))
}

/// One side of a copy: the region of one image it names, checked against that
/// image.
#[derive(Clone, Copy, Debug)]
struct ImageRegion {
    /// Plane slice the subresource's aspect names.
    plane: u32,
    /// Bytes one texel of **that plane** occupies in a copy's buffer. Not the
    /// format's element size where the two differ: the depth plane of a
    /// combined depth-stencil format is narrower than the format is.
    texel_size: u32,
    /// Mip level.
    mip: u32,
    /// First array layer, and how many. Always `0` and `1` for a volume.
    base_layer: u32,
    layers: u32,
    /// Where in the image's subresource the region starts, in texels.
    offset: (u32, u32, u32),
    /// The region's size in texels. The depth is a **volume's** slice count and
    /// `1` for everything else, because an array's layers are subresources of
    /// their own rather than a third dimension of one.
    size: (u32, u32, u32),
}

/// Checks one image's side of a copy and resolves it into texel coordinates.
///
/// Shared by [`plan_copy`] and [`plan_image_copy`], because "does this
/// subresource, offset and extent name a region of this image" is one question
/// however many images the copy has — and two copies of the answer are two
/// copies that drift. `what` names the side for the error message, so an
/// image-to-image copy says which of its two images was wrong.
fn plan_region(
    image: &ImageRef,
    subresource: ImageSubresourceLayers,
    offset: Offset3d,
    extent: Extent3d,
    what: &str,
) -> Result<ImageRegion, HalError> {
    let format = image.format;
    let Some((plane, texel_size)) = plane_slice(format, subresource.aspect) else {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {format:?} image names {:?}; a copy names exactly one plane, and this \
             format has {:?}",
            subresource.aspect,
            ImageAspect::of(format)
        )));
    };
    let mip = subresource.mip;
    if mip >= image.mip_levels {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} names mip {mip} of an image with {} mips",
            image.mip_levels
        )));
    }
    let is_3d = matches!(image.image_type, ImageType::D3);
    let (mip_width, mip_height, mip_depth) = image.mip_extent(mip);

    let base_layer = subresource.base_layer;
    let layers = subresource.layer_count;
    if layers == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} covers no array layers, which moves nothing"
        )));
    }
    if is_3d && (base_layer != 0 || layers != 1) {
        return Err(HalError::InvalidDescriptor(format!(
            "a volume has one array layer, and {what} names {layers} from {base_layer}: a \
             volume's slices are its depth, which belongs in the copy's extent"
        )));
    }
    if !is_3d {
        let end = base_layer.checked_add(layers).ok_or_else(|| {
            HalError::InvalidDescriptor(format!("{what}'s array range overflows"))
        })?;
        if end > image.slices {
            return Err(HalError::InvalidDescriptor(format!(
                "{what} names layers {base_layer}..{end} of a {}-layer image",
                image.slices
            )));
        }
    }

    if offset.x < 0 || offset.y < 0 || offset.z < 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what}'s image offset {offset:?} is negative; D3D12's copy box is unsigned"
        )));
    }
    #[allow(clippy::cast_sign_loss)]
    let (offset_x, offset_y, offset_z) = (offset.x as u32, offset.y as u32, offset.z as u32);
    let depth = if is_3d { extent.depth_or_layers } else { 1 };
    if !is_3d && extent.depth_or_layers != 1 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {:?} image has an extent depth of {}; layers belong in \
             ImageSubresourceLayers::layer_count",
            image.image_type, extent.depth_or_layers
        )));
    }
    if extent.width == 0 || extent.height == 0 || depth == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of {extent:?} texels moves nothing"
        )));
    }
    let fits =
        |start: u32, size: u32, limit: u32| start.checked_add(size).is_some_and(|end| end <= limit);
    if !fits(offset_x, extent.width, mip_width)
        || !fits(offset_y, extent.height, mip_height)
        || !fits(offset_z, depth, mip_depth)
    {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of {extent:?} at {offset:?} runs past mip {mip}, which is \
             {mip_width}x{mip_height}x{mip_depth}"
        )));
    }

    // A block is one texel for an uncompressed format, which is what makes this
    // one calculation rather than two.
    let (block_width, block_height) = format.block_extent();
    if offset_x % block_width != 0 || offset_y % block_height != 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {format:?} image starts at {offset:?}, which is not on a \
             {block_width}x{block_height} block boundary"
        )));
    }
    // A compressed region ends on a block boundary too — unless it ends at the
    // edge of the mip, which is the case a mip narrower than one block exists
    // for and the one D3D12 carves out. Nothing here is exercised by an
    // uncompressed format, whose block is one texel.
    let ends_on_a_block = |offset: u32, size: u32, block: u32, mip: u32| {
        (offset + size).is_multiple_of(block) || offset + size == mip
    };
    if !ends_on_a_block(offset_x, extent.width, block_width, mip_width)
        || !ends_on_a_block(offset_y, extent.height, block_height, mip_height)
    {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {format:?} image ends {extent:?} from {offset:?}, which is neither on a \
             {block_width}x{block_height} block boundary nor at the edge of mip {mip}"
        )));
    }
    Ok(ImageRegion {
        plane,
        texel_size,
        mip,
        base_layer,
        layers,
        offset: (offset_x, offset_y, offset_z),
        size: (extent.width, extent.height, depth),
    })
}

/// Turns a seam buffer↔image copy into the `CopyTextureRegion` calls it is.
///
/// # What D3D12 requires that the seam does not say
///
/// A placed footprint's row pitch must be a multiple of
/// [`D3D12_TEXTURE_DATA_PITCH_ALIGNMENT`] and its offset a multiple of
/// [`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`]. Neither is expressible in
/// [`BufferImageCopy`], and both are refused by name rather than rounded:
/// rounding the pitch would move every row of the caller's data.
///
/// A footprint also needs a **format**, and the image's own is not always one a
/// footprint can take: a sampled depth image is stored typeless and a
/// depth-stencil format describes two planes at once, where a footprint
/// describes rows of one plane's texels. That is
/// [`conv::copy_footprint_format`]'s fourth column, and the pitch is sized from
/// the plane's own texel — [`ImageRegion::texel_size`], which for a combined
/// depth-stencil format is narrower than the format's element — rather than
/// from the format as a whole.
///
/// Pure, and separate from the encoder, so the arithmetic is readable on its
/// own — it is the part of a copy that is wrong *silently*, producing an image
/// that is sheared rather than absent.
fn plan_copy(
    image: &ImageRef,
    buffer: &BufferRef,
    copy: &BufferImageCopy,
) -> Result<Vec<CopyRegion>, HalError> {
    let format = image.format;
    let region = plan_region(
        image,
        copy.image_subresource,
        copy.image_offset,
        copy.image_extent,
        "a copy",
    )?;
    let ImageRegion {
        plane,
        texel_size,
        mip,
        base_layer,
        layers,
        offset: (offset_x, offset_y, offset_z),
        size: (_, _, depth),
    } = region;
    // `plan_region` has established the aspect names exactly one plane this
    // format has, so the only pair left without a footprint is the one
    // `NO_D24_DEPTH_FOOTPRINT` names. `Unsupported`, not `InvalidDescriptor`:
    // no field of `BufferImageCopy` makes this copy legal, so the variant a
    // caller matches on to pick a fallback is the one that has to arrive.
    let Some(footprint_format) = conv::copy_footprint_format(format, copy.image_subresource.aspect)
    else {
        return Err(HalError::Unsupported {
            backend: BackendKind::Dx12,
            what: NO_D24_DEPTH_FOOTPRINT,
        });
    };
    let (block_width, block_height) = format.block_extent();
    let extent = copy.image_extent;
    // Zero means tightly packed, which is the copy's own extent.
    let row_texels = if copy.buffer_row_length == 0 {
        extent.width
    } else {
        copy.buffer_row_length
    };
    let column_texels = if copy.buffer_image_height == 0 {
        extent.height
    } else {
        copy.buffer_image_height
    };
    if row_texels < extent.width || column_texels < extent.height {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy's buffer layout is {row_texels}x{column_texels} texels, smaller than the \
             {}x{} region it must hold",
            extent.width, extent.height
        )));
    }
    let row_pitch = row_texels
        .div_ceil(block_width)
        .checked_mul(texel_size)
        .ok_or_else(|| HalError::InvalidDescriptor("a copy's row pitch overflows".to_string()))?;
    if row_pitch % D3D12_TEXTURE_DATA_PITCH_ALIGNMENT != 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy's row pitch is {row_pitch} bytes, and D3D12 requires a multiple of \
             {D3D12_TEXTURE_DATA_PITCH_ALIGNMENT}: set BufferImageCopy::buffer_row_length to a \
             width whose rows are that wide"
        )));
    }
    let rows = column_texels.div_ceil(block_height);
    let slice_bytes = u64::from(row_pitch)
        .checked_mul(u64::from(rows))
        .and_then(|bytes| bytes.checked_mul(u64::from(depth)))
        .ok_or_else(|| {
            HalError::InvalidDescriptor("a copy's per-layer size overflows".to_string())
        })?;

    let mut regions = Vec::with_capacity(layers as usize);
    for layer in 0..layers {
        let buffer_offset = slice_bytes
            .checked_mul(u64::from(layer))
            .and_then(|skip| copy.buffer_offset.checked_add(skip))
            .ok_or_else(|| {
                HalError::InvalidDescriptor("a copy's buffer offset overflows".to_string())
            })?;
        if buffer_offset % u64::from(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT) != 0 {
            return Err(HalError::InvalidDescriptor(format!(
                "a copy places layer {layer} at buffer offset {buffer_offset}, and D3D12 requires \
                 a multiple of {D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT}"
            )));
        }
        let end = buffer_offset.checked_add(slice_bytes).ok_or_else(|| {
            HalError::InvalidDescriptor("a copy's buffer range overflows".to_string())
        })?;
        if end > buffer.size {
            return Err(HalError::InvalidDescriptor(format!(
                "a copy needs bytes {buffer_offset}..{end} of a {}-byte buffer",
                buffer.size
            )));
        }
        regions.push(CopyRegion {
            // The plane the subresource's aspect names — zero for a colour
            // format and for a depth one, one for a stencil plane.
            subresource: image.subresource_in_plane(mip, base_layer + layer, plane),
            footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: buffer_offset,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    // The plane's own spelling, never a view's: a copy moves
                    // bytes and a reinterpretation would move them wrongly. For
                    // a colour format that is the image's format itself.
                    Format: footprint_format,
                    Width: row_texels,
                    Height: column_texels,
                    Depth: depth,
                    RowPitch: row_pitch,
                },
            },
            image_offset: (offset_x, offset_y, offset_z),
            size: (extent.width, extent.height, depth),
        });
    }
    Ok(regions)
}

/// The `CopyTextureRegion` calls one seam image-to-image copy expands into.
///
/// Both sides are `D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX` locations, so the
/// only thing that varies across an array range is the pair of indices — the box
/// and the destination origin are the same for every layer, which is why they
/// are held once here rather than repeated per region the way [`CopyRegion`]'s
/// footprint has to be.
#[derive(Debug)]
struct ImageCopyPlan {
    /// Source and destination subresource index, one pair per array layer.
    subresources: Vec<(u32, u32)>,
    /// The region of the source subresource, in that subresource's texels.
    source_box: D3D12_BOX,
    /// Where in the destination subresource it lands, in texels.
    destination_origin: (u32, u32, u32),
}

/// Turns a seam image-to-image copy into the `CopyTextureRegion` calls it is.
///
/// # What D3D12 requires that the seam does not say
///
/// `CopyTextureRegion` between two textures moves bytes between two
/// subresources, so the two resources must be **copy-compatible**: the same
/// DXGI format, or two spellings within one typeless group. Nothing in
/// [`ImageCopy`] carries a format at all, so this holds the two images to the
/// same seam [`Format`], which is the only compatibility this backend can vouch
/// for — a colour image is created with its own fully typed format (see
/// `Dx12Device::create_image_view` for why), so two different seam formats are
/// two different DXGI formats here even where D3D12 would have accepted the
/// pair. Refused by name rather than reinterpreted: a copy between formats of
/// the same size that D3D12 *did* accept would move the caller's texels and
/// change what they mean.
///
/// Sample count is the same kind of rule. A copy between resources of differing
/// sample counts is `ResolveSubresource`, a different call and a different
/// capability — [`MsaaResolveAttachment`](crcbl_hal::Capability::MsaaResolveAttachment),
/// which a render pass's resolve view records and [`crate::resolve`] plans — so
/// a mismatch here is refused rather than resolved.
///
/// # The same resource on both sides
///
/// D3D12 leaves a copy whose source and destination name one subresource
/// undefined, and this refuses every such pair: the aspects and formats match by
/// the checks above, so an overlap is exactly a shared subresource index. That
/// is `wgpu-core`'s rule in `validate_copy_within_same_texture` — different mip,
/// different layer range or different aspect is fine, and the same one is not —
/// arrived at from the same restriction.
fn plan_image_copy(
    src: &ImageRef,
    dst: &ImageRef,
    copy: &ImageCopy,
) -> Result<ImageCopyPlan, HalError> {
    if src.format != dst.format {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy moves a {:?} image into a {:?} one; D3D12 copies between two resources of the \
             same format, and this backend stores every image with its own",
            src.format, dst.format
        )));
    }
    if src.image_type != dst.image_type {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy moves a {:?} image into a {:?} one; a volume's slices are a copy box and an \
             array's layers are subresources, so the two are not the same region",
            src.image_type, dst.image_type
        )));
    }
    if src.samples != dst.samples {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy moves a {}-sample image into a {}-sample one; that is ResolveSubresource, \
             which this backend does not record",
            src.samples, dst.samples
        )));
    }
    let source = plan_region(
        src,
        copy.src_subresource,
        copy.src_offset,
        copy.extent,
        "a copy's source",
    )?;
    let destination = plan_region(
        dst,
        copy.dst_subresource,
        copy.dst_offset,
        copy.extent,
        "a copy's destination",
    )?;
    if source.plane != destination.plane {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy reads {:?} and writes {:?}; the two planes of a depth-stencil format hold \
             different elements, and D3D12 copies a plane into the same plane",
            copy.src_subresource.aspect, copy.dst_subresource.aspect
        )));
    }
    if source.layers != destination.layers {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy reads {} array layers and writes {}; each layer is a subresource of its own \
             and needs one on the other side",
            source.layers, destination.layers
        )));
    }
    let same_resource = src.raw.as_raw() == dst.raw.as_raw();
    let mut subresources = Vec::with_capacity(source.layers as usize);
    for layer in 0..source.layers {
        let from = src.subresource_in_plane(source.mip, source.base_layer + layer, source.plane);
        let to = dst.subresource_in_plane(
            destination.mip,
            destination.base_layer + layer,
            destination.plane,
        );
        if same_resource && from == to {
            return Err(HalError::InvalidDescriptor(format!(
                "a copy reads and writes subresource {from} of one image; D3D12 leaves a copy \
                 whose two sides are the same subresource undefined"
            )));
        }
        subresources.push((from, to));
    }
    let (left, top, front) = source.offset;
    let (width, height, depth) = source.size;
    Ok(ImageCopyPlan {
        subresources,
        // Always the *source's* region in the source's own coordinates, which is
        // what `CopyTextureRegion` takes; the destination contributes only an
        // origin. Every addition here is inside the mip `plan_region` bounded
        // the region against.
        source_box: D3D12_BOX {
            left,
            top,
            front,
            right: left + width,
            bottom: top + height,
            back: front + depth,
        },
        destination_origin: destination.offset,
    })
}

/// Which planes a depth-stencil clear touches, or `None` if it touches neither.
///
/// Keyed on the format as well as the load ops: asking D3D12 to clear the
/// stencil plane of a format that has none is an error, and a caller that
/// spelled `LoadOp::Clear` for both planes of a `D32Float` attachment has done
/// nothing wrong — the seam's `DepthStencilAttachment` carries both pairs of ops
/// whatever the format is.
fn clear_flags(format: Format, depth: LoadOp, stencil: LoadOp) -> Option<D3D12_CLEAR_FLAGS> {
    let mut flags = D3D12_CLEAR_FLAGS(0);
    if format.has_depth() && matches!(depth, LoadOp::Clear) {
        flags |= D3D12_CLEAR_FLAG_DEPTH;
    }
    if format.has_stencil() && matches!(stencil, LoadOp::Clear) {
        flags |= D3D12_CLEAR_FLAG_STENCIL;
    }
    if flags.0 == 0 { None } else { Some(flags) }
}

/// Sets one root descriptor's address, through the call its parameter type
/// names.
///
/// Six calls rather than one because D3D12 has six: a root CBV, SRV and UAV are
/// three different root parameter types, and each has a graphics and a compute
/// form because a `DIRECT` command list carries a root signature of each. All
/// six take a bare `u64` GPU virtual address, which is the property that makes a
/// dynamic offset free here — see `crcbl_dx12::root`.
fn set_root_descriptor(list: &ID3D12GraphicsCommandList, compute: bool, root: BoundRoot) {
    let (parameter, address) = (root.parameter, root.address);
    // SAFETY: `list` is live and recording. `address` is inside a buffer
    // resource the encoder holds a reference to, and `parameter` is a root
    // parameter index the bound root signature declares with exactly this
    // parameter type — both come from `crcbl_dx12::root`, which laid the
    // signature out and resolved the address against it.
    unsafe {
        match (compute, root.parameter_type) {
            (true, D3D12_ROOT_PARAMETER_TYPE_CBV) => {
                list.SetComputeRootConstantBufferView(parameter, address);
            }
            (false, D3D12_ROOT_PARAMETER_TYPE_CBV) => {
                list.SetGraphicsRootConstantBufferView(parameter, address);
            }
            (true, D3D12_ROOT_PARAMETER_TYPE_SRV) => {
                list.SetComputeRootShaderResourceView(parameter, address);
            }
            (false, D3D12_ROOT_PARAMETER_TYPE_SRV) => {
                list.SetGraphicsRootShaderResourceView(parameter, address);
            }
            // `RootPlan::parameter_type` produces exactly those two and the UAV,
            // so this is the writable storage buffer and cannot be anything
            // else.
            (true, _) => list.SetComputeRootUnorderedAccessView(parameter, address),
            (false, _) => list.SetGraphicsRootUnorderedAccessView(parameter, address),
        }
    }
}

impl CommandEncoder for Dx12CommandEncoder {
    // --- debug ---

    /// Opens a PIX event, in the payload encoding [`PIX_EVENT_UNICODE_VERSION`]
    /// names.
    ///
    /// Recorded on the command list itself, so a capture shows the region
    /// where the commands inside it are — which is what
    /// [`Features::DEBUG_MARKERS`](crcbl_hal::Features::DEBUG_MARKERS) promises
    /// and why `crate::adapter` reports it.
    fn begin_debug_label(&mut self, label: &str) {
        let Some(list) = self.list() else { return };
        let payload = pix_event_payload(label);
        // SAFETY: `list` is live and recording, and `payload` is a live local
        // whose byte length is what `size` passes; D3D12 copies the payload
        // before returning.
        unsafe {
            list.BeginEvent(
                PIX_EVENT_UNICODE_VERSION,
                Some(payload.as_ptr().cast()),
                pix_payload_bytes(&payload),
            );
        }
        self.label_depth += 1;
    }

    fn end_debug_label(&mut self) {
        if self.label_depth == 0 {
            return;
        }
        // Decremented whatever happens below, so `finish`'s closing loop always
        // reaches zero.
        self.label_depth -= 1;
        // Not gated on the failure flag, for `end_render_pass`'s reason: an
        // event left open is a capture tree folded into the wrong region, and
        // the list is still recording whether or not a command was refused.
        let Some(list) = self.list.as_ref() else {
            return;
        };
        // SAFETY: `list` is live and recording, and an event is open on it.
        unsafe { list.EndEvent() };
    }

    fn insert_debug_marker(&mut self, label: &str) {
        let Some(list) = self.list() else { return };
        let payload = pix_event_payload(label);
        // SAFETY: as for `begin_debug_label`.
        unsafe {
            list.SetMarker(
                PIX_EVENT_UNICODE_VERSION,
                Some(payload.as_ptr().cast()),
                pix_payload_bytes(&payload),
            );
        }
    }

    // --- sync ---

    fn pipeline_barrier(&mut self, barriers: &Barriers<'_>) {
        if self.list().is_none() || !self.outside_a_pass("a barrier") {
            return;
        }
        let Some(transitions) = self.plan_barriers(barriers) else {
            return;
        };
        self.barrier(&transitions);
        if barriers.global {
            let Some(list) = self.list() else { return };
            // A UAV barrier with a null resource is D3D12's "every unordered
            // access finishes before any starts", which is the whole of what a
            // global barrier can mean on an API with no execution barrier of its
            // own. No reference is taken, so there is none to release.
            let global = [D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                        pResource: ManuallyDrop::new(None),
                    }),
                },
            }];
            // SAFETY: `list` is a live command list in the recording state and
            // `global` is a live, fully initialised barrier array borrowed for
            // the call. Its one entry is a `UAV` barrier whose resource is
            // `None`, which is the legal spelling of "all resources".
            unsafe { list.ResourceBarrier(&global) };
        }
    }

    // --- copies ---

    fn copy_buffer_to_buffer(&mut self, copy: &BufferCopy) {
        if self.list().is_none() || !self.outside_a_pass("a buffer copy") {
            return;
        }
        let Some(src) = self.buffer(copy.src) else {
            return;
        };
        let Some(dst) = self.buffer(copy.dst) else {
            return;
        };
        if copy.size == 0 {
            return;
        }
        if src.raw.as_raw() == dst.raw.as_raw() {
            self.fail(HalError::InvalidDescriptor(
                "a buffer copy whose source and destination are the same resource is not a D3D12 \
                 copy; CopyBufferRegion requires two resources"
                    .to_string(),
            ));
            return;
        }
        let ends = |offset: u64, size: u64| offset.checked_add(size);
        let (Some(src_end), Some(dst_end)) = (
            ends(copy.src_offset, copy.size),
            ends(copy.dst_offset, copy.size),
        ) else {
            self.fail(HalError::InvalidDescriptor(
                "a buffer copy's range overflows".to_string(),
            ));
            return;
        };
        if src_end > src.size || dst_end > dst.size {
            self.fail(HalError::InvalidDescriptor(format!(
                "a copy of {} bytes reads {}..{src_end} of a {}-byte buffer and writes \
                 {}..{dst_end} of a {}-byte one",
                copy.size, copy.src_offset, src.size, copy.dst_offset, dst.size
            )));
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: both resources are live buffers this device created, held by
        // `self.retained` for the encoder's lifetime and by the retire queue for
        // the submission's. Every byte of both ranges was bounds-checked above.
        unsafe {
            list.CopyBufferRegion(
                &dst.raw,
                copy.dst_offset,
                &src.raw,
                copy.src_offset,
                copy.size,
            );
        }
    }

    fn copy_buffer_to_image(&mut self, copy: &BufferImageCopy) {
        self.record_texture_copy(copy, true);
    }

    fn copy_image_to_buffer(&mut self, copy: &BufferImageCopy) {
        self.record_texture_copy(copy, false);
    }

    /// Image-to-image copy: one `CopyTextureRegion` per array layer, both sides
    /// a subresource index.
    ///
    /// A copy of several layers is several calls for the reason a buffer↔image
    /// copy of several layers is — a D3D12 texture copy names exactly one
    /// subresource — and [`plan_image_copy`] is where every check that decides
    /// whether the call is legal lives.
    fn copy_image_to_image(&mut self, copy: &ImageCopy) {
        if self.list().is_none() || !self.outside_a_pass("an image-to-image copy") {
            return;
        }
        let Some(src) = self.image(copy.src) else {
            return;
        };
        let Some(dst) = self.image(copy.dst) else {
            return;
        };
        let plan = match plan_image_copy(&src, &dst, copy) {
            Ok(plan) => plan,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        let (x, y, z) = plan.destination_origin;
        for (from, to) in plan.subresources {
            let mut source = texture_location(&src.raw, from);
            let mut destination = texture_location(&dst.raw, to);
            // SAFETY: both locations are live, fully initialised structs holding
            // references to resources this encoder retains, borrowed for the
            // duration of the call, and `plan.source_box` is a live local.
            // `plan_image_copy` bounds-checked each side's region against that
            // image's mip extent, held the two formats and sample counts to each
            // other, and refused a pair that names one subresource twice.
            unsafe {
                list.CopyTextureRegion(
                    core::ptr::from_ref(&destination),
                    x,
                    y,
                    z,
                    core::ptr::from_ref(&source),
                    Some(core::ptr::from_ref(&plan.source_box)),
                );
            }
            release_location(&mut source);
            release_location(&mut destination);
        }
    }

    /// Zeroes a buffer range, as a copy out of the device's zeroed resource.
    ///
    /// D3D12 has no `vkCmdFillBuffer`. Its valued fill is
    /// `ClearUnorderedAccessViewUint`, which needs a shader-visible UAV of the
    /// destination — either `ALLOW_UNORDERED_ACCESS` on every device-local
    /// buffer this backend allocates, or a clear that works only on `STORAGE`
    /// ones — and the seam's verb writes zero, which needs no view at all. So
    /// the clear is a `CopyBufferRegion` out of [`DeviceInner::zero`] in a loop
    /// of [`ZERO_SOURCE_BYTES`] chunks, which is what `wgpu-hal`'s dx12 backend
    /// does for `clear_buffer`. Zero is what
    /// `crcbl_hal::Capability::BufferFillZero` says the call is *for*: an
    /// indirect count buffer at the top of a frame.
    ///
    /// **`crcbl-render` still zeroes its draw-generation counters with a clear
    /// dispatch, and this does not change that.** A clear is legal only outside
    /// a pass while a render-graph frame is passes end to end, and that holds
    /// on every backend, where a dispatch runs anywhere that can dispatch.
    ///
    /// # The refusal
    ///
    /// A range that is not a whole number of `u32`s, or that runs past the end
    /// of the buffer, is the caller's arithmetic and is
    /// [`HalError::InvalidDescriptor`] naming it — the same answers `crcbl-vk`
    /// and `crcbl-mtl` give for the same two mistakes.
    fn clear_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        if self.list().is_none() || !self.outside_a_pass("a buffer clear") {
            return;
        }
        // **The refusal that used to open this function is gone with the seam's
        // `value`.** D3D12's valued fill is `ClearUnorderedAccessViewUint`,
        // which needs a shader-visible UAV of the destination — so this backend
        // refused every non-zero value, and those two `Declined` rows were the
        // last ones `DivergenceKind::Declined` had. A clear writes zero, which
        // the copy below has always been able to do.
        //
        // The seam's clear writes `u32`s, so a range that is not a whole number
        // of them describes no fill at all. `crcbl-vk` refuses the same pair
        // because `vkCmdFillBuffer` requires it, and the copies underneath this
        // one would happily write a partial word.
        if !offset.is_multiple_of(4) || !size.is_multiple_of(4) {
            self.fail(HalError::InvalidDescriptor(format!(
                "clear_buffer offset {offset} and size {size} must both be multiples of 4"
            )));
            return;
        }
        let Some(target) = self.buffer(buffer) else {
            return;
        };
        if size == 0 {
            return;
        }
        if offset.checked_add(size).is_none_or(|end| end > target.size) {
            self.fail(HalError::InvalidDescriptor(format!(
                "clear_buffer range {offset}..{} exceeds the buffer's {} bytes",
                offset.saturating_add(size),
                target.size
            )));
            return;
        }
        // Retained like every resource a recorded command names, for the reason
        // the module docs give: a D3D12 command list holds no reference of its
        // own. The device's reference would outlive the submission anyway —
        // `DeviceInner::drop` waits for the queue first — so this is the crate's
        // one invariant kept literally rather than a second guarantee.
        let zero = self.device.zero.clone();
        self.retain(&zero);
        let Some(list) = self.list() else { return };
        let mut written = 0;
        while written < size {
            let chunk = ZERO_SOURCE_BYTES.min(size - written);
            // SAFETY: `list` is live and recording. `target.raw` is a live
            // buffer this device created, held by `self.retained` for the
            // encoder's lifetime and by the retire queue for the submission's,
            // and `zero` is the device's own zeroed resource retained the same
            // way. Both are buffers, which D3D12 promotes out of `COMMON` into
            // the copy states implicitly, so neither needs a barrier this
            // encoder would have to invent. The destination range was
            // bounds-checked above and every chunk lies inside it; the source
            // range is `0..chunk`, and `chunk` is capped at the source's own
            // length.
            unsafe {
                list.CopyBufferRegion(&target.raw, offset + written, &zero, 0, chunk);
            }
            written += chunk;
        }
    }

    // --- render scope ---

    fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) {
        if self.list().is_none() {
            return;
        }
        if self.in_render_pass || self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_render_pass inside a pass; passes do not nest".to_string(),
            ));
            return;
        }
        if desc.color_attachments.is_empty() && desc.depth_stencil_attachment.is_none() {
            self.fail(HalError::InvalidDescriptor(
                "a render pass with no colour and no depth/stencil attachment renders nowhere"
                    .to_string(),
            ));
            return;
        }
        let ceiling = self.device.caps.limits.max_color_attachments as usize;
        if desc.color_attachments.len() > ceiling {
            self.fail(HalError::InvalidDescriptor(format!(
                "{} colour attachments exceed this device's limit of {ceiling}",
                desc.color_attachments.len()
            )));
            return;
        }
        let area = match rect(&desc.render_area) {
            Ok(area) => area,
            Err(error) => {
                self.fail(error);
                return;
            }
        };

        // A pass records its own resolves and nothing carries over from the last
        // one, including a pass that failed partway through this loop.
        self.resolves.clear();
        let mut colors: Vec<AttachmentRef> = Vec::with_capacity(desc.color_attachments.len());
        // Every subresource the pass's resolve barriers will name, tagged with
        // the attachment that asked for it. See `resolve::check_unique`, which
        // is the one rule no single attachment can be checked against.
        let mut touched: Vec<(usize, usize, u32)> = Vec::new();
        for (index, attachment) in desc.color_attachments.iter().enumerate() {
            let reference = match self.device.color_attachment(attachment.view) {
                Ok(reference) => reference,
                Err(error) => {
                    self.fail(error);
                    return;
                }
            };
            self.retain(&reference.image);
            if let Some(view) = attachment.resolve {
                // An MSAA resolve is `ResolveSubresource` after the pass rather
                // than a field of the attachment, so all that happens here is
                // that the pairing is settled while both views are still named.
                // `end_render_pass` records it.
                let target = match self.device.color_attachment(view) {
                    Ok(target) => target,
                    Err(error) => {
                        self.fail(error);
                        return;
                    }
                };
                self.retain(&target.image);
                let subresources = match resolve::plan(index, &reference.attached, &target.attached)
                {
                    Ok(subresources) => subresources,
                    Err(error) => {
                        self.fail(error);
                        return;
                    }
                };
                // The interface pointers are identities to compare and are never
                // dereferenced, which is what lets the rule live in a module
                // that compiles anywhere.
                let source_id = reference.image.as_raw() as usize;
                let target_id = target.image.as_raw() as usize;
                for &(from, to) in &subresources {
                    touched.push((index, source_id, from));
                    touched.push((index, target_id, to));
                }
                self.resolves.push(PendingResolve {
                    source: reference.image.clone(),
                    target: target.image,
                    format: conv::dxgi_format(target.attached.format),
                    subresources,
                });
            }
            colors.push(reference);
        }
        if let Err(error) = resolve::check_unique(&touched) {
            self.fail(error);
            return;
        }
        let depth_stencil = match desc.depth_stencil_attachment {
            None => None,
            Some(attachment) => {
                let clears = matches!(attachment.depth_load, LoadOp::Clear)
                    || matches!(attachment.stencil_load, LoadOp::Clear);
                if attachment.read_only && clears {
                    // `ClearDepthStencilView` writes the plane, and a read-only
                    // DSV is the descriptor that says this pass will not. D3D12
                    // reports that as a debug-layer message and nothing else,
                    // so the clear is dropped on a driver with no debug layer
                    // and the pass tests whatever the last one left.
                    self.fail(HalError::InvalidDescriptor(
                        "a read-only depth/stencil attachment cannot be cleared: the pass \
                         declared it will only test the plane it is asking to overwrite"
                            .to_string(),
                    ));
                    return;
                }
                // `read_only` picks the DSV whose flags say this pass only
                // tests depth; `create_image_view` builds both. Binding the
                // writable descriptor for a read-only pass would be the silent
                // version: the pass reads correctly and the image is in the
                // wrong state.
                match self
                    .device
                    .depth_attachment(attachment.view, attachment.read_only)
                {
                    Ok(reference) => {
                        self.retain(&reference.image);
                        Some(reference)
                    }
                    Err(error) => {
                        self.fail(error);
                        return;
                    }
                }
            }
        };

        let descriptors: Vec<D3D12_CPU_DESCRIPTOR_HANDLE> =
            colors.iter().map(|color| color.descriptor).collect();
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording. `descriptors` is a live array of
        // exactly `len` render target descriptors, each allocated out of this
        // device's own RTV heap and still live because the view that owns it is;
        // the pointer is borrowed for the duration of the call only. `false`
        // says the handles are separate rather than a contiguous range, which is
        // what a `Vec` of independently allocated slots is. The depth pointer is
        // `None` when there is no depth attachment.
        unsafe {
            list.OMSetRenderTargets(
                descriptors.len() as u32,
                if descriptors.is_empty() {
                    None
                } else {
                    Some(descriptors.as_ptr())
                },
                false,
                depth_stencil
                    .as_ref()
                    .map(|attachment| core::ptr::from_ref(&attachment.descriptor)),
            );
        }

        for (attachment, reference) in desc.color_attachments.iter().zip(&colors) {
            if !matches!(attachment.load, LoadOp::Clear) {
                continue;
            }
            let color = attachment.clear.color;
            // SAFETY: `reference.descriptor` is a render target view this device
            // wrote into its own non-shader-visible RTV heap, which is the heap
            // this call requires; the resource behind it is retained by this
            // encoder. `color` and the rectangle are live locals borrowed for the
            // call.
            unsafe { list.ClearRenderTargetView(reference.descriptor, &color, Some(&[area])) };
        }
        if let (Some(attachment), Some(reference)) = (desc.depth_stencil_attachment, &depth_stencil)
            && let Some(flags) = clear_flags(
                reference.attached.format,
                attachment.depth_load,
                attachment.stencil_load,
            )
        {
            let Ok(stencil) = u8::try_from(attachment.clear.stencil) else {
                self.fail(HalError::InvalidDescriptor(format!(
                    "a stencil clear value of {} does not fit D3D12's 8-bit stencil plane",
                    attachment.clear.stencil
                )));
                return;
            };
            // SAFETY: as the colour clear above, into this device's own DSV
            // heap. `flags` names only planes `reference.format` has.
            unsafe {
                list.ClearDepthStencilView(
                    reference.descriptor,
                    flags,
                    attachment.clear.depth,
                    stencil,
                    Some(&[area]),
                );
            }
        }

        // A D3D12 command list starts with no viewport and no scissor at all, so
        // a pass that never calls `set_viewport` would rasterise nothing. The
        // render area is the only defensible default and is what the caller
        // already said the pass covers.
        #[allow(clippy::cast_precision_loss)]
        let viewport = D3D12_VIEWPORT {
            TopLeftX: desc.render_area.x as f32,
            TopLeftY: desc.render_area.y as f32,
            Width: desc.render_area.width as f32,
            Height: desc.render_area.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // The stencil reference is the same shape of problem as the viewport,
        // one step worse: `OMSetStencilRef` is command-list state, so a second
        // pass on the same list would inherit whatever the first one set. The
        // seam promises every pass opens at `stencil::INITIAL_REFERENCE`.
        //
        // SAFETY: `list` is live and recording; both arrays are live locals
        // borrowed for the duration of their calls, and `OMSetStencilRef` takes
        // a scalar.
        unsafe {
            list.RSSetViewports(&[viewport]);
            list.RSSetScissorRects(&[area]);
            list.OMSetStencilRef(crcbl_hal::stencil::INITIAL_REFERENCE);
        }
        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.render_pass_label = true;
        }
        self.open_pass_timestamps("begin_render_pass", desc.timestamp_writes);
        self.open_pass_statistics("begin_render_pass", desc.statistics_writes);
        self.in_render_pass = true;
    }

    fn end_render_pass(&mut self) {
        if !self.in_render_pass {
            return;
        }
        self.in_render_pass = false;
        // Deliberately not gated on the failure flag: the attachments stay bound
        // otherwise, and a copy recorded after a failed pass would then be a
        // copy of a resource D3D12 still believes is a render target.
        let Some(list) = self.list.as_ref() else {
            return;
        };
        // SAFETY: `list` is live and recording. Unbinding takes a count of zero
        // and three null pointers, which is what `None` compiles to here.
        unsafe { list.OMSetRenderTargets(0, None, false, None) };
        // After the unbind, so that nothing is transitioning a subresource the
        // output merger still holds a descriptor for.
        self.record_resolves();
        self.close_pass_statistics();
        self.close_pass_timestamps();
        if core::mem::take(&mut self.render_pass_label) {
            self.end_debug_label();
        }
    }

    /// Sets the viewport, one to one.
    ///
    /// **No Y flip and no depth inversion.** D3D12's clip space is the seam's,
    /// and the engine's reversed-Z lives in the projection matrix rather than in
    /// the viewport's depth range — see [`Viewport`]'s own docs, and
    /// `crcbl-mtl`, which says the same about Metal for the same reason.
    fn set_viewport(&mut self, viewport: &Viewport) {
        let Some(list) = self.list() else { return };
        let raw = D3D12_VIEWPORT {
            TopLeftX: viewport.x,
            TopLeftY: viewport.y,
            Width: viewport.width,
            Height: viewport.height,
            MinDepth: viewport.depth_min,
            MaxDepth: viewport.depth_max,
        };
        // SAFETY: `list` is live and recording, and `raw` is a live local
        // borrowed for the duration of the call.
        unsafe { list.RSSetViewports(&[raw]) };
    }

    fn set_scissor(&mut self, area: &Rect2d) {
        if self.list().is_none() {
            return;
        }
        let area = match rect(area) {
            Ok(area) => area,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // SAFETY: as `set_viewport`.
        unsafe { list.RSSetScissorRects(&[area]) };
    }

    fn set_stencil_reference(&mut self, reference: u32) {
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording; the call takes one scalar.
        unsafe { list.OMSetStencilRef(reference) };
    }

    /// Binds a pipeline state object, its root signature, and the two pieces of
    /// state D3D12 keeps on the command list.
    ///
    /// **`SetPipelineState` does not set a root signature.** A command list
    /// carries one of its own, and a draw whose PSO and root signature disagree
    /// is undefined behaviour the debug layer reports and a release runtime does
    /// not — so the pipeline entry carries the signature it was built against
    /// and both are set here.
    ///
    /// Setting the root signature also **resets every root argument**, so a
    /// caller must bind its groups after its pipeline. That is the order
    /// `crcbl_hal::CommandEncoder` already documents, and it is Vulkan's rule
    /// too.
    fn bind_graphics_pipeline(&mut self, pipeline: GraphicsPipelineHandle) {
        if self.list().is_none() {
            return;
        }
        let bound = match self.device.graphics_pipeline(pipeline) {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // **No `OMSetStencilRef` here.** The stencil reference is pass state on
        // the seam and a pipeline carries none, so a bind must leave whatever
        // `set_stencil_reference` last put on the list — see
        // `crcbl_hal::StencilState`. Re-applying a pipeline-side value here is
        // what made the same stream draw differently on D3D12 and Vulkan.
        //
        // SAFETY: `list` is a live command list in the recording state, and each
        // interface is one this encoder holds a reference to for the duration of
        // the call. `IASetPrimitiveTopology` takes a scalar.
        unsafe {
            list.SetGraphicsRootSignature(&bound.root_signature);
            list.SetPipelineState(&bound.raw);
            // A mesh pipeline has no topology to replay — there is no input
            // assembler behind it — and `IASetPrimitiveTopology(UNDEFINED)` is
            // a debug-layer error rather than the no-op it looks like.
            if let Some(topology) = bound.topology {
                list.IASetPrimitiveTopology(topology);
            }
        }
        self.pipeline = Some(bound);
        // **A command list has one pipeline state object, not one per bind
        // point.** Setting this one replaced whatever a compute pass left, so a
        // later dispatch that did not rebind would run *this* object as a
        // compute shader. Forgetting here is what turns that into the refusal
        // `dispatch` already writes.
        self.compute = None;
    }

    /// Sets the `D3D12_INDEX_BUFFER_VIEW` a later indexed draw reads.
    ///
    /// D3D12's view is an address, a byte count and a format rather than a
    /// buffer and an offset, so the offset is folded into
    /// `GetGPUVirtualAddress` and the size is what is left of the allocation —
    /// see [`crate::draw::plan_index_binding`] for the two rules that makes
    /// checkable, and for why `SizeInBytes` is the only bound an indexed draw
    /// needs.
    ///
    /// **The binding is command-list state and survives a pass boundary**, which
    /// is Vulkan's rule and not Metal's: `IASetIndexBuffer` is recorded here
    /// rather than replayed at the draw, so this is legal outside a render pass
    /// too. `crcbl-mtl` carries the binding across to the draw instead, because
    /// `drawIndexedPrimitives:` takes the buffer as an argument.
    fn bind_index_buffer(&mut self, buffer: BufferHandle, offset: u64, format: IndexFormat) {
        if self.list().is_none() {
            return;
        }
        let Some(resolved) = self.buffer(buffer) else {
            return;
        };
        let size = match plan_index_binding(offset, format, resolved.size) {
            Ok(size) => size,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        // SAFETY: `resolved.raw` is a live buffer resource this encoder just
        // retained, and `GetGPUVirtualAddress` takes nothing and reads no state.
        let base = unsafe { resolved.raw.GetGPUVirtualAddress() };
        let view = D3D12_INDEX_BUFFER_VIEW {
            BufferLocation: base + offset,
            SizeInBytes: size,
            Format: conv::index_format(format),
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and `view` is a live, fully
        // initialised local borrowed for the duration of the call. Its address
        // is inside an allocation this encoder holds a reference to, aligned to
        // the index width, and its size was bounded by the allocation's own.
        unsafe { list.IASetIndexBuffer(Some(&raw const view)) };
        self.index_buffer = true;
    }

    /// Binds a bind group's descriptor tables and root descriptors at the root
    /// parameters the pipeline layout put them at.
    ///
    /// **A dynamic offset reaches a root descriptor, not a table.** A descriptor
    /// table has no offset to apply, so `crcbl_dx12::binding` plans a `dynamic`
    /// binding as a root CBV/SRV/UAV — which takes a GPU virtual address rather
    /// than a handle — and the offset is added on the way to
    /// `SetGraphicsRootConstantBufferView` here. `crcbl_dx12::device::bind_group`
    /// has already checked the count, the alignment and the bounds.
    ///
    /// **Which bind point anything lands on is decided by the open scope**, and
    /// nothing else: the seam gives a backend no other signal, which is why it
    /// asks a caller to bind its groups inside the pass they are for. That is
    /// `crcbl-vk`'s rule verbatim, and here it is the difference between
    /// `SetComputeRootDescriptorTable` and its graphics twin — a `DIRECT`
    /// command list has both, and the wrong one leaves the dispatch reading the
    /// last draw's arguments.
    ///
    /// **A bind with no pipeline at its bind point sets the layout's root
    /// signature first** — see
    /// [`set_root_signature_if_unbound`](Self::set_root_signature_if_unbound).
    fn bind_group(
        &mut self,
        index: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) {
        if self.list().is_none() {
            return;
        }
        let held = self.bound_groups.get(&group).copied().unwrap_or(0);
        let bound = match self
            .device
            .bind_group(index, group, dynamic_offsets, layout, held)
        {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        self.bound_groups.insert(group, held + bound.retained.len());
        #[cfg(test)]
        {
            self.group_references += bound.retained.len();
        }
        for resource in &bound.retained {
            self.retain(resource);
        }
        self.set_root_signature_if_unbound(&bound.root_signature);
        let compute = self.in_compute_pass;
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording. `bound.heaps` is a live slice of
        // shader-visible heaps this device owns, borrowed for the call and
        // containing no null entry — `VisibleHeaps::bound` drops a heap that was
        // never created rather than passing one. Each table base is an address
        // inside one of exactly those heaps, and each root descriptor's address
        // is inside a buffer this encoder now holds a reference to; both are at
        // a root parameter index the pipeline layout's own root signature
        // declares, of the type declared there.
        unsafe {
            if !bound.heaps.is_empty() {
                list.SetDescriptorHeaps(&bound.heaps);
            }
            for (root, base) in bound.views.into_iter().chain(bound.samplers) {
                if compute {
                    list.SetComputeRootDescriptorTable(root, base);
                } else {
                    list.SetGraphicsRootDescriptorTable(root, base);
                }
            }
            for root in bound.roots {
                set_root_descriptor(list, compute, root);
            }
        }
    }

    /// Sets root constants at the parameter the pipeline layout put them at.
    ///
    /// **The caller's `stages` are not consulted, and the layout's are not
    /// re-applied either.** A `D3D12_ROOT_CONSTANTS` parameter carries its
    /// `ShaderVisibility` in the *signature*, decided when the layout was
    /// created; `SetGraphicsRoot32BitConstants` names a parameter index and
    /// nothing about stages, so there is no per-write mask to honour and none to
    /// get wrong. `crcbl-vk` passes the layout's mask rather than the caller's
    /// for the mirror-image reason — `vkCmdPushConstants` demands the declared
    /// one.
    ///
    /// **Which bind point it lands on is the open scope**, exactly as
    /// [`bind_group`](Self::bind_group): a `DIRECT` command list carries a
    /// graphics and a compute root signature, and constants set on the wrong one
    /// leave the dispatch reading whatever the last draw put there.
    ///
    /// **A push with no pipeline at its bind point sets the layout's root
    /// signature first**, exactly as `bind_group` does — see
    /// [`set_root_signature_if_unbound`](Self::set_root_signature_if_unbound).
    fn push_constants(
        &mut self,
        _stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) {
        if self.list().is_none() {
            return;
        }
        let (write, root_signature) = match self.device.push_constants(layout, offset, data) {
            Ok(resolved) => resolved,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let words = write.words();
        if words.is_empty() {
            // Nothing was asked for. The layout was still checked above, which
            // is what keeps an empty write through a layout that declares no
            // range a refusal rather than a quiet no-op.
            return;
        }
        self.set_root_signature_if_unbound(&root_signature);
        let compute = self.in_compute_pass;
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording. `words` is a live slice this
        // encoder owns for the duration of the call and `count` is its own
        // length, so the runtime reads `count` 32-bit values out of an
        // allocation that holds at least that many. `parameter`,
        // `DestOffsetIn32BitValues` and the count all come from
        // `crate::root::write`, checked against the range `layout` declares —
        // and the seam requires a caller to name the layout its bound pipeline
        // was created with, which is the same obligation `bind_group` rests a
        // table's parameter index on.
        let count = u32::try_from(words.len()).unwrap_or(u32::MAX);
        let source = words.as_ptr().cast();
        unsafe {
            if compute {
                list.SetComputeRoot32BitConstants(write.parameter, count, source, write.dest_word);
            } else {
                list.SetGraphicsRoot32BitConstants(write.parameter, count, source, write.dest_word);
            }
        }
    }

    // --- draws ---

    /// `DrawInstanced`, with the seam's two ranges as D3D12's four scalars.
    ///
    /// **A draw with no pipeline bound fails the encoder rather than being
    /// dropped.** D3D12 would draw nothing with no pipeline state object set,
    /// and nothing is exactly what a caller reading a blank attachment cannot
    /// tell from a shader that wrote nothing.
    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        if self.list().is_none() || !self.drawable("a draw") {
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the call takes four scalars.
        // `saturating_sub` is what makes an empty or inverted range a zero
        // count rather than a wrap to four billion vertices.
        unsafe {
            list.DrawInstanced(
                vertices.end.saturating_sub(vertices.start),
                instances.end.saturating_sub(instances.start),
                vertices.start,
                instances.start,
            );
        }
    }

    /// `DrawIndexedInstanced`, with the seam's two ranges and its base vertex as
    /// D3D12's five scalars.
    ///
    /// **Both bases are passed through exactly as they arrive**, and D3D12
    /// excludes both from the ids the shader sees: `SV_VertexID` is the value
    /// read out of the index buffer and `SV_InstanceID` counts from zero,
    /// neither picking up `BaseVertexLocation` or `StartInstanceLocation`. That
    /// is the lowering `crates/crcbl-shaders/shaders/mesh.slang`'s header
    /// measured, and it is why the engine's own draws pass zero for both: WGSL
    /// and MSL *include* the bases, so zero is the only value all four targets
    /// agree on. Nothing here enforces that — it is the caller's rule, and a
    /// backend that quietly zeroed a base it was handed would be lying to the
    /// one target that reads it correctly.
    ///
    /// A draw with no pipeline or no index buffer bound fails the encoder, for
    /// the reason [`draw`](Self::draw) gives: D3D12 rasterises nothing and
    /// reports nothing, and nothing is what a caller reading a blank attachment
    /// cannot tell from a shader that wrote nothing.
    fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
        if self.list().is_none() || !self.drawable("an indexed draw") {
            return;
        }
        if !self.index_buffer {
            self.fail(HalError::InvalidDescriptor(
                "an indexed draw with no index buffer bound; D3D12 would read indices through no \
                 view and rasterise nothing"
                    .to_string(),
            ));
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the call takes five scalars.
        // `saturating_sub` is what makes an empty or inverted range a zero count
        // rather than a wrap to four billion indices.
        unsafe {
            list.DrawIndexedInstanced(
                indices.end.saturating_sub(indices.start),
                instances.end.saturating_sub(instances.start),
                indices.start,
                base_vertex,
                instances.start,
            );
        }
    }

    fn draw_indirect(&mut self, draw: &DrawIndirect) {
        self.indirect(draw, IndirectKind::Draw);
    }

    fn draw_indexed_indirect(&mut self, draw: &DrawIndirect) {
        self.indirect(draw, IndirectKind::DrawIndexed);
    }

    fn draw_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.indirect_count(draw, IndirectKind::Draw);
    }

    fn draw_indexed_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.indirect_count(draw, IndirectKind::DrawIndexed);
    }

    /// `DispatchMesh`, which lives on `ID3D12GraphicsCommandList6` and nowhere
    /// else.
    ///
    /// **The interface is queried per call rather than kept.** A `QueryInterface`
    /// is an atomic increment and a vtable walk beside a command list that is
    /// already recording, and keeping a second interface on the encoder would
    /// mean every `Dx12CommandEncoder` — most of which never dispatch a mesh —
    /// pays for one at construction and holds a reference to it. The refusal
    /// path is the reason it can fail at all: `ID3D12GraphicsCommandList6`
    /// arrived with the mesh stages themselves, so a runtime without it is a
    /// runtime `create_mesh_pipeline` would already have refused.
    ///
    /// A dispatch with no pipeline bound fails the encoder, for the reason
    /// [`draw`](Self::draw) gives. The seam deliberately does **not** track
    /// whether the pipeline bound is a *mesh* one — see
    /// `crcbl_hal::MeshPipelineDesc` on why both kinds share
    /// [`GraphicsPipelineHandle`] — so that pairing is the debug layer's to
    /// catch, here as everywhere else.
    fn draw_mesh_tasks(&mut self, x: u32, y: u32, z: u32) {
        if self.list().is_none() || !self.drawable("a mesh draw") {
            return;
        }
        self.note_mesh_draw();
        let Some(list) = self.list() else { return };
        match list.cast::<ID3D12GraphicsCommandList6>() {
            // SAFETY: the cast handed back an interface onto the same live,
            // recording command list, and `DispatchMesh` takes three scalars.
            Ok(list) => unsafe { list.DispatchMesh(x, y, z) },
            Err(error) => {
                crcbl_core::log::debug!(
                    "crcbl-dx12: this command list is not an ID3D12GraphicsCommandList6: {error}"
                );
                self.fail(HalError::Unsupported {
                    backend: BackendKind::Dx12,
                    what: NO_DISPATCH_MESH,
                });
            }
        }
    }

    /// `ExecuteIndirect` through a `D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH`
    /// command signature.
    ///
    /// Every bounds and stride rule is the other indirect calls', because
    /// `D3D12_DISPATCH_MESH_ARGUMENTS` is one more argument layout rather than
    /// one more call — see [`crate::draw`] on why it is its own
    /// [`IndirectKind`] despite being the same three words a compute dispatch's
    /// arguments are.
    ///
    /// There is no count-buffer twin because the seam has none: mesh work is
    /// culled by the amplification stage rather than by a count somebody wrote.
    fn draw_mesh_tasks_indirect(&mut self, draw: &DrawIndirect) {
        self.note_mesh_draw();
        self.indirect(draw, IndirectKind::DispatchMesh);
    }

    // --- compute scope ---

    /// Opens a compute *scope*, and records nothing.
    ///
    /// D3D12 has no compute encoder to create — a `DIRECT` list takes both — so
    /// the only thing a compute pass is here is the bookkeeping that makes
    /// nesting an error. Every command that would go inside one refuses.
    fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) {
        if self.list().is_none() {
            return;
        }
        if self.in_render_pass || self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_compute_pass inside a pass; passes do not nest".to_string(),
            ));
            return;
        }
        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.compute_pass_label = true;
        }
        self.open_pass_timestamps("begin_compute_pass", desc.timestamp_writes);
        self.open_pass_statistics("begin_compute_pass", desc.statistics_writes);
        self.in_compute_pass = true;
    }

    /// Closes the scope, and forgets the pipeline it was bound in.
    ///
    /// Forgetting matters: the state object stays set on the command list, so a
    /// dispatch in a *later* pass with nothing bound would run the previous
    /// pass's shader against the previous pass's root arguments. Clearing here
    /// makes that the refusal [`dispatch`](Self::dispatch) already writes.
    fn end_compute_pass(&mut self) {
        self.in_compute_pass = false;
        self.compute = None;
        self.close_pass_statistics();
        self.close_pass_timestamps();
        if core::mem::take(&mut self.compute_pass_label) {
            self.end_debug_label();
        }
    }

    /// Binds a compute pipeline state object and its root signature.
    ///
    /// The compute twin of
    /// [`bind_graphics_pipeline`](Self::bind_graphics_pipeline), and everything
    /// that method's docs say about `SetPipelineState` not setting a root
    /// signature holds here — with the extra trap that a `DIRECT` command list
    /// carries a **graphics and a compute** root signature at once, so binding
    /// the graphics one would leave the dispatch reading whatever the last draw
    /// bound.
    fn bind_compute_pipeline(&mut self, pipeline: ComputePipelineHandle) {
        if self.list().is_none() || !self.inside_a_compute_pass("bind_compute_pipeline") {
            return;
        }
        let bound = match self.device.compute_pipeline(pipeline) {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is a live command list in the recording state, and each
        // interface is one this encoder holds a reference to for the duration of
        // the call.
        unsafe {
            list.SetComputeRootSignature(&bound.root_signature);
            list.SetPipelineState(&bound.raw);
        }
        self.compute = Some(bound);
        // The mirror of `bind_graphics_pipeline`'s last line, and the same
        // reason: one command list, one pipeline state object.
        self.pipeline = None;
    }

    /// `Dispatch`, in workgroups.
    ///
    /// **A dispatch with no compute pipeline bound fails the encoder**, for the
    /// reason [`draw`](Self::draw) gives: D3D12 runs nothing and reports
    /// nothing, and nothing is what a caller reading an unwritten buffer cannot
    /// tell from a shader that wrote nothing.
    fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        if self.list().is_none() || !self.inside_a_compute_pass("dispatch") {
            return;
        }
        if self.compute.is_none() {
            self.fail(HalError::InvalidDescriptor(
                "a dispatch with no compute pipeline bound; D3D12 would run nothing and report \
                 nothing"
                    .to_string(),
            ));
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, and the call takes three
        // scalars.
        unsafe { list.Dispatch(x, y, z) };
    }

    /// `ExecuteIndirect` with a `DISPATCH` command signature and one command.
    ///
    /// D3D12 has no `vkCmdDispatchIndirect`. What it has is `ExecuteIndirect`,
    /// which reads *any* argument layout a command signature describes — so the
    /// seam's call is the degenerate case: one command, whose arguments are a
    /// `D3D12_DISPATCH_ARGUMENTS`, and no count buffer. See
    /// [`DeviceInner::indirect_signature`](crate::device::DeviceInner::indirect_signature)
    /// for the object, which is created once per `(kind, stride)` and cached on
    /// the device.
    ///
    /// The span is checked against the buffer's own size before the call.
    /// `ExecuteIndirect` reads twelve bytes at the offset and bounds-checks
    /// neither, so a short buffer is a GPU fault where this is an error a caller
    /// can catch — the same trade `crcbl-mtl` makes for the same reason.
    fn dispatch_indirect(&mut self, args: BufferHandle, offset: u64) {
        if self.list().is_none() || !self.inside_a_compute_pass("dispatch_indirect") {
            return;
        }
        if self.compute.is_none() {
            self.fail(HalError::InvalidDescriptor(
                "an indirect dispatch with no compute pipeline bound; D3D12 would run nothing and \
                 report nothing"
                    .to_string(),
            ));
            return;
        }
        let Some(buffer) = self.buffer(args) else {
            return;
        };
        let plan = match plan_indirect(IndirectKind::Dispatch, offset, 1, 0, buffer.size) {
            Ok(Some(plan)) => plan,
            // Unreachable through a count of one, and dropped rather than
            // refused if it ever becomes reachable: a call of no commands is not
            // an error anywhere else in this module either.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let signature = match self
            .device
            .indirect_signature(IndirectKind::Dispatch, plan.stride)
        {
            Ok(signature) => signature,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, `signature` is a live command
        // signature this device owns for exactly this layout and stride, and
        // `buffer.raw` is a live resource this encoder retained above. The
        // argument span was checked against the buffer's own size, and the count
        // buffer is `None` — legal for a signature whose command count is a
        // constant.
        unsafe {
            list.ExecuteIndirect(&signature, plan.count, &buffer.raw, offset, None, 0);
        }
    }

    // --- queries ---

    /// Records **nothing**, and still checks everything it was given.
    ///
    /// `wgpu-hal`'s dx12 backend documents its own `reset_queries` as a no-op
    /// and that is the API's fact rather than a shortcut: a D3D12 query heap has
    /// no reset, because `BeginQuery`/`EndQuery` overwrite a slot outright and
    /// `ResolveQueryData` reads whatever is in it. Vulkan is the one that needs
    /// `vkCmdResetQueryPool`, which is why the seam has every caller reset
    /// unconditionally.
    ///
    /// The handle and the range are resolved all the same, because "no command"
    /// is not "no obligation": the seam suite resets a set through a submitted
    /// command buffer precisely so that a backend handing out a handle its own
    /// encoder does not recognise fails at `finish` — and a range past the end
    /// of the set is a caller bug every other backend reports.
    fn reset_query_set(&mut self, set: QuerySetHandle, range: Range<u32>) {
        if self.list().is_none() || !self.outside_a_pass("reset_query_set") {
            return;
        }
        let Some(resolved) = self.query_set(set) else {
            return;
        };
        if let Err(error) = query::check_range(
            resolved.count,
            range.start,
            u64::from(range.end.saturating_sub(range.start)),
        ) {
            self.fail(error);
        }
    }

    /// `ResolveQueryData` into the caller's buffer.
    ///
    /// **D3D12 chooses the stride and the seam assumes it is eight**, which is
    /// the one thing this call has to check that the others do not:
    /// `crate::query::check_destination` refuses an offset D3D12 will not take
    /// and a destination the resolve would run off the end of. A
    /// pipeline-statistics set is where that stops being theoretical — it
    /// resolves [`QueryLayout::counters`] `u64`s per query — and without the
    /// check a caller that
    /// sized its buffer at the seam's one `u64` per query would have D3D12 write
    /// past the end of it with nothing anywhere reporting so.
    ///
    /// A [`MemoryLocation::DeviceLocal`] `dst` must already be in
    /// [`ResourceState::TransferDst`](crcbl_hal::ResourceState::TransferDst),
    /// which is `D3D12_RESOURCE_STATE_COPY_DEST` and what `ResolveQueryData`
    /// requires of a destination — a barrier the caller records, exactly as it
    /// does for a copy. A [`MemoryLocation::HostReadback`] one is already there
    /// and cannot leave, and a [`MemoryLocation::HostUpload`] one can never get
    /// there, which is why it is refused below.
    fn resolve_query_set(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) {
        if self.list().is_none() || !self.outside_a_pass("resolve_query_set") {
            return;
        }
        let (Some(resolved), Some(buffer)) = (self.query_set(set), self.buffer(dst)) else {
            return;
        };
        // **An upload-heap destination has no legal state to be in.** D3D12 pins
        // a resource there to `GENERIC_READ` for its whole lifetime — which is
        // why `plan_barriers` drops barriers on host-visible buffers — so it can
        // never reach the `COPY_DEST` a resolve requires, and D3D12 would report
        // that rather than this crate. The readback heap is the other
        // host-visible one and is pinned to `COPY_DEST` itself, so it is exactly
        // right; only this one is impossible.
        if matches!(buffer.location, MemoryLocation::HostUpload) {
            self.fail(HalError::InvalidDescriptor(
                "resolve_query_set's destination is a HostUpload buffer, which D3D12 pins to \
                 GENERIC_READ for its lifetime; ResolveQueryData needs a destination in \
                 COPY_DEST, so use a DeviceLocal or HostReadback buffer"
                    .to_string(),
            ));
            return;
        }
        let queries = u64::from(range.end.saturating_sub(range.start));
        if let Err(error) =
            query::check_range(resolved.count, range.start, queries).and_then(|()| {
                query::check_destination(resolved.layout, dst_offset, queries, buffer.size)
            })
        {
            self.fail(error);
            return;
        }
        if queries == 0 {
            // A resolve of nothing, which the seam allows and D3D12 has no call
            // for: `NumQueries` of zero is not a legal `ResolveQueryData`.
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, `resolved.raw` and `buffer.raw`
        // are live interfaces this encoder retained above, the type is the one
        // the heap was created for, the range was bounds-checked against the
        // heap's query count, and the destination span was checked against the
        // buffer's size and D3D12's offset alignment.
        unsafe {
            list.ResolveQueryData(
                &resolved.raw,
                resolved.query_type,
                range.start,
                range.end - range.start,
                &buffer.raw,
                dst_offset,
            );
        }
    }

    // --- finish ---

    fn finish(mut self: Box<Self>) -> Result<CommandBufferHandle, HalError> {
        if self.in_render_pass {
            self.fail(HalError::InvalidDescriptor(
                "finish with a render pass still open".to_string(),
            ));
        }
        if self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "finish with a compute pass still open".to_string(),
            ));
        }
        self.close_open_labels();
        // Last in the list, after every pass that wrote a timestamp: the
        // resolve reads the heap, so it has to follow the `EndQuery`s.
        self.resolve_written_queries();
        if let Some(error) = self.failed.take() {
            return Err(error);
        }
        let (Some(list), Some(allocator)) = (self.list.take(), self.allocator.take()) else {
            return Err(HalError::DeviceLost(
                "this encoder never had a command list".to_string(),
            ));
        };
        // SAFETY: `list` is a live command list this encoder opened and has been
        // recording into, and it is closed exactly once — `self.list` is now
        // `None`, so no later call can reach it.
        unsafe { list.Close() }.map_err(|error| {
            HalError::Backend(format!("ID3D12GraphicsCommandList::Close failed: {error}"))
        })?;

        Ok(self.device.register_command_buffer(CommandBufferEntry {
            owner: self.device.owner.id,
            allocator,
            list,
            retained: core::mem::take(&mut self.retained),
            query_heaps: core::mem::take(&mut self.query_heaps),
            counted: core::mem::take(&mut self.counted),
        }))
    }
}

impl Dx12CommandEncoder {
    /// `ExecuteIndirect` with a `DRAW` or `DRAW_INDEXED` command signature and a
    /// count the CPU knows.
    ///
    /// The body of [`draw_indirect`](CommandEncoder::draw_indirect) and
    /// [`draw_indexed_indirect`](CommandEncoder::draw_indexed_indirect), which
    /// differ only in which argument structure the signature describes.
    ///
    /// **`MaxCommandCount` is the whole of `MULTI_DRAW_INDIRECT` here.** One
    /// call emits `draw_count` draws from `draw_count` argument structures, so
    /// this is D3D12's native multi-draw rather than a loop standing in for one
    /// — which is what `crcbl-mtl` has to do, and why its module docs argue that
    /// the loop *is* the feature there.
    fn indirect(&mut self, draw: &DrawIndirect, kind: IndirectKind) {
        if self.list().is_none() || !self.drawable(kind.what()) || !self.indexed_for(kind) {
            return;
        }
        let Some(args) = self.buffer(draw.args) else {
            return;
        };
        let plan = match plan_indirect(kind, draw.offset, draw.draw_count, draw.stride, args.size) {
            Ok(Some(plan)) => plan,
            // A draw of nothing, which the seam allows and D3D12 has no call
            // for: `MaxCommandCount` of zero is not a legal `ExecuteIndirect`.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(signature) = self.signature(kind, plan.stride) else {
            return;
        };
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording, `signature` is a live command
        // signature this device owns for exactly this layout and stride, and
        // `args.raw` is a live resource this encoder retained above. The span
        // every structure lies in was checked against the buffer's own size, and
        // the count buffer is `None` — legal for a signature whose command count
        // is a constant.
        unsafe {
            list.ExecuteIndirect(&signature, plan.count, &args.raw, draw.offset, None, 0);
        }
    }

    /// `ExecuteIndirect` with a count buffer, which is the whole of
    /// [`DRAW_INDIRECT_COUNT`](crcbl_hal::Features::DRAW_INDIRECT_COUNT).
    ///
    /// `pCountBuffer` is a parameter of the same call the CPU-count path makes,
    /// so the signature is shared and nothing about this is emulated: D3D12
    /// reads the `u32`, clamps it to `MaxCommandCount`, and executes that many.
    /// `crcbl-mtl` refuses the same two entry points because Metal has no such
    /// parameter — see `crcbl_mtl::draw` — which is the difference that puts
    /// D3D12 on [`IndirectCount`](crcbl_hal::GeometryPath::IndirectCount) and
    /// Metal on the per-batch arm.
    fn indirect_count(&mut self, draw: &DrawIndirectCount, kind: IndirectKind) {
        if self.list().is_none() || !self.drawable(kind.what()) || !self.indexed_for(kind) {
            return;
        }
        let Some(args) = self.buffer(draw.args) else {
            return;
        };
        let Some(count) = self.buffer(draw.count_buffer) else {
            return;
        };
        let plan = match plan_indirect(
            kind,
            draw.args_offset,
            draw.max_draw_count,
            draw.stride,
            args.size,
        ) {
            Ok(Some(plan)) => plan,
            // A ceiling of zero reads neither buffer, so neither is checked and
            // there is nothing to record. See `crate::draw::plan_indirect`.
            Ok(None) => return,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        if let Err(error) = check_count(kind, draw.count_offset, count.size) {
            self.fail(error);
            return;
        }
        let Some(signature) = self.signature(kind, plan.stride) else {
            return;
        };
        let Some(list) = self.list() else { return };
        // SAFETY: as `indirect`, plus `count.raw`, a live resource this encoder
        // also retained, whose `u32` at `count_offset` was just checked to be
        // inside it.
        unsafe {
            list.ExecuteIndirect(
                &signature,
                plan.count,
                &args.raw,
                draw.args_offset,
                &count.raw,
                draw.count_offset,
            );
        }
    }

    /// Refuses an *indexed* indirect draw with no index buffer bound.
    ///
    /// The indirect twin of the check [`draw_indexed`](CommandEncoder::draw_indexed)
    /// makes, and it has to be a separate one because the argument structure is
    /// what says how many indices to read: with no view bound D3D12 reads them
    /// through nothing and rasterises nothing, which is indistinguishable from a
    /// cull pass that emitted no work.
    fn indexed_for(&mut self, kind: IndirectKind) -> bool {
        if kind != IndirectKind::DrawIndexed || self.index_buffer {
            return true;
        }
        self.fail(HalError::InvalidDescriptor(
            "an indexed indirect draw with no index buffer bound; D3D12 would read indices \
             through no view and rasterise nothing"
                .to_string(),
        ));
        false
    }

    /// The command signature for one layout and stride, or the failure recorded.
    fn signature(&mut self, kind: IndirectKind, stride: u32) -> Option<ID3D12CommandSignature> {
        match self.device.indirect_signature(kind, stride) {
            Ok(signature) => Some(signature),
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// The body of both buffer↔image copies, which differ only in which side is
    /// the placed footprint.
    fn record_texture_copy(&mut self, copy: &BufferImageCopy, buffer_is_source: bool) {
        let what = if buffer_is_source {
            "a buffer-to-image copy"
        } else {
            "an image-to-buffer copy"
        };
        if self.list().is_none() || !self.outside_a_pass(what) {
            return;
        }
        let Some(buffer) = self.buffer(copy.buffer) else {
            return;
        };
        let Some(image) = self.image(copy.image) else {
            return;
        };
        let regions = match plan_copy(&image, &buffer, copy) {
            Ok(regions) => regions,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        for region in regions {
            let (offset_x, offset_y, offset_z) = region.image_offset;
            let (width, height, depth) = region.size;
            // The box is always the *source's* region, in the source's own
            // coordinates: texels of the image's subresource when the image is
            // the source, and texels of the footprint — which starts at its own
            // origin, because the buffer offset is inside the footprint — when
            // the buffer is. The destination origin is the other side's.
            let (source_box, (x, y, z)) = if buffer_is_source {
                (
                    D3D12_BOX {
                        left: 0,
                        top: 0,
                        front: 0,
                        right: width,
                        bottom: height,
                        back: depth,
                    },
                    (offset_x, offset_y, offset_z),
                )
            } else {
                (
                    D3D12_BOX {
                        left: offset_x,
                        top: offset_y,
                        front: offset_z,
                        right: offset_x + width,
                        bottom: offset_y + height,
                        back: offset_z + depth,
                    },
                    (0, 0, 0),
                )
            };
            let mut texture = texture_location(&image.raw, region.subresource);
            let mut placed = buffer_location(&buffer.raw, region.footprint);
            let (dst, src) = if buffer_is_source {
                (core::ptr::from_ref(&texture), core::ptr::from_ref(&placed))
            } else {
                (core::ptr::from_ref(&placed), core::ptr::from_ref(&texture))
            };
            // SAFETY: both locations are live, fully initialised structs holding
            // references to resources this encoder retains, borrowed for the
            // duration of the call, and `source_box` is a live local. `plan_copy`
            // bounds-checked the region against the image's mip extent and the
            // footprint against the buffer's size, and checked D3D12's pitch and
            // placement alignments; the footprint-space box is inside the
            // footprint because the layout was checked to be at least the
            // region's size.
            unsafe {
                list.CopyTextureRegion(dst, x, y, z, src, Some(core::ptr::from_ref(&source_box)));
            }
            release_location(&mut texture);
            release_location(&mut placed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The payload is the label in UTF-16 with one terminating NUL, and its byte
    /// length is two per code unit — what `BeginEvent`'s `Size` must say, since
    /// a length one unit short cuts the NUL and a capture tool reads past it.
    #[test]
    fn a_pix_payload_is_nul_terminated_utf16_and_its_size_counts_every_byte() {
        let payload = pix_event_payload("forward");
        assert_eq!(payload.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&payload[..payload.len() - 1]).expect("valid UTF-16"),
            "forward"
        );
        assert_eq!(pix_payload_bytes(&payload), 16);

        // A character outside the BMP is two code units, so counting `char`s
        // instead of units would under-report the size.
        let wide = pix_event_payload("shadow 🌒");
        assert_eq!(wide.len(), "shadow 🌒".encode_utf16().count() + 1);
        assert_eq!(pix_payload_bytes(&wide) as usize, wide.len() * 2);

        let empty = pix_event_payload("");
        assert_eq!(empty, [0]);
    }

    /// A label past the cap is cut there rather than making a size that does
    /// not fit `BeginEvent`'s `u32`.
    #[test]
    fn a_pix_payload_is_cut_at_the_cap() {
        let long = "x".repeat(PIX_EVENT_MAX_UNITS + 7);
        let payload = pix_event_payload(&long);
        assert_eq!(payload.len(), PIX_EVENT_MAX_UNITS + 1);
        assert_eq!(payload.last(), Some(&0));
    }
}
