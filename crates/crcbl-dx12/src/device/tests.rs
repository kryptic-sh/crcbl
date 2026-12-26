//! The device tests of the D3D12 backend.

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

/// Every [`MemoryLocation`] the seam has, so the buffer tests cover all
/// three rather than the one that was convenient.
const LOCATIONS: &[MemoryLocation] = &[
    MemoryLocation::DeviceLocal,
    MemoryLocation::HostUpload,
    MemoryLocation::HostReadback,
];

/// A device, opened through this crate's own type so a test can reach the
/// pools and heaps underneath it.
///
/// On the adapter [`pinned_adapter`] names rather than on whichever one DXGI
/// listed first, so a `CRCBL_DX12_ADAPTER=warp` run is a WARP run in every
/// test and not only in the ones that happened to look.
///
/// **The instance comes back wrapped in [`debug::Validated`], and that is
/// the teardown every device test in this crate now has.** It derefs to
/// [`Dx12Instance`](crate::Dx12Instance), so a caller reads exactly as
/// before; what it adds is a
/// `Drop` that asserts the debug layer was on and said nothing. Wiring it
/// here rather than at the end of each test is the only version that cannot
/// be forgotten by the seventy-fourth one.
pub(crate) fn open_device() -> (debug::Validated, Dx12Device) {
    let instance = open_instance();
    let adapter = pinned_adapter(&instance);
    let device = instance
        .open_device(&device_desc(adapter))
        .expect("a D3D12 device opens with no required features");
    let validated = debug::Validated::new(instance, &device.inner.raw);
    (validated, device)
}

/// The render target every clear test uses.
///
/// 64 texels wide is not arbitrary: at four bytes a texel that is exactly
/// [`D3D12_TEXTURE_DATA_PITCH_ALIGNMENT`] bytes per row, which is the pitch
/// a placed footprint must be a multiple of. A narrower target is a copy
/// this backend refuses by name — see
/// `a_copy_d3d12_cannot_place_is_refused_by_name`.
const TARGET: Extent3d = Extent3d::d2(64, 4);

/// Bytes one whole [`TARGET`] readback occupies.
const TARGET_BYTES: usize = 64 * 4 * 4;

/// A byte no clear and no copy in this file ever writes, so "left untouched"
/// is distinguishable from "written with zeros".
pub(crate) const POISON: u8 = 0xA5;

/// The clear colour, and the bytes it must land as.
///
/// Every channel differs and none is zero or `0xFF` except alpha, so a
/// buffer that was never written, a channel swizzle and a dropped alpha are
/// three different failures rather than one. Each value is an exact eighth
/// of `255`'s neighbourhood — `17`, `34`, `51` — so the `f32`→`unorm8`
/// round trip is exact and the assertion is on equality rather than a
/// tolerance.
const CLEAR: [f32; 4] = [17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 1.0];
const CLEAR_TEXEL: [u8; 4] = [0x11, 0x22, 0x33, 0xFF];
const OTHER: [f32; 4] = [204.0 / 255.0, 187.0 / 255.0, 170.0 / 255.0, 1.0];
const OTHER_TEXEL: [u8; 4] = [0xCC, 0xBB, 0xAA, 0xFF];

/// A colour target and a view of it, which is what a render pass needs.
fn color_target(device: &Dx12Device) -> (ImageHandle, ImageViewHandle) {
    let handle = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
            TARGET,
        ))
        .expect("a colour target");
    let view = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect("a render target view");
    (handle, view)
}

/// A readback buffer pre-filled with [`POISON`], so an assertion on its
/// contents fails when nothing wrote them.
pub(crate) fn readback_buffer(device: &Dx12Device, bytes: usize) -> BufferHandle {
    let handle = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-dx12 test readback"),
            size: bytes as u64,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a readback buffer");
    prime(device, handle, &vec![POISON; bytes]);
    handle
}

/// A one-attachment pass that clears `colour` over `area`.
fn clear_pass(view: ImageViewHandle, colour: [f32; 4], load: LoadOp, area: Rect2d) -> ClearPass {
    ClearPass {
        attachment: ColorAttachment {
            view,
            resolve: None,
            load,
            store: StoreOp::Store,
            clear: ClearValue::color(colour),
        },
        area,
    }
}

/// A render pass descriptor's owned parts, because `RenderPassDesc` borrows
/// its attachment slice and a temporary would not outlive the call.
struct ClearPass {
    attachment: ColorAttachment,
    area: Rect2d,
}

impl ClearPass {
    fn desc(&self) -> RenderPassDesc<'_> {
        RenderPassDesc {
            label: Some("crcbl-dx12 clear"),
            color_attachments: core::slice::from_ref(&self.attachment),
            depth_stencil_attachment: None,
            render_area: self.area,
            timestamp_writes: None,
            statistics_writes: None,
        }
    }
}

/// The whole of [`TARGET`], as a copy of mip zero layer zero.
fn whole_image_copy(buffer: BufferHandle, offset: u64, image: ImageHandle) -> BufferImageCopy {
    BufferImageCopy {
        buffer,
        buffer_offset: offset,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d::default(),
        image_extent: TARGET,
    }
}

/// Polls a readback to completion, with a deadline rather than a sleep.
///
/// `docs/process.md`'s rule, and the reason the deadline is here
/// rather than left to `slow-timeout`: a readback that never becomes ready
/// fails as a named panic naming the stage it reached, where a bare loop
/// would be a SIGKILL four minutes later with nothing in the log.
pub(crate) fn drain(device: &Dx12Device, readback: ReadbackHandle, bytes: usize) -> Vec<u8> {
    let mut out = vec![POISON; bytes];
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut polls = 0u64;
    loop {
        polls += 1;
        match device.poll_readback(readback, &mut out) {
            Ok(ReadbackState::Ready) => return out,
            Ok(ReadbackState::Pending) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "a readback was still Pending after 10s and {polls} polls: the submission \
                     it waits on never completed"
                );
                std::thread::yield_now();
            }
            Err(error) => panic!("poll_readback after {polls} polls: {error:?}"),
        }
    }
}

/// The texels a whole-[`TARGET`] readback must hold when every one is
/// `texel`.
fn expected(texel: [u8; 4]) -> Vec<u8> {
    texel.iter().copied().cycle().take(TARGET_BYTES).collect()
}

/// Records, finishes and submits one encoder, panicking with the stage that
/// failed rather than the error alone.
///
/// **This is the shape the WARP question needs.** If `windows-latest`'s
/// software rasteriser cannot execute a clear, the failure has to say
/// whether it was recording, `finish`, `submit` or the readback — a bare
/// timeout says only that four minutes went by.
fn run(device: &Dx12Device, record: impl FnOnce(&mut dyn CommandEncoder)) {
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-dx12 test encoder"),
        queue,
    });
    record(encoder.as_mut());
    let buffer = encoder
        .finish()
        .unwrap_or_else(|error| panic!("stage=finish: {error:?}"));
    device
        .submit(queue, &SubmitInfo::new(&[buffer]))
        .unwrap_or_else(|error| panic!("stage=submit: {error:?}"));
    device
        .wait_idle()
        .unwrap_or_else(|error| panic!("stage=wait_idle: {error:?}"));
    device.destroy_command_buffer(buffer);
}

/// A handle no device ever issued.
///
/// Generation 1 — the lowest a `Handle` admits — and index 0, so the device
/// tag `crcbl_dx12::handle` reads out of the index half is `0`, which that
/// module reserves for "nobody". Every entry point that takes a handle and
/// still refuses is offered one of these, and it is the same claim each
/// time, so it is written once.
fn unissued<T>() -> Handle<T> {
    Handle::from_bits(1 << 32).expect("generation 1 is non-zero")
}

fn buffer(size: u64, memory: MemoryLocation) -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-dx12 test buffer"),
        size,
        usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
        memory,
    }
}

fn image(format: Format, usage: ImageUsage, extent: Extent3d) -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-dx12 test image"),
        image_type: ImageType::D2,
        extent,
        format,
        mip_levels: 1,
        samples: 1,
        usage,
    }
}

fn whole(image: ImageHandle, format: Format) -> ImageViewDesc<'static> {
    ImageViewDesc {
        label: Some("crcbl-dx12 test view"),
        image,
        view_type: ImageViewType::D2,
        format,
        range: ImageSubresourceRange::all(format),
    }
}

/// Reads a host-visible buffer's bytes straight out of D3D12, bypassing the
/// seam — which has no read path yet, and which is exactly why this is the
/// only way to observe that `write_buffer` wrote anything.
fn read_back(device: &Dx12Device, handle: BufferHandle, len: usize) -> Vec<u8> {
    let state = device.state();
    let entry = handle::lookup(&state.buffers, "buffer", handle, device.inner.owner)
        .expect("the buffer is live and this device's");
    assert!(entry.location.is_mappable(), "not a readable buffer");
    assert!(len as u64 <= entry.size, "reading past the buffer");
    let read = D3D12_RANGE { Begin: 0, End: len };
    let mut mapped: *mut core::ffi::c_void = core::ptr::null_mut();
    // SAFETY: `entry.raw` is a live buffer on a host-visible heap, checked
    // just above, and subresource 0 is the only one a buffer has. The read
    // range is inside the allocation, and `mapped` is a live local the call
    // writes through.
    unsafe { entry.raw.Map(0, Some(&read), Some(&mut mapped)) }.expect("mapping for a read");
    assert!(!mapped.is_null(), "Map wrote no pointer");
    // SAFETY: `mapped` covers `entry.size` bytes of a live host-visible
    // allocation, `len` was just asserted to be within it, and the read
    // happens under the device lock with no GPU work in flight.
    let bytes = unsafe { core::slice::from_raw_parts(mapped.cast::<u8>(), len) }.to_vec();
    // SAFETY: the matching `Unmap`. Nothing was written, which is what the
    // empty written range says.
    unsafe {
        entry.raw.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
    }
    bytes
}

/// Writes `data` into a readback buffer straight through D3D12's mapping,
/// bypassing the seam — the write half of [`read_back`].
///
/// [`Device::write_buffer`] is the obvious way to prime a buffer and it is
/// the wrong one here. Since 2026-09-03 the seam documents that call as an
/// *upload* path and every backend refuses a
/// [`MemoryLocation::HostReadback`] buffer, because on D3D12 the only route
/// into one the GPU can see is a copy. Priming a readback with a sentinel is
/// a test's business rather than the seam's: it is how "the GPU wrote this"
/// stays distinguishable from "nothing touched this", and it is not a claim
/// about `write_buffer` at all. Going through the mapping keeps each of
/// those tests independent of a rule none of them is about, and leaves
/// `write_buffer_writes_host_visible_memory_and_refuses_what_d3d12_cannot_map`
/// as the one place that rule is asserted.
///
/// **The written range stays empty even though bytes were written.**
/// `pWrittenRange` is what the CPU promises the *GPU* will need to see, and
/// a `D3D12_HEAP_TYPE_READBACK` allocation is stuck in `COPY_DEST`, so the
/// GPU can never read what the CPU put there. D3D12's debug layer says so by
/// name — "Readback resources can be written by the CPU but there's not much
/// utility … The range should be empty (Begin >= End)" — and [`Validated`]
/// grades that warning a failure, so a range naming the write would red
/// every caller. The bytes are still there for the CPU: these heaps are
/// write-back cached, so both [`read_back`] and `poll_readback` see them.
///
/// [`Validated`]: debug::Validated
fn prime(device: &Dx12Device, handle: BufferHandle, data: &[u8]) {
    let state = device.state();
    let entry = handle::lookup(&state.buffers, "buffer", handle, device.inner.owner)
        .expect("the buffer is live and this device's");
    assert_eq!(
        entry.location,
        MemoryLocation::HostReadback,
        "prime is the readback half; an upload buffer is written through write_buffer, which \
         is the call the seam has for it"
    );
    assert!(
        data.len() as u64 <= entry.size,
        "priming {} bytes past the buffer's {}",
        data.len(),
        entry.size
    );
    // Begin == End says "the CPU read nothing", which is true of this call:
    // it only writes.
    let read_nothing = D3D12_RANGE { Begin: 0, End: 0 };
    let mut mapped: *mut core::ffi::c_void = core::ptr::null_mut();
    // SAFETY: `entry.raw` is a live buffer on a readback heap — asserted
    // just above — and subresource 0 is the only one a buffer has. Both
    // range pointers name live locals, and `mapped` is a live local the call
    // writes through.
    unsafe { entry.raw.Map(0, Some(&read_nothing), Some(&mut mapped)) }
        .expect("mapping a readback heap for a write");
    assert!(!mapped.is_null(), "Map wrote no pointer");
    // SAFETY: `mapped` covers `entry.size` bytes of a live host-visible
    // allocation and `data.len()` was just asserted to be within it. The
    // source is a caller's own slice, which cannot alias a mapping D3D12
    // handed out on this line, and the copy happens under the device lock
    // with nothing in flight that writes the same range.
    unsafe {
        core::ptr::copy_nonoverlapping(data.as_ptr(), mapped.cast::<u8>(), data.len());
    }
    // SAFETY: the matching `Unmap`, with the empty written range this
    // function's doc argues for.
    unsafe {
        entry.raw.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
    }
}

/// The square target the triangle is drawn into.
///
/// Square rather than [`TARGET`]'s 64×4, because the assertions below sample
/// *inside* the triangle near each of its three corners and a four-row target
/// has nowhere to put them. 64 texels wide keeps the row pitch at exactly
/// [`D3D12_TEXTURE_DATA_PITCH_ALIGNMENT`], which is the rule `plan_copy`
/// enforces on the readback copy.
const SQUARE: Extent3d = Extent3d::d2(64, 64);

/// Bytes one whole [`SQUARE`] readback occupies.
const SQUARE_BYTES: usize = 64 * 64 * 4;

/// One texel of a [`SQUARE`] readback, as `(r, g, b, a)`.
fn texel(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
    let at = (y * 64 + x) * 4;
    bytes[at..at + 4].try_into().expect("four bytes")
}

/// Asserts that a [`SQUARE`] readback holds `crcbl_shaders::triangle`'s
/// triangle and nothing else.
///
/// Shared by every draw entry point this crate implements, because the
/// picture is the *same* one whichever call produced it — that is the whole
/// claim an indexed or indirect draw makes, so asserting it twice from two
/// copies would let the copies drift into two different claims.
///
/// # What makes each assertion able to fail
///
/// * **A corner is still the clear colour.** The clear already worked before
///   any of these slices, so a draw that covered the whole target — the
///   shape a full-screen fallback or an ignored viewport produces — fails
///   here.
/// * **The centre is not the clear colour.** A draw that recorded nothing,
///   or a pipeline bound but never used, leaves the clear behind. For the
///   indexed and indirect calls this is also what a dropped index buffer or
///   an ignored argument offset produces, because both leave a degenerate
///   triangle that rasterises nothing.
/// * **The three probes are red, green and blue dominant, in that
///   arrangement.** `crcbl_shaders::triangle` puts one saturated primary at
///   each corner precisely so a Y flip, an X mirror or a vertex-order
///   mistake produces a *different* picture rather than a plausible one. A
///   flat fill fails all three at once; a Y flip swaps the apex probe with
///   the two base probes; an X mirror swaps green and blue.
/// * **Every probe's channels sum to about full scale.** Barycentric weights
///   sum to one and each vertex contributes full intensity in exactly one
///   channel, so this holds for any point inside the triangle — and fails if
///   the vertex stage read the wrong offsets in the storage buffer, which is
///   what an index buffer read at the wrong stride or offset makes it do.
///   That is the failure a picture "looking about right" hides.
fn assert_triangle_drawn(bytes: &[u8], what: &str) {
    assert_eq!(
        texel(bytes, 0, 0),
        CLEAR_TEXEL,
        "{what}: the top-left corner is outside the triangle, so the draw covered more than \
         it should"
    );
    assert_eq!(
        texel(bytes, 63, 63),
        CLEAR_TEXEL,
        "{what}: the bottom-right corner is outside the triangle too"
    );
    let centre = texel(bytes, 32, 32);
    assert_ne!(
        centre, CLEAR_TEXEL,
        "{what}: the centre is inside the triangle and still holds the clear colour, so \
         nothing drew"
    );
    assert_eq!(
        centre[3], 0xFF,
        "{what}: every vertex has alpha 1: {centre:?}"
    );

    // `(column, row, which channel must dominate, what that corner is)`.
    // Each row and column is inside the triangle — see the sum assertion
    // below for the check that says so — and near exactly one of its
    // corners.
    let probes = [
        (32usize, 12usize, 0usize, "the red apex, near the top"),
        (16, 48, 2, "the blue corner, bottom left"),
        (48, 48, 1, "the green corner, bottom right"),
    ];
    for (x, y, channel, corner) in probes {
        let texel = texel(bytes, x, y);
        assert_ne!(
            texel, CLEAR_TEXEL,
            "{what}: ({x}, {y}) is inside the triangle and holds the clear colour: {corner}"
        );
        for other in 0..3 {
            if other == channel {
                continue;
            }
            assert!(
                texel[channel] > texel[other],
                "{what}: ({x}, {y}) is {texel:?}, which is not dominated by channel \
                 {channel} — expected {corner}"
            );
        }
        // Barycentric weights sum to one and each vertex is saturated in
        // exactly one channel, so any interior point sums to full scale.
        let sum = u32::from(texel[0]) + u32::from(texel[1]) + u32::from(texel[2]);
        assert!(
            (250..=260).contains(&sum),
            "{what}: ({x}, {y}) is {texel:?}, summing to {sum} rather than full scale — the \
             vertex stage is not reading the colours the storage buffer holds"
        );
    }
}

/// Asserts that a [`SQUARE`] readback holds the clear colour and nothing
/// else — the frame a draw of zero instances or zero commands leaves.
///
/// The inverse of [`assert_triangle_drawn`], and it is what makes each of
/// those assertions mean something: a backend that drew unconditionally
/// would pass every one of them and fail here.
fn assert_nothing_drawn(bytes: &[u8], what: &str) {
    if let Some((at, found)) = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .find(|(_, texel)| **texel != CLEAR_TEXEL)
    {
        panic!(
            "{what}: texel ({}, {}) is {found:?} rather than the clear colour, so something \
             drew when nothing should have",
            at % 64,
            at / 64
        );
    }
}

/// **The deliverable of DX4: a triangle WARP actually drew, read back and
/// asserted texel by texel.**
///
/// Everything in the chain is real and none of it is this crate's own
/// bookkeeping: two DXIL containers from `crcbl-shaders`, a root signature
/// serialised from a bind group layout, a shader-visible descriptor heap, an
/// SRV over the vertex buffer the vertex stage *pulls* from, a
/// `D3D12_GRAPHICS_PIPELINE_STATE_DESC`, `SetGraphicsRootDescriptorTable`
/// and `DrawInstanced`.
///
/// # What makes each assertion able to fail
///
/// * **A corner is still the clear colour.** The clear already worked before
///   this slice, so a draw that covered the whole target — the shape a
///   full-screen fallback or an ignored viewport produces — fails here.
/// * **The centre is not the clear colour.** A draw that recorded nothing,
///   or a pipeline bound but never used, leaves the clear behind.
/// * **The three probes are red, green and blue dominant, in that
///   arrangement.** `crcbl_shaders::triangle` puts one saturated primary at
///   each corner precisely so a Y flip, an X mirror or a vertex-order
///   mistake produces a *different* picture rather than a plausible one. A
///   flat fill fails all three at once; a Y flip swaps the apex probe with
///   the two base probes; an X mirror swaps green and blue.
/// * **Every probe's channels sum to about full scale.** Barycentric weights
///   sum to one and each vertex contributes full intensity in exactly one
///   channel, so this holds for any point inside the triangle — and fails if
///   the vertex stage read the wrong offsets in the storage buffer, which is
///   what it would do if the SRV's element stride or first element were
///   wrong. That is the failure a picture "looking about right" hides.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux, so nothing here has ever executed outside a CI runner. The
/// panics name the stage they reached — see [`run`] — because a WARP that
/// cannot execute a *shader* must fail legibly rather than as a timeout: it
/// has already been shown to execute a clear and a readback, so a failure
/// here is about shaders specifically.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_pulled_triangle_is_drawn_by_d3d12_and_read_back_texel_by_texel() {
    use crcbl_shaders::{TRIANGLE, triangle};

    let (_instance, device) = open_device();
    let target = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
            SQUARE,
        ))
        .expect("a colour target");
    let view = device
        .create_image_view(&whole(target, Format::Rgba8Unorm))
        .expect("a render target view");
    let readback = readback_buffer(&device, SQUARE_BYTES);

    // The geometry the vertex stage pulls, on the upload heap so it needs no
    // copy: D3D12 leaves an upload-heap buffer in `GENERIC_READ` for its
    // whole life, which already admits a shader read.
    let geometry = triangle::vertex_bytes();
    let vertices = device
        .create_buffer(&BufferDesc {
            label: Some("triangle vertices"),
            size: geometry.len() as u64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a vertex storage buffer");
    device
        .write_buffer(vertices, 0, &geometry)
        .expect("an upload-heap buffer is host-visible");

    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("triangle geometry"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                // The vertex stage alone reads it, which is what
                // `triangle.slang` declares and what makes the root
                // parameter's visibility a real value rather than `ALL`.
                visibility: ShaderStages::VERTEX,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::triangle::VERTEX_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            }],
        })
        .expect("one read-only storage buffer");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("triangle"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("triangle geometry"),
            layout: set_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::whole_buffer(vertices),
            }],
            variable_count: None,
        })
        .expect("a bind group over the vertex buffer");

    // **One module for both stages**, exactly as every other backend
    // creates: `dxc` compiles a single entry point per container, and the
    // seam carries a container per entry point so that shape stops at
    // `crate::pipeline`'s lookup rather than reaching the call site.
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("triangle.slang"),
            spirv: TRIANGLE.spirv(),
            wgsl: TRIANGLE.wgsl(),
            msl: TRIANGLE.msl(),
            dxil: &TRIANGLE.dxil_containers(),
        })
        .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("triangle"),
            layout: pipeline_layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vertexMain",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fragmentMain",
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &targets,
        })
        .unwrap_or_else(|error| panic!("stage=create_graphics_pipeline: {error:?}"));

    let pass = clear_pass(
        view,
        CLEAR,
        LoadOp::Clear,
        Rect2d::from_size(SQUARE.width, SQUARE.height),
    );
    // The pass is counted as well as drawn, so the counts are checked
    // against a picture that shows what was drawn.
    let statistics = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 triangle statistics"),
            kind: QueryKind::PipelineStatistics,
            count: 1,
        })
        .expect("a statistics set");
    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                ImageSubresourceRange::all(Format::Rgba8Unorm),
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
        encoder.begin_render_pass(&RenderPassDesc {
            statistics_writes: Some(crcbl_hal::PassStatisticsWrites {
                set: statistics,
                query: 0,
            }),
            ..pass.desc()
        });
        // Pipeline before group: setting a root signature resets every root
        // argument, so the reverse order would bind a table the next call
        // discards.
        encoder.bind_graphics_pipeline(pipeline);
        encoder.bind_group(0, group, &[], pipeline_layout);
        encoder.draw(0..3, 0..1);
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                ImageSubresourceRange::all(Format::Rgba8Unorm),
                ResourceState::ColorAttachment,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
        encoder.copy_image_to_buffer(&BufferImageCopy {
            buffer: readback,
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image: target,
            image_subresource: ImageSubresourceLayers {
                aspect: ImageAspect::COLOR,
                mip: 0,
                base_layer: 0,
                layer_count: 1,
            },
            image_offset: Offset3d::default(),
            image_extent: SQUARE,
        });
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: Some("crcbl-dx12 triangle readback"),
            buffer: readback,
            offset: 0,
            size: SQUARE_BYTES as u64,
            after: None,
        })
        .expect("a readback of a HostReadback buffer");
    let bytes = drain(&device, request, SQUARE_BYTES);
    assert_triangle_drawn(&bytes, "a direct draw of three vertices");

    // **What the pass counted.** The input assembler's counts are pinned:
    // one draw of three vertices is one triangle. The vertex and clipper
    // counts are bounded below, since an implementation may run the vertex
    // stage more than once per vertex and clip one primitive into several,
    // and the fragments are bounded by the target, whose corners the
    // picture above shows were not drawn.
    let mut read = [crcbl_hal::PipelineStatistics::default()];
    device
        .pipeline_statistics(statistics, 0, &mut read)
        .expect("the statistics read back");
    let [counted] = read;
    eprintln!("crcbl-dx12: triangle pass statistics {counted:?}");
    assert_eq!(counted.input_vertices, Some(3), "{counted:?}");
    assert_eq!(counted.input_primitives, Some(1), "{counted:?}");
    assert!(counted.vertex_invocations >= Some(3), "{counted:?}");
    assert!(counted.clipper_invocations >= Some(1), "{counted:?}");
    assert!(counted.clipper_primitives >= Some(1), "{counted:?}");
    let texels = u64::from(SQUARE.width) * u64::from(SQUARE.height);
    assert!(
        counted.fragment_invocations > Some(0) && counted.fragment_invocations < Some(texels),
        "{counted:?}"
    );
    assert_eq!(counted.compute_invocations, Some(0), "{counted:?}");
    // A device that counts the mesh stages counts none here; one that
    // cannot says so.
    let no_mesh_work = device.inner.mesh_statistics.then_some(0);
    assert_eq!(counted.task_invocations, no_mesh_work, "{counted:?}");
    assert_eq!(counted.mesh_invocations, no_mesh_work, "{counted:?}");
    device.destroy_query_set(statistics);

    device.destroy_readback(request);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_shader_module(module);
    device.destroy_bind_group(group);
    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(set_layout);
    device.destroy_buffer(vertices);
    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}

/// The depth attachment a **depth-only** mesh pipeline rasterises into, and
/// the readback that observes it.
///
/// `mesh_cluster.slang` has no fragment entry point, so the probe that runs
/// it takes `ForwardRenderer::depth_pipeline`'s shape — `fragment: None`, no
/// colour target, and the depth attachment as the only observable. That
/// shape is machinery `crcbl-dx12` had never built before: no test here had
/// created a mesh pipeline without a pixel shader, and none had copied a
/// `D32Float` image back. So it is a suspect in its own right, and
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// drives exactly it with the toy shader every passing mesh probe above
/// runs.
///
/// This type is what makes those two runs the *same* shape rather than two
/// spellings of it: one image, one view, one readback, one pass descriptor,
/// one pair of barriers and one copy, shared by both. What each test owns is
/// its pipeline, its bindings and its dispatch.
struct DepthProbe {
    target: ImageHandle,
    view: ImageViewHandle,
    readback: BufferHandle,
}

impl DepthProbe {
    fn new(device: &Dx12Device) -> Self {
        let target = device
            .create_image(&image(
                Format::D32Float,
                ImageUsage::DEPTH_STENCIL_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                SQUARE,
            ))
            .expect("a depth target");
        let view = device
            .create_image_view(&whole(target, Format::D32Float))
            .expect("a depth stencil view");
        // `SQUARE_BYTES` is four bytes a texel, which is what `D32Float` is
        // as well as what `Rgba8Unorm` is.
        let readback = readback_buffer(device, SQUARE_BYTES);
        Self {
            target,
            view,
            readback,
        }
    }

    /// The barrier that takes the attachment from `Undefined` to
    /// `DepthStencilWrite`.
    ///
    /// Handed back rather than recorded, because a caller with images of its
    /// own transitions them in the same `pipeline_barrier` this belongs to.
    fn acquire(&self) -> ImageBarrier {
        ImageBarrier::new(
            self.target,
            ImageSubresourceRange::all(Format::D32Float),
            ResourceState::Undefined,
            ResourceState::DepthStencilWrite,
        )
    }

    /// The attachment itself — cleared to [`crcbl_hal::depth::CLEAR`] by
    /// [`ClearValue::default`] and stored, so the copy has something to
    /// read.
    ///
    /// Handed back on its own as well as through [`Self::pass`], because a
    /// pass with a colour attachment beside this one cannot use that
    /// descriptor: [`MeshProbe::frame`] builds its own and asks for this
    /// half.
    fn attachment(&self) -> crcbl_hal::DepthStencilAttachment {
        crcbl_hal::DepthStencilAttachment {
            view: self.view,
            read_only: false,
            depth_load: LoadOp::Clear,
            depth_store: StoreOp::Store,
            stencil_load: LoadOp::DontCare,
            stencil_store: StoreOp::Discard,
            clear: ClearValue::default(),
        }
    }

    /// The pass every depth-only probe here draws through: no colour
    /// attachment, a cleared and stored depth attachment, and the whole
    /// [`SQUARE`].
    fn pass(&self, label: &'static str) -> RenderPassDesc<'static> {
        RenderPassDesc {
            label: Some(label),
            color_attachments: &[],
            depth_stencil_attachment: Some(self.attachment()),
            render_area: Rect2d::from_size(SQUARE.width, SQUARE.height),
            timestamp_writes: None,
            statistics_writes: None,
        }
    }

    /// The barrier out of the pass, for the same reason [`Self::acquire`] is
    /// returned rather than recorded.
    fn release(&self) -> ImageBarrier {
        ImageBarrier::new(
            self.target,
            ImageSubresourceRange::all(Format::D32Float),
            ResourceState::DepthStencilWrite,
            ResourceState::TransferSrc,
        )
    }

    /// Copies the whole attachment into the readback buffer. Recorded after
    /// the barrier [`Self::release`] hands back.
    fn resolve(&self, encoder: &mut dyn CommandEncoder) {
        encoder.copy_image_to_buffer(&BufferImageCopy {
            buffer: self.readback,
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image: self.target,
            image_subresource: ImageSubresourceLayers {
                aspect: ImageAspect::DEPTH,
                mip: 0,
                base_layer: 0,
                layer_count: 1,
            },
            image_offset: Offset3d::default(),
            image_extent: SQUARE,
        });
    }

    /// The attachment's texels, one `f32` each, in row order.
    fn read(&self, device: &Dx12Device) -> Vec<f32> {
        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("crcbl-dx12 depth readback"),
                buffer: self.readback,
                offset: 0,
                size: SQUARE_BYTES as u64,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let bytes = drain(device, request, SQUARE_BYTES);
        device.destroy_readback(request);
        bytes
            .as_chunks::<{ size_of::<f32>() }>()
            .0
            .iter()
            .map(|word| f32::from_le_bytes(*word))
            .collect()
    }

    fn destroy(self, device: &Dx12Device) {
        device.destroy_buffer(self.readback);
        device.destroy_image_view(self.view);
        device.destroy_image(self.target);
    }
}

/// The three texels of a depth attachment every depth probe here asserts,
/// and the one place the discipline is written down.
///
/// The centre must hold `emitted` and both corners the clear. **The centre
/// is what makes a pass mean something**: a device that survived the
/// dispatch and rasterised nothing leaves the clear in all three, which is
/// the failure a "the frame came back" assertion cannot see. The corners are
/// what makes it a triangle rather than a full-target write. Every triangle
/// here is flat in Z, so these are equalities and there is deliberately no
/// tolerance, skip or catch on either side of a call to this.
fn assert_depth_triangle(depths: &[f32], emitted: f32, what: &str) {
    assert_eq!(
        depths.len(),
        SQUARE_BYTES / size_of::<f32>(),
        "{what}: the readback is not the whole depth attachment"
    );
    let at = |x: usize, y: usize| depths[y * SQUARE.width as usize + x];
    assert_eq!(
        at(0, 0),
        crcbl_hal::depth::CLEAR,
        "{what}: top-left corner, which the triangle does not cover"
    );
    assert_eq!(
        at(SQUARE.width as usize - 1, SQUARE.height as usize - 1),
        crcbl_hal::depth::CLEAR,
        "{what}: bottom-right corner, which the triangle does not cover"
    );
    let centre = (SQUARE.width as usize / 2, SQUARE.height as usize / 2);
    assert_eq!(
        at(centre.0, centre.1),
        emitted,
        "{what}: nothing rasterised over the centre of the target"
    );
}

/// The NDC depth a flat triangle of `positions` rasterises to, **derived
/// from the shader's own vertices rather than written here**.
///
/// Every depth probe here asserts this value at the centre texel, over
/// `crcbl_shaders::mesh_shader`'s vertices or `crcbl_shaders::triangle`'s,
/// so the derivation lives in one place: two copies could disagree about
/// what the same triangle emits and still both pass.
///
/// The two assertions are what keep it honest: all three vertices must carry
/// one clip-space depth, or the centre texel would hold an interpolation
/// instead of a constant, and that depth must differ from
/// [`crcbl_hal::depth::CLEAR`], or the centre assertion would pass on a
/// device that rasterised nothing. Both run before any device work.
fn flat_triangle_depth(positions: [[f32; 4]; 3], what: &str) -> f32 {
    // Clip-space depth over `w`, which is the NDC depth the attachment
    // holds.
    let emitted: Vec<f32> = positions
        .iter()
        .map(|position| position[2] / position[3])
        .collect();
    assert!(
        emitted.iter().all(|depth| *depth == emitted[0]),
        "{what} is no longer flat in Z ({emitted:?}), so the centre texel holds an \
         interpolation and the equalities on it are the wrong assertion"
    );
    assert_ne!(
        emitted[0],
        crcbl_hal::depth::CLEAR,
        "{what} must emit a depth the clear could not have left, or the centre texel is \
         satisfied by a frame that rasterised nothing"
    );
    emitted[0]
}

/// **A `D32Float` attachment cleared and copied back with no pipeline at
/// all — the depth machinery on its own, with no mesh shading anywhere near
/// it.**
///
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// removes the WARP device, and it changes several things at once against
/// the colour-target probes that pass: `fragment: None`, an empty
/// `color_targets`, a `D32Float` attachment, and a copy through
/// [`ImageAspect::DEPTH`]. This test is the first of three that take those
/// apart, and it is the one that owes nothing to mesh shading: no pipeline
/// is created, nothing is bound, and no draw or dispatch is recorded. The
/// render pass clears the attachment and ends.
///
/// So what runs is `crate::conv::copy_footprint_format` on a depth format,
/// `crate::command`'s `plan_copy` on a depth aspect, the `DSV` this
/// backend creates for the attachment, and `ClearDepthStencilView`.
///
/// # What each outcome says
///
/// * **The device goes away.** None of this investigation is about mesh
///   shading. The defect is the depth image, its view or its copy, and the
///   bisect moves out of pipeline construction entirely.
/// * **It reads back as the clear.** The depth attachment and its readback
///   are sound on their own, and the two siblings below decide whether the
///   trigger is `fragment: None`, the mesh pipeline, or the pair.
///
/// # What makes it able to fail
///
/// [`DepthProbe`]'s readback is created by [`readback_buffer`], which fills
/// it with [`POISON`] first. "Every texel is the clear" is therefore a claim
/// about a copy that *happened*: a frame whose copy was dropped comes back
/// as poison, not as zeros. The first assertion below is that check spelled
/// out — it fails if [`POISON`] ever becomes a byte pattern that reads as
/// [`crcbl_hal::depth::CLEAR`], which would make the whole-surface assertion
/// vacuous — and it runs before the device does any work.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_cleared_depth_attachment_copies_back_as_the_clear_with_no_pipeline() {
    // The value a texel holds if the copy never wrote it. Asserted rather
    // than assumed, because it is the whole reason the assertion below can
    // fail.
    let primed = f32::from_le_bytes([POISON; size_of::<f32>()]);
    assert_ne!(
        primed,
        crcbl_hal::depth::CLEAR,
        "the readback is primed with POISON, and a primed word that already read as the \
         clear would make every assertion below pass on a copy that never happened"
    );

    let (_instance, device) = open_device();
    let depth = DepthProbe::new(&device);
    let pass = depth.pass("depth clear only");

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[depth.acquire()],
            ..Barriers::default()
        });
        // Opened and closed with nothing between them: the clear is the
        // whole frame, and no pipeline is ever created or bound.
        encoder.begin_render_pass(&pass);
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            images: &[depth.release()],
            ..Barriers::default()
        });
        depth.resolve(encoder);
    });

    // Between the submit and the `Map`, for the reason [`MeshProbe::frame`]
    // gives: `DXGI_ERROR_DEVICE_REMOVED` is reported at the *next* call.
    still_alive(&device, "depth clear only");

    let depths = depth.read(&device);
    assert_eq!(
        depths.len(),
        SQUARE_BYTES / size_of::<f32>(),
        "the readback is not the whole depth attachment"
    );
    if let Some((at, found)) = depths
        .iter()
        .enumerate()
        .find(|(_, texel)| **texel != crcbl_hal::depth::CLEAR)
    {
        panic!(
            "texel ({}, {}) is {found} rather than the clear, and the readback was primed \
             with {primed}",
            at % SQUARE.width as usize,
            at / SQUARE.width as usize
        );
    }

    depth.destroy(&device);
}

/// Everything the mesh probes below share: `mesh_shader.slang`'s geometry,
/// the root signature and bind group that reach it, and the one module all
/// four entry points come out of.
///
/// The same shape [`IndexedTriangle`] has, and for the same reason — what
/// the tests vary is the *dispatch* and nothing else, so a picture is
/// evidence about which call produced it. The attachment, readback and
/// pipeline are per-frame rather than shared: see [`Self::frame`].
///
/// # The bind group is `ShaderStages::ALL`, not `MESH`
///
/// `mesh_shader.slang` declares its geometry buffer mesh-visible, and this
/// backend reports no
/// [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER) yet — so
/// [`ShaderStages::check_supported`](crcbl_hal::ShaderStages::check_supported)
/// refuses a layout naming that bit, and rightly. `ALL` is
/// `D3D12_SHADER_VISIBILITY_ALL`, which does reach the amplification and
/// mesh stages; the slice that reports the flag is what lets this say `MESH`
/// and get `D3D12_SHADER_VISIBILITY_MESH` instead.
struct MeshProbe {
    vertices: BufferHandle,
    set_layout: BindGroupLayoutHandle,
    pipeline_layout: PipelineLayoutHandle,
    group: BindGroupHandle,
    module: ShaderModuleHandle,
}

impl MeshProbe {
    /// `writes` is the **writable** storage buffers this probe's set binds
    /// after the geometry, at bindings 1 and up in the order given.
    ///
    /// Every probe whose shaders write nothing passes `&[]`, which builds
    /// the one-binding layout and bind group this type has always built —
    /// the same root signature, the same descriptor table, the same
    /// registers. Only
    /// [`storage_writes_from_the_amplification_stage_do_not_remove_the_device`]
    /// passes anything, because its amplification stage is the first here
    /// that writes.
    fn new(device: &Dx12Device, writes: &[BufferHandle]) -> Self {
        use crcbl_shaders::{MESH_SHADER, mesh_shader};

        let geometry = mesh_shader::vertex_bytes();
        let vertices = device
            .create_buffer(&BufferDesc {
                label: Some("mesh_shader vertices"),
                size: geometry.len() as u64,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a vertex storage buffer");
        device
            .write_buffer(vertices, 0, &geometry)
            .expect("an upload-heap buffer is host-visible");

        // The geometry, then one writable binding per buffer the caller
        // named. `task_write_probe.slang` declares its two at bindings 1
        // and 2, which is what puts them on the registers this layout
        // assigns: a register is the binding number, so the geometry is
        // `t0` and these are `u1` and `u2`.
        let mut layout_entries = vec![BindGroupLayoutEntry {
            binding: 0,
            // See the doc comment on why this is not `MESH`.
            visibility: ShaderStages::ALL,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: crcbl_shaders::mesh_shader::VERTEX_STRIDE as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        }];
        layout_entries.extend((0..writes.len()).map(|index| BindGroupLayoutEntry {
            binding: 1 + index as u32,
            visibility: ShaderStages::ALL,
            kind: BindingKind::StorageBuffer {
                read_only: false,
                dynamic: false,
                stride: size_of::<u32>() as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        }));
        let set_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("mesh_shader geometry"),
                entries: &layout_entries,
            })
            .expect("a read-only storage buffer and the caller's writable ones");
        let pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("mesh_shader"),
                bind_group_layouts: &[set_layout],
                push_constants: None,
            })
            .expect("a root signature with one descriptor table");
        let mut bound = vec![BindGroupEntry {
            binding: 0,
            array_index: 0,
            resource: BindingResource::whole_buffer(vertices),
        }];
        bound.extend(
            writes
                .iter()
                .enumerate()
                .map(|(index, buffer)| BindGroupEntry {
                    binding: 1 + index as u32,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(*buffer),
                }),
        );
        let group = device
            .create_bind_group(&BindGroupDesc {
                label: Some("mesh_shader geometry"),
                layout: set_layout,
                entries: &bound,
                variable_count: None,
            })
            .expect("a bind group over the vertex buffer and the caller's writable ones");

        // One module for all four entry points, as everywhere else in this
        // backend. `mesh_shader.slang` declares no WGSL target, so the
        // descriptor carries DXIL alone.
        let module = device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("mesh_shader.slang"),
                dxil: &MESH_SHADER.dxil_containers(),
                ..ShaderModuleDesc::default()
            })
            .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

        Self {
            vertices,
            set_layout,
            pipeline_layout,
            group,
            module,
        }
    }

    /// One stage of a pipeline, named in this probe's own module.
    fn entry(&self, entry_point: &'static str) -> ShaderEntry<'static> {
        ShaderEntry {
            module: self.module,
            entry_point,
        }
    }

    /// Draws one frame through a mesh pipeline over `entry` — with `task` as
    /// its amplification stage when there is one — and reads it back.
    ///
    /// `dispatch` is the *only* thing a caller varies. It is recorded with the
    /// pipeline and the bind group already bound, inside the render pass, where
    /// [`a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible`]
    /// records a direct `DispatchMesh` and
    /// [`an_indirect_mesh_dispatch_of_the_same_extents_draws_the_same_triangle`]
    /// records an `ExecuteIndirect` of the same three extents.
    ///
    /// `task` is a whole [`ShaderEntry`] rather than an entry-point name
    /// because the amplification stage is the one stage a caller here may
    /// take from a *different* module: D3D12 resolves each stage's DXIL
    /// container on its own, and
    /// [`a_zero_group_dispatch_mesh_does_not_remove_the_device`] uses that to
    /// pair `zero_dispatch_probe.slang`'s stage with this module's mesh and
    /// fragment containers unchanged. [`Self::entry`] spells the ordinary
    /// case.
    ///
    /// `depth` adds a [`DepthProbe`]'s attachment *beside* the colour
    /// target — the pipeline gains a
    /// [`crcbl_hal::DepthStencilState`], the pass gains the attachment, and
    /// the frame gains its barriers and its copy. Every caller but
    /// [`a_mesh_pipeline_with_a_fragment_stage_and_a_depth_attachment_draws_both`]
    /// passes `None` and gets the colour-only frame it always got.
    ///
    /// A parameter here rather than a third method, unlike
    /// [`Self::depth_frame`]: adding depth to a colour frame is purely
    /// *additive*, where removing the colour target changes the pipeline,
    /// the pass, both barriers and the copy at once. The depth texels come
    /// back through the caller's own [`DepthProbe::read`], so the return
    /// type is the colour readback either way.
    ///
    /// `statistics` counts the pass into a statistics query, which the
    /// caller reads once this returns: the frame has been waited for by
    /// then.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one thing a caller varies; a struct of them would be built \
                  field by field at every call"
    )]
    fn frame(
        &self,
        device: &Dx12Device,
        label: &'static str,
        task: Option<ShaderEntry<'static>>,
        entry: &'static str,
        depth: Option<&DepthProbe>,
        statistics: Option<crcbl_hal::PassStatisticsWrites>,
        dispatch: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<u8> {
        // Off `self` and into locals, so the body below is the closure it was
        // and the encoder closure captures three `Copy` handles rather than
        // borrowing the probe.
        let Self {
            pipeline_layout,
            group,
            module,
            ..
        } = *self;
        let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
        // One frame: its own attachment and readback, so the two runs never
        // share an image whose state the second barrier would have to guess.
        let target = device
            .create_image(&image(
                Format::Rgba8Unorm,
                ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                SQUARE,
            ))
            .expect("a colour target");
        let view = device
            .create_image_view(&whole(target, Format::Rgba8Unorm))
            .expect("a render target view");
        let readback = readback_buffer(device, SQUARE_BYTES);
        let pipeline = device
            .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
                label: Some(label),
                layout: pipeline_layout,
                task,
                // `mesh_shader.slang`'s own numbers. D3D12 reads them out
                // of the DXIL and ignores these; they are here because
                // Metal cannot.
                task_workgroup_size: [1, 1, 1],
                mesh: ShaderEntry {
                    module,
                    entry_point: entry,
                },
                mesh_workgroup_size: [3, 1, 1],
                fragment: Some(ShaderEntry {
                    module,
                    entry_point: "fragmentMain",
                }),
                // `topology` is ignored here — the mesh shader's own
                // `[outputtopology("triangle")]` decides it — and the
                // default's winding and cull mode are what the three
                // vertices were authored for.
                primitive: PrimitiveState::default(),
                // Reversed-Z, depth writes on, `GREATER` — the same state
                // `depth_frame` builds, so the two differ in the colour
                // target and not in how depth is tested.
                depth_stencil: depth.map(|_| crcbl_hal::DepthStencilState::default()),
                multisample: MultisampleState::default(),
                color_targets: &targets,
            })
            .unwrap_or_else(|error| panic!("stage=create_mesh_pipeline {label}: {error:?}"));

        // The pass descriptor is built here rather than through
        // [`clear_pass`], which has no depth attachment to offer. The colour
        // half is the same clear it always was.
        let colour = ColorAttachment {
            view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        };
        let pass = RenderPassDesc {
            label: Some(label),
            color_attachments: core::slice::from_ref(&colour),
            depth_stencil_attachment: depth.map(DepthProbe::attachment),
            render_area: Rect2d::from_size(SQUARE.width, SQUARE.height),
            timestamp_writes: None,
            statistics_writes: statistics,
        };
        // The colour target's transition, and the depth attachment's beside
        // it when there is one — which is why `DepthProbe::acquire` hands a
        // barrier back rather than recording it.
        let mut acquire = vec![ImageBarrier::new(
            target,
            ImageSubresourceRange::all(Format::Rgba8Unorm),
            ResourceState::Undefined,
            ResourceState::ColorAttachment,
        )];
        acquire.extend(depth.map(DepthProbe::acquire));
        let mut release = vec![ImageBarrier::new(
            target,
            ImageSubresourceRange::all(Format::Rgba8Unorm),
            ResourceState::ColorAttachment,
            ResourceState::TransferSrc,
        )];
        release.extend(depth.map(DepthProbe::release));
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &acquire,
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass);
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, group, &[], pipeline_layout);
            dispatch(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &release,
                ..Barriers::default()
            });
            encoder.copy_image_to_buffer(&BufferImageCopy {
                buffer: readback,
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image: target,
                image_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::COLOR,
                    mip: 0,
                    base_layer: 0,
                    layer_count: 1,
                },
                image_offset: Offset3d::default(),
                image_extent: SQUARE,
            });
            if let Some(depth) = depth {
                depth.resolve(encoder);
            }
        });

        // Between the submit and the `Map`, because `DXGI_ERROR_DEVICE_REMOVED`
        // is reported at the *next* call: a frame that took the device down
        // otherwise arrives as `ID3D12Resource::Map failed` and a code, where
        // `still_alive` names `GetDeviceRemovedReason` and DRED's breadcrumbs.
        still_alive(device, label);

        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("crcbl-dx12 mesh readback"),
                buffer: readback,
                offset: 0,
                size: SQUARE_BYTES as u64,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let bytes = drain(device, request, SQUARE_BYTES);

        device.destroy_readback(request);
        device.destroy_graphics_pipeline(pipeline);
        device.destroy_buffer(readback);
        device.destroy_image_view(view);
        device.destroy_image(target);
        bytes
    }

    /// [`Self::frame`]'s **depth-only** twin: the same stages and the same
    /// bind group through a pipeline with `fragment: None` and no colour
    /// target, rasterising into a [`DepthProbe`] instead.
    ///
    /// A separate method rather than a flag on `frame`, because almost
    /// nothing survives the change: the pipeline, the pass, both barriers
    /// and the copy all differ, and the two would share a body that was a
    /// `match` on the flag. What they do share — the depth attachment, its
    /// readback and the three texels asserted on it — is in [`DepthProbe`]
    /// and [`assert_depth_triangle`], which is also what
    /// [`the_cluster_shaders_dag_descent_draws_the_cut_it_chose`] uses.
    ///
    /// Returns the attachment's texels, one `f32` each, in row order.
    fn depth_frame(
        &self,
        device: &Dx12Device,
        label: &'static str,
        task: Option<ShaderEntry<'static>>,
        entry: &'static str,
        dispatch: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<f32> {
        let Self {
            pipeline_layout,
            group,
            module,
            ..
        } = *self;
        let depth = DepthProbe::new(device);
        let pipeline = device
            .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
                label: Some(label),
                layout: pipeline_layout,
                task,
                // `mesh_shader.slang`'s own numbers, as in `frame` — D3D12
                // reads them out of the DXIL and ignores these.
                task_workgroup_size: [1, 1, 1],
                mesh: ShaderEntry {
                    module,
                    entry_point: entry,
                },
                mesh_workgroup_size: [3, 1, 1],
                // The whole point of this method. `mesh_shader.slang`'s
                // `fragmentMain` exists and is deliberately not named: what
                // is under test is the pipeline D3D12 builds without one.
                fragment: None,
                primitive: PrimitiveState::default(),
                depth_stencil: Some(crcbl_hal::DepthStencilState::default()),
                multisample: MultisampleState::default(),
                color_targets: &[],
            })
            .unwrap_or_else(|error| panic!("stage=create_mesh_pipeline {label}: {error:?}"));

        let pass = depth.pass(label);
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.acquire()],
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass);
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, group, &[], pipeline_layout);
            dispatch(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.release()],
                ..Barriers::default()
            });
            depth.resolve(encoder);
        });

        // Between the submit and the `Map`, for the reason [`Self::frame`]
        // gives: `DXGI_ERROR_DEVICE_REMOVED` is reported at the *next* call.
        still_alive(device, label);

        let depths = depth.read(device);
        device.destroy_graphics_pipeline(pipeline);
        depth.destroy(device);
        depths
    }

    fn destroy(self, device: &Dx12Device) {
        device.destroy_shader_module(self.module);
        device.destroy_bind_group(self.group);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.set_layout);
        device.destroy_buffer(self.vertices);
    }
}

/// **The mesh path, end to end: a packed subobject stream, `DispatchMesh`,
/// and a triangle read back — twice, so the amplification stage is a
/// difference rather than an assumption.**
///
/// This is what proves [`crate::stream`]'s arithmetic against a real
/// runtime. Every other check on it is arithmetic checked against
/// arithmetic; a subobject packed at the wrong offset still adds up, and
/// what disagrees is `CreatePipelineState` — which on this job runs with the
/// debug layer on, so a malformed stream arrives as a named message in the
/// info queue `open_device`'s `Validated` asserts is clean on drop, rather
/// than as a wrong picture.
///
/// # Why it is run twice
///
/// `taskMain` tints every colour by `(0, 1, 1, 1)`, so a frame drawn through
/// the amplification stage has the **red channel killed** and nothing else
/// changed. Drawing without it and with it and comparing the same texel is
/// what makes the `AS` subobject observable: a stream that dropped it, or
/// packed it where the runtime did not look, draws the identical picture the
/// mesh-only pipeline does — which is exactly the failure a single
/// "something was drawn" assertion cannot see. `crcbl-shaders`'
/// `mesh_shader.slang` says the same thing about its own payload.
///
/// # The pipeline is [`MeshProbe`]'s
///
/// Geometry, root signature, bind group and module all come from there, and
/// so does the frame; the line this test owns is the `draw_mesh_tasks` below.
/// That is what lets
/// [`an_indirect_mesh_dispatch_of_the_same_extents_draws_the_same_triangle`]
/// differ from it in one call and nothing else.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // One workgroup: `meshMain` and `amplifiedMeshMain` are
    // `[numthreads(3, 1, 1)]`, one thread per vertex, and `taskMain`
    // is `[numthreads(1, 1, 1)]` and dispatches one mesh group.
    let dispatch = |encoder: &mut dyn CommandEncoder| encoder.draw_mesh_tasks(1, 1, 1);
    let plain = probe.frame(
        &device,
        "mesh_shader",
        None,
        "meshMain",
        None,
        None,
        dispatch,
    );
    let amplified = probe.frame(
        &device,
        "mesh_shader amplified",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        None,
        None,
        dispatch,
    );

    // The triangle is apex-*down* and covers the centre of the target; both
    // corners are outside it whichever way the rasteriser reads Y, which is
    // what makes this assertion independent of the winding question the
    // golden images settle elsewhere.
    for (what, bytes) in [("mesh only", &plain), ("amplified", &amplified)] {
        assert_eq!(texel(bytes, 0, 0), CLEAR_TEXEL, "{what}: top-left corner");
        assert_eq!(
            texel(bytes, SQUARE.width as usize - 1, SQUARE.height as usize - 1),
            CLEAR_TEXEL,
            "{what}: bottom-right corner"
        );
        assert_ne!(
            texel(bytes, 32, 32),
            CLEAR_TEXEL,
            "{what}: the mesh stage emitted nothing over the centre of the target"
        );
    }

    // **The amplification stage, as a difference.** `taskMain`'s tint is
    // exactly `(0, 1, 1, 1)`, so the red channel goes to zero and the other
    // three are multiplied by one — bit-identical inputs to the same
    // interpolation, so this is an equality rather than a tolerance.
    let centre = texel(&plain, 32, 32);
    let tinted = texel(&amplified, 32, 32);
    assert!(
        centre[0] > 0,
        "the mesh-only frame must have red to lose: {centre:?}"
    );
    assert_eq!(
        tinted,
        [0, centre[1], centre[2], centre[3]],
        "the amplification stage's payload did not reach the mesh stage: {centre:?} became \
         {tinted:?}"
    );

    probe.destroy(&device);
}

/// **A mesh pass counts its mesh and amplification stages** on a device
/// that reports `MeshShaderPipelineStatsSupported`, and reports them as
/// `None` on one that does not.
///
/// One query counts the whole pass, mesh draw included: D3D12 has no rule
/// like Vulkan's against counting the vertex stage beside a mesh draw, so
/// the vertex-pipeline counts are present, and zero, because nothing went
/// through the input assembler. The stage counts are what the mesh path's
/// profiling reads, so they are pinned exactly.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_mesh_pass_counts_its_mesh_and_amplification_stages() {
    /// Invocations per workgroup, from `mesh_shader.slang`'s `numthreads`.
    const MESH_INVOCATIONS: u64 = 3;
    const TASK_INVOCATIONS: u64 = 1;

    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 mesh statistics"),
            kind: QueryKind::PipelineStatistics,
            count: 2,
        })
        .expect("a statistics set");
    let count = |label: &'static str,
                 task: Option<ShaderEntry<'static>>,
                 entry: &'static str,
                 query: u32| {
        probe.frame(
            &device,
            label,
            task,
            entry,
            None,
            Some(crcbl_hal::PassStatisticsWrites { set, query }),
            |encoder| encoder.draw_mesh_tasks(1, 1, 1),
        );
        let mut read = [crcbl_hal::PipelineStatistics::default()];
        device
            .pipeline_statistics(set, query, &mut read)
            .expect("the statistics read back");
        read[0]
    };
    let direct = count("mesh_shader counted", None, "meshMain", 0);
    let amplified = count(
        "mesh_shader amplified counted",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        1,
    );
    eprintln!("crcbl-dx12: mesh pass statistics {direct:?}");
    eprintln!("crcbl-dx12: amplified mesh pass statistics {amplified:?}");

    let mesh = device.inner.mesh_statistics;
    for (what, counted) in [("direct", direct), ("amplified", amplified)] {
        assert_eq!(counted.input_vertices, Some(0), "{what}: {counted:?}");
        assert_eq!(counted.vertex_invocations, Some(0), "{what}: {counted:?}");
        assert_eq!(counted.compute_invocations, Some(0), "{what}: {counted:?}");
        assert!(
            counted.fragment_invocations > Some(0),
            "{what}: {counted:?}"
        );
        if !mesh {
            assert_eq!(counted.task_invocations, None, "{what}: {counted:?}");
            assert_eq!(counted.mesh_invocations, None, "{what}: {counted:?}");
        }
    }
    if mesh {
        assert_eq!(direct.task_invocations, Some(0), "{direct:?}");
        assert_eq!(
            direct.mesh_invocations,
            Some(MESH_INVOCATIONS),
            "{direct:?}"
        );
        assert_eq!(direct.mesh_primitives, Some(1), "{direct:?}");
        assert_eq!(
            amplified.task_invocations,
            Some(TASK_INVOCATIONS),
            "{amplified:?}"
        );
        assert_eq!(
            amplified.mesh_invocations,
            Some(MESH_INVOCATIONS),
            "{amplified:?}"
        );
        assert_eq!(amplified.mesh_primitives, Some(1), "{amplified:?}");
    } else {
        eprintln!(
            "crcbl-dx12: no MeshShaderPipelineStatsSupported on this device; the stage \
             counts cannot run"
        );
    }

    probe.destroy(&device);
    device.destroy_query_set(set);
}

/// **A pass counted after a draw through an amplification stage is void
/// on AMD hardware, and counted everywhere else.**
///
/// Two counted mesh passes in one command list, the second opened after
/// the first's draw, by a direct `DispatchMesh` and by an `ExecuteIndirect`
/// of the same extents, with and without the amplification stage. AMD's
/// driver resolves the second count of the amplified pair as zeros (see
/// `crate::command::CountedQuery`); this reads it as every stage `None`
/// there, and as the same count as the first pass on every other pairing
/// and on WARP. Red if the void is dropped (zeros on AMD), applied without
/// an amplification stage, or applied off AMD hardware.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_pass_counted_after_a_mesh_draw_in_the_same_list() {
    // Which adapter this is, asked of the instance rather than of the
    // device's own flag, so a flag set wrongly disagrees with this.
    let amd_hardware = {
        let instance = open_instance();
        let pinned = pinned_adapter(&instance);
        let info = instance
            .adapters()
            .into_iter()
            .find(|adapter| adapter.id == pinned)
            .expect("the pinned adapter is enumerated");
        info.vendor_id == 0x1002 && info.device_type != DeviceType::Cpu
    };
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let extents: Vec<u8> = [1u32, 1, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
    let args = indirect_buffer(&device, "mesh dispatch extents", &extents);
    let direct = |encoder: &mut dyn CommandEncoder| encoder.draw_mesh_tasks(1, 1, 1);
    let indirect = |encoder: &mut dyn CommandEncoder| {
        encoder.draw_mesh_tasks_indirect(&DrawIndirect {
            args,
            offset: 0,
            draw_count: 1,
            stride: 0,
        });
    };
    type Dispatch<'a> = &'a dyn Fn(&mut dyn CommandEncoder);
    let dispatches: [(&str, Dispatch<'_>); 2] = [("direct", &direct), ("indirect", &indirect)];
    let stages = [
        ("mesh only", None, "meshMain"),
        (
            "amplified",
            Some(probe.entry("taskMain")),
            "amplifiedMeshMain",
        ),
    ];
    for ((how, dispatch), (stage, task, entry)) in dispatches
        .into_iter()
        .flat_map(|dispatch| stages.into_iter().map(move |stage| (dispatch, stage)))
    {
        let set = device
            .create_query_set(&QuerySetDesc {
                label: Some("crcbl-dx12 two mesh passes"),
                kind: QueryKind::PipelineStatistics,
                count: 2,
            })
            .expect("a statistics set");
        // The second pass's own target, in the probe's format and size, so
        // the pipeline the first pass bound still matches it.
        let second = device
            .create_image(&image(
                Format::Rgba8Unorm,
                ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                SQUARE,
            ))
            .expect("a second colour target");
        let second_view = device
            .create_image_view(&whole(second, Format::Rgba8Unorm))
            .expect("a render target view");
        let second_colour = ColorAttachment {
            view: second_view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        };
        probe.frame(
            &device,
            "mesh_shader twice",
            task,
            entry,
            None,
            Some(crcbl_hal::PassStatisticsWrites { set, query: 0 }),
            |encoder| {
                dispatch(encoder);
                encoder.end_render_pass();
                encoder.pipeline_barrier(&Barriers {
                    images: &[ImageBarrier::new(
                        second,
                        ImageSubresourceRange::all(Format::Rgba8Unorm),
                        ResourceState::Undefined,
                        ResourceState::ColorAttachment,
                    )],
                    ..Barriers::default()
                });
                encoder.begin_render_pass(&RenderPassDesc {
                    label: Some("the second mesh pass"),
                    color_attachments: core::slice::from_ref(&second_colour),
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(SQUARE.width, SQUARE.height),
                    timestamp_writes: None,
                    statistics_writes: Some(crcbl_hal::PassStatisticsWrites { set, query: 1 }),
                });
                dispatch(encoder);
            },
        );
        let mut read = [crcbl_hal::PipelineStatistics::default(); 2];
        device
            .pipeline_statistics(set, 0, &mut read)
            .expect("the statistics read back");
        let [first, after] = read;
        eprintln!("crcbl-dx12: {how} {stage}: first {first:?}");
        eprintln!("crcbl-dx12: {how} {stage}: after {after:?}");
        assert!(
            first.fragment_invocations > Some(0),
            "{how} {stage}: {first:?}"
        );
        if task.is_some() && amd_hardware {
            assert_eq!(
                after,
                crcbl_hal::PipelineStatistics::default(),
                "{how} {stage}: a count after an amplified draw is void here"
            );
        } else {
            assert_eq!(after, first, "{how} {stage}: the same draw counts the same");
        }
        device.destroy_image_view(second_view);
        device.destroy_image(second);
        device.destroy_query_set(set);
    }
    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **`ExecuteIndirect` of a `DISPATCH_MESH` signature, drawing the triangle
/// the direct `DispatchMesh` above already draws — the one call the D3D12
/// mesh failure is narrowed to.**
///
/// # What it distinguishes
///
/// `docs/backends.md` records a WARP that reports `MeshShaderTier =
/// TIER_1`, passes every mesh test this crate has, and then loses the
/// device inside `crcbl-render`'s frame — `DXGI_ERROR_DEVICE_REMOVED` out
/// of `ID3D12Resource::Map`, no debug-layer error, no DRED breadcrumb. The
/// two paths differ in exactly one call:
///
/// * [`a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible`]
///   — the probe that passes — records `draw_mesh_tasks`, a **direct**
///   `DispatchMesh` of three CPU scalars.
/// * `crcbl_render::forward`'s mesh arm — the frame that dies — records
///   `draw_mesh_tasks_indirect`, an **`ExecuteIndirect`** through a
///   `D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH` signature whose extents a
///   compute pass wrote.
///
/// Nothing had ever *executed* the second one on this backend. Where
/// `draw_mesh_tasks_indirect` appears elsewhere in this suite it is
/// [`the_entry_points_that_landed_never_answer_unsupported_again`], whose
/// subject is that recording it with a dead handle refuses — nothing is ever
/// submitted. So this is the first indirect mesh dispatch the crate has run.
///
/// # What each outcome says
///
/// * **It draws.** `ExecuteIndirect` of `DISPATCH_MESH` is fine on this
///   device, and the blocker is something larger in the renderer's frame —
///   the amplification stage descending the cluster DAG, the bind groups it
///   reads, or the extents the culling pass wrote — not the call itself.
/// * **The device goes away.** The blocker narrows from "our renderer" to one
///   call with a minimal repro: the same module, layout, bind group, target
///   and workgroup count as the passing probe, differing only in how the
///   three extents reach the mesh stage. That is a bug report someone else
///   can run, and it is why this test carries no skip and no tolerance — a
///   removal is the measurement, so it must be a red test and not a quiet
///   one. [`MeshProbe::frame`]'s `still_alive` names the removal reason and
///   DRED's breadcrumbs, so the log says more than `Map` failed.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux, so nothing here has ever executed outside a CI runner.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indirect_mesh_dispatch_of_the_same_extents_draws_the_same_triangle() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // One `D3D12_DISPATCH_MESH_ARGUMENTS`: the three `u32`s the direct probe
    // passes to `DispatchMesh` as scalars, in GPU memory instead. Written
    // through `indirect_buffer`, so they arrive device-local and in
    // `ResourceState::IndirectArgument` by the transition a GPU-driven frame
    // makes — which is the state `ExecuteIndirect` requires and the one the
    // renderer's culling pass leaves behind.
    let extents: Vec<u8> = [1u32, 1, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
    let args = indirect_buffer(&device, "mesh dispatch extents", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader indirect",
        None,
        "meshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                // A single structure is read at the offset and never strided
                // over, so this is what a one-command caller passes;
                // `crate::draw::plan_indirect` fills the signature's
                // `ByteStride` in from the structure's own width.
                stride: 0,
            });
        },
    );

    // The three texels the direct probe asserts on its mesh-only frame, in the
    // same order. Surviving the dispatch is not the claim — a device that
    // executed nothing survives too — so the centre is what makes a pass mean
    // the indirect path drew.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the indirect mesh dispatch emitted nothing over the centre of the target"
    );

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **The combination the renderer actually uses: an indirect dispatch
/// *through the amplification stage*.**
///
/// The sibling above eliminated one suspect and this narrows what is left.
/// The four combinations of {direct, indirect} x {mesh only, amplified} are
/// now all driven here, and until this test three of them were:
/// `the_mesh_shader_pipeline_draws_through_both_entry_points` covers direct
/// with and without `taskMain`, the sibling above covers indirect without
/// it, and `crcbl-render`'s frame is the only thing that has ever run
/// indirect **with** it — which is the frame that removes the device.
///
/// So this is the smallest step from a frame WARP survives to the frame it
/// does not. A failure here puts the fault in
/// `ExecuteIndirect(DISPATCH_MESH)` reaching an amplification stage, which
/// is one call and one stage rather than a renderer; a pass eliminates the
/// pipeline shape entirely and leaves scale, the cluster shader's own size,
/// and the bindless heap as what differs.
///
/// One workgroup and the same three texels as every mesh frame here, for the
/// reason its sibling gives: surviving is not the claim.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indirect_dispatch_through_the_amplification_stage_draws_the_same_triangle() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // The same one `D3D12_DISPATCH_MESH_ARGUMENTS` the sibling writes.
    // `taskMain` is `[numthreads(1, 1, 1)]` and dispatches one mesh group,
    // so `1, 1, 1` is one amplification group exactly as it is one mesh
    // group there.
    let extents: Vec<u8> = [1u32, 1, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
    let args = indirect_buffer(&device, "amplified mesh dispatch extents", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader amplified indirect",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the amplified indirect dispatch emitted nothing over the centre of the target"
    );

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **Scale, which is what is left once the pipeline shape is eliminated.**
///
/// The three siblings above drive every combination of {direct, indirect} x
/// {mesh only, amplified} and WARP survives all four — but each dispatches
/// **one** group, and `crcbl-render`'s frame dispatches one per (cluster,
/// surviving instance). So "the shape is fine and the size is not" is the
/// next thing worth ruling in or out, and it is one number.
///
/// [`MANY_GROUPS`] amplification groups, each running the same `taskMain`
/// that emits one mesh group, through the same indirect path. Every group
/// draws the same triangle over the same pixels, so the assertions do not
/// change: what changes is how much work one `ExecuteIndirect` asks for.
///
/// A failure here says the renderer's mesh frame dies of *size* — which
/// would make the fix a dispatch bound rather than a call to avoid. A pass
/// leaves `mesh_cluster.slang` itself: its groupshared use, its payload, and
/// the bindless heap the toy shader here does not touch.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn many_indirect_amplification_groups_do_not_remove_the_device() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    let extents: Vec<u8> = [MANY_GROUPS, 1, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let args = indirect_buffer(&device, "many amplified groups", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader amplified indirect at scale",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // Identical to the one-group case: every group draws the same triangle,
    // so more of them changes the work and not the picture.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "{MANY_GROUPS} amplification groups emitted nothing over the centre"
    );

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **A zero-group `DispatchMesh`: the first difference in shader *content*
/// between the toy amplification stage WARP survives and the one
/// `crcbl-render` runs.**
///
/// The four probes above drive every combination of {direct, indirect} x
/// {mesh only, amplified}, at one group and at [`MANY_GROUPS`], and WARP
/// survives all of them — so pipeline shape and dispatch scale are both
/// eliminated and what is left is what the shaders *do*. This is the first
/// feature taken off that list, and it is one line: `mesh_shader.slang`'s
/// `taskMain` ends with `DispatchMesh(1, 1, 1, payload)`, while
/// `mesh_cluster.slang`'s ends with `DispatchMesh(keep, 1, 1, payload)`
/// where `keep` is `0` on a culled cluster. Every frame the renderer culls
/// anything, it asks D3D12 for a zero-group `DispatchMesh` — and no probe
/// here had ever asked for one on its own.
///
/// # What differs from its sibling
///
/// The amplification entry point, and nothing else. The extents, the
/// `ExecuteIndirect`, the layout, the bind group, the target and the mesh
/// and fragment DXIL containers are
/// [`many_indirect_amplification_groups_do_not_remove_the_device`]'s —
/// `zero_dispatch_probe.slang`'s `culledTaskMain` dispatches one mesh group
/// for odd `SV_GroupID` and **zero** for even, so with [`MANY_GROUPS`]
/// groups both arms run in the one dispatch and half of them ask for
/// nothing.
///
/// It is a second module because Slang 2026.14's Metal backend miscompiles
/// any module holding two amplification entry points — the shader source
/// says what it emits — and D3D12 takes one DXIL container per stage, so
/// the mesh and fragment stages here are the same *bytes* the passing
/// sibling runs.
///
/// # What each outcome says
///
/// * **It draws.** A zero-group `DispatchMesh` is not what removes the
///   device, and the bisect moves to the next difference in content: the
///   cluster shader's groupshared use, its payload, and the bindless heap
///   this shader does not touch.
/// * **The device goes away.** The removal has a four-line repro with no
///   renderer in it, and the fix is a shape the amplification stage must
///   avoid rather than a call.
///
/// The three texels are its siblings', for the reason they give: surviving
/// is not the claim, so the centre is what makes a pass mean the groups that
/// *did* dispatch drew.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_zero_group_dispatch_mesh_does_not_remove_the_device() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let culled = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("zero_dispatch_probe.slang"),
            dxil: &crcbl_shaders::ZERO_DISPATCH_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

    let extents: Vec<u8> = [MANY_GROUPS, 1, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let args = indirect_buffer(&device, "zero-count amplification groups", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader zero-count dispatch",
        Some(ShaderEntry {
            module: culled,
            entry_point: "culledTaskMain",
        }),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // The groups that dispatch draw the triangle every other mesh frame here
    // draws, over the same pixels, so the picture is the sibling's.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the amplification groups that dispatched a mesh group emitted nothing over the centre"
    );

    device.destroy_shader_module(culled);
    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **Two storage-buffer writes from the amplification stage — an atomic
/// and a plain indexed store — read back and asserted, rather than merely
/// survived.**
///
/// The probes above eliminate pipeline shape, dispatch scale and a
/// zero-group `DispatchMesh`: WARP survives every one of them. What is left
/// is what the amplification stage *does*, and the next difference in
/// content is that `mesh_cluster.slang`'s `taskMain` writes to two storage
/// buffers before it dispatches while every shader those probes run writes
/// nothing at all from that stage. A UAV write from an amplification stage
/// — an atomic one above all — is a far less travelled path than the
/// dispatch it precedes.
///
/// # What differs from [`a_zero_group_dispatch_mesh_does_not_remove_the_device`]
///
/// The amplification stage writes, and the set it is bound through carries
/// two writable buffers for it to write to.
/// `task_write_probe.slang`'s `writingTaskMain` adds one to a single
/// contended counter on the odd groups and stores its own index plus one
/// into its own slot on the even ones — one atomic and one plain store,
/// each under its own branch, which is the shape `mesh_cluster.slang` has.
/// Its `DispatchMesh` is `mesh_shader.slang`'s unbranched one, because the
/// zero-group form is the probe above and the bisect takes one feature at a
/// time.
///
/// It is a module of its own for the reason its source gives: Slang
/// 2026.14's Metal backend miscompiles any module holding two amplification
/// entry points. The mesh and fragment stages are still the passing
/// siblings' containers, byte for byte.
///
/// # It asserts the writes, not only the picture
///
/// That is what this says and its siblings cannot. Both buffers are primed
/// before the frame — the counter at zero, because an atomic add
/// accumulates onto whatever is there, and every slot at [`PROBE_SENTINEL`]
/// — and both are copied back after it. What they must hold follows from
/// the dispatch extent alone: half of [`MANY_GROUPS`] groups are odd, so
/// the counter holds exactly that many, and each even slot holds its own
/// index plus one while every odd slot still holds the sentinel. A device
/// that ran the stage with its writes dropped, or that sent them somewhere
/// else, therefore fails here rather than drawing the sibling's triangle
/// and passing.
///
/// # What each outcome says
///
/// * **It draws and both buffers read back.** Storage writes from an
///   amplification stage are not what removes the device, and the bisect
///   moves to what is left of `mesh_cluster.slang`: its payload, its
///   `groupshared` use, and the bindless heap none of these probes touch.
/// * **The device goes away.** The removal has a repro with no renderer in
///   it, and the fix is a write the amplification stage must not perform —
///   the cull statistics would have to be counted by a later pass.
/// * **It draws and a buffer disagrees.** The stage ran and its writes did
///   not land where the root signature says they should, which is a binding
///   defect rather than a mesh-shading one — and one nothing else here
///   would have caught, because the picture is the same either way.
///
/// The three texels are its siblings', for the reason they give: surviving
/// is not the claim.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn storage_writes_from_the_amplification_stage_do_not_remove_the_device() {
    let (_instance, device) = open_device();

    // One word for the atomic and one per group for the store, primed from
    // a single upload buffer: the counter at zero because an add
    // accumulates, every slot at the sentinel because a slot the shader
    // skipped has to be distinguishable from one it wrote.
    const COUNTER_BYTES: u64 = size_of::<u32>() as u64;
    let slot_bytes = u64::from(MANY_GROUPS) * size_of::<u32>() as u64;
    let mut primer = 0u32.to_le_bytes().to_vec();
    primer.extend(
        core::iter::repeat_n(PROBE_SENTINEL, MANY_GROUPS as usize).flat_map(u32::to_le_bytes),
    );
    let staged = device
        .create_buffer(&BufferDesc {
            label: Some("amplification writes primer"),
            size: primer.len() as u64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an upload buffer");
    device
        .write_buffer(staged, 0, &primer)
        .expect("an upload-heap buffer is host-visible");

    // `DeviceLocal` because D3D12 admits an unordered access view on no
    // other heap — `crcbl_dx12::buffer::check_unordered_access` refuses the
    // rest by name — so a written buffer is reached by a copy at both ends.
    let written = |label, size| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::DeviceLocal,
            })
            .unwrap_or_else(|error| panic!("stage=create_buffer({label}): {error:?}"))
    };
    let counter = written("amplification write counter", COUNTER_BYTES);
    let slots = written("amplification write slots", slot_bytes);
    let counter_staging = readback_buffer(&device, COUNTER_BYTES as usize);
    let slot_staging = readback_buffer(&device, slot_bytes as usize);

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    counter,
                    ResourceState::Undefined,
                    ResourceState::TransferDst,
                ),
                buffer_barrier(slots, ResourceState::Undefined, ResourceState::TransferDst),
            ],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged,
            src_offset: 0,
            dst: counter,
            dst_offset: 0,
            size: COUNTER_BYTES,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged,
            src_offset: COUNTER_BYTES,
            dst: slots,
            dst_offset: 0,
            size: slot_bytes,
        });
        // `ShaderReadWrite`, not `ShaderWrite`: a barrier names the access
        // the *descriptor* permits rather than the one the source performs,
        // and an unordered-access view is both.
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    counter,
                    ResourceState::TransferDst,
                    ResourceState::ShaderReadWrite,
                ),
                buffer_barrier(
                    slots,
                    ResourceState::TransferDst,
                    ResourceState::ShaderReadWrite,
                ),
            ],
            ..Barriers::default()
        });
    });

    let probe = MeshProbe::new(&device, &[counter, slots]);
    let writing = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("task_write_probe.slang"),
            dxil: &crcbl_shaders::TASK_WRITE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

    let extents: Vec<u8> = [MANY_GROUPS, 1, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let args = indirect_buffer(&device, "writing amplification groups", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader amplification writes",
        Some(ShaderEntry {
            module: writing,
            entry_point: "writingTaskMain",
        }),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // Every group dispatches one mesh group, so the picture is the one
    // `many_indirect_amplification_groups_do_not_remove_the_device` draws.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the amplification groups that wrote a storage buffer emitted nothing over the centre"
    );

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    counter,
                    ResourceState::ShaderReadWrite,
                    ResourceState::TransferSrc,
                ),
                buffer_barrier(
                    slots,
                    ResourceState::ShaderReadWrite,
                    ResourceState::TransferSrc,
                ),
            ],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: counter,
            src_offset: 0,
            dst: counter_staging,
            dst_offset: 0,
            size: COUNTER_BYTES,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: slots,
            src_offset: 0,
            dst: slot_staging,
            dst_offset: 0,
            size: slot_bytes,
        });
    });

    let words = |buffer, bytes: u64| -> Vec<u32> {
        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("amplification writes readback"),
                buffer,
                offset: 0,
                size: bytes,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let read = drain(&device, request, bytes as usize);
        device.destroy_readback(request);
        read.as_chunks::<{ size_of::<u32>() }>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    };

    // The odd groups added one each and nothing else touched the word.
    assert_eq!(
        words(counter_staging, COUNTER_BYTES),
        vec![MANY_GROUPS / 2],
        "the atomic add from the amplification stage did not land the expected total"
    );

    let stored = words(slot_staging, slot_bytes);
    assert_eq!(
        stored.len(),
        MANY_GROUPS as usize,
        "the readback is not the whole slot buffer"
    );
    let expected: Vec<u32> = (0..MANY_GROUPS)
        .map(|group| {
            if group.is_multiple_of(2) {
                group + 1
            } else {
                PROBE_SENTINEL
            }
        })
        .collect();
    if let Some((index, (got, want))) = stored
        .iter()
        .zip(&expected)
        .enumerate()
        .find(|(_, (got, want))| got != want)
    {
        panic!(
            "slot {index} holds {got} ({got:#x}) and the amplification stage should have left \
             {want} ({want:#x}) there"
        );
    }

    device.destroy_shader_module(writing);
    device.destroy_buffer(args);
    probe.destroy(&device);
    device.destroy_buffer(slot_staging);
    device.destroy_buffer(counter_staging);
    device.destroy_buffer(slots);
    device.destroy_buffer(counter);
    device.destroy_buffer(staged);
}

/// **The depth-only pipeline shape, driven by the toy shader every passing
/// mesh probe above already runs — the discriminator for what removes the
/// WARP device.**
///
/// [`the_cluster_shaders_dag_descent_draws_the_cut_it_chose`] below runs
/// `mesh_cluster.slang`'s own containers and **reproduces the removal**, and
/// that is the first repro in this investigation with no renderer in it. But
/// it changes two things at once, and only one of them is the shader.
///
/// `mesh_cluster.slang` has no fragment entry point, so that probe takes
/// `ForwardRenderer::depth_pipeline`'s shape: `fragment: None`, no colour
/// targets, and the depth attachment as the observable. **`crcbl-dx12` had
/// never built a mesh pipeline without a pixel shader, and had never copied
/// a `D32Float` image back.** That machinery is exactly as untried as the
/// cluster shader is, so the removal is one or the other and nothing so far
/// separates them.
///
/// This drives the untried half alone. Same [`DepthProbe`], same
/// `fragment: None` pipeline, same `ExecuteIndirect` of a `DISPATCH_MESH`
/// through an amplification stage, same three texels — and
/// `mesh_shader.slang`'s `taskMain` and `amplifiedMeshMain`, the stages
/// [`an_indirect_dispatch_through_the_amplification_stage_draws_the_same_triangle`]
/// already runs to a triangle on this device. The only difference between
/// the two probes is the shader stages and the bindings that reach them.
///
/// # What each outcome says
///
/// * **The toy dies too.** The depth-only mesh pipeline, or the `D32Float`
///   readback, is the defect. `mesh_cluster.slang` is then **unjudged** —
///   the probe below proves nothing about it — and the bisect moves into
///   `crcbl-dx12`'s own pipeline construction: the null pixel shader, the
///   `DSVFormat` on a mesh state stream, and `plan_copy`'s depth aspect.
/// * **The toy draws.** The depth-only shape is sound, and
///   `mesh_cluster.slang` is what removes the device — the first *positive*
///   identification in an investigation whose every result so far has been a
///   negative one, and the point at which the bisect moves inside one
///   `.slang` file.
///
/// **The toy died, and the bisect finished in the pipeline**: measured
/// 2026-09-22 on the OS WARP, the null pixel shader is the trigger. One
/// colour target nothing writes beside `fragment: None` still removes the
/// device; `mesh_shader.slang`'s `fragmentMain` with zero render targets
/// draws. `docs/backends.md` has the rest.
///
/// # What it asserts, and why the centre texel
///
/// The mesh stage writes `SV_Position` and nothing else reaches the
/// attachment, so depth is what rasterising the triangle produces. The
/// triangle is apex-down over the centre of the target with both corners
/// outside it — the property
/// [`a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible`]
/// already samples at the same texel on the colour path — so
/// [`assert_depth_triangle`] reads the centre and both corners.
///
/// The expected depth comes from [`flat_triangle_depth`], which derives it
/// from `crcbl_shaders::mesh_shader`'s own positions and carries the two
/// assertions that keep the derivation honest.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "known-red: a mesh pipeline with no pixel shader removes the WARP device (docs/backlog.md)"]
fn a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device() {
    // What the rasteriser must leave at the centre, taken from the toy
    // shader's own vertices rather than written here. The guards that make
    // this test able to fail are in `flat_triangle_depth`, and run before
    // the device does any work.
    let emitted = flat_triangle_depth(
        crcbl_shaders::mesh_shader::POSITIONS,
        "the toy mesh triangle",
    );

    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // The one `D3D12_DISPATCH_MESH_ARGUMENTS` every amplified probe here
    // writes: `taskMain` is `[numthreads(1, 1, 1)]` and dispatches one mesh
    // group. Indirect rather than direct because the probe this
    // discriminates for is indirect, and the dispatch has to be the thing
    // that does *not* vary between them.
    let args = indirect_buffer(
        &device,
        "depth-only mesh dispatch extents",
        &pack_words(&[1, 1, 1]),
    );

    let depths = probe.depth_frame(
        &device,
        "mesh_shader depth",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    assert_depth_triangle(&depths, emitted, "the toy shader with no fragment stage");

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **The same mesh stages keeping their fragment stage and their colour
/// target, and gaining a depth attachment — which separates
/// `fragment: None` from depth.**
///
/// The second of the three probes that take
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// apart. That one changes two things at once against
/// [`an_indirect_dispatch_through_the_amplification_stage_draws_the_same_triangle`],
/// which passes: it drops the fragment stage and the colour target, *and* it
/// adds a `D32Float` attachment. This adds the attachment and keeps
/// everything else — `taskMain`, `amplifiedMeshMain`, `fragmentMain`, the
/// colour target, the same `ExecuteIndirect` of one amplification group.
///
/// # What each outcome says
///
/// * **It draws both.** A mesh pipeline with a depth attachment is fine, so
///   the trigger is `fragment: None` and the empty `color_targets` — the
///   null pixel shader and the `DSVFormat`-without-`RTVFormats` state stream
///   this backend builds for it — rather than depth.
/// * **The device goes away.** The depth attachment is the trigger on a mesh
///   pipeline, whatever the fragment stage does. Paired with
///   [`a_cleared_depth_attachment_copies_back_as_the_clear_with_no_pipeline`]
///   passing, that is depth-plus-mesh rather than depth alone.
///
/// # What it asserts
///
/// Both halves of the frame, because either alone would be satisfied by a
/// device that half-worked:
///
/// * **The three colour texels every mesh probe here asserts** — both
///   corners the clear, the centre not — so the fragment stage still reached
///   the colour target.
/// * **The three depth texels [`assert_depth_triangle`] asserts**, at
///   [`flat_triangle_depth`], so the rasteriser wrote depth too. The centre is
///   what makes this mean something: a device that survived and drew nothing
///   leaves [`crcbl_hal::depth::CLEAR`] there, and the readback was primed
///   with [`POISON`] before that.
///
/// Depth writes are on and the compare is `GREATER` against a clear of
/// [`crcbl_hal::depth::CLEAR`], so nothing the triangle emits is rejected —
/// see [`crcbl_hal::DepthStencilState::default`].
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_mesh_pipeline_with_a_fragment_stage_and_a_depth_attachment_draws_both() {
    let emitted = flat_triangle_depth(
        crcbl_shaders::mesh_shader::POSITIONS,
        "the toy mesh triangle",
    );

    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let depth = DepthProbe::new(&device);

    // The one `D3D12_DISPATCH_MESH_ARGUMENTS` every amplified probe here
    // writes, so the dispatch is what does *not* vary between this and the
    // depth-only probe above.
    let args = indirect_buffer(
        &device,
        "colour and depth mesh dispatch extents",
        &pack_words(&[1, 1, 1]),
    );

    let drawn = probe.frame(
        &device,
        "mesh_shader colour and depth",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        Some(&depth),
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // The colour half: the same three texels the passing amplified indirect
    // probe asserts, in the same order.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the fragment stage emitted nothing over the centre of the colour target"
    );

    // The depth half: the same three texels the depth-only probes assert.
    assert_depth_triangle(
        &depth.read(&device),
        emitted,
        "the toy shader with a fragment stage and a depth attachment",
    );

    device.destroy_buffer(args);
    depth.destroy(&device);
    probe.destroy(&device);
}

/// Clusters the probe below gives its synthetic mesh, and the x extent of
/// its dispatch.
///
/// **Five, because five is the smallest number that puts every arm of both
/// stages' decisions on one frame**: one cluster the descent selects and the
/// cull keeps, one it selects and the frustum rejects, one it selects and
/// the normal cone rejects, one it drops because the group that produced it
/// expanded, and one it drops because the group that contains it did not.
/// A smaller mesh would leave at least one of `taskMain`'s branches taken by
/// nothing, which is the failure mode a "something was drawn" assertion
/// cannot see.
const PROBE_CLUSTERS: u32 = 5;

/// Groups the probe's synthetic DAG holds for one instance, which is
/// `ClusterDrawConstants::group_stride`.
///
/// Three: group 0 is unexpanded and unused, group 1 is **expanded** — which
/// is what drops the cluster naming it as its producer — and group 2 is
/// unexpanded, which is what drops the cluster naming it as its container.
const PROBE_DAG_GROUPS: u32 = 3;

/// Words the probe's `tables` spends on its group records before the
/// bucket's cluster base and count: [`PROBE_DAG_GROUPS`] records of
/// `LEVEL_GROUP_STRIDE` bytes.
const PROBE_TABLE_GROUP_WORDS: u32 =
    PROBE_DAG_GROUPS * (crcbl_shaders::level_select::LEVEL_GROUP_STRIDE / 4) as u32;

/// The clip-space depth every vertex the probe emits carries.
///
/// The engine is reversed-Z — [`crcbl_hal::depth::CLEAR`] is `0.0` and
/// [`crcbl_hal::DepthStencilState::default`] compares `GREATER` — so any
/// value above the clear passes, and one strictly between the clear and the
/// near plane is a value neither end of the range could have produced by
/// accident. `w` is `1.0` at every vertex, so this is the NDC depth too and
/// the assertion below is on the number written here.
const PROBE_DEPTH: f32 = 0.5;

/// **`mesh_cluster.slang`'s own amplification and mesh stages, descending a
/// real cluster DAG over synthetic data and rasterising the one cluster the
/// cut keeps.**
///
/// The five probes above grew a toy shader one feature at a time and every
/// one passed, which left this bisect three suspects: the real shader's
/// twenty-two bindings against their one or three, the cluster-DAG descent —
/// the only real control flow in either stage, and a task-stage container of
/// 10,992 bytes against the toy's 2,648 — and the draw-argument pass that
/// writes this path's indirect extents. This runs the **committed
/// containers** `crcbl-render` builds its mesh pipeline from, with no
/// renderer in the test, so a pass leaves only the third.
///
/// # The layout is `ForwardRenderer::mesh_layout` minus its three fragment-only rows
///
/// `crcbl-dx12` sits below `crcbl-render` and cannot call that function, so
/// the entries below are transcribed from it: the same binding numbers, the
/// same kinds, the same read-only-ness, in the same ascending order. What is
/// **not** transcribed is bindings 15, 16 and 22 — the shadow atlas, its
/// comparison sampler and the occlusion channel — which neither geometry
/// stage reads.
///
/// Dropping them used to be load-bearing. A register was counted over the
/// layout's entries, so rows `mesh_cluster.slang` does not declare shifted
/// every register after them away from the ones its containers ask for. A
/// register is now the binding number — see `crate::root::assign_registers`
/// — so the rows could stay without moving anything, and are left out only
/// because nothing here binds a resource to them.
///
/// # There is no fragment stage
///
/// `mesh_cluster.slang` has no fragment entry point: the renderer pairs it
/// with `mesh.slang`'s `fragmentMain`. Under the counting rule the two
/// sources put different resources on one register, and one root signature
/// could not serve both; with registers taken from binding numbers it does,
/// and `crate::renderer_registers` checks that pipeline's layout against all
/// three of its containers on any host. This probe still binds no fragment
/// stage, because what it bisects is the geometry stages.
///
/// What it uses instead is the shape `ForwardRenderer::depth_pipeline`
/// already builds for the shadow cascades: the same task and mesh stages,
/// `fragment: None`, and no colour target. The observable is the **depth
/// attachment**, which is what the mesh stage's `SV_Position` writes, so
/// "the device survived and rasterised nothing" still fails here.
///
/// # What the data makes the shader do
///
/// One instance at the identity transform, one mesh, and [`PROBE_CLUSTERS`]
/// clusters that all share one three-vertex, one-triangle run and differ
/// only in their bounds and their [`crcbl_shaders::cluster_select::ClusterSelect`]
/// record. `view_proj` is the identity too, so a vertex's position is already
/// clip space and the triangle covers the centre of the target and neither
/// corner.
///
/// * **Cluster 0** has no producer and no container, so the descent selects
///   it; its cone is omnidirectional and its sphere is inside the frustum,
///   so the cull keeps it. It is the one cluster that reaches the mesh stage.
/// * **Cluster 1** is selected and sits ten units along `+x`, outside the
///   probe's frustum box — `CLUSTER_REJECTED_BY_FRUSTUM`.
/// * **Cluster 2** is selected, inside the frustum, and faces directly away
///   from the camera at `(0, 0, 5)` with a `0.9` cone cutoff —
///   `CLUSTER_REJECTED_BY_CONE`.
/// * **Cluster 3** names group 1 as its producer, and `group_state[1]` is
///   `1`, so its producer expanded and the descent drops it.
/// * **Cluster 4** names group 2 as its container, and `group_state[2]` is
///   `0`, so its container did not expand and the descent drops it.
///
/// # What it asserts, and why each assertion can fail
///
/// * **The centre texel of the depth attachment holds [`PROBE_DEPTH`] and
///   both corners hold the clear.** A device that survived the dispatch and
///   rasterised nothing leaves the clear in all three, which is the failure
///   the sibling probes' centre-texel assertion catches and the reason there
///   is deliberately no tolerance, skip or catch anywhere below.
/// * **`cull_stats` holds exactly one survivor, one frustum rejection and
///   one cone rejection**, and the two words this shader does not own —
///   element 0, which is `cull.slang`'s surviving instances, and element 2,
///   which is `light_cluster.slang`'s dropped assignments — still hold
///   [`PROBE_SENTINEL`]. The three cluster words sum to **three**, which is
///   the size of the cut and not the five clusters dispatched: that is the
///   arithmetic `mesh_cluster.slang`'s own comment states and `apps/quarry`'s
///   device suite asserts a version of, and it is what shows the descent
///   descended rather than every group taking one branch.
/// * **`cluster_selection` holds `[1, 1, 1, 0, 0]`**, primed at
///   [`PROBE_SENTINEL`] beforehand, so a stage that wrote nothing and a stage
///   that wrote zeros are different failures.
///
/// # This test is red today, and that is the measurement
///
/// **It ran, and WARP removed the device** — `DXGI_ERROR_DEVICE_REMOVED`,
/// zero debug-layer errors, DRED reporting `0 command list(s) with recorded
/// work`: `crcbl-render`'s exact signature, out of a test with no renderer
/// in it. That is what `docs/backends.md`'s "DEFERRED — dx12 mesh
/// shading: WARP needs a pixel shader, one AMD driver culls everything"
/// record holds.
///
/// **Both reds are now explained, and neither is this test's data.** On
/// WARP the trigger is `fragment: None` on a mesh pipeline: with
/// `mesh.slang`'s `depthMaskedFragmentMain` added as its pixel shader this
/// test passes there, every assertion. On an RX 7900 XTX (driver
/// 32.0.21036.18) it survives and draws nothing, because `taskMain`'s
/// frustum test rejects all three selected clusters whatever the planes
/// hold — that record lists what was varied.
///
/// Its `#[ignore]` reason therefore names the **defect**, not a hardware
/// requirement — but read it as documentation and nothing more, because
/// **the reason string does not keep this test out of any run.** Every
/// device test in this crate is `#[ignore]`d so that
/// `tests/run-dx12-e2e.sh` can name them, and that harness selects them with
/// `--run-ignored only`, which takes every ignored test whatever its reason
/// says. Keeping a known-red one out of that run needs a filter — a
/// `-E 'not test(…)'` the harness or its caller passes — and there is
/// deliberately no such mechanism invented here.
///
/// Run it by itself with
///
/// ```text
/// cargo nextest run -p crcbl-dx12 --run-ignored only \
///     -E 'test(the_cluster_shaders_dag_descent_draws_the_cut_it_chose)'
/// ```
///
/// **What will make it pass is a fix to the removal, and nothing else.** Its
/// assertions are not weakened, skipped or tolerance-widened for the red
/// state, because a repro that passes on a removed device is not a repro.
///
/// # What each outcome says
///
/// * **It draws and both buffers read back.** The real shader, its real
///   bindings and its DAG descent are not what removes the device, and what
///   is left of this bisect is the draw-argument pass that feeds the mesh
///   path its indirect extents.
/// * **The device goes away**, which is what it does today. The removal has
///   a repro with no renderer in it and the bisect continues inside one
///   `.slang` file — **provided**
///   [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
///   draws. That test holds this shape and swaps in the toy shader every
///   passing mesh probe already runs; until it is green, a removal here
///   could equally be the depth-only pipeline or the `D32Float` readback
///   rather than the shader, and this result says nothing about
///   `mesh_cluster.slang`.
/// * **It refuses at `create_mesh_pipeline`.** The root signature and the
///   containers disagree about a register after all, which is a layout
///   defect the message names rather than a mesh-shading one.
///
/// # What is simplified, stated plainly
///
/// The data is synthetic and the DAG is three groups deep in name only —
/// nothing here builds a real hierarchy, and the frame is one bucket, one
/// instance and one triangle. There is **no fragment stage**, so nothing
/// below says anything about `mesh.slang`'s shading, its texture page or the
/// registers that stage asks for. And this is not `crcbl-render`'s layout: it
/// is that layout minus three rows, so a pass here does **not** say the
/// renderer's own mesh pipeline would survive.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "known-red: no pixel shader removes the WARP device, and an RX 7900 XTX culls every cluster (docs/backlog.md)"]
fn the_cluster_shaders_dag_descent_draws_the_cut_it_chose() {
    use crcbl_shaders::cluster_select::{CLUSTER_SELECT_STRIDE, ClusterSelect};
    use crcbl_shaders::cull::{
        CLUSTER_CONE_REJECT_WORD, CLUSTER_FRUSTUM_REJECT_WORD, CLUSTER_SURVIVOR_WORD, STATS_WORDS,
    };
    use crcbl_shaders::draw_gen::DrawIndexedArgs;
    use crcbl_shaders::light::LIGHT_STRIDE;
    use crcbl_shaders::mesh::{
        FrameUniforms, GpuInstance, GpuMaterial, GpuMesh, POSITION_STRIDE, SHADOW_CASCADES,
        SHADOW_LIGHT_TILES, VERTEX_STRIDE,
    };
    use crcbl_shaders::meshlet::{ClusterBounds, Meshlet, corner_words};
    use crcbl_shaders::probe::{PROBE_STRIDE, ProbeVolume};

    let (_instance, device) = open_device();

    // --- the synthetic frame ---

    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    /// Where the probe's camera is, which is what the normal-cone test
    /// measures against.
    const EYE: [f32; 4] = [0.0, 0.0, 5.0, 1.0];

    let frame = FrameUniforms {
        view_proj: IDENTITY,
        camera_position: EYE,
        // **`w` is zero on purpose.** It is the overlay lane, and both
        // overlays sit above it — so `emit_cluster` takes neither arm and
        // `tables`, whose only reader is the heatmap, is bound and not read.
        ambient: [0.0; 4],
        shadow_view_proj: [[0.0; 16]; SHADOW_CASCADES],
        cascade_far: [0.0; 4],
        shadow_params: [0.0; 4],
        cluster_grid: [0; 4],
        light_view_proj: [[0.0; 16]; SHADOW_LIGHT_TILES],
        probes: ProbeVolume::default(),
        lod_params: [1.0, 1.0, 1.0, 0.0],
        // No fog: a zero density is what makes the fragment stage's
        // composite the identity, so this probe reads the shading rather
        // than an atmosphere over it. The colour is unobservable while the
        // density is zero and is written as such.
        fog_params: [0.0; 4],
        fog_color: [0.0; 4],
        // And no sky: three zero rows make three zero dot products, so the
        // ambient this probe reads is `ambient.rgb` and nothing else.
        sky_sh_r: [0.0; 4],
        sky_sh_g: [0.0; 4],
        sky_sh_b: [0.0; 4],
        // The one frame this probe draws is its own previous frame, so the
        // motion the geometry stages emit is zero — the same rule the
        // renderer's first frame follows.
        previous_view_proj: IDENTITY,
        vertex_pool: [PROBE_ATTRIBUTE_BASE, 0, 0, 0],
        // No atlas rectangles: this frame carries no cascade and no
        // shadowed light, so no slot names a map. A zero rectangle is what
        // `crcbl_render::shadow` writes for a slot nothing rendered into.
        shadow_atlas_rect: [[0.0; 4]; crcbl_shaders::mesh::SHADOW_ATLAS_TILES],
        // And no comparison seam: one mode in both lanes and a zero column
        // is a frame drawing one filter everywhere, which is what
        // `crcbl_shaders::mesh::FrameUniforms::shadow_filter` calls the
        // frame that ships. Nothing here shades in any case — this probe
        // names no fragment stage.
        shadow_filter: [0; 4],
    };

    // One triangle over the centre of the target and neither corner, in
    // clip space: `view_proj` and the instance transform are both the
    // identity, so what is written here is what the rasteriser gets.
    // The pool's own two-region arrangement, by hand: every position, then
    // every attribute. `PROBE_ATTRIBUTE_BASE` is the boundary the frame
    // block carries, which is what `MeshPool::attribute_base` would be for
    // a pool of exactly these three vertices.
    let vertex = |x: f32, y: f32| -> crcbl_shaders::mesh::MeshVertex {
        crcbl_shaders::mesh::MeshVertex::from_normal(
            [x, y, PROBE_DEPTH],
            [0.0, 0.0, 1.0],
            [1.0; 4],
            [0.0; 2],
            &crcbl_shaders::vertex::UvRange::default(),
        )
    };
    let corners: Vec<_> = [(-0.5, -0.5), (0.5, -0.5), (0.0, 0.5)]
        .into_iter()
        .map(|(x, y)| vertex(x, y))
        .collect();
    let mut vertex_bytes = Vec::new();
    for corner in &corners {
        vertex_bytes.extend_from_slice(&corner.position_bytes());
    }
    const PROBE_ATTRIBUTE_BASE: u32 = (3 * POSITION_STRIDE / size_of::<u32>()) as u32;
    for corner in &corners {
        vertex_bytes.extend_from_slice(&corner.attribute_bytes());
    }
    assert_eq!(
        vertex_bytes.len(),
        3 * VERTEX_STRIDE,
        "the packed vertices are not three of the stride crcbl-shaders publishes"
    );

    // Every cluster shares the one three-vertex, one-triangle run; what
    // differs is the bounds each is culled by.
    let cluster = |center: [f32; 3], radius: f32, cone_axis: [f32; 3], cone_cutoff: f32| Meshlet {
        vertex_offset: 0,
        vertex_count: 3,
        triangle_offset: 0,
        triangle_count: 1,
        bounds: ClusterBounds {
            center,
            radius,
            cone_axis,
            cone_cutoff,
        },
    };
    let clusters = [
        // Kept: inside the box below, and a cone that rejects nothing.
        cluster(
            [0.0, 0.0, 0.0],
            1.0,
            ClusterBounds::OMNIDIRECTIONAL_AXIS,
            ClusterBounds::OMNIDIRECTIONAL_CUTOFF,
        ),
        // Ten units along `+x`, so the `-x` half-space rejects its whole
        // sphere.
        cluster(
            [10.0, 0.0, 0.0],
            0.5,
            ClusterBounds::OMNIDIRECTIONAL_AXIS,
            ClusterBounds::OMNIDIRECTIONAL_CUTOFF,
        ),
        // Inside the box and facing straight away from `EYE`: with a cutoff
        // of `0.9` the test's right-hand side is `0.436 * 5 + 0.1`, which
        // `dot(axis, to_center) = 5` clears.
        cluster([0.0, 0.0, 0.0], 0.1, [0.0, 0.0, -1.0], 0.9),
        // Both of these would survive the cull; the descent is what drops
        // them, which is why their bounds are cluster 0's.
        cluster(
            [0.0, 0.0, 0.0],
            1.0,
            ClusterBounds::OMNIDIRECTIONAL_AXIS,
            ClusterBounds::OMNIDIRECTIONAL_CUTOFF,
        ),
        cluster(
            [0.0, 0.0, 0.0],
            1.0,
            ClusterBounds::OMNIDIRECTIONAL_AXIS,
            ClusterBounds::OMNIDIRECTIONAL_CUTOFF,
        ),
    ];
    assert_eq!(
        clusters.len(),
        PROBE_CLUSTERS as usize,
        "the dispatch extent and the cluster array must be the same number"
    );

    // The descent's half: two flags and two group indices per cluster.
    let select = |flags: u32, producer_group: u32, container_group: u32| ClusterSelect {
        flags,
        vertex_base: 0,
        producer_group,
        container_group,
    };
    let selects = [
        select(0, 0, 0),
        select(0, 0, 0),
        select(0, 0, 0),
        select(ClusterSelect::HAS_PRODUCER, 1, 0),
        select(ClusterSelect::HAS_CONTAINER, 0, 2),
    ];
    // Group 1 expanded, so cluster 3's producer is expanded and it is not in
    // the cut; group 2 did not, so cluster 4's container never gave it up.
    let group_state: [u32; PROBE_DAG_GROUPS as usize] = [0, 1, 0];

    // The frustum: an axis-aligned box two units either side of the origin,
    // as six unnormalized half-spaces `dot(xyz, p) + w >= 0`.
    let cull_params = crcbl_shaders::cull::Params {
        planes: [
            [1.0, 0.0, 0.0, 2.0],
            [-1.0, 0.0, 0.0, 2.0],
            [0.0, 1.0, 0.0, 2.0],
            [0.0, -1.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 2.0],
            [0.0, 0.0, -1.0, 2.0],
        ],
        instance_count: 1,
        capacity: 1,
        hidden_view: 0,
        ..crcbl_shaders::cull::Params::default()
    };

    let draw_constants = crcbl_shaders::meshlet::ClusterDrawConstants {
        start_at: 0,
        cluster_base: 0,
        cluster_count: PROBE_CLUSTERS,
        bucket: 0,
        group_stride: PROBE_DAG_GROUPS,
        level_groups_at: 0,
        // The task stage's flat search reads the bucket's cluster base and
        // count out of `tables`, on every target: the two words behind the
        // group records below.
        cluster_base_at: PROBE_TABLE_GROUP_WORDS,
        cluster_count_at: PROBE_TABLE_GROUP_WORDS + 1,
        // One bucket's chunk starts behind the run's one word: it starts
        // at chunk zero and the region ends one chunk later.
        chunk_starts_at: 1,
        chunk_starts_end: 2,
    };

    // --- the resources ---

    // A read-only binding is an SRV or a CBV, and D3D12 admits both on the
    // upload heap — so everything the stages only read is written straight
    // through `write_buffer`, exactly as `MeshProbe` writes its geometry.
    let uploaded = |label: &'static str, usage: BufferUsage, bytes: &[u8]| -> BufferHandle {
        let handle = device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: bytes.len() as u64,
                usage,
                memory: MemoryLocation::HostUpload,
            })
            .unwrap_or_else(|error| panic!("stage=create_buffer({label}): {error:?}"));
        device
            .write_buffer(handle, 0, bytes)
            .unwrap_or_else(|error| panic!("stage=write_buffer({label}): {error:?}"));
        handle
    };
    let read_storage = |label: &'static str, bytes: &[u8]| -> BufferHandle {
        uploaded(label, BufferUsage::STORAGE, bytes)
    };
    let uniform = |label: &'static str, bytes: &[u8]| -> BufferHandle {
        uploaded(label, BufferUsage::UNIFORM, bytes)
    };

    let frame_buffer = uniform("mesh_cluster frame", &frame.to_bytes());
    let vertices = read_storage("mesh_cluster vertices", &vertex_bytes);
    let instances = read_storage(
        "mesh_cluster instances",
        &GpuInstance {
            transform: IDENTITY,
            previous_transform: IDENTITY,
            mesh: 0,
            material: 0,
            sector: 0,
            flags: GpuInstance::LIVE,
            base_vertex: 0,
            previous_base_vertex: 0,
            bounds_min: [0.0; 3],
            bounds_max: [0.0; 3],
        }
        .to_bytes(),
    );
    let draw_buffer = uniform("mesh_cluster draw constants", &draw_constants.to_bytes());
    let meshes = read_storage(
        "mesh_cluster meshes",
        &GpuMesh {
            base_vertex: 0,
            base_index: 0,
            index_count: 3,
            bounds_min: [-1.0; 3],
            bounds_max: [1.0; 3],
            // Read by this probe's mesh stage and unobservable: its page is
            // one white texel and it has no fragment stage.
            uv_range: crcbl_shaders::vertex::UvRange::default(),
            // Unobservable for the same reason, and the honest value
            // regardless: this probe's vertices carry no authored tangent.
            flags: 0,
        }
        .to_bytes(),
    );
    // One word read twice: as the run's start, which `start_at` above names,
    // and then as the run's only entry — instance 0 either way. Then the
    // bucket's chunk starts, which the flat task stage searches: chunk zero,
    // and the region's end one chunk on, since five clusters of one instance
    // are one chunk.
    let visible_instances = read_storage("mesh_cluster visible instances", &pack_words(&[0, 0, 1]));
    let materials = read_storage("mesh_cluster materials", &GpuMaterial::UNTINTED.to_bytes());
    let cluster_bytes: Vec<u8> = clusters
        .iter()
        .flat_map(|cluster| cluster.to_bytes())
        .collect();
    let cluster_buffer = read_storage("mesh_cluster clusters", &cluster_bytes);
    let cluster_vertices = read_storage("mesh_cluster cluster vertices", &pack_words(&[0, 1, 2]));
    let cluster_corners = read_storage(
        "mesh_cluster cluster corners",
        &pack_words(&corner_words(&[0, 1, 2])),
    );
    let draw_args = read_storage(
        "mesh_cluster draw args",
        &DrawIndexedArgs {
            index_count: 3,
            instance_count: 1,
            first_index: 0,
            vertex_offset: 0,
            first_instance: 0,
        }
        .to_bytes(),
    );
    let cull_buffer = uniform("mesh_cluster cull params", &cull_params.to_bytes());
    let select_bytes: Vec<u8> = selects
        .iter()
        .flat_map(|record| record.to_bytes())
        .collect();
    assert_eq!(
        select_bytes.len(),
        PROBE_CLUSTERS as usize * CLUSTER_SELECT_STRIDE,
        "one selection record per cluster"
    );
    let cluster_select = read_storage("mesh_cluster cluster select", &select_bytes);
    let group_state_buffer = read_storage("mesh_cluster group state", &pack_words(&group_state));
    // Declared by the shader and read by neither stage — see that file's own
    // comments on why it declares the fragment stage's tables at all. They
    // are still bound, because a descriptor table with a hole in it is a
    // descriptor read out of an empty slot.
    let lights = read_storage("mesh_cluster lights", &[0u8; LIGHT_STRIDE]);
    let cluster_lights = read_storage("mesh_cluster froxel grid", &pack_words(&[0, 0, 0, 0]));
    let probes = read_storage("mesh_cluster probes", &[0u8; PROBE_STRIDE]);
    // The group records, read by nothing this probe draws, then the
    // bucket's cluster base and count, which the task stage reads.
    let mut table_words = vec![0u32; PROBE_TABLE_GROUP_WORDS as usize];
    table_words.extend([0, PROBE_CLUSTERS]);
    let tables = read_storage("mesh_cluster tables", &pack_words(&table_words));

    // The two written bindings. `DeviceLocal` because D3D12 admits an
    // unordered access view on no other heap — `crate::buffer`'s
    // `check_unordered_access` refuses the rest by name — so both are primed
    // by a copy and read back by another.
    let stats_bytes = u64::from(STATS_WORDS) * size_of::<u32>() as u64;
    let selection_bytes = u64::from(PROBE_CLUSTERS) * size_of::<u32>() as u64;
    let mut primer = Vec::new();
    for word in 0..STATS_WORDS {
        // The three cluster words start at zero because an atomic add
        // accumulates; the two this shader does not own start at the
        // sentinel, so "untouched" is distinguishable from "written zero".
        let counted = word == CLUSTER_SURVIVOR_WORD
            || word == CLUSTER_FRUSTUM_REJECT_WORD
            || word == CLUSTER_CONE_REJECT_WORD;
        primer.extend((if counted { 0 } else { PROBE_SENTINEL }).to_le_bytes());
    }
    primer.extend(
        core::iter::repeat_n(PROBE_SENTINEL, PROBE_CLUSTERS as usize).flat_map(u32::to_le_bytes),
    );
    let staged = uploaded("mesh_cluster primer", BufferUsage::TRANSFER_SRC, &primer);
    let written = |label: &'static str, size| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::DeviceLocal,
            })
            .unwrap_or_else(|error| panic!("stage=create_buffer({label}): {error:?}"))
    };
    let cull_stats = written("mesh_cluster cull stats", stats_bytes);
    let cluster_selection = written("mesh_cluster cluster selection", selection_bytes);
    let stats_staging = readback_buffer(&device, stats_bytes as usize);
    let selection_staging = readback_buffer(&device, selection_bytes as usize);

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    cull_stats,
                    ResourceState::Undefined,
                    ResourceState::TransferDst,
                ),
                buffer_barrier(
                    cluster_selection,
                    ResourceState::Undefined,
                    ResourceState::TransferDst,
                ),
            ],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged,
            src_offset: 0,
            dst: cull_stats,
            dst_offset: 0,
            size: stats_bytes,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged,
            src_offset: stats_bytes,
            dst: cluster_selection,
            dst_offset: 0,
            size: selection_bytes,
        });
        // `ShaderReadWrite`, not `ShaderWrite`: a barrier names the access
        // the *descriptor* permits rather than the one the source performs,
        // and an unordered-access view is both.
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    cull_stats,
                    ResourceState::TransferDst,
                    ResourceState::ShaderReadWrite,
                ),
                buffer_barrier(
                    cluster_selection,
                    ResourceState::TransferDst,
                    ResourceState::ShaderReadWrite,
                ),
            ],
            ..Barriers::default()
        });
    });

    // The base-colour page and its sampler: declared by the shader, sampled
    // by neither stage, and bound for the reason the buffers above are.
    let page = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::SAMPLED,
            Extent3d::d2(4, 4),
        ))
        .expect("a base-colour page");
    let page_view = device
        .create_image_view(&ImageViewDesc {
            label: Some("mesh_cluster base colour page"),
            image: page,
            // `D2Array`, which is what the layout entry claims and what
            // `Texture2DArray<float4>` in the source is.
            view_type: ImageViewType::D2Array,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange::all(Format::Rgba8Unorm),
        })
        .expect("an array view of the page");
    let sampler = device
        .create_sampler(&SamplerDesc {
            label: Some("mesh_cluster base colour sampler"),
            ..SamplerDesc::default()
        })
        .expect("a sampler");

    // --- the layout ---

    // Transcribed from `crcbl_render::ForwardRenderer::mesh_layout` — see
    // the doc comment on which rows are absent and why. `ShaderStages::ALL`
    // rather than `MESH | TASK` for [`MeshProbe`]'s reason: a device that
    // was not granted `Features::MESH_SHADER` refuses a layout naming those
    // bits, and `ALL` is `D3D12_SHADER_VISIBILITY_ALL`, which reaches both
    // stages on any device.
    // Each storage binding carries its element's stride, which this backend
    // now holds to the containers: `mesh_cluster.slang`'s declarations for
    // the geometry stages and `mesh.slang`'s for the fragment rows.
    let read_only = |stride: usize| BindingKind::StorageBuffer {
        read_only: true,
        dynamic: false,
        stride: stride as u32,
    };
    let writable = |stride: usize| BindingKind::StorageBuffer {
        read_only: false,
        dynamic: false,
        stride: stride as u32,
    };
    let word = size_of::<u32>();
    let entry = |binding: u32, kind: BindingKind| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::ALL,
        kind,
        count: 1,
        flags: BindingFlags::empty(),
    };
    let layout_entries = vec![
        entry(0, BindingKind::UniformBuffer { dynamic: false }),
        entry(1, read_only(word)),
        entry(2, read_only(crcbl_shaders::mesh::INSTANCE_STRIDE)),
        // **Dynamic, and that is the renderer's mechanism**: one block per
        // bucket reached through an offset. It becomes a root descriptor
        // here rather than a table entry, and still takes the register its
        // binding number names: `b3`, where `mesh_cluster.slang` declares
        // `draw`.
        entry(3, BindingKind::UniformBuffer { dynamic: true }),
        entry(4, read_only(crcbl_shaders::mesh::MESH_ENTRY_STRIDE)),
        entry(5, read_only(word)),
        entry(6, read_only(crcbl_shaders::mesh::MATERIAL_STRIDE)),
        BindGroupLayoutEntry {
            binding: 7,
            visibility: ShaderStages::ALL,
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2Array,
                sample_type: crcbl_hal::SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: 8,
            visibility: ShaderStages::ALL,
            kind: BindingKind::Sampler { comparison: false },
            count: 1,
            flags: BindingFlags::empty(),
        },
        entry(20, read_only(crcbl_shaders::light::LIGHT_STRIDE)),
        entry(21, read_only(word)),
        entry(23, read_only(crcbl_shaders::probe::PROBE_STRIDE)),
        entry(24, read_only(word)),
        entry(32, read_only(crcbl_shaders::meshlet::MESHLET_STRIDE)),
        entry(33, read_only(word)),
        entry(34, read_only(word)),
        entry(
            35,
            read_only(crcbl_hal::indirect::DRAW_INDEXED_ARGS_BYTES as usize),
        ),
        entry(36, BindingKind::UniformBuffer { dynamic: false }),
        entry(37, writable(word)),
        entry(
            38,
            read_only(crcbl_shaders::cluster_select::CLUSTER_SELECT_STRIDE),
        ),
        entry(39, writable(word)),
        entry(40, read_only(word)),
    ];
    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("mesh_cluster"),
            entries: &layout_entries,
        })
        .expect("the cluster layout's twenty-two bindings");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("mesh_cluster"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("a root signature with one table, one sampler table and one root descriptor");

    let buffers = [
        (0u32, frame_buffer),
        (1, vertices),
        (2, instances),
        (3, draw_buffer),
        (4, meshes),
        (5, visible_instances),
        (6, materials),
        (20, lights),
        (21, cluster_lights),
        (23, probes),
        (24, tables),
        (32, cluster_buffer),
        (33, cluster_vertices),
        (34, cluster_corners),
        (35, draw_args),
        (36, cull_buffer),
        (37, cull_stats),
        (38, cluster_select),
        (39, cluster_selection),
        (40, group_state_buffer),
    ];
    let mut bound: Vec<BindGroupEntry> = buffers
        .iter()
        .map(|(binding, buffer)| BindGroupEntry {
            binding: *binding,
            array_index: 0,
            resource: BindingResource::whole_buffer(*buffer),
        })
        .collect();
    bound.push(BindGroupEntry {
        binding: 7,
        array_index: 0,
        resource: BindingResource::ImageView(page_view),
    });
    bound.push(BindGroupEntry {
        binding: 8,
        array_index: 0,
        resource: BindingResource::Sampler(sampler),
    });
    assert_eq!(
        bound.len(),
        layout_entries.len(),
        "every binding of the layout must be filled; a hole is a descriptor read out of an \
         empty slot"
    );
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("mesh_cluster"),
            layout: set_layout,
            entries: &bound,
            variable_count: None,
        })
        .expect("a bind group over the cluster set");

    // --- the pipeline ---

    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("mesh_cluster.slang"),
            dxil: &crcbl_shaders::MESH_CLUSTER.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));
    let pipeline = device
        .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
            label: Some("mesh_cluster depth"),
            layout: pipeline_layout,
            task: Some(ShaderEntry {
                module,
                entry_point: "taskMain",
            }),
            // `mesh_cluster.slang`'s own numbers. D3D12 reads them out of
            // the DXIL and ignores these; they are here because Metal
            // cannot.
            task_workgroup_size: [crcbl_shaders::meshlet::TASK_LANES, 1, 1],
            mesh: ShaderEntry {
                module,
                entry_point: "amplifiedMeshMain",
            },
            mesh_workgroup_size: [crcbl_shaders::meshlet::MAX_CLUSTER_VERTICES as u32, 1, 1],
            fragment: None,
            primitive: PrimitiveState::default(),
            depth_stencil: Some(crcbl_hal::DepthStencilState::default()),
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
        .unwrap_or_else(|error| panic!("stage=create_mesh_pipeline: {error:?}"));

    // The attachment, its readback, its pass and both of its barriers, from
    // the same [`DepthProbe`] the toy shader's depth-only probe uses — so
    // the two differ in their stages and their bindings and in nothing else.
    let depth = DepthProbe::new(&device);

    let extents: Vec<u8> = pack_words(&[PROBE_CLUSTERS, 1, 1]);
    let args = indirect_buffer(&device, "mesh_cluster dispatch extents", &extents);

    let pass = depth.pass("mesh_cluster depth");

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[
                depth.acquire(),
                ImageBarrier::new(
                    page,
                    ImageSubresourceRange::all(Format::Rgba8Unorm),
                    ResourceState::Undefined,
                    ResourceState::ShaderRead,
                ),
            ],
            ..Barriers::default()
        });
        encoder.begin_render_pass(&pass);
        // Pipeline before group: setting a root signature resets every root
        // argument, so the reverse order would bind a table the next call
        // discards.
        encoder.bind_graphics_pipeline(pipeline);
        // One dynamic offset, for binding 3: this frame draws the bucket at
        // the start of the block.
        encoder.bind_group(0, group, &[0], pipeline_layout);
        encoder.draw_mesh_tasks_indirect(&DrawIndirect {
            args,
            offset: 0,
            draw_count: 1,
            stride: 0,
        });
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    cull_stats,
                    ResourceState::ShaderReadWrite,
                    ResourceState::TransferSrc,
                ),
                buffer_barrier(
                    cluster_selection,
                    ResourceState::ShaderReadWrite,
                    ResourceState::TransferSrc,
                ),
            ],
            images: &[depth.release()],
            ..Barriers::default()
        });
        depth.resolve(encoder);
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: cull_stats,
            src_offset: 0,
            dst: stats_staging,
            dst_offset: 0,
            size: stats_bytes,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: cluster_selection,
            src_offset: 0,
            dst: selection_staging,
            dst_offset: 0,
            size: selection_bytes,
        });
    });

    // Between the submit and the `Map`, because `DXGI_ERROR_DEVICE_REMOVED`
    // is reported at the *next* call — see [`MeshProbe::frame`], which does
    // the same for the same reason.
    still_alive(&device, "mesh_cluster depth");

    // The two written bindings, read back as words. The depth attachment
    // comes back through [`DepthProbe::read`] instead.
    let words = |buffer, bytes: u64| -> Vec<u32> {
        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("mesh_cluster readback"),
                buffer,
                offset: 0,
                size: bytes,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let out = drain(&device, request, bytes as usize);
        device.destroy_readback(request);
        out.as_chunks::<{ size_of::<u32>() }>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    };

    // --- what the frame must have produced ---

    // The same three texels the toy shader's depth-only probe asserts, at
    // the same depth the vertices above carry.
    assert_depth_triangle(
        &depth.read(&device),
        PROBE_DEPTH,
        "the one cluster the descent selected and the cull kept",
    );

    let stats = words(stats_staging, stats_bytes);
    assert_eq!(
        stats.len(),
        STATS_WORDS as usize,
        "the readback is not the whole statistics buffer"
    );
    let mut expected_stats = vec![PROBE_SENTINEL; STATS_WORDS as usize];
    expected_stats[CLUSTER_SURVIVOR_WORD as usize] = 1;
    expected_stats[CLUSTER_FRUSTUM_REJECT_WORD as usize] = 1;
    expected_stats[CLUSTER_CONE_REJECT_WORD as usize] = 1;
    assert_eq!(
        stats, expected_stats,
        "the amplification stage's three counters are not one survivor, one frustum rejection \
         and one cone rejection, with the two words it does not own untouched"
    );
    // Stated separately because it is the arithmetic `mesh_cluster.slang`'s
    // own comment makes: the three words sum to the size of the **cut**, not
    // to the clusters dispatched, because a cluster the descent did not
    // select was never put to either test.
    assert_eq!(
        stats[CLUSTER_SURVIVOR_WORD as usize]
            + stats[CLUSTER_FRUSTUM_REJECT_WORD as usize]
            + stats[CLUSTER_CONE_REJECT_WORD as usize],
        3,
        "the tested clusters must sum to the cut and not to the {PROBE_CLUSTERS} dispatched"
    );

    assert_eq!(
        words(selection_staging, selection_bytes),
        vec![1, 1, 1, 0, 0],
        "the cut the descent recorded is not the one two flags and three group words say"
    );

    // --- teardown ---

    device.destroy_buffer(args);
    depth.destroy(&device);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_shader_module(module);
    device.destroy_bind_group(group);
    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(set_layout);
    device.destroy_sampler(sampler);
    device.destroy_image_view(page_view);
    device.destroy_image(page);
    device.destroy_buffer(selection_staging);
    device.destroy_buffer(stats_staging);
    device.destroy_buffer(staged);
    // `cull_stats` and `cluster_selection` are in this list too, which is
    // why neither is released above.
    for (_, buffer) in buffers {
        device.destroy_buffer(buffer);
    }
}

/// `words` as the little-endian bytes a `StructuredBuffer<uint>` holds.
fn pack_words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Amplification groups [`many_indirect_amplification_groups_do_not_remove_the_device`]
/// and [`a_zero_group_dispatch_mesh_does_not_remove_the_device`] each ask one
/// `ExecuteIndirect` for.
///
/// Well inside D3D12's `DispatchMesh` bound — each of X, Y and Z is capped
/// at 65535 and their product at 2^22 — so this is a size a conforming
/// device must serve, not a limit being probed. It is chosen to be far more
/// than the one group the siblings dispatch and comparable to the cluster
/// counts `crcbl-render` reaches on a real scene.
const MANY_GROUPS: u32 = 1024;

/// The index pool every indexed draw below reads, and the decoy in front of
/// it.
///
/// Six `u32`s: three zeros, then the triangle's own `0, 1, 2`. Every draw
/// reads indices `3..6`, so a backend that ignored the index buffer, dropped
/// the first index, or read from the start of the buffer draws vertex zero
/// three times — a degenerate triangle that rasterises nothing and leaves
/// the clear behind, which [`assert_triangle_drawn`] fails on.
const INDICES: [u32; 6] = [0, 0, 0, 0, 1, 2];

/// The first index every draw below starts at, which is the decoy's length.
const FIRST_INDEX: u32 = 3;

/// Everything an indexed draw of `crcbl_shaders::triangle` needs, built
/// once and drawn through several times.
///
/// The same geometry, pipeline and bind group
/// `a_pulled_triangle_is_drawn_by_d3d12_and_read_back_texel_by_texel` builds, plus an
/// index buffer — so what the tests below vary is the *draw call* and
/// nothing else, which is the only way the picture can be evidence about
/// which call produced it.
struct IndexedTriangle {
    target: ImageHandle,
    view: ImageViewHandle,
    readback: BufferHandle,
    vertices: BufferHandle,
    indices: BufferHandle,
    set_layout: BindGroupLayoutHandle,
    pipeline_layout: PipelineLayoutHandle,
    group: BindGroupHandle,
    module: ShaderModuleHandle,
    pipeline: GraphicsPipelineHandle,
    /// The state [`Self::run`] last left [`Self::target`] in, so the barrier
    /// that opens the next run declares where the image really is.
    ///
    /// **A barrier is a claim about the state its image is already in, and
    /// D3D12 validates the claim.** Every run ends with the copy, so the
    /// second and later ones start from [`ResourceState::TransferSrc`] —
    /// declaring [`ResourceState::Undefined`] again would say `COMMON` of an
    /// image sitting in `COPY_SOURCE`, which is
    /// `ID3D12CommandQueue::ExecuteCommandLists`' "before state … does not
    /// match with the state specified in preceding ResourceBarrier".
    left_in: core::cell::Cell<ResourceState>,
}

impl IndexedTriangle {
    fn new(device: &Dx12Device) -> Self {
        use crcbl_shaders::{TRIANGLE, triangle};

        let target = device
            .create_image(&image(
                Format::Rgba8Unorm,
                ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                SQUARE,
            ))
            .expect("a colour target");
        let view = device
            .create_image_view(&whole(target, Format::Rgba8Unorm))
            .expect("a render target view");
        let readback = readback_buffer(device, SQUARE_BYTES);

        // Both on the upload heap, which D3D12 leaves in `GENERIC_READ` for
        // the resource's whole life — a state that already admits a shader
        // read *and* an index-buffer read, so neither needs a copy or a
        // barrier. The indirect arguments below are a different story and
        // get both.
        let geometry = triangle::vertex_bytes();
        let vertices = device
            .create_buffer(&BufferDesc {
                label: Some("triangle vertices"),
                size: geometry.len() as u64,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a vertex storage buffer");
        device
            .write_buffer(vertices, 0, &geometry)
            .expect("an upload-heap buffer is host-visible");

        let index_bytes: Vec<u8> = INDICES.iter().flat_map(|i| i.to_le_bytes()).collect();
        let indices = device
            .create_buffer(&BufferDesc {
                label: Some("triangle indices"),
                size: index_bytes.len() as u64,
                usage: BufferUsage::INDEX,
                memory: MemoryLocation::HostUpload,
            })
            .expect("an index buffer");
        device
            .write_buffer(indices, 0, &index_bytes)
            .expect("an upload-heap buffer is host-visible");

        let set_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("triangle geometry"),
                entries: &[BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX,
                    kind: BindingKind::StorageBuffer {
                        read_only: true,
                        dynamic: false,
                        stride: crcbl_shaders::triangle::VERTEX_STRIDE as u32,
                    },
                    count: 1,
                    flags: BindingFlags::empty(),
                }],
            })
            .expect("one read-only storage buffer");
        let pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("triangle"),
                bind_group_layouts: &[set_layout],
                push_constants: None,
            })
            .expect("a root signature with one descriptor table");
        let group = device
            .create_bind_group(&BindGroupDesc {
                label: Some("triangle geometry"),
                layout: set_layout,
                entries: &[BindGroupEntry {
                    binding: 0,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(vertices),
                }],
                variable_count: None,
            })
            .expect("a bind group over the vertex buffer");
        let module = device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("triangle.slang"),
                dxil: &TRIANGLE.dxil_containers(),
                ..ShaderModuleDesc::default()
            })
            .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));
        let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
        let pipeline = device
            .create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some("triangle"),
                layout: pipeline_layout,
                vertex: ShaderEntry {
                    module,
                    entry_point: "vertexMain",
                },
                fragment: Some(ShaderEntry {
                    module,
                    entry_point: "fragmentMain",
                }),
                primitive: PrimitiveState::default(),
                depth_stencil: None,
                multisample: MultisampleState::default(),
                color_targets: &targets,
            })
            .unwrap_or_else(|error| panic!("stage=create_graphics_pipeline: {error:?}"));

        Self {
            target,
            view,
            readback,
            vertices,
            indices,
            set_layout,
            pipeline_layout,
            group,
            module,
            pipeline,
            left_in: core::cell::Cell::new(ResourceState::Undefined),
        }
    }

    /// Clears the target, records `record` inside the pass with the
    /// pipeline, group and index buffer already bound, and reads the frame
    /// back.
    ///
    /// The readback is re-poisoned first, so a run that copied nothing is a
    /// frame of [`POISON`] rather than the previous run's picture — which is
    /// what stops one green draw making every later assertion vacuous.
    ///
    /// The opening barrier comes from [`Self::left_in`] rather than from
    /// [`ResourceState::Undefined`] every time, which is what makes a second
    /// run's transition true; see that field.
    fn run(&self, device: &Dx12Device, record: impl FnOnce(&mut dyn CommandEncoder)) -> Vec<u8> {
        prime(device, self.readback, &vec![POISON; SQUARE_BYTES]);
        let pass = clear_pass(
            self.view,
            CLEAR,
            LoadOp::Clear,
            Rect2d::from_size(SQUARE.width, SQUARE.height),
        );
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &[ImageBarrier::new(
                    self.target,
                    ImageSubresourceRange::all(Format::Rgba8Unorm),
                    self.left_in.get(),
                    ResourceState::ColorAttachment,
                )],
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass.desc());
            // Pipeline before group: setting a root signature resets every
            // root argument, so the reverse order would bind a table the
            // next call discards.
            encoder.bind_graphics_pipeline(self.pipeline);
            encoder.bind_group(0, self.group, &[], self.pipeline_layout);
            encoder.bind_index_buffer(self.indices, 0, IndexFormat::Uint32);
            record(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &[ImageBarrier::new(
                    self.target,
                    ImageSubresourceRange::all(Format::Rgba8Unorm),
                    ResourceState::ColorAttachment,
                    ResourceState::TransferSrc,
                )],
                ..Barriers::default()
            });
            encoder.copy_image_to_buffer(&BufferImageCopy {
                buffer: self.readback,
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image: self.target,
                image_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::COLOR,
                    mip: 0,
                    base_layer: 0,
                    layer_count: 1,
                },
                image_offset: Offset3d::default(),
                image_extent: SQUARE,
            });
        });
        self.left_in.set(ResourceState::TransferSrc);

        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("crcbl-dx12 indexed triangle readback"),
                buffer: self.readback,
                offset: 0,
                size: SQUARE_BYTES as u64,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let bytes = drain(device, request, SQUARE_BYTES);
        device.destroy_readback(request);
        bytes
    }

    /// [`Self::run`]'s **depth-only** twin, and the raster half of
    /// [`MeshProbe::depth_frame`]: the same geometry, root signature, bind
    /// group, module and index buffer through a pipeline with
    /// `fragment: None` and no colour targets, rasterising into a
    /// [`DepthProbe`].
    ///
    /// Drives
    /// [`a_depth_only_raster_pipeline_draws_the_triangle_into_depth`] and
    /// nothing else, but it is a method here rather than a body in that test
    /// so the *only* difference from the frame [`Self::run`] draws is the
    /// pipeline shape — which is the whole claim the probe makes.
    ///
    /// [`Self::target`] and [`Self::left_in`] are untouched: this frame
    /// writes a depth image the probe owns, so a [`Self::run`] before or
    /// after it still sees the colour target in the state it left it.
    ///
    /// Returns the attachment's texels, one `f32` each, in row order.
    fn depth_run(
        &self,
        device: &Dx12Device,
        label: &'static str,
        record: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<f32> {
        let depth = DepthProbe::new(device);
        let pipeline = device
            .create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(label),
                layout: self.pipeline_layout,
                vertex: ShaderEntry {
                    module: self.module,
                    entry_point: "vertexMain",
                },
                // The whole point of this method. `triangle.slang`'s
                // `fragmentMain` exists and is deliberately not named: what
                // is under test is the pipeline D3D12 builds without one.
                fragment: None,
                primitive: PrimitiveState::default(),
                depth_stencil: Some(crcbl_hal::DepthStencilState::default()),
                multisample: MultisampleState::default(),
                color_targets: &[],
            })
            .unwrap_or_else(|error| panic!("stage=create_graphics_pipeline {label}: {error:?}"));

        let pass = depth.pass(label);
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.acquire()],
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass);
            // Pipeline before group, for the reason [`Self::run`] gives:
            // setting a root signature resets every root argument.
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, self.group, &[], self.pipeline_layout);
            encoder.bind_index_buffer(self.indices, 0, IndexFormat::Uint32);
            record(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.release()],
                ..Barriers::default()
            });
            depth.resolve(encoder);
        });

        // Between the submit and the `Map`, for the reason
        // [`MeshProbe::frame`] gives: `DXGI_ERROR_DEVICE_REMOVED` is
        // reported at the *next* call.
        still_alive(device, label);

        let depths = depth.read(device);
        device.destroy_graphics_pipeline(pipeline);
        depth.destroy(device);
        depths
    }

    fn destroy(self, device: &Dx12Device) {
        device.destroy_graphics_pipeline(self.pipeline);
        device.destroy_shader_module(self.module);
        device.destroy_bind_group(self.group);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.set_layout);
        device.destroy_buffer(self.indices);
        device.destroy_buffer(self.vertices);
        device.destroy_buffer(self.readback);
        device.destroy_image_view(self.view);
        device.destroy_image(self.target);
    }
}

/// One `D3D12_DRAW_INDEXED_ARGUMENTS` as the bytes an argument buffer holds.
///
/// Written through `crcbl_shaders::draw_gen::DrawIndexedArgs` rather than by
/// hand, because that is the struct `draw_gen.slang` writes and the whole
/// claim of the indirect path is that D3D12 reads the *same* five words the
/// GPU wrote for every other backend. A private copy here would be a second
/// layout that agreed by coincidence.
fn indexed_args(index_count: u32, instance_count: u32) -> [u8; ARGS_BYTES] {
    crcbl_shaders::draw_gen::DrawIndexedArgs {
        index_count,
        instance_count,
        first_index: FIRST_INDEX,
        // Both bases zero, which is the rule `mesh.slang`'s header sets and
        // the only value the four shader targets agree on. D3D12 would read
        // either field happily; the shaders would not agree about what it
        // meant.
        vertex_offset: 0,
        first_instance: 0,
    }
    .to_bytes()
}

/// Bytes of one indexed indirect argument structure.
const ARGS_BYTES: usize = crcbl_shaders::draw_gen::DRAW_INDEXED_ARGS_BYTES;

/// Uploads `bytes` into a `DeviceLocal` buffer left in
/// [`ResourceState::IndirectArgument`], which is where `ExecuteIndirect`
/// requires its arguments and its count to be.
///
/// Device-local with a copy and two barriers rather than the upload heap the
/// geometry uses: `GENERIC_READ` would already admit the read, and taking
/// the easy road would leave the state transition every real GPU-driven
/// frame makes — compute writes the arguments, then they are read as
/// arguments — untested on this backend.
fn indirect_buffer(device: &Dx12Device, label: &'static str, bytes: &[u8]) -> BufferHandle {
    let upload = device
        .create_buffer(&BufferDesc {
            label: Some("indirect upload"),
            size: bytes.len() as u64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a staging buffer");
    device.write_buffer(upload, 0, bytes).expect("write");
    let handle = device
        .create_buffer(&BufferDesc {
            label: Some(label),
            size: bytes.len() as u64,
            usage: BufferUsage::INDIRECT | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("an indirect buffer");
    run(device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                handle,
                ResourceState::Undefined,
                ResourceState::TransferDst,
            )],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: upload,
            src_offset: 0,
            dst: handle,
            dst_offset: 0,
            size: bytes.len() as u64,
        });
        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                handle,
                ResourceState::TransferDst,
                ResourceState::IndirectArgument,
            )],
            ..Barriers::default()
        });
    });
    device.destroy_buffer(upload);
    handle
}

/// **`DrawIndexedInstanced` reads the indices it was bound, at the first
/// index it was given.**
///
/// The index buffer carries a **decoy**: three zeros in front of the
/// triangle's own `0, 1, 2`, and the draw reads `3..6`. So three different
/// failures are distinguishable rather than confusable — a backend that
/// never set the view, one that set it at the wrong offset, and one that
/// dropped `StartIndexLocation` all draw vertex zero three times, which
/// rasterises nothing and leaves the clear the second assertion rejects.
///
/// The base vertex and the base instance are **zero**, and that is the
/// engine's rule rather than D3D12's: `crates/crcbl-shaders/shaders/mesh.slang`'s
/// header measured `slangc` lowering `SV_VertexID` and `SV_InstanceID` four
/// different ways, of which D3D12's excludes both bases and WGSL's and MSL's
/// include them, so zero is the only value all four agree on. D3D12 would
/// read a non-zero one; the shader would mean something else by it.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux, so nothing here has ever executed outside a CI runner.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound() {
    let (_instance, device) = open_device();
    let triangle = IndexedTriangle::new(&device);

    let drawn = triangle.run(&device, |encoder| {
        encoder.draw_indexed(FIRST_INDEX..FIRST_INDEX + 3, 0, 0..1);
    });
    assert_triangle_drawn(&drawn, "an indexed draw of indices 3..6");

    // The decoy's own three indices are all vertex zero, so drawing them is
    // a degenerate triangle and nothing rasterises. That is what makes the
    // assertion above about the *range* rather than about the draw.
    let decoy = triangle.run(&device, |encoder| {
        encoder.draw_indexed(0..FIRST_INDEX, 0, 0..1);
    });
    assert_nothing_drawn(&decoy, "an indexed draw of the decoy's three zeros");

    triangle.destroy(&device);
}

/// **The depth-only pipeline shape on an ordinary *vertex* pipeline — which
/// separates the shape from mesh shading.**
///
/// The third of the three probes that take
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// apart, and the one that holds the depth-only shape fixed while changing
/// the pipeline kind. `fragment: None`, an empty `color_targets`, a
/// `D32Float` attachment and the same [`DepthProbe`] copy — over
/// `triangle.slang`'s `vertexMain` and the indexed draw
/// [`a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound`] above
/// already draws to a colour target on this device.
///
/// # What each outcome says
///
/// * **It draws.** A depth-only *raster* pipeline is fine, so the defect is
///   the combination of a mesh pipeline with a depth-only pass rather than
///   either alone — the null pixel shader on a mesh state stream, or the
///   `DSVFormat` subobject `crate::stream` packs for one.
/// * **The device goes away.** The defect has nothing to do with mesh
///   shading at all: any depth-only pipeline this backend builds removes the
///   device, and the bisect moves to
///   [`crate::pipeline`]'s handling of `fragment: None` and an empty
///   `color_targets`.
///
/// # What it asserts
///
/// The same three texels every depth probe here asserts, at the depth
/// [`flat_triangle_depth`] derives from `crcbl_shaders::triangle`'s own
/// vertices. The raster triangle is apex-**up** where the mesh one is
/// apex-down, and both cover the centre with both sampled corners outside
/// them, which is what lets one assertion serve both.
///
/// The centre is what makes a pass mean something: a device that survived
/// the draw and rasterised nothing leaves [`crcbl_hal::depth::CLEAR`] there,
/// and the readback was primed with [`POISON`] before that.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_depth_only_raster_pipeline_draws_the_triangle_into_depth() {
    // The guards that make this test able to fail are in
    // `flat_triangle_depth`, and run before the device does any work.
    let emitted = flat_triangle_depth(
        crcbl_shaders::triangle::VERTICES.map(|vertex| vertex.position),
        "the raster triangle",
    );

    let (_instance, device) = open_device();
    let triangle = IndexedTriangle::new(&device);

    // The same range the colour probe above draws, decoy and all, so the
    // draw call is what does *not* vary between the two frames.
    let depths = triangle.depth_run(&device, "triangle depth", |encoder| {
        encoder.draw_indexed(FIRST_INDEX..FIRST_INDEX + 3, 0, 0..1);
    });

    assert_depth_triangle(&depths, emitted, "a vertex pipeline with no fragment stage");

    triangle.destroy(&device);
}

/// **`ExecuteIndirect` reads a `DRAW_INDEXED` argument structure out of GPU
/// memory, at the offset it was given, as many times as it was told.**
///
/// The argument buffer holds two structures: a first that draws **zero**
/// instances and a second that draws one. So the picture says which
/// structures were read:
///
/// * One command at offset zero — the first structure — draws nothing.
/// * One command at offset [`ARGS_BYTES`] — the second — draws the triangle,
///   which is a backend that honoured `ArgumentBufferOffset`.
/// * Two commands from offset zero draw the triangle too, and *only* if
///   `MaxCommandCount` and the signature's `ByteStride` both landed: a
///   backend that executed one command, or strode by the wrong number, reads
///   the zero-instance structure and nothing else.
///
/// That last case is the whole of
/// [`Features::MULTI_DRAW_INDIRECT`] on this backend — `ExecuteIndirect`
/// emits `MaxCommandCount` draws natively, where `crcbl-mtl` has to loop.
///
/// # What only CI can settle
///
/// All of it, for the reason
/// [`a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound`] gives.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indexed_indirect_draw_reads_its_arguments_at_the_offset_and_count_it_was_given() {
    let (_instance, device) = open_device();
    assert!(
        device
            .caps()
            .features
            .contains(Features::MULTI_DRAW_INDIRECT),
        "ExecuteIndirect takes a MaxCommandCount on every D3D12 device; adapter caps report \
         {:?}",
        device.caps().features
    );

    let triangle = IndexedTriangle::new(&device);
    let mut bytes = Vec::with_capacity(ARGS_BYTES * 2);
    bytes.extend_from_slice(&indexed_args(3, 0));
    bytes.extend_from_slice(&indexed_args(3, 1));
    let args = indirect_buffer(&device, "indexed draw arguments", &bytes);
    let stride = ARGS_BYTES as u32;

    let first = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect(&DrawIndirect {
            args,
            offset: 0,
            draw_count: 1,
            stride,
        });
    });
    assert_nothing_drawn(&first, "one command reading the zero-instance structure");

    let second = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect(&DrawIndirect {
            args,
            offset: ARGS_BYTES as u64,
            draw_count: 1,
            stride,
        });
    });
    assert_triangle_drawn(&second, "one command at the second structure's offset");

    let both = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect(&DrawIndirect {
            args,
            offset: 0,
            draw_count: 2,
            stride,
        });
    });
    assert_triangle_drawn(&both, "two commands strided over both structures");

    device.destroy_buffer(args);
    triangle.destroy(&device);
}

/// **`ExecuteIndirect` reads its draw count out of GPU memory, and that is
/// the evidence behind [`Features::DRAW_INDIRECT_COUNT`].**
///
/// One argument structure that draws the triangle, and two count buffers:
/// one holding `1` and one holding `0`. Nothing else differs between the two
/// runs, so the picture is a readout of the `u32` the GPU held — a backend
/// that passed no count buffer draws the triangle both times, and one that
/// read the wrong offset draws it neither.
///
/// The flag assertion and the picture are in the same test on purpose: this
/// is the flag that selects
/// [`GeometryPath::IndirectCount`](crcbl_hal::GeometryPath::IndirectCount)
/// for every adapter, so a flag reported over a call that does nothing is
/// the "unsupported arriving as passed" shape the crate docs name, and
/// neither half passes without the other.
///
/// # What only CI can settle
///
/// All of it, for the reason
/// [`a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound`] gives.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indexed_indirect_count_draw_reads_its_count_from_gpu_memory() {
    /// Where the count sits in its buffer. Non-zero, and a `0` sits at zero,
    /// so a backend that ignored `CountBufferOffset` reads a count of no
    /// draws and the assertion below fails on the run that must draw.
    const COUNT_OFFSET: u64 = 4;

    let (_instance, device) = open_device();
    let caps = device.caps();
    assert!(
        caps.features.contains(Features::DRAW_INDIRECT_COUNT),
        "ExecuteIndirect takes a count buffer on every D3D12 device; adapter caps report {:?}",
        caps.features
    );
    // Mesh stages outrank it; without them `DRAW_INDIRECT_COUNT` is what
    // selects the path. The draw below is the indirect-count call either way.
    let expected = if caps.features.contains(Features::MESH_SHADER) {
        crcbl_hal::GeometryPath::MeshShader
    } else {
        crcbl_hal::GeometryPath::IndirectCount
    };
    assert_eq!(caps.geometry_path(), expected, "{:?}", caps.features);
    assert!(
        caps.limits.max_draw_indirect_count > 1,
        "a reported DRAW_INDIRECT_COUNT with a ceiling of one draw is not the feature"
    );

    let triangle = IndexedTriangle::new(&device);
    let args = indirect_buffer(&device, "counted draw arguments", &indexed_args(3, 1));

    // Two `u32`s, `[0, 1]`: the decoy at offset zero and the real count at
    // `COUNT_OFFSET`.
    let counts = |value: u32| {
        let mut bytes = [0u8; 8];
        bytes[COUNT_OFFSET as usize..].copy_from_slice(&value.to_le_bytes());
        bytes
    };
    let draw = |count_buffer| DrawIndirectCount {
        args,
        args_offset: 0,
        count_buffer,
        count_offset: COUNT_OFFSET,
        max_draw_count: 1,
        stride: ARGS_BYTES as u32,
    };

    let one = indirect_buffer(&device, "a count of one", &counts(1));
    let drawn = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect_count(&draw(one));
    });
    assert_triangle_drawn(&drawn, "a GPU-side count of one");

    let zero = indirect_buffer(&device, "a count of zero", &counts(0));
    let blank = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect_count(&draw(zero));
    });
    assert_nothing_drawn(&blank, "a GPU-side count of zero");

    device.destroy_buffer(zero);
    device.destroy_buffer(one);
    device.destroy_buffer(args);
    triangle.destroy(&device);
}

/// Every draw this backend refuses at record time, and one it accepts.
///
/// The refusals are the ones `ExecuteIndirect` and `DrawIndexedInstanced`
/// would not report: D3D12 bounds-checks no argument span, reports no
/// missing index-buffer view, and takes an unaligned offset as a fault
/// rather than an error. Each is asserted by the text it names, so a backend
/// that refused everything for one reason would fail on the wrong message
/// rather than pass.
///
/// The accepted draw at the end is what makes the six above about their own
/// descriptors rather than about an encoder that refuses draws.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn the_draws_d3d12_cannot_express_are_refused_by_name() {
    let (_instance, device) = open_device();
    let triangle = IndexedTriangle::new(&device);
    let args = indirect_buffer(&device, "one structure", &indexed_args(3, 1));
    let stride = ARGS_BYTES as u32;
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    // `(what the error must say, what this is, whether to bind the index
    // buffer, the call)`.
    type Refused = (
        &'static str,
        &'static str,
        bool,
        Box<dyn Fn(&mut dyn CommandEncoder)>,
    );
    let cases: Vec<Refused> = vec![
        (
            "no index buffer bound",
            "an indexed draw with no view set",
            false,
            Box::new(|encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed(0..3, 0, 0..1);
            }),
        ),
        (
            "no index buffer bound",
            "an indexed indirect draw with no view set",
            false,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect(&DrawIndirect {
                    args,
                    offset: 0,
                    draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "runs past a",
            "two structures in a buffer holding one",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect(&DrawIndirect {
                    args,
                    offset: 0,
                    draw_count: 2,
                    stride,
                });
            }),
        ),
        (
            "ArgumentBufferOffset",
            "an unaligned argument offset",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect(&DrawIndirect {
                    args,
                    offset: 2,
                    draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "CountBufferOffset",
            "an unaligned count offset",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect_count(&DrawIndirectCount {
                    args,
                    args_offset: 0,
                    count_buffer: args,
                    count_offset: 2,
                    max_draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "byte count at offset",
            "a count read past the end of its buffer",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect_count(&DrawIndirectCount {
                    args,
                    args_offset: 0,
                    count_buffer: args,
                    count_offset: ARGS_BYTES as u64,
                    max_draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "not a multiple of the",
            "an index buffer bound at an offset the width forbids",
            false,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.bind_index_buffer(triangle.indices, 2, IndexFormat::Uint32);
            }),
        ),
    ];
    assert!(!cases.is_empty(), "nothing to check");

    for (expected, what, bind, record) in &cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.bind_graphics_pipeline(triangle.pipeline);
        if *bind {
            encoder.bind_index_buffer(triangle.indices, 0, IndexFormat::Uint32);
        }
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully, so the encoder reported a lie");
        };
        let HalError::InvalidDescriptor(text) = &error else {
            panic!("{what}: a descriptor D3D12 cannot express is not {error:?}");
        };
        assert!(text.contains(expected), "{what}: {text}");
    }

    // And the draw every refusal above is a variation on still records, so
    // none of them is this encoder refusing draws.
    let mut good = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("a well-formed indexed indirect draw"),
        queue,
    });
    good.bind_graphics_pipeline(triangle.pipeline);
    good.bind_index_buffer(triangle.indices, 0, IndexFormat::Uint32);
    good.draw_indexed_indirect(&DrawIndirect {
        args,
        offset: 0,
        draw_count: 1,
        stride,
    });
    let commands = good.finish().expect("a well-formed indirect draw records");
    device.destroy_command_buffer(commands);

    device.destroy_buffer(args);
    triangle.destroy(&device);
}

/// [`LoadOp::Load`] keeps what is there and [`LoadOp::Clear`] replaces it,
/// in one command buffer so the two answers cannot come from two different
/// images.
///
/// The three readbacks share one buffer at three offsets, each a multiple of
/// [`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`] because a placed footprint's
/// offset must be — which is the rule `plan_copy` enforces and this exercises
/// from the outside.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_load_op_preserves_what_clear_replaces() {
    let (_instance, device) = open_device();
    let (target, view) = color_target(&device);
    let readback = readback_buffer(&device, TARGET_BYTES * 3);
    let whole = Rect2d::from_size(TARGET.width, TARGET.height);
    let first = clear_pass(view, CLEAR, LoadOp::Clear, whole);
    let second = clear_pass(view, OTHER, LoadOp::Load, whole);
    let third = clear_pass(view, OTHER, LoadOp::Clear, whole);
    let range = ImageSubresourceRange::all(Format::Rgba8Unorm);
    let to_source = |encoder: &mut dyn CommandEncoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::ColorAttachment,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
    };
    let to_attachment = |encoder: &mut dyn CommandEncoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::TransferSrc,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
    };

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
        for (index, pass) in [&first, &second, &third].into_iter().enumerate() {
            if index > 0 {
                to_attachment(encoder);
            }
            encoder.begin_render_pass(&pass.desc());
            encoder.end_render_pass();
            to_source(encoder);
            encoder.copy_image_to_buffer(&whole_image_copy(
                readback,
                (index * TARGET_BYTES) as u64,
                target,
            ));
        }
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: (TARGET_BYTES * 3) as u64,
            after: None,
        })
        .expect("a readback of the whole buffer");
    let bytes = drain(&device, request, TARGET_BYTES * 3);
    assert_eq!(
        &bytes[..TARGET_BYTES],
        expected(CLEAR_TEXEL),
        "pass 1 cleared"
    );
    assert_eq!(
        &bytes[TARGET_BYTES..TARGET_BYTES * 2],
        expected(CLEAR_TEXEL),
        "LoadOp::Load overwrote the attachment with its own clear value"
    );
    assert_eq!(
        &bytes[TARGET_BYTES * 2..],
        expected(OTHER_TEXEL),
        "LoadOp::Clear did not replace what LoadOp::Load preserved"
    );

    device.destroy_readback(request);
    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}

/// **A clear honours the render area, which is Vulkan's semantic and not
/// Metal's.**
///
/// `crcbl-mtl` documents the opposite: a Metal `loadAction` clears the whole
/// attachment whatever the pass's area. D3D12's clears take a rectangle
/// list, so this backend passes the area through — and that is a claim worth
/// an assertion rather than a sentence, because a backend that dropped the
/// rectangle would clear everything and pass every other test in this file.
///
/// The falsifying value is the right-hand half: it must still hold the
/// colour the *first* pass wrote.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_clear_covers_the_render_area_and_leaves_the_rest_alone() {
    let (_instance, device) = open_device();
    let (target, view) = color_target(&device);
    let readback = readback_buffer(&device, TARGET_BYTES);
    let half = TARGET.width / 2;
    let whole = clear_pass(
        view,
        OTHER,
        LoadOp::Clear,
        Rect2d::from_size(TARGET.width, TARGET.height),
    );
    // `LoadOp::Clear` over half the attachment. D3D12 has no load op — the
    // clear *is* a `ClearRenderTargetView` with a rectangle list — so this
    // is the call whose rectangle the assertion below is about.
    let left = clear_pass(
        view,
        CLEAR,
        LoadOp::Clear,
        Rect2d::from_size(half, TARGET.height),
    );
    let range = ImageSubresourceRange::all(Format::Rgba8Unorm);

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
        encoder.begin_render_pass(&whole.desc());
        encoder.end_render_pass();
        encoder.begin_render_pass(&left.desc());
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::ColorAttachment,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
        encoder.copy_image_to_buffer(&whole_image_copy(readback, 0, target));
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: TARGET_BYTES as u64,
            after: None,
        })
        .expect("a readback");
    let bytes = drain(&device, request, TARGET_BYTES);
    let row = TARGET.width as usize * 4;
    let split = half as usize * 4;
    for y in 0..TARGET.height as usize {
        let start = y * row;
        assert_eq!(
            &bytes[start..start + 4],
            &CLEAR_TEXEL,
            "row {y}: the second pass did not clear inside its render area"
        );
        assert_eq!(
            &bytes[start + split..start + split + 4],
            &OTHER_TEXEL,
            "row {y}: the second pass cleared outside its render area, so the rectangle was \
             dropped"
        );
    }

    device.destroy_readback(request);
    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}

/// A buffer copy moves the bytes, at both offsets, and nothing else.
///
/// The window is deliberately not the whole buffer: a copy that ignored one
/// of the two offsets would still move the right *number* of bytes, and only
/// the poison either side of the window catches it.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_buffer_to_buffer_copy_moves_the_bytes_at_both_offsets() {
    let (_instance, device) = open_device();
    let source = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-dx12 copy source"),
            size: 64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an upload buffer");
    let payload: Vec<u8> = (0..64u8).collect();
    device
        .write_buffer(source, 0, &payload)
        .expect("an upload buffer is host-visible");
    let readback = readback_buffer(&device, 64);

    run(&device, |encoder| {
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: source,
            src_offset: 8,
            dst: readback,
            dst_offset: 16,
            size: 32,
        });
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a readback");
    let bytes = drain(&device, request, 64);
    let mut want = vec![POISON; 64];
    want[16..48].copy_from_slice(&payload[8..40]);
    assert_eq!(bytes, want, "the copy landed at the wrong offsets");

    device.destroy_readback(request);
    device.destroy_buffer(readback);
    device.destroy_buffer(source);
}

/// **A resource destroyed while its submission is in flight is not freed
/// under the GPU.**
///
/// This is what `crate::retire` exists for, and the two halves it can pin
/// deterministically are here:
///
/// * The copy still delivers the right bytes although `destroy_buffer` ran
///   between `submit` and completion. A backend whose `destroy_buffer`
///   released the last reference would be reading freed driver memory —
///   which is the bug, and which WARP is free to survive by luck, so this
///   half is necessary and not sufficient.
/// * The handle is genuinely dead the moment `destroy_buffer` returns, so
///   the reference that keeps the resource alive is the submission's and not
///   a destroy that quietly deferred.
/// * The retire queue drains to empty once the device is idle, so the
///   references it took are released rather than leaked for the process's
///   life.
///
/// The half that is **not** here is "nothing is released early", which is a
/// race at this level and is pinned instead by `crate::retire`'s own unit
/// tests over a payload that records its release.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_buffer_destroyed_while_its_submission_is_in_flight_survives_it() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let source = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-dx12 doomed source"),
            size: 64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an upload buffer");
    let payload: Vec<u8> = (0..64u8).map(|byte| byte ^ 0x5A).collect();
    device
        .write_buffer(source, 0, &payload)
        .expect("an upload buffer is host-visible");
    let readback = readback_buffer(&device, 64);

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-dx12 doomed copy"),
        queue,
    });
    encoder.copy_buffer_to_buffer(&BufferCopy {
        src: source,
        src_offset: 0,
        dst: readback,
        dst_offset: 0,
        size: 64,
    });
    let command_buffer = encoder.finish().expect("a recorded copy");
    device
        .submit(queue, &SubmitInfo::new(&[command_buffer]))
        .expect("a copy submits");

    // Destroyed with the submission in flight — the whole point. The
    // command buffer goes too: `ExecuteCommandLists` does not retain the
    // list any more than it retains the resources, so this is the release
    // the retire queue is actually the only thing standing between.
    device.destroy_buffer(source);
    device.destroy_command_buffer(command_buffer);
    let error = device
        .write_buffer(source, 0, &[0u8; 4])
        .expect_err("the handle died with the destroy, whatever the resource did");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "buffer"),
        "{error:?}"
    );
    let error = device
        .submit(queue, &SubmitInfo::new(&[command_buffer]))
        .expect_err("the command buffer's handle died too");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "command buffer"),
        "{error:?}"
    );

    device.wait_idle().expect("the copy completes");
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a readback");
    assert_eq!(
        drain(&device, request, 64),
        payload,
        "the copy read a buffer that had already been freed"
    );

    device.wait_idle().expect("nothing is left in flight");
    assert_eq!(
        device.state().retire.pending(),
        0,
        "the retire queue held references past an idle device, so it leaks"
    );

    device.destroy_readback(request);
    device.destroy_buffer(readback);
}

/// The copies D3D12 cannot place are refused by name, before anything is
/// recorded.
///
/// Every case here is a rule the seam has no field for, so a backend that
/// did not check would hand D3D12 a footprint it rejects — and a rejected
/// `CopyTextureRegion` returns `void`, so the failure would arrive as a
/// readback of the wrong bytes rather than as an error.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_copy_d3d12_cannot_place_is_refused_by_name() {
    let (instance, device) = open_device();
    // **The dirty report is the point of this test.** The refusal asserted
    // below is D3D12's own — the seam does not reject this row pitch before
    // the call, which is exactly why the layer has something to say about
    // it. So the teardown assertion stands down here, the way `crcbl-vk`'s
    // gate tests decline to call `Headless::finish`.
    instance.defuse();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    // 63 texels is 252 bytes a row, which is not a multiple of D3D12's
    // 256-byte pitch — the case that makes the whole rule visible.
    let narrow = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
            Extent3d::d2(63, 4),
        ))
        .expect("a 63-texel-wide image");
    let wide = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
            TARGET,
        ))
        .expect("a 64-texel-wide image");
    let readback = readback_buffer(&device, TARGET_BYTES * 2);

    type Case = (&'static str, &'static str, BufferImageCopy);
    let cases: Vec<Case> = vec![
        (
            "an unaligned row pitch",
            "row pitch",
            BufferImageCopy {
                image_extent: Extent3d::d2(63, 4),
                ..whole_image_copy(readback, 0, narrow)
            },
        ),
        (
            "an unaligned buffer offset",
            "multiple of",
            whole_image_copy(readback, 4, wide),
        ),
        (
            "a region past the mip",
            "runs past mip",
            BufferImageCopy {
                image_offset: Offset3d { x: 4, y: 0, z: 0 },
                ..whole_image_copy(readback, 0, wide)
            },
        ),
        (
            "a mip the image does not have",
            "mips",
            BufferImageCopy {
                image_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::COLOR,
                    mip: 3,
                    base_layer: 0,
                    layer_count: 1,
                },
                ..whole_image_copy(readback, 0, wide)
            },
        ),
        (
            "a buffer too small for the region",
            "byte buffer",
            whole_image_copy(readback, (TARGET_BYTES + 512) as u64, wide),
        ),
    ];
    assert!(!cases.is_empty(), "nothing to check");
    for (what, fragment, copy) in cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.copy_image_to_buffer(&copy);
        let error = encoder
            .finish()
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        let HalError::InvalidDescriptor(text) = error else {
            panic!("{what}: expected InvalidDescriptor, got {error:?}");
        };
        assert!(
            text.contains(fragment),
            "{what}: the refusal must name the rule; got {text}"
        );
    }

    // And the aligned copy of the same image really is accepted, so the
    // refusals above are about the layout and not about the image.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.copy_image_to_buffer(&whole_image_copy(readback, 0, wide));
    let accepted = encoder
        .finish()
        .expect("a 256-byte-pitch copy at offset zero is exactly what D3D12 wants");
    device.destroy_command_buffer(accepted);

    device.destroy_buffer(readback);
    device.destroy_image(wide);
    device.destroy_image(narrow);
}

/// **The image-to-image copies D3D12 cannot express are refused by name.**
///
/// The happy path is driven on this same runner by
/// `crates/crcbl/tests/hal_seam_e2e.rs`'s `exercise_image_to_image_copy`,
/// which reads the destination back and compares it texel for texel — so
/// what is left uncovered, and what this covers, is every pair the seam lets
/// a caller write and `CopyTextureRegion` would either reject or perform
/// wrongly. Each is a caller bug rather than a missing slice, so each is
/// [`HalError::InvalidDescriptor`] naming the rule it broke.
///
/// **Nothing here reaches the debug layer**, unlike
/// `a_copy_d3d12_cannot_place_is_refused_by_name`: every refusal below is
/// this crate's, decided before a D3D12 call is made, so the teardown
/// assertion stands.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_image_to_image_copy_d3d12_cannot_express_is_refused_by_name() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let transfer = ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST;
    let source = device
        .create_image(&image(Format::Rgba8Unorm, transfer, TARGET))
        .expect("a transfer-only colour image");
    let destination = device
        .create_image(&image(Format::Rgba8Unorm, transfer, TARGET))
        .expect("a second one");
    let other_format = device
        .create_image(&image(Format::Bgra8Unorm, transfer, TARGET))
        .expect("the same extent in another format");
    let two_deep = Extent3d {
        width: TARGET.width,
        height: TARGET.height,
        depth_or_layers: 2,
    };
    let volume = device
        .create_image(&ImageDesc {
            image_type: ImageType::D3,
            extent: two_deep,
            ..image(Format::Rgba8Unorm, transfer, TARGET)
        })
        .expect("a volume of the same footprint");
    let array = device
        .create_image(&image(Format::Rgba8Unorm, transfer, two_deep))
        .expect("a two-layer array of the same footprint");

    let layers = ImageSubresourceLayers {
        aspect: ImageAspect::COLOR,
        mip: 0,
        base_layer: 0,
        layer_count: 1,
    };
    let whole = ImageCopy {
        src: source,
        src_subresource: layers,
        src_offset: Offset3d::default(),
        dst: destination,
        dst_subresource: layers,
        dst_offset: Offset3d::default(),
        extent: TARGET,
    };

    type Case = (&'static str, &'static str, ImageCopy);
    let cases: Vec<Case> = vec![
        (
            "two different formats",
            "same format",
            ImageCopy {
                dst: other_format,
                ..whole
            },
        ),
        (
            "a volume and a flat image",
            "not the same region",
            ImageCopy {
                dst: volume,
                ..whole
            },
        ),
        (
            "one subresource on both sides",
            "same subresource",
            ImageCopy {
                dst: source,
                ..whole
            },
        ),
        (
            "a mip the destination does not have",
            "mips",
            ImageCopy {
                dst_subresource: ImageSubresourceLayers { mip: 3, ..layers },
                ..whole
            },
        ),
        (
            "a source region past the mip",
            "runs past mip",
            ImageCopy {
                src_offset: Offset3d { x: 4, y: 0, z: 0 },
                ..whole
            },
        ),
        (
            "more layers written than read",
            "array layers",
            ImageCopy {
                dst: array,
                dst_subresource: ImageSubresourceLayers {
                    layer_count: 2,
                    ..layers
                },
                ..whole
            },
        ),
        (
            "a plane a colour format does not have",
            "exactly one plane",
            ImageCopy {
                dst_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::DEPTH,
                    ..layers
                },
                ..whole
            },
        ),
    ];
    assert!(!cases.is_empty(), "nothing to check");
    for (what, fragment, copy) in cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.copy_image_to_image(&copy);
        let error = encoder
            .finish()
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        let HalError::InvalidDescriptor(text) = error else {
            panic!("{what}: expected InvalidDescriptor, got {error:?}");
        };
        assert!(
            text.contains(fragment),
            "{what}: the refusal must name the rule; got {text}"
        );
    }

    // And the well-formed copy of the same two images records, so none of
    // the refusals above is this entry point refusing everything.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.copy_image_to_image(&whole);
    let accepted = encoder
        .finish()
        .expect("two subresources of one format and one sample count is the copy D3D12 takes");
    device.destroy_command_buffer(accepted);

    device.destroy_image(array);
    device.destroy_image(volume);
    device.destroy_image(other_format);
    device.destroy_image(destination);
    device.destroy_image(source);
}

/// An encoder built on another device's queue refuses at `finish`, which is
/// the first call it has to refuse through.
///
/// `create_command_encoder` returns a bare `Box`, so this is the deferred
/// failure path end to end — and the error is `ForeignObject` rather than a
/// missing slice, because the caller crossed two devices.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_encoder_built_on_a_foreign_queue_refuses_at_finish() {
    let (_instance, device) = open_device();
    let (_other_instance, other) = open_device();
    let foreign = other
        .queue(QueueKind::Graphics)
        .expect("the other device has a queue");
    let encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: foreign,
    });
    let error = encoder
        .finish()
        .expect_err("that queue is not this device's");
    assert!(
        matches!(error, HalError::ForeignObject { kind, .. } if kind == "queue"),
        "{error:?}"
    );

    // A hand-made queue handle carries no device tag at all.
    let encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: unissued(),
    });
    let error = encoder.finish().expect_err("nobody issued that queue");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "queue"),
        "{error:?}"
    );
}

/// An encoder that mis-nests or leaves a pass open refuses, rather than
/// handing back a command buffer D3D12 would run half of.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_mis_nested_or_unclosed_pass_refuses_at_finish() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let (target, view) = color_target(&device);
    let pass = clear_pass(
        view,
        CLEAR,
        LoadOp::Clear,
        Rect2d::from_size(TARGET.width, TARGET.height),
    );

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass.desc());
    let error = encoder
        .finish()
        .expect_err("a pass left open is a command buffer nobody can submit");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass.desc());
    encoder.begin_render_pass(&pass.desc());
    encoder.end_render_pass();
    let error = encoder.finish().expect_err("passes do not nest");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // A copy inside a pass is the other side of the same rule.
    let readback = readback_buffer(&device, TARGET_BYTES);
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass.desc());
    encoder.copy_image_to_buffer(&whole_image_copy(readback, 0, target));
    encoder.end_render_pass();
    let error = encoder.finish().expect_err("a copy belongs between passes");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // And a well-formed pass on the same objects still finishes, so none of
    // the three refusals is the encoder simply refusing everything.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass.desc());
    encoder.end_render_pass();
    let buffer = encoder.finish().expect("a closed pass is a command buffer");
    device.destroy_command_buffer(buffer);

    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}

/// Debug labels record as PIX events and a command list full of them still
/// submits and runs, whatever shape the caller's nesting took.
///
/// Every shape `crate::command`'s bookkeeping exists for is here: a labelled
/// render pass and a labelled compute pass inside a caller's label, so each
/// pass must close its own event and not the caller's; an
/// `end_debug_label` with nothing open, which must be dropped; and a label
/// left open at `finish`, which must be closed there.
///
/// **The debug layer does not check event balance** — removing
/// `close_open_labels` from `finish` left this test green under validation —
/// so the bookkeeping is asserted on the encoder's own open-event depth,
/// after every step, on the concrete `Dx12CommandEncoder`. The rest is what
/// only a device can say: that `finish` hands back a command buffer, that it
/// submits and the queue drains, that the clear inside the labelled pass
/// still lands — so the events did not swallow the commands between them —
/// and that the debug layer said nothing, which `open_device`'s teardown
/// asserts.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn debug_labels_record_around_passes_and_unbalanced_ones_do_not_break_the_list() {
    let (_instance, device) = open_device();
    assert!(
        device.caps().supports(Features::DEBUG_MARKERS),
        "the adapter reports DEBUG_MARKERS, so the device must carry it"
    );
    let (target, view) = color_target(&device);
    let readback = readback_buffer(&device, TARGET_BYTES);
    let pass = clear_pass(
        view,
        CLEAR,
        LoadOp::Clear,
        Rect2d::from_size(TARGET.width, TARGET.height),
    );

    let range = ImageSubresourceRange::all(Format::Rgba8Unorm);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    let mut encoder = Dx12CommandEncoder::new(
        Arc::clone(&device.inner),
        &CommandEncoderDesc {
            label: Some("crcbl-dx12 labelled encoder"),
            queue,
        },
    );
    encoder.end_debug_label();
    assert_eq!(
        encoder.label_depth(),
        0,
        "an end with nothing open is dropped"
    );
    encoder.begin_debug_label("crcbl-dx12 frame");
    encoder.insert_debug_marker("crcbl-dx12 before the pass");
    assert_eq!(encoder.label_depth(), 1, "a marker opens nothing");
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            target,
            range,
            ResourceState::Undefined,
            ResourceState::ColorAttachment,
        )],
        ..Barriers::default()
    });
    encoder.begin_render_pass(&pass.desc());
    assert_eq!(
        encoder.label_depth(),
        2,
        "a labelled pass opens its own event"
    );
    encoder.end_render_pass();
    assert_eq!(
        encoder.label_depth(),
        1,
        "the pass closes its own event and leaves the caller's open"
    );
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("crcbl-dx12 empty compute"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    assert_eq!(encoder.label_depth(), 2);
    encoder.end_compute_pass();
    assert_eq!(encoder.label_depth(), 1);
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            target,
            range,
            ResourceState::ColorAttachment,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_image_to_buffer(&whole_image_copy(readback, 0, target));
    encoder.begin_debug_label("crcbl-dx12 left open for finish");
    assert_eq!(encoder.label_depth(), 2);
    encoder.close_open_labels();
    assert_eq!(
        encoder.label_depth(),
        0,
        "finish's closing step leaves no event open"
    );
    // Opened again, so the `finish` below has something left to close.
    encoder.begin_debug_label("crcbl-dx12 left open for finish");

    let buffer = Box::new(encoder)
        .finish()
        .unwrap_or_else(|error| panic!("stage=finish: {error:?}"));
    device
        .submit(queue, &SubmitInfo::new(&[buffer]))
        .unwrap_or_else(|error| panic!("stage=submit: {error:?}"));
    device
        .wait_idle()
        .unwrap_or_else(|error| panic!("stage=wait_idle: {error:?}"));
    device.destroy_command_buffer(buffer);

    let bytes = read_back(&device, readback, TARGET_BYTES);
    assert_eq!(
        bytes,
        expected(CLEAR_TEXEL),
        "the clear inside the labelled pass must still land"
    );

    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}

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

/// A destroyed command buffer stops resolving, so a second submission of it
/// is a stale handle rather than a second execution.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_destroyed_command_buffer_stops_resolving() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    let buffer = encoder.finish().expect("an empty command buffer is legal");
    device
        .submit(queue, &SubmitInfo::new(&[buffer]))
        .expect("an empty command buffer submits");
    device.wait_idle().expect("it completes");

    device.destroy_command_buffer(buffer);
    let error = device
        .submit(queue, &SubmitInfo::new(&[buffer]))
        .expect_err("the handle was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "command buffer"),
        "{error:?}"
    );
}

/// A readback names a range of a `HostReadback` buffer, and every other
/// shape is refused by name.
///
/// The two rejected memory locations are the point: D3D12 will map an
/// upload buffer, so a backend that only checked "is it mappable" would
/// accept one and hand back write-combined memory the CPU reads at a crawl
/// and the GPU never wrote.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_readback_refuses_the_buffers_and_ranges_it_cannot_serve() {
    let (_instance, device) = open_device();
    let readback = readback_buffer(&device, 64);
    let private = device
        .create_buffer(&buffer(64, MemoryLocation::DeviceLocal))
        .expect("a device-local buffer");
    let upload = device
        .create_buffer(&buffer(64, MemoryLocation::HostUpload))
        .expect("an upload buffer");

    let refusals: Vec<(&str, BufferHandle, u64, u64)> = vec![
        ("a device-local buffer", private, 0, 4),
        ("an upload buffer", upload, 0, 4),
        ("a range past the end", readback, 48, 32),
        ("a range that overflows", readback, u64::MAX, 8),
    ];
    assert!(!refusals.is_empty(), "nothing to check");
    for (what, handle, offset, size) in refusals {
        let error = device
            .request_readback(&ReadbackDesc {
                label: None,
                buffer: handle,
                offset,
                size,
                after: None,
            })
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }

    // The readback buffer itself is accepted, so the refusals are about the
    // location and the range rather than about readbacks.
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a HostReadback buffer is what a readback is for");
    // The output length is the contract, not a hint: a short slice would
    // otherwise be filled with a prefix the caller reads as the whole thing.
    let mut wrong = [0u8; 8];
    let error = device
        .poll_readback(request, &mut wrong)
        .expect_err("8 bytes is not 64");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    assert_eq!(
        drain(&device, request, 64),
        vec![POISON; 64],
        "nothing was submitted, so the readback is what the priming left"
    );

    // A destroyed readback stops resolving.
    device.destroy_readback(request);
    let error = device
        .poll_readback(request, &mut [0u8; 64])
        .expect_err("the readback was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "readback"),
        "{error:?}"
    );

    device.destroy_buffer(upload);
    device.destroy_buffer(private);
    device.destroy_buffer(readback);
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

/// A buffer of every memory location creates and destroys, and a destroyed
/// handle fails **as a stale handle** rather than as anything else.
///
/// The variant matters and is the reason this asserts on it: a
/// `DeviceLocal` buffer that is still alive fails `write_buffer` with
/// `InvalidDescriptor`, so "it returned an error" would pass whether or not
/// the handle was ever invalidated.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_buffers_of_every_memory_location_create_and_then_stop_resolving() {
    let (_instance, device) = open_device();
    assert!(!LOCATIONS.is_empty(), "nothing to check");
    for &location in LOCATIONS {
        let handle = device
            .create_buffer(&buffer(4096, location))
            .unwrap_or_else(|error| panic!("{location:?}: {error:?}"));

        device.destroy_buffer(handle);

        let error = device
            .write_buffer(handle, 0, &[0u8; 4])
            .expect_err("the handle was destroyed");
        assert!(
            matches!(error, HalError::InvalidHandle { kind, .. } if kind == "buffer"),
            "{location:?}: expected a stale-handle failure, got {error:?}"
        );
    }
    let error = device
        .create_buffer(&buffer(0, MemoryLocation::HostUpload))
        .expect_err("a zero-byte buffer is not a buffer");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
}

/// A `HostUpload` buffer is on the GPU upload heap exactly where the device
/// has one, judged by asking D3D12 for the heap afresh rather than by the
/// answer the device kept, and is written and read through the mapping on
/// either.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_upload_buffer_is_on_the_gpu_upload_heap_where_the_device_has_one() {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_FEATURE_D3D12_OPTIONS16, D3D12_FEATURE_DATA_D3D12_OPTIONS16,
    };

    let (_instance, device) = open_device();
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
    // SAFETY: `options` is a live local of the payload type D3D12 documents
    // for this feature id, and the size passed is that type's own.
    let asked = unsafe {
        device.inner.raw.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS16,
            core::ptr::from_mut(&mut options).cast(),
            u32::try_from(size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS16>()).expect("small"),
        )
    };
    let supported = asked.is_ok() && options.GPUUploadHeapSupported.as_bool();
    eprintln!("GPUUploadHeapSupported: {supported}");

    let upload = device
        .create_buffer(&buffer(16, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    let resource = device.inner.buffer(upload).expect("the buffer").raw;
    let mut properties = D3D12_HEAP_PROPERTIES::default();
    // SAFETY: `resource` is a live committed resource this device made, and
    // `properties` is a live local the call writes through.
    unsafe { resource.GetHeapProperties(Some(&raw mut properties), None) }
        .expect("a committed resource has heap properties");
    let expected = if supported {
        D3D12_HEAP_TYPE_GPU_UPLOAD
    } else {
        D3D12_HEAP_TYPE_UPLOAD
    };
    assert_eq!(properties.Type, expected, "supported: {supported}");

    device
        .write_buffer(upload, 0, &[0x5A; 16])
        .expect("written through the mapping");
    assert_eq!(read_back(&device, upload, 16), [0x5A; 16]);
    device.destroy_buffer(upload);
}

/// `write_buffer` writes, at the offset it was given, and refuses the
/// location D3D12 cannot map.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn write_buffer_writes_host_visible_memory_and_refuses_what_d3d12_cannot_map() {
    let (_instance, device) = open_device();

    // Two writes, so the result is fully determined whatever D3D12 left in
    // the fresh allocation: fill, then overwrite a window at an offset.
    // Read back through the mapping even though an upload heap is
    // write-combined — reading it is slow rather than wrong, and this is
    // the only buffer `write_buffer` is allowed to have touched.
    let upload = device
        .create_buffer(&buffer(16, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    device
        .write_buffer(upload, 0, &[0xAA; 16])
        .expect("HostUpload is what write_buffer is for");
    device
        .write_buffer(upload, 4, &[0x01, 0x02, 0x03, 0x04])
        .expect("a window at an offset");
    let mut expected = [0xAA_u8; 16];
    expected[4..8].copy_from_slice(&[0x01, 0x02, 0x03, 0x04]);
    assert_eq!(
        read_back(&device, upload, 16),
        expected,
        "write_buffer either wrote nothing or ignored the offset"
    );

    // **Mappable is not the rule; HostUpload is.** A readback heap can be
    // mapped and is still refused, because the seam documents
    // `write_buffer` as an upload path and `HostReadback` is the cached,
    // debug-only ring a copy fills. This backend gated on `is_mappable()`
    // until 2026-09-03, so the same call succeeded here and errored on the
    // reference backend.
    let readback = device
        .create_buffer(&buffer(16, MemoryLocation::HostReadback))
        .expect("a readback buffer");
    let error = device
        .write_buffer(readback, 0, &[0xAA; 16])
        .expect_err("a readback heap is not an upload target");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("HostReadback"), "{text}");

    let private = device
        .create_buffer(&buffer(16, MemoryLocation::DeviceLocal))
        .expect("a device-local buffer");
    let error = device
        .write_buffer(private, 0, &[0u8; 4])
        .expect_err("a default-heap buffer cannot be mapped");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("DeviceLocal"), "{text}");
    assert!(
        text.contains("copy"),
        "the refusal must say what would make it work: {text}"
    );

    // Out of range is the other refusal the seam names, and it is asserted
    // against the *upload* buffer on purpose: the location gate answers
    // first, so the same call on `readback` comes back refused for its heap
    // and proves nothing about the range. Both refusals are
    // `InvalidDescriptor`, which is why the text is read rather than the
    // variant alone — a range check that never ran would otherwise pass
    // here.
    let error = device
        .write_buffer(upload, 13, &[0u8; 4])
        .expect_err("13..17 does not fit in 16 bytes");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(
        text.contains("13..17"),
        "the refusal must name the range that did not fit: {text}"
    );

    for handle in [readback, upload, private] {
        device.destroy_buffer(handle);
    }
}

/// Images, views and samplers all the way through, and the handles stop
/// resolving when they are destroyed.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_images_views_and_samplers_create_and_destroy() {
    let (_instance, device) = open_device();
    let extent = Extent3d::d2(64, 64);
    let handle = device
        .create_image(&ImageDesc {
            mip_levels: extent.full_mip_levels(ImageType::D2),
            ..image(
                Format::Rgba8Unorm,
                ImageUsage::SAMPLED | ImageUsage::COLOR_ATTACHMENT,
                extent,
            )
        })
        .expect("a 2D colour image");

    let view = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect("a whole-image view");

    // One mip of the chain, which is the case the ALL sentinel resolution
    // has to get right.
    let one_mip = device
        .create_image_view(&ImageViewDesc {
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 1,
                mip_count: 1,
                base_layer: 0,
                layer_count: 1,
            },
            ..whole(handle, Format::Rgba8Unorm)
        })
        .expect("a single-mip view");
    assert_ne!(view, one_mip);

    let sampler = device
        .create_sampler(&SamplerDesc {
            label: Some("crcbl-dx12 test sampler"),
            ..SamplerDesc::default()
        })
        .expect("the seam's default sampler");

    device.destroy_image_view(one_mip);
    device.destroy_image_view(view);
    device.destroy_sampler(sampler);
    device.destroy_image(handle);

    let error = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect_err("the image was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "image"),
        "{error:?}"
    );
}

/// **Every descriptor a view took goes back when the view is destroyed.**
///
/// The key is the descriptor *address*, which is what a leak moves and a
/// correct free does not: creating and destroying the same view repeatedly
/// must keep handing back the same slot. Counting views would pass whether
/// or not the heap slots were ever returned, and the heap grows a chunk at a
/// time, so a leak of a handful would not even show up as a failure to
/// allocate.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn destroying_a_view_returns_every_descriptor_it_took() {
    let (_instance, device) = open_device();
    // Sampled *and* rendered to, so the view really owns two descriptors in
    // two different heaps — the case a free that only released one leaves
    // behind.
    let handle = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::SAMPLED | ImageUsage::COLOR_ATTACHMENT,
            Extent3d::d2(16, 16),
        ))
        .expect("a colour image");

    let mut addresses = Vec::new();
    for round in 0..4 {
        let view = device
            .create_image_view(&whole(handle, Format::Rgba8Unorm))
            .unwrap_or_else(|error| panic!("round {round}: {error:?}"));
        {
            let mut state = device.state();
            let local = handle::local::<ViewEntry, _>("view", view, device.inner.owner)
                .expect("this device's own handle");
            let entry = state
                .views
                .get(local)
                .expect("the view is live")
                .descriptors;
            let srv = entry
                .shader_resource
                .expect("a SAMPLED image view owns a shader resource view");
            let rtv = entry
                .render_target
                .expect("a COLOR_ATTACHMENT image view owns a render target view");
            addresses.push((
                state.descriptors.cpu_handle(srv).ptr,
                state.descriptors.cpu_handle(rtv).ptr,
            ));
        }
        device.destroy_image_view(view);
    }
    assert_eq!(addresses.len(), 4, "the loop did not run");
    let first = addresses[0];
    for (round, pair) in addresses.iter().enumerate() {
        assert_eq!(
            *pair, first,
            "round {round} took a different descriptor pair, so the previous round's was \
             never freed"
        );
    }
    device.destroy_image(handle);
}

/// A sampler's descriptor comes back too, by the same test.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn destroying_a_sampler_returns_its_descriptor() {
    let (_instance, device) = open_device();
    let mut addresses = Vec::new();
    for round in 0..4 {
        let sampler = device
            .create_sampler(&SamplerDesc::default())
            .unwrap_or_else(|error| panic!("round {round}: {error:?}"));
        {
            let mut state = device.state();
            let local = handle::local::<SamplerEntry, _>("sampler", sampler, device.inner.owner)
                .expect("this device's own handle");
            let slot = state.samplers.get(local).expect("the sampler is live").slot;
            addresses.push(state.descriptors.cpu_handle(slot).ptr);
        }
        device.destroy_sampler(sampler);
    }
    assert_eq!(addresses.len(), 4, "the loop did not run");
    assert!(
        addresses.iter().all(|&ptr| ptr == addresses[0]),
        "a sampler descriptor was not freed: {addresses:?}"
    );
}

/// A sampled depth image is stored typeless and read through the depth
/// plane's own format, which is what makes a shadow map creatable at all.
///
/// The falsifying value is a backend that stored `D32_FLOAT`: D3D12 refuses
/// a shader resource view on a fully-typed depth resource, and refuses it by
/// writing nothing and returning `void`, so this would pass creation and
/// sample black.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_sampled_depth_image_gets_both_of_its_views() {
    let (_instance, device) = open_device();
    let handle = device
        .create_image(&image(
            Format::D32Float,
            ImageUsage::SAMPLED | ImageUsage::DEPTH_STENCIL_ATTACHMENT,
            Extent3d::d2(32, 32),
        ))
        .expect("a sampled depth image");

    let view = device
        .create_image_view(&whole(handle, Format::D32Float))
        .expect("a depth view of a depth image");
    {
        let state = device.state();
        let local = handle::local::<ViewEntry, _>("view", view, device.inner.owner)
            .expect("this device's own handle");
        let descriptors = state
            .views
            .get(local)
            .expect("the view is live")
            .descriptors;
        assert!(
            descriptors.shader_resource.is_some(),
            "a SAMPLED depth image must get a shader resource view"
        );
        assert!(
            descriptors.depth_stencil.is_some(),
            "a DEPTH_STENCIL_ATTACHMENT image must get a depth stencil view"
        );
        assert!(descriptors.render_target.is_none());
        assert!(descriptors.unordered_access.is_none());
    }
    device.destroy_image_view(view);
    device.destroy_image(handle);
}

/// The image descriptors D3D12 cannot satisfy are refused before anything is
/// created.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn images_d3d12_cannot_create_are_refused_by_name() {
    let (_instance, device) = open_device();
    let base = image(
        Format::Rgba8Unorm,
        ImageUsage::SAMPLED,
        Extent3d::d2(16, 16),
    );

    let refusals: Vec<(&str, ImageDesc<'_>)> = vec![
        (
            "a zero extent",
            ImageDesc {
                extent: Extent3d::d2(0, 16),
                ..base
            },
        ),
        (
            "no usage at all",
            ImageDesc {
                usage: ImageUsage::empty(),
                ..base
            },
        ),
        (
            "a sample count that is not a power of two",
            ImageDesc { samples: 3, ..base },
        ),
        (
            "a multisampled mip chain",
            ImageDesc {
                samples: 4,
                mip_levels: 4,
                ..base
            },
        ),
        (
            "an extent past the device's ceiling",
            ImageDesc {
                extent: Extent3d::d2(device.caps().limits.max_image_2d + 1, 16),
                ..base
            },
        ),
    ];
    assert!(!refusals.is_empty(), "nothing to check");
    for (what, desc) in refusals {
        let error = device
            .create_image(&desc)
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }
}

/// A view format that differs from its image's is refused, with the reason
/// in the message — this backend's one documented divergence from
/// `crcbl-mtl`.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_differing_view_format_is_refused_and_says_why() {
    let (_instance, device) = open_device();
    let handle = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::SAMPLED,
            Extent3d::d2(32, 32),
        ))
        .expect("a linear image");

    let error = device
        .create_image_view(&ImageViewDesc {
            format: Format::Rgba8UnormSrgb,
            ..whole(handle, Format::Rgba8Unorm)
        })
        .expect_err("D3D12 needs a typeless resource to cast between fully typed formats");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("typeless"), "{text}");

    // The same-format view is still fine, so the refusal is about the cast
    // and not about the image.
    let view = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect("a same-format view");
    device.destroy_image_view(view);
    device.destroy_image(handle);
}

/// An image with only transfer usage has no D3D12 view, and says so rather
/// than handing back a view that names nothing.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_transfer_only_image_has_no_view_to_create() {
    let (_instance, device) = open_device();
    let handle = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST,
            Extent3d::d2(16, 16),
        ))
        .expect("a transfer-only image");
    let error = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect_err("there is no descriptor kind for a transfer-only image");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    device.destroy_image(handle);
}

/// A view whose shape does not match its image's is refused, because D3D12
/// would write it and say nothing.
///
/// The two cases are the two silent losses: a 3D view of a 2D image is a
/// descriptor the runtime ignores, and a non-array view starting at a
/// non-zero layer has no field to carry the layer, so it would quietly view
/// layer zero.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_view_whose_shape_disagrees_with_its_image_is_refused() {
    let (_instance, device) = open_device();
    let layered = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::SAMPLED,
            Extent3d {
                width: 32,
                height: 32,
                depth_or_layers: 6,
            },
        ))
        .expect("a six-layer 2D image");

    let wrong_shape = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::D3,
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect_err("a volume view of a layered 2D image is not a D3D12 view");
    assert!(
        matches!(wrong_shape, HalError::InvalidDescriptor(_)),
        "{wrong_shape:?}"
    );

    let dropped_layer = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::D2,
            range: ImageSubresourceRange {
                base_layer: 3,
                layer_count: 1,
                ..ImageSubresourceRange::all(Format::Rgba8Unorm)
            },
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect_err("a D2 view has no first-slice field to carry layer 3");
    let HalError::InvalidDescriptor(text) = dropped_layer else {
        panic!("expected InvalidDescriptor, got {dropped_layer:?}");
    };
    assert!(
        text.contains("D2Array"),
        "the refusal must say the fix: {text}"
    );

    // The array view of the same layer really is accepted, so the two
    // refusals above are about the shape and not about the image.
    let view = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::D2Array,
            range: ImageSubresourceRange {
                base_layer: 3,
                layer_count: 1,
                ..ImageSubresourceRange::all(Format::Rgba8Unorm)
            },
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect("an array view can start where it likes");
    device.destroy_image_view(view);

    // And a cube view of the same six layers, which is the case the seam has
    // a view type for and no image type.
    let cube = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::Cube,
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect("six layers are a cube");
    device.destroy_image_view(cube);
    device.destroy_image(layered);
}

/// Anisotropy is bounded on both sides, and a point filter beside it is
/// refused rather than silently dropped.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_samplers_reject_anisotropy_outside_the_reported_cap() {
    let (_instance, device) = open_device();
    let cap = device.caps().limits.max_sampler_anisotropy;
    assert!(
        cap > 1.0,
        "this backend reports SAMPLER_ANISOTROPY, so the cap must exceed the value that \
         disables it"
    );

    let too_much = device.create_sampler(&SamplerDesc {
        anisotropy: cap + 1.0,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(too_much, Err(HalError::InvalidDescriptor(_))),
        "{too_much:?}"
    );

    let too_little = device.create_sampler(&SamplerDesc {
        anisotropy: 0.5,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(too_little, Err(HalError::InvalidDescriptor(_))),
        "{too_little:?}"
    );

    let point_with_anisotropy = device.create_sampler(&SamplerDesc {
        anisotropy: cap,
        mip_filter: FilterMode::Nearest,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(point_with_anisotropy, Err(HalError::InvalidDescriptor(_))),
        "D3D12 has no point-filtered anisotropic sampler: {point_with_anisotropy:?}"
    );

    // And a comparison sampler at the cap is accepted — the shadow-map
    // shape, with the reversed-Z comparison the seam documents.
    let sampler = device
        .create_sampler(&SamplerDesc {
            label: Some("shadow"),
            anisotropy: cap,
            compare: Some(CompareOp::Greater),
            ..SamplerDesc::default()
        })
        .expect("a comparison sampler at the reported cap");
    device.destroy_sampler(sampler);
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

// --- the compute path ---
//
// The D3D12 half of `crcbl-vk`'s `vk_e2e/compute.rs` and `crcbl-mtl`'s
// dispatch tests: the same shader, the same expectations and the same
// sentinel. `dispatch` returns nothing, so a backend that recorded no
// `Dispatch` at all would submit cleanly and leave a buffer full of
// [`PROBE_SENTINEL`] — only reading the destination back tells the two
// apart, which is why `compute_probe.slang` exists.

/// Workgroups the probe's buffers are sized for.
///
/// Eight, so the indirect dispatch can ask for two and leave six
/// workgroups' worth of untouched sentinel behind it — which is what tells
/// "the argument buffer was read" apart from "everything was dispatched
/// anyway".
const PROBE_GROUPS: u32 = 8;

/// Elements the probe transforms.
const PROBE_ELEMENTS: u32 = PROBE_GROUPS * crcbl_shaders::compute_probe::WORKGROUP_SIZE;

/// What the destination holds before every dispatch.
///
/// Deliberately not zero and deliberately not a square: a destination that
/// was never written must not be confusable with one the shader wrote, and
/// zero is both its own square and what fresh device memory tends to be.
const PROBE_SENTINEL: u32 = 0xDEAD_BEEF;

/// Bytes one probe buffer occupies.
const fn probe_bytes() -> u64 {
    PROBE_ELEMENTS as u64 * 4
}

/// Bytes between the two `Params` blocks of a dynamic probe's uniform
/// buffer.
///
/// `D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT`, which is what
/// `crcbl_dx12::adapter` reports as
/// `min_uniform_buffer_offset_alignment` — a root CBV's address must be a
/// multiple of it, so this is the smallest non-zero dynamic offset a caller
/// may pass here.
const PROBE_PARAMS_STRIDE: u32 = 256;

/// The element count the *second* `Params` block carries.
///
/// Not [`PROBE_ELEMENTS`] and not a multiple of the workgroup size, so a
/// dispatch that read the second block leaves a boundary partway through a
/// group and the sentinel behind it — while one that read the first writes
/// every element and leaves no sentinel at all. The two readbacks cannot be
/// confused, which is what makes the offset provable rather than assumed.
const PROBE_DYNAMIC_COUNT: u32 = PROBE_ELEMENTS / 2 + 1;

/// The probe's input, one distinct value per index.
///
/// Distinct matters: with a constant input, a shader that indexed `source`
/// wrongly would still produce the right number in every slot. `index + 1`
/// avoids zero, whose square is itself.
fn probe_source() -> Vec<u32> {
    (0..PROBE_ELEMENTS).map(|index| index + 1).collect()
}

/// What the destination must hold for `elements` dispatched elements, and
/// the sentinel beyond them.
///
/// Written out here rather than derived from the shader: squaring is a
/// closed form the test states for itself, which is the whole reason the
/// probe squares.
fn probe_expected(elements: u32) -> Vec<u32> {
    probe_source()
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            if (index as u32) < elements {
                value * value
            } else {
                PROBE_SENTINEL
            }
        })
        .collect()
}

/// Everything one compute dispatch needs, built through the seam.
struct ComputeProbe {
    params: BufferHandle,
    source: BufferHandle,
    destination: BufferHandle,
    /// The upload-heap buffer the sentinel is copied from before each run.
    ///
    /// A copy rather than `clear_buffer`: the sentinel is non-zero and the
    /// seam's clear writes zero, so the reset is a transfer the encoder
    /// already records.
    sentinel: BufferHandle,
    /// Host-readable copy target, so the result can be asserted rather than
    /// assumed.
    staging: BufferHandle,
    set_layout: BindGroupLayoutHandle,
    group: BindGroupHandle,
    pipeline_layout: PipelineLayoutHandle,
    pipeline: ComputePipelineHandle,
    /// What [`run`](Self::run) passes to `bind_group`. Empty unless the
    /// probe was built by [`dynamic`](Self::dynamic), and writable so one
    /// probe can be run at two offsets — which is what makes a difference in
    /// the readback a statement about the offset and nothing else.
    dynamic_offsets: Vec<u32>,
}

impl ComputeProbe {
    /// Builds the pipeline, stages the input in, and leaves every buffer in
    /// the state [`run`](Self::run) expects.
    ///
    /// The destination is left in `TransferSrc` rather than `Undefined`
    /// because D3D12 checks a transition's *before* state: every run starts
    /// from the same place only if the setup ends where a run ends.
    fn new(device: &Dx12Device) -> Self {
        Self::build(device, false)
    }

    /// The same probe with binding 0 declared `dynamic`, so it becomes a
    /// **root CBV** rather than an entry in the set's descriptor table.
    ///
    /// Its uniform buffer holds two `Params` blocks
    /// [`PROBE_PARAMS_STRIDE`] apart: the first says every element, the
    /// second says [`PROBE_DYNAMIC_COUNT`]. Which one the shader reads is
    /// decided entirely by the dynamic offset a bind passes, and the two
    /// produce different destinations.
    fn dynamic(device: &Dx12Device) -> Self {
        Self::build(device, true)
    }

    fn build(device: &Dx12Device, dynamic: bool) -> Self {
        let mut params = crcbl_shaders::compute_probe::Params {
            count: PROBE_ELEMENTS,
        }
        .to_bytes()
        .to_vec();
        if dynamic {
            // Zero padding out to the stride, then the second block. The
            // gap is never read: a root CBV reads `Params` from whichever
            // of the two addresses it was given.
            params.resize(PROBE_PARAMS_STRIDE as usize, 0);
            params.extend_from_slice(
                &crcbl_shaders::compute_probe::Params {
                    count: PROBE_DYNAMIC_COUNT,
                }
                .to_bytes(),
            );
        }
        let source_bytes: Vec<u8> = probe_source()
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();

        let staged = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe upload"),
                size: params.len() as u64 + probe_bytes(),
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a staging buffer");
        device.write_buffer(staged, 0, &params).expect("write");
        device
            .write_buffer(staged, params.len() as u64, &source_bytes)
            .expect("write");

        let sentinel = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe sentinel"),
                size: probe_bytes(),
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a sentinel buffer");
        let sentinel_bytes: Vec<u8> = core::iter::repeat_n(PROBE_SENTINEL, PROBE_ELEMENTS as usize)
            .flat_map(u32::to_le_bytes)
            .collect();
        device
            .write_buffer(sentinel, 0, &sentinel_bytes)
            .expect("write");

        let device_buffer = |label, usage| {
            device
                .create_buffer(&BufferDesc {
                    label: Some(label),
                    size: probe_bytes(),
                    usage,
                    memory: MemoryLocation::DeviceLocal,
                })
                .unwrap_or_else(|error| panic!("stage=create_buffer({label}): {error:?}"))
        };
        let params_buffer = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe params"),
                size: params.len() as u64,
                usage: BufferUsage::UNIFORM | BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a uniform buffer");
        let source = device_buffer(
            "compute probe source",
            BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
        );
        let destination = device_buffer(
            "compute probe destination",
            BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
        );
        let staging = readback_buffer(device, probe_bytes() as usize);

        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                buffers: &[
                    buffer_barrier(
                        params_buffer,
                        ResourceState::Undefined,
                        ResourceState::TransferDst,
                    ),
                    buffer_barrier(source, ResourceState::Undefined, ResourceState::TransferDst),
                ],
                ..Barriers::default()
            });
            encoder.copy_buffer_to_buffer(&BufferCopy {
                src: staged,
                src_offset: 0,
                dst: params_buffer,
                dst_offset: 0,
                size: params.len() as u64,
            });
            encoder.copy_buffer_to_buffer(&BufferCopy {
                src: staged,
                src_offset: params.len() as u64,
                dst: source,
                dst_offset: 0,
                size: probe_bytes(),
            });
            encoder.pipeline_barrier(&Barriers {
                buffers: &[
                    buffer_barrier(
                        params_buffer,
                        ResourceState::TransferDst,
                        ResourceState::ShaderRead,
                    ),
                    buffer_barrier(
                        source,
                        ResourceState::TransferDst,
                        ResourceState::ShaderRead,
                    ),
                    buffer_barrier(
                        destination,
                        ResourceState::Undefined,
                        ResourceState::TransferSrc,
                    ),
                ],
                ..Barriers::default()
            });
        });
        device.destroy_buffer(staged);

        let set_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("compute probe"),
                entries: &[
                    BindGroupLayoutEntry {
                        binding: 0,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::UniformBuffer { dynamic },
                        count: 1,
                        flags: BindingFlags::empty(),
                    },
                    BindGroupLayoutEntry {
                        binding: 1,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::StorageBuffer {
                            read_only: true,
                            dynamic: false,
                            stride: size_of::<u32>() as u32,
                        },
                        count: 1,
                        flags: BindingFlags::empty(),
                    },
                    BindGroupLayoutEntry {
                        binding: 2,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::StorageBuffer {
                            read_only: false,
                            dynamic: false,
                            stride: size_of::<u32>() as u32,
                        },
                        count: 1,
                        flags: BindingFlags::empty(),
                    },
                ],
            })
            .expect("the probe's layout");
        let pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("compute probe"),
                bind_group_layouts: &[set_layout],
                push_constants: None,
            })
            .expect("a root signature with one descriptor table");
        let group = device
            .create_bind_group(&BindGroupDesc {
                label: Some("compute probe"),
                layout: set_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        array_index: 0,
                        // **One block, not the whole buffer**, when the
                        // binding is dynamic: the offset is added on top of
                        // this one, and `offset + dynamic + size` has to
                        // stay inside the buffer. Bound whole, the second
                        // block would be out of range.
                        resource: if dynamic {
                            BindingResource::Buffer {
                                buffer: params_buffer,
                                offset: 0,
                                size: crcbl_shaders::compute_probe::PARAMS_BYTES as u64,
                            }
                        } else {
                            BindingResource::whole_buffer(params_buffer)
                        },
                    },
                    BindGroupEntry {
                        binding: 1,
                        array_index: 0,
                        resource: BindingResource::whole_buffer(source),
                    },
                    BindGroupEntry {
                        binding: 2,
                        array_index: 0,
                        resource: BindingResource::whole_buffer(destination),
                    },
                ],
                variable_count: None,
            })
            .expect("a bind group over the probe's three buffers");

        let module = device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("compute_probe.slang"),
                dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
                ..ShaderModuleDesc::default()
            })
            .expect("the committed DXIL is accepted");
        let pipeline = device
            .create_compute_pipeline(&ComputePipelineDesc {
                label: Some("compute probe"),
                layout: pipeline_layout,
                compute: ShaderEntry {
                    module,
                    entry_point: PROBE_ENTRY,
                },
                // The shader's own number, not a literal: `crcbl-shaders`
                // checks this constant against the `[numthreads(…)]` in
                // `compute_probe.slang`, and this backend checks it again
                // against the container it is handing to D3D12.
                workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
            })
            .unwrap_or_else(|error| panic!("stage=create_compute_pipeline: {error:?}"));
        device.destroy_shader_module(module);

        Self {
            params: params_buffer,
            source,
            destination,
            sentinel,
            staging,
            set_layout,
            group,
            pipeline_layout,
            pipeline,
            dynamic_offsets: if dynamic { vec![0] } else { Vec::new() },
        }
    }

    /// Resets the destination to the sentinel, runs `record` inside a
    /// compute pass, and reads the destination back.
    ///
    /// `record` is the *only* thing that varies between the direct and
    /// indirect tests, so both go through the same barriers and the same
    /// readback — and a difference in the result is a difference in the
    /// dispatch.
    ///
    /// `timestamps` brackets that compute pass. It is a parameter rather
    /// than something the timestamp test records for itself because the
    /// seam has no free-standing timestamp left: the two queries are named
    /// by the pass descriptor, and this method owns the descriptor. The
    /// reset the seam requires of every caller goes in beside it, outside
    /// the pass where the seam puts it.
    ///
    /// `statistics` counts the same pass, for the same reason.
    fn run(
        &self,
        device: &Dx12Device,
        timestamps: Option<crcbl_hal::PassTimestampWrites>,
        statistics: Option<crcbl_hal::PassStatisticsWrites>,
        record: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<u32> {
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                buffers: &[buffer_barrier(
                    self.destination,
                    ResourceState::TransferSrc,
                    ResourceState::TransferDst,
                )],
                ..Barriers::default()
            });
            encoder.copy_buffer_to_buffer(&BufferCopy {
                src: self.sentinel,
                src_offset: 0,
                dst: self.destination,
                dst_offset: 0,
                size: probe_bytes(),
            });
            // `ShaderReadWrite`, not `ShaderWrite`: a barrier names the
            // access the *descriptor* permits rather than the one the
            // source performs, and an unordered-access view is both.
            encoder.pipeline_barrier(&Barriers {
                buffers: &[buffer_barrier(
                    self.destination,
                    ResourceState::TransferDst,
                    ResourceState::ShaderReadWrite,
                )],
                ..Barriers::default()
            });

            if let Some(writes) = timestamps {
                let first = writes.beginning_of_pass.min(writes.end_of_pass);
                let last = writes.beginning_of_pass.max(writes.end_of_pass);
                encoder.reset_query_set(writes.set, first..last + 1);
            }
            encoder.begin_compute_pass(&ComputePassDesc {
                label: Some("compute probe"),
                timestamp_writes: timestamps,
                statistics_writes: statistics,
            });
            encoder.bind_compute_pipeline(self.pipeline);
            // Inside the pass, because the open scope is the only signal the
            // seam gives the backend about which bind point a group is for.
            encoder.bind_group(0, self.group, &self.dynamic_offsets, self.pipeline_layout);
            record(encoder);
            encoder.end_compute_pass();

            encoder.pipeline_barrier(&Barriers {
                buffers: &[buffer_barrier(
                    self.destination,
                    ResourceState::ShaderReadWrite,
                    ResourceState::TransferSrc,
                )],
                ..Barriers::default()
            });
            encoder.copy_buffer_to_buffer(&BufferCopy {
                src: self.destination,
                src_offset: 0,
                dst: self.staging,
                dst_offset: 0,
                size: probe_bytes(),
            });
        });

        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("compute probe readback"),
                buffer: self.staging,
                offset: 0,
                size: probe_bytes(),
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let bytes = drain(device, request, probe_bytes() as usize);
        device.destroy_readback(request);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    }

    fn destroy(self, device: &Dx12Device) {
        device.destroy_compute_pipeline(self.pipeline);
        device.destroy_bind_group(self.group);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.set_layout);
        device.destroy_buffer(self.staging);
        device.destroy_buffer(self.sentinel);
        device.destroy_buffer(self.destination);
        device.destroy_buffer(self.source);
        device.destroy_buffer(self.params);
    }
}

/// The probe's entry point, which is also its container's file name.
const PROBE_ENTRY: &str = "computeMain";

/// One buffer barrier, on the one queue this backend creates.
fn buffer_barrier(
    buffer: BufferHandle,
    from: ResourceState,
    to: ResourceState,
) -> crcbl_hal::BufferBarrier {
    crcbl_hal::BufferBarrier {
        buffer,
        from,
        to,
        queue_transfer: None,
    }
}

/// Compares a probe result against what the CPU says it should be, and says
/// which element disagreed first.
///
/// The element count is asserted before the values: a readback that came
/// back short would otherwise satisfy a `zip` over nothing at all.
fn assert_probe(actual: &[u32], expected: &[u32], what: &str) {
    assert_eq!(
        actual.len(),
        PROBE_ELEMENTS as usize,
        "{what}: the readback is not the whole destination buffer"
    );
    assert_eq!(expected.len(), actual.len(), "{what}: expectation length");
    if let Some((index, (got, want))) = actual
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, (got, want))| got != want)
    {
        panic!(
            "{what}: element {index} is {got} ({got:#x}), expected {want} ({want:#x}). \
             {} of {} elements were expected to be written.",
            expected
                .iter()
                .filter(|value| **value != PROBE_SENTINEL)
                .count(),
            expected.len()
        );
    }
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

/// Panics unless the device is still alive and the debug layer logged
/// nothing against it, naming `what` and quoting everything it did say.
///
/// `GetDeviceRemovedReason` is what makes this a check rather than a hope:
/// `DXGI_ERROR_DEVICE_REMOVED` is reported at the *next* call, so a test
/// that only asserted its own call returned `Ok` passes with a device the
/// runtime has already taken down. A `WARNING` is tolerated because it is
/// not this test's subject; an `ERROR` is exactly what an invalid view is.
fn still_alive(device: &Dx12Device, what: &str) {
    let diagnosis = debug::diagnosis(&device.inner.raw);
    assert!(
        !diagnosis.contains("GetDeviceRemovedReason"),
        "{what}: the device was removed{diagnosis}"
    );
    assert!(
        !diagnosis.contains("[ERROR]") && !diagnosis.contains("[CORRUPTION]"),
        "{what}: the debug layer objected{diagnosis}"
    );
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
