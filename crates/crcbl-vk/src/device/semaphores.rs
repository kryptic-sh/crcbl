//! Semaphores: their values, signals and waits.

use ash::vk;
use crcbl_hal::{
    BackendKind, Features, HalError, SemaphoreDesc, SemaphoreHandle, SemaphoreKind, SemaphoreWait,
};

use crate::conv;
use crate::handle::{local_handle, lookup, take_owned};

use super::{SemaphoreEntry, Trash, VkDevice, not_yet};

impl VkDevice {
    pub(super) fn create_semaphore_impl(
        &self,
        desc: &SemaphoreDesc<'_>,
    ) -> Result<SemaphoreHandle, HalError> {
        let timeline = matches!(desc.kind, SemaphoreKind::Timeline { .. });
        // **The declaration has to be true, and until now it was not.** `supports`
        // answers `Capability::TimelineSemaphore` through `Features::TIMELINE_SEMAPHORE`,
        // so a device opened without it declares timelines unsupported — and this
        // call built one anyway, because `vkCreateSemaphore` with a
        // `TIMELINE` type does not consult what the device was opened with.
        //
        // Found by running the seam suite with `CRCBL_SEAM_WITHHOLD=all`, which
        // is the only configuration where the two disagree: every device CI
        // opens has the feature, so the wide run cannot reach this.
        if timeline
            && !self
                .inner
                .caps
                .features
                .contains(Features::TIMELINE_SEMAPHORE)
        {
            return Err(not_yet(
                "a timeline semaphore on a device opened without Features::TIMELINE_SEMAPHORE",
            ));
        }
        let initial = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => initial_value,
            SemaphoreKind::Binary => 0,
        };
        let mut type_info = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(if timeline {
                vk::SemaphoreType::TIMELINE
            } else {
                vk::SemaphoreType::BINARY
            })
            .initial_value(initial);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut type_info);
        // SAFETY: `info` borrows only locals that outlive the call.
        let raw = unsafe { self.inner.raw.create_semaphore(&info, None) }
            .map_err(|error| conv::hal_error("vkCreateSemaphore", error))?;
        self.inner.set_object_name(raw, desc.label);
        Ok(self
            .inner
            .stamp(self.inner.state().semaphores.insert(SemaphoreEntry {
                owner: self.inner.id,
                raw,
                timeline,
                swapchain_owned: false,
            })))
    }

    pub(super) fn destroy_semaphore_impl(&self, semaphore: SemaphoreHandle) {
        let mut state = self.inner.state();
        // A swapchain's semaphores are handed out through `AcquiredFrame` and
        // are the swapchain's to destroy; a caller passing one here gets the
        // handle removed and nothing else, rather than a dangling swapchain.
        if local_handle("semaphore", semaphore, &self.inner)
            .ok()
            .and_then(|local| state.semaphores.get(local))
            .is_some_and(|entry| entry.swapchain_owned)
        {
            return;
        }
        let Some(entry) = take_owned(&mut state.semaphores, semaphore, &self.inner) else {
            return;
        };
        self.inner.park(&mut state, Trash::Semaphore(entry.raw));
    }

    pub(super) fn semaphore_value_impl(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        let state = self.inner.state();
        let entry = lookup(&state.semaphores, "semaphore", semaphore, &self.inner)?;
        if !entry.timeline {
            return Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "a binary semaphore has no value to read",
            });
        }
        // SAFETY: `entry.raw` is a live timeline semaphore of this device.
        let reached = unsafe { self.inner.raw.get_semaphore_counter_value(entry.raw) }
            .map_err(|error| conv::hal_error("vkGetSemaphoreCounterValue", error))?;
        // This backend does not track a caller's highest signal, so the
        // caller's value cannot be bounded; the retire timeline, which a lost
        // device reads past its last submission, can.
        self.inner.retired(&state)?;
        Ok(reached)
    }

    pub(super) fn signal_semaphore_impl(
        &self,
        semaphore: SemaphoreHandle,
        value: u64,
    ) -> Result<(), HalError> {
        let state = self.inner.state();
        let entry = lookup(&state.semaphores, "semaphore", semaphore, &self.inner)?;
        if !entry.timeline {
            return Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "a binary semaphore has no value to signal",
            });
        }
        // SAFETY: `entry.raw` is a live timeline semaphore of this device.
        let held = unsafe { self.inner.raw.get_semaphore_counter_value(entry.raw) }
            .map_err(|error| conv::hal_error("vkGetSemaphoreCounterValue", error))?;
        if value <= held {
            return Err(HalError::InvalidDescriptor(format!(
                "a timeline semaphore signalled with {value} already holds {held}; a timeline only \
                 moves forwards and a waiter on the higher value would never wake"
            )));
        }
        let info = vk::SemaphoreSignalInfo::default()
            .semaphore(entry.raw)
            .value(value);
        // SAFETY: `info` borrows only locals that outlive the call and names a
        // live timeline semaphore of this device.
        unsafe { self.inner.raw.signal_semaphore(&info) }
            .map_err(|error| conv::hal_error("vkSignalSemaphore", error))
    }

    pub(super) fn wait_semaphores_impl(
        &self,
        waits: &[SemaphoreWait],
        timeout_ns: u64,
    ) -> Result<bool, HalError> {
        if waits.is_empty() {
            return Ok(true);
        }
        let mut state = self.inner.state();
        let mut semaphores = Vec::with_capacity(waits.len());
        let mut values = Vec::with_capacity(waits.len());
        for wait in waits {
            let entry = lookup(&state.semaphores, "semaphore", wait.semaphore, &self.inner)?;
            if !entry.timeline {
                return Err(HalError::Unsupported {
                    backend: BackendKind::Vulkan,
                    what: "a binary semaphore cannot be waited on from the CPU",
                });
            }
            semaphores.push(entry.raw);
            values.push(wait.value);
        }
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        // SAFETY: both arrays are the same length and name live timeline
        // semaphores of this device.
        let result = unsafe { self.inner.raw.wait_semaphores(&info, timeout_ns) };
        match result {
            Ok(()) => {
                // A lost device's timelines have read as `u64::MAX` with
                // `VK_SUCCESS`, which would satisfy any wait, so the retire
                // timeline is asked, as `semaphore_value` does.
                self.inner.retired(&state)?;
                // A satisfied wait is the cheapest possible moment to free what
                // the GPU has finished with.
                self.inner.poll_retire(&mut state);
                Ok(true)
            }
            // Not an error: a frame-pacing poll times out routinely.
            Err(vk::Result::TIMEOUT) => Ok(false),
            Err(error) => Err(conv::hal_error("vkWaitSemaphores", error)),
        }
    }
}
