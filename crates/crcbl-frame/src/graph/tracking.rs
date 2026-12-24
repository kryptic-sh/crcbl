//! Per-resource and per-subresource state tracking during compilation.

use crcbl_hal::{ImageSubresourceRange, QueueHandle, QueueTransfer, ResourceState};

use crate::transient::TransientUse;

/// Per-physical-resource tracking during compilation.
///
/// Keyed on the *physical* resource, and seeded from what that resource was
/// last used for — [`ImportedImage::initial`](crate::graph::ImportedImage::initial) for an import, the pool's memory
/// of the previous frame for a transient. There is no "and now the slot is
/// fresh" case: a slot handed from one virtual resource to another is the same
/// object, in the state the previous one left it, and the module docs explain
/// why pretending otherwise loses the barrier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Tracked {
    pub(super) state: ResourceState,
    pub(super) queue: Option<QueueHandle>,
    /// Index of the pass in *this* graph that last used it, which is where the
    /// release half of a queue-ownership transfer has to be recorded.
    pub(super) last_pass: Option<usize>,
}

impl Tracked {
    pub(super) const fn carried(last: TransientUse) -> Self {
        Self {
            state: last.state,
            queue: last.queue,
            last_pass: None,
        }
    }

    pub(super) const fn declared(state: ResourceState) -> Self {
        Self {
            state,
            queue: None,
            last_pass: None,
        }
    }

    pub(super) const fn end(self) -> TransientUse {
        TransientUse {
            state: self.state,
            queue: self.queue,
        }
    }
}

/// A half-open mip × layer rectangle of one image.
///
/// The unit of image state tracking. Whole-image is just the rectangle covering
/// everything — the graph does not need a second representation for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Subrect {
    mips: (u32, u32),
    layers: (u32, u32),
}

impl Subrect {
    /// The rectangle a resource with unknown extents starts at. Imported
    /// images do not say how many levels or layers they have, and every access
    /// to one in this engine covers the whole thing.
    pub(super) const UNBOUNDED: Self = Self {
        mips: (0, u32::MAX),
        layers: (0, u32::MAX),
    };

    pub(super) const fn bounded(mip_levels: u32, layers: u32) -> Self {
        Self {
            mips: (0, mip_levels),
            layers: (0, layers),
        }
    }

    const fn is_empty(self) -> bool {
        self.mips.0 >= self.mips.1 || self.layers.0 >= self.layers.1
    }

    fn intersect(self, other: Self) -> Self {
        Self {
            mips: (self.mips.0.max(other.mips.0), self.mips.1.min(other.mips.1)),
            layers: (
                self.layers.0.max(other.layers.0),
                self.layers.1.min(other.layers.1),
            ),
        }
    }

    /// `self` minus `cut`, as up to four disjoint rectangles.
    ///
    /// `cut` must already be an intersection with `self`, so the pieces tile
    /// the difference exactly.
    fn subtract(self, cut: Self) -> Vec<Self> {
        let mut out = Vec::new();
        if cut.mips.0 > self.mips.0 {
            out.push(Self {
                mips: (self.mips.0, cut.mips.0),
                layers: self.layers,
            });
        }
        if self.mips.1 > cut.mips.1 {
            out.push(Self {
                mips: (cut.mips.1, self.mips.1),
                layers: self.layers,
            });
        }
        if cut.layers.0 > self.layers.0 {
            out.push(Self {
                mips: cut.mips,
                layers: (self.layers.0, cut.layers.0),
            });
        }
        if self.layers.1 > cut.layers.1 {
            out.push(Self {
                mips: cut.mips,
                layers: (cut.layers.1, self.layers.1),
            });
        }
        out
    }

    pub(super) fn to_range(self, aspect: crcbl_hal::ImageAspect) -> ImageSubresourceRange {
        ImageSubresourceRange {
            aspect,
            base_mip: self.mips.0,
            mip_count: if self.mips.1 == u32::MAX {
                ImageSubresourceRange::ALL
            } else {
                self.mips.1 - self.mips.0
            },
            base_layer: self.layers.0,
            layer_count: if self.layers.1 == u32::MAX {
                ImageSubresourceRange::ALL
            } else {
                self.layers.1 - self.layers.0
            },
        }
    }
}

/// `ALL` means "every remaining", so it resolves against the image's own size.
pub(super) fn subrect_of(range: ImageSubresourceRange, bounds: Subrect) -> Subrect {
    let mip_end = if range.mip_count == ImageSubresourceRange::ALL {
        bounds.mips.1
    } else {
        range.base_mip.saturating_add(range.mip_count)
    };
    let layer_end = if range.layer_count == ImageSubresourceRange::ALL {
        bounds.layers.1
    } else {
        range.base_layer.saturating_add(range.layer_count)
    };
    Subrect {
        mips: (range.base_mip, mip_end),
        layers: (range.base_layer, layer_end),
    }
}

/// One transition the tracker decided is needed.
#[derive(Clone, Copy, Debug)]
pub(super) struct SubBarrier {
    pub(super) from: ResourceState,
    pub(super) queue_transfer: Option<QueueTransfer>,
    /// The part of the image it covers, or `None` when the whole access range
    /// is in one state and the access's own range already describes it.
    pub(super) rect: Option<Subrect>,
    /// Pass that last used this part, for the release half of a transfer.
    pub(super) last_pass: Option<usize>,
}

/// Per-**subresource** image state.
///
/// A whole-image tracker was wrong in a way that only a per-mip pass could
/// notice, and did: writing mip 0 and then mip 1 produced a barrier on mip 1
/// whose `from` was the state mip 0 had been left in, which mip 1 had never
/// been in. A barrier that names a source state its subresource never occupied
/// is a barrier the driver is free to interpret as covering nothing.
#[derive(Clone, Debug)]
pub(super) struct ImageTracker {
    pub(super) bounds: Subrect,
    /// Disjoint rectangles tiling `bounds`, each with the state of that part.
    pub(super) segments: Vec<(Subrect, Tracked)>,
}

impl ImageTracker {
    pub(super) fn new(bounds: Subrect, tracked: Tracked) -> Self {
        Self {
            bounds,
            segments: vec![(bounds, tracked)],
        }
    }

    /// Applies an access covering `rect`, returning the barriers it needs.
    pub(super) fn transition(
        &mut self,
        rect: Subrect,
        want: ResourceState,
        queue: QueueHandle,
        pass: usize,
    ) -> Vec<SubBarrier> {
        let mut outside: Vec<(Subrect, Tracked)> = Vec::new();
        let mut inside: Vec<(Subrect, Tracked)> = Vec::new();
        for (segment, tracked) in self.segments.drain(..) {
            let overlap = segment.intersect(rect);
            if overlap.is_empty() {
                outside.push((segment, tracked));
                continue;
            }
            outside.extend(
                segment
                    .subtract(overlap)
                    .into_iter()
                    .map(|piece| (piece, tracked)),
            );
            inside.push((overlap, tracked));
        }

        let mut barriers = Vec::new();
        for (piece, tracked) in &inside {
            let queue_transfer = match tracked.queue {
                Some(previous) if previous != queue => Some(QueueTransfer {
                    from: previous,
                    to: queue,
                }),
                _ => None,
            };
            // A queue-family transfer is a barrier even between two identical
            // states: ownership has to move, or the second queue reads memory
            // the first has not released.
            if ResourceState::needs_barrier(tracked.state, want) || queue_transfer.is_some() {
                barriers.push(SubBarrier {
                    from: tracked.state,
                    queue_transfer,
                    rect: Some(*piece),
                    last_pass: tracked.last_pass,
                });
            }
        }

        // The common case: every part of the access was in one state, so the
        // access's own declared range describes the barrier exactly and there
        // is no reason to spell out the pieces.
        if barriers.len() == inside.len()
            && barriers.windows(2).all(|pair| {
                pair[0].from == pair[1].from && pair[0].queue_transfer == pair[1].queue_transfer
            })
        {
            barriers.truncate(1.min(barriers.len()));
            if let Some(first) = barriers.first_mut() {
                first.rect = None;
            }
        }

        let entered = Tracked {
            state: want,
            queue: Some(queue),
            last_pass: Some(pass),
        };
        self.segments = outside;
        for (piece, tracked) in inside {
            // A read that needed no barrier stays in the state it was in — two
            // reads of the same kind are the same state by definition.
            let state = if ResourceState::needs_barrier(tracked.state, want) {
                want
            } else {
                tracked.state
            };
            self.segments.push((piece, Tracked { state, ..entered }));
        }
        self.coalesce();
        barriers
    }

    /// Collapses back to one segment once the whole image agrees again, so a
    /// frame of whole-image passes never grows the list.
    fn coalesce(&mut self) {
        let Some((_, first)) = self.segments.first().copied() else {
            return;
        };
        if self.segments.iter().all(|(_, tracked)| *tracked == first) {
            self.segments = vec![(self.bounds, first)];
        }
    }

    /// The state of the base subresource.
    ///
    /// [`TransientUse`] holds one state per resource, so a frame that leaves an
    /// image in mixed states can only hand the pool the one the next frame's
    /// whole-image barrier will name — which is the base level's.
    pub(super) fn end(&self) -> TransientUse {
        self.segments
            .iter()
            .find(|(rect, _)| {
                rect.mips.0 == self.bounds.mips.0 && rect.layers.0 == self.bounds.layers.0
            })
            .or_else(|| self.segments.first())
            .map_or_else(TransientUse::default, |(_, tracked)| tracked.end())
    }
}
