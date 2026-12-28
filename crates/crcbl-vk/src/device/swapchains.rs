//! Swapchains: their rings and back buffers, acquire and present.

use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use crcbl_hal::{
    AcquiredFrame,
    BackendKind,
    DisplayTiming,
    Format,
    HalError,
    ImageHandle,
    ImageViewHandle,
    PresentInfo,
    QueueHandle,
    SurfaceError,
    SwapchainDesc,
    SwapchainHandle,
};

use crate::handle::{
    lookup,
    lookup_mut,
    take_owned,
};
use crate::swapchain::{
    FrameSync,
    SwapchainEntry,
};
use crate::{
    conv,
    swapchain,
};

use super::reclaim::destroy_trash;
use super::{
    DeviceInner,
    DeviceState,
    ImageEntry,
    SemaphoreEntry,
    Trash,
    TrashSwapchain,
    ViewEntry,
    VkDevice,
};

impl DeviceInner {
    /// Frees a swapchain, after making sure nothing is still using it.
    ///
    /// **A swapchain cannot go through the deletion queue.** The queue is keyed
    /// on the submission timeline, and `vkQueuePresentKHR` is queue work that
    /// *no* timeline semaphore signals — so "the timeline reached N" says
    /// nothing about whether the presents on this swapchain have finished.
    /// P1.1 found this the way it deserves to be found: validation reporting
    /// `VUID-vkDestroySwapchainKHR-swapchain-01282` ("currently in use by
    /// VkQueue") on the first window resize under a real compositor, where the
    /// headless ring had never noticed.
    ///
    /// So this waits. A full device idle per resize is heavy and rare, and it
    /// is the boring correct answer; `VK_EXT_swapchain_maintenance1`'s present
    /// fences are the surgical one, and belong with the frame ring at P1.3.
    ///
    /// # `vkDeviceWaitIdle` is not enough, and this is the sequence that proves
    /// it
    ///
    /// **A pending `vkAcquireNextImageKHR` is not queue work**, so idling the
    /// device does not complete it. The ordinary shape of a resize is `acquire
    /// → resize event arrives → reconfigure before ever presenting`, and that
    /// leaves exactly one slot with a fence the presentation engine has not
    /// signalled and a semaphore with a signal still outstanding. Destroying
    /// either is `VUID-vkDestroyFence-fence-01120` /
    /// `VUID-vkDestroySemaphore-semaphore-05149`, and on a real driver it is a
    /// use-after-free in the WSI layer. [`FrameSync::acquire_armed`] already
    /// records which slots are outstanding; this waits on those.
    fn retire_swapchain(
        &self,
        #[allow(
            unused_mut,
            reason = "entry.composed.take() mutates entry only on Windows"
        )]
        mut entry: SwapchainEntry,
    ) {
        self.drain_pending_acquires(entry.sync.as_ref());
        // D3D11 may still be copying out of the ring's images; those copies
        // finish before the images can go.
        #[cfg(target_os = "windows")]
        let composed = entry.composed.take();
        #[cfg(target_os = "windows")]
        if let Some(ring) = composed.as_ref() {
            ring.drain(&self.raw);
        }
        {
            // Under the state lock for `Device::wait_idle`'s reason: the wait
            // is on every queue, which another thread may be submitting to.
            let _queues = self.state();
            // SAFETY: `raw` is a live device, and the lock held above
            // externally synchronises every queue for the call.
            let _ = unsafe { self.raw.device_wait_idle() };
        }
        // Idle on both sides now, so the ring's own objects go here; its
        // presenter goes with it, which takes the swapchain off the visual.
        #[cfg(target_os = "windows")]
        if let Some(ring) = composed {
            ring.destroy(&self.raw);
        }
        let trash = Trash::Swapchain(Box::new(TrashSwapchain {
            swapchain: entry.raw,
            surface: entry.surface_raw,
            images: if entry.raw == vk::SwapchainKHR::null() {
                entry.images
            } else {
                Vec::new()
            },
            views: entry.views,
            memory: entry.memory,
            sync: entry.sync,
        }));
        // SAFETY: the device is idle, so nothing references any of it.
        unsafe { destroy_trash(&self.raw, &self.swapchain_ext, &self.instance, trash) };
    }

    /// Waits out every acquire this swapchain still has in flight.
    ///
    /// Called before the device idle in [`retire_swapchain`](Self::retire_swapchain),
    /// because idling does not complete an acquire — see that method. A slot is
    /// only waited on when its previous acquire actually *armed* it: a failed
    /// `vkAcquireNextImageKHR` signals neither the fence nor the semaphore, so
    /// an unconditional wait on every slot would block forever.
    fn drain_pending_acquires(&self, sync: Option<&FrameSync>) {
        let Some(sync) = sync else {
            return;
        };
        let pending: Vec<vk::Fence> = sync
            .acquire_fence
            .iter()
            .zip(&sync.acquire_armed)
            .filter_map(|(fence, armed)| armed.then_some(*fence))
            .collect();
        if pending.is_empty() {
            return;
        }
        // Bounded rather than `u64::MAX`: a compositor that never returns the
        // image would otherwise hang the process here with the device lock
        // released but the caller stuck mid-resize. Five seconds is far beyond
        // any real acquire, and timing out is loud rather than silent — the
        // destroy that follows is then a genuine (and reported) risk rather
        // than a certainty.
        const ACQUIRE_TIMEOUT_NS: u64 = 5_000_000_000;
        // SAFETY: every fence named is a live fence of this device, armed by a
        // successful acquire on this swapchain.
        let waited = unsafe { self.raw.wait_for_fences(&pending, true, ACQUIRE_TIMEOUT_NS) };
        if let Err(error) = waited {
            crcbl_core::log::error!(
                "crcbl-vk: {} acquire fence(s) still pending after 5s while retiring a \
                 swapchain ({error:?}); destroying them anyway, which the driver may report",
                pending.len()
            );
        }
    }
}

/// Invalidates every handle a swapchain issued.
///
/// The images, their views and the acquire/present semaphores are all
/// `swapchain_owned`, so this is the *only* thing that takes them out of the
/// tables — `destroy_image`, `destroy_image_view` and `destroy_semaphore` all
/// deliberately refuse them. Every path that lets go of a `SwapchainEntry` must
/// call this, or the rows outlive the objects they name.
pub(crate) fn forget_swapchain_rows(
    inner: &DeviceInner,
    state: &mut DeviceState,
    entry: &SwapchainEntry,
) {
    for handle in &entry.image_handles {
        take_owned(&mut state.images, *handle, inner);
    }
    for handle in &entry.view_handles {
        take_owned(&mut state.views, *handle, inner);
    }
    for handle in entry
        .sync
        .as_ref()
        .into_iter()
        .flat_map(|sync| sync.acquire_handles.iter().chain(&sync.present_handles))
    {
        take_owned(&mut state.semaphores, *handle, inner);
    }
}

/// A seam [`Duration`] as the nanosecond timeout `vkWaitForPresentKHR` takes.
///
/// Saturating, and the saturation is not a rounding detail: `u64::MAX`
/// nanoseconds is the spec's spelling of "no timeout at all", and it is also
/// what any `Duration` longer than ~584 years means in practice. A `Duration`
/// that overflowed into a small number would turn a caller asking to wait
/// forever into one that gives up immediately, which is the opposite answer.
#[must_use]
pub(super) fn present_wait_ns(timeout: Duration) -> u64 {
    u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX)
}

impl VkDevice {
    pub(super) fn create_swapchain_impl(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainHandle, SurfaceError> {
        let surface_raw = self.inner.instance.surface_raw(desc.surface)?;
        #[cfg(target_os = "windows")]
        let composition = self.inner.instance.surface_composition(desc.surface)?;
        self.inner.instance.retain_surface(desc.surface)?;
        #[cfg(target_os = "windows")]
        let built = match composition {
            Some((composition, hwnd)) => self.build_composed_ring(desc, &composition, hwnd),
            None => self.build_swapchain(desc, surface_raw, vk::SwapchainKHR::null()),
        };
        #[cfg(not(target_os = "windows"))]
        let built = self.build_swapchain(desc, surface_raw, vk::SwapchainKHR::null());
        let built = match built {
            Ok(built) => built,
            Err(error) => {
                self.inner.instance.release_surface(surface_raw);
                return Err(error);
            }
        };
        let handle = self.inner.state().swapchains.insert(built);
        Ok(self.inner.stamp(handle))
    }

    pub(super) fn reconfigure_swapchain_impl(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        // Reconfigure, never destroy-and-recreate: the handle stays valid
        // across a resize storm, which is what the seam promises callers.
        let (old_raw, old_surface) = {
            let state = self.inner.state();
            let entry = lookup(&state.swapchains, "swapchain", swapchain, &self.inner)?;
            (entry.raw, entry.surface_raw)
        };
        let surface_raw = self.inner.instance.surface_raw(desc.surface)?;
        if surface_raw != old_surface {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "reconfigure_swapchain cannot move a swapchain to a different surface".to_string(),
            )));
        }
        #[cfg(target_os = "windows")]
        if let Some((_, hwnd)) = self.inner.instance.surface_composition(desc.surface)? {
            let _ = old_raw;
            return self.reconfigure_composed(swapchain, desc, hwnd);
        }
        // The new swapchain takes its own reference on the surface, because the
        // old one gives *its* back when it is retired below. Without this the
        // count reaches zero while a live swapchain is still configured, and
        // the next `destroy_surface` calls `vkDestroySurfaceKHR` underneath it
        // — which validation reports as
        // `VUID-vkDestroySurfaceKHR-surface-01266`, and which is undefined
        // behaviour in the driver. Found on the first resize under sway.
        self.inner.instance.retain_surface(desc.surface)?;
        // The old swapchain is handed to the new one so the driver can reuse
        // its images and keep presenting until the handoff completes; it is
        // retired below, once the device is idle — see `retire_swapchain` for
        // why a swapchain cannot go through the deletion queue.
        let built = match self.build_swapchain(desc, surface_raw, old_raw) {
            Ok(built) => built,
            Err(error) => {
                self.inner.instance.release_surface(surface_raw);
                return Err(error);
            }
        };

        let mut state = self.inner.state();
        let entry = match lookup_mut(&mut state.swapchains, "swapchain", swapchain, &self.inner) {
            Ok(entry) => entry,
            Err(error) => {
                // The lock was released while `built` was under construction,
                // so a concurrent `destroy_swapchain` can land here. `built` is
                // complete and has no `Drop`, and its rows are all
                // `swapchain_owned` — which `Drop for DeviceInner` skips — so
                // returning without undoing it would leak the swapchain, its
                // views, its semaphores and its fences past `vkDestroyDevice`.
                forget_swapchain_rows(&self.inner, &mut state, &built);
                drop(state);
                self.inner.retire_swapchain(built);
                return Err(error.into());
            }
        };
        let previous = core::mem::replace(entry, built);
        // Invalidating the old handles is the point: a caller holding an image
        // or a view across a resize gets `InvalidHandle`, not a stale object.
        forget_swapchain_rows(&self.inner, &mut state, &previous);
        // Everything else about the old configuration retires on the timeline
        // as usual; the swapchain itself cannot. See `retire_swapchain`.
        drop(state);
        self.inner.retire_swapchain(previous);
        Ok(())
    }

    pub(super) fn destroy_swapchain_impl(&self, swapchain: SwapchainHandle) {
        let mut state = self.inner.state();
        let Some(entry) = take_owned(&mut state.swapchains, swapchain, &self.inner) else {
            return;
        };
        forget_swapchain_rows(&self.inner, &mut state, &entry);
        drop(state);
        self.inner.retire_swapchain(entry);
    }

    pub(super) fn acquire_next_frame_impl(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        let mut state = self.inner.state();
        self.inner.poll_retire(&mut state);
        let inner = Arc::clone(&self.inner);
        let entry = lookup_mut(&mut state.swapchains, "swapchain", swapchain, &inner)?;

        #[cfg(target_os = "windows")]
        if entry.composed.is_some() {
            return self.inner.acquire_composed(entry);
        }
        if entry.is_offscreen() {
            // The implicit-acquire shape, which is also `crcbl-webgpu`'s: no
            // semaphores, and the caller's `Option::as_slice()` splices nothing.
            // The reuse dependency is not established here. Blocking the host
            // until the previous trip round the ring retired was tried and is
            // the wrong tool twice over: it costs exactly the frame overlap the
            // ring exists to provide, and it is not a queue dependency, so the
            // validation layer goes on reporting the hazard — a CPU wait is
            // invisible to a model that reasons about submitted commands. The
            // dependency belongs in the command stream, and `pipeline_barrier`
            // puts it there when it widens an `Undefined` source on a
            // `ring_reuse` image.
            let index = entry.next_offscreen;
            entry.acquired = Some(index);
            return Ok(entry.frame(index, None, false));
        }

        let raw = entry.raw;
        let sync = entry
            .sync
            .as_mut()
            .unwrap_or_else(|| unreachable!("a windowed swapchain always has sync"));
        let slot = sync.next_slot;
        let fence = sync.acquire_fence[slot];
        let semaphore = sync.acquire[slot];
        // Reusing an acquire semaphore while its acquire is still pending is a
        // validation error, and the classic hand-rolled-swapchain bug. The
        // fence is what makes reuse provably safe rather than probably safe.
        //
        // It is only waited on when this slot's previous acquire actually
        // *armed* it. A failed `vkAcquireNextImageKHR` signals neither the
        // semaphore nor the fence, so an unconditional wait on a slot whose
        // acquire failed would block forever — while holding the device lock,
        // which deadlocks everything else. That is why the slot cursor also
        // only advances on success.
        if sync.acquire_armed[slot] {
            // SAFETY: `fence` is a live fence of this device, armed by this
            // slot's previous successful acquire.
            unsafe {
                let _ = self.inner.raw.wait_for_fences(&[fence], true, u64::MAX);
                let _ = self.inner.raw.reset_fences(&[fence]);
            }
            sync.acquire_armed[slot] = false;
        }

        // SAFETY: `raw` is a live swapchain of this device, and the semaphore
        // and fence belong to its own ring.
        let acquired = unsafe {
            self.inner
                .swapchain_ext
                .acquire_next_image(raw, u64::MAX, semaphore, fence)
        };
        let (index, suboptimal) = match acquired {
            Ok(result) => result,
            // The slot is untouched — neither its semaphore nor its fence was
            // signalled — so it is reused as-is next time rather than skipped.
            Err(error) => return Err(conv::surface_error("vkAcquireNextImageKHR", error)),
        };
        let sync = entry
            .sync
            .as_mut()
            .unwrap_or_else(|| unreachable!("a windowed swapchain always has sync"));
        sync.acquire_armed[slot] = true;
        sync.next_slot = (slot + 1) % sync.acquire.len();
        entry.acquired = Some(index);
        let suboptimal = suboptimal || core::mem::take(&mut entry.pending_suboptimal);
        Ok(entry.frame(index, Some(slot), suboptimal))
    }

    pub(super) fn present_impl(
        &self,
        queue: QueueHandle,
        present: &PresentInfo<'_>,
    ) -> Result<(), SurfaceError> {
        let slot = self.inner.queue_slot(queue)?;
        let mut state = self.inner.state();
        let inner = Arc::clone(&self.inner);

        let mut waits = Vec::with_capacity(present.waits.len());
        for handle in present.waits {
            let entry = lookup(&state.semaphores, "semaphore", *handle, &inner)?;
            waits.push(entry.raw);
        }

        let entry = lookup_mut(
            &mut state.swapchains,
            "swapchain",
            present.swapchain,
            &inner,
        )?;
        let Some(index) = entry.acquired.take() else {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "present without a matching acquire_next_frame".to_string(),
            )));
        };
        #[cfg(target_os = "windows")]
        if entry.composed.is_some() {
            return self.inner.present_composed(entry, slot.raw, index, &waits);
        }
        if entry.is_offscreen() {
            // "Presenting" a ring image is advancing the ring. The image stays
            // valid and is reused when the cursor comes back round, exactly as
            // a real swapchain image is.
            entry.next_offscreen = (index + 1) % entry.images.len() as u32;
            // A ring's present is still a present: a frame was recorded,
            // submitted and advanced past. The lock goes first because the
            // provocation takes it again.
            drop(state);
            self.provoke_validation_once(queue);
            return Ok(());
        }

        let swapchains = [entry.raw];
        let indices = [index];
        // Numbering the present is the only thing that makes
        // `wait_until_presented` able to answer about it, and it is chained
        // only when the capability is live and the number is one Vulkan will
        // accept. `VUID-VkPresentIdKHR-presentIds-04999` requires ids to
        // **strictly increase** for a swapchain, so an id that does not is
        // dropped rather than chained: the alternative is a validation error on
        // a caller's bookkeeping slip, and an unnumbered present is exactly the
        // "no record" case the wait already answers immediately.
        let requested_id = present.present_id.unwrap_or(0);
        let can_number = self.inner.present_wait_ext.is_some();
        let numbered = can_number && requested_id > entry.presented_id;
        if can_number && requested_id != 0 && !numbered {
            crcbl_core::log::warn!(
                "crcbl-vk: present id {requested_id} does not follow {}; presenting unnumbered",
                entry.presented_id
            );
        }
        // Named locals, as everywhere a builder stores a pointer.
        let present_ids = [requested_id];
        let mut present_id = vk::PresentIdKHR::default().present_ids(&present_ids);
        let mut info = vk::PresentInfoKHR::default()
            .wait_semaphores(&waits)
            .swapchains(&swapchains)
            .image_indices(&indices);
        if numbered {
            info = info.push_next(&mut present_id);
        }
        // SAFETY: `slot.raw` is a live queue externally synchronised by the
        // state lock, the swapchain is live, `index` came from this
        // swapchain's own acquire, and the semaphores were resolved above.
        let result = unsafe { self.inner.swapchain_ext.queue_present(slot.raw, &info) };
        // Only a present the driver **accepted** counts. One that failed with
        // `OutOfDate` never reaches the display, so recording its id would be
        // promising a frame that will never arrive — which is the wait that
        // blocks for a whole timeout.
        if numbered && result.is_ok() {
            entry.record_presented(requested_id);
        }
        let outcome = match result {
            Ok(false) => Ok(()),
            // A suboptimal present is not an error and there is nowhere in the
            // seam to return it from here — so it is remembered and reported by
            // the *next* acquire, which is where the caller already handles it.
            Ok(true) => {
                entry.pending_suboptimal = true;
                Ok(())
            }
            Err(error) => Err(conv::surface_error("vkQueuePresentKHR", error)),
        };
        // The state lock is not reentrant and the provocation creates buffers
        // and an encoder, every one of which takes it.
        drop(state);
        if outcome.is_ok() {
            self.provoke_validation_once(queue);
        }
        outcome
    }

    pub(super) fn wait_until_presented_impl(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        timeout: Duration,
    ) -> Result<(), SurfaceError> {
        let mut state = self.inner.state();
        let inner = Arc::clone(&self.inner);
        let entry = lookup_mut(&mut state.swapchains, "swapchain", swapchain, &inner)?;
        let Some(present_wait) = self.inner.present_wait_ext.as_ref() else {
            return Ok(());
        };
        if entry.is_offscreen() || !entry.has_presented(present_id) {
            return Ok(());
        }
        let raw = entry.raw;
        self.inner.first_present_wait.call_once(|| {
            crcbl_core::log::info!(
                "crcbl-vk: vkWaitForPresentKHR on present {present_id}; the loop is closed"
            );
        });
        // SAFETY: `raw` is a live swapchain of this device and `present_id` was
        // chained onto a `vkQueuePresentKHR` this same object accepted.
        // `vkWaitForPresentKHR` requires the swapchain to be externally
        // synchronised, and the state lock — held across the whole call — is
        // this backend's external synchronisation for swapchains; it is also
        // what stops a concurrent `destroy_swapchain` or `reconfigure_swapchain`
        // from freeing `raw` underneath the wait. `acquire_next_frame` already
        // blocks under this same lock with an infinite timeout.
        let result =
            unsafe { present_wait.wait_for_present(raw, present_id, present_wait_ns(timeout)) };
        match result {
            Ok(()) => Ok(()),
            // A success code, not a failure: the frame is up and the swapchain
            // merely wants rebuilding. It goes where a suboptimal *present*
            // goes — folded into the next acquire — because this call's whole
            // contract is "the numbered present is no longer waiting to
            // happen", and it is not.
            Err(vk::Result::SUBOPTIMAL_KHR) => {
                entry.pending_suboptimal = true;
                Ok(())
            }
            Err(error) => Err(conv::surface_error("vkWaitForPresentKHR", error)),
        }
    }

    pub(super) fn display_timing_impl(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<DisplayTiming, SurfaceError> {
        // Held across the driver call below, which is the `externsync`
        // obligation `display_timing`'s docs in `seam` state; dropping it early
        // would be a data race the compiler cannot see, because `raw` is a plain
        // `Copy` handle.
        let mut state = self.inner.state();
        let inner = Arc::clone(&self.inner);
        let entry = lookup_mut(&mut state.swapchains, "swapchain", swapchain, &inner)?;
        let Some(present_timing) = self.inner.present_timing_ext.as_ref() else {
            return Ok(DisplayTiming::Unknown);
        };
        if entry.is_offscreen() {
            return Ok(DisplayTiming::Unknown);
        }
        let raw = entry.raw;
        let timing = present_timing
            .swapchain_timing(raw)
            .map_err(|error| conv::surface_error("vkGetSwapchainTimingPropertiesEXT", error))?;
        self.inner.first_display_timing.call_once(|| {
            crcbl_core::log::info!("crcbl-vk: vkGetSwapchainTimingPropertiesEXT says {timing:?}");
        });
        Ok(timing)
    }

    /// Builds a swapchain — WSI or offscreen ring — without touching the tables
    /// the caller will store it in.
    fn build_swapchain(
        &self,
        desc: &SwapchainDesc<'_>,
        surface_raw: vk::SurfaceKHR,
        old: vk::SwapchainKHR,
    ) -> Result<SwapchainEntry, SurfaceError> {
        if surface_raw == vk::SurfaceKHR::null() {
            return self.build_offscreen_ring(desc);
        }
        let choices = self.surface_choices(surface_raw, desc)?;

        let info = swapchain::swapchain_create_info(
            surface_raw,
            desc,
            &choices.capabilities,
            choices.extent.configured,
            choices.image_count,
            choices.present_mode,
            old,
        );
        // SAFETY: `info` names a live surface of this device's instance and
        // borrows nothing beyond the call.
        let raw = unsafe { self.inner.swapchain_ext.create_swapchain(&info, None) }
            .map_err(|error| conv::surface_error("vkCreateSwapchainKHR", error))?;
        self.inner.set_object_name(raw, desc.label);

        // SAFETY: `raw` was just created by this device.
        let images = unsafe { self.inner.swapchain_ext.get_swapchain_images(raw) }
            .map_err(|error| conv::surface_error("vkGetSwapchainImagesKHR", error))?;

        let mut state = self.inner.state();
        let resources = self.register_swapchain_resources(&mut state, raw, &images, desc)?;
        drop(state);

        crcbl_core::log::info!(
            "crcbl-vk: swapchain {}x{} {:?} {:?}, {} image(s)",
            choices.extent.configured.0,
            choices.extent.configured.1,
            desc.format,
            choices.present_mode,
            images.len()
        );
        Ok(SwapchainEntry {
            surface_raw,
            raw,
            sync: Some(resources.sync),
            ..SwapchainEntry::fresh(
                self.inner.id,
                choices.extent.configured,
                images,
                resources.views,
                resources.view_handles,
                resources.image_handles,
            )
        })
    }

    fn surface_choices(
        &self,
        surface_raw: vk::SurfaceKHR,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SurfaceChoices, SurfaceError> {
        let Some(surface_ext) = self.inner.instance.surface_ext.as_ref() else {
            return Err(SurfaceError::Hal(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "VK_KHR_surface is not available",
            }));
        };
        // SAFETY: both handles came from this instance and are live.
        let capabilities = unsafe {
            surface_ext.get_physical_device_surface_capabilities(self.inner.physical, surface_raw)
        }
        .map_err(|error| conv::surface_error("vkGetPhysicalDeviceSurfaceCapabilitiesKHR", error))?;

        // The extent rule's raw inputs, in one line, because "what did the
        // surface actually say?" is the first question every swapchain-sizing
        // bug raises — and the answer differs structurally between Wayland (no
        // opinion, wide range) and X11 (a real size, and a range pinned to it).
        crcbl_core::log::debug!(
            "crcbl-vk: surface extents — current {:?}, min {:?}, max {:?}; shell asked for {:?}",
            swapchain::resolve_current_extent(capabilities.current_extent),
            (
                capabilities.min_image_extent.width,
                capabilities.min_image_extent.height
            ),
            (
                capabilities.max_image_extent.width,
                capabilities.max_image_extent.height
            ),
            desc.extent,
        );

        // SAFETY: as above.
        let offered = unsafe {
            surface_ext.get_physical_device_surface_formats(self.inner.physical, surface_raw)
        }
        .map_err(|error| conv::surface_error("vkGetPhysicalDeviceSurfaceFormatsKHR", error))?;
        swapchain::check_swapchain_format(
            desc.format,
            &crate::instance::surface_formats(&offered),
        )?;
        swapchain::check_swapchain_composite_alpha(
            desc.composite_alpha,
            &crate::instance::surface_composite_alpha(capabilities.supported_composite_alpha),
        )?;

        let extent = swapchain::resolve_swapchain_extent(desc.extent, &capabilities)?;
        if extent.clamped {
            // The seam's obligation 1 says the shell's size is authoritative;
            // Vulkan says `imageExtent` must be inside the surface's permitted
            // range, and on X11 that range is `currentExtent` exactly. When
            // they disagree there is no legal swapchain at the requested size,
            // so the clamp is forced — and is never silent.
            crcbl_core::log::warn!(
                "crcbl-vk: the shell asked for {:?} but the surface permits only \
                 {:?}..={:?} (currentExtent {:?}); configuring at {:?}. The shell's \
                 size is authoritative per the seam, so this means the two are out \
                 of step — usually a resize event still in flight.",
                desc.extent,
                (
                    capabilities.min_image_extent.width,
                    capabilities.min_image_extent.height
                ),
                (
                    capabilities.max_image_extent.width,
                    capabilities.max_image_extent.height
                ),
                swapchain::resolve_current_extent(capabilities.current_extent),
                extent.configured,
            );
        }

        // SAFETY: as above.
        let modes = unsafe {
            surface_ext.get_physical_device_surface_present_modes(self.inner.physical, surface_raw)
        }
        .map_err(|error| conv::surface_error("vkGetPhysicalDeviceSurfacePresentModesKHR", error))?;
        let wanted = conv::present_mode(desc.present_mode);
        let present_mode = if modes.contains(&wanted) {
            wanted
        } else {
            // The seam says the backend falls back to `Fifo`, which every
            // surface supports.
            crcbl_core::log::debug!(
                "crcbl-vk: {:?} is unavailable on this surface; falling back to Fifo",
                desc.present_mode
            );
            vk::PresentModeKHR::FIFO
        };
        let image_count = swapchain::resolve_image_count(desc.image_count, &capabilities);

        Ok(SurfaceChoices {
            capabilities,
            extent,
            image_count,
            present_mode,
        })
    }

    /// Registers a swapchain's images, views and sync under one state guard,
    /// unwinding every partial entry and driver object on failure.
    fn register_swapchain_resources(
        &self,
        state: &mut DeviceState,
        raw: vk::SwapchainKHR,
        images: &[vk::Image],
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainResources, SurfaceError> {
        let image_handles: Vec<ImageHandle> = images
            .iter()
            .map(|image| {
                // `ring_reuse: false` — a WSI image's acquire semaphore
                // already orders its reuse.
                self.inner.stamp(state.images.insert(ImageEntry::ring(
                    self.inner.id,
                    *image,
                    desc.format,
                    false,
                )))
            })
            .collect();
        // These rows are `swapchain_owned`, so `destroy_image` /
        // `destroy_image_view` refuse them and `Drop for DeviceInner` skips
        // them — nothing would ever reclaim them, and the `VkSwapchainKHR` they
        // name would outlive the device. So every failure below undoes them by
        // hand.
        let unwind = |state: &mut DeviceState,
                      image_handles: &[ImageHandle],
                      views: &[vk::ImageView],
                      view_handles: &[ImageViewHandle]| {
            for handle in image_handles {
                take_owned(&mut state.images, *handle, &self.inner);
            }
            for handle in view_handles {
                take_owned(&mut state.views, *handle, &self.inner);
            }
            // SAFETY: every view was created moments ago by this device, has
            // never been used, and is destroyed exactly once.
            unsafe {
                for view in views {
                    self.inner.raw.destroy_image_view(*view, None);
                }
                // SAFETY: the swapchain was created moments ago, nothing has
                // been acquired from it, and it is destroyed exactly once.
                self.inner.swapchain_ext.destroy_swapchain(raw, None);
            }
        };

        let (views, view_handles) = match self.build_views(state, images, desc.format, desc.label) {
            Ok(views) => views,
            Err(error) => {
                unwind(state, &image_handles, &[], &[]);
                return Err(error);
            }
        };
        let sync = match self.build_sync(state, images.len()) {
            Ok(sync) => sync,
            Err(error) => {
                unwind(state, &image_handles, &views, &view_handles);
                return Err(error);
            }
        };

        Ok(SwapchainResources {
            image_handles,
            views,
            view_handles,
            sync,
        })
    }

    /// The offscreen ring: a swapchain-shaped rotation of plain images.
    fn build_offscreen_ring(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainEntry, SurfaceError> {
        let caps = swapchain::offscreen_surface_caps();
        swapchain::check_swapchain_format(desc.format, &caps.formats)?;
        swapchain::check_swapchain_composite_alpha(desc.composite_alpha, &caps.composite_alpha)?;
        let extent = swapchain::resolve_swapchain_extent(
            desc.extent,
            &vk::SurfaceCapabilitiesKHR {
                min_image_extent: vk::Extent2D {
                    width: 1,
                    height: 1,
                },
                max_image_extent: vk::Extent2D {
                    width: self.inner.caps.limits.max_image_2d,
                    height: self.inner.caps.limits.max_image_2d,
                },
                ..Default::default()
            },
        )?;
        let count = desc
            .image_count
            .clamp(caps.min_image_count, caps.max_image_count);

        let (images, memory) =
            self.create_ring_images(extent.configured, count, desc.format, desc.label)?;

        let mut state = self.inner.state();
        let image_handles = self.register_ring_images(&mut state, &images, desc.format);
        let (views, view_handles) =
            match self.build_views(&mut state, &images, desc.format, desc.label) {
                Ok(views) => views,
                Err(error) => {
                    self.forget_ring_images(&mut state, &image_handles);
                    drop(state);
                    // SAFETY: every image and allocation was created moments
                    // ago by this device and has never been used.
                    unsafe {
                        for image in images {
                            self.inner.raw.destroy_image(image, None);
                        }
                        for block in memory {
                            self.inner.raw.free_memory(block, None);
                        }
                    }
                    return Err(error);
                }
            };
        drop(state);

        crcbl_core::log::info!(
            "crcbl-vk: offscreen ring {}x{} {:?}, {count} image(s)",
            extent.configured.0,
            extent.configured.1,
            desc.format,
        );
        Ok(SwapchainEntry {
            memory,
            ..SwapchainEntry::fresh(
                self.inner.id,
                extent.configured,
                images,
                views,
                view_handles,
                image_handles,
            )
        })
    }

    fn create_ring_images(
        &self,
        extent: (u32, u32),
        count: u32,
        format: Format,
        label: Option<&str>,
    ) -> Result<(Vec<vk::Image>, Vec<vk::DeviceMemory>), SurfaceError> {
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(conv::format(format))
            .extent(vk::Extent3D {
                width: extent.0,
                height: extent.1,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            // `TRANSFER_SRC` is what makes this a screenshot target;
            // `SAMPLED` is what will make it a tonemap input at P1.3.
            .usage(
                vk::ImageUsageFlags::COLOR_ATTACHMENT
                    | vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::TRANSFER_DST
                    | vk::ImageUsageFlags::SAMPLED,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);

        let mut images = Vec::with_capacity(count as usize);
        let mut memory = Vec::with_capacity(count as usize);
        for index in 0..count {
            let label = label.map(|label| format!("{label} [{index}]"));
            match self.inner.create_owned_image(&info, label.as_deref()) {
                Ok((image, block)) => {
                    images.push(image);
                    memory.push(block);
                }
                Err(error) => {
                    // SAFETY: everything created so far belongs to this device
                    // and has never been used.
                    unsafe {
                        for image in images {
                            self.inner.raw.destroy_image(image, None);
                        }
                        for block in memory {
                            self.inner.raw.free_memory(block, None);
                        }
                    }
                    return Err(SurfaceError::Hal(error));
                }
            }
        }
        Ok((images, memory))
    }

    /// Registers a ring's images, owned by this device rather than a driver
    /// swapchain: the offscreen ring's and a composed ring's.
    ///
    /// `ring_reuse: true` — they come back round with no semaphore to order
    /// the reuse.
    pub(crate) fn register_ring_images(
        &self,
        state: &mut DeviceState,
        images: &[vk::Image],
        format: Format,
    ) -> Vec<ImageHandle> {
        images
            .iter()
            .map(|image| {
                self.inner.stamp(state.images.insert(ImageEntry::ring(
                    self.inner.id,
                    *image,
                    format,
                    true,
                )))
            })
            .collect()
    }

    /// Takes [`VkDevice::register_ring_images`]' rows out again, for a ring
    /// whose build failed after them.
    pub(crate) fn forget_ring_images(&self, state: &mut DeviceState, handles: &[ImageHandle]) {
        for handle in handles {
            take_owned(&mut state.images, *handle, &self.inner);
        }
    }

    /// Creates one whole-image view per ring image, and registers them.
    ///
    /// The swapchain owns its images, so it owns their views —
    /// `crcbl-hal`'s swapchain module states why, and the alternative is the
    /// identical per-image cache in every consumer. As in
    /// [`build_sync`](Self::build_sync), every driver object is created before
    /// anything reaches the pools, so a failure part-way through has one thing
    /// to undo.
    pub(crate) fn build_views(
        &self,
        state: &mut DeviceState,
        images: &[vk::Image],
        format: Format,
        label: Option<&str>,
    ) -> Result<(Vec<vk::ImageView>, Vec<ImageViewHandle>), SurfaceError> {
        let mut created: Vec<vk::ImageView> = Vec::with_capacity(images.len());
        for (index, image) in images.iter().enumerate() {
            let info = vk::ImageViewCreateInfo::default()
                .image(*image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(conv::format(format))
                .subresource_range(conv::subresource_range(
                    crcbl_hal::ImageSubresourceRange::all(format),
                ));
            // SAFETY: `image` belongs to the swapchain this device just created
            // and `info` borrows nothing beyond the call.
            match unsafe { self.inner.raw.create_image_view(&info, None) } {
                Ok(view) => {
                    self.inner.set_object_name(
                        view,
                        Some(&match label {
                            Some(label) => format!("{label} view [{index}]"),
                            None => format!("crcbl swapchain view [{index}]"),
                        }),
                    );
                    created.push(view);
                }
                Err(error) => {
                    // SAFETY: everything created so far belongs to this device
                    // and has never been used.
                    unsafe {
                        for view in created {
                            self.inner.raw.destroy_image_view(view, None);
                        }
                    }
                    return Err(conv::surface_error("vkCreateImageView (swapchain)", error));
                }
            }
        }

        // Nothing below can fail, so every row is reachable through the entry
        // the caller is about to store.
        let handles = created
            .iter()
            .map(|view| {
                self.inner.stamp(state.views.insert(ViewEntry {
                    owner: self.inner.id,
                    raw: *view,
                    format,
                    swapchain_owned: true,
                }))
            })
            .collect();
        Ok((created, handles))
    }

    /// Creates the per-image and per-slot synchronisation a windowed swapchain
    /// owns.
    fn build_sync(
        &self,
        state: &mut DeviceState,
        image_count: usize,
    ) -> Result<FrameSync, SurfaceError> {
        // One more acquire slot than there are images: the ring must be able to
        // hold an acquire for every image plus the one being started.
        let slots = image_count + 1;
        let mut acquire = Vec::with_capacity(slots);
        let mut acquire_handles = Vec::with_capacity(slots);
        let mut present = Vec::with_capacity(image_count);
        let mut present_handles = Vec::with_capacity(image_count);

        let info = vk::SemaphoreCreateInfo::default();
        // Unsignalled. `acquire_armed` records whether a slot's fence is
        // actually pending, so a signalled-on-create fence would only be a
        // second, less accurate copy of that answer.
        let fence_info = vk::FenceCreateInfo::default();

        // Every driver object is created *before* anything reaches the pools,
        // so a failure part-way through has exactly one thing to undo. The
        // interleaved version leaks: the pool rows are `swapchain_owned`, which
        // `destroy_semaphore` refuses and `Drop for DeviceInner` skips, so
        // nothing would ever reclaim them.
        let mut created: Vec<vk::Semaphore> = Vec::with_capacity(slots + image_count);
        let mut created_fences: Vec<vk::Fence> = Vec::with_capacity(slots);
        let undo = |semaphores: &[vk::Semaphore], fences: &[vk::Fence]| {
            // SAFETY: everything named was created by this device moments ago,
            // has never been used, and is destroyed exactly once.
            unsafe {
                for semaphore in semaphores {
                    self.inner.raw.destroy_semaphore(*semaphore, None);
                }
                for fence in fences {
                    self.inner.raw.destroy_fence(*fence, None);
                }
            }
        };
        for index in 0..(slots + image_count) {
            // SAFETY: `info` is a plain binary-semaphore descriptor.
            let semaphore = match unsafe { self.inner.raw.create_semaphore(&info, None) } {
                Ok(semaphore) => semaphore,
                Err(error) => {
                    undo(&created, &created_fences);
                    return Err(conv::surface_error("vkCreateSemaphore", error));
                }
            };
            created.push(semaphore);
            if index < slots {
                self.inner
                    .set_object_name(semaphore, Some(&format!("crcbl acquire [{index}]")));
                // SAFETY: `fence_info` is a plain fence descriptor.
                match unsafe { self.inner.raw.create_fence(&fence_info, None) } {
                    Ok(fence) => created_fences.push(fence),
                    Err(error) => {
                        undo(&created, &created_fences);
                        return Err(conv::surface_error("vkCreateFence (acquire)", error));
                    }
                }
            } else {
                self.inner.set_object_name(
                    semaphore,
                    Some(&format!("crcbl present [{}]", index - slots)),
                );
            }
        }

        // Nothing below can fail, so every pool row inserted here is reachable
        // through the `SwapchainEntry` the caller is about to store.
        for (index, semaphore) in created.iter().copied().enumerate() {
            let handle = self.inner.stamp(state.semaphores.insert(SemaphoreEntry {
                owner: self.inner.id,
                raw: semaphore,
                timeline: false,
                swapchain_owned: true,
            }));
            if index < slots {
                acquire.push(semaphore);
                acquire_handles.push(handle);
            } else {
                present.push(semaphore);
                present_handles.push(handle);
            }
        }

        Ok(FrameSync {
            acquire,
            acquire_fence: created_fences,
            acquire_armed: vec![false; slots],
            acquire_handles,
            present,
            present_handles,
            next_slot: 0,
        })
    }
}

struct SurfaceChoices {
    capabilities: vk::SurfaceCapabilitiesKHR,
    extent: swapchain::ExtentDecision,
    image_count: u32,
    present_mode: vk::PresentModeKHR,
}

struct SwapchainResources {
    image_handles: Vec<ImageHandle>,
    views: Vec<vk::ImageView>,
    view_handles: Vec<ImageViewHandle>,
    sync: FrameSync,
}
