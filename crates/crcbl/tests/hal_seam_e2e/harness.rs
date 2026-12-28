//! Shared offscreen GPU fixture, backend pin, and capability-exercise outcome
//! type.

use core::ops::Deref;
use crcbl::backend::{
    BACKEND_ENV_VAR,
    GpuBackend,
};
use crcbl::core::SurfaceTarget;
use crcbl::hal::{
    CompositeAlpha,
    Device,
    DeviceDesc,
    Features,
    Format,
    HalError,
    Instance,
    PresentMode,
    ReadbackDesc,
    ReadbackState,
    SwapchainDesc,
};
use crcbl_golden::srgb_encode;
use std::time::{
    Duration,
    Instant,
};

/// The size every offscreen test in this file renders at.
///
/// `crcbl-vk`'s `vk_e2e` fixture's own extent, kept rather than rounded: small
/// enough that a software rasteriser is fast, and neither dimension is a
/// multiple of 256, so a readback whose rows a backend padded to its own
/// alignment cannot be mistaken for a tightly packed one.
pub(super) const EXTENT: (u32, u32) = (64, 48);

/// A distinctive clear colour. Chosen so every channel differs and none is 0 or
/// 1: a channel-swap or an sRGB round-trip bug is then visible in the bytes.
pub(super) const CLEAR: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

/// The byte every readback destination is filled with before it is polled.
///
/// Deliberately not `0`. A frame that legitimately rendered black reads back as
/// zeroes, and so does a destination no copy ever reached — an ambiguity that
/// makes the failing assertion unable to say whether the frame was empty or the
/// readback never landed. This value is neither a plausible pixel nor a
/// plausible counter, so a byte of it surviving into an assertion is evidence
/// that nothing was copied over it.
pub(super) const POISON: u8 = 0xA5;

/// The optional features `CRCBL_SEAM_WITHHOLD` asks this run not to request.
///
/// **This exists to make the refusal half of the parity contract run.** See
/// [`Headless::open_with_every_optional_feature`], which is its only caller and
/// where the reasoning lives.
///
/// The only accepted value is `all`, which asks for no optional feature at all.
/// A list of individual names would need this file to carry a name-to-flag
/// table, which is knowledge `crcbl-hal` already owns and this crate cannot
/// reach — `bitflags` is not among its dependencies and one flag parser is not
/// worth becoming one. `all` is also the value that does the job: every
/// capability a backend gates on a feature moves to the refusal side at once.
///
/// Anything else is a panic rather than a silent empty set, because a value
/// that quietly withheld nothing would report the wide run's answers under this
/// run's name.
pub(super) fn withheld_features() -> Features {
    match std::env::var(WITHHOLD_ENV_VAR) {
        Err(_) => Features::empty(),
        Ok(value) if value.eq_ignore_ascii_case("all") => Features::all(),
        Ok(value) => panic!(
            "{WITHHOLD_ENV_VAR}={value} is not a value this suite accepts; the only one is `all`. \
             Withholding nothing would report the wide run's answers under this run's name, so \
             this refuses instead."
        ),
    }
}

/// The variable [`withheld_features`] reads.
const WITHHOLD_ENV_VAR: &str = "CRCBL_SEAM_WITHHOLD";

/// The optional features [`Headless::open`] asks for.
///
/// The set a renderer actually wants, so the fixture exercises the device a
/// frame would get. [`Headless::open_with_every_optional_feature`] is the one
/// exception and says why it needs a wider ask.
const DEFAULT_OPTIONAL: Features = Features::GPU_DRIVEN.union(Features::TIMESTAMP_QUERY);

/// A readback destination of `len` bytes, filled with [`POISON`].
pub(super) fn poisoned(len: usize) -> Vec<u8> {
    vec![POISON; len]
}

/// How long [`Headless::readback`] polls before it declares the copy lost.
pub(super) const READBACK_DEADLINE: Duration = Duration::from_secs(30);

/// Opens whatever backend `CRCBL_GPU` names.
///
/// Also where the process gets a logger: `crcbl-core` already owns a `log::Log`
/// and its `CRCBL_LOG` filtering, so this is the engine's own sink rather than a
/// second one written for the tests. Idempotent, and it loses gracefully to a
/// logger already installed.
pub(super) fn instance() -> Box<dyn Instance> {
    crcbl::core::log::init_logging();
    let instance = crcbl::backend::open().expect("a backend opens");
    assert_backend_matches_the_pin(instance.as_ref());
    instance
}

/// **The backend that opened is the backend that was asked for.**
///
/// The one failure this suite cannot survive silently: every test here passes on
/// every backend by design, so a fallback produces a green run that is evidence
/// about a backend nobody named. Both names go through
/// [`GpuBackend::from_name`] rather than a second table.
fn assert_backend_matches_the_pin(instance: &dyn Instance) {
    let Ok(requested) = std::env::var(BACKEND_ENV_VAR) else {
        return;
    };
    let opened = GpuBackend::from_name(&instance.backend().to_string())
        .expect("every backend the registry can open has a GpuBackend spelling");
    assert_eq!(
        Some(opened),
        GpuBackend::from_name(&requested),
        "{BACKEND_ENV_VAR}={requested} was asked for and {} answered",
        instance.backend()
    );
}

/// The adapter [`ADAPTER_ENV_VAR`] names, announced on stderr.
///
/// The line is load-bearing outside this file: `run-hal-seam-e2e.sh` greps it to
/// report which device really ran and to compare the pin it exported against the
/// one that arrived, and it fails when the suite never printed one. A variable
/// that never reached the test process and a pin that was honoured look
/// identical from inside — in both cases [`crcbl::adapter::pin`] answers `None`
/// and the first adapter is taken.
pub(super) fn select_adapter(instance: &dyn Instance) -> crcbl::hal::AdapterInfo {
    let adapters = instance.adapters();
    let pin = crcbl::adapter::pin();
    let adapter = crcbl::adapter::select(pin.as_deref(), &adapters)
        .unwrap_or_else(|miss| panic!("{miss}"))
        .clone();
    eprintln!(
        "crcbl hal seam e2e: device on adapter {id} {name:?} type={kind:?} ({ADAPTER_ENV_VAR}={pin})",
        id = adapter.id.0,
        name = adapter.name,
        kind = adapter.device_type,
        pin = pin.as_deref().unwrap_or("<unset>"),
    );
    adapter
}

/// The fixture's device, in a slot [`Headless::finish`] can empty.
///
/// `Headless` has a [`Drop`] impl — the failure path's diagnostics — and a type
/// with one cannot have a field moved out of it. The [`Deref`] is what keeps
/// every `headless.device.…` reading as it did in the suites this came from.
pub(super) struct DeviceSlot(Option<Box<dyn Device>>);

impl DeviceSlot {
    fn new(device: Box<dyn Device>) -> Self {
        Self(Some(device))
    }

    /// Destroys the device. Emptying the slot is the point: a second call does
    /// nothing, and every later deref panics with the message below rather than
    /// reaching a dangling handle.
    fn destroy(&mut self) {
        drop(self.0.take());
    }
}

impl Deref for DeviceSlot {
    type Target = Box<dyn Device>;

    fn deref(&self) -> &Self::Target {
        self.0
            .as_ref()
            .expect("`Headless::finish` has already destroyed this fixture's device")
    }
}

/// An offscreen surface, a device, and a swapchain-shaped image ring.
pub(super) struct Headless {
    pub(super) instance: Box<dyn Instance>,
    pub(super) device: DeviceSlot,
    pub(super) surface: crcbl::hal::SurfaceHandle,
    pub(super) swapchain: crcbl::hal::SwapchainHandle,
    pub(super) queue: crcbl::hal::QueueHandle,
    pub(super) format: Format,
}

impl Headless {
    pub(super) fn open() -> Self {
        Self::open_with(EXTENT, 2)
    }

    fn open_with(extent: (u32, u32), image_count: u32) -> Self {
        Self::open_full(extent, image_count, DEFAULT_OPTIONAL)
    }

    /// The fixture with **every** optional feature asked for, minus whatever
    /// `CRCBL_SEAM_WITHHOLD` names.
    ///
    /// What the capability tests open, and the distinction matters there and
    /// nowhere else: a device is granted the intersection of what the adapter
    /// has and what the caller *asked for*, so a feature nobody requested reads
    /// back identically to one the adapter lacks. Every other test in this file
    /// wants the narrow ask, because it is the ask a renderer makes; the parity
    /// report wants the wide one, or it reports this fixture's shopping list as
    /// though it were the hardware's limits.
    ///
    /// # Why the ask can be narrowed on purpose
    ///
    /// **The parity contract has two directions and only one of them runs on a
    /// capable device.** On an RX 7900 XTX with everything asked for, `crcbl-vk`
    /// declares all 24 capabilities supported — so "declared supported must
    /// work" is exercised 24 times and "declared unsupported must refuse" is
    /// exercised **never**. Thirteen of those capabilities are gated on a
    /// device feature, so withholding the features puts them on the other side
    /// of the table and makes the refusal arm run on a real backend.
    ///
    /// Set `CRCBL_SEAM_WITHHOLD=all` to ask for no optional feature at all:
    ///
    /// ```text
    /// CRCBL_SEAM_WITHHOLD=all CRCBL_GPU=vk crates/crcbl/tests/run-hal-seam-e2e.sh
    /// ```
    pub(super) fn open_with_every_optional_feature() -> Self {
        Self::open_full(EXTENT, 2, Features::all().difference(withheld_features()))
    }

    pub(super) fn open_full(
        extent: (u32, u32),
        image_count: u32,
        optional_features: Features,
    ) -> Self {
        let instance = instance();
        let adapter = select_adapter(instance.as_ref());

        let target = SurfaceTarget::Offscreen;
        // SAFETY: `Offscreen` names no platform object at all, so there is
        // nothing to outlive the surface. `finish` tears the swapchain down
        // before the surface regardless, which is the general rule.
        let surface = unsafe { instance.create_surface(&target) }.expect("offscreen always works");

        let caps = instance
            .surface_caps(surface, adapter.id)
            .expect("the offscreen ring reports its own caps");
        let format = caps.preferred_format().expect("some format is offered");

        let device = instance
            .create_device(&DeviceDesc {
                label: Some("crcbl hal seam e2e"),
                adapter: adapter.id,
                // Nothing is required, so the same fixture opens on a discrete
                // GPU and on a software rasteriser and the tests branch on what
                // actually came back.
                required_features: Features::empty(),
                optional_features,
                compatible_surface: Some(surface),
            })
            .expect("a device opens");
        let queue = device
            .queue(crcbl::hal::QueueKind::Graphics)
            .expect("a graphics queue always exists");

        let swapchain = device
            .create_swapchain(&SwapchainDesc {
                label: Some("crcbl hal seam e2e ring"),
                surface,
                format,
                extent,
                image_count,
                present_mode: PresentMode::Fifo,
                composite_alpha: CompositeAlpha::Opaque,
            })
            .expect("the ring is created");

        Self {
            instance,
            device: DeviceSlot::new(device),
            surface,
            swapchain,
            queue,
            format,
        }
    }

    /// Reads `size` bytes of `staging` back into `out`, polling with a deadline
    /// rather than sleeping — `docs/process.md`.
    pub(super) fn readback(&self, staging: crcbl::hal::BufferHandle, size: u64, out: &mut [u8]) {
        let device = self.device.as_ref();
        let readback = device
            .request_readback(&ReadbackDesc {
                label: Some("crcbl hal seam e2e readback"),
                buffer: staging,
                offset: 0,
                size,
                after: None,
            })
            .expect("a readback request");
        let started = Instant::now();
        let deadline = started + READBACK_DEADLINE;
        loop {
            match device
                .poll_readback(readback, out)
                .expect("the readback did not fail")
            {
                ReadbackState::Ready => break,
                ReadbackState::Pending => assert!(
                    Instant::now() < deadline,
                    "the {size}-byte readback was still Pending after {:?}, past the \
                     {READBACK_DEADLINE:?} this polls for. Nothing was copied into the \
                     destination, so it still holds {POISON:#04x} and every byte a caller \
                     reads out of it is this harness's fill and not a frame.",
                    started.elapsed(),
                ),
            }
            std::thread::yield_now();
        }
        device.destroy_readback(readback);
    }

    /// Tears down in the order `crcbl-hal`'s obligation 2 requires, then asserts
    /// the device reported nothing out of band.
    pub(super) fn finish(mut self) {
        self.device.wait_idle().expect("idle");
        self.device.destroy_swapchain(self.swapchain);
        self.instance.destroy_surface(self.surface);
        assert_no_out_of_band_error(self.device.as_ref());
        self.device.destroy();
    }
}

impl Drop for Headless {
    /// The failure path's copy of what [`Headless::finish`] reports.
    ///
    /// `finish` is the last line of a test, so a test that panics never reaches
    /// it and the device's verdict is discarded on exactly the runs that go red.
    /// This prints it instead, and prints nothing at all otherwise.
    ///
    /// **Nothing here may panic.** It runs while the thread is already
    /// unwinding, and a second panic aborts the process, destroying the output
    /// this exists to produce.
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        eprintln!(
            "crcbl hal seam e2e: the fixture was dropped by a panicking test, so `finish` \
             never ran. What it can still see:"
        );
        match self.device.0.as_ref() {
            // The distinction a flake needs: a lost device is a driver-side
            // failure that makes every other symptom downstream noise, and it is
            // otherwise invisible because nothing in a failing test asks.
            Some(device) => {
                match device.wait_idle() {
                    Ok(()) => eprintln!(
                        "crcbl hal seam e2e:   wait_idle: Ok — the device is alive and idle, \
                         so the submission completed and the failure is in what it produced"
                    ),
                    Err(HalError::DeviceLost(detail)) => eprintln!(
                        "crcbl hal seam e2e:   wait_idle: device lost ({detail}) — nothing \
                         this test read back means anything"
                    ),
                    Err(error) => eprintln!("crcbl hal seam e2e:   wait_idle: {error}"),
                }
                match device.take_error() {
                    Some(error) => {
                        eprintln!("crcbl hal seam e2e:   out-of-band error: {error}")
                    }
                    None => eprintln!("crcbl hal seam e2e:   out-of-band error: none"),
                }
            }
            None => eprintln!(
                "crcbl hal seam e2e:   wait_idle: not asked, `finish` already destroyed the \
                 device"
            ),
        }
    }
}

/// Fails on anything the device reported through [`Device::take_error`].
///
/// See this file's header for what this is and is not: on wgpu and WebGPU it is
/// where a shader that would not compile or a command buffer the implementation
/// discarded actually surfaces, and on the backends that report every failure
/// through their return values the trait's default answers `None` and this is
/// vacuous.
pub(super) fn assert_no_out_of_band_error(device: &dyn Device) {
    if let Some(error) = device.take_error() {
        panic!(
            "the device reported out of band: {error}. Every call in this test returned \
             success, so this is a failure the return values did not carry."
        );
    }
}

/// Opens a headless device on `instance` with nothing required.
///
/// [`DeviceDesc::for_adapter`] requires compute and a timeline semaphore, which
/// a device may not have — but that is the *only* reason it may fail here, and
/// swallowing any error would let a genuine one hide behind the fallback.
pub(super) fn open_headless_device(
    instance: &dyn Instance,
    adapter: crcbl::hal::AdapterId,
) -> Box<dyn Device> {
    match instance.create_device(&DeviceDesc::for_adapter(adapter)) {
        Ok(device) => device,
        Err(error) => {
            assert!(
                matches!(error, HalError::UnsupportedFeatures { .. }),
                "the only permitted refusal of the headless default is a named feature gap: \
                 {error}"
            );
            instance
                .create_device(&DeviceDesc {
                    label: None,
                    adapter,
                    required_features: Features::empty(),
                    optional_features: Features::empty(),
                    compatible_surface: None,
                })
                .expect("a featureless headless device opens on any adapter")
        }
    }
}

/// The byte a channel of `CLEAR` must arrive as, given the target's format.
///
/// Both arms are wanted, and they are the two halves of the failure this test
/// exists for: an sRGB target encodes on write and a linear one does not, so
/// the *same* clear lands as two very different byte triples and each is the
/// other's evidence of a bug.
pub(super) fn expected_level(linear: f32, format: Format) -> u8 {
    let value = if format.is_srgb() {
        srgb_encode(linear)
    } else {
        linear
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        (value * 255.0).round().clamp(0.0, 255.0) as u8
    }
}

/// How far a channel may sit from [`expected_level`].
///
/// One level, for 8-bit rounding and for the encode's own precision — the
/// specification fixes the curve but not the implementation's arithmetic. It is
/// nowhere near wide enough to swallow the failure this guards: [`CLEAR`]'s
/// channels encode to `137, 188, 225` and land at `64, 128, 191` unencoded,
/// which is 34 to 73 levels away.
pub(super) const LEVEL_TOLERANCE: u8 = 1;

/// What driving one [`Capability`] against a real device produced.
///
/// Four outcomes rather than two, because "accepted and did nothing" is a real
/// failure mode this seam has had — a fill that returns cleanly and writes no
/// bytes is indistinguishable from a working one at the return value, and only
/// reading the memory back tells them apart. It is never a pass: the seam's own
/// rule is that a backend fails loudly rather than dropping a request, so a
/// silent no-op is wrong whether the capability was declared or not.
#[derive(Debug)]
pub(super) enum Exercise {
    /// The behaviour ran and produced what the seam documents.
    Worked,
    /// The behaviour was refused, carrying the error the backend gave.
    Refused(HalError),
    /// The call was accepted and nothing observable happened.
    SilentlyIgnored,
    /// Not drivable from this suite, with the reason stated rather than skipped.
    Unexercised(&'static str),
}
