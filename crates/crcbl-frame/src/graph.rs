//! The render graph: passes declare what they touch, and the graph works out
//! the barriers.
//!
//! ```text
//! RenderGraph ──add_render_pass()──▶ declarations
//!      │                                  │
//!      │  compile()                       │  reads/writes of virtual resources
//!      ▼                                  ▼
//! CompiledGraph ──▶ ordered passes + exact barriers + layout transitions
//!      │                        │
//!      │  dump()                │  execute(device, pool, encoder)
//!      ▼                        ▼
//!   text a human reads    the only code in the engine that calls
//!                         `CommandEncoder::pipeline_barrier`
//! ```
//!
//! Stage 2 §2.4 states the contract in one sentence:
//! "passes declare reads/writes of virtual resources; graph compiles to ordered
//! passes + exact `sync2` barriers + image layout transitions. **No manual
//! barriers outside the graph, ever.**" The sandbox used to hand-write two image
//! barriers around its frame; it no longer contains the word.
//!
//! # Deliberately not a scheduler
//!
//! The same section's risk list says: "**Graph over-engineering.** MVP graph =
//! linear pass list with computed barriers. No multi-queue scheduling, no
//! reordering. Resist." So:
//!
//! * **Passes execute in declaration order.** There is no topological sort,
//!   because there is nothing to sort — the order the caller wrote *is* the
//!   dependency order, and a graph that reordered would have to prove it had not
//!   changed the picture.
//! * **No dead-pass culling.** Declaring a pass runs it. Culling is the feature
//!   that makes a graph unpredictable ("why did my debug pass not run?") in
//!   exchange for saving work a caller could have simply not declared.
//! * **No multi-queue scheduling.** Every pass names a queue and the barrier
//!   model carries [`QueueTransfer`], so a dedicated transfer queue is additive
//!   later — which stage 2's corrections require "from
//!   the start so a dedicated transfer queue is additive later rather than a
//!   barrier-model rewrite". Nothing *decides* to use a second queue.
//!
//! What it does do is the part that is genuinely error-prone by hand: track
//! every resource's state, emit exactly the transitions that are needed, batch
//! them into one call per pass, alias transients whose lifetimes do not overlap,
//! and return every imported resource to the state its owner requires.
//!
//! # The physical resource outlives the frame
//!
//! A graph is built and thrown away every frame. The *images* are not: a
//! steady-state frame gets the same [`ImageHandle`] out of the
//! [`TransientPool`](crate::transient::TransientPool) it got last frame, and a graph is aliasing when two of its
//! virtual images land on one of them. So state tracking is per **physical**
//! resource — and a physical resource's history does not start at this frame's
//! first pass.
//!
//! Treating it as though it did is a real bug and not a subtle one. A barrier
//! whose source state is [`ResourceState::Undefined`] carries *no source scope*
//! at all — on Vulkan it expands to `srcStageMask = NONE, srcAccessMask = NONE`
//! — so a frame that opens by transitioning its depth buffer from `Undefined`
//! orders that transition against nothing, while the previous frame's
//! depth writes to the very same image may still be in flight. Two submissions,
//! no dependency, both writing: a write-after-write hazard that
//! `CRCBL_VK_SYNC_VALIDATION=1` reports as `write_barriers: 0`, and that a
//! driver is free to resolve either way.
//!
//! So the graph asks the pool what it left each physical resource in, and the
//! first barrier that touches one names *that* as its source:
//!
//! ```text
//! frame n-1 ─ forward pass writes depth ─▶ pool remembers DepthStencilWrite
//!                                                │
//! frame n   ─ compile(&pool) ────────────────────┘
//!             first barrier: DepthStencilWrite ──▶ DepthStencilWrite
//!             (a real source scope, so the two frames are ordered)
//! ```
//!
//! Aliasing *within* a frame is the same story one scale down, and used to have
//! the same hole: handing a slot from one virtual image to the next does not
//! change which `VkImage` it is, so the incoming resource's barrier must name
//! the state the outgoing one left, not `Undefined`. Discarding contents is only
//! free when there are contents worth discarding — with one handle and one
//! description there is nothing to discard, and pretending otherwise costs the
//! source scope that made the two passes ordered.
//!
//! **Imported resources are the owner's problem**, deliberately: the graph
//! cannot know what happened to a swapchain image before it was handed one, so
//! [`ImportedImage::initial`] is a declaration and the owner is the one who has
//! to be right. See its docs for what makes `Undefined` correct there.
//!
//! It is a declaration the graph *audits*, though, wherever auditing is
//! possible. An import that says [`InitialClaim::Tracked`] is one its owner
//! keeps across frames, so the pool remembers what the last graph left it in —
//! [`ImportedImage::final_state`], which the trailing barrier reaches — and the
//! next [`RenderGraph::compile`] rejects an `initial` that disagrees. That is
//! [`GraphError::ImportStateMismatch`], and it is the compile-time form of two
//! bugs this engine has actually shipped: a readback path and a 1×1 shadow
//! placeholder, each declaring a state the image was not in on every frame
//! after the first, and each found only by a validation layer on CI. An
//! [`InitialClaim::Acquired`] import is
//! exempt because a semaphore, not a barrier, is what orders it; the variant's
//! docs say why that is a real exemption rather than an escape hatch.
//!
//! **A buffer import is audited the same way and has no exemption at all.**
//! [`ImportedBuffer::initial`] is the identical declaration about a resource
//! with no layout, which is what makes getting it wrong worse rather than
//! milder: a capture of a mislabelled image at least shows the wrong layout,
//! and a buffer whose barrier lost its source scope looks like nothing until the
//! numbers it carries are wrong. So every buffer import is checked against the
//! ledger — [`GraphError::BufferImportStateMismatch`] — and [`ImportedBuffer`]
//! carries no claim, because nothing hands this engine a buffer from behind a
//! semaphore the way a swapchain hands it an image.
//!
//! # Compilation is pure, and that is what makes it testable
//!
//! [`RenderGraph::compile`] takes no device and touches no GPU. It reads the
//! pool — a plain table of "what was this last used for" — and produces a
//! [`CompiledGraph`] whose barriers name *virtual* resources; only
//! [`CompiledGraph::execute`] resolves those to handles. That split is why
//! `docs/process.md` can call the graph-compile suite a
//! non-negotiable anchor and have it mean something: the interesting half runs
//! on any machine, in microseconds, with no ICD in the room — including the
//! cross-frame half, which needs two `compile` calls against one
//! [`TransientPool::new`](crate::transient::TransientPool::new) and no driver at all.
//!
//! # The graph explains itself
//!
//! [`CompiledGraph::dump`] prints the pass order, every barrier with its from
//! and to states, and which transients ended up sharing a physical resource.
//! Stage 2 §2.4 asks for exactly this ("the graph must
//! be able to explain itself") and makes "graph dump readable and correct for
//! the sandbox frame" a P1 exit criterion.

mod builder;
mod compile;
mod compiled;
mod error;
mod tracking;

pub use builder::{PassBuilder, RenderGraph};
pub use compiled::{CompiledGraph, CompiledPass, PassContext};
pub use error::{GraphError, ImportField};

use core::fmt;

use crcbl_hal::{
    BufferHandle, ClearValue, Format, ImageHandle, ImageSubresourceRange, ImageViewHandle, LoadOp,
    QueueHandle, QueueTransfer, ResourceState, StoreOp,
};

use crate::transient::{TransientBufferDesc, TransientImageDesc};

/// A virtual image inside one graph.
///
/// Only meaningful to the [`RenderGraph`] that issued it. Deliberately not a
/// [`Handle`](crcbl_core::Handle): a graph is built and thrown away every frame,
/// so there is no use-after-free to protect against, and a plain index keeps
/// compilation allocation-free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageId(u32);

/// A virtual buffer inside one graph. See [`ImageId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BufferId(u32);

impl ImageId {
    fn index(self) -> usize {
        self.0 as usize
    }
}

impl BufferId {
    fn index(self) -> usize {
        self.0 as usize
    }
}

/// What backs an importer's claim about [`ImportedImage::initial`].
///
/// `initial` is the one thing in a graph the graph cannot derive, and getting
/// it wrong is silent: a barrier out of a state the image is not in still
/// records, still renders, and still passes every golden — it just carries the
/// wrong source scope, and `Undefined` carries none at all. So the importer has
/// to say *how it knows*, and that answer decides whether the graph can check
/// the claim or has to take it.
///
/// **Images only, and that is a fact about the resources rather than about the
/// check.** [`ImportedBuffer::initial`] is the same declaration and is audited
/// on the same ledger, but it has no counterpart to this enum: [`Acquired`] is
/// the only reason an import escapes the audit, an acquire is what a swapchain
/// does, and a swapchain hands out images. Giving a buffer a claim field with
/// one legal value would be an escape hatch with no case behind it — and the
/// [`Acquired`] docs below are about how such a hatch is how the check gets
/// lost.
///
/// [`Acquired`]: InitialClaim::Acquired
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitialClaim {
    /// The importer owns this image across frames, so `initial` is checkable.
    ///
    /// [`RenderGraph::compile`] looks the image up in the pool's ledger of what
    /// the last graph *left* each tracked import in, and rejects a declaration
    /// that disagrees with it — see [`GraphError::ImportStateMismatch`]. A
    /// handle the ledger has never heard of is accepted: the graph has left it
    /// in nothing, so there is nothing for the claim to contradict, and an
    /// image put into `ShaderRead` by an upload outside the graph is the
    /// ordinary case of that.
    ///
    /// The right answer for anything the importer keeps and re-imports — a
    /// shadow atlas, a 1×1 placeholder, an offscreen target it renders into
    /// twice. Both of the bugs this check exists to stop were images of exactly
    /// that kind: one declared [`ResourceState::Undefined`] on a placeholder the
    /// frame before had left in [`ResourceState::ShaderRead`], which is a
    /// write-after-read with no source scope; the other named
    /// [`ResourceState::ColorAttachment`] on an image the graph had already
    /// returned to [`ResourceState::Present`], which is an illegal old layout.
    Tracked,
    /// An acquire semaphore stands between the last use and this frame, so
    /// there is nothing left for `initial` to order against.
    ///
    /// The freshly acquired swapchain image, and only that shape. Its
    /// [`ResourceState::Undefined`] is not a lie the graph should catch: the
    /// semaphore the acquire signalled is waited on by the submission that runs
    /// this graph, so the frame is *already* ordered after everything the
    /// presentation engine and the previous frame did with the image, and the
    /// first barrier has no ordering left to carry — only a layout to reach.
    ///
    /// Which is also why the graph cannot check one. The image goes back into
    /// the presentation ring at [`ResourceState::Present`] and the window system
    /// does what it likes with it; a ledger entry saying what this frame left
    /// would be a claim about an image the engine no longer controls. So the
    /// ledger does not record these at all, and nothing reads them.
    ///
    /// **Reaching for this to quiet a rejection is how the check gets lost.** A
    /// tracked image marked `Acquired` opts out of the whole guard and reads as
    /// verified; if a declaration is refused and there is no acquire in the
    /// chain, the declaration is what is wrong.
    Acquired,
}

/// An image the graph did not create, and does not own.
///
/// The swapchain image is the canonical one: it belongs to the swapchain, it
/// arrives in an undefined layout, and it must leave in
/// [`ResourceState::Present`]. Saying that once, here, is what removes the
/// hand-written barriers from every frame loop in the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportedImage {
    /// The image itself.
    pub image: ImageHandle,
    /// A view covering what the passes will render into or sample.
    pub view: ImageViewHandle,
    /// Texel format, which fixes the subresource aspects a barrier names.
    pub format: Format,
    /// Size in pixels, which fixes the render area of any pass that attaches it.
    pub extent: (u32, u32),
    /// The state it is in when the graph starts.
    ///
    /// [`ResourceState::Undefined`] for a freshly acquired swapchain image —
    /// which discards its contents, which is free, and which is the only
    /// correct source for one.
    ///
    /// Unlike a transient, this is a **declaration the owner makes**, not
    /// something the graph can derive: the graph never created this image and
    /// has no description of it to look up. `Undefined` is right for an
    /// acquired swapchain image because the acquire's semaphore — waited on by
    /// the submission that runs this graph — already orders the frame after
    /// everything the presentation engine and the previous frame did with it,
    /// so the barrier has no ordering left to carry and only has to reach the
    /// layout. An importer with no such semaphore in the chain owes the graph
    /// the truth here instead, or it is asking for the same write-after-write
    /// the module docs describe.
    ///
    /// [`claim`](Self::claim) says which of those two an importer is, and a
    /// [`InitialClaim::Tracked`] one is checked rather than taken on trust.
    pub initial: ResourceState,
    /// How the importer knows [`initial`](Self::initial), and so whether the
    /// graph checks it. See [`InitialClaim`].
    pub claim: InitialClaim,
    /// The state the graph must leave it in.
    ///
    /// [`ResourceState::Present`] for a swapchain image. The graph emits a
    /// trailing barrier if the last pass left it somewhere else, and emits
    /// nothing if it did not — so this is what the image is in once the frame
    /// has run either way, which is exactly why it is what the ledger behind
    /// [`InitialClaim::Tracked`] records.
    pub final_state: ResourceState,
}

/// A buffer the graph did not create, and does not own.
///
/// The importer-owned per-frame ring is the canonical one: a cull counter, a
/// light grid, a readback slot. Each belongs to something that keeps it across
/// frames and hands the same handle back every time its turn comes round, so
/// what orders this frame's first access is a barrier out of the state the last
/// frame on that handle left it in — and [`ImportedBuffer::initial`] is where
/// that state is named.
///
/// Unlike [`ImportedImage`] there is no [`InitialClaim`] here, because there is
/// nothing for one to say. A buffer never arrives from a presentation engine,
/// so no buffer import in this engine has an acquire semaphore standing between
/// the last use and this frame; every one of them is a resource whose whole
/// history is frames of this graph, and every one is therefore checked. See
/// [`GraphError::BufferImportStateMismatch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportedBuffer {
    /// The buffer itself.
    pub buffer: BufferHandle,
    /// The state it is in when the graph starts.
    ///
    /// A **declaration the owner makes**, exactly as
    /// [`ImportedImage::initial`] is and for the same reason: the graph did not
    /// create this buffer and has no description of it to look up. The right
    /// answer is what the last thing to touch it left it in —
    /// [`final_state`](Self::final_state) on a buffer this graph has run with
    /// before, and whatever the upload or copy outside the graph did on one it
    /// has not.
    ///
    /// [`ResourceState::Undefined`] is the answer only when nothing has written
    /// the buffer *at all*: it names no source scope, so a barrier out of it
    /// orders this frame against nothing, and using it on a buffer another
    /// frame's dispatch or copy wrote is precisely the write-after-write the
    /// module docs describe. The graph rejects that rather than believing it,
    /// on the ledger the previous frame left — see
    /// [`GraphError::BufferImportStateMismatch`].
    pub initial: ResourceState,
    /// The state the graph must leave it in.
    ///
    /// The graph emits a trailing barrier if the last pass left it somewhere
    /// else and emits nothing if it did not, so this is what the buffer is in
    /// once the frame has run either way — which is why it is what the ledger
    /// records, and so what the next frame's `initial` has to say.
    pub final_state: ResourceState,
}

#[derive(Clone, Copy, Debug)]
enum ImageSource {
    Imported(ImportedImage),
    Transient(TransientImageDesc),
}

#[derive(Clone, Copy, Debug)]
enum BufferSource {
    Imported(ImportedBuffer),
    Transient(TransientBufferDesc),
}

#[derive(Clone, Debug)]
struct ImageNode {
    label: String,
    source: ImageSource,
}

#[derive(Clone, Debug)]
struct BufferNode {
    label: String,
    source: BufferSource,
}

impl ImageNode {
    fn format(&self) -> Format {
        match self.source {
            ImageSource::Imported(imported) => imported.format,
            ImageSource::Transient(desc) => desc.format,
        }
    }

    fn extent(&self) -> (u32, u32) {
        match self.source {
            ImageSource::Imported(imported) => imported.extent,
            ImageSource::Transient(desc) => desc.extent,
        }
    }
}

/// How a pass attaches an image, if it attaches it at all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Attachment {
    /// A colour attachment at `index` in shader output order.
    Color {
        /// Output slot.
        index: u32,
        /// Start-of-pass behaviour.
        load: LoadOp,
        /// End-of-pass behaviour.
        store: StoreOp,
        /// Used when `load` is [`LoadOp::Clear`].
        clear: ClearValue,
    },
    /// The depth/stencil attachment.
    Depth {
        /// Start-of-pass behaviour.
        load: LoadOp,
        /// End-of-pass behaviour.
        store: StoreOp,
        /// Used when `load` is [`LoadOp::Clear`]. Defaults to the reversed-Z far
        /// plane; see [`crcbl_hal::depth`].
        clear: ClearValue,
        /// Whether the pass writes depth. `false` is a pass drawing against an
        /// existing prepass, and is the difference between
        /// [`ResourceState::DepthStencilWrite`] and
        /// [`ResourceState::DepthStencilRead`].
        write: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct ImageAccess {
    image: ImageId,
    state: ResourceState,
    attachment: Option<Attachment>,
    /// The sub-resource range this access covers. `None` means the whole image
    /// (every mip, every layer), resolved at execute time from the image's format.
    /// Passes that only touch one mip or one layer declare `Some`; the graph then
    /// emits barriers scoped to just that range rather than the full resource.
    range: Option<ImageSubresourceRange>,
}

#[derive(Clone, Copy, Debug)]
struct BufferAccess {
    buffer: BufferId,
    state: ResourceState,
}

/// Which scope a pass opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PassKind {
    /// A render pass, with attachments.
    Render,
    /// A compute pass, with none.
    Compute,
    /// A copy, which opens **no** scope at all.
    ///
    /// The seam's rule is that "copies, barriers and query writes are legal only
    /// *outside* any pass", so a body that copies cannot run inside either of
    /// the other two. The graph still computes this pass's barriers and orders
    /// it against its neighbours exactly as it does for them — the only
    /// difference is that [`CompiledGraph::execute`] opens nothing around the
    /// body.
    Copy,
}

impl PassKind {
    /// What this kind is called in the graph dump and in errors.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Render => "render",
            Self::Compute => "compute",
            Self::Copy => "copy",
        }
    }
}

type PassBody<'a> = Box<dyn FnOnce(&mut PassContext<'_>) + 'a>;

struct Pass<'a> {
    label: String,
    kind: PassKind,
    queue: QueueHandle,
    images: Vec<ImageAccess>,
    buffers: Vec<BufferAccess>,
    body: PassBody<'a>,
}

impl fmt::Debug for Pass<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pass")
            .field("label", &self.label)
            .field("kind", &self.kind)
            .field("images", &self.images)
            .field("buffers", &self.buffers)
            .finish_non_exhaustive()
    }
}

/// A barrier the graph computed, in terms of a virtual image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphImageBarrier {
    /// Image transitioned.
    pub image: ImageId,
    /// State being left.
    pub from: ResourceState,
    /// State being entered.
    pub to: ResourceState,
    /// Queue ownership transfer, when the previous user was on another queue.
    pub queue_transfer: Option<QueueTransfer>,
    /// Sub-resource range this barrier covers. `None` means the whole image,
    /// resolved at execute time from the image's format.
    pub range: Option<ImageSubresourceRange>,
}

/// A barrier the graph computed, in terms of a virtual buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphBufferBarrier {
    /// Buffer transitioned.
    pub buffer: BufferId,
    /// State being left.
    pub from: ResourceState,
    /// State being entered.
    pub to: ResourceState,
    /// Queue ownership transfer, when the previous user was on another queue.
    pub queue_transfer: Option<QueueTransfer>,
}

/// One batch of barriers, emitted as a single
/// [`pipeline_barrier`](crcbl_hal::CommandEncoder::pipeline_barrier) call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphBarriers {
    /// Image transitions, in declaration order.
    pub images: Vec<GraphImageBarrier>,
    /// Buffer transitions, in declaration order.
    pub buffers: Vec<GraphBufferBarrier>,
}

impl GraphBarriers {
    /// Whether this batch would do nothing, in which case the graph emits no
    /// call at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.buffers.is_empty()
    }

    /// How many transitions it carries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.images.len() + self.buffers.len()
    }
}

/// Which physical resource a virtual one ended up on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// Externally owned; no pool involvement.
    Imported,
    /// Index into the compiled graph's transient slot list.
    Transient(usize),
}
