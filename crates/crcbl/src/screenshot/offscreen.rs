//! Opening an offscreen [`Scene`] setup: the device, the ring and its teardown.

use std::time::Duration;

use super::*;

mod readback;
mod surface;

use surface::OpenSurface;

pub use readback::PendingReadback;
pub(super) use readback::SCENE_CLEAR;
#[cfg(not(target_arch = "wasm32"))]
pub use readback::channel_order;

/// How many images the offscreen ring holds.
///
/// More than one so the path a windowed swapchain takes — acquire a *different*
/// image, present, come round again — is the path a screenshot takes too. It is
/// named rather than written into the descriptor because the barrier test in
/// `screenshot::tests` has to draw more frames than this to reach a re-used
/// image at all, and a lap count derived from a literal two files away is one
/// that silently stops meaning what it says.
pub(super) const RING_IMAGES: u32 = 2;

/// The closure `finish_open` calls to build the scene's renderer once the device
/// is ready.
///
/// Boxed rather than a generic parameter so [`PendingOffscreen`] is one concrete
/// type a browser harness can hold across frames — and so the private
/// [`SceneState`] it returns never surfaces in a public generic signature. The
/// `'b` is the closure's own capture lifetime: [`OffscreenSetup::request`]'s scene
/// closure is `'static`, while `OffscreenSetup::open_forward_with`'s — native
/// only, so not linkable from a `wasm32` build of these docs — may borrow
/// a caller's locals, and a native open drives it to completion before returning
/// so the borrow never outlives them.
pub(super) type BuildScene<'b> =
    Box<dyn FnOnce(&dyn Device, QueueHandle, Format) -> Result<SceneState, OffscreenError> + 'b>;

/// Where a [`PendingOffscreen`] has got to: opening the instance, then opening
/// the device on it.
///
/// Owns the builtin selection until the pending device is ready.
pub(super) fn builtin_scene_build(
    scene: Scene,
    path: Option<crate::hal::GeometryPath>,
) -> Result<BuildScene<'static>, OffscreenError> {
    if path.is_some()
        && matches!(
            scene,
            Scene::Sprite
                | Scene::Ui
                | Scene::UiPrimitives
                | Scene::UiTree
                | Scene::UiStyle
                | Scene::UiText
                | Scene::UiFocus
                | Scene::UiWidgets
                | Scene::UiTextInput
                | Scene::UiLayout
                | Scene::UiInspector
        )
    {
        return Err(OffscreenError::Unusable(
            "sprite and UI scenes do not use a forward geometry path",
        ));
    }
    Ok(Box::new(move |device, queue, format| {
        SceneState::open(scene, device, queue, format, path)
    }))
}

/// The two async steps of an open — [`crate::backend::request_open`] and
/// [`Instance::request_device`] — with the synchronous surface/adapter/format
/// work done at the transition between them.
pub(super) enum OpenPhase {
    /// Polling [`crate::backend::PendingInstance`] for the backend.
    Instance {
        pending: crate::backend::PendingInstance,
    },
    /// The instance is open and the surface, adapter and format are decided;
    /// polling [`PendingDevice`] for the device.
    Device(DeviceOpening),
    /// The setup has been handed over (or an open failed). A further poll is a
    /// caller bug.
    Finished,
}

/// What [`OffscreenSetup::start_device`] decided the moment the instance was
/// open, and the device request it started on that adapter.
///
/// A struct rather than [`OpenPhase::Device`]'s fields because two paths wait on
/// it: [`PendingOffscreen::poll`] goes on to build a ring and a scene, and
/// `OffscreenSetup::probe` reads the device and gives it back. Both take the
/// same surface, adapter pin and feature request from the one function.
pub(super) struct DeviceOpening {
    adapter: crate::hal::AdapterInfo,
    format: Format,
    /// Ahead of `surface`, so the request goes before the surface it was made
    /// for.
    pending: Box<dyn PendingDevice>,
    surface: OpenSurface,
}

/// An [`OffscreenSetup`] open in flight — the non-blocking half of
/// [`OffscreenSetup::request`].
///
/// Poll it once per frame with [`Self::poll`] until it hands over the setup. It
/// blocks nowhere and builds on `wasm32`, which is the whole reason it exists:
/// the browser's one thread cannot sit in `OffscreenSetup::open`'s busy loop,
/// so browser code drives this from `requestAnimationFrame` instead.
#[expect(
    missing_debug_implementations,
    reason = "holds the boxed scene builder closure, which is not Debug"
)]
pub struct PendingOffscreen<'b> {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) optional_features: Features,
    /// The scene builder, taken once the device is ready. `None` only after the
    /// setup has been handed over.
    pub(super) build: Option<BuildScene<'b>>,
    pub(super) phase: OpenPhase,
}

impl PendingOffscreen<'_> {
    /// Advances the open. `Ok(None)` means "not yet, poll again next frame".
    ///
    /// Drives the instance open, then the device open, then builds the ring and
    /// the scene — the synchronous middle steps run in the same poll that
    /// finishes the instance, so a caller sees only the two genuine waits.
    ///
    /// # Errors
    ///
    /// Anything `OffscreenSetup::open` can report, surfaced from whichever step
    /// reached it. Polling after the setup was handed over reports
    /// [`OffscreenError::Unusable`].
    pub fn poll(&mut self) -> Result<Option<OffscreenSetup>, OffscreenError> {
        loop {
            match core::mem::replace(&mut self.phase, OpenPhase::Finished) {
                OpenPhase::Instance { mut pending } => match pending.poll()? {
                    None => {
                        self.phase = OpenPhase::Instance { pending };
                        return Ok(None);
                    }
                    // Fall through to the device phase and poll it in this same
                    // call: the surface and adapter work between the two is
                    // synchronous, so parking here would waste a frame.
                    Some(instance) => {
                        self.phase = OpenPhase::Device(OffscreenSetup::start_device(
                            instance,
                            self.optional_features,
                        )?);
                    }
                },
                OpenPhase::Device(mut opening) => match opening.pending.poll()? {
                    DeviceRequestState::Pending => {
                        self.phase = OpenPhase::Device(opening);
                        return Ok(None);
                    }
                    DeviceRequestState::Ready(device) => {
                        let build = self
                            .build
                            .take()
                            .expect("the scene builder is present until the setup is handed over");
                        let setup = OffscreenSetup::finish_open(
                            build,
                            opening.surface,
                            opening.adapter,
                            opening.format,
                            (self.width, self.height),
                            device,
                        )?;
                        return Ok(Some(setup));
                    }
                },
                OpenPhase::Finished => {
                    return Err(OffscreenError::Unusable(
                        "the offscreen setup was already opened",
                    ));
                }
            }
        }
    }
}

/// Holds everything needed to render one frame offscreen: a GPU instance,
/// device, offscreen swapchain ring, and the chosen scene's renderer.
///
/// The caller drives one frame via [`Self::begin_readback`] (or the blocking
/// `draw_and_readback` over it on native), then tears down with [`Self::finish`].
#[expect(
    missing_debug_implementations,
    reason = "holds the private SceneState, which has no Debug implementation"
)]
pub struct OffscreenSetup {
    instance: Box<dyn Instance>,
    device: Box<dyn Device>,
    surface: SurfaceHandle,
    swapchain: SwapchainHandle,
    queue: QueueHandle,
    format: Format,
    /// The adapter the device was created on, kept so [`Self::adapter`] can
    /// answer after the enumeration it came from has been dropped.
    adapter: crate::hal::AdapterInfo,
    /// The renderer for the [`Scene`] this setup was opened with, and whatever
    /// that scene draws.
    scene: SceneState,
    pool: TransientPool,
}

/// Reasons an offscreen render might fail before a pixel is written.
#[derive(Debug, crcbl_error::Error)]
pub enum OffscreenError {
    /// No GPU backend could be opened.
    #[error("GPU backend: {0}")]
    Backend(#[from] crate::backend::GpuError),

    /// No adapter, no queue, no format, or a surface-cap query failed.
    #[error("device not usable: {0}")]
    Unusable(&'static str),

    /// [`ADAPTER_ENV_VAR`](crate::adapter::ADAPTER_ENV_VAR) named a device class
    /// this backend's enumeration does not have exactly one of, or a word that
    /// is not a class at all.
    ///
    /// Never a fallback: a frame drawn on an adapter nobody asked for is a green
    /// run that is evidence about the wrong device.
    #[error("{0}")]
    AdapterPin(#[from] crate::adapter::PinMiss),

    /// A HAL call failed.
    #[error("HAL: {0}")]
    Hal(#[from] crate::hal::HalError),

    /// A surface operation failed.
    #[error("surface: {0}")]
    Surface(#[from] crate::hal::SurfaceError),

    /// A graph compile or execute failed.
    #[error("graph: {0}")]
    Graph(#[from] GraphError),

    /// The swapchain went out of date before the first frame completed.
    #[error("offscreen swapchain is out of date")]
    OutOfDate,

    /// The requested frame is larger than [`MAX_DIMENSION`] on an edge, or its
    /// byte count does not fit this machine's address space.
    #[error("{width}x{height} is larger than the {MAX_DIMENSION}x{MAX_DIMENSION} offscreen limit")]
    TooLarge {
        /// Requested width, in pixels.
        width: u32,
        /// Requested height, in pixels.
        height: u32,
    },

    /// A failure the device reported out of band, drained by [`OffscreenSetup::finish`].
    ///
    /// The Vulkan validation layer arrives here: a specification violation the
    /// driver accepted returns success from the call that committed it —
    /// `vkCmdDraw` has no return value — and the message lands on the debug
    /// messenger afterwards, so a caller watching return values sees a healthy
    /// device and a frame that is not legal. [`crate::engine`]'s frame loop
    /// already drains [`Device::take_error`] every frame; a screenshot never
    /// runs that loop, which left the offscreen path the one place a frame could
    /// be illegal and still be saved, compared against a golden, and reported as
    /// a pass.
    #[error("the device reported out of band: {0}")]
    DeviceReported(String),

    /// The readback did not land within [`READBACK_DEADLINE`].
    ///
    /// A `Result` rather than a panic because the CLI's contract is exit 1 with
    /// a `--json`-shaped message, and a `panic!` here aborted with exit 101
    /// past `report::emit` entirely.
    #[error("readback did not complete within {0:?}")]
    ReadbackTimeout(Duration),

    /// A body of water a scene set could not be meshed.
    #[error("water: {0}")]
    Water(#[from] crate::render::BodyError),

    /// A field of grass a scene set could not be made resident.
    #[error("grass: {0}")]
    Grass(#[from] crcbl_render::grass::SetError),

    /// A wind layer a scene set could not be uploaded.
    #[error("wind: {0}")]
    Wind(#[from] crcbl_render::grass::WindLayerError),
}

impl OffscreenSetup {
    /// What [`Self::request`] asks the device for, optionally.
    ///
    /// [`Features::MESH_SHADER`] is in here because the GPU-driven rendering
    /// plan (`docs/rendering.md`) makes the mesh path the **primary** geometry
    /// path and a device is only on it if something asked: the flag is not part
    /// of [`Features::GPU_DRIVEN`] — that bundle is the data-layout axis, and
    /// folding a second selector into it would make it a tier again — so it has
    /// to be named beside it. Every scene here draws identically on either
    /// path, which `tests/render_e2e.rs` checks by drawing each supported tail
    /// through [`Self::request_on_path`].
    ///
    /// Optional, never required: a device without any of these opens and draws
    /// the same picture through a lesser tail.
    pub const OPTIONAL_FEATURES: Features = Features::GPU_DRIVEN
        .union(Features::MESH_SHADER)
        // **Not implied by `MESH_SHADER`**, and asked for separately because
        // `ForwardRenderer` builds the amplification stage only where the
        // device has one — and without it `mesh_cluster.slang`'s un-amplified
        // `meshMain` emits every cluster of every level, which
        // [`Scene::Dunes`]' hierarchy cannot survive. A mesh adapter that has it
        // and a setup that did not ask is the same defect this list already
        // records for `MESH_SHADER`: the frame comes out of a lesser path and
        // nothing says so.
        .union(Features::TASK_SHADER)
        // What `ForwardRenderer::anisotropy_for` reads: without it the page is
        // sampled isotropically on hardware that could do better, and the frame
        // says nothing about the omission.
        .union(Features::SAMPLER_ANISOTROPY)
        // What lets `ForwardRenderer`'s indirect tails draw a range of buckets
        // per call instead of a bind and a call per bucket. Not in
        // `GPU_DRIVEN` for `MESH_SHADER`'s reason, and only Vulkan has it.
        .union(Features::DRAW_INDEX)
        .union(Features::DEBUG_MARKERS);

    /// Opens the auto-selected GPU backend, creates an offscreen surface,
    /// adapter, device, swapchain, and `scene`'s renderer for a frame of
    /// `(width, height)` pixels.
    ///
    /// [`Scene::default`] is [`Scene::Cube`], the frame this module drew before
    /// there was anything to choose between.
    ///
    /// Which backend is [`crate::backend`]'s decision and which adapter inside
    /// it is [`crate::adapter`]'s; [`Self::backend`] and [`Self::adapter`]
    /// report what both of them answered.
    ///
    /// Returns `Err` if the frame is not between `1x1` and
    /// [`MAX_DIMENSION`]`x`[`MAX_DIMENSION`], if no GPU is available (lavapipe,
    /// swiftshader, or a real card), if
    /// [`ADAPTER_ENV_VAR`](crate::adapter::ADAPTER_ENV_VAR) names no adapter
    /// this backend enumerated, if the device is unusable, or if any HAL call
    /// fails.
    ///
    /// **Blocks**, so `wasm32` has no `open`: browser code drives
    /// [`Self::request`] → [`PendingOffscreen::poll`] across its frame loop
    /// instead. Same rule, same reason as [`Instance::create_device`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(width: u32, height: u32, scene: Scene) -> Result<Self, OffscreenError> {
        Self::open_with(width, height, scene, Self::OPTIONAL_FEATURES)
    }

    /// Starts opening an [`OffscreenSetup`] for `scene`, without blocking.
    ///
    /// The non-blocking half of `Self::open`, and the entry a browser drives:
    /// poll the returned [`PendingOffscreen`] once per `requestAnimationFrame`
    /// frame until it hands over the setup. The instance and device are opened on
    /// [`crate::backend::request_open`] and [`Instance::request_device`], neither
    /// of which blocks, so this whole path builds and runs on `wasm32`.
    ///
    /// The size checks the blocking `open` makes are made here, before a backend
    /// is touched: an absurd `--size` costs a comparison rather than a device.
    ///
    /// # Errors
    ///
    /// The same as `Self::open`, except that everything that depends on a
    /// backend answering is deferred to [`PendingOffscreen::poll`].
    pub fn request(
        width: u32,
        height: u32,
        scene: Scene,
    ) -> Result<PendingOffscreen<'static>, OffscreenError> {
        Self::request_with(width, height, scene, Self::OPTIONAL_FEATURES)
    }

    /// [`Self::request`] asking the device for `optional_features` instead of
    /// [`Self::OPTIONAL_FEATURES`] — the non-blocking half of `Self::open_with`.
    ///
    /// # Errors
    ///
    /// The same as [`Self::request`].
    pub fn request_with(
        width: u32,
        height: u32,
        scene: Scene,
        optional_features: Features,
    ) -> Result<PendingOffscreen<'static>, OffscreenError> {
        Self::request_built(
            width,
            height,
            optional_features,
            builtin_scene_build(scene, None)?,
        )
    }

    /// Starts opening a builtin forward scene on exactly `path`.
    ///
    /// Requests [`Self::OPTIONAL_FEATURES`] and selects the renderer tail
    /// independently of the device's preference. The selection stays owned by
    /// the pending build until its device is ready.
    ///
    /// # Errors
    ///
    /// Sprite and UI scenes are rejected before opening a backend. An
    /// unsupported tail is rejected when the device is ready, with the same
    /// resource cleanup as any failed scene build. Other errors match
    /// [`Self::request`].
    pub fn request_on_path(
        width: u32,
        height: u32,
        scene: Scene,
        path: crate::hal::GeometryPath,
    ) -> Result<PendingOffscreen<'static>, OffscreenError> {
        Self::request_built(
            width,
            height,
            Self::OPTIONAL_FEATURES,
            builtin_scene_build(scene, Some(path))?,
        )
    }

    /// Blocking counterpart of [`Self::request_on_path`].
    ///
    /// # Errors
    ///
    /// The same as [`Self::request_on_path`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_on_path(
        width: u32,
        height: u32,
        scene: Scene,
        path: crate::hal::GeometryPath,
    ) -> Result<Self, OffscreenError> {
        Self::block_open(Self::request_on_path(width, height, scene, path)?)
    }

    /// [`Self::open_on_path`] asking the device for `optional_features` instead
    /// of [`Self::OPTIONAL_FEATURES`]: an exact tail on a device granted a
    /// chosen feature set, which is how one tail is drawn with and without a
    /// feature that changes how it records — `tests/render_e2e.rs` draws each
    /// indirect tail with and without [`Features::DRAW_INDEX`].
    ///
    /// # Errors
    ///
    /// The same as [`Self::open_on_path`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_on_path_with(
        width: u32,
        height: u32,
        scene: Scene,
        path: crate::hal::GeometryPath,
        optional_features: Features,
    ) -> Result<Self, OffscreenError> {
        Self::block_open(Self::request_built(
            width,
            height,
            optional_features,
            builtin_scene_build(scene, Some(path))?,
        )?)
    }

    /// [`Self::open`] asking the device for `optional_features` instead of
    /// [`Self::OPTIONAL_FEATURES`].
    ///
    /// These are device feature requests, which a backend may leave
    /// unnegotiated. They do not guarantee a particular geometry tail; use
    /// [`Self::open_on_path`] for an exact builtin forward selection.
    ///
    /// # Errors
    ///
    /// The same as [`Self::open`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_with(
        width: u32,
        height: u32,
        scene: Scene,
        optional_features: Features,
    ) -> Result<Self, OffscreenError> {
        Self::block_open(Self::request_with(width, height, scene, optional_features)?)
    }

    /// [`Self::open`] drawing a [`ForwardScene`] the **caller** built, rather
    /// than one of the [`Scene`] variants this module owns.
    ///
    /// `build` is handed the device, the graphics queue and the surface format
    /// the ring was created with — everything
    /// [`ForwardRenderer::with_scene`](crate::render::ForwardRenderer::with_scene)
    /// needs — and hands back the renderer it filled, the camera and the sun.
    /// The frame it draws is [`Self::draw_and_readback`]'s, unchanged: same
    /// passes, same barriers, same tightly packed bytes in [`Self::format`]'s
    /// channel order.
    ///
    /// The device asks for [`Self::OPTIONAL_FEATURES`]; `build` owns the
    /// renderer selection. [`Self::geometry_path`] reports the actual tail.
    /// [`Self::open_forward_with`] allows a different optional feature request.
    ///
    /// A `build` that fails hands its error back and **nothing is left behind**:
    /// the swapchain, the surface and the device are released before this
    /// returns, exactly as a failing [`Scene`] arm's are.
    ///
    /// # Errors
    ///
    /// The same as [`Self::open`], plus whatever `build` returns.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_forward<F>(width: u32, height: u32, build: F) -> Result<Self, OffscreenError>
    where
        F: FnOnce(&dyn Device, QueueHandle, Format) -> Result<ForwardScene, OffscreenError>,
    {
        Self::open_forward_with(width, height, Self::OPTIONAL_FEATURES, build)
    }

    /// [`Self::open_forward`] asking the device for `optional_features` instead
    /// of [`Self::OPTIONAL_FEATURES`].
    ///
    /// Like [`Self::open_with`], this changes the device request, which does
    /// not guarantee different capabilities or a different geometry tail.
    /// Callers requiring an exact tail can use
    /// [`ForwardRenderer::with_scene_on_path`] inside `build`.
    ///
    /// # Errors
    ///
    /// The same as [`Self::open_forward`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_forward_with<F>(
        width: u32,
        height: u32,
        optional_features: Features,
        build: F,
    ) -> Result<Self, OffscreenError>
    where
        F: FnOnce(&dyn Device, QueueHandle, Format) -> Result<ForwardScene, OffscreenError>,
    {
        let pending = Self::request_built(
            width,
            height,
            optional_features,
            Box::new(move |device, queue, format| {
                build(device, queue, format).map(SceneState::from)
            }),
        )?;
        Self::block_open(pending)
    }

    /// [`Self::request`] on an instance that has already been opened.
    ///
    /// The split exists so the barrier test in `screenshot::tests` can drive the
    /// whole of [`Self::draw_and_readback`] against `crcbl_hal::null`, whose
    /// recorder is the only thing in the tree that can be *asked* what command
    /// stream this module produced. The size checks stay in [`Self::request`]:
    /// they are about the caller's `--size`, and refusing before a backend is
    /// opened is the property their test asserts. Its only callers are those
    /// tests — it drives its poll core to completion with [`Self::block_open`] —
    /// so it is `#[cfg(test)]`, which is also always native.
    #[cfg(test)]
    pub(super) fn open_on(
        instance: Box<dyn Instance>,
        width: u32,
        height: u32,
        scene: Scene,
        optional_features: Features,
    ) -> Result<Self, OffscreenError> {
        // The instance is already open, so this pending starts in its device
        // phase — `start_device` records the surface and adapter and starts the
        // device request the poll then drives.
        let pending = PendingOffscreen {
            width,
            height,
            optional_features,
            build: Some(builtin_scene_build(scene, None)?),
            phase: OpenPhase::Device(Self::start_device(instance, optional_features)?),
        };
        Self::block_open(pending)
    }

    /// The shared non-blocking constructor: size checks, then start the instance
    /// open and wrap it with `build` for [`PendingOffscreen::poll`] to finish.
    ///
    /// One body for every entry point, because a second copy is where the size
    /// refusals, the adapter pin, the ring depth or the teardown-on-refusal would
    /// come to differ between the engine's own scenes and an application's.
    fn request_built<'b>(
        width: u32,
        height: u32,
        optional_features: Features,
        build: BuildScene<'b>,
    ) -> Result<PendingOffscreen<'b>, OffscreenError> {
        // Checked before the backend is opened, so an absurd `--size` costs a
        // comparison rather than a device.
        if width == 0 || height == 0 {
            return Err(OffscreenError::Unusable("a frame must be at least 1x1"));
        }
        if width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(OffscreenError::TooLarge { width, height });
        }

        Ok(PendingOffscreen {
            width,
            height,
            optional_features,
            build: Some(build),
            phase: OpenPhase::Instance {
                pending: crate::backend::request_open()?,
            },
        })
    }

    /// The surface, adapter and format decided the moment an instance is open,
    /// then the device request the caller polls until it is ready.
    ///
    /// Everything here answers *now* — a foreign surface, a missing adapter, an
    /// unusable format all fail from this call. Only the device itself waits on a
    /// driver, and that is what [`PendingOffscreen::poll`] (and
    /// `Self::probe`) drives from the returned [`DeviceOpening`].
    pub(super) fn start_device(
        instance: Box<dyn Instance>,
        optional_features: Features,
    ) -> Result<DeviceOpening, OffscreenError> {
        let target = SurfaceTarget::Offscreen;
        // SAFETY: `Offscreen` names no platform object, so nothing can dangle.
        let surface = unsafe {
            instance
                .create_surface(&target)
                .map_err(OffscreenError::Hal)?
        };
        // Every return from here on destroys it, by dropping it.
        let owned = OpenSurface::new(instance, surface);
        let instance = owned.instance();

        let adapters = instance.adapters();
        // Not `.first()`: the first enumerated adapter is not a device that
        // works on every machine, and a frame drawn on one nobody named is not
        // evidence. See [`crate::adapter`] for the measurement that moved this.
        // A screenshot is a game's frame, so it ranks as the engine does.
        let choice = crate::adapter::choose(
            &adapters,
            crate::adapter::pin().as_deref(),
            None,
            crate::adapter::PowerPreference::HighPerformance,
            None,
        )?;
        // Probed in that order, stopping at the first the driver opens:
        // listing adapters opened none of them, and a listed one may refuse.
        let mut refusal = None;
        let opens = choice.candidates().iter().copied().find(|adapter| {
            instance
                .adapter_caps(adapter.id)
                .map_err(|error| refusal = Some(error))
                .is_ok()
        });
        let adapter = match (opens, refusal) {
            (Some(adapter), _) => adapter,
            (None, Some(error)) => return Err(OffscreenError::Hal(error)),
            (None, None) => return Err(OffscreenError::Unusable("no adapter")),
        };

        let caps = instance
            .surface_caps(surface, adapter.id)
            .map_err(OffscreenError::Hal)?;

        let format = caps
            .preferred_format()
            .ok_or(OffscreenError::Unusable("no surface format"))?;

        let pending = instance
            .request_device(&DeviceDesc {
                label: Some("crcbl screenshot"),
                adapter: adapter.id,
                required_features: Features::empty(),
                optional_features,
                compatible_surface: Some(surface),
            })
            .map_err(OffscreenError::Hal)?;

        Ok(DeviceOpening {
            // Cloned out of `adapters`, which is dropped at the end of this call;
            // `Self::adapter` answers from it after the enumeration is gone.
            adapter: adapter.clone(),
            format,
            pending,
            surface: owned,
        })
    }

    /// The ring and the scene, once the device is ready — the tail of an open.
    ///
    /// A `build` that fails hands its error back and **nothing is left behind**:
    /// the swapchain and the surface go back before this returns, exactly as
    /// `Scene::Dunes`' "no amplification stage" refusal must — it once destroyed
    /// its own renderer and left the swapchain and the surface behind.
    fn finish_open(
        build: BuildScene<'_>,
        surface: OpenSurface,
        adapter: crate::hal::AdapterInfo,
        format: Format,
        extent: (u32, u32),
        device: Box<dyn Device>,
    ) -> Result<Self, OffscreenError> {
        let queue = device
            .queue(QueueKind::Graphics)
            .ok_or(OffscreenError::Unusable("no graphics queue"))?;

        let swapchain = device
            .create_swapchain(&SwapchainDesc {
                label: Some("screenshot ring"),
                surface: surface.surface(),
                format,
                extent,
                image_count: RING_IMAGES,
                present_mode: PresentMode::Fifo,
                composite_alpha: crate::hal::CompositeAlpha::Opaque,
            })
            .map_err(OffscreenError::Surface)?;

        let scene = match build(device.as_ref(), queue, format) {
            Ok(scene) => scene,
            Err(error) => {
                device.destroy_swapchain(swapchain);
                return Err(error);
            }
        };

        let (instance, surface) = surface.hand_over();
        Ok(Self {
            instance,
            device,
            surface,
            swapchain,
            queue,
            format,
            adapter,
            scene,
            pool: TransientPool::new(),
        })
    }

    /// Drives a [`PendingOffscreen`] to completion with a tight busy-poll.
    ///
    /// The native backends make progress synchronously, so each poll either
    /// finishes the open or is one that will next time — [`std::thread::yield_now`]
    /// rather than a sleep, and never a hot spin that would starve a truly
    /// asynchronous backend on a single-core runner. Absent on `wasm32`, where a
    /// busy loop on the one thread would hang the page; browser code polls the
    /// [`PendingOffscreen`] from its frame loop instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn block_open(mut pending: PendingOffscreen<'_>) -> Result<Self, OffscreenError> {
        loop {
            if let Some(setup) = pending.poll()? {
                return Ok(setup);
            }
            std::thread::yield_now();
        }
    }

    /// Opens the device `Self::open` would draw on and reports what it is,
    /// without building a ring or a scene.
    ///
    /// For a caller that has to know what the device can do before it chooses
    /// how to open a setup — `tests/render_e2e.rs` asks which geometry tails
    /// exist before it opens a scene on each — and that used to build a whole
    /// scene and throw it away to find out. The backend, the adapter pin, the
    /// surface the device is made compatible with and the request for
    /// [`Self::OPTIONAL_FEATURES`] all come from the `start_device` every open
    /// goes through, so the answer is what [`Self::backend`], [`Self::adapter`]
    /// and [`Self::caps`] would have said of a setup opened instead.
    ///
    /// The device is given back before this returns, and asked on the way out
    /// what [`Self::finish`] asks a setup's: a capability read off a device that
    /// was lost, or that the validation layer complained about, is not one to
    /// choose a path by.
    ///
    /// **Blocks**, like `Self::open`, so `wasm32` has no `probe`.
    ///
    /// # Errors
    ///
    /// What `Self::open` reports before a scene exists: no backend, an adapter
    /// pin that missed, an unusable surface or a refused device. Then, from the
    /// teardown, what [`Self::finish`] reports.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn probe() -> Result<DeviceProbe, OffscreenError> {
        let mut pending = crate::backend::request_open()?;
        let instance = loop {
            if let Some(instance) = pending.poll()? {
                break instance;
            }
            std::thread::yield_now();
        };
        Self::probe_on(instance)
    }

    /// [`Self::probe`] on an instance that has already been opened — split, as
    /// the test-only `Self::open_on` is, so the tests in `screenshot::tests` can
    /// hold it to `crcbl_hal::null`'s recorder: nothing left alive, and the same
    /// caps an opened setup reports.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn probe_on(instance: Box<dyn Instance>) -> Result<DeviceProbe, OffscreenError> {
        let DeviceOpening {
            surface,
            adapter,
            format: _,
            mut pending,
        } = Self::start_device(instance, Self::OPTIONAL_FEATURES)?;
        let device = loop {
            match pending.poll()? {
                DeviceRequestState::Pending => std::thread::yield_now(),
                DeviceRequestState::Ready(device) => break device,
            }
        };
        drop(pending);
        let (instance, surface) = surface.hand_over();
        let probe = DeviceProbe {
            backend: device.backend(),
            adapter,
            caps: device.caps(),
        };
        // `Self::finish`'s order, less the frame's objects this never made.
        let idle = device.wait_idle();
        instance.destroy_surface(surface);
        let reported = device.take_error();
        drop(device);
        drop(instance);
        teardown_verdict(idle, reported)?;
        Ok(probe)
    }

    /// The surface format the readback bytes are in.
    ///
    /// The swapchain's preferred format is `Bgra8UnormSrgb` on most surfaces,
    /// and [`Self::begin_readback`] copies the swapchain image *raw*. A
    /// caller turning those bytes into an image therefore has to know whether
    /// to swizzle red and blue, and this is how it knows. Feeding them to an
    /// RGBA constructor unconditionally produces a channel-swapped PNG on
    /// every ordinary desktop surface.
    #[must_use]
    pub const fn format(&self) -> Format {
        self.format
    }

    /// Which backend [`crate::backend`] selected for this frame.
    ///
    /// The frame itself cannot say: every backend renders the same scene
    /// through the same [`ForwardRenderer`], so a caller comparing pixels has
    /// no way to tell which one produced them. A test that pinned
    /// [`BACKEND_ENV_VAR`](crate::backend::BACKEND_ENV_VAR) and never checked
    /// would therefore pass identically on the backend it asked for and on the
    /// one it fell back to — "not supported here" arriving as a green run.
    #[must_use]
    pub fn backend(&self) -> crate::hal::BackendKind {
        self.device.backend()
    }

    /// Which adapter of that backend's enumeration the device was created on.
    ///
    /// The third of the same family as [`Self::backend`] and [`Self::caps`],
    /// and the one whose absence cost a CI run: this module took
    /// `adapters().first()` and said nothing, so a frame that died with
    /// `DXGI_ERROR_DEVICE_REMOVED` named neither the adapter it had opened nor
    /// the one it should have. A harness that pins
    /// [`ADAPTER_ENV_VAR`](crate::adapter::ADAPTER_ENV_VAR) reads this back to
    /// check the pin landed — a variable that never reached the process and a
    /// pin that was honoured look identical from outside.
    #[must_use]
    pub const fn adapter(&self) -> &crate::hal::AdapterInfo {
        &self.adapter
    }

    /// What [`Self::adapter`] can do, which may be more than [`Self::caps`]:
    /// a device reports what it was opened with.
    ///
    /// # Errors
    ///
    /// What [`Instance::adapter_caps`] reports, which for an adapter a device
    /// is already open on is nothing a backend in this workspace answers.
    pub fn adapter_caps(&self) -> Result<crate::hal::DeviceCaps, crate::hal::HalError> {
        self.instance.adapter_caps(self.adapter.id)
    }

    /// What the opened device reported it can do.
    ///
    /// These are capabilities, not a claim about the selected renderer path.
    /// Use [`Self::geometry_path`] to inspect the forward renderer's choice.
    #[must_use]
    pub fn caps(&self) -> crate::hal::DeviceCaps {
        self.device.caps()
    }

    /// The device's recommended geometry path, which may be below its
    /// capability ceiling when the higher path requires emulation.
    #[must_use]
    pub fn preferred_geometry_path(&self) -> crate::hal::GeometryPath {
        self.device.preferred_geometry_path()
    }

    /// The path the forward renderer actually built, or `None` for sprite/UI
    /// scenes, which do not use the geometry-path selector.
    #[must_use]
    pub fn geometry_path(&self) -> Option<crate::hal::GeometryPath> {
        match &self.scene {
            SceneState::Forward { renderer, .. } => Some(renderer.geometry_path()),
            SceneState::Sprite { .. } | SceneState::Ui { .. } => None,
        }
    }

    /// What the last `draw_and_readback` (or [`begin_readback`](Self::begin_readback)) recorded,
    /// and what the GPU has told it since.
    ///
    /// The same [`FrameCounters`] a game puts on its debug panel, which is what
    /// makes it worth asserting here: a headless run is the only place a
    /// cross-backend test can watch the culling counters come back off the GPU,
    /// and `crcbl_render::cull_stats`' ring means they arrive several frames
    /// after the frame they describe — see
    /// [`FrameCounters::cull_frame`](crate::render::FrameCounters::cull_frame),
    /// which says which frame that was.
    #[must_use]
    pub fn counters(&self) -> FrameCounters {
        self.scene.counters()
    }

    /// Which tonemap operator this scene's forward renderer runs, for the frames
    /// drawn after this call.
    ///
    /// **What it exists for is a fixture that predicts a code value.** A frame
    /// leaves this module as eight-bit sRGB, so a test comparing it against a
    /// host model of the shading — `crcbl_shaders::probe::irradiance_at`, a
    /// sky-view LUT, the linear drop an occlusion pass takes off a crease — is
    /// modelling the whole path down to the encode. The operator is part of that
    /// path, and
    /// [`TonemapCurve::Clamp`](crate::shaders::tonemap::TonemapCurve::Clamp) is
    /// the one those models assume: it is the identity on `0..=1`, so the frame
    /// stays scene-referred and a decode of it is the radiance the shading
    /// computed. The default is the fit, which is what every golden here is
    /// blessed under.
    ///
    /// Returns whether it reached a renderer: the sprite and UI scenes run no
    /// tonemap pass at all, so there is nothing for a curve to select there and
    /// a caller asking is asking about a frame this cannot change. It is
    /// `#[must_use]` for that reason — a silent no-op is exactly the shape of a
    /// pin that never arrived.
    #[must_use]
    pub fn set_tonemap_curve(&mut self, curve: crate::shaders::tonemap::TonemapCurve) -> bool {
        match &mut self.scene {
            SceneState::Forward { renderer, .. } => {
                renderer.set_tonemap_curve(curve);
                true
            }
            SceneState::Sprite { .. } | SceneState::Ui { .. } => false,
        }
    }

    /// Replaces the bodies of water this scene's forward renderer draws, for the
    /// frames drawn after this call — [`ForwardRenderer::set_water`].
    ///
    /// **What it exists for is the off-switch.** A body removed from a scene
    /// that has already drawn it has to leave the frame the scene would have
    /// drawn without it, and the only way to ask that of a scene built by this
    /// module is to change it between frames.
    ///
    /// Returns whether it reached a renderer, on [`Self::set_tonemap_curve`]'s
    /// terms: the sprite and UI scenes draw no water.
    ///
    /// # Errors
    ///
    /// [`crate::render::BodyError`] if a body cannot be meshed, in which case
    /// the bodies set before this call go on drawing.
    pub fn set_water(
        &mut self,
        bodies: &[crate::render::WaterBody],
    ) -> Result<bool, crate::render::BodyError> {
        match &mut self.scene {
            SceneState::Forward { renderer, .. } => renderer.set_water(bodies).map(|()| true),
            SceneState::Sprite { .. } | SceneState::Ui { .. } => Ok(false),
        }
    }

    /// Replaces the atmosphere this scene's forward renderer draws under, for
    /// the frames drawn after this call — [`ForwardRenderer::set_atmosphere`].
    ///
    /// **What it exists for is the off-switch**, on [`Self::set_water`]'s
    /// terms: an atmosphere removed from a scene that has already drawn under
    /// it has to leave the frame the scene would have drawn without it — the
    /// aerial LUT its ring slots still hold included — and the only way to
    /// ask that of a scene built by this module is to change it between
    /// frames.
    ///
    /// Returns whether it reached a renderer, on [`Self::set_tonemap_curve`]'s
    /// terms: the sprite and UI scenes draw no sky.
    #[must_use]
    pub fn set_atmosphere(&mut self, atmosphere: Option<crate::render::Atmosphere>) -> bool {
        match &mut self.scene {
            SceneState::Forward { renderer, .. } => {
                renderer.set_atmosphere(atmosphere);
                true
            }
            SceneState::Sprite { .. } | SceneState::Ui { .. } => false,
        }
    }

    /// Replaces the field of grass this scene's forward renderer draws, for the
    /// frames drawn after this call — [`ForwardRenderer::set_grass`].
    ///
    /// **What it exists for is the off-switch**, on [`Self::set_water`]'s terms:
    /// a field removed from a scene that has already drawn it has to leave the
    /// frame the scene would have drawn without it, and the only way to ask that
    /// of a scene built by this module is to change it between frames.
    ///
    /// Returns whether it reached a renderer, on [`Self::set_tonemap_curve`]'s
    /// terms: the sprite and UI scenes draw no grass.
    ///
    /// # Errors
    ///
    /// [`crcbl_render::grass::SetError`] if the field cannot be made resident,
    /// in which case the field set before this call goes on drawing.
    pub fn set_grass(
        &mut self,
        field: Option<&crcbl_render::grass::GrassField>,
    ) -> Result<bool, crcbl_render::grass::SetError> {
        match &mut self.scene {
            SceneState::Forward { renderer, .. } => renderer
                .set_grass(self.device.as_ref(), self.queue, field)
                .map(|()| true),
            SceneState::Sprite { .. } | SceneState::Ui { .. } => Ok(false),
        }
    }

    /// Replaces `kind`'s material page in this scene's forward renderer with
    /// `page`'s layers of that kind, for the frames drawn after this call —
    /// [`ForwardRenderer::replace_page`].
    ///
    /// **What it exists for is texture hot reload's frame**: a page swapped
    /// between two frames has to show in the next one whole, and the only way
    /// to ask that of a scene built by this module is to change it between
    /// frames.
    ///
    /// Returns whether it reached a renderer, on [`Self::set_tonemap_curve`]'s
    /// terms: the sprite and UI scenes have no material pages.
    ///
    /// # Errors
    ///
    /// [`crate::hal::HalError`] from the replacement, in which case the page in
    /// force goes on drawing.
    pub fn replace_page(
        &mut self,
        kind: crate::render::PageKind,
        page: &crate::render::PageDesc<'_>,
    ) -> Result<bool, crate::hal::HalError> {
        match &mut self.scene {
            SceneState::Forward { renderer, .. } => renderer
                .replace_page(self.device.as_ref(), self.queue, kind, page)
                .map(|()| true),
            SceneState::Sprite { .. } | SceneState::Ui { .. } => Ok(false),
        }
    }

    /// The two buffers this scene's grass generation pass writes, or [`None`]
    /// where it has no field or draws through no forward renderer.
    ///
    /// What `tests/render_e2e/grass.rs` copies back to hold the placement
    /// against `crcbl_render::grass::placement` — see
    /// [`ForwardRenderer::grass_buffers`].
    #[must_use]
    pub fn grass_buffers(&self) -> Option<crcbl_render::grass::GrassBuffers> {
        match &self.scene {
            SceneState::Forward { renderer, .. } => renderer.grass_buffers(),
            SceneState::Sprite { .. } | SceneState::Ui { .. } => None,
        }
    }
}

/// What a device given back said on its way out: whether it reached idle, then
/// anything it reported out of band — the verdict [`OffscreenSetup::finish`]
/// and `OffscreenSetup::probe` both return.
fn teardown_verdict(
    idle: Result<(), crate::hal::HalError>,
    reported: Option<String>,
) -> Result<(), OffscreenError> {
    // A device lost outranks it: it explains every other symptom, including
    // any message the layer produced on the way down.
    idle.map_err(OffscreenError::Hal)?;
    match reported {
        Some(message) => Err(OffscreenError::DeviceReported(message)),
        None => Ok(()),
    }
}

/// What `OffscreenSetup::probe` found: the device an [`OffscreenSetup`] would
/// have drawn on, read without building one.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceProbe {
    /// What [`OffscreenSetup::backend`] would have answered.
    pub backend: crate::hal::BackendKind,
    /// What [`OffscreenSetup::adapter`] would have answered.
    pub adapter: crate::hal::AdapterInfo,
    /// What [`OffscreenSetup::caps`] would have answered.
    pub caps: crate::hal::DeviceCaps,
}
