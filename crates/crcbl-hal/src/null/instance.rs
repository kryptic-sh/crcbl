//! Null instance and pending-device types.

use super::*;

use core::sync::atomic::{
    AtomicU64,
    Ordering,
};

/// Source of owner ids for instances and devices.
///
/// A [`Handle`] has no room for an owner (32-bit index + 32-bit generation are
/// fully spoken for), so ownership lives in the object side table instead. This
/// is the mechanism `crate::device`'s rule 3 obliges every backend to provide;
/// a real backend would key it off its `VkInstance`/`VkDevice` pointer instead
/// of a counter.
static NEXT_OWNER_ID: AtomicU64 = AtomicU64::new(1);

fn next_owner_id() -> u64 {
    NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed)
}

fn supports_geometry_path(features: Features, path: crate::GeometryPath) -> bool {
    match path {
        crate::GeometryPath::MeshShader => features.contains(Features::MESH_SHADER),
        crate::GeometryPath::IndirectCount => features.contains(Features::DRAW_INDIRECT_COUNT),
        crate::GeometryPath::IndirectPerBatch => true,
    }
}

/// A no-op, recording [`Instance`].
///
/// Share its [`Recorder`] with [`NullInstance::with_recorder`] to inspect the
/// stream after running a frame entirely through `dyn` traits.
#[derive(Clone, Debug)]
pub struct NullInstance {
    recorder: Recorder,
    caps: DeviceCaps,
    name: String,
    /// Owner id stamped into every surface this instance creates. Cloning a
    /// `NullInstance` keeps the id, because a clone *is* the same instance;
    /// a separately constructed one gets a fresh id and its surfaces are
    /// therefore foreign to this one's devices.
    id: u64,
    /// How many adapters [`Instance::adapters`] reports. See
    /// [`NullInstance::with_adapters`].
    adapter_count: u32,
    geometry_preference: Option<crate::GeometryPath>,
}

impl NullInstance {
    /// A null instance reporting one adapter with `caps`.
    #[must_use]
    pub fn new(caps: DeviceCaps) -> Self {
        Self {
            recorder: Recorder::new(),
            caps,
            name: "null adapter".to_string(),
            id: next_owner_id(),
            adapter_count: 1,
            geometry_preference: None,
        }
    }

    /// Prefers a supported geometry tail while retaining the capability ceiling.
    /// If a device request omits that tail's feature, uses its granted ceiling.
    ///
    /// # Panics
    /// Panics if this instance's capabilities cannot run `path`.
    #[must_use]
    pub fn with_geometry_preference(mut self, path: crate::GeometryPath) -> Self {
        assert!(supports_geometry_path(self.caps.features, path));
        self.geometry_preference = Some(path);
        self
    }

    /// A full desktop device: everything in [`Features::GPU_DRIVEN`] —
    /// bindless, buffer device address, `draw_indirect_count`, multi-draw,
    /// compute, timeline semaphores — plus push constants, timestamps, the
    /// other query kinds and a draw index.
    ///
    /// [`Features::DRAW_INDEX`] is outside the default request, like
    /// [`Features::POLYGON_MODE_LINE`]: a device opened with
    /// [`DeviceDesc::for_adapter`](crate::DeviceDesc::for_adapter) is not
    /// granted it, and a test that wants a renderer drawing a range of buckets
    /// per call asks for it by name.
    ///
    /// Not mesh shaders and not ray tracing: those are separate selector axes,
    /// and a preset that held every flag would leave
    /// [`GeometryPath::MeshShader`](crate::GeometryPath::MeshShader) as the only
    /// answer any test could get.
    #[must_use]
    pub fn gpu_driven() -> Self {
        Self::new(DeviceCaps {
            features: Features::GPU_DRIVEN
                | Features::INDIRECT_FIRST_INSTANCE
                | Features::TIMESTAMP_QUERY
                | Features::PIPELINE_STATISTICS_QUERY
                | Features::OCCLUSION_QUERY
                | Features::ASYNC_COMPUTE_QUEUE
                | Features::TRANSFER_QUEUE
                | Features::PUSH_CONSTANTS
                | Features::DEPTH_CLAMP
                | Features::DEPTH_BIAS_CLAMP
                | Features::POLYGON_MODE_LINE
                | Features::TEXTURE_COMPRESSION_BC
                | Features::SAMPLER_ANISOTROPY
                | Features::DEBUG_MARKERS
                | Features::DRAW_INDEX,
            limits: Limits::desktop(),
        })
    }

    /// The floor every backend clears, shaped like WebGPU: compute only.
    ///
    /// No descriptor indexing, no buffer device address, no
    /// `draw_indirect_count`, no multi-draw, no push constants, no timeline
    /// semaphores, and — the shape that matters most — an **implicit swapchain
    /// acquire**, so [`AcquiredFrame`] comes back with no semaphores at all.
    /// Every selector lands on its lowest value here. Renderer code that works
    /// against both presets works against `crcbl-vk` and `crcbl-webgpu`.
    #[must_use]
    pub fn portable() -> Self {
        let mut instance = Self::new(DeviceCaps {
            features: Features::COMPUTE | Features::TEXTURE_COMPRESSION_BC,
            limits: Limits::minimum(),
        });
        instance.name = "null adapter (portable)".to_string();
        instance
    }

    /// This instance's adapter, plus [`Features::PRESENT_FEEDBACK`].
    ///
    /// Neither preset advertises it and neither should: there is no display
    /// under this backend, so an adapter that claimed by default to observe
    /// presents would be telling every test that opened one something untrue.
    /// But the capability is the switch on the seam's two answers for
    /// [`Device::wait_until_presented`] — without it the wait must return `Ok`
    /// at once, with it the wait may lapse — so a caller's timed-out-wait path
    /// needs a device that claims it, and until this existed such a device had
    /// to be assembled from [`DeviceCaps`] by hand in each test that wanted
    /// one.
    ///
    /// Claiming it is only half of what makes a wait lapse: nothing here is
    /// slow, so the timeout itself comes from
    /// [`Recorder::report_present_wait_timeouts`]. And this is the *adapter's*
    /// capability, so a device still gets it only by asking, as it would from a
    /// real backend.
    #[must_use]
    pub fn with_present_feedback(mut self) -> Self {
        self.caps.features.insert(Features::PRESENT_FEEDBACK);
        self
    }

    /// Reports `count` adapters instead of one, all with this instance's caps,
    /// each named with its index once there is more than one to tell apart.
    ///
    /// The switch on the seam's **adapter selection** loop, which needs more
    /// than one adapter before it is a loop at all. `crcbl-app`'s
    /// `Presenter::start_device` walks the list asking each adapter for
    /// [`SurfaceCaps`] and takes the first that answers, because
    /// `crates/crcbl/tests/windowed_e2e.rs` found a discrete RADV GPU that
    /// enumerates first under Xvfb and cannot present to the window at all
    /// while the software rasteriser behind it can. With one adapter that walk
    /// has one outcome, so neither "the first refused and the second served"
    /// nor "every one refused" could be driven from any backend here.
    ///
    /// Reporting more than one is only half of it: nothing here makes an
    /// adapter *refuse*, so the refusal comes from
    /// [`Recorder::refuse_surface_on`]. The adapters are otherwise identical —
    /// same caps, same [`DeviceType::Cpu`] — because this backend has one set
    /// of capabilities and an adapter here claiming to be a discrete GPU would
    /// be telling every test that opened one something untrue.
    ///
    /// `count` may be `0`, which is a real state a real instance reaches — a
    /// machine with no GPU, a browser with no WebGPU — and the one the engine
    /// answers with "no adapter" before it walks anything.
    #[must_use]
    pub fn with_adapters(mut self, count: u32) -> Self {
        self.adapter_count = count;
        self
    }

    /// Uses `recorder` instead of this instance's own, so a caller can keep a
    /// handle on the stream after the instance is boxed as `dyn Instance`.
    #[must_use]
    pub fn with_recorder(mut self, recorder: Recorder) -> Self {
        self.recorder = recorder;
        self
    }

    /// A clone of this instance's recorder.
    #[must_use]
    pub fn recorder(&self) -> Recorder {
        self.recorder.clone()
    }

    /// Whether this backend models an implicit (WebGPU-style) swapchain
    /// acquire, in which case [`AcquiredFrame`] carries no semaphores.
    fn implicit_acquire(&self) -> bool {
        !self.caps.features.contains(Features::TIMELINE_SEMAPHORE)
    }

    /// Resolves a surface handle against *this* instance.
    fn check_surface(&self, surface: SurfaceHandle) -> Result<(), HalError> {
        let state = self.recorder.lock();
        if state.is_owned_by(ObjectKind::Surface, surface.to_bits(), self.id) {
            Ok(())
        } else if state.is_live(ObjectKind::Surface, surface.to_bits()) {
            Err(HalError::ForeignObject {
                kind: "surface",
                bits: surface.to_bits(),
            })
        } else {
            Err(HalError::invalid_handle("surface", surface))
        }
    }
}

impl Instance for NullInstance {
    fn backend(&self) -> BackendKind {
        BackendKind::Null
    }

    fn adapters(&self) -> Vec<AdapterInfo> {
        (0..self.adapter_count)
            .map(|index| AdapterInfo {
                id: AdapterId(index),
                // A lone adapter keeps the preset's plain name; a list suffixes
                // the index, so a log line or an assertion can say *which* one
                // was taken rather than only that one was.
                name: if self.adapter_count == 1 {
                    self.name.clone()
                } else {
                    format!("{} #{index}", self.name)
                },
                vendor_id: 0,
                device_id: 0,
                device_type: DeviceType::Cpu,
                driver: format!("crcbl-hal {}", env!("CARGO_PKG_VERSION")),
                backend: BackendKind::Null,
                luid: None,
            })
            .collect()
    }

    /// This instance's caps, the same for every adapter it lists, unless
    /// [`Recorder::refuse_device_on`] says the adapter will not open.
    fn adapter_caps(&self, adapter: AdapterId) -> Result<DeviceCaps, HalError> {
        if adapter.0 >= self.adapter_count {
            return Err(HalError::NoSuchAdapter(adapter.0));
        }
        if self.recorder.refuses_device(adapter) {
            return Err(HalError::Backend(format!(
                "the driver will not open adapter {}",
                adapter.0
            )));
        }
        Ok(self.caps)
    }

    unsafe fn create_surface(&self, target: &SurfaceTarget) -> Result<SurfaceHandle, HalError> {
        // Nothing is dereferenced, which is why this implementation is sound for
        // any input — the `unsafe` on the trait method is a contract real
        // backends need, not one this one uses.
        let mut state = self.recorder.lock();
        Ok(state.insert_owned(
            ObjectKind::Surface,
            self.id,
            Some(target.platform_name().to_string()),
            Detail::None,
        ))
    }

    fn destroy_surface(&self, surface: SurfaceHandle) {
        // Only this instance's surfaces; another instance's handle may collide
        // on bits and must not be destroyed by mistake. One lock, not two: a
        // check-then-act pair on a non-reentrant mutex is both racy and a
        // deadlock waiting for a scoping change.
        let mut state = self.recorder.lock();
        if state.is_owned_by(ObjectKind::Surface, surface.to_bits(), self.id) {
            state.remove(ObjectKind::Surface, surface.to_bits());
        }
    }

    fn surface_caps(
        &self,
        surface: SurfaceHandle,
        adapter: AdapterId,
    ) -> Result<SurfaceCaps, HalError> {
        if adapter.0 >= self.adapter_count {
            return Err(HalError::NoSuchAdapter(adapter.0));
        }
        self.check_surface(surface)?;
        // After the checks and outside their lock, as every other injection
        // point in this backend is: `check_surface` takes the recorder's mutex
        // and it is not reentrant.
        if self.recorder.refuses_surface(adapter) {
            return Err(HalError::Unsupported {
                backend: BackendKind::Null,
                what: "this adapter cannot present to this surface",
            });
        }
        Ok(SurfaceCaps {
            formats: SURFACE_FORMATS.to_vec(),
            present_modes: if self.implicit_acquire() {
                vec![PresentMode::Fifo]
            } else {
                vec![
                    PresentMode::Fifo,
                    PresentMode::Mailbox,
                    PresentMode::Immediate,
                ]
            },
            composite_alpha: self.recorder.composite_alpha_on(adapter),
            min_image_count: RING_MIN_IMAGES,
            max_image_count: RING_MAX_IMAGES,
            current_extent: None,
        })
    }

    /// Checks the handle and answers `None`: nothing here drives a display.
    fn display_adapter(&self, surface: SurfaceHandle) -> Result<Option<AdapterId>, HalError> {
        self.check_surface(surface)?;
        Ok(None)
    }

    fn request_device(&self, desc: &DeviceDesc<'_>) -> Result<Box<dyn PendingDevice>, HalError> {
        if desc.adapter.0 >= self.adapter_count {
            return Err(HalError::NoSuchAdapter(desc.adapter.0));
        }
        let missing = self.caps.missing(desc.required_features);
        if !missing.is_empty() {
            return Err(HalError::UnsupportedFeatures { missing });
        }
        if let Some(surface) = desc.compatible_surface {
            self.check_surface(surface)?;
        }
        // Optional features are granted only where the adapter has them, which
        // is the behaviour a caller must handle on a real backend. The union
        // with `required_features` that used to be here was dead: anything
        // required and absent left through `missing` above.
        let caps = DeviceCaps {
            features: self
                .caps
                .features
                .intersection(desc.required_features.union(desc.optional_features)),
            limits: self.caps.limits,
        };
        // Everything checkable is checked above, synchronously, which is the
        // seam's rule: only what depends on a driver answering may be deferred.
        // The null backend has no driver, so all that is left to defer is the
        // simulated latency.
        let device = NullDevice {
            recorder: self.recorder.clone(),
            adapter: desc.adapter,
            instance_id: self.id,
            device_id: next_owner_id(),
            // The *device's* granted features decide the acquire shape, not the
            // adapter's. A caller that never asked for timeline semaphores gets
            // the implicit-acquire shape even on a fully featured adapter,
            // which is
            // exactly what it would get from a real backend.
            implicit_acquire: !caps.features.contains(Features::TIMELINE_SEMAPHORE),
            caps,
            adapter_features: self.caps.features,
            geometry_preference: self
                .geometry_preference
                .filter(|path| supports_geometry_path(caps.features, *path)),
        };
        let (polls_remaining, fails) = {
            let mut state = self.recorder.lock();
            let fails = core::mem::take(&mut state.device_request_fails);
            (state.device_latency, fails)
        };
        Ok(Box::new(NullPendingDevice {
            polls_remaining,
            fails,
            device: Some(Box::new(device)),
        }))
    }
}

/// A null device request in flight.
///
/// Reached through `dyn PendingDevice` from
/// [`Instance::request_device`]. The device is built up front and handed over
/// once the simulated latency from [`Recorder::set_device_latency`] has
/// elapsed, which is how a caller's poll loop gets exercised with no GPU and no
/// browser. Nothing about it fails late unless
/// [`Recorder::fail_next_device_request`] says this request does.
#[derive(Debug)]
struct NullPendingDevice {
    polls_remaining: u32,
    /// Set by [`Recorder::fail_next_device_request`]: the request ends in an
    /// error in place of the device.
    fails: bool,
    /// `None` once the device has been handed over, so a second poll is the
    /// caller bug it is rather than a second device.
    device: Option<Box<dyn Device>>,
}

impl PendingDevice for NullPendingDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Null
    }

    fn poll(&mut self) -> Result<DeviceRequestState, HalError> {
        let Some(device) = self.device.take() else {
            return Err(HalError::InvalidDescriptor(
                "this device request already produced its device".to_string(),
            ));
        };
        if self.polls_remaining > 0 {
            self.polls_remaining -= 1;
            self.device = Some(device);
            return Ok(DeviceRequestState::Pending);
        }
        if self.fails {
            return Err(HalError::Backend(
                "the device request was rejected".to_string(),
            ));
        }
        Ok(DeviceRequestState::Ready(device))
    }
}
