//! Query sets, their results and the counter paths.

use std::sync::PoisonError;

use crcbl_hal::{
    BackendKind,
    Features,
    HalError,
    MemoryLocation,
    QueryKind,
    QuerySetDesc,
    QuerySetHandle,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    NSError,
    NSRange,
    NSString,
};
use objc2_metal::{
    MTLBuffer,
    MTLCommandBuffer,
    MTLCommandBufferStatus,
    // The counter-sampled query kinds: the descriptor `create_query_set` fills,
    // the buffer it gets back, the domain and code a refusal carries, and the
    // storage mode that makes `resolveCounterRange:` legal on the result.
    MTLCounterErrorDomain,
    MTLCounterSampleBuffer,
    MTLCounterSampleBufferDescriptor,
    MTLCounterSampleBufferError,
    MTLDevice,
    MTLResource,
    MTLStorageMode,
};

#[cfg(doc)]
use crcbl_hal::Device;

use crate::conv;
use crate::handle::{
    lookup,
    take_owned,
};

use super::{
    DeviceInner,
    DeviceState,
    MetalDevice,
    QuerySetEntry,
    QuerySetRaw,
    ResolvedQuerySet,
    STATISTICS_ARE_WIDER_THAN_A_U64,
    WITHOUT_PIPELINE_STATISTICS_QUERY,
    WITHOUT_TIMESTAMP_QUERY,
    to_ns,
    unsupported,
};

impl MetalDevice {
    pub(super) fn create_query_set_impl(
        &self,
        desc: &QuerySetDesc<'_>,
    ) -> Result<QuerySetHandle, HalError> {
        desc.kind.check_supported(BackendKind::Metal)?;
        crate::query::check_count(desc.count)?;
        let raw = match desc.kind {
            QueryKind::Occlusion => QuerySetRaw::Visibility(self.new_visibility_buffer(desc)?),
            QueryKind::Timestamp => QuerySetRaw::Counters(self.new_counter_sample_buffer(
                desc,
                Features::TIMESTAMP_QUERY,
                WITHOUT_TIMESTAMP_QUERY,
            )?),
            QueryKind::PipelineStatistics => {
                QuerySetRaw::Counters(self.new_counter_sample_buffer(
                    desc,
                    Features::PIPELINE_STATISTICS_QUERY,
                    WITHOUT_PIPELINE_STATISTICS_QUERY,
                )?)
            }
        };
        let handle = self.state().query_sets.insert(QuerySetEntry {
            owner: self.inner.id,
            kind: desc.kind,
            raw,
            count: desc.count,
            last_submission: None,
        });
        Ok(self.stamp(handle))
    }

    pub(super) fn destroy_query_set_impl(&self, set: QuerySetHandle) {
        let mut state = self.state();
        take_owned(&mut state.query_sets, set, &*self.inner);
    }

    /// Reads a query set after waiting for the last command buffer that named
    /// it, as [`Device::query_results`] states.
    pub(super) fn query_results_impl(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        let resolved = self.inner.query_set_raw(set)?;
        crate::query::check_range(resolved.count, first_query, out.len() as u64)?;
        // The refusal is written as "this kind does not resolve one `u64` per
        // query" rather than as "this kind is statistics", so it is the shape of
        // `out` that decides it — and a fourth query kind wider than a `u64`
        // would be refused here rather than reading whichever of its counters
        // happened to come first. `crcbl-dx12` frames it the same way.
        if crate::query::result_bytes(resolved.kind) != size_of::<u64>() as u64 {
            return Err(unsupported(STATISTICS_ARE_WIDER_THAN_A_U64));
        }
        if out.is_empty() {
            return Ok(());
        }
        // The blocking wait runs outside the state lock so other threads keep
        // recording and submitting; the handle is resolved again afterwards
        // because the set may have been destroyed while this thread waited.
        self.inner.wait_for_query_set(set)?;
        let resolved = self.inner.query_set_raw(set)?;
        crate::query::check_range(resolved.count, first_query, out.len() as u64)?;
        match &resolved.raw {
            QuerySetRaw::Visibility(raw) => {
                let state = self.state();
                let offset = crate::query::span_bytes(resolved.kind, u64::from(first_query));
                let contents = raw.contents();
                // SAFETY: `contents` points at the `buffer_bytes(count)` bytes of
                // a `Shared` allocation this device made for this set, and
                // `check_range` has just bounded `first_query + out.len()` by
                // that count — so the source span is inside the allocation. The
                // two regions cannot overlap: `out` is a caller-owned slice and
                // the source is the buffer's own storage. The pointer does not
                // escape this block, and the device lock is held for the whole
                // copy. The copy is byte-wise, so neither end needs an alignment
                // `contents` does not promise.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        contents.as_ptr().cast::<u8>().add(offset as usize),
                        out.as_mut_ptr().cast::<u8>(),
                        size_of_val(out),
                    );
                }
                drop(state);
            }
            QuerySetRaw::Counters(raw) => {
                // The state lock is held around `resolveCounterRange:`, as the
                // visibility arm holds it around `contents`; no call below
                // takes it again.
                let state = self.state();
                self.resolve_counters_into(&state, &resolved, raw, first_query, out);
                drop(state);
            }
        }
        Ok(())
    }

    /// The `MTLBuffer` a [`QueryKind::Occlusion`] set counts into.
    ///
    /// `HostReadback` is what makes it CPU-readable, which is what
    /// [`Device::query_results`] reads it through — the pool *is* the
    /// destination, so that read needs no resolve at all.
    ///
    /// # Errors
    ///
    /// [`HalError::OutOfDeviceMemory`] if the allocation fails.
    fn new_visibility_buffer(
        &self,
        desc: &QuerySetDesc<'_>,
    ) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>, HalError> {
        let bytes = crate::query::buffer_bytes(desc.count)?;
        let Some(raw) = self.inner.raw.newBufferWithLength_options(
            to_ns(bytes),
            conv::resource_options(MemoryLocation::HostReadback),
        ) else {
            // As `create_buffer`: nil is the allocation failing, and it is the
            // one failure the seam has a name for here.
            return Err(HalError::OutOfDeviceMemory);
        };
        if let Some(label) = desc.label {
            raw.setLabel(Some(&NSString::from_str(label)));
        }
        Ok(raw)
    }

    /// The `MTLCounterSampleBuffer` a counter-sampled query set is.
    ///
    /// `feature` and `missing` are the kind's, so one function serves both kinds
    /// and neither can be reported supported while its object cannot be built:
    /// the flag is checked here and `crate::adapter`'s `counter_set` — the same
    /// call `features_of` decided the flag with — is what names the set.
    ///
    /// # `Shared`, and it is the storage mode that makes a read possible
    ///
    /// `MTLCounterSampleBufferDescriptor` accepts `Shared` or `Private`, and
    /// `MTLCounterSampleBuffer::resolveCounterRange:` documents itself as usable
    /// "only with sample buffers that have MTLStorageModeShared". That call is
    /// the whole of [`Device::query_results`] for these kinds — the seam's "read
    /// results directly, without a resolve-to-buffer round trip" — so `Private`
    /// would trade a readable set for nothing this backend wants.
    /// [`resolve_query_set`](crcbl_hal::CommandEncoder::resolve_query_set) works
    /// either way, being a GPU-side resolve.
    ///
    /// # Errors
    ///
    /// [`HalError::Unsupported`] carrying `missing` when this device does not
    /// report `feature`, or saying the counter set is gone when the device
    /// reports it and no longer advertises the set, and
    /// [`HalError::OutOfDeviceMemory`] or [`HalError::Backend`] for a creation
    /// Metal refused — it answers `MTLCounterSampleBufferError::OutOfMemory`
    /// separately from the two that mean the descriptor or the driver was at
    /// fault.
    fn new_counter_sample_buffer(
        &self,
        desc: &QuerySetDesc<'_>,
        feature: Features,
        missing: &'static str,
    ) -> Result<Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>, HalError> {
        if !self.inner.caps.features.contains(feature) {
            return Err(unsupported(missing));
        }
        // Belt and braces against the flag and the device disagreeing: they are
        // decided by the same function, so this can only fire if a device
        // answered `counterSets` differently between adapter enumeration and
        // now. It is a refusal rather than an `expect` because that would be a
        // panic on a device answer.
        let Some(set) = crate::adapter::counter_set(&self.inner.raw, desc.kind) else {
            return Err(unsupported(
                "MTLDevice::counterSets no longer lists the counter set this device's query \
                 feature was reported from",
            ));
        };

        let descriptor = MTLCounterSampleBufferDescriptor::new();
        descriptor.setCounterSet(Some(&set));
        descriptor.setStorageMode(MTLStorageMode::Shared);
        // SAFETY: `objc2` marks this unsafe because Metal does not bounds-check
        // the sample count. `create_query_set`'s `check_count` has refused zero,
        // and the value is a `u32` widened into `NSUInteger`, which is the
        // property's own type — so it is inside every range Metal could have.
        unsafe { descriptor.setSampleCount(to_ns(u64::from(desc.count))) };
        if let Some(label) = desc.label {
            descriptor.setLabel(&NSString::from_str(label));
        }
        self.inner
            .raw
            .newCounterSampleBufferWithDescriptor_error(&descriptor)
            .map_err(|error| {
                let label = desc.label.unwrap_or("<unlabelled>");
                if is_counter_out_of_memory(&error) {
                    return HalError::OutOfDeviceMemory;
                }
                HalError::Backend(format!(
                    "MTLDevice::newCounterSampleBufferWithDescriptor:error: refused a \
                     {:?} set `{label}` of {} samples: {error}",
                    desc.kind, desc.count
                ))
            })
    }

    /// Reads a counter sample buffer's resolved values into `out`, in the seam's
    /// units.
    ///
    /// **Infallible on purpose.** Every way this can come up short is a reading
    /// that does not exist yet rather than a caller's mistake — a resolve Metal
    /// declined, a sample no pass ever wrote, a device whose GPU clock does not
    /// move — and the seam's degrading rule says such a read returns zeros
    /// rather than failing. The one caller's mistakes (a bad handle, a range past
    /// the end, a set too wide to read at all) have already been refused by
    /// [`Device::query_results`], which is also what bounds the range below.
    ///
    /// `_locked` is the proof that the caller holds the state lock, so
    /// `resolveCounterRange:` runs under it as the visibility pool's `contents`
    /// copy does. Nothing here may take that lock again: it is not reentrant.
    fn resolve_counters_into(
        &self,
        _locked: &DeviceState,
        resolved: &ResolvedQuerySet,
        raw: &ProtocolObject<dyn MTLCounterSampleBuffer>,
        first_query: u32,
        out: &mut [u64],
    ) {
        // Written first, so that every early return below is already the zeros
        // the degrading rule asks for.
        out.fill(0);
        let queries = out.len() as u64;
        let range = NSRange::new(to_ns(u64::from(first_query)), to_ns(queries));
        // SAFETY: `objc2` marks this unsafe because Metal does not bounds-check
        // the range. `query_results` has just bounded `first_query + out.len()`
        // by this set's own `count`, which is the `sampleCount` the buffer was
        // created with, so the range names samples that exist.
        let Some(data) = (unsafe { raw.resolveCounterRange(range) }) else {
            crcbl_core::log::debug!(
                "crcbl-mtl: resolveCounterRange: declined {first_query}..{} of a {}-sample \
                 buffer; reporting zeros",
                u64::from(first_query) + queries,
                resolved.count
            );
            return;
        };
        let bytes = data.to_vec();
        if bytes.len() < size_of_val(out) {
            crcbl_core::log::debug!(
                "crcbl-mtl: resolveCounterRange: returned {} bytes for {queries} queries \
                 needing {}; reporting zeros",
                bytes.len(),
                size_of_val(out)
            );
            return;
        }
        let now = crate::adapter::sample_correlation(&self.inner.raw);
        for (slot, chunk) in out
            .iter_mut()
            .zip(bytes.as_chunks::<{ size_of::<u64>() }>().0)
        {
            let sample = u64::from_ne_bytes(*chunk);
            // The kind is tested rather than assumed. Only the timestamp kind
            // can reach here today — `query_results` refuses every kind whose
            // result is wider than a `u64`, and the occlusion kind is the other
            // object entirely — and a value that is a *count* must not be put
            // through a clock conversion if that ever stops being true.
            *slot = if resolved.kind == QueryKind::Timestamp {
                crate::query::timestamp_nanos(sample, self.inner.timestamp_baseline, now)
            } else {
                sample
            };
        }
    }
}

impl DeviceInner {
    /// Waits for the last command buffer that named `handle`, if any.
    ///
    /// [`Device::query_results`] owns the contract; `None` returns at once.
    /// The command buffer's `status` and `error` are read under the state lock,
    /// before and after the blocking wait. A buffer of a held submission is
    /// first waited for until `signal_semaphore` commits it, as
    /// `waitUntilCompleted` must not be sent to an uncommitted buffer. Only
    /// that call runs without the lock, on a clone taken under it, because
    /// holding the lock across the wait would block the threads that submit and
    /// signal.
    pub(crate) fn wait_for_query_set(&self, handle: QuerySetHandle) -> Result<(), HalError> {
        let pending = {
            let state = self.state();
            let Some(pending) = lookup(&state.query_sets, "query set", handle, self)?
                .last_submission
                .clone()
            else {
                return Ok(());
            };
            // The condition variable gives the lock up while it sleeps, so the
            // `signal_semaphore` that opens the gate can take it.
            let _state = self
                .released
                .wait_while(state, |state| {
                    state.held.any(|buffers| {
                        buffers
                            .iter()
                            .any(|buffer| core::ptr::eq(&**buffer, &*pending))
                    })
                })
                .unwrap_or_else(PoisonError::into_inner);
            match pending.status() {
                MTLCommandBufferStatus::Completed => return Ok(()),
                MTLCommandBufferStatus::Error => return Err(query_wait_failure(&pending)),
                _ => {}
            }
            pending
        };
        pending.waitUntilCompleted();
        let state = self.state();
        let outcome = match pending.status() {
            MTLCommandBufferStatus::Completed => Ok(()),
            _ => Err(query_wait_failure(&pending)),
        };
        drop(state);
        outcome
    }

    /// The Metal object a query-set handle names, with the kind that says how to
    /// use it and the number of queries in it.
    ///
    /// The count comes back because every caller is bounds-checking a range
    /// against it, and it is the set's own count rather than the object's own
    /// idea of its size: those agree today and only one of them is the
    /// descriptor the caller asked for. The kind comes back because a resolve
    /// records a different call and a different stride for each — and because a
    /// pass may only name a timestamp set for its timestamps.
    pub(crate) fn query_set_raw(
        &self,
        handle: QuerySetHandle,
    ) -> Result<ResolvedQuerySet, HalError> {
        let state = self.state();
        let entry = lookup(&state.query_sets, "query set", handle, self)?;
        Ok(ResolvedQuerySet {
            kind: entry.kind,
            raw: entry.raw.clone(),
            count: entry.count,
        })
    }
}

/// The error a failed command buffer that named a query set reports through
/// [`Device::query_results`], with the same description a readback wait uses.
///
/// Called with the state lock held, so `fault::describe` reads the command
/// buffer's `error` under it.
fn query_wait_failure(command_buffer: &ProtocolObject<dyn MTLCommandBuffer>) -> HalError {
    HalError::DeviceLost(format!(
        "the command buffer a query read was waiting for failed: {}",
        crate::fault::describe(command_buffer)
    ))
}

/// Whether a failed `newCounterSampleBufferWithDescriptor:error:` ran out of
/// memory, as opposed to being refused.
///
/// Metal distinguishes three cases by code inside `MTLCounterErrorDomain` —
/// `OutOfMemory`, `Invalid` and `Internal` — and only the first has a seam
/// variant of its own; the other two are this backend or this driver being
/// wrong, which is [`HalError::Backend`] carrying the `NSError`'s own text. The
/// domain is checked as well as the code because the codes are small integers
/// every other `NSError` domain uses too.
fn is_counter_out_of_memory(error: &NSError) -> bool {
    // SAFETY: an `NSString` constant exported by Metal.framework, which
    // `objc2-metal` links unconditionally and which is loaded — the device that
    // produced this error came out of it. Reading it is `unsafe` only because it
    // is an `extern` static, and it is never written.
    let domain = unsafe { MTLCounterErrorDomain };
    error.domain().to_string() == domain.to_string()
        && error.code() == MTLCounterSampleBufferError::OutOfMemory.0
}
