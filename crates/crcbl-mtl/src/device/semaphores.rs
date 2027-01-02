//! Semaphores, and the CPU-side reads and waits on them.

use std::collections::VecDeque;
use std::sync::PoisonError;
use std::time::{
    Duration,
    Instant,
};

use crcbl_hal::{
    BackendKind,
    Features,
    HalError,
    SemaphoreDesc,
    SemaphoreHandle,
    SemaphoreKind,
    SemaphoreWait,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLCommandBuffer,
    MTLCommandBufferStatus,
    MTLDevice,
    MTLEvent,
    MTLSharedEvent,
};

#[cfg(doc)]
use crcbl_hal::{
    Device,
    PresentInfo,
};

use crate::handle::{
    local_handle,
    lookup,
    lookup_mut,
    take_owned,
};

use super::{
    DeviceInner,
    DeviceState,
    MetalDevice,
    ResolvedWait,
    SemaphoreEntry,
    not_yet,
};

impl SemaphoreEntry {
    /// The value a timeline has reached, as the CPU may act on it: the
    /// event's `signaledValue`, held below any value whose command buffer is
    /// not yet complete.
    ///
    /// `encodeSignalEvent:value:` fires when the GPU reaches it, which can be
    /// before the command buffer carrying it reports
    /// `MTLCommandBufferStatusCompleted`. The seam's timeline is "signalled on
    /// completion", and Apple's paravirtual device holds us to it: touching a
    /// texture that buffer used in the gap fails
    /// `commandBuffer.status == MTLCommandBufferStatusCompleted` in
    /// `-[AppleParavirtTexture uniqueIdentifier]`, which `crcbl::mesh_e2e`
    /// hit once a presenter retired its frames on a timeline. A failed buffer
    /// counts as finished: reporting the failure is `DeviceState::in_flight`'s
    /// job, not this one's.
    pub(super) fn reached(&mut self, shared: &ProtocolObject<dyn MTLSharedEvent>) -> u64 {
        while self.signalling.front().is_some_and(|pending| {
            matches!(
                pending.command_buffer.status(),
                MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
            )
        }) {
            self.signalling.pop_front();
        }
        let signalled = shared.signaledValue();
        match self.signalling.front() {
            Some(pending) => signalled.min(pending.value.saturating_sub(1)),
            None => signalled,
        }
    }
}

impl core::fmt::Debug for SemaphoreEntry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SemaphoreEntry")
            .field("timeline", &self.shared.is_some())
            .field("encoded", &self.encoded)
            .finish_non_exhaustive()
    }
}

impl DeviceInner {
    /// The event a GPU-side wait on `handle` has to encode, and the value.
    ///
    /// **The value is the highest one *encoded* onto the semaphore**, whichever
    /// kind it is, and that is not a shortcut for a timeline: the only caller is
    /// [`Device::present`], and [`PresentInfo::waits`] carries handles with no
    /// values beside them, so "everything signalled onto this so far" is the
    /// only thing the seam can be asking for. [`Device::submit`] takes its
    /// values from the caller instead and does its own monotonicity check; this
    /// is deliberately not that path.
    pub(crate) fn semaphore_wait(
        &self,
        state: &DeviceState,
        handle: SemaphoreHandle,
    ) -> Result<ResolvedWait, HalError> {
        let entry = lookup(&state.semaphores, "semaphore", handle, self)?;
        Ok((entry.raw.clone(), entry.encoded))
    }
}

impl MetalDevice {
    pub(super) fn create_semaphore_impl(
        &self,
        desc: &SemaphoreDesc<'_>,
    ) -> Result<SemaphoreHandle, HalError> {
        // **The declaration has to be true.** `supports` answers the timeline
        // rows through `Features::TIMELINE_SEMAPHORE`, and `MTLSharedEvent` is
        // core Metal — so without this check a device opened without the feature
        // declares timelines unsupported and then builds one anyway. The same
        // inconsistency was found and fixed on `crcbl-vk` by running the seam
        // suite with `CRCBL_SEAM_WITHHOLD=all`; this backend is held to it by
        // the same step on its own CI job.
        if matches!(desc.kind, SemaphoreKind::Timeline { .. })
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
        let label = desc.label.map(NSString::from_str);
        let (raw, shared) = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => {
                let Some(shared) = self.inner.raw.newSharedEvent() else {
                    return Err(HalError::Backend(
                        "MTLDevice::newSharedEvent returned nil".to_string(),
                    ));
                };
                shared.setSignaledValue(initial_value);
                if let Some(label) = label.as_deref() {
                    shared.setLabel(Some(label));
                }
                let raw: Retained<ProtocolObject<dyn MTLEvent>> =
                    ProtocolObject::from_retained(shared.clone());
                (raw, Some(shared))
            }
            SemaphoreKind::Binary => {
                let Some(raw) = self.inner.raw.newEvent() else {
                    return Err(HalError::Backend(
                        "MTLDevice::newEvent returned nil".to_string(),
                    ));
                };
                if let Some(label) = label.as_deref() {
                    raw.setLabel(Some(label));
                }
                (raw, None)
            }
        };
        let encoded = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => initial_value,
            SemaphoreKind::Binary => 0,
        };
        let handle = self.state().semaphores.insert(SemaphoreEntry {
            owner: self.inner.id,
            raw,
            shared,
            encoded,
            signalling: VecDeque::new(),
        });
        Ok(self.stamp(handle))
    }

    pub(super) fn destroy_semaphore_impl(&self, semaphore: SemaphoreHandle) {
        // No deletion queue, for the reason `device.rs`'s module docs give:
        // an `MTLCommandBuffer` retains every object it references, so an
        // event a committed submission still has to signal outlives this call
        // by itself.
        let mut state = self.state();
        // The gate can no longer be signalled, so the held work never runs.
        // Releasing it instead would run it with the gate shut.
        if state.held.waits_on(semaphore) {
            crcbl_core::log::error!(
                "crcbl-mtl: a semaphore was destroyed while a submission waits for the host to \
                 signal it; that submission and everything submitted after it will never run"
            );
        }
        take_owned(&mut state.semaphores, semaphore, &*self.inner);
    }

    pub(super) fn semaphore_value_impl(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        let mut state = self.state();
        let entry = lookup_mut(&mut state.semaphores, "semaphore", semaphore, &*self.inner)?;
        let Some(shared) = entry.shared.clone() else {
            return Err(HalError::Unsupported {
                backend: BackendKind::Metal,
                what: "a binary semaphore has no value to read",
            });
        };
        Ok(entry.reached(&shared))
    }

    pub(super) fn signal_semaphore_impl(
        &self,
        semaphore: SemaphoreHandle,
        value: u64,
    ) -> Result<(), HalError> {
        let mut state = self.state();
        let entry = lookup_mut(&mut state.semaphores, "semaphore", semaphore, &*self.inner)?;
        let Some(shared) = entry.shared.clone() else {
            return Err(HalError::Unsupported {
                backend: BackendKind::Metal,
                what: "a binary semaphore has no value to signal; it is an MTLEvent driven one \
                       integer at a time by the submissions that use it",
            });
        };
        // Drops the completed signals, so the front one is still pending.
        entry.reached(&shared);
        let floor = entry.encoded;
        let first_pending = entry
            .signalling
            .front()
            .map(|pending| (pending.value, pending.ticket));
        if !state
            .held
            .host_may_signal(value, floor, shared.signaledValue(), first_pending)
        {
            return Err(HalError::InvalidDescriptor(format!(
                "a timeline semaphore signalled with {value} has already been signalled, or \
                 submitted to be, with {floor}, and {value} is not between its value and a signal \
                 that held work keeps from firing; MTLSharedEvent values are monotonic and a \
                 waiter on the higher value would never wake"
            )));
        }
        shared.setSignaledValue(value);
        let local = local_handle::<SemaphoreEntry, _>("semaphore", semaphore, &*self.inner)?;
        if let Some(entry) = state.semaphores.get_mut(local) {
            // A value below a pending signal leaves the floor where it was.
            entry.encoded = floor.max(value);
        }
        // Under the same lock as the value, so that no submission can see the
        // new floor, skip the hold and be committed ahead of one this opens.
        let released = state.held.open(semaphore, value);
        if !released.is_empty() {
            for command_buffer in released.into_iter().flatten() {
                command_buffer.commit();
                state.track(command_buffer);
            }
            self.inner.released.notify_all();
        }
        Ok(())
    }

    pub(super) fn wait_semaphores_impl(
        &self,
        waits: &[SemaphoreWait],
        timeout_ns: u64,
    ) -> Result<bool, HalError> {
        if waits.is_empty() {
            return Ok(true);
        }
        let mut events = Vec::with_capacity(waits.len());
        {
            let state = self.state();
            for wait in waits {
                let entry = lookup(&state.semaphores, "semaphore", wait.semaphore, &*self.inner)?;
                let Some(shared) = entry.shared.as_ref() else {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Metal,
                        what: "a binary semaphore cannot be waited on from the CPU",
                    });
                };
                events.push((shared.clone(), wait.value));
            }
        }
        // The lock is released before blocking: holding it across a wait would
        // deadlock against the very submission that is going to signal.
        let start = Instant::now();
        for (event, value) in events {
            let remaining = if timeout_ns == u64::MAX {
                u64::MAX
            } else {
                let elapsed = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
                timeout_ns.saturating_sub(elapsed)
            };
            // Round up, and never to zero for a non-zero budget.
            let milliseconds = if remaining == u64::MAX {
                u64::MAX
            } else {
                remaining.div_ceil(1_000_000)
            };
            if !event.waitUntilSignaledValue_timeoutMS(value, milliseconds) {
                // Not an error: a frame-pacing poll times out routinely.
                return Ok(false);
            }
        }
        // Every event has fired; the command buffers that fired them may not
        // have completed yet (see `SemaphoreEntry::reached`). The lock is
        // released before waiting for them, as above.
        let mut state = self.state();
        let mut carrying = Vec::new();
        // The last place in the queue among them, zero for none.
        let mut last_ticket = 0;
        for wait in waits {
            let Ok(entry) = lookup(&state.semaphores, "semaphore", wait.semaphore, &*self.inner)
            else {
                continue;
            };
            for pending in entry
                .signalling
                .iter()
                .take_while(|pending| pending.value <= wait.value)
            {
                carrying.push(pending.command_buffer.clone());
                last_ticket = last_ticket.max(pending.ticket);
            }
        }
        // The host can signal past a value a held submission is going to, so a
        // carrying buffer may be uncommitted, or queued behind one that is.
        // Either way it waits on the host, which the timeout does cover, and
        // `waitUntilCompleted` must not be sent to an uncommitted buffer.
        let blocked = |state: &mut DeviceState| state.held.blocks(last_ticket);
        if timeout_ns == u64::MAX {
            state = self
                .inner
                .released
                .wait_while(state, blocked)
                .unwrap_or_else(PoisonError::into_inner);
        } else {
            let remaining = Duration::from_nanos(timeout_ns).saturating_sub(start.elapsed());
            let (guard, outcome) = self
                .inner
                .released
                .wait_timeout_while(state, remaining, blocked)
                .unwrap_or_else(PoisonError::into_inner);
            if outcome.timed_out() {
                return Ok(false);
            }
            state = guard;
        }
        drop(state);
        // Past their last command or on their way to it, so this wait is not
        // held to the timeout.
        for command_buffer in carrying {
            command_buffer.waitUntilCompleted();
        }
        Ok(true)
    }
}
