//! Swapchain lifecycle and presentation methods for [`WebGpuDevice`].

use crcbl_hal::{
    AcquiredFrame, HalError, ImageHandle, ImageViewHandle, PresentInfo, SurfaceError,
    SwapchainDesc, SwapchainHandle,
};

use super::checks::check_swapchain_extent;
use super::device::WebGpuDevice;
use super::tracking::{ImageState, SwapchainState};

impl WebGpuDevice {
    pub(super) fn create_swapchain_impl(
        &self,
        desc: &SwapchainDesc<'_>,
    ) -> Result<SwapchainHandle, SurfaceError> {
        check_swapchain_extent(desc)?;
        self.check_swapchain_caps(desc)?;
        let handle: SwapchainHandle = self.pool.alloc();
        self.channel
            .with(|channel| channel.encode(|stream| stream.create_swapchain(handle, desc)));
        self.swapchains
            .lock()
            .expect("the swapchain map was poisoned")
            .insert(
                handle.to_bits(),
                SwapchainState {
                    format: desc.format,
                    extent: desc.extent,
                    acquired: None,
                    presented: false,
                },
            );
        Ok(handle)
    }

    pub(super) fn reconfigure_swapchain_impl(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        check_swapchain_extent(desc)?;
        self.check_swapchain_caps(desc)?;
        self.channel
            .with(|channel| channel.encode(|stream| stream.reconfigure_swapchain(swapchain, desc)));
        let mut swapchains = self
            .swapchains
            .lock()
            .expect("the swapchain map was poisoned");
        let state = swapchains
            .entry(swapchain.to_bits())
            .or_insert(SwapchainState {
                format: desc.format,
                extent: desc.extent,
                acquired: None,
                presented: false,
            });
        state.format = desc.format;
        state.extent = desc.extent;
        // The pair a reconfigure leaves behind is the same one an acquire
        // would: last frame's, already presented and already expired. Retiring
        // it here rather than carrying it over keeps the rule one sentence long
        // — the replayer holds at most one acquired pair per swapchain.
        if let Some((image, view)) = state.acquired.take() {
            self.channel.with(|channel| {
                channel.encode(|stream| {
                    stream.destroy_image_view(view);
                    stream.destroy_image(image);
                })
            });
        }
        Ok(())
    }

    pub(super) fn destroy_swapchain_impl(&self, swapchain: SwapchainHandle) {
        let acquired = self
            .swapchains
            .lock()
            .expect("the swapchain map was poisoned")
            .remove(&swapchain.to_bits())
            .and_then(|state| state.acquired);
        if let Some((image, _)) = acquired {
            // The row `acquire_next_frame` filed for that image. Left behind it
            // would outlive the swapchain that minted it, and this map would
            // grow by one entry per swapchain the session ever destroys.
            self.images
                .lock()
                .expect("the image map was poisoned")
                .remove(&image.to_bits());
        }
        self.channel.with(|channel| {
            channel.encode(|stream| {
                // Destroying the swapchain does not retire the frame it last
                // handed out: the replayer files the texture and its view in
                // tables of their own, and only their own destroys remove them.
                if let Some((image, view)) = acquired {
                    stream.destroy_image_view(view);
                    stream.destroy_image(image);
                }
                stream.destroy_swapchain(swapchain);
            })
        });
    }

    /// Acquires the canvas's frame, and never reports it stale.
    ///
    /// # Why there is no [`SurfaceError::OutOfDate`] arm
    ///
    /// **A `GPUCanvasContext` is not a swapchain bound to a size it can
    /// outgrow.** `configure()` fixes the format, the usage and the alpha mode
    /// and says nothing about the resolution: WebGPU's *Canvas Context sizing*
    /// takes that from the element's `width` and `height` attributes, and
    /// setting either runs the spec's *update the canvas size*, which replaces
    /// the drawing buffer and rebuilds the context's texture descriptor from
    /// the canvas there and then. `getCurrentTexture()` therefore hands back a
    /// texture at the canvas's size **as of the call**. There is no stale
    /// configuration for the browser to notice, and correspondingly no signal
    /// in the API — no `OutOfDate`, no `VK_SUBOPTIMAL_KHR` — for this to
    /// translate. That is why [`AcquiredFrame::suboptimal`] is `false` rather
    /// than a measurement, and why `present` cannot report one either.
    ///
    /// # What that leaves, and why the recorded extent is still the right answer
    ///
    /// `extent` comes out of `self.swapchains`, which
    /// [`create_swapchain`](crcbl_hal::Device::create_swapchain) and
    /// [`reconfigure_swapchain`](crcbl_hal::Device::reconfigure_swapchain) fill from
    /// [`SwapchainDesc::extent`] — the size the caller *asked* for.
    /// `web/engine/gpu-replay.js`'s canvas branch drops that field, because a
    /// canvas owns its own size, so a reconfigure changes the format and the
    /// alpha mode and nothing about the resolution. Reporting the request back
    /// is nevertheless the swapchain seam's obligation 2 answered exactly: a
    /// canvas has no permitted range to clamp into, so what was configured *is*
    /// what was asked for.
    ///
    /// **The request and the texture stay the same number because of how a
    /// browser frame is shaped**, and this crate can only see two of the three
    /// links:
    ///
    /// * `web/engine/shell.js`'s `syncSize` is the only writer of
    ///   `canvas.width`/`canvas.height`, and it reports those very numbers
    ///   through `__crcbl_web_resize` in the next statement — so a size the
    ///   shell delivers is one the canvas already has.
    ///   `the_shim_reports_the_canvas_size_it_just_wrote` holds that.
    /// * The extent this reports is the one the last configure carried, never a
    ///   create-time cache.
    ///   `the_acquired_extent_is_the_one_last_configured` holds that.
    /// * `crcbl::engine`'s `Loop::frame_body` pumps the shell, calls
    ///   `GpuContext::resize` — hence `reconfigure_swapchain` — and only then
    ///   runs the frame that acquires. That link lives in a crate this one
    ///   cannot see, so it is stated here and held nowhere.
    ///
    /// Nothing can slip between them: a browser frame is one
    /// `requestAnimationFrame` turn holding both the wasm step and
    /// `web/engine/demo.js`'s replay of this very command, and a
    /// `ResizeObserver` callback cannot run in the middle of one.
    ///
    /// Both guards are in `super::tests`.
    pub(super) fn acquire_next_frame_impl(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        // Synchronous and deterministic on WebGPU — `getCurrentTexture` answers
        // in the call — so wasm allocates the image and view ids and no reply is
        // waited on. Both semaphores are `None`: acquire and present are
        // implicit, so there is nothing for a caller to wait on or signal.
        let image: ImageHandle = self.pool.alloc();
        let view: ImageViewHandle = self.pool.alloc();
        let (swapchain_format, extent, stale) = {
            let mut swapchains = self
                .swapchains
                .lock()
                .expect("the swapchain map was poisoned");
            match swapchains.get_mut(&swapchain.to_bits()) {
                Some(state) => {
                    // A fresh frame, so it has not been presented — the flag
                    // travels with the pair it describes.
                    state.presented = false;
                    (
                        state.format,
                        state.extent,
                        state.acquired.replace((image, view)),
                    )
                }
                // A handle this device never created, or one already destroyed.
                // The acquire still goes on the stream — the replayer is the
                // one that decides what an unknown swapchain is — and there is
                // no remembered pair to retire.
                // The format is unused on this path: an unknown swapchain
                // files no `ImageState`, so nothing later reads it back.
                None => (crcbl_hal::Format::Rgba8Unorm, (0, 0), None),
            }
        };
        {
            // A canvas texture is one mip of one array layer, so a view of it
            // is checked against the same shape every other backend checks it
            // against — `crcbl-vk` files its WSI images in the very pool
            // `create_image_view` looks in. Filing it here is what keeps a view
            // of an acquired frame a legal call rather than an unknown handle,
            // and retiring last frame's keeps this map one entry deep instead
            // of one per frame the session has drawn.
            let mut images = self.images.lock().expect("the image map was poisoned");
            if let Some((stale, _)) = stale {
                images.remove(&stale.to_bits());
            }
            images.insert(
                image.to_bits(),
                ImageState {
                    // The swapchain's own format, which is what a view of the
                    // acquired texture must ask for.
                    format: swapchain_format,
                    mip_levels: 1,
                    layers: 1,
                },
            );
        }
        self.channel.with(|channel| {
            channel.encode(|stream| {
                // Last frame's pair, retired before this one is filed, so the
                // replayer's tables hold one at a time instead of one per
                // frame the session has ever drawn. See `SwapchainState`.
                if let Some((image, view)) = stale {
                    stream.destroy_image_view(view);
                    stream.destroy_image(image);
                }
                stream.acquire_next_frame(swapchain, image, view)
            })
        });
        Ok(AcquiredFrame {
            image,
            view,
            extent,
            index: 0,
            acquire_semaphore: None,
            present_semaphore: None,
            // Never `true`, and there is no `OutOfDate` arm to reach it from:
            // a canvas is sized by its own attributes rather than by the
            // configure, so it has no stale state to report. See the method
            // docs for the whole of it.
            suboptimal: false,
        })
    }

    pub(super) fn present_impl(&self, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        // **A present needs a frame to present.** `crcbl-vk`, `crcbl-mtl` and
        // `crcbl-dx12` all answer "present without a matching acquire_next_frame"
        // and this backend answered `Ok`, so the same caller bug was a refusal
        // on three backends and an encoded command here — where the replayer
        // then presents a canvas whose texture this swapchain never handed out.
        //
        // **The pair cannot be the whole answer here.** It is retired at the
        // *next* acquire rather than at the present — see `acquire_next_frame`,
        // which is what keeps the replayer holding one pair per swapchain
        // instead of one per frame ever drawn — so `Some` alone means "an
        // acquire has happened since this swapchain was configured", not "a
        // frame is outstanding". `SwapchainState::presented` is the other half,
        // and with it this refuses everything the backends that take their slot
        // at present refuse: a present before any acquire, a present after a
        // `reconfigure_swapchain` destroyed the image behind the pair, and the
        // same frame presented twice.
        {
            let mut swapchains = self
                .swapchains
                .lock()
                .expect("the swapchain map was poisoned");
            let ready = swapchains
                .get_mut(&present.swapchain.to_bits())
                .filter(|state| state.acquired.is_some() && !state.presented);
            match ready {
                Some(state) => state.presented = true,
                None => {
                    return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                        "present without a matching acquire_next_frame".to_string(),
                    )));
                }
            }
        }
        self.channel
            .with(|channel| channel.encode(|stream| stream.present(present)));
        Ok(())
    }
}
