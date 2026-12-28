//! Backend divergence records and parity verdict evaluation.

use crate::{
    BackendKind,
    Features,
};

use super::{
    Capability,
    Support,
};

/// Which kind of divergence an entry records — and so whether any amount of
/// work in this repository could ever close it.
///
/// **This is what makes the parity goal checkable.** Without it, "Metal's blit
/// fill takes a byte, not a word, and no work changes that", "this backend has
/// not written the code yet" and "it is written and no device here has run it"
/// are the same shape in the data, and nobody can answer "what is left?"
/// without re-reading every reason in [`DIVERGENCES`]. With it,
/// [`parity_blockers`] answers it — and the answer distinguishes work that
/// needs a programmer from work that needs a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DivergenceKind {
    /// The backend's API cannot express it. **No work here closes it**, so it
    /// is not on anybody's list.
    ///
    /// The reason must carry the evidence: the selector and the type of the
    /// argument, the WebIDL member that is absent, the enumeration that has no
    /// such value. A backend's own comment is a claim rather than evidence — a
    /// row here is a permanent promise, and the two entries this field was
    /// introduced to settle were both backend comments contradicting the list.
    ApiAbsence,

    /// The API allows it and this crate has not written it.
    ///
    /// The reason says roughly what the work is, and by convention names the
    /// slice that owes it.
    Unwritten,

    /// The code is written and no device available here has executed it.
    ///
    /// **Distinct from [`Unwritten`](Self::Unwritten) because the work owed is
    /// different in kind.** An `Unwritten` row is closed by somebody writing
    /// code; one of these is closed by somebody *running* what is already
    /// there, on hardware this project does not have — a Metal 3 Mac, a device
    /// reporting a counter set, a D3D12 GPU that is not WARP. Collapsing the two
    /// makes the remaining distance to parity read as programming when it is
    /// procurement, which is the opposite of what a reader needs.
    ///
    /// It blocks parity exactly as `Unwritten` does. The rule that a row leaves
    /// [`DIVERGENCES`] only when a device has *run* the path is unchanged, and
    /// this kind is what lets a row say so instead of claiming work is owed that
    /// is already done.
    ///
    /// The reason must name the calls that exist, so the claim is checkable by
    /// reading them, and say what device would settle it.
    Unrun,
}

impl DivergenceKind {
    /// Whether a row of this kind stands between a backend and parity.
    ///
    /// Everything except [`ApiAbsence`](Self::ApiAbsence): an API with no
    /// expression for something is not a backlog item, while unwritten code is
    /// work owed.
    ///
    /// A `match` rather than a comparison against one variant, so a kind added
    /// later has to say which side of the goal it falls on.
    #[must_use]
    pub const fn blocks_parity(self) -> bool {
        match self {
            Self::ApiAbsence => false,
            Self::Unwritten | Self::Unrun => true,
        }
    }
}

/// One (capability, backend) pair that is knowingly absent.
///
/// See [`DIVERGENCES`] for what the list as a whole is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divergence {
    /// The capability the backend does not have.
    pub capability: Capability,
    /// The backend that does not have it.
    pub backend: BackendKind,
    /// Whether anything in this repository could close it. See
    /// [`DivergenceKind`], and [`parity_blockers`] for what the field is for.
    pub kind: DivergenceKind,
    /// Why, in enough detail to decide whether it should stay that way. This is
    /// the sentence a reviewer reads when the pair is added.
    pub why: &'static str,
}

/// Metal's answer for [`Capability::DrawIndirectCount`] on a device that does
/// not report the flag — in `crcbl-mtl`'s `Device::supports` and in the error
/// its encoder refuses with alike.
///
/// **One sentence in two places on purpose**, the shape a backend uses when a
/// refusal has to survive the trip from `Device::supports` to the error a
/// caller reads.
///
/// **It used to be a row in [`DIVERGENCES`], and that row is gone because the
/// work landed.** For three revisions this constant described an
/// `MTLIndirectCommandBuffer` written by a compute kernel — the design that was
/// attempted three times and hung the GPU in a frame every time. What
/// `crcbl-mtl` ships instead needs no such object: a draw of **zero instances**
/// renders nothing, so a kernel that packs the argument structures and leaves
/// every one at or past the GPU-written count with no instances turns a
/// count-limited draw into `max_draw_count` ordinary indirect draws. The
/// capability is answered through [`Support::granted`] now, so this is the
/// sentence a device without
/// [`Features::DRAW_INDIRECT_COUNT`](crate::Features::DRAW_INDIRECT_COUNT)
/// carries. Every Metal adapter offers the flag, so that is a device opened
/// without asking for it.
pub const METAL_NO_DRAW_INDIRECT_COUNT: &str = "this device reports no DRAW_INDIRECT_COUNT. \
     crcbl-mtl's count-limited draw is a compute kernel that packs the argument structures and \
     zeroes the instance count of every one at or past the GPU-written count, followed by \
     max_draw_count ordinary indirect draws. Every Metal adapter offers the flag, and a device has \
     it only where it was asked for";

/// The browser's answer for [`Capability::UpdateBindGroup`], in the parity
/// record and in `crcbl-webgpu`'s own declaration alike.
///
/// The second sentence that had drifted, and the same treatment as
/// [`METAL_NO_DRAW_INDIRECT_COUNT`]. This list used to say the stream "has no
/// update_bind_group command **yet**", which reads as schedulable work, while
/// the backend said a bind group is immutable and the stream "could not carry
/// one that worked". WebGPU settles it: `GPUBindGroup` exposes a label and
/// nothing else, so there is no mutation to encode and never will be.
pub const WEBGPU_BIND_GROUPS_ARE_IMMUTABLE: &str = "WebGPU bind groups are immutable once created \
     — GPUBindGroup exposes a label and nothing else — so the stream has no update_bind_group \
     command and could not carry one that worked";

/// Every backend's answer for [`Capability::OcclusionQuery`], in the parity
/// record, in each `Device::supports`, and in the
/// [`HalError::Unsupported`](crate::HalError::Unsupported) that
/// [`QueryKind::check_supported`](crate::QueryKind::check_supported) refuses a
/// set with.
///
/// **One sentence in three places**, the treatment
/// [`METAL_NO_DRAW_INDIRECT_COUNT`] and [`WEBGPU_BIND_GROUPS_ARE_IMMUTABLE`]
/// already get, and here it is one sentence for *five* backends because the
/// thing that is missing is not any of theirs.
///
/// **The seam used to hand the set out**, and that is what this replaced. A
/// caller could create a [`QueryKind::Occlusion`](crate::QueryKind::Occlusion)
/// set, reset it, resolve it and read it, and what came back — measured through
/// the seam suite on radv — was zeros. Zero is not a neutral answer to "how many
/// samples were visible": it is "none of them", so occlusion culling wired to
/// this seam would have culled the scene with every return value reporting
/// success. A loud refusal is what this repository does everywhere else with a
/// promise it cannot keep.
/// Why a backend's [`Device::pipeline_statistics`](crate::Device::pipeline_statistics)
/// refuses, and why its encoder refuses a
/// [`PassStatisticsWrites`](crate::PassStatisticsWrites): it reads no
/// pipeline-statistics counts from its API yet.
pub const NO_PIPELINE_STATISTICS: &str = "pipeline statistics: this backend does not count a \
     pass's work yet";

/// Why a backend's [`Device::gpu_clock`](crate::Device::gpu_clock) refuses: it
/// does not read the GPU's timestamp clock from the CPU.
pub const NO_GPU_CLOCK: &str = "gpu_clock: this backend does not read the GPU's timestamp clock \
     from the CPU";

pub const NO_OCCLUSION_QUERY_VERB: &str = "a QueryKind::Occlusion set. Every API scopes an \
     occlusion count with a begin/end pair around a draw — vkCmdBeginQuery, D3D12 BeginQuery, \
     Metal setVisibilityResultMode:offset:, WebGPU beginOcclusionQuery — and crcbl_hal's \
     CommandEncoder has no such verb: its whole query vocabulary is reset_query_set, \
     resolve_query_set and the pass descriptor's timestamp_writes. So no work a caller records \
     could ever count into the pool, and reading one back gives zeros, which says nothing was \
     visible rather than nothing was asked. Every backend here can do the query and the verb is \
     what is unwritten, so create_query_set refuses the kind on all of them rather than hand out \
     a set whose only honest use is impossible";

/// Every capability a backend is knowingly without, **on every device it can
/// open**.
///
/// **This is the parity contract.** A capability every GPU backend has appears
/// nowhere here; one that some have and some do not appears once per backend
/// that lacks it, with the reason. The list is checked from both directions
/// against a running device by the agnostic seam suite, so:
///
/// * a backend that starts refusing something new fails until the pair is added,
///   which is a review of the divergence rather than a silence, and
/// * a backend that starts *supporting* something listed fails until the pair is
///   removed, so the list cannot rot into a record of history.
///
/// Every row also carries a [`DivergenceKind`], which is what separates the
/// rows that are somebody's work from the rows no work can touch;
/// [`parity_blockers`] is the query that reads it.
///
/// A refusal that is merely *this device's* — the backend answered
/// [`Support::NotOnThisDevice`] because the gating [`Features`] flag is clear —
/// is not listed and is not a gap; see [`parity_verdict`]. A backend's own
/// refusal needs a row here whatever the device reports, which is what stops a
/// row being retired by a device that could not have proved anything either way.
///
/// Entries are grouped by capability. [`BackendKind::Null`] never appears: it
/// records rather than executes, so it is not part of the parity model — see
/// [`BackendKind::is_gpu`].
pub const DIVERGENCES: &[Divergence] = &[
    // --- fills: the worked example, and why no row is left ---
    //
    // `BufferFillZero` on Dx12 is not here, and its absence is what the list is
    // for: the row left because the work landed. `crcbl_dx12`'s `fill_buffer`
    // copies out of a zeroed device-local resource, which is `wgpu-hal`'s dx12
    // answer to the same call. The valued fills that were the rest of this
    // section went with the verb's `value` on 2026-08-19 — see `BufferFillZero`
    // — so the section is a heading over nothing, deliberately.
    // --- draws ---
    //
    // `DrawIndirectCount` on Metal is not here, and its absence is the second
    // worked example: the row left because the work landed. Metal still has no
    // count-buffer draw — that never changes — but it does not need one. A draw
    // of zero instances renders nothing, so `crcbl_mtl::indirect_count` packs
    // the argument structures with a compute kernel, gives every structure at
    // or past the GPU-written count no instances, and issues `max_draw_count`
    // ordinary indirect draws. See [`METAL_NO_DRAW_INDIRECT_COUNT`], which the
    // backend still shares for the device-gated refusal.
    Divergence {
        capability: Capability::DrawIndirectCount,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "GPURenderPassEncoder carries drawIndirect and drawIndexedIndirect and no \
              count-buffer form of either, so the draw count can only come from the CPU; the \
              stream has no tag for one because there is nothing to encode",
    },
    // `IndirectArgumentPaddedStride` on WebGPU is not here either, and it is the
    // third worked example — the one where the row was never true of the
    // backend in the first place. It said
    // `GPURenderPassEncoder.drawIndirect(indirectBuffer, indirectOffset)` reads
    // one tightly packed structure and has no stride to honour, which is a true
    // sentence about the WebGPU call and a false one about this backend: the
    // stride crosses the stream whole and `web/engine/gpu-replay.js` unrolls the
    // draw into one `drawIndirect` per structure at `offset + i * stride`, so a
    // padded stride is honoured by walking rather than by a parameter. An
    // `ApiAbsence` that is only an absence in the API is how a row survives
    // review: the reason reads as checkable and the thing it describes is not
    // the thing being declared.
    // Metal mesh/task rows were retired after native execution qualification;
    // unsupported Metal devices use the shared hardware/OS capability gate.
    Divergence {
        capability: Capability::MeshShading,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "WebGPU has no mesh stage: GPUDevice creates render and compute pipelines only and \
              GPURenderPassEncoder has no draw for one. No proposal for it has reached the \
              specification, so this is the API rather than the slice",
    },
    Divergence {
        capability: Capability::TaskShaderStage,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "WebGPU has no mesh stage to put an amplification stage in front of; see the \
              MeshShading entry",
    },
    // --- bindings ---
    Divergence {
        capability: Capability::UpdateBindGroup,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: WEBGPU_BIND_GROUPS_ARE_IMMUTABLE,
    },
    Divergence {
        capability: Capability::PushConstants,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "WebGPU has no push constants — GPUPipelineLayoutDescriptor carries bind group \
              layouts and nothing beside them. The substitute is a dynamic-offset uniform buffer, \
              which the seam already carries as bind-group dynamic offsets",
    },
    // The Metal row that used to sit here is gone, and it left the way a row is
    // meant to: `crcbl-mtl` binds a VARIABLE_COUNT slot as one argument buffer
    // of `MTLBuffer::gpuAddress` values and keeps its contents resident with
    // `useResource:`, so the backend answers `Support::Yes` wherever the device
    // reports `DESCRIPTOR_INDEXING`.
    Divergence {
        capability: Capability::BindlessDescriptorArray,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "GPUBindGroupLayoutEntry carries a binding, a visibility and one resource layout and \
              no count, so WebGPU has no binding arrays at all, fixed-size or runtime-sized; a \
              material table is indexed through a storage buffer here rather than through \
              descriptors",
    },
    // The WebGPU row that used to sit here is gone: the gap was the seam's own
    // descriptor, and `BindingKind::StorageImage` now carries the `view_type`
    // and `format` `GPUStorageTextureBindingLayout` demands, so `crcbl-webgpu`
    // answers `Support::Yes`. What is left is the backend nobody is finishing.
    // --- rasteriser state ---
    //
    // Only one entry, and that is the point: `PolygonModeLine`, `DepthClamp` and
    // `SamplerAnisotropy` are refused by every backend *only* where the device
    // reports the flag clear, which is `Features` doing its job. WebGPU is the
    // exception because it has no wireframe on any device it could ever open.
    Divergence {
        capability: Capability::PolygonModeLine,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "GPUPrimitiveState carries topology, stripIndexFormat, frontFace, cullMode and \
              unclippedDepth and no fill mode, so WebGPU has no core expression for a wireframe; \
              unlike the other two rasteriser capabilities this is absent from the API rather than \
              from a given device",
    },
    // --- queries ---
    //
    // **The occlusion four are one decision, taken on 2026-09-06**, and they are
    // the only rows in this list where every backend diverges for the same
    // reason and that reason is not any backend's: `crcbl_hal::CommandEncoder`
    // has no verb that scopes a count, so `QueryKind::Occlusion` is refused
    // everywhere by `QueryKind::check_supported`. See `NO_OCCLUSION_QUERY_VERB`,
    // which is the sentence all four carry and every `Device::supports`
    // declares. `Unwritten` rather than `ApiAbsence` on purpose: all four APIs
    // express occlusion queries, and the missing piece is a seam verb somebody
    // here would write — the alternative was deleting the capability, and
    // deleting it would have recorded a decision against occlusion queries that
    // nobody took. `docs/backends.md` holds the argument and the
    // measurement the refusal replaced.
    Divergence {
        capability: Capability::OcclusionQuery,
        backend: BackendKind::Vulkan,
        kind: DivergenceKind::Unwritten,
        why: NO_OCCLUSION_QUERY_VERB,
    },
    Divergence {
        capability: Capability::OcclusionQuery,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::Unwritten,
        why: NO_OCCLUSION_QUERY_VERB,
    },
    Divergence {
        capability: Capability::OcclusionQuery,
        backend: BackendKind::Metal,
        kind: DivergenceKind::Unwritten,
        why: NO_OCCLUSION_QUERY_VERB,
    },
    Divergence {
        capability: Capability::OcclusionQuery,
        backend: BackendKind::Dx12,
        kind: DivergenceKind::Unwritten,
        why: NO_OCCLUSION_QUERY_VERB,
    },
    // Metal timestamp queries were proved on an M3 Pro on 2026-09-10,
    // including render/compute boundaries and GPU-side resolves. Clear-only
    // render passes and empty compute passes needed fixes before that proof;
    // docs/metal-local-baseline.md records the hardware evidence.
    // The WebGPU TimestampQuery row that used to sit here is gone, and it left
    // the way `StorageImageBinding`'s did: the gap was the seam's own verb. It
    // had a free-standing `write_timestamp` naming an arbitrary point in the
    // command stream, which WebGPU has no expression for at all, so
    // `create_query_set` refused a timestamp set rather than hand out a handle a
    // profiler would fill with zeros. `PassTimestampWrites` is
    // `GPURenderPassDescriptor.timestampWrites`' own shape, so the browser
    // backend passes it straight through and answers `Support::Yes`. Worth
    // reading beside the occlusion rows above, which are the same shape and went
    // the other way: a gap in the seam's own vocabulary, refused by
    // `create_query_set` rather than papered over — and there, unlike here, the
    // verb has not arrived yet.
    Divergence {
        capability: Capability::PipelineStatisticsQuery,
        backend: BackendKind::Metal,
        // Reclassified with TimestampQuery on 2026-08-19, from the same probe
        // output, and written with it. It stays Unwritten for the same reason —
        // no device has run it — plus one this backend cannot fix on its own:
        // see the second half of the reason.
        kind: DivergenceKind::Unrun,
        why: "the calls exist — crcbl_mtl::device's create_query_set builds an \
              MTLCounterSampleBuffer over MTLCommonCounterSetStatistic and crcbl_mtl::command's \
              resolve_query_set reaches it through the blit encoder's \
              resolveCounters:inRange:destinationBuffer:destinationOffset: at the \
              MTLCounterResultStatistic width crcbl_mtl::query derives — but no device has ever \
              run them, and the seam's way to fill one is not written for Metal yet. **Nothing \
              samples one**: the seam names a pass's statistics with PassStatisticsWrites, and \
              crcbl_mtl::command refuses that with NO_PIPELINE_STATISTICS, so no work a caller \
              records writes into this set; that waits for the Mac work (owner, 2026-10-28). \
              **Nor is it read**: crcbl_mtl keeps the trait's refusing Device::pipeline_statistics, \
              and query_results refuses the kind because an MTLCounterResultStatistic is eight \
              u64s where that call reads one, as crcbl-vk and crcbl-dx12 refuse it. \
              crcbl_mtl::adapter reports Features::PIPELINE_STATISTICS_QUERY for a device \
              advertising MTLCommonCounterSetStatistic, and gates it on that alone rather than on \
              supportsCounterSampling:. The Mac in CI advertises counterSets=0, so it reports the \
              flag clear; that is a device fact reported per device, not what leaves the row open. \
              Retiring this row takes a Mac that reports the flag counting a pass and reading it \
              back",
    },
    Divergence {
        capability: Capability::PipelineStatisticsQuery,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "GPUQueryType is exactly 'occlusion' and 'timestamp', so there is no \
              pipeline-statistics query set for WebGPU to create",
    },
    Divergence {
        capability: Capability::GpuClock,
        backend: BackendKind::Metal,
        kind: DivergenceKind::Unwritten,
        why: "MTLDevice's sampleTimestamps:gpuTimestamp: reads the CPU's and the GPU's clocks \
              together and crcbl_mtl already calls it to correlate query timestamps, whose \
              counter units crcbl_mtl::query::timestamp_nanos converts to nanoseconds; only \
              Device::gpu_clock itself is still unbound. Waits for the Mac work (owner, \
              2026-10-28)",
    },
    Divergence {
        capability: Capability::GpuClock,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "GPUDevice and GPUQueue have no member reading the GPU's clock, and a \
              GPUQuerySet's timestamps are only ever resolved into a GPUBuffer by GPU work, so \
              no call places one against the CPU's clock",
    },
    // --- synchronisation ---
    Divergence {
        capability: Capability::TimelineSemaphore,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "WebGPU has no semaphores. It orders submissions implicitly — one queue, executed in \
              order, hazards tracked by the browser — and its only completion signal, \
              GPUQueue.onSubmittedWorkDone(), resolves for everything submitted so far and carries \
              no value, so nothing there could drive a counter. create_semaphore refuses \
              SemaphoreKind::Timeline; it used to hand out a handle whose semaphore_value answered \
              0 for ever, which is the succeed-while-doing-nothing shape this enum exists to make \
              visible",
    },
    Divergence {
        capability: Capability::CpuTimelineWait,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "create_semaphore refuses the timeline kind, so there is no counter for a CPU wait to \
              read; the binary semaphore this backend does hand out is GPU-waitable only. \
              wait_semaphores refuses rather than answering Ok(true) for a wait it never evaluated \
              — see the TimelineSemaphore entry",
    },
    Divergence {
        capability: Capability::CpuTimelineSignal,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "create_semaphore refuses the timeline kind, so there is no counter for a host signal \
              to advance; WebGPU has no signalable object of any kind — see the TimelineSemaphore \
              entry",
    },
    Divergence {
        capability: Capability::TimelineWaitBeforeSignal,
        backend: BackendKind::WebGpu,
        kind: DivergenceKind::ApiAbsence,
        why: "a wait of any kind is refused here, so a wait on a value nothing has signalled is \
              refused with the rest; see the CpuTimelineWait entry",
    },
];

/// Every divergence that stands between a backend crcbl is **keeping** and
/// parity.
///
/// The answer to "what is left?", derived rather than maintained. A row is here
/// when its backend [drives a GPU](BackendKind::is_gpu) and its
/// [`kind`](Divergence::kind) [blocks parity](DivergenceKind::blocks_parity) —
/// so [`BackendKind::Null`] is excluded by the first half rather than by a
/// reader remembering to skip it, and [`DivergenceKind::ApiAbsence`] by the
/// second.
///
/// The set is snapshotted by this module's own tests, so it shrinks only when
/// somebody updates the snapshot deliberately. Yields in [`DIVERGENCES`] order.
pub fn parity_blockers() -> impl Iterator<Item = &'static Divergence> {
    DIVERGENCES
        .iter()
        .filter(|entry| entry.backend.is_gpu() && entry.kind.blocks_parity())
}

/// The [`DIVERGENCES`] entry for this pair, if the pair is a known divergence.
///
/// A linear scan of a `const` slice, which is why the list is kept small enough
/// to read: this is asked once per capability in a test, never in a frame.
#[must_use]
pub fn divergence(capability: Capability, backend: BackendKind) -> Option<&'static Divergence> {
    DIVERGENCES
        .iter()
        .find(|entry| entry.capability == capability && entry.backend == backend)
}

/// What the parity record has to say about one capability on one running
/// device — the outcome [`parity_verdict`] answers with.
///
/// Five outcomes rather than a `bool`, because "not a gap" used to cover two
/// unlike things: a divergence somebody reviewed, and a pair this device could
/// not settle either way. Folding them made a retirement free — see
/// [`UnprovableHere`](Self::UnprovableHere).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParityVerdict {
    /// The backend performs it here. Nothing is owed, and a [`DIVERGENCES`] row
    /// for the pair would be stale.
    Supported,

    /// The backend refuses and [`DIVERGENCES`] says why. The reviewed case, and
    /// the entry is carried so a report can print the sentence.
    Reviewed(&'static Divergence),

    /// The device withheld the gating [`Features`] flag, so this run learned
    /// **nothing** about the backend — neither that it has the capability nor
    /// that it lacks it.
    ///
    /// Not a failure: the device is lesser, which `Features` already models and
    /// logs as a downgrade at creation, and there is no work anybody could do to
    /// make a software rasteriser grow a mesh stage.
    ///
    /// It is reported by name all the same, because "unprovable here" is a
    /// coverage gap and used to be indistinguishable from a clean pass. That
    /// indistinguishability is the whole defect this enum was split to fix: a
    /// gated pair reached it whether or not [`DIVERGENCES`] named the pair, so a
    /// row could be deleted and no run anywhere would notice.
    UnprovableHere(Features),

    /// **The backend's own refusal, with nobody's name on it.** The gap.
    ///
    /// [`Support::No`] means this backend would refuse on every device, so no
    /// device's [`Features`] excuse it: either a row was never written, or one
    /// was retired without the backend having learnt to do the thing.
    Unreviewed,

    /// The backend answered [`Support::NotOnThisDevice`] and the device did not
    /// withhold anything — the capability has no
    /// [`gating_feature`](Capability::gating_feature), or it has one and this
    /// device reports it.
    ///
    /// A gap, and a louder one than [`Unreviewed`](Self::Unreviewed): the
    /// excused arm is the one thing a backend could hide behind, so it is the
    /// one arm whose claim is checked against the device rather than believed.
    FalseDeviceGate,
}

impl ParityVerdict {
    /// Whether this verdict is a **parity gap** — something nobody has accounted
    /// for.
    ///
    /// The two failing outcomes and no others. [`UnprovableHere`] is deliberately
    /// not one: a device that cannot answer is not a defect in the backend.
    ///
    /// [`UnprovableHere`]: Self::UnprovableHere
    #[must_use]
    pub const fn is_gap(self) -> bool {
        match self {
            Self::Supported | Self::Reviewed(_) | Self::UnprovableHere(_) => false,
            Self::Unreviewed | Self::FalseDeviceGate => true,
        }
    }
}

/// What the parity record says about `capability` on `backend`, given what the
/// backend `declared` on a device reporting `features`.
///
/// The rule the agnostic seam suite applies to every capability of a running
/// device, and the whole of what "reviewed divergence" means here:
///
/// * [`Support::Yes`] is [`Supported`](ParityVerdict::Supported). The backend
///   does it, and the suite's other half holds it to that by driving the call.
/// * [`Support::NotOnThisDevice`] is
///   [`UnprovableHere`](ParityVerdict::UnprovableHere) — **if the device really
///   did withhold the gate**, which is checked here rather than assumed.
///   Otherwise the backend blamed a device that gave it what it asked for, and
///   that is [`FalseDeviceGate`](ParityVerdict::FalseDeviceGate).
/// * [`Support::No`] that [`DIVERGENCES`] names is
///   [`Reviewed`](ParityVerdict::Reviewed). Somebody decided it and wrote down
///   why.
/// * [`Support::No`] that it does not name is
///   [`Unreviewed`](ParityVerdict::Unreviewed): this backend cannot do something
///   its peers can and nobody has said so. **The device's `features` do not
///   enter into it** — that is the fix. The old rule waived a refusal whenever
///   the device reported the gate clear, which waived it for backends that had
///   never looked at the gate, and so retired their rows for them.
///
/// Deliberately blind to [`DivergenceKind`]: a written reason is what makes a
/// refusal reviewed, whatever kind of divergence it turned out to be. "Which of
/// them is still somebody's work" is the other question, and
/// [`parity_blockers`] is where it is asked.
#[must_use]
pub fn parity_verdict(
    capability: Capability,
    backend: BackendKind,
    declared: Support,
    features: Features,
) -> ParityVerdict {
    match declared {
        Support::Yes => ParityVerdict::Supported,
        Support::NotOnThisDevice(_) => match capability.gating_feature() {
            Some(gate) if !features.contains(gate) => ParityVerdict::UnprovableHere(gate),
            _ => ParityVerdict::FalseDeviceGate,
        },
        Support::No(_) => match divergence(capability, backend) {
            Some(entry) => ParityVerdict::Reviewed(entry),
            None => ParityVerdict::Unreviewed,
        },
    }
}
