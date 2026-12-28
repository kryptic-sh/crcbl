//! Seam lifetime obligations and invalid-handle / out-of-range refusals.

use crcbl::core::SurfaceTarget;
use crcbl::hal::{
    Barriers,
    BufferDesc,
    BufferUsage,
    ClearValue,
    ColorAttachment,
    CommandEncoderDesc,
    CompositeAlpha,
    DeviceDesc,
    DrawIndirect,
    Extent3d,
    Features,
    Format,
    HalError,
    ImageAspect,
    ImageBarrier,
    ImageDesc,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewType,
    LoadOp,
    MemoryLocation,
    PresentInfo,
    PresentMode,
    PrimitiveState,
    ReadbackDesc,
    ReadbackState,
    Rect2d,
    RenderPassDesc,
    ResourceState,
    SamplerDesc,
    StoreOp,
    SubmitInfo,
    SurfaceError,
    SwapchainDesc,
};
use std::time::Instant;

use super::bindings::ANISOTROPY_OFF;
use super::harness::{
    CLEAR,
    EXTENT,
    Headless,
    READBACK_DEADLINE,
    assert_no_out_of_band_error,
    instance,
    open_headless_device,
    select_adapter,
    withheld_features,
};
use super::raster::{
    DRAW_ARGS_TIGHT_STRIDE,
    RASTER_TRIANGLE_VERTICES,
    Raster,
    raster_draw_args,
    raster_indirect_buffer,
};

// --- the seam's own obligations --------------------------------------------

/// **Obligation 4**: a zero extent is the caller's problem, and the error says
/// so rather than the backend guessing a size.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/seam_obligations.rs` and `crcbl-wgpu`'s
/// `wgpu_e2e.rs`, which each asserted it against their own backend. The wgpu
/// copy's *three* extents are the ones kept: a window minimised in one axis is
/// the shape a tiling manager actually produces, and a backend that guarded only
/// `width == 0 && height == 0` passes the vk copy and fails here.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_zero_extent_swapchain_is_refused_with_a_reason() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    // SAFETY: `Offscreen` names no platform object.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("offscreen");
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("crcbl hal seam e2e"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: Some(surface),
        })
        .expect("a device opens");

    for extent in [(0, 48), (64, 0), (0, 0)] {
        let error = device
            .create_swapchain(&SwapchainDesc {
                label: None,
                surface,
                format: Format::Rgba8UnormSrgb,
                extent,
                image_count: 2,
                present_mode: PresentMode::Fifo,
                composite_alpha: CompositeAlpha::Opaque,
            })
            .err()
            .unwrap_or_else(|| {
                panic!("a swapchain at {extent:?} means 'not yet', not 'guess a size'")
            });
        let SurfaceError::Hal(HalError::InvalidDescriptor(message)) = error else {
            panic!("{extent:?} was refused as the wrong kind of error: {error}");
        };
        assert!(message.contains("do not create one yet"), "{message}");
    }

    instance.destroy_surface(surface);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// `SwapchainDesc::format` "must be one of [`SurfaceCaps::formats`]", which
/// every backend now says rather than three of them saying it.
///
/// `crcbl-vk` used to pass whatever it was given straight to
/// `vkCreateSwapchainKHR`. That is
/// `VUID-VkSwapchainCreateInfoKHR-imageFormat-01273`: the validation layer
/// reports it and a release driver need not, so the same descriptor was a
/// refusal on the null, Metal and D3D12 backends and an unusable swapchain on
/// Vulkan — or a working one, depending on the driver.
///
/// The unsupported format is not hard-coded. It is picked from the surface's
/// **own** reported list so the test says the same thing on a backend whose
/// list differs, and the pick is asserted absent before it is used — a format
/// that turned out to be offered would make the refusal below vacuous. The
/// accepting arm is here for the same reason: a backend that refused *every*
/// format would pass the first assertion and present nothing.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_swapchain_format_the_surface_does_not_offer_is_refused() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    // SAFETY: `Offscreen` names no platform object.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("offscreen");
    let caps = instance
        .surface_caps(surface, adapter.id)
        .expect("an offscreen surface has caps");
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("crcbl hal seam e2e"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: Some(surface),
        })
        .expect("a device opens");

    let swapchain_of = |format| {
        device.create_swapchain(&SwapchainDesc {
            label: None,
            surface,
            format,
            extent: EXTENT,
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha: CompositeAlpha::Opaque,
        })
    };

    // A depth format is the case the null backend's own comment names, and no
    // window system presents one. Asserted rather than assumed.
    let unsupported = Format::D32Float;
    assert!(
        !caps.formats.contains(&unsupported),
        "this surface offers {unsupported:?}, so the refusal below would prove nothing: {:?}",
        caps.formats
    );
    let error = swapchain_of(unsupported)
        .err()
        .unwrap_or_else(|| panic!("{unsupported:?} is not a format any surface can present"));
    let SurfaceError::Hal(HalError::InvalidDescriptor(message)) = error else {
        panic!("{unsupported:?} was refused as the wrong kind of error: {error}");
    };
    // The one thing every backend's wording has in common, and the only part a
    // caller can act on: which format it was.
    assert!(
        message.contains(&format!("{unsupported:?}")),
        "the refusal does not name the format it refused: {message}"
    );

    // …and one the surface does offer still builds.
    let offered = *caps
        .formats
        .first()
        .expect("a surface with no formats at all cannot present");
    let swapchain = swapchain_of(offered).unwrap_or_else(|error| {
        panic!("{offered:?} is one of this surface's own formats: {error}")
    });
    device.destroy_swapchain(swapchain);

    instance.destroy_surface(surface);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// `SwapchainDesc::composite_alpha` is held to [`SurfaceCaps::composite_alpha`]
/// the way the format is held to its list, on every backend.
///
/// A mode outside `supportedCompositeAlpha` is
/// `VUID-VkSwapchainCreateInfoKHR-compositeAlpha-01280`, which a release driver
/// need not report, so `crcbl-vk` used to hand back a swapchain that composited
/// opaquely whatever it was asked for; the null backend accepted any mode too.
/// The refused modes are every mode the offscreen surface does not report, so
/// the test reads the same on a backend whose offer differs, and the list is
/// asserted non-empty first: a surface offering every mode would make the
/// refusals vacuous. The accepting arm keeps a backend that refused every mode
/// from passing.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_swapchain_composite_alpha_the_surface_does_not_offer_is_refused() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    // SAFETY: `Offscreen` names no platform object.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("offscreen");
    let caps = instance
        .surface_caps(surface, adapter.id)
        .expect("an offscreen surface has caps");
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("crcbl hal seam e2e"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: Some(surface),
        })
        .expect("a device opens");
    let format = caps
        .preferred_format()
        .expect("a surface with no formats at all cannot present");

    let swapchain_of = |composite_alpha| {
        device.create_swapchain(&SwapchainDesc {
            label: None,
            surface,
            format,
            extent: EXTENT,
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha,
        })
    };

    let refused: Vec<_> = [
        CompositeAlpha::Opaque,
        CompositeAlpha::PreMultiplied,
        CompositeAlpha::PostMultiplied,
        CompositeAlpha::Inherit,
    ]
    .into_iter()
    .filter(|alpha| !caps.composite_alpha.contains(alpha))
    .collect();
    assert!(
        !refused.is_empty(),
        "this surface offers every mode, so nothing below is refused: {:?}",
        caps.composite_alpha
    );
    for alpha in refused {
        let error = swapchain_of(alpha)
            .err()
            .unwrap_or_else(|| panic!("{alpha:?} is not a mode this surface offers"));
        let SurfaceError::Hal(HalError::InvalidDescriptor(message)) = error else {
            panic!("{alpha:?} was refused as the wrong kind of error: {error}");
        };
        // Every backend's wording names the mode it refused.
        assert!(
            message.contains(&format!("{alpha:?}")),
            "the refusal does not name the mode it refused: {message}"
        );
    }

    let offered = *caps
        .composite_alpha
        .first()
        .expect("a surface offering no composite alpha cannot present");
    let swapchain = swapchain_of(offered)
        .unwrap_or_else(|error| panic!("{offered:?} is one of this surface's own modes: {error}"));
    device.destroy_swapchain(swapchain);

    instance.destroy_surface(surface);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// A present needs a frame to present, and every backend says so in the same
/// sentence.
///
/// This was the last rule the null backend could not state — it tracked no
/// outstanding acquire, so it had nothing to refuse a present against — while
/// `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` had each been answering
/// "present without a matching acquire_next_frame" all along. Now that the
/// reference backend models it too, one test can hold them all to it.
///
/// The second arm is the one with teeth: `reconfigure_swapchain` reissues the
/// whole ring, so a frame acquired before it names an image that no longer
/// exists. Presenting it is a use-after-free rather than a stale number, and
/// the backends clear the slot on reconfigure for exactly that reason.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_present_without_an_acquire_is_refused() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    // SAFETY: `Offscreen` names no platform object.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("offscreen");
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("crcbl hal seam e2e"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: Some(surface),
        })
        .expect("a device opens");
    let caps = instance
        .surface_caps(surface, adapter.id)
        .expect("an offscreen surface has caps");
    let describe = |extent| SwapchainDesc {
        label: Some("present without acquire"),
        surface,
        format: *caps.formats.first().expect("a presentable format"),
        extent,
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device
        .create_swapchain(&describe(EXTENT))
        .expect("a swapchain");
    let queue = device
        .queue(crcbl::hal::QueueKind::Graphics)
        .expect("a graphics queue");
    let present_now = || {
        device.present(
            queue,
            &PresentInfo {
                swapchain,
                waits: &[],
                present_id: None,
            },
        )
    };
    let refused = |error: SurfaceError, case: &str| {
        let SurfaceError::Hal(HalError::InvalidDescriptor(message)) = error else {
            panic!("{case} was refused as the wrong kind of error: {error}");
        };
        assert!(
            message.contains("without a matching acquire_next_frame"),
            "{case}: every backend answers the same sentence, and this one said {message}"
        );
    };

    refused(
        present_now().expect_err("nothing has been acquired yet"),
        "a present before any acquire",
    );

    // Acquired, so the present goes through — without this the refusal above
    // would be satisfied by a backend that refused every present.
    let frame = device
        .acquire_next_frame(swapchain)
        .expect("an acquire on a live swapchain");
    let _ = frame.image;
    present_now().expect("an acquired frame is one to present");

    // The slot is taken by the present, so the next one has nothing again.
    refused(
        present_now().expect_err("that frame has already been presented"),
        "a second present of the same frame",
    );

    // And a reconfigure reissues the ring, so the frame acquired before it
    // names an image that no longer exists.
    device
        .acquire_next_frame(swapchain)
        .expect("an acquire before the reconfigure");
    device
        .reconfigure_swapchain(swapchain, &describe((EXTENT.0 / 2, EXTENT.1 / 2)))
        .expect("a reconfigure");
    refused(
        present_now().expect_err("the reconfigure destroyed the frame that was acquired"),
        "a present across a reconfigure",
    );

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// **Obligation 3**: handles do not cross devices, and the failure is detected
/// rather than undefined.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/seam_obligations.rs` and `crcbl-wgpu`'s
/// `wgpu_e2e.rs`, which had the same test twice; `crcbl-mtl` and `crcbl-dx12`
/// each had a third and fourth copy in their own `src/`. The wgpu copy is the
/// fuller one and is the shape kept: it occupies the second device's slot first,
/// asserts the two generations are equal, checks the foreign *destroy* does not
/// take the local object, and covers the queue as well as the buffer.
///
/// `ForeignObject` specifically, not "either error will do": every object table
/// is per-device, so this used to be answered by the handle happening to miss
/// the second device's pool — which stops being true the moment two devices
/// allocate in step, and at that point device A accepted device B's handle
/// outright. A handle carries the tag of the device that issued it, so the
/// answer is decided rather than lucky.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_handle_from_one_device_is_foreign_to_another() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    let first = open_headless_device(instance.as_ref(), adapter.id);
    let second = open_headless_device(instance.as_ref(), adapter.id);

    let describe = |label| BufferDesc {
        label: Some(label),
        size: 256,
        usage: BufferUsage::TRANSFER_SRC,
        memory: MemoryLocation::HostUpload,
    };
    let on_first = first
        .create_buffer(&describe("on the first"))
        .expect("a buffer");
    let on_second = second
        .create_buffer(&describe("on the second"))
        .expect("a buffer occupying the slot the first device's handle would land in");
    assert_eq!(
        on_first.generation(),
        on_second.generation(),
        "both pools are fresh, so only the tag can tell these apart"
    );

    let error = second
        .write_buffer(on_first, 0, &[1, 2, 3, 4])
        .expect_err("a buffer from another device must be refused");
    assert!(
        matches!(error, HalError::ForeignObject { kind: "buffer", .. }),
        "a live handle from another device is foreign, not merely unresolvable: {error}"
    );

    // The second device's own still resolves, so the check is not simply
    // refusing everything.
    second
        .write_buffer(on_second, 0, &[1, 2, 3, 4])
        .expect("its own buffer resolves");

    // A destroy with a foreign handle must not take the local object that shares
    // its bits.
    second.destroy_buffer(on_first);
    second
        .write_buffer(on_second, 0, &[0xEE; 4])
        .expect("its buffer survived a foreign destroy");

    // The queue is synthesised rather than pooled, and obligation 3 covers it
    // too: without the tag, every device accepted every other device's.
    let queue_of_first = first
        .queue(crcbl::hal::QueueKind::Graphics)
        .expect("a graphics queue always exists");
    let error = second
        .submit(queue_of_first, &SubmitInfo::new(&[]))
        .expect_err("the first device's queue is not the second's to submit to");
    assert!(
        matches!(error, HalError::ForeignObject { kind: "queue", .. }),
        "{error}"
    );

    first.destroy_buffer(on_first);
    second.destroy_buffer(on_second);
    assert_no_out_of_band_error(first.as_ref());
    assert_no_out_of_band_error(second.as_ref());
    drop(second);
    drop(first);
}

/// **Obligation 3, across two instances.** Handle bits are only unique within
/// the backend that issued them, so two instances genuinely hand out identical
/// ones — a surface crossing them must be detected, and detected as
/// `ForeignObject` rather than as a stale handle, because the two send a reader
/// to different bugs.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/seam_obligations.rs`.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_surface_from_one_instance_is_foreign_to_another() {
    let owner = instance();
    let other = instance();

    // SAFETY: `Offscreen` names no platform object at all.
    let surface =
        unsafe { owner.create_surface(&SurfaceTarget::Offscreen) }.expect("offscreen always works");
    let adapter = select_adapter(other.as_ref());

    let error = other
        .surface_caps(surface, adapter.id)
        .expect_err("this surface belongs to the other instance");
    assert!(
        matches!(
            error,
            HalError::ForeignObject {
                kind: "surface",
                ..
            }
        ),
        "a live handle from another instance is foreign, not unresolvable: {error}"
    );

    let error = other
        .create_device(&DeviceDesc {
            label: Some("foreign surface"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: Some(surface),
        })
        .expect_err("and the same on the device-creation path");
    assert!(
        matches!(
            error,
            HalError::ForeignObject {
                kind: "surface",
                ..
            }
        ),
        "{error}"
    );

    // The other instance must not be able to free it either, which is what stops
    // a stray `destroy_surface` from turning a bit collision into a double free.
    other.destroy_surface(surface);
    owner
        .surface_caps(surface, select_adapter(owner.as_ref()).id)
        .expect("the owning instance still has its surface");

    owner.destroy_surface(surface);
}

/// **Obligation 1**: a `Device` may outlive its `Instance`.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/seam_obligations.rs`, where the assertion
/// was the validation layer's report — the class of bug this catches is a
/// use-after-free inside the driver. There is no cross-backend layer to ask, so
/// what this asserts instead is that the device goes on *working* with its
/// instance gone: a buffer created, written, destroyed and the queue driven to
/// idle, all after the drop.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_device_outlives_the_instance_that_made_it() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("outlives"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("a headless device opens");

    drop(instance);

    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("after the instance went away"),
            size: 64,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostUpload,
        })
        .expect("the device outlived its instance");
    device.write_buffer(buffer, 0, &[7; 64]).expect("write");
    device.destroy_buffer(buffer);
    device.wait_idle().expect("idle");
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// **Obligation 2b**: `destroy_surface` invalidates the handle *immediately*,
/// and everything already built on that surface goes on working.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/seam_obligations.rs`. The two halves fail
/// for different reasons and are asserted separately: the handle is *stale*
/// rather than foreign — the two send a reader to different bugs — and a whole
/// frame still renders and presents through the swapchain built on it.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_swapchain_keeps_working_after_its_surface_handle_is_destroyed() {
    let mut headless = Headless::open();

    // The handle dies here, mid-life of the swapchain built on it.
    headless.instance.destroy_surface(headless.surface);
    let error = headless
        .instance
        .surface_caps(headless.surface, crcbl::hal::AdapterId(0))
        .expect_err("the handle is invalid the moment the caller destroys it");
    assert!(
        matches!(error, HalError::InvalidHandle { .. }),
        "a destroyed surface handle is stale, not foreign: {error}"
    );

    // And the swapchain on it still renders a whole frame.
    let device = &headless.device;
    let acquired = device
        .acquire_next_frame(headless.swapchain)
        .expect("the ring outlives the surface handle");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("after the surface handle went away"),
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
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);

    // Teardown in the order the deferral is for: the swapchain last, long after
    // the surface handle. `Headless::finish` cannot be used because it destroys
    // the surface, which this test already did.
    device.destroy_swapchain(headless.swapchain);
    assert_no_out_of_band_error(headless.device.as_ref());
    headless.device.destroy();
}

/// **The surface offers an sRGB format, and that is what
/// [`crcbl::hal::SurfaceCaps::preferred_format`] hands back.**
///
/// The whole colour pipeline rests on this and nothing used to check it. Every
/// pass above the seam writes display-referred values and leaves the encode to
/// the hardware, so a swapchain configured with a linear format presents a
/// transfer function too dark — and no call fails, no error is reported, and no
/// existing gate looks: the frame is a perfectly valid render into a perfectly
/// valid target, it is just the wrong picture. That is exactly how it shipped to
/// a user in the browser build, where `surface_caps` answered the canvas's
/// linear formats and `preferred_format` fell through to the first of them.
///
/// [`crcbl::hal::SurfaceCaps::formats`] now states the obligation rather than
/// leaving it to each backend's own unit tests, and this is where every backend
/// is held to it. The fallback in `preferred_format` — the first format at all,
/// when no sRGB one is offered — is a total function's last arm and not a
/// configuration the engine can run in, which is why reaching it is a failure
/// here rather than a shrug.
///
/// # What this does and does not reach
///
/// A **[`SurfaceTarget::Offscreen`] surface**, because this suite runs on
/// whichever backend `CRCBL_GPU` names and offscreen is the one surface every
/// backend can create anywhere. So on `vk`, `dx12` and `mtl` it pins each
/// backend's own offscreen table (`crcbl-vk`'s `offscreen_surface_caps`,
/// `crcbl-dx12`'s `OFFSCREEN_FORMATS`, `crcbl-mtl`'s offscreen arm) and not what
/// a real window system answered. That is a weaker claim than it looks and it is
/// stated rather than glossed.
///
/// What covers the other half is no longer nothing: `tests/windowed_e2e.rs`,
/// behind the `windowed-e2e` feature, puts a real `crcbl-vk` swapchain on a real
/// X11 window and holds it to what the server actually reports — the extent
/// clamp in particular, which no fabricated `SurfaceCaps` can make a claim
/// about. That suite is Vulkan-and-X11 only, so `dx12` and `mtl` are still
/// covered on the windowed path by their own unit tests over a fabricated
/// `SurfaceCaps` and by nothing else. `crcbl-webgpu`'s canvas — the one that
/// actually regressed — is covered by `crcbl-webgpu`'s `hal/tests.rs` and by
/// group I of the standalone probe, neither of which this binary can run.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_surface_offers_an_srgb_format_and_preferred_format_picks_it() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    // SAFETY: `Offscreen` names no platform object at all.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
        .expect("offscreen always works");

    let caps = instance
        .surface_caps(surface, adapter.id)
        .expect("a surface reports its caps");

    assert!(
        !caps.formats.is_empty(),
        "a surface that offers no format at all is a backend that should have failed \
         earlier, per `SurfaceCaps::preferred_format`"
    );
    assert!(
        caps.formats.iter().any(|format| format.is_srgb()),
        "no sRGB format among {:?}. Every pass above the seam writes display-referred \
         values and leaves the encode to the hardware, so a linear swapchain presents a \
         transfer function too dark and nothing else in the frame's path says so.",
        caps.formats
    );

    let preferred = caps
        .preferred_format()
        .expect("a non-empty format list has a preference");
    assert!(
        preferred.is_srgb(),
        "preferred_format() answered {preferred:?}, which is linear, out of {:?}. It takes \
         the first sRGB entry and falls through to the first entry of all, so this is the \
         fallback firing — and the fallback is a total function's last arm, not a mode the \
         engine renders correctly in.",
        caps.formats
    );
    eprintln!(
        "crcbl hal seam e2e: the surface prefers {preferred:?} out of {:?}",
        caps.formats
    );

    instance.destroy_surface(surface);
}

// --- handles, ranges and refusals ------------------------------------------

/// **A sampler below the anisotropy floor is refused by every backend.**
///
/// `1.0` is the value that *disables* anisotropy, so there is nothing below it
/// left to ask for — a smaller number is a caller's arithmetic, not a request.
/// The seam had only ever stated the ceiling; `crcbl-vk`, `crcbl-mtl` and
/// `crcbl-dx12` each refused the floor from their own copy while the null
/// backend and `crcbl-webgpu` served it.
///
/// **This also stands over `crcbl-vk`'s wiring, which nothing was watching.**
/// Removing its floor call leaves both GPU suites green — every caller in the
/// tree passes `1.0` or the device's own limit — so the rule was held up by
/// review alone.
///
/// **The NaN arm is deliberately not here.** `SamplerDesc::check_anisotropy_floor`
/// refuses a NaN, because it compares false against every bound and would
/// otherwise reach a driver unexamined, but `crcbl-mtl` spells its floor
/// `anisotropy < 1.0` — which is false for NaN — so it still passes one
/// through. Asserting it here would fail on macOS for a gap on a backend nobody
/// is working on; `docs/backlog/gpu-seam-coverage-gaps.md` carries it instead.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_sampler_below_the_anisotropy_floor_is_refused() {
    let headless = Headless::open();
    let device = headless.device.as_ref();

    // The accepting arm first: a backend that refused every sampler would
    // satisfy the refusal below and leave nothing able to sample a texture.
    let disabled = device
        .create_sampler(&SamplerDesc {
            label: Some("anisotropy floor"),
            anisotropy: 1.0,
            ..SamplerDesc::default()
        })
        .expect("1.0 is the value that disables anisotropy, which every device takes");
    device.destroy_sampler(disabled);

    match device.create_sampler(&SamplerDesc {
        label: Some("below the anisotropy floor"),
        anisotropy: 0.5,
        ..SamplerDesc::default()
    }) {
        Err(error) => assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "an anisotropy below the floor is a bad descriptor rather than a backend \
             failure: {error:?}"
        ),
        Ok(sampler) => {
            device.destroy_sampler(sampler);
            panic!(
                "half a sample was served — this backend built a sampler asking for less \
                 filtering than the value that turns filtering off"
            );
        }
    }

    headless.finish();
}

/// **A sampler above the device's anisotropy ceiling is refused.**
///
/// The other half of the floor rule, and the half nothing drove. `crcbl-vk`,
/// `crcbl-dx12` and the null backend call
/// `SamplerDesc::check_anisotropy_ceiling`, and `crcbl-mtl` spells
/// `anisotropy > cap` in its own `create_sampler` — four backends refusing, and
/// no test anywhere asking one of them to. The capability exercise
/// `exercise_sampler_anisotropy` asks for exactly the device's limit, which is
/// the last accepting value, so it drives the ceiling right up to it and never
/// over.
///
/// **The accepting arm is not a formality.** A backend that refused every
/// sampler would satisfy the refusal below while leaving nothing able to filter
/// a texture, and asking at the device's own cap is also what proves the cap is
/// the boundary rather than somewhere below it.
///
/// **The headroom assertion is what stops this going vacuous.** The over-limit
/// value is the cap plus one, and on a device reporting a cap near `f32::MAX`
/// that addition rounds back to the cap itself and asks for nothing illegal at
/// all. Every backend here reports 16.0, or 1.0 without the feature, so it
/// holds — and if some future device does not, this fails loudly rather than
/// passing on a descriptor that was legal all along.
///
/// `crcbl-webgpu` is absent from this suite, and would abstain anyway: it
/// reports `max_sampler_anisotropy: 1` to mean "no ceiling this backend can
/// guarantee", so enforcing the seam's ceiling there would refuse everything
/// above 1 and put anisotropic filtering permanently out of reach. That is a
/// recorded decision, not an oversight.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_sampler_above_the_anisotropy_ceiling_is_refused() {
    // Its own fixture, asking for the one feature this rule needs. The default
    // ask is what a renderer wants and does not include it, and on a device
    // without it every anisotropic request is refused `Unsupported` before the
    // ceiling is ever consulted — so this test would have been watching the
    // capability gate while claiming to watch the ceiling.
    let headless = Headless::open_full(
        EXTENT,
        2,
        Features::SAMPLER_ANISOTROPY.difference(withheld_features()),
    );
    let device = headless.device.as_ref();
    let limit = device.caps().limits.max_sampler_anisotropy;

    if !device
        .caps()
        .features
        .contains(Features::SAMPLER_ANISOTROPY)
    {
        // No ceiling to exceed. That this device refuses anisotropy outright,
        // and refuses it with the variant a caller branches on, is the
        // capability contract's rule rather than this one — asserted here only
        // so the run is not silently vacuous.
        let error = device
            .create_sampler(&SamplerDesc {
                label: Some("anisotropy without the feature"),
                anisotropy: ANISOTROPY_OFF + 1.0,
                ..SamplerDesc::default()
            })
            .expect_err("a device without SAMPLER_ANISOTROPY cannot filter anisotropically");
        assert!(
            matches!(error, HalError::Unsupported { .. }),
            "a device that has not got the feature answers Unsupported, not a complaint about \
             the number: {error:?}"
        );
        eprintln!(
            "crcbl hal seam e2e: this adapter has no SAMPLER_ANISOTROPY, so the ceiling rule has \
             no ceiling to exceed and only the capability refusal was checked"
        );
        headless.finish();
        return;
    }

    assert!(
        limit > ANISOTROPY_OFF,
        "this device grants SAMPLER_ANISOTROPY and reports a ceiling of {limit}, which is the \
         value that disables it — there is no anisotropy to ask for and nothing below can refuse"
    );

    // The last accepting value, taken from the device rather than written here.
    let at_the_cap = device
        .create_sampler(&SamplerDesc {
            label: Some("at the anisotropy ceiling"),
            anisotropy: limit,
            ..SamplerDesc::default()
        })
        .expect("the device's own ceiling is the last value it accepts");
    device.destroy_sampler(at_the_cap);

    let over = limit + 1.0;
    assert!(
        over > limit,
        "this device reports max_sampler_anisotropy {limit}, and adding one to it rounds back to \
         itself — so there is no over-limit value left to ask for and the refusal below would \
         pass without refusing anything"
    );

    match device.create_sampler(&SamplerDesc {
        label: Some("above the anisotropy ceiling"),
        anisotropy: over,
        ..SamplerDesc::default()
    }) {
        Err(error) => assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "this device can filter anisotropically, so a number past its ceiling is a bad \
             descriptor rather than a capability it has not got: {error:?}"
        ),
        Ok(sampler) => {
            device.destroy_sampler(sampler);
            panic!(
                "this backend built a sampler asking for {over}x anisotropy on a device whose \
                 ceiling is {limit}x — the caller gets whatever the driver silently clamped to, \
                 and never learns the number it asked for was impossible"
            );
        }
    }

    headless.finish();
}

/// **A bind's dynamic offsets are held to the layout that declared them.**
///
/// Two rules, both `crcbl_hal::check_dynamic_offsets`': one offset per
/// dynamic-offset binding the layout declares, and each a multiple of the
/// device's alignment for that slot's kind. `crcbl-vk`, `crcbl-mtl` and
/// `crcbl-dx12` have always checked them and the null backend does now — but
/// **nothing was watching any of the call sites.** Neutering `crcbl-vk`'s so it
/// always passes leaves its 139 unit tests, its 53 e2e tests and this whole
/// suite green, because every existing caller passes offsets that are correct
/// by construction. That is the hole this closes.
///
/// **The count arm is the load-bearing one**, because it needs nothing from the
/// device: one offset short shifts every later offset onto the wrong slot,
/// which on a real frame is per-draw data read from another draw's window. The
/// alignment arm can only run where the device asks for more than byte
/// alignment — where it asks for one, every offset is aligned and there is no
/// rule left to break, so skipping it there is the rule being vacuous rather
/// than the test being lazy.
///
/// A compute pass rather than a render pass: `bind_group` needs an open scope
/// on some backends, and a render pass with no attachments is not a thing Metal
/// will build.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_binds_dynamic_offsets_are_held_to_the_layout_that_declared_them() {
    let headless = Headless::open();
    let device = headless.device.as_ref();
    let limits = device.caps().limits;
    let alignment = limits.min_uniform_buffer_offset_alignment.max(1);

    // Four windows, so an aligned offset of one stride is a real place to look
    // and not past the end.
    const WINDOWS: u64 = 4;
    let window = alignment;
    let buffer = device
        .create_buffer(&crcbl::hal::BufferDesc {
            label: Some("dynamic offset windows"),
            size: window * WINDOWS,
            usage: crcbl::hal::BufferUsage::UNIFORM,
            memory: crcbl::hal::MemoryLocation::DeviceLocal,
        })
        .expect("a uniform buffer");
    let layout = device
        .create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
            label: Some("one dynamic uniform"),
            entries: &[crcbl::hal::BindGroupLayoutEntry {
                binding: 0,
                visibility: crcbl::hal::ShaderStages::COMPUTE,
                kind: crcbl::hal::BindingKind::UniformBuffer { dynamic: true },
                count: 1,
                flags: crcbl::hal::BindingFlags::empty(),
            }],
        })
        .expect("a dynamic uniform binding");
    let group = device
        .create_bind_group(&crcbl::hal::BindGroupDesc {
            label: Some("dynamic offset group"),
            layout,
            entries: &[crcbl::hal::BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: crcbl::hal::BindingResource::Buffer {
                    buffer,
                    offset: 0,
                    size: window,
                },
            }],
            variable_count: None,
        })
        .expect("a bind group over one window");
    let pipeline_layout = device
        .create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
            label: Some("dynamic offset probe"),
            bind_group_layouts: &[layout],
            push_constants: None,
        })
        .expect("a pipeline layout");
    let queue = device
        .queue(crcbl::hal::QueueKind::Compute)
        .or_else(|| device.queue(crcbl::hal::QueueKind::Graphics))
        .expect("a queue that takes compute work");

    let bind_with = |offsets: &[u32]| {
        let mut encoder = device.create_command_encoder(&crcbl::hal::CommandEncoderDesc {
            label: Some("dynamic offset probe"),
            queue,
        });
        encoder.begin_compute_pass(&crcbl::hal::ComputePassDesc {
            label: Some("dynamic offset probe"),
            timestamp_writes: None,
            statistics_writes: None,
        });
        encoder.bind_group(0, group, offsets, pipeline_layout);
        encoder.end_compute_pass();
        encoder.finish()
    };

    // The accepting arm, first, so a backend that refused every bind would fail
    // here rather than satisfying the refusals below.
    match bind_with(&[u32::try_from(window).expect("an alignment fits a u32")]) {
        Ok(command_buffer) => device.destroy_command_buffer(command_buffer),
        Err(error) => panic!(
            "one aligned offset for one dynamic binding is the call this rule exists \
             to permit, and it was refused: {error:?}"
        ),
    }

    let refused = |offsets: &[u32], what: &str| match bind_with(offsets) {
        Err(error) => assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what} is a bad descriptor rather than a backend failure: {error:?}"
        ),
        Ok(command_buffer) => {
            device.destroy_command_buffer(command_buffer);
            panic!(
                "{what} was recorded — this backend is not checking a bind's dynamic \
                 offsets against the layout, so a caller's mistake reaches the driver"
            );
        }
    };

    refused(&[], "no offsets at all for a layout declaring one");
    refused(&[0, 0], "two offsets for a layout declaring one");
    if alignment > 1 {
        refused(&[1], "an offset of one byte where the device asks for more");
    }

    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group(group);
    device.destroy_bind_group_layout(layout);
    device.destroy_buffer(buffer);
    headless.finish();
}

/// **A view of an acquired frame is checked against the frame's own shape.**
///
/// `ImageViewDesc::check` is only as good as the shape each backend records for
/// an image, and a swapchain image is the row most easily left wrong: nothing
/// creates it through `create_image`, so a backend fills its mip and layer
/// counts in by hand at a different call site. `crcbl-vk` has three such sites
/// — `create_image`, the WSI ring and the offscreen ring — and sabotaging the
/// two ring rows to zero left the whole vk suite green, because every existing
/// caller reaches a frame's view through `AcquiredFrame::view` and never asks
/// this seam call for one. That is the hole this closes.
///
/// **Both arms are load-bearing, in opposite directions.** A backend that
/// recorded no shape at all — zero mips, zero layers — fails the accepting arm,
/// because the whole of the frame stops being viewable. A backend that recorded
/// a shape larger than the frame fails the refusing arm, because a second mip
/// it does not have becomes viewable. Only a truthful row passes both.
///
/// A presentable image is one mip of one array layer on every API here: it is a
/// canvas texture on WebGPU, a `VkImage` the WSI created with `mipLevels: 1`,
/// and the same on the other two.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_view_of_an_acquired_frame_is_checked_against_the_frame() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    // SAFETY: `Offscreen` names no platform object.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("offscreen");
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("crcbl hal seam e2e"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: Some(surface),
        })
        .expect("a device opens");
    let caps = instance
        .surface_caps(surface, adapter.id)
        .expect("an offscreen surface has caps");
    let format = *caps.formats.first().expect("a presentable format");
    let swapchain = device
        .create_swapchain(&SwapchainDesc {
            label: Some("acquired frame views"),
            surface,
            format,
            extent: EXTENT,
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha: CompositeAlpha::Opaque,
        })
        .expect("a swapchain");

    let frame = device
        .acquire_next_frame(swapchain)
        .expect("an acquire on a live swapchain");

    let view_of = |base_mip, base_layer| {
        device.create_image_view(&ImageViewDesc {
            label: Some("acquired frame view"),
            image: frame.image,
            view_type: ImageViewType::D2,
            format,
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip,
                mip_count: 1,
                base_layer,
                layer_count: 1,
            },
        })
    };

    let whole = view_of(0, 0).expect(
        "the one mip of the one layer a presentable image has is the view every frame takes — \
         a backend failing this recorded no shape for its swapchain images at all",
    );
    device.destroy_image_view(whole);

    for (base_mip, base_layer, what) in [
        (1, 0, "a second mip of a presentable image"),
        (0, 1, "a second array layer of a presentable image"),
    ] {
        match view_of(base_mip, base_layer) {
            Err(error) => assert!(
                matches!(error, HalError::InvalidDescriptor(_)),
                "{what} is a bad descriptor rather than a backend failure: {error:?}"
            ),
            Ok(view) => {
                device.destroy_image_view(view);
                panic!(
                    "{what} was served, so this backend believes its swapchain images are \
                     bigger than they are and a view now addresses memory the frame does not have"
                );
            }
        }
    }

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// **An image whose shape no API can build is refused by every backend.**
///
/// Two rules, and both were being answered differently depending on where the
/// frame ran. `Extent3d::height` has always documented "1 for `ImageType::D1`";
/// a multisampled image having exactly one mip is
/// `VUID-VkImageCreateInfo-samples-02257` and is in `MTLTextureDescriptor`'s and
/// D3D12's headers too. `crcbl-mtl` and `crcbl-dx12` refused both from their own
/// copies of the rules, while `crcbl-vk`, the null backend and `crcbl-webgpu`
/// served them, because the seam's `ImageDesc::check` — the only thing those
/// three consult — did not state either one. This is the test that stops the
/// answer depending on the backend again.
///
/// **The accepting arms are half the test.** A `check` that refused every image
/// would satisfy both refusals and leave the engine unable to make a texture;
/// the accepted D1 line and the accepted four-sample target are what say the
/// rules refuse the shape rather than the kind.
///
/// **The wording is not asserted**, for the reason
/// [`an_indirect_draw_at_a_misaligned_offset_is_refused`] gives: the two
/// deferred backends word these refusals their own way, so only the error kind
/// is common ground.
///
/// A multisampled image also has to be two-dimensional, and that rule is
/// deliberately **not** here: `crcbl-mtl` and `crcbl-dx12` do not check it, so
/// asserting it agnostically would fail on Windows and macOS for a gap on
/// backends nobody is working on. `docs/backlog/gpu-seam-coverage-gaps.md`
/// carries it.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn an_image_of_an_impossible_shape_is_refused() {
    let headless = Headless::open();
    let device = headless.device.as_ref();
    let limits = device.caps().limits;
    // The floor every backend promises, so neither multisampled arm can be
    // refused for the sample count instead of the shape under test.
    const SAMPLES: u32 = 4;
    assert!(
        limits.max_sample_count >= SAMPLES,
        "this device reports max_sample_count {}, so the multisampled arms below would be \
         refused for the count rather than the shape and would prove nothing",
        limits.max_sample_count
    );

    let image = |image_type, extent, mip_levels, samples, usage| ImageDesc {
        label: Some("impossible shape"),
        image_type,
        extent,
        format: Format::Rgba8UnormSrgb,
        mip_levels,
        samples,
        usage,
    };
    let line = Extent3d {
        width: 64,
        height: 1,
        depth_or_layers: 1,
    };
    let square = Extent3d::d2(64, 64);

    let accepted = [
        (
            image(ImageType::D1, line, 1, 1, ImageUsage::SAMPLED),
            "a 1D image one texel high",
        ),
        (
            image(
                ImageType::D2,
                square,
                1,
                SAMPLES,
                ImageUsage::COLOR_ATTACHMENT,
            ),
            "a four-sample 2D target with one mip",
        ),
    ]
    .map(|(desc, what)| {
        (
            device
                .create_image(&desc)
                .unwrap_or_else(|error| panic!("{what} is a shape every API builds: {error:?}")),
            what,
        )
    });

    for (desc, what) in [
        (
            image(ImageType::D1, square, 1, 1, ImageUsage::SAMPLED),
            "a 1D image 64 texels high",
        ),
        (
            image(
                ImageType::D2,
                square,
                7,
                SAMPLES,
                ImageUsage::COLOR_ATTACHMENT,
            ),
            "a multisampled image carrying a mip chain",
        ),
    ] {
        let error = match device.create_image(&desc) {
            Err(error) => error,
            Ok(image) => {
                device.destroy_image(image);
                panic!(
                    "{what} was served — this backend built an image the seam calls impossible, \
                     and the driver was handed a descriptor two other backends refuse"
                );
            }
        };
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what} is a bad descriptor rather than a backend failure: {error:?}"
        );
    }

    for (image, _) in accepted {
        device.destroy_image(image);
    }
    headless.finish();
}

/// **A misaligned indirect offset is refused before a driver reads it.**
///
/// The rule is [`crcbl_hal::indirect`]'s, and it is the one whose absence was
/// worst: on Vulkan a misaligned `offset` is
/// `VUID-vkCmdDrawIndirect-offset-02710`, which returns no error code and
/// leaves the driver reading argument structures from the wrong bytes — a
/// wrong picture, or a fault, with a clean log. `crcbl-vk`, the null backend
/// and `crcbl-webgpu` all passed the offset straight through until the rules
/// moved to the seam.
///
/// **The offset is the only thing wrong here.** Two is well inside the buffer,
/// so the bound cannot be what refuses it, and `draw_count: 1` means the stride
/// rules are not consulted either — a backend that refused this for any other
/// reason would be refusing the wrong thing.
///
/// **The accepting arm is what stops the refusing one going vacuous**: a
/// backend that refused every indirect draw would satisfy the assertion below
/// and never draw again.
///
/// **The wording is deliberately not asserted.** `crcbl-dx12` keeps its own
/// copy of this rule and words it its own way ("expects ArgumentBufferOffset to
/// be a multiple of"), so an exact-message assertion would pass on Linux and
/// fail on Windows. What every backend must agree on is the error kind, and
/// that the message says what it wanted a multiple of.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn an_indirect_draw_at_a_misaligned_offset_is_refused() {
    let headless = Headless::open();
    let device = headless.device.as_ref();
    let raster = Raster::open(&headless);

    // One argument structure, four bytes in: the aligned arm reads it where it
    // is, and the misaligned arm reads two bytes short of it and still inside
    // the buffer.
    let mut bytes = vec![0u8; 4 + DRAW_ARGS_TIGHT_STRIDE as usize];
    bytes[4..].copy_from_slice(&raster_draw_args(RASTER_TRIANGLE_VERTICES));
    let args = raster_indirect_buffer(&headless, "misaligned indirect args", &bytes);

    let pipeline = raster
        .pipeline(
            device,
            "misaligned indirect",
            PrimitiveState::default(),
            None,
        )
        .expect("a raster pipeline for an indirect draw");

    let draw_at = |offset: u64| {
        raster.render(&headless, "misaligned indirect", None, |encoder| {
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, raster.pair_group, &[], raster.pipeline_layout);
            encoder.draw_indirect(&DrawIndirect {
                args,
                offset,
                draw_count: 1,
                stride: 0,
            });
        })
    };

    let aligned = draw_at(4);
    let misaligned = draw_at(2);

    device.destroy_graphics_pipeline(pipeline);
    device.destroy_buffer(args);
    raster.destroy(device);

    aligned.expect("an offset of four is the one this buffer was built around");

    let error = misaligned.expect_err(
        "two is not a multiple of four, and a backend that reads argument structures from \
         there reads them from the wrong bytes",
    );
    assert!(
        matches!(error, HalError::InvalidDescriptor(_)),
        "a misaligned indirect offset is a bad descriptor rather than a backend failure, so \
         every backend must answer InvalidDescriptor: {error:?}"
    );
    assert!(
        error.to_string().contains("multiple of"),
        "the refusal must say what it wanted a multiple of, so a caller can fix it without \
         reading this backend's source: {error}"
    );

    headless.finish();
}

/// A destroyed handle does not alias the buffer that takes its slot.
///
/// Migrated from three near-verbatim copies — `crcbl-wgpu`'s `wgpu_e2e.rs`,
/// `crcbl-mtl`'s `device.rs` and `crcbl-dx12`'s `device.rs`. The wgpu copy is
/// the one kept, because it is the only one that pinned the `kind` and stated
/// the stale-versus-foreign distinction in its message; the other two accepted
/// any [`HalError::InvalidHandle`], which a foreign-object bug would also
/// satisfy.
///
/// Both halves are the test: the slot really is recycled (so this is exercising
/// recycling at all), and the generation really moved (so the old handle is
/// distinguishable from the new one).
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_destroyed_handle_does_not_alias_the_buffer_that_replaces_it() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    let device = open_headless_device(instance.as_ref(), adapter.id);

    let desc = BufferDesc {
        label: Some("recycled"),
        size: 256,
        usage: BufferUsage::TRANSFER_SRC,
        memory: MemoryLocation::HostUpload,
    };
    let first = device.create_buffer(&desc).expect("a buffer");
    device.destroy_buffer(first);
    let second = device.create_buffer(&desc).expect("the slot is reused");

    assert_eq!(
        first.index(),
        second.index(),
        "the new buffer did not take the destroyed one's slot, so this test is not \
         exercising recycling at all"
    );
    assert_ne!(
        first, second,
        "the slot was reused and the generation never moved, so the destroyed handle now \
         names the buffer that replaced it"
    );

    device
        .write_buffer(second, 0, &[1, 2, 3, 4])
        .expect("the live handle resolves");
    let error = device
        .write_buffer(first, 0, &[1, 2, 3, 4])
        .expect_err("the destroyed handle must not resolve to its replacement");
    assert!(
        matches!(error, HalError::InvalidHandle { kind: "buffer", .. }),
        "a stale handle of this device's own is stale, not foreign: {error}"
    );

    device.destroy_buffer(second);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// `write_buffer` refuses what it cannot map, and refuses a range that does not
/// fit.
///
/// Migrated from `crcbl-mtl`'s `device.rs` and `crcbl-dx12`'s `device.rs`, which
/// carried the same test twice. What did **not** come with it is each copy's
/// assertion about the refusal's *wording* — mtl required the message to contain
/// `"blit"` and dx12 `"copy"`, which is the same claim spelled in two backends'
/// vocabularies and cannot be asserted once. The variant is the seam's; the
/// prose is the backend's.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn write_buffer_writes_host_visible_memory_and_refuses_what_it_cannot_map() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    let device = open_headless_device(instance.as_ref(), adapter.id);

    let upload = device
        .create_buffer(&BufferDesc {
            label: Some("upload"),
            size: 16,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    device
        .write_buffer(upload, 0, &[0xAA; 16])
        .expect("a host-upload buffer is what this call is for");
    device
        .write_buffer(upload, 4, &[1, 2, 3, 4])
        .expect("a window inside the buffer is still inside it");

    let device_local = device
        .create_buffer(&BufferDesc {
            label: Some("device local"),
            size: 16,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");
    let error = device
        .write_buffer(device_local, 0, &[1, 2, 3, 4])
        .expect_err(
            "device-local memory is not mappable, and guessing a staging copy is not \
                     this call's job",
        );
    assert!(
        matches!(error, HalError::InvalidDescriptor(_)),
        "an unmappable destination is a caller bug named in the descriptor, not a driver \
         failure: {error}"
    );

    // **Mappable is not the rule; `HostUpload` is** — and this is the case that
    // was missing, so the seam had no opinion where the backends disagreed.
    // `HostReadback` *can* be mapped, so a backend gating on `is_mappable()`
    // accepts a write into it: `crcbl-vk`, `crcbl-dx12` and `crcbl-mtl` all did
    // until 2026-09-03, while `null` refused, and the same call therefore
    // succeeded on every native backend and errored on the reference one. It is
    // the cached, debug-only readback ring a copy fills, not an upload target.
    let readback = device
        .create_buffer(&BufferDesc {
            label: Some("readback"),
            size: 16,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");
    let error = device
        .write_buffer(readback, 0, &[0xAA; 16])
        .expect_err("a readback buffer is mappable and is still not an upload target");
    assert!(
        matches!(error, HalError::InvalidDescriptor(_)),
        "writing into readback memory is a caller bug named in the descriptor: {error}"
    );

    // Four bytes at offset 13 run three past the end of a sixteen-byte buffer.
    let error = device
        .write_buffer(upload, 13, &[1, 2, 3, 4])
        .expect_err("a write that runs past the end must be refused, not truncated");
    assert!(
        matches!(error, HalError::InvalidDescriptor(_)),
        "an out-of-range write is a caller bug named in the descriptor: {error}"
    );

    device.destroy_buffer(device_local);
    device.destroy_buffer(upload);
    device.destroy_buffer(readback);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// `request_readback` refuses the buffers and ranges it cannot serve, rather
/// than panicking or handing back a request that never completes.
///
/// Migrated from `crcbl-wgpu`'s `wgpu_e2e.rs` and `crcbl-dx12`'s `device.rs`,
/// which each covered part of this and neither all of it; `crcbl-mtl` had no
/// equivalent at all, so on Metal every one of these was unasserted.
///
/// The three cases fail for three different reasons and are therefore three
/// assertions rather than a loop with one message: a destination that is not
/// host-readable at all, a range past the end, and a range whose end overflows.
///
/// **An empty range is deliberately not here.** `crcbl-wgpu`'s copy refused
/// `size: 0` and `crcbl-vk` serves it, and the seam is on Vulkan's side:
/// [`Device::request_readback`] promises
/// [`HalError::InvalidDescriptor`](crcbl::hal::HalError::InvalidDescriptor)
/// for a range that is *out of bounds*, and an empty range is in bounds. That
/// extra strictness came from `mapAsync`, and it went with the crate.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_readback_of_the_wrong_buffer_or_range_is_refused_instead_of_panicking() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    let device = open_headless_device(instance.as_ref(), adapter.id);

    let readable = device
        .create_buffer(&BufferDesc {
            label: Some("readback"),
            size: 64,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");
    let device_local = device
        .create_buffer(&BufferDesc {
            label: Some("device local"),
            size: 256,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");

    let refused = |what: &str, buffer, offset: u64, size: u64| {
        let error = device
            .request_readback(&ReadbackDesc {
                label: Some("refused"),
                buffer,
                offset,
                size,
                after: None,
            })
            .err()
            .unwrap_or_else(|| panic!("{what} must be refused, not served"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: a readback the seam cannot serve is a caller bug named in the \
             descriptor: {error}"
        );
    };
    refused(
        "a device-local source, which the host cannot read",
        device_local,
        0,
        64,
    );
    refused("a range past the end of the buffer", readable, 0, 128);
    refused("a range whose end overflows", readable, u64::MAX, 8);

    device.destroy_buffer(device_local);
    device.destroy_buffer(readable);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// `BufferDesc::size` says "must be non-zero", and every backend has to mean it.
///
/// **The shape of a rule four implementations kept and one did not.** The null,
/// Vulkan, Metal and D3D12 backends each refuse a zero with
/// [`HalError::InvalidDescriptor`]; `crcbl-webgpu` allocated a handle, encoded
/// the command and answered `Ok`, so the same descriptor was a caller bug on
/// four backends and a zero-size `GPUBuffer` on the fifth. Nothing caught it
/// because nothing asked: the seam stated the rule in a doc comment and no test
/// anywhere held anyone to it.
///
/// That is the argument for this living here rather than in each backend's own
/// suite. A per-backend copy is exactly what the four that were right already
/// had, in the sense that each one's check was its own idea; the one that was
/// wrong had no copy to be wrong in.
///
/// **This suite reaches four of the five, and not the one that was wrong.** It
/// is a native binary and `CRCBL_GPU` names `vk`, `dx12` or `mtl` — there is no
/// browser to pin — so `crcbl-webgpu` is held to the same rule by
/// `a_zero_size_buffer_is_refused_without_encoding_anything` in its own
/// `hal::tests`, which is where every WebGPU seam obligation is asserted. Named
/// here because a test called "every backend" that reached four of them would
/// be the same kind of overclaim as the rule this closes.
///
/// The error *variant* is asserted and its message is not: a caller distinguishes
/// "my descriptor is invalid" from "this backend cannot do it" by the variant,
/// and the sentence is each backend's to phrase.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_zero_size_buffer_is_refused_instead_of_served() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    let device = open_headless_device(instance.as_ref(), adapter.id);

    // Every memory location, because the refusal must not depend on which heap
    // was asked for — a backend that checked inside one arm would pass a test
    // that only tried the other.
    for memory in [
        MemoryLocation::DeviceLocal,
        MemoryLocation::HostUpload,
        MemoryLocation::HostReadback,
    ] {
        let error = device
            .create_buffer(&BufferDesc {
                label: Some("zero"),
                size: 0,
                usage: BufferUsage::TRANSFER_DST,
                memory,
            })
            .err()
            .unwrap_or_else(|| {
                panic!("a zero-size buffer in {memory:?} must be refused, not served")
            });
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{memory:?}: a zero size is a caller bug named in the descriptor, not an \
             unsupported feature: {error}"
        );
    }

    // And the smallest legal size still works, so the check above is a floor
    // rather than a refusal of small buffers.
    let one = device
        .create_buffer(&BufferDesc {
            label: Some("one byte"),
            size: 1,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("one byte is a legal buffer");
    device.destroy_buffer(one);

    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// Destroying a readback whose bytes never landed is legal and reports nothing.
///
/// **The shape of a bug that reached a user.** On WebGPU `destroy_readback` is
/// `unmap()`, and unmapping a buffer whose `mapAsync` is still resolving rejects
/// that promise with an `AbortError` — which, filed as a device error, reads as
/// `readback N could not be mapped: AbortError` and names a call that did
/// exactly what it was told. The other four backends satisfy this by accident:
/// they drop a tracking entry and there is no promise to reject. So this is the
/// obligation WebGPU had to be told about, and the one an agnostic test has to
/// hold every backend to rather than trusting four of them to keep being
/// incidentally right.
///
/// The readback is destroyed **without ever being polled to
/// [`ReadbackState::Ready`]**, which is the whole point: a poll that reached
/// `Ready` has nothing outstanding to cancel, so a test that polled first would
/// pass on a backend that surfaced the cancellation loudly.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn destroying_a_readback_before_its_bytes_land_reports_nothing() {
    let instance = instance();
    let adapter = select_adapter(instance.as_ref());
    let device = open_headless_device(instance.as_ref(), adapter.id);

    let readable = device
        .create_buffer(&BufferDesc {
            label: Some("cancelled readback"),
            size: 64,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");

    let readback = device
        .request_readback(&ReadbackDesc {
            label: Some("destroyed while still mapping"),
            buffer: readable,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a readback request");
    device.destroy_readback(readback);

    // And a second one afterwards still works, so the cancel did not leave the
    // backend's readback bookkeeping wedged — the failure a "no error was
    // reported" assertion alone would sit happily beside.
    let mut out = [0u8; 64];
    let again = device
        .request_readback(&ReadbackDesc {
            label: Some("after a cancelled one"),
            buffer: readable,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a readback request after a cancelled one");
    let deadline = Instant::now() + READBACK_DEADLINE;
    loop {
        match device
            .poll_readback(again, &mut out)
            .expect("the second readback did not fail")
        {
            ReadbackState::Ready => break,
            ReadbackState::Pending => assert!(
                Instant::now() < deadline,
                "a readback issued after a cancelled one never completed, so the cancel left \
                 the backend's bookkeeping wedged"
            ),
        }
        std::thread::yield_now();
    }
    device.destroy_readback(again);

    device.destroy_buffer(readable);
    assert_no_out_of_band_error(device.as_ref());
    drop(device);
}

/// Presenting an image nothing acquired is refused.
///
/// Migrated from `crcbl-wgpu`'s `wgpu_e2e.rs` and `crcbl-mtl`'s `swapchain.rs`.
/// Neither copy's message assertion came with it — wgpu required the text to
/// contain `"without a matching acquire"` and mtl `"acquire_next_frame"`, which
/// is one claim asserted through two spellings. `crcbl-vk` and `crcbl-dx12`
/// implement the refusal and had no test for it at all, so this is the first
/// time either is held to it.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn presenting_a_swapchain_without_an_acquire_is_refused() {
    let headless = Headless::open();

    let error = headless
        .device
        .present(
            headless.queue,
            &PresentInfo {
                swapchain: headless.swapchain,
                waits: &[],
                present_id: None,
            },
        )
        .expect_err("there is no acquired image to present");
    assert!(
        matches!(error, SurfaceError::Hal(HalError::InvalidDescriptor(_))),
        "presenting nothing is a caller bug named in the descriptor, not an out-of-date \
         swapchain: {error}"
    );

    headless.finish();
}

/// A pipeline layout asking for **every reported ceiling at once** is served or
/// refused by name, and never quietly cut down.
///
/// # The claim this makes, which is not the one `Limits` used to imply
///
/// [`crcbl::hal::Limits`] bounds each quantity on its own, and three backends
/// spend several of them out of one budget the seam has no field for: a D3D12
/// root signature costs at most `D3D12_MAX_ROOT_COST` DWORDs for the whole
/// thing, with every set's tables *and* the push-constant range coming out of
/// it; Metal lowers the push-constant block to a buffer argument competing with
/// the sets for one per-stage argument table; WebGPU caps binding counts per
/// shader stage, which `Limits` has no field for at all. So
/// `max_bind_groups` sets **and** `max_push_constant_size` bytes — the one
/// request that takes every field as independently reachable — is legal to ask
/// for and legal to refuse, and the seam's promise is about the *shape* of the
/// answer rather than which answer arrives.
///
/// **Both arms are the assertion, and neither alone would be one.** Success
/// alone is what Vulkan gives and says nothing about D3D12, where this layout
/// genuinely does not fit; a refusal alone is what no backend here gives. What
/// is forbidden is every third answer: another [`HalError`] variant, a panic out
/// of the backend, or an `Ok` covering a layout the API underneath rejected —
/// which is what [`Headless::finish`]'s
/// [`take_error`](crcbl::hal::Device::take_error) check catches, since WebGPU —
/// and Vulkan under `CRCBL_VK_VALIDATION_FATAL` — is where such an acceptance
/// surfaces.
///
/// # Why the wide fixture, and why the numbers are printed
///
/// `max_push_constant_size` is `0` on a device without
/// [`Features::PUSH_CONSTANTS`], and the narrow ask does not request them — so
/// [`Headless::open`] would make the push-constant half of this vacuous on
/// hardware that has them, while still passing. The ceilings actually reached
/// are printed for the same reason: a run says which numbers it asked for
/// instead of leaving that to be assumed from a green tick.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_pipeline_layout_at_every_reported_ceiling_is_served_or_refused_by_name() {
    let headless = Headless::open_with_every_optional_feature();
    let device = headless.device.as_ref();
    let limits = device.caps().limits;

    // One non-dynamic uniform buffer per set: the cheapest set that still costs
    // something, which on D3D12 is one descriptor table and so one DWORD of the
    // signature. Sets holding nothing would cost nothing there and the joint
    // budget would never be reached.
    let entries = [crcbl::hal::BindGroupLayoutEntry {
        binding: 0,
        visibility: crcbl::hal::ShaderStages::COMPUTE,
        kind: crcbl::hal::BindingKind::UniformBuffer { dynamic: false },
        count: 1,
        flags: crcbl::hal::BindingFlags::empty(),
    }];
    let set_layouts: Vec<crcbl::hal::BindGroupLayoutHandle> = (0..limits.max_bind_groups)
        .map(|set| {
            device
                .create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
                    label: Some("ceiling set"),
                    entries: &entries,
                })
                .unwrap_or_else(|error| {
                    panic!(
                        "set {set} of the {} this device reports as max_bind_groups could not be \
                         created at all — {error}. One uniform buffer is the smallest layout \
                         there is, so this is not the joint-budget refusal under test.",
                        limits.max_bind_groups
                    )
                })
        })
        .collect();

    // `0` is what a device without push constants reports, and an empty range is
    // not a range — `None` is what asking for the whole of that ceiling means.
    let push_constants =
        (limits.max_push_constant_size > 0).then_some(crcbl::hal::PushConstantRange {
            stages: crcbl::hal::ShaderStages::COMPUTE,
            offset: 0,
            size: limits.max_push_constant_size,
        });
    eprintln!(
        "crcbl hal seam e2e: a pipeline layout at max_bind_groups={} sets and \
         max_push_constant_size={} bytes",
        limits.max_bind_groups, limits.max_push_constant_size,
    );

    match device.create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
        label: Some("every ceiling at once"),
        bind_group_layouts: &set_layouts,
        push_constants,
    }) {
        Ok(layout) => {
            eprintln!(
                "crcbl hal seam e2e:   served, so this backend's fields are jointly reachable"
            );
            device.destroy_pipeline_layout(layout);
        }
        Err(HalError::InvalidDescriptor(reason)) => {
            eprintln!("crcbl hal seam e2e:   refused: {reason}");
        }
        Err(error) => panic!(
            "a layout inside every reported limit was refused with {error}. A budget this seam \
             has no field for is the caller's descriptor being too large for the backend, which \
             is InvalidDescriptor with the arithmetic in it — Unsupported would say the device \
             lacks a capability, and InvalidHandle would say these layouts are not live."
        ),
    }

    for layout in set_layouts {
        device.destroy_bind_group_layout(layout);
    }
    headless.finish();
}
