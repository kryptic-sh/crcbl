//! `crcbl-hal`'s seam, on whichever backend the registry opens.
//!
//! # Why this exists
//!
//! The same seam behaviours were covered three times over, once per backend:
//! `crcbl-vk`'s `tests/vk_e2e/`, `crcbl-wgpu`'s `tests/wgpu_e2e.rs`, and the
//! `#[ignore]`d device tests living inside `crcbl-mtl`'s and `crcbl-dx12`'s own
//! `src/`. Three hand-maintained copies of one claim is three things that drift
//! apart, and a copy that drifts is worse than a copy that is missing: it goes
//! on passing while asserting something the other backends are not held to.
//!
//! This file is the single owner of the behaviours that are the *seam's* and not
//! a backend's. It names no backend type — only `crcbl::hal` traits and
//! `crcbl::backend::open` — so one binary is the whole matrix, driven by
//! `CRCBL_GPU` exactly as `tests/render_e2e.rs` is.
//!
//! What stays behind in a backend's own suite is what is genuinely that
//! backend's: validation- or debug-layer wiring, capability tiers, adapter
//! enumeration, and refusals that exist because one API has a limit the others
//! do not.
//!
//! # The backend must be named
//!
//! Every backend implements this seam identically by construction — that is what
//! makes the suite shared — so a run that silently fell back to another backend
//! passes and proves nothing about the one that was wanted.
//! [`assert_backend_matches_the_pin`] compares the opened backend against
//! `CRCBL_GPU`, and `tests/run-hal-seam-e2e.sh` refuses to run without it. Same
//! contract, same reason, same runner conventions as `run-render-e2e.sh`.
//!
//! # What stands in for the validation report
//!
//! `crcbl-vk`'s fixture ends every test by asserting its validation report is
//! clean, and that assertion is the whole of several of those tests. There is no
//! cross-backend equivalent of a Vulkan validation layer, so [`Headless::finish`]
//! asserts on [`Device::take_error`] instead — the seam's own out-of-band error
//! channel. It is not the same instrument and this file does not pretend it is:
//! on WebGPU it is where a failure the return value did not carry actually
//! arrives; on Vulkan it answers only when `CRCBL_VK_VALIDATION_FATAL` is set,
//! and on Metal and D3D12 the trait's default answers `None` because those
//! backends report through their return values.
//!
//! So a test whose evidence is a return value or a byte moved here and its
//! copies were deleted. Two obligations are different: 1 (a device outliving its
//! instance) and 2b (a swapchain outliving its surface handle) have a
//! *functional* half every backend can be held to, which is what is asserted in
//! `refusals`, and a **use-after-free-inside-the-driver** half that only a validation
//! layer can witness. `crcbl-vk`'s `vk_e2e/seam_obligations.rs` keeps that
//! second half and says so; it is not a duplicate of these two, it is the part
//! of the claim this file cannot make.

#![cfg(feature = "hal-seam-e2e")]

#[path = "hal_seam_e2e/bindings.rs"]
mod bindings;
#[path = "hal_seam_e2e/compute.rs"]
mod compute;
#[path = "hal_seam_e2e/copies.rs"]
mod copies;
#[path = "hal_seam_e2e/harness.rs"]
mod harness;
#[path = "hal_seam_e2e/push_constants.rs"]
mod push_constants;
#[path = "hal_seam_e2e/queries.rs"]
mod queries;
#[path = "hal_seam_e2e/raster.rs"]
mod raster;
#[path = "hal_seam_e2e/refusals.rs"]
mod refusals;
#[path = "hal_seam_e2e/semaphores.rs"]
mod semaphores;

use crcbl::hal::{
    HalError,
    QueryKind,
};

use self::bindings::{
    exercise_bindless_descriptor_array,
    exercise_sampler_anisotropy,
    exercise_storage_image_binding,
    exercise_update_bind_group,
};
use self::copies::{
    exercise_clear,
    exercise_depth_image_copy,
    exercise_image_to_image_copy,
    exercise_msaa_resolve,
};
use self::harness::{
    Exercise,
    Headless,
};
use self::push_constants::exercise_push_constants;
use self::queries::{
    exercise_gpu_clock,
    exercise_query_set_creation,
    exercise_timestamp_query,
};
use self::raster::{
    exercise_depth_clamp,
    exercise_draw_indirect_count,
    exercise_indirect_argument_padded_stride,
    exercise_polygon_mode_line,
    exercise_stencil_reference,
};
use self::semaphores::{
    TimelineClaim,
    exercise_cpu_timeline_signal,
    exercise_timeline,
    exercise_timeline_wait_before_signal,
};

// --- the capability seam ----------------------------------------------------
//
// `crcbl_hal::Capability` is the enum every backend answers for through an
// exhaustive `match`, so a seam behaviour added to one backend fails to compile
// on the four that have not said what they do about it. That property is the
// compiler's. What the compiler cannot check is whether an answer is *true* —
// a backend claiming a capability it refuses at the call site, or refusing one
// it never declared, compiles perfectly. These three tests are that half.

/// Drives `capability` against this device, or says why it cannot be.
///
/// **Exhaustive with no wildcard arm**, so a capability added to
/// [`crcbl::hal::Capability`] has to be given an exercise or an explicit reason
/// it has none. That is what stops the coverage half of this mechanism rotting
/// the way the capabilities themselves did: a new behaviour cannot arrive here
/// as a silence.
#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn exercise(headless: &Headless, capability: crcbl::hal::Capability) -> Exercise {
    use crcbl::hal::Capability as C;

    // Every reason below names what an exercise would need, not merely that
    // there isn't one — an unexercised capability is a coverage gap, and a gap
    // nobody can act on is worse than one nobody wrote down.
    const NO_MESH_EXERCISE: &str = "no exercise here builds a mesh pipeline \
         yet. Mesh artifacts are committed for Vulkan, D3D12 and Metal, and \
         WebGPU has no mesh stage. The refusal half needs no artifact, since a \
         backend refuses a mesh pipeline it cannot make before it looks up any \
         handle";
    match capability {
        C::BufferFillZero => exercise_clear(headless),
        C::ImageToImageCopy => exercise_image_to_image_copy(headless),
        C::DepthImageCopy => exercise_depth_image_copy(headless),
        // A clear, not a draw: this one needs no pipeline at all, which is why
        // it was driven before `raster`'s fixture existed.
        C::MsaaResolveAttachment => exercise_msaa_resolve(headless),
        C::StencilReference => exercise_stencil_reference(headless),
        C::DrawIndirectCount => exercise_draw_indirect_count(headless),
        C::IndirectArgumentPaddedStride => exercise_indirect_argument_padded_stride(headless),
        C::MeshShading | C::TaskShaderStage => Exercise::Unexercised(NO_MESH_EXERCISE),
        // The one that left the unexercised list most recently, and it took a
        // new shader to do it: `bindless_probe.slang` is the first committed
        // artifact in the tree to declare an array of descriptors at all.
        C::BindlessDescriptorArray => exercise_bindless_descriptor_array(headless),
        // The one that left that pair, and it left because the capability is
        // narrower than the reason was: it is about the layout, not about a
        // shader reading it. See `exercise_storage_image_binding`.
        C::StorageImageBinding => exercise_storage_image_binding(headless),
        // The one that left that group: `compute_probe.slang`'s layout is fixed,
        // but nothing said it had to be built once — this one is built again
        // with UPDATE_AFTER_BIND on its destination and a second destination
        // beside it, which is all the capability needs to be observable.
        C::UpdateBindGroup => exercise_update_bind_group(headless),
        // The one before it: `push_constant_probe.slang` is a second compute
        // fixture whose only input besides its one binding is the block.
        C::PushConstants => exercise_push_constants(headless),
        C::PolygonModeLine => exercise_polygon_mode_line(headless),
        C::DepthClamp => exercise_depth_clamp(headless),
        // The one rasteriser capability the raster fixture does not reach, and
        // it is a shader gap rather than a pipeline one.
        C::SamplerAnisotropy => exercise_sampler_anisotropy(headless),
        C::TimestampQuery => exercise_timestamp_query(headless),
        // The refusal, and only the refusal: every backend declines this kind
        // at `create_query_set`, for the reason
        // `crcbl::hal::NO_OCCLUSION_QUERY_VERB` gives. So the pair this driver
        // scores is `(Support::No, Exercise::Refused)` on every device, and what
        // it holds a backend to is that the refusal is `HalError::Unsupported`
        // and that a zero-count set is refused too.
        C::OcclusionQuery => exercise_query_set_creation(headless, QueryKind::Occlusion),
        C::PipelineStatisticsQuery => {
            exercise_query_set_creation(headless, QueryKind::PipelineStatistics)
        }
        C::GpuClock => exercise_gpu_clock(headless),
        C::TimelineSemaphore => exercise_timeline(headless, TimelineClaim::Counter),
        C::CpuTimelineWait => exercise_timeline(headless, TimelineClaim::CpuWait),
        // **Not covered by the timeline test**, which creates only a
        // `SemaphoreKind::Timeline` — the enum keeps the two apart precisely
        // because a device with no timeline must still hand out a binary one,
        // and the timeline test would pass either way.
        C::BinarySemaphore => Exercise::Unexercised(
            "the observable claim is ordering between two submissions, and on a one-queue \
             backend a dropped binary semaphore is indistinguishable from an honoured one \
             because submission order already provides it; creation alone would assert that a \
             handle came back and nothing about what it does",
        ),
        C::CpuTimelineSignal => exercise_cpu_timeline_signal(headless),
        // The one that left the unexercised list, and it left because
        // `Device::signal_semaphore` arrived: the wait is satisfied from the
        // test thread instead of by a second submission the queue can never
        // reach. `exercise_timeline_wait_before_signal` says how the sequence is
        // ordered so that a backend which cannot do it refuses before anything
        // is submitted, rather than stopping the queue for the rest of the run.
        C::TimelineWaitBeforeSignal => exercise_timeline_wait_before_signal(headless),
    }
}

/// Prints the failures `capability` added, and says whether the device is gone,
/// adding that to the failures if it is.
///
/// `failed_before` is how many failures there were when the capability began.
/// Asking the device only after a failure is what tells one broken capability
/// apart from a device nothing more can be asked of.
fn report_failures_and_device_loss(
    headless: &Headless,
    capability: crcbl::hal::Capability,
    failures: &mut Vec<String>,
    failed_before: usize,
) -> bool {
    // Printed before the device is waited on: an exercise that panicked with a
    // submission still held would hang the wait, and the report with it.
    for failure in &failures[failed_before..] {
        eprintln!("crcbl hal seam e2e: {failure}");
    }
    let Err(HalError::DeviceLost(detail)) = headless.device.wait_idle() else {
        return false;
    };
    failures.push(format!(
        "the device was lost at {capability} ({detail}), so no capability after it was exercised"
    ));
    true
}

/// **A backend does what it says it does.** Both directions, per capability.
///
/// The half the compiler cannot check. `Device::supports` is an exhaustive
/// `match`, so every backend has an *answer*; nothing in the type system makes
/// the answer true. Here a declared capability must actually work and a declared
/// refusal must actually refuse — a backend that claims a fill it drops fails,
/// and so does one that quietly performs something it declared absent.
///
/// A capability with no exercise is reported by name, not skipped: the run
/// prints what it covered and what it did not, so "this passed" never silently
/// means "this asked nothing".
///
/// A failure, a panic included, does not end the list: every capability is
/// still exercised and the test fails at the end naming each one that did.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn every_declared_capability_behaves_the_way_it_was_declared() {
    use crcbl::hal::{
        Capability,
        Support,
    };

    let headless = Headless::open_with_every_optional_feature();
    let backend = headless.device.backend();

    let mut driven = 0usize;
    let mut unexercised: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    for capability in Capability::ALL {
        let declared = headless.device.supports(*capability);
        // **A panic costs this capability its verdict and no other one.** The
        // exercises are built out of `expect` and `assert`, so without this the
        // first to fail ends the test with the rest of the list never asked.
        // Unwind safety is asserted because all that outlives a panic is the
        // fixture, whose device is asked below whether it survived.
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            exercise(&headless, *capability)
        }));
        let failed_before = failures.len();
        let outcome = match caught {
            Ok(outcome) => outcome,
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("a panic payload that is not a string");
                failures.push(format!("{capability}: its exercise panicked — {message}"));
                if report_failures_and_device_loss(
                    &headless,
                    *capability,
                    &mut failures,
                    failed_before,
                ) {
                    break;
                }
                continue;
            }
        };
        match (&declared, &outcome) {
            // The reason is printed, not counted. A coverage gap nobody can act
            // on is worse than one nobody wrote down, so the run has to carry
            // what an exercise would take rather than a tally.
            (_, Exercise::Unexercised(why)) => {
                unexercised.push(format!("{capability} ({why})"));
            }
            (Support::Yes, Exercise::Worked)
            | (Support::No(_) | Support::NotOnThisDevice(_), Exercise::Refused(_)) => {
                driven += 1;
            }
            (Support::Yes, Exercise::Refused(error)) => failures.push(format!(
                "{capability}: {backend} declares it supported and refused it — {error}"
            )),
            (Support::Yes, Exercise::SilentlyIgnored) => failures.push(format!(
                "{capability}: {backend} declares it supported, accepted the call and changed \
                 nothing. This is the failure the declaration exists to catch: every return value \
                 said success."
            )),
            // **Both refusals, held to the same standard.** A
            // `NotOnThisDevice` is the device's no rather than the backend's,
            // and it is still a no: a backend that blames the device and then
            // performs the call has declared something untrue about the device.
            (Support::No(why) | Support::NotOnThisDevice(why), Exercise::Worked) => {
                failures.push(format!(
                    "{capability}: {backend} declares it unsupported ({why}) and then performed \
                     it. Either the declaration is stale or something else answered."
                ))
            }
            (Support::No(why) | Support::NotOnThisDevice(why), Exercise::SilentlyIgnored) => {
                failures.push(format!(
                    "{capability}: {backend} declares it unsupported ({why}) and dropped the call \
                     silently instead of refusing it. The seam requires a loud refusal — a dropped \
                     request is a wrong picture with a clean log."
                ))
            }
        }

        // **A capability refusal is `HalError::Unsupported` and nothing else.**
        // That is the variant a caller matches on to choose a fallback path, so
        // a backend answering `InvalidDescriptor` — "your descriptor is wrong",
        // which sends a caller looking for a field to correct — is invisible to
        // exactly the branch the variant exists for. This accepted either while
        // `crcbl-mtl` and `crcbl-dx12` still did that; both now refuse by
        // capability, so the looser arm would only let it come back.
        //
        // `InvalidDescriptor` is still right elsewhere, and the exercises are
        // written so it cannot arrive here: `exercise_fill` fills a range inside
        // a buffer it just created, so a refusal is about the *value*. An
        // `InvalidHandle` or a lost device means this exercise broke rather than
        // the backend refused, which would make every `No` above pass for the
        // wrong reason.
        if let Exercise::Refused(error) = &outcome
            && !matches!(error, HalError::Unsupported { .. })
        {
            failures.push(format!(
                "{capability}: {backend} refused with {error}, which is not the \
                 HalError::Unsupported the seam documents for \"this backend cannot\". A caller \
                 branching on that variant to pick a fallback would miss this refusal entirely — \
                 and an InvalidHandle or a lost device here means this exercise is broken, not \
                 the backend."
            ));
        }
        if failures.len() > failed_before
            && report_failures_and_device_loss(&headless, *capability, &mut failures, failed_before)
        {
            break;
        }
    }

    eprintln!(
        "crcbl hal seam e2e: capability coverage on {backend}: {driven} driven, {} unexercised of \
         {}. Not exercised here:\n  {}",
        unexercised.len(),
        Capability::ALL.len(),
        unexercised.join("\n  "),
    );
    // The mismatches first, and the vacuity guard second. A backend that drops
    // every exercised call has *both* problems at once, and reporting "nothing
    // was driven" would hide the twenty lines saying which calls were dropped —
    // which is what happened the first time this order was the other way round.
    assert!(
        failures.is_empty(),
        "{} failure(s) holding {backend}'s capability declarations to what it does:\n  {}",
        failures.len(),
        failures.join("\n  ")
    );
    assert!(
        driven > 0,
        "no capability was driven at all, so this test asserted nothing about {backend}"
    );

    headless.finish();
}

/// **Divergence is deliberate or it is a bug.** The parity report.
///
/// Every capability this backend refuses must be accounted for. The backend's
/// own refusal — `Support::No` — needs a `crcbl_hal::DIVERGENCES` row with a
/// written reason, **on every device**. A refusal the *device* caused —
/// `Support::NotOnThisDevice`, which only `Support::granted` hands out — needs
/// nothing, because `Features` already models a lesser device and logs it as a
/// downgrade at creation.
///
/// And the converse, which is what stops the list becoming a museum: a
/// capability the list says this backend lacks, and which it turns out to have,
/// fails until the entry is deleted.
///
/// # The third outcome, and why it is printed rather than failed
///
/// A pair the device withheld the gate for is `UnprovableHere`: this run learned
/// nothing about the backend either way, so failing would be demanding hardware
/// nobody has. It is named in the report all the same, because a coverage gap
/// that reads as a clean pass is how this mechanism used to rot — the rule
/// waived *every* refusal on a device reporting the flag clear, including
/// refusals the backend made on its own account, and so retired their rows for
/// them. Eight of `crcbl-mtl`'s nine rows were that shape.
///
/// The whole matrix is printed either way, so a CI log carries the report rather
/// than only the verdict.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn the_parity_report_matches_the_reviewed_divergence_list() {
    use crcbl::hal::{
        Capability,
        ParityVerdict,
        divergence,
        parity_verdict,
    };

    let headless = Headless::open_with_every_optional_feature();
    let backend = headless.device.backend();
    let features = headless.device.caps().features;

    let mut unreviewed: Vec<String> = Vec::new();
    let mut stale: Vec<String> = Vec::new();
    let mut unprovable: Vec<String> = Vec::new();
    let mut report = String::new();

    for capability in Capability::ALL {
        let declared = headless.device.supports(*capability);
        let verdict = parity_verdict(*capability, backend, declared, features);
        report.push_str(&format!("\n  {capability:<30} {declared}"));

        match verdict {
            ParityVerdict::Supported => {
                if let Some(entry) = divergence(*capability, backend) {
                    stale.push(format!(
                        "{capability}: DIVERGENCES says {backend} lacks it — {} — and this device \
                         has it. Delete the entry.",
                        entry.why
                    ));
                }
            }
            ParityVerdict::Reviewed(entry) => {
                report.push_str(&format!("  [reviewed: {}]", entry.why));
            }
            // Named, counted and printed — never silently skipped. What the run
            // could not settle is as much of the report as what it could.
            ParityVerdict::UnprovableHere(gate) => {
                report.push_str(&format!(
                    "  [unprovable here: this device withheld {gate:?}]"
                ));
                unprovable.push(format!(
                    "{capability} (this device withheld {gate:?}, so {backend} was never asked)"
                ));
            }
            // **The failure a retired row lands on.** Deliberately says what
            // evidence a retirement takes, because the next person to read this
            // is whoever deleted the row.
            ParityVerdict::Unreviewed => unreviewed.push(format!(
                "{capability}: {backend} refuses it on its own account ({}) and no DIVERGENCES \
                 entry says why. If a row was just deleted, put it back: retiring one takes \
                 {backend} answering Support::Yes here and this suite driving the call — not a \
                 device that happened to withhold {:?}, which proves nothing about the backend \
                 either way.",
                declared.reason().unwrap_or("no reason given"),
                capability.gating_feature()
            )),
            // The one arm a backend could hide a refusal behind, so it is
            // checked against the device rather than believed.
            ParityVerdict::FalseDeviceGate => unreviewed.push(format!(
                "{capability}: {backend} answered Support::NotOnThisDevice ({}) and this device \
                 withheld nothing — the capability is gated on {:?} and the device reports \
                 {:?}. Support::granted is the only honest source of that answer; a hand-written \
                 one is a refusal wearing the device's name.",
                declared.reason().unwrap_or("no reason given"),
                capability.gating_feature(),
                features,
            )),
        }
    }

    eprintln!("crcbl hal seam e2e: capability parity on {backend}:{report}");
    eprintln!(
        "crcbl hal seam e2e: {} of {} capabilities were unprovable on this device:\n  {}",
        unprovable.len(),
        Capability::ALL.len(),
        if unprovable.is_empty() {
            "(none — every capability was either performed or refused by the backend itself)"
                .to_string()
        } else {
            unprovable.join("\n  ")
        }
    );
    assert!(
        unreviewed.is_empty(),
        "{} unreviewed divergence(s) on {backend}:\n  {}",
        unreviewed.len(),
        unreviewed.join("\n  ")
    );
    assert!(
        stale.is_empty(),
        "{} stale DIVERGENCES entr(ies) for {backend}:\n  {}",
        stale.len(),
        stale.join("\n  ")
    );

    // **No vacuity guard here, deliberately.** The obvious one — "not every
    // capability was unprovable" — is a green light wired to nothing: an
    // *ungated* capability can never be `UnprovableHere`, because a backend
    // claiming the device withheld something with no gating feature is
    // `FalseDeviceGate` and fails above. Eleven of the capabilities are ungated,
    // so the count this would compare has a ceiling it cannot reach.
    //
    // What keeps the run honest instead is that both directions above are held
    // for every capability that is not unprovable, and the tally line names the
    // ones that are — so a device that answered for nothing says so in the log
    // rather than passing quietly. `driven > 0` in
    // `every_declared_capability_behaves_the_way_it_was_declared` is the
    // vacuity guard that can actually fail, and it is that test's.
    headless.finish();
}
