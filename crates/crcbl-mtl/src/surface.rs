//! Metal surfaces: the layer and offscreen targets, their capabilities and
//! the instance verbs.

use crcbl_core::SurfaceTarget;
use crcbl_hal::{
    AdapterId,
    CompositeAlpha,
    Format,
    HalError,
    PresentMode,
    SurfaceCaps,
    SurfaceHandle,
};
use objc2::ClassType;
use objc2::rc::Retained;
use objc2_foundation::NSObjectProtocol;
use objc2_quartz_core::CAMetalLayer;

use crate::alpha;
use crate::device::{
    Owned,
    lookup,
    owned,
};
use crate::instance::MetalInstance;

/// What a [`SurfaceHandle`] names.
pub(crate) enum SurfaceKind {
    /// A `CAMetalLayer` the shell created and still owns. Retained, so the
    /// obligation that a swapchain outlive its surface *handle* is discharged
    /// by reference counting — see [`SurfaceEntry`].
    Layer {
        /// The layer.
        layer: Retained<CAMetalLayer>,
        /// [`SurfaceTarget::AppKit`]'s `transparent`: the shell made this
        /// layer non-opaque, so the surface offers premultiplied alpha. See
        /// [`alpha`].
        transparent: bool,
    },
    /// No window system at all.
    Offscreen,
}

impl core::fmt::Debug for SurfaceKind {
    /// A `CAMetalLayer`'s own `description` is long and would put a pointer in
    /// every log line, so only which kind of surface this is gets printed.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Layer {
                transparent: false, ..
            } => "Layer",
            Self::Layer {
                transparent: true, ..
            } => "Layer (transparent)",
            Self::Offscreen => "Offscreen",
        })
    }
}

/// A surface, and the instance that issued it.
///
/// # Obligation 2 costs nothing here
///
/// `crcbl-hal`'s [`device`](crcbl_hal::device) obligation 2 requires a backend
/// to invalidate a surface handle immediately on
/// [`destroy_surface`](crcbl_hal::Instance::destroy_surface) while **deferring**
/// the underlying driver object until the last swapchain on it is gone, because
/// `vkDestroySurfaceKHR` with a live swapchain is undefined behaviour.
/// `crcbl-vk` needs a reference count and a zombie list for that.
///
/// This backend needs neither. The object is a `CAMetalLayer`, every swapchain
/// holds its own `Retained` clone of it, and Objective-C reference counting *is*
/// the deferral: dropping this entry releases one reference and the layer stays
/// alive while any swapchain still names it. The handle dies when the caller
/// says so; the object dies when it is safe.
#[derive(Debug)]
pub(crate) struct SurfaceEntry {
    pub(crate) owner: u64,
    pub(crate) kind: SurfaceKind,
}

owned!(SurfaceEntry);

/// The most drawables a `CAMetalLayer` will vend.
///
/// Apple documents `maximumDrawableCount` as accepting 2 or 3 and raising
/// otherwise, so this is an API constant rather than a device one — the same
/// class of fact as
/// [`MAX_SAMPLER_ANISOTROPY`](crate::device::MAX_SAMPLER_ANISOTROPY).
pub(crate) const MAX_LAYER_DRAWABLES: u32 = 3;

/// The fewest drawables a `CAMetalLayer` will vend. See
/// [`MAX_LAYER_DRAWABLES`].
pub(crate) const MIN_LAYER_DRAWABLES: u32 = 2;

/// The most images the offscreen ring will allocate. The same ceiling
/// `crcbl-vk`'s ring uses, so a caller asking for one image count gets the same
/// ring on both backends.
const MAX_OFFSCREEN_IMAGES: u32 = 8;

/// The formats a `CAMetalLayer` is offered, best first.
///
/// See `swapchain.rs`'s module docs: sRGB leads so
/// [`SurfaceCaps::preferred_format`] picks it, and the RGBA8 pair is absent
/// because Core Animation does not accept it.
const LAYER_FORMATS: &[Format] = &[
    Format::Bgra8UnormSrgb,
    Format::Bgra8Unorm,
    Format::Rgba16Float,
];

/// The formats the offscreen ring is offered, best first.
///
/// Deliberately the same list `crcbl-vk`'s `offscreen_surface_caps` offers, so a
/// golden-image test that picks a format on one backend picks the same one on
/// the other.
const OFFSCREEN_FORMATS: &[Format] = &[
    Format::Rgba8UnormSrgb,
    Format::Bgra8UnormSrgb,
    Format::Rgba8Unorm,
    Format::Bgra8Unorm,
    Format::Rgba16Float,
];

/// What a `CAMetalLayer` supports.
///
/// `present_modes` is `[Fifo, Immediate]` because those are the two
/// `displaySyncEnabled` expresses. [`PresentMode::Mailbox`] is **absent** rather
/// than aliased onto `Immediate`: mailbox promises no tearing and
/// `displaySyncEnabled = false` tears. [`PresentMode::FifoRelaxed`] has no Metal
/// spelling at all.
///
/// `composite_alpha` is [`alpha::layer_composite_alpha`]'s: premultiplied beside
/// opaque for a transparent window's layer, opaque alone otherwise.
/// `CALayer::setOpaque:` is the knob, set from the descriptor on every
/// configure.
#[must_use]
pub(crate) fn layer_surface_caps(layer: &CAMetalLayer, transparent: bool) -> SurfaceCaps {
    SurfaceCaps {
        formats: LAYER_FORMATS.to_vec(),
        present_modes: vec![PresentMode::Fifo, PresentMode::Immediate],
        composite_alpha: alpha::layer_composite_alpha(transparent),
        min_image_count: MIN_LAYER_DRAWABLES,
        max_image_count: MAX_LAYER_DRAWABLES,
        current_extent: layer_extent(layer),
    }
}

/// The capabilities an offscreen "surface" reports.
///
/// There is no window system to ask, so this is a statement of what the ring
/// supports rather than a query. `current_extent` is `None` because — exactly
/// like Wayland — nothing here has an opinion about the size.
#[must_use]
pub(crate) fn offscreen_surface_caps() -> SurfaceCaps {
    SurfaceCaps {
        formats: OFFSCREEN_FORMATS.to_vec(),
        present_modes: vec![PresentMode::Fifo, PresentMode::Immediate],
        composite_alpha: vec![CompositeAlpha::Opaque],
        min_image_count: 1,
        max_image_count: MAX_OFFSCREEN_IMAGES,
        current_extent: None,
    }
}

/// The layer's own idea of its size in pixels, or `None` when it has none yet.
///
/// **Obligation 4's cross-check, and never the source of truth.** A
/// `CAMetalLayer` reports `drawableSize` in device pixels — Core Animation
/// derives it from `bounds × contentsScale` until something sets it — so unlike
/// Wayland there genuinely is a number here. It is still only a cross-check: a
/// zero or non-finite size is the layer saying "not laid out yet", which is the
/// absence of a value rather than a size of zero, and is reported as `None`
/// rather than passed through the way Vulkan's `0xFFFFFFFF` sentinel must not
/// be.
fn layer_extent(layer: &CAMetalLayer) -> Option<(u32, u32)> {
    let size = layer.drawableSize();
    Some((to_pixels(size.width)?, to_pixels(size.height)?))
}

/// One axis of a `CGSize` as a pixel count, or `None` if it is not one.
fn to_pixels(value: f64) -> Option<u32> {
    if !value.is_finite() || value < 1.0 {
        return None;
    }
    Some(value.min(f64::from(u32::MAX)) as u32)
}

impl MetalInstance {
    /// Creates a surface from a shell's native handles.
    ///
    /// # Safety
    ///
    /// The caller's obligations are
    /// [`Instance::create_surface`](crcbl_hal::Instance::create_surface)'s, and
    /// the one that does work here is the first: for
    /// [`SurfaceTarget::AppKit`] the pointer must name a live `CAMetalLayer *`.
    /// This retains it, which is a message send, so a pointer that is not an
    /// Objective-C object at all is undefined behaviour no check inside this
    /// function could catch.
    ///
    /// What *is* checked, immediately afterwards, is that the object is a
    /// `CAMetalLayer` rather than some other layer or an `NSView` — the mistake
    /// a shell is actually likely to make — which produces an `Err` instead of
    /// an Objective-C raise later at `nextDrawable`.
    pub(crate) unsafe fn create_surface_impl(
        &self,
        target: &SurfaceTarget,
    ) -> Result<SurfaceHandle, HalError> {
        let kind = match *target {
            SurfaceTarget::AppKit { layer, transparent } => {
                // SAFETY: the trait's contract puts this on the caller — the
                // pointer names a live `CAMetalLayer *` that outlives both this
                // surface and every swapchain on it. Nothing in this crate can
                // check that; only the shell that made the layer knows.
                // `Retained::retain` takes the reference the surface then owns,
                // which is what makes "outlives the surface" satisfiable at all
                // rather than a rule someone has to follow.
                let retained = unsafe { Retained::retain(layer.as_ptr().cast::<CAMetalLayer>()) };
                let Some(layer) = retained else {
                    return Err(HalError::InvalidDescriptor(
                        "SurfaceTarget::AppKit named a layer that could not be retained"
                            .to_string(),
                    ));
                };
                if !layer.isKindOfClass(CAMetalLayer::class()) {
                    return Err(HalError::InvalidDescriptor(
                        "SurfaceTarget::AppKit must name a CAMetalLayer; this object is some \
                         other class, and Metal would raise on it at the first nextDrawable"
                            .to_string(),
                    ));
                }
                SurfaceKind::Layer { layer, transparent }
            }
            SurfaceTarget::Offscreen => SurfaceKind::Offscreen,
            SurfaceTarget::Wayland { .. } | SurfaceTarget::Xcb { .. } => {
                return Err(Self::not_yet(
                    "Wayland and X11 surfaces — Metal is macOS's window system, not Linux's",
                ));
            }
            SurfaceTarget::Win32 { .. } => {
                return Err(Self::not_yet("Win32 surfaces — that is the DX12 backend's"));
            }
            SurfaceTarget::Web { .. } => {
                return Err(Self::not_yet(
                    "canvas surfaces — a canvas is crcbl-webgpu's target, not Metal's",
                ));
            }
        };

        let row = self.inner.surfaces().insert(SurfaceEntry {
            owner: self.inner.id,
            kind,
        });
        let handle: SurfaceHandle = crate::device::stamp(&*self.inner, row);
        crcbl_core::log::debug!(
            "crcbl-mtl: created a {} surface {handle:?}",
            target.platform_name()
        );
        Ok(handle)
    }

    /// Drops this instance's reference to a surface.
    ///
    /// The handle dies here; the `CAMetalLayer` dies when the last swapchain
    /// holding a clone of it is destroyed. See [`SurfaceEntry`] for why that
    /// needs no deletion queue.
    pub(crate) fn destroy_surface_impl(&self, surface: SurfaceHandle) {
        let mut surfaces = self.inner.surfaces();
        crate::device::take_owned(&mut surfaces, surface, &*self.inner);
    }

    /// What `surface` supports on `adapter`.
    ///
    /// # Errors
    ///
    /// [`HalError::NoSuchAdapter`] for an unknown adapter, or
    /// [`HalError::InvalidHandle`] / [`HalError::ForeignObject`] for a surface
    /// this instance did not issue.
    pub(crate) fn surface_caps_impl(
        &self,
        surface: SurfaceHandle,
        adapter: AdapterId,
    ) -> Result<SurfaceCaps, HalError> {
        // The adapter first, because an unknown one is a distinct contract from
        // a stale surface and must not be reported as the other.
        if !self
            .inner
            .adapters
            .iter()
            .any(|record| record.info.id == adapter)
        {
            return Err(HalError::NoSuchAdapter(adapter.0));
        }
        let surfaces = self.inner.surfaces();
        let entry = lookup(&surfaces, "surface", surface, &*self.inner)?;
        // **Every Metal device on a Mac can drive a `CAMetalLayer`.** Presenting
        // is `setDevice:` plus `nextDrawable`; there is no per-device support
        // query in the API and no queue family to find one on. So the
        // [`HalError::Unsupported`] branch the trait requires for a
        // non-presentable adapter is unreachable on this backend — and neither
        // list below is ever empty, which is the failure the trait calls out by
        // name. (`preferredDevice` names the GPU driving the layer's display and
        // is a *performance* answer, not a capability one; reporting a
        // non-preferred adapter as unsupported would refuse a pairing that
        // works.)
        Ok(match &entry.kind {
            SurfaceKind::Layer { layer, transparent } => layer_surface_caps(layer, *transparent),
            SurfaceKind::Offscreen => offscreen_surface_caps(),
        })
    }
}

#[cfg(test)]
pub(crate) mod caps_tests;
