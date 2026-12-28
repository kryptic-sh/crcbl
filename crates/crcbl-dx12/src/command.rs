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

use core::ops::Range;
use std::collections::{
    HashMap,
    HashSet,
};
use std::sync::Arc;

use crcbl_hal::{
    Barriers,
    BindGroupHandle,
    BufferCopy,
    BufferHandle,
    BufferImageCopy,
    CommandBufferHandle,
    CommandEncoder,
    CommandEncoderDesc,
    ComputePassDesc,
    ComputePipelineHandle,
    DrawIndirect,
    DrawIndirectCount,
    GraphicsPipelineHandle,
    HalError,
    ImageCopy,
    ImageHandle,
    IndexFormat,
    PipelineLayoutHandle,
    QuerySetHandle,
    Rect2d,
    RenderPassDesc,
    ShaderStages,
    Viewport,
};
#[cfg(doc)]
use crcbl_hal::{
    PassStatisticsWrites,
    PassTimestampWrites,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_QUERY_TYPE,
    ID3D12CommandAllocator,
    ID3D12GraphicsCommandList,
    ID3D12QueryHeap,
    ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface;

use crate::device::{
    BoundCompute,
    BoundPipeline,
    BufferRef,
    CommandBufferEntry,
    DeviceInner,
    ImageRef,
};
use crate::query::QueryLayout;

mod barriers;
mod bindings;
mod compute;
mod copies;
mod draws;
mod queries;
mod render;

use barriers::Transitions;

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
/// See `docs/known-issues.md`,
/// "AMD D3D12 counts nothing after a draw through an amplification stage".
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
        self.pipeline_barrier_impl(barriers)
    }

    // --- copies ---

    fn copy_buffer_to_buffer(&mut self, copy: &BufferCopy) {
        self.copy_buffer_to_buffer_impl(copy)
    }

    fn copy_buffer_to_image(&mut self, copy: &BufferImageCopy) {
        self.copy_buffer_to_image_impl(copy)
    }

    fn copy_image_to_buffer(&mut self, copy: &BufferImageCopy) {
        self.copy_image_to_buffer_impl(copy)
    }

    fn copy_image_to_image(&mut self, copy: &ImageCopy) {
        self.copy_image_to_image_impl(copy)
    }

    fn clear_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        self.clear_buffer_impl(buffer, offset, size)
    }

    // --- render scope ---

    fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) {
        self.begin_render_pass_impl(desc)
    }

    fn end_render_pass(&mut self) {
        self.end_render_pass_impl()
    }

    fn set_viewport(&mut self, viewport: &Viewport) {
        self.set_viewport_impl(viewport)
    }

    fn set_scissor(&mut self, area: &Rect2d) {
        self.set_scissor_impl(area)
    }

    fn set_stencil_reference(&mut self, reference: u32) {
        self.set_stencil_reference_impl(reference)
    }

    fn bind_graphics_pipeline(&mut self, pipeline: GraphicsPipelineHandle) {
        self.bind_graphics_pipeline_impl(pipeline)
    }

    fn bind_index_buffer(&mut self, buffer: BufferHandle, offset: u64, format: IndexFormat) {
        self.bind_index_buffer_impl(buffer, offset, format)
    }

    fn bind_group(
        &mut self,
        index: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) {
        self.bind_group_impl(index, group, dynamic_offsets, layout)
    }

    fn push_constants(
        &mut self,
        stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) {
        self.push_constants_impl(stages, offset, data, layout)
    }

    // --- draws ---

    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        self.draw_impl(vertices, instances)
    }

    fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
        self.draw_indexed_impl(indices, base_vertex, instances)
    }

    fn draw_indirect(&mut self, draw: &DrawIndirect) {
        self.draw_indirect_impl(draw)
    }

    fn draw_indexed_indirect(&mut self, draw: &DrawIndirect) {
        self.draw_indexed_indirect_impl(draw)
    }

    fn draw_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.draw_indirect_count_impl(draw)
    }

    fn draw_indexed_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.draw_indexed_indirect_count_impl(draw)
    }

    fn draw_mesh_tasks(&mut self, x: u32, y: u32, z: u32) {
        self.draw_mesh_tasks_impl(x, y, z)
    }

    fn draw_mesh_tasks_indirect(&mut self, draw: &DrawIndirect) {
        self.draw_mesh_tasks_indirect_impl(draw)
    }

    // --- compute scope ---

    fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) {
        self.begin_compute_pass_impl(desc)
    }

    fn end_compute_pass(&mut self) {
        self.end_compute_pass_impl()
    }

    fn bind_compute_pipeline(&mut self, pipeline: ComputePipelineHandle) {
        self.bind_compute_pipeline_impl(pipeline)
    }

    fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        self.dispatch_impl(x, y, z)
    }

    fn dispatch_indirect(&mut self, args: BufferHandle, offset: u64) {
        self.dispatch_indirect_impl(args, offset)
    }

    // --- queries ---

    fn reset_query_set(&mut self, set: QuerySetHandle, range: Range<u32>) {
        self.reset_query_set_impl(set, range)
    }

    fn resolve_query_set(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) {
        self.resolve_query_set_impl(set, range, dst, dst_offset)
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
