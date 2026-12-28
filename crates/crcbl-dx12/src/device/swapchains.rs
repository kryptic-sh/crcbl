//! Swapchains, their back buffers and offscreen rings, and presentation.

use std::sync::Arc;
use std::time::Duration;

use crcbl_hal::{
    AcquiredFrame,
    Device,
    DisplayTiming,
    Extent3d,
    HalError,
    ImageDesc,
    ImageHandle,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewHandle,
    ImageViewType,
    PresentInfo,
    PresentMode,
    QueueHandle,
    SurfaceError,
    SwapchainDesc,
    SwapchainHandle,
};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::{
    Dx12Device,
    ImageEntry,
    label_object,
};
use crate::instance::OFFSCREEN_HWND;
use crate::present::PresentWait;
use crate::swapchain::SwapchainEntry;
use crate::{
    handle,
    present,
    swapchain,
};

impl Dx12Device {
    /// Files a swapchain's back buffers in this device's tables and gives each
    /// one a whole-image render target view.
    ///
    /// Shared by `create_swapchain` and `reconfigure_swapchain`, which need the
    /// identical work: `ResizeBuffers` invalidates every `GetBuffer` result, so
    /// a reconfigure re-registers from scratch rather than patching.
    ///
    /// **Nothing is left half-created.** A failure part-way through destroys
    /// what this call already made, so the caller is not left with orphaned
    /// descriptors in the heaps and rows in the pools that no swapchain names.
    ///
    /// # Errors
    ///
    /// `GetBuffer`'s failure through [`swapchain::surface_error`], or
    /// `create_image_view`'s — which here can only be a descriptor heap that
    /// will not grow.
    fn register_backbuffers(
        &self,
        created: &swapchain::Created,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(Vec<ImageHandle>, Vec<ImageViewHandle>), SurfaceError> {
        let mut images: Vec<ImageHandle> = Vec::with_capacity(created.buffers as usize);
        let mut views: Vec<ImageViewHandle> = Vec::with_capacity(created.buffers as usize);
        let outcome = (|| -> Result<(), SurfaceError> {
            for index in 0..created.buffers {
                // SAFETY: `created.raw` is a live swapchain this device just
                // created or resized, `index` is below its buffer count, and
                // `ID3D12Resource` is the IID asked for — which is what a
                // D3D12 swapchain's buffers are.
                let raw: ID3D12Resource =
                    unsafe { created.raw.GetBuffer(index) }.map_err(|error| {
                        swapchain::surface_error(
                            &self.inner.raw,
                            "IDXGISwapChain::GetBuffer",
                            &error,
                        )
                    })?;
                if let Some(label) = desc.label {
                    label_object(&raw, label);
                }
                let slot = self.state().images.insert(ImageEntry {
                    owner: self.inner.owner.id,
                    raw,
                    // The format the *views* carry, which is what a render pass
                    // and a later `create_image_view` are checked against. The
                    // resource underneath is `present::buffer_format` of it —
                    // see `crate::swapchain`.
                    format: desc.format,
                    image_type: ImageType::D2,
                    // `TRANSFER_SRC` beside the attachment usage so a presented
                    // frame can be copied out — `crcbl screenshot`'s shape,
                    // and the same pair `crcbl-vk` puts on its swapchain
                    // images. Neither usage adds a descriptor beyond the render
                    // target view.
                    usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                    extent: Extent3d::d2(created.extent.0, created.extent.1),
                    mip_levels: 1,
                    slices: 1,
                    samples: 1,
                });
                let image = handle::stamp(self.inner.owner, slot);
                images.push(image);
                let view = self.create_image_view(&ImageViewDesc {
                    label: desc.label,
                    image,
                    view_type: ImageViewType::D2,
                    format: desc.format,
                    range: ImageSubresourceRange::all(desc.format),
                })?;
                views.push(view);
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            for view in views {
                self.destroy_image_view(view);
            }
            for image in images {
                self.destroy_image(image);
            }
            return Err(error);
        }
        Ok((images, views))
    }

    /// The offscreen ring's images: [`register_backbuffers`](Self::register_backbuffers)
    /// with `create_image` where `GetBuffer` was.
    ///
    /// The two are deliberately **not** one function with a flag. What they
    /// share is the rollback and the loop shape; what differs is every line
    /// that matters — where the resource comes from, what usage it carries, and
    /// what format it is created with. A ring image is this backend's own
    /// texture, so it takes the caller's format directly rather than
    /// `present::buffer_format`'s linear spelling: the sRGB strip exists only
    /// because `DXGI_SWAP_EFFECT_FLIP_DISCARD` rejects an `_SRGB` back buffer,
    /// and there is no swap effect here to reject anything.
    ///
    /// The usage set is `crcbl-vk`'s for the same ring, and each bit is load
    /// bearing: `COLOR_ATTACHMENT` because a frame is rendered into it,
    /// `TRANSFER_SRC` because a screenshot copies out of it, `TRANSFER_DST`
    /// because a pass may clear it through a copy, and `SAMPLED` because a
    /// tonemap reads the previous target.
    ///
    /// # Errors
    ///
    /// `create_image`'s — a descriptor D3D12 refuses, or an allocation that
    /// failed — or `create_image_view`'s, which here can only be a descriptor
    /// heap that will not grow.
    fn register_ring_images(
        &self,
        extent: (u32, u32),
        count: u32,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(Vec<ImageHandle>, Vec<ImageViewHandle>), SurfaceError> {
        let mut images: Vec<ImageHandle> = Vec::with_capacity(count as usize);
        let mut views: Vec<ImageViewHandle> = Vec::with_capacity(count as usize);
        let outcome = (|| -> Result<(), HalError> {
            for index in 0..count {
                let label = desc.label.map(|label| format!("{label} [{index}]"));
                let image = self.create_image(&ImageDesc {
                    label: label.as_deref(),
                    image_type: ImageType::D2,
                    extent: Extent3d::d2(extent.0, extent.1),
                    format: desc.format,
                    mip_levels: 1,
                    samples: 1,
                    usage: ImageUsage::COLOR_ATTACHMENT
                        | ImageUsage::TRANSFER_SRC
                        | ImageUsage::TRANSFER_DST
                        | ImageUsage::SAMPLED,
                })?;
                images.push(image);
                let view = self.create_image_view(&ImageViewDesc {
                    label: label.as_deref(),
                    image,
                    view_type: ImageViewType::D2,
                    format: desc.format,
                    range: ImageSubresourceRange::all(desc.format),
                })?;
                views.push(view);
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            for view in views {
                self.destroy_image_view(view);
            }
            for image in images {
                self.destroy_image(image);
            }
            return Err(SurfaceError::Hal(error));
        }
        Ok((images, views))
    }

    /// Builds the ring of plain images an offscreen surface's "swapchain" is.
    ///
    /// Nothing DXGI owns is created: no `IDXGISwapChain3`, so no back buffers,
    /// no waitable object and no `MakeWindowAssociation`. See
    /// [`crate::swapchain`] for the table of what each seam call does on one of
    /// these instead.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] through `swapchain::check_offscreen` for
    /// a descriptor the caps did not offer, or
    /// [`register_ring_images`](Self::register_ring_images)'.
    fn create_offscreen_ring(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainHandle, SurfaceError> {
        let (extent, count) = swapchain::check_offscreen(desc)?;
        let (images, views) = self.register_ring_images(extent, count, desc)?;
        let entry = SwapchainEntry {
            owner: self.inner.owner.id,
            composition: None,
            // The field that decides everything else about this entry.
            raw: None,
            // Nothing to wait on, which `swapchain::wait` answers immediately.
            waitable: swapchain::Waitable::none(),
            hwnd: OFFSCREEN_HWND,
            extent,
            composite_alpha: desc.composite_alpha,
            buffers: count,
            next_offscreen: 0,
            acquired: None,
            present_mode: present::resolve_offscreen_present_mode(desc.present_mode),
            flags: swapchain::NO_SWAP_CHAIN_FLAGS,
            images,
            views,
            ledger: present::PresentLedger::default(),
        };
        crcbl_core::log::info!(
            "crcbl-dx12: offscreen ring {}x{} {:?}, {count} image(s)",
            extent.0,
            extent.1,
            desc.format,
        );
        let handle = self.state().swapchains.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn create_swapchain_impl(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainHandle, SurfaceError> {
        let Some(window) = self.inner.instance.surface_window(desc.surface)? else {
            return self.create_offscreen_ring(desc);
        };
        let (created, composition) = swapchain::create(
            &self.inner.instance.factory,
            &self.inner.raw,
            &self.inner.queue,
            &window,
            desc,
            self.inner.instance.allow_tearing,
        )?;
        let (images, views) = self.register_backbuffers(&created, desc)?;
        let entry = SwapchainEntry {
            owner: self.inner.owner.id,
            composition,
            raw: Some(created.raw),
            waitable: created.waitable,
            hwnd: window.hwnd.0 as usize,
            extent: created.extent,
            composite_alpha: desc.composite_alpha,
            buffers: created.buffers,
            next_offscreen: 0,
            acquired: None,
            present_mode: created.present_mode,
            flags: created.flags,
            images,
            views,
            ledger: present::PresentLedger::default(),
        };
        let handle = self.state().swapchains.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    /// Resizes or recreates a swapchain's backing images and their views, after
    /// the old ones have been destroyed and cleared.
    ///
    /// Holds no lock across [`register_ring_images`](Self::register_ring_images)
    /// or [`register_backbuffers`](Self::register_backbuffers), because both
    /// call `create_image_view`, which locks `DeviceState` itself.
    fn recreate_swapchain_buffers(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
        offscreen: bool,
        extent: (u32, u32),
        buffers: u32,
    ) -> Result<(PresentMode, Vec<ImageHandle>, Vec<ImageViewHandle>), SurfaceError> {
        if offscreen {
            // There is nothing to resize: a ring is plain images, and the new
            // extent is simply what the replacements are created at. The old
            // ones are already gone, which is the same precondition
            // `ResizeBuffers` has and the reason both paths destroy first.
            let (images, views) = self.register_ring_images(extent, buffers, desc)?;
            return Ok((
                present::resolve_offscreen_present_mode(desc.present_mode),
                images,
                views,
            ));
        }

        let present_mode =
            present::resolve_present_mode(desc.present_mode, self.inner.instance.allow_tearing);
        // Re-fetched and released before `register_backbuffers`, because
        // `create_image_view` takes the device's one non-reentrant `Mutex`.
        let created = {
            let state = self.state();
            let entry =
                handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
            swapchain::resize(&self.inner.raw, entry, extent, buffers, desc.format)?;
            swapchain::Created {
                raw: entry
                    .raw
                    .clone()
                    .unwrap_or_else(|| unreachable!("a windowed swapchain has a DXGI object")),
                waitable: Arc::clone(&entry.waitable),
                extent,
                buffers,
                present_mode,
                flags: entry.flags,
            }
        };
        let (images, views) = self.register_backbuffers(&created, desc)?;
        Ok((present_mode, images, views))
    }

    pub(super) fn reconfigure_swapchain_impl(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        let window = self.inner.instance.surface_window(desc.surface)?;
        let hwnd = window.as_ref().map(|window| window.hwnd);
        // Which surface this descriptor names decides which rules apply, and
        // the comparison below is what refuses a descriptor that named the
        // other kind: a window is a non-zero address and a ring is zero, so
        // "move this swapchain onto an offscreen surface" fails here rather
        // than half-way through a `ResizeBuffers` on nothing.
        let offscreen = hwnd.is_none();
        let (extent, buffers) = match &window {
            None => swapchain::check_offscreen(desc)?,
            Some(window) => swapchain::check(desc, window.composition.is_some())?,
        };
        let (old_images, old_views) = {
            let state = self.state();
            let entry =
                handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
            if entry.hwnd != hwnd.map_or(OFFSCREEN_HWND, |hwnd| hwnd.0 as usize) {
                return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                    "reconfigure_swapchain cannot move a swapchain to a different surface"
                        .to_string(),
                )));
            }
            // No format comparison: a changed format is a reconfigure like a
            // changed extent. `check` and `check_offscreen` above already
            // confined it to what the surface offers, `ResizeBuffers` takes
            // the new one, and the views below are built from `desc`.
            if entry.composite_alpha != desc.composite_alpha {
                // `ResizeBuffers` takes no alpha mode at all, so a changed one
                // would be accepted and silently not applied.
                return Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
                    "reconfigure_swapchain cannot change a swapchain's composite alpha from \
                     {:?} to {:?}: ResizeBuffers keeps the alpha mode it was created with; \
                     destroy it and create another",
                    entry.composite_alpha, desc.composite_alpha
                ))));
            }
            if entry.raw.is_some() {
                // Before anything is destroyed, so a refusal leaves the
                // swapchain exactly as it was. Only a windowed swapchain has
                // back buffers DXGI counts references to; an offscreen ring
                // recreates plain images, and a command buffer still holding an
                // old one only keeps that image alive a little longer.
                let back_buffers = entry
                    .images
                    .iter()
                    .map(|&image| {
                        handle::lookup(&state.images, "image", image, self.inner.owner)
                            .map(|image| image.raw.clone())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                swapchain::check_back_buffers_released(
                    &back_buffers,
                    state.command_buffers.iter().map(|(buffer, recorded)| {
                        (
                            handle::stamp(self.inner.owner, buffer),
                            recorded.retained.as_slice(),
                        )
                    }),
                )?;
            }
            (entry.images.clone(), entry.views.clone())
        };

        // Both preconditions of `ResizeBuffers`, in the only order that works.
        self.wait_idle()?;
        for view in old_views {
            self.destroy_image_view(view);
        }
        for image in old_images {
            self.destroy_image(image);
        }
        {
            // Forgotten *now*, not when the new ones are ready. Every step
            // below can fail, and an entry left naming handles that have just
            // been destroyed would hand a dead view to the next
            // `acquire_next_frame`; empty lists make that acquire an error
            // instead, which is what a caller can act on.
            let mut state = self.state();
            let entry = handle::lookup_mut(
                &mut state.swapchains,
                "swapchain",
                swapchain,
                self.inner.owner,
            )?;
            entry.images.clear();
            entry.views.clear();
            // And the outstanding acquire, for the same reason one line up: the
            // index it holds points into the images just destroyed, so a present
            // across a reconfigure would present a dead back buffer. `crcbl-vk`
            // and the null backend get this by replacing the whole entry; this
            // one edits in place, so it has to say so. Held to it by
            // `a_present_without_an_acquire_is_refused` in
            // `crates/crcbl/tests/hal_seam_e2e.rs`, which is what found it.
            entry.acquired = None;
        }

        let (present_mode, images, views) =
            self.recreate_swapchain_buffers(swapchain, desc, offscreen, extent, buffers)?;

        let mut state = self.state();
        let entry = handle::lookup_mut(
            &mut state.swapchains,
            "swapchain",
            swapchain,
            self.inner.owner,
        )?;
        entry.extent = extent;
        entry.buffers = buffers;
        entry.present_mode = present_mode;
        entry.images = images;
        entry.views = views;
        // The ring restarts at its first image for the same reason the ledger
        // restarts: a cursor left past the end of a shorter ring would index
        // out of `images` on the very next acquire.
        entry.next_offscreen = 0;
        // The numbering restarts, per `PresentInfo::present_id`.
        entry.ledger = present::PresentLedger::default();
        Ok(())
    }

    pub(super) fn destroy_swapchain_impl(&self, swapchain: SwapchainHandle) {
        let (images, views) = {
            let state = self.state();
            let Ok(entry) =
                handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)
            else {
                return;
            };
            (entry.images.clone(), entry.views.clone())
        };
        if let Err(error) = self.wait_idle() {
            crcbl_core::log::error!(
                "crcbl-dx12: a swapchain was destroyed with the queue unfinished: {error}"
            );
        }
        for view in views {
            self.destroy_image_view(view);
        }
        for image in images {
            self.destroy_image(image);
        }
        let mut state = self.state();
        drop(handle::take_owned(
            &mut state.swapchains,
            swapchain,
            self.inner.owner,
        ));
    }

    pub(super) fn acquire_next_frame_impl(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        let mut state = self.state();
        self.inner.poll_retire(&mut state);
        let owner = self.inner.owner;
        let entry = handle::lookup_mut(&mut state.swapchains, "swapchain", swapchain, owner)?;
        let index = match entry.raw.as_ref() {
            // SAFETY: `raw` is a live swapchain this device created. The call
            // reads no pointer of ours and returns an index by value.
            Some(raw) => unsafe { raw.GetCurrentBackBufferIndex() },
            // The offscreen ring's own cursor, which `present` bumps. Same
            // implicit-acquire shape, with the rotation kept here because there
            // is no DXGI object keeping it.
            None => entry.next_offscreen,
        };
        let slot = index as usize;
        let (Some(&image), Some(&view)) = (entry.images.get(slot), entry.views.get(slot)) else {
            let source = if entry.is_offscreen() {
                "the offscreen ring's cursor is"
            } else {
                "GetCurrentBackBufferIndex answered"
            };
            return Err(SurfaceError::Hal(HalError::Backend(format!(
                "{source} {index} for a swapchain of {} image(s)",
                entry.buffers
            ))));
        };
        // Recorded only once there is a frame to hand back, so an acquire that
        // failed does not leave a present looking matched. Overwriting an index
        // already sitting here is deliberate rather than an oversight: nothing
        // in DXGI is consumed by an acquire — `GetCurrentBackBufferIndex` is a
        // read and the ring cursor only moves on a present — so a second
        // acquire costs nothing and is simply the one the next present matches.
        entry.acquired = Some(index);
        Ok(AcquiredFrame {
            image,
            view,
            extent: entry.extent,
            index,
            acquire_semaphore: None,
            present_semaphore: None,
            suboptimal: false,
        })
    }

    pub(super) fn present_impl(
        &self,
        queue: QueueHandle,
        present: &PresentInfo<'_>,
    ) -> Result<(), SurfaceError> {
        // The queue first, as `submit` does: a handle from another device is a
        // caller bug with its own contract, and reporting it after a resolution
        // failure further down would lose it.
        self.inner.check_queue(queue)?;
        if let Some(wait) = present.waits.first() {
            // `acquire_next_frame` hands out no present semaphore — the
            // implicit-acquire shape — so a caller following the seam splices an
            // empty slice here, and `DXGI_PRESENT_PARAMETERS` has nowhere to put
            // one anyway. The handle is resolved first so the two ways of
            // getting here stay apart: a handle no device issued is
            // [`HalError::InvalidHandle`], and a live semaphore this swapchain
            // never gave out is a descriptor that named the wrong object.
            // Refused either way rather than dropped, which would present a
            // frame before the work it waits on has run.
            let state = self.state();
            handle::lookup(&state.semaphores, "semaphore", *wait, self.inner.owner)?;
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "PresentInfo::waits names a semaphore, and this backend's acquire_next_frame hands \
                 none out: DXGI presents with no wait to put one in"
                    .to_string(),
            )));
        }
        let owner = self.inner.owner;
        // Resolved, then released: `Present` blocks when the frame queue is
        // full, and this device has one lock over every table.
        let (raw, mode) = {
            let mut state = self.state();
            let entry =
                handle::lookup_mut(&mut state.swapchains, "swapchain", present.swapchain, owner)?;
            // Before either shape does anything: a present with nothing behind
            // it is a caller bug, and it has to be named rather than served.
            // `Present` names no image, so DXGI would happily show the current
            // back buffer a second time and a ring would rotate onto a frame
            // nothing drew — both of which look like a rendering fault several
            // frames later instead of the mistake they are. The sentence is the
            // one `crcbl-vk` and `crcbl-mtl` already answer with; nothing
            // asserts the text, but a seam obligation reading differently on
            // each backend is a message no caller can learn.
            if entry.acquired.take().is_none() {
                return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                    "present without a matching acquire_next_frame".to_string(),
                )));
            }
            let Some(raw) = entry.raw.clone() else {
                // "Presenting" a ring image is advancing the ring. The image
                // stays valid and is reused when the cursor comes back round,
                // exactly as a back buffer is.
                //
                // The id is deliberately not recorded: nothing will ever
                // complete it, because there is no display and no waitable
                // object, and an unrecorded id is what makes
                // `wait_until_presented` answer at once instead of blocking on
                // a frame that is already as finished as it will ever be.
                entry.advance_offscreen();
                return Ok(());
            };
            (raw, entry.present_mode)
        };
        swapchain::present(&self.inner.raw, &raw, mode)?;

        let Some(id) = present.present_id else {
            return Ok(());
        };
        let mut state = self.state();
        // The frame has gone out, so a swapchain destroyed from another thread
        // while it was in flight is not a failure to report back — there is
        // nothing left to record the id on, and nothing left to wait for it.
        let Ok(entry) =
            handle::lookup_mut(&mut state.swapchains, "swapchain", present.swapchain, owner)
        else {
            crcbl_core::log::debug!(
                "crcbl-dx12: a swapchain went away during a present, so id {id} is lost"
            );
            return Ok(());
        };
        if !entry.ledger.record_present(id) {
            crcbl_core::log::debug!(
                "crcbl-dx12: present id {id} does not follow this swapchain's last, so nothing \
                 will be able to wait for it"
            );
        }
        Ok(())
    }

    pub(super) fn wait_until_presented_impl(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        timeout: Duration,
    ) -> Result<(), SurfaceError> {
        let waitable = {
            let state = self.state();
            let entry =
                handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
            match entry.ledger.plan(present_id) {
                PresentWait::NothingToWaitFor => return Ok(()),
                PresentWait::Block => Arc::clone(&entry.waitable),
            }
        };
        swapchain::wait(&waitable, timeout)
    }

    pub(super) fn display_timing_impl(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<DisplayTiming, SurfaceError> {
        let state = self.state();
        handle::lookup(&state.swapchains, "swapchain", swapchain, self.inner.owner)?;
        Ok(DisplayTiming::Unknown)
    }
}
