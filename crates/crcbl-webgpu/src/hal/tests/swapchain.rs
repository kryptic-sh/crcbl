//! Swapchain acquisition, retirement, extent, and surface-caps tests.

use crcbl_core::{Handle, SurfaceTarget};
use crcbl_hal::{Device, DeviceDesc, Instance, PendingDevice, SurfaceHandle, SwapchainDesc};

use crate::decode_stream;

use super::*;

// ── the extent an acquired frame carries ───────────────────────────────────

/// `web/engine/shell.js` — the shell's half of the browser, pulled in whole so
/// the one thing `WebGpuDevice::acquire_next_frame` claims about the canvas can
/// be checked without one.
///
/// `include_str!` resolves against this file, so moving the shim stops this
/// crate compiling — a failure nobody can read as a pass, which is why
/// [`crate::js_mirror`] pulls the page's other halves in the same way.
const SHELL_JS: &str = include_str!("../../../../../web/engine/shell.js");

/// The three statements that make the extent this backend reports and the size
/// of the texture the browser hands back one number, in the order that keeps
/// them one: **write the backing store, then tell the engine what was written.**
const SIZED_THEN_REPORTED: &str = "canvas.width = width; canvas.height = height; \
     exports.__crcbl_web_resize(canvasId, width, height, scale);";

/// A canvas swapchain descriptor at `extent`, shaped the way the engine's is —
/// the browser's preferred format's sRGB counterpart, the ring a canvas reports,
/// and the only present mode a browser has.
fn canvas_swapchain_desc(surface: SurfaceHandle, extent: (u32, u32)) -> SwapchainDesc<'static> {
    SwapchainDesc {
        label: Some("test canvas swapchain"),
        surface,
        format: Format::Rgba8UnormSrgb,
        extent,
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    }
}

/// **The shim sizes the canvas backing store to the number it then reports, in
/// that order, and it is the only thing that sizes it.**
///
/// `acquire_next_frame` reports the extent the last configure carried and
/// declares the frame never suboptimal, while the texture the browser hands back
/// is sized by `canvas.width`/`canvas.height` — WebGPU's *Canvas Context sizing*,
/// which no `configure()` has a say in. The two are the same number only because
/// `syncSize` writes the backing store and then hands the engine those very
/// locals. A shim that reported CSS pixels while sizing the store in device
/// pixels, that told the engine first and resized afterwards, or that grew a
/// second place to resize the canvas from, would each make that `false` a lie
/// with nothing anywhere to catch it.
///
/// Read off the whitespace-folded source, so prettier decides where these
/// statements wrap and not what this guard covers, and pinned by **count** as
/// well as by text — one writer of each half of the backing store, one report,
/// and the three of them adjacent.
#[test]
fn the_shim_reports_the_canvas_size_it_just_wrote() {
    let shim = crate::js_mirror::collapsed(SHELL_JS);
    assert_eq!(
        shim.matches("canvas.width =").count(),
        1,
        "web/engine/shell.js must have exactly one writer of the canvas backing store's width"
    );
    assert_eq!(
        shim.matches("canvas.height =").count(),
        1,
        "web/engine/shell.js must have exactly one writer of the canvas backing store's height"
    );
    assert_eq!(
        shim.matches("__crcbl_web_resize").count(),
        1,
        "web/engine/shell.js must report a size to the engine from exactly one place"
    );
    assert_eq!(
        shim.matches(SIZED_THEN_REPORTED).count(),
        1,
        "web/engine/shell.js must size the canvas and then report those same numbers, as \
         `{SIZED_THEN_REPORTED}` — the extent `acquire_next_frame` hands back is only the \
         texture's size because of this"
    );
}

/// **A session's acquires leave one image and one view filed, not one pair per
/// frame it has ever drawn.**
///
/// `getCurrentTexture` hands back a texture the canvas expires by itself, so
/// nothing here was holding GPU memory — but the replayer files it by the index
/// *this* side mints, in a `Map` only a destroy removes from, and this side
/// minted a fresh index every frame. Measured in a browser before the fix, the
/// image and image-view tables climbed by exactly one per rendered frame, in
/// lock step with the replayed-command count, for as long as a demo ran.
///
/// The assertion is the arithmetic a table does: what an acquire files, minus
/// what a destroy removes, over three frames.
#[test]
fn an_acquire_retires_the_pair_the_frame_before_it_took() {
    let (channel, device) = device_on_fresh_channel();
    let surface: SurfaceHandle = Handle::from_bits(1 << 32).expect("a real handle");
    let swapchain = device
        .create_swapchain(&canvas_swapchain_desc(surface, (640, 360)))
        .expect("configuring a canvas needs no reply");

    let frames: Vec<_> = (0..3)
        .map(|_| {
            device
                .acquire_next_frame(swapchain)
                .expect("an acquire needs no reply")
        })
        .collect();

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");

    let destroyed_images: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            crate::Command::DestroyImage { image } => Some(*image),
            _ => None,
        })
        .collect();
    let destroyed_views: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            crate::Command::DestroyImageView { view } => Some(*view),
            _ => None,
        })
        .collect();

    assert_eq!(
        destroyed_images,
        frames[..2]
            .iter()
            .map(|frame| frame.image)
            .collect::<Vec<_>>(),
        "each acquire retires the image the one before it took, in order — and never the one \
         it is handing to the caller"
    );
    assert_eq!(
        destroyed_views,
        frames[..2]
            .iter()
            .map(|frame| frame.view)
            .collect::<Vec<_>>(),
        "and its view, which is a second table with the same problem"
    );

    let acquires = commands
        .iter()
        .filter(|command| command.name() == "AcquireNextFrame")
        .count();
    assert_eq!(acquires, frames.len(), "one acquire per frame, all encoded");
    assert_eq!(
        acquires - destroyed_images.len(),
        1,
        "however many frames a session draws, the replayer is left holding one"
    );
}

/// **Destroying the swapchain retires the frame it last handed out.**
///
/// The pair lives in tables of the replayer's own, which a `DestroySwapchain`
/// does not touch: without this the last frame of every session stays filed for
/// as long as the page does, and a page that opens and closes a canvas
/// repeatedly accumulates one pair per open.
#[test]
fn destroying_a_swapchain_retires_its_last_acquired_pair() {
    let (channel, device) = device_on_fresh_channel();
    let surface: SurfaceHandle = Handle::from_bits(1 << 32).expect("a real handle");
    let swapchain = device
        .create_swapchain(&canvas_swapchain_desc(surface, (640, 360)))
        .expect("configuring a canvas needs no reply");
    let frame = device
        .acquire_next_frame(swapchain)
        .expect("an acquire needs no reply");

    device.destroy_swapchain(swapchain);

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    let tail: Vec<_> = commands
        .iter()
        .rev()
        .take(3)
        .map(crate::Command::name)
        .collect();
    assert_eq!(
        tail,
        ["DestroySwapchain", "DestroyImage", "DestroyImageView"],
        "the frame's two handles are retired, and before the swapchain they came from"
    );
    assert!(
        commands.iter().any(|command| matches!(
            command,
            crate::Command::DestroyImage { image } if *image == frame.image
        )),
        "the image retired is the one the last acquire handed out"
    );
    assert!(
        commands.iter().any(|command| matches!(
            command,
            crate::Command::DestroyImageView { view } if *view == frame.view
        )),
        "and its view"
    );

    // A second acquire on a handle this device no longer knows still encodes,
    // and has nothing to retire — the replayer decides what an unknown
    // swapchain is, and a panic here would make a shutdown race fatal.
    let after = device
        .acquire_next_frame(swapchain)
        .expect("an acquire needs no reply");
    assert_eq!(
        after.extent,
        (0, 0),
        "a swapchain this device has forgotten"
    );
}

/// **The extent an acquired frame carries is the one the *last* configure
/// carried**, never the one the swapchain was created at.
///
/// `crcbl::engine` renders at `AcquiredFrame::extent` rather than at the size it
/// asked for — the swapchain seam's obligation 3 — and a resize reaches this
/// backend only as a `reconfigure_swapchain`. A reconfigure that left the map
/// alone would go on reporting the size the canvas had before the resize, and
/// `suboptimal: false` would insist nothing was wrong while every pass rendered
/// to the wrong viewport.
#[test]
fn the_acquired_extent_is_the_one_last_configured() {
    let (_channel, device) = device_on_fresh_channel();
    let surface: SurfaceHandle = Handle::from_bits(1 << 32).expect("a real handle");

    let swapchain = device
        .create_swapchain(&canvas_swapchain_desc(surface, (640, 360)))
        .expect("configuring a canvas needs no reply");
    assert_eq!(
        device
            .acquire_next_frame(swapchain)
            .expect("an acquire needs no reply")
            .extent,
        (640, 360),
        "a fresh swapchain reports the extent it was created at"
    );

    device
        .reconfigure_swapchain(swapchain, &canvas_swapchain_desc(surface, (800, 450)))
        .expect("reconfiguring a canvas needs no reply");
    let acquired = device
        .acquire_next_frame(swapchain)
        .expect("an acquire needs no reply");
    assert_eq!(
        acquired.extent,
        (800, 450),
        "the reconfigure is what moves the extent every later frame is told"
    );
    assert!(
        !acquired.suboptimal,
        "a canvas is sized by its own width and height, so a configure can never fall behind \
         it and there is nothing to report as suboptimal"
    );
}

// ── a swapchain held to its surface's caps ─────────────────────────────────

/// A device opened through `instance`, so it shares the instance's surfaces.
fn device_from(instance: &WebGpuInstance) -> Box<dyn Device> {
    let mut pending = instance
        .open_device(&DeviceDesc::for_adapter(AdapterId(0)))
        .expect("the request encodes");
    let sequence = pending.sequence().expect("a fresh request waits");
    feed(&instance.channel(), |w| w.device(sequence, &device_caps()));
    pending
        .poll()
        .expect("the poll succeeds")
        .into_device()
        .expect("the device opens on the device reply")
}

/// How many swapchain commands `channel` holds — the create and reconfigure
/// that a refusal must keep off the wire.
fn swapchain_commands(channel: &SharedChannel) -> usize {
    channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode")
        .iter()
        .filter(|command| matches!(command.name(), "CreateSwapchain" | "ReconfigureSwapchain"))
        .count()
}

/// **A swapchain format or composite-alpha mode its surface does not offer is
/// refused on the host, against that surface's own list.**
///
/// The device used to check the extent alone and encode the rest, so a mode
/// `surface_caps` never reported reached `context.configure`, where every
/// other backend refuses it before any work. The two surfaces answer different
/// lists — the canvas the browser's, which composites premultiplied, the
/// offscreen ring only opaque — so the same descriptor is accepted on one and
/// refused on the other, which a check against either fixed list would get
/// wrong for one of them.
///
/// **The accepting arms run first**, so a check refusing everything cannot
/// pass, and the wire is counted after each refusal.
#[test]
fn a_swapchain_its_surface_does_not_offer_is_refused_on_the_host() {
    let instance = opened_instance();
    let channel = instance.channel();
    let canvas = unsafe { instance.create_surface(&SurfaceTarget::Web { canvas_id: 7 }) }
        .expect("a Web canvas surface is reachable");
    let offscreen = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
        .expect("an offscreen surface is reachable");
    let device = device_from(&instance);
    let desc = |surface, format, composite_alpha| SwapchainDesc {
        label: Some("swapchain"),
        surface,
        format,
        extent: (64, 48),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha,
    };

    let on_canvas = device
        .create_swapchain(&desc(
            canvas,
            Format::Rgba8UnormSrgb,
            CompositeAlpha::PreMultiplied,
        ))
        .expect("the browser's canvas answer offers premultiplied alpha");
    device
        .create_swapchain(&desc(
            offscreen,
            Format::Rgba8UnormSrgb,
            CompositeAlpha::Opaque,
        ))
        .expect("an opaque sRGB ring is the offscreen surface's first answer");
    assert_eq!(swapchain_commands(&channel), 2);

    for (case, surface, format, alpha, field) in [
        (
            "a half-float format no canvas offers",
            canvas,
            Format::Rgba16Float,
            CompositeAlpha::Opaque,
            "format",
        ),
        (
            "a mode the browser's canvas answer leaves out",
            canvas,
            Format::Rgba8UnormSrgb,
            CompositeAlpha::PostMultiplied,
            "composite_alpha",
        ),
        (
            "the canvas's premultiplied mode, on a ring that is only opaque",
            offscreen,
            Format::Rgba8UnormSrgb,
            CompositeAlpha::PreMultiplied,
            "composite_alpha",
        ),
    ] {
        let error = device
            .create_swapchain(&desc(surface, format, alpha))
            .expect_err(case);
        let message = format!("{error}");
        assert!(
            message.contains(&format!("SwapchainDesc::{field} is"))
                && message.contains("which this surface does not offer"),
            "{case}: {message}"
        );
        // The reconfigure path, which a resize takes with the same descriptor.
        let error = device
            .reconfigure_swapchain(on_canvas, &desc(surface, format, alpha))
            .expect_err(case);
        assert!(
            format!("{error}").contains("which this surface does not offer"),
            "{case} on reconfigure: {error}"
        );
        assert_eq!(swapchain_commands(&channel), 2, "{case} reached the wire");
    }
}

/// A canvas whose capabilities the browser refused to report refuses its
/// swapchain with that reason, as `surface_caps` answered it — and an
/// offscreen ring on the same device, which the canvas answer does not
/// describe, is still created.
#[test]
fn a_canvas_with_no_reported_caps_refuses_its_swapchain_with_the_reason() {
    let mut open = WebGpuInstanceOpen::start();
    let channel = open.channel();
    feed(&channel, |w| {
        w.adapter(0, &granted_adapter(), &device_caps());
        w.surface_caps_failed(
            1,
            "getPreferredCanvasFormat() answered \"rgba16float\"",
            crate::SurfaceCapsFailure::Backend,
        );
    });
    let Poll::Ready(Ok(instance)) = Pin::new(&mut open).poll(&mut noop_context()) else {
        panic!("a refused canvas query must still open the instance");
    };
    let canvas = unsafe { instance.create_surface(&SurfaceTarget::Web { canvas_id: 7 }) }
        .expect("a Web canvas surface is reachable");
    let offscreen = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
        .expect("an offscreen surface is reachable");
    let device = device_from(&instance);
    let desc = |surface| SwapchainDesc {
        label: Some("swapchain"),
        surface,
        format: Format::Rgba8UnormSrgb,
        extent: (64, 48),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };

    device
        .create_swapchain(&desc(offscreen))
        .expect("the offscreen ring does not depend on the canvas answer");
    let error = device
        .create_swapchain(&desc(canvas))
        .expect_err("a canvas the browser described nothing about");
    assert!(format!("{error}").contains("rgba16float"), "{error}");
    assert_eq!(swapchain_commands(&channel), 1);
}
