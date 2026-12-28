//! Timeline semaphore submission, CPU wait, CPU signal, and wait-before-signal
//! exercises.

use crcbl::hal::{
    Features,
    HalError,
    SubmitInfo,
};

use super::harness::{
    Exercise,
    Headless,
};

// --- the timeline ----------------------------------------------------------

/// How long the timeline test waits before calling the signal lost.
///
/// Nanoseconds, because that is [`Device::wait_semaphores`]'s unit.
const SEMAPHORE_DEADLINE_NS: u64 = 20_000_000_000;

/// A timeline semaphore signalled by a submission, seen by the CPU, and refusing
/// to go backwards.
///
/// Migrated from `crcbl-wgpu`'s `wgpu_e2e.rs` and `crcbl-mtl`'s `device.rs`,
/// which carried the same sequence with the same initial and signalled values.
/// Both arms are here rather than a skip, because a backend that hands out a
/// timeline it cannot drive and a backend that says so are the two answers this
/// has to tell apart — `crcbl-dx12` is the one that says so today, and until
/// this existed that refusal was asserted only inside D3D12's own crate.
///
/// # Two halves the copies disagreed on, and so are not here
///
/// **A wait nothing will satisfy.** wgpu answers `Err(Unsupported)` and Metal
/// answers `Ok(false)`. The seam is explicit that `Ok(false)` is the contract —
/// [`Device::wait_semaphores`] calls a timeout "a normal outcome for a
/// frame-pacing poll, not an error" — so wgpu is the one that is wrong, and
/// asserting it here would go red on wgpu for a wgpu bug rather than a seam one.
///
/// **Signalling a value the timeline already holds.** wgpu and Metal both refuse
/// it with [`HalError::InvalidDescriptor`]; `crcbl-vk` accepts the submission and
/// passes it to the driver, where the validation layer reports
/// `VUID-VkSubmitInfo2-semaphore-03882`. A monotonicity violation deadlocks
/// everything waiting past that value, so this is worth holding every backend
/// to — but it needs `crcbl-vk` to check it first.
///
/// Both stay in the backends' own suites until those are settled. They are
/// recorded here rather than dropped silently, because a behaviour that quietly
/// left a shared suite is a behaviour nobody will notice is missing.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_timeline_semaphore_signals_from_a_submission_and_the_cpu_sees_it() {
    let headless = Headless::open();
    let has_timeline = headless
        .device
        .caps()
        .features
        .contains(Features::TIMELINE_SEMAPHORE);

    for claim in [TimelineClaim::Counter, TimelineClaim::CpuWait] {
        match exercise_timeline(&headless, claim) {
            Exercise::Worked => assert!(
                has_timeline,
                "{claim:?}: this device reports no TIMELINE_SEMAPHORE and the timeline ran \
                 anyway, so either the feature report or the refusal is wrong"
            ),
            Exercise::Refused(error) => {
                assert!(
                    !has_timeline,
                    "{claim:?}: this device reports TIMELINE_SEMAPHORE and then refused it — \
                     {error}"
                );
                assert!(
                    matches!(error, HalError::Unsupported { .. }),
                    "{claim:?}: a backend without timelines refuses by name, so a caller can \
                     branch on it rather than discovering a semaphore that never signals: {error}"
                );
            }
            outcome => panic!(
                "{claim:?}: the timeline was driven as {outcome:?} on a device that reports \
                 TIMELINE_SEMAPHORE = {has_timeline}"
            ),
        }
    }

    headless.finish();
}

/// Which half of the timeline [`exercise_timeline`] reports on.
///
/// The two are separate [`crcbl::hal::Capability`] variants because a backend
/// can hand out a counter a submission signals while having no host-side wait to
/// offer, so one exercise cannot answer for both — the *sequence* is shared, the
/// verdict is not.
#[derive(Clone, Copy, Debug)]
pub(super) enum TimelineClaim {
    /// [`Capability::TimelineSemaphore`]: the counter a submission advances and
    /// [`Device::semaphore_value`] reports.
    Counter,
    /// [`Capability::CpuTimelineWait`]: [`Device::wait_semaphores`] blocking on
    /// the CPU until that counter arrives.
    CpuWait,
}

/// Drives one `claim` about a timeline semaphore and reports what happened.
///
/// Owns the sequence
/// [`a_timeline_semaphore_signals_from_a_submission_and_the_cpu_sees_it`] used
/// to spell inline, so the capability table and that test assert the same thing
/// rather than two copies of it: create with a non-zero initial value, signal a
/// higher one from a submission, and observe it.
///
/// # What each outcome means
///
/// * [`Exercise::Refused`] — `create_semaphore` would not hand out a timeline,
///   which is what `crcbl-dx12` does and what any device without
///   [`Features::TIMELINE_SEMAPHORE`] must do. Both claims refuse there for the
///   same reason: there is no counter to read and none to wait on.
/// * [`Exercise::SilentlyIgnored`] — a handle came back and the value never
///   arrived. [`Capability::TimelineSemaphore`]'s own documentation names this
///   as the failure it exists to catch ("a backend that hands out a handle whose
///   value never moves has not got this, whatever its return codes say"), and
///   the wait's equivalent is `Ok(false)`: the seam calls a timeout a normal
///   outcome, so it is not an error, but a wait that timed out on a value
///   already submitted observed nothing.
/// * [`Exercise::Worked`] — the counter moved to what the submission signalled.
pub(super) fn exercise_timeline(headless: &Headless, claim: TimelineClaim) -> Exercise {
    /// What the semaphore is created holding. Non-zero, so a backend that
    /// ignored `initial_value` and started at zero is visible immediately.
    const INITIAL: u64 = 5;
    /// What the submission signals. Above [`INITIAL`], because a timeline only
    /// moves forwards.
    const SIGNALLED: u64 = 9;

    let device = headless.device.as_ref();
    let timeline = match device.create_semaphore(&crcbl::hal::SemaphoreDesc {
        label: Some("crcbl hal seam e2e timeline"),
        kind: crcbl::hal::SemaphoreKind::Timeline {
            initial_value: INITIAL,
        },
    }) {
        Ok(timeline) => timeline,
        Err(error) => return Exercise::Refused(error),
    };
    assert_eq!(
        device
            .semaphore_value(timeline)
            .expect("a timeline has one"),
        INITIAL,
        "the semaphore did not start at the value it was created with"
    );

    // Signal-only, with no command buffers: the claim is about the *timeline*,
    // and work in the submission would only add a way for this to fail for a
    // reason that is not the one under test.
    device
        .submit(
            headless.queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[crcbl::hal::SemaphoreSignal {
                    semaphore: timeline,
                    value: SIGNALLED,
                }],
            },
        )
        .expect("a signal-only submission");

    let outcome = match claim {
        TimelineClaim::CpuWait => match device.wait_semaphores(
            &[crcbl::hal::SemaphoreWait {
                semaphore: timeline,
                value: SIGNALLED,
            }],
            SEMAPHORE_DEADLINE_NS,
        ) {
            Ok(true) => Exercise::Worked,
            Ok(false) => Exercise::SilentlyIgnored,
            Err(error) => Exercise::Refused(error),
        },
        // `wait_idle` rather than the wait above, so the counter is read on its
        // own: a backend whose CPU wait is the thing that is missing must still
        // fail this claim only if the *value* did not move.
        TimelineClaim::Counter => {
            device.wait_idle().expect("idle");
            match device.semaphore_value(timeline) {
                Ok(SIGNALLED) => Exercise::Worked,
                Ok(INITIAL) => Exercise::SilentlyIgnored,
                Ok(value) => panic!(
                    "the submission signalled {SIGNALLED} and the timeline reads {value}, which \
                     is neither that nor the {INITIAL} it was created with — the counter moved \
                     and moved to the wrong place"
                ),
                Err(error) => Exercise::Refused(error),
            }
        }
    };

    device.destroy_semaphore(timeline);
    outcome
}

/// Drives [`Device::signal_semaphore`] — the **host** advancing a timeline — and
/// reports what happened.
///
/// Its own sequence rather than a third arm of [`exercise_timeline`], because it
/// submits nothing at all: the claim is that a value the host asks for arrives,
/// and a submission in the way would only add a reason for this to fail that is
/// not the one under test.
///
/// # What each outcome means
///
/// * [`Exercise::Refused`] — either `create_semaphore` would not hand out a
///   timeline, or the backend has no host signal for one. `crcbl-webgpu` is the
///   first case: `create_semaphore` refuses a timeline outright, because WebGPU
///   orders submissions implicitly and `onSubmittedWorkDone` carries no value.
/// * [`Exercise::SilentlyIgnored`] — the call returned `Ok` and the counter did
///   not move, which is the shape this whole mechanism exists to separate from a
///   working call.
/// * [`Exercise::Worked`] — the counter reads what the host signalled. The
///   forwards-only rule is asserted rather than scored, because a backend that
///   moves the counter and accepts a value moving it backwards has the
///   capability and a bug: scoring it as unsupported would say the wrong thing.
pub(super) fn exercise_cpu_timeline_signal(headless: &Headless) -> Exercise {
    /// What the semaphore is created holding, so a backend that ignored
    /// `initial_value` is visible before the signal is ever sent.
    const INITIAL: u64 = 5;
    /// What the host signals. Above [`INITIAL`], because a timeline only moves
    /// forwards.
    const SIGNALLED: u64 = 9;

    let device = headless.device.as_ref();
    let timeline = match device.create_semaphore(&crcbl::hal::SemaphoreDesc {
        label: Some("crcbl hal seam e2e host signal"),
        kind: crcbl::hal::SemaphoreKind::Timeline {
            initial_value: INITIAL,
        },
    }) {
        Ok(timeline) => timeline,
        Err(error) => return Exercise::Refused(error),
    };

    let outcome = match device.signal_semaphore(timeline, SIGNALLED) {
        Err(error) => Exercise::Refused(error),
        Ok(()) => match device.semaphore_value(timeline) {
            Ok(SIGNALLED) => {
                // The rule the seam states for this call, on a backend that has
                // just shown it performs the call at all. Vulkan refuses a
                // value at or below the counter itself; D3D12 and Metal both
                // set one backwards without a word, and then every waiter past
                // the higher value stops waking on a healthy queue.
                for backwards in [0, INITIAL, SIGNALLED] {
                    let refusal = device.signal_semaphore(timeline, backwards);
                    assert!(
                        matches!(refusal, Err(HalError::InvalidDescriptor(_))),
                        "signalling {backwards} onto a timeline already holding {SIGNALLED} must \
                         be refused as InvalidDescriptor — the value is a number the caller can \
                         correct, not a capability the backend lacks: {refusal:?}"
                    );
                }

                // The other half of the same call's contract, and the half
                // nothing on a real backend held to it: a binary semaphore has
                // no value, so signalling one is `Unsupported` — the backend
                // genuinely cannot do it — and not `InvalidDescriptor`, which
                // would send a caller looking for a bad number in a call whose
                // numbers are all fine. `crcbl-hal`'s null backend asserted this
                // and no real one did, so vk could refuse it through the wrong
                // variant with every gate green.
                // A backend that hands out no binary semaphore at all owes
                // nothing here; `Capability::BinarySemaphore` is where that is
                // declared, and this exercise is not it.
                if let Ok(binary) = device.create_semaphore(&crcbl::hal::SemaphoreDesc {
                    label: Some("crcbl hal seam e2e binary signal"),
                    kind: crcbl::hal::SemaphoreKind::Binary,
                }) {
                    let refusal = device.signal_semaphore(binary, 1);
                    // **The same refusal from the other side**, which had no
                    // agnostic assertion at all until this one. A host *wait* on
                    // a binary semaphore has nothing to compare against for the
                    // same reason a host signal has nothing to advance, and
                    // `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` all refuse it in
                    // the same words — while `crcbl-hal`'s null backend answered
                    // `Ok(true)`, so a caller reading the seam's behaviour off
                    // the null device was told a wait no real device accepts had
                    // been satisfied.
                    let waited = device.wait_semaphores(
                        &[crcbl::hal::SemaphoreWait {
                            semaphore: binary,
                            value: 0,
                        }],
                        0,
                    );
                    device.destroy_semaphore(binary);
                    assert!(
                        matches!(refusal, Err(HalError::Unsupported { .. })),
                        "signalling a binary semaphore must be refused as Unsupported — it \
                         carries no value for a host signal to advance, which is a thing the \
                         backend cannot do rather than a number the caller got wrong: {refusal:?}"
                    );
                    assert!(
                        matches!(waited, Err(HalError::Unsupported { .. })),
                        "and waiting on one must be refused the same way, rather than reported \
                         as a wait that was satisfied or as a timeout the caller would retry \
                         forever: {waited:?}"
                    );
                }

                Exercise::Worked
            }
            Ok(INITIAL) => Exercise::SilentlyIgnored,
            Ok(value) => panic!(
                "the host signalled {SIGNALLED} and the timeline reads {value}, which is neither \
                 that nor the {INITIAL} it was created with — the counter moved and moved to the \
                 wrong place"
            ),
            Err(error) => Exercise::Refused(error),
        },
    };

    device.destroy_semaphore(timeline);
    outcome
}

/// Drives a submitted wait on a value **nothing submitted will signal**, and
/// opens it from the host.
///
/// # Why this cannot deadlock the suite
///
/// It used to be unexercised because a wait the backend accepted and could not
/// satisfy stops the queue with nothing in any log, and every later call in the
/// run blocks behind it. [`Device::signal_semaphore`] is what changed that, and
/// the order below is what makes it safe rather than merely likely:
///
/// 1. The host signals the gate **before anything is submitted**, and the
///    counter is read back to prove it moved. A backend with no host signal is
///    [`Exercise::Refused`] here and one whose signal does nothing is
///    [`Exercise::SilentlyIgnored`] — both having submitted nothing.
/// 2. Only then is the wait submitted — for the *next* value, which nothing on
///    the queue will ever produce.
/// 3. The host signals that value, using the call step 1 already proved works.
/// 4. The completion is observed through [`Device::wait_semaphores`] with
///    [`SEMAPHORE_DEADLINE_NS`], never `wait_idle`, so the only unbounded call
///    left in the sequence is `submit` — which no backend here blocks in.
///
/// # What each outcome means
///
/// * [`Exercise::Refused`] — no timeline, no host signal, or the backend refuses
///   the wait itself. `crcbl-webgpu` refuses at the first step: it hands out no
///   timeline at all, so there is nothing to signal and nothing for a
///   queue-side wait to block on.
/// * [`Exercise::SilentlyIgnored`] — the wait was accepted, the gate was opened,
///   and the submission's own signal never arrived inside the deadline.
/// * [`Exercise::Worked`] — the submission ran, which it could only do on the
///   value the host produced.
pub(super) fn exercise_timeline_wait_before_signal(headless: &Headless) -> Exercise {
    /// What the host signals to prove it can, before anything is submitted.
    const OPENED: u64 = 1;
    /// What the submitted wait asks for. Above [`OPENED`], so nothing that has
    /// happened yet satisfies it and no submission ever will.
    const GATE: u64 = 2;

    let device = headless.device.as_ref();
    let timeline = |label| {
        device.create_semaphore(&crcbl::hal::SemaphoreDesc {
            label: Some(label),
            kind: crcbl::hal::SemaphoreKind::Timeline { initial_value: 0 },
        })
    };
    let gate = match timeline("crcbl hal seam e2e gate") {
        Ok(gate) => gate,
        Err(error) => return Exercise::Refused(error),
    };
    let done = match timeline("crcbl hal seam e2e gated completion") {
        Ok(done) => done,
        Err(error) => {
            device.destroy_semaphore(gate);
            return Exercise::Refused(error);
        }
    };

    let outcome = (|| {
        // Step 1: nothing is submitted until the host signal is known to have
        // *moved the counter*, not merely to have returned `Ok`. A signal that
        // answers `Ok` and does nothing is the one failure that would leave the
        // wait below unsatisfiable with a submission already on the queue, and
        // this is where it is caught — before there is a queue to stop.
        if let Err(error) = device.signal_semaphore(gate, OPENED) {
            return Exercise::Refused(error);
        }
        match device.semaphore_value(gate) {
            Ok(OPENED) => {}
            Ok(_) => return Exercise::SilentlyIgnored,
            Err(error) => return Exercise::Refused(error),
        }
        // Step 2: a wait for a value no submission will ever signal, carrying a
        // signal of its own so the completion has something to observe.
        if let Err(error) = device.submit(
            headless.queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[crcbl::hal::SemaphoreWait {
                    semaphore: gate,
                    value: GATE,
                }],
                signals: &[crcbl::hal::SemaphoreSignal {
                    semaphore: done,
                    value: 1,
                }],
            },
        ) {
            return Exercise::Refused(error);
        }
        // Step 3: the same call as step 1, so a failure here is a backend that
        // signals once and not twice rather than one that cannot signal.
        device
            .signal_semaphore(gate, GATE)
            .expect("the host signal worked before the submission and must work after it");
        // Step 4: bounded, so a wait this backend cannot satisfy ends in a
        // verdict rather than in a hung run.
        match device.wait_semaphores(
            &[crcbl::hal::SemaphoreWait {
                semaphore: done,
                value: 1,
            }],
            SEMAPHORE_DEADLINE_NS,
        ) {
            Ok(true) => Exercise::Worked,
            Ok(false) => Exercise::SilentlyIgnored,
            Err(error) => Exercise::Refused(error),
        }
    })();

    device.destroy_semaphore(done);
    device.destroy_semaphore(gate);
    outcome
}
