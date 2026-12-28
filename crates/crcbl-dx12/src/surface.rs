//! Direct3D 12 window-system and offscreen surfaces: [`SurfaceEntry`],
//! [`SurfaceWindow`], [`OFFSCREEN_HWND`], and the surface methods of
//! [`Dx12Instance`].

use std::sync::Arc;
#[cfg(doc)]
use std::sync::Mutex;
use std::sync::MutexGuard;

use crcbl_core::Pool;
use crcbl_dcomp::Composition;
#[cfg(doc)]
use crcbl_hal::Instance;
use crcbl_hal::{
    AdapterId,
    BackendKind,
    HalError,
    SurfaceCaps,
    SurfaceHandle,
    SurfaceTarget,
};
use windows::Win32::Foundation::{
    HWND,
    RECT,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_NOT_FOUND,
    IDXGIAdapter1,
};
use windows::Win32::Graphics::Gdi::{
    HMONITOR,
    MONITOR_DEFAULTTONEAREST,
    MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::handle::{
    self,
    Owned,
};
use crate::instance::{
    Dx12Instance,
    InstanceInner,
};
use crate::present;

/// One live surface: the window it presents to, the instance that issued it,
/// and a transparent window's DirectComposition tree.
///
/// **There is no DXGI object here, and that is the whole shape of obligation 2
/// on this backend.** A `VkSurfaceKHR` is a driver object whose destruction has
/// to be deferred past the last swapchain on it — obligation 2b, and undefined
/// behaviour in the driver when it is not. DXGI has no such object: a swapchain
/// is created *from* an `HWND` and holds whatever it needs itself, so a
/// surface here is a record of an address the caller promised is a live window.
/// Destroying the handle therefore frees nothing and can strand nothing, and
/// the deferral obligation is discharged by having nothing to defer rather than
/// by a mechanism. What still binds is the caller's half: the **window** must
/// outlive every swapchain, which is
/// [`Instance::create_surface`]'s safety
/// contract and not something this crate can check.
///
/// The `HWND` is kept as a plain address rather than as a
/// [`HWND`] because that type is a raw
/// pointer, which `windows-rs` declares neither `Send` nor `Sync` — and this
/// table lives behind a [`Mutex`] inside a struct the seam requires to be both.
/// Storing the integer is what keeps this struct free of an `unsafe` marker
/// impl; the pointer is rebuilt at each call site that needs one.
///
/// A transparent window's [`Composition`] **is** an object, and it is shared
/// with every swapchain made on the surface rather than owned here alone, so
/// destroying the handle still strands nothing: a swapchain keeps the tree it
/// is shown through. `crcbl_dcomp::Composition` says why the tree is made with the
/// surface rather than with the swapchain.
#[derive(Debug)]
pub(crate) struct SurfaceEntry {
    /// Instance that created it. Surfaces are checked against the *instance*
    /// id, per obligation 3, so any device from that instance may use them.
    owner: u64,
    /// The window's `HWND`, as an address. Never dereferenced here.
    ///
    /// **Zero is [`SurfaceTarget::Offscreen`]**, and it is a sentinel rather
    /// than an `Option` for the reason `crcbl-vk` uses a null `VkSurfaceKHR`
    /// for the same case: an offscreen surface has no driver object at all, and
    /// a null window handle is what "there is no window" already spells on this
    /// platform. [`InstanceInner::surface_hwnd`] is the one place that reading
    /// happens, and it hands back an `Option` so no call site can pass a null
    /// `HWND` to DXGI by forgetting.
    hwnd: usize,
    /// Which [`SurfaceTarget`] variant it came from, for logs.
    platform: &'static str,
    /// The window's DirectComposition tree, for a transparent window; `None`
    /// for an opaque one, whose swapchain presents to the `HWND`, and for
    /// [`SurfaceTarget::Offscreen`].
    composition: Option<Arc<Composition>>,
}

impl Owned for SurfaceEntry {
    fn owner(&self) -> u64 {
        self.owner
    }
}

/// A windowed surface as a swapchain needs it: the window, and the
/// composition a transparent one is shown through.
#[derive(Clone, Debug)]
pub(crate) struct SurfaceWindow {
    pub(crate) hwnd: HWND,
    pub(crate) composition: Option<Arc<Composition>>,
}

/// What a surface or swapchain entry's window address holds when there is no
/// window: [`SurfaceTarget::Offscreen`].
///
/// Shared with `crate::swapchain`'s `SwapchainEntry::hwnd` rather than written
/// as a zero in each, because it is one fact — "this is the offscreen case" —
/// and `reconfigure_swapchain` compares the two against each other.
pub(crate) const OFFSCREEN_HWND: usize = 0;

impl InstanceInner {
    fn surfaces(&self) -> MutexGuard<'_, Pool<SurfaceEntry>> {
        self.surfaces
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The window a surface handle names, checked against *this* instance.
    ///
    /// `None` for [`SurfaceTarget::Offscreen`], which names no window: the
    /// caller's swapchain is then a ring of plain images and nothing DXGI owns.
    /// Returning an `Option` rather than an `HWND(null)` is what makes that a
    /// case every call site has to answer — `CreateSwapChainForHwnd` on a null
    /// window is `E_INVALIDARG`, and `GetClientRect` on one fails too.
    ///
    /// The three outcomes [`crate::handle`] keeps apart are kept apart here
    /// too: this instance's live surface resolves, this instance's dead one is
    /// [`HalError::InvalidHandle`], and another instance's is
    /// [`HalError::ForeignObject`].
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn surface_hwnd(&self, surface: SurfaceHandle) -> Result<Option<HWND>, HalError> {
        Ok(self.surface_window(surface)?.map(|window| window.hwnd))
    }

    /// [`surface_hwnd`](Self::surface_hwnd), with the composition a
    /// transparent window is shown through.
    ///
    /// # Errors
    ///
    /// As [`handle::lookup`].
    pub(crate) fn surface_window(
        &self,
        surface: SurfaceHandle,
    ) -> Result<Option<SurfaceWindow>, HalError> {
        let surfaces = self.surfaces();
        let entry = handle::lookup(&surfaces, "surface", surface, self.owner)?;
        if entry.hwnd == OFFSCREEN_HWND {
            return Ok(None);
        }
        Ok(Some(SurfaceWindow {
            hwnd: HWND(core::ptr::without_provenance_mut(entry.hwnd)),
            composition: entry.composition.clone(),
        }))
    }
}

/// The window's client area, or `None` when Win32 will not say.
///
/// `SurfaceCaps::current_extent` is obligation 4's cross-check and nothing
/// above the seam acts on it, so a failure is `None` rather than an error:
/// `GetClientRect` fails exactly when the `HWND` is already gone, which is the
/// caller's obligation 2 broken and not something to report through a
/// capability query.
///
/// A minimized window has a zero client rect, and that is reported as `None`
/// too — the seam's obligation 5 says a zero extent means "do not create a
/// swapchain yet", and a `Some((0, 0))` would read as a size somebody could
/// clamp to.
fn client_extent(hwnd: HWND) -> Option<(u32, u32)> {
    let mut rect = RECT::default();
    // SAFETY: `hwnd` is the address the caller promised names a live window in
    // `create_surface`'s safety contract, and `rect` is a live local the call
    // writes through and which outlives it.
    if let Err(error) = unsafe { GetClientRect(hwnd, &mut rect) } {
        crcbl_core::log::debug!(
            "crcbl-dx12: GetClientRect failed, so the surface reports no extent: {error}"
        );
        return None;
    }
    // A client rect's origin is always (0, 0), so the far corner *is* the size;
    // `saturating_sub` is there because a driver-supplied rectangle is not
    // something to trust into a subtraction underflow.
    let width = u32::try_from(rect.right.saturating_sub(rect.left)).ok()?;
    let height = u32::try_from(rect.bottom.saturating_sub(rect.top)).ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// Whether one of `raw_adapter`'s outputs is `monitor`.
///
/// DXGI lists a display under the adapter that scans it out, so on a hybrid
/// laptop the panel is the integrated GPU's output and an external monitor
/// wired to the discrete GPU is the discrete one's.
fn drives(raw_adapter: &IDXGIAdapter1, monitor: HMONITOR) -> bool {
    let mut index = 0u32;
    loop {
        // SAFETY: `raw_adapter` is a live COM interface this crate owns a
        // reference to. `EnumOutputs` writes only the interface it returns,
        // and reports the end of the list as an error code.
        let output = match unsafe { raw_adapter.EnumOutputs(index) } {
            Ok(output) => output,
            Err(error) => {
                if error.code() != DXGI_ERROR_NOT_FOUND {
                    crcbl_core::log::debug!("crcbl-dx12: EnumOutputs({index}) failed: {error}");
                }
                return false;
            }
        };
        // SAFETY: `output` is the live interface just returned, and `GetDesc`
        // fills in a `DXGI_OUTPUT_DESC` the binding returns by value.
        match unsafe { output.GetDesc() } {
            Ok(desc) if desc.Monitor == monitor => return true,
            Ok(_) => {}
            Err(error) => crcbl_core::log::debug!(
                "crcbl-dx12: output {index} would not describe itself: {error}"
            ),
        }
        index += 1;
    }
}

impl Dx12Instance {
    /// # Safety
    ///
    /// Same as [`Instance::create_surface`](crcbl_hal::Instance::create_surface):
    /// any raw window-system pointers in `target` must name live objects of
    /// the expected kinds and outlive the returned surface.
    pub(crate) unsafe fn create_surface_impl(
        &self,
        target: &SurfaceTarget,
    ) -> Result<SurfaceHandle, HalError> {
        let never = |what| {
            Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what,
            })
        };
        let (hwnd, composition) = match *target {
            // The one variant this backend presents to. `hinstance` is
            // deliberately unread: `CreateSwapChainForHwnd` takes the window
            // alone.
            SurfaceTarget::Win32 {
                hwnd, transparent, ..
            } => {
                let composition = if transparent {
                    Some(Arc::new(Composition::for_window(HWND(hwnd.as_ptr()))?))
                } else {
                    None
                };
                (hwnd.as_ptr() as usize, composition)
            }
            SurfaceTarget::Offscreen => (OFFSCREEN_HWND, None),
            SurfaceTarget::Wayland { .. } | SurfaceTarget::Xcb { .. } => {
                return never("a Linux window system is crcbl-vk's target, not D3D12's");
            }
            SurfaceTarget::AppKit { .. } => {
                return never("a CAMetalLayer is crcbl-mtl's target, not D3D12's");
            }
            SurfaceTarget::Web { .. } => {
                return never("a canvas is crcbl-webgpu's target, not D3D12's");
            }
        };

        let composed = composition.is_some();
        let handle: SurfaceHandle = {
            let mut surfaces = self.inner.surfaces();
            let slot = surfaces.insert(SurfaceEntry {
                owner: self.inner.owner.id,
                hwnd,
                platform: target.platform_name(),
                composition,
            });
            handle::stamp(self.inner.owner, slot)
        };
        crcbl_core::log::debug!(
            "crcbl-dx12: created a {} surface {handle:?} on HWND {hwnd:#x}, composed={composed}",
            target.platform_name()
        );
        Ok(handle)
    }

    pub(crate) fn destroy_surface_impl(&self, surface: SurfaceHandle) {
        let mut surfaces = self.inner.surfaces();
        if let Some(entry) = handle::take_owned(&mut surfaces, surface, self.inner.owner) {
            crcbl_core::log::debug!(
                "crcbl-dx12: destroyed a {} surface handle; the window is the caller's",
                entry.platform
            );
        }
    }

    pub(crate) fn surface_caps_impl(
        &self,
        surface: SurfaceHandle,
        adapter: AdapterId,
    ) -> Result<SurfaceCaps, HalError> {
        if !self
            .inner
            .adapters
            .iter()
            .any(|record| record.info.id == adapter)
        {
            return Err(HalError::NoSuchAdapter(adapter.0));
        }
        let Some(window) = self.inner.surface_window(surface)? else {
            return Ok(present::offscreen_surface_caps());
        };
        let hwnd = window.hwnd;
        Ok(SurfaceCaps {
            formats: present::FLIP_MODEL_FORMATS.to_vec(),
            present_modes: present::present_modes(self.inner.allow_tearing),
            // Opaque alone on an `HWND` swapchain, and premultiplied as well on
            // a transparent window's composition swapchain; see
            // `present::window_composite_alpha`. Offering a mode this backend
            // cannot configure would be the same mistake as offering a format
            // it cannot create.
            composite_alpha: present::window_composite_alpha(window.composition.is_some()),
            min_image_count: present::MIN_BUFFERS,
            max_image_count: present::MAX_BUFFERS,
            current_extent: client_extent(hwnd),
        })
    }

    pub(crate) fn display_adapter_impl(
        &self,
        surface: SurfaceHandle,
    ) -> Result<Option<AdapterId>, HalError> {
        let Some(hwnd) = self.inner.surface_hwnd(surface)? else {
            return Ok(None);
        };
        // SAFETY: `hwnd` is the window the caller promised in
        // `create_surface`'s contract is live. The call takes no pointer of
        // ours and answers a monitor handle, never null with this flag.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let found = self
            .inner
            .adapters
            .iter()
            .find(|record| drives(&record.adapter, monitor))
            .map(|record| record.info.id);
        crcbl_core::log::debug!("crcbl-dx12: the window's monitor is on adapter {found:?}");
        Ok(found)
    }
}
