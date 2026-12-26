//! The present-feedback start-up lines: the two pacing stories reported
//! once at device creation.

use super::*;

// ---- start-up lines ----------------------------------------------------------

/// The two halves of the present-feedback line [`Presenter::finish`] logs,
/// exactly as it writes them.
const FEEDBACK_LINE: &str = "hal: pacing on presents";

const NO_FEEDBACK_LINE: &str = "hal: no present feedback";

/// **Start-up says which of the two pacing stories this run gets.**
///
/// A richer `wait_until_presented` return — one distinguishing "waited" from
/// "this device cannot observe presents" — was declined *because*
/// `caps().features` answers it once here, which is what lets `acquire` call
/// the wait with no branch on which backend is underneath. Delete this line and
/// the argument for that decision has no evidence left.
///
/// No `NullInstance` preset advertises [`Features::PRESENT_FEEDBACK`] —
/// there is no display under that backend, so `wait_until_presented` returns
/// at once and the preset is honest about it — so the adapter is built by
/// hand. Nothing here waits on a present: the line reads the device's caps
/// and that is the whole of what this exercises.
#[test]
fn a_device_that_can_observe_presents_says_so() {
    use crcbl_hal::null::NullInstance;
    use crcbl_hal::{DeviceCaps, Limits};

    let logs = crcbl_core::log::capture();
    let (_shell, mut gpu) = open_null_context(
        NullInstance::new(DeviceCaps {
            features: Features::PRESENT_FEEDBACK,
            limits: Limits::minimum(),
        }),
        Features::PRESENT_FEEDBACK,
        Pacing::Off,
    );

    let records = logs.records();
    let said: Vec<_> = records
        .iter()
        .filter(|record| record.message.starts_with(FEEDBACK_LINE))
        .collect();
    assert_eq!(said.len(), 1, "once, at start-up: {records:?}");
    assert_eq!(said[0].level, log::Level::Info);
    assert_eq!(
        said[0].message,
        format!("hal: pacing on presents, {FRAMES_IN_FLIGHT} frames deep"),
        "the line names the depth the loop actually runs at",
    );
    assert!(
        !records
            .iter()
            .any(|record| record.message.starts_with(NO_FEEDBACK_LINE)),
        "the other story is not this run's: {records:?}"
    );

    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}

/// The other state, and the one every device in this repo is actually in:
/// the presenter asked for present feedback and the device did not have it,
/// so the frame limiter is all that paces the loop.
#[test]
fn a_device_that_cannot_observe_presents_says_that_instead() {
    use crcbl_hal::null::NullInstance;

    let logs = crcbl_core::log::capture();
    let (_shell, mut gpu) = open_null_context(
        NullInstance::gpu_driven(),
        // The presenter's default set, which asks for `PRESENT_FEEDBACK`; this
        // preset does not have it.
        PresenterDesc::default().optional_features,
        Pacing::Off,
    );

    let records = logs.records();
    let said: Vec<_> = records
        .iter()
        .filter(|record| record.message.starts_with(NO_FEEDBACK_LINE))
        .collect();
    assert_eq!(said.len(), 1, "once, at start-up: {records:?}");
    assert_eq!(said[0].level, log::Level::Debug);
    assert_eq!(
        said[0].message,
        "hal: no present feedback; the frame limiter is the only pacing",
    );
    assert!(
        !records
            .iter()
            .any(|record| record.message.starts_with(FEEDBACK_LINE)),
        "a line logged on both paths would report every device as pacing on \
         presents: {records:?}"
    );

    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}
