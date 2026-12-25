//! Adapter enumeration probe: state codes, [`Probe`] methods, and wasm exports.

use super::Probe;
use crate::instance::AdapterRequest;

/// [`AdapterRequest::Unasked`], or no channel to ask through.
pub const ADAPTER_UNASKED: u32 = 0;
/// [`AdapterRequest::Waiting`] — the request is out and unanswered.
pub const ADAPTER_WAITING: u32 = 1;
/// [`AdapterRequest::Granted`]; the text is the adapter's name.
pub const ADAPTER_GRANTED: u32 = 2;
/// [`AdapterRequest::Refused`]; the text is the reason.
pub const ADAPTER_REFUSED: u32 = 3;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the text is the [`DecodeError`](crate::DecodeError).
///
/// Distinct from [`ADAPTER_REFUSED`] because the two blame opposite halves: a
/// refusal is a browser with no GPU, and this is the format's two hand-written
/// sides having drifted.
pub const ADAPTER_UNDECODABLE: u32 = 4;

impl Probe {
    /// Encode one enumeration and register its wait.
    pub(super) fn request(&mut self) -> bool {
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(state) = AdapterRequest::request(channel) else {
            return false;
        };
        self.state = state;
        self.text.clear();
        true
    }
    /// Drain, absorb, and report where the enumeration has got to.
    pub(super) fn state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.text = error.to_string();
            return ADAPTER_UNDECODABLE;
        }
        match &self.state {
            AdapterRequest::Unasked => ADAPTER_UNASKED,
            AdapterRequest::Waiting { .. } => ADAPTER_WAITING,
            AdapterRequest::Granted { info, .. } => {
                self.text.clone_from(&info.name);
                ADAPTER_GRANTED
            }
            AdapterRequest::Refused { reason } => {
                self.text.clone_from(reason);
                ADAPTER_REFUSED
            }
        }
    }
    /// What the granted adapter said about itself and what it can do, or
    /// `None` if none was granted.
    ///
    /// The numeric exports read through this rather than each reaching into the
    /// enum, so "not granted" is answered in one place instead of three.
    pub(super) const fn granted(
        &self,
    ) -> Option<(&crcbl_hal::AdapterInfo, &crcbl_hal::DeviceCaps)> {
        match &self.state {
            AdapterRequest::Granted { info, caps } => Some((info, caps)),
            _ => None,
        }
    }
}

pub(super) mod shim {
    use super::super::PROBE;
    use super::super::limits::{LIMIT_COUNT, granted_limits};
    use super::ADAPTER_UNASKED;

    /// Ask the browser what it will grant.
    ///
    /// `1` when one enumeration is on the stream with its wait registered; `0`
    /// when there was no room, when the probe is re-entered, or when another
    /// channel is already installed.
    ///
    /// Calling it twice asks twice: each request is its own sequence, and the
    /// second one replaces the first probe's state, so the first answer arrives
    /// naming a sequence nothing is waiting for any more.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapters() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request()),
            Err(_) => 0,
        })
    }
    /// Drain the committed replies and report where the enumeration has got to.
    ///
    /// One of the `ADAPTER_*` codes. **May allocate**, so any view onto wasm
    /// memory is built after it rather than before.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.state(),
            Err(_) => ADAPTER_UNASKED,
        })
    }
    /// Where the text belonging to the last
    /// [`__crcbl_web_gpu_probe_adapter_state`] starts. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_text_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.text.as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that text is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_text_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.text.len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// Reads one number off the granted adapter, or `0`.
    ///
    /// **`0` is a legal value for every one of them** — an adapter may
    /// genuinely have no optional features — so it is not a failure code, and
    /// these are only meaningful once [`__crcbl_web_gpu_probe_adapter_state`] has
    /// answered [`ADAPTER_GRANTED`](super::ADAPTER_GRANTED). Allocates nothing.
    pub(in crate::probe) fn granted_u32(read: impl FnOnce(&crcbl_hal::DeviceCaps) -> u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.granted().map_or(0, |(_, caps)| read(caps)),
            Err(_) => 0,
        })
    }
    /// Low 32 bits of the granted adapter's
    /// [`Features`](crcbl_hal::Features). `0` when nothing has been granted,
    /// which is also a legal value for it — read it only once
    /// [`__crcbl_web_gpu_probe_adapter_state`] has answered
    /// [`ADAPTER_GRANTED`](super::ADAPTER_GRANTED).
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_features_lo() -> u32 {
        granted_u32(|caps| caps.features.bits() as u32)
    }
    /// High 32 bits of the same word, on the same terms. Split because the whole
    /// of this ABI is `(i32, …) -> i32`; see the [module docs](crate::probe).
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_features_hi() -> u32 {
        granted_u32(|caps| (caps.features.bits() >> 32) as u32)
    }
    /// The granted adapter's
    /// [`Limits::max_image_2d`](crcbl_hal::Limits::max_image_2d) —
    /// `maxTextureDimension2D` as the browser reported it. `0` when nothing has
    /// been granted, on the terms [`__crcbl_web_gpu_probe_adapter_features_lo`] states.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_max_image_2d() -> u32 {
        granted_u32(|caps| caps.limits.max_image_2d)
    }
    /// The scalar at `index` in that table, or `0`.
    ///
    /// `0` for an out-of-range index as much as for nothing granted yet, on
    /// [`granted_u32`]'s terms and for its reason: `0` is a legal value for
    /// every row, so this is not a failure code. Allocates nothing.
    pub(in crate::probe) fn granted_limit(index: i32) -> u64 {
        let Ok(index) = usize::try_from(index) else {
            return 0;
        };
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.granted().map_or(0, |(_, caps)| {
                granted_limits(caps.limits).get(index).copied().unwrap_or(0)
            }),
            Err(_) => 0,
        })
    }
    /// How many scalars [`__crcbl_web_gpu_probe_adapter_limit_lo`] indexes — and
    /// [`__crcbl_web_gpu_probe_device_limit_lo`](crate::probe::shim::__crcbl_web_gpu_probe_device_limit_lo) with it.
    ///
    /// **One count, and there is deliberately no second.** It is a constant of
    /// the build rather than of the granted adapter or the opened device: both
    /// readers walk the one flattened table the [module docs](crate::probe#exports)
    /// write out, so a device-side count could only ever answer this same
    /// number, and this answers it before anything has been granted or opened. A reader driving its loop off this rather than
    /// off a count of its own is a reader that fails loudly the day the seam
    /// grows a limit.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_limit_count() -> u32 {
        u32::try_from(LIMIT_COUNT).unwrap_or(u32::MAX)
    }
    /// Low 32 bits of the granted adapter's limit scalar at `index`. `0` when
    /// nothing has been granted or the index is out of range, on the terms
    /// [`__crcbl_web_gpu_probe_adapter_features_lo`] states.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_limit_lo(index: i32) -> u32 {
        granted_limit(index) as u32
    }
    /// High 32 bits of the same scalar, on the same terms. Zero on every row
    /// the seam declares `u32` or `f32`, and split for
    /// [`__crcbl_web_gpu_probe_adapter_features_hi`]'s reason: the whole of this ABI is
    /// `(i32, …) -> i32`.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_adapter_limit_hi(index: i32) -> u32 {
        (granted_limit(index) >> 32) as u32
    }
}

#[cfg(test)]
mod tests;
