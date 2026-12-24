//! Query set creation, recording, resolve, and readback tests.

use crcbl_core::Handle;
use crcbl_hal::{CommandEncoderDesc, Device, HalError, QueueKind};

use crate::decode_stream;

use super::*;

// ── the query spine ────────────────────────────────────────────────────────

/// **The timestamp kind is gated on the browser's feature, and this is the
/// guard on the whole demo site.**
///
/// `crcbl-render`'s `PassTimers::new` decides whether to time a frame from
/// [`Features::TIMESTAMP_QUERY`] on the device's caps and from
/// `create_query_set` succeeding — nothing else. Both must answer the same
/// question: a set handed out on a device that opened without
/// `'timestamp-query'` would put a `timestampWrites` into every frame that the
/// browser then refuses pass by pass, and one refused on a device that *has* the
/// feature would leave the profiler blank for no reason.
///
/// **What turns it red.** `create_query_set` refusing `Timestamp` on the
/// device that carries the flag, accepting it on the one that does not, or
/// either arrangement disagreeing with what `supports` declares. The statistics
/// kind is refused on both, because `GPUQueryType` has no such member.
#[test]
fn a_timestamp_set_follows_the_feature_the_device_opened_with() {
    use crcbl_hal::{Capability, QueryKind, QuerySetDesc, Support};

    for features in [
        Features::COMPUTE | Features::TIMESTAMP_QUERY,
        Features::COMPUTE,
    ] {
        let timestamps = features.contains(Features::TIMESTAMP_QUERY);
        let channel = SharedChannel::new();
        let device = WebGpuDevice::new(
            channel.clone(),
            DeviceCaps {
                features,
                limits: crcbl_hal::Limits::minimum(),
            },
            HandlePool::new(),
            canvas_surfaces(),
        );

        let created = device.create_query_set(&QuerySetDesc {
            label: Some("graph pass timers"),
            kind: QueryKind::Timestamp,
            count: 2,
        });
        assert_eq!(
            created.is_ok(),
            timestamps,
            "a timestamp set follows the feature and nothing else: {created:?}"
        );
        assert_eq!(
            matches!(device.supports(Capability::TimestampQuery), Support::Yes),
            timestamps,
            "the declaration and the refusal are one answer"
        );
        assert!(
            matches!(
                device.create_query_set(&QuerySetDesc {
                    label: None,
                    kind: QueryKind::PipelineStatistics,
                    count: 2,
                }),
                Err(HalError::Unsupported { .. })
            ),
            "GPUQueryType has no statistics member"
        );
        // And the occlusion kind on both devices, which is the half that does
        // *not* follow a feature: WebGPU serves `'occlusion'` on every device,
        // and the seam declines it because nothing could write into the set.
        assert!(
            matches!(
                device.create_query_set(&QuerySetDesc {
                    label: None,
                    kind: QueryKind::Occlusion,
                    count: 2,
                }),
                Err(HalError::Unsupported { what, .. })
                    if what == crcbl_hal::NO_OCCLUSION_QUERY_VERB
            ),
            "the occlusion refusal is the seam's, so it does not move with the device"
        );

        // Nothing reached the stream for the refusals: a command encoded for a
        // set the caller never got back would create a pool nothing releases.
        // The accepted one encodes exactly its own creation.
        let commands = channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode");
        assert_eq!(
            commands.len(),
            usize::from(timestamps),
            "only the accepted set encodes: {commands:?}"
        );
    }
}

/// **A query set is created, recorded against, resolved and released — the whole
/// spine, in the order a caller drives it.**
///
/// The declaration this holds is `Capability::TimestampQuery`: a set of the size
/// asked for exists, and the seam's verbs reach the stream naming it. It drove
/// the occlusion kind until 2026-09-06, that being the kind needing no
/// `GPUFeatureName` — the seam now refuses that kind on every backend
/// (`crcbl_hal::NO_OCCLUSION_QUERY_VERB`), so the device here is the one
/// carrying `'timestamp-query'` instead. The browser gate's group AE is what
/// holds a resolve to a *value*.
///
/// **What turns it red.** A verb going back to `record_unsupported`, which
/// `finish` would then refuse over; a command encoding under the wrong tag; or
/// the range arriving with its halves swapped.
///
/// (This doc comment had drifted onto the head of
/// [`super::refusals::a_capability_declared_unsupported_is_refused_by_its_own_call`]'s, where it
/// described a test two hundred lines away.)
#[test]
fn the_query_spine_reaches_the_stream() {
    use crcbl_hal::{BufferHandle, QueryKind, QuerySetDesc};

    let (channel, device) = timestamp_device_on_fresh_channel();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("pass timers"),
            kind: QueryKind::Timestamp,
            count: 8,
        })
        .expect("this device opened with timestamp-query");
    let dst: BufferHandle = Handle::from_bits((3 << 32) | 4).expect("a real handle");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.reset_query_set(set, 0..8);
    encoder.resolve_query_set(set, 2..5, dst, 256);
    encoder
        .finish()
        .expect("every query verb is wired, so finish succeeds");
    device.destroy_query_set(set);

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateQuerySet",
            "CreateCommandEncoder",
            "ResetQuerySet",
            "ResolveQuerySet",
            "Finish",
            "DestroyQuerySet",
        ],
    );
    let Some(crate::Command::CreateQuerySet { kind, count, .. }) = commands.first() else {
        panic!("the first command creates the set: {commands:?}");
    };
    assert_eq!(*kind, QueryKind::Timestamp);
    assert_eq!(*count, 8);
    let Some(crate::Command::ResolveQuerySet {
        first_query,
        query_count,
        dst_offset,
        ..
    }) = commands.get(3)
    else {
        panic!("the fourth command is the resolve: {commands:?}");
    };
    assert_eq!(
        (*first_query, *query_count),
        (2, 3),
        "the range crosses as a first index and a count, not as its two ends"
    );
    assert_eq!(*dst_offset, 256);
}

/// **`query_results` answers the bounds question itself and defers the rest.**
///
/// Two halves, and the pair is the check: a read inside the set encodes an ask
/// and reports that the answer is not here yet, and a read one query past the
/// end is refused with [`HalError::InvalidDescriptor`] without touching the
/// stream. `Ok` alone is what an implementation doing nothing answers to
/// everything, and it is the refusal beside it that makes the deferral mean
/// something — the seam's own `exercise_query_set_creation` makes the same pair
/// the check for the four native backends.
///
/// **What turns it red.** An over-long read encoding a command or answering
/// anything but `InvalidDescriptor`; an in-range read failing to put an ask on
/// the stream, which would leave a caller polling for an answer nobody asked
/// for.
#[test]
fn a_read_past_the_end_of_a_query_set_is_refused_without_asking_the_browser() {
    use crcbl_hal::{QueryKind, QuerySetDesc};

    let (channel, device) = timestamp_device_on_fresh_channel();
    let set = device
        .create_query_set(&QuerySetDesc {
            label: None,
            kind: QueryKind::Timestamp,
            count: 4,
        })
        .expect("this device opened with timestamp-query");

    let mut past_the_end = [0u64; 5];
    assert!(
        matches!(
            device.query_results(set, 0, &mut past_the_end),
            Err(HalError::InvalidDescriptor(_))
        ),
        "the seam documents InvalidDescriptor for a range that exceeds the set"
    );
    let mut inside = [0u64; 4];
    assert!(
        matches!(
            device.query_results(set, 0, &mut inside),
            Err(HalError::Backend(_))
        ),
        "an in-range read this browser has not answered yet is a deferral, not a refusal"
    );

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
    assert_eq!(
        names,
        vec!["CreateQuerySet", "QueryResults"],
        "the over-long read encodes nothing and the in-range one encodes exactly one ask"
    );
}

/// **The values the browser answers with are the values the caller gets.**
///
/// [`take_error`](crcbl_hal::Device::take_error)'s protocol on a query set: the
/// first call encodes the ask and defers, the reply is fed in, and the next call
/// hands the values over. The values are neither zero nor sequential, so a path
/// that answered a fresh buffer — or the query indices — is a different reading.
///
/// **What turns it red.** The second call still deferring (the reply was never
/// absorbed), or `out` coming back holding anything but what the reply carried.
#[test]
fn an_answered_query_read_hands_back_the_browsers_own_values() {
    use crcbl_hal::{QueryKind, QuerySetDesc};

    let (channel, device) = timestamp_device_on_fresh_channel();
    let set = device
        .create_query_set(&QuerySetDesc {
            label: None,
            kind: QueryKind::Timestamp,
            count: 4,
        })
        .expect("this device opened with timestamp-query");

    let mut out = [0u64; 2];
    assert!(
        device.query_results(set, 1, &mut out).is_err(),
        "the first call is the ask"
    );
    // The channel is fresh, so `create_query_set` holds sequence 0 and the ask
    // above holds 1 — the same arithmetic `opened_instance` relies on.
    let values = vec![0x0102_0304_0506_0708, 0x1112_1314_1516_1718];
    feed(&channel, |w| w.query_results(1, set, 1, &values));

    device
        .query_results(set, 1, &mut out)
        .expect("the answer has arrived, so the read succeeds");
    assert_eq!(out.to_vec(), values, "the browser's own values reach out");
}
