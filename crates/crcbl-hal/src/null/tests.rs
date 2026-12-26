//! Unit tests for the null backend.
//!
//! The "is the seam usable from outside the crate" property is checked by
//! `tests/seam_from_outside.rs` instead — an in-crate test can reach private
//! items and so cannot prove anything about leakage.

mod bindings;
mod devices;
mod mesh;
mod ownership;
mod pipelines;
mod queries;
mod readback;
mod recording;
mod resources;
mod semaphores;
mod swapchain;

use super::*;

use crate::{
    BindGroupLayoutEntry, BindingKind, BindingModel, BufferUsage, ClearValue, ColorAttachment,
    ColorTargetState, DepthStencilState, Extent3d, GeometryPath, ImageAspect,
    ImageSubresourceRange, ImageViewType, LightingPath, LoadOp, MultisampleState, PrimitiveState,
    PushConstantRange, ResourceState, SampleType, SemaphoreSignal, ShaderEntry, StoreOp, depth,
};

/// The SPIR-V magic number, so test modules look like modules.
const SPIRV: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 0, 0];

fn boxed(instance: NullInstance) -> (Recorder, Box<dyn Instance>) {
    let recorder = instance.recorder();
    (recorder, Box::new(instance))
}

/// Opens a device that enables everything the adapter offers.
///
/// `DeviceDesc::for_adapter` alone enables only `GPU_DRIVEN`; optional features
/// must be *asked* for, which is the behaviour a real backend has and the reason
/// this helper spells it out.
fn open(instance: &dyn Instance) -> Box<dyn Device> {
    let adapters = instance.adapters();
    instance
        .create_device(&DeviceDesc {
            optional_features: Features::all(),
            ..DeviceDesc::for_adapter(adapters[0].id)
        })
        .expect("the gpu_driven adapter has compute and a timeline semaphore")
}

/// **A mesh dispatch's arguments are stepped by the same rules a draw's are.**
///
/// `plan_mesh_indirect` had been on the seam with no caller since the argument
/// rules moved there: `draw_mesh_tasks_indirect` recorded whatever offset,
/// stride and count it was handed. The structure is three words rather than a
/// draw's four or five, and every other rule is the same one, because they are
/// all rules about stepping an array of structures in a buffer.
///
/// **What turns it red.** Dropping the call — the first refusal. Measuring the
/// arguments against a draw structure rather than a mesh one — the third, where
/// a stride of twelve is one whole mesh structure and less than a draw's
/// sixteen. The accepting arm is what stops the refusals going vacuous.
#[test]
fn a_mesh_dispatch_is_held_to_the_seams_argument_rules() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let args = device
        .create_buffer(&BufferDesc {
            label: Some("mesh dispatch args"),
            size: 64,
            usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    let pass = RenderPassDesc {
        label: Some("mesh indirect"),
        color_attachments: &[],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(16, 16),
        timestamp_writes: None,
        statistics_writes: None,
    };
    let record = |draw: DrawIndirect| {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.begin_render_pass(&pass);
        encoder.draw_mesh_tasks_indirect(&draw);
        encoder.end_render_pass();
        encoder.finish()
    };
    let stride = u32::try_from(crate::MESH_DISPATCH_ARGS_BYTES).expect("three words fit a u32");

    recorder.clear();
    // Two tightly packed structures from an aligned offset: the last byte read
    // is 4 + 12 + 12 = 28, inside 64.
    record(DrawIndirect {
        args,
        offset: 4,
        draw_count: 2,
        stride,
    })
    .expect("a mesh dispatch inside its buffer obeys the seam's rules");

    for (draw, what) in [
        (
            DrawIndirect {
                args,
                offset: 2,
                draw_count: 1,
                stride: 0,
            },
            "an offset that is not a multiple of four",
        ),
        (
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: stride - 4,
            },
            "a stride below one three-word structure",
        ),
        (
            DrawIndirect {
                args,
                offset: 56,
                draw_count: 1,
                stride: 0,
            },
            "one structure that starts eight bytes from the end",
        ),
    ] {
        let error = record(draw).expect_err(&format!(
            "{what} must fail the finish with an InvalidDescriptor"
        ));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }
}

/// **An indirect draw is held to the seam's argument rules, all three of them,
/// with no device in the room.**
///
/// [`crate::indirect`] states them once — a four-byte-aligned offset, a stride
/// no smaller than one argument structure, and structures that fit inside the
/// buffer — and this backend is the only one that can answer all three in a
/// unit test: it recorded the buffer's size when it created it, where
/// `crcbl-vk` needs a device and `crcbl-webgpu`'s encoder cannot reach a length
/// at all. None of the three is a mistake an API reports: a misaligned indirect
/// offset is `VUID-vkCmdDrawIndirect-offset-02710`, which has no error code —
/// the driver reads the arguments from the wrong bytes and draws something else.
///
/// **The legal draws are half the test.** A check that refused every indirect
/// draw would satisfy the refusals below and break every frame in the
/// workspace, so the accepting side runs first: a multi-draw at a padded
/// stride and a one-draw caller's `stride: 0`, which the seam accepts because
/// a single draw never strides.
///
/// **What turns it red.** Dropping the check from `draw_indirect` or
/// `draw_indexed_indirect` turns its refusals green; using
/// [`structure_bytes`](crate::structure_bytes)`(false)` for the indexed form
/// accepts a 16-byte stride that skips a word of every structure after the
/// first; measuring the buffer by its recorded `bytes` rather than its `size`
/// refuses the legal draws too, because a device-local buffer keeps no
/// contents.
#[test]
fn an_indirect_draw_is_held_to_the_seams_argument_rules() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let args = device
        .create_buffer(&BufferDesc {
            label: Some("draw args"),
            size: 64,
            usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    // Attachment-less: this test is about the arguments, and a pass with no
    // views to resolve keeps the recorded stream to the draws themselves.
    let pass = RenderPassDesc {
        label: Some("indirect"),
        color_attachments: &[],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(16, 16),
        timestamp_writes: None,
        statistics_writes: None,
    };

    recorder.clear();
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass);
    // Two structures 32 bytes apart from offset 4: a padded stride, which is
    // what `Capability::IndirectArgumentPaddedStride` promises is honoured
    // rather than tightened. Last byte read is 4 + 32 + 16 = 52, inside 64.
    encoder.draw_indirect(&DrawIndirect {
        args,
        offset: 4,
        draw_count: 2,
        stride: 32,
    });
    // One draw never strides, so `stride: 0` is legal and never told to an API.
    encoder.draw_indexed_indirect(&DrawIndirect {
        args,
        offset: 0,
        draw_count: 1,
        stride: 0,
    });
    encoder.end_render_pass();
    encoder.finish().expect("both draws obey the seam's rules");
    recorder.assert_valid();
    assert_eq!(
        recorder.command_names(),
        vec![
            "BeginRenderPass",
            "DrawIndirect",
            "DrawIndexedIndirect",
            "EndRenderPass",
        ]
    );

    // One encoder per refusal: the first hard failure is the one `finish`
    // reports, so a second on the same encoder would be masked.
    for (what, command, indexed, draw) in [
        (
            "an offset that is not a multiple of four",
            "DrawIndirect",
            false,
            DrawIndirect {
                args,
                offset: 2,
                draw_count: 1,
                stride: 16,
            },
        ),
        (
            "a stride below one 16-byte structure",
            "DrawIndirect",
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
            "DrawIndexedIndirect",
            true,
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: 16,
            },
        ),
        (
            "two structures 32 bytes apart from offset 32 of a 64-byte buffer",
            "DrawIndirect",
            false,
            DrawIndirect {
                args,
                offset: 32,
                draw_count: 2,
                stride: 32,
            },
        ),
    ] {
        recorder.clear();
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.begin_render_pass(&pass);
        if indexed {
            encoder.draw_indexed_indirect(&draw);
        } else {
            encoder.draw_indirect(&draw);
        }
        encoder.end_render_pass();

        let Err(HalError::InvalidDescriptor(reported)) = encoder.finish() else {
            panic!("{what} must fail the finish with an InvalidDescriptor");
        };
        let errors = recorder.validation_errors();
        let Some(ValidationError::InvalidIndirectArguments {
            command: recorded_command,
            message,
        }) = errors
            .iter()
            .find(|error| matches!(error, ValidationError::InvalidIndirectArguments { .. }))
        else {
            panic!("{what} must be recorded as well as reported: {errors:?}");
        };
        assert_eq!(*recorded_command, command, "{what}");
        assert_eq!(
            *message, reported,
            "{what}: `finish` reports the seam's own message, unchanged"
        );
        // A `finish` that fails publishes no stream at all — it returns before
        // the commands reach the recorder — so the refusal above is the whole
        // of what a test can read back, which is why it is recorded and not
        // only returned.
        assert!(
            recorder.command_names().is_empty(),
            "{what}: a failed finish commits nothing"
        );
    }

    device.destroy_buffer(args);
}

/// **A count-limited draw is held to the seam's rules too — the argument array
/// its plain form already had, and the count word's own offset and bound.**
///
/// [`crate::indirect::plan_count_structures`] states them, and this backend is
/// again the only one that can answer every one without a device: `crcbl-vk`
/// needs a live device to measure either buffer and `crcbl-webgpu` refuses the
/// call outright, WebGPU having no count-buffer draw. None of these is a
/// mistake an API reports: `vkCmdDrawIndirectCount` states `countBufferOffset`'s
/// alignment and range as valid-usage conditions with no error code behind them,
/// so a count word past the end of its buffer means the driver fetches a draw
/// count out of whatever is there and issues that many draws.
///
/// **The legal draws are half the test.** `crcbl-render`'s `EmitTail::Count`
/// path records one of these per bucket every frame, so a check that refused
/// them all would satisfy every refusal below and break the engine. The
/// accepting side runs first, and it includes the case that would go red if the
/// buffers were measured by their recorded `bytes` rather than their `size`:
/// both are device-local, so `bytes` is empty and every count-limited draw
/// would be refused.
///
/// **What turns it red.** Dropping the check from `draw_indirect_count` or
/// `draw_indexed_indirect_count` turns its refusals green; measuring the
/// *argument* buffer where the *count* buffer belongs accepts the count word
/// hanging off the end of the smaller one; using
/// [`structure_bytes`](crate::structure_bytes)`(false)` for the indexed form
/// accepts a 16-byte stride that skips a word of every structure after the
/// first.
#[test]
fn a_count_limited_draw_is_held_to_the_seams_argument_rules() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let indirect_buffer = |label, size| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("buffer")
    };
    let args = indirect_buffer("count draw args", 64);
    // Two `u32` counts, so an offset of 4 is the last one that fits.
    let counts = indirect_buffer("count draw counts", 8);
    let pass = RenderPassDesc {
        label: Some("indirect count"),
        color_attachments: &[],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(16, 16),
        timestamp_writes: None,
        statistics_writes: None,
    };

    recorder.clear();
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass);
    // Two structures 32 bytes apart from offset 0 — a padded stride — with the
    // count at the last offset its 8-byte buffer has room for. Last argument
    // byte read is 32 + 16 = 48, inside 64.
    encoder.draw_indirect_count(&DrawIndirectCount {
        args,
        args_offset: 0,
        count_buffer: counts,
        count_offset: 4,
        max_draw_count: 2,
        stride: 32,
    });
    // Up to one draw never strides, so `stride: 0` is legal here for the reason
    // it is legal in the plain form.
    encoder.draw_indexed_indirect_count(&DrawIndirectCount {
        args,
        args_offset: 44,
        count_buffer: counts,
        count_offset: 0,
        max_draw_count: 1,
        stride: 0,
    });
    encoder.end_render_pass();
    encoder.finish().expect("both draws obey the seam's rules");
    recorder.assert_valid();
    assert_eq!(
        recorder.command_names(),
        vec![
            "BeginRenderPass",
            "DrawIndirectCount",
            "DrawIndexedIndirectCount",
            "EndRenderPass",
        ]
    );

    // One encoder per refusal: the first hard failure is the one `finish`
    // reports, so a second on the same encoder would be masked.
    for (what, command, indexed, draw) in [
        (
            "a count offset that is not a multiple of four",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 0,
                count_buffer: counts,
                count_offset: 2,
                max_draw_count: 1,
                stride: 16,
            },
        ),
        (
            "a count word whose last byte is past its 8-byte buffer",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 0,
                count_buffer: counts,
                count_offset: 8,
                max_draw_count: 1,
                stride: 16,
            },
        ),
        (
            "an argument offset that is not a multiple of four",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 2,
                count_buffer: counts,
                count_offset: 0,
                max_draw_count: 1,
                stride: 16,
            },
        ),
        (
            "a stride below one 20-byte indexed structure",
            "DrawIndexedIndirectCount",
            true,
            DrawIndirectCount {
                args,
                args_offset: 0,
                count_buffer: counts,
                count_offset: 0,
                max_draw_count: 2,
                stride: 16,
            },
        ),
        (
            "two structures 32 bytes apart from offset 32 of a 64-byte buffer",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 32,
                count_buffer: counts,
                count_offset: 0,
                max_draw_count: 2,
                stride: 32,
            },
        ),
    ] {
        recorder.clear();
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.begin_render_pass(&pass);
        if indexed {
            encoder.draw_indexed_indirect_count(&draw);
        } else {
            encoder.draw_indirect_count(&draw);
        }
        encoder.end_render_pass();

        let Err(HalError::InvalidDescriptor(reported)) = encoder.finish() else {
            panic!("{what} must fail the finish with an InvalidDescriptor");
        };
        let errors = recorder.validation_errors();
        let Some(ValidationError::InvalidIndirectArguments {
            command: recorded_command,
            message,
        }) = errors
            .iter()
            .find(|error| matches!(error, ValidationError::InvalidIndirectArguments { .. }))
        else {
            panic!("{what} must be recorded as well as reported: {errors:?}");
        };
        assert_eq!(*recorded_command, command, "{what}");
        assert_eq!(
            *message, reported,
            "{what}: `finish` reports the seam's own message, unchanged"
        );
        assert!(
            recorder.command_names().is_empty(),
            "{what}: a failed finish commits nothing"
        );
    }

    device.destroy_buffer(args);
    device.destroy_buffer(counts);
}
