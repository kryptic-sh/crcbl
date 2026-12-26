//! Semaphores, and the CPU-side reads and waits on them.

use std::time::{Duration, Instant};

use crcbl_hal::{BackendKind, Features, HalError, SemaphoreDesc, SemaphoreHandle, SemaphoreKind};
use windows::Win32::Graphics::Direct3D12::{D3D12_FENCE_FLAG_NONE, ID3D12Fence};

use super::{DeviceInner, Dx12Device, Retired, SemaphoreEntry, label_object};
use crate::{debug, handle, sync};

impl SemaphoreEntry {
    /// Whether this is a timeline, which is the half with a CPU-visible value.
    pub(super) const fn is_timeline(&self) -> bool {
        matches!(self.kind, SemaphoreKind::Timeline { .. })
    }
}

impl DeviceInner {
    /// What a timeline semaphore has reached, refused as a removed device when
    /// it reads a value no signal issued — see [`sync::fence_reading`].
    ///
    /// `entry` is borrowed from the locked state, which is what makes
    /// [`SemaphoreEntry::submitted`] a bound: every path that signals the fence
    /// records the value under that lock.
    pub(super) fn semaphore_reached(&self, entry: &SemaphoreEntry) -> Result<u64, HalError> {
        // SAFETY: `raw` is a live fence this device created, and
        // `GetCompletedValue` reads no pointer of ours and returns a `u64` by
        // value.
        let reached = unsafe { entry.raw.GetCompletedValue() };
        sync::fence_reading(reached, entry.submitted, || debug::diagnosis(&self.raw))
    }
}

impl Dx12Device {
    pub(super) fn create_semaphore_impl(
        &self,
        desc: &SemaphoreDesc<'_>,
    ) -> Result<SemaphoreHandle, HalError> {
        // **The declaration has to be true.** `supports` answers the timeline
        // rows through `Features::TIMELINE_SEMAPHORE`, and `ID3D12Fence` is core
        // D3D12 — so without this check a device opened without the feature
        // declares timelines unsupported and then builds one anyway. The same
        // inconsistency was found and fixed on `crcbl-vk` by running the seam
        // suite with `CRCBL_SEAM_WITHHOLD=all`, which `ci.yml`'s `dx12-e2e`
        // job runs against this backend too.
        if matches!(desc.kind, SemaphoreKind::Timeline { .. })
            && !self
                .inner
                .caps
                .features
                .contains(Features::TIMELINE_SEMAPHORE)
        {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "a timeline semaphore on a device opened without Features::TIMELINE_SEMAPHORE",
            });
        }
        let initial = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => initial_value,
            // A binary semaphore's counter is private to this crate, so it
            // starts at zero and the first signal is one.
            SemaphoreKind::Binary => 0,
        };
        // SAFETY: `raw` is this device's live interface. `CreateFence` takes
        // only scalars and writes the interface it returns.
        let raw: ID3D12Fence =
            unsafe { self.inner.raw.CreateFence(initial, D3D12_FENCE_FLAG_NONE) }.map_err(
                |error| {
                    HalError::Backend(format!(
                        "CreateFence failed for a semaphore: {error}{}",
                        debug::diagnosis(&self.inner.raw)
                    ))
                },
            )?;
        if let Some(label) = desc.label {
            label_object(&raw, label);
        }
        let handle = self.state().semaphores.insert(SemaphoreEntry {
            owner: self.inner.owner.id,
            raw,
            kind: desc.kind,
            submitted: initial,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn destroy_semaphore_impl(&self, semaphore: SemaphoreHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.semaphores, semaphore, self.inner.owner)
        else {
            return;
        };
        let at = state.next_fence_value;
        state
            .retire
            .park(at, Retired::Semaphore { _raw: entry.raw });
        self.inner.poll_retire(&mut state);
    }

    pub(super) fn semaphore_value_impl(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        let state = self.state();
        let entry = handle::lookup(&state.semaphores, "semaphore", semaphore, self.inner.owner)?;
        if !entry.is_timeline() {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "a binary semaphore has no value to read",
            });
        }
        self.inner.semaphore_reached(entry)
    }

    pub(super) fn signal_semaphore_impl(
        &self,
        semaphore: SemaphoreHandle,
        value: u64,
    ) -> Result<(), HalError> {
        let mut state = self.state();
        let entry = handle::lookup(&state.semaphores, "semaphore", semaphore, self.inner.owner)?;
        if !entry.is_timeline() {
            return Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what: "a binary semaphore has no value to signal; its counter is crcbl-dx12's own \
                       bookkeeping, driven one integer at a time by the submissions that use it",
            });
        }
        let signalled = sync::signal_value(true, entry.submitted, value)?;
        let fence = entry.raw.clone();
        // SAFETY: `fence` is a live fence this device created, and `Signal`
        // takes it and a `u64` by value.
        unsafe { fence.Signal(signalled) }.map_err(|error| {
            HalError::DeviceLost(format!(
                "ID3D12Fence::Signal failed for a semaphore: {error}{}",
                debug::diagnosis(&self.inner.raw)
            ))
        })?;
        handle::lookup_mut(
            &mut state.semaphores,
            "semaphore",
            semaphore,
            self.inner.owner,
        )?
        .submitted = signalled;
        Ok(())
    }

    pub(super) fn wait_semaphores_impl(
        &self,
        waits: &[crcbl_hal::SemaphoreWait],
        timeout_ns: u64,
    ) -> Result<bool, HalError> {
        if waits.is_empty() {
            return Ok(true);
        }
        let mut fences = Vec::with_capacity(waits.len());
        {
            let state = self.state();
            for wait in waits {
                let entry = handle::lookup(
                    &state.semaphores,
                    "semaphore",
                    wait.semaphore,
                    self.inner.owner,
                )?;
                if !entry.is_timeline() {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Dx12,
                        what: "a binary semaphore cannot be waited on from the CPU",
                    });
                }
                fences.push((entry.raw.clone(), wait.value));
            }
        }
        // The lock is released before blocking: holding it across a wait would
        // deadlock against the very submission that is going to signal.
        let start = Instant::now();
        for (fence, value) in fences {
            let remaining = Duration::from_nanos(
                timeout_ns
                    .saturating_sub(u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)),
            );
            if !self.inner.wait_fence_until(&fence, value, remaining)? {
                return Ok(false);
            }
        }
        // A removed device reads `UINT64_MAX` on every fence it made, which
        // satisfies each wait above at once. The device fence is the one whose
        // bound is always to hand — a semaphore destroyed during the wait has
        // none left to look up — so it is the one asked.
        self.inner.completed(&self.state())?;
        Ok(true)
    }
}
