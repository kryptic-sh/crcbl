use crcbl_hal::ImageAspect;

use super::shim::{
    __crcbl_web_gpu_probe_bind_group, __crcbl_web_gpu_probe_buffer, __crcbl_web_gpu_probe_image,
    __crcbl_web_gpu_probe_image_view, __crcbl_web_gpu_probe_sampler, __crcbl_web_gpu_probe_surface,
};
use super::*;
use crate::Command;
use crate::probe::shim::{
    __crcbl_web_gpu_probe_adapter_state, __crcbl_web_gpu_probe_adapters,
    __crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state,
};
use crate::probe::tests::{grant, granted, open_device, take_frame, waiting_replies};
use crate::probe::{ADAPTER_UNASKED, DEVICE_UNASKED, DEVICE_WAITING};
use crate::web::shim::__crcbl_web_gpu_stream_len;

/// The surface half, which is one export and one command: the page's canvas
/// id goes out and the handle wasm named goes with it.
#[test]
fn the_surface_export_encodes_one_create_surface_naming_the_canvas() {
    assert_eq!(__crcbl_web_gpu_probe_surface(7), 1);
    assert_eq!(
        take_frame(),
        vec![Command::CreateSurface {
            surface: PROBE_SURFACE,
            canvas_id: 7,
        }]
    );
}
/// **Nothing waits on it**, and that is the difference from its two
/// neighbours rather than an omission: `create_surface` has no reply, so a
/// registered wait would hold a slot in a bounded set for ever.
#[test]
fn the_surface_request_registers_no_wait_because_nothing_answers_it() {
    assert_eq!(__crcbl_web_gpu_probe_surface(7), 1);
    assert_eq!(waiting_replies(), 0);
    assert_eq!(take_frame().len(), 1);

    // The same channel, one command later, does register one — so the zero
    // above is this command's shape and not a counter that never moves.
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(waiting_replies(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);
}
/// It needs no adapter and no device, which is what lets the browser gate
/// drive it as its own group: `Instance::create_surface` is an instance
/// method, and the seam lets a caller make a surface before any device
/// exists.
#[test]
fn a_surface_request_needs_neither_an_adapter_nor_a_device() {
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_UNASKED);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_UNASKED);
    assert_eq!(__crcbl_web_gpu_probe_surface(3), 1);
    assert_eq!(
        take_frame(),
        vec![Command::CreateSurface {
            surface: PROBE_SURFACE,
            canvas_id: 3,
        }]
    );
}
/// The buffer half: one export, one command, and the descriptor this module
/// fixed — with the size the caller passed, which is the one field a browser
/// can be held to.
#[test]
fn the_buffer_export_encodes_one_create_buffer_with_the_size_it_was_given() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_buffer(4096), 1);
    assert_eq!(
        take_frame(),
        vec![Command::CreateBuffer {
            buffer: PROBE_BUFFER,
            label: Some("crcbl-webgpu probe buffer".into()),
            size: 4096,
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        }]
    );
}
/// The size is the caller's rather than this module's, so a second call with
/// a different one has to move it — otherwise the browser gate is comparing
/// `GPUBuffer.size` against a constant.
#[test]
fn the_buffer_size_is_the_one_the_caller_asked_for() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_buffer(64), 1);
    let commands = take_frame();
    let [Command::CreateBuffer { size, .. }] = commands.as_slice() else {
        panic!("the frame carries one CreateBuffer: {commands:?}");
    };
    assert_eq!(*size, 64);
}
/// **Nothing waits on it**, which is the difference from the two answered
/// commands and the same shape `create_surface` has: a creation is answered
/// by nothing, so a registered wait would hold a slot for a reply that is
/// never coming.
#[test]
fn the_buffer_request_registers_no_wait_because_nothing_answers_it() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_buffer(64), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 1);
}
/// **A device has to have opened first**, and nothing may be encoded before
/// one has: `Device::create_buffer` is a device method, and a page with no
/// device has nothing to call `createBuffer` on.
#[test]
fn a_buffer_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_buffer(64), 0);
    // Not even a channel: refusing before installing one is what keeps the
    // "another channel is installed" answer meaningful.
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    // …and it is still refused while the device request is in flight.
    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_buffer(64), 0);
    assert_eq!(take_frame().len(), 1);
}
/// A buffer handle and a surface handle may carry identical bits, and the
/// probe's two do — the opcode is what says which table an id indexes, so a
/// replayer with one table for both would file the second over the first.
#[test]
fn the_probes_buffer_and_surface_name_the_same_handle_bits() {
    assert_eq!(PROBE_BUFFER.to_bits(), PROBE_SURFACE.to_bits());
}
/// And so do the image and its view, which is the pair where the sharing
/// costs the most: a view and the image it views are alive at the same time,
/// so a replayer with one table would overwrite the image with its own view.
#[test]
fn the_probes_image_and_view_name_the_same_handle_bits_as_everything_else() {
    assert_eq!(PROBE_IMAGE.to_bits(), PROBE_BUFFER.to_bits());
    assert_eq!(PROBE_IMAGE_VIEW.to_bits(), PROBE_IMAGE.to_bits());
}
/// The image half: one export, one command, and the descriptor this module
/// fixed — with the three numbers the caller passed, which are the ones a
/// browser reports back off the `GPUTexture` it made.
#[test]
fn the_image_export_encodes_one_create_image_with_the_extent_it_was_given() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_image(256, 128, 4), 1);
    assert_eq!(
        take_frame(),
        vec![Command::CreateImage {
            image: PROBE_IMAGE,
            label: Some("crcbl-webgpu probe image".into()),
            image_type: ImageType::D2,
            extent: Extent3d::d2(256, 128),
            format: Format::Rgba8Unorm,
            mip_levels: 4,
            samples: 1,
            usage: ImageUsage::SAMPLED | ImageUsage::TRANSFER_DST,
        }]
    );
}
/// The extent and the mip count are the caller's rather than this module's,
/// so a second call with different ones has to move them — otherwise the
/// browser gate is comparing `GPUTexture.width` against a constant.
#[test]
fn the_image_extent_and_mip_count_are_the_ones_the_caller_asked_for() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_image(64, 32, 2), 1);
    let commands = take_frame();
    let [
        Command::CreateImage {
            extent, mip_levels, ..
        },
    ] = commands.as_slice()
    else {
        panic!("the frame carries one CreateImage: {commands:?}");
    };
    assert_eq!(*extent, Extent3d::d2(64, 32));
    assert_eq!(*mip_levels, 2);
}
/// The view half, and the field this whole pair exists to put on the wire:
/// both counts are [`ImageSubresourceRange::ALL`], which crosses verbatim
/// and which only the replayer can resolve.
#[test]
fn the_view_export_encodes_one_create_image_view_carrying_the_sentinel() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_image_view(), 1);
    assert_eq!(
        take_frame(),
        vec![Command::CreateImageView {
            view: PROBE_IMAGE_VIEW,
            label: Some("crcbl-webgpu probe view".into()),
            image: PROBE_IMAGE,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 0,
                mip_count: ImageSubresourceRange::ALL,
                base_layer: 0,
                layer_count: ImageSubresourceRange::ALL,
            },
        }]
    );
}
/// **Nothing waits on either**, which is the shape both creations share with
/// the buffer and the surface: a creation is answered by nothing, so a
/// registered wait would hold a slot for a reply that never comes.
#[test]
fn the_image_requests_register_no_wait_because_nothing_answers_them() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_image(8, 8, 1), 1);
    assert_eq!(__crcbl_web_gpu_probe_image_view(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 2);
}
/// **A device has to have opened first**, for the buffer export's reason:
/// `Device::create_image` and `Device::create_image_view` are device
/// methods, and a page with no device has nothing to call them on.
#[test]
fn an_image_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_image(8, 8, 1), 0);
    assert_eq!(__crcbl_web_gpu_probe_image_view(), 0);
    // Not even a channel: refusing before installing one is what keeps the
    // "another channel is installed" answer meaningful.
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    // …and both are still refused while the device request is in flight.
    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_image(8, 8, 1), 0);
    assert_eq!(__crcbl_web_gpu_probe_image_view(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// And so does the sampler, which makes four kinds on one set of bits.
#[test]
fn the_probes_sampler_names_the_same_handle_bits_as_everything_else() {
    assert_eq!(PROBE_SAMPLER.to_bits(), PROBE_IMAGE_VIEW.to_bits());
}
/// The sampler half: one export, one command, and the descriptor this module
/// fixed — sentinel and comparison included, because those are the two
/// fields a browser can refuse and the two a wrong translation would change
/// without saying so.
#[test]
fn the_sampler_export_encodes_one_create_sampler_carrying_the_no_limit_sentinel() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_sampler(), 1);
    assert_eq!(
        take_frame(),
        vec![Command::CreateSampler {
            sampler: PROBE_SAMPLER,
            label: Some("crcbl-webgpu probe sampler".into()),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Linear,
            address_mode: [
                SamplerAddressMode::ClampToEdge,
                SamplerAddressMode::Repeat,
                SamplerAddressMode::MirrorRepeat,
            ],
            lod_min: 0.0,
            lod_max: f32::MAX,
            anisotropy: 1.0,
            compare: Some(CompareOp::Greater),
        }]
    );
}
/// The sentinel is the seam's own, not a large number this module picked:
/// the probe's `lod_max` has to be the one `SamplerDesc::default` carries,
/// or the gate is putting some other value in front of the browser.
#[test]
fn the_probe_samplers_lod_max_is_the_default_descriptors_no_limit() {
    assert_eq!(
        PROBE_SAMPLER_DESC.lod_max.to_bits(),
        SamplerDesc::default().lod_max.to_bits()
    );
    // …and the three address modes are three different ones, so all three
    // spellings the replayer knows are exercised at once.
    let [u, v, w] = PROBE_SAMPLER_DESC.address_mode;
    assert!(u != v && v != w && u != w);
}
/// **Nothing waits on it**, for the image pair's reason.
#[test]
fn the_sampler_request_registers_no_wait_because_nothing_answers_it() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_sampler(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 1);
}
/// **A device has to have opened first**, for the image pair's reason:
/// `Device::create_sampler` is a device method too.
#[test]
fn a_sampler_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_sampler(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_sampler(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// And so does the bind group, which makes six kinds on one set of bits.
#[test]
fn the_probes_bind_group_names_the_same_handle_bits_as_everything_else() {
    assert_eq!(PROBE_BIND_GROUP.to_bits(), PROBE_SAMPLER.to_bits());
}
/// The bind-group half: **one export, a whole frame.** A bind group names a
/// live layout and live resources, so the export encodes the layout, the
/// buffer, the image, its view and the sampler before the group — and the
/// group itself carries one handle into each of three resource tables.
#[test]
fn the_bind_group_export_encodes_the_layout_its_resources_and_the_group() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_bind_group(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateBindGroupLayout",
            "CreateBuffer",
            "CreateImage",
            "CreateImageView",
            "CreateSampler",
            "CreateBindGroup",
        ],
        "the frame builds the layout and resources before the group"
    );
    assert_eq!(
        commands.last(),
        Some(&Command::CreateBindGroup {
            group: PROBE_BIND_GROUP,
            label: Some("crcbl-webgpu probe bind group".into()),
            layout: PROBE_BIND_GROUP_LAYOUT,
            entries: PROBE_BIND_GROUP_ENTRIES.to_vec(),
            variable_count: None,
        })
    );
}
/// **Nothing waits on the frame**, for the image pair's reason: every command
/// in it is a creation, and a creation is answered by nothing.
#[test]
fn the_bind_group_request_registers_no_wait_because_nothing_answers_it() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_bind_group(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 6);
}
/// **A device has to have opened first**, for the sampler export's reason:
/// every command the frame carries is a device method.
#[test]
fn a_bind_group_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_bind_group(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_bind_group(), 0);
    assert_eq!(take_frame().len(), 1);
}
