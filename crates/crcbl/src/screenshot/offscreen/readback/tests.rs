//! An offscreen readback that fails part way leaves nothing of itself alive.

use super::*;

use crate::hal::null::{
    Event,
    NullInstance,
    ObjectKind,
    Recorder,
};

/// A setup on `recorder`'s null device, one frame in, so the transient pool
/// already holds what a frame needs.
fn warm_setup(recorder: &Recorder) -> OffscreenSetup {
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let mut setup = OffscreenSetup::open_on(
        Box::new(instance),
        16,
        16,
        Scene::Sprite,
        OffscreenSetup::OPTIONAL_FEATURES,
    )
    .expect("the null backend opens an offscreen setup");
    setup.draw_and_readback().expect("the warm-up frame");
    setup
}

/// The live buffers, command buffers and readbacks.
fn in_hand(recorder: &Recorder) -> [usize; 3] {
    [
        ObjectKind::Buffer,
        ObjectKind::CommandBuffer,
        ObjectKind::Readback,
    ]
    .map(|kind| recorder.live_objects(kind))
}

/// Asserts that the device idled after the submit and before the copy's
/// command buffer and staging buffer were destroyed. The null backend removes
/// an object whether or not it is in use, so only the order can show it.
fn assert_idled_before_destroying(events: &[Event], what: &str) {
    let submitted = events
        .iter()
        .position(|event| matches!(event, Event::Submitted { .. }))
        .unwrap_or_else(|| panic!("{what}: nothing was submitted"));
    let after = &events[submitted..];
    let idled = after
        .iter()
        .position(|event| matches!(event, Event::WaitedIdle));
    for kind in [ObjectKind::CommandBuffer, ObjectKind::Buffer] {
        let destroyed = after
            .iter()
            .position(|event| matches!(event, Event::Destroyed { kind: gone } if *gone == kind));
        assert!(
            matches!((idled, destroyed), (Some(idled), Some(destroyed)) if idled < destroyed),
            "{what}: {kind:?} destroyed at {destroyed:?}, the device idled at {idled:?}"
        );
    }
}

#[test]
fn a_frame_that_cannot_be_read_back_leaves_no_copy_behind() {
    type Inject = fn(&Recorder);
    // Whether the copy is submitted by the time the case fails.
    let cases: [(&str, bool, Inject); 3] = [
        ("the staging buffer", false, |recorder| {
            recorder.fail_create_after(0);
        }),
        ("the submit", false, Recorder::fail_next_submit),
        ("the readback request", true, |recorder| {
            recorder.fail_create_after(1);
        }),
    ];
    let mut left = Vec::new();
    for (what, submitted, inject) in cases {
        let recorder = Recorder::new();
        let mut setup = warm_setup(&recorder);
        let before = in_hand(&recorder);
        recorder.clear();
        inject(&recorder);
        assert!(setup.begin_readback().is_err(), "{what} fails the frame");
        if submitted {
            assert_idled_before_destroying(&recorder.events(), what);
        }
        let after = in_hand(&recorder);
        if after != before {
            left.push((what, before, after));
        }
        setup.finish().expect("the null device reaches idle");
    }
    assert!(left.is_empty(), "left alive: {left:?}");
}

#[test]
fn a_failed_poll_leaves_no_copy_behind() {
    let recorder = Recorder::new();
    let mut setup = warm_setup(&recorder);
    let before = in_hand(&recorder);
    recorder.clear();
    let mut pending = setup.begin_readback().expect("the frame is submitted");
    // The poll is refused for a destination of the wrong length.
    pending.staged.pop();
    pending.poll().expect_err("the poll fails");
    assert_idled_before_destroying(&recorder.events(), "the poll");
    assert_eq!(in_hand(&recorder), before);
    setup.finish().expect("the null device reaches idle");
}
