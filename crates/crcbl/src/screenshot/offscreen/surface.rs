//! The instance and the surface an unfinished offscreen open still owns.

use super::*;

/// A surface no [`OffscreenSetup`] has taken over yet, with the instance that
/// made it.
///
/// Dropping it destroys the surface, so an open that ends early, by an error or
/// by being dropped, does not leave it behind.
pub(super) struct OpenSurface {
    /// `None` once handed over.
    instance: Option<Box<dyn Instance>>,
    surface: SurfaceHandle,
}

impl OpenSurface {
    /// Takes ownership of `surface`, which `instance` made.
    pub(super) fn new(instance: Box<dyn Instance>, surface: SurfaceHandle) -> Self {
        Self {
            instance: Some(instance),
            surface,
        }
    }

    pub(super) fn instance(&self) -> &dyn Instance {
        self.instance
            .as_deref()
            .expect("only hand_over takes the instance, and it takes self")
    }

    pub(super) fn surface(&self) -> SurfaceHandle {
        self.surface
    }

    /// Gives both to the caller, who destroys the surface from now on.
    pub(super) fn hand_over(mut self) -> (Box<dyn Instance>, SurfaceHandle) {
        let instance = self
            .instance
            .take()
            .expect("only hand_over takes the instance, and it takes self");
        (instance, self.surface)
    }
}

impl Drop for OpenSurface {
    fn drop(&mut self) {
        if let Some(instance) = &self.instance {
            instance.destroy_surface(self.surface);
        }
    }
}
