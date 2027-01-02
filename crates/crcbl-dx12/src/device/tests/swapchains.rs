//! Swapchains, presentation and the offscreen ring.

use super::*;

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

/// **Every presentation entry point refuses a handle nothing issued as a
/// dead handle, and never as `OutOfDate` or `Lost`.**
///
/// This is what four refusals were protecting before presentation was written,
/// restated now that it is. The refusals themselves are gone — the calls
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
