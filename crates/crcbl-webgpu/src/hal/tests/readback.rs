//! Buffer readback and out-of-band error reporting tests.

use crcbl_hal::{Device, HalError, ReadbackDesc, ReadbackState};

use crate::decode_stream;

use super::*;

// ── (e) readback ───────────────────────────────────────────────────────────

#[test]
fn a_readback_polls_ready_on_a_readback_reply() {
    let (channel, device) = device_on_fresh_channel();

    // A real source buffer, because `request_readback` holds its range against
    // the size this device recorded and refuses a handle it never issued. That
    // makes `CreateBuffer` sequence 0, the readback 1 and the poll 2.
    let source = device
        .create_buffer(&buffer_desc())
        .expect("a source buffer");
    let desc = ReadbackDesc {
        label: None,
        buffer: source,
        offset: 0,
        size: 4,
        after: None,
    };
    let readback = device.request_readback(&desc).expect("a readback handle");

    let mut out = [0u8; 4];
    // First poll issues the poll command and reports Pending.
    assert_eq!(
        device.poll_readback(readback, &mut out).expect("poll"),
        ReadbackState::Pending,
    );

    // CreateBuffer is sequence 0, request_readback 1 (not awaited), the poll 2.
    feed(&channel, |w| w.readback_ready(2, readback, &[1, 2, 3, 4]));
    assert_eq!(
        device.poll_readback(readback, &mut out).expect("poll"),
        ReadbackState::Ready,
    );
    assert_eq!(out, [1, 2, 3, 4], "the bytes reach the caller's slice");
}

/// **The check that would have caught the hang.** Before
/// [`Reply::ReadbackFailed`](crate::Reply::ReadbackFailed) existed, a rejected
/// `mapAsync` left the replayer's request filed as still mapping, so every poll
/// from here to the end of the process answered
/// [`Pending`](ReadbackState::Pending) — a caller with no deadline spins for
/// ever on bytes that are never coming. What is asserted is the stop: the poll
/// returns an `Err`, the reason the browser gave is inside it, and it stays an
/// `Err` rather than dropping back into the poll loop.
#[test]
fn a_failed_readback_reports_the_reason_rather_than_polling_for_ever() {
    let (channel, device) = device_on_fresh_channel();

    // A real source, for `a_readback_polls_ready_on_a_readback_reply`'s reason:
    // the range check needs a size this device recorded.
    let source = device
        .create_buffer(&buffer_desc())
        .expect("a source buffer");
    let desc = ReadbackDesc {
        label: None,
        buffer: source,
        offset: 0,
        size: 4,
        after: None,
    };
    let readback = device.request_readback(&desc).expect("a readback handle");

    let mut out = [0u8; 4];
    assert_eq!(
        device.poll_readback(readback, &mut out).expect("poll"),
        ReadbackState::Pending,
    );

    // CreateBuffer is sequence 0, request_readback 1 (not awaited), the poll 2.
    feed(&channel, |w| {
        w.readback_failed(2, readback, "mapAsync rejected: device was lost");
    });
    let error = device
        .poll_readback(readback, &mut out)
        .expect_err("a readback whose map rejected is an error, not another Pending");
    let HalError::DeviceLost(reason) = &error else {
        panic!("a failed readback is DeviceLost, the arm poll_readback documents: {error:?}");
    };
    assert!(
        reason.contains("device was lost"),
        "the browser's own words reach the caller: {reason}"
    );
    assert_eq!(
        out, [0u8; 4],
        "a failed poll leaves the caller's slice alone"
    );

    // **And it stays failed.** A second poll re-issuing the command would put
    // the caller straight back in the loop this reply exists to end — and would
    // ask the replayer about a request it has already answered.
    let again = device
        .poll_readback(readback, &mut out)
        .expect_err("polling a failed readback reports the same failure");
    assert!(matches!(again, HalError::DeviceLost(_)), "{again:?}");
    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert_eq!(
        commands
            .iter()
            .filter(|command| command.name() == "PollReadback")
            .count(),
        1,
        "the failure is terminal, so no further poll goes on the stream",
    );
}

// ── take_error: the browser's out-of-band failures ─────────────────────────

/// **The check the stub could not fail.** `take_error` answered `None`
/// unconditionally, so a browser reporting an out-of-memory cascade — the real
/// failure this exists for — reached the engine as a healthy device drawing
/// nothing. Every assertion below is about a message *arriving*: the ask on the
/// stream, the text out of the reply, one message per call, and the next ask
/// once the queue is dry.
#[test]
fn take_error_hands_back_what_the_browser_reported() {
    let (channel, device) = device_on_fresh_channel();

    // Nothing has been reported and nothing has been asked, so the first call is
    // `None` — and it is what puts the ask on the stream. On a fresh channel it
    // is the first command, so its sequence is 0.
    assert_eq!(device.take_error(), None, "nothing has been reported yet");
    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert_eq!(
        commands
            .iter()
            .map(crate::Command::name)
            .collect::<Vec<_>>(),
        vec!["TakeError"],
        "the first call asks, exactly once",
    );

    // A second call while that ask is unanswered must not ask again: the reply
    // carries the replayer's whole queue, so a second ask would bring the same
    // messages twice.
    assert_eq!(device.take_error(), None, "still nothing to report");
    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert_eq!(commands.len(), 1, "one ask is outstanding, not two");

    // What the browser said, answering that ask.
    let reported = [
        "Buffer usage (MapRead|Storage) is invalid.".to_string(),
        "vkAllocateMemory failed with VK_ERROR_OUT_OF_DEVICE_MEMORY".to_string(),
    ];
    feed(&channel, |w| {
        assert_eq!(
            w.device_errors(0, &reported),
            reported.len(),
            "both messages fit one reply",
        );
    });

    assert_eq!(
        device.take_error().as_deref(),
        Some(reported[0].as_str()),
        "the first message reaches the caller, text and all",
    );
    assert_eq!(
        device.take_error().as_deref(),
        Some(reported[1].as_str()),
        "and the second, in the order the browser reported them",
    );
    assert_eq!(
        device.take_error(),
        None,
        "each error is reported once, which is what take_error promises",
    );

    // The queue ran dry, so the drained call asked again — with the sequence the
    // command after the answered one has.
    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert_eq!(
        commands
            .iter()
            .map(crate::Command::name)
            .collect::<Vec<_>>(),
        vec!["TakeError", "TakeError"],
        "an emptied queue asks for the next batch",
    );
    feed(&channel, |w| {
        w.device_errors(1, &["the device was lost".to_string()]);
    });
    assert_eq!(
        device.take_error().as_deref(),
        Some("the device was lost"),
        "and the second ask is answered on its own sequence",
    );
}

/// A reply of the wrong shape naming the ask is a replayer bug, and the failure
/// mode to avoid is silence for ever: the ask is answered exactly once, so a
/// device that kept waiting on it would never ask again and would report nothing
/// no matter what the browser said afterwards.
#[test]
fn take_error_asks_again_after_a_reply_of_the_wrong_shape() {
    let (channel, device) = device_on_fresh_channel();
    assert_eq!(device.take_error(), None);

    // `NoAdapter` is not an answer to a `TakeError`, but it names its sequence,
    // so the channel accepts it and the queue must treat the ask as spent.
    feed(&channel, |w| w.no_adapter(0, "not an answer to this"));
    assert_eq!(device.take_error(), None, "nothing arrived to report");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert_eq!(
        commands.len(),
        2,
        "the device asks again rather than hanging"
    );
    feed(&channel, |w| {
        w.device_errors(1, &["a real message".to_string()]);
    });
    assert_eq!(device.take_error().as_deref(), Some("a real message"));
}

/// **The device's drain reports a refused buffer through `take_error`**, which
/// is the call `crcbl::engine`'s `GpuContext::acquire` makes every frame. The
/// ask's own answer was in the refused buffer, so what arrives is the refusal
/// and not the message the replayer sent.
#[test]
fn take_error_reports_a_refused_reply_buffer() {
    let (channel, device) = device_on_fresh_channel();
    assert_eq!(
        device.take_error(),
        None,
        "the first call asks, as sequence 0"
    );

    feed(&channel, |w| {
        w.device_errors(0, &["lost with the buffer".to_string()]);
        w.no_adapter(9, "nobody asked for this");
    });
    let reported = device
        .take_error()
        .expect("a refused reply buffer is an error the caller hears about");
    assert!(names_the_refused_sequence(&reported, 9), "{reported}");
}

/// A readback poll drains through the same pump, so a buffer refused there
/// reaches `take_error` too — `poll_readback` answers for one readback and has
/// nowhere of its own to put a refusal that may have been any waiter's.
#[test]
fn a_reply_buffer_refused_under_a_readback_poll_reaches_take_error() {
    let (channel, device) = device_on_fresh_channel();
    // `a_readback_polls_ready_on_a_readback_reply`'s set-up: CreateBuffer is
    // sequence 0, request_readback 1 (not awaited), the poll 2.
    let source = device
        .create_buffer(&buffer_desc())
        .expect("a source buffer");
    let desc = ReadbackDesc {
        label: None,
        buffer: source,
        offset: 0,
        size: 4,
        after: None,
    };
    let readback = device.request_readback(&desc).expect("a readback handle");
    let mut out = [0u8; 4];
    assert_eq!(
        device.poll_readback(readback, &mut out).expect("poll"),
        ReadbackState::Pending,
    );

    feed(&channel, |w| {
        w.readback_ready(2, readback, &[1, 2, 3, 4]);
        w.readback_ready(6, readback, &[5, 6, 7, 8]);
    });
    assert_eq!(
        device.poll_readback(readback, &mut out).expect("poll"),
        ReadbackState::Pending,
        "the bytes went with the refused buffer",
    );
    let reported = device
        .take_error()
        .expect("the refusal the readback poll drained is queued for take_error");
    assert!(names_the_refused_sequence(&reported, 6), "{reported}");
}
