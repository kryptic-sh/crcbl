//! Query sets, pass timestamps and statistics, and the operations that drive them.

use core::ops::Range;

use ash::vk;
use ash::vk::Handle as _;

use crcbl_hal::{
    BufferHandle,
    HalError,
    PassStatisticsWrites,
    PassTimestampWrites,
    QueryKind,
    QuerySetHandle,
    ResourceState,
};

use crate::conv;

use super::{
    PassStatistics,
    Segment,
    VkCommandEncoder,
};

impl VkCommandEncoder {
    pub(super) fn reset_query_set_impl(&mut self, set: QuerySetHandle, range: Range<u32>) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let Ok((raw, mesh, _, count)) = self.device.query_set_pools(&state, set) else {
            drop(state);
            self.fail(HalError::invalid_handle("query set", set));
            return;
        };
        if range.end > count {
            drop(state);
            self.fail(HalError::InvalidDescriptor(format!(
                "query range {}..{} exceeds the set's {count} queries",
                range.start, range.end
            )));
            return;
        }
        drop(state);
        // A statistics set's mesh pool is reset with it, so a query a pass
        // never wrote there reads as unwritten rather than as an old pass's.
        for pool in core::iter::once(raw).chain(mesh) {
            self.use_object(pool.as_raw());
            // SAFETY: `self.raw` is recording outside a pass, `pool` is live,
            // and the range was bounds-checked against the set's query count,
            // which both of its pools hold.
            unsafe {
                self.device.raw.cmd_reset_query_pool(
                    self.raw,
                    pool,
                    range.start,
                    range.len() as u32,
                );
            }
        }
    }

    pub(super) fn resolve_query_set_impl(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let (Ok((raw, kind, count)), Ok(buffer)) = (
            self.device.query_set_raw(&state, set),
            self.device.buffer_raw(&state, dst),
        ) else {
            drop(state);
            self.fail(HalError::invalid_handle("query set or buffer", dst));
            return;
        };
        // A statistics set is two pools whose counts are merged on the way
        // out (see `crate::statistics`), so there is no "as the device wrote
        // them" to copy: the copy below would take one pool alone, one `u64`
        // apart where each query is several. Its read is
        // `Device::pipeline_statistics`.
        if kind == QueryKind::PipelineStatistics {
            drop(state);
            self.fail(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Vulkan,
                what: "resolve_query_set on a QueryKind::PipelineStatistics set: its counts \
                       are merged from two pools, read with Device::pipeline_statistics",
            });
            return;
        }
        if range.end > count {
            drop(state);
            self.fail(HalError::InvalidDescriptor(format!(
                "query range {}..{} exceeds the set's {count} queries",
                range.start, range.end
            )));
            return;
        }
        drop(state);
        self.use_object(raw.as_raw());
        self.use_object(buffer.as_raw());
        // SAFETY: `self.raw` is recording outside a pass; both objects are
        // live, the range was bounds-checked against the pool's query count,
        // and `dst` has `QUERY_RESOLVE`/`TRANSFER_DST` usage.
        unsafe {
            self.device.raw.cmd_copy_query_pool_results(
                self.raw,
                raw,
                range.start,
                range.len() as u32,
                buffer,
                dst_offset,
                core::mem::size_of::<u64>() as u64,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            );
        }
        // **The copy's write is made available here, not left to the caller's
        // next barrier.** The specification classes `vkCmdCopyQueryPoolResults`
        // as a copy — `COPY` stage, `TRANSFER_WRITE` access — so the seam's
        // `TransferDst` barrier that follows ought to be enough, and on AMD's
        // Windows driver it is not: measured on an RX 7900 XTX (driver
        // 25.10.36), a `TransferDst -> TransferSrc` barrier after the copy left
        // the buffer holding what it held before, and so did a global
        // `COPY`/`TRANSFER_WRITE` one. The results arrived once the source
        // scope named `ALL_COMMANDS` or `MEMORY_WRITE` — or
        // `COMPUTE_SHADER`/`SHADER_WRITE`, which suggests the driver copies
        // with a dispatch. Every stage and every write is the scope that
        // covers whichever engine a driver copies with. See
        // `docs/known-issues.md`, "AMD Windows Vulkan does not show a query
        // copy to a transfer barrier".
        //
        // The destination scope is `TransferDst`'s own, so the caller's
        // barrier out of that state chains onto this one exactly as it would
        // onto the copy.
        let written = range.len() as u64 * core::mem::size_of::<u64>() as u64;
        let dst = conv::state_masks(ResourceState::TransferDst);
        let barrier = [vk::BufferMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(dst.stage)
            .dst_access_mask(dst.access | vk::AccessFlags2::TRANSFER_READ)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .buffer(buffer)
            .offset(dst_offset)
            .size(written)];
        // SAFETY: `self.raw` is recording outside a pass and `buffer` is the
        // live destination the copy above wrote, over exactly the bytes it
        // wrote.
        unsafe {
            self.device.raw.cmd_pipeline_barrier2(
                self.raw,
                &vk::DependencyInfo::default().buffer_memory_barriers(&barrier),
            );
        }
    }

    /// Opens a pass's timestamps: writes the first and remembers the second.
    ///
    /// Called by `begin_render_pass`/`begin_compute_pass` **before** the scope
    /// opens, so the sample lands where the seam says the pass begins.
    /// `vkCmdWriteTimestamp2` is legal in either scope, so the placement is a
    /// choice rather than a constraint, and outside is the one that matches the
    /// other three backends.
    pub(super) fn open_pass_timestamps(
        &mut self,
        what: &'static str,
        writes: Option<PassTimestampWrites>,
    ) {
        self.pass_end_timestamp = None;
        let Some(writes) = writes else { return };
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let Ok((raw, kind, count)) = self.device.query_set_raw(&state, writes.set) else {
            drop(state);
            self.fail(HalError::invalid_handle("query set", writes.set));
            return;
        };
        drop(state);
        if kind != QueryKind::Timestamp {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} names a {kind:?} query set for its timestamps; a timestamp is written \
                 into a QueryKind::Timestamp set"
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
            if index >= count {
                self.fail(HalError::InvalidDescriptor(format!(
                    "{what} writes a timestamp into query {index} of a {count}-query set"
                )));
                return;
            }
        }
        self.use_object(raw.as_raw());
        // SAFETY: `self.raw` is recording, `raw` is a live timestamp pool whose
        // query was bounds-checked against its count, and the query has been
        // reset — `reset_query_set` is unconditional at the seam.
        unsafe {
            self.device.raw.cmd_write_timestamp2(
                self.raw,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                raw,
                writes.beginning_of_pass,
            );
        }
        self.pass_end_timestamp = Some((raw, writes.end_of_pass));
    }

    /// Takes up the statistics query a pass descriptor names. A compute pass
    /// begins it at once; a render pass begins it at its first draw, when the
    /// pool to count in is known (see [`crate::statistics`]).
    pub(super) fn open_pass_statistics(
        &mut self,
        what: &'static str,
        writes: Option<PassStatisticsWrites>,
        begin_now: bool,
    ) {
        self.pass_statistics = None;
        let Some(writes) = writes else { return };
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let Ok((raster, mesh, kind, count)) = self.device.query_set_pools(&state, writes.set)
        else {
            drop(state);
            self.fail(HalError::invalid_handle("query set", writes.set));
            return;
        };
        drop(state);
        if kind != QueryKind::PipelineStatistics {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} names a {kind:?} query set for its statistics; they are counted into \
                 a QueryKind::PipelineStatistics set"
            )));
            return;
        }
        if writes.query >= count {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} counts into query {} of a {count}-query set",
                writes.query
            )));
            return;
        }
        // The pools count graphics stages, which a query may only do on a
        // queue that has them.
        if self.family != self.device.graphics_family() {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} counts statistics on a queue without graphics; record the pass on \
                 the graphics queue"
            )));
            return;
        }
        self.use_object(raster.as_raw());
        if let Some(mesh) = mesh {
            self.use_object(mesh.as_raw());
        }
        self.pass_statistics = Some(PassStatistics {
            raster,
            mesh,
            query: writes.query,
            segment: Segment::NotBegun,
        });
        if begin_now {
            self.begin_segment(Segment::Raster);
        }
    }

    /// Begins the open pass's query in `segment`'s pool.
    fn begin_segment(&mut self, segment: Segment) {
        let Some(statistics) = self.pass_statistics.as_mut() else {
            return;
        };
        let pool = match segment {
            Segment::Raster => statistics.raster,
            Segment::Mesh => match statistics.mesh {
                Some(pool) => pool,
                None => {
                    statistics.segment = Segment::Ended;
                    return;
                }
            },
            Segment::NotBegun | Segment::Ended => return,
        };
        statistics.segment = segment;
        let query = statistics.query;
        // SAFETY: `self.raw` is recording, `pool` is a live statistics pool
        // this encoder retained in `open_pass_statistics`, whose query was
        // bounds-checked and reset (the seam requires it); passes do not nest
        // and a segment is ended before the next begins, so no other
        // statistics query is active.
        unsafe {
            self.device
                .raw
                .cmd_begin_query(self.raw, pool, query, vk::QueryControlFlags::empty());
        }
    }

    /// Ends the open pass's active segment, if one is.
    fn end_segment(&mut self) {
        let Some(statistics) = self.pass_statistics.as_mut() else {
            return;
        };
        let pool = match statistics.segment {
            Segment::Raster => statistics.raster,
            Segment::Mesh => statistics.mesh.unwrap_or(statistics.raster),
            Segment::NotBegun | Segment::Ended => return,
        };
        statistics.segment = Segment::Ended;
        let query = statistics.query;
        // SAFETY: the segment's query was begun on this command buffer by
        // `begin_segment` and is still active.
        unsafe { self.device.raw.cmd_end_query(self.raw, pool, query) };
    }

    /// Before a vertex-stage draw: the first draw of a counted pass begins
    /// its raster segment.
    pub(super) fn count_vertex_draw(&mut self) {
        if self.ok()
            && self
                .pass_statistics
                .is_some_and(|statistics| statistics.segment == Segment::NotBegun)
        {
            self.begin_segment(Segment::Raster);
        }
    }

    /// Before a mesh draw: the raster segment ends, since a mesh draw forbids
    /// its counters, and the mesh segment runs from here to the pass's end.
    pub(super) fn count_mesh_draw(&mut self) {
        let Some(segment) = self.pass_statistics.map(|statistics| statistics.segment) else {
            return;
        };
        if !self.ok() {
            return;
        }
        match segment {
            Segment::NotBegun => self.begin_segment(Segment::Mesh),
            Segment::Raster => {
                self.end_segment();
                self.begin_segment(Segment::Mesh);
            }
            Segment::Mesh | Segment::Ended => {}
        }
    }

    /// Ends the open pass's statistics, inside the rendering scope for a
    /// render pass since a query begun there must end there. A pass that drew
    /// nothing still writes its query, as an empty raster segment, so it reads
    /// as zeros rather than as never counted.
    pub(super) fn close_pass_statistics(&mut self) {
        let Some(statistics) = self.pass_statistics else {
            return;
        };
        if self.ok() {
            if statistics.segment == Segment::NotBegun {
                self.begin_segment(Segment::Raster);
            }
            self.end_segment();
        }
        self.pass_statistics = None;
    }

    /// Writes the closing half of [`open_pass_timestamps`](Self::open_pass_timestamps),
    /// after the scope has closed. A no-op for an untimed pass.
    pub(super) fn close_pass_timestamps(&mut self) {
        let Some((raw, index)) = self.pass_end_timestamp.take() else {
            return;
        };
        if !self.ok() {
            return;
        }
        // SAFETY: as for the opening write — the pool and the index were both
        // checked there, and the pool is retained in `references`.
        unsafe {
            self.device.raw.cmd_write_timestamp2(
                self.raw,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                raw,
                index,
            );
        }
    }
}
