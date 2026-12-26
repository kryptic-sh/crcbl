//! The present-wait span: the swapchain wait recorded as a span of its
//! own, checked in a child process with the trace on.

use super::*;

// ---- the present-wait span ---------------------------------------------------

/// Runs `body` in a process of its own, with the trace on.
///
/// **A mutex would not be enough here.** The gate, the per-thread buffers
/// and [`crcbl_core::trace::drain`] are all process-wide and `cargo test`
/// runs this binary's tests as threads, so any other test's frame, running
/// concurrently while the gate is on, would record into the same buffers.
/// A child process is the only isolation that actually holds, and it turns
/// the gate on the way a user does, through `CRCBL_TRACE`. The `crcbl`
/// umbrella's engine tests carry the same helper for its loop's spans.
///
/// `name` is this test's full path. It is checked rather than trusted — see
/// the assertion on the child's report.
fn in_a_traced_process(name: &str, body: impl FnOnce()) {
    if std::env::var(crcbl_core::trace::ENV_VAR).is_ok() {
        assert!(
            crcbl_core::trace::init_from_env(),
            "the child is launched with the trace on"
        );
        drop(crcbl_core::trace::drain());
        body();
        return;
    }

    let output =
        crcbl_spawn::command(std::env::current_exe().expect("a test binary knows its own path"))
            .args(["--exact", name])
            .env(crcbl_core::trace::ENV_VAR, "1")
            .output()
            .expect("re-running this test binary");
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the traced child failed:\n{report}"
    );
    // `--exact` with a name that matches nothing exits zero, so without this
    // a rename would leave the whole test passing on nothing at all.
    assert!(
        report.contains("1 passed"),
        "the child ran no test — is {name:?} still this test's path?\n{report}"
    );
}

/// A record reduced to what these assertions are written against.
fn span_shapes(
    snapshot: &crcbl_core::trace::Snapshot,
) -> Vec<(&'static str, crcbl_core::trace::RecordKind, u16)> {
    snapshot
        .threads
        .iter()
        .flat_map(|thread| &thread.records)
        .map(|record| (record.name, record.kind, record.depth))
        .collect()
}

/// **The swapchain wait is a span of its own**, so the CPU frame time can
/// have it taken back out. It is what a vsynced frame spends most of itself
/// in, and counting it as CPU work is how a row answers "CPU-bound" to every
/// frame on every machine.
#[test]
fn the_swapchain_wait_is_recorded_as_a_span_of_its_own() {
    in_a_traced_process(
        "present::tests::traced::the_swapchain_wait_is_recorded_as_a_span_of_its_own",
        || {
            use crcbl_core::trace::RecordKind::{SpanBegin, SpanEnd};

            let (_shell, _window, _recorder, mut gpu) =
                null_context("present-wait span test", Pacing::Vsync);
            // Two frames: the first has nothing submitted to wait on, the
            // second does, and both go through the acquire. The second's
            // submit also retires the first — the loop keeps one frame in
            // flight — and that wait is a span too: three in all.
            null_frame(&mut gpu).expect("the null backend presents");
            null_frame(&mut gpu).expect("the null backend presents");

            let snapshot = crcbl_core::trace::drain();
            assert_eq!(
                span_shapes(&snapshot),
                vec![
                    (PRESENT_WAIT_SPAN, SpanBegin, 0),
                    (PRESENT_WAIT_SPAN, SpanEnd, 0),
                    (PRESENT_WAIT_SPAN, SpanBegin, 0),
                    (PRESENT_WAIT_SPAN, SpanEnd, 0),
                    (PRESENT_WAIT_SPAN, SpanBegin, 0),
                    (PRESENT_WAIT_SPAN, SpanEnd, 0),
                ],
                "a hand-written loop opens no frame span, so these sit at depth zero",
            );
            gpu.destroy().expect("the null backend releases everything");
        },
    );
}

#[test]
fn command_retirement_waits_are_excluded_from_cpu_work() {
    in_a_traced_process(
        "present::tests::traced::command_retirement_waits_are_excluded_from_cpu_work",
        || {
            use crcbl_core::trace::RecordKind::{SpanBegin, SpanEnd};
            let (_shell, _window, _recorder, mut gpu) =
                null_context("retirement wait spans", Pacing::Vsync);
            null_frame(&mut gpu).expect("first frame");
            null_frame(&mut gpu).expect("second frame");
            // The loop keeps one submission in flight, so a second
            // outstanding one is queued by hand: two waits are what this
            // test needs to tell one span per wait from one per call.
            let extra = gpu
                .device()
                .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
                    label: Some("retirement wait spans"),
                    queue: gpu.queue(),
                })
                .finish()
                .expect("an empty command buffer");
            let submitted = gpu.submitted;
            gpu.in_flight.push_back((submitted, extra));
            assert_eq!(gpu.in_flight.len(), 2, "two submissions to retire");
            drop(crcbl_core::trace::drain());
            gpu.retire_to(0).expect("retire both submissions");
            assert_eq!(
                span_shapes(&crcbl_core::trace::drain()),
                vec![
                    (PRESENT_WAIT_SPAN, SpanBegin, 0),
                    (PRESENT_WAIT_SPAN, SpanEnd, 0),
                    (PRESENT_WAIT_SPAN, SpanBegin, 0),
                    (PRESENT_WAIT_SPAN, SpanEnd, 0),
                ],
                "each blocking wait needs its own CPU-idle exclusion"
            );
            gpu.destroy().expect("release resources");
        },
    );
}
