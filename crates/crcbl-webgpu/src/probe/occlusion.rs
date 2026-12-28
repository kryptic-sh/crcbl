//! Occlusion-query readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferCopy,
    BufferDesc,
    BufferHandle,
    BufferUsage,
    CommandBufferHandle,
    CommandEncoderDesc,
    MemoryLocation,
    QueryKind,
    QuerySetDesc,
    QuerySetHandle,
    QueueHandle,
    ReadbackDesc,
    ReadbackHandle,
    SubmitInfo,
};

use super::{
    Probe,
    ReadbackState,
    probe_handle,
};
use crate::reply::Reply;

/// Nothing has been asked, or there is no channel to ask through.
pub const OCCLUSION_UNASKED: u32 = 0;
/// The setup frame — a [`PROBE_OCCLUSION_QUERIES`]-query occlusion set, the
/// resolve destination filled with [`PROBE_OCCLUSION_SENTINEL`], the readback
/// buffer, an encoder that resets the whole range and resolves it over the
/// sentinel, the copy, the submit, the request, and the
/// [`query_results`](crate::StreamWriter::query_results) ask that reads the same
/// queries the other way — is on the stream, and no poll has been issued.
pub const OCCLUSION_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const OCCLUSION_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const OCCLUSION_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_occlusion_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_occlusion_bytes_len`] carry them — one
/// little-endian `u64` per query, and every byte zero if the resolve reached the
/// destination and the set holds the unwritten queries it was created with.
pub const OCCLUSION_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`](crate::probe::DRAW_UNDECODABLE)'s twin.
pub const OCCLUSION_UNDECODABLE: u32 = 5;
/// The browser refused the occlusion readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_occlusion_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_occlusion_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const OCCLUSION_FAILED: u32 = 6;

/// Nothing has asked for the values, or there is no channel to ask through.
pub const OCCLUSION_VALUES_UNASKED: u32 = 0;
/// The [`query_results`](crate::StreamWriter::query_results) ask is on the
/// stream and its [`Reply::QueryResults`] has not arrived.
///
/// **No poll, unlike every readback here.** The replayer answers this one when
/// its own map settles, so there is nothing for a later frame to ask again —
/// which is also why there is no pending code between this and
/// [`OCCLUSION_VALUES_READY`].
pub const OCCLUSION_VALUES_WAITING: u32 = 1;
/// The values are in.
/// [`shim::__crcbl_web_gpu_probe_occlusion_values_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_occlusion_values_len`] carry them, one
/// little-endian `u64` per query.
///
/// **An empty list is this reply's only way of saying the read failed**, so a
/// `READY` of zero length is a failure rather than a success with nothing in it
/// — see [`Command::QueryResults`](crate::Command::QueryResults).
pub const OCCLUSION_VALUES_READY: u32 = 2;

// The occlusion probe (group AE): the one gate that shows a QUERY SET being
// built, recorded against and read. Every handle it names is `11 << 32` — a
// generation past the MSAA probe's `10 << 32` — so its four live resources never
// land in another probe's slot in the shared page. It creates two buffers, which
// the one type that carries two here distinguishes by index; the query set, the
// queue, the command buffer and the readback are each the only one of their kind
// at this generation.
//
// **IT IS NOW EVIDENCE FOR A DIVERGENCE ROW RATHER THAN FOR A CAPABILITY.**
// `Capability::OcclusionQuery` is declared *unsupported* on every backend as of
// 2026-09-06 — `crcbl_hal::CommandEncoder` has no begin/end query verb, so
// nothing a caller records could ever write an occlusion query, and
// `crcbl_hal::NO_OCCLUSION_QUERY_VERB` is the sentence each `create_query_set`
// refuses with. This gate is what makes that row `Unwritten` rather than an
// `ApiAbsence` on this backend: the browser really does build the set, the
// replayer really does serve every verb naming it, and a resolve really does
// land where it was told to. What is missing is only the verb, and this is the
// measurement that says so instead of the claim resting on a reading of the
// WebIDL.
//
// So the probe records the stream directly — `create_query_set` on
// `StreamWriter`, not on `WebGpuDevice`, which would refuse — and the observable
// is not a count: it is that the set exists, that the seam's verbs reach the
// browser naming it, and that a resolve of it lands where it was told to. Nor
// could a native test witness it: the seam suite
// (`exercise_query_set_creation` in `crates/crcbl/tests/hal_seam_e2e/queries.rs`) is a
// native binary and this backend runs in a browser.
//
// **THE SENTINEL IS WHAT MAKES THE ZERO MEAN SOMETHING.** An unwritten query
// resolves to zero on the implementation this gate runs against, and zero is
// also what an untouched allocation reads as — so on its own "all zero" is the
// answer a replayer that did nothing would give. The destination is therefore
// filled with `PROBE_OCCLUSION_SENTINEL` first, and the two readings then mean
// two different things:
//
//   every byte zero        the resolve ran and overwrote the sentinel, over a
//                          set the browser really created. The only pass.
//   the sentinel survives  the resolve was dropped, or refused — a validation
//                          error is reported out of band and the copy still
//                          runs, so this is what a refused resolve looks like.
//
// **THE ZERO IS DAWN'S, NOT THE SPECIFICATION'S**, and that is worth stating
// because the gate asserts it: `gpuweb/gpuweb#1072` opened the question of
// whether resolving a never-begun query should be disallowed or should follow
// D3D12 and Metal in producing 0, and the specification's validation rules for
// `resolveQuerySet` (a 256-aligned `destinationOffset`, a `QUERY_RESOLVE`
// destination, a range inside the set) say nothing about the value. This gate
// runs under Chromium on every platform — `web/run-probe-e2e.sh` says so — so
// what it measures is one implementation's answer, and a browser that answered
// otherwise would fail here naming the value it gave rather than passing
// quietly.

/// How many queries the occlusion probe's set holds.
///
/// Thirty-two, which is [`PROBE_OCCLUSION_BYTES`] of resolved values — a
/// multiple of the 256-byte `destinationOffset` alignment WebGPU imposes, so the
/// probe could resolve at a non-zero offset without growing the buffer, and far
/// enough from `1` that a replayer creating a one-query set would be caught by
/// the length that came back.
pub const PROBE_OCCLUSION_QUERIES: u32 = 32;

/// How many bytes [`PROBE_OCCLUSION_QUERIES`] resolve to.
///
/// Eight per query — `wgpu-types`' `QUERY_SIZE`, and what
/// `GPUCommandEncoder.resolveQuerySet` writes per query for both of WebGPU's
/// query types.
pub const PROBE_OCCLUSION_BYTES: u64 = PROBE_OCCLUSION_QUERIES as u64 * 8;

/// The byte the resolve destination is filled with before the resolve.
///
/// **Not zero**, which is what an unwritten query resolves to and what an
/// untouched allocation reads as: the whole point is that a destination the
/// resolve never reached is distinguishable from one it did. Not `0xFF` either,
/// which is the other value a driver or a debug allocator is apt to poison with.
pub const PROBE_OCCLUSION_SENTINEL: u8 = 0xA7;

/// The occlusion set the probe creates, records against and reads. `11 << 32`.
pub const PROBE_OCCLUSION_SET: QuerySetHandle = probe_handle(11 << 32);

/// The set's descriptor: [`QueryKind::Occlusion`] at
/// [`PROBE_OCCLUSION_QUERIES`] queries — the kind the *browser* serves without a
/// `GPUFeatureName`, and the one `WebGpuDevice::create_query_set` refuses, which
/// is why this reaches the stream writer directly.
#[must_use]
pub const fn probe_occlusion_set_desc() -> QuerySetDesc<'static> {
    QuerySetDesc {
        label: Some("crcbl-webgpu occlusion set"),
        kind: QueryKind::Occlusion,
        count: PROBE_OCCLUSION_QUERIES,
    }
}

/// The buffer the queries resolve into. `11 << 32`, index `0`.
pub const PROBE_OCCLUSION_RESOLVE_BUFFER: BufferHandle = probe_handle(11 << 32);

/// The resolve destination's descriptor.
///
/// [`BufferUsage::QUERY_RESOLVE`] because WebGPU refuses a resolve into a buffer
/// without it — one of the two rules the replayer names rather than letting the
/// browser report out of band. [`BufferUsage::TRANSFER_DST`] so the sentinel can
/// be written into it and [`BufferUsage::TRANSFER_SRC`] so the copy can read it
/// back out; on the device rather than host-visible, because WebGPU lets
/// `MAP_READ` combine with `COPY_DST` and nothing else.
#[must_use]
pub const fn probe_occlusion_resolve_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu occlusion resolve buffer"),
        size: PROBE_OCCLUSION_BYTES,
        usage: BufferUsage::QUERY_RESOLVE
            .union(BufferUsage::TRANSFER_SRC)
            .union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The buffer the resolved values are copied into and read back from.
/// `11 << 32`, index `1`.
pub const PROBE_OCCLUSION_BUFFER: BufferHandle = probe_handle((11 << 32) | 1);

/// The readback buffer — the shape every readback probe here uses, at this
/// probe's size.
#[must_use]
pub const fn probe_occlusion_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu occlusion buffer"),
        size: PROBE_OCCLUSION_BYTES,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The sentinel, as the bytes `write_buffer` uploads into the resolve
/// destination.
#[must_use]
pub fn probe_occlusion_sentinel_bytes() -> Vec<u8> {
    vec![PROBE_OCCLUSION_SENTINEL; PROBE_OCCLUSION_BYTES as usize]
}

/// The copy that carries the resolved values into the host-readable buffer.
#[must_use]
pub const fn probe_occlusion_copy() -> BufferCopy {
    BufferCopy {
        src: PROBE_OCCLUSION_RESOLVE_BUFFER,
        src_offset: 0,
        dst: PROBE_OCCLUSION_BUFFER,
        dst_offset: 0,
        size: PROBE_OCCLUSION_BYTES,
    }
}

/// The queue the occlusion probe names in its command encoder. `11 << 32`.
pub const PROBE_OCCLUSION_QUEUE: QueueHandle = probe_handle(11 << 32);

/// The command buffer the occlusion probe finishes its encoder into. `11 << 32`.
pub const PROBE_OCCLUSION_COMMAND_BUFFER: CommandBufferHandle = probe_handle(11 << 32);

/// The in-flight readback the occlusion probe requests and polls. `11 << 32`.
pub const PROBE_OCCLUSION_READBACK: ReadbackHandle = probe_handle(11 << 32);

/// The same exercise's **direct-read** half: the
/// [`query_results`](crate::StreamWriter::query_results) ask and the
/// [`Reply::QueryResults`] that answers it.
///
/// **A second, independent path to one answer.** The readback half above reads
/// the bytes a resolve *this probe recorded* wrote into a buffer it owns; this
/// half asks the replayer to read the same queries its own way — which on WebGPU
/// is a resolve, a copy and a map of the replayer's own making, because a
/// `GPUQuerySet` has no accessor. Two mechanisms, one set, one expected answer.
///
/// **No poll and no pending state**, unlike every readback here: the replayer
/// answers when its map settles rather than when it is asked again, so there is
/// nothing for a later frame to re-ask and nothing between `Waiting` and
/// `Ready`.
///
/// **Not [`Eq`]**, because [`Ready`](Self::Ready) holds the values.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum OcclusionValuesProbe {
    /// Nothing has been asked, or the channel had no room.
    #[default]
    Unasked,
    /// The ask is on the stream and its answer has not arrived.
    Waiting {
        /// Sequence of the [`QueryResults`](crate::Command::QueryResults), which
        /// the reply will name.
        sequence: u64,
    },
    /// The values are in — **empty if the replayer could not serve the read**,
    /// which is the only way [`Reply::QueryResults`] can say so.
    Ready {
        /// One little-endian `u64` per query, in query order.
        bytes: Vec<u8>,
    },
}

impl OcclusionValuesProbe {
    /// The sequence this is waiting on, or `None` if it is not waiting.
    const fn sequence(&self) -> Option<u64> {
        match self {
            Self::Waiting { sequence } => Some(*sequence),
            _ => None,
        }
    }

    /// Take this probe's answer out of a drained frame's replies, if it is
    /// there.
    ///
    /// The values are flattened to little-endian bytes rather than carried as
    /// `u64`s, so the shim hands them out through the same pointer-and-length
    /// pair every other probe here uses — and through a *defined* encoding
    /// rather than whatever a `Vec<u64>` happens to occupy.
    pub(super) fn absorb(&mut self, replies: &[(u64, Reply)]) -> bool {
        let Some(waiting) = self.sequence() else {
            return false;
        };
        let Some((_, reply)) = replies.iter().find(|(sequence, _)| *sequence == waiting) else {
            return false;
        };
        let bytes = match reply {
            Reply::QueryResults { values, .. } => values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect(),
            // A reply of another shape naming this ask is a replayer bug; it is
            // answered exactly once either way, so this cannot go on waiting.
            _ => Vec::new(),
        };
        *self = Self::Ready { bytes };
        true
    }
}

impl Probe {
    /// Encode the occlusion setup frame: an occlusion query set, a resolve
    /// destination filled with [`PROBE_OCCLUSION_SENTINEL`], an encoder that
    /// resets the whole range and resolves it over that sentinel, the copy into a
    /// host-readable buffer, the submit, the readback request — **and the
    /// [`query_results`](crate::StreamWriter::query_results) ask that reads the
    /// same queries the other way**.
    ///
    /// **Both paths in one frame, and that is what makes them a pair.** They read
    /// the same set of the same queries at the same point in the stream: one
    /// through a resolve this probe recorded, one through a resolve the replayer
    /// records for itself, because a `GPUQuerySet` has no accessor. Two
    /// mechanisms disagreeing would be a finding, and issuing them a frame apart
    /// would let a reader wonder whether the set had changed in between.
    ///
    /// The reset is in there deliberately although WebGPU has no reset: the seam
    /// requires every caller to record one, so a frame that skipped it would not
    /// be the frame a caller writes. It is the documented no-op, and what it
    /// exercises is that the replayer takes it and records nothing rather than
    /// refusing the command buffer.
    ///
    /// `false` until a device has opened, [`request_readback`](Self::request_readback)'s
    /// ordering rule — every command here is a device method.
    pub(super) fn request_occlusion(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_query_set(PROBE_OCCLUSION_SET, &probe_occlusion_set_desc());
                stream.create_buffer(
                    PROBE_OCCLUSION_RESOLVE_BUFFER,
                    &probe_occlusion_resolve_buffer_desc(),
                );
                stream.create_buffer(PROBE_OCCLUSION_BUFFER, &probe_occlusion_buffer_desc());
                stream.write_buffer(
                    PROBE_OCCLUSION_RESOLVE_BUFFER,
                    0,
                    &probe_occlusion_sentinel_bytes(),
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu occlusion encoder"),
                    queue: PROBE_OCCLUSION_QUEUE,
                });
                stream.reset_query_set(PROBE_OCCLUSION_SET, 0..PROBE_OCCLUSION_QUERIES);
                stream.resolve_query_set(
                    PROBE_OCCLUSION_SET,
                    0..PROBE_OCCLUSION_QUERIES,
                    PROBE_OCCLUSION_RESOLVE_BUFFER,
                    0,
                );
                stream.copy_buffer_to_buffer(&probe_occlusion_copy());
                stream.finish(PROBE_OCCLUSION_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_OCCLUSION_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_OCCLUSION_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu occlusion readback"),
                        buffer: PROBE_OCCLUSION_BUFFER,
                        offset: 0,
                        size: PROBE_OCCLUSION_BYTES,
                        after: None,
                    },
                )
            })
            .is_some();
        if !encoded {
            return false;
        }
        self.occlusion = ReadbackState::Requested;
        // The direct read is *awaited* where everything above is fire-and-forget,
        // so it goes through `encode_awaited`: a `Reply::QueryResults` naming a
        // sequence nobody registered is refused for the whole buffer.
        let Some(channel) = self.channel() else {
            return false;
        };
        if let Some(sequence) = channel.encode_awaited(|stream| {
            stream.query_results(PROBE_OCCLUSION_SET, 0, PROBE_OCCLUSION_QUERIES)
        }) {
            self.occlusion_values = OcclusionValuesProbe::Waiting { sequence };
        }
        true
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// occlusion readback and register its wait, unless it is already waiting or
    /// ready — [`poll_draw`](Self::poll_draw)'s protocol on the occlusion handle.
    ///
    /// The direct read is not polled: the replayer answers it when its own map
    /// settles, so there is nothing to ask again. See [`OcclusionValuesProbe`].
    pub(super) fn poll_occlusion(&mut self) -> bool {
        if !self.occlusion.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_OCCLUSION_READBACK))
        else {
            return false;
        };
        self.occlusion = ReadbackState::Waiting { sequence };
        true
    }

    /// Drain, absorb, and report where the occlusion readback has got to.
    pub(super) fn occlusion_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.occlusion = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return OCCLUSION_UNDECODABLE;
        }
        match &self.occlusion {
            ReadbackState::Unasked => OCCLUSION_UNASKED,
            ReadbackState::Requested => OCCLUSION_REQUESTED,
            ReadbackState::Waiting { .. } => OCCLUSION_WAITING,
            ReadbackState::Pending => OCCLUSION_PENDING,
            ReadbackState::Ready { .. } => OCCLUSION_READY,
            ReadbackState::Failed { .. } => OCCLUSION_FAILED,
            ReadbackState::Undecodable { .. } => OCCLUSION_UNDECODABLE,
        }
    }

    /// The bytes the occlusion readback came back with, or an empty slice if it
    /// has not.
    pub(super) fn occlusion_bytes(&self) -> &[u8] {
        self.occlusion.bytes()
    }

    /// Drain, absorb, and report where the direct read has got to.
    ///
    /// It shares [`drain`](Self::drain) with the readback half rather than
    /// draining again, which is the module's rule: one drain per frame, dispatched
    /// to every waiter. A decode error is reported through
    /// [`occlusion_state`](Self::occlusion_state) — one channel, one reason.
    pub(super) fn occlusion_values_state(&mut self) -> u32 {
        let _ = self.drain();
        match &self.occlusion_values {
            OcclusionValuesProbe::Unasked => OCCLUSION_VALUES_UNASKED,
            OcclusionValuesProbe::Waiting { .. } => OCCLUSION_VALUES_WAITING,
            OcclusionValuesProbe::Ready { .. } => OCCLUSION_VALUES_READY,
        }
    }

    /// The values the direct read came back with, as little-endian bytes, or an
    /// empty slice if it has not answered.
    pub(super) fn occlusion_values_bytes(&self) -> &[u8] {
        match &self.occlusion_values {
            OcclusionValuesProbe::Ready { bytes } => bytes,
            _ => &[],
        }
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Encode the occlusion setup frame — an occlusion query set, a resolve
    /// destination primed with a sentinel, the reset and the resolve, the copy,
    /// the readback request, and the direct-read ask beside it.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// probe is re-entered, or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_occlusion()),
            Err(_) => 0,
        })
    }

    /// Poll the occlusion readback once. `1` when a poll is on the stream, `0`
    /// when there is nothing to poll for. The direct read is never polled — the
    /// replayer answers it when its own map settles.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_occlusion()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `OCCLUSION_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.occlusion_state(),
            Err(_) => super::OCCLUSION_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_occlusion_state`] starts — the browser's words under
    /// [`OCCLUSION_FAILED`](super::OCCLUSION_FAILED), the decode error under
    /// [`OCCLUSION_UNDECODABLE`](super::OCCLUSION_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.occlusion.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.occlusion.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the resolved values start, once
    /// [`__crcbl_web_gpu_probe_occlusion_state`] answers
    /// [`super::OCCLUSION_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.occlusion_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_occlusion_bytes_ptr`] points at —
    /// the occlusion readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.occlusion_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `OCCLUSION_VALUES_*` codes — where the
    /// **direct read** has got to.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_values_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.occlusion_values_state(),
            Err(_) => super::OCCLUSION_VALUES_UNASKED,
        })
    }

    /// Where the direct read's values start, once
    /// [`__crcbl_web_gpu_probe_occlusion_values_state`] answers
    /// [`super::OCCLUSION_VALUES_READY`]. One little-endian `u64` per query.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_values_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.occlusion_values_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_occlusion_values_ptr`] points at.
    ///
    /// **Zero is a failure rather than an empty success**: the seam never asks
    /// for no values, so an empty
    /// [`Reply::QueryResults`](crate::reply::Reply::QueryResults) is the only way that
    /// reply can say the read could not be served.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_values_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.occlusion_values_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
