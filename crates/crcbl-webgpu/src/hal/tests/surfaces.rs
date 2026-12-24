//! Surface creation, destruction, and capability query tests.

use crcbl_core::SurfaceTarget;
use crcbl_hal::{HalError, Instance};

use crate::decode_stream;

use super::*;

// ── (b) surface caps ───────────────────────────────────────────────────────

#[test]
fn surface_caps_answers_the_fetched_canvas_caps_synchronously() {
    let instance = opened_instance();
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Web { canvas_id: 7 }) }
        .expect("a Web canvas surface is reachable");

    // No reply is fed *here*: the answer crossed during the open, and the call
    // itself must not need a frame.
    let caps = instance
        .surface_caps(surface, AdapterId(0))
        .expect("the caps fetched during the open");
    assert_eq!(
        caps.formats,
        vec![
            Format::Rgba8UnormSrgb,
            Format::Bgra8UnormSrgb,
            Format::Rgba8Unorm,
            Format::Bgra8Unorm,
        ]
    );
    assert_eq!(caps.present_modes, vec![PresentMode::Fifo]);
    assert_eq!(
        caps.composite_alpha,
        vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied]
    );
    assert_eq!((caps.min_image_count, caps.max_image_count), (2, 2));
    assert_eq!(caps.current_extent, None);
}

/// **The canvas caps lead with the sRGB counterpart of the format the browser
/// said it prefers**, and the browser's own answer still leads the pair a canvas
/// can be configured with.
///
/// Two separate claims, and both are load-bearing.
/// [`SurfaceCaps::preferred_format`](crcbl_hal::SurfaceCaps::preferred_format)
/// takes the first sRGB entry, so what the engine asks for is that counterpart —
/// every pass above the seam writes display-referred values and leaves the encode
/// to the hardware, so a linear target presents a transfer function too dark. And
/// a `GPUCanvasContext` configured with anything but
/// `navigator.gpu.getPreferredCanvasFormat()` makes the browser insert a
/// full-canvas copy on every present, which it warns about and every visitor pays
/// for the life of the page — so the base format the page configures has to stay
/// the browser's. The two are not in tension: `viewFormats` is what lets one
/// canvas be configured `rgba8unorm` and viewed `rgba8unorm-srgb`.
///
/// Red while the canvas branch answered a constant: the constant led with
/// `Bgra8Unorm`, and `getPreferredCanvasFormat()` is `"rgba8unorm"` on Chromium
/// under Linux and on every Apple device. Red again while it offered nothing
/// sRGB at all, which is the frame the demo site shipped.
#[test]
fn canvas_caps_lead_with_the_format_the_browser_prefers() {
    let mut open = WebGpuInstanceOpen::start();
    let channel = open.channel();
    // Sequence 0 is the enumeration and 1 the capability query: `start` encodes
    // them in that order on a fresh channel.
    feed(&channel, |w| {
        w.adapter(0, &granted_adapter(), &device_caps());
        w.surface_caps(1, &browser_canvas_caps());
    });
    let Poll::Ready(Ok(instance)) = Pin::new(&mut open).poll(&mut noop_context()) else {
        panic!("both replies are fed, so the open future must settle to an instance");
    };

    let canvas = unsafe { instance.create_surface(&SurfaceTarget::Web { canvas_id: 7 }) }
        .expect("a Web canvas surface is reachable");
    let caps = instance
        .surface_caps(canvas, AdapterId(0))
        .expect("the browser answered the capability query");
    assert_eq!(
        caps.formats,
        vec![
            Format::Rgba8UnormSrgb,
            Format::Bgra8UnormSrgb,
            Format::Rgba8Unorm,
            Format::Bgra8Unorm,
        ],
        "the canvas reports the sRGB counterparts first and the two configurable \
         formats behind them, the browser's preference leading each pair",
    );
    assert_eq!(
        caps.preferred_format(),
        Some(Format::Rgba8UnormSrgb),
        "what the engine asks for is the sRGB view of what the browser prefers",
    );
    assert_eq!(
        caps.formats
            .iter()
            .find(|format| !format.is_srgb())
            .copied(),
        Some(Format::Rgba8Unorm),
        "and the first format a canvas can actually be CONFIGURED with is still \
         the browser's own, which is what costs no copy per present",
    );
}

/// **Both surfaces offer an sRGB format, and they are still two different
/// answers.**
///
/// Every pass above the seam writes display-referred values and leaves the encode
/// to the hardware, so both branches have to hand
/// [`SurfaceCaps::preferred_format`](crcbl_hal::SurfaceCaps::preferred_format)
/// something sRGB or the frame is never encoded — the ring by *being* allocated
/// in it, the canvas by being configured in the base format and viewed through
/// the counterpart. That leaves the two format lists agreeing whenever the
/// browser prefers `rgba8unorm`, which is Chromium under Linux and every Apple
/// device, so **the format list is no longer what tells the branches apart** and
/// this test keys on `composite_alpha` instead: only a canvas has a
/// `GPUCanvasConfiguration.alphaMode` to offer `PreMultiplied` from.
///
/// Red the moment either branch takes the other's caps whole.
#[test]
fn both_surfaces_are_offered_an_srgb_format_and_still_answer_differently() {
    let instance = opened_instance();
    let offscreen = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
        .expect("an offscreen surface is reachable");
    let canvas = unsafe { instance.create_surface(&SurfaceTarget::Web { canvas_id: 7 }) }
        .expect("a Web canvas surface is reachable");

    let offscreen_caps = instance
        .surface_caps(offscreen, AdapterId(0))
        .expect("the offscreen caps");
    assert_eq!(
        offscreen_caps.formats,
        vec![
            Format::Rgba8UnormSrgb,
            Format::Bgra8UnormSrgb,
            Format::Rgba8Unorm,
            Format::Bgra8Unorm,
        ],
        "the offscreen ring lists its sRGB formats first",
    );
    assert_eq!(
        offscreen_caps.preferred_format(),
        Some(Format::Rgba8UnormSrgb),
        "the engine asks for what preferred_format picks, and a golden image \
         wants a display-referred frame",
    );

    let canvas_caps = instance
        .surface_caps(canvas, AdapterId(0))
        .expect("the canvas caps");
    assert_eq!(
        canvas_caps.formats,
        vec![
            Format::Rgba8UnormSrgb,
            Format::Bgra8UnormSrgb,
            Format::Rgba8Unorm,
            Format::Bgra8Unorm,
        ],
        "a canvas reports the sRGB views it can be given ahead of the two \
         formats GPUCanvasContext.configure actually takes",
    );
    assert_eq!(
        canvas_caps.composite_alpha,
        vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied],
        "a canvas has an alphaMode and offers both spellings of it",
    );
    assert_eq!(
        offscreen_caps.composite_alpha,
        vec![CompositeAlpha::Opaque],
        "an offscreen ring has no alphaMode at all — its textures are opaque \
         render targets read straight back",
    );
    assert_ne!(
        canvas_caps, offscreen_caps,
        "the two answers must not collapse into one, whatever the format lists \
         happen to agree on",
    );
}

/// The kind is per surface, so destroying the offscreen one must not leave a
/// later canvas surface answering the ring's caps — the handle pool never
/// repeats a value, but the list would still match on a stale entry if nothing
/// removed it.
///
/// Keyed on `composite_alpha` for the reason
/// [`both_surfaces_are_offered_an_srgb_format_and_still_answer_differently`] is:
/// the two format lists agree under a browser that prefers `rgba8unorm`, so a
/// check on `formats` here would pass whether the handle was forgotten or not.
#[test]
fn destroying_an_offscreen_surface_forgets_that_it_was_offscreen() {
    let instance = opened_instance();
    let offscreen = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
        .expect("an offscreen surface is reachable");
    assert_eq!(
        instance
            .surface_caps(offscreen, AdapterId(0))
            .expect("the offscreen caps")
            .composite_alpha,
        vec![CompositeAlpha::Opaque],
    );

    instance.destroy_surface(offscreen);
    assert_eq!(
        instance
            .surface_caps(offscreen, AdapterId(0))
            .expect("caps for a destroyed handle")
            .composite_alpha,
        vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied],
        "a handle this instance no longer holds falls back to the canvas answer",
    );
}

#[test]
fn create_surface_refuses_a_pointer_target() {
    let instance = opened_instance();
    // A pointer-carrying target — its `NonNull` never crosses the wasm boundary,
    // so it is the one shape this seam refuses outright. `dangling` is never
    // dereferenced; the refusal is decided from the variant alone.
    let target = SurfaceTarget::AppKit {
        layer: core::ptr::NonNull::<core::ffi::c_void>::dangling(),
        transparent: false,
    };
    let refused = unsafe { instance.create_surface(&target) };
    assert!(
        matches!(refused, Err(HalError::Unsupported { .. })),
        "only a Web canvas or an Offscreen surface is reachable on the stream"
    );
}

#[test]
fn create_surface_encodes_an_offscreen_surface_command() {
    let instance = opened_instance();
    let channel = instance.channel();
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
        .expect("an offscreen surface is reachable");

    let commands = channel
        .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
        .expect("the channel is not borrowed")
        .expect("the writer's own bytes decode");
    assert_eq!(
        commands.last().map(crate::Command::name),
        Some("CreateOffscreenSurface"),
        "the offscreen target encodes a CreateOffscreenSurface command",
    );
    let Some(crate::Command::CreateOffscreenSurface { surface: encoded }) = commands.last() else {
        panic!("the last command is a CreateOffscreenSurface");
    };
    assert_eq!(*encoded, surface, "the command names the allocated surface");
}
