//! The surface, and the swapchain on it, that an unfinished open still owns.

use super::*;

/// A surface no [`Presenter`] has taken over yet.
///
/// Dropping it destroys what it holds, the swapchain before the surface, so an
/// open that ends early, by an error or by being dropped, leaves neither
/// behind. The shared instance of [`SharedGpu`] outlives a failed open, and on
/// WebGPU only `destroy_surface` releases the canvas context.
#[derive(Debug)]
pub(super) struct OpenSurface {
    instance: Arc<dyn Instance>,
    surface: SurfaceHandle,
    swapchain: Option<(Arc<dyn Device>, SwapchainHandle)>,
    handed_over: bool,
}

impl OpenSurface {
    /// Takes ownership of `surface`, which `instance` made.
    pub(super) fn new(instance: Arc<dyn Instance>, surface: SurfaceHandle) -> Self {
        Self {
            instance,
            surface,
            swapchain: None,
            handed_over: false,
        }
    }

    pub(super) fn instance(&self) -> &dyn Instance {
        self.instance.as_ref()
    }

    pub(super) fn surface(&self) -> SurfaceHandle {
        self.surface
    }

    /// Takes ownership of `swapchain`, which `device` made on this surface.
    pub(super) fn hold_swapchain(&mut self, device: Arc<dyn Device>, swapchain: SwapchainHandle) {
        self.swapchain = Some((device, swapchain));
    }

    /// Gives the surface, and any swapchain held, to the caller, who destroys
    /// them from now on.
    pub(super) fn hand_over(mut self) -> (Arc<dyn Instance>, SurfaceHandle) {
        self.handed_over = true;
        (Arc::clone(&self.instance), self.surface)
    }
}

impl Drop for OpenSurface {
    fn drop(&mut self) {
        if self.handed_over {
            return;
        }
        if let Some((device, swapchain)) = self.swapchain.take() {
            device.destroy_swapchain(swapchain);
        }
        self.instance.destroy_surface(self.surface);
    }
}
