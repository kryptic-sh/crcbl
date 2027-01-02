//! Swapchain creation, rebuilding, frames and presentation.

use super::*;

impl NullDevice {
    pub(super) fn create_swapchain_impl(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainHandle, SurfaceError> {
        self.check_instance_owned(ObjectKind::Surface, desc.surface.to_bits(), "surface")
            .map_err(SurfaceError::Hal)?;
        if desc.extent.0 == 0 || desc.extent.1 == 0 {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "swapchain extent must be non-zero".to_string(),
            )));
        }
        let ring = self.build_ring(desc)?;
        Ok(self.insert(ObjectKind::Swapchain, desc.label, ring))
    }

    pub(super) fn reconfigure_swapchain_impl(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        // First, so a faulted call records nothing and changes nothing — the
        // property `Presenter::set_pacing`'s rollback asserts on.
        if self.recorder.take_reconfigure_failure() {
            return Err(SurfaceError::Hal(HalError::OutOfDeviceMemory));
        }
        if desc.extent.0 == 0 || desc.extent.1 == 0 {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "swapchain extent must be non-zero".to_string(),
            )));
        }
        self.check(ObjectKind::Swapchain, swapchain.to_bits(), "swapchain")
            .map_err(SurfaceError::Hal)?;

        // Reissue the whole ring — images, views *and* semaphores — which is
        // what a real backend does, since `crcbl-vk` recreates the
        // `VkSwapchainKHR`. A caller that wrongly held one of those handles
        // across a resize therefore fails here, on the backend that needs no
        // GPU, rather than on the one that does.
        //
        // Built **before** anything old is destroyed. The other order looks
        // tidier and is wrong: `build_ring` can fail (an extent past
        // `max_image_2d`), and a failed reconfigure that had already destroyed
        // the old ring would leave the swapchain naming dead handles — a call
        // that returned `Err` having broken the object it was given.
        let fresh = self.build_ring(desc)?;

        let stale = {
            let mut state = self.recorder.lock();
            let Some(object) = state.get_mut(ObjectKind::Swapchain, swapchain.to_bits()) else {
                return Err(SurfaceError::Hal(HalError::invalid_handle(
                    "swapchain",
                    swapchain,
                )));
            };
            let previous = core::mem::replace(&mut object.detail, fresh);
            // The rebuild is what clears the out-of-date latch, so a caller
            // that handles the resize gets a working swapchain back and one
            // that ignores it keeps being told. Here rather than at the top of
            // the method: a reconfigure that failed rebuilt nothing.
            state.swapchain_out_of_date = false;
            state.events.push(Event::Reconfigured {
                swapchain,
                extent: desc.extent,
            });
            previous
        };

        let Detail::Swapchain {
            images,
            views,
            acquire_semaphores,
            present_semaphores,
            ..
        } = stale
        else {
            unreachable!("a swapchain handle always carries swapchain detail");
        };
        self.destroy_ring(
            images,
            views,
            acquire_semaphores.into_iter().chain(present_semaphores),
        );
        Ok(())
    }

    pub(super) fn destroy_swapchain_impl(&self, swapchain: SwapchainHandle) {
        let owned = {
            let state = self.recorder.lock();
            match state
                .get(ObjectKind::Swapchain, swapchain.to_bits())
                .map(|object| &object.detail)
            {
                Some(Detail::Swapchain {
                    images,
                    views,
                    acquire_semaphores,
                    present_semaphores,
                    ..
                }) => Some((
                    images.clone(),
                    views.clone(),
                    acquire_semaphores.clone(),
                    present_semaphores.clone(),
                )),
                _ => None,
            }
        };
        if let Some((images, views, acquires, presents)) = owned {
            self.destroy_ring(images, views, acquires.into_iter().chain(presents));
        }
        self.remove(ObjectKind::Swapchain, swapchain.to_bits());
    }

    pub(super) fn acquire_next_frame_impl(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        self.check_current(swapchain)?;
        // Before the lock, like the `check` helpers in `device` and for the same
        // reason — the recorder's mutex is not reentrant, and the borrow of the
        // swapchain object below holds it until the frame is built. Reading it
        // here also spends the injection only on an acquire that got this far,
        // which is what leaves a refused one recording and consuming nothing.
        let suboptimal = self.recorder.take_suboptimal_acquire();
        let mut state = self.recorder.lock();
        let Some(object) = state.get_mut(ObjectKind::Swapchain, swapchain.to_bits()) else {
            return Err(SurfaceError::Hal(HalError::invalid_handle(
                "swapchain",
                swapchain,
            )));
        };
        let Detail::Swapchain {
            extent,
            images,
            views,
            acquire_semaphores,
            present_semaphores,
            next,
            acquired,
        } = &mut object.detail
        else {
            unreachable!("a swapchain handle always carries swapchain detail");
        };
        let index = *next;
        // The seam does not make an acquire exclusive — Vulkan lets a mailbox
        // ring hold several at once — so a second acquire overwrites rather
        // than being refused, exactly as every other backend's single slot
        // does. What the slot is for is the *present*, which needs to have been
        // given a frame at all.
        *acquired = Some(index);
        let slot = index as usize;
        // `.max(1)`, not `unwrap_or(1)`: `u32::try_from(0usize)` is `Ok(0)`, so
        // the fallback never fired for the one input it looked like it guarded
        // against, and an empty ring divided by zero.
        *next = (index + 1) % u32::try_from(images.len()).unwrap_or(u32::MAX).max(1);
        let frame = AcquiredFrame {
            image: images[slot],
            view: views[slot],
            // The extent the ring was actually built at, which is the
            // requested one unless `Recorder::clamp_acquired_extent_to` gave
            // this backend a platform opinion — the thing that makes
            // obligation 3's branch reachable at all.
            extent: *extent,
            index,
            acquire_semaphore: acquire_semaphores[slot],
            present_semaphore: present_semaphores[slot],
            suboptimal,
        };
        state.events.push(Event::Acquired { swapchain, index });
        Ok(frame)
    }

    pub(super) fn present_impl(
        &self,
        queue: QueueHandle,
        present: &PresentInfo<'_>,
    ) -> Result<(), SurfaceError> {
        self.check_queue(queue).map_err(SurfaceError::Hal)?;
        self.check_current(present.swapchain)?;
        for semaphore in present.waits {
            self.check(ObjectKind::Semaphore, semaphore.to_bits(), "semaphore")
                .map_err(SurfaceError::Hal)?;
        }
        let mut state = self.recorder.lock();
        // **A present needs a frame to present**, which this backend could not
        // say until it had somewhere to remember the acquire. The wording is
        // the one `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` already answer, so
        // one agnostic test holds every backend to the same sentence.
        let Some(Detail::Swapchain { acquired, .. }) = state
            .get_mut(ObjectKind::Swapchain, present.swapchain.to_bits())
            .map(|object| &mut object.detail)
        else {
            unreachable!("check_current resolved this swapchain a moment ago");
        };
        if acquired.take().is_none() {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "present without a matching acquire_next_frame".to_string(),
            )));
        }
        state.events.push(Event::Presented {
            swapchain: present.swapchain,
            present_id: present.present_id,
        });
        Ok(())
    }

    /// Records the request and returns at once, unless a timeout was injected.
    ///
    /// There is no display under this backend, so there is nothing a wait could
    /// observe and nothing that could make one late. On a device that does not
    /// advertise [`Features::PRESENT_FEEDBACK`] the seam requires exactly that
    /// answer anyway — an immediate `Ok`, never a refusal — so such a device
    /// needs no injection to be honest and is given none: it consumes nothing
    /// from [`Recorder::report_present_wait_timeouts`], leaving what was asked
    /// for owed to a device that can honour it. A device built with
    /// [`NullInstance::with_present_feedback`] claims the other half of the
    /// contract, and that is where an injected timeout comes out.
    ///
    /// The handle is still checked, because a caller waiting on a swapchain it
    /// already destroyed has a bug whether or not anyone was going to block —
    /// and so is the out-of-date latch, because a pacing wait is one of the
    /// three calls a resize makes fail. See [`check_current`](Self::check_current).
    pub(super) fn wait_until_presented_impl(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
    ) -> Result<(), SurfaceError> {
        self.check_current(swapchain)?;
        // After the checks and before the lock, exactly as `acquire_next_frame`
        // takes its own injection and for both of that call's reasons: the
        // recorder's mutex is not reentrant, and a wait the checks above
        // refused must spend nothing.
        let timed_out = self.caps.features.contains(Features::PRESENT_FEEDBACK)
            && self.recorder.take_present_wait_timeout();
        let mut state = self.recorder.lock();
        // Recorded either way. The wait was asked for and answered; which of
        // the two answers it got is the part the event has to carry.
        state.events.push(Event::PresentWaited {
            swapchain,
            present_id,
            timed_out,
        });
        if timed_out {
            Err(SurfaceError::Timeout)
        } else {
            Ok(())
        }
    }

    /// Always [`DisplayTiming::Unknown`], and the handle is checked first.
    ///
    /// There is no display under this backend to have a cadence, so this device
    /// never advertises [`Features::PRESENT_TIMING`] and the seam's answer for
    /// a device without it is the honest one here. The check is the same
    /// obligation-3 lookup every other method does: asking about a destroyed or
    /// foreign swapchain is a caller bug whether or not there was an answer to
    /// give.
    pub(super) fn display_timing_impl(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<DisplayTiming, SurfaceError> {
        self.check(ObjectKind::Swapchain, swapchain.to_bits(), "swapchain")
            .map_err(SurfaceError::Hal)?;
        Ok(DisplayTiming::Unknown)
    }

    /// Destroys what a ring holds, whether it is whole or only partly built.
    fn destroy_ring(
        &self,
        images: Vec<ImageHandle>,
        views: Vec<ImageViewHandle>,
        semaphores: impl IntoIterator<Item = Option<SemaphoreHandle>>,
    ) {
        // Views before images: the seam says every view of an image must
        // already be destroyed when the image is.
        for view in views {
            self.destroy_image_view(view);
        }
        for image in images {
            self.destroy_image(image);
        }
        for semaphore in semaphores.into_iter().flatten() {
            self.destroy_semaphore(semaphore);
        }
    }

    /// Builds a complete swapchain ring: one image, one view and — unless this
    /// device models an implicit acquire — one acquire and one present
    /// semaphore per ring slot.
    ///
    /// Shared by create and reconfigure so the four vectors can never end up
    /// with different lengths. They did once: reconfigure used to replace only
    /// the images and views, so reconfiguring from two images to three left
    /// two-element semaphore vectors and the third acquire indexed past the end
    /// of them. The lengths are an invariant, so one constructor establishes it.
    fn build_ring(&self, desc: &SwapchainDesc<'_>) -> Result<Detail, SurfaceError> {
        // `SwapchainDesc::format` must be one of `SurfaceCaps::formats`, and
        // this backend used to accept anything at all — including `D32Float`,
        // which no surface can present.
        if !SURFACE_FORMATS.contains(&desc.format) {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
                "{:?} is not one of this surface's formats {SURFACE_FORMATS:?}",
                desc.format
            ))));
        }
        // The same rule for `SwapchainDesc::composite_alpha`, against the list
        // `surface_caps` reports for this device's adapter. This backend used
        // to accept any mode, while `crcbl-vk`, `crcbl-dx12` and `crcbl-mtl`
        // refused one their surface did not offer.
        let offered = self.recorder.composite_alpha_on(self.adapter);
        if !offered.contains(&desc.composite_alpha) {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
                "SwapchainDesc::composite_alpha is {:?}, which this surface does not offer; \
                 SurfaceCaps::composite_alpha has {offered:?}",
                desc.composite_alpha
            ))));
        }
        // Clamped to what `surface_caps` reports, not to a pair of literals
        // that happened to agree with it.
        let image_count = desc.image_count.clamp(RING_MIN_IMAGES, RING_MAX_IMAGES);
        // The platform's say over the extent, if a test has given this backend
        // one — see `Recorder::clamp_acquired_extent_to`. Applied here rather
        // than at acquire so the ring's *images* are the clamped size too: a
        // swapchain reporting one extent and holding images of another is a
        // fixture no window system produces, and a render area derived from
        // those images would disagree with the acquired extent for a reason
        // that is the fixture's rather than the caller's.
        let extent = self.recorder.clamped_extent().unwrap_or(desc.extent);
        let mut images = Vec::with_capacity(image_count as usize);
        let mut views = Vec::with_capacity(image_count as usize);
        let mut acquire_semaphores = Vec::with_capacity(image_count as usize);
        let mut present_semaphores = Vec::with_capacity(image_count as usize);
        for index in 0..image_count {
            if let Err(error) = self.push_ring_image(desc, extent, &mut images, &mut views) {
                self.destroy_ring(
                    images,
                    views,
                    acquire_semaphores.into_iter().chain(present_semaphores),
                );
                return Err(SurfaceError::Hal(error));
            }
            if self.implicit_acquire {
                // The WebGPU shape: no semaphores at all, so the renderer's
                // wait/signal splice is a no-op rather than a branch.
                acquire_semaphores.push(None);
                present_semaphores.push(None);
            } else {
                let label = format!("swapchain acquire {index}");
                acquire_semaphores.push(Some(self.insert::<crate::Semaphore>(
                    ObjectKind::Semaphore,
                    Some(&label),
                    Detail::None,
                )));
                let label = format!("swapchain present {index}");
                present_semaphores.push(Some(self.insert::<crate::Semaphore>(
                    ObjectKind::Semaphore,
                    Some(&label),
                    Detail::None,
                )));
            }
        }
        Ok(Detail::Swapchain {
            extent,
            images,
            views,
            acquire_semaphores,
            present_semaphores,
            acquired: None,
            next: 0,
        })
    }

    /// Appends one ring slot's image and view. The image is pushed before the
    /// view is asked for, so a failed view leaves it where the unwind finds it.
    fn push_ring_image(
        &self,
        desc: &SwapchainDesc<'_>,
        extent: (u32, u32),
        images: &mut Vec<ImageHandle>,
        views: &mut Vec<ImageViewHandle>,
    ) -> Result<(), HalError> {
        let image = self.create_image(&ImageDesc {
            label: Some("swapchain image"),
            image_type: ImageType::D2,
            extent: crate::Extent3d::d2(extent.0, extent.1),
            format: desc.format,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::PRESENT,
        })?;
        images.push(image);
        // The swapchain owns its images, so it owns their views — see
        // `crate::swapchain`. A caller never creates or destroys one.
        views.push(self.create_image_view(&ImageViewDesc {
            label: Some("swapchain image view"),
            image,
            view_type: crate::ImageViewType::D2,
            format: desc.format,
            range: crate::ImageSubresourceRange::all(desc.format),
        })?);
        Ok(())
    }
}
