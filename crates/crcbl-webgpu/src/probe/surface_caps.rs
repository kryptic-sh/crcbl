//! Surface capabilities query probe: state codes, [`Probe`] methods, and wasm exports.

use crcbl_hal::SurfaceCaps;

use super::Probe;
use crate::instance::SurfaceCapsRequest;
use crate::reply::SurfaceCapsFailure;

/// Nothing has been asked, or there is no channel to ask through.
pub const SURFACE_CAPS_UNASKED: u32 = 0;
/// The query is out and unanswered.
///
/// Real but brief: `web/engine/gpu-replay.js` answers this command *within* the
/// replay rather than out of a promise, so it settles on the frame the demo's
/// loop replays it — one frame later than the call that asked, and no more.
pub const SURFACE_CAPS_WAITING: u32 = 1;
/// The surface answered; the format, the mode bits and the extent flag carry
/// what it will accept, and the reason is empty.
pub const SURFACE_CAPS_ANSWERED: u32 = 2;
/// The query answered nothing; the reason says what happened and
/// [`shim::__crcbl_web_gpu_probe_surface_caps_cause`] says which
/// [`SurfaceCapsFailure`] it was.
///
/// **Not an error on this seam.** `surface_caps` is how adapter selection is
/// done, so a query that answers nothing is a step of it — and it is still a
/// reply rather than a thrown frame, which is what this code exists to observe.
pub const SURFACE_CAPS_REFUSED: u32 = 3;
/// The committed reply buffer would not decode; the reason is the
/// [`DecodeError`](crate::DecodeError). [`ADAPTER_UNDECODABLE`](crate::probe::ADAPTER_UNDECODABLE)'s twin, and
/// distinct from [`SURFACE_CAPS_REFUSED`] for its reason: a refusal is an answer this
/// seam asked for, and this is the format's two hand-written sides having
/// drifted.
pub const SURFACE_CAPS_UNDECODABLE: u32 = 4;

impl Probe {
    /// Encode one [`SurfaceCaps`](crate::Command::SurfaceCaps).
    ///
    /// **Nothing is taken from what has already happened**, which is the
    /// difference from [`request_device`](Self::request_device): that one names
    /// an adapter and so has to wait for one, and this one names nothing at all.
    /// See the [module docs](crate::probe#the-capability-query-takes-nothing-so-there-is-one-answer-to-observe).
    pub(super) fn request_surface_caps(&mut self) -> bool {
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(state) = SurfaceCapsRequest::request(channel) else {
            return false;
        };
        self.caps = state;
        self.caps_reason.clear();
        true
    }
    /// Drain, absorb, and report where the capability query has got to.
    pub(super) fn caps_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.caps_reason = error.to_string();
            return SURFACE_CAPS_UNDECODABLE;
        }
        match &self.caps {
            SurfaceCapsRequest::Unasked => SURFACE_CAPS_UNASKED,
            SurfaceCapsRequest::Waiting { .. } => SURFACE_CAPS_WAITING,
            SurfaceCapsRequest::Answered { .. } => {
                self.caps_reason.clear();
                SURFACE_CAPS_ANSWERED
            }
            SurfaceCapsRequest::Refused { reason, .. } => {
                self.caps_reason.clone_from(reason);
                SURFACE_CAPS_REFUSED
            }
        }
    }
    /// What the surface said it will accept, or `None` if it has not.
    pub(super) const fn accepted(&self) -> Option<&SurfaceCaps> {
        self.caps.caps()
    }
    /// Which failure refused the capability query, or `None` if none did.
    pub(super) const fn caps_failure(&self) -> Option<SurfaceCapsFailure> {
        match &self.caps {
            SurfaceCapsRequest::Refused { cause, .. } => Some(*cause),
            _ => None,
        }
    }
}

pub(super) mod shim {
    use super::super::PROBE;
    use super::SURFACE_CAPS_UNASKED;

    /// Ask what a canvas surface will accept.
    ///
    /// `1` when one [`SurfaceCaps`](crate::Command::SurfaceCaps) is on the
    /// stream with its wait registered; `0` when there was no room, when the
    /// probe is re-entered, or when another channel is already installed.
    ///
    /// **No arguments, because the command has no body**: the surface and the
    /// adapter the HAL call names are an `impl Instance`'s to validate, and the
    /// record depends on neither. See the [module
    /// docs](crate::probe#the-capability-query-takes-nothing-so-there-is-one-answer-to-observe).
    ///
    /// Unlike [`__crcbl_web_gpu_probe_device`](crate::probe::shim::__crcbl_web_gpu_probe_device) this needs no granted adapter to
    /// have arrived first, so it is legal on any frame — including one where
    /// nothing has been enumerated at all.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_surface_caps()),
            Err(_) => 0,
        })
    }
    /// Drain the committed replies and report where the capability query has got
    /// to.
    ///
    /// One of the `SURFACE_CAPS_*` codes. **May allocate**, on
    /// [`__crcbl_web_gpu_probe_adapter_state`](crate::probe::shim::__crcbl_web_gpu_probe_adapter_state)'s terms and for its reason — and, like
    /// it, this is the call that drains for *every* probe.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.caps_state(),
            Err(_) => SURFACE_CAPS_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_surface_caps_state`] starts. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.caps_reason.as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.caps_reason.len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// Which [`SurfaceCapsFailure`](crate::SurfaceCapsFailure) refused the
    /// query, as
    /// [`surface_caps_failure_code`](crate::tag::surface_caps_failure_code)
    /// spells it.
    ///
    /// **`0` is a real code** —
    /// [`Backend`](crate::SurfaceCapsFailure::Backend), the only one there is —
    /// and is also what this answers when nothing was refused, on the terms
    /// [`__crcbl_web_gpu_probe_adapter_features_lo`](crate::probe::shim::__crcbl_web_gpu_probe_adapter_features_lo) states: read it only once
    /// [`__crcbl_web_gpu_probe_surface_caps_state`] has answered
    /// [`SURFACE_CAPS_REFUSED`](super::SURFACE_CAPS_REFUSED). Allocates nothing.
    ///
    /// **One cause is not one code**, which is why this export stays: the byte
    /// it reports is the wire's, so a JavaScript half still writing a retired
    /// cause reaches wasm as a decode error rather than as this answering the
    /// one value it knows.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps_cause() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.caps_failure().map_or(0, |cause| {
                u32::from(crate::tag::surface_caps_failure_code(cause))
            }),
            Err(_) => 0,
        })
    }
    /// Reads one number off the capability record the surface answered, or `0`.
    ///
    /// [`granted_u32`](crate::probe::adapter::shim::granted_u32)'s terms: `0` is a legal value for each of these, so it is
    /// not a failure code, and they are read only once
    /// [`__crcbl_web_gpu_probe_surface_caps_state`] has answered
    /// [`SURFACE_CAPS_ANSWERED`](super::SURFACE_CAPS_ANSWERED). Allocates nothing.
    fn accepted_u32(read: impl FnOnce(&crcbl_hal::SurfaceCaps) -> u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.accepted().map_or(0, read),
            Err(_) => 0,
        })
    }
    /// The surface's
    /// [`preferred_format`](crcbl_hal::SurfaceCaps::preferred_format), as
    /// [`format_code`](crate::tag::format_code) spells it — the browser's
    /// `getPreferredCanvasFormat()`, having crossed the wire and come back.
    ///
    /// **The one number here a page can corroborate**, which is why it is the
    /// one exported; see the [module
    /// docs](crate::probe#why-the-preferred-format-and-not-the-whole-of-surfacecaps).
    /// `0` is [`FORMAT_R8_UNORM`](crate::tag::FORMAT_R8_UNORM) as well as
    /// "nothing answered", so read it only once
    /// [`__crcbl_web_gpu_probe_surface_caps_state`] has answered
    /// [`SURFACE_CAPS_ANSWERED`](super::SURFACE_CAPS_ANSWERED).
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps_format() -> u32 {
        accepted_u32(|caps| {
            caps.preferred_format()
                .map_or(0, |format| u32::from(crate::tag::format_code(format)))
        })
    }
    /// One bit per [`PresentMode`](crcbl_hal::PresentMode) the surface offers,
    /// at `1 <<` its [`present_mode_code`](crate::tag::present_mode_code).
    ///
    /// A word rather than the list itself because what there is to check is a
    /// membership — [`SurfaceCaps`](crcbl_hal::SurfaceCaps) promises
    /// [`Fifo`](crcbl_hal::PresentMode::Fifo) is always there — and a bit per
    /// code answers that without an export per entry. Order is lost, which
    /// costs nothing: `present_modes` carries no ordering promise, unlike
    /// [`formats`](crcbl_hal::SurfaceCaps::formats).
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps_present_modes() -> u32 {
        accepted_u32(|caps| {
            caps.present_modes.iter().fold(0, |bits, mode| {
                bits | (1u32 << crate::tag::present_mode_code(*mode))
            })
        })
    }
    /// `1` if the surface reported a
    /// [`current_extent`](crcbl_hal::SurfaceCaps::current_extent), `0` if it
    /// reported none.
    ///
    /// The presence and not the pair, because from a browser the presence is
    /// the whole fact: WebGPU has no `currentExtent` query and a canvas's own
    /// size is the page's number rather than the surface's, so `gpu-replay.js`
    /// answers `None` — and an extent appearing here is either a reader that
    /// lost its place or a replayer that started handing the shell its own
    /// request back as confirmation.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface_caps_has_extent() -> u32 {
        accepted_u32(|caps| u32::from(caps.current_extent.is_some()))
    }
}

#[cfg(test)]
mod tests;
