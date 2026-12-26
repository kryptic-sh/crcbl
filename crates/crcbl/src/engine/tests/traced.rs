//! Trace spans, counters and the budget rows.

use super::*;

// -- the frame's spans ---------------------------------------------------

/// Runs `body` in a process of its own, with the trace on.
///
/// **A mutex would not be enough here.** The gate, the per-thread buffers
/// and [`crcbl_core::trace::drain`] are all process-wide, `cargo test` runs
/// this binary's tests as threads, and [`Loop::frame`] now drains — so any
/// other test's frame, running concurrently while the gate is on, would take
/// this one's records with it. Serialising the tests that *turn the gate on*
/// does not fix that: the thief is a test that never asked about the trace at
/// all. A child process is the only isolation that actually holds, and it
/// turns the gate on the way a user does, through `CRCBL_TRACE`.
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

    let output = crate::spawn_guard::output(
        crcbl_spawn::command(std::env::current_exe().expect("a test binary knows its own path"))
            .args(["--exact", name])
            .env(crcbl_core::trace::ENV_VAR, "1"),
    )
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

/// **The frame's phases, by name and by depth.**
///
/// Against [`Loop::frame_body`] rather than [`Loop::frame`], because `frame`
/// drains what it recorded — which is the next test. The tree here is the one
/// `crate::perf`'s module docs draw, minus `present-wait`, which belongs to
/// [`GpuContext`] and has a test of its own: [`FakeGpu`] presents without a
/// swapchain to wait on.
#[test]
fn a_traced_frame_records_the_loops_phases_in_order_and_at_their_depths() {
    in_a_traced_process(
        "engine::tests::traced::a_traced_frame_records_the_loops_phases_in_order_and_at_their_depths",
        || {
            use crcbl_core::trace::RecordKind::{SpanBegin, SpanEnd};

            let mut engine = hosted(None);
            assert_eq!(
                engine.frame_body().expect("the fake never fails"),
                Flow::Continue
            );

            let snapshot = crcbl_core::trace::drain();
            assert_eq!(snapshot.dropped(), 0, "{}", snapshot.report());
            // Spans only. The frame also samples its counters, whose values
            // are the GPU bundle's rather than the loop's — where they sit
            // and what they hold is
            // `a_traced_frame_samples_the_counters_it_has_and_omits_the_ones_it_does_not`.
            let spans: Vec<_> = span_shapes(&snapshot)
                .into_iter()
                .filter(|(_, kind, _)| !matches!(kind, crcbl_core::trace::RecordKind::Counter(_)))
                .collect();
            assert_eq!(
                spans,
                vec![
                    (crate::perf::FRAME_SPAN, SpanBegin, 0),
                    (crate::perf::INPUT_SPAN, SpanBegin, 1),
                    (crate::perf::INPUT_SPAN, SpanEnd, 1),
                    (crate::perf::PACE_SPAN, SpanBegin, 1),
                    (crate::perf::PACE_SPAN, SpanEnd, 1),
                    (crate::perf::TICK_SPAN, SpanBegin, 1),
                    (crate::perf::TICK_SPAN, SpanEnd, 1),
                    (crate::perf::DRAW_SPAN, SpanBegin, 1),
                    (crate::perf::DRAW_SPAN, SpanEnd, 1),
                    (crate::perf::PRESENT_SPAN, SpanBegin, 1),
                    (crate::perf::PRESENT_SPAN, SpanEnd, 1),
                    (crate::perf::FRAME_SPAN, SpanEnd, 0),
                ],
            );
        },
    );
}

/// **Nothing is open across the frame's drain.**
///
/// The failure this catches is a drain taken *inside* the frame span: the
/// span would be split, every snapshot would hold one frame's end and the
/// next one's begin, and `frame_cpu_time` would never find a whole frame. The
/// observable is a second drain finding anything at all — a stray `frame` end
/// is exactly what a split leaves behind.
#[test]
fn the_frames_drain_leaves_nothing_open_across_it() {
    in_a_traced_process(
        "engine::tests::traced::the_frames_drain_leaves_nothing_open_across_it",
        || {
            let mut engine = hosted(None);
            for _ in 0..3 {
                engine.frame().expect("the fake never fails");
            }
            let leftover = crcbl_core::trace::drain();
            assert!(
                leftover.is_empty(),
                "the frame left records behind: {}\n{:?}",
                leftover.report(),
                span_shapes(&leftover),
            );
        },
    );
}

/// **A traced run fills the budget row's CPU window**, which is the whole
/// chain: the span opens, the drain finds it, `frame_cpu_time` reads it and
/// the row takes it.
#[test]
fn a_traced_run_fills_the_budget_rows_cpu_window() {
    in_a_traced_process(
        "engine::tests::traced::a_traced_run_fills_the_budget_rows_cpu_window",
        || {
            let mut engine = hosted(None);
            assert!(
                !engine.debug.budget.has_samples(),
                "nothing before the first frame"
            );
            for _ in 0..crcbl_ui::MIN_PERCENTILE_SAMPLES {
                engine.frame().expect("the fake never fails");
            }
            let (p50, p95) = engine
                .debug
                .budget
                .cpu()
                .expect("a window this full reports percentiles");
            assert!(p50 > Duration::ZERO, "a frame that cost no CPU time at all");
            assert!(p95 >= p50, "p95 {p95:?} is under p50 {p50:?}");
            // No GPU timers on the fake, so the question stays open rather
            // than being answered from one side.
            assert_eq!(engine.debug.budget.bound(), crcbl_ui::Bound::Unknown);
        },
    );
}

/// The other side of the gate: with the trace off, the row has no CPU half
/// and the panel therefore has no budget section.
#[test]
fn an_untraced_run_records_no_cpu_samples_and_shows_no_budget_section() {
    let mut engine = hosted(None);
    assert!(!crcbl_core::trace::is_enabled(), "the gate starts off");
    for _ in 0..4 {
        engine.frame().expect("the fake never fails");
    }
    assert!(engine.debug.budget.cpu().is_none());
    assert!(!engine.debug.budget.has_samples());

    engine.debug.set_visible(true);
    engine.debug.begin_frame();
    assert!(
        engine
            .debug
            .panel
            .sections()
            .iter()
            .all(|section| section.title() != "budget"),
        "a run with neither half has no budget row to show"
    );
}

/// One row of one panel section, by title and label.
///
/// Both, deliberately: `DebugModule` labels share one namespace and nothing
/// detects a collision, so a search of the whole panel for a label can read
/// another module's row and pass.
fn panel_row(
    engine: &Loop<crcbl_shell::HeadlessShell, FakeGame>,
    title: &str,
    label: &str,
) -> String {
    let section = engine
        .debug
        .panel
        .sections()
        .iter()
        .find(|section| section.title() == title)
        .unwrap_or_else(|| panic!("no {title:?} section on the panel"));
    section
        .rows()
        .iter()
        .find(|row| row.label == label)
        .unwrap_or_else(|| panic!("no {label:?} row in {:?}", section.rows()))
        .value
        .clone()
}

/// **The frame's counters move with what the frame drew, and the panel shows
/// them one frame later.**
///
/// Two scenes with known answers: a frame with the panel hidden draws the
/// game's one HUD rect and nothing else, and a frame with the panel up draws
/// that plus the overlay's own geometry. A counter wired to a constant, or to
/// the frame number, agrees with neither.
///
/// The last third is the **lag**, asserted rather than left to the docs: the
/// panel is gathered before [`GameGpu::frame`] records anything, so the row a
/// frame shows is the previous frame's — every row of it, which is why no row
/// here is live beside a latent one.
#[test]
fn the_counters_row_moves_with_the_frame_and_trails_it_by_one() {
    let mut engine = hosted(None);

    engine.frame().expect("the fake never fails");
    let bare = engine.gpu.counters();
    assert_eq!(bare.draws, 1, "one draw for the whole list");
    assert!(bare.instances > 0, "the frame drew the game's own geometry");
    assert_eq!(bare.drawn, Some(bare.instances));
    assert_eq!(bare.triangles, Some(bare.instances * 2));

    engine.debug.set_visible(true);
    engine.frame().expect("the fake never fails");
    let with_panel = engine.gpu.counters();
    assert!(
        with_panel.instances > bare.instances,
        "the overlay's own geometry must move the counter: {with_panel:?} against {bare:?}",
    );
    assert_eq!(with_panel.drawn, Some(with_panel.instances));
    assert_eq!(with_panel.triangles, Some(with_panel.instances * 2));

    // The next frame's panel is the one that shows it.
    engine.frame().expect("the fake never fails");
    assert_eq!(
        panel_row(&engine, "counters", "instances submitted"),
        with_panel.instances.to_string(),
        "the row shows the frame before it, which is the whole section's lag",
    );
    assert_eq!(panel_row(&engine, "counters", "draws recorded"), "1");
    assert_eq!(
        panel_row(&engine, "counters", "instances drawn"),
        with_panel.instances.to_string(),
    );
}

/// **A traced frame carries its counters beside its spans**, and an unknown
/// counter is left out of the trace rather than sampled as a zero.
///
/// The zero is the failure this is written against: a `None` sampled as `0`
/// is indistinguishable in a trace from a frame that genuinely drew nothing,
/// which is topic 40's "counters that lie by omission" in
/// the one place a consumer would never think to check.
#[test]
fn a_traced_frame_samples_the_counters_it_has_and_omits_the_ones_it_does_not() {
    in_a_traced_process(
        "engine::tests::traced::a_traced_frame_samples_the_counters_it_has_and_omits_the_ones_it_does_not",
        || {
            use crcbl_core::trace::RecordKind::Counter;

            let mut engine = hosted(None);
            engine.frame_body().expect("the fake never fails");
            let counters = engine.gpu.counters();
            let sampled: Vec<(&'static str, crcbl_core::trace::RecordKind, u16)> =
                span_shapes(&crcbl_core::trace::drain())
                    .into_iter()
                    .filter(|(_, kind, _)| matches!(kind, Counter(_)))
                    .collect();
            assert_eq!(
                sampled,
                vec![
                    (crate::perf::DRAWS_COUNTER, Counter(counters.draws), 1),
                    (
                        crate::perf::INSTANCES_COUNTER,
                        Counter(counters.instances),
                        1
                    ),
                    (
                        crate::perf::DRAWN_COUNTER,
                        Counter(counters.drawn.expect("nothing here draws indirectly")),
                        1
                    ),
                    (
                        crate::perf::TRIANGLES_COUNTER,
                        Counter(counters.triangles.expect("nor is the index count hidden")),
                        1
                    ),
                    (
                        crate::perf::CLUSTERS_COUNTER,
                        Counter(counters.clusters.expect("nor is a cluster count in flight")),
                        1
                    ),
                ],
                "the frame's counters, inside the frame span, with their values",
            );

            // And the half a GPU-driven frame cannot answer: sampled as
            // nothing at all, not as zero.
            crate::perf::sample_counters(crcbl_render::FrameCounters {
                draws: 9,
                instances: 7,
                drawn: None,
                triangles: None,
                clusters: None,
                cull_frame: None,
            });
            assert_eq!(
                span_shapes(&crcbl_core::trace::drain()),
                vec![
                    (crate::perf::DRAWS_COUNTER, Counter(9), 0),
                    (crate::perf::INSTANCES_COUNTER, Counter(7), 0),
                ],
                "an unknown counter must leave no record, not a zero one",
            );

            // And the frame stamp is sampled with them where there is one,
            // so a consumer can see that `instances-drawn` is about frame 37
            // rather than about the span it arrived in.
            crate::perf::sample_counters(crcbl_render::FrameCounters {
                draws: 9,
                instances: 7,
                drawn: Some(4),
                triangles: None,
                clusters: Some(2),
                cull_frame: Some(37),
            });
            assert_eq!(
                span_shapes(&crcbl_core::trace::drain()),
                vec![
                    (crate::perf::DRAWS_COUNTER, Counter(9), 0),
                    (crate::perf::INSTANCES_COUNTER, Counter(7), 0),
                    (crate::perf::DRAWN_COUNTER, Counter(4), 0),
                    (crate::perf::CLUSTERS_COUNTER, Counter(2), 0),
                    (crate::perf::CULL_FRAME_COUNTER, Counter(37), 0),
                ],
                "a latent counter must carry the frame it is about",
            );
        },
    );
}

/// **The GPU half goes in by frame number**, so the timers' latency does not
/// fill the window with copies of one report.
///
/// No trace here: the two halves are fed independently, and this is the one
/// that needs no gate.
#[test]
fn the_budget_rows_gpu_window_follows_the_timers_frame_number() {
    let timings = |frame: u64, nanos: u64| crcbl_render::FrameTimings {
        elapsed_nanos: Some(nanos),
        frame,
        passes: vec![crcbl_render::PassTiming {
            label: "forward".to_string(),
            begin_nanos: 0,
            gpu_nanos: nanos,
            statistics: None,
        }],
    };

    let mut engine = hosted(None);
    engine.gpu.timings = Some(timings(1, 2_000_000));
    engine.frame().expect("the fake never fails");
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.debug.budget.gpu_frame(),
        Some(1),
        "the same latent report twice is still one frame"
    );

    engine.gpu.timings = Some(timings(2, 3_000_000));
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.debug.budget.gpu_frame(), Some(2));

    // And an empty report — a device with timers whose ring has not come
    // round — is not a frame that cost nothing.
    let mut pending = hosted(None);
    pending.gpu.timings = Some(crcbl_render::FrameTimings::default());
    pending.frame().expect("the fake never fails");
    assert_eq!(pending.debug.budget.gpu_frame(), None);
    assert!(!pending.debug.budget.has_samples());
    assert!(pending.passes.is_empty(), "an empty report is not a frame");
}

#[test]
fn the_gpu_budget_uses_elapsed_time_instead_of_overlapping_pass_sums() {
    let mut engine = hosted(None);
    for frame in 0..crcbl_core::stats::MIN_PERCENTILE_SAMPLES {
        engine.gpu.timings = Some(crcbl_render::FrameTimings {
            frame: frame as u64,
            elapsed_nanos: Some(2_000_000),
            passes: vec![
                crcbl_render::PassTiming {
                    label: "a".into(),
                    begin_nanos: 0,
                    gpu_nanos: 2_000_000,
                    statistics: None,
                },
                crcbl_render::PassTiming {
                    label: "b".into(),
                    begin_nanos: 0,
                    gpu_nanos: 2_000_000,
                    statistics: None,
                },
            ],
        });
        engine.frame().expect("frame");
    }
    assert_eq!(
        engine.debug.budget.gpu(),
        Some((Duration::from_millis(2), Duration::from_millis(2)))
    );
    let previous = engine.debug.budget.gpu_frame();
    engine.gpu.timings.as_mut().expect("timings").elapsed_nanos = None;
    engine.gpu.timings.as_mut().expect("timings").frame += 1;
    engine.frame().expect("frame without valid timestamps");
    assert_eq!(engine.debug.budget.gpu_frame(), previous);
}

/// **The per-pass windows follow the same frame number as the budget row.**
///
/// `PassStats` has its own guard against the timers' latency and its own
/// tests for it; what this pins is that the engine feeds it from
/// `record_frame_cost` at all, and feeds it the same reports the budget row
/// gets. Without this the accumulator `finish` reports from would stay empty
/// on every real run and nobody would see a difference — the log line would
/// simply not be printed.
#[test]
fn the_per_pass_windows_are_fed_the_frames_the_budget_row_is_fed() {
    let timings = |frame: u64, nanos: u64| crcbl_render::FrameTimings {
        elapsed_nanos: Some(nanos),
        frame,
        passes: vec![crcbl_render::PassTiming {
            label: "forward".to_string(),
            begin_nanos: 0,
            gpu_nanos: nanos,
            statistics: None,
        }],
    };

    let mut engine = hosted(None);
    engine.gpu.timings = Some(timings(1, 2_000_000));
    engine.frame().expect("the fake never fails");
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.passes.frames(), 1, "one latent report is one frame");
    assert_eq!(engine.passes.labels().collect::<Vec<_>>(), ["forward"]);

    engine.gpu.timings = Some(timings(2, 3_000_000));
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.passes.frames(), 2);
}
