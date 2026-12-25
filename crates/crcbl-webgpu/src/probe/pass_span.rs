//! Multi-pass timestamp span probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingResource, BufferDesc, BufferHandle, BufferUsage,
    CommandBufferHandle, CommandEncoderDesc, ComputePassDesc, ComputePipelineDesc,
    ComputePipelineHandle, Features, MemoryLocation, PassTimestampWrites, PipelineLayoutDesc,
    PipelineLayoutHandle, QueryKind, QuerySetDesc, QuerySetHandle, QueueHandle, ShaderEntry,
    ShaderModuleDesc, ShaderModuleHandle, SubmitInfo,
};

use super::{PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES, Probe, probe_handle};
use crate::reply::Reply;

/// Nothing has asked for a run of timed passes, or there is no channel to ask
/// through.
pub const PASS_SPAN_UNASKED: u32 = 0;
/// The measuring frame — a [`PROBE_PASS_SPAN_QUERIES`]-query
/// [`QueryKind::Timestamp`] set, [`PROBE_PASS_SPAN_SUBMITS`] submissions each
/// holding [`PROBE_PASS_SPAN_PASSES`] empty passes and
/// [`PROBE_PASS_SPAN_PASSES`] passes that dispatch
/// [`PROBE_PASS_SPAN_WGSL`]'s loop, and the
/// [`query_results`](crate::StreamWriter::query_results) ask that reads every
/// boundary — is on the stream, and its [`Reply::QueryResults`] has not
/// arrived.
///
/// **No poll**, for [`TIMESTAMP_WAITING`](crate::probe::TIMESTAMP_WAITING)'s reason: the replayer answers when
/// its own map settles.
pub const PASS_SPAN_WAITING: u32 = 1;
/// The ticks are in. [`shim::__crcbl_web_gpu_probe_pass_span_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_pass_span_len`] carry them — one little-endian
/// `u64` per query, in the order
/// [`probe_pass_span_query`] lays them out.
///
/// **An empty list means the read failed**, exactly as it does for
/// [`TIMESTAMP_READY`](crate::probe::TIMESTAMP_READY).
pub const PASS_SPAN_READY: u32 = 2;
/// The **device** opened without the browser's `timestamp-query` feature, so
/// nothing was encoded — [`TIMESTAMP_UNSUPPORTED`](crate::probe::TIMESTAMP_UNSUPPORTED)'s arm, on this probe's set,
/// and [`shim::__crcbl_web_gpu_probe_pass_span_supported`] is what the device
/// reported.
pub const PASS_SPAN_UNSUPPORTED: u32 = 3;

// The pass-span probe (group AL): the timestamp probe's frame with MORE THAN ONE
// PASS IN IT, so that what comes back is a *distribution* of pass boundaries
// rather than the single pair group AF reads. Every handle it names is
// `18 << 32` — a generation past the BC probe's `17 << 32` — so its live
// resources never land in another probe's slot in the shared page. It creates
// one buffer, one of every other kind, and two command buffers, which the type
// that carries two here distinguishes by index.
//
// **WHY A SECOND TIMESTAMP PROBE AT ALL.** Group AF asks whether the browser
// writes the two queries a pass names, and a single pair of ticks is all that
// question needs. It cannot ask what a *difference* between two ticks means,
// because it has exactly one difference and nothing to hold it against — so
// `Features::TIMESTAMP_QUERY` is declared with no exercise anywhere showing that
// the numbers track work. This probe is the machinery for that: passes that do
// nothing and passes that dispatch a loop, timed side by side in one set.
//
// **NO NANOSECOND CONSTANT LIVES ANYWHERE IN THIS PROBE, AND THAT IS THE
// DESIGN.** What a pass's span reads as is a property of a browser's clock and
// its quantisation rather than of the work — a browser that rounds its
// timestamps for privacy reports the same frame as different numbers — so this
// side hands the raw `u64`s out and `web/tools/probe-groups.mjs`'s group AL
// compares them only with *each other*: every busy pass's span against every
// idle pass's, in the one frame that produced both. A comparison between two
// values off the same clock survives a rounding that no absolute figure would.
//
// The one number chosen from measurement is the **workgroup count**, and it is
// the caller's rather than this module's — `probe_buffer_desc`'s size is the
// same arrangement, and for the same reason: a value the gate passes in is
// evidence, and a value fixed here would be a constant checked against itself.

/// How many passes of each kind each submission holds.
///
/// Four, so that one call answers with a spread rather than a single reading:
/// the idle passes are what the granularity of this browser's clock shows up in,
/// and one of them could not show it.
pub const PROBE_PASS_SPAN_PASSES: u32 = 4;

/// How many submissions the measuring frame makes.
///
/// Two, which is the fewest that can tell "ordered inside one submission" from
/// "ordered across submissions" — the second is the claim a profiler stitching
/// frames together actually needs, and one submission cannot make it.
pub const PROBE_PASS_SPAN_SUBMITS: u32 = 2;

/// How many queries the set holds: two boundaries for each of the two kinds of
/// pass, [`PROBE_PASS_SPAN_PASSES`] of each, in each of
/// [`PROBE_PASS_SPAN_SUBMITS`] submissions.
pub const PROBE_PASS_SPAN_QUERIES: u32 = PROBE_PASS_SPAN_PASSES * 4 * PROBE_PASS_SPAN_SUBMITS;

/// Which query a pass's opening boundary is written into.
///
/// **The whole layout, in one place**, because the reader on the JS side has to
/// take the same view of the array and a second transcription of the arithmetic
/// is where the two would part. `submit` counts submissions, `busy` is `false`
/// for the empty passes and `true` for the ones that dispatch, and `pass` counts
/// within that run; the closing boundary is the query after the one this
/// answers.
///
/// The order is monotonic in encode order — every query of submission `0`
/// precedes every query of submission `1`, and within a submission the empty
/// passes precede the busy ones — which is what lets the whole array be read as
/// one sequence and asked whether it rises.
#[must_use]
pub const fn probe_pass_span_query(submit: u32, busy: bool, pass: u32) -> u32 {
    let run = submit * 2 + if busy { 1 } else { 0 };
    (run * PROBE_PASS_SPAN_PASSES + pass) * 2
}

/// The set the probe creates, times every pass with, and reads. `18 << 32`.
pub const PROBE_PASS_SPAN_SET: QuerySetHandle = probe_handle(18 << 32);

/// The set's descriptor: [`QueryKind::Timestamp`] again, at
/// [`PROBE_PASS_SPAN_QUERIES`] queries.
#[must_use]
pub const fn probe_pass_span_set_desc() -> QuerySetDesc<'static> {
    QuerySetDesc {
        label: Some("crcbl-webgpu pass-span set"),
        kind: QueryKind::Timestamp,
        count: PROBE_PASS_SPAN_QUERIES,
    }
}

/// How many `u32` slots the busy pass's storage buffer holds — one per
/// invocation of a workgroup, so every invocation has somewhere to land its
/// accumulator and the loop cannot be optimised away.
///
/// **64, matching the shader's `@workgroup_size(64)`**, as
/// [`PROBE_DISPATCH_SLOTS`](crate::probe::PROBE_DISPATCH_SLOTS) does. Invocations past the first workgroup write the
/// same slots as the first, which is a race whose value nothing reads: what the
/// buffer is for is that the loop has a destination, not what ends up in it.
pub const PROBE_PASS_SPAN_SLOTS: u32 = 64;

/// How many times each invocation goes round the shader's loop.
///
/// Fixed here rather than passed in, because the caller already has a knob on
/// the same product — `__crcbl_web_gpu_probe_pass_span` takes the workgroup
/// count — and two knobs multiplying to one number is one more than the claim
/// needs. Changing this one costs a wasm rebuild per reading and buys nothing
/// the other cannot.
pub const PROBE_PASS_SPAN_ITERATIONS: u32 = 4096;

/// The multiplier the shader's loop steps its accumulator by.
///
/// Numerical Recipes' linear congruential constants, which are here for one
/// property only: each step depends on the last, so the loop is a chain a
/// compiler cannot fold, hoist or vectorise away. Nothing reads the values.
pub const PROBE_PASS_SPAN_MULTIPLIER: u32 = 1_664_525;

/// The increment of the same step. [`PROBE_PASS_SPAN_MULTIPLIER`]'s partner.
pub const PROBE_PASS_SPAN_INCREMENT: u32 = 1_013_904_223;

/// The storage buffer the busy pass's dispatch writes. `18 << 32`.
pub const PROBE_PASS_SPAN_STORAGE_BUFFER: BufferHandle = probe_handle(18 << 32);

/// The storage buffer's descriptor: [`PROBE_PASS_SPAN_SLOTS`] `u32`s the
/// dispatch writes and nothing reads back, so [`BufferUsage::STORAGE`] alone.
#[must_use]
pub const fn probe_pass_span_storage_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu pass-span storage buffer"),
        size: (PROBE_PASS_SPAN_SLOTS as u64) * 4,
        usage: BufferUsage::STORAGE,
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The compute WGSL the busy pass dispatches: a dependent chain of
/// [`PROBE_PASS_SPAN_ITERATIONS`] steps per invocation, landing in the storage
/// buffer.
///
/// **The store is what makes the loop real.** Without a write nothing the loop
/// computes escapes the invocation, and a shader compiler is entitled to delete
/// the whole of it — which would leave the busy pass as empty as the idle one
/// and the measurement comparing nothing.
/// `the_pass_span_shader_writes_the_loop_it_is_timed_for` is what holds the
/// three pieces to the constants above.
pub const PROBE_PASS_SPAN_WGSL: &str = concat!(
    "@group(0) @binding(0) var<storage, read_write> out: array<u32>; ",
    "@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) gid: vec3<u32>) ",
    "{ var acc: u32 = gid.x; ",
    "for (var i: u32 = 0u; i < 4096u; i = i + 1u) { acc = acc * 1664525u + 1013904223u; } ",
    "out[gid.x % 64u] = acc; }"
);

/// The shader-module handle the busy pass's pipeline names. `18 << 32`.
pub const PROBE_PASS_SPAN_SHADER_MODULE: ShaderModuleHandle = probe_handle(18 << 32);

/// The shader module the measuring frame creates, holding
/// [`PROBE_PASS_SPAN_WGSL`].
pub const PROBE_PASS_SPAN_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu pass-span shader"),
    spirv: &[],
    wgsl: Some(PROBE_PASS_SPAN_WGSL),
    msl: None,
    dxil: &[],
};

/// The bind-group-layout handle the busy pipeline is built against. `18 << 32`.
pub const PROBE_PASS_SPAN_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(18 << 32);

/// The one binding the shader declares — [`PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES`]'
/// entry, because it is the same `read_write` storage buffer at
/// `@group(0) @binding(0)`.
pub const PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 1] =
    PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES;

/// The bind-group layout the measuring frame creates just before the group.
pub const PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu pass-span layout"),
        entries: &PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_ENTRIES,
    };

/// The bind-group handle the busy pass binds at slot 0. `18 << 32`.
pub const PROBE_PASS_SPAN_BIND_GROUP: BindGroupHandle = probe_handle(18 << 32);

/// The one assignment that bind group carries: the whole of
/// [`PROBE_PASS_SPAN_STORAGE_BUFFER`] at binding 0.
pub const PROBE_PASS_SPAN_BIND_GROUP_ENTRIES: [BindGroupEntry; 1] = [BindGroupEntry {
    binding: 0,
    array_index: 0,
    resource: BindingResource::whole_buffer(PROBE_PASS_SPAN_STORAGE_BUFFER),
}];

/// The descriptor the measuring frame's `create_bind_group` asks with.
pub const PROBE_PASS_SPAN_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu pass-span bind group"),
    layout: PROBE_PASS_SPAN_BIND_GROUP_LAYOUT,
    entries: &PROBE_PASS_SPAN_BIND_GROUP_ENTRIES,
    variable_count: None,
};

/// The pipeline-layout handle the busy pipeline is built against. `18 << 32`.
pub const PROBE_PASS_SPAN_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(18 << 32);

/// The one bind-group layout [`PROBE_PASS_SPAN_PIPELINE_LAYOUT_DESC`] names.
pub const PROBE_PASS_SPAN_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_PASS_SPAN_BIND_GROUP_LAYOUT];

/// The pipeline layout the measuring frame creates — the one bind-group layout
/// above, no push constants.
pub const PROBE_PASS_SPAN_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu pass-span pipeline layout"),
    bind_group_layouts: &PROBE_PASS_SPAN_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS,
    push_constants: None,
};

/// The compute-pipeline handle the busy pass binds. `18 << 32`.
pub const PROBE_PASS_SPAN_PIPELINE: ComputePipelineHandle = probe_handle(18 << 32);

/// The pipeline the busy pass binds and runs, on
/// [`PROBE_DISPATCH_PIPELINE_DESC`](crate::probe::PROBE_DISPATCH_PIPELINE_DESC)'s terms and with a `workgroup_size` chosen
/// to agree with the module's for the same reason.
pub const PROBE_PASS_SPAN_PIPELINE_DESC: ComputePipelineDesc<'static> = ComputePipelineDesc {
    label: Some("crcbl-webgpu pass-span pipeline"),
    layout: PROBE_PASS_SPAN_PIPELINE_LAYOUT,
    compute: ShaderEntry {
        module: PROBE_PASS_SPAN_SHADER_MODULE,
        entry_point: "main",
    },
    workgroup_size: [PROBE_PASS_SPAN_SLOTS, 1, 1],
};

/// The label every pass in the measuring frame carries.
///
/// One label for both kinds, because the difference between them is what each
/// pass *records* and not what it is called — a label that said "idle" or "busy"
/// would be this side's belief about the pass rather than the browser's report
/// of it.
pub const PROBE_PASS_SPAN_PASS_LABEL: &str = "crcbl-webgpu pass-span pass";

/// The queue the measuring frame names in its command encoders. `18 << 32`.
pub const PROBE_PASS_SPAN_QUEUE: QueueHandle = probe_handle(18 << 32);

/// The command buffer the first submission's encoder is finished into.
/// `18 << 32`, index `0`.
pub const PROBE_PASS_SPAN_COMMAND_BUFFER: CommandBufferHandle = probe_handle(18 << 32);

/// The command buffer the second submission's encoder is finished into.
/// `18 << 32`, index `1` — a distinct handle because both are live at once, in
/// the way [`PROBE_DISPATCH_HOST_BUFFER`](crate::probe::PROBE_DISPATCH_HOST_BUFFER) is distinct from
/// [`PROBE_DISPATCH_STORAGE_BUFFER`](crate::probe::PROBE_DISPATCH_STORAGE_BUFFER).
pub const PROBE_PASS_SPAN_COMMAND_BUFFER_SECOND: CommandBufferHandle = probe_handle((18 << 32) | 1);

/// Which command buffer submission `submit` is finished into.
#[must_use]
pub const fn probe_pass_span_command_buffer(submit: u32) -> CommandBufferHandle {
    if submit == 0 {
        PROBE_PASS_SPAN_COMMAND_BUFFER
    } else {
        PROBE_PASS_SPAN_COMMAND_BUFFER_SECOND
    }
}

/// A run of timed passes: the [`query_results`](crate::StreamWriter::query_results)
/// ask that reads every boundary and the [`Reply::QueryResults`] that answers
/// it.
///
/// [`TimestampProbe`](crate::probe::timestamp::TimestampProbe)'s state machine on a larger set. What differs is what is
/// being read *for*: that probe asks whether the two queries were written at
/// all, and this one asks what the numbers do — across passes that did nothing,
/// passes that dispatched a loop, and a submission boundary in the middle.
///
/// **Nothing here interprets them.** The values are handed out raw and the
/// browser gate says what it makes of them, because the meaning of a difference
/// between two ticks is a property of the browser's quantisation rather than of
/// this frame.
///
/// **Not [`Eq`]**, because [`Ready`](Self::Ready) holds the values.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum PassSpanProbe {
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
    /// The values are in — **empty if the replayer could not serve the read**.
    Ready {
        /// One little-endian `u64` per query, in [`probe_pass_span_query`]'s
        /// order.
        bytes: Vec<u8>,
    },
}

impl PassSpanProbe {
    /// The sequence this is waiting on, or `None` if it is not waiting.
    const fn sequence(&self) -> Option<u64> {
        match self {
            Self::Waiting { sequence } => Some(*sequence),
            _ => None,
        }
    }

    /// Take this probe's answer out of a drained frame's replies, if it is
    /// there — [`TimestampProbe::absorb`](crate::probe::timestamp::TimestampProbe::absorb)'s logic on this probe's sequence.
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
    /// [`timestamp_supported`](Self::timestamp_supported)'s answer, read again
    /// rather than shared: the two probes ask separately so that either can be
    /// driven on its own, and neither reads as skipped when the feature is
    /// absent.
    pub(super) fn pass_span_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::TIMESTAMP_QUERY))
    }

    /// Encode the measuring frame — [`PROBE_PASS_SPAN_SUBMITS`] submissions of
    /// [`PROBE_PASS_SPAN_PASSES`] empty passes and [`PROBE_PASS_SPAN_PASSES`]
    /// passes dispatching `workgroups` workgroups of
    /// [`PROBE_PASS_SPAN_WGSL`] — and the read of every boundary.
    ///
    /// **`workgroups` is the caller's number**, in
    /// [`request_buffer`](Self::request_buffer)'s arrangement: how much work it
    /// takes before a browser's clock resolves it is a fact about that browser,
    /// so the gate that measured one passes it in rather than reading a constant
    /// this module fixed.
    ///
    /// Re-encodable, which is what lets a caller ask again with another count:
    /// the replayer files a create over the slot its handle names, so a second
    /// ask replaces this probe's resources rather than colliding with them.
    ///
    /// Answers `false` and encodes nothing on a device without the feature,
    /// leaving [`PassSpanProbe::Unsupported`] —
    /// [`request_timestamp`](Self::request_timestamp)'s arm, for its reason.
    pub(super) fn request_pass_span(&mut self, workgroups: u32) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.pass_span_supported() {
            self.pass_span = PassSpanProbe::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_query_set(PROBE_PASS_SPAN_SET, &probe_pass_span_set_desc());
                stream.create_buffer(
                    PROBE_PASS_SPAN_STORAGE_BUFFER,
                    &probe_pass_span_storage_buffer_desc(),
                );
                stream.create_shader_module(
                    PROBE_PASS_SPAN_SHADER_MODULE,
                    &PROBE_PASS_SPAN_SHADER_MODULE_DESC,
                );
                stream.create_bind_group_layout(
                    PROBE_PASS_SPAN_BIND_GROUP_LAYOUT,
                    &PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_PASS_SPAN_BIND_GROUP,
                    &PROBE_PASS_SPAN_BIND_GROUP_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_PASS_SPAN_PIPELINE_LAYOUT,
                    &PROBE_PASS_SPAN_PIPELINE_LAYOUT_DESC,
                );
                stream.create_compute_pipeline(
                    PROBE_PASS_SPAN_PIPELINE,
                    &PROBE_PASS_SPAN_PIPELINE_DESC,
                );
                let mut last = 0;
                for submit in 0..PROBE_PASS_SPAN_SUBMITS {
                    stream.create_command_encoder(&CommandEncoderDesc {
                        label: Some("crcbl-webgpu pass-span encoder"),
                        queue: PROBE_PASS_SPAN_QUEUE,
                    });
                    if submit == 0 {
                        // Unconditional, as the seam asks of every caller: a
                        // documented no-op on WebGPU and required on Vulkan.
                        // Once, because one reset covers the whole set and a
                        // second would name queries the first submission has
                        // already written.
                        stream.reset_query_set(PROBE_PASS_SPAN_SET, 0..PROBE_PASS_SPAN_QUERIES);
                    }
                    for busy in [false, true] {
                        for pass in 0..PROBE_PASS_SPAN_PASSES {
                            let opening = probe_pass_span_query(submit, busy, pass);
                            stream.begin_compute_pass(&ComputePassDesc {
                                label: Some(PROBE_PASS_SPAN_PASS_LABEL),
                                timestamp_writes: Some(PassTimestampWrites {
                                    set: PROBE_PASS_SPAN_SET,
                                    beginning_of_pass: opening,
                                    end_of_pass: opening + 1,
                                }),
                                statistics_writes: None,
                            });
                            if busy {
                                stream.bind_compute_pipeline(PROBE_PASS_SPAN_PIPELINE);
                                stream.bind_group(
                                    0,
                                    PROBE_PASS_SPAN_BIND_GROUP,
                                    &[],
                                    PROBE_PASS_SPAN_PIPELINE_LAYOUT,
                                );
                                stream.dispatch(workgroups, 1, 1);
                            }
                            stream.end_compute_pass();
                        }
                    }
                    let buffer = probe_pass_span_command_buffer(submit);
                    stream.finish(buffer);
                    last = stream.submit(&SubmitInfo::new(&[buffer]));
                }
                last
            })
            .is_some();
        if !encoded {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        if let Some(sequence) = channel.encode_awaited(|stream| {
            stream.query_results(PROBE_PASS_SPAN_SET, 0, PROBE_PASS_SPAN_QUERIES)
        }) {
            self.pass_span = PassSpanProbe::Waiting { sequence };
        }
        true
    }

    /// Drain, absorb, and report where the measuring frame's read has got to.
    pub(super) fn pass_span_state(&mut self) -> u32 {
        let _ = self.drain();
        match &self.pass_span {
            PassSpanProbe::Unasked => PASS_SPAN_UNASKED,
            PassSpanProbe::Unsupported => PASS_SPAN_UNSUPPORTED,
            PassSpanProbe::Waiting { .. } => PASS_SPAN_WAITING,
            PassSpanProbe::Ready { .. } => PASS_SPAN_READY,
        }
    }

    /// Every boundary the measuring frame recorded, as little-endian bytes, or
    /// an empty slice if it has not answered.
    pub(super) fn pass_span_bytes(&self) -> &[u8] {
        match &self.pass_span {
            PassSpanProbe::Ready { bytes } => bytes,
            _ => &[],
        }
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Whether the opened device has the browser's `timestamp-query` feature,
    /// as `1` or `0`; `0` if no device has opened.
    ///
    /// [`__crcbl_web_gpu_probe_timestamp_supported`](crate::probe::shim::__crcbl_web_gpu_probe_timestamp_supported)'s job for this probe's set:
    /// it is what says whether a [`super::PASS_SPAN_UNSUPPORTED`] is a device
    /// that cannot serve a timestamp set or a request that never happened.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.pass_span_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the measuring frame — two submissions of empty passes and passes
    /// dispatching `workgroups` workgroups of the pass-span shader, every one
    /// timed through its own descriptor — and the read of every boundary.
    ///
    /// **`workgroups` is the caller's number**, the way
    /// [`__crcbl_web_gpu_probe_buffer`](crate::probe::shim::__crcbl_web_gpu_probe_buffer)'s size is: how much work it takes before
    /// a browser's clock resolves it is a fact about that browser, so the gate
    /// that measured one passes it in. Calling again with another count is
    /// supported and replaces the last answer, so read
    /// [`__crcbl_web_gpu_probe_pass_span_state`] to
    /// [`super::PASS_SPAN_READY`] before asking again.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device has no `timestamp-query`, the probe is re-entered, or another
    /// channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span(workgroups: u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_pass_span(workgroups)),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `PASS_SPAN_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.pass_span_state(),
            Err(_) => super::PASS_SPAN_UNASKED,
        })
    }

    /// Where the boundaries start, once
    /// [`__crcbl_web_gpu_probe_pass_span_state`] answers
    /// [`super::PASS_SPAN_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.pass_span_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_pass_span_ptr`] points at — eight
    /// per query of [`super::PROBE_PASS_SPAN_QUERIES`] once the read is
    /// answered, and **zero when the replayer could not serve it**, which is the
    /// only way [`Reply::QueryResults`](crate::reply::Reply::QueryResults) says so.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.pass_span_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
