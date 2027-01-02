//! [`MetalCommandEncoder`]: real recording into an `MTLCommandBuffer` — render
//! passes, compute passes, blit copies, and the encoder boundary a barrier
//! becomes.
//!
//! # A render pass, not a blit clear
//!
//! The backend's bring-up started at "clear", and the cheap way to satisfy it
//! would be a blit that fills a texture.
//! [`begin_render_pass`](CommandEncoder::begin_render_pass) instead builds a
//! real `MTLRenderPassDescriptor` and opens a real `MTLRenderCommandEncoder`,
//! so the clear happens because the pass *loads that way* — which is what
//! exercises the attachment table, the load and store actions and the clear
//! value, all of which the triangle rung is then built on top of. A pass opened
//! and immediately closed is a clear.
//!
//! # One `MTLCommandBuffer` per encoder, taken at construction
//!
//! Metal has no record-then-submit split: an `MTLCommandBuffer` comes from the
//! queue already recording, and `commit` *is* the submission. So the encoder
//! takes its command buffer in
//! [`Device::create_command_encoder`](crcbl_hal::Device::create_command_encoder)
//! and [`finish`](CommandEncoder::finish) hands it to the device's table rather
//! than building anything. That has one visible consequence the seam does not
//! otherwise imply: **the command buffer exists from the moment the encoder
//! does**, so a queue with its uncommitted-buffer limit reached blocks in
//! `create_command_encoder` rather than at submit.
//!
//! # Only one Metal encoder may be open at a time
//!
//! Metal raises if a second encoder is created while one is still encoding, and
//! an Objective-C exception crossing into Rust aborts the process. So this type
//! owns exactly one [`Open`] encoder and closes it before opening another:
//! copies open a blit encoder and keep it, a render or compute pass closes the
//! blit encoder first, and [`finish`](CommandEncoder::finish) closes whatever is
//! left. A copy recorded *inside* a pass is refused with
//! [`HalError::InvalidDescriptor`] rather than being allowed to raise — the
//! seam already forbids it ("copies, barriers and query writes are legal only
//! outside any pass"), so this is a caller bug being caught, not a restriction
//! this backend invents.
//!
//! **A pass owns its encoder for exactly its own length.**
//! [`begin_compute_pass`](CommandEncoder::begin_compute_pass) creates one and
//! [`end_compute_pass`](CommandEncoder::end_compute_pass) closes it; a render
//! pass has the same *lifetime* and reaches it the other way round, which the
//! next section is about. Either way pipeline state, argument tables and the
//! seam's scope rules line up with Metal's, since every one of those dies with
//! `endEncoding`.
//!
//! # A render pass is recorded, then encoded at `end_render_pass`
//!
//! [`begin_render_pass`](CommandEncoder::begin_render_pass) builds the
//! `MTLRenderPassDescriptor` — which is where every attachment handle is
//! resolved and every bound checked, so **a bad descriptor still fails there** —
//! and then opens no encoder at all. Each command the pass records becomes a
//! [`RenderCommand`] in a list, and
//! [`end_render_pass`](CommandEncoder::end_render_pass) creates the
//! `MTLRenderCommandEncoder` and replays the list into it in order.
//!
//! **Every other check keeps its original timing too**, because a recorded
//! command carries only values that have already been validated: handles are
//! resolved, ranges are checked and refusals are recorded at the moment the
//! seam call arrives, exactly as they were when the same call encoded straight
//! through. What is deferred is the Objective-C message send and nothing else,
//! so the Metal calls a pass makes — and the order it makes them in — are the
//! ones a straight-through encoder would have made.
//!
//! The one thing that does move is the failure Metal reports by handing back a
//! nil encoder, which is a [`HalError::DeviceLost`] raised at
//! `end_render_pass` instead of at `begin_render_pass`. Both are before
//! [`finish`](CommandEncoder::finish), which is where the seam observes it.
//!
//! **Why defer at all**, since the straight-through form was simpler:
//! [`draw_indirect_count`](CommandEncoder::draw_indirect_count) takes its count
//! from GPU memory, and the only thing on this backend that can read one is a
//! *compute kernel* — which must run **before** the render encoder the seam
//! calls that verb inside was opened, because what it writes is what the pass
//! then draws from. A backend that has already opened the encoder cannot reach
//! backwards to do that; one that has only a list of commands can.
//!
//! That is what [`RenderRecording::prologue`] holds and what
//! [`encode_render_pass`](MetalCommandEncoder::encode_render_pass) encodes
//! first: a compute encoder, opened and ended, and only then the render
//! encoder. `crcbl_mtl::indirect_count` carries the design and the three
//! attempts at an indirect command buffer that lost to it.
//!
//! # A barrier is an encoder boundary
//!
//! See [`pipeline_barrier`](CommandEncoder::pipeline_barrier). Metal tracks
//! hazards between encoders for tracked resources, which is every resource this
//! backend allocates, so the seam's barrier does not translate into a *call* —
//! it translates into the encoder split that makes Metal's tracking apply.
//!
//! # Failures are recorded and reported at `finish`
//!
//! Every recording method returns `()`, so a bad handle or an
//! impossible-to-express region has nowhere to go until
//! [`finish`](CommandEncoder::finish). The first failure is kept and every
//! later command dropped, exactly as `crcbl-vk` does, because a command buffer
//! that submits with commands silently missing is far worse than one that
//! refuses to be built.

use core::ops::Range;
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
    IndexFormat,
    PipelineLayoutHandle,
    QuerySetHandle,
    Rect2d,
    RenderPassDesc,
    ShaderStages,
    Viewport,
};
use objc2::rc::{
    Retained,
    autoreleasepool,
};
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlitCommandEncoder,
    MTLCommandBuffer,
    MTLCommandEncoder as _,
    MTLComputeCommandEncoder,
};

#[cfg(doc)]
use crate::render_arguments::RenderArguments;

#[cfg(doc)]
use self::replay::RenderReplay;

use self::render::RenderRecording;
use self::replay::RenderCommand;
use crate::bind_cache::BindCache;
use crate::binding_mask::BindingMask;
use crate::device::{
    CommandBufferEntry,
    DeviceInner,
    QuerySetRaw,
};

mod bindings;
mod compute;
mod copies;
mod draws;
mod queries;
mod render;
mod replay;

/// What a command buffer and its encoders are called when the seam gave no
/// label, and the name the copy encoder always carries.
///
/// **This is not cosmetic.** A GPU fault names the encoder that caused it by
/// its label — see `crcbl_mtl::fault` — and an encoder that was never labelled
/// reports an empty string, which turns a report naming the culprit back into a
/// list of blanks. [`RenderPassDesc::label`] is optional and the copy encoder is
/// this backend's own object that no seam call ever names, so these three are
/// the floor beneath every label a caller does supply.
const UNLABELLED_COMMAND_BUFFER: &str = "crcbl command buffer";
/// See [`UNLABELLED_COMMAND_BUFFER`].
const UNLABELLED_RENDER_PASS: &str = "crcbl render pass";
/// See [`UNLABELLED_COMMAND_BUFFER`].
const UNLABELLED_COMPUTE_PASS: &str = "crcbl compute pass";
/// See [`UNLABELLED_COMMAND_BUFFER`].
const COPY_ENCODER: &str = "crcbl copies";
/// The compute encoder a count-limited draw's prologue runs on. See
/// [`UNLABELLED_COMMAND_BUFFER`] for why this backend's own encoders are named
/// at all: a fault report identifies the culprit by its label, and this encoder
/// belongs to no pass the caller ever named.
const PACK_PASS: &str = "crcbl indirect-count args";
/// The buffer that prologue packs into. See [`PACK_PASS`].
const PACK_BUFFER: &str = "crcbl indirect-count packed args";

/// The one Metal encoder that may be open on the command buffer — or, for a
/// render pass, the commands that will become one.
enum Open {
    /// Nothing is encoding; the command buffer will accept a new encoder.
    None,
    /// A blit encoder, kept open across consecutive copies.
    Blit(Retained<ProtocolObject<dyn MTLBlitCommandEncoder>>),
    /// A render pass under record. No Metal encoder exists yet; see the module
    /// docs.
    Render(RenderRecording),
    /// A compute pass.
    Compute(Retained<ProtocolObject<dyn MTLComputeCommandEncoder>>),
}

impl Open {
    /// The open encoder as the base protocol, for the calls they all share.
    ///
    /// `None` for a recording render pass as well as for nothing at all: there
    /// is no Metal object to send to yet, and a caller that has something to
    /// say to the pass records it instead. Both callers below check for
    /// [`Open::Render`] first, and this returning `None` for it is what keeps a
    /// missed check from quietly reaching the wrong encoder.
    fn as_encoder(&self) -> Option<&ProtocolObject<dyn objc2_metal::MTLCommandEncoder>> {
        match self {
            Self::None | Self::Render(_) => None,
            Self::Blit(encoder) => Some(ProtocolObject::from_ref(&**encoder)),
            Self::Compute(encoder) => Some(ProtocolObject::from_ref(&**encoder)),
        }
    }
}

/// Records into one `MTLCommandBuffer`.
pub(crate) struct MetalCommandEncoder {
    device: Arc<DeviceInner>,
    /// `None` only when `MTLCommandQueue::commandBuffer` returned nil, which is
    /// recorded in `failed` at the same moment.
    raw: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    open: Open,
    /// Bumped every time an encoder is opened, so a debug group pushed on one
    /// encoder is never popped on the next.
    epoch: u64,
    /// The first failure, reported by `finish`. Every later command is dropped.
    failed: Option<HalError>,
    /// Whether the seam thinks a render or compute pass is open.
    ///
    /// Both track a scope that [`Open`] also has an encoder for; they are
    /// separate because the seam's rules are about the *pass* — a copy inside
    /// one is refused whether or not an encoder happens to be open, and a pass
    /// left open at `finish` is an error rather than something to close
    /// quietly.
    in_render_pass: bool,
    in_compute_pass: bool,
    /// Open debug groups, innermost last, and which of Metal's two stacks each
    /// went on. See [`crate::pass::Labels`].
    labels: crate::pass::Labels,
    /// Whether the open render pass pushed a label of its own.
    render_pass_label: bool,
    /// Whether the open compute pass pushed a label of its own.
    compute_pass_label: bool,
    /// The topology of the bound graphics pipeline, which Metal takes at the
    /// draw call rather than in the pipeline object.
    ///
    /// `None` means nothing is bound. It is cleared by [`Self::close_open`]
    /// along with the encoder, because a render encoder's pipeline state does
    /// not survive `endEncoding` — keeping it would let a draw in the *next*
    /// pass proceed with no pipeline set and let Metal raise.
    bound_primitive: Option<objc2_metal::MTLPrimitiveType>,
    /// The two threadgroup sizes of the bound **mesh** pipeline, which Metal
    /// takes at the draw call rather than in the pipeline object.
    ///
    /// `None` means the bound pipeline is a raster one, or that nothing is
    /// bound — the seam gives both kinds one handle type, so this is also what
    /// [`draw_mesh_tasks`](CommandEncoder::draw_mesh_tasks) checks before
    /// making a call Metal would answer by raising. Cleared by
    /// [`Self::close_open`] with [`Self::bound_primitive`] and for the same
    /// reason.
    bound_mesh: Option<crate::pipeline::MeshThreadgroups>,
    /// The threadgroup size of the bound compute pipeline, which Metal takes at
    /// the dispatch call rather than in the pipeline object.
    ///
    /// The compute half of [`Self::bound_primitive`], and cleared by
    /// [`Self::close_open`] for the same reason: an `MTLComputeCommandEncoder`
    /// loses its pipeline state at `endEncoding`, so a dispatch in the next
    /// pass must not inherit the previous pass's number.
    bound_threads: Option<objc2_metal::MTLSize>,
    /// Metal drops timestamp writes if no dispatch executes on the encoder.
    timed_compute_empty: bool,
    /// The index buffer an indexed draw will read, which Metal takes at the
    /// draw call rather than as encoder state.
    ///
    /// Unlike [`Self::bound_primitive`] this **survives** [`Self::close_open`],
    /// and `crcbl_mtl::draw` argues why: there is no Metal state to lose, so
    /// keeping it is what makes the binding behave the way Vulkan's does.
    index: Option<crate::draw::IndexBinding>,
    /// The push-constant block as it stands on the open encoder.
    ///
    /// `setBytes:length:atIndex:` replaces the whole argument, so a seam write
    /// of part of the block has to be re-sent with the rest of it;
    /// `crcbl_mtl::argument` holds the splice and argues the shape.
    ///
    /// Cleared by [`Self::close_open`] alongside [`Self::bound_primitive`] and
    /// for the same reason: an encoder's argument tables do not survive
    /// `endEncoding`, so carrying the shadow into the next pass would let a
    /// dispatch there proceed with a block Metal no longer holds.
    push_constants: Option<crate::argument::Shadow>,
    /// What the open **compute** encoder's argument tables already hold, so a
    /// `set*` that would change nothing is not made. See
    /// [`crate::bind_cache`].
    ///
    /// Only the compute encoder's, because that is the only encoder whose
    /// lifetime this type owns: a render pass is recorded rather than encoded,
    /// and [`Self::encode_render_pass`] keeps a cache of its own beside the
    /// `MTLRenderCommandEncoder` it opens and ends there. Cleared by
    /// [`Self::close_open`] with [`Self::push_constants`], and for the same
    /// reason.
    binds: BindCache,
    /// The bound **compute** pipeline's [`BindingMask`], or
    /// [`BindingMask::none`] before one is bound.
    ///
    /// The compute half of what [`RenderReplay`] keeps for a render pass, and
    /// here rather than there for [`Self::binds`]'s reason exactly: a compute
    /// pass is encoded as the seam calls arrive, so its state lives as long as
    /// the encoder this type owns. Cleared by [`Self::close_open`] alongside
    /// [`Self::bound_threads`].
    compute_mask: BindingMask,
    /// The compute pass's bind groups in force, one per slot, in the order
    /// their binds were issued — [`RenderArguments`] argues why they are
    /// kept, and the argument is the seam's rather than the render encoder's.
    ///
    /// The bindings are **owned** here where the render side borrows them from
    /// the recorded command, because there is no recording: `bind_group`
    /// resolves them, encodes them and would otherwise drop them.
    compute_groups: Vec<(u32, Vec<crate::binding::BoundBinding>, BindingMask)>,
    // No autorelease pool is stored here: the lifetime rule is on the
    // `impl Device for MetalDevice` doc in `crate::device::seam`, and this
    // type follows it. Calls that send a Metal message open one inside that
    // call; some wrappers also open one for calls that only record state.
    /// Query sets this recording named, in first-use order, carried to
    /// `finish` so submission can move their `last_submission`.
    ///
    /// Only calls that actually encode a GPU operation on the set are here:
    /// a timestamped pass, a visibility reset, a resolve. A counter reset is
    /// a no-op on Metal and names nothing. Identity is the Metal object's
    /// address; `crcbl-dx12` tracks its heaps and `crcbl-vk` its query pools
    /// the same way.
    query_sets: Vec<QuerySetRaw>,
}

impl core::fmt::Debug for MetalCommandEncoder {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MetalCommandEncoder")
            .field("failed", &self.failed.is_some())
            .field("in_render_pass", &self.in_render_pass)
            .finish_non_exhaustive()
    }
}

// SAFETY: `MTLCommandBuffer` and the encoder protocols are the objects
// `objc2-metal` deliberately leaves unmarked — Apple documents a command buffer
// and its encoders as usable from one thread at a time and *not* safe to encode
// into concurrently — and the seam requires this type to be `Send + Sync`
// through `HalThreadSafe`. Both halves are discharged by the trait's own shape
// rather than by a promise:
//
// * **Every recording method takes `&mut self`.** Two threads cannot hold `&mut`
//   to one encoder, so "one thread at a time" is enforced by the borrow checker,
//   which is exactly the discharge `crcbl_hal::command` describes for Vulkan's
//   identical external-synchronisation rule.
// * **`&self` can do nothing to the Metal objects.** The only method taking
//   `&self` is `Debug::fmt`, which reads two Rust-side flags and touches no
//   Objective-C object at all, so sharing a reference across threads exposes no
//   Metal call.
// * Retain and release are atomic in the Objective-C runtime, so moving the
//   `Retained` pointers between threads and dropping them on another is sound
//   on its own. That covers the recorded [`RenderCommand`]s as well: they hold
//   `Retained` pointers and nothing else that is not plain data, and they are
//   only ever read back through the same `&mut self`.
unsafe impl Send for MetalCommandEncoder {}
// SAFETY: as above.
unsafe impl Sync for MetalCommandEncoder {}

impl MetalCommandEncoder {
    pub(crate) fn new(device: Arc<DeviceInner>, desc: &CommandEncoderDesc<'_>) -> Self {
        let mut encoder = Self {
            device,
            raw: None,
            open: Open::None,
            epoch: 0,
            failed: None,
            in_render_pass: false,
            in_compute_pass: false,
            labels: crate::pass::Labels::default(),
            render_pass_label: false,
            compute_pass_label: false,
            bound_primitive: None,
            bound_mesh: None,
            bound_threads: None,
            timed_compute_empty: false,
            index: None,
            push_constants: None,
            binds: BindCache::default(),
            compute_mask: BindingMask::none(),
            compute_groups: Vec::new(),
            query_sets: Vec::new(),
        };
        // The queue is checked before the command buffer is taken, so a handle
        // belonging to another device is reported as the crossing it is rather
        // than being answered with a working encoder on the wrong device.
        if let Err(error) = encoder.device.check_queue(desc.queue) {
            encoder.failed = Some(error);
            return encoder;
        }
        // Through `crcbl_mtl::fault`, which is what asks Metal for per-encoder
        // status on a fault. Every command buffer this backend creates goes
        // through it, because the one that skipped it is the one that faults.
        let Some(raw) = crate::fault::command_buffer(
            &encoder.device.queue,
            desc.label.unwrap_or(UNLABELLED_COMMAND_BUFFER),
        ) else {
            encoder.failed = Some(HalError::DeviceLost(
                "MTLCommandQueue::commandBufferWithDescriptor: returned nil".to_string(),
            ));
            return encoder;
        };
        encoder.raw = Some(raw);
        encoder
    }

    /// Whether *new* commands may be recorded.
    fn ok(&self) -> bool {
        self.failed.is_none() && self.raw.is_some()
    }

    /// Records the first failure and drops every later command.
    fn fail(&mut self, error: HalError) {
        if self.failed.is_none() {
            crcbl_core::log::error!("crcbl-mtl: command recording failed: {error}");
            self.failed = Some(error);
        }
    }

    /// Closes whatever encoder is open, leaving the command buffer ready to
    /// accept another — and, for a render pass, *encodes* it first.
    ///
    /// Called before every encoder change *and* by `finish`, because
    /// `MTLCommandBuffer::commit` with an encoder still encoding raises.
    ///
    /// A recording render pass is replayed here rather than only in
    /// `end_render_pass`, so that every path which used to end a render encoder
    /// still produces one: `finish` with a pass left open, and `drop` on an
    /// encoder that was never finished. The second makes no difference to
    /// anything observable — a command buffer that is never committed executes
    /// nothing whatever is in it — and it is done anyway, because "sometimes we
    /// encode the pass and sometimes we do not" is a second rule to keep in
    /// step with the first.
    fn close_open(&mut self) {
        autoreleasepool(|_| self.close_open_inner());
    }

    fn close_open_inner(&mut self) {
        match core::mem::replace(&mut self.open, Open::None) {
            Open::None => {}
            Open::Blit(encoder) => encoder.endEncoding(),
            Open::Compute(encoder) => {
                if self.timed_compute_empty && self.ok() {
                    match self.device.timestamp_noop() {
                        Ok(pipeline) => {
                            encoder.setComputePipelineState(&pipeline);
                            let one = objc2_metal::MTLSize {
                                width: 1,
                                height: 1,
                                depth: 1,
                            };
                            encoder.dispatchThreadgroups_threadsPerThreadgroup(one, one);
                        }
                        Err(error) => self.fail(error),
                    }
                }
                encoder.endEncoding();
            }
            Open::Render(recording) => self.encode_render_pass(&recording),
        }
        // Pipeline state and argument tables belong to the encoder that is
        // going away; see `bound_primitive`, `bound_mesh`, `bound_threads` and
        // `push_constants`.
        self.bound_primitive = None;
        self.bound_mesh = None;
        self.bound_threads = None;
        self.timed_compute_empty = false;
        self.push_constants = None;
        self.binds.reset();
        // The pipeline state and the bind groups in force go with the encoder
        // for `binds`'s reason: an `MTLComputeCommandEncoder` loses both at
        // `endEncoding`, so a dispatch in the next pass must not inherit
        // either.
        self.compute_mask = BindingMask::none();
        self.compute_groups.clear();
    }

    fn begin_debug_label_impl(&mut self, label: &str) {
        if !self.ok() {
            return;
        }
        let epoch = self.epoch;
        let name = NSString::from_str(label);
        let placement = if self.recording() {
            self.record(RenderCommand::PushDebugGroup(name));
            crate::pass::Placement::Encoder
        } else if let Some(encoder) = self.open.as_encoder() {
            encoder.pushDebugGroup(&name);
            crate::pass::Placement::Encoder
        } else {
            let Some(raw) = self.raw.as_ref() else {
                return;
            };
            raw.pushDebugGroup(&name);
            crate::pass::Placement::CommandBuffer
        };
        self.labels.push(placement, epoch);
    }

    fn end_debug_label_impl(&mut self) {
        // Popped whether or not recording has failed: `finish` drains this
        // stack, and a push that is never matched leaves the capture tool's
        // tree open around every later command.
        let epoch = self.epoch;
        let Some(placement) = self.labels.pop(epoch) else {
            return;
        };
        match placement {
            crate::pass::Placement::CommandBuffer => {
                if let Some(raw) = self.raw.as_ref() {
                    raw.popDebugGroup();
                }
            }
            // The epoch matched, so no *new* encoder has been opened since the
            // push — but the one it went on may have been closed without a
            // successor, and then there is nothing to pop it off.
            crate::pass::Placement::Encoder => {
                if self.recording() {
                    self.record(RenderCommand::PopDebugGroup);
                } else if let Some(encoder) = self.open.as_encoder() {
                    encoder.popDebugGroup();
                }
            }
        }
    }

    fn insert_debug_marker_impl(&mut self, label: &str) {
        if !self.ok() {
            return;
        }
        let name = NSString::from_str(label);
        if self.recording() {
            self.record(RenderCommand::InsertDebugSignpost(name));
        } else if let Some(encoder) = self.open.as_encoder() {
            encoder.insertDebugSignpost(&name);
        }
    }
}

impl CommandEncoder for MetalCommandEncoder {
    // --- debug ---

    /// Opens a named region, on whichever object is currently encoding.
    ///
    /// Metal has two debug-group stacks rather than one:
    /// `MTLCommandBuffer::pushDebugGroup:` for the space between encoders and
    /// `MTLCommandEncoder::pushDebugGroup:` for the space inside one. A group
    /// pushed on an encoder ends when that encoder does, whatever this trait's
    /// caller intended, so [`crate::pass::Labels`] records which stack each push
    /// went on and `end_debug_label` pops it there — never on the encoder that
    /// happens to be open by then.
    ///
    /// A group opened **inside a render pass** is one of the encoder's, and
    /// becomes a recorded command like every other call the pass makes.
    fn begin_debug_label(&mut self, label: &str) {
        autoreleasepool(|_| self.begin_debug_label_impl(label));
    }

    fn end_debug_label(&mut self) {
        autoreleasepool(|_| self.end_debug_label_impl());
    }

    /// Inserts a zero-width marker.
    ///
    /// Metal puts `insertDebugSignpost:` on the *encoder* and gives the command
    /// buffer no equivalent, so a marker recorded between encoders has nowhere
    /// to go and is dropped — which is what the seam permits for debug
    /// instrumentation ("accepted and dropped … degrades, it does not break").
    fn insert_debug_marker(&mut self, label: &str) {
        autoreleasepool(|_| self.insert_debug_marker_impl(label));
    }

    // --- sync ---

    /// Ends the open encoder, which is what a barrier *is* on Metal.
    ///
    /// # The decision, and what would make it wrong
    ///
    /// Metal has no `vkCmdPipelineBarrier`. What it has is **automatic hazard
    /// tracking between encoders**: for a resource whose
    /// `MTLResource::hazardTrackingMode` is
    /// [`Tracked`](objc2_metal::MTLHazardTrackingMode::Tracked), the driver
    /// inserts the dependency itself when one encoder writes what a later
    /// encoder reads. Every resource this backend allocates is tracked —
    /// `newBufferWithLength:options:` and `newTextureWithDescriptor:` default to
    /// it, and `conv::resource_options` never sets
    /// `MTLResourceHazardTrackingModeUntracked`, which
    /// `every_resource_is_hazard_tracked` asserts on real objects rather than on
    /// paper.
    ///
    /// So the translation of [`Barriers`] is not a call. It is the **encoder
    /// boundary** that makes the tracking apply, and this closes the open blit
    /// encoder to create one. Leaving the encoder open instead would put two
    /// copies with a hazard between them inside a single blit encoder, which is
    /// precisely the case the inter-encoder tracking does not cover.
    ///
    /// The states themselves are read and dropped, and that is correct rather
    /// than lazy: Metal has no image layouts, so [`ResourceState`] has no
    /// per-resource expansion to make, and the seam's own module docs say a
    /// backend expands a state into "a Vulkan `sync2` triple, a DX12 state, **a
    /// Metal fence, or nothing at all**".
    ///
    /// **Three things would break this**, and all three are additions rather
    /// than accidents:
    ///
    /// 1. **Sub-allocating from an `MTLHeap`, or reaching resources through an
    ///    argument buffer.** Both are `MTLHazardTrackingModeUntracked` or
    ///    invisible to the encoder, and Metal inserts nothing for them — which
    ///    is what `useResource:usage:` and `MTLFence` exist for. The binding
    ///    path deliberately introduced neither: `crcbl_mtl::binding` binds
    ///    argument-table slots directly, which Metal both makes resident and
    ///    hazard-tracks, so this argument survives it intact. Whatever adds
    ///    argument buffers there must turn this into
    ///    `updateFence:`/`waitForFence:` pairs.
    /// 2. **`MTLParallelRenderCommandEncoder`.** Its sub-encoders are not
    ///    ordered against one another, so "between encoders" stops meaning
    ///    "before and after".
    /// 3. **A barrier inside a pass.** Metal's within-encoder ordering needs
    ///    `memoryBarrierWithScope:` instead, and this method cannot reach for it
    ///    because it does not know it is inside one. The seam forbids the case
    ///    outright, [`crcbl_hal::null`] fails the render graph's own suite on
    ///    it, and this backend leaves the render encoder alone rather than
    ///    guessing.
    ///
    /// [`ResourceState`]: crcbl_hal::ResourceState
    fn pipeline_barrier(&mut self, _barriers: &Barriers<'_>) {
        if !self.ok() || self.in_render_pass || self.in_compute_pass {
            return;
        }
        self.close_open();
    }

    // --- copies ---

    fn copy_buffer_to_buffer(&mut self, copy: &BufferCopy) {
        autoreleasepool(|_| self.copy_buffer_to_buffer_impl(copy))
    }

    fn copy_buffer_to_image(&mut self, copy: &BufferImageCopy) {
        autoreleasepool(|_| self.copy_buffer_to_image_impl(copy))
    }

    fn copy_image_to_buffer(&mut self, copy: &BufferImageCopy) {
        autoreleasepool(|_| self.copy_image_to_buffer_impl(copy))
    }

    fn copy_image_to_image(&mut self, copy: &ImageCopy) {
        autoreleasepool(|_| self.copy_image_to_image_impl(copy))
    }

    /// Zeroes a buffer range with `fillBuffer:range:value:`.
    ///
    /// **Metal's fill repeats a byte, not a word**, which is the reason the
    /// seam's verb has no `value` to refuse: a `u32` whose four bytes are not
    /// identical had no Metal encoding at all, so this backend used to reject
    /// most of them rather than fill with the low byte and leave a caller to
    /// find out from a corrupt indirect count. Zero is the same byte four times
    /// over, so the verb that is left encodes exactly on every device — which
    /// is why
    /// [`Capability::BufferFillZero`](crcbl_hal::Capability::BufferFillZero)
    /// is answered `Yes` here with nothing withheld.
    ///
    /// # The one refusal left
    ///
    /// A range running past the end of the buffer is the caller's arithmetic,
    /// so it is [`HalError::InvalidDescriptor`] naming the range: no fallback
    /// would help, and the same call with a smaller `size` works. An empty
    /// range is not an error — it encodes nothing and returns.
    fn clear_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        autoreleasepool(|_| self.clear_buffer_impl(buffer, offset, size))
    }

    // --- render scope ---

    /// Opens a render pass, which on Metal is a descriptor plus an encoder.
    ///
    /// # `render_area` becomes a scissor, and that is a real difference
    ///
    /// Metal's `MTLRenderPassDescriptor` has **no render-area rectangle**.
    /// `renderTargetWidth`/`renderTargetHeight` are an origin-anchored *size
    /// limit* on the whole pass rather than Vulkan's `renderArea`, and they
    /// cannot express an offset at all. So the seam's
    /// [`RenderPassDesc::render_area`] is applied as the render encoder's
    /// scissor rectangle, which bounds draws exactly as Vulkan's render area
    /// does.
    ///
    /// What that leaves different, stated rather than hidden: **a
    /// [`LoadOp::Clear`](crcbl_hal::LoadOp::Clear) on Metal clears the whole
    /// attachment**, where Vulkan clears only the render area. The seam
    /// documents `render_area` as "usually the full attachment size" and the
    /// render graph always passes exactly that, so nothing above the seam
    /// depends on the difference today; a caller that wanted a partial clear
    /// would need one this backend cannot give it.
    fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) {
        autoreleasepool(|_| self.begin_render_pass_impl(desc))
    }

    fn end_render_pass(&mut self) {
        autoreleasepool(|_| self.end_render_pass_impl())
    }

    fn set_viewport(&mut self, viewport: &Viewport) {
        self.set_viewport_impl(viewport)
    }

    fn set_scissor(&mut self, rect: &Rect2d) {
        self.set_scissor_impl(rect)
    }

    fn set_stencil_reference(&mut self, reference: u32) {
        self.set_stencil_reference_impl(reference)
    }

    /// Sets the pipeline state, **and the rasteriser state Metal keeps on the
    /// encoder rather than in the pipeline object**.
    ///
    /// **The stencil reference is the one encoder call a bind must not make.**
    /// It is pass state on the seam, set only by
    /// [`set_stencil_reference`](crcbl_hal::CommandEncoder::set_stencil_reference),
    /// and `GraphicsPipelineDesc` carries no field for it to replay.
    ///
    /// Outside a render pass this is a caller error rather than a no-op: there
    /// is no Metal object to hold the state, so silently dropping it would mean
    /// the following draw used none of it.
    fn bind_graphics_pipeline(&mut self, pipeline: GraphicsPipelineHandle) {
        self.bind_graphics_pipeline_impl(pipeline)
    }

    /// Records which buffer a later indexed draw reads, because Metal takes it
    /// at the draw rather than as encoder state.
    ///
    /// Both consequences are argued in `crcbl_mtl::draw`: this is legal outside
    /// a render pass, and the binding survives a pass boundary the way Vulkan's
    /// does.
    fn bind_index_buffer(&mut self, buffer: BufferHandle, offset: u64, format: IndexFormat) {
        autoreleasepool(|_| self.bind_index_buffer_impl(buffer, offset, format))
    }

    /// Sets one bind group's resources on the open encoder, whichever kind of
    /// pass it belongs to.
    ///
    /// **The open pass is what decides the bind point** — the seam has no
    /// compute-vs-graphics parameter here, and the scope is the only signal a
    /// backend gets.
    ///
    /// Outside a pass this is a caller error rather than a no-op, for the
    /// reason [`bind_graphics_pipeline`](CommandEncoder::bind_graphics_pipeline)
    /// gives: Metal keeps argument tables on the encoder, so there is nowhere
    /// to record the binding and the following draw or dispatch would use none
    /// of it.
    fn bind_group(
        &mut self,
        slot: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) {
        autoreleasepool(|_| self.bind_group_impl(slot, group, dynamic_offsets, layout))
    }

    /// Sends the push-constant block through `setBytes:length:atIndex:`, at the
    /// buffer index the pipeline layout placed it at.
    ///
    /// **The caller's `stages` are not consulted; the layout's are.** Metal's
    /// argument tables are per stage and each has its own selector — vertex,
    /// fragment, and the compute encoder's unqualified one — so which of them a
    /// write reaches has to be decided by something, and the range the layout
    /// declared is the only side that also decided the index. `crcbl-vk` passes
    /// the layout's mask rather than the caller's for a related reason:
    /// `vkCmdPushConstants` demands the declared one. A layout naming only
    /// [`ShaderStages::COMPUTE`] therefore writes nothing in a render pass,
    /// which is exactly what `crcbl_mtl::binding`'s `apply` does with a
    /// compute-only binding.
    ///
    /// **Outside a pass this is a caller error rather than a no-op**, for the
    /// reason [`bind_group`](CommandEncoder::bind_group) gives: Metal keeps its
    /// argument tables on the encoder, so there is nowhere to record the write
    /// and the following draw or dispatch would not see it.
    fn push_constants(
        &mut self,
        _stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) {
        autoreleasepool(|_| self.push_constants_impl(_stages, offset, data, layout))
    }

    // --- draws ---

    /// `drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:`.
    ///
    /// # The topology comes from the pipeline, and there must be one
    ///
    /// With nothing bound there is no topology and no pipeline state, and
    /// Metal answers that by raising — which aborts the process — so it is
    /// refused here while it is still an error a caller can catch.
    ///
    /// An empty vertex or instance range draws nothing and is not an error: the
    /// seam's ranges are half-open and `0..0` is a legitimate "no work this
    /// frame" a culling pass produces.
    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        self.draw_impl(vertices, instances)
    }

    /// `drawIndexedPrimitives:…:baseVertex:baseInstance:`, with the index
    /// buffer [`bind_index_buffer`](CommandEncoder::bind_index_buffer)
    /// recorded.
    ///
    /// An indexed draw with no index buffer bound is refused rather than left
    /// to Metal, which has no nil to pass — `indexBuffer` is a non-optional
    /// argument of the selector, so there is no call to make at all.
    fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
        self.draw_indexed_impl(indices, base_vertex, instances)
    }

    fn draw_indirect(&mut self, draw: &DrawIndirect) {
        autoreleasepool(|_| self.draw_indirect_impl(draw))
    }

    fn draw_indexed_indirect(&mut self, draw: &DrawIndirect) {
        autoreleasepool(|_| self.draw_indexed_indirect_impl(draw))
    }

    fn draw_indirect_count(&mut self, draw: &DrawIndirectCount) {
        autoreleasepool(|_| self.draw_indirect_count_impl(draw))
    }

    fn draw_indexed_indirect_count(&mut self, draw: &DrawIndirectCount) {
        autoreleasepool(|_| self.draw_indexed_indirect_count_impl(draw))
    }

    /// `drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:`.
    ///
    /// The seam's `x`, `y` and `z` are **threadgroups**, not threads — Vulkan's
    /// rule for `vkCmdDrawMeshTasksEXT`, D3D12's for `DispatchMesh` and Metal's
    /// for this call, which is why the seam adopted it and why the three agree
    /// argument for argument.
    ///
    /// A draw with **no mesh pipeline bound is refused**, and a raster one
    /// counts as none: the seam gives both kinds one
    /// [`GraphicsPipelineHandle`] deliberately (`crcbl_hal::MeshPipelineDesc`
    /// argues it), so this is the one place the pairing can be checked, and
    /// Metal's answer to the mismatch is a raise — which aborts the process.
    fn draw_mesh_tasks(&mut self, x: u32, y: u32, z: u32) {
        self.draw_mesh_tasks_impl(x, y, z)
    }

    fn draw_mesh_tasks_indirect(&mut self, draw: &DrawIndirect) {
        autoreleasepool(|_| self.draw_mesh_tasks_indirect_impl(draw))
    }

    // --- compute scope ---

    fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) {
        autoreleasepool(|_| self.begin_compute_pass_impl(desc))
    }

    fn end_compute_pass(&mut self) {
        autoreleasepool(|_| self.end_compute_pass_impl())
    }

    fn bind_compute_pipeline(&mut self, pipeline: ComputePipelineHandle) {
        autoreleasepool(|_| self.bind_compute_pipeline_impl(pipeline))
    }

    fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        autoreleasepool(|_| self.dispatch_impl(x, y, z))
    }

    fn dispatch_indirect(&mut self, args: BufferHandle, offset: u64) {
        autoreleasepool(|_| self.dispatch_indirect_impl(args, offset))
    }

    // --- queries ---

    /// Puts a defined value under every query in the range, which on Metal is
    /// two different answers for the two objects.
    ///
    /// **An occlusion pool is zeroed**, which puts a defined value under every
    /// [`Device::query_results`](crcbl_hal::Device::query_results) of a query
    /// nothing has counted into. Zero is the right one: it is what a query that
    /// passed no samples reports.
    ///
    /// **A counter sample buffer needs nothing.** A sample index is written
    /// wholesale by the pass that names it, and an index no pass has written
    /// reports as zero. That is the seam's "a no-op on backends that reset
    /// implicitly", and it is why the range is still checked here: a caller's
    /// out-of-range reset is a mistake worth reporting whichever object is
    /// behind the handle.
    ///
    /// Recorded outside a pass, like every other command that needs the blit
    /// encoder; `crcbl_hal::null`'s recorder puts `ResetQuerySet` through the
    /// same `need_outside` check, so that is the seam's rule rather than
    /// Metal's.
    fn reset_query_set(&mut self, set: QuerySetHandle, range: Range<u32>) {
        autoreleasepool(|_| self.reset_query_set_impl(set, range))
    }

    /// Copies the results into a caller's buffer, one `u64` per query for an
    /// occlusion pool and a timestamp, and the statistics structure for a
    /// statistics query.
    ///
    /// **The destination is bounds-checked at the kind's own width**, because
    /// Metal checks neither the blit copy's bounds nor the counter resolve's,
    /// and either overrun raises rather than failing — and because a caller
    /// that sized a buffer for one `u64` per query is about to be written
    /// [`STATISTIC_COUNTERS`](crate::query::STATISTIC_COUNTERS) times as far as
    /// it expected. The error names the real stride rather than reporting a size
    /// mismatch.
    ///
    /// The counter resolve additionally has an **alignment** rule the blit copy
    /// does not — `destinationOffset` "must be a multiple of the minimum
    /// constant buffer alignment" — checked against
    /// [`Limits::min_uniform_buffer_offset_alignment`](crcbl_hal::Limits::min_uniform_buffer_offset_alignment).
    ///
    /// **Values land as the device wrote them**, unconverted, which is what this
    /// verb is documented to do: a timestamp resolved here is in the GPU's own
    /// units and only
    /// [`Device::query_results`](crcbl_hal::Device::query_results) reports
    /// nanoseconds.
    fn resolve_query_set(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) {
        autoreleasepool(|_| self.resolve_query_set_impl(set, range, dst, dst_offset))
    }

    // --- finish ---

    fn finish(mut self: Box<Self>) -> Result<CommandBufferHandle, HalError> {
        if self.in_render_pass {
            self.fail(HalError::InvalidDescriptor(
                "finish with a render pass still open".to_string(),
            ));
            self.end_render_pass();
        }
        if self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "finish with a compute pass still open".to_string(),
            ));
            self.end_compute_pass();
        }
        while !self.labels.is_empty() {
            self.end_debug_label();
        }
        // Always, and before anything else can fail: `commit` with an encoder
        // still encoding raises, and a raise aborts the process.
        self.close_open();
        if let Some(error) = self.failed.take() {
            return Err(error);
        }
        let Some(raw) = self.raw.take() else {
            // Unreachable: `raw` is `None` only when construction recorded a
            // failure, which the `take` above would have returned.
            return Err(HalError::DeviceLost(
                "this encoder never had a command buffer".to_string(),
            ));
        };
        let device = Arc::clone(&self.device);
        let handle = device.state().command_buffers.insert(CommandBufferEntry {
            owner: device.id,
            raw,
            committed: false,
            query_sets: core::mem::take(&mut self.query_sets),
        });
        Ok(device.stamp(handle))
    }
}

impl Drop for MetalCommandEncoder {
    fn drop(&mut self) {
        // Only reached when `finish` was never called or failed. The command
        // buffer is released without ever being committed, which Metal permits
        // — but an encoder still encoding on it is not, so close it first. A
        // render pass still recording is encoded and ended here too; see
        // `close_open` for why that is unconditional rather than skipped on a
        // buffer nothing will run.
        self.close_open();
    }
}
