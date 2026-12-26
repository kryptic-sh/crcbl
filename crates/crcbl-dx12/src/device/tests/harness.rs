//! The fixtures the other modules build on: a device, targets and readbacks.

use super::*;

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
pub(super) const TARGET: Extent3d = Extent3d::d2(64, 4);

/// Bytes one whole [`TARGET`] readback occupies.
pub(super) const TARGET_BYTES: usize = 64 * 4 * 4;

/// A byte no clear and no copy in these tests ever writes, so "left untouched"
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
pub(super) const CLEAR: [f32; 4] = [17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 1.0];
pub(super) const CLEAR_TEXEL: [u8; 4] = [0x11, 0x22, 0x33, 0xFF];

/// A colour target and a view of it, which is what a render pass needs.
pub(super) fn color_target(device: &Dx12Device) -> (ImageHandle, ImageViewHandle) {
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
pub(super) fn clear_pass(
    view: ImageViewHandle,
    colour: [f32; 4],
    load: LoadOp,
    area: Rect2d,
) -> ClearPass {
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
pub(super) struct ClearPass {
    attachment: ColorAttachment,
    area: Rect2d,
}

impl ClearPass {
    pub(super) fn desc(&self) -> RenderPassDesc<'_> {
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
pub(super) fn whole_image_copy(
    buffer: BufferHandle,
    offset: u64,
    image: ImageHandle,
) -> BufferImageCopy {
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
pub(super) fn expected(texel: [u8; 4]) -> Vec<u8> {
    texel.iter().copied().cycle().take(TARGET_BYTES).collect()
}

/// Records, finishes and submits one encoder, panicking with the stage that
/// failed rather than the error alone.
///
/// **This is the shape the WARP question needs.** If `windows-latest`'s
/// software rasteriser cannot execute a clear, the failure has to say
/// whether it was recording, `finish`, `submit` or the readback — a bare
/// timeout says only that four minutes went by.
pub(super) fn run(device: &Dx12Device, record: impl FnOnce(&mut dyn CommandEncoder)) {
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
pub(super) fn unissued<T>() -> Handle<T> {
    Handle::from_bits(1 << 32).expect("generation 1 is non-zero")
}

pub(super) fn buffer(size: u64, memory: MemoryLocation) -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-dx12 test buffer"),
        size,
        usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
        memory,
    }
}

pub(super) fn image(format: Format, usage: ImageUsage, extent: Extent3d) -> ImageDesc<'static> {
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

pub(super) fn whole(image: ImageHandle, format: Format) -> ImageViewDesc<'static> {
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
pub(super) fn read_back(device: &Dx12Device, handle: BufferHandle, len: usize) -> Vec<u8> {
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
pub(super) fn prime(device: &Dx12Device, handle: BufferHandle, data: &[u8]) {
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
/// Square rather than [`TARGET`]'s 64×4, because the assertions sample
/// *inside* the triangle near each of its three corners and a four-row target
/// has nowhere to put them. 64 texels wide keeps the row pitch at exactly
/// [`D3D12_TEXTURE_DATA_PITCH_ALIGNMENT`], which is the rule `plan_copy`
/// enforces on the readback copy.
pub(super) const SQUARE: Extent3d = Extent3d::d2(64, 64);

/// Bytes one whole [`SQUARE`] readback occupies.
pub(super) const SQUARE_BYTES: usize = 64 * 64 * 4;

/// One texel of a [`SQUARE`] readback, as `(r, g, b, a)`.
pub(super) fn texel(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
    let at = (y * 64 + x) * 4;
    bytes[at..at + 4].try_into().expect("four bytes")
}

/// The depth attachment a **depth-only** mesh pipeline rasterises into, and
/// the readback that observes it.
///
/// `mesh_cluster.slang` has no fragment entry point, so the probe that runs
/// it takes `ForwardRenderer::depth_pipeline`'s shape — `fragment: None`, no
/// colour target, and the depth attachment as the only observable. That
/// shape is machinery `crcbl-dx12` had never built before: none of these
/// tests had created a mesh pipeline without a pixel shader, and none had
/// copied a `D32Float` image back. So it is a suspect in its own right, and
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// drives exactly it with the toy shader every passing mesh probe
/// runs.
///
/// This type is what makes those two runs the *same* shape rather than two
/// spellings of it: one image, one view, one readback, one pass descriptor,
/// one pair of barriers and one copy, shared by both. What each test owns is
/// its pipeline, its bindings and its dispatch.
///
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]: super::mesh::a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device
pub(super) struct DepthProbe {
    target: ImageHandle,
    view: ImageViewHandle,
    readback: BufferHandle,
}

impl DepthProbe {
    pub(super) fn new(device: &Dx12Device) -> Self {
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
    pub(super) fn acquire(&self) -> ImageBarrier {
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
    ///
    /// [`MeshProbe::frame`]: super::mesh::MeshProbe::frame
    pub(super) fn attachment(&self) -> crcbl_hal::DepthStencilAttachment {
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

    /// The pass every depth-only probe in these tests draws through: no
    /// colour attachment, a cleared and stored depth attachment, and the
    /// whole [`SQUARE`].
    pub(super) fn pass(&self, label: &'static str) -> RenderPassDesc<'static> {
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
    pub(super) fn release(&self) -> ImageBarrier {
        ImageBarrier::new(
            self.target,
            ImageSubresourceRange::all(Format::D32Float),
            ResourceState::DepthStencilWrite,
            ResourceState::TransferSrc,
        )
    }

    /// Copies the whole attachment into the readback buffer. Recorded after
    /// the barrier [`Self::release`] hands back.
    pub(super) fn resolve(&self, encoder: &mut dyn CommandEncoder) {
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
    pub(super) fn read(&self, device: &Dx12Device) -> Vec<f32> {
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

    pub(super) fn destroy(self, device: &Dx12Device) {
        device.destroy_buffer(self.readback);
        device.destroy_image_view(self.view);
        device.destroy_image(self.target);
    }
}

/// The three texels of a depth attachment every depth probe in these tests
/// asserts, and the one place the discipline is written down.
///
/// The centre must hold `emitted` and both corners the clear. **The centre
/// is what makes a pass mean something**: a device that survived the
/// dispatch and rasterised nothing leaves the clear in all three, which is
/// the failure a "the frame came back" assertion cannot see. The corners are
/// what makes it a triangle rather than a full-target write. Every triangle
/// in these tests is flat in Z, so these are equalities and there is
/// deliberately no tolerance, skip or catch on either side of a call to
/// this.
pub(super) fn assert_depth_triangle(depths: &[f32], emitted: f32, what: &str) {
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
/// Every depth probe in these tests asserts this value at the centre texel,
/// over `crcbl_shaders::mesh_shader`'s vertices or `crcbl_shaders::triangle`'s,
/// so the derivation lives in one place: two copies could disagree about what
/// the same triangle emits and still both pass.
///
/// The two assertions are what keep it honest: all three vertices must carry
/// one clip-space depth, or the centre texel would hold an interpolation
/// instead of a constant, and that depth must differ from
/// [`crcbl_hal::depth::CLEAR`], or the centre assertion would pass on a
/// device that rasterised nothing. Both run before any device work.
pub(super) fn flat_triangle_depth(positions: [[f32; 4]; 3], what: &str) -> f32 {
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

/// `words` as the little-endian bytes a `StructuredBuffer<uint>` holds.
pub(super) fn pack_words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Uploads `bytes` into a `DeviceLocal` buffer left in
/// [`ResourceState::IndirectArgument`], which is where `ExecuteIndirect`
/// requires its arguments and its count to be.
///
/// Device-local with a copy and two barriers rather than the upload heap the
/// geometry uses: `GENERIC_READ` would already admit the read, and taking
/// the easy road would leave the state transition every real GPU-driven
/// frame makes — compute writes the arguments, then they are read as
/// arguments — untested on this backend.
pub(super) fn indirect_buffer(
    device: &Dx12Device,
    label: &'static str,
    bytes: &[u8],
) -> BufferHandle {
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

/// One buffer barrier, on the one queue this backend creates.
pub(super) fn buffer_barrier(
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

/// Panics unless the device is still alive and the debug layer logged
/// nothing against it, naming `what` and quoting everything it did say.
///
/// `GetDeviceRemovedReason` is what makes this a check rather than a hope:
/// `DXGI_ERROR_DEVICE_REMOVED` is reported at the *next* call, so a test
/// that only asserted its own call returned `Ok` passes with a device the
/// runtime has already taken down. A `WARNING` is tolerated because it is
/// not this test's subject; an `ERROR` is exactly what an invalid view is.
pub(super) fn still_alive(device: &Dx12Device, what: &str) {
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
