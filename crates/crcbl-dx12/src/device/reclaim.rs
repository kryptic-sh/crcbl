//! The device fence: what it is signalled with and waited on, and the
//! release of what was parked until the GPU passed it.

use std::time::Duration;

use crcbl_hal::HalError;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D12::ID3D12Fence;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::PCWSTR;

use super::{DeviceInner, DeviceState};
use crate::{debug, present, sync};

#[cfg(doc)]
use crcbl_hal::Device;

impl DeviceInner {
    /// Reserves the next fence value and signals it on the queue.
    ///
    /// The reservation and the signal happen together under `state`, so the
    /// queue receives the signals in increasing order — see
    /// [`DeviceState::next_fence_value`] for the deadlock the lock rules out.
    ///
    /// **The value is committed whether or not `Signal` succeeded**, and the
    /// caller parks against it either way: a fence that will never reach a value
    /// leaks whatever was parked at it, which on a lost device is the right
    /// trade against releasing memory the driver may still be reading.
    pub(super) fn signal(&self, state: &mut DeviceState) -> Result<u64, HalError> {
        state.next_fence_value += 1;
        let value = state.next_fence_value;
        // SAFETY: `queue` and `fence` are live interfaces this device owns,
        // created together in `open`. `Signal` takes the fence by reference and
        // a scalar.
        unsafe { self.queue.Signal(&self.fence, value) }.map_err(|error| {
            HalError::DeviceLost(format!(
                "ID3D12CommandQueue::Signal failed: {error}{}",
                debug::diagnosis(&self.raw)
            ))
        })?;
        Ok(value)
    }

    /// Blocks until the device fence has reached `value`.
    ///
    /// The unbounded form, for the two callers that have nothing to time out
    /// against: [`Device::wait_idle`] and this struct's `Drop`. `Duration::MAX`
    /// is not literally forever — see [`present::timeout_millis`] — so a wait
    /// that outlives its clamp arrives here as the same `DeviceLost` a fence
    /// short of its value would, which is the honest reading of a queue that
    /// has not moved in seven weeks.
    pub(super) fn wait_for(&self, value: u64) -> Result<(), HalError> {
        if self.wait_fence_until(&self.fence, value, Duration::MAX)? {
            // A removed device's fence reads `UINT64_MAX`, which satisfies the
            // wait at once; only the bound can tell that from finished work.
            self.completed(&self.state())?;
            return Ok(());
        }
        Err(HalError::DeviceLost(format!(
            "the wait for fence value {value} timed out at its ceiling{}",
            debug::diagnosis(&self.raw)
        )))
    }

    /// Blocks until `fence` has reached `value`, or until `timeout` elapses.
    ///
    /// `Ok(false)` is the timeout, which is a normal outcome the seam's
    /// [`Device::wait_semaphores`] contract names explicitly; every other way of
    /// not reaching the value is an error.
    ///
    /// # The wait uses a real event, and checks that it waited
    ///
    /// `SetEventOnCompletion` accepts a null handle and is documented to block
    /// until the value is reached, which would be less code. The event is used
    /// anyway because it is the version that can be *checked*:
    /// `WaitForSingleObject` reports which way it returned, so a wait that did
    /// not happen is an `Err` here rather than a wait that silently does not
    /// wait — and a silent one is worse than none, because it would be trusted
    /// at shutdown. A null handle also cannot express a timeout at all.
    ///
    /// The event is created and closed inside the call rather than kept on the
    /// device. Two reasons, and the first is enough: an auto-reset event shared
    /// between two concurrent waiters lets one consume the other's signal, and a
    /// Win32 `HANDLE` is a raw pointer that `windows-rs` declares neither `Send`
    /// nor `Sync`, so storing one would cost the `device` module the marker
    /// impl it otherwise does not need. `wgpu-hal`'s `dx12` backend creates and drops
    /// one per timed wait for the same reasons.
    pub(super) fn wait_fence_until(
        &self,
        fence: &ID3D12Fence,
        value: u64,
        timeout: Duration,
    ) -> Result<bool, HalError> {
        // SAFETY: `fence` is a live interface this device created, and
        // `GetCompletedValue` reads no pointer of ours.
        if unsafe { fence.GetCompletedValue() } >= value {
            return Ok(true);
        }
        // SAFETY: no security attributes, auto-reset, initially unsignalled,
        // unnamed. Every argument is a scalar or a null pointer the API
        // documents as optional.
        let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|error| HalError::DeviceLost(format!("CreateEventW failed: {error}")))?;
        // SAFETY: `event` is the handle just created and `fence` is live. The
        // runtime signals the event when the fence reaches the value, including
        // immediately if it already has.
        let armed = unsafe { fence.SetEventOnCompletion(value, event) };
        let waited = if armed.is_ok() {
            // SAFETY: `event` is a live event handle owned by this call.
            Some(unsafe { WaitForSingleObject(event, present::timeout_millis(timeout)) })
        } else {
            None
        };
        // SAFETY: `event` is this call's handle and is not used again. Closed on
        // both paths, so a failed `SetEventOnCompletion` leaks nothing.
        if let Err(error) = unsafe { CloseHandle(event) } {
            crcbl_core::log::debug!("crcbl-dx12: could not close a fence wait event: {error}");
        }
        armed.map_err(|error| {
            HalError::DeviceLost(format!(
                "SetEventOnCompletion failed: {error}{}",
                debug::diagnosis(&self.raw)
            ))
        })?;
        if waited == Some(WAIT_TIMEOUT) {
            return Ok(false);
        }
        if waited != Some(WAIT_OBJECT_0) {
            return Err(HalError::DeviceLost(format!(
                "waiting for fence value {value} returned {waited:?} rather than WAIT_OBJECT_0"
            )));
        }
        // SAFETY: as above.
        let completed = unsafe { fence.GetCompletedValue() };
        if completed < value {
            // The shape a device removed mid-submission takes: the wait is
            // satisfied because the runtime abandoned the fence, not because
            // the work finished. `diagnosis` is what separates that from a
            // fence this crate mis-signalled.
            return Err(HalError::DeviceLost(format!(
                "the wait returned with the fence at {completed}, short of {value}{}",
                debug::diagnosis(&self.raw)
            )));
        }
        Ok(true)
    }

    /// What the GPU has finished, refused as a removed device when the fence
    /// reads a value no signal issued — see [`sync::fence_reading`].
    ///
    /// Takes the state lock's guard because the bound is
    /// [`DeviceState::next_fence_value`], which [`Self::signal`] raises before
    /// issuing each `Signal`, under that lock. A copy of it taken earlier can
    /// be behind a value the fence has since reached, and a live device would
    /// read as a removed one.
    pub(super) fn completed(&self, state: &DeviceState) -> Result<u64, HalError> {
        // SAFETY: `fence` is live and `GetCompletedValue` reads no pointer of
        // ours and returns a `u64` by value.
        let reached = unsafe { self.fence.GetCompletedValue() };
        sync::fence_reading(reached, state.next_fence_value, || {
            debug::diagnosis(&self.raw)
        })
    }

    /// Releases everything the fence has passed. See [`crate::retire`].
    ///
    /// A reading refused as a removed device releases nothing: the caller of
    /// whichever call swept learns of the removal from its own fence read, so
    /// this logs and returns, and what is parked stays parked rather than
    /// being freed on the word of a fence nothing signalled.
    pub(super) fn poll_retire(&self, state: &mut DeviceState) {
        match self.completed(state) {
            Ok(completed) => state.retire.retire(completed),
            Err(error) => crcbl_core::log::error!(
                "crcbl-dx12: reading the device fence failed ({error}); {} payload(s) stay parked \
                 and nothing will be released until it succeeds",
                state.retire.pending()
            ),
        }
    }
}
