//! Semaphore and fence waits, device idle and device loss.

use super::*;

/// `wait_idle` really waits: it signals the queue's fence and blocks on it.
/// A queue or fence that could not do either fails here.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn wait_idle_signals_the_queue_fence_and_waits_for_it() {
    let (_instance, device) = open_device();
    device
        .wait_idle()
        .expect("an empty queue reaches the value");
    // Twice, because a fence that only works once is a fence whose value
    // never advanced.
    device.wait_idle().expect("and again");
    // The value really moved, which is what makes the second wait a wait
    // rather than a repeat of the first.
    // SAFETY: `idle_fence` is live and `GetCompletedValue` returns a `u64`
    // by value.
    let completed = unsafe { device.inner.fence.GetCompletedValue() };
    assert!(
        completed >= 2,
        "two waits left the fence at {completed}, so at least one did not signal"
    );
}

/// Concurrent `wait_idle`s all return, and the fence ends where the count
/// says it should.
///
/// **What this does and does not prove.** The final value pins the
/// mechanism: every call signalled exactly once, so a reservation that
/// skipped or repeated a value fails here deterministically. The *ordering*
/// half — that the signals reach the queue in increasing order, which is
/// what stops a waiter arming an event for a value the fence has already
/// passed and dropped below — is a race, and a passing run is not evidence
/// the race cannot happen. Its failure mode is a hang rather than an
/// assertion, caught by `slow-timeout` in `.config/nextest.toml`.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn concurrent_waits_each_signal_once_and_all_return() {
    let (_instance, device) = open_device();
    let before = {
        // SAFETY: `idle_fence` is live and `GetCompletedValue` returns a
        // `u64` by value.
        unsafe { device.inner.fence.GetCompletedValue() }
    };

    let waiters: u64 = 8;
    std::thread::scope(|scope| {
        for index in 0..waiters {
            let device = &device;
            scope.spawn(move || {
                device
                    .wait_idle()
                    .unwrap_or_else(|error| panic!("waiter {index}: {error:?}"));
            });
        }
    });

    // SAFETY: as above.
    let after = unsafe { device.inner.fence.GetCompletedValue() };
    assert_eq!(
        after,
        before + waiters,
        "the fence moved by {} across {waiters} waits, so a value was skipped or reused",
        after - before
    );
}

/// **A queue wait for a value nothing has signalled blocks, and a CPU signal
/// releases it** — [`Capability::TimelineWaitBeforeSignal`], and the one
/// synchronisation claim `crates/crcbl/tests/hal_seam_e2e.rs` cannot make.
///
/// It cannot make it because the failure mode is a *hang*: a backend that
/// deadlocked rather than refusing would take the shared suite down with it,
/// so that suite leaves the capability unexercised and the evidence has to
/// live here. The release is [`Device::signal_semaphore`], the CPU-side
/// `ID3D12Fence::Signal`, rather than the raw call: a signal that bypassed
/// it would leave the fence past every value this crate recorded, which
/// [`sync::fence_reading`] rightly reads as a removed device.
///
/// **Both halves are asserted, and the first is what makes this a test
/// rather than a demonstration.** After the wait-only submission the device
/// fence must still be short of the value that submission reserved: a
/// `Wait` the queue never received would let it through at once, and the
/// signal below would then be releasing something that was never held.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_queue_wait_for_an_unsignalled_value_blocks_until_the_cpu_signals_it() {
    /// What the submission waits for. Above the semaphore's initial value,
    /// so nothing anywhere has reached it.
    const AWAITED: u64 = 7;
    /// How long the queue is watched for the wait it must be honouring.
    /// Only the "the wait was dropped" direction is timing-dependent, and
    /// that direction cannot fail spuriously: an honoured wait can never
    /// let the fence through, however long this is.
    const HELD: Duration = Duration::from_millis(50);

    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("wait before signal"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("every D3D12 device creates fences");

    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[SemaphoreWait {
                    semaphore,
                    value: AWAITED,
                }],
                signals: &[],
            },
        )
        .expect("a wait on an unsignalled value is accepted, not refused");
    let reserved = device.state().next_fence_value;

    std::thread::sleep(HELD);
    // SAFETY: the device fence is live and `GetCompletedValue` returns a
    // `u64` by value.
    let completed = unsafe { device.inner.fence.GetCompletedValue() };
    assert!(
        completed < reserved,
        "the queue reached fence {completed} while waiting on a semaphore value nothing had \
         signalled, so the Wait was dropped rather than issued"
    );

    device
        .signal_semaphore(semaphore, AWAITED)
        .expect("the CPU side of an ID3D12Fence");
    device
        .wait_idle()
        .expect("the CPU signal released the queue");
    assert_eq!(
        device
            .semaphore_value(semaphore)
            .expect("a timeline has one"),
        AWAITED,
        "the semaphore did not end at the value the CPU signalled"
    );
    device.destroy_semaphore(semaphore);
}

/// **A CPU wait that runs out of time is `Ok(false)`, and a binary semaphore
/// has no CPU side at all.**
///
/// The seam calls a timeout "a normal outcome for a frame-pacing poll, not
/// an error". A backend that answered `Err` there would compile, pass every
/// other test in this file, and turn a pacing poll into a lost device — so
/// this is what separates `WAIT_TIMEOUT` from the failure codes beside it,
/// and it goes red if they are ever folded together.
///
/// The already-reached wait is asserted first for the reason the timeout
/// exists: a `wait_semaphores` that answered `Ok(false)` unconditionally
/// would satisfy the timeout assertion on its own.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_cpu_wait_times_out_as_ok_false_and_a_binary_semaphore_has_no_cpu_side() {
    /// What the semaphore is created holding, so "already reached" is a
    /// value rather than the zero every fence starts at.
    const INITIAL: u64 = 3;
    /// A value nothing will ever signal onto it.
    const NEVER: u64 = INITIAL + 1;
    /// Long enough to be a real wait, short enough not to pace the suite.
    const BUDGET_NS: u64 = 2_000_000;

    let (_instance, device) = open_device();
    let timeline = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("cpu wait"),
            kind: SemaphoreKind::Timeline {
                initial_value: INITIAL,
            },
        })
        .expect("every D3D12 device creates fences");
    assert_eq!(
        device
            .semaphore_value(timeline)
            .expect("a timeline has one"),
        INITIAL,
        "the semaphore did not start at the value it was created with"
    );
    assert!(
        device
            .wait_semaphores(
                &[SemaphoreWait {
                    semaphore: timeline,
                    value: INITIAL,
                }],
                0,
            )
            .expect("a value already reached"),
        "a wait for the value the fence already holds reported a timeout"
    );
    assert!(
        !device
            .wait_semaphores(
                &[SemaphoreWait {
                    semaphore: timeline,
                    value: NEVER,
                }],
                BUDGET_NS,
            )
            .expect("a timeout is not an error"),
        "a value nothing signalled was reported as reached"
    );
    assert!(
        device.wait_semaphores(&[], 0).expect("nothing to wait for"),
        "an empty wait list has nothing left to satisfy"
    );

    // The binary half. It is handed out — the seam requires that of every
    // device — and both CPU-side calls refuse it by name rather than
    // reading the private counter this crate keeps for it.
    let binary = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("binary"),
            kind: SemaphoreKind::Binary,
        })
        .expect("a device with no timeline would still owe one of these");
    let error = device
        .semaphore_value(binary)
        .expect_err("a binary semaphore has no seam-visible value");
    assert!(
        matches!(error, HalError::Unsupported { backend, .. } if backend == BackendKind::Dx12),
        "{error:?}"
    );
    let error = device
        .wait_semaphores(
            &[SemaphoreWait {
                semaphore: binary,
                value: 0,
            }],
            0,
        )
        .expect_err("a binary semaphore is GPU-waitable only");
    assert!(
        matches!(error, HalError::Unsupported { backend, .. } if backend == BackendKind::Dx12),
        "{error:?}"
    );
    device.destroy_semaphore(binary);
    device.destroy_semaphore(timeline);
}

/// **A readback keyed on a caller's timeline observes that timeline**, not
/// the device fence.
///
/// [`ReadbackDesc::after`] is the seam's way of saying "this data is ready
/// when *that* value arrives", and a backend that ignored it and used its
/// own submission counter would answer `Ready` for a buffer nothing had
/// written yet — a wrong picture with a clean log. So the `Pending` half is
/// asserted first, against a value nothing has signalled: without it a
/// backend that answered `Ready` immediately would pass on the second half
/// alone.
///
/// A **binary** semaphore is refused, because it has no CPU-visible value
/// for a poll to compare against.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_readback_keyed_on_a_semaphore_waits_for_that_semaphore() {
    /// What the readback waits for, and what the submission signals.
    const AWAITED: u64 = 6;
    const BYTES: u64 = 4;

    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let target = device
        .create_buffer(&buffer(BYTES, MemoryLocation::HostReadback))
        .expect("a readback buffer");
    let timeline = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("readback after"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("every D3D12 device creates fences");

    let request = device
        .request_readback(&ReadbackDesc {
            label: Some("keyed on a timeline"),
            buffer: target,
            offset: 0,
            size: BYTES,
            after: Some(SemaphoreWait {
                semaphore: timeline,
                value: AWAITED,
            }),
        })
        .expect("a readback of a HostReadback buffer");

    // Nothing has signalled the value, and the device fence is irrelevant —
    // so a backend reading the wrong counter shows up right here.
    let mut out = [POISON; BYTES as usize];
    assert!(
        matches!(
            device.poll_readback(request, &mut out),
            Ok(ReadbackState::Pending)
        ),
        "a readback keyed on an unsignalled timeline reported ready"
    );
    assert_eq!(out, [POISON; BYTES as usize], "a Pending poll wrote bytes");

    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[SemaphoreSignal {
                    semaphore: timeline,
                    value: AWAITED,
                }],
            },
        )
        .expect("a signal-only submission");
    drain(&device, request, BYTES as usize);

    // And a binary semaphore has no value for the poll to read, so it is
    // refused at request time rather than silently keyed on something else.
    let binary = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("readback after"),
            kind: SemaphoreKind::Binary,
        })
        .expect("every device owes one of these");
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: target,
            offset: 0,
            size: BYTES,
            after: Some(SemaphoreWait {
                semaphore: binary,
                value: 1,
            }),
        })
        .expect_err("a binary semaphore has no CPU-visible value");
    assert!(
        matches!(error, HalError::Unsupported { backend, .. } if backend == BackendKind::Dx12),
        "{error:?}"
    );

    device.destroy_readback(request);
    device.destroy_semaphore(binary);
    device.destroy_semaphore(timeline);
    device.destroy_buffer(target);
}

/// **A removed device's readback is the device-lost error, never a frame.**
///
/// `GetCompletedValue` answers `UINT64_MAX` once a device is removed, which
/// is past every value a wait or a poll compares against.
/// `ID3D12Device5::RemoveDevice` removes the device on purpose, and every
/// fence read that decides "finished" is then asked: both kinds of
/// readback, the timeline's value, a CPU wait on it, a query read and an
/// idle. Each must be [`HalError::DeviceLost`] carrying
/// `GetDeviceRemovedReason`'s answer, and the retire sweep must release
/// nothing.
///
/// Without [`sync::fence_reading`] (run 2026-10-02, RX 7900 XTX and WARP)
/// an empty readback came back `Ready`, a sized one and the query read
/// failed in `Map` as [`HalError::Backend`], the timeline read `u64::MAX`,
/// the CPU wait returned `Ok(true)` and the sweep released what was parked.
///
/// **Process-per-test only.** A D3D12 device is a singleton per adapter
/// within a process, so removing this one removes every device a sibling
/// test in the same process opened on the adapter. nextest gives each test
/// a process of its own, which is how `tests/run-dx12-e2e.sh` and CI run
/// this crate; under a shared-process runner this test refuses up front
/// rather than taking its neighbours down with it.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_removed_device_answers_every_fence_read_as_lost() {
    /// The variable nextest sets in each test's environment, and the value
    /// meaning that test has its process to itself.
    const EXECUTION_MODE: (&str, &str) = ("NEXTEST_EXECUTION_MODE", "process-per-test");
    /// What the held submission waits for, which nothing ever signals.
    const GATE: u64 = 1;
    const BYTES: usize = 4;

    assert_eq!(
        std::env::var(EXECUTION_MODE.0).ok().as_deref(),
        Some(EXECUTION_MODE.1),
        "this test removes the adapter's one D3D12 device in this process, which would remove \
         every sibling test's device with it; run it under cargo nextest"
    );
    let (instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let gate = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("never signalled"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("every D3D12 device creates fences");
    let target = readback_buffer(&device, BYTES);
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("read after removal"),
            kind: QueryKind::Timestamp,
            count: 1,
        })
        .expect("a timestamp query set");

    // Held behind a value nothing signals, so the device fence stays short
    // of this submission and the readbacks below are in flight when the
    // device goes.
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
    let request = |after, size: usize| {
        device
            .request_readback(&ReadbackDesc {
                label: Some("in flight at removal"),
                buffer: target,
                offset: 0,
                size: size as u64,
                after,
            })
            .expect("a readback of a HostReadback buffer")
    };
    let keyed = || {
        Some(SemaphoreWait {
            semaphore: gate,
            value: GATE,
        })
    };
    // The empty readbacks come first because they are the ones a removal
    // answered `Ready` before the fence reading was bounded: with no bytes
    // to copy there is no `Map` to fail on the removed device. A sized one
    // failed in `Map` instead, as `HalError::Backend` rather than lost.
    let readbacks = [
        ("of nothing, after the submission", request(None, 0), 0),
        ("of nothing, keyed on the timeline", request(keyed(), 0), 0),
        ("after the submission", request(None, BYTES), BYTES),
        ("keyed on the timeline", request(keyed(), BYTES), BYTES),
    ];
    let mut out = [POISON; BYTES];
    for (what, readback, bytes) in readbacks {
        assert!(
            matches!(
                device.poll_readback(readback, &mut out[..bytes]),
                Ok(ReadbackState::Pending)
            ),
            "the readback {what} was not in flight before the removal"
        );
    }

    // What the layer says from here on is about the removal, which is this
    // test's own doing; what it said about everything before is held to
    // the clean line every other device test is.
    let before = instance.report();
    assert!(
        before.is_clean(),
        "the layer objected before the removal:\n{}",
        before.summary()
    );
    instance.defuse();
    let removable = device
        .inner
        .raw
        .cast::<ID3D12Device5>()
        .expect("ID3D12Device5 is Windows 10 1809's, which every runner has");
    // SAFETY: `removable` is this device's own live interface, and the call
    // takes nothing. Removing the device is the point of the test, and
    // nothing below reads memory the GPU was meant to write.
    unsafe { removable.RemoveDevice() };
    // SAFETY: the device fence is live and `GetCompletedValue` returns a
    // `u64` by value.
    let reading = unsafe { device.inner.fence.GetCompletedValue() };
    assert_eq!(
        reading,
        u64::MAX,
        "Microsoft documents UINT64_MAX as a removed device's fence reading, and it is the \
         reading every check below exists to refuse"
    );

    let lost = |what: &str, result: Result<String, HalError>| match result {
        Err(HalError::DeviceLost(text)) => assert!(
            text.contains("GetDeviceRemovedReason"),
            "{what} on a removed device did not say why: {text}"
        ),
        other => panic!("{what} on a removed device answered {other:?}, not DeviceLost"),
    };
    for (what, readback, bytes) in readbacks {
        lost(
            &format!("the readback {what}"),
            device
                .poll_readback(readback, &mut out[..bytes])
                .map(|state| format!("{state:?}")),
        );
        assert_eq!(
            out, [POISON; BYTES],
            "a poll of a removed device wrote bytes"
        );
    }
    lost(
        "semaphore_value",
        device.semaphore_value(gate).map(|value| value.to_string()),
    );
    lost(
        "wait_semaphores",
        device
            .wait_semaphores(
                &[SemaphoreWait {
                    semaphore: gate,
                    value: GATE,
                }],
                0,
            )
            .map(|waited| waited.to_string()),
    );
    let mut results = [0u64; 1];
    lost(
        "query_results",
        device
            .query_results(set, 0, &mut results)
            .map(|()| format!("{results:?}")),
    );
    lost("wait_idle", device.wait_idle().map(|()| "Ok".to_string()));

    for (_, readback, _) in readbacks {
        device.destroy_readback(readback);
    }
    device.destroy_query_set(set);
    device.destroy_buffer(target);
    // Parked behind the held submission, and the sweep that follows must
    // not release it on the word of a fence nothing signalled.
    let parked = device.state().retire.pending();
    device.destroy_semaphore(gate);
    assert_eq!(
        device.state().retire.pending(),
        parked + 1,
        "a removed device's retire sweep released what was parked"
    );
}

/// **A timeline signal that does not move forwards is refused**, because the
/// alternative is a caller asleep for good.
///
/// `ID3D12CommandQueue::Signal` will happily set a fence backwards, and
/// nothing in D3D12 reports it: every waiter past the higher value simply
/// never wakes, on a queue that is otherwise healthy. So the check is here,
/// and it is [`HalError::InvalidDescriptor`] — the value is a field the
/// caller can correct — which is the answer `crcbl-mtl` gives too.
///
/// The second half is the one that is easy to miss: two signals on the same
/// semaphore in **one** `SubmitInfo` have to be checked against each other,
/// not only against what the semaphore already holds.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_timeline_signal_that_does_not_move_forwards_is_refused() {
    const INITIAL: u64 = 4;

    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let timeline = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("monotonic"),
            kind: SemaphoreKind::Timeline {
                initial_value: INITIAL,
            },
        })
        .expect("every D3D12 device creates fences");

    for value in [INITIAL, INITIAL - 1] {
        let error = device
            .submit(
                queue,
                &SubmitInfo {
                    command_buffers: &[],
                    waits: &[],
                    signals: &[SemaphoreSignal {
                        semaphore: timeline,
                        value,
                    }],
                },
            )
            .expect_err("a timeline only moves forwards");
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "signalling {value} over {INITIAL}: {error:?}"
        );
    }

    // Two signals in one submission, the second no higher than the first.
    let error = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[
                    SemaphoreSignal {
                        semaphore: timeline,
                        value: INITIAL + 2,
                    },
                    SemaphoreSignal {
                        semaphore: timeline,
                        value: INITIAL + 1,
                    },
                ],
            },
        )
        .expect_err("the second signal is behind the first one in the same submission");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    // Nothing was submitted, so the floor never moved and the value the
    // refused pair started with is still available.
    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[SemaphoreSignal {
                    semaphore: timeline,
                    value: INITIAL + 2,
                }],
            },
        )
        .expect("a signal above everything submitted so far");
    device.wait_idle().expect("idle");
    assert_eq!(
        device
            .semaphore_value(timeline)
            .expect("a timeline has one"),
        INITIAL + 2
    );
    device.destroy_semaphore(timeline);
}
