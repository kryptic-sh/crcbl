//! The engine's error types: the GPU seam's refusals and what stops a loop.

#[cfg(doc)]
use crate::adapter::ADAPTER_ENV_VAR;

use super::*;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// What can go wrong between the window and the device.
#[derive(Debug)]
pub enum GpuError {
    /// No GPU backend could be opened at all.
    NoBackend(crate::backend::GpuError),
    /// The backend has no adapter, no graphics queue, or no usable format.
    Unusable(&'static str),
    /// [`ADAPTER_ENV_VAR`] named no adapter here, or named one that cannot
    /// present to this window.
    ///
    /// Never a fallback, for the reason [`crate::adapter`] gives: a run on an
    /// adapter nobody asked for is a green result about the wrong device.
    AdapterPin(crate::adapter::PinMiss),
    /// A HAL call failed.
    Hal(HalError),
    /// A surface or swapchain call failed.
    Surface(SurfaceError),
    /// The render graph refused the frame.
    Graph(crcbl_render::GraphError),
    /// A `--screenshot` frame could not be read back or written.
    ///
    /// Its own variant rather than a `Hal`, because most of what can go wrong
    /// here is not the device's: a directory that does not exist, a readback
    /// that never landed, an extent whose bytes do not fit a `usize`. A run
    /// asked for a file and did not get one, and that has to stop the run —
    /// see `GpuContext::set_screenshot`, named rather than linked because it is
    /// `cfg(not(target_arch = "wasm32"))` and does not exist in a browser
    /// build.
    Screenshot(String),
}

impl GpuError {
    /// A sample's own pools refusing the content it was built around.
    ///
    /// `subject` names what did not fit — "shard's zone", "towers' field" — and
    /// `error` is what the pool said, which carries the capacity and the number
    /// asked for. Every 3D sample was assembling that sentence by hand after
    /// its `place()` call, so the next one would have had to guess the wording.
    ///
    /// A constructor rather than a `From` impl, for two reasons. The subject is
    /// half the message and no `From` can carry it: "the instance pool is full"
    /// on its own does not say which sample's content overflowed, and this
    /// error is only ever read out of a run that failed to start. And the
    /// callers do not share an error type — `apps/puppet` hands over its own
    /// `PlaceError`, which folds the vertex pool's refusal in beside the
    /// instance pool's — so the argument is anything that can say what went
    /// wrong.
    ///
    /// [`HalError::InvalidDescriptor`] because that is what it is: the pool
    /// capacities are a descriptor the sample wrote, and the device never saw
    /// the frame.
    #[must_use]
    pub fn pools(subject: &str, error: &impl std::fmt::Display) -> Self {
        Self::Hal(HalError::InvalidDescriptor(format!(
            "{subject} does not fit its own pools: {error}"
        )))
    }
}

impl std::fmt::Display for GpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoBackend(error) => write!(
                f,
                "{error}\n\
                 hint: `--backend null` runs the same loop against the recording \
                 no-op backend, which needs no driver."
            ),
            Self::Unusable(what) => write!(f, "the backend is unusable: {what}"),
            Self::AdapterPin(error) => write!(f, "{error}"),
            Self::Hal(error) => write!(f, "{error}"),
            Self::Surface(error) => write!(f, "{error}"),
            Self::Graph(error) => write!(f, "render graph: {error}"),
            Self::Screenshot(what) => write!(f, "screenshot: {what}"),
        }
    }
}

impl std::error::Error for GpuError {}

impl From<crate::backend::GpuError> for GpuError {
    fn from(error: crate::backend::GpuError) -> Self {
        Self::NoBackend(error)
    }
}

impl From<HalError> for GpuError {
    fn from(error: HalError) -> Self {
        Self::Hal(error)
    }
}

impl From<crate::adapter::PinMiss> for GpuError {
    fn from(error: crate::adapter::PinMiss) -> Self {
        Self::AdapterPin(error)
    }
}

impl From<SurfaceError> for GpuError {
    fn from(error: SurfaceError) -> Self {
        Self::Surface(error)
    }
}

impl From<crcbl_render::GraphError> for GpuError {
    fn from(error: crcbl_render::GraphError) -> Self {
        Self::Graph(error)
    }
}

impl From<PresentError> for GpuError {
    /// Each of the presenter's refusals onto the variant of the same name, so
    /// a game matching on a [`GpuError`] sees what it saw before the device
    /// and swapchain moved into [`Presenter`].
    fn from(error: PresentError) -> Self {
        match error {
            PresentError::NoBackend(error) => Self::NoBackend(error),
            PresentError::Unusable(what) => Self::Unusable(what),
            PresentError::AdapterPin(error) => Self::AdapterPin(error),
            PresentError::Hal(error) => Self::Hal(error),
            PresentError::Surface(error) => Self::Surface(error),
        }
    }
}

/// Anything that can stop a loop, plus whatever the game itself refuses.
///
/// Every sample had its own copy of this enum with the same five loop variants
/// and the same `Display` arms, differing only in the name and in one variant
/// carrying that game's error type. That is duplicated *knowledge*, not
/// duplicated shape: "the swapchain never presented" reads the same however the
/// game above it is spelled, and five copies is five places for the hint text
/// to drift.
///
/// `G` is the game's own error. A game that cannot fail on its own leaves it at
/// the default [`Infallible`](core::convert::Infallible), which makes
/// [`Self::Game`] uninhabited and costs the enum nothing.
///
/// # Why there is no `From<G>`
///
/// The three engine error types convert with `?`, so the bring-up path reads as
/// it did. A blanket `impl<G> From<G> for LoopError<G>` cannot join them —
/// `G` may itself be [`ShellError`], so the compiler rejects the overlap — and
/// dropping the concrete impls to buy it would cost every `?` in the loop to
/// save one at the game's constructor. Game errors are wrapped by name:
/// `.map_err(LoopError::Game)`.
#[derive(Debug)]
pub enum LoopError<G = core::convert::Infallible> {
    /// No shell backend could be opened: nothing is listening, or this platform
    /// has none yet.
    NoWindowSystem(ShellError),
    /// The window system refused something.
    Shell(ShellError),
    /// The window was never configured, so there was never a size to create a
    /// swapchain at.
    Configure(ConfigureError),
    /// The swapchain reconfigured over and over and never presented a frame.
    /// See [`MAX_CONSECUTIVE_RECONFIGURES`].
    NeverPresented,
    /// The GPU seam failed.
    Gpu(GpuError),
    /// The game refused to start or to step.
    Game(G),
}

impl<G: std::fmt::Display> std::fmt::Display for LoopError<G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoWindowSystem(error) => write!(
                f,
                "no window system: {error}\n\
                 hint: either nothing is listening (no compositor, no DISPLAY), \
                 or this platform has no shell backend yet. `--headless` runs \
                 the same loop with no window and works everywhere."
            ),
            Self::Shell(error) => write!(f, "shell error: {error}"),
            Self::Configure(error) => write!(f, "{error}"),
            Self::NeverPresented => write!(
                f,
                "the swapchain reconfigured {MAX_CONSECUTIVE_RECONFIGURES} times \
                 in a row without presenting a frame"
            ),
            Self::Gpu(error) => write!(f, "gpu error: {error}"),
            Self::Game(error) => write!(f, "game error: {error}"),
        }
    }
}

impl<G: std::error::Error> std::error::Error for LoopError<G> {}

impl<G> From<ShellError> for LoopError<G> {
    fn from(error: ShellError) -> Self {
        Self::Shell(error)
    }
}

impl<G> From<ConfigureError> for LoopError<G> {
    fn from(error: ConfigureError) -> Self {
        Self::Configure(error)
    }
}

impl<G> From<GpuError> for LoopError<G> {
    fn from(error: GpuError) -> Self {
        Self::Gpu(error)
    }
}
