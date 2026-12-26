//! Buffer readback requests and polls.

use super::*;

// --- readback ---------------------------------------------------------------

#[test]
fn readback_completes_and_yields_the_buffers_bytes() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("culling stats"),
            size: 16,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("readback buffer");

    let request = device
        .request_readback(&ReadbackDesc {
            label: Some("stats"),
            buffer,
            offset: 4,
            size: 8,
            after: None,
        })
        .expect("request");

    let mut out = [0xFFu8; 8];
    assert_eq!(
        device.poll_readback(request, &mut out).expect("poll"),
        ReadbackState::Ready
    );
    assert_eq!(out, [0; 8], "nothing executed, so the bytes are zeros");

    // Polling again is legal and idempotent until the request is destroyed.
    assert_eq!(
        device.poll_readback(request, &mut out).expect("poll"),
        ReadbackState::Ready
    );

    device.destroy_readback(request);
    assert!(
        device.poll_readback(request, &mut out).is_err(),
        "a destroyed readback must not resolve"
    );
    device.destroy_buffer(buffer);
    assert_eq!(recorder.total_live_objects(), 0);
}

/// The property a blocking API could never have: a caller must be able to be
/// told "not yet" and come back next frame. This is what the browser's
/// `mapAsync` does on every readback, so the poll loop has to be exercised.
#[test]
fn a_pending_readback_reports_pending_and_leaves_the_output_untouched() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    recorder.set_readback_latency(3);

    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 4,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("readback buffer");
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 4,
            after: None,
        })
        .expect("request");

    let mut out = [0xAAu8; 4];
    for poll in 0..3 {
        assert_eq!(
            device.poll_readback(request, &mut out).expect("poll"),
            ReadbackState::Pending,
            "poll {poll}"
        );
        assert_eq!(out, [0xAA; 4], "a pending poll must not write the output");
    }
    assert_eq!(
        device.poll_readback(request, &mut out).expect("poll"),
        ReadbackState::Ready
    );
    assert_eq!(out, [0; 4]);

    device.destroy_readback(request);
    device.destroy_buffer(buffer);
}

#[test]
fn readback_validates_its_buffer_memory_range_and_output_length() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);

    // Wrong memory location: WebGPU would reject the MAP_READ usage too.
    let upload = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("buffer");
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: upload,
            offset: 0,
            size: 8,
            after: None,
        })
        .expect_err("not host-readable");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    let readable = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("buffer");

    // Out of range.
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readable,
            offset: 4,
            size: 8,
            after: None,
        })
        .expect_err("past the end");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // Output slice must match the requested size exactly.
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readable,
            offset: 0,
            size: 8,
            after: None,
        })
        .expect("request");
    let error = device
        .poll_readback(request, &mut [0; 4])
        .expect_err("wrong output length");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // Destroying the source between request and poll is caught, not read.
    device.destroy_buffer(readable);
    let error = device
        .poll_readback(request, &mut [0; 8])
        .expect_err("source is gone");
    assert!(matches!(error, HalError::InvalidHandle { .. }), "{error:?}");
    device.destroy_readback(request);
}

#[test]
fn a_readback_may_name_an_explicit_completion_point() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("frame"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("semaphore");
    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 4,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("buffer");

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 4,
            after: Some(SemaphoreWait {
                semaphore,
                value: 3,
            }),
        })
        .expect("request");
    assert_eq!(
        device.poll_readback(request, &mut [0; 4]).expect("poll"),
        ReadbackState::Ready
    );

    // A dead semaphore in `after` is caught at request time.
    device.destroy_semaphore(semaphore);
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 4,
            after: Some(SemaphoreWait {
                semaphore,
                value: 3,
            }),
        })
        .expect_err("dead semaphore");
    assert!(matches!(error, HalError::InvalidHandle { .. }), "{error:?}");

    device.destroy_readback(request);
    device.destroy_buffer(buffer);
}

/// A rejected poll must not consume one of the simulated latency's polls: the
/// caller would otherwise observe a shorter latency than it configured, which
/// makes the latency it is being tested against a lie.
#[test]
fn a_rejected_poll_does_not_advance_the_simulated_readback() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    recorder.set_readback_latency(2);

    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("buffer");
    let readback = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 8,
            after: None,
        })
        .expect("readback");

    // Three polls with the wrong slice length. Each must be rejected and change
    // nothing.
    let mut wrong = [0u8; 4];
    for _ in 0..3 {
        let error = device
            .poll_readback(readback, &mut wrong)
            .expect_err("the slice is the wrong length");
        assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    }

    let mut right = [0u8; 8];
    for poll in 0..2 {
        assert_eq!(
            device.poll_readback(readback, &mut right).expect("poll"),
            ReadbackState::Pending,
            "poll {poll} must still be pending: the configured latency is 2"
        );
    }
    assert_eq!(
        device.poll_readback(readback, &mut right).expect("poll"),
        ReadbackState::Ready
    );
}
