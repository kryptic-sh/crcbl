//! Timestamp-query pass-descriptor probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    CommandBufferHandle, CommandEncoderDesc, ComputePassDesc, Features, PassTimestampWrites,
    QueryKind, QuerySetDesc, QuerySetHandle, QueueHandle, SubmitInfo,
};

use super::{Probe, probe_handle};
use crate::reply::Reply;

/// Nothing has asked for a pass's timestamps, or there is no channel to ask
/// through.
pub const TIMESTAMP_UNASKED: u32 = 0;
/// The setup frame — a two-query timestamp set, an encoder that resets it and
/// opens a compute pass naming both queries in its descriptor, the submit, and
/// the [`query_results`](crate::StreamWriter::query_results) ask that reads them
/// — is on the stream, and its [`Reply::QueryResults`] has not arrived.
///
/// **No poll, for [`OCCLUSION_VALUES_WAITING`](crate::probe::OCCLUSION_VALUES_WAITING)'s reason**: the replayer answers
/// when its own map settles.
pub const TIMESTAMP_WAITING: u32 = 1;
/// The values are in. [`shim::__crcbl_web_gpu_probe_timestamp_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_timestamp_len`] carry them — two little-endian
/// `u64`, the tick the pass opened at and the tick it closed at.
///
/// **An empty list means the read failed**, exactly as it does for
/// [`OCCLUSION_VALUES_READY`](crate::probe::OCCLUSION_VALUES_READY), and **two zeros mean the pass was accepted and
/// not timed**: an unwritten query resolves to zero by specification, so a
/// browser that took the descriptor and wrote nothing reads back as zeros. That
/// is the outcome this whole capability was refused over until the seam's
/// timestamps moved into the pass descriptor, so it is the outcome group AF
/// asserts against.
pub const TIMESTAMP_READY: u32 = 2;
/// The **device** opened without the browser's `timestamp-query` feature, so
/// nothing was encoded: no `GPUQuerySet` of type `'timestamp'` could exist, and
/// a frame that made an occlusion set instead would pass while proving nothing.
/// [`MSAA_UNSUPPORTED`](crate::probe::MSAA_UNSUPPORTED)'s shape, and
/// [`shim::__crcbl_web_gpu_probe_timestamp_supported`] is what the device
/// reported.
pub const TIMESTAMP_UNSUPPORTED: u32 = 3;

/// Queries the timestamp probe's set holds: one for each boundary of one pass.
///
/// Two, because that is what a pass takes and what the seam's
/// [`PassTimestampWrites`] names. A larger set would leave unwritten queries
/// beside the written ones, and "unwritten resolves to zero" is precisely the
/// value this probe reads a failure as — so every query in this set is one the
/// pass was asked to write.
pub const PROBE_TIMESTAMP_QUERIES: u32 = 2;

/// The timestamp set the probe creates, times a pass with, and reads. `12 << 32`.
pub const PROBE_TIMESTAMP_SET: QuerySetHandle = probe_handle(12 << 32);

/// The set's descriptor: [`QueryKind::Timestamp`], the kind that needs the
/// browser's `timestamp-query` feature, at [`PROBE_TIMESTAMP_QUERIES`] queries.
#[must_use]
pub const fn probe_timestamp_set_desc() -> QuerySetDesc<'static> {
    QuerySetDesc {
        label: Some("crcbl-webgpu timestamp set"),
        kind: QueryKind::Timestamp,
        count: PROBE_TIMESTAMP_QUERIES,
    }
}

/// The two queries the timed pass names, in its descriptor.
///
/// **The whole of what this probe is about.** WebGPU takes a timestamp nowhere
/// else, which is why the seam has no free-standing write left; these three
/// fields become `GPUComputePassDescriptor.timestampWrites`' `querySet`,
/// `beginningOfPassWriteIndex` and `endOfPassWriteIndex`.
#[must_use]
pub const fn probe_timestamp_writes() -> PassTimestampWrites {
    PassTimestampWrites {
        set: PROBE_TIMESTAMP_SET,
        beginning_of_pass: 0,
        end_of_pass: 1,
    }
}

/// The pass the two timestamps bracket.
///
/// **Empty on purpose**: a compute pass with no pipeline and no dispatch is a
/// legal WebGPU pass, and what this probe is measuring is whether the browser
/// writes the two queries at all — not how long anything took. A pass with work
/// in it would need a pipeline, a layout and a shader, none of which the claim
/// needs, and the timings a browser reports are quantised anyway.
#[must_use]
pub const fn probe_timestamp_pass_desc() -> ComputePassDesc<'static> {
    ComputePassDesc {
        label: Some("crcbl-webgpu timed pass"),
        timestamp_writes: Some(probe_timestamp_writes()),
        statistics_writes: None,
    }
}

/// The queue the timestamp probe names in its command encoder. `12 << 32`.
pub const PROBE_TIMESTAMP_QUEUE: QueueHandle = probe_handle(12 << 32);

/// The command buffer the timestamp probe finishes its encoder into. `12 << 32`.
pub const PROBE_TIMESTAMP_COMMAND_BUFFER: CommandBufferHandle = probe_handle(12 << 32);

/// A pass's two timestamps: the [`query_results`](crate::StreamWriter::query_results)
/// ask that reads them and the [`Reply::QueryResults`] that answers it.
///
/// [`OcclusionValuesProbe`](crate::probe::occlusion::OcclusionValuesProbe)'s shape — one ask, no poll, no pending state — on a
/// [`QueryKind::Timestamp`] set. What differs is what the answer means: an
/// occlusion query nothing began legitimately resolves to zero, and a
/// **timestamp** query that resolves to zero is a query the browser never wrote.
/// So this probe's failure and its success are told apart by the values
/// themselves, which is the whole reason `Capability::TimestampQuery` was
/// refused on this backend until the seam's timestamps moved into the pass
/// descriptor: a set that could never be written is a handle a profiler would
/// fill with zeros and report as timings.
///
/// **Not [`Eq`]**, because [`Ready`](Self::Ready) holds the values.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum TimestampProbe {
    /// Nothing has been asked, or the channel had no room.
    #[default]
    Unasked,
    /// The device opened without `timestamp-query`, so nothing was encoded.
    Unsupported,
    /// The ask is on the stream and its answer has not arrived.
    Waiting {
        /// Sequence of the [`QueryResults`](crate::Command::QueryResults), which
        /// the reply will name.
        sequence: u64,
    },
    /// The values are in — **empty if the replayer could not serve the read**,
    /// and **two zeros if it served a pass nothing timed**.
    Ready {
        /// Two little-endian `u64`: the opening tick, then the closing one.
        bytes: Vec<u8>,
    },
}

impl TimestampProbe {
    /// The sequence this is waiting on, or `None` if it is not waiting.
    const fn sequence(&self) -> Option<u64> {
        match self {
            Self::Waiting { sequence } => Some(*sequence),
            _ => None,
        }
    }

    /// Take this probe's answer out of a drained frame's replies, if it is
    /// there — [`OcclusionValuesProbe::absorb`](crate::probe::occlusion::OcclusionValuesProbe::absorb)'s logic on this probe's
    /// sequence.
    pub(super) fn absorb(&mut self, replies: &[(u64, Reply)]) -> bool {
        let Some(waiting) = self.sequence() else {
            return false;
        };
        let Some((_, reply)) = replies.iter().find(|(sequence, _)| *sequence == waiting) else {
            return false;
        };
        if let Reply::QueryResults { values, .. } = reply {
            *self = Self::Ready {
                bytes: values
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            };
            return true;
        }
        false
    }
}

impl Probe {
    /// Whether the device this page opened has the browser's `timestamp-query`.
    ///
    /// [`msaa_samples`](Self::msaa_samples)' shape: a number the *device*
    /// reported, so a probe that could not run says why rather than being
    /// silently skipped.
    pub(super) fn timestamp_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::TIMESTAMP_QUERY))
    }

    /// Encode one timed pass and the read of the two queries it names.
    ///
    /// A two-query [`QueryKind::Timestamp`] set, an encoder that resets it, a
    /// compute pass whose descriptor names both queries, the submit, and an
    /// **awaited** [`query_results`](crate::StreamWriter::query_results) — the
    /// same awaited path the occlusion values take, and for the same reason: a
    /// `GPUQuerySet` has no accessor, so the replayer serves the read with a
    /// resolve, a copy and a map of its own.
    ///
    /// Answers `false` and encodes nothing on a device without the feature,
    /// leaving [`TimestampProbe::Unsupported`]: a set of another kind would let
    /// this pass while proving nothing about timestamps.
    pub(super) fn request_timestamp(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.timestamp_supported() {
            self.timestamp = TimestampProbe::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_query_set(PROBE_TIMESTAMP_SET, &probe_timestamp_set_desc());
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu timestamp encoder"),
                    queue: PROBE_TIMESTAMP_QUEUE,
                });
                // Unconditional, as the seam asks of every caller: a documented
                // no-op on WebGPU and required on Vulkan.
                stream.reset_query_set(PROBE_TIMESTAMP_SET, 0..PROBE_TIMESTAMP_QUERIES);
                stream.begin_compute_pass(&probe_timestamp_pass_desc());
                stream.end_compute_pass();
                stream.finish(PROBE_TIMESTAMP_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_TIMESTAMP_COMMAND_BUFFER]))
            })
            .is_some();
        if !encoded {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        if let Some(sequence) = channel.encode_awaited(|stream| {
            stream.query_results(PROBE_TIMESTAMP_SET, 0, PROBE_TIMESTAMP_QUERIES)
        }) {
            self.timestamp = TimestampProbe::Waiting { sequence };
        }
        true
    }

    /// Drain, absorb, and report where the timed pass's read has got to.
    ///
    /// Shares [`drain`](Self::drain) with every other probe, which is the
    /// module's rule: one drain per frame, dispatched to every waiter.
    pub(super) fn timestamp_state(&mut self) -> u32 {
        let _ = self.drain();
        match &self.timestamp {
            TimestampProbe::Unasked => TIMESTAMP_UNASKED,
            TimestampProbe::Unsupported => TIMESTAMP_UNSUPPORTED,
            TimestampProbe::Waiting { .. } => TIMESTAMP_WAITING,
            TimestampProbe::Ready { .. } => TIMESTAMP_READY,
        }
    }

    /// The two ticks the timed pass reported, as little-endian bytes, or an
    /// empty slice if it has not answered.
    pub(super) fn timestamp_bytes(&self) -> &[u8] {
        match &self.timestamp {
            TimestampProbe::Ready { bytes } => bytes,
            _ => &[],
        }
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Whether the opened device has the browser's `timestamp-query` feature,
    /// as `1` or `0`; `0` if no device has opened.
    ///
    /// **Read before `__crcbl_web_gpu_probe_timestamp`, and the reason the
    /// timestamp probe has a flag of its own** —
    /// [`__crcbl_web_gpu_probe_msaa_samples`](crate::probe::shim::__crcbl_web_gpu_probe_msaa_samples)'s job: it is what says whether a
    /// [`super::TIMESTAMP_UNSUPPORTED`] is a device that cannot serve a
    /// timestamp set or a request that never happened.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.timestamp_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the timed-pass frame — the two-query timestamp set, the reset, a
    /// compute pass naming both queries in its descriptor, the submit, and the
    /// read of the two queries.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device has no `timestamp-query`, the probe is re-entered, or another
    /// channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_timestamp()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `TIMESTAMP_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.timestamp_state(),
            Err(_) => super::TIMESTAMP_UNASKED,
        })
    }

    /// Where the two ticks start, once
    /// [`__crcbl_web_gpu_probe_timestamp_state`] answers
    /// [`super::TIMESTAMP_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.timestamp_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_timestamp_ptr`] points at —
    /// sixteen once the read is answered, and **zero when the replayer could not
    /// serve it**, which is the only way [`Reply::QueryResults`](crate::reply::Reply::QueryResults)
    /// says so.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.timestamp_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
