//! Encoding tests for host-to-buffer uploads, copies, submits, and readbacks.

use crcbl_hal::{
    BufferImageCopy, CommandEncoderDesc, Extent3d, ImageAspect, ImageSubresourceLayers, Offset3d,
    ReadbackDesc, SemaphoreSignal, SemaphoreWait, SubmitInfo,
};
use crcbl_webgpu::{Command, StreamWriter, decode_stream, tag};

use crate::corpus::handle;

// ── Host→buffer uploads ───────────────────────────────────────────────────────

/// **An upload larger than one field crosses as several commands, and the
/// pieces reassemble at the offsets they name.**
///
/// [`tag::MAX_FIELD_BYTES`] bounds one length-prefixed field, and a golden
/// scene's vertex, index or instance upload is past it on its own — so before
/// the writer split them, driving those scenes through this backend hit the
/// encoder's own assert, which on wasm is `unreachable`: the module died
/// mid-frame with no diagnosis to read.
///
/// What is asserted is the property the split has to preserve, not the number of
/// pieces for its own sake: no chunk is past the cap the *reader* enforces, and
/// writing each chunk at the offset its own command names — which is exactly
/// what `queue.writeBuffer` does on the far side — reproduces the caller's bytes
/// at the caller's offset.
#[test]
fn an_upload_past_the_field_cap_crosses_as_chunks_that_reassemble() {
    let buffer = handle(0x51, 0x0C);
    // Two whole fields and a remainder, so the last chunk is a partial one: a
    // length that divided evenly would not catch a final offset off by a chunk.
    let len = tag::MAX_FIELD_BYTES * 2 + 1234;
    let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    // Not zero, so a chunk offset written relative to the upload rather than to
    // the buffer is visible.
    let base = 4096u64;

    let mut stream = StreamWriter::new();
    let first = stream.write_buffer(buffer, base, &data);
    assert_eq!(
        first, 0,
        "the sequence answered is the first chunk's, so an upload occupies the run from it"
    );

    let decoded = decode_stream(stream.bytes()).expect("a stream this crate wrote decodes");
    assert_eq!(
        decoded.len(),
        len.div_ceil(tag::MAX_FIELD_BYTES),
        "the upload crosses as one command per field's worth of it"
    );

    let mut rebuilt = vec![0u8; len];
    let mut covered = 0usize;
    for command in &decoded {
        let Command::WriteBuffer {
            buffer: written,
            offset,
            data: chunk,
        } = command
        else {
            panic!("expected WriteBuffer, got {}", command.name());
        };
        assert_eq!(*written, buffer, "every chunk names the caller's buffer");
        assert!(
            chunk.len() <= tag::MAX_FIELD_BYTES,
            "a {} byte chunk is past the cap the reader enforces",
            chunk.len()
        );
        let start = usize::try_from(offset - base).expect("a chunk offset is within the upload");
        rebuilt[start..start + chunk.len()].copy_from_slice(chunk);
        covered += chunk.len();
    }
    assert_eq!(covered, len, "the chunks neither overlap nor leave a gap");
    // Compared with `==` rather than `assert_eq!`: a mismatch here would print
    // two megabytes.
    assert!(rebuilt == data, "the chunks reassemble into the upload");
}

/// An upload that fits stays one command, byte for byte what it always was —
/// the case the fixture is blessed on, and the one a split must not disturb.
#[test]
fn an_upload_within_the_field_cap_stays_a_single_command() {
    let buffer = handle(0x51, 0x0C);
    for len in [0, 1, tag::MAX_FIELD_BYTES] {
        let data = vec![0xA5; len];
        let mut stream = StreamWriter::new();
        stream.write_buffer(buffer, 64, &data);
        let decoded = decode_stream(stream.bytes()).expect("a stream this crate wrote decodes");
        assert_eq!(
            decoded,
            vec![Command::WriteBuffer {
                buffer,
                offset: 64,
                data,
            }],
            "a {len} byte upload is one command, not a split"
        );
    }
}

// ── The readback path (slice 7a) ────────────────────────────────────────────────

#[test]
fn a_copy_to_buffer_carries_every_field_including_a_signed_offset_component() {
    // The copy has more same-typed neighbours than anything else on the stream —
    // a `u64`, two `u32`s, a subresource of three more, a three-`i32` offset and a
    // three-`u32` extent — so every value differs from every other a byte could be
    // read from, and the offset carries a negative so an `i32` read as a `u32`
    // (or vice versa) would not still compare equal.
    let copy = BufferImageCopy {
        buffer: handle(80, 81),
        buffer_offset: 256,
        buffer_row_length: 100,
        buffer_image_height: 200,
        image: handle(82, 83),
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 2,
            base_layer: 3,
            layer_count: 5,
        },
        image_offset: Offset3d { x: -7, y: 9, z: 11 },
        image_extent: Extent3d {
            width: 64,
            height: 48,
            depth_or_layers: 1,
        },
    };
    let mut stream = StreamWriter::new();
    stream.copy_image_to_buffer(&copy);

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![Command::CopyImageToBuffer {
            buffer: copy.buffer,
            buffer_offset: copy.buffer_offset,
            buffer_row_length: copy.buffer_row_length,
            buffer_image_height: copy.buffer_image_height,
            image: copy.image,
            image_subresource: copy.image_subresource,
            image_offset: copy.image_offset,
            image_extent: copy.image_extent,
        }])
    );
    assert_ne!(
        copy.buffer.to_bits(),
        copy.image.to_bits(),
        "the test would not notice the two handles swapped otherwise"
    );
    assert!(
        copy.image_offset.x < 0,
        "a negative component is what makes the i32/u32 confusion visible"
    );
}

#[test]
fn a_submit_carries_its_buffers_waits_and_signals_in_order() {
    // Every handle and every value distinct, so a list read at the wrong stride —
    // or a wait read where a signal belongs — does not still compare equal. The
    // waits and signals are non-empty here though no browser honours them: the
    // encoding must carry them, and the replayer is where they are refused.
    let submit = SubmitInfo {
        command_buffers: &[handle(90, 91), handle(92, 93)],
        waits: &[SemaphoreWait {
            semaphore: handle(94, 95),
            value: 0x0102_0304_0506_0708,
        }],
        signals: &[SemaphoreSignal {
            semaphore: handle(96, 97),
            value: 9,
        }],
    };
    let mut stream = StreamWriter::new();
    stream.submit(&submit);

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![Command::Submit {
            command_buffers: vec![handle(90, 91), handle(92, 93)],
            waits: vec![SemaphoreWait {
                semaphore: handle(94, 95),
                value: 0x0102_0304_0506_0708,
            }],
            signals: vec![SemaphoreSignal {
                semaphore: handle(96, 97),
                value: 9,
            }],
        }])
    );
}

#[test]
fn a_bare_submit_carries_its_empty_lists_rather_than_dropping_them() {
    let buffers = [handle(90, 91)];
    let submit = SubmitInfo::new(&buffers);
    let mut stream = StreamWriter::new();
    stream.submit(&submit);
    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![Command::Submit {
            command_buffers: vec![handle(90, 91)],
            waits: Vec::new(),
            signals: Vec::new(),
        }])
    );
}

#[test]
fn a_readbacks_after_is_distinguishable_present_from_absent() {
    // The presence byte is what keeps `Some(wait)` — a semaphore the replayer
    // refuses — apart from `None`, which is `mapAsync`. A decoder that read the
    // wait unconditionally would consume the handle after the size on a `None`.
    let with_wait = ReadbackDesc {
        label: Some("stats"),
        buffer: handle(100, 101),
        offset: 32,
        size: 64,
        after: Some(SemaphoreWait {
            semaphore: handle(102, 103),
            value: 0x1122_3344_5566_7788,
        }),
    };
    let without = ReadbackDesc {
        after: None,
        ..with_wait
    };
    let mut present = StreamWriter::new();
    present.request_readback(handle(104, 105), &with_wait);
    let mut absent = StreamWriter::new();
    absent.request_readback(handle(104, 105), &without);

    let present = decode_stream(present.bytes()).expect("a stream this crate wrote decodes");
    let absent = decode_stream(absent.bytes()).expect("a stream this crate wrote decodes");
    match (&present[0], &absent[0]) {
        (
            Command::RequestReadback {
                after: Some(wait), ..
            },
            Command::RequestReadback { after: None, .. },
        ) => {
            assert_eq!(wait.value, 0x1122_3344_5566_7788);
            assert_eq!(wait.semaphore, handle(102, 103));
        }
        other => panic!("the two `after` spellings did not survive: {other:?}"),
    }
    assert_ne!(
        present, absent,
        "a decoder that ignored the presence byte would make the two equal"
    );
}

#[test]
fn an_encoder_and_its_finish_round_trip_with_the_queue_that_selects_nothing() {
    let mut stream = StreamWriter::new();
    stream.create_command_encoder(&CommandEncoderDesc {
        label: Some("frame"),
        queue: handle(110, 111),
    });
    stream.end_render_pass();
    stream.finish(handle(112, 113));
    stream.destroy_command_buffer(handle(114, 115));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateCommandEncoder {
                label: Some("frame".into()),
                queue: handle(110, 111),
            },
            Command::EndRenderPass,
            Command::Finish {
                command_buffer: handle(112, 113),
            },
            Command::DestroyCommandBuffer {
                command_buffer: handle(114, 115),
            },
        ])
    );
}

#[test]
fn a_poll_and_destroy_readback_carry_only_their_handle() {
    let mut stream = StreamWriter::new();
    stream.poll_readback(handle(120, 121));
    stream.destroy_readback(handle(122, 123));
    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::PollReadback {
                readback: handle(120, 121),
            },
            Command::DestroyReadback {
                readback: handle(122, 123),
            },
        ])
    );
}
