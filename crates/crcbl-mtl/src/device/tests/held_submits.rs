//! Submissions held until the host opens their timeline gate.

use super::*;
use crcbl_hal::CommandBufferHandle;

/// Longer than the about 5 s after which Metal kills a command buffer that is
/// waiting on an event.
const PAST_METALS_TIMEOUT: Duration = Duration::from_secs(7);
/// How long something that must not happen is given to happen.
const SHUT_NS: u64 = 250_000_000;
const DEADLINE_NS: u64 = 20_000_000_000;

const FIRST: [u8; 4] = [0x11, 0x22, 0x33, 0x44];
const SECOND: [u8; 4] = [0x55, 0x66, 0x77, 0x88];
const UNTOUCHED: [u8; 4] = [POISON; 4];

fn timeline(device: &MetalDevice) -> SemaphoreHandle {
    device
        .create_semaphore(&SemaphoreDesc {
            label: Some("crcbl-mtl held timeline"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("this device reports TIMELINE_SEMAPHORE")
}

fn upload(device: &MetalDevice, bytes: [u8; 4]) -> BufferHandle {
    let handle = device
        .create_buffer(&buffer(4, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    device
        .write_buffer(handle, 0, &bytes)
        .expect("HostUpload is writable");
    handle
}

/// Submits a copy of `source` into `destination` between `wait` and `signal`,
/// each a semaphore and its value.
fn submit_copy(
    device: &MetalDevice,
    source: BufferHandle,
    destination: BufferHandle,
    wait: Option<(SemaphoreHandle, u64)>,
    signal: (SemaphoreHandle, u64),
) -> CommandBufferHandle {
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-mtl held copy"),
        queue,
    });
    encoder.copy_buffer_to_buffer(&BufferCopy {
        src: source,
        src_offset: 0,
        dst: destination,
        dst_offset: 0,
        size: 4,
    });
    let commands = encoder.finish().expect("the recording is complete");
    let waits: Vec<_> = wait
        .into_iter()
        .map(|(semaphore, value)| SemaphoreWait { semaphore, value })
        .collect();
    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[commands],
                waits: &waits,
                signals: &[SemaphoreSignal {
                    semaphore: signal.0,
                    value: signal.1,
                }],
            },
        )
        .expect("the queue accepts it");
    commands
}

/// Destroys what a test made: the teardown reporter fails the run on anything
/// left alive.
fn destroy(
    device: &MetalDevice,
    commands: &[CommandBufferHandle],
    buffers: &[BufferHandle],
    semaphores: &[SemaphoreHandle],
) {
    for &commands in commands {
        device.destroy_command_buffer(commands);
    }
    for &buffer in buffers {
        device.destroy_buffer(buffer);
    }
    for &semaphore in semaphores {
        device.destroy_semaphore(semaphore);
    }
}

fn reached(device: &MetalDevice, semaphore: SemaphoreHandle, value: u64, timeout_ns: u64) -> bool {
    device
        .wait_semaphores(&[SemaphoreWait { semaphore, value }], timeout_ns)
        .expect("a timeout is not a failure")
}

fn signal(device: &MetalDevice, semaphore: SemaphoreHandle, value: u64) {
    device
        .signal_semaphore(semaphore, value)
        .expect("the host opens the gate");
}

/// **A gate that stays shut for longer than Metal's timeout still holds the
/// work and what is queued behind it, and nothing faults.**
///
/// **What turns it red.** Committing the wait at submit: after about 5 s Metal
/// kills it, the copy runs with the gate shut, and the teardown reports the
/// timed-out command buffer.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_gated_submission_does_not_run_until_the_host_opens_its_gate() {
    let (_instance, device) = open_device();
    let (gate, done) = (timeline(&device), timeline(&device));
    let after = timeline(&device);
    let source = upload(&device, FIRST);
    let out = readback_buffer(&device, 4);
    let after_out = readback_buffer(&device, 4);

    let commands = [
        submit_copy(&device, source, out, Some((gate, 1)), (done, 1)),
        submit_copy(&device, source, after_out, None, (after, 1)),
    ];
    std::thread::sleep(PAST_METALS_TIMEOUT);
    assert_eq!(
        read_back(&device, out, 4),
        UNTOUCHED,
        "the work ran with its gate shut"
    );
    assert_eq!(device.semaphore_value(done).expect("a timeline"), 0);
    assert_eq!(device.semaphore_value(after).expect("a timeline"), 0);

    signal(&device, gate, 1);
    assert!(reached(&device, done, 1, DEADLINE_NS), "never released");
    assert!(reached(&device, after, 1, DEADLINE_NS));
    assert_eq!(read_back(&device, out, 4), FIRST);
    assert_eq!(read_back(&device, after_out, 4), FIRST);
    destroy(
        &device,
        &commands,
        &[source, out, after_out],
        &[gate, done, after],
    );
}

/// **What is submitted after a held submission runs after it, and may wait on
/// a value it signals.**
///
/// **What turns it red.** Dropping the `enqueue`: the later copy takes the
/// earlier place in the queue, so it finishes with the gate shut. Gating on
/// the signalled value rather than the encoded floor: the chained submission
/// is held for a signal the host may no longer send, and its wait times out.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_submission_after_a_held_one_runs_behind_it() {
    let (_instance, device) = open_device();
    let gate = timeline(&device);
    let (first_done, second_done, chained) =
        (timeline(&device), timeline(&device), timeline(&device));
    let first = upload(&device, FIRST);
    let second = upload(&device, SECOND);
    let out = readback_buffer(&device, 4);
    let chained_out = readback_buffer(&device, 4);

    let commands = [
        submit_copy(&device, first, out, Some((gate, 1)), (first_done, 1)),
        submit_copy(&device, second, out, None, (second_done, 1)),
        submit_copy(
            &device,
            out,
            chained_out,
            Some((first_done, 1)),
            (chained, 1),
        ),
    ];
    assert!(
        !reached(&device, second_done, 1, SHUT_NS),
        "the later submission ran ahead of the held one"
    );
    assert_eq!(read_back(&device, out, 4), UNTOUCHED);

    signal(&device, gate, 1);
    assert!(reached(&device, second_done, 1, DEADLINE_NS));
    assert!(reached(&device, chained, 1, DEADLINE_NS));
    assert_eq!(
        read_back(&device, out, 4),
        SECOND,
        "the later copy must be the last to write"
    );
    assert_eq!(read_back(&device, chained_out, 4), SECOND);
    destroy(
        &device,
        &commands,
        &[first, second, out, chained_out],
        &[gate, first_done, second_done, chained],
    );
}

/// **A CPU wait on a held signal keeps its timeout, also when the host has
/// already signalled past the value, and succeeds once another thread opens
/// the gate.**
///
/// **What turns it red.** Sending `waitUntilCompleted` to the held command
/// buffer, which Metal asserts on; or waiting for its commit without the
/// timeout, which hangs the middle wait.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_cpu_wait_on_a_held_signal_times_out_and_then_succeeds() {
    let (_instance, device) = open_device();
    let (gate, done) = (timeline(&device), timeline(&device));
    let source = upload(&device, FIRST);
    let out = readback_buffer(&device, 4);

    let commands = submit_copy(&device, source, out, Some((gate, 1)), (done, 1));
    assert!(!reached(&device, done, 1, SHUT_NS));
    // Signalling past the held signal fires the event, so the wait gets as far
    // as the command buffer that is not committed.
    signal(&device, done, 2);
    assert!(
        !reached(&device, done, 1, SHUT_NS),
        "the event fired, but the work that signals it has not run"
    );

    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_nanos(SHUT_NS));
            signal(&device, gate, 1);
        });
        assert!(reached(&device, done, 1, DEADLINE_NS), "never released");
    });
    assert_eq!(read_back(&device, out, 4), FIRST);
    destroy(&device, &[commands], &[source, out], &[gate, done]);
}

/// **A submission that waits for a value and signals a higher one on the same
/// timeline is opened by the host, in one step or several, and the host cannot
/// take the timeline back afterwards.**
///
/// **What turns it red.** Holding the host to the encoded floor: both signals
/// below it are refused. Lowering the floor to the host's value: the refusals
/// at the end are accepted.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_host_value_below_a_held_signal_of_its_own_timeline_releases_the_work() {
    let (_instance, device) = open_device();
    let line = timeline(&device);
    let source = upload(&device, FIRST);
    let out = readback_buffer(&device, 4);
    let refused = |value| {
        matches!(
            device.signal_semaphore(line, value),
            Err(HalError::InvalidDescriptor(_))
        )
    };

    let one_step = submit_copy(&device, source, out, Some((line, 1)), (line, 2));
    assert!(refused(2), "not below the held signal");
    signal(&device, line, 1);
    assert!(reached(&device, line, 2, DEADLINE_NS), "never released");
    assert_eq!(read_back(&device, out, 4), FIRST);
    assert_eq!(device.semaphore_value(line).expect("a timeline"), 2);
    assert!(refused(2));
    assert!(refused(1));

    fill_mapped(&device, out, POISON, 4);
    let two_steps = submit_copy(&device, source, out, Some((line, 4)), (line, 5));
    signal(&device, line, 3);
    assert!(!device.state().held.is_empty(), "3 does not reach 4");
    assert_eq!(device.semaphore_value(line).expect("a timeline"), 3);
    signal(&device, line, 4);
    assert!(reached(&device, line, 5, DEADLINE_NS), "never released");
    assert_eq!(read_back(&device, out, 4), FIRST);
    assert!(refused(5));

    destroy(&device, &[one_step, two_steps], &[source, out], &[line]);
}

/// **A signal releases the submissions it covers and no others, and what it
/// releases still runs in submission order.**
///
/// **What turns it red.** Releasing everything held on any signal, which
/// leaves nothing held after the first. Committing without having enqueued: in
/// the second pair the later copy runs while the earlier one's gate is shut.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn each_gate_releases_only_what_it_covers_and_order_is_kept() {
    let (_instance, device) = open_device();
    let (gate, other) = (timeline(&device), timeline(&device));
    let done = timeline(&device);
    let first = upload(&device, FIRST);
    let second = upload(&device, SECOND);
    let out = readback_buffer(&device, 4);

    let pair = [
        submit_copy(&device, first, out, Some((gate, 1)), (done, 1)),
        submit_copy(&device, second, out, Some((gate, 2)), (done, 2)),
    ];
    signal(&device, gate, 1);
    assert!(reached(&device, done, 1, DEADLINE_NS));
    assert!(!reached(&device, done, 2, SHUT_NS));
    assert!(
        !device.state().held.is_empty(),
        "the second gate is still shut"
    );
    assert_eq!(read_back(&device, out, 4), FIRST);
    signal(&device, gate, 2);
    assert!(reached(&device, done, 2, DEADLINE_NS));
    assert_eq!(read_back(&device, out, 4), SECOND);

    // The later submission's gate opens first.
    fill_mapped(&device, out, POISON, 4);
    let reversed = [
        submit_copy(&device, first, out, Some((gate, 3)), (done, 3)),
        submit_copy(&device, second, out, Some((other, 1)), (done, 4)),
    ];
    signal(&device, other, 1);
    assert!(
        !device.state().held.is_empty(),
        "the first gate is still shut"
    );
    assert!(!reached(&device, done, 4, SHUT_NS));
    assert_eq!(read_back(&device, out, 4), UNTOUCHED);
    signal(&device, gate, 3);
    assert!(reached(&device, done, 4, DEADLINE_NS));
    assert_eq!(read_back(&device, out, 4), SECOND);
    destroy(
        &device,
        &[pair, reversed].concat(),
        &[first, second, out],
        &[gate, other, done],
    );
}

/// **Dropping a device with work still held neither blocks nor runs it, nor
/// what was submitted after it.**
///
/// **What turns it red.** A teardown, or the test teardown's drain, that waits
/// for the held work hangs. One that commits it lets Metal time the wait out
/// and run the copy, changing the bytes.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn dropping_a_device_with_held_work_neither_blocks_nor_runs_it() {
    let (instance, device) = open_device();
    let (gate, done) = (timeline(&device), timeline(&device));
    let after = timeline(&device);
    let first = upload(&device, FIRST);
    let second = upload(&device, SECOND);
    let out = readback_buffer(&device, 4);
    let raw = device.inner.buffer_raw(out).expect("the buffer is live");

    let commands = [
        submit_copy(&device, first, out, Some((gate, 1)), (done, 1)),
        submit_copy(&device, second, out, None, (after, 1)),
    ];
    // The held queue keeps its own references, so the work is still held after
    // its handles go. Destroying the gate it waits on is a logged error.
    destroy(
        &device,
        &commands,
        &[first, second, out],
        &[gate, done, after],
    );
    assert!(!device.state().held.is_empty(), "the work is still held");

    let inner = Arc::downgrade(&device.inner);
    drop(device);
    drop(instance);
    assert!(inner.upgrade().is_none(), "the device was not torn down");

    std::thread::sleep(PAST_METALS_TIMEOUT);
    // SAFETY: `raw` keeps the 4-byte `Shared` allocation alive, and nothing
    // writes it unless the abandoned work runs, which is what this checks for.
    let bytes = unsafe { core::slice::from_raw_parts(raw.contents().as_ptr().cast::<u8>(), 4) };
    assert_eq!(bytes, UNTOUCHED, "abandoned work ran");
}
