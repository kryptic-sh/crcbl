//! Query sets, their results, and the GPU clock.

use crcbl_hal::{
    BackendKind, BufferDesc, BufferUsage, Device, Features, HalError, MemoryLocation, QuerySetDesc,
    QuerySetHandle,
};
use windows::Win32::Graphics::Direct3D12::{D3D12_QUERY_HEAP_DESC, D3D12_RANGE, ID3D12QueryHeap};

use super::{Dx12Device, FIRST_NODE, QuerySetEntry, Retired, creation_error, label_object};
use crate::query::QueryLayout;
use crate::{conv, debug, grant, handle, query};

impl Dx12Device {
    /// Waits for every submission naming `set`, then copies its resolved
    /// results into `out`, starting at `first_query`. `out` holds whole queries
    /// of the set's [`QueryLayout`], [`QueryLayout::counters`] words each, and
    /// the layout is returned so the caller can read them.
    ///
    /// The read under both [`Device::query_results`] and
    /// [`Device::pipeline_statistics`], which differ in the sets they accept and
    /// in what they make of the words; every bound the copy relies on is checked
    /// here rather than left to them.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`]; [`HalError::InvalidDescriptor`] for an `out` that
    /// is not whole queries or a range past the end of the set; and
    /// [`HalError::Backend`] from the wait or the map.
    fn read_resolved(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<QueryLayout, HalError> {
        let (layout, pending, resolve) = {
            let state = self.state();
            let entry = handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?;
            let counters = entry.layout.counters();
            let words = out.len() as u64;
            if !words.is_multiple_of(counters) {
                return Err(HalError::InvalidDescriptor(format!(
                    "{words} words are not whole {:?} queries of {counters} counters each",
                    entry.layout
                )));
            }
            query::check_range(entry.count, first_query, words / counters)?;
            let resolve =
                handle::lookup(&state.buffers, "buffer", entry.resolve, self.inner.owner)?
                    .raw
                    .clone();
            (entry.layout, entry.last_submission, resolve)
        };
        if out.is_empty() {
            return Ok(layout);
        }
        // Without the state lock, so other threads keep recording and
        // submitting meanwhile. Zero for a set no submission has named, which
        // the fence has reached from creation. `resolve` is this call's own
        // reference, so a set destroyed during the wait cannot free it.
        self.inner.wait_for(pending)?;

        // `out` is whole queries of this layout, checked above, so the bytes it
        // holds are exactly the span the resolve buffer has for them, and the
        // copy below cannot be told to overrun either.
        let bytes = size_of_val(out);
        let offset = query::span_bytes(layout, u64::from(first_query));

        // A `D3D12_RANGE` is expressed in `usize`; only reachable on a 32-bit
        // host, where the resolve buffer could not have existed either.
        let begin = usize::try_from(offset).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "query offset {offset} does not fit this host's address space"
            ))
        })?;
        // The read range is not decoration on a readback heap: it is what tells
        // the runtime which bytes the CPU is about to look at.
        let read = D3D12_RANGE {
            Begin: begin,
            End: begin + bytes,
        };
        let mut mapped: *mut core::ffi::c_void = core::ptr::null_mut();
        // SAFETY: `resolve` is a live buffer on the readback heap this device
        // created with the set, and subresource 0 is the only one a buffer has.
        // Both pointers name live locals.
        unsafe { resolve.Map(0, Some(&read), Some(&mut mapped)) }.map_err(|error| {
            // A failed Map is where a removed device surfaces on this
            // backend — the readback is the first call that touches
            // memory the GPU was writing — so it is the one place the
            // breadcrumbs are worth most. Without this the caller gets
            // 0x887A0005 and no diagnosis, which is what a CI run
            // reproducing a device removal actually printed.
            // Still `Backend`, not `DeviceLost`: a Map can fail for reasons
            // that are not a removal, and `debug::diagnosis` returns the
            // empty string on a healthy device, so the variant must not be
            // decided by the diagnostic being attached.
            HalError::Backend(format!(
                "ID3D12Resource::Map failed: {error}{}",
                debug::diagnosis(&self.inner.raw)
            ))
        })?;
        if mapped.is_null() {
            return Err(HalError::Backend(
                "ID3D12Resource::Map reported success and wrote no pointer".to_string(),
            ));
        }
        // SAFETY: `mapped` points at the resolve buffer's whole allocation,
        // which `create_query_set` sized for the set's whole query count, and
        // the span was bounds-checked against that count above. The two regions
        // cannot overlap: `out` is a caller-owned slice and the source is the
        // buffer's own mapping. The fence has passed the last submission naming
        // the set, whose lists ended with the resolve, so every byte it wrote
        // is visible.
        //
        // Copied as **bytes** into `out`, rather than as `u64`s out of the
        // mapping: `Map` promises no particular alignment for the pointer it
        // returns, so a `*const u64` built from it would be an unaligned read,
        // while `out` is a `&mut [u64]` and is aligned by construction. D3D12
        // wrote the results in this machine's own byte order, so the bytes are
        // the values.
        unsafe {
            core::ptr::copy_nonoverlapping(
                mapped.cast::<u8>().add(begin),
                out.as_mut_ptr().cast::<u8>(),
                bytes,
            );
        }
        // SAFETY: the matching `Unmap`. The written range is empty because this
        // call wrote nothing.
        unsafe {
            resolve.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        }
        Ok(layout)
    }

    pub(super) fn create_query_set_impl(
        &self,
        desc: &QuerySetDesc<'_>,
    ) -> Result<QuerySetHandle, HalError> {
        // Before the heap is sized. Occlusion is refused whatever the grant:
        // see `crcbl_hal::NO_OCCLUSION_QUERY_VERB`. The occlusion arms of
        // `conv::query_types` and `QueryLayout` are left standing —
        // `D3D12_QUERY_TYPE_OCCLUSION` is what a begin/end verb would resolve,
        // and those arms are what it would reach.
        grant::check_query_set(desc.kind, self.inner.caps.features)?;
        let layout = QueryLayout::of(desc.kind, self.inner.mesh_statistics);
        let bytes = query::resolve_buffer_bytes(layout, desc.count)?;
        let (heap_type, query_type) = conv::query_types(layout);
        let heap_desc = D3D12_QUERY_HEAP_DESC {
            Type: heap_type,
            Count: desc.count,
            NodeMask: FIRST_NODE,
        };
        let mut heap: Option<ID3D12QueryHeap> = None;
        // SAFETY: `heap_desc` is a live, fully initialised local borrowed for
        // the duration of the call, `heap` is a live `Option` the call writes
        // through, and `ID3D12QueryHeap` is the IID asked for. A failure leaves
        // it `None`, which is why it is read back rather than assumed.
        unsafe { self.inner.raw.CreateQueryHeap(&heap_desc, &mut heap) }
            .map_err(|error| creation_error(&self.inner.raw, "CreateQueryHeap", &error))?;
        let raw = heap.ok_or_else(|| {
            HalError::Backend("CreateQueryHeap reported success and wrote no heap".to_string())
        })?;

        // A plain seam buffer, so the resolve destination is allocated,
        // labelled and released by exactly the code every other buffer is.
        // `HostReadback` is what makes it mappable *and* what leaves it
        // permanently in `COPY_DEST`, which is the state `ResolveQueryData`
        // requires of a destination — so the resolve needs no barrier.
        let resolve_label = desc.label.map(|label| format!("{label} [resolve]"));
        let resolve = self.create_buffer(&BufferDesc {
            label: resolve_label.as_deref(),
            size: bytes,
            usage: BufferUsage::QUERY_RESOLVE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })?;

        if let Some(label) = desc.label {
            label_object(&raw, label);
        }
        let handle = self.state().query_sets.insert(QuerySetEntry {
            owner: self.inner.owner.id,
            raw,
            layout,
            query_type,
            count: desc.count,
            void: if matches!(
                layout,
                QueryLayout::Statistics | QueryLayout::StatisticsWithMesh
            ) {
                vec![false; desc.count as usize]
            } else {
                Vec::new()
            },
            resolve,
            last_submission: 0,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn destroy_query_set_impl(&self, set: QuerySetHandle) {
        let taken = {
            let mut state = self.state();
            let Some(entry) = handle::take_owned(&mut state.query_sets, set, self.inner.owner)
            else {
                return;
            };
            let at = state.next_fence_value;
            state
                .retire
                .park(at, Retired::QueryHeap { _raw: entry.raw });
            self.inner.poll_retire(&mut state);
            entry.resolve
        };
        // Outside the guard, because this takes the same lock and it is not
        // reentrant. The buffer's own reference goes here; a `query_results`
        // running concurrently holds its own clone for the length of its call,
        // and so cannot be mapping a released resource.
        self.destroy_buffer(taken);
    }

    pub(super) fn query_results_impl(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        {
            let state = self.state();
            let entry = handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?;
            query::check_range(entry.count, first_query, out.len() as u64)?;
            // The refusal is written as "this layout does not resolve one `u64`
            // per query" rather than as "this kind is statistics", so it is the
            // shape of `out` that decides it — and a fourth query kind wider
            // than a `u64` would be refused here rather than reading whichever
            // of its counters happened to come first.
            if entry.layout.counters() != 1 {
                return Err(HalError::Unsupported {
                    backend: BackendKind::Dx12,
                    what: "query_results reads one u64 per query and D3D12 resolves a whole \
                           D3D12_QUERY_DATA_PIPELINE_STATISTICS per statistics query; use \
                           pipeline_statistics, or resolve_query_set with a destination sized \
                           for that",
                });
            }
        }
        let layout = self.read_resolved(set, first_query, out)?; // The seam reports a timestamp in nanoseconds and D3D12 resolves ticks,
        // so the queue's frequency is spent here — the one place that knows it.
        // An occlusion count is a count and has no unit to convert.
        // `resolve_query_set` writes the raw ticks instead, which its own seam
        // documentation says and which this backend cannot change:
        // `ResolveQueryData` never reaches the CPU.
        if layout == QueryLayout::Timestamp {
            for value in out.iter_mut() {
                *value = query::timestamp_nanos(*value, self.inner.timestamp_frequency);
            }
        }
        Ok(())
    }

    pub(super) fn gpu_clock_impl(&self) -> Result<u64, HalError> {
        if !self.inner.caps.features.contains(Features::GPU_CLOCK) {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "gpu_clock on a device opened without Features::GPU_CLOCK",
            });
        }
        let mut gpu_ticks = 0u64;
        let mut cpu_ticks = 0u64;
        // SAFETY: `queue` is this device's live `ID3D12CommandQueue`, and both
        // pointers are to locals that outlive the call, which writes one `u64`
        // through each.
        unsafe {
            self.inner
                .queue
                .GetClockCalibration(&raw mut gpu_ticks, &raw mut cpu_ticks)
        }
        .map_err(|error| {
            HalError::Backend(format!(
                "ID3D12CommandQueue::GetClockCalibration failed: {error}{}",
                debug::diagnosis(&self.inner.raw)
            ))
        })?;
        Ok(query::timestamp_nanos(
            gpu_ticks,
            self.inner.timestamp_frequency,
        ))
    }

    pub(super) fn pipeline_statistics_impl(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [crcbl_hal::PipelineStatistics],
    ) -> Result<(), HalError> {
        let layout = {
            let state = self.state();
            handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?.layout
        };
        if !matches!(
            layout,
            QueryLayout::Statistics | QueryLayout::StatisticsWithMesh
        ) {
            return Err(HalError::InvalidDescriptor(format!(
                "pipeline_statistics reads a QueryKind::PipelineStatistics set, and this one is \
                 {layout:?}"
            )));
        }
        let counters = usize::try_from(layout.counters()).expect("a query's counters fit a usize");
        let mut words = vec![0u64; out.len() * counters];
        let layout = self.read_resolved(set, first_query, &mut words)?;
        let state = self.state();
        let void = &handle::lookup(&state.query_sets, "query set", set, self.inner.owner)?.void;
        let first = first_query as usize;
        for (index, (statistics, query)) in
            out.iter_mut().zip(words.chunks_exact(counters)).enumerate()
        {
            // A void count is no count: every stage `None`, never the zeros
            // the driver resolved.
            *statistics = if void.get(first + index) == Some(&true) {
                crcbl_hal::PipelineStatistics::default()
            } else {
                query::decode_statistics(layout, query)
            };
        }
        Ok(())
    }
}
