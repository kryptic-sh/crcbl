//! Device request probe: state codes, descriptor fixture, [`Probe`] methods, and wasm exports.

use crcbl_hal::{AdapterId, DeviceDesc, Features};

use super::Probe;
use crate::device::DeviceRequest;

/// [`DeviceRequest::Unasked`], or no adapter to open.
pub const DEVICE_UNASKED: u32 = 0;
/// [`DeviceRequest::Waiting`] — `requestDevice` has not settled.
///
/// [`DeviceRequestState::Pending`](crcbl_hal::DeviceRequestState::Pending) seen
/// through the ABI, and the ordinary answer on every frame between the ask and
/// the answer.
pub const DEVICE_WAITING: u32 = 1;
/// [`DeviceRequest::Opened`]; the three numeric exports carry the device's own
/// capabilities and the reason is empty.
pub const DEVICE_OPENED: u32 = 2;
/// [`DeviceRequest::Failed`]; the reason says what the browser refused, or what
/// this backend refused to ask it for.
pub const DEVICE_FAILED: u32 = 3;
/// The committed reply buffer would not decode; the reason is the
/// [`DecodeError`](crate::DecodeError). [`ADAPTER_UNDECODABLE`](crate::probe::ADAPTER_UNDECODABLE)'s twin, and
/// distinct from [`DEVICE_FAILED`] for its reason: a refusal is a browser, and
/// this is the format's two hand-written sides having drifted.
pub const DEVICE_UNDECODABLE: u32 = 4;
/// The descriptor [`shim::__crcbl_web_gpu_probe_device`] asks with.
///
/// Requires only [`Features::COMPUTE`], which core WebGPU grants with no
/// `GPUFeatureName` behind it, and asks for the optional features whose
/// capability cannot be witnessed without them and no others — see the
/// [module docs](crate::probe#the-device-this-asks-for-and-why-it-asks-for-so-little)
/// for why the parsimony is the point rather than a placeholder, and for the one
/// test [`Features::TIMESTAMP_QUERY`], [`Features::DEPTH_CLAMP`],
/// [`Features::INDIRECT_FIRST_INSTANCE`] and
/// [`Features::TEXTURE_COMPRESSION_BC`] each meet.
#[must_use]
pub const fn probe_device_desc(adapter: AdapterId) -> DeviceDesc<'static> {
    DeviceDesc {
        label: Some("crcbl-webgpu probe"),
        adapter,
        required_features: Features::COMPUTE,
        optional_features: Features::TIMESTAMP_QUERY
            .union(Features::DEPTH_CLAMP)
            .union(Features::INDIRECT_FIRST_INSTANCE)
            .union(Features::TEXTURE_COMPRESSION_BC),
        compatible_surface: None,
    }
}

impl Probe {
    /// Encode one device request for the adapter that was granted.
    ///
    /// `false` when nothing has been granted yet, which is an ordering rule
    /// rather than a failure: [`DeviceDesc::adapter`](crcbl_hal::DeviceDesc)
    /// names an adapter from an enumeration, so there has to have been one.
    pub(super) fn request_device(&mut self) -> bool {
        let Some(adapter) = self.granted().map(|(info, _)| info.id) else {
            return false;
        };
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(state) = DeviceRequest::request(channel, &probe_device_desc(adapter)) else {
            return false;
        };
        self.device = state;
        self.reason.clear();
        true
    }
    /// Drain, absorb, and report where the device request has got to.
    pub(super) fn device_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.reason = error.to_string();
            return DEVICE_UNDECODABLE;
        }
        match &self.device {
            DeviceRequest::Unasked => DEVICE_UNASKED,
            DeviceRequest::Waiting { .. } => DEVICE_WAITING,
            DeviceRequest::Opened { .. } => {
                self.reason.clear();
                DEVICE_OPENED
            }
            DeviceRequest::Failed { reason, .. } => {
                self.reason.clone_from(reason);
                DEVICE_FAILED
            }
        }
    }
    /// What the opened device said about itself, or `None` if none opened.
    ///
    /// **Not [`granted`](Self::granted)'s `caps`**, and the whole reason the
    /// device has numeric exports of its own: WebGPU grants a device what was
    /// asked for, which is less than the adapter has.
    pub(super) const fn opened(&self) -> Option<crcbl_hal::DeviceCaps> {
        self.device.caps()
    }
}

pub(super) mod shim {
    use super::super::PROBE;
    use super::super::limits::granted_limits;
    use super::DEVICE_UNASKED;

    /// Ask the browser to open the adapter it granted.
    ///
    /// `1` when one device request is on the stream with its wait registered;
    /// `0` when no adapter has been granted yet, when there was no room, when
    /// the probe is re-entered, or when another channel is already installed.
    ///
    /// **The enumeration has to have been answered first.** The descriptor names
    /// an [`AdapterId`](crcbl_hal::AdapterId) from an enumeration, so there is
    /// nothing to name until one has come back — and `0` here while
    /// [`__crcbl_web_gpu_probe_adapter_state`](crate::probe::shim::__crcbl_web_gpu_probe_adapter_state) still answers
    /// [`ADAPTER_WAITING`](crate::probe::ADAPTER_WAITING) is that ordering, not a failure.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_device()),
            Err(_) => 0,
        })
    }
    /// Drain the committed replies and report where the device request has got
    /// to.
    ///
    /// One of the `DEVICE_*` codes. **May allocate**, on
    /// [`__crcbl_web_gpu_probe_adapter_state`](crate::probe::shim::__crcbl_web_gpu_probe_adapter_state)'s terms and for its reason — and, like
    /// it, this is the call that drains for *both* probes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.device_state(),
            Err(_) => DEVICE_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_device_state`] starts. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.reason.as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.reason.len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// [`granted_u32`](crate::probe::adapter::shim::granted_u32) for the device that opened, on the same terms: `0` is a
    /// legal value for each of these, so they are read only once
    /// [`__crcbl_web_gpu_probe_device_state`] has answered
    /// [`DEVICE_OPENED`](super::DEVICE_OPENED). Allocates nothing.
    fn opened_u32(read: impl FnOnce(crcbl_hal::DeviceCaps) -> u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.opened().map_or(0, read),
            Err(_) => 0,
        })
    }
    /// Low 32 bits of the **opened device's**
    /// [`Features`](crcbl_hal::Features) — what WebGPU granted, which is what
    /// was asked for and not everything the adapter had.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_features_lo() -> u32 {
        opened_u32(|caps| caps.features.bits() as u32)
    }
    /// High 32 bits of the same word.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_features_hi() -> u32 {
        opened_u32(|caps| (caps.features.bits() >> 32) as u32)
    }
    /// The opened device's
    /// [`Limits::max_image_2d`](crcbl_hal::Limits::max_image_2d) — the limit the
    /// *device* was created with, which is a different record from the
    /// adapter's even when it holds the same number.
    ///
    /// **It does hold the same number, on this backend.** `requiredLimitsFor` in
    /// `web/engine/gpu-replay.js` asks `requestDevice` for every member the
    /// adapter reports, so the device opens at the adapter's ceiling rather than
    /// at the specification's defaults — that file says so where it maps them,
    /// and warns in the same breath that it is not a licence to read one off the
    /// other, because the features still differ and any device opened with a
    /// different descriptor differs on both. So this reads the device's own
    /// decoded record; it is not a second look at the adapter's.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_max_image_2d() -> u32 {
        opened_u32(|caps| caps.limits.max_image_2d)
    }
    /// The opened device's scalar at `index` in [`granted_limits`]' table, or
    /// `0`.
    ///
    /// [`granted_limit`](crate::probe::adapter::shim::granted_limit) for the device, and the same `0`: out of range as much
    /// as nothing opened yet, on [`opened_u32`]'s terms and for its reason —
    /// `0` is a legal value for every row, so this is not a failure code.
    /// Allocates nothing.
    fn opened_limit(index: i32) -> u64 {
        let Ok(index) = usize::try_from(index) else {
            return 0;
        };
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.opened().map_or(0, |caps| {
                granted_limits(caps.limits).get(index).copied().unwrap_or(0)
            }),
            Err(_) => 0,
        })
    }
    /// Low 32 bits of the **opened device's** limit scalar at `index`.
    ///
    /// The index order is [`__crcbl_web_gpu_probe_adapter_limit_lo`](crate::probe::shim::__crcbl_web_gpu_probe_adapter_limit_lo)'s and the count is
    /// the same [`__crcbl_web_gpu_probe_adapter_limit_count`](crate::probe::shim::__crcbl_web_gpu_probe_adapter_limit_count), because both readers
    /// flatten the same struct. **The numbers are not the same**: a device's
    /// limits are the ones it was created with — the specification's default for
    /// every member the request did not name — and not the adapter's ceiling.
    /// `0` when no device has opened as much as for an out-of-range index, and
    /// `0` is a legal value for every row rather than a failure code, so read
    /// this only once [`__crcbl_web_gpu_probe_device_state`] has answered
    /// [`DEVICE_OPENED`](super::DEVICE_OPENED).
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_limit_lo(index: i32) -> u32 {
        opened_limit(index) as u32
    }
    /// High 32 bits of the same scalar, on the same terms. Zero on every row
    /// the seam declares `u32` or `f32`, and split for
    /// [`__crcbl_web_gpu_probe_device_features_hi`]'s reason: the whole of this
    /// ABI is `(i32, …) -> i32`.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_device_limit_hi(index: i32) -> u32 {
        (opened_limit(index) >> 32) as u32
    }
}

#[cfg(test)]
mod tests;
