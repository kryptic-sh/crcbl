//! Vulkan window-system and offscreen surfaces: [`SurfaceEntry`],
//! [`Surfaces`], capability mapping and the surface methods of
//! [`VkInstance`].

#[cfg(target_os = "windows")]
use std::sync::Arc;
use std::sync::MutexGuard;

use ash::vk;

use crcbl_core::{
    Pool,
    SurfaceTarget,
};
#[cfg(doc)]
use crcbl_hal::Instance;
use crcbl_hal::{
    AdapterId,
    BackendKind,
    CompositeAlpha,
    Format,
    HalError,
    PresentMode,
    SurfaceCaps,
    SurfaceHandle,
};

use crate::conv;
use crate::instance::{
    InstanceInner,
    VkInstance,
};

/// A live `VkSurfaceKHR` and the bookkeeping obligation 2 requires.
#[derive(Debug)]
pub(crate) struct SurfaceEntry {
    pub(crate) raw: vk::SurfaceKHR,
    /// Instance that created it. Surfaces are checked against the *instance*
    /// id, so any device from that instance may use them.
    owner: u64,
    /// Which `SurfaceTarget` variant it came from, for logs.
    platform: &'static str,
    /// A Win32 window's address, for
    /// [`Instance::display_adapter`]; zero for every other target, which
    /// names no `HWND`.
    hwnd: usize,
    /// A Wayland or Xcb target's `main_device`, the `dev_t` of the GPU the
    /// compositor composites on or the X server renders on, for
    /// [`Instance::display_adapter`]; `None` for every other target.
    main_device: Option<u64>,
    /// Swapchains still configured on it. `vkDestroySurfaceKHR` with a live
    /// swapchain is undefined behaviour in the driver, so the object outlives
    /// the handle by exactly this count.
    swapchains: usize,
    /// A transparent Win32 window's DirectComposition tree, which its
    /// swapchain presents through instead of a `VkSurfaceKHR` (`raw` is null);
    /// see `crate::composed`. Shared with each swapchain's presenter, so a
    /// swapchain outlives its surface handle as obligation 2 permits.
    #[cfg(target_os = "windows")]
    composition: Option<Arc<crcbl_dcomp::Composition>>,
}

/// The surface table, plus the surfaces whose handle is dead but whose driver
/// object is not.
///
/// Obligation 2b — defer `vkDestroySurfaceKHR` until the last swapchain on the
/// surface is gone — lives here as **pure bookkeeping**, separately from the
/// driver call it decides on. That split is what makes it testable at all: the
/// only surface this crate's e2e suite can create is
/// [`SurfaceTarget::Offscreen`], which
/// has no driver object to defer, so a headless run cannot reach the case whose
/// failure mode is undefined behaviour rather than a wrong error code.
#[derive(Debug, Default)]
pub(crate) struct Surfaces {
    pub(crate) live: Pool<SurfaceEntry>,
    /// Destroyed by the caller, still referenced by a swapchain. See
    /// `crcbl-hal`'s obligation 2: "the handle dies when the caller says so,
    /// the object dies when it is safe".
    pub(crate) zombies: Vec<SurfaceEntry>,
}

impl Surfaces {
    /// Issues a handle for an entry this instance just inserted, tagged with
    /// the instance that owns it.
    ///
    /// The tag is what makes obligation 3 checkable at all here. Every
    /// instance's surface pool is its own, so two `VkInstance`s hand out
    /// *identical* bits — index 0, generation 1, both of them — and an untagged
    /// lookup in the other one's pool then resolves to a real, wrong surface
    /// with a matching `owner`. It did: instance A accepted instance B's handle
    /// in `surface_caps` and freed its own surface when given it to destroy.
    fn insert(&mut self, entry: SurfaceEntry) -> SurfaceHandle {
        let owner = entry.owner;
        let slot = self.live.insert(entry);
        crate::device::stamp(crate::device::owner_tag(owner), slot, "surface")
    }

    /// Decodes a handle into this instance's own pool index, or says why it is
    /// not one of ours.
    fn local(
        &self,
        surface: SurfaceHandle,
        owner: u64,
    ) -> Result<crcbl_core::Handle<SurfaceEntry>, HalError> {
        let tag = crate::device::handle_tag(surface);
        if tag == crate::device::owner_tag(owner) {
            return Ok(crate::device::untag(surface));
        }
        // Tag zero was never issued by any instance — a hand-made handle, or
        // one whose pool index overflowed the tagged range.
        Err(if tag == 0 {
            HalError::invalid_handle("surface", surface)
        } else {
            HalError::ForeignObject {
                kind: "surface",
                bits: surface.to_bits(),
            }
        })
    }

    /// Resolves a handle against `owner`, per obligation 3.
    fn raw(&self, surface: SurfaceHandle, owner: u64) -> Result<vk::SurfaceKHR, HalError> {
        self.entry(surface, owner).map(|entry| entry.raw)
    }

    /// [`raw`](Self::raw)'s lookup, handing back the whole entry.
    fn entry(&self, surface: SurfaceHandle, owner: u64) -> Result<&SurfaceEntry, HalError> {
        let local = self.local(surface, owner)?;
        match self.live.get(local) {
            Some(entry) if entry.owner == owner => Ok(entry),
            Some(_) => Err(HalError::ForeignObject {
                kind: "surface",
                bits: surface.to_bits(),
            }),
            None => Err(HalError::invalid_handle("surface", surface)),
        }
    }

    /// Notes that a swapchain now references `surface`.
    ///
    /// An offscreen surface — which has no driver object — is deliberately not
    /// counted. Counting it would leave a zombie nothing could ever release,
    /// because [`Surfaces::release`] is keyed on the raw handle and every
    /// offscreen surface's is null.
    fn retain(&mut self, surface: SurfaceHandle, owner: u64) -> Result<(), HalError> {
        let local = self.local(surface, owner)?;
        match self.live.get_mut(local) {
            Some(entry) if entry.owner == owner => {
                if entry.raw != vk::SurfaceKHR::null() {
                    entry.swapchains += 1;
                }
                Ok(())
            }
            Some(_) => Err(HalError::ForeignObject {
                kind: "surface",
                bits: surface.to_bits(),
            }),
            None => Err(HalError::invalid_handle("surface", surface)),
        }
    }

    /// Notes that a swapchain no longer references `raw`.
    ///
    /// Returns the driver object the caller must now destroy: `Some` only when
    /// this was the last swapchain on a surface whose *handle* the caller has
    /// already let go.
    fn release(&mut self, raw: vk::SurfaceKHR) -> Option<vk::SurfaceKHR> {
        if raw == vk::SurfaceKHR::null() {
            return None;
        }
        for (_, entry) in self.live.iter_mut() {
            if entry.raw == raw {
                entry.swapchains = entry.swapchains.saturating_sub(1);
                return None;
            }
        }
        let index = self
            .zombies
            .iter()
            .position(|entry| entry.raw == raw && entry.swapchains > 0)?;
        self.zombies[index].swapchains -= 1;
        if self.zombies[index].swapchains == 0 {
            return Some(self.zombies.swap_remove(index).raw);
        }
        None
    }

    /// Invalidates `surface`'s handle immediately, per obligation 2.
    ///
    /// Returns the driver object to destroy *now*, or `None` when a swapchain
    /// still references it and the object must outlive the handle.
    fn destroy(&mut self, surface: SurfaceHandle, owner: u64) -> Option<vk::SurfaceKHR> {
        // Only this instance's surfaces: another instance's handle carries a
        // different tag and, before it did, collided on bits and freed this
        // instance's own surface instead.
        let local = self.local(surface, owner).ok()?;
        if !self
            .live
            .get(local)
            .is_some_and(|entry| entry.owner == owner)
        {
            return None;
        }
        let entry = self.live.remove(local)?;
        if entry.swapchains == 0 {
            return Some(entry.raw);
        }
        // Obligation 2: the handle is dead now, the object is not.
        crcbl_core::log::debug!(
            "crcbl-vk: {} surface handle destroyed with {} swapchain(s) still on it; \
             deferring the driver object",
            entry.platform,
            entry.swapchains
        );
        self.zombies.push(entry);
        None
    }
}

impl InstanceInner {
    pub(crate) fn surfaces(&self) -> MutexGuard<'_, Surfaces> {
        self.surfaces
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Resolves a surface handle against *this* instance, per obligation 3.
    pub(crate) fn surface_raw(&self, surface: SurfaceHandle) -> Result<vk::SurfaceKHR, HalError> {
        self.surfaces().raw(surface, self.id)
    }

    /// Notes that a swapchain now references `surface`.
    pub(crate) fn retain_surface(&self, surface: SurfaceHandle) -> Result<(), HalError> {
        self.surfaces().retain(surface, self.id)
    }

    /// A transparent Win32 surface's composition and window, or `None` for
    /// every other surface.
    #[cfg(target_os = "windows")]
    pub(crate) fn surface_composition(
        &self,
        surface: SurfaceHandle,
    ) -> Result<Option<crate::composed::ComposedSurface>, HalError> {
        let surfaces = self.surfaces();
        let entry = surfaces.entry(surface, self.id)?;
        Ok(entry.composition.as_ref().and_then(|composition| {
            core::ptr::NonNull::new(entry.hwnd as *mut core::ffi::c_void)
                .map(|hwnd| (Arc::clone(composition), hwnd))
        }))
    }

    /// Notes that a swapchain no longer references `raw`, destroying the driver
    /// object if that was the last one and the caller has already let the
    /// handle go.
    pub(crate) fn release_surface(&self, raw: vk::SurfaceKHR) {
        // The lock is dropped before the driver call, not held across it: the
        // decision and the destruction are deliberately separate steps.
        let orphaned = self.surfaces().release(raw);
        if let Some(raw) = orphaned {
            self.destroy_surface_object(raw);
        }
    }

    pub(crate) fn destroy_surface_object(&self, raw: vk::SurfaceKHR) {
        // An offscreen "surface" has no driver object at all — see
        // `crate::swapchain`. Nothing to destroy, and nothing to defer.
        if raw == vk::SurfaceKHR::null() {
            return;
        }
        let Some(surface_ext) = self.surface_ext.as_ref() else {
            return;
        };
        // SAFETY: `raw` came from this instance's `vkCreate*SurfaceKHR`, it has
        // not been destroyed before (each path removes its entry first), and
        // every swapchain configured on it has already been destroyed —
        // which is the whole reason this call is deferred.
        unsafe { surface_ext.destroy_surface(raw, None) };
    }
}

impl VkInstance {
    /// # Safety
    ///
    /// Same as [`Instance::create_surface`](crcbl_hal::Instance::create_surface):
    /// any raw window-system pointers in `target` must name live objects of
    /// the expected kinds and outlive the returned surface.
    pub(crate) unsafe fn create_surface_impl(
        &self,
        target: &SurfaceTarget,
    ) -> Result<SurfaceHandle, HalError> {
        let unsupported = |what| {
            Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what,
            })
        };
        let mut hwnd = 0;
        let mut main_device = None;
        #[cfg(target_os = "windows")]
        let mut composition = None;
        let raw = match *target {
            // Transparency changes nothing about the surface on Wayland or X11:
            // the swapchain's composite alpha is the whole of it, chosen from
            // what `surface_caps` reports.
            SurfaceTarget::Wayland {
                display,
                surface,
                transparent: _,
                main_device: device,
            } => {
                main_device = device;
                let Some(ext) = self.inner.wayland_ext.as_ref() else {
                    return unsupported("VK_KHR_wayland_surface is not available");
                };
                let info = vk::WaylandSurfaceCreateInfoKHR::default()
                    .display(display.as_ptr())
                    .surface(surface.as_ptr());
                // SAFETY: the trait's contract puts this on the caller — the
                // two pointers name a live `wl_display*` and `wl_surface*` of
                // exactly those kinds, and both outlive the surface returned
                // here. Nothing in this crate can check that; only the shell
                // that created the window knows.
                unsafe { ext.create_wayland_surface(&info, None) }
                    .map_err(|error| conv::hal_error("vkCreateWaylandSurfaceKHR", error))?
            }
            SurfaceTarget::Xcb {
                connection,
                window,
                visual_id: _,
                transparent: _,
                main_device: device,
            } => {
                main_device = device;
                let Some(ext) = self.inner.xcb_ext.as_ref() else {
                    return unsupported("VK_KHR_xcb_surface is not available");
                };
                let info = vk::XcbSurfaceCreateInfoKHR::default()
                    .connection(connection.as_ptr())
                    .window(window);
                // SAFETY: as for Wayland — the caller promises `connection` is
                // a live `xcb_connection_t*` and `window` a live XID on it, and
                // that both outlive the surface.
                unsafe { ext.create_xcb_surface(&info, None) }
                    .map_err(|error| conv::hal_error("vkCreateXcbSurfaceKHR", error))?
            }
            // No window system at all: the "surface" is a token, and the
            // swapchain built on it is a ring of plain images. See
            // `crate::swapchain`.
            SurfaceTarget::Offscreen => vk::SurfaceKHR::null(),
            SurfaceTarget::Win32 {
                hinstance,
                hwnd: window,
                transparent,
            } => {
                hwnd = window.as_ptr() as usize;
                // A transparent window shows only a DirectComposition visual,
                // so its swapchain presents through one rather than through a
                // `VkSurfaceKHR`: see `crate::composed`. Before the extension
                // check, because `VK_KHR_win32_surface` plays no part in it.
                #[cfg(target_os = "windows")]
                if transparent {
                    composition = Some(Arc::new(crcbl_dcomp::Composition::for_raw_window(window)?));
                }
                // Off Windows there is no DirectComposition, so the refusal
                // stands, and before the extension check, so the answer is the
                // same on a loader without `VK_KHR_win32_surface`.
                #[cfg(not(target_os = "windows"))]
                if let Some(what) = win32_refusal(transparent) {
                    return unsupported(what);
                }
                #[cfg(target_os = "windows")]
                let composed = composition.is_some();
                #[cfg(not(target_os = "windows"))]
                let composed = false;
                if composed {
                    vk::SurfaceKHR::null()
                } else {
                    let Some(ext) = self.inner.win32_ext.as_ref() else {
                        return unsupported("VK_KHR_win32_surface is not available");
                    };
                    let info = vk::Win32SurfaceCreateInfoKHR::default()
                        .hinstance(hinstance.as_ptr() as vk::HINSTANCE)
                        .hwnd(window.as_ptr() as vk::HWND);
                    // SAFETY: as for Wayland — the caller promises `hinstance`
                    // is the module that registered `hwnd`'s class and `hwnd`
                    // a live window, and that both outlive the surface.
                    unsafe { ext.create_win32_surface(&info, None) }
                        .map_err(|error| conv::hal_error("vkCreateWin32SurfaceKHR", error))?
                }
            }
            SurfaceTarget::AppKit { .. } => return unsupported("AppKit surfaces land at P14"),
            SurfaceTarget::Web { .. } => {
                return unsupported("a canvas is crcbl-webgpu's target, not Vulkan's");
            }
        };

        let handle: SurfaceHandle = self.inner.surfaces().insert(SurfaceEntry {
            raw,
            owner: self.inner.id,
            platform: target.platform_name(),
            hwnd,
            main_device,
            swapchains: 0,
            #[cfg(target_os = "windows")]
            composition,
        });
        crcbl_core::log::debug!(
            "crcbl-vk: created a {} surface {:?}",
            target.platform_name(),
            handle
        );
        Ok(handle)
    }

    pub(crate) fn destroy_surface_impl(&self, surface: SurfaceHandle) {
        let now = self.inner.surfaces().destroy(surface, self.inner.id);
        if let Some(raw) = now {
            self.inner.destroy_surface_object(raw);
        }
    }

    pub(crate) fn surface_caps_impl(
        &self,
        surface: SurfaceHandle,
        adapter: AdapterId,
    ) -> Result<SurfaceCaps, HalError> {
        let record = self.record(adapter)?;
        let raw = self.inner.surface_raw(surface)?;
        #[cfg(target_os = "windows")]
        if let Some((_, hwnd)) = self.inner.surface_composition(surface)? {
            // Refused here rather than at `create_swapchain`, so adapter
            // selection moves on to one that can: `Presenter::start_device`
            // treats an `Err` from this call as "try the next one".
            if !record.win32_interop {
                return Err(HalError::Unsupported {
                    backend: BackendKind::Vulkan,
                    what: "a transparent Win32 window needs VK_KHR_external_memory_win32 and \
                           VK_KHR_external_semaphore_win32, which this adapter lacks; the \
                           D3D12 backend presents to one directly",
                });
            }
            return Ok(crate::composed::surface_caps(hwnd));
        }
        if raw == vk::SurfaceKHR::null() {
            return Ok(crate::swapchain::offscreen_surface_caps());
        }
        let Some(surface_ext) = self.inner.surface_ext.as_ref() else {
            return Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "VK_KHR_surface is not available",
            });
        };

        // An adapter that cannot present to this surface is a real and common
        // case — a discrete GPU under an X server with no DRI3, a second GPU in
        // a laptop — and `vkGetPhysicalDeviceSurfaceFormatsKHR` on one is not
        // meaningfully defined. So it is refused here, before the query.
        //
        // The seam has no *value* for "this pairing does not work": `formats:
        // []` would collide with `SurfaceCaps::preferred_format`'s documented
        // "the backend should have failed earlier", and `present_modes: []`
        // would break its promise that `Fifo` is always there. `Unsupported` is
        // the honest answer, and it obliges a caller doing adapter selection to
        // treat an `Err` from this call as "try the next one" rather than as
        // fatal — which `crcbl_app::present`'s `Presenter::start_device` does, and
        // which `Instance::surface_caps`'s contract in `crcbl-hal` states.
        let mut presentable = false;
        // SAFETY: `record.physical` came from this instance.
        let families = unsafe {
            self.inner
                .raw
                .get_physical_device_queue_family_properties(record.physical)
        };
        for family in 0..families.len() {
            #[allow(clippy::cast_possible_truncation)]
            let family = family as u32;
            // SAFETY: `record.physical` and `raw` both came from this instance.
            if unsafe {
                surface_ext.get_physical_device_surface_support(record.physical, family, raw)
            }
            .unwrap_or(false)
            {
                presentable = true;
                break;
            }
        }
        if !presentable {
            return Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "no queue family on this adapter can present to this surface",
            });
        }

        // SAFETY: `raw` is a live surface from this instance and
        // `record.physical` a physical device enumerated from it.
        let capabilities = unsafe {
            surface_ext.get_physical_device_surface_capabilities(record.physical, raw)
        }
        .map_err(|error| conv::hal_error("vkGetPhysicalDeviceSurfaceCapabilitiesKHR", error))?;
        // SAFETY: as above.
        let formats =
            unsafe { surface_ext.get_physical_device_surface_formats(record.physical, raw) }
                .map_err(|error| conv::hal_error("vkGetPhysicalDeviceSurfaceFormatsKHR", error))?;
        // SAFETY: as above.
        let present_modes =
            unsafe { surface_ext.get_physical_device_surface_present_modes(record.physical, raw) }
                .map_err(|error| {
                    conv::hal_error("vkGetPhysicalDeviceSurfacePresentModesKHR", error)
                })?;

        Ok(build_surface_caps(&capabilities, &formats, &present_modes))
    }

    pub(crate) fn display_adapter_impl(
        &self,
        surface: SurfaceHandle,
    ) -> Result<Option<AdapterId>, HalError> {
        let (hwnd, main_device) = {
            let surfaces = self.inner.surfaces();
            let entry = surfaces.entry(surface, self.inner.id)?;
            (entry.hwnd, entry.main_device)
        };
        if let Some(device) = main_device {
            let found = self
                .inner
                .adapters
                .iter()
                .find(|record| record.drm.contains(device))
                .map(|record| record.info.id);
            crcbl_core::log::debug!(
                "crcbl-vk: the compositor composites on DRM device {device:#x}, adapter {found:?}"
            );
            return Ok(found);
        }
        if hwnd == 0 {
            return Ok(None);
        }
        let Some(luid) = crate::display::display_luid(hwnd) else {
            return Ok(None);
        };
        let found = self
            .inner
            .adapters
            .iter()
            .find(|record| record.info.luid == Some(luid))
            .map(|record| record.info.id);
        crcbl_core::log::debug!(
            "crcbl-vk: the window's monitor is on LUID {luid:#018x}, adapter {found:?}"
        );
        Ok(found)
    }
}

/// The seam's composite-alpha list for a surface, from its
/// `supportedCompositeAlpha`.
///
/// Split out of [`build_surface_caps`] for the reason [`surface_formats`] is:
/// `build_swapchain` holds `SwapchainDesc::composite_alpha` to this same list.
/// A driver offering no mode at all still gets `Opaque`, which every surface
/// composites with in practice and the seam's callers default to.
#[must_use]
pub(crate) fn surface_composite_alpha(
    supported: vk::CompositeAlphaFlagsKHR,
) -> Vec<CompositeAlpha> {
    let mut alpha = conv::composite_alpha_from_vk(supported);
    if alpha.is_empty() {
        alpha.push(CompositeAlpha::Opaque);
    }
    alpha
}

/// The seam's format list for a surface, from what `vkGetPhysicalDeviceSurface\
/// FormatsKHR` reported.
///
/// Split out of [`build_surface_caps`] because `build_swapchain` needs the same
/// list to hold `SwapchainDesc::format` to it: a swapchain whose format is not
/// one this returns is a caller bug the seam states, and re-deriving the list
/// there would be a second copy of the filter that could drift from the one
/// `surface_caps` answers with.
#[must_use]
pub(crate) fn surface_formats(formats: &[vk::SurfaceFormatKHR]) -> Vec<Format> {
    let mut mapped: Vec<Format> = formats
        .iter()
        // Only the standard non-linear sRGB colour space: the engine tonemaps
        // into a display-referred swapchain, and an HDR colour space is a P7
        // decision with its own metadata, not something to pick up by accident.
        .filter(|format| format.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR)
        .filter_map(|format| conv::format_from_vk(format.format))
        .collect();
    // "Best first", per the seam. sRGB first is what the tonemap pass wants,
    // and stable ordering means two drivers listing the same formats in
    // different orders pick the same one. Sorted *before* the dedup, which is
    // the only order in which `Vec::dedup` — which only ever removes
    // consecutive equals — deduplicates anything; the pass that used to run
    // here first was a no-op on an unsorted list.
    mapped.sort_by_key(|format| (!format.is_srgb(), *format));
    mapped.dedup();
    mapped
}

/// Builds the seam's [`SurfaceCaps`] from the three Vulkan queries.
///
/// Pure, and the reason it is a free function: this is where **obligation 2 of
/// the extent rule** is discharged, and it is the single most testable decision
/// in the whole backend.
///
/// * `currentExtent` of `(0xFFFFFFFF, 0xFFFFFFFF)` is Wayland saying "you
///   choose", and the seam is explicit that the sentinel **must not** escape —
///   it becomes `None`.
/// * Formats the seam has no name for are dropped rather than approximated,
///   and sRGB ones are listed first so [`SurfaceCaps::preferred_format`] finds
///   one without depending on driver order.
/// * `maxImageCount == 0` means "no limit" in Vulkan, which the seam has no way
///   to say, so it becomes a large-but-finite number a caller can clamp to.
#[must_use]
pub(crate) fn build_surface_caps(
    capabilities: &vk::SurfaceCapabilitiesKHR,
    formats: &[vk::SurfaceFormatKHR],
    present_modes: &[vk::PresentModeKHR],
) -> SurfaceCaps {
    let mapped = surface_formats(formats);

    let mut modes: Vec<PresentMode> = present_modes
        .iter()
        .filter_map(|mode| conv::present_mode_from_vk(*mode))
        .collect();
    // `PresentMode` has no `Ord` — it is a set of names, not a scale — so the
    // order is stated here: the seam's own preference order, so two drivers
    // listing the same modes differently produce the same list.
    modes.sort_by_key(|mode| match mode {
        PresentMode::Fifo => 0,
        PresentMode::FifoRelaxed => 1,
        PresentMode::Mailbox => 2,
        PresentMode::Immediate => 3,
    });
    modes.dedup();
    if !modes.contains(&PresentMode::Fifo) {
        // The seam promises `Fifo` is always present, and Vulkan requires every
        // surface to support it, so a driver that omitted it is confused rather
        // than authoritative.
        modes.insert(0, PresentMode::Fifo);
    }

    SurfaceCaps {
        formats: mapped,
        present_modes: modes,
        composite_alpha: surface_composite_alpha(capabilities.supported_composite_alpha),
        min_image_count: capabilities.min_image_count,
        max_image_count: if capabilities.max_image_count == 0 {
            // Vulkan's "unlimited". The seam wants a number; anything a caller
            // would clamp against does, and this one cannot overflow a `+ 1`.
            u32::MAX - 1
        } else {
            capabilities.max_image_count
        },
        current_extent: crate::swapchain::resolve_current_extent(capabilities.current_extent),
    }
}

/// Why a [`SurfaceTarget::Win32`] cannot be a Vulkan surface, or `None` when it
/// can.
///
/// A transparent window cannot. It is created with `WS_EX_NOREDIRECTIONBITMAP`,
/// so it shows only what DirectComposition gives it, and Vulkan has no
/// composition swapchain: `vkCreateWin32SurfaceKHR` presents to the `HWND`
/// itself, and Windows drivers report `VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR` alone
/// for it (which [`build_surface_caps`] would pass straight through). A surface
/// made anyway would be a swapchain whose frames nothing shows. So it is
/// refused by name, saying which backend can do it, and a caller that asked for
/// transparency learns at `create_surface` rather than from an empty window.
///
/// Off Windows only: on Windows such a window presents through
/// DirectComposition instead (`crate::composed`). A Win32 target off Windows is
/// a test's, which is the only way to reach this.
#[cfg(not(target_os = "windows"))]
fn win32_refusal(transparent: bool) -> Option<&'static str> {
    transparent.then_some(
        "a transparent Win32 window: Vulkan presents to the HWND itself and has no \
         DirectComposition swapchain, so per-pixel transparency on Windows needs the D3D12 \
         backend",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn a_transparent_win32_window_is_refused_and_names_the_d3d12_backend() {
        let refusal = win32_refusal(true).expect("a transparent window is refused");
        assert!(refusal.contains("D3D12"), "{refusal}");
        assert!(refusal.contains("transparent"), "{refusal}");
        assert_eq!(win32_refusal(false), None, "an opaque window is a surface");
    }

    // `from_raw`, for building a surface handle that stands in for a windowed
    // one. `ash` puts it on a trait rather than the type.
    use ash::vk::Handle as _;

    fn surface_format(format: vk::Format) -> vk::SurfaceFormatKHR {
        vk::SurfaceFormatKHR {
            format,
            color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
        }
    }

    fn capabilities(current: vk::Extent2D) -> vk::SurfaceCapabilitiesKHR {
        vk::SurfaceCapabilitiesKHR {
            min_image_count: 2,
            max_image_count: 4,
            current_extent: current,
            min_image_extent: vk::Extent2D {
                width: 1,
                height: 1,
            },
            max_image_extent: vk::Extent2D {
                width: 16384,
                height: 16384,
            },
            supported_composite_alpha: vk::CompositeAlphaFlagsKHR::OPAQUE,
            ..Default::default()
        }
    }

    /// The headline obligation, in the exact shape Wayland produces it:
    /// `0xFFFFFFFF` means "no opinion", and it must become `None` rather than
    /// travelling into the seam as a four-billion-pixel window.
    #[test]
    fn the_wayland_sentinel_never_escapes_into_the_seam() {
        let caps = build_surface_caps(
            &capabilities(vk::Extent2D {
                width: u32::MAX,
                height: u32::MAX,
            }),
            &[surface_format(vk::Format::B8G8R8A8_SRGB)],
            &[vk::PresentModeKHR::FIFO],
        );
        assert_eq!(caps.current_extent, None);
    }

    /// X11's half of the same rule: the server knows the size, so it is
    /// reported — as a cross-check the caller may log, never as the source of
    /// truth.
    #[test]
    fn a_real_extent_is_reported_as_a_cross_check() {
        let caps = build_surface_caps(
            &capabilities(vk::Extent2D {
                width: 1280,
                height: 720,
            }),
            &[surface_format(vk::Format::B8G8R8A8_SRGB)],
            &[vk::PresentModeKHR::FIFO],
        );
        assert_eq!(caps.current_extent, Some((1280, 720)));
    }

    #[test]
    fn srgb_formats_are_listed_first_whatever_order_the_driver_used() {
        let caps = build_surface_caps(
            &capabilities(vk::Extent2D {
                width: 1,
                height: 1,
            }),
            &[
                surface_format(vk::Format::B8G8R8A8_UNORM),
                surface_format(vk::Format::B8G8R8A8_SRGB),
            ],
            &[vk::PresentModeKHR::FIFO],
        );
        assert_eq!(caps.preferred_format(), Some(Format::Bgra8UnormSrgb));
        assert_eq!(caps.formats.first(), Some(&Format::Bgra8UnormSrgb));
    }

    /// A format the seam has no name for is dropped, not approximated. A
    /// silently substituted format is a colour-space bug that looks like
    /// "slightly wrong on one backend".
    #[test]
    fn formats_the_seam_cannot_name_are_dropped() {
        let caps = build_surface_caps(
            &capabilities(vk::Extent2D {
                width: 1,
                height: 1,
            }),
            &[
                surface_format(vk::Format::R5G6B5_UNORM_PACK16),
                surface_format(vk::Format::B8G8R8A8_SRGB),
            ],
            &[vk::PresentModeKHR::FIFO],
        );
        assert_eq!(caps.formats, vec![Format::Bgra8UnormSrgb]);
    }

    /// An HDR colour space is a P7 decision with its own metadata. Picking one
    /// up by accident because the driver listed it would silently change what
    /// the tonemap pass is writing into.
    #[test]
    fn only_the_standard_srgb_colour_space_is_offered() {
        let caps = build_surface_caps(
            &capabilities(vk::Extent2D {
                width: 1,
                height: 1,
            }),
            &[
                vk::SurfaceFormatKHR {
                    format: vk::Format::R16G16B16A16_SFLOAT,
                    color_space: vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT,
                },
                surface_format(vk::Format::B8G8R8A8_SRGB),
            ],
            &[vk::PresentModeKHR::FIFO],
        );
        assert_eq!(caps.formats, vec![Format::Bgra8UnormSrgb]);
    }

    /// Vulkan's `maxImageCount == 0` means unlimited; the seam has no such
    /// value, and a caller doing `min_image_count + 1 .min(max)` must not get
    /// zero.
    #[test]
    fn an_unlimited_image_count_becomes_a_usable_number() {
        let mut raw = capabilities(vk::Extent2D {
            width: 1,
            height: 1,
        });
        raw.max_image_count = 0;
        let caps = build_surface_caps(
            &raw,
            &[surface_format(vk::Format::B8G8R8A8_SRGB)],
            &[vk::PresentModeKHR::FIFO],
        );
        assert!(caps.max_image_count > caps.min_image_count);
        assert_eq!(
            caps.min_image_count
                .saturating_add(1)
                .min(caps.max_image_count),
            3
        );
    }

    /// The seam promises `Fifo` is always available and Vulkan requires it, so
    /// a driver that omits it gets it back rather than breaking the promise.
    #[test]
    fn fifo_is_always_offered_and_modes_are_deduplicated() {
        let caps = build_surface_caps(
            &capabilities(vk::Extent2D {
                width: 1,
                height: 1,
            }),
            &[surface_format(vk::Format::B8G8R8A8_SRGB)],
            &[
                vk::PresentModeKHR::MAILBOX,
                vk::PresentModeKHR::MAILBOX,
                vk::PresentModeKHR::SHARED_DEMAND_REFRESH,
            ],
        );
        assert!(caps.supports_present_mode(PresentMode::Fifo));
        assert_eq!(
            caps.present_modes
                .iter()
                .filter(|mode| **mode == PresentMode::Mailbox)
                .count(),
            1
        );
        assert_eq!(
            caps.choose_present_mode(&[PresentMode::Mailbox, PresentMode::Fifo]),
            PresentMode::Mailbox
        );
    }

    #[test]
    fn a_driver_offering_no_composite_alpha_still_gets_opaque() {
        let mut raw = capabilities(vk::Extent2D {
            width: 1,
            height: 1,
        });
        raw.supported_composite_alpha = vk::CompositeAlphaFlagsKHR::empty();
        let caps = build_surface_caps(
            &raw,
            &[surface_format(vk::Format::B8G8R8A8_SRGB)],
            &[vk::PresentModeKHR::FIFO],
        );
        assert_eq!(caps.composite_alpha, vec![CompositeAlpha::Opaque]);
    }

    /// A surface with a driver object, which
    /// [`SurfaceTarget::Offscreen`](crcbl_core::SurfaceTarget::Offscreen) — the
    /// only kind this crate's headless suite can create — never has.
    fn windowed(surfaces: &mut Surfaces, owner: u64, raw: u64) -> SurfaceHandle {
        surfaces.insert(SurfaceEntry {
            raw: vk::SurfaceKHR::from_raw(raw),
            owner,
            platform: "test",
            hwnd: 0,
            main_device: None,
            swapchains: 0,
            #[cfg(target_os = "windows")]
            composition: None,
        })
    }

    /// **Obligation 2b.** `vkDestroySurfaceKHR` with a live swapchain is
    /// undefined behaviour in the driver, so the handle must die when the
    /// caller says so and the object only when the last swapchain on it does.
    ///
    /// Nothing checked this in any backend. It cannot be checked end to end
    /// here either — an offscreen surface has no driver object, so the deferral
    /// never engages for it, which is the case below — so the decision is
    /// separated from the `vkDestroySurfaceKHR` it drives and asserted directly:
    /// `Some(raw)` *is* "destroy it now".
    #[test]
    fn a_surface_with_a_live_swapchain_defers_its_driver_object() {
        let mut surfaces = Surfaces::default();
        let surface = windowed(&mut surfaces, 1, 0xBEEF);

        surfaces.retain(surface, 1).expect("a swapchain takes it");
        surfaces.retain(surface, 1).expect("and a second one");

        // The handle dies immediately, and the object does not.
        assert_eq!(surfaces.destroy(surface, 1), None, "two swapchains hold it");
        assert!(
            surfaces.raw(surface, 1).is_err(),
            "the handle is invalid the moment the caller destroys it"
        );
        assert_eq!(surfaces.zombies.len(), 1);

        // Releasing all but the last changes nothing.
        assert_eq!(surfaces.release(vk::SurfaceKHR::from_raw(0xBEEF)), None);
        assert_eq!(surfaces.zombies.len(), 1, "one swapchain still holds it");

        // The last one hands the object back to be destroyed, exactly once.
        assert_eq!(
            surfaces.release(vk::SurfaceKHR::from_raw(0xBEEF)),
            Some(vk::SurfaceKHR::from_raw(0xBEEF))
        );
        assert!(surfaces.zombies.is_empty());
        assert_eq!(
            surfaces.release(vk::SurfaceKHR::from_raw(0xBEEF)),
            None,
            "a double release must not destroy the object twice"
        );
    }

    /// The other half: with nothing on it, the object goes immediately, and a
    /// swapchain created *after* that cannot resurrect the handle.
    #[test]
    fn a_surface_with_no_swapchain_is_destroyed_at_once() {
        let mut surfaces = Surfaces::default();
        let surface = windowed(&mut surfaces, 1, 0xF00D);
        assert_eq!(
            surfaces.destroy(surface, 1),
            Some(vk::SurfaceKHR::from_raw(0xF00D))
        );
        assert!(surfaces.zombies.is_empty());
        assert!(surfaces.retain(surface, 1).is_err());
        assert_eq!(
            surfaces.destroy(surface, 1),
            None,
            "destroying twice must not hand the same object back twice"
        );
    }

    /// An offscreen surface has no driver object, so it is deliberately never
    /// counted — counting it would park a zombie that
    /// [`Surfaces::release`], which is keyed on the raw handle, could never
    /// release.
    #[test]
    fn an_offscreen_surface_is_never_deferred() {
        let mut surfaces = Surfaces::default();
        let surface = windowed(&mut surfaces, 1, 0);
        surfaces.retain(surface, 1).expect("a ring takes it");
        assert_eq!(surfaces.destroy(surface, 1), Some(vk::SurfaceKHR::null()));
        assert!(
            surfaces.zombies.is_empty(),
            "an offscreen surface must never become a zombie"
        );
        assert_eq!(surfaces.release(vk::SurfaceKHR::null()), None);
    }

    /// **Obligation 3, across two instances**, in the shape it actually occurs:
    /// each instance has its *own* surface pool, so both hand out slot 0 at
    /// generation 1. Before the handles carried an instance tag, one instance's
    /// handle therefore resolved to the other's surface with a matching
    /// `owner` — `surface_caps` answered for the wrong surface, and
    /// `destroy_surface` freed it.
    #[test]
    fn another_instances_surface_is_foreign_and_undestroyable() {
        let mut first = Surfaces::default();
        let mut second = Surfaces::default();
        let mine = windowed(&mut first, 1, 0xABCD);
        let theirs = windowed(&mut second, 2, 0xDCBA);
        assert_ne!(
            mine.to_bits(),
            theirs.to_bits(),
            "two instances' first surfaces sit in the same pool slot, so only \
             the tag can tell them apart"
        );

        assert!(matches!(
            first.raw(theirs, 1),
            Err(HalError::ForeignObject {
                kind: "surface",
                ..
            })
        ));
        assert!(matches!(
            first.retain(theirs, 1),
            Err(HalError::ForeignObject {
                kind: "surface",
                ..
            })
        ));
        assert_eq!(
            first.destroy(theirs, 1),
            None,
            "one instance must not be able to free another's surface — nor, \
             through a bit collision, its own"
        );
        assert!(
            first.raw(mine, 1).is_ok(),
            "and both surfaces are untouched"
        );
        assert!(second.raw(theirs, 2).is_ok());

        // A handle nobody stamped resolves nowhere rather than aliasing slot 0.
        let unstamped: SurfaceHandle =
            crcbl_core::Handle::from_bits(1 << 32).expect("generation 1");
        assert!(matches!(
            first.raw(unstamped, 1),
            Err(HalError::InvalidHandle {
                kind: "surface",
                ..
            })
        ));
    }

    /// **The owner id is what separates two owners whose tags collide**, and
    /// this is the only thing in the workspace that asserts it.
    ///
    /// A tag is one byte of the handle's index half, so ids
    /// [`OWNER_TAG_COUNT`](crate::device::OWNER_TAG_COUNT) apart stamp the same
    /// one — reachable after that many live owners in a process. Past the tag,
    /// `entry.owner == owner` is the whole of the check, and the test above
    /// cannot reach it: its two instances carry different tags, so every lookup
    /// there is refused a step earlier.
    ///
    /// The table below holds two owners' rows, which no real one ever does —
    /// every surface pool belongs to a single `VkInstance`, which is exactly
    /// why the id half is otherwise unexercised. A guard nothing can reach is a
    /// guard nobody can tell is still wired up, so the shared table is built
    /// here on purpose.
    #[test]
    fn a_surface_belongs_to_the_owner_that_filled_it_even_when_two_tags_collide() {
        const MINE: u64 = 1;
        const THEIRS: u64 = MINE + crate::device::OWNER_TAG_COUNT;
        assert_eq!(
            crate::device::owner_tag(MINE),
            crate::device::owner_tag(THEIRS),
            "the premise: these two ids stamp the same tag, so the tag cannot \
             tell them apart and only the id can"
        );

        let mut surfaces = Surfaces::default();
        let mine = windowed(&mut surfaces, MINE, 0xABCD);
        let theirs = windowed(&mut surfaces, THEIRS, 0xDCBA);
        assert_eq!(
            crate::device::handle_tag(mine),
            crate::device::handle_tag(theirs),
            "both handles carry that one tag, so both get past `local`"
        );

        assert!(matches!(
            surfaces.raw(mine, THEIRS),
            Err(HalError::ForeignObject {
                kind: "surface",
                ..
            })
        ));
        assert!(matches!(
            surfaces.retain(mine, THEIRS),
            Err(HalError::ForeignObject {
                kind: "surface",
                ..
            })
        ));
        assert_eq!(
            surfaces.destroy(mine, THEIRS),
            None,
            "and a colliding tag must not let one owner free the other's surface"
        );

        // The half that makes the refusal worth having: the row is still there
        // and still answers its own owner. A `destroy` that removed it first and
        // checked afterwards would pass every assertion above and fail here.
        assert_eq!(
            surfaces.raw(mine, MINE).expect("its owner still holds it"),
            vk::SurfaceKHR::from_raw(0xABCD)
        );
        assert_eq!(
            surfaces.raw(theirs, THEIRS).expect("and so does the other"),
            vk::SurfaceKHR::from_raw(0xDCBA)
        );
    }
}
