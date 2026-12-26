//! Query sets, their resolves and their read paths.

use super::*;

// --- queries ---

/// Queries the timestamp tests write: one before the timed work, one after.
const TIMED_QUERIES: u32 = 2;

/// What a resolve destination holds before the resolve, so "never written"
/// stays distinguishable from "these really are the ticks".
const QUERY_POISON: u64 = 0x5A5A_5A5A_5A5A_5A5A;

/// **Both of the seam's read paths report the same two ticks, and the ticks
/// came from a clock.**
///
/// The claim `Capability::TimestampQuery` makes here, driven end to end:
/// `EndQuery` writes a timestamp at each boundary of a compute pass that
/// really dispatches,
/// [`Device::query_results`] reads them through its own resolve and
/// submission, and `resolve_query_set` reads the *same two queries* into a
/// buffer this test maps.
///
/// **The two reads are in different units, and that is the claim.**
/// `query_results` reports nanoseconds — the seam's unit, converted here
/// from `GetTimestampFrequency` — while `resolve_query_set` is a GPU-side
/// copy that writes the device's own ticks and has nothing to convert with.
/// So the second read is held to `query::timestamp_nanos` of the first,
/// which is both halves at once: a path reaching a different heap, range or
/// stride fails it, and so does a `query_results` that forgot to convert.
///
/// The failures it cannot pass through: a pass whose `timestamp_writes`
/// were accepted and dropped reads back two zeros, a counter that is not running reads the
/// same value twice, and a resolve that wrote nothing leaves
/// [`QUERY_POISON`] behind.
///
/// **The resolve goes straight into a readback-heap buffer**, which is the
/// same assumption `Device::query_results` is built on: such a resource is
/// created in `D3D12_RESOURCE_STATE_COPY_DEST` and can never leave it, which
/// is exactly the state `ResolveQueryData` requires of a destination.
/// `wgpu-hal` does the same — a `MAP_READ | QUERY_RESOLVE` buffer there is a
/// readback-heap resource its `copy_query_results` resolves into with no
/// barrier — and `open_device` fails this test on any debug-layer message,
/// so a runtime that disagreed would say so rather than be assumed about.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_timestamps_advance_and_both_read_paths_report_the_same_ticks() {
    let (_instance, device) = open_device();
    assert!(
        device.caps().features.contains(Features::TIMESTAMP_QUERY),
        "every D3D12 device takes a timestamp query heap: {:?}",
        device.caps().features
    );

    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 timestamps"),
            kind: QueryKind::Timestamp,
            count: TIMED_QUERIES,
        })
        .expect("a timestamp query heap");
    // The timed work is the probe's own dispatch, because the seam times a
    // *pass* and nothing else: a copy is only legal outside one, so the
    // 4 MiB copy this used to bracket has no boundary to be measured at.
    // The probe's `run` records the reset beside the descriptor.
    let probe = ComputeProbe::new(&device);
    let values = probe.run(
        &device,
        Some(crcbl_hal::PassTimestampWrites {
            set,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        None,
        |encoder| encoder.dispatch(PROBE_GROUPS, 1, 1),
    );
    assert_probe(
        &values,
        &probe_expected(PROBE_ELEMENTS),
        "the timed pass really dispatched",
    );

    let mut nanos = [0u64; TIMED_QUERIES as usize];
    device
        .query_results(set, 0, &mut nanos)
        .expect("reading the range this set was created with");
    let [start, end] = nanos;
    assert!(
        start != 0 || end != 0,
        "both timestamps read back as zero, which is what a pass whose timestampWrites were \
         accepted and dropped produces"
    );
    assert!(
        end > start,
        "the timestamps bracketing the dispatched compute pass came back as {start} then \
         {end} nanoseconds; a clock that ran cannot report the closing write at or before \
         the opening one"
    );
    // The other half of the pair: the read above is only evidence beside a
    // read that is refused, since `Ok` is what an implementation doing
    // nothing answers to everything.
    let mut past_the_end = [0u64; TIMED_QUERIES as usize + 1];
    let error = device
        .query_results(set, 0, &mut past_the_end)
        .expect_err("one query past the end of the set");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // The second read path, over the same two queries.
    const BYTES: u64 = TIMED_QUERIES as u64 * 8;
    let resolved = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-dx12 timestamp resolve"),
            size: BYTES,
            usage: BufferUsage::QUERY_RESOLVE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a readback buffer");
    let primer: Vec<u8> = core::iter::repeat_n(QUERY_POISON, TIMED_QUERIES as usize)
        .flat_map(u64::to_le_bytes)
        .collect();
    prime(&device, resolved, &primer);
    run(&device, |encoder| {
        encoder.resolve_query_set(set, 0..TIMED_QUERIES, resolved, 0);
    });
    let words: Vec<u64> = read_back(&device, resolved, BYTES as usize)
        .as_chunks::<8>()
        .0
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect();
    assert_ne!(
        words,
        vec![QUERY_POISON; TIMED_QUERIES as usize],
        "resolve_query_set left the destination untouched"
    );
    // The resolve wrote ticks and `query_results` returned nanoseconds, so
    // the comparison runs through the same conversion the read did. Exact,
    // not approximate: both sides are the identical queries, already
    // available, so nothing but the unit separates them.
    let converted: Vec<u64> = words
        .iter()
        .map(|ticks| query::timestamp_nanos(*ticks, device.inner.timestamp_frequency))
        .collect();
    assert_eq!(
        converted.as_slice(),
        nanos.as_slice(),
        "resolve_query_set wrote {words:?} ticks for the same two queries query_results had \
         just read as {nanos:?} nanoseconds, which is {converted:?} once converted at this \
         queue's {} ticks per second; either one path is reaching a different heap, range or \
         stride, or query_results is handing the seam raw ticks",
        device.inner.timestamp_frequency
    );

    device.destroy_buffer(resolved);
    probe.destroy(&device);
    device.destroy_query_set(set);
}

/// **Reading a set whose submission has retired does not wait for work
/// submitted after it.**
///
/// The regression this holds: `query_results` used to record a resolve of
/// its own and wait on the device fence for it, and on this backend's one
/// in-order queue that resolve sat behind everything already submitted. So
/// `PassTimers`, reading the ring slot of a frame that finished frames ago,
/// still drained the frame just submitted on every read, and the CPU and
/// GPU never overlapped — about 2.4 ms a frame in a game that measured it.
///
/// Held by a gate rather than by timing a long workload: the later
/// submission waits on a semaphore nothing has signalled, so the queue
/// cannot pass it until this test says so. A read that queues behind it
/// blocks; a read that waits only for the set's own submission returns.
/// The read runs on a second thread so the old behaviour arrives as a
/// failed assertion rather than a hung test, and the gate is opened before
/// any assertion so that thread always finishes.
///
/// The fence is sampled after the read returned and before the gate
/// opens, and must still be short of the gated submission — otherwise the
/// gate was not holding and a prompt read would prove nothing.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_a_retired_sets_read_does_not_wait_for_later_submissions() {
    /// The value the gate is opened at.
    const GATE: u64 = 1;
    /// How long a read that does not queue behind the gate is given.
    /// Generous against a slow CI machine: the read it bounds maps a
    /// buffer, and the old one blocks until the gate opens, however long.
    const PATIENCE: Duration = Duration::from_secs(5);

    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 retired timestamps"),
            kind: QueryKind::Timestamp,
            count: TIMED_QUERIES,
        })
        .expect("a timestamp query heap");
    // The timed work is a dispatch, because the two writes around an empty
    // pass can land on one tick. `ComputeProbe::run` waits for the queue, so
    // this set's only submission has retired before anything below is queued.
    let probe = ComputeProbe::new(&device);
    probe.run(
        &device,
        Some(crcbl_hal::PassTimestampWrites {
            set,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        None,
        |encoder| encoder.dispatch(PROBE_GROUPS, 1, 1),
    );

    let gate = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("crcbl-dx12 query read gate"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("every D3D12 device creates fences");
    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[SemaphoreWait {
                    semaphore: gate,
                    value: GATE,
                }],
                signals: &[],
            },
        )
        .expect("a wait on an unsignalled value is accepted");
    let gated = device.state().next_fence_value;

    let (sent, received) = std::sync::mpsc::channel();
    let (returned, completed, read) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut nanos = [0u64; TIMED_QUERIES as usize];
            let result = device.query_results(set, 0, &mut nanos);
            sent.send(())
                .expect("the receiver outlives this thread inside the scope");
            result.map(|()| nanos)
        });
        let returned = received.recv_timeout(PATIENCE).is_ok();
        let completed = device
            .inner
            .completed(&device.state())
            .expect("a live device's fence reads no further than it was signalled");
        device
            .signal_semaphore(gate, GATE)
            .expect("the CPU side of the gate");
        (
            returned,
            completed,
            reader.join().expect("the reader thread did not panic"),
        )
    });

    assert!(
        returned,
        "query_results on a set whose only submission had retired was still blocked after \
         {PATIENCE:?}, behind a later submission it never named; the read is waiting for the \
         whole queue rather than for the set"
    );
    assert!(
        completed < gated,
        "the fence reached {completed} (the gated submission is {gated}) before the gate \
         opened, so the gate was not holding and the prompt read proves nothing"
    );
    let [start, end] = read.expect("reading the range this set was created with");
    assert!(
        start != 0 && end > start,
        "the retired frame's timestamps came back as {start} then {end} nanoseconds; the read \
         returned without the values its submission wrote"
    );

    device.wait_idle().expect("the gate is open");
    device.destroy_semaphore(gate);
    probe.destroy(&device);
    device.destroy_query_set(set);
}

/// **Reading a set whose submission is still in flight waits for it, and
/// returns what it wrote.**
///
/// The other half of
/// [`d3d12_a_retired_sets_read_does_not_wait_for_later_submissions`]: a
/// read that stopped waiting altogether would pass that test and hand a
/// profiler whatever the buffer held before — zeros here, a previous
/// frame's values in a ring. The timed submission itself waits on a gate,
/// so the read has to be observed still blocked while the gate is shut and
/// then return the pass's timestamps once it opens. The seam says a read
/// behind an unsignalled wait blocks until it is signalled, which is the
/// behaviour held here.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_an_in_flight_sets_read_waits_for_its_own_submission() {
    /// The value the gate is opened at.
    const GATE: u64 = 1;
    /// How long the read is watched for returning early. Only a false
    /// pass can come of making it shorter: a read that waits correctly
    /// never returns while the gate is shut, however long it is watched.
    const WATCHED: Duration = Duration::from_millis(250);

    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 in-flight timestamps"),
            kind: QueryKind::Timestamp,
            count: TIMED_QUERIES,
        })
        .expect("a timestamp query heap");
    let gate = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("crcbl-dx12 timed pass gate"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("every D3D12 device creates fences");
    let probe = ComputeProbe::new(&device);
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-dx12 gated timed pass"),
        queue,
    });
    // The dispatch goes in the gated submission itself, so the pass this set
    // times is the one the gate holds back.
    probe.record(
        encoder.as_mut(),
        Some(crcbl_hal::PassTimestampWrites {
            set,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        None,
        |encoder| encoder.dispatch(PROBE_GROUPS, 1, 1),
    );
    let buffer = encoder.finish().expect("a timed dispatch records");
    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[buffer],
                waits: &[SemaphoreWait {
                    semaphore: gate,
                    value: GATE,
                }],
                signals: &[],
            },
        )
        .expect("a gated submission is accepted");

    let (sent, received) = std::sync::mpsc::channel();
    let (early, read) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut nanos = [0u64; TIMED_QUERIES as usize];
            let result = device.query_results(set, 0, &mut nanos);
            sent.send(())
                .expect("the receiver outlives this thread inside the scope");
            result.map(|()| nanos)
        });
        let early = received.recv_timeout(WATCHED).is_ok();
        device
            .signal_semaphore(gate, GATE)
            .expect("the CPU side of the gate");
        (
            early,
            reader.join().expect("the reader thread did not panic"),
        )
    });

    assert!(
        !early,
        "query_results returned while the submission that writes the set was held behind a \
         shut gate, so it read the buffer before the resolve could have reached it"
    );
    let [start, end] = read.expect("reading the range this set was created with");
    assert!(
        start != 0 && end > start,
        "the gated pass's timestamps came back as {start} then {end} nanoseconds; the read \
         waited and still did not see what the submission resolved"
    );

    device.wait_idle().expect("the gate is open");
    device.destroy_command_buffer(buffer);
    device.destroy_semaphore(gate);
    probe.destroy(&device);
    device.destroy_query_set(set);
}

/// **The occlusion kind is refused outright, the statistics heap is
/// creatable, and the reads the seam's shape cannot express are refused
/// rather than half-answered.**
///
/// The statistics heap is created and reset through a submitted command
/// buffer, which is what shows the handle reaches this crate's own encoder —
/// `reset_query_set` records no D3D12 command at all, so a set this device
/// never issued has nothing but the handle check to fail on.
///
/// A read of a *statistics* set is [`HalError::Unsupported`]: `out` is one
/// `u64` per query while D3D12 resolves a whole
/// `D3D12_QUERY_DATA_PIPELINE_STATISTICS`, so there is no length that both
/// names a legal range and matches what the resolve wrote. Refusing is the
/// honest answer and returning the first counter would be the dishonest one;
/// `crate::query`'s `check_destination` is what stops the same mismatch
/// becoming a buffer overrun on the resolve path, and the encoder half of
/// that is asserted below.
///
/// # No occlusion set exists to read, and the refusal is the seam's
///
/// The seam has no begin/end verb, so no work this crate can record could
/// ever reach an occlusion pool — and rather than hand out a heap whose
/// every read is a `ResolveQueryData` over queries that were never ended,
/// `create_query_set` refuses the kind on every backend. See
/// `crcbl_hal::NO_OCCLUSION_QUERY_VERB`. The successful read that makes the
/// statistics refusal below mean something is asserted on a **timestamp**
/// set instead, in
/// [`d3d12_timestamps_advance_and_both_read_paths_report_the_same_ticks`],
/// whose queries really were written.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_query_sets_of_every_kind_create_and_refuse_the_reads_the_seam_cannot_shape() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    const COUNT: u32 = 2;

    // The refusal reaches a real device: `CreateQueryHeap` would have taken
    // `D3D12_QUERY_HEAP_TYPE_OCCLUSION` here, so this is the seam declining
    // rather than D3D12 being unable.
    let refused = device.create_query_set(&QuerySetDesc {
        label: Some("crcbl-dx12 occlusion"),
        kind: QueryKind::Occlusion,
        count: COUNT,
    });
    assert!(
        matches!(
            refused,
            Err(HalError::Unsupported { backend, what })
                if backend == BackendKind::Dx12 && what == crcbl_hal::NO_OCCLUSION_QUERY_VERB
        ),
        "an occlusion set is refused at the seam: {refused:?}"
    );

    {
        let kind = QueryKind::PipelineStatistics;
        let set = device
            .create_query_set(&QuerySetDesc {
                label: Some("crcbl-dx12 query set"),
                kind,
                count: COUNT,
            })
            .unwrap_or_else(|error| panic!("{kind:?}: {error:?}"));
        run(&device, |encoder| encoder.reset_query_set(set, 0..COUNT));

        // The range is checked before the kind is, so a read past the end of
        // a statistics set says `InvalidDescriptor` too — which is the right
        // order: the caller's range is a field it can correct, and the
        // width mismatch is not.
        let mut past_the_end = [0u64; COUNT as usize + 1];
        let error = device
            .query_results(set, 0, &mut past_the_end)
            .expect_err("one query past the end of the set");
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{kind:?}: {error:?}"
        );

        let mut inside = [0u64; COUNT as usize];
        let error = device
            .query_results(set, 0, &mut inside)
            .expect_err("one u64 per query is not this pool's layout");
        assert!(
            matches!(error, HalError::Unsupported { backend, .. } if backend == BackendKind::Dx12),
            "{error:?}"
        );
        device.destroy_query_set(set);
    }

    // The resolve path's two refusals, which are the ones D3D12 itself would
    // not report: an offset it cannot take, and a destination sized at the
    // seam's one `u64` per query for a set that resolves eleven.
    let statistics = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 statistics"),
            kind: QueryKind::PipelineStatistics,
            count: COUNT,
        })
        .expect("a statistics query heap");
    let narrow = device
        .create_buffer(&BufferDesc {
            label: Some("a destination sized for timestamps"),
            size: u64::from(COUNT) * 8,
            usage: BufferUsage::QUERY_RESOLVE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a readback buffer");
    type Refused = (&'static str, u64);
    let refusals: &[Refused] = &[
        ("an unaligned destination offset", 4),
        ("a destination sized for one u64 per query", 0),
    ];
    assert!(!refusals.is_empty(), "nothing to check");
    for (what, dst_offset) in refusals {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("crcbl-dx12 statistics resolve"),
            queue,
        });
        encoder.resolve_query_set(statistics, 0..COUNT, narrow, *dst_offset);
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully, so D3D12 was handed it");
        };
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }

    // And a timestamp written into a set of another kind, which D3D12 would
    // take and quietly fill with a number from a heap nobody asked about.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-dx12 mismatched timestamp"),
        queue,
    });
    encoder.begin_compute_pass(&ComputePassDesc {
        label: None,
        timestamp_writes: Some(crcbl_hal::PassTimestampWrites {
            set: statistics,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        statistics_writes: None,
    });
    encoder.end_compute_pass();
    let Err(error) = encoder.finish() else {
        panic!("a timestamp was written into a statistics set");
    };
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // The statistics half of the same mistake, and the read of it: a pass
    // counted into a timestamp set, and a timestamp set read as statistics.
    let timestamps = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 timestamps"),
            kind: QueryKind::Timestamp,
            count: COUNT,
        })
        .expect("a timestamp query heap");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-dx12 mismatched statistics"),
        queue,
    });
    encoder.begin_compute_pass(&ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: Some(crcbl_hal::PassStatisticsWrites {
            set: timestamps,
            query: 0,
        }),
    });
    encoder.end_compute_pass();
    let Err(error) = encoder.finish() else {
        panic!("a pass was counted into a timestamp set");
    };
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    let mut one = [crcbl_hal::PipelineStatistics::default()];
    let error = device
        .pipeline_statistics(timestamps, 0, &mut one)
        .expect_err("a timestamp set has no statistics to read");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    let mut past_the_end = [crcbl_hal::PipelineStatistics::default(); COUNT as usize + 1];
    let error = device
        .pipeline_statistics(statistics, 0, &mut past_the_end)
        .expect_err("one query past the end of the set");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    device.destroy_query_set(timestamps);
    device.destroy_buffer(narrow);
    device.destroy_query_set(statistics);
}
