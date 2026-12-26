//! Graph construction: [`RenderGraph`] and [`PassBuilder`].

use core::fmt;

use crcbl_hal::{
    ClearValue, Format, ImageSubresourceRange, ImageUsage, LoadOp, QueueHandle, ResourceState,
    StoreOp, depth,
};

use crate::transient::{TransientBufferDesc, TransientImageDesc, TransientPool};

use super::compile::compile;
use super::error::{buffer_import_conflict, image_import_conflict};
use super::{
    Attachment, BufferAccess, BufferId, BufferNode, BufferSource, CompiledGraph, GraphError,
    ImageAccess, ImageId, ImageNode, ImageSource, ImportedBuffer, ImportedImage, Pass, PassContext,
    PassKind,
};

/// A frame's worth of passes, before compilation.
///
/// Built fresh every frame. The lifetime is the passes' closures': they borrow
/// whatever persistent state the renderer holds, and the graph never outlives a
/// frame, so nothing has to be cloned into them.
pub struct RenderGraph<'a> {
    pub(super) images: Vec<ImageNode>,
    pub(super) buffers: Vec<BufferNode>,
    pub(super) passes: Vec<Pass<'a>>,
    pub(super) default_queue: QueueHandle,
    /// The first import that disagreed with an earlier import of the same
    /// handle, held until [`RenderGraph::compile`] can return it.
    ///
    /// Recorded where it happens because that is the only place both
    /// declarations are in hand, and answered from `compile` because that is
    /// where the graph reports a graph it will not execute — the importer's
    /// signature says `ImageId`, not `Result<ImageId, _>`, and the subsystem
    /// that imports second is rarely the one that can decide who is right. The
    /// first conflict only: the rest of validation names one problem and stops.
    pub(super) import_conflict: Option<GraphError>,
}

impl fmt::Debug for RenderGraph<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderGraph")
            .field("images", &self.images)
            .field("buffers", &self.buffers)
            .field("passes", &self.passes)
            .field("import_conflict", &self.import_conflict)
            .finish()
    }
}

impl<'a> RenderGraph<'a> {
    /// An empty graph whose passes default to `queue`.
    #[must_use]
    pub fn new(queue: QueueHandle) -> Self {
        Self {
            images: Vec::new(),
            buffers: Vec::new(),
            passes: Vec::new(),
            default_queue: queue,
            import_conflict: None,
        }
    }

    /// Declares an image the graph owns for the duration of the frame.
    ///
    /// Backed by the [`TransientPool`], and **aliased** with any other transient
    /// of the same description whose lifetime does not overlap this one.
    pub fn create_image(&mut self, label: impl Into<String>, desc: TransientImageDesc) -> ImageId {
        let id = ImageId(u32::try_from(self.images.len()).expect("a frame has few resources"));
        self.images.push(ImageNode {
            label: label.into(),
            source: ImageSource::Transient(desc),
        });
        id
    }

    /// Declares a buffer the graph owns for the duration of the frame.
    pub fn create_buffer(
        &mut self,
        label: impl Into<String>,
        desc: TransientBufferDesc,
    ) -> BufferId {
        let id = BufferId(u32::try_from(self.buffers.len()).expect("a frame has few resources"));
        self.buffers.push(BufferNode {
            label: label.into(),
            source: BufferSource::Transient(desc),
        });
        id
    }

    /// Brings an externally owned image into the graph.
    ///
    /// **One handle is one node.** Importing an image this graph already has
    /// returns the id already issued for it rather than a second one, and that
    /// is what makes two subsystems importing the same target — the base-colour
    /// page a monitor feeds and a forward pass binds, an offscreen target two
    /// renderers both draw into — the ordinary case it looks like. Two ids on
    /// one image would carry *independent* state trackers, each starting from
    /// its own declared [`initial`](ImportedImage::initial), so the graph would
    /// see nothing to order between a write through one and a read through the
    /// other and emit no barrier at all.
    ///
    /// The node keeps the **first** label. A later import naming it differently
    /// is not an error — subsystems name the same image for their own reasons —
    /// but every barrier record and [`CompiledGraph::dump`] line already names
    /// it, and a label that depended on which subsystem imported last would
    /// make the dump move under a caller reordering two unrelated imports.
    ///
    /// A repeat import whose declaration *disagrees* with the first is refused:
    /// see [`GraphError::ImportDeclarationConflict`], which
    /// [`compile`](Self::compile) returns.
    pub fn import_image(&mut self, label: impl Into<String>, imported: ImportedImage) -> ImageId {
        // A linear scan rather than a map from handle to id: a frame has few
        // resources — the same assumption the id conversion below makes — and a
        // second structure to keep in step with `images` buys nothing at this
        // size.
        let existing = self
            .images
            .iter()
            .enumerate()
            .find_map(|(index, node)| match node.source {
                ImageSource::Imported(existing) if existing.image == imported.image => {
                    Some((index, existing))
                }
                _ => None,
            });
        if let Some((index, first)) = existing {
            if let Some((field, first, second)) = image_import_conflict(&first, &imported) {
                self.record_import_conflict(GraphError::ImportDeclarationConflict {
                    resource: self.images[index].label.clone(),
                    field,
                    first,
                    second,
                });
            }
            return ImageId(u32::try_from(index).expect("a frame has few resources"));
        }
        let id = ImageId(u32::try_from(self.images.len()).expect("a frame has few resources"));
        self.images.push(ImageNode {
            label: label.into(),
            source: ImageSource::Imported(imported),
        });
        id
    }

    /// Brings an externally owned buffer into the graph.
    ///
    /// One handle is one node, exactly as [`import_image`](Self::import_image)
    /// describes and for the same reason — a second id would be a second state
    /// tracker, and a buffer written through one id and read through the other
    /// would be a read-after-write the graph never barriered. The first label
    /// wins, and a repeat import that disagrees is
    /// [`GraphError::BufferImportDeclarationConflict`].
    pub fn import_buffer(
        &mut self,
        label: impl Into<String>,
        imported: ImportedBuffer,
    ) -> BufferId {
        let existing =
            self.buffers
                .iter()
                .enumerate()
                .find_map(|(index, node)| match node.source {
                    BufferSource::Imported(existing) if existing.buffer == imported.buffer => {
                        Some((index, existing))
                    }
                    _ => None,
                });
        if let Some((index, first)) = existing {
            if let Some((field, first, second)) = buffer_import_conflict(&first, &imported) {
                self.record_import_conflict(GraphError::BufferImportDeclarationConflict {
                    resource: self.buffers[index].label.clone(),
                    field,
                    first,
                    second,
                });
            }
            return BufferId(u32::try_from(index).expect("a frame has few resources"));
        }
        let id = BufferId(u32::try_from(self.buffers.len()).expect("a frame has few resources"));
        self.buffers.push(BufferNode {
            label: label.into(),
            source: BufferSource::Imported(imported),
        });
        id
    }

    /// Keeps the first conflicting import for [`compile`](Self::compile) to
    /// return. Later ones are dropped: the graph is already refused, and the
    /// second declaration has to come back past `compile` once it is fixed.
    fn record_import_conflict(&mut self, error: GraphError) {
        if self.import_conflict.is_none() {
            self.import_conflict = Some(error);
        }
    }

    /// Starts declaring a render pass. Add it with
    /// [`PassBuilder::execute`].
    pub fn add_render_pass(&mut self, label: impl Into<String>) -> PassBuilder<'_, 'a> {
        PassBuilder::new(self, PassKind::Render, label.into())
    }

    /// Starts declaring a compute pass. Add it with
    /// [`PassBuilder::execute`].
    pub fn add_compute_pass(&mut self, label: impl Into<String>) -> PassBuilder<'_, 'a> {
        PassBuilder::new(self, PassKind::Compute, label.into())
    }

    /// Starts declaring a copy. Add it with [`PassBuilder::execute`].
    ///
    /// **The one way a copy happens inside a frame.** The seam only allows a
    /// copy outside a pass scope, so a body that calls
    /// [`copy_buffer_to_buffer`](crcbl_hal::CommandEncoder::copy_buffer_to_buffer) from a
    /// render or compute pass is a scope violation the null backend records —
    /// which is why this is a kind of its own rather than a convention about
    /// what a compute body may do.
    ///
    /// It is otherwise an ordinary pass: it declares what it reads in
    /// [`ResourceState::TransferSrc`] and what it writes in
    /// [`ResourceState::TransferDst`], and the graph emits the transitions
    /// around it.
    ///
    /// **Declare the destination too**, even when it is a
    /// [`MemoryLocation::HostReadback`](crcbl_hal::MemoryLocation::HostReadback)
    /// staging buffer no pass can bind and nothing else in the frame touches.
    /// A destination the graph does not know about gets no barrier, and the
    /// access it needs ordering against is not in this frame at all: it is the
    /// *previous* write to the same buffer, one turn of a ring ago, in another
    /// submission. That is a write-after-write with `write_barriers: 0`, and it
    /// is the bug `crcbl_render::cull_stats` shipped and this sentence exists to stop
    /// repeating — import it with what the last frame left it in, exactly as
    /// every other cross-frame resource here is imported.
    pub fn add_copy_pass(&mut self, label: impl Into<String>) -> PassBuilder<'_, 'a> {
        PassBuilder::new(self, PassKind::Copy, label.into())
    }

    /// How many passes have been declared.
    #[must_use]
    pub fn pass_count(&self) -> usize {
        self.passes.len()
    }

    /// What this graph knows about `image` before anything is realised: its
    /// format, its extent, and — for a transient only — the usage it will be
    /// created with. `None` for an id this graph never issued.
    ///
    /// For a pass that has to refuse a source *when it is declared* rather than
    /// let the device refuse the copy at execution:
    /// `crcbl_render::sprite_pass`'s atlas copies check a rendered image against the
    /// slot it is copied into here. An import carries no usage, so the second
    /// half of the answer is the importer's to have got right.
    #[must_use]
    pub fn image_facts(&self, image: ImageId) -> Option<(Format, (u32, u32), Option<ImageUsage>)> {
        let node = self.images.get(image.index())?;
        let usage = match node.source {
            ImageSource::Imported(_) => None,
            ImageSource::Transient(desc) => Some(desc.usage),
        };
        Some((node.format(), node.extent(), usage))
    }

    /// Turns declarations into an ordered pass list with exact barriers.
    ///
    /// Pure: no device, no allocation of GPU memory, no side effects. See the
    /// module docs for why that split exists.
    ///
    /// `pool` is read, never touched: it is the same [`TransientPool`]
    /// [`CompiledGraph::execute`] will realise against, and the only thing
    /// asked of it is what it left each physical transient in last frame. That
    /// is what lets the first barrier of a frame carry a source scope covering
    /// the *previous* frame's writes rather than `Undefined`, which covers
    /// nothing — see the module docs. Passing a pool the graph will not execute
    /// against is the one way to get this wrong, which is why the parameter is
    /// the pool itself rather than a detachable snapshot of it.
    ///
    /// # Errors
    ///
    /// [`GraphError`] for a graph that cannot be executed as written —
    /// conflicting accesses within one pass, a render pass with no attachments
    /// or with attachments of different sizes, a transient nothing uses, or two
    /// imports of one handle that disagree about what they imported.
    pub fn compile(self, pool: &TransientPool) -> Result<CompiledGraph<'a>, GraphError> {
        compile(self, pool)
    }
}

/// Declares one pass. `#[must_use]` because a builder that is dropped rather
/// than [`executed`](PassBuilder::execute) adds nothing to the graph, and a
/// silently missing pass is a long afternoon.
#[must_use = "a pass reaches the graph only through `execute`"]
pub struct PassBuilder<'g, 'a> {
    graph: &'g mut RenderGraph<'a>,
    kind: PassKind,
    label: String,
    queue: QueueHandle,
    images: Vec<ImageAccess>,
    buffers: Vec<BufferAccess>,
    next_color: u32,
}

impl fmt::Debug for PassBuilder<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PassBuilder")
            .field("label", &self.label)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl<'g, 'a> PassBuilder<'g, 'a> {
    fn new(graph: &'g mut RenderGraph<'a>, kind: PassKind, label: String) -> Self {
        let queue = graph.default_queue;
        Self {
            graph,
            kind,
            label,
            queue,
            images: Vec::new(),
            buffers: Vec::new(),
            next_color: 0,
        }
    }

    /// Runs this pass on a queue other than the graph's default.
    ///
    /// Nothing in the MVP does — uploads share the graphics+compute queue, as
    /// the Vulkan backend plan (`docs/backends.md`) states rather than assumes.
    /// It exists because the *barrier model* has to represent queue-family
    /// acquire/release from the start, and it does: a resource whose last user
    /// was on another queue gets a release/acquire pair rather than a plain
    /// transition.
    pub fn on_queue(mut self, queue: QueueHandle) -> Self {
        self.queue = queue;
        self
    }

    /// Attaches `image` as the next colour attachment.
    pub fn color(
        mut self,
        image: ImageId,
        load: LoadOp,
        store: StoreOp,
        clear: ClearValue,
    ) -> Self {
        let index = self.next_color;
        self.next_color += 1;
        self.images.push(ImageAccess {
            image,
            state: ResourceState::ColorAttachment,
            attachment: Some(Attachment::Color {
                index,
                load,
                store,
                clear,
            }),
            range: None,
        });
        self
    }

    /// Attaches `image` as the next colour attachment, cleared to `rgba` and
    /// stored.
    pub fn clear_color(self, image: ImageId, rgba: [f32; 4]) -> Self {
        self.color(
            image,
            LoadOp::Clear,
            StoreOp::Store,
            ClearValue::color(rgba),
        )
    }

    /// Attaches `image` as the depth attachment with depth writes on.
    pub fn depth(
        mut self,
        image: ImageId,
        load: LoadOp,
        store: StoreOp,
        clear: ClearValue,
    ) -> Self {
        self.images.push(ImageAccess {
            image,
            state: ResourceState::DepthStencilWrite,
            attachment: Some(Attachment::Depth {
                load,
                store,
                clear,
                write: true,
            }),
            range: None,
        });
        self
    }

    /// Attaches `image` as the depth attachment, cleared to the **reversed-Z**
    /// far plane and discarded at the end of the pass.
    ///
    /// [`depth::CLEAR`] rather than a literal, and discarded rather than stored
    /// because nothing reads a depth buffer after the pass that wrote it until
    /// there is a prepass to read — at which point [`PassBuilder::depth`] takes
    /// a [`StoreOp`] and says so.
    pub fn clear_depth(self, image: ImageId) -> Self {
        self.depth(
            image,
            LoadOp::Clear,
            StoreOp::Discard,
            ClearValue {
                depth: depth::CLEAR,
                ..ClearValue::default()
            },
        )
    }

    /// Attaches `image` as a **read-only** depth attachment: tested, not
    /// written.
    pub fn depth_read(mut self, image: ImageId) -> Self {
        self.images.push(ImageAccess {
            image,
            state: ResourceState::DepthStencilRead,
            attachment: Some(Attachment::Depth {
                load: LoadOp::Load,
                store: StoreOp::Store,
                clear: ClearValue::default(),
                write: false,
            }),
            range: None,
        });
        self
    }

    /// Declares that this pass samples or otherwise shader-reads `image`.
    pub fn read_image(self, image: ImageId) -> Self {
        self.use_image(image, ResourceState::ShaderRead)
    }

    /// Declares that this pass samples or otherwise shader-reads `image`,
    /// but only within the given sub-resource `range` (one mip, one layer,
    /// etc.). The barrier emitted will cover only that range.
    pub fn read_subresource(self, image: ImageId, range: ImageSubresourceRange) -> Self {
        self.use_subresource(image, ResourceState::ShaderRead, range)
    }

    /// Declares an image access in an arbitrary state — a storage-image write, a
    /// copy destination, anything the named helpers do not cover.
    pub fn use_image(mut self, image: ImageId, state: ResourceState) -> Self {
        self.images.push(ImageAccess {
            image,
            state,
            attachment: None,
            range: None,
        });
        self
    }

    /// Declares an image access confined to a specific sub-resource range.
    ///
    /// The graph emits a barrier scoped to `range` rather than the whole image.
    /// Passes that read one mip and write another on the same image declare
    /// disjoint ranges; the graph still tracks one whole-image state (emitting
    /// conservative barriers when ranges differ), which is correct for the
    /// linear pass model.
    pub fn use_subresource(
        mut self,
        image: ImageId,
        state: ResourceState,
        range: ImageSubresourceRange,
    ) -> Self {
        self.images.push(ImageAccess {
            image,
            state,
            attachment: None,
            range: Some(range),
        });
        self
    }

    /// Declares that this pass shader-reads `buffer` — a uniform block, a
    /// pulled vertex stream, an instance array.
    pub fn read_buffer(self, buffer: BufferId) -> Self {
        self.use_buffer(buffer, ResourceState::ShaderRead)
    }

    /// Declares that this pass reads `buffer` as an index buffer.
    pub fn index_buffer(self, buffer: BufferId) -> Self {
        self.use_buffer(buffer, ResourceState::IndexBuffer)
    }

    /// Declares a buffer access in an arbitrary state.
    pub fn use_buffer(mut self, buffer: BufferId, state: ResourceState) -> Self {
        self.buffers.push(BufferAccess { buffer, state });
        self
    }

    /// Adds the pass to the graph, with `body` as the recording callback.
    ///
    /// `body` runs inside the pass scope: the graph has already emitted the
    /// barriers, opened the pass and set a full-target viewport and scissor, so
    /// a body is normally a pipeline bind, a bind group and a draw. A
    /// [`PassKind::Copy`] body runs outside every scope instead — see
    /// [`RenderGraph::add_copy_pass`].
    pub fn execute(self, body: impl FnOnce(&mut PassContext<'_>) + 'a) {
        self.graph.passes.push(Pass {
            label: self.label,
            kind: self.kind,
            queue: self.queue,
            images: self.images,
            buffers: self.buffers,
            body: Box::new(body),
        });
    }
}
