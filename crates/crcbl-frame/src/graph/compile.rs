//! Graph compilation: validation, transient aliasing, and barrier synthesis.

use crcbl_hal::{
    BufferHandle, ImageAspect, ImageHandle, ImageSubresourceRange, QueueHandle, QueueTransfer,
    Rect2d, ResourceState,
};

use crate::transient::{TransientBufferDesc, TransientImageDesc, TransientPool, TransientUse};

use super::compiled::ordinal;
use super::tracking::{ImageTracker, Subrect, Tracked, subrect_of};
use super::{
    Attachment, BufferId, BufferNode, BufferSource, CompiledGraph, CompiledPass, GraphBarriers,
    GraphBufferBarrier, GraphError, GraphImageBarrier, ImageId, ImageNode, ImageSource,
    InitialClaim, Pass, PassKind, RenderGraph, Slot,
};

/// Array layers a [`TransientImageDesc`](crate::transient::TransientImageDesc) image has. The pool creates them
/// single-layer, and the description has no field to say otherwise.
const TRANSIENT_LAYERS: u32 = 1;

pub(super) fn compile<'a>(
    graph: RenderGraph<'a>,
    pool: &TransientPool,
) -> Result<CompiledGraph<'a>, GraphError> {
    let RenderGraph {
        images,
        buffers,
        passes,
        default_queue: _,
        import_conflict,
    } = graph;

    // First, because it is the earliest thing that went wrong: every check
    // below runs against a node whose declaration is already known to have been
    // contradicted, so any error they found would be about the wrong half.
    if let Some(conflict) = import_conflict {
        return Err(conflict);
    }
    validate(&images, &buffers, &passes)?;
    validate_imports(&images, &buffers, pool)?;

    let mut allocation = allocate(&images, &buffers, &passes, pool)?;
    let compiled = compile_passes(&images, passes, &mut allocation)?;
    let final_barriers = final_barriers(&images, &buffers, &allocation);
    let record = pool_record(&images, &buffers, &allocation);

    Ok(CompiledGraph {
        images,
        buffers,
        passes: compiled,
        final_barriers,
        image_slots: allocation.image_slots,
        buffer_slots: allocation.buffer_slots,
        transient_images: allocation.transient_images,
        transient_buffers: allocation.transient_buffers,
        transient_image_end: record.transient_image_end,
        transient_buffer_end: record.transient_buffer_end,
        imported_image_end: record.imported_image_end,
        imported_buffer_end: record.imported_buffer_end,
    })
}

/// The transient aliasing plan and the per-resource trackers compilation
/// starts from.
struct Allocation {
    image_slots: Vec<Slot>,
    buffer_slots: Vec<Slot>,
    transient_images: Vec<TransientImageDesc>,
    transient_buffers: Vec<TransientBufferDesc>,
    image_state: Vec<ImageTracker>,
    transient_image_state: Vec<ImageTracker>,
    buffer_state: Vec<Tracked>,
    transient_buffer_state: Vec<Tracked>,
}

/// Packs transients onto physical slots and seeds every state tracker from
/// where the pool left its resource.
fn allocate(
    images: &[ImageNode],
    buffers: &[BufferNode],
    passes: &[Pass<'_>],
    pool: &TransientPool,
) -> Result<Allocation, GraphError> {
    let image_lifetimes = lifetimes(passes.len(), passes.iter().map(|pass| &pass.images), |a| {
        a.image.0
    });
    let buffer_lifetimes = lifetimes(passes.len(), passes.iter().map(|pass| &pass.buffers), |a| {
        a.buffer.0
    });

    // Aliasing: pack transients onto as few physical resources as their
    // lifetimes allow.
    let mut transient_images = Vec::new();
    let image_slots = assign(
        images,
        &image_lifetimes,
        |node| match node.source {
            ImageSource::Transient(desc) => Some(desc),
            ImageSource::Imported(_) => None,
        },
        |node| node.label.clone(),
        &mut transient_images,
    )?;
    let mut transient_buffers = Vec::new();
    let buffer_slots = assign(
        buffers,
        &buffer_lifetimes,
        |node| match node.source {
            BufferSource::Transient(desc) => Some(desc),
            BufferSource::Imported(_) => None,
        },
        |node| node.label.clone(),
        &mut transient_buffers,
    )?;

    // State tracking is per **physical** resource, because that is what a
    // barrier actually names. Imported resources get one tracker each (keyed by
    // their own id); transients share one per physical slot.
    //
    // Every tracker starts where its resource actually is. For an import that
    // is what the owner declared; for a transient it is what the pool remembers
    // of the last frame that used the very same handle, which is the whole of
    // the cross-frame fix.
    let image_state: Vec<ImageTracker> = images
        .iter()
        .zip(&image_slots)
        .map(|(node, slot)| match (slot, node.source) {
            (Slot::Imported, ImageSource::Imported(imported)) => {
                ImageTracker::new(Subrect::UNBOUNDED, Tracked::declared(imported.initial))
            }
            _ => ImageTracker::new(
                Subrect::UNBOUNDED,
                Tracked::declared(ResourceState::Undefined),
            ),
        })
        .collect();
    let transient_image_state: Vec<ImageTracker> = (0..transient_images.len())
        .map(|slot| {
            let desc = transient_images[slot];
            ImageTracker::new(
                // A transient is a single-layer 2D image whose level count the
                // description now states, so a range naming a level it does not
                // have is a compile error rather than a barrier on nothing.
                Subrect::bounded(desc.mip_levels.max(1), 1),
                Tracked::carried(pool.image_use(desc, ordinal(&transient_images, slot))),
            )
        })
        .collect();
    let buffer_state: Vec<Tracked> = buffers
        .iter()
        .zip(&buffer_slots)
        .map(|(node, slot)| Tracked {
            state: match (slot, node.source) {
                (Slot::Imported, BufferSource::Imported(imported)) => imported.initial,
                _ => ResourceState::Undefined,
            },
            queue: None,
            last_pass: None,
        })
        .collect();
    let transient_buffer_state: Vec<Tracked> = (0..transient_buffers.len())
        .map(|slot| {
            Tracked::carried(
                pool.buffer_use(transient_buffers[slot], ordinal(&transient_buffers, slot)),
            )
        })
        .collect();

    Ok(Allocation {
        image_slots,
        buffer_slots,
        transient_images,
        transient_buffers,
        image_state,
        transient_image_state,
        buffer_state,
        transient_buffer_state,
    })
}

/// Compiles each pass in declaration order, emitting the barriers it needs and
/// the release half of any queue transfer.
fn compile_passes<'a>(
    images: &[ImageNode],
    passes: Vec<Pass<'a>>,
    allocation: &mut Allocation,
) -> Result<Vec<CompiledPass<'a>>, GraphError> {
    let mut compiled: Vec<CompiledPass<'a>> = Vec::with_capacity(passes.len());
    for (index, pass) in passes.into_iter().enumerate() {
        let mut barriers = GraphBarriers::default();

        for access in &pass.images {
            let node = &images[access.image.index()];
            let aspect = access
                .range
                .map_or_else(|| ImageAspect::of(node.format()), |range| range.aspect);
            let slot = allocation.image_slots[access.image.index()];
            let tracked = tracker(
                slot,
                access.image.0,
                &mut allocation.image_state,
                &mut allocation.transient_image_state,
            );
            let rect = access
                .range
                .map_or(tracked.bounds, |range| subrect_of(range, tracked.bounds));
            for sub in tracked.transition(rect, access.state, pass.queue, index) {
                let range = match sub.rect {
                    None => access.range,
                    Some(piece) => Some(piece.to_range(aspect)),
                };
                let barrier = GraphImageBarrier {
                    image: access.image,
                    from: sub.from,
                    to: access.state,
                    queue_transfer: sub.queue_transfer,
                    range,
                };
                // A transfer is *two* barriers with identical fields: a release
                // on the source queue and an acquire on the destination
                // (`crcbl_hal::QueueTransfer`). The release goes after the last
                // pass that used the resource, which is the only point at which
                // the source queue is finished with it.
                if sub.queue_transfer.is_some()
                    && let Some(source) = sub.last_pass
                {
                    compiled[source].release_barriers.images.push(barrier);
                }
                barriers.images.push(barrier);
            }
        }
        for access in &pass.buffers {
            let slot = allocation.buffer_slots[access.buffer.index()];
            let tracked = tracker(
                slot,
                access.buffer.0,
                &mut allocation.buffer_state,
                &mut allocation.transient_buffer_state,
            );
            if let Some(barrier) = transition(tracked, access.state, pass.queue, index) {
                let compiled_barrier = GraphBufferBarrier {
                    buffer: access.buffer,
                    from: barrier.0,
                    to: access.state,
                    queue_transfer: barrier.1,
                };
                if barrier.1.is_some()
                    && let Some(source) = barrier.2
                {
                    compiled[source]
                        .release_barriers
                        .buffers
                        .push(compiled_barrier);
                }
                barriers.buffers.push(compiled_barrier);
            }
        }

        let render_area = render_area(images, &pass)?;
        compiled.push(CompiledPass {
            label: pass.label,
            kind: pass.kind,
            queue: pass.queue,
            barriers,
            release_barriers: GraphBarriers::default(),
            images: pass.images,
            buffers: pass.buffers,
            render_area,
            body: pass.body,
        });
    }
    Ok(compiled)
}

/// Return every imported resource to the state its owner requires.
///
/// This is the barrier that used to be hand-written after the render pass in
/// `apps/sandbox`, and the reason it can be computed rather than remembered.
fn final_barriers(
    images: &[ImageNode],
    buffers: &[BufferNode],
    allocation: &Allocation,
) -> GraphBarriers {
    let mut final_barriers = GraphBarriers::default();
    for (index, node) in images.iter().enumerate() {
        let ImageSource::Imported(imported) = node.source else {
            continue;
        };
        let tracker = &allocation.image_state[index];
        let aspect = ImageAspect::of(imported.format);
        let whole = tracker.segments.len() == 1;
        // `!=` rather than `needs_barrier`: this transition guards nothing —
        // the graph is finished with the resource — so its only job is to leave
        // the layout its owner asked for. A write-after-write between two passes
        // is a hazard and gets a barrier; a write followed by *nothing* is not.
        for (rect, tracked) in &tracker.segments {
            if tracked.state != imported.final_state {
                final_barriers.images.push(GraphImageBarrier {
                    image: ImageId(u32::try_from(index).expect("a frame has few resources")),
                    from: tracked.state,
                    to: imported.final_state,
                    queue_transfer: None,
                    range: if whole {
                        None
                    } else {
                        Some(rect.to_range(aspect))
                    },
                });
            }
        }
    }
    for (index, node) in buffers.iter().enumerate() {
        let BufferSource::Imported(imported) = node.source else {
            continue;
        };
        let tracked = allocation.buffer_state[index];
        if tracked.state != imported.final_state {
            final_barriers.buffers.push(GraphBufferBarrier {
                buffer: BufferId(u32::try_from(index).expect("a frame has few resources")),
                from: tracked.state,
                to: imported.final_state,
                queue_transfer: None,
            });
        }
    }
    final_barriers
}

/// What the pool is told once these commands are actually recorded.
struct PoolRecord {
    transient_image_end: Vec<TransientUse>,
    transient_buffer_end: Vec<TransientUse>,
    imported_image_end: Vec<(ImageHandle, ResourceState)>,
    imported_buffer_end: Vec<(BufferHandle, ResourceState)>,
}

/// Reads the ending state of every resource off the trackers and the imports.
fn pool_record(
    images: &[ImageNode],
    buffers: &[BufferNode],
    allocation: &Allocation,
) -> PoolRecord {
    // What the pool is told once these commands are actually recorded. Read off
    // the trackers rather than re-derived, so the state the next frame barriers
    // against is by construction the state this frame's last barrier reached.
    let transient_image_end = allocation
        .transient_image_state
        .iter()
        .map(ImageTracker::end)
        .collect();
    let transient_buffer_end = allocation
        .transient_buffer_state
        .iter()
        .map(|t| t.end())
        .collect();
    // Read off the declaration rather than off the tracker, because the loop
    // above has just made them the same thing: every segment of an imported
    // image that is not already at `final_state` gets a trailing barrier into
    // it, so `final_state` is where the image is once this frame has run.
    //
    // One entry per handle rather than per import call, and one trailing
    // barrier for the same reason: `RenderGraph::import_image` gives a repeat
    // import the id the first one got, so there is no second node here to
    // barrier the image somewhere else and then overwrite the ledger with it.
    let imported_image_end = images
        .iter()
        .filter_map(|node| match node.source {
            ImageSource::Imported(imported) if imported.claim == InitialClaim::Tracked => {
                Some((imported.image, imported.final_state))
            }
            _ => None,
        })
        .collect();
    // And every imported buffer, for the same reason off the same loop, with no
    // subset to select: there is no buffer whose declaration the graph takes on
    // trust, so there is none whose ending state it has no business recording.
    let imported_buffer_end = buffers
        .iter()
        .filter_map(|node| match node.source {
            BufferSource::Imported(imported) => Some((imported.buffer, imported.final_state)),
            BufferSource::Transient(_) => None,
        })
        .collect();

    PoolRecord {
        transient_image_end,
        transient_buffer_end,
        imported_image_end,
        imported_buffer_end,
    }
}

fn tracker<'s, T>(
    slot: Slot,
    id: u32,
    per_resource: &'s mut [T],
    per_slot: &'s mut [T],
) -> &'s mut T {
    match slot {
        Slot::Imported => &mut per_resource[id as usize],
        Slot::Transient(index) => &mut per_slot[index],
    }
}

/// Decides whether a transition is needed, and updates the tracker.
///
/// Returns `(from, queue_transfer)` when a barrier must be emitted.
///
/// There is no special case for a physical slot changing hands. It used to
/// start such a transition from [`ResourceState::Undefined`], on the argument
/// that the outgoing resource's pixels are garbage to the incoming one and
/// discarding them is free. The pixels are indeed garbage — but `Undefined` on
/// this seam does not only mean "discard", it means "no source scope", and the
/// outgoing resource's *writes* are not garbage: they are in flight. Naming the
/// real previous state costs nothing here (one handle, one description, so
/// there is no layout change and nothing to decompress) and is the difference
/// between the two uses being ordered and racing.
fn transition(
    tracked: &mut Tracked,
    want: ResourceState,
    queue: QueueHandle,
    pass: usize,
) -> Option<(ResourceState, Option<QueueTransfer>, Option<usize>)> {
    let queue_transfer = match tracked.queue {
        Some(previous) if previous != queue => Some(QueueTransfer {
            from: previous,
            to: queue,
        }),
        _ => None,
    };
    let from = tracked.state;
    let source_pass = tracked.last_pass;
    tracked.queue = Some(queue);
    tracked.last_pass = Some(pass);

    // A queue-family transfer is a barrier even between two identical states:
    // ownership has to move, or the second queue reads memory the first has not
    // released.
    if !ResourceState::needs_barrier(from, want) && queue_transfer.is_none() {
        return None;
    }
    tracked.state = want;
    Some((from, queue_transfer, source_pass))
}

/// First and last pass index that touches each resource.
fn lifetimes<'p, A: 'p, I>(
    pass_count: usize,
    accesses: impl Iterator<Item = I>,
    id_of: impl Fn(&A) -> u32,
) -> Vec<Option<(usize, usize)>>
where
    I: IntoIterator<Item = &'p A>,
{
    let mut spans: Vec<Option<(usize, usize)>> = Vec::new();
    for (pass, list) in accesses.enumerate() {
        debug_assert!(pass < pass_count);
        for access in list {
            let id = id_of(access) as usize;
            if spans.len() <= id {
                spans.resize(id + 1, None);
            }
            spans[id] = Some(match spans[id] {
                Some((first, last)) => (first.min(pass), last.max(pass)),
                None => (pass, pass),
            });
        }
    }
    spans
}

/// Packs transients onto physical slots, reusing one whose lifetime has ended.
fn assign<N, D: Copy + PartialEq>(
    nodes: &[N],
    spans: &[Option<(usize, usize)>],
    desc_of: impl Fn(&N) -> Option<D>,
    label_of: impl Fn(&N) -> String,
    physical: &mut Vec<D>,
) -> Result<Vec<Slot>, GraphError> {
    // `free_from[slot]` is the first pass at which the slot is available again.
    let mut free_from: Vec<usize> = Vec::new();
    let mut slots = Vec::with_capacity(nodes.len());

    // Ordered by first use so a single left-to-right sweep is optimal for the
    // interval-packing problem this is: identical descriptions, no preemption.
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|index| {
        spans
            .get(*index)
            .copied()
            .flatten()
            .map_or(usize::MAX, |s| s.0)
    });

    slots.resize(nodes.len(), Slot::Imported);
    for index in order {
        let Some(desc) = desc_of(&nodes[index]) else {
            continue;
        };
        let Some((first, last)) = spans.get(index).copied().flatten() else {
            return Err(GraphError::UnusedTransient {
                resource: label_of(&nodes[index]),
            });
        };
        let reused =
            (0..physical.len()).find(|slot| physical[*slot] == desc && free_from[*slot] <= first);
        let slot = match reused {
            Some(slot) => slot,
            None => {
                physical.push(desc);
                free_from.push(0);
                physical.len() - 1
            }
        };
        free_from[slot] = last + 1;
        slots[index] = Slot::Transient(slot);
    }
    Ok(slots)
}

/// Checks every checkable import against what the last graph left it in.
///
/// The half of validation that needs the pool, which is why it is not inside
/// [`validate`]: everything there is a property of the declarations alone, and
/// this is a property of the declarations *and* the frames before them.
///
/// Every buffer import is checkable and only a [`InitialClaim::Tracked`] image
/// is — see [`ImportedBuffer`](crate::graph::ImportedBuffer) for why the asymmetry belongs to the resources
/// rather than to this function.
///
/// Silence for a resource the ledger has never heard of is deliberate and is
/// not a hole. The ledger records what a graph left, so an absent entry means no
/// graph has left this one in anything — an image an upload put into
/// [`ResourceState::ShaderRead`] before any frame ran is the ordinary case, and
/// there is no previous frame for the declaration to be wrong about.
fn validate_imports(
    images: &[ImageNode],
    buffers: &[BufferNode],
    pool: &TransientPool,
) -> Result<(), GraphError> {
    for node in images {
        let ImageSource::Imported(imported) = node.source else {
            continue;
        };
        if imported.claim != InitialClaim::Tracked {
            continue;
        }
        let Some(left) = pool.imported_image_use(imported.image) else {
            continue;
        };
        if left != imported.initial {
            return Err(GraphError::ImportStateMismatch {
                resource: node.label.clone(),
                declared: imported.initial,
                left,
            });
        }
    }
    for node in buffers {
        let BufferSource::Imported(imported) = node.source else {
            continue;
        };
        let Some(left) = pool.imported_buffer_use(imported.buffer) else {
            continue;
        };
        if left != imported.initial {
            return Err(GraphError::BufferImportStateMismatch {
                resource: node.label.clone(),
                declared: imported.initial,
                left,
            });
        }
    }
    Ok(())
}

fn validate(
    images: &[ImageNode],
    buffers: &[BufferNode],
    passes: &[Pass<'_>],
) -> Result<(), GraphError> {
    for pass in passes {
        let mut seen_depth = false;
        for (position, access) in pass.images.iter().enumerate() {
            if pass.kind != PassKind::Render && access.attachment.is_some() {
                return Err(GraphError::AttachmentOutsideRenderPass {
                    kind: pass.kind.name(),
                    pass: pass.label.clone(),
                    resource: images[access.image.index()].label.clone(),
                });
            }
            if matches!(access.attachment, Some(Attachment::Depth { .. })) {
                if seen_depth {
                    return Err(GraphError::DuplicateDepthAttachment {
                        pass: pass.label.clone(),
                    });
                }
                seen_depth = true;
            }
            // A transient states how many levels and layers it has, so a range
            // naming one it does not is a mistake the graph can name here
            // rather than a barrier on nothing three passes later. An import
            // does not say, so there is nothing to check.
            if let (Some(range), ImageSource::Transient(desc)) =
                (access.range, images[access.image.index()].source)
            {
                let mip_levels = desc.mip_levels.max(1);
                let mips_ok = range.mip_count == ImageSubresourceRange::ALL
                    || range.base_mip.saturating_add(range.mip_count) <= mip_levels;
                let layers_ok = range.layer_count == ImageSubresourceRange::ALL
                    || range.base_layer.saturating_add(range.layer_count) <= TRANSIENT_LAYERS;
                if !mips_ok || !layers_ok || range.base_mip >= mip_levels {
                    return Err(GraphError::SubresourceOutOfRange {
                        pass: pass.label.clone(),
                        resource: images[access.image.index()].label.clone(),
                        base_mip: range.base_mip,
                        mip_count: range.mip_count,
                        base_layer: range.base_layer,
                        layer_count: range.layer_count,
                        mip_levels,
                        layers: TRANSIENT_LAYERS,
                    });
                }
            }
            for other in &pass.images[position + 1..] {
                if other.image != access.image {
                    continue;
                }
                if other.state != access.state {
                    return Err(GraphError::ConflictingAccess {
                        pass: pass.label.clone(),
                        resource: images[access.image.index()].label.clone(),
                        first: access.state,
                        second: other.state,
                    });
                }
                if other.range == access.range {
                    return Err(GraphError::DuplicateDeclaration {
                        pass: pass.label.clone(),
                        resource: images[access.image.index()].label.clone(),
                    });
                }
            }
        }
        for (position, access) in pass.buffers.iter().enumerate() {
            for other in &pass.buffers[position + 1..] {
                if other.buffer != access.buffer {
                    continue;
                }
                if other.state != access.state {
                    return Err(GraphError::ConflictingAccess {
                        pass: pass.label.clone(),
                        resource: buffers[access.buffer.index()].label.clone(),
                        first: access.state,
                        second: other.state,
                    });
                }
                return Err(GraphError::DuplicateDeclaration {
                    pass: pass.label.clone(),
                    resource: buffers[access.buffer.index()].label.clone(),
                });
            }
        }
    }
    Ok(())
}

fn render_area(images: &[ImageNode], pass: &Pass<'_>) -> Result<Rect2d, GraphError> {
    if pass.kind != PassKind::Render {
        return Ok(Rect2d::from_size(0, 0));
    }
    let mut area: Option<(&str, (u32, u32))> = None;
    for access in &pass.images {
        if access.attachment.is_none() {
            continue;
        }
        let node = &images[access.image.index()];
        let extent = node.extent();
        match area {
            None => area = Some((&node.label, extent)),
            Some((first, first_extent)) if first_extent != extent => {
                return Err(GraphError::AttachmentExtentMismatch {
                    pass: pass.label.clone(),
                    first: first.to_string(),
                    first_extent,
                    second: node.label.clone(),
                    second_extent: extent,
                });
            }
            Some(_) => {}
        }
    }
    match area {
        Some((_, (width, height))) => Ok(Rect2d::from_size(width, height)),
        None => Err(GraphError::NoAttachments {
            pass: pass.label.clone(),
        }),
    }
}
