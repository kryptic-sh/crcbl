//! The device tests of the D3D12 backend.

mod cluster;
mod commands;
mod compute_probe;
mod copies;
mod harness;
mod mesh;
mod raster;
mod resources;

use super::*;
use crcbl_core::Handle;
use crcbl_hal::{
    Barriers, BindGroupLayoutEntry, BindingFlags, BindingKind, BindingResource, BufferCopy,
    BufferImageCopy, BufferUsage, ClearValue, ColorAttachment, ColorTargetState, CompareOp,
    CompositeAlpha, ComputePassDesc, DrawIndirect, DrawIndirectCount, Extent3d, Features,
    FilterMode, ImageAspect, ImageBarrier, ImageCopy, ImageSubresourceLayers, ImageViewType,
    IndexFormat, Instance, LoadOp, MultisampleState, Offset3d, PresentMode, PrimitiveState,
    QueryKind, Rect2d, RenderPassDesc, ResourceState, SemaphoreKind, SemaphoreSignal,
    SemaphoreWait, ShaderEntry, ShaderStages, StoreOp,
};

use crate::instance::tests::{desc as device_desc, open as open_instance, pinned_adapter};
use windows::Win32::Graphics::Direct3D12::ID3D12Device5;

use compute_probe::*;
use harness::*;
pub(crate) use harness::{POISON, drain, open_device, readback_buffer};

/// A group bound many times in one encoder hands over its references once,
/// and a later bind hands over only what an `update_bind_group` added.
///
/// The first half is the cost: a frame that binds one group over and over
/// used to clone the group's whole reference list on every bind, and
/// the count the device hands the encoder is what would move if it did
/// again. The second half is the lifetime contract the saving must not
/// cost: a resource written into the group after its first bind is named
/// by the second, so the encoder has to hold it too — which it would not if
/// "already bound" meant "skip" rather than "skip what is already held".
/// Both buffers and the group are destroyed before the submission, so the
/// clean drain afterwards is the encoder's references at work.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_group_bound_repeatedly_is_retained_once_and_an_update_is_retained_too() {
    const BINDS: usize = 8;

    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let storage = |label| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: 256,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a storage buffer")
    };
    let first = storage("crcbl-dx12 first bound buffer");
    let second = storage("crcbl-dx12 buffer written by an update");
    let raw = |buffer| device.inner.buffer(buffer).expect("a live buffer").raw;
    let (first_raw, second_raw) = (raw(first), raw(second));

    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("crcbl-dx12 one storage buffer"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::COMPUTE,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
                count: 1,
                flags: BindingFlags::empty(),
            }],
        })
        .expect("one read-only storage buffer");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("crcbl-dx12 one storage buffer"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");
    let entry = |buffer| BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::whole_buffer(buffer),
    };
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("crcbl-dx12 rebound group"),
            layout: set_layout,
            entries: &[entry(first)],
            variable_count: None,
        })
        .expect("a bind group over the first buffer");

    let mut encoder = Dx12CommandEncoder::new(
        Arc::clone(&device.inner),
        &CommandEncoderDesc {
            label: Some("crcbl-dx12 rebinding encoder"),
            queue,
        },
    );
    encoder.begin_compute_pass(&ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: None,
    });
    for _ in 0..BINDS {
        encoder.bind_group(0, group, &[], pipeline_layout);
    }
    assert_eq!(
        encoder.group_references(),
        1,
        "{BINDS} binds of a one-resource group took more than one reference"
    );
    assert!(encoder.holds(&first_raw), "the bound buffer is not held");

    device
        .update_bind_group(group, &[entry(second)])
        .expect("the group's one binding rewritten");
    for _ in 0..BINDS {
        encoder.bind_group(0, group, &[], pipeline_layout);
    }
    assert_eq!(
        encoder.group_references(),
        2,
        "a bind after the update must take the one reference it added, once"
    );
    assert!(
        encoder.holds(&second_raw),
        "the buffer the update wrote is named by the later binds and must be held"
    );
    assert!(
        encoder.holds(&first_raw),
        "the first buffer is still named by the earlier binds"
    );
    encoder.end_compute_pass();

    device.destroy_bind_group(group);
    device.destroy_buffer(first);
    device.destroy_buffer(second);
    drop((first_raw, second_raw));
    let buffer = Box::new(encoder)
        .finish()
        .unwrap_or_else(|error| panic!("stage=finish: {error:?}"));
    device
        .submit(queue, &SubmitInfo::new(&[buffer]))
        .unwrap_or_else(|error| panic!("stage=submit: {error:?}"));
    device.destroy_command_buffer(buffer);
    device
        .wait_idle()
        .unwrap_or_else(|error| panic!("stage=wait_idle: {error:?}"));
    assert_eq!(
        device.state().retire.pending(),
        0,
        "the retire queue held references past an idle device, so it leaks"
    );

    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(set_layout);
}

/// **A command buffer still holding a back buffer is named; one holding
/// only other resources is not.**
///
/// The resources are real, because the property is about COM identity:
/// all four buffers share one description, so a check that compared what
/// the resources *are* rather than which object they are would refuse
/// every list here. The refused case puts its back buffer second in the
/// second list, behind a list and an entry that must both be passed over,
/// and has a later list holding the other back buffer — so the handle the
/// message names is the first holder, not the last or the only one.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_resize_is_refused_naming_the_command_buffer_that_holds_a_back_buffer() {
    let (_instance, device) = open_device();
    let buffer = |label| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: 256,
                usage: BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a buffer")
    };
    let handles = [
        buffer("crcbl-dx12 stand-in back buffer 0"),
        buffer("crcbl-dx12 stand-in back buffer 1"),
        buffer("crcbl-dx12 unrelated buffer 0"),
        buffer("crcbl-dx12 unrelated buffer 1"),
    ];
    let [back_0, back_1, other_0, other_1] =
        handles.map(|handle| device.inner.buffer(handle).expect("a live buffer").raw);
    let back_buffers = [back_0.clone(), back_1.clone()];
    let command_buffer =
        |bits| -> CommandBufferHandle { Handle::from_bits(bits).expect("a non-zero generation") };
    let (first, holder, later) = (
        command_buffer(0x1_0000_0001),
        command_buffer(0x1_0000_0002),
        command_buffer(0x1_0000_0003),
    );

    swapchain::check_back_buffers_released(&back_buffers, [])
        .expect("no command buffers hold nothing");
    swapchain::check_back_buffers_released(
        &back_buffers,
        [
            (first, &[][..]),
            (holder, &[other_0.clone()][..]),
            (later, &[other_1.clone(), other_0.clone()][..]),
        ],
    )
    .expect("lists holding only other resources leave the back buffers free");

    let error = swapchain::check_back_buffers_released(
        &back_buffers,
        [
            (first, &[other_0.clone()][..]),
            (holder, &[other_1.clone(), back_1.clone()][..]),
            (later, &[back_0.clone()][..]),
        ],
    )
    .expect_err("a list holding a back buffer must refuse the resize");
    let HalError::InvalidDescriptor(message) = &error else {
        panic!("a held back buffer is a caller's descriptor problem: {error:?}");
    };
    let named = |handle: CommandBufferHandle| message.contains(&format!("{:#x}", handle.to_bits()));
    assert!(named(holder), "the first holder is not named: {message}");
    assert!(
        !named(first) && !named(later),
        "a handle other than the first holder is named: {message}"
    );
    assert!(
        message.contains("destroy_command_buffer"),
        "the message does not say what to do: {message}"
    );

    drop((back_buffers, back_0, back_1, other_0, other_1));
    for handle in handles {
        device.destroy_buffer(handle);
    }
}

/// The device opens, says which backend it is, and has exactly the queue
/// this backend creates.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_device_reports_dx12_and_one_graphics_queue() {
    let (_instance, device) = open_device();
    assert_eq!(device.backend(), BackendKind::Dx12);
    assert!(
        device.queue(QueueKind::Graphics).is_some(),
        "every device creates a DIRECT queue"
    );
    assert!(
        device.queue(QueueKind::Compute).is_none(),
        "no COMPUTE queue is created while ASYNC_COMPUTE_QUEUE is unreported"
    );
    assert!(device.queue(QueueKind::Transfer).is_none());
    // A queue handle is per device, not per process.
    let (_second_instance, other) = open_device();
    assert_ne!(
        device.queue(QueueKind::Graphics),
        other.queue(QueueKind::Graphics),
        "two devices must not issue the same queue handle"
    );
}

/// `caps` is the adapter's caps: D3D12 enables nothing and disables nothing,
/// so a device that reported less than its adapter would be lying about
/// hardware it can use.
///
/// **Every limit, with nothing normalised.** The timestamp clock's rate used
/// to be the one exception — an adapter has no queue to ask
/// `GetTimestampFrequency` — and it no longer crosses the seam at all, so
/// there is no field to exclude and this compares the whole struct.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_device_caps_match_the_adapter_they_came_from() {
    let instance = open_instance();
    let adapter = pinned_adapter(&instance);
    let info = instance
        .adapters()
        .into_iter()
        .find(|info| info.id == adapter)
        .expect("the pin resolved against this same enumeration");
    let caps = instance
        .adapter_caps(info.id)
        .expect("the pinned adapter opens");
    let device = instance
        .open_device(&device_desc(adapter))
        .expect("a D3D12 device opens with no required features");
    assert_eq!(device.caps().features, caps.features);
    assert!(
        caps.features.contains(Features::TIMESTAMP_QUERY),
        "an adapter that stopped reporting timestamps would make every timestamp \
         assertion in this suite vacuous: {:?}",
        caps.features
    );
    assert_eq!(device.caps().limits, caps.limits);
}

/// A device is granted only what it asked for, though D3D12 enables
/// nothing: asked for timestamps alone it reports timestamps alone, with
/// the limits of a device that has nothing else, and asked for nothing it
/// reports nothing.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_device_reports_only_what_it_asked_for() {
    let instance = open_instance();
    let adapter = pinned_adapter(&instance);
    let caps = instance
        .adapter_caps(adapter)
        .expect("the pinned adapter opens");
    assert!(
        caps.features.contains(Features::DESCRIPTOR_INDEXING),
        "an adapter with no bindless would make the limits half vacuous: {:?}",
        caps.features
    );
    for asked in [Features::TIMESTAMP_QUERY, Features::empty()] {
        let device = instance
            .open_device(&DeviceDesc {
                optional_features: asked,
                ..device_desc(adapter)
            })
            .expect("a D3D12 device opens with no required features");
        assert_eq!(device.caps().features, asked);
        assert_eq!(device.caps().limits, adapter::limits_of(asked));
        assert_ne!(
            device.caps().limits.max_bindless_descriptors,
            caps.limits.max_bindless_descriptors,
            "bindless was not asked for, so its limit is the floor's"
        );
    }
}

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

/// **The entry points that crossed over must never answer `Unsupported`
/// again.**
///
/// This is the half that rots. The test above asserts that what this backend
/// refuses still refuses; without its inverse, an entry point that was
/// implemented and then *regressed* to a refusal — a merge that reverted a
/// match arm, a refactor that reinstated a stub — would go on passing every
/// test in this file. `crcbl-mtl` added this after exactly that happened.
///
/// Each call below is given deliberately bad arguments, because the claim is
/// not that they succeed: it is that they now *diagnose*. A stale handle is
/// [`HalError::InvalidHandle`], a descriptor D3D12 cannot express is
/// [`HalError::InvalidDescriptor`], an artifact it cannot use is
/// [`HalError::ShaderCompilation`] — and none of them is
/// [`HalError::Unsupported`].
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn the_entry_points_that_landed_never_answer_unsupported_again() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    let landed: Vec<(&str, HalError)> = vec![
        (
            "shader modules",
            device
                .create_shader_module(&ShaderModuleDesc {
                    label: Some("nothing.slang"),
                    ..ShaderModuleDesc::default()
                })
                .expect_err("a descriptor with no artifact is not a shader"),
        ),
        (
            "bind group layouts",
            device
                .create_bind_group_layout(&BindGroupLayoutDesc {
                    label: None,
                    entries: &[BindGroupLayoutEntry {
                        binding: 0,
                        visibility: ShaderStages::ALL,
                        kind: BindingKind::UniformBuffer { dynamic: true },
                        // A dynamic binding is one root descriptor, so an
                        // array of them has nothing to offset per element.
                        count: 4,
                        flags: BindingFlags::empty(),
                    }],
                })
                .expect_err("a root descriptor is not an array"),
        ),
        (
            "pipeline layouts",
            device
                .create_pipeline_layout(&PipelineLayoutDesc {
                    label: None,
                    bind_group_layouts: &[unissued()],
                    push_constants: None,
                })
                .expect_err("that bind group layout was never issued"),
        ),
        (
            "bind groups",
            device
                .create_bind_group(&BindGroupDesc {
                    label: None,
                    layout: unissued(),
                    entries: &[],
                    variable_count: None,
                })
                .expect_err("that bind group layout was never issued"),
        ),
        (
            "bind group updates",
            device
                .update_bind_group(
                    unissued(),
                    &[BindGroupEntry {
                        binding: 0,
                        array_index: 0,
                        resource: BindingResource::Sampler(unissued()),
                    }],
                )
                .expect_err("that sampler was never issued"),
        ),
        (
            "graphics pipelines",
            device
                .create_graphics_pipeline(&GraphicsPipelineDesc {
                    label: None,
                    layout: unissued(),
                    vertex: ShaderEntry {
                        module: unissued(),
                        entry_point: "vertexMain",
                    },
                    fragment: None,
                    primitive: PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: MultisampleState::default(),
                    color_targets: &[],
                })
                .expect_err("that pipeline layout was never issued"),
        ),
        (
            // The last `Device` call to arrive, and the one whose regression
            // this list would otherwise not catch: a `create_mesh_pipeline`
            // reverted to a refusal answers `Unsupported` for a descriptor
            // that is merely wrong, which is what every entry here rules out.
            "mesh pipelines",
            device
                .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
                    label: None,
                    layout: unissued(),
                    task: None,
                    task_workgroup_size: [1, 1, 1],
                    mesh: ShaderEntry {
                        module: unissued(),
                        entry_point: "meshMain",
                    },
                    mesh_workgroup_size: [1, 1, 1],
                    fragment: None,
                    primitive: PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: MultisampleState::default(),
                    color_targets: &[],
                })
                .expect_err("that pipeline layout was never issued"),
        ),
        (
            "compute pipelines",
            device
                .create_compute_pipeline(&ComputePipelineDesc {
                    label: None,
                    layout: unissued(),
                    compute: ShaderEntry {
                        module: unissued(),
                        entry_point: "computeMain",
                    },
                    workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
                })
                .expect_err("that pipeline layout was never issued"),
        ),
        (
            "semaphore waits",
            device
                .wait_semaphores(
                    &[SemaphoreWait {
                        semaphore: unissued(),
                        value: 1,
                    }],
                    0,
                )
                .expect_err("that semaphore was never issued"),
        ),
        (
            "query sets",
            device
                .create_query_set(&QuerySetDesc {
                    label: None,
                    kind: QueryKind::Timestamp,
                    count: 0,
                })
                .expect_err("a set of no queries is not a query heap"),
        ),
        (
            "query reads",
            device
                .query_results(unissued(), 0, &mut [0u64; 1])
                .expect_err("that query set was never issued"),
        ),
    ];
    assert!(!landed.is_empty(), "nothing to check");
    for (what, error) in &landed {
        assert!(
            !matches!(error, HalError::Unsupported { .. }),
            "{what} answered Unsupported, so the slice regressed to a refusal: {error:?}"
        );
    }

    type Landed = (&'static str, fn(&mut dyn CommandEncoder));
    let recording: &[Landed] = &[
        ("graphics pipelines", |encoder| {
            encoder.bind_graphics_pipeline(unissued());
        }),
        ("bind groups", |encoder| {
            encoder.bind_group(0, unissued(), &[], unissued());
        }),
        ("push constants", |encoder| {
            encoder.push_constants(ShaderStages::ALL, 0, &[0u8; 4], unissued());
        }),
        ("draws", |encoder| encoder.draw(0..3, 0..1)),
        // Both mesh draws, because they are two entry points and either
        // could regress to a refusal on its own. Each refuses here for the
        // reason the plain draw above does — no pipeline is bound — which is
        // an `InvalidDescriptor` and not an `Unsupported`.
        ("mesh draws", |encoder| encoder.draw_mesh_tasks(1, 1, 1)),
        ("indirect mesh draws", |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args: unissued(),
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        }),
        // The buffer clear, and the one this list would otherwise not catch
        // regressing: a `clear_buffer` reverted to a refusal would answer
        // `Unsupported` for a handle that is merely dead. **This backend
        // now refuses no command at all** — the non-zero fill was the last
        // one it chose, and it went when the seam dropped the value, so the
        // test that held the refusals has no subject left and is gone.
        ("buffer clears", |encoder| {
            encoder.clear_buffer(unissued(), 0, 4);
        }),
        ("image-to-image copies", |encoder| {
            let layers = ImageSubresourceLayers {
                aspect: ImageAspect::COLOR,
                mip: 0,
                base_layer: 0,
                layer_count: 1,
            };
            encoder.copy_image_to_image(&ImageCopy {
                src: unissued(),
                src_subresource: layers,
                src_offset: Offset3d::default(),
                dst: unissued(),
                dst_subresource: layers,
                dst_offset: Offset3d::default(),
                extent: Extent3d::d2(1, 1),
            });
        }),
        // Each opens the pass first, because the scope is what decides the
        // bind point and a compute command outside one is a descriptor
        // error rather than a handle one — which would pass this test
        // without ever reaching the code it is about.
        ("compute pipelines", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.bind_compute_pipeline(unissued());
        }),
        ("dispatches", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.dispatch(1, 1, 1);
        }),
        ("indirect dispatches", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.dispatch_indirect(unissued(), 0);
        }),
        // All three query verbs, because `reset_query_set` records no
        // command at all: it must still resolve the handle, or the seam
        // suite's "reset it through a submitted command buffer" check would
        // pass against a set this device never issued.
        ("query resets", |encoder| {
            encoder.reset_query_set(unissued(), 0..1);
        }),
        ("pass timestamps", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: Some(crcbl_hal::PassTimestampWrites {
                    set: unissued(),
                    beginning_of_pass: 0,
                    end_of_pass: 1,
                }),
                statistics_writes: None,
            });
            encoder.end_compute_pass();
        }),
        ("query resolves", |encoder| {
            encoder.resolve_query_set(unissued(), 0..1, unissued(), 0);
        }),
    ];
    assert!(!recording.is_empty(), "nothing to check");
    for (what, record) in recording {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully against handles nothing issued");
        };
        assert!(
            !matches!(error, HalError::Unsupported { .. }),
            "{what} answered Unsupported, so the slice regressed to a refusal: {error:?}"
        );
    }
}

/// **Every presentation entry point refuses a handle nothing issued as a
/// dead handle, and never as `OutOfDate` or `Lost`.**
///
/// This is what the slice's four refusals were protecting, restated for a
/// slice that has landed. The refusals themselves are gone — the calls
/// work now — but the property underneath them was never about `Unsupported`
/// as such. It was that **the refusal has to arrive before any handle is
/// resolved into a real object, and it must not be a surface condition**:
/// a call that panicked instead of returning looks the same as one nobody
/// tested, and a dead handle miscast as [`SurfaceError::OutOfDate`] would
/// put a render loop into an unending reconfigure, reconfiguring a
/// swapchain that does not exist.
///
/// So the same five calls are made with the same unissued handles, and the
/// answer demanded is [`HalError::InvalidHandle`] naming the kind. Every
/// handle carries no device tag at all, which is the case
/// `crate::handle`'s `local` separates from another device's — so none of
/// them can resolve, whatever this device has created.
///
/// `wait_until_presented` is in the list and answers `Err` rather than the
/// seam's immediate `Ok(())`: that answer is for an *id* with no record,
/// not for a swapchain handle that never existed, and collapsing the two
/// would make a caller's typo indistinguishable from a frame already shown.
///
/// Red the moment any of them answers `OutOfDate`, `Lost`, `Timeout` or
/// `Unsupported`, and red if one starts resolving a handle it should not.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn the_presentation_entry_points_refuse_a_dead_handle_and_never_as_out_of_date() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let swapchain = SwapchainDesc {
        label: Some("crcbl-dx12 test swapchain"),
        surface: unissued(),
        format: Format::Bgra8UnormSrgb,
        extent: (320, 200),
        image_count: 3,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };

    let refusals: Vec<(&str, &str, SurfaceError)> = vec![
        (
            "swapchain creation",
            "surface",
            device
                .create_swapchain(&swapchain)
                .expect_err("no instance issued that surface"),
        ),
        (
            "swapchain reconfiguration",
            "surface",
            device
                .reconfigure_swapchain(unissued(), &swapchain)
                .expect_err("nor for a reconfigure"),
        ),
        (
            "acquire",
            "swapchain",
            device
                .acquire_next_frame(unissued())
                .expect_err("no device issued that swapchain"),
        ),
        (
            "present",
            "swapchain",
            device
                .present(
                    queue,
                    &PresentInfo {
                        swapchain: unissued(),
                        waits: &[],
                        present_id: Some(1),
                    },
                )
                .expect_err("there is nothing to present"),
        ),
        (
            "present wait",
            "swapchain",
            device
                .wait_until_presented(unissued(), 1, Duration::from_millis(1))
                .expect_err("a dead handle is not an id with no record"),
        ),
    ];
    assert!(!refusals.is_empty(), "nothing to check");
    for (what, kind, error) in &refusals {
        let SurfaceError::Hal(hal) = error else {
            panic!("{what}: a dead handle is not a surface condition: {error:?}");
        };
        assert!(
            matches!(hal, HalError::InvalidHandle { kind: named, .. } if named == kind),
            "{what}: expected a dead {kind}, got {hal:?}"
        );
        // `SurfaceError::Hal` is transparent, so the error's own words are
        // what a caller prints. A wrapper that swallowed them would leave
        // the caller with a message naming nothing at all.
        let text = error.to_string();
        assert!(text.contains(kind), "{what}: {text}");
    }
}

/// **An offscreen ring reconfigured into another format it is offered in
/// is rebuilt in that format, and in the first one again on the way
/// back.**
///
/// Each acquire is checked in three places that must agree: the image
/// table's record (what the encoder resolves), the view's record (what a
/// render pass is checked against), and the `ID3D12Resource` D3D12 actually
/// created. Red when the replacement images are built in the old format —
/// all three still say `Rgba8Unorm` after the first reconfigure — and red
/// when a format change is refused again, at the reconfigure itself. The
/// two formats differ in texel size as well as name, so a resource that
/// kept its old layout cannot pass as the new one.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_offscreen_ring_reconfigures_into_another_offered_format_and_back() {
    let (instance, device) = open_device();
    let adapter = pinned_adapter(&instance);
    // SAFETY: `Offscreen` names no platform object, so there is nothing
    // here that could dangle and nothing that has to outlive the surface.
    let surface = unsafe { instance.create_surface(&crcbl_core::SurfaceTarget::Offscreen) }
        .expect("an offscreen surface needs no window");
    let caps = instance
        .surface_caps(surface, adapter)
        .expect("a live offscreen surface on a real adapter");
    let (first, second) = (Format::Rgba8Unorm, Format::Rgba16Float);
    assert!(
        caps.formats.contains(&first) && caps.formats.contains(&second),
        "the ring must offer both formats this test moves between: {:?}",
        caps.formats
    );
    let ring = |format| SwapchainDesc {
        label: Some("crcbl-dx12 test ring changing format"),
        surface,
        format,
        extent: (64, 4),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device
        .create_swapchain(&ring(first))
        .expect("a ring of plain images");

    let assert_ring_in = |format: Format, stage: &str| {
        let frame = device
            .acquire_next_frame(swapchain)
            .unwrap_or_else(|error| panic!("stage={stage}-acquire: {error}"));
        let image = device
            .inner
            .image(frame.image)
            .unwrap_or_else(|error| panic!("stage={stage}-image: {error}"));
        assert_eq!(image.format, format, "stage={stage}: the image's record");
        // SAFETY: `image.raw` is a live resource this device created and
        // holds a reference to; `GetDesc` reads it and returns by value.
        let created = unsafe { image.raw.GetDesc() }.Format;
        assert_eq!(
            created,
            conv::dxgi_format(format),
            "stage={stage}: the resource D3D12 created"
        );
        let view = device
            .inner
            .color_attachment(frame.view)
            .unwrap_or_else(|error| panic!("stage={stage}-view: {error}"));
        assert_eq!(
            view.attached.format, format,
            "stage={stage}: the view's record"
        );
    };

    assert_ring_in(first, "created");
    device
        .reconfigure_swapchain(swapchain, &ring(second))
        .expect("a format the ring is offered in is a reconfigure, not a refusal");
    assert_ring_in(second, "reformatted");
    device
        .reconfigure_swapchain(swapchain, &ring(first))
        .expect("and back again");
    assert_ring_in(first, "restored");

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
    device.wait_idle().expect("the queue drains");
}

/// A present whose `waits` name a semaphore is refused on the semaphore,
/// because `acquire_next_frame` hands none out.
///
/// The seam's implicit-acquire shape means a conforming caller splices an
/// empty slice here, so anything in it is either a handle no device issued
/// or a semaphore this swapchain never gave out — and the answer has to say
/// *semaphore*, not "swapchain", or a caller reading the message goes
/// looking at the wrong object. Asserted with the swapchain handle
/// deliberately left unissued too: the semaphore is checked first.
///
/// **Both cases are asserted, because `create_semaphore` landed.** A live
/// handle here used to be impossible; now it is not, and answering
/// `InvalidHandle` for a semaphore the caller is holding would send them
/// looking for a lifetime bug that is not there.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_present_with_a_semaphore_is_refused_on_the_semaphore() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let error = device
        .present(
            queue,
            &PresentInfo {
                swapchain: unissued(),
                waits: &[unissued()],
                present_id: None,
            },
        )
        .expect_err("no semaphore was ever issued");
    let SurfaceError::Hal(hal) = error else {
        panic!("a dead semaphore is not a surface condition: {error:?}");
    };
    assert!(
        matches!(hal, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{hal:?}"
    );

    let binary = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("present wait"),
            kind: SemaphoreKind::Binary,
        })
        .expect("every D3D12 device creates fences");
    let error = device
        .present(
            queue,
            &PresentInfo {
                swapchain: unissued(),
                waits: &[binary],
                present_id: None,
            },
        )
        .expect_err("this swapchain hands out no present semaphore");
    let SurfaceError::Hal(hal) = error else {
        panic!("a misplaced semaphore is not a surface condition: {error:?}");
    };
    assert!(matches!(hal, HalError::InvalidDescriptor(_)), "{hal:?}");
    assert!(hal.to_string().contains("semaphore"), "{hal}");
    device.destroy_semaphore(binary);
}

/// **`Features::PRESENT_FEEDBACK` is reported, and the seam's immediate
/// answers do not depend on a swapchain existing.**
///
/// The flag is read once at device open, before any swapchain — which is
/// the whole reason a per-swapchain capability has to be answered at device
/// level — so this is where the claim is checked. `crcbl_dx12::adapter`
/// argues why it is unconditional here where `crcbl-vk` has to probe.
///
/// Red when the flag stops being reported, and red if it ever creeps into
/// [`Features::GPU_DRIVEN`], which it must not: the seam says a device without
/// present feedback renders the same frames.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn every_device_reports_present_feedback_and_it_is_not_a_gpu_driven_flag() {
    let (_instance, device) = open_device();
    assert!(
        device.caps().features.contains(Features::PRESENT_FEEDBACK),
        "every D3D12 machine can create a waitable swapchain: {:?}",
        device.caps().features
    );
    assert!(
        !Features::GPU_DRIVEN.contains(Features::PRESENT_FEEDBACK),
        "pacing is not part of the GPU-driven bundle"
    );
}

/// **A handle that cannot resolve is not the same answer as a slice that has
/// not landed**, and these are the two entry points that say so.
///
/// The crate docs draw the line: `Unsupported` for a call this backend has
/// not written, and [`HalError::InvalidHandle`] for anything it can genuinely
/// diagnose. `query_results` and `semaphore_value` are on the far side of it
/// — they take a handle nothing issued, so "you handed me something that
/// never resolved" is both true and more useful than "the query slice is not
/// here".
///
/// Asserted beside `create_pipeline_layout`, which refuses the other way,
/// because the claim is about the difference: a backend that answered
/// `Unsupported` everywhere would pass either assertion alone.
/// `create_semaphore` and `create_query_set` both used to stand on the
/// `Unsupported` side and now *succeed*, so they are here as the third
/// answer — calls that landed, checked here so the pair above cannot quietly
/// become a rule about one call each.
///
/// **The `Unsupported` half of that contrast is no longer a `Device` call.**
/// `create_mesh_pipeline` was the last one and the mesh slice took it: it now
/// resolves its descriptor, so it is asserted below as a *handle* diagnosis
/// like the two above. What still answers `Unsupported` is the encoder's
/// buffer fill with a **non-zero** value — the zero fill lands — and
/// [`the_commands_this_backend_refuses_still_refuse_and_name_themselves`]
/// is where that is checked.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_query_set_and_a_semaphore_handle_refuse_as_unresolvable_not_as_unimplemented() {
    let (_instance, device) = open_device();

    // Poisoned, so "left untouched" is distinguishable from "written with
    // the zeros a timestamp-less device is allowed to report".
    let mut results = [u64::MAX; 2];
    let error = device
        .query_results(unissued(), 0, &mut results)
        .expect_err("no query set was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "query set"),
        "{error:?}"
    );
    assert_eq!(
        results,
        [u64::MAX; 2],
        "a refused query wrote results anyway: {results:?}"
    );

    let error = device
        .semaphore_value(unissued())
        .expect_err("no semaphore was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );

    // **This block used to assert the opposite, and the mesh slice is why it
    // changed.** It read `create_mesh_pipeline` as the unarrived-slice side
    // of the contrast — `Unsupported` rather than blaming the caller's
    // handle — and said in as many words that "a backend that resolved them
    // first would answer `InvalidHandle` and fail this". That is now the
    // correct answer rather than a failure: the call packs a real pipeline
    // state stream, so it diagnoses its descriptor, and the layout is the
    // first handle it resolves. Asserting the kind rather than only the
    // variant is what keeps this a statement about *which* handle was looked
    // at first, so a reordering has to be a deliberate edit here.
    let error = device
        .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
            label: None,
            layout: unissued(),
            task: None,
            task_workgroup_size: [1, 1, 1],
            mesh: ShaderEntry {
                module: unissued(),
                entry_point: "meshMain",
            },
            mesh_workgroup_size: [1, 1, 1],
            fragment: None,
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
        .expect_err("every handle in that descriptor was unissued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "pipeline layout"),
        "{error:?}"
    );

    // The `Unsupported` side of the contrast still exists — the binary
    // semaphore's CPU-side calls, which
    // `a_cpu_wait_times_out_as_ok_false_and_a_binary_semaphore_has_no_cpu_side`
    // asserts by name — and this comment is the pointer that stops the pair
    // being read as "this backend answers `InvalidHandle` to everything".

    // And the third answer, on the two calls that used to be on the
    // `Unsupported` side: they create the object, and the handle dies with
    // it rather than resolving to whatever takes its slot next.
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("unresolvable-handle probe"),
            kind: QueryKind::Timestamp,
            count: 1,
        })
        .expect("every D3D12 device creates timestamp query heaps");
    device.destroy_query_set(set);
    let error = device
        .query_results(set, 0, &mut results)
        .expect_err("that query set was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "query set"),
        "{error:?}"
    );

    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("unresolvable-handle probe"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("every D3D12 device creates fences");
    device.destroy_semaphore(semaphore);
    // And the handle is dead afterwards rather than resolving to whatever
    // takes its slot next, which is the whole of what `destroy` means here.
    let error = device
        .semaphore_value(semaphore)
        .expect_err("that semaphore was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );

    // **The three entry points that now take a semaphore they cannot get.**
    // `submit` and `request_readback` both work, so neither may answer
    // `Unsupported` — the caller handed over a handle, and no device issued
    // it. Answering "the semaphore slice is not here" would send a reader
    // looking for a missing feature instead of a dead handle.
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let wait = SemaphoreWait {
        semaphore: unissued(),
        value: 1,
    };
    let error = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[wait],
                signals: &[],
            },
        )
        .expect_err("no semaphore was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );
    let error = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[SemaphoreSignal {
                    semaphore: unissued(),
                    value: 1,
                }],
            },
        )
        .expect_err("no semaphore was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );
    let readback = device
        .create_buffer(&buffer(TARGET_BYTES as u64, MemoryLocation::HostReadback))
        .expect("a readback buffer");
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 4,
            after: Some(wait),
        })
        .expect_err("ReadbackDesc::after names a semaphore nothing issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );

    // A readback handle nothing issued is unresolvable too, and the poll
    // must leave the output alone rather than write the zeros a caller would
    // read as data.
    let mut poisoned = [POISON; 4];
    let error = device
        .poll_readback(unissued(), &mut poisoned)
        .expect_err("no readback was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "readback"),
        "{error:?}"
    );
    assert_eq!(poisoned, [POISON; 4], "a refused poll wrote to the output");
    device.destroy_buffer(readback);
}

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
    // `run` waits for the queue, so this set's only submission has retired
    // before anything below is queued.
    run(&device, |encoder| {
        encoder.reset_query_set(set, 0..TIMED_QUERIES);
        encoder.begin_compute_pass(&ComputePassDesc {
            label: Some("timed"),
            timestamp_writes: Some(crcbl_hal::PassTimestampWrites {
                set,
                beginning_of_pass: 0,
                end_of_pass: 1,
            }),
            statistics_writes: None,
        });
        encoder.end_compute_pass();
    });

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
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-dx12 gated timed pass"),
        queue,
    });
    encoder.reset_query_set(set, 0..TIMED_QUERIES);
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("timed"),
        timestamp_writes: Some(crcbl_hal::PassTimestampWrites {
            set,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        statistics_writes: None,
    });
    encoder.end_compute_pass();
    let buffer = encoder.finish().expect("an empty timed pass records");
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

/// **A dynamic offset reaches the shader as a different constant buffer**,
/// and the offset that proves it is not zero.
///
/// The probe's uniform buffer holds two `Params` blocks
/// [`PROBE_PARAMS_STRIDE`] apart, saying [`PROBE_ELEMENTS`] and
/// [`PROBE_DYNAMIC_COUNT`]. One bind group, one buffer, one pipeline: the
/// **only** difference between the two runs below is the number passed to
/// `bind_group`, and the two destinations differ in more than a hundred
/// elements. So this cannot pass with the offset dropped — that run is the
/// first one, and it is asserted to look different.
///
/// It is also the only test of the root parameter *index*. Binding 0 is a
/// root CBV and bindings 1 and 2 are a descriptor table, so the set is two
/// root parameters of different types; `SetComputeRootConstantBufferView` on
/// the table's index, or the table on the root descriptor's, is a shader
/// reading somewhere else entirely — which is exactly what the destination
/// would show.
///
/// # What only CI can settle
///
/// All of it. `crcbl_dx12::root`'s own tests run anywhere and cover the
/// arithmetic; that D3D12 accepts the signature and that the address
/// arrives at the shader is a claim about a driver.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_dynamic_offset_binds_the_block_of_the_uniform_buffer_it_names() {
    let (_instance, device) = open_device();
    assert_eq!(
        device.caps().limits.min_uniform_buffer_offset_alignment,
        u64::from(PROBE_PARAMS_STRIDE),
        "the offsets below are built on this device's reported alignment"
    );

    let mut probe = ComputeProbe::dynamic(&device);

    // Offset zero: the first block, which says every element.
    probe.dynamic_offsets = vec![0];
    let whole = probe.run(&device, None, None, |encoder| {
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });
    assert_probe(&whole, &probe_expected(PROBE_ELEMENTS), "at offset 0");

    // The same everything, one number apart: the second block, which says
    // half the elements and one more.
    probe.dynamic_offsets = vec![PROBE_PARAMS_STRIDE];
    let half = probe.run(&device, None, None, |encoder| {
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });
    assert_probe(
        &half,
        &probe_expected(PROBE_DYNAMIC_COUNT),
        "at a non-zero dynamic offset",
    );
    assert!(
        half.contains(&PROBE_SENTINEL),
        "the second block's count leaves elements unwritten, and none were"
    );
    assert_ne!(
        whole, half,
        "the two runs differ only in the dynamic offset, so an offset that \
         was dropped makes them equal"
    );

    probe.destroy(&device);
}

/// A compute pass's statistics count its dispatch: every invocation of
/// every workgroup, and no graphics stage.
///
/// The count is exact, [`PROBE_GROUPS`] workgroups of the probe's
/// workgroup size, and the readback proves the dispatch ran. D3D12 counts
/// a pass in one query, so the graphics counters are present and zero.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_compute_pass_counts_every_invocation_it_dispatches() {
    let (_instance, device) = open_device();
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 compute statistics"),
            kind: QueryKind::PipelineStatistics,
            count: 1,
        })
        .expect("a statistics set");
    let probe = ComputeProbe::new(&device);
    let values = probe.run(
        &device,
        None,
        Some(crcbl_hal::PassStatisticsWrites { set, query: 0 }),
        |encoder| encoder.dispatch(PROBE_GROUPS, 1, 1),
    );
    assert_probe(
        &values,
        &probe_expected(PROBE_ELEMENTS),
        "the counted pass really dispatched",
    );
    let mut read = [crcbl_hal::PipelineStatistics::default()];
    device
        .pipeline_statistics(set, 0, &mut read)
        .expect("the statistics read back");
    let [counted] = read;
    eprintln!("crcbl-dx12: compute pass statistics {counted:?}");
    assert_eq!(
        counted.compute_invocations,
        Some(u64::from(PROBE_ELEMENTS)),
        "{counted:?}"
    );
    assert_eq!(counted.vertex_invocations, Some(0), "{counted:?}");
    assert_eq!(counted.fragment_invocations, Some(0), "{counted:?}");
    probe.destroy(&device);
    device.destroy_query_set(set);
}

/// **A pipeline layout that does not fit D3D12's root budget is refused
/// here, by name, rather than at the draw that would have bound nothing.**
///
/// The boundary is the assertion. A root descriptor costs two of the
/// signature's 64 DWORDs, so 32 dynamic bindings are exactly the budget and
/// 36 are over it — and the accepted half is what stops this from passing
/// with a backend that refused every dynamic binding. `crcbl_dx12::root`'s
/// own test covers the arithmetic on any host; this is the half that says
/// the refusal reaches `create_pipeline_layout`, and that D3D12 really does
/// serialise the signature the accepted arm asks for.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_root_signature_over_the_budget_is_refused_at_pipeline_layout_creation() {
    let (_instance, device) = open_device();
    assert!(
        device.caps().limits.max_bind_groups >= 4,
        "the counts below assume four sets are allowed"
    );

    let set_of = |bindings: u32| {
        let entries: Vec<BindGroupLayoutEntry> = (0..bindings)
            .map(|binding| BindGroupLayoutEntry {
                binding,
                visibility: ShaderStages::COMPUTE,
                kind: BindingKind::UniformBuffer { dynamic: true },
                count: 1,
                flags: BindingFlags::empty(),
            })
            .collect();
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("root budget"),
                entries: &entries,
            })
            .expect("dynamic uniform buffers are a layout this backend plans")
    };
    // Four sets, because that is what `max_bind_groups` allows: eight
    // dynamic bindings each is 32 root descriptors and exactly 64 DWORDs;
    // nine each is 36 and 72.
    let fits = set_of(8);
    let over = set_of(9);

    device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("exactly the budget"),
            bind_group_layouts: &[fits; 4],
            push_constants: None,
        })
        .map(|layout| device.destroy_pipeline_layout(layout))
        .expect("32 root descriptors are exactly D3D12's 64 root DWORDs");

    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("over the budget"),
            bind_group_layouts: &[over; 4],
            push_constants: None,
        })
        .expect_err("36 root descriptors are 72 root DWORDs");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a signature that does not fit is not {error:?}");
    };
    assert!(text.contains("72 root DWORD(s)"), "{text}");
    assert!(text.contains("holds 64"), "{text}");

    device.destroy_bind_group_layout(over);
    device.destroy_bind_group_layout(fits);
}

/// **D3D12 serialises the root-constants parameter this backend builds, and
/// refuses to be talked into one it has no room for.**
///
/// `crcbl_dx12::root`'s own tests check the register, the word count and the
/// budget arithmetic on any host. This is the half that needs a device:
/// `D3D12SerializeRootSignature` is what says a `D3D12_ROOT_CONSTANTS` with
/// this `ShaderRegister` and `Num32BitValues` is a parameter at all, and it
/// reports a malformed one as a blob of text nothing else in this crate
/// would produce.
///
/// The accepted arm is what stops this passing against a backend that
/// refused every range — which is exactly what it did before this slice. The
/// whole-budget arm is the one the reported limit makes reachable: the seam
/// has no way to say "shared with your bind groups", so a caller may ask for
/// all of `max_push_constant_size` and a table besides, and that has to be a
/// refusal by name rather than a serialiser error.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_root_constants_parameter_serialises_and_its_budget_is_shared() {
    let (_instance, device) = open_device();
    let limit = device.caps().limits.max_push_constant_size;
    assert!(
        device.caps().features.contains(Features::PUSH_CONSTANTS) && limit > 0,
        "root constants are core D3D12, so every device must report them"
    );

    let range = |size| crcbl_hal::PushConstantRange {
        stages: ShaderStages::COMPUTE,
        offset: 0,
        size,
    };
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("root constants"),
            bind_group_layouts: &[],
            push_constants: Some(range(16)),
        })
        .expect("D3D12 serialises a 4-DWORD root-constants parameter");
    device.destroy_pipeline_layout(layout);

    // The whole signature, spent on constants and nothing else: the ceiling
    // the adapter reports, which must be a signature D3D12 accepts or the
    // number is wrong.
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("the whole root signature"),
            bind_group_layouts: &[],
            push_constants: Some(range(limit)),
        })
        .expect("max_push_constant_size must be a range D3D12 accepts");
    device.destroy_pipeline_layout(layout);
    still_alive(&device, "a root-constants signature");

    // And one byte past it is refused by the limit, before any signature is
    // serialised.
    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("past the budget"),
            bind_group_layouts: &[],
            push_constants: Some(range(limit + 4)),
        })
        .expect_err("four bytes more than the whole root signature");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a range past the limit is not {error:?}");
    };
    assert!(text.contains("max_push_constant_size"), "{text}");

    // A range that fits *alone* and not beside a bind group is the case only
    // the shared budget catches, and it names the DWORDs on both sides.
    let set = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("one table"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::COMPUTE,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            }],
        })
        .expect("a one-binding layout");
    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("the whole budget and a table"),
            bind_group_layouts: &[set],
            push_constants: Some(range(limit)),
        })
        .expect_err("the table costs a DWORD the constants already spent");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a signature that does not fit is not {error:?}");
    };
    assert!(text.contains("push-constant word(s)"), "{text}");
    assert!(text.contains("holds 64"), "{text}");

    // The same table with a range small enough to leave room for it does
    // serialise, so the refusal above is the arithmetic rather than a
    // blanket refusal of the combination.
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("a table and room for it"),
            bind_group_layouts: &[set],
            push_constants: Some(range(limit - 4)),
        })
        .expect("63 words and one table are exactly the budget");
    device.destroy_pipeline_layout(layout);
    device.destroy_bind_group_layout(set);
    still_alive(&device, "a signature with a table and root constants");
}

/// The shader-visible view heap has room past the size it was until
/// 2026-10-27, when the renderer on the mesh path ran it out: one group of
/// [`PAST_THE_OLD_HEAP`] views, partially bound so no view has to exist.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn one_bind_group_takes_more_views_than_the_heap_once_held() {
    let (_instance, device) = open_device();
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("past the old heap"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: crcbl_hal::SampleType::Float,
                },
                count: PAST_THE_OLD_HEAP,
                flags: BindingFlags::VARIABLE_COUNT | BindingFlags::PARTIALLY_BOUND,
            }],
        })
        .expect("a bindless layout under max_bindless_descriptors");
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("past the old heap"),
            layout,
            entries: &[],
            variable_count: Some(PAST_THE_OLD_HEAP),
        })
        .expect("the view heap has room for the block");
    device.destroy_bind_group(group);
    device.destroy_bind_group_layout(layout);
}

/// Twice the shader-visible view heap this backend allocated until
/// 2026-10-27, and under [`binding::VIEW_DESCRIPTORS`] now.
const PAST_THE_OLD_HEAP: u32 = 8192;

/// **A uniform buffer smaller than D3D12's constant-buffer block gets a view
/// over it and the device survives.**
///
/// The reproduction of the call that killed the engine's D3D12 frame, at the
/// two sizes it died at: `forward params` is 16 bytes and `forward cull
/// params` is 112, and a constant buffer view's `SizeInBytes` has to be a
/// multiple of 256. Rounding the view up over an unpadded resource is
/// `CreateConstantBufferView` writing a view past the end of its buffer,
/// which is `DXGI_ERROR_INVALID_CALL` and a removed device — reported at
/// whatever call comes next, which is why [`still_alive`] asks the device
/// rather than reading this call's own `Ok`.
///
/// The storage buffer beside them is the other half: a writable binding is a
/// UAV, which needs the resource created with `ALLOW_UNORDERED_ACCESS`.
///
/// # What only CI can settle
///
/// Whether D3D12 accepts the descriptors. `crcbl_dx12::buffer`'s own tests
/// run on any host and cover the arithmetic; that a padded buffer is one the
/// runtime will take a 256-byte view of is a claim about a driver.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_uniform_buffer_under_one_block_and_a_storage_buffer_both_get_views() {
    let (_instance, device) = open_device();

    // The two sizes from the frame, and one that is already a whole block.
    let uniforms: Vec<BufferHandle> = [16u64, 112, 256]
        .iter()
        .map(|&size| {
            device
                .create_buffer(&BufferDesc {
                    label: Some("params"),
                    size,
                    usage: BufferUsage::UNIFORM,
                    memory: MemoryLocation::HostUpload,
                })
                .unwrap_or_else(|error| panic!("a {size}-byte uniform buffer: {error:?}"))
        })
        .collect();
    let counter = device
        .create_buffer(&BufferDesc {
            label: Some("visible count"),
            size: 4,
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a storage buffer a shader writes");
    still_alive(&device, "creating the buffers");

    let mut entries: Vec<BindGroupLayoutEntry> = (0..uniforms.len() as u32)
        .map(|binding| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::UniformBuffer { dynamic: false },
            count: 1,
            flags: BindingFlags::empty(),
        })
        .collect();
    entries.push(BindGroupLayoutEntry {
        binding: uniforms.len() as u32,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only: false,
            dynamic: false,
            stride: size_of::<u32>() as u32,
        },
        count: 1,
        flags: BindingFlags::empty(),
    });
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("small uniforms"),
            entries: &entries,
        })
        .expect("uniform and storage buffers are a layout this backend builds");

    let mut bound: Vec<BindGroupEntry> = uniforms
        .iter()
        .enumerate()
        .map(|(binding, &buffer)| BindGroupEntry {
            binding: binding as u32,
            array_index: 0,
            resource: BindingResource::whole_buffer(buffer),
        })
        .collect();
    bound.push(BindGroupEntry {
        binding: uniforms.len() as u32,
        array_index: 0,
        resource: BindingResource::whole_buffer(counter),
    });
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("small uniforms"),
            layout,
            entries: &bound,
            variable_count: None,
        })
        .expect("a constant buffer view of a padded buffer and an unordered access view");
    still_alive(&device, "writing the descriptors");

    device.destroy_bind_group(group);
    device.destroy_bind_group_layout(layout);
    device.destroy_buffer(counter);
    for buffer in uniforms {
        device.destroy_buffer(buffer);
    }
}

/// **A host-visible buffer bound for writing is refused by name, and the
/// device is untouched.**
///
/// D3D12 has no unordered access view of an upload-heap resource: the flag
/// is rejected at creation and the heap pins the resource to a state a
/// shader cannot write from. The seam permits the combination because Vulkan
/// does, so this backend answers with
/// [`HalError::InvalidDescriptor`](crcbl_hal::HalError::InvalidDescriptor)
/// at the binding that asked, rather than letting
/// `CreateUnorderedAccessView` write nothing and take the device down at the
/// next call.
///
/// The read-only twin is the half that keeps the refusal honest: a shader
/// resource view of the same buffer is legal and is what the engine's
/// instance and table buffers take, so a backend that refused every
/// host-visible storage binding would fail here.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_host_visible_buffer_is_refused_for_writing_and_accepted_for_reading() {
    let (_instance, device) = open_device();
    let staged = device
        .create_buffer(&BufferDesc {
            label: Some("instances"),
            size: 64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-visible storage buffer");

    let layout_of = |read_only: bool| {
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("staged instances"),
                entries: &[BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    kind: BindingKind::StorageBuffer {
                        read_only,
                        dynamic: false,
                        stride: size_of::<u32>() as u32,
                    },
                    count: 1,
                    flags: BindingFlags::empty(),
                }],
            })
            .expect("a storage buffer binding")
    };
    let bind_to = |layout| {
        device.create_bind_group(&BindGroupDesc {
            label: Some("staged instances"),
            layout,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::whole_buffer(staged),
            }],
            variable_count: None,
        })
    };

    let writable = layout_of(false);
    let error = bind_to(writable).expect_err("D3D12 has no UAV of an upload-heap buffer");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a heap that cannot carry a UAV is not {error:?}");
    };
    assert!(text.contains("HostUpload"), "{text}");
    assert!(text.contains("DeviceLocal"), "{text}");
    still_alive(&device, "refusing the writable binding");

    let readable = layout_of(true);
    let group = bind_to(readable).expect("a shader resource view of an upload-heap buffer");
    still_alive(&device, "writing the read-only descriptor");

    device.destroy_bind_group(group);
    device.destroy_bind_group_layout(readable);
    device.destroy_bind_group_layout(writable);
    device.destroy_buffer(staged);
}

/// **A `workgroup_size` that is not the one the container declares is
/// refused, and an indirect dispatch that would read past its buffer is
/// too.**
///
/// The first is the check the seam's field exists to make possible and that
/// only a backend which can see `[numthreads(…)]` can make — see
/// `crate::dxil`. Without it a caller that wrote `[32, 1, 1]` against this
/// `[numthreads(64, 1, 1)]` shader would compute half as many groups as the
/// work needs and leave the back half of every buffer untouched, on every
/// backend at once.
///
/// The second is the bounds check `ExecuteIndirect` does not do. Both are
/// asserted beside a descriptor that *is* accepted, so neither is a backend
/// refusing everything.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_workgroup_size_the_container_disagrees_with_is_refused_by_name() {
    let (_instance, device) = open_device();
    let probe = ComputeProbe::new(&device);
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("compute_probe.slang"),
            dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .expect("the committed DXIL is accepted");
    let desc = |workgroup_size| ComputePipelineDesc {
        label: Some("disagreeing probe"),
        layout: probe.pipeline_layout,
        compute: ShaderEntry {
            module,
            entry_point: PROBE_ENTRY,
        },
        workgroup_size,
    };

    let declared = crcbl_shaders::compute_probe::WORKGROUP_SIZE;
    let error = device
        .create_compute_pipeline(&desc([declared / 2, 1, 1]))
        .expect_err("half the declared thread count is not the shader's own number");
    let HalError::ShaderCompilation(text) = &error else {
        panic!("a descriptor that disagrees with the artifact is not {error:?}");
    };
    assert!(text.contains("numthreads"), "{text}");

    // The same descriptor with the shader's own number is accepted, so the
    // refusal above is the comparison firing rather than this backend
    // refusing every compute pipeline.
    let agreeing = device
        .create_compute_pipeline(&desc([declared, 1, 1]))
        .expect("the container's own thread count");
    device.destroy_compute_pipeline(agreeing);
    device.destroy_shader_module(module);

    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let short = device
        .create_buffer(&BufferDesc {
            label: Some("too short for dispatch arguments"),
            size: 8,
            usage: BufferUsage::INDIRECT,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("an eight-byte buffer");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_compute_pass(&ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.bind_compute_pipeline(probe.pipeline);
    encoder.dispatch_indirect(short, 0);
    encoder.end_compute_pass();
    let error = encoder
        .finish()
        .expect_err("twelve bytes of arguments do not fit in eight");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a short argument buffer is not {error:?}");
    };
    assert!(text.contains("dispatch_indirect"), "{text}");

    device.destroy_buffer(short);
    probe.destroy(&device);
}

/// **A layout that puts a container's resources at other registers is
/// refused at `create_compute_pipeline`, naming both sides**, rather than
/// handed to `CreateComputePipelineState` for an `E_INVALIDARG` that names
/// neither.
///
/// `compute_probe`'s container reads `b0`, `t1` and `u2`. The layout here
/// declares the same three bindings numbered 2, 0 and 1, so every register
/// moves. The probe's own layout, numbered as the source is, builds the same
/// pipeline in [`ComputeProbe::new`] first — so the refusal is the check
/// firing, not this backend refusing the module.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_layout_that_moves_a_containers_registers_is_refused_by_name() {
    let (_instance, device) = open_device();
    let probe = ComputeProbe::new(&device);
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("compute_probe.slang"),
            dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .expect("the committed DXIL is accepted");
    let storage = |binding, read_only| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only,
            dynamic: false,
            stride: size_of::<u32>() as u32,
        },
        count: 1,
        flags: BindingFlags::empty(),
    };
    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("moved probe"),
            entries: &[
                storage(0, true),
                storage(1, false),
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE,
                    kind: BindingKind::UniformBuffer { dynamic: false },
                    count: 1,
                    flags: BindingFlags::empty(),
                },
            ],
        })
        .expect("a layout D3D12 can express");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("moved probe"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");

    let error = device
        .create_compute_pipeline(&ComputePipelineDesc {
            label: Some("moved probe"),
            layout: pipeline_layout,
            compute: ShaderEntry {
                module,
                entry_point: PROBE_ENTRY,
            },
            workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
        })
        .expect_err("no register the container reads is one the layout declares");
    let HalError::ShaderCompilation(text) = &error else {
        panic!("a register disagreement is not {error:?}");
    };
    assert!(
        text.contains(&format!(
            "`moved probe` {PROBE_ENTRY} declares CBV b0 space0; layout set 0 binding 0 \
             (StorageBuffer) is t0 space0; layout set 0 binding 2 (UniformBuffer) is b2 \
             space0"
        )),
        "{text}"
    );
    assert!(
        text.contains("register(<class><binding>, space<set>)"),
        "{text}"
    );

    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(set_layout);
    device.destroy_shader_module(module);
    probe.destroy(&device);
}

/// How long the compile window waits for the other thread's device calls.
///
/// A deadlock bound, not a measurement: once the lock is free the calls are
/// quick, and with the lock held across the compile they never finish
/// at all, because the thread holding it is the one waiting here. The bound
/// is what turns that hang into a failure that names the cause.
const COMPILE_WINDOW_BOUND: Duration = Duration::from_secs(30);

/// **A pipeline compile runs outside the device's state lock, and the
/// module and layout it reads survive being destroyed under it** — the
/// same test `crcbl-vk`'s suite makes of its own compile.
///
/// No timing is involved. The hook runs on this thread inside the compile,
/// once the lock has been released and before `CreateComputePipelineState`,
/// and blocks there until a second thread has created and destroyed a
/// buffer and then destroyed the compile's own module and layout. Only then
/// does the driver compile, and the pipeline it made then runs the probe.
///
/// A compile that held the lock leaves the second thread blocked on it, the
/// hook's wait runs out, and the assertion below fails once the compile
/// returns. The other half — the compile keeps its module and layout alive
/// — is the type system's to guarantee, through the [`Arc`] clones it
/// holds: a use-after-free might still read back correct squares, so the
/// probe's readback here confirms the pipeline works, not that half.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_pipeline_compile_releases_the_device_lock_and_keeps_what_it_reads() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let (_instance, device) = open_device();
    let mut probe = ComputeProbe::new(&device);
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("compile window"),
            bind_group_layouts: &[probe.set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("compute_probe.slang"),
            dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .expect("the committed DXIL is accepted");

    let (start, started) = mpsc::channel::<()>();
    let (done, finished) = mpsc::channel::<()>();
    let pipeline = std::thread::scope(|scope| {
        let device = &device;
        scope.spawn(move || {
            // Only a hook that never ran ends this wait unanswered —
            // disarmed, which hangs up — and the compile has failed the
            // test by then.
            if started.recv_timeout(COMPILE_WINDOW_BOUND).is_err() {
                return;
            }
            let buffer = device
                .create_buffer(&BufferDesc {
                    label: Some("made during a compile"),
                    size: 256,
                    usage: BufferUsage::STORAGE,
                    memory: MemoryLocation::DeviceLocal,
                })
                .expect("a buffer, while another thread compiles");
            device.destroy_buffer(buffer);
            device.destroy_shader_module(module);
            device.destroy_pipeline_layout(layout);
            // The receiver is gone only if the hook already gave up.
            let _ = done.send(());
        });

        // Recorded rather than asserted inside the hook: a panic there would
        // unwind out of a compile that, in the regression this catches,
        // still holds the lock, and the hang would replace the failure.
        let overlapped = Arc::new(AtomicBool::new(false));
        let window = Arc::clone(&overlapped);
        // Held to the end of this closure: a create that fails before its
        // compile window disarms the hook as this unwinds, which also hangs
        // up on the second thread rather than leaving it waiting.
        let _armed = during_next_pipeline_compile(move || {
            start.send(()).expect("the second thread is waiting");
            let answered = finished.recv_timeout(COMPILE_WINDOW_BOUND).is_ok();
            window.store(answered, Ordering::Release);
        });
        let pipeline = device
            .create_compute_pipeline(&ComputePipelineDesc {
                label: Some("compile window"),
                layout,
                compute: ShaderEntry {
                    module,
                    entry_point: PROBE_ENTRY,
                },
                workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
            })
            .expect("the compile reads a module and a layout it holds");
        assert!(
            overlapped.load(Ordering::Acquire),
            "another thread's device calls must complete while a pipeline compiles; the \
             compile held the device's state lock across the driver call"
        );
        pipeline
    });

    // The pipeline built from a destroyed module and layout dispatches the
    // probe's own work, so what the driver read was the real thing.
    let original = core::mem::replace(&mut probe.pipeline, pipeline);
    let values = probe.run(&device, None, None, |encoder| {
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });
    assert_probe(
        &values,
        &probe_expected(PROBE_ELEMENTS),
        "from a pipeline compiled while its module and layout were destroyed",
    );
    device.destroy_compute_pipeline(original);
    probe.destroy(&device);
}

/// The compute scope's own rules, at record time.
///
/// `crcbl-hal`'s null recorder rejects a nested pass, an unclosed one and a
/// dispatch outside one, and the seam says a backend "may assume these
/// hold". This backend does not merely assume: it reports all three, so a
/// graph that mis-nests fails here rather than recording a dispatch onto the
/// graphics bind point — which D3D12 would accept and quietly get wrong.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn compute_commands_outside_a_pass_and_with_no_pipeline_are_refused() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    type Refused = (&'static str, &'static str, fn(&mut dyn CommandEncoder));
    let cases: &[Refused] = &[
        ("outside a compute pass", "dispatch", |encoder| {
            encoder.dispatch(1, 1, 1);
        }),
        (
            "outside a compute pass",
            "bind_compute_pipeline",
            |encoder| {
                encoder.bind_compute_pipeline(unissued());
            },
        ),
        ("no compute pipeline bound", "dispatch", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.dispatch(1, 1, 1);
        }),
        (
            "no compute pipeline bound",
            "dispatch_indirect",
            |encoder| {
                encoder.begin_compute_pass(&ComputePassDesc {
                    label: None,
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                encoder.dispatch_indirect(unissued(), 0);
            },
        ),
        ("do not nest", "a nested compute pass", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
        }),
        ("compute pass still open", "an unclosed pass", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
        }),
    ];
    assert!(!cases.is_empty(), "nothing to check");
    for (expected, what, record) in cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully, so the encoder reported a lie");
        };
        let HalError::InvalidDescriptor(text) = &error else {
            panic!("{what}: a mis-scoped command is not {error:?}");
        };
        assert!(text.contains(expected), "{what}: {text}");
    }

    // A well-formed empty pass still records on the same device, so the six
    // failures above are the shape of each call rather than the encoder.
    let mut good = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("well-formed compute pass"),
        queue,
    });
    good.begin_compute_pass(&ComputePassDesc {
        label: Some("empty"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    good.end_compute_pass();
    let commands = good.finish().expect("an empty compute pass records");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);
}
