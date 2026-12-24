//! Compiled graph representation, human-readable dump, and execution.

use core::fmt;

use crcbl_hal::{
    Barriers, BufferBarrier, BufferHandle, ColorAttachment, CommandEncoder, ComputePassDesc,
    DepthStencilAttachment, Device, ImageBarrier, ImageHandle, ImageSubresourceRange,
    ImageViewHandle, LoadOp, QueueHandle, QueueTransfer, Rect2d, RenderPassDesc, ResourceState,
    StoreOp, Viewport,
};

use crate::timing::PassTimers;
use crate::transient::{TransientBufferDesc, TransientImageDesc, TransientPool, TransientUse};

use super::{
    Attachment, BufferAccess, BufferId, BufferNode, BufferSource, GraphBarriers, GraphError,
    ImageAccess, ImageId, ImageNode, ImageSource, PassBody, PassKind, Slot,
};

/// One pass, after compilation.
pub struct CompiledPass<'a> {
    pub(super) label: String,
    pub(super) kind: PassKind,
    pub(super) queue: QueueHandle,
    /// Barriers emitted **before** this pass opens.
    pub(super) barriers: GraphBarriers,
    /// Barriers emitted **after** this pass closes: the release half of a
    /// queue-ownership transfer whose acquire a later pass records. Empty in
    /// every single-queue frame, which is every frame the MVP runs.
    pub(super) release_barriers: GraphBarriers,
    pub(super) images: Vec<ImageAccess>,
    pub(super) buffers: Vec<BufferAccess>,
    pub(super) render_area: Rect2d,
    pub(super) body: PassBody<'a>,
}

impl fmt::Debug for CompiledPass<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompiledPass")
            .field("label", &self.label)
            .field("kind", &self.kind)
            .field("barriers", &self.barriers)
            .finish_non_exhaustive()
    }
}

impl CompiledPass<'_> {
    /// The pass's name, as it appears in captures and in the dump.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Whether it is a render or a compute pass.
    #[must_use]
    pub const fn kind(&self) -> PassKind {
        self.kind
    }

    /// The barriers emitted immediately before it.
    #[must_use]
    pub const fn barriers(&self) -> &GraphBarriers {
        &self.barriers
    }

    /// The barriers emitted immediately after it — the release half of any
    /// queue-ownership transfer a later pass acquires. See
    /// [`crcbl_hal::QueueTransfer`] on why a transfer is two barriers.
    #[must_use]
    pub const fn release_barriers(&self) -> &GraphBarriers {
        &self.release_barriers
    }

    /// The queue it was declared on.
    ///
    /// Always the graph's default in the MVP — uploads share the
    /// graphics+compute queue — but the field is what makes a second queue
    /// additive rather than a barrier-model rewrite, which
    /// stage 2's corrections require from the start.
    #[must_use]
    pub const fn queue(&self) -> QueueHandle {
        self.queue
    }

    /// The region a render pass covers. Zero-sized for a compute pass.
    #[must_use]
    pub const fn render_area(&self) -> Rect2d {
        self.render_area
    }

    /// Whether it declared a read of `buffer`.
    ///
    /// Compilation walks passes in declaration order and never reorders them,
    /// so a pass that omits the declaration still runs after the barrier the
    /// first reader earned — the omission is invisible in the compiled
    /// barriers. This is what lets a test assert the declaration itself.
    #[must_use]
    pub fn reads_buffer(&self, buffer: BufferId) -> bool {
        self.buffers
            .iter()
            .any(|access| access.buffer == buffer && access.state == ResourceState::ShaderRead)
    }
}

/// A compiled graph: ordered passes, exact barriers, and a transient plan.
pub struct CompiledGraph<'a> {
    pub(super) images: Vec<ImageNode>,
    pub(super) buffers: Vec<BufferNode>,
    pub(super) passes: Vec<CompiledPass<'a>>,
    /// Barriers returning imported resources to their required final states.
    pub(super) final_barriers: GraphBarriers,
    pub(super) image_slots: Vec<Slot>,
    pub(super) buffer_slots: Vec<Slot>,
    pub(super) transient_images: Vec<TransientImageDesc>,
    pub(super) transient_buffers: Vec<TransientBufferDesc>,
    /// What this frame leaves each physical transient image in, parallel to
    /// `transient_images`. Handed to the pool by
    /// [`CompiledGraph::execute`] so the *next* frame's first barrier has a
    /// source scope; computed here because compilation is what knows it.
    pub(super) transient_image_end: Vec<TransientUse>,
    /// The same for buffers.
    pub(super) transient_buffer_end: Vec<TransientUse>,
    /// What this frame leaves each [`InitialClaim::Tracked`](crate::graph::InitialClaim::Tracked) import in, which
    /// is [`ImportedImage::final_state`](crate::graph::ImportedImage::final_state) because the trailing barrier is what
    /// reaches it. Handed to the pool by [`CompiledGraph::execute`], where the
    /// next frame's [`RenderGraph::compile`](crate::graph::RenderGraph::compile) checks a declaration against it.
    pub(super) imported_image_end: Vec<(ImageHandle, ResourceState)>,
    /// The same for every imported buffer, which is all of them: a buffer
    /// import has no [`InitialClaim::Acquired`](crate::graph::InitialClaim::Acquired) counterpart to leave out.
    pub(super) imported_buffer_end: Vec<(BufferHandle, ResourceState)>,
}

impl fmt::Debug for CompiledGraph<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompiledGraph")
            .field("passes", &self.passes)
            .field("final_barriers", &self.final_barriers)
            .field("transient_images", &self.transient_images)
            .field("transient_buffers", &self.transient_buffers)
            .finish_non_exhaustive()
    }
}

impl<'a> CompiledGraph<'a> {
    /// The compiled passes, in execution order.
    #[must_use]
    pub fn passes(&self) -> &[CompiledPass<'a>] {
        &self.passes
    }

    /// The barriers emitted after the last pass, returning imported resources to
    /// the states their owners require.
    #[must_use]
    pub const fn final_barriers(&self) -> &GraphBarriers {
        &self.final_barriers
    }

    /// How many physical images the transients were packed onto.
    ///
    /// Lower than the number of transients declared exactly when aliasing
    /// happened, which is what makes the saving assertable.
    #[must_use]
    pub fn physical_image_count(&self) -> usize {
        self.transient_images.len()
    }

    /// How many physical buffers the transients were packed onto.
    #[must_use]
    pub fn physical_buffer_count(&self) -> usize {
        self.transient_buffers.len()
    }

    /// Whether two virtual images share one physical image.
    #[must_use]
    pub fn images_alias(&self, first: ImageId, second: ImageId) -> bool {
        matches!(
            (
                self.image_slots.get(first.index()),
                self.image_slots.get(second.index())
            ),
            (Some(Slot::Transient(a)), Some(Slot::Transient(b))) if a == b
        )
    }

    /// Every barrier the frame will emit, batch by batch, ending with the final
    /// batch. The shape a test asserts on.
    #[must_use]
    pub fn barrier_batches(&self) -> Vec<&GraphBarriers> {
        self.passes
            .iter()
            .flat_map(|pass| [&pass.barriers, &pass.release_barriers])
            .chain(core::iter::once(&self.final_barriers))
            .filter(|batch| !batch.is_empty())
            .collect()
    }

    /// The graph, as text a human reads.
    ///
    /// Stage 2 §2.4's debug-tools principle: "the graph
    /// must be able to explain itself", and its exit criteria require the dump
    /// to be "readable and correct for the sandbox frame". Every line is derived
    /// from the compiled form rather than re-walked from the declarations, so a
    /// dump that says a barrier happened is evidence that it will.
    #[must_use]
    pub fn dump(&self) -> String {
        let mut out = String::new();
        self.write_dump(&mut out).expect("writing to a String");
        out
    }

    fn write_dump(&self, out: &mut impl fmt::Write) -> fmt::Result {
        let aliased = self
            .image_slots
            .iter()
            .filter(|slot| matches!(slot, Slot::Transient(_)))
            .count()
            .saturating_sub(self.transient_images.len());
        writeln!(
            out,
            "render graph: {} pass(es), {} transient image(s) on {} physical, \
             {} transient buffer(s) on {} physical, {} barrier(s)",
            self.passes.len(),
            self.transient_image_users(),
            self.transient_images.len(),
            self.transient_buffer_users(),
            self.transient_buffers.len(),
            self.passes
                .iter()
                .map(|pass| pass.barriers.len() + pass.release_barriers.len())
                .sum::<usize>()
                + self.final_barriers.len(),
        )?;
        if aliased > 0 {
            writeln!(out, "  aliasing saved {aliased} physical image(s)")?;
        }

        for (index, pass) in self.passes.iter().enumerate() {
            self.write_barriers(out, &pass.barriers, &format!("[{index}] "))?;
            writeln!(
                out,
                "[{index}] {} pass {:?}  {}x{}",
                pass.kind.name(),
                pass.label,
                pass.render_area.width,
                pass.render_area.height
            )?;
            for access in &pass.images {
                let node = &self.images[access.image.index()];
                let role = match access.attachment {
                    Some(Attachment::Color {
                        index, load, store, ..
                    }) => {
                        format!("color[{index}] load={load:?} store={store:?}")
                    }
                    Some(Attachment::Depth {
                        load, store, write, ..
                    }) => format!(
                        "depth load={load:?} store={store:?} write={}",
                        if write { "yes" } else { "no" }
                    ),
                    None => "sampled/storage".to_string(),
                };
                writeln!(
                    out,
                    "        image  {:<20} {:<20} {role} [{}]",
                    node.label,
                    format!("{:?}", access.state),
                    self.slot_note(self.image_slots[access.image.index()]),
                )?;
            }
            for access in &pass.buffers {
                let node = &self.buffers[access.buffer.index()];
                writeln!(
                    out,
                    "        buffer {:<20} {:<20} [{}]",
                    node.label,
                    format!("{:?}", access.state),
                    self.slot_note(self.buffer_slots[access.buffer.index()]),
                )?;
            }
            self.write_barriers(out, &pass.release_barriers, &format!("[{index}] release "))?;
        }

        self.write_barriers(out, &self.final_barriers, "[final] ")?;
        Ok(())
    }

    fn transient_image_users(&self) -> usize {
        self.image_slots
            .iter()
            .filter(|slot| matches!(slot, Slot::Transient(_)))
            .count()
    }

    fn transient_buffer_users(&self) -> usize {
        self.buffer_slots
            .iter()
            .filter(|slot| matches!(slot, Slot::Transient(_)))
            .count()
    }

    fn slot_note(&self, slot: Slot) -> String {
        match slot {
            Slot::Imported => "imported".to_string(),
            Slot::Transient(index) => format!("transient #{index}"),
        }
    }

    fn write_barriers(
        &self,
        out: &mut impl fmt::Write,
        barriers: &GraphBarriers,
        prefix: &str,
    ) -> fmt::Result {
        if barriers.is_empty() {
            return Ok(());
        }
        writeln!(out, "{prefix}barriers ({})", barriers.len())?;
        for barrier in &barriers.images {
            writeln!(
                out,
                "        image  {:<20} {:>18} -> {:<18}{}",
                self.images[barrier.image.index()].label,
                format!("{:?}", barrier.from),
                format!("{:?}", barrier.to),
                queue_note(barrier.queue_transfer),
            )?;
        }
        for barrier in &barriers.buffers {
            writeln!(
                out,
                "        buffer {:<20} {:>18} -> {:<18}{}",
                self.buffers[barrier.buffer.index()].label,
                format!("{:?}", barrier.from),
                format!("{:?}", barrier.to),
                queue_note(barrier.queue_transfer),
            )?;
        }
        Ok(())
    }

    /// Records the whole frame into `encoder`.
    ///
    /// Realises the transients out of `pool`, then for each pass in order:
    /// emits its barrier batch as one call, opens the pass — naming the two
    /// queries `timers` gave it, which the backend samples where the pass opens
    /// and closes — sets a full-target viewport and scissor, runs the body and
    /// closes the pass. A [`PassKind::Copy`] is the exception twice over: its
    /// body runs with no scope open at all, because that is the only place the
    /// seam permits a copy, and having no scope it has no boundary to time.
    /// Finally emits the barriers that return
    /// imported resources to their required states, and tells `pool` what this
    /// frame left each physical transient in — which is what the *next* frame's
    /// first barrier uses as its source scope.
    ///
    /// `pool` must be the one [`RenderGraph::compile`](crate::graph::RenderGraph::compile) was given, or the
    /// barriers name states the resources are not in.
    ///
    /// The encoder is left outside any pass, with nothing to clean up.
    ///
    /// # Errors
    ///
    /// [`GraphError::Hal`] if the pool could not create a transient. Nothing
    /// else can fail here — everything checkable was checked at compile time.
    pub fn execute(
        self,
        device: &dyn Device,
        pool: &mut TransientPool,
        encoder: &mut dyn CommandEncoder,
        mut timers: Option<&mut PassTimers>,
    ) -> Result<(), GraphError> {
        let realised = self.realise(device, pool)?;
        let Self {
            images,
            passes,
            final_barriers,
            transient_images,
            transient_buffers,
            transient_image_end,
            transient_buffer_end,
            imported_image_end,
            imported_buffer_end,
            ..
        } = self;

        if let Some(timers) = timers.as_deref_mut() {
            timers.begin_frame(device, encoder, &passes);
        }

        for (index, pass) in passes.into_iter().enumerate() {
            emit(encoder, &images, &realised, &pass.barriers);
            // The pass's own boundaries, not a call around it: the seam takes a
            // timestamp only where a pass opens and closes, so the barriers just
            // emitted are outside what this pass will report.
            let timestamp_writes = timers
                .as_deref()
                .and_then(|timers| timers.pass_writes(index));
            let statistics_writes = timers
                .as_deref()
                .and_then(|timers| timers.pass_statistics(index));

            match pass.kind {
                PassKind::Render => {
                    let (colors, depth_stencil) = attachments(&realised, &pass.images);
                    encoder.begin_render_pass(&RenderPassDesc {
                        label: Some(&pass.label),
                        color_attachments: &colors,
                        depth_stencil_attachment: depth_stencil,
                        render_area: pass.render_area,
                        timestamp_writes,
                        statistics_writes,
                    });
                    // Dynamic state, set by the graph rather than by every pass
                    // body: a pipeline that baked a viewport in would have to be
                    // rebuilt on every resize, and every body would otherwise
                    // repeat the same two lines with the same chance of using
                    // the wrong extent.
                    encoder.set_viewport(&Viewport::from_size(
                        pass.render_area.width,
                        pass.render_area.height,
                    ));
                    encoder.set_scissor(&pass.render_area);
                }
                PassKind::Compute => {
                    encoder.begin_compute_pass(&ComputePassDesc {
                        label: Some(&pass.label),
                        timestamp_writes,
                        statistics_writes,
                    });
                }
                // Nothing is opened: a copy is only legal outside every scope.
                PassKind::Copy => {}
            }

            {
                let mut context = PassContext {
                    device,
                    encoder,
                    realised: &realised,
                    render_area: pass.render_area,
                };
                (pass.body)(&mut context);
            }

            match pass.kind {
                PassKind::Render => encoder.end_render_pass(),
                PassKind::Compute => encoder.end_compute_pass(),
                PassKind::Copy => {}
            }
            // The release half of any queue-ownership transfer a later pass
            // acquires. Outside the pass scope, because the seam only allows
            // barriers there.
            emit(encoder, &images, &realised, &pass.release_barriers);
        }

        emit(encoder, &images, &realised, &final_barriers);

        // The handover to the next frame. It happens after the commands are
        // recorded rather than during compilation because a graph that is
        // compiled and dropped ran nothing, and a pool that remembered a frame
        // that never happened would order the following frame against writes
        // the GPU never performed.
        for (slot, desc) in transient_images.iter().enumerate() {
            pool.set_image_use(
                *desc,
                ordinal(&transient_images, slot),
                transient_image_end[slot],
            );
        }
        for (slot, desc) in transient_buffers.iter().enumerate() {
            pool.set_buffer_use(
                *desc,
                ordinal(&transient_buffers, slot),
                transient_buffer_end[slot],
            );
        }
        // The same handover for the imports the owner says it tracks, and for
        // the same reason one turn further out: the next graph's `compile` is
        // what reads these, and it reads them to *refuse* a declaration that
        // disagrees rather than to barrier against them.
        for (image, state) in imported_image_end {
            pool.set_imported_image_use(image, state);
        }
        for (buffer, state) in imported_buffer_end {
            pool.set_imported_buffer_use(buffer, state);
        }
        Ok(())
    }

    fn realise(
        &self,
        device: &dyn Device,
        pool: &mut TransientPool,
    ) -> Result<Realised, GraphError> {
        pool.begin_frame();
        let mut physical_images = Vec::with_capacity(self.transient_images.len());
        for desc in &self.transient_images {
            physical_images.push(pool.image(device, *desc)?);
        }
        let mut physical_buffers = Vec::with_capacity(self.transient_buffers.len());
        for desc in &self.transient_buffers {
            physical_buffers.push(pool.buffer(device, *desc)?);
        }

        let images = self
            .images
            .iter()
            .zip(&self.image_slots)
            .map(|(node, slot)| match (slot, node.source) {
                (Slot::Imported, ImageSource::Imported(imported)) => {
                    (imported.image, imported.view)
                }
                (Slot::Transient(index), _) => physical_images[*index],
                // Unreachable: `compile` assigns `Imported` only to imported
                // nodes. Stated as a panic rather than an `unwrap` so the
                // invariant is named where it is relied on.
                (Slot::Imported, ImageSource::Transient(_)) => {
                    unreachable!("a transient image was assigned the imported slot")
                }
            })
            .collect();
        let buffers = self
            .buffers
            .iter()
            .zip(&self.buffer_slots)
            .map(|(node, slot)| match (slot, node.source) {
                (Slot::Imported, BufferSource::Imported(imported)) => imported.buffer,
                (Slot::Transient(index), _) => physical_buffers[*index],
                (Slot::Imported, BufferSource::Transient(_)) => {
                    unreachable!("a transient buffer was assigned the imported slot")
                }
            })
            .collect();

        Ok(Realised { images, buffers })
    }
}

fn queue_note(transfer: Option<QueueTransfer>) -> String {
    transfer.map_or_else(String::new, |transfer| {
        format!("  queue {:?} -> {:?}", transfer.from, transfer.to)
    })
}

/// Virtual resources resolved to real handles, for the duration of one
/// [`CompiledGraph::execute`].
#[derive(Debug)]
struct Realised {
    images: Vec<(ImageHandle, ImageViewHandle)>,
    buffers: Vec<BufferHandle>,
}

/// What a pass body is handed.
///
/// It has an encoder already inside the pass scope, the device (for the rare
/// body that has to build something against a transient's handle), and a way to
/// turn a virtual id into the handle it landed on.
#[derive(Debug)]
pub struct PassContext<'a> {
    device: &'a dyn Device,
    encoder: &'a mut dyn CommandEncoder,
    realised: &'a Realised,
    render_area: Rect2d,
}

impl PassContext<'_> {
    /// The encoder, already inside this pass's scope.
    pub fn encoder(&mut self) -> &mut dyn CommandEncoder {
        self.encoder
    }

    /// The device, for a body that must create something against a transient's
    /// handle — a bind group naming a graph-owned image view, typically.
    #[must_use]
    pub fn device(&self) -> &dyn Device {
        self.device
    }

    /// The handle a virtual image landed on.
    ///
    /// # Panics
    ///
    /// If `id` came from a different graph.
    #[must_use]
    pub fn image(&self, id: ImageId) -> ImageHandle {
        self.realised.images[id.index()].0
    }

    /// The view of a virtual image.
    ///
    /// Stable frame to frame while the graph's shape is, which is what lets a
    /// caller cache a bind group against it and rebuild only on a resize.
    ///
    /// # Panics
    ///
    /// If `id` came from a different graph.
    #[must_use]
    pub fn image_view(&self, id: ImageId) -> ImageViewHandle {
        self.realised.images[id.index()].1
    }

    /// The handle a virtual buffer landed on.
    ///
    /// # Panics
    ///
    /// If `id` came from a different graph.
    #[must_use]
    pub fn buffer(&self, id: BufferId) -> BufferHandle {
        self.realised.buffers[id.index()]
    }

    /// The region this pass renders, in pixels. The viewport and scissor are
    /// already set to it.
    #[must_use]
    pub const fn render_area(&self) -> Rect2d {
        self.render_area
    }
}

fn emit(
    encoder: &mut dyn CommandEncoder,
    images: &[ImageNode],
    realised: &Realised,
    barriers: &GraphBarriers,
) {
    if barriers.is_empty() {
        return;
    }
    let image_barriers: Vec<ImageBarrier> = barriers
        .images
        .iter()
        .map(|barrier| ImageBarrier {
            image: realised.images[barrier.image.index()].0,
            range: barrier.range.unwrap_or_else(|| {
                ImageSubresourceRange::all(images[barrier.image.index()].format())
            }),
            from: barrier.from,
            to: barrier.to,
            queue_transfer: barrier.queue_transfer,
        })
        .collect();
    let buffer_barriers: Vec<BufferBarrier> = barriers
        .buffers
        .iter()
        .map(|barrier| BufferBarrier {
            buffer: realised.buffers[barrier.buffer.index()],
            from: barrier.from,
            to: barrier.to,
            queue_transfer: barrier.queue_transfer,
        })
        .collect();
    encoder.pipeline_barrier(&Barriers {
        buffers: &buffer_barriers,
        images: &image_barriers,
        global: false,
    });
}

fn attachments(
    realised: &Realised,
    accesses: &[ImageAccess],
) -> (Vec<ColorAttachment>, Option<DepthStencilAttachment>) {
    let mut colors: Vec<(u32, ColorAttachment)> = Vec::new();
    let mut depth_stencil = None;
    for access in accesses {
        let view = realised.images[access.image.index()].1;
        match access.attachment {
            Some(Attachment::Color {
                index,
                load,
                store,
                clear,
            }) => colors.push((
                index,
                ColorAttachment {
                    view,
                    resolve: None,
                    load,
                    store,
                    clear,
                },
            )),
            Some(Attachment::Depth {
                load,
                store,
                clear,
                write,
            }) => {
                depth_stencil = Some(DepthStencilAttachment {
                    view,
                    // `PassBuilder::depth_read` declares
                    // `ResourceState::DepthStencilRead`, which puts the image in
                    // a *different* layout from a written depth attachment. The
                    // backend cannot infer that from the ops, so the pass's own
                    // `write` flag is what tells it.
                    read_only: !write,
                    depth_load: load,
                    depth_store: store,
                    // No stencil plane in anything the engine renders yet; a
                    // `D32_SFLOAT` attachment has none to load or store.
                    stencil_load: LoadOp::DontCare,
                    stencil_store: StoreOp::Discard,
                    clear,
                });
            }
            None => {}
        }
    }
    // Attachment order in the descriptor is shader-output order, which is the
    // `index` a caller gave — not the order it happened to declare them in.
    colors.sort_by_key(|(index, _)| *index);
    (
        colors
            .into_iter()
            .map(|(_, attachment)| attachment)
            .collect(),
        depth_stencil,
    )
}

/// How many earlier entries of `descs` carry the same description as `descs[at]`.
///
/// The pool hands out the *n*-th resource of a description for the *n*-th
/// request, and [`CompiledGraph::realise`] requests them in slot order — so this
/// is the number that turns "physical slot 3" into "the pool entry slot 3 will
/// get", both before it has been realised and after.
pub(super) fn ordinal<D: PartialEq>(descs: &[D], at: usize) -> usize {
    descs[..at]
        .iter()
        .filter(|other| **other == descs[at])
        .count()
}
