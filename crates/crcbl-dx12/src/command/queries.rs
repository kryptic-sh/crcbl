//! Query sets, pass timestamps and statistics, and the operations that drive them.

use core::ops::Range;

use crcbl_hal::{
    BufferHandle,
    HalError,
    MemoryLocation,
    PassStatisticsWrites,
    PassTimestampWrites,
    QuerySetHandle,
};
use windows::core::Interface;

use crate::device::QuerySetRef;
use crate::query::{
    self,
    QueryLayout,
};

use super::{
    CountedQuery,
    Dx12CommandEncoder,
    WrittenQueries,
};

impl Dx12CommandEncoder {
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
    pub(super) fn open_pass_timestamps(
        &mut self,
        what: &'static str,
        writes: Option<PassTimestampWrites>,
    ) {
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
    pub(super) fn open_pass_statistics(
        &mut self,
        what: &'static str,
        writes: Option<PassStatisticsWrites>,
    ) {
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
    pub(super) fn note_mesh_draw(&mut self) {
        if self.pipeline.as_ref().is_some_and(|bound| bound.amplified) {
            self.task_drawn = true;
        }
    }

    /// Ends the query [`open_pass_statistics`](Self::open_pass_statistics)
    /// began. A no-op for a pass nothing counts.
    pub(super) fn close_pass_statistics(&mut self) {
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
    pub(super) fn resolve_written_queries(&mut self) {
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
    pub(super) fn close_pass_timestamps(&mut self) {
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
    pub(super) fn reset_query_set_impl(&mut self, set: QuerySetHandle, range: Range<u32>) {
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
    pub(super) fn resolve_query_set_impl(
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
}
