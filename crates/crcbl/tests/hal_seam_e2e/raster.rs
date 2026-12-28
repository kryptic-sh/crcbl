//! Raster fixture, render-pass clear, stencil, indirect draw, polygon mode, and
//! depth clamp.

use crcbl::hal::{
    Barriers,
    BufferDesc,
    BufferImageCopy,
    BufferUsage,
    ClearValue,
    ColorAttachment,
    CommandEncoderDesc,
    DepthStencilAttachment,
    Device,
    DrawIndirect,
    Extent3d,
    Features,
    Format,
    HalError,
    ImageAspect,
    ImageBarrier,
    ImageDesc,
    ImageSubresourceLayers,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewType,
    LoadOp,
    MemoryLocation,
    Offset3d,
    PolygonMode,
    PresentInfo,
    PrimitiveState,
    Rect2d,
    RenderPassDesc,
    ResourceState,
    StoreOp,
    SubmitInfo,
};

use super::harness::{
    CLEAR,
    EXTENT,
    Exercise,
    Headless,
    LEVEL_TOLERANCE,
    POISON,
    assert_no_out_of_band_error,
    expected_level,
    poisoned,
};

// --- a frame's worth of the seam -------------------------------------------

/// A render-pass clear that really reached host memory, in the colour it was
/// given and in the channel order the format names.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/swapchain.rs`. A clear command would put
/// the same bytes there while exercising none of the attachment, load-op or
/// layout machinery everything drawn later is built on — so this goes through
/// [`crcbl::hal::CommandEncoder::begin_render_pass`] with [`LoadOp::Clear`],
/// which is what "clear colour through the graph" means.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_render_pass_clear_reaches_memory_with_the_colour_it_was_given() {
    let headless = Headless::open();
    let device = &headless.device;

    let acquired = device
        .acquire_next_frame(headless.swapchain)
        .expect("the ring always has an image");

    // The swapchain hands over its own view and the extent it was configured at.
    // Neither is derived here — that is the whole point of the two fields.
    assert_eq!(
        acquired.extent, EXTENT,
        "an offscreen ring has no window system to clamp against, so the configured extent \
         is the requested one"
    );

    let pixels = u64::from(EXTENT.0) * u64::from(EXTENT.1) * 4;
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl hal seam e2e readback"),
            size: pixels,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a readback buffer");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl hal seam e2e frame"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            acquired.image,
            ImageSubresourceRange::all(headless.format),
            ResourceState::Undefined,
            ResourceState::ColorAttachment,
        )],
        ..Barriers::default()
    });
    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("clear"),
        color_attachments: &[ColorAttachment {
            view: acquired.view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        }],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(acquired.extent.0, acquired.extent.1),
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.end_render_pass();
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            acquired.image,
            ImageSubresourceRange::all(headless.format),
            ResourceState::ColorAttachment,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_image_to_buffer(&BufferImageCopy {
        buffer: staging,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: acquired.image,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d::default(),
        image_extent: Extent3d::d2(EXTENT.0, EXTENT.1),
    });
    let commands = encoder.finish().expect("recording succeeded");

    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device
        .present(
            headless.queue,
            &PresentInfo {
                swapchain: headless.swapchain,
                waits: acquired.present_semaphore.as_slice(),
                present_id: None,
            },
        )
        .expect("present");

    let mut bytes = poisoned(pixels as usize);
    headless.readback(staging, pixels, &mut bytes);

    // The whole attachment really was cleared, not just part of it.
    let first: [u8; 4] = bytes[0..4].try_into().expect("four bytes");
    assert!(
        bytes.as_chunks::<4>().0.iter().all(|pixel| *pixel == first),
        "the whole render area must be cleared uniformly; got {first:?} then {:?}",
        &bytes[4..8]
    );
    assert_ne!(first, [0, 0, 0, 0], "an all-zero result means nothing ran");
    assert_eq!(first[3], 255, "alpha 1.0 must survive");

    // The channel order in memory follows the format, which is the point of
    // checking it: a backend that ignored it would pass a "not all zero"
    // assertion and produce a blue window.
    let (r, g, b) = match headless.format {
        Format::Bgra8Unorm | Format::Bgra8UnormSrgb => (first[2], first[1], first[0]),
        _ => (first[0], first[1], first[2]),
    };
    assert!(
        r < g && g < b,
        "the clear was {CLEAR:?}, so red < green < blue must survive into memory; got r={r} \
         g={g} b={b} in {:?}",
        headless.format
    );

    // **THE ENCODE HAPPENED, AND THESE ARE THE LEVELS IT PRODUCED.** The
    // ordering above is what this test used to stop at, and it is not enough:
    // `CLEAR` satisfies red < green < blue both encoded and unencoded, so a
    // target that skipped the sRGB encode passed it unchanged. That is the exact
    // shape of the bug the browser build shipped — a swapchain image viewed in
    // the linear counterpart of its own format, so every pass wrote
    // display-referred values that nothing ever encoded — and the only assertion
    // that can tell the two apart is one on the *values*.
    //
    // `CLEAR` is why this is checkable at all: 0 and 1 are fixed points of the
    // transfer function, so the red the seam suites used to clear to reads back
    // identically either way and proves nothing about the encode.
    let want = [
        expected_level(CLEAR[0], headless.format),
        expected_level(CLEAR[1], headless.format),
        expected_level(CLEAR[2], headless.format),
        expected_level(CLEAR[3], headless.format),
    ];
    let (want_r, want_g, want_b) = match headless.format {
        Format::Bgra8Unorm | Format::Bgra8UnormSrgb => (want[2], want[1], want[0]),
        _ => (want[0], want[1], want[2]),
    };
    let off_by = |actual: u8, expected: u8| actual.abs_diff(expected) > LEVEL_TOLERANCE;
    assert!(
        !(off_by(r, want_r) || off_by(g, want_g) || off_by(b, want_b)),
        "the clear {CLEAR:?} reached memory as r={r} g={g} b={b}, and a {:?} target must put \
         r={want_r} g={want_g} b={want_b} there (±{LEVEL_TOLERANCE}).\n  \
         encoded, which is what an sRGB target owes: r={enc_r} g={enc_g} b={enc_b}\n  \
         unencoded, which is what the linear values are: r={lin_r} g={lin_g} b={lin_b}\n  \
         Landing on the unencoded row means the write skipped the sRGB encode — the target \
         was reinterpreted in the linear counterpart of its format somewhere between \
         `create_swapchain` and the attachment — and every frame this backend presents is a \
         transfer function too dark.",
        headless.format,
        enc_r = expected_level(CLEAR[0], Format::Rgba8UnormSrgb),
        enc_g = expected_level(CLEAR[1], Format::Rgba8UnormSrgb),
        enc_b = expected_level(CLEAR[2], Format::Rgba8UnormSrgb),
        lin_r = expected_level(CLEAR[0], Format::Rgba8Unorm),
        lin_g = expected_level(CLEAR[1], Format::Rgba8Unorm),
        lin_b = expected_level(CLEAR[2], Format::Rgba8Unorm),
    );
    eprintln!(
        "crcbl hal seam e2e: the clear reached memory as {first:?} in {:?}, against {want:?}",
        headless.format
    );

    device.destroy_command_buffer(commands);
    device.destroy_buffer(staging);
    headless.finish();
}

// --- the raster path --------------------------------------------------------
//
// One fixture behind five capabilities: a colour target, a storage buffer of
// vertices, and `crcbl-shaders`' committed `triangle` artifact — the only raster
// shader this workspace ships for every one of this suite's targets, in SPIR-V,
// WGSL, MSL and DXIL. [`Raster`] builds that much once per exercise and each
// exercise adds a pipeline that varies exactly one piece of state, so the texel
// that comes back is evidence about that piece and nothing else.

/// The format every raster exercise draws into and reads back.
///
/// **Linear, and not the sRGB spelling the ring prefers.** The fragment stage
/// returns the vertex colour unchanged, so an [`Rgba8Unorm`](Format::Rgba8Unorm)
/// target holds `round(c * 255)` and the comparison against [`expected_level`]
/// is exact to a level. That is also what makes the comparison worth making: a
/// target a backend viewed in this format's sRGB counterpart would encode every
/// write, and each of the colours below lands 30 to 60 levels away encoded — far
/// outside [`LEVEL_TOLERANCE`].
pub(super) const RASTER_FORMAT: Format = Format::Rgba8Unorm;

/// Texels across the colour target.
///
/// **256 is what picks this number**, exactly as it picks [`IMAGE_COPY_WIDTH`],
/// [`DEPTH_COPY_WIDTH`] and [`MSAA_RESOLVE_WIDTH`]: the target is read back
/// through an image→buffer copy, and WebGPU — with `wgpu` behind it, which is a
/// backend this suite runs — requires such a copy's row pitch to be a multiple
/// of 256 bytes. A [`RASTER_FORMAT`] row this wide is exactly 256 bytes.
pub(super) const RASTER_WIDTH: u32 = 64;

/// Rows of the colour target.
///
/// Enough that [`RASTER_TRIANGLE`] covers a wide interior, so the centre texel
/// the exercises read sits many texels away from every edge — which is what lets
/// a wireframe be told from a fill by one texel rather than by a threshold.
pub(super) const RASTER_HEIGHT: u32 = 64;

/// Bytes the colour target occupies, and so the size of every buffer that
/// primes or reads it.
const RASTER_BYTES: u64 = RASTER_WIDTH as u64 * RASTER_HEIGHT as u64 * 4;

/// The triangle every raster exercise draws, in clip space.
///
/// **Symmetric about `x = 0` and containing the origin with room to spare**, so
/// the target's centre texel is inside it whichever sign convention clip-space Y
/// carries — Vulkan's, which `crcbl-vk` flips back with a negative-height
/// viewport, or the +Y-up one every other backend has natively. This suite is
/// not the place a Y flip is caught (`tests/render_e2e.rs` and `crcbl-vk`'s
/// golden triangle are), and a sample that moved with the convention would make
/// every verdict below a claim about the convention instead of about the
/// capability.
const RASTER_TRIANGLE: [[f32; 2]; 3] = [[-0.8, -0.8], [0.8, -0.8], [0.0, 0.8]];

/// Vertices one triangle contributes to the storage buffer.
pub(super) const RASTER_TRIANGLE_VERTICES: u32 = RASTER_TRIANGLE.len() as u32;

/// The clip-space depth of a triangle that is inside the volume.
///
/// Anywhere in `0..=1` would do; the middle is chosen so neither plane is near.
const RASTER_DEPTH: f32 = 0.5;

/// The clip-space depth of the triangle [`exercise_depth_clamp`] draws.
///
/// Past the far plane at `w = 1`, so the primitive is culled entirely by the
/// clip stage and survives only where depth clamping replaced that clip. Nothing
/// else about it differs from the triangles above.
const RASTER_DEPTH_BEYOND_FAR: f32 = 1.5;

/// What every raster pass clears its colour target to.
///
/// Three different channels and none of them a fixed point of the sRGB transfer
/// function, for [`CLEAR`]'s reasons. It is the "the pass ran and the draw did
/// not land" reading, which is what most of the [`Exercise::SilentlyIgnored`]
/// arms below rest on.
pub(super) const RASTER_BACKGROUND: [f32; 4] = [0.1, 0.3, 0.5, 1.0];

/// The colour of the first triangle in the pair.
pub(super) const RASTER_FIRST: [f32; 4] = [0.9, 0.2, 0.6, 1.0];

/// The colour of the second triangle in the pair.
///
/// Drawn after [`RASTER_FIRST`] wherever a draw covers both, so "the second
/// triangle was reached" is a colour rather than an absence.
pub(super) const RASTER_SECOND: [f32; 4] = [0.2, 0.7, 0.35, 1.0];

/// The colour of the triangle at [`RASTER_DEPTH_BEYOND_FAR`].
const RASTER_BEYOND: [f32; 4] = [0.6, 0.15, 0.85, 1.0];

/// The byte every channel of the colour target holds before the pass.
///
/// [`MSAA_RESOLVE_POISON`]'s job for this fixture, and it answers a different
/// question from the four colours: they separate "which draw landed", this
/// separates "the render pass ran at all". Every pass here loads with
/// [`LoadOp::Clear`], so a texel that still holds this was never touched by a
/// pass — which is a broken fixture rather than a capability verdict, and
/// [`Raster::render_target`] panics on it rather than folding it into one.
const RASTER_POISON: u8 = 0x5B;

/// The value the stencil plane is cleared to, and the reference
/// [`exercise_stencil_reference`]'s surviving draw sets.
const STENCIL_CLEARED: u32 = 0x2A;

/// The reference the second draw sets, which the cleared plane must reject.
const STENCIL_MISS: u32 = 0x11;

// The two references must differ, or the exercise cannot separate a reference
// that was applied from one that was not…
const _: () = assert!(STENCIL_CLEARED != STENCIL_MISS);

// …and neither may be the value a pass opens holding, or a backend that dropped
// `set_stencil_reference` entirely would draw the same picture as one that
// honoured it.
const _: () = assert!(STENCIL_CLEARED != crcbl::hal::stencil::INITIAL_REFERENCE);

const _: () = assert!(STENCIL_MISS != crcbl::hal::stencil::INITIAL_REFERENCE);

/// Bits the stencil comparison reads: all of them.
const STENCIL_READ_MASK: u32 = 0xFF;

/// The depth-stencil formats [`StencilTarget::open`] tries, in the order it
/// tries them.
///
/// **Two, because no single one is a depth-stencil attachment everywhere, and
/// the seam has no way to ask which is.** [`Device::caps`] reports features and
/// numeric limits and no format table at all, so the only probe available is to
/// create the image and look at what came back.
///
/// **A successful `create_image` means a usable image**, for every format this
/// suite knows how to ask about.
///
/// The seam's contract has two acceptable answers and one that is not: return a
/// handle that works, or refuse. What a backend may **not** do is answer `Ok`
/// with a handle the device cannot serve, because a caller has no way to tell
/// that from the good case and finds out at view creation, at pipeline
/// creation, or not at all.
///
/// # This caught a real defect, and it was invisible to every other test
///
/// `crcbl-vk::create_image` never asked the device whether it served the
/// format. `vkCreateImage` is not required to fail for an unsupported
/// format/usage pair, and radv returns success for
/// [`Format::D24UnormS8Uint`] as a depth-stencil attachment while the
/// validation layer reports `VK_ERROR_FORMAT_NOT_SUPPORTED` from
/// `vkGetPhysicalDeviceImageFormatProperties2`. The suite's own raster fixture
/// passed on undefined behaviour once before anyone read the layer output — and
/// it passes *legitimately* now only because it tries
/// [`Format::D32FloatS8Uint`] first, which every native API serves. So the
/// order of that list was hiding the bug from every backend at once.
///
/// # Both error channels, and that is not belt and braces
///
/// A backend may refuse through the return value or through
/// [`Device::take_error`] — `crcbl-mtl` uses the first for this case and
/// `crcbl-webgpu` the second, returning a live-looking handle and letting the
/// replayer's error scope carry the refusal. Reading one channel
/// would score one of them wrong, which is why the raster fixture reads both
/// and why this does.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_created_image_is_one_the_device_can_serve() {
    let headless = Headless::open();
    let device = headless.device.as_ref();
    assert_no_out_of_band_error(device);

    let mut served = 0usize;
    for format in STENCIL_FORMATS {
        let image = match device.create_image(&ImageDesc {
            label: Some("format contract probe"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(RASTER_WIDTH, RASTER_HEIGHT),
            format,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
        }) {
            Ok(image) => image,
            Err(error) => {
                eprintln!(
                    "crcbl hal seam e2e: {format:?} refused as a depth-stencil attachment — \
                     {error}"
                );
                // A refusal must not also leave an error pending: a caller that
                // took the `Err` and carried on would meet it on an unrelated
                // call and blame that one.
                assert!(
                    device.take_error().is_none(),
                    "{format:?} was refused by return value *and* left an error pending, so the \
                     next unrelated call would report it"
                );
                continue;
            }
        };

        // The claim under test. `create_image` said yes; the device gets to
        // disagree exactly once, here, and not later.
        if let Some(error) = device.take_error() {
            device.destroy_image(image);
            panic!(
                "create_image returned Ok for {format:?} as a depth-stencil attachment and the \
                 device then reported {error}. That is the answer a caller cannot act on: the \
                 handle looks live and the failure arrives at view creation, at pipeline \
                 creation, or not at all. Refuse it instead."
            );
        }

        // And a view over it, which is where Vulkan's VUIDs landed when
        // `create_image` had lied.
        let view = device
            .create_image_view(&ImageViewDesc {
                label: Some("format contract probe view"),
                image,
                view_type: ImageViewType::D2,
                format,
                range: ImageSubresourceRange::all(format),
            })
            .unwrap_or_else(|error| {
                panic!(
                    "create_image accepted {format:?} and create_image_view then refused it — \
                     {error}. The image is not one this device serves, and the refusal belongs \
                     at creation where a caller can still choose another format."
                )
            });
        assert_no_out_of_band_error(device);
        device.destroy_image_view(view);
        device.destroy_image(image);
        served += 1;
    }

    // **A combination no device serves, so the refusal path runs somewhere.**
    // Without this the accepting path is all that runs on a capable device —
    // WARP serves both depth formats above, so `crcbl-dx12`'s refusal was
    // untested on the first run of this test and dx12 could not be called clean.
    // A colour format as a depth-stencil attachment is the cheapest input no
    // implementation can honour.
    //
    // **It does not assert a refusal**, deliberately. The claim under test is
    // still "if `create_image` says yes, the image is usable" — a backend that
    // somehow served this would have to serve it *properly*, and that would be
    // a finding rather than a failure. What the case buys is that on every
    // backend which does refuse, the refusal path is exercised at all.
    let impossible = ImageDesc {
        label: Some("format contract probe, impossible"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(RASTER_WIDTH, RASTER_HEIGHT),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
    };
    match device.create_image(&impossible) {
        Err(error) => {
            eprintln!(
                "crcbl hal seam e2e: a colour format as a depth-stencil attachment is refused — \
                 {error}"
            );
            assert!(
                device.take_error().is_none(),
                "the impossible combination was refused by return value *and* left an error \
                 pending, so the next unrelated call would report it"
            );
        }
        Ok(image) => {
            let pending = device.take_error();
            device.destroy_image(image);
            assert!(
                pending.is_none(),
                "create_image returned Ok for a colour format as a depth-stencil attachment and \
                 the device then reported {}. Refuse it instead — the handle looks live and the \
                 failure arrives somewhere a caller cannot attribute it.",
                pending.expect("just checked"),
            );
            eprintln!(
                "crcbl hal seam e2e: this backend serves a colour format as a depth-stencil \
                 attachment, which is worth knowing"
            );
        }
    }

    // **A run where every format was refused proves nothing about the accepting
    // path**, and this suite draws that distinction everywhere else too.
    assert!(
        served > 0,
        "no format in {STENCIL_FORMATS:?} was served as a depth-stencil attachment, so this \
         checked only the refusal path — a device that can render depth at all serves one of them"
    );
    eprintln!(
        "crcbl hal seam e2e: {served} of {} depth-stencil format(s) served, and every \
         accepted one was usable",
        STENCIL_FORMATS.len()
    );
    headless.finish();
}

/// [`Format::D32FloatS8Uint`] is first because it is the one every *native* API
/// has: radv reports `D24_UNORM_S8_UINT` with no
/// `DEPTH_STENCIL_ATTACHMENT` format feature at all, and Metal's
/// `isDepth24Stencil8PixelFormatSupported` answers no on Apple silicon.
/// [`Format::D24UnormS8Uint`] is second and exists for WebGPU, which is the
/// mirror image: `depth24plus-stencil8` is core there and
/// `depth32float-stencil8` is an optional feature.
const STENCIL_FORMATS: [Format; 2] = [Format::D32FloatS8Uint, Format::D24UnormS8Uint];

/// Why [`exercise_stencil_reference`] declines a device that will make neither
/// of [`STENCIL_FORMATS`].
const NO_STENCIL_FORMAT: &str = "this device would not create an image in either of the two depth-stencil formats the seam \
     spells, so there is no stencil plane to compare a reference against";

/// Bytes one `draw_indirect` argument structure occupies.
///
/// `VkDrawIndirectCommand`, `D3D12_DRAW_ARGUMENTS`,
/// `MTLDrawPrimitivesIndirectArguments` and `wgpu::util::DrawIndirectArgs` are
/// the same four 32-bit words in the same order — vertex count, instance count,
/// first vertex, first instance — because a driver reads these bytes directly.
/// The seam does not restate the layout, so this is the one the backends share.
pub(super) const DRAW_ARGS_TIGHT_STRIDE: u32 = 16;

/// The stride [`exercise_indirect_argument_padded_stride`] asks for.
///
/// Twice [`DRAW_ARGS_TIGHT_STRIDE`], so an implementation that read its own
/// packed structures lands on the decoy the exercise puts between the two real
/// arguments rather than on the second of them.
const DRAW_ARGS_PADDED_STRIDE: u32 = DRAW_ARGS_TIGHT_STRIDE * 2;

/// Draws both indirect exercises record, and so the count both need room for.
const RASTER_INDIRECT_DRAWS: u32 = 2;

/// Why an indirect exercise declines a device that cannot record more than one
/// draw from a single call.
///
/// The stride between two argument structures is unobservable with one of them,
/// and so is a count buffer that selects one out of one.
const NO_MULTI_DRAW_INDIRECT: &str = "the observable in both indirect exercises is which of two argument structures a draw read, \
     and this device reports neither MULTI_DRAW_INDIRECT nor a max_draw_indirect_count above one \
     — so a single call can only ever reach the first";

/// One `draw_indirect` argument structure, little-endian.
///
/// `first_vertex` is zero in every one of these and that is deliberate rather
/// than incidental: `triangle.slang`'s `SV_VertexID` compiles to
/// `gl_VertexIndex - gl_BaseVertex` in SPIR-V and to a bare
/// `@builtin(vertex_index)` in WGSL, so a non-zero first vertex indexes a
/// *different* vertex on Vulkan from the one it indexes on wgpu. Every exercise
/// here varies the vertex **count** instead, which every target agrees about.
pub(super) fn raster_draw_args(vertex_count: u32) -> [u8; DRAW_ARGS_TIGHT_STRIDE as usize] {
    let mut out = [0u8; DRAW_ARGS_TIGHT_STRIDE as usize];
    for (slot, value) in [vertex_count, 1, 0, 0].iter().enumerate() {
        out[slot * 4..slot * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    out
}

/// The bytes of one [`RASTER_TRIANGLE`], in the layout
/// `triangle.slang`'s `StructuredBuffer<Vertex>` declares.
///
/// Built out of [`crcbl::shaders::triangle::Vertex`] rather than out of a local
/// struct, so the layout is the one the crate that owns the shader source
/// publishes and cannot drift from it.
fn raster_triangle_bytes(color: [f32; 4], z: f32) -> Vec<u8> {
    let bytes: Vec<u8> = RASTER_TRIANGLE
        .iter()
        .map(|[x, y]| crcbl::shaders::triangle::Vertex {
            position: [*x, *y, z, 1.0],
            color,
        })
        .flat_map(|vertex| {
            vertex
                .position
                .into_iter()
                .chain(vertex.color)
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<u8>>()
        })
        .collect();
    assert_eq!(
        bytes.len(),
        RASTER_TRIANGLE.len() * crcbl::shaders::triangle::VERTEX_STRIDE,
        "the packed vertices are not the stride `triangle.slang` declares, so the vertex stage \
         would read a different struct from the one written"
    );
    bytes
}

/// A linear colour as the four bytes [`RASTER_FORMAT`] stores it in.
pub(super) fn raster_levels(color: [f32; 4]) -> [u8; 4] {
    [
        expected_level(color[0], RASTER_FORMAT),
        expected_level(color[1], RASTER_FORMAT),
        expected_level(color[2], RASTER_FORMAT),
        expected_level(color[3], RASTER_FORMAT),
    ]
}

/// Whether `texel` is `want` to within [`LEVEL_TOLERANCE`] on every channel.
pub(super) fn raster_texel_is(texel: &[u8], want: [u8; 4]) -> bool {
    texel
        .iter()
        .zip(&want)
        .all(|(got, expected)| got.abs_diff(*expected) <= LEVEL_TOLERANCE)
}

/// The texel at `(column, row)` of a whole colour target.
pub(super) fn raster_texel(read: &[u8], column: u32, row: u32) -> [u8; 4] {
    let index = (row * RASTER_WIDTH + column) as usize * 4;
    read[index..index + 4].try_into().expect("four bytes")
}

/// Texels of a whole colour target that are not [`RASTER_BACKGROUND`].
///
/// The number that separates a wireframe from a fill without a threshold — a
/// wireframe leaves the centre clear and still covers texels — and both from a
/// draw that never happened.
pub(super) fn raster_drawn(read: &[u8]) -> usize {
    let background = raster_levels(RASTER_BACKGROUND);
    read.as_chunks::<4>()
        .0
        .iter()
        .filter(|texel| !raster_texel_is(*texel, background))
        .count()
}

/// What one raster pass left in the colour target.
///
/// Two numbers rather than the whole image, because two are what the exercises
/// that draw [`RASTER_TRIANGLE`] actually ask: which colour reached the centre,
/// and how much of the target stopped being the background at all — see
/// [`raster_drawn`] for what the second one separates.
///
/// The one exercise that asks something else — [`exercise_push_constants_on_graphics`],
/// whose two draws deliberately cover *different* columns — reads
/// [`Raster::render_target`] directly rather than widening this.
#[derive(Debug)]
pub(super) struct RasterRead {
    /// The texel at the centre of the target, which [`RASTER_TRIANGLE`] covers.
    centre: [u8; 4],
    /// Texels that are not [`RASTER_BACKGROUND`].
    drawn: usize,
}

impl RasterRead {
    /// Reads the two numbers out of a whole target.
    ///
    /// The two ways the fixture itself can be broken are checked by
    /// [`Raster::render_target`], which is the only thing that produces the
    /// bytes this takes.
    fn from_bytes(read: &[u8]) -> Self {
        assert_eq!(
            read.len(),
            RASTER_BYTES as usize,
            "the readback is not the whole colour target"
        );
        let centre = raster_texel(read, RASTER_WIDTH / 2, RASTER_HEIGHT / 2);
        let drawn = raster_drawn(read);
        Self { centre, drawn }
    }

    /// Whether the centre texel holds `color`.
    fn is(&self, color: [f32; 4]) -> bool {
        raster_texel_is(&self.centre, raster_levels(color))
    }

    /// The centre texel and the levels each known colour would have put there,
    /// for a panic that has to say what the target came back holding.
    fn diagnosis(&self) -> String {
        format!(
            "the centre texel is {:?} and {} of {} texels are not the background.\n  \
             background {:?}\n  first {:?}\n  second {:?}\n  beyond the far plane {:?}",
            self.centre,
            self.drawn,
            RASTER_WIDTH * RASTER_HEIGHT,
            raster_levels(RASTER_BACKGROUND),
            raster_levels(RASTER_FIRST),
            raster_levels(RASTER_SECOND),
            raster_levels(RASTER_BEYOND),
        )
    }
}

/// A depth-stencil attachment one exercise creates for itself.
pub(super) struct StencilTarget {
    image: crcbl::hal::ImageHandle,
    view: crcbl::hal::ImageViewHandle,
    format: Format,
}

impl StencilTarget {
    /// The first of [`STENCIL_FORMATS`] this device will make a depth-stencil
    /// attachment of, or `None` when it will make neither.
    ///
    /// # Both error channels, because the backends use both
    ///
    /// A refusal arrives as a returned [`HalError`] on the native backends —
    /// `crcbl-mtl` answers [`HalError::InvalidDescriptor`] for `D24UnormS8Uint`
    /// on Apple silicon — and out of band on wgpu, where `create_texture`
    /// reports a format the device did not enable through the uncaptured-error
    /// handler and hands back a texture regardless. Reading only the return
    /// value would take that texture and build a pass on it; reading only
    /// [`Device::take_error`] would miss Metal's. So this checks both, and
    /// [`assert_no_out_of_band_error`] runs *first* so that an error already
    /// pending is reported rather than swallowed by the probe.
    fn open(device: &dyn Device) -> Option<Self> {
        assert_no_out_of_band_error(device);
        for format in STENCIL_FORMATS {
            let Ok(image) = device.create_image(&ImageDesc {
                label: Some("raster stencil target"),
                image_type: ImageType::D2,
                extent: Extent3d::d2(RASTER_WIDTH, RASTER_HEIGHT),
                format,
                mip_levels: 1,
                samples: 1,
                usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
            }) else {
                continue;
            };
            if let Some(error) = device.take_error() {
                eprintln!(
                    "crcbl hal seam e2e: {format:?} is not a depth-stencil attachment on this \
                     device — {error}"
                );
                device.destroy_image(image);
                continue;
            }
            let view = device
                .create_image_view(&ImageViewDesc {
                    label: Some("raster stencil target view"),
                    image,
                    view_type: ImageViewType::D2,
                    format,
                    range: ImageSubresourceRange::all(format),
                })
                .expect("a view of an image this device has just created");
            eprintln!("crcbl hal seam e2e: the stencil exercise runs against {format:?}");
            return Some(Self {
                image,
                view,
                format,
            });
        }
        None
    }

    fn destroy(self, device: &dyn Device) {
        device.destroy_image_view(self.view);
        device.destroy_image(self.image);
    }
}

/// A colour target, the geometry the committed `triangle` artifact pulls, and
/// the layout every raster pipeline below is built against.
pub(super) struct Raster {
    color: crcbl::hal::ImageHandle,
    color_view: crcbl::hal::ImageViewHandle,
    /// A host buffer of nothing but [`RASTER_POISON`], copied over the target
    /// before every pass.
    prime: crcbl::hal::BufferHandle,
    /// Host-readable copy target, so the pass's output can be asserted.
    staging: crcbl::hal::BufferHandle,
    /// [`RASTER_FIRST`] at vertices `0..3` and [`RASTER_SECOND`] at `3..6`, so
    /// a draw of three vertices and a draw of six land different colours in the
    /// same texels.
    pair: crcbl::hal::BufferHandle,
    pub(super) pair_group: crcbl::hal::BindGroupHandle,
    /// [`RASTER_BEYOND`] at [`RASTER_DEPTH_BEYOND_FAR`], on its own buffer
    /// because every draw here starts at vertex zero.
    beyond: crcbl::hal::BufferHandle,
    beyond_group: crcbl::hal::BindGroupHandle,
    bind_group_layout: crcbl::hal::BindGroupLayoutHandle,
    pub(super) pipeline_layout: crcbl::hal::PipelineLayoutHandle,
    /// Kept alive rather than destroyed at the first pipeline, because each
    /// exercise builds its own from it.
    module: crcbl::hal::ShaderModuleHandle,
}

impl Raster {
    /// Builds the target, the layout and the module, and stages the geometry in.
    pub(super) fn open(headless: &Headless) -> Self {
        let device = headless.device.as_ref();

        // The premise every verdict below rests on: no two of these colours are
        // within the tolerance the texel comparison uses, so "which draw landed"
        // is answerable from one texel.
        let palette = [
            ("background", RASTER_BACKGROUND),
            ("first", RASTER_FIRST),
            ("second", RASTER_SECOND),
            ("beyond", RASTER_BEYOND),
        ];
        for (index, (name, color)) in palette.iter().enumerate() {
            for (other_name, other) in &palette[index + 1..] {
                assert!(
                    !raster_texel_is(&raster_levels(*color), raster_levels(*other)),
                    "the {name} and {other_name} colours land within {LEVEL_TOLERANCE} of each \
                     other in {RASTER_FORMAT:?} ({:?} against {:?}), so a texel cannot say which \
                     draw reached it",
                    raster_levels(*color),
                    raster_levels(*other),
                );
            }
            assert!(
                !raster_texel_is(&raster_levels(*color), [RASTER_POISON; 4]),
                "the {name} colour lands within {LEVEL_TOLERANCE} of the {RASTER_POISON:#04x} the \
                 target is primed with, so a pass that never ran and one that drew are no longer \
                 distinguishable"
            );
        }

        let color = device
            .create_image(&ImageDesc {
                label: Some("raster colour target"),
                image_type: ImageType::D2,
                extent: Extent3d::d2(RASTER_WIDTH, RASTER_HEIGHT),
                format: RASTER_FORMAT,
                mip_levels: 1,
                samples: 1,
                // Primed by a copy, drawn into by the pass, read back out.
                usage: ImageUsage::COLOR_ATTACHMENT
                    | ImageUsage::TRANSFER_SRC
                    | ImageUsage::TRANSFER_DST,
            })
            .expect("a single-sampled colour image");
        let color_view = device
            .create_image_view(&ImageViewDesc {
                label: Some("raster colour target view"),
                image: color,
                view_type: ImageViewType::D2,
                format: RASTER_FORMAT,
                range: ImageSubresourceRange::all(RASTER_FORMAT),
            })
            .expect("a view of the colour target");

        let prime = device
            .create_buffer(&BufferDesc {
                label: Some("raster prime"),
                size: RASTER_BYTES,
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a host-upload buffer");
        device
            .write_buffer(prime, 0, &vec![RASTER_POISON; RASTER_BYTES as usize])
            .expect("a host-upload buffer is what write_buffer is for");
        let staging = device
            .create_buffer(&BufferDesc {
                label: Some("raster readback"),
                size: RASTER_BYTES,
                usage: BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::HostReadback,
            })
            .expect("a host-readback buffer");

        let mut pair_bytes = raster_triangle_bytes(RASTER_FIRST, RASTER_DEPTH);
        pair_bytes.extend(raster_triangle_bytes(RASTER_SECOND, RASTER_DEPTH));
        let beyond_bytes = raster_triangle_bytes(RASTER_BEYOND, RASTER_DEPTH_BEYOND_FAR);

        let pair = raster_storage_buffer(headless, "raster pair vertices", &pair_bytes);
        let beyond = raster_storage_buffer(headless, "raster beyond vertices", &beyond_bytes);

        let layout_entries = [crcbl::hal::BindGroupLayoutEntry {
            binding: 0,
            visibility: crcbl::hal::ShaderStages::VERTEX,
            // `StructuredBuffer<Vertex>` rather than `RWStructuredBuffer`, which
            // is what makes this read-only on the Rust side too.
            kind: crcbl::hal::BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: crcbl::shaders::triangle::VERTEX_STRIDE as u32,
            },
            count: 1,
            flags: crcbl::hal::BindingFlags::empty(),
        }];
        let bind_group_layout = device
            .create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
                label: Some("raster vertices"),
                entries: &layout_entries,
            })
            .expect("a layout with no descriptor-indexing flags works on every tier");

        let group = |label, buffer| {
            let entries = [crcbl::hal::BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: crcbl::hal::BindingResource::whole_buffer(buffer),
            }];
            device
                .create_bind_group(&crcbl::hal::BindGroupDesc {
                    label: Some(label),
                    layout: bind_group_layout,
                    entries: &entries,
                    variable_count: None,
                })
                .expect("a bind group")
        };
        let pair_group = group("raster pair", pair);
        let beyond_group = group("raster beyond", beyond);

        let set_layouts = [bind_group_layout];
        let pipeline_layout = device
            .create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
                label: Some("raster"),
                bind_group_layouts: &set_layouts,
                push_constants: None,
            })
            .expect("a pipeline layout");

        // All four blobs, because all four backends run this file — the same
        // reason `ComputeProbe::new` passes all four.
        let module = device
            .create_shader_module(&crcbl::hal::ShaderModuleDesc {
                label: Some("triangle.slang"),
                spirv: crcbl::shaders::TRIANGLE.spirv(),
                wgsl: crcbl::shaders::TRIANGLE.wgsl(),
                msl: crcbl::shaders::TRIANGLE.msl(),
                dxil: &crcbl::shaders::TRIANGLE.dxil_containers(),
            })
            .expect("the committed shader is accepted");

        Self {
            color,
            color_view,
            prime,
            staging,
            pair,
            pair_group,
            beyond,
            beyond_group,
            bind_group_layout,
            pipeline_layout,
            module,
        }
    }

    /// A pipeline over this fixture's layout and module, varying only the two
    /// pieces of state the exercises differ in.
    ///
    /// # Errors
    ///
    /// Whatever `create_graphics_pipeline` returned, which for
    /// [`PolygonMode::Line`] and [`PrimitiveState::depth_clamp`] on a device
    /// without the feature is the capability's refusal and is the point.
    pub(super) fn pipeline(
        &self,
        device: &dyn Device,
        label: &'static str,
        primitive: PrimitiveState,
        depth_stencil: Option<crcbl::hal::DepthStencilState>,
    ) -> Result<crcbl::hal::GraphicsPipelineHandle, HalError> {
        raster_pipeline(
            device,
            label,
            self.pipeline_layout,
            self.module,
            &crcbl::shaders::TRIANGLE,
            primitive,
            depth_stencil,
        )
    }

    /// Primes the target, runs `record` inside one render pass, and reads the
    /// target back.
    ///
    /// `record` is the only thing that varies between the exercises, so all of
    /// them go through the same prime, the same clear and the same readback and
    /// a difference in the result is a difference in what was recorded.
    ///
    /// # Errors
    ///
    /// [`render_target`](Self::render_target)'s.
    pub(super) fn render(
        &self,
        headless: &Headless,
        label: &'static str,
        depth: Option<&StencilTarget>,
        record: impl FnOnce(&mut dyn crcbl::hal::CommandEncoder),
    ) -> Result<RasterRead, HalError> {
        let read = self.render_target(headless, label, depth, record)?;
        Ok(RasterRead::from_bytes(&read))
    }

    /// [`render`](Self::render) without the reading: the whole colour target, so
    /// an exercise whose observable is not [`RasterRead`]'s two numbers can ask
    /// its own question of it.
    ///
    /// The two ways the *fixture* can be broken are checked here rather than in
    /// either reader, because they are facts about the pass rather than about
    /// what was drawn in it — and a second reader that forgot to check them
    /// would report a pass that never happened as a capability verdict.
    ///
    /// # Errors
    ///
    /// Whatever `finish` returned. That is where a refusal this seam's encoders
    /// defer surfaces, so the caller reads it as [`Exercise::Refused`] rather
    /// than losing it.
    pub(super) fn render_target(
        &self,
        headless: &Headless,
        label: &'static str,
        depth: Option<&StencilTarget>,
        record: impl FnOnce(&mut dyn crcbl::hal::CommandEncoder),
    ) -> Result<Vec<u8>, HalError> {
        let device = headless.device.as_ref();
        let extent = Extent3d::d2(RASTER_WIDTH, RASTER_HEIGHT);
        let range = ImageSubresourceRange::all(RASTER_FORMAT);
        let subresource = ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        };
        // Whole-subresource, tightly packed and at offset zero, for the reason
        // `RASTER_WIDTH` gives: a partial copy carries row-pitch and
        // buffer-offset alignments that would have to be satisfied by hand.
        let buffer_copy = |buffer| BufferImageCopy {
            buffer,
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image: self.color,
            image_subresource: subresource,
            image_offset: Offset3d { x: 0, y: 0, z: 0 },
            image_extent: extent,
        };

        let mut entering = vec![ImageBarrier::new(
            self.color,
            range,
            ResourceState::Undefined,
            ResourceState::TransferDst,
        )];
        if let Some(target) = depth {
            entering.push(ImageBarrier::new(
                target.image,
                ImageSubresourceRange::all(target.format),
                ResourceState::Undefined,
                ResourceState::DepthStencilWrite,
            ));
        }

        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some(label),
            queue: headless.queue,
        });
        encoder.pipeline_barrier(&Barriers {
            images: &entering,
            ..Barriers::default()
        });
        encoder.copy_buffer_to_image(&buffer_copy(self.prime));
        // The target is an attachment for the pass that draws into it, so the
        // prime's write is ordered against the clear by this transition — the
        // same shape `exercise_msaa_resolve` puts between its prime and its
        // pass.
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                self.color,
                range,
                ResourceState::TransferDst,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
        encoder.begin_render_pass(&RenderPassDesc {
            label: Some(label),
            color_attachments: &[ColorAttachment {
                view: self.color_view,
                resolve: None,
                load: LoadOp::Clear,
                store: StoreOp::Store,
                clear: ClearValue::color(RASTER_BACKGROUND),
            }],
            depth_stencil_attachment: depth.map(|target| DepthStencilAttachment {
                view: target.view,
                // The stencil load below writes the plane, so this attachment is
                // written rather than read and the barrier above matches.
                read_only: false,
                depth_load: LoadOp::Clear,
                depth_store: StoreOp::Discard,
                stencil_load: LoadOp::Clear,
                stencil_store: StoreOp::Discard,
                clear: ClearValue {
                    stencil: STENCIL_CLEARED,
                    ..ClearValue::default()
                },
            }),
            render_area: Rect2d::from_size(RASTER_WIDTH, RASTER_HEIGHT),
            timestamp_writes: None,
            statistics_writes: None,
        });
        encoder.set_viewport(&crcbl::hal::Viewport::from_size(
            RASTER_WIDTH,
            RASTER_HEIGHT,
        ));
        encoder.set_scissor(&Rect2d::from_size(RASTER_WIDTH, RASTER_HEIGHT));
        record(encoder.as_mut());
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                self.color,
                range,
                ResourceState::ColorAttachment,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
        encoder.copy_image_to_buffer(&buffer_copy(self.staging));

        let commands = encoder.finish()?;
        device
            .submit(headless.queue, &SubmitInfo::new(&[commands]))
            .expect("submit");
        device.wait_idle().expect("idle");
        device.destroy_command_buffer(commands);

        let mut read = poisoned(RASTER_BYTES as usize);
        headless.readback(self.staging, RASTER_BYTES, &mut read);
        assert!(
            !read.iter().all(|byte| *byte == POISON),
            "the staging buffer still holds {POISON:#04x} in all {RASTER_BYTES} bytes, so nothing \
             was copied out of the colour target at all — the readback never landed, and this \
             exercise proves nothing about what was drawn either way"
        );
        assert!(
            !read.iter().all(|byte| *byte == RASTER_POISON),
            "every texel still holds the {RASTER_POISON:#04x} the target was primed with, so the \
             render pass never ran: its LoadOp::Clear alone would have replaced this. Nothing \
             about the draw inside it can be read off a pass that did not happen."
        );
        Ok(read)
    }

    pub(super) fn destroy(self, device: &dyn Device) {
        device.destroy_shader_module(self.module);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group(self.beyond_group);
        device.destroy_bind_group(self.pair_group);
        device.destroy_bind_group_layout(self.bind_group_layout);
        device.destroy_buffer(self.beyond);
        device.destroy_buffer(self.pair);
        device.destroy_buffer(self.staging);
        device.destroy_buffer(self.prime);
        device.destroy_image_view(self.color_view);
        device.destroy_image(self.color);
    }
}

/// A graphics pipeline against `layout` and `module`, over the raster fixture's
/// colour target.
///
/// Split out of [`Raster::pipeline`] when [`exercise_push_constants_on_graphics`]
/// needed one built over a *different* layout and module — a layout carrying a
/// push-constant range, and the artifact that reads it. What stays shared is the
/// part that describes the target rather than the exercise: the colour-target
/// state and the multisample state are [`Raster`]'s, and a second copy of them
/// is a second thing to change the day [`RASTER_FORMAT`] does.
///
/// # Errors
///
/// Whatever `create_graphics_pipeline` returned, which for
/// [`PolygonMode::Line`] and [`PrimitiveState::depth_clamp`] on a device without
/// the feature is the capability's refusal and is the point.
pub(super) fn raster_pipeline(
    device: &dyn Device,
    label: &'static str,
    layout: crcbl::hal::PipelineLayoutHandle,
    module: crcbl::hal::ShaderModuleHandle,
    shader: &crcbl::shaders::Shader,
    primitive: PrimitiveState,
    depth_stencil: Option<crcbl::hal::DepthStencilState>,
) -> Result<crcbl::hal::GraphicsPipelineHandle, HalError> {
    let color_targets = [crcbl::hal::ColorTargetState::opaque(RASTER_FORMAT)];
    let entry = |stage| {
        crcbl::hal::ShaderEntry {
            module,
            // The manifest's name rather than a literal, for
            // `ComputeProbe::new`'s reason: it is read out of the artifact's own
            // entry-point table by the compile script.
            entry_point: shader
                .entry_point(stage)
                .expect("the artifact names both of its graphics stages"),
        }
    };
    device.create_graphics_pipeline(&crcbl::hal::GraphicsPipelineDesc {
        label: Some(label),
        layout,
        vertex: entry(crcbl::shaders::Stage::Vertex),
        fragment: Some(entry(crcbl::shaders::Stage::Fragment)),
        primitive,
        depth_stencil,
        multisample: crcbl::hal::MultisampleState::default(),
        color_targets: &color_targets,
    })
}

/// Stages `bytes` into a device-local storage buffer, on its own submission.
///
/// The upload is a copy from a host buffer rather than a write to the storage
/// buffer itself, which is what `TriangleResources::new` in `crcbl-vk`'s suite
/// does and for the same reason: a host-visible storage buffer is a memory type
/// wgpu will not hand out.
fn raster_storage_buffer(
    headless: &Headless,
    label: &'static str,
    bytes: &[u8],
) -> crcbl::hal::BufferHandle {
    staged_buffer(
        headless,
        label,
        bytes,
        BufferUsage::STORAGE,
        ResourceState::ShaderRead,
    )
}

/// Stages `bytes` into a device-local indirect-argument buffer, on its own
/// submission and left in [`ResourceState::IndirectArgument`].
pub(super) fn raster_indirect_buffer(
    headless: &Headless,
    label: &'static str,
    bytes: &[u8],
) -> crcbl::hal::BufferHandle {
    staged_buffer(
        headless,
        label,
        bytes,
        BufferUsage::INDIRECT,
        ResourceState::IndirectArgument,
    )
}

/// A device-local buffer holding `bytes`: one host buffer, one copy, one
/// barrier, one submission that is waited on.
///
/// Its own submission rather than the caller's command buffer, so the
/// exercises' [`Raster::render`] records the same barriers whatever it is
/// drawing — a submission boundary is the dependency, so nothing is left
/// unsynchronised by moving the upload out. Written for the two raster helpers
/// above and named for neither of them, because
/// [`exercise_update_bind_group`]'s compute fixture stages its uniform and its
/// source through it too.
pub(super) fn staged_buffer(
    headless: &Headless,
    label: &'static str,
    bytes: &[u8],
    usage: BufferUsage,
    state: ResourceState,
) -> crcbl::hal::BufferHandle {
    let device = headless.device.as_ref();
    let size = bytes.len() as u64;
    let upload = device
        .create_buffer(&BufferDesc {
            label: Some(label),
            size,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    device
        .write_buffer(upload, 0, bytes)
        .expect("a host-upload buffer is what write_buffer is for");
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some(label),
            size,
            usage: usage | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some(label),
        queue: headless.queue,
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: upload,
        src_offset: 0,
        dst: buffer,
        dst_offset: 0,
        size,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[crcbl::hal::BufferBarrier {
            buffer,
            from: ResourceState::TransferDst,
            to: state,
            queue_transfer: None,
        }],
        ..Barriers::default()
    });
    let commands = encoder.finish().expect("recording succeeded");
    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);
    device.destroy_buffer(upload);
    buffer
}

/// Drives [`Capability::StencilReference`] and reports whether the value
/// [`set_stencil_reference`](crcbl::hal::CommandEncoder::set_stencil_reference)
/// carried decided which draw survived — **including across a pipeline bind**.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// The stencil plane is cleared to [`STENCIL_CLEARED`] and the pipeline compares
/// [`CompareOp::Equal`](crcbl::hal::CompareOp::Equal) against it, writing
/// nothing back. Two draws follow, in one pass, with the reference set
/// differently before each:
///
/// * [`STENCIL_CLEARED`], then the first triangle — which must pass the test and
///   put [`RASTER_FIRST`] in the centre;
/// * [`STENCIL_MISS`], then *both* triangles — which must fail it and leave that
///   texel alone.
///
/// So [`RASTER_FIRST`] is the only reading a backend that applied both values
/// produces, and every other way this can go lands somewhere else.
/// [`RASTER_SECOND`] means the second reference never took effect — either the
/// call was dropped or the test is not enabled at all, and the draw that should
/// have been discarded drew over the first. [`RASTER_BACKGROUND`] means the
/// *first* reference was not in force when the first draw ran, so both draws
/// were tested against something the plane does not hold. Both are
/// [`Exercise::SilentlyIgnored`]: the reference was accepted and changed nothing
/// observable.
///
/// # Two orderings carry the whole claim
///
/// **The first `set_stencil_reference` comes before
/// [`bind_graphics_pipeline`](crcbl::hal::CommandEncoder::bind_graphics_pipeline),
/// deliberately.** The seam states that binding a pipeline does not disturb the
/// current reference (see
/// [`StencilState`](crcbl::hal::StencilState)), and D3D12 and Metal both hold a
/// per-pipeline `OMSetStencilRef`/`setStencilReferenceValue:` that a backend is
/// free to re-apply at every bind — which is what they used to do, from a
/// pipeline field the seam has since dropped. With the call before the bind, a
/// backend that re-applies anything lands on [`RASTER_BACKGROUND`]; with it
/// after, the clobber is invisible and every backend passes.
///
/// **The matching reference draws first**, and that is not free to reverse
/// either: with the rejected reference first, "the stencil test is not enabled"
/// and "both references were applied" produce the same texel, because the last
/// draw would win either way.
pub(super) fn exercise_stencil_reference(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let Some(target) = StencilTarget::open(device) else {
        return Exercise::Unexercised(NO_STENCIL_FORMAT);
    };
    let raster = Raster::open(headless);

    let face = crcbl::hal::StencilFaceState {
        compare: crcbl::hal::CompareOp::Equal,
        fail_op: crcbl::hal::StencilOp::Keep,
        depth_fail_op: crcbl::hal::StencilOp::Keep,
        pass_op: crcbl::hal::StencilOp::Keep,
    };
    let depth_stencil = crcbl::hal::DepthStencilState {
        format: target.format,
        // The depth half is deliberately inert: this exercise is about the
        // stencil reference, and a depth test that could also discard a fragment
        // would be a second explanation for an empty target.
        depth_write: false,
        depth_compare: crcbl::hal::CompareOp::Always,
        stencil: Some(crcbl::hal::StencilState {
            front: face,
            back: face,
            read_mask: STENCIL_READ_MASK,
            // Nothing writes the plane, so the second draw is tested against the
            // same value the first was.
            write_mask: 0,
        }),
        bias: crcbl::hal::DepthBias::default(),
    };

    let outcome = match raster.pipeline(
        device,
        "stencil reference",
        PrimitiveState::default(),
        Some(depth_stencil),
    ) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline) => {
            let read = raster.render(headless, "stencil reference", Some(&target), |encoder| {
                // Before the bind, not after it: see the doc comment.
                encoder.set_stencil_reference(STENCIL_CLEARED);
                encoder.bind_graphics_pipeline(pipeline);
                encoder.bind_group(0, raster.pair_group, &[], raster.pipeline_layout);
                encoder.draw(0..RASTER_TRIANGLE_VERTICES, 0..1);
                encoder.set_stencil_reference(STENCIL_MISS);
                encoder.draw(0..RASTER_TRIANGLE_VERTICES * 2, 0..1);
            });
            device.destroy_graphics_pipeline(pipeline);
            match read {
                Err(error) => Exercise::Refused(error),
                Ok(read) if read.is(RASTER_FIRST) => Exercise::Worked,
                Ok(read) if read.is(RASTER_SECOND) => {
                    eprintln!(
                        "crcbl hal seam e2e: the draw at {STENCIL_MISS:#04x} was not discarded, so \
                         the second set_stencil_reference changed nothing — {}",
                        read.diagnosis()
                    );
                    Exercise::SilentlyIgnored
                }
                Ok(read) if read.is(RASTER_BACKGROUND) => {
                    eprintln!(
                        "crcbl hal seam e2e: neither draw survived, so the \
                         set_stencil_reference at {STENCIL_CLEARED:#04x} was not in force at the \
                         first draw — it was dropped, or binding the pipeline replaced it — {}",
                        read.diagnosis()
                    );
                    Exercise::SilentlyIgnored
                }
                Ok(read) => panic!(
                    "the stencil pass left a colour this exercise never draws: {}",
                    read.diagnosis()
                ),
            }
        }
    };

    raster.destroy(device);
    target.destroy(device);
    outcome
}

/// Whether this device can record more than one draw from a single indirect
/// call, which both indirect exercises need to observe anything at all.
fn can_multi_draw(headless: &Headless) -> bool {
    let caps = headless.device.caps();
    caps.features.contains(Features::MULTI_DRAW_INDIRECT)
        && caps.limits.max_draw_indirect_count >= RASTER_INDIRECT_DRAWS
}

/// Drives [`Capability::DrawIndirectCount`] and reports whether the draw count
/// came out of the buffer that holds it.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// Two argument structures sit at `args_offset`: the first draws one triangle,
/// the second draws both. The count buffer holds a `1`, and `max_draw_count` is
/// [`RASTER_INDIRECT_DRAWS`] — so the whole claim is that the smaller number
/// wins. [`RASTER_FIRST`] in the centre is the only reading that follows;
/// [`RASTER_SECOND`] means the second structure was executed anyway, which is a
/// count taken from `max_draw_count` rather than from memory and is the failure
/// this capability exists to name.
///
/// Both offsets carry a decoy at the value a backend that dropped them would
/// read — an argument structure at zero that draws both triangles, and a count
/// of [`RASTER_INDIRECT_DRAWS`] at zero — so "the offsets were honoured" is
/// checkable rather than assumed. Both decoys produce [`RASTER_SECOND`], which
/// is the arm that panics.
pub(super) fn exercise_draw_indirect_count(headless: &Headless) -> Exercise {
    /// Where the arguments the call actually names begin. Non-zero, so the
    /// decoy at zero is what an ignored offset reaches.
    const ARGS_AT: u64 = 32;
    /// Where the count the call actually names sits, for the same reason.
    const COUNT_AT: u64 = 4;

    if !can_multi_draw(headless) {
        return Exercise::Unexercised(NO_MULTI_DRAW_INDIRECT);
    }
    let device = headless.device.as_ref();
    let raster = Raster::open(headless);

    let mut args = vec![0u8; ARGS_AT as usize + 2 * DRAW_ARGS_TIGHT_STRIDE as usize];
    args[..DRAW_ARGS_TIGHT_STRIDE as usize]
        .copy_from_slice(&raster_draw_args(RASTER_TRIANGLE_VERTICES * 2));
    args[ARGS_AT as usize..ARGS_AT as usize + DRAW_ARGS_TIGHT_STRIDE as usize]
        .copy_from_slice(&raster_draw_args(RASTER_TRIANGLE_VERTICES));
    args[ARGS_AT as usize + DRAW_ARGS_TIGHT_STRIDE as usize..]
        .copy_from_slice(&raster_draw_args(RASTER_TRIANGLE_VERTICES * 2));
    let mut counts = Vec::new();
    counts.extend(RASTER_INDIRECT_DRAWS.to_le_bytes());
    counts.extend(1u32.to_le_bytes());

    let args = raster_indirect_buffer(headless, "raster indirect count args", &args);
    let counts = raster_indirect_buffer(headless, "raster indirect count", &counts);

    let outcome = match raster.pipeline(
        device,
        "draw indirect count",
        PrimitiveState::default(),
        None,
    ) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline) => {
            let read = raster.render(headless, "draw indirect count", None, |encoder| {
                encoder.bind_graphics_pipeline(pipeline);
                encoder.bind_group(0, raster.pair_group, &[], raster.pipeline_layout);
                encoder.draw_indirect_count(&crcbl::hal::DrawIndirectCount {
                    args,
                    args_offset: ARGS_AT,
                    count_buffer: counts,
                    count_offset: COUNT_AT,
                    max_draw_count: RASTER_INDIRECT_DRAWS,
                    stride: DRAW_ARGS_TIGHT_STRIDE,
                });
            });
            device.destroy_graphics_pipeline(pipeline);
            match read {
                Err(error) => Exercise::Refused(error),
                Ok(read) if read.is(RASTER_FIRST) => Exercise::Worked,
                Ok(read) if read.is(RASTER_BACKGROUND) => {
                    eprintln!(
                        "crcbl hal seam e2e: no draw at all reached the target — {}",
                        read.diagnosis()
                    );
                    Exercise::SilentlyIgnored
                }
                Ok(read) if read.is(RASTER_SECOND) => panic!(
                    "both argument structures were executed against a count buffer holding one, \
                     so the draw count came from max_draw_count ({RASTER_INDIRECT_DRAWS}) or from \
                     the decoy at offset zero rather than from {COUNT_AT} of the count buffer. A \
                     pass whose size the CPU never learns cannot be built on a count that is \
                     ignored.\n  {}",
                    read.diagnosis()
                ),
                Ok(read) => panic!(
                    "the indirect pass left a colour this exercise never draws: {}",
                    read.diagnosis()
                ),
            }
        }
    };

    device.destroy_buffer(counts);
    device.destroy_buffer(args);
    raster.destroy(device);
    outcome
}

/// Drives [`Capability::IndirectArgumentPaddedStride`] and reports whether the
/// second argument structure was read where the stride put it.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// Three argument structures, and the draw asks for two of them at
/// [`DRAW_ARGS_PADDED_STRIDE`]. The first draws nothing at all, so the whole
/// picture is decided by *where the second one was read from*: at the padded
/// stride it is a structure drawing one triangle, and at the tight stride it is
/// a decoy drawing both.
///
/// * [`RASTER_FIRST`] — the stride was honoured. [`Exercise::Worked`].
/// * [`RASTER_SECOND`] — the arguments were walked at
///   [`DRAW_ARGS_TIGHT_STRIDE`] and the decoy between them was executed, which
///   is reading the wrong words silently. A panic, because the call did
///   something and did the wrong thing. The one backend that used to refuse
///   this rather than do it was `crcbl-wgpu`, deleted in `6b5e17a`; every
///   surviving backend answers `Yes` here, `crcbl-webgpu` included, where the
///   replayer walks the stride itself.
/// * [`RASTER_BACKGROUND`] — nothing was drawn, so the call was accepted and
///   dropped. [`Exercise::SilentlyIgnored`].
///
/// This is the first positive call to a padded stride anywhere in the workspace:
/// every other indirect call site — `crcbl-vk`'s `vk_e2e/indirect.rs`,
/// `tests/draw_gen_e2e` and the render graph itself — passes the tight one, so
/// "draws indirectly" was proven and "honours a stride" was not.
pub(super) fn exercise_indirect_argument_padded_stride(headless: &Headless) -> Exercise {
    if !can_multi_draw(headless) {
        return Exercise::Unexercised(NO_MULTI_DRAW_INDIRECT);
    }
    let device = headless.device.as_ref();
    let raster = Raster::open(headless);

    let mut args = vec![0u8; DRAW_ARGS_PADDED_STRIDE as usize + DRAW_ARGS_TIGHT_STRIDE as usize];
    let put = |args: &mut Vec<u8>, at: usize, source: [u8; DRAW_ARGS_TIGHT_STRIDE as usize]| {
        args[at..at + source.len()].copy_from_slice(&source);
    };
    // The first argument draws nothing, so neither reading of the stride is
    // decided by it.
    put(&mut args, 0, raster_draw_args(0));
    // The decoy a tightly packed walk lands on.
    put(
        &mut args,
        DRAW_ARGS_TIGHT_STRIDE as usize,
        raster_draw_args(RASTER_TRIANGLE_VERTICES * 2),
    );
    // The second argument, where the stride says it is.
    put(
        &mut args,
        DRAW_ARGS_PADDED_STRIDE as usize,
        raster_draw_args(RASTER_TRIANGLE_VERTICES),
    );
    let args = raster_indirect_buffer(headless, "raster padded stride args", &args);

    let outcome = match raster.pipeline(device, "padded stride", PrimitiveState::default(), None) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline) => {
            let read = raster.render(headless, "padded stride", None, |encoder| {
                encoder.bind_graphics_pipeline(pipeline);
                encoder.bind_group(0, raster.pair_group, &[], raster.pipeline_layout);
                encoder.draw_indirect(&DrawIndirect {
                    args,
                    offset: 0,
                    draw_count: RASTER_INDIRECT_DRAWS,
                    stride: DRAW_ARGS_PADDED_STRIDE,
                });
            });
            device.destroy_graphics_pipeline(pipeline);
            match read {
                Err(error) => Exercise::Refused(error),
                Ok(read) if read.is(RASTER_FIRST) => Exercise::Worked,
                Ok(read) if read.is(RASTER_BACKGROUND) => {
                    eprintln!(
                        "crcbl hal seam e2e: no draw at all reached the target — {}",
                        read.diagnosis()
                    );
                    Exercise::SilentlyIgnored
                }
                Ok(read) if read.is(RASTER_SECOND) => panic!(
                    "the decoy between the two arguments was executed, so a stride of \
                     {DRAW_ARGS_PADDED_STRIDE} was accepted and the arguments were walked at \
                     {DRAW_ARGS_TIGHT_STRIDE}. Every word after the first structure is then read \
                     from the wrong place, which is a wrong picture with a clean log.\n  {}",
                    read.diagnosis()
                ),
                Ok(read) => panic!(
                    "the indirect pass left a colour this exercise never draws: {}",
                    read.diagnosis()
                ),
            }
        }
    };

    device.destroy_buffer(args);
    raster.destroy(device);
    outcome
}

/// Drives [`Capability::PolygonModeLine`] and reports whether the triangle
/// arrived as an outline.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// One triangle, one pipeline, and the only thing that separates the two answers
/// is [`PolygonMode::Line`]. The centre texel is the whole discriminator and
/// needs no threshold: [`RASTER_TRIANGLE`] contains it with room to spare, so a
/// filled triangle covers it and an outline of the same triangle does not.
///
/// * the centre is [`RASTER_BACKGROUND`] and something else was drawn — an
///   outline. [`Exercise::Worked`].
/// * the centre is [`RASTER_FIRST`] — the triangle was filled, so the fill mode
///   was accepted and ignored. [`Exercise::SilentlyIgnored`].
/// * nothing was drawn at all — a panic, because that is a broken fixture rather
///   than a wireframe: an outline of a triangle this size covers texels on every
///   rasteriser.
pub(super) fn exercise_polygon_mode_line(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let raster = Raster::open(headless);

    let primitive = PrimitiveState {
        polygon_mode: PolygonMode::Line,
        ..PrimitiveState::default()
    };
    let outcome = match raster.pipeline(device, "polygon mode line", primitive, None) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline) => {
            let read = raster.render(headless, "polygon mode line", None, |encoder| {
                encoder.bind_graphics_pipeline(pipeline);
                encoder.bind_group(0, raster.pair_group, &[], raster.pipeline_layout);
                encoder.draw(0..RASTER_TRIANGLE_VERTICES, 0..1);
            });
            device.destroy_graphics_pipeline(pipeline);
            match read {
                Err(error) => Exercise::Refused(error),
                Ok(read) if read.is(RASTER_FIRST) => {
                    eprintln!(
                        "crcbl hal seam e2e: the triangle came back filled — {}",
                        read.diagnosis()
                    );
                    Exercise::SilentlyIgnored
                }
                Ok(read) if read.is(RASTER_BACKGROUND) && read.drawn > 0 => {
                    eprintln!(
                        "crcbl hal seam e2e: the wireframe covered {} of {} texels and left the \
                         centre clear",
                        read.drawn,
                        RASTER_WIDTH * RASTER_HEIGHT
                    );
                    Exercise::Worked
                }
                Ok(read) if read.drawn == 0 => panic!(
                    "the pass drew nothing at all, so this says nothing about the fill mode: an \
                     outline of a triangle this size lights texels on every rasteriser.\n  {}",
                    read.diagnosis()
                ),
                Ok(read) => panic!(
                    "the wireframe pass left a colour this exercise never draws: {}",
                    read.diagnosis()
                ),
            }
        }
    };

    raster.destroy(device);
    outcome
}

/// Drives [`Capability::DepthClamp`] and reports whether a primitive past the
/// far plane survived to the target.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// The triangle sits at [`RASTER_DEPTH_BEYOND_FAR`] with `w = 1`, so it is
/// entirely outside the clip volume in Z and inside it in X and Y. Clipping
/// discards it; clamping is defined as replacing that clip with a clamp of the
/// fragment's depth, so it survives. The pass carries no depth attachment at
/// all, which keeps the reading unambiguous: there is no depth *test* that could
/// be the reason a fragment vanished, only the clip.
///
/// * [`RASTER_BEYOND`] in the centre — the primitive was clamped rather than
///   clipped. [`Exercise::Worked`].
/// * [`RASTER_BACKGROUND`] — it was clipped, so `depth_clamp` was accepted and
///   ignored. [`Exercise::SilentlyIgnored`].
pub(super) fn exercise_depth_clamp(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let raster = Raster::open(headless);

    let primitive = PrimitiveState {
        depth_clamp: true,
        ..PrimitiveState::default()
    };
    let outcome = match raster.pipeline(device, "depth clamp", primitive, None) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline) => {
            let read = raster.render(headless, "depth clamp", None, |encoder| {
                encoder.bind_graphics_pipeline(pipeline);
                encoder.bind_group(0, raster.beyond_group, &[], raster.pipeline_layout);
                encoder.draw(0..RASTER_TRIANGLE_VERTICES, 0..1);
            });
            device.destroy_graphics_pipeline(pipeline);
            match read {
                Err(error) => Exercise::Refused(error),
                Ok(read) if read.is(RASTER_BEYOND) => Exercise::Worked,
                Ok(read) if read.is(RASTER_BACKGROUND) => {
                    eprintln!(
                        "crcbl hal seam e2e: the primitive at z={RASTER_DEPTH_BEYOND_FAR} was \
                         clipped, so depth clamping was not applied — {}",
                        read.diagnosis()
                    );
                    Exercise::SilentlyIgnored
                }
                Ok(read) => panic!(
                    "the depth-clamp pass left a colour this exercise never draws: {}",
                    read.diagnosis()
                ),
            }
        }
    };

    raster.destroy(device);
    outcome
}
