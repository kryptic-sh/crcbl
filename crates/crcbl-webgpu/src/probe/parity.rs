//! Capability parity report probe: state codes, report state, [`Probe`] method, and wasm exports.

use core::fmt::Write as _;
use std::sync::Arc;

use crcbl_hal::{Capability, Device, ParityVerdict, divergence, parity_verdict};

use super::Probe;
use crate::hal::instance::SurfaceTable;
use crate::hal::{HandlePool, SharedChannel, WebGpuDevice};

/// Nothing has run the report, or there is no channel to have opened a device
/// through.
pub const PARITY_UNASKED: u32 = 0;
/// No device has opened yet, so there is no [`DeviceCaps`](crcbl_hal::DeviceCaps)
/// to build a [`WebGpuDevice`] around and nothing to
/// report. An ordering rule rather than a failure — wait for
/// [`DEVICE_OPENED`](crate::probe::DEVICE_OPENED).
pub const PARITY_NO_DEVICE: u32 = 1;
/// Every capability's declaration agrees with
/// [`DIVERGENCES`](crcbl_hal::DIVERGENCES).
pub const PARITY_MATCHED: u32 = 2;
/// At least one declaration disagrees with it, in one direction or the other.
/// [`shim::__crcbl_web_gpu_probe_parity_failures_ptr`] carries which, one per
/// line.
pub const PARITY_MISMATCHED: u32 = 3;

// ---------------------------------------------------------------------------
// The parity report
// ---------------------------------------------------------------------------

/// The last run of the parity report: what every capability answered, and every
/// answer that disagrees with [`DIVERGENCES`](crcbl_hal::DIVERGENCES).
///
/// **The browser counterpart of `the_parity_report_matches_the_reviewed_divergence_list`**
/// in `crates/crcbl/tests/hal_seam_e2e.rs`. That test is a native binary and
/// this backend runs in a browser, so every [`Support`](crcbl_hal::Support) answer
/// [`WebGpuDevice`] gives is a declaration nothing
/// holds it to — the browser gate's other groups drive the writer and the
/// replayer and never construct a [`Device`] at all. This is
/// what constructs one and reads its whole matrix.
#[derive(Debug)]
pub(super) struct ParityReport {
    /// One of the `PARITY_*` codes.
    state: u32,
    /// How many capabilities were walked — [`Capability::ALL`]'s length once the
    /// report has run, and `0` when it has not. The vacuity guard: a report that
    /// walked nothing agrees with everything.
    checked: u32,
    /// How many of those were **settled** — every verdict except
    /// [`ParityVerdict::UnprovableHere`], which is a device that withheld the
    /// gate and so a run that learnt nothing. See [`Probe::run_parity`] for why
    /// the two differ here and not in the native suite.
    held: u32,
    /// The whole matrix, one `Capability=verdict` token per capability separated
    /// by spaces, so a CI log carries the report on one line rather than only the
    /// verdict.
    report: String,
    /// The disagreements, one per line, in [`Capability::ALL`] order. Empty when
    /// [`state`](Self::state) is [`PARITY_MATCHED`].
    failures: String,
}

impl ParityReport {
    /// A report nothing has run yet.
    pub(super) const fn new() -> Self {
        Self {
            state: PARITY_UNASKED,
            checked: 0,
            held: 0,
            report: String::new(),
            failures: String::new(),
        }
    }
}

impl Probe {
    /// Walk a real [`WebGpuDevice`]'s whole
    /// [`supports`](crcbl_hal::Device::supports) matrix and hold every answer
    /// against [`DIVERGENCES`](crcbl_hal::DIVERGENCES), in every direction
    /// [`parity_verdict`] distinguishes.
    ///
    /// **`the_parity_report_matches_the_reviewed_divergence_list` in
    /// `crates/crcbl/tests/hal_seam_e2e.rs`, in a browser.** The rule is
    /// [`parity_verdict`]'s and so is that test's: a
    /// [`Support::No`](crcbl_hal::Support::No) needs a row on every device, a
    /// [`Support::Yes`](crcbl_hal::Support::Yes) for a listed pair means the row
    /// is stale, and a
    /// [`Support::NotOnThisDevice`](crcbl_hal::Support::NotOnThisDevice) is
    /// excused only when the device really did withhold the gate.
    ///
    /// # Why this exists at all
    ///
    /// Every `supports` answer this backend gives is a declaration nothing holds
    /// it to. The native seam suite is a native binary and this backend runs in a
    /// browser; the browser gate's other groups drive
    /// [`StreamWriter`](crate::StreamWriter) and the
    /// replayer and never construct a [`Device`]. This is what
    /// constructs one and reads its whole matrix.
    ///
    /// # The device is real; its channel is not, and does not need to be
    ///
    /// [`supports`](crcbl_hal::Device::supports) reads
    /// [`DeviceCaps::features`](crcbl_hal::DeviceCaps) and encodes nothing, so
    /// the device is built around [`opened`](Self::opened) — **the caps the
    /// browser reported for the device this page actually opened** — over a
    /// [`SharedChannel::new`] that is never installed and never written to. That
    /// is what makes this report safe to run at any point in the page's order: it
    /// puts no command on the stream, registers no wait and drains nothing, so it
    /// can neither be stranded by work queued ahead of it nor strand anything
    /// behind it. Taking the page's own channel would need a [`SharedChannel`]
    /// built from the probe's [`Rc`](std::rc::Rc), which exists only on `wasm32` — a one-sided
    /// `cfg` for a channel no call here would touch.
    ///
    /// # What this device can and cannot settle
    ///
    /// [`probe_device_desc`](crate::probe::probe_device_desc) asks for **one optional feature**, so the
    /// capabilities whose answers come from
    /// [`Support::granted`](crcbl_hal::Support::granted) are
    /// [`UnprovableHere`](ParityVerdict::UnprovableHere) on this page — with the
    /// one exception of `TimestampQuery` on a browser that has
    /// `timestamp-query`, which this device does ask for. Everywhere else the
    /// device withheld the gate, and a run that cannot answer is not a pass.
    /// [`held`](ParityReport::held) is the count that *was* settled, beside
    /// [`checked`](ParityReport::checked), so a report cannot look complete by
    /// being empty. Every other capability — every `Support::No` and every
    /// `Support::Yes` — is held here exactly as the native suite holds it.
    pub(super) fn run_parity(&mut self) -> u32 {
        let Some(caps) = self.opened() else {
            self.parity = ParityReport::new();
            self.parity.state = PARITY_NO_DEVICE;
            return PARITY_NO_DEVICE;
        };
        // No surface reaches this device: the parity run asks capabilities and
        // configures no swapchain, so a canvas query has nothing to answer.
        let surfaces = Arc::new(SurfaceTable::new(Err(
            "the parity device presents to no surface".to_string(),
        )));
        let device = WebGpuDevice::new(SharedChannel::new(), caps, HandlePool::new(), surfaces);
        // Read off the device rather than written here: a report that named the
        // backend itself would go on agreeing with the list after the device
        // started answering as something else.
        let backend = device.backend();
        let features = device.caps().features;

        let mut report = String::new();
        let mut failures = String::new();
        let mut checked: u32 = 0;
        let mut held: u32 = 0;
        for capability in Capability::ALL {
            let declared = device.supports(*capability);
            let verdict = parity_verdict(*capability, backend, declared, features);
            let why = declared.reason().unwrap_or("no reason given");
            checked = checked.saturating_add(1);
            if !report.is_empty() {
                report.push(' ');
            }
            report.push_str(capability.name());
            match verdict {
                // The stale direction, and the one `parity_verdict` cannot answer
                // on its own: it reports that the backend performs the capability,
                // and whether that contradicts a row is this report's question.
                ParityVerdict::Supported => {
                    held = held.saturating_add(1);
                    match divergence(*capability, backend) {
                        Some(entry) => {
                            report.push_str("=yes:STALE-ROW");
                            let _ = writeln!(
                                failures,
                                "{capability}: DIVERGENCES says {backend} lacks it — {} — and this \
                                 device has it. Delete the entry.",
                                entry.why
                            );
                        }
                        None => report.push_str("=yes"),
                    }
                }
                ParityVerdict::Reviewed(_) => {
                    held = held.saturating_add(1);
                    report.push_str("=no:reviewed");
                }
                // Not a failure and not a pass: this device withheld the gate, so
                // the run learnt nothing about the backend. Counted out of `held`
                // rather than folded into the greens.
                ParityVerdict::UnprovableHere(_) => report.push_str("=unprovable-here"),
                ParityVerdict::Unreviewed => {
                    held = held.saturating_add(1);
                    report.push_str("=no:UNREVIEWED");
                    let _ = writeln!(
                        failures,
                        "{capability}: {backend} refuses it ({why}) and no DIVERGENCES entry says \
                         why. Add one with the reason, or fix the backend.",
                    );
                }
                ParityVerdict::FalseDeviceGate => {
                    held = held.saturating_add(1);
                    report.push_str("=no:FALSE-DEVICE-GATE");
                    let _ = writeln!(
                        failures,
                        "{capability}: {backend} blamed this device ({why}), but the device \
                         withheld nothing — the capability's gate is {:?} and this device reports \
                         {:?}. Declare Support::No with a reason and add a DIVERGENCES row, or fix \
                         the backend.",
                        capability.gating_feature(),
                        features
                    );
                }
            }
        }

        let state = if failures.is_empty() {
            PARITY_MATCHED
        } else {
            PARITY_MISMATCHED
        };
        self.parity = ParityReport {
            state,
            checked,
            held,
            report,
            failures,
        };
        state
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Run the parity report against the device the browser opened, and answer
    /// one of the `PARITY_*` codes.
    ///
    /// **THE ONE EXPORT HERE THAT ASKS THE BROWSER NOTHING.** Every other probe
    /// puts a command on the stream and waits; this one builds a
    /// [`WebGpuDevice`](crate::hal::WebGpuDevice) around the caps that already
    /// came back, walks its whole
    /// [`supports`](crcbl_hal::Device::supports) matrix and compares it with
    /// [`DIVERGENCES`](crcbl_hal::DIVERGENCES) — so it is one call with no `poll`
    /// and no `state` beside it, the way `__crcbl_web_gpu_probe_surface` is one
    /// call for its own reason. It
    /// neither drains nor encodes, so calling it disturbs no probe in flight.
    ///
    /// [`super::PARITY_NO_DEVICE`] when nothing has opened yet, which is ordering
    /// rather than failure — wait for [`__crcbl_web_gpu_probe_device_state`](crate::probe::shim::__crcbl_web_gpu_probe_device_state) to
    /// answer [`DEVICE_OPENED`](crate::probe::DEVICE_OPENED). **Allocates**, so any view onto wasm
    /// memory is built after it rather than before.
    ///
    /// Calling it twice reports twice: the report is rebuilt from the device's
    /// current caps each time and replaces the last one.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.run_parity(),
            Err(_) => super::PARITY_UNASKED,
        })
    }

    /// How many capabilities the last [`__crcbl_web_gpu_probe_parity`] walked —
    /// [`Capability::ALL`](crcbl_hal::Capability::ALL)'s length once it has run,
    /// and `0` when it has not.
    ///
    /// **The vacuity guard, and the reason it is exported at all**: a report that
    /// walked nothing agrees with every list there is, so the gate asserts this
    /// against the matrix it received rather than trusting a green verdict.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_checked() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.checked,
            Err(_) => 0,
        })
    }

    /// How many of those were **settled** rather than left unprovable by a
    /// device that withheld the capability's gating feature. Allocates nothing.
    ///
    /// Lower than [`__crcbl_web_gpu_probe_parity_checked`] here and equal to it
    /// in the native suite, because the device this probe opens asks for nothing
    /// optional — the [module docs](crate::probe#the-device-this-asks-for-and-why-it-asks-for-so-little)
    /// say why it asks for so little.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_held() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.held,
            Err(_) => 0,
        })
    }

    /// Where the matrix belonging to the last [`__crcbl_web_gpu_probe_parity`]
    /// starts — one `Capability=verdict` token per capability, space separated.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_report_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.report.as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that matrix is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_report_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.parity.report.len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the disagreements start — one per line, empty when the last
    /// [`__crcbl_web_gpu_probe_parity`] answered
    /// [`super::PARITY_MATCHED`]. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_failures_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.failures.as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that text is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_failures_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.parity.failures.len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
