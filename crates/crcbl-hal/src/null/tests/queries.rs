//! Query sets, their results and pass timestamps.

use super::*;

/// A query set of no queries is refused, and refused as a bad descriptor
/// rather than as a missing capability.
///
/// Every backend in the workspace refuses this, each for its own API's reason,
/// and until 2026-08-23 the seam did not say so and nothing checked it — a
/// contract held by four coincidences. The handle such a call would return
/// names a set whose every read is out of range, so the mistake would surface
/// at the read instead of at the descriptor.
///
/// The device is opened *with* the feature, because that is the case with one
/// right answer: without it, backends check the count and the capability in
/// different orders and either refusal is correct.
#[test]
fn a_query_set_of_no_queries_is_refused_as_a_bad_descriptor() {
    let mut caps = NullInstance::gpu_driven()
        .adapter_caps(crate::AdapterId(0))
        .expect("the adapter describes itself");
    caps.features |= Features::TIMESTAMP_QUERY;
    let instance = NullInstance::new(caps);
    let device = instance
        .create_device(&DeviceDesc {
            optional_features: caps.features,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("the preset opens");
    assert!(
        device.caps().supports(Features::TIMESTAMP_QUERY),
        "the fixture must have the feature, or this checks the wrong refusal"
    );

    let desc = |count| QuerySetDesc {
        label: Some("pass timers"),
        kind: QueryKind::Timestamp,
        count,
    };
    let set = device
        .create_query_set(&desc(2))
        .expect("a set of two queries is fine on this device");
    device.destroy_query_set(set);

    let error = device
        .create_query_set(&desc(0))
        .expect_err("a set of no queries must not be created");
    assert!(
        matches!(error, HalError::InvalidDescriptor(_)),
        "a zero count is a bad descriptor, not an absent capability: {error:?}"
    );
}

#[test]
fn timestamp_queries_read_back_zeros_without_failing() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let timers = device
        .create_query_set(&QuerySetDesc {
            label: None,
            kind: QueryKind::Timestamp,
            count: 2,
        })
        .expect("timers");
    let mut results = [7u64; 2];
    device.query_results(timers, 0, &mut results).expect("read");
    assert_eq!(results, [0, 0]);
    device.destroy_query_set(timers);
    assert!(
        device.query_results(timers, 0, &mut results).is_err(),
        "a destroyed query set must not resolve"
    );
}

/// **A pass's timestamp pair is checked here, because there is nowhere else
/// left to check it without a GPU.**
///
/// The seam has no free-standing timestamp call: the two queries are named by
/// the pass descriptor, so a mis-aimed pair is a malformed *descriptor* and this
/// recorder is what the render graph's unit suite catches it with. Both rules
/// are WebGPU's own — `beginningOfPassWriteIndex` and `endOfPassWriteIndex` must
/// differ, and both must be queries the set holds — and both would otherwise
/// surface as a browser validation error a frame away from the pass that caused
/// it, or on Vulkan as a pass whose two writes landed in one query and measured
/// nothing.
///
/// Recorded and carried past rather than failing the encoder, which is this
/// recorder's rule for every rule violation: one run reports the whole frame's
/// worth.
#[test]
fn a_passs_timestamp_pair_is_checked_against_the_set_it_names() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("queue");
    let timers = device
        .create_query_set(&QuerySetDesc {
            label: Some("timers"),
            kind: QueryKind::Timestamp,
            count: 4,
        })
        .expect("the gpu-driven preset has timestamp queries");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("mis-aimed timestamps"),
        queue,
    });
    // Both ends into one query: a pass that measures nothing.
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("coincident"),
        timestamp_writes: Some(crate::PassTimestampWrites {
            set: timers,
            beginning_of_pass: 2,
            end_of_pass: 2,
        }),
        statistics_writes: None,
    });
    encoder.end_compute_pass();
    // And one past the end of the set.
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("out of range"),
        timestamp_writes: Some(crate::PassTimestampWrites {
            set: timers,
            beginning_of_pass: 0,
            end_of_pass: 4,
        }),
        statistics_writes: None,
    });
    encoder.end_compute_pass();
    // A legal pair records nothing, or the two above would pass against a
    // recorder that complained about every pair it saw.
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("legal"),
        timestamp_writes: Some(crate::PassTimestampWrites {
            set: timers,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        statistics_writes: None,
    });
    encoder.end_compute_pass();
    encoder.finish().expect("a rule violation is not a failure");

    let errors = recorder.validation_errors();
    assert_eq!(
        errors.len(),
        2,
        "exactly the two mis-aimed pairs, and nothing for the legal one: {errors:?}"
    );
    assert!(
        errors.iter().any(|error| matches!(
            error,
            ValidationError::CoincidentTimestamps {
                command: "BeginComputePass",
                index: 2,
            }
        )),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|error| matches!(
            error,
            ValidationError::TimestampOutOfRange {
                command: "BeginComputePass",
                index: 4,
                count: 4,
            }
        )),
        "{errors:?}"
    );

    device.destroy_query_set(timers);
}

#[test]
fn the_portable_preset_refuses_query_kinds_it_lacks() {
    let instance = NullInstance::portable();
    let device = instance
        .create_device(&DeviceDesc {
            required_features: Features::COMPUTE,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("device");
    let error = device
        .create_query_set(&QuerySetDesc {
            label: None,
            kind: QueryKind::Timestamp,
            count: 1,
        })
        .expect_err("no timestamp support");
    assert!(matches!(error, HalError::Unsupported { .. }), "{error:?}");
}

/// **The occlusion kind is refused on a preset that granted the feature**, which
/// is the difference between this refusal and every other one in this backend.
///
/// `Features::OCCLUSION_QUERY` is in `NullInstance::gpu_driven`'s bundle and the
/// device opened with it, so a gate on the flag would hand a set back. What
/// refuses is `QueryKind::check_supported`: the seam has no verb that would ever
/// write into the pool, so there is nothing for a preset to grant. The
/// declaration is checked beside the call because the two are one answer — a
/// `Support::Yes` here with a refusing `create_query_set` is exactly the
/// mismatch the parity report exists to catch.
///
/// **What turns it red.** The refusal going back to a feature gate, which on
/// this preset means a handle comes back; or `supports` answering anything but
/// `Support::No`, since a `NotOnThisDevice` would blame a device that granted
/// the flag.
#[test]
fn the_occlusion_kind_is_refused_even_where_the_preset_granted_it() {
    let (_recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    assert!(
        device.caps().features.contains(Features::OCCLUSION_QUERY),
        "this preset is the one that grants the flag, so the refusal below is not the flag"
    );
    let error = device
        .create_query_set(&QuerySetDesc {
            label: Some("visibility"),
            kind: QueryKind::Occlusion,
            count: 4,
        })
        .expect_err("no seam verb writes an occlusion query");
    assert!(
        matches!(
            error,
            HalError::Unsupported {
                backend: BackendKind::Null,
                what
            } if what == crate::NO_OCCLUSION_QUERY_VERB
        ),
        "{error:?}"
    );
    assert!(
        matches!(
            device.supports(Capability::OcclusionQuery),
            Support::No(why) if why == crate::NO_OCCLUSION_QUERY_VERB
        ),
        "the declaration and the refusal are one answer"
    );
}

/// The range check `Device::query_results` documents, which was impossible
/// before: `first_query` was ignored and the set's size was never stored.
#[test]
fn query_results_are_bounded_by_the_sets_size() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("timers"),
            kind: QueryKind::Timestamp,
            count: 4,
        })
        .expect("query set");

    let mut out = [1u64; 2];
    device
        .query_results(set, 2, &mut out)
        .expect("2..4 is inside a four-query set");
    assert_eq!(out, [0, 0], "a device with no timestamps reports zeros");

    let error = device
        .query_results(set, 3, &mut out)
        .expect_err("3..5 runs off the end");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
}
