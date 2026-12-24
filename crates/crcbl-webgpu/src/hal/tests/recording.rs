//! Command stream recording tests.

use crcbl_core::Handle;
use crcbl_hal::{
    BufferHandle, CommandEncoderDesc, Device, HalError, QueueKind, ShaderModuleDesc, SubmitInfo,
};

use crate::decode_stream;

use super::*;

// ── (d) a recorded frame's command stream ──────────────────────────────────

#[test]
fn a_buffer_encoder_draw_finish_submit_encodes_the_expected_commands() {
    let (channel, device) = device_on_fresh_channel();

    let buffer = device
        .create_buffer(&buffer_desc())
        .expect("a buffer handle");
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.draw(0..3, 0..1);
    let command_buffer = encoder.finish().expect("finish with only wired ops");
    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[command_buffer],
                waits: &[],
                signals: &[],
            },
        )
        .expect("submit");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateBuffer",
            "CreateCommandEncoder",
            "Draw",
            "Finish",
            "Submit",
        ],
        "the recorded frame is exactly these commands in order"
    );
    let _ = buffer;
}

// ── write_buffer: the host→buffer upload ───────────────────────────────────

#[test]
fn write_buffer_encodes_a_write_buffer_command() {
    let (channel, device) = device_on_fresh_channel();

    let buffer = device
        .create_buffer(&buffer_desc())
        .expect("a buffer handle");
    device
        .write_buffer(buffer, 8, &[0xCA, 0xFE, 0xBA, 0xBE])
        .expect("write_buffer is wired");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert_eq!(
        commands.last().map(crate::Command::name),
        Some("WriteBuffer"),
        "the upload encodes a WriteBuffer command",
    );
    let Some(crate::Command::WriteBuffer {
        buffer: encoded,
        offset,
        data,
    }) = commands.last()
    else {
        panic!("the last command is a WriteBuffer");
    };
    assert_eq!(*encoded, buffer, "the write names the created buffer");
    assert_eq!(*offset, 8, "the byte offset crosses");
    assert_eq!(
        data.as_slice(),
        &[0xCA, 0xFE, 0xBA, 0xBE],
        "the bytes cross"
    );
}

/// **A shader module offering every format crosses with its WGSL alone.**
///
/// The replayer compiles WGSL and nothing else, and the other artifacts are
/// most of a module's bytes — bytes a renderer's build puts into one frame's
/// stream, whose buffer never shrinks. So a module carrying all four must reach
/// the wire as its label and its WGSL, with the other three absent.
#[test]
fn a_shader_module_crosses_with_its_wgsl_alone() {
    let (channel, device) = device_on_fresh_channel();
    let wgsl = "@compute @workgroup_size(1) fn main() {}";
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("every format"),
            spirv: &[0x0723_0203, 0x0001_0600, 42, 7, 0],
            wgsl: Some(wgsl),
            msl: Some("kernel void main() {}"),
            dxil: &[("main", &[0x44, 0x58, 0x42, 0x43])],
        })
        .expect("a module carrying WGSL is one this backend compiles");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let [
        crate::Command::CreateShaderModule {
            module: encoded,
            label,
            spirv,
            wgsl: encoded_wgsl,
            msl,
            dxil,
        },
    ] = commands.as_slice()
    else {
        panic!("one CreateShaderModule and nothing else: {commands:?}");
    };
    assert_eq!(*encoded, module, "the command names the returned handle");
    assert_eq!(label.as_deref(), Some("every format"), "the label crosses");
    assert_eq!(encoded_wgsl.as_deref(), Some(wgsl), "the WGSL crosses");
    assert!(spirv.is_empty(), "no SPIR-V crosses: {} words", spirv.len());
    assert_eq!(*msl, None, "no MSL crosses");
    assert!(
        dxil.is_empty(),
        "no DXIL crosses: {} containers",
        dxil.len()
    );
}

/// **Only what crosses is measured against the stream's caps.** The grass
/// shader's SPIR-V outgrew [`crate::tag::MAX_ELEMENT_COUNT`] words and every
/// browser scene drawing grass failed to build, refused over an artifact this
/// device never encodes. Its WGSL is what crosses, so a SPIR-V module past the
/// cap is accepted and an oversized WGSL is still refused.
#[test]
fn a_shader_module_is_measured_by_what_crosses() {
    let (channel, device) = device_on_fresh_channel();
    let spirv = vec![0u32; crate::tag::MAX_ELEMENT_COUNT + 1];
    let wgsl = "@compute @workgroup_size(1) fn main() {}";
    device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("large spirv"),
            spirv: &spirv,
            wgsl: Some(wgsl),
            msl: None,
            dxil: &[],
        })
        .expect("a SPIR-V module past the array cap does not cross, so it is no refusal");
    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert!(
        matches!(
            commands.as_slice(),
            [crate::Command::CreateShaderModule { spirv, .. }] if spirv.is_empty()
        ),
        "the module crosses without its SPIR-V: {commands:?}"
    );

    let oversized = "/".repeat(crate::tag::MAX_FIELD_BYTES + 1);
    let error = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("large wgsl"),
            spirv: &[],
            wgsl: Some(&oversized),
            msl: None,
            dxil: &[],
        })
        .expect_err("WGSL past the field cap crosses, so it is refused");
    assert!(
        matches!(error, HalError::InvalidDescriptor(_)),
        "an oversized WGSL is a descriptor error: {error:?}"
    );
}

// ── (g) the debug-marker ops the device advertises ─────────────────────────

/// **`Features::DEBUG_MARKERS` is a promise, and this is what keeps it.**
///
/// `web/engine/gpu-replay.js` grants the bit unconditionally in `CORE_FEATURES`,
/// so every device this backend opens reports it. A caller that branches on it
/// records a label region and a marker; if either were unwired, `finish` would
/// refuse and take the whole command buffer down a frame away from the call that
/// caused it. So all three ops must encode, and the frame must finish.
#[test]
fn the_debug_marker_ops_encode_rather_than_refusing_at_finish() {
    let (channel, device) = device_on_fresh_channel();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });

    encoder.begin_debug_label("gbuffer");
    encoder.insert_debug_marker("cull done");
    encoder.end_debug_label();
    encoder
        .finish()
        .expect("the debug ops are wired, so finish succeeds");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateCommandEncoder",
            "BeginDebugLabel",
            "InsertDebugMarker",
            "EndDebugLabel",
            "Finish",
        ],
        "the three debug ops each encode a command of their own, in order"
    );
    let Some(crate::Command::InsertDebugMarker { label }) = commands.get(2) else {
        panic!("the third command is the marker: {commands:?}");
    };
    assert_eq!(label, "cull done", "the marker carries the caller's label");
}

/// **`set_stencil_reference` reaches the stream with its value intact.**
///
/// The declaration side of `Capability::StencilReference`, which this backend
/// answers `Support::Yes` for. It used to record an unwired op, so a frame that
/// set a stencil reference lost its whole command buffer at `finish` — this
/// pins both halves of the fix: the frame finishes, and the value the caller
/// gave is the value on the wire.
///
/// The reference is deliberately neither `0` nor small: `0` is WebGPU's own
/// initial value for a fresh pass, so a writer that encoded the tag and dropped
/// the field would still produce the reading a correct one does.
#[test]
fn set_stencil_reference_encodes_rather_than_refusing_at_finish() {
    let (channel, device) = device_on_fresh_channel();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });

    encoder.set_stencil_reference(0x00BE_EF2A);
    encoder
        .finish()
        .expect("set_stencil_reference is wired, so finish succeeds");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
    assert_eq!(
        names,
        vec!["CreateCommandEncoder", "SetStencilReference", "Finish"],
        "the stencil reference encodes a command of its own"
    );
    let Some(crate::Command::SetStencilReference { reference }) = commands.get(1) else {
        panic!("the second command is the stencil reference: {commands:?}");
    };
    assert_eq!(*reference, 0x00BE_EF2A, "the whole u32 crosses");
}

// ── (h) the indirect dispatch ──────────────────────────────────────────────

/// **`dispatch_indirect` reaches the stream with its buffer and offset intact.**
///
/// WebGPU's `dispatchWorkgroupsIndirect(buffer, offset)` maps one to one, so the
/// op has no reason to fail `finish`. The offset is deliberately not zero: a
/// writer that dropped the field would still encode a command, and only a
/// non-zero value tells the two apart.
#[test]
fn dispatch_indirect_encodes_rather_than_refusing_at_finish() {
    let (channel, device) = device_on_fresh_channel();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");
    let args: BufferHandle = Handle::from_bits((7 << 32) | 5).expect("a real handle");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });

    encoder.begin_compute_pass(&crcbl_hal::ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.dispatch_indirect(args, 256);
    encoder.end_compute_pass();
    encoder
        .finish()
        .expect("dispatch_indirect is wired, so finish succeeds");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateCommandEncoder",
            "BeginComputePass",
            "DispatchIndirect",
            "EndComputePass",
            "Finish",
        ],
        "the indirect dispatch encodes its own command inside the pass"
    );
    let Some(crate::Command::DispatchIndirect { buffer, offset }) = commands.get(2) else {
        panic!("the third command is the indirect dispatch: {commands:?}");
    };
    assert_eq!(*buffer, args, "the argument buffer crosses");
    assert_eq!(*offset, 256, "the byte offset crosses");
}

/// **An indirect draw's offset and stride are checked before anything is
/// encoded; its bound is left to the browser, deliberately.**
///
/// `crcbl_hal::indirect` states three rules for stepping an array of argument
/// structures. This encoder holds a channel and a handle pool and cannot reach
/// a buffer's length, so it calls `check_layout` — the offset and the stride —
/// and the browser answers the third against the buffer itself. Those first two
/// are the ones no API reports: a misaligned indirect offset is
/// `VUID-vkCmdDrawIndirect-offset-02710`, which has no error code at all.
///
/// **Both halves are the check.** The refusals alone would be satisfied by an
/// encoder that refused every indirect draw, so a legal one — including one
/// whose offset is far past any buffer this test could name — must still reach
/// the stream with its four fields intact. That last row is the honest half of
/// the bound: it is not checked here, and a test claiming otherwise would be
/// claiming a check that does not exist.
///
/// **What turns it red.** Encoding before the check, so a refused draw still
/// reaches the stream; checking the indexed form against the four-word
/// structure, which accepts a 16-byte stride that reads a word short every
/// structure after the first; or reaching for the bound, which would refuse the
/// far-offset row this backend has no length to judge.
#[test]
fn an_indirect_draws_offset_and_stride_are_checked_before_it_is_encoded() {
    use crcbl_hal::DrawIndirect;

    let (channel, device) = device_on_fresh_channel();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");
    let args: BufferHandle = Handle::from_bits((9 << 32) | 3).expect("a real handle");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    // One draw never strides, so `stride: 0` is legal here.
    encoder.draw_indirect(&DrawIndirect {
        args,
        offset: 16,
        draw_count: 1,
        stride: 0,
    });
    // Two five-word structures 32 bytes apart: a padded stride, honoured.
    encoder.draw_indexed_indirect(&DrawIndirect {
        args,
        offset: 64,
        draw_count: 2,
        stride: 32,
    });
    // Past the end of any buffer a browser would hand back — and encoded, because
    // the bound is the browser's rule to enforce and this encoder has no length
    // to enforce it with.
    encoder.draw_indirect(&DrawIndirect {
        args,
        offset: 1 << 40,
        draw_count: 1,
        stride: 0,
    });
    encoder
        .finish()
        .expect("three legal argument layouts, so finish succeeds");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateCommandEncoder",
            "DrawIndirect",
            "DrawIndexedIndirect",
            "DrawIndirect",
            "Finish",
        ],
        "a legal indirect draw encodes a command of its own"
    );
    let Some(crate::Command::DrawIndexedIndirect {
        buffer,
        offset,
        draw_count,
        stride,
    }) = commands.get(2)
    else {
        panic!("the third command is the indexed indirect draw: {commands:?}");
    };
    assert_eq!(
        (*buffer, *offset, *draw_count, *stride),
        (args, 64, 2, 32),
        "all four fields cross unchanged"
    );

    for (what, indexed, draw) in [
        (
            "an offset that is not a multiple of four",
            false,
            DrawIndirect {
                args,
                offset: 2,
                draw_count: 1,
                stride: 0,
            },
        ),
        (
            "a stride below one 16-byte structure",
            false,
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: 12,
            },
        ),
        (
            "a stride below one 20-byte indexed structure",
            true,
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: 16,
            },
        ),
        (
            "a stride that is not a multiple of four",
            false,
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: 18,
            },
        ),
    ] {
        // A fresh channel each time: the refusal is asserted by what the stream
        // does *not* hold, which a shared one would carry over.
        let (channel, device) = device_on_fresh_channel();
        let queue = device
            .queue(QueueKind::Graphics)
            .expect("the graphics queue");
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        if indexed {
            encoder.draw_indexed_indirect(&draw);
        } else {
            encoder.draw_indirect(&draw);
        }
        let finished = encoder.finish();
        assert!(
            matches!(finished, Err(HalError::InvalidDescriptor(_))),
            "{what} must be refused at finish, and finish answered {finished:?}"
        );

        let commands = channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode");
        let names: Vec<_> = commands.iter().map(crate::Command::name).collect();
        assert_eq!(
            names,
            vec!["CreateCommandEncoder"],
            "{what}: nothing is encoded for a draw that was refused"
        );
    }
}
