//! Semaphore creation, values, signalling and CPU waits.

use super::*;

impl NullDevice {
    pub(super) fn create_semaphore_impl(
        &self,
        desc: &SemaphoreDesc<'_>,
    ) -> Result<SemaphoreHandle, HalError> {
        self.injected_create_failure()?;
        if matches!(desc.kind, SemaphoreKind::Timeline { .. })
            && !self.caps.features.contains(Features::TIMELINE_SEMAPHORE)
        {
            return Err(self.unsupported("timeline semaphores"));
        }
        let (timeline, value) = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => (true, initial_value),
            SemaphoreKind::Binary => (false, 0),
        };
        Ok(self.insert(
            ObjectKind::Semaphore,
            desc.label,
            Detail::Semaphore { timeline, value },
        ))
    }

    /// The value this timeline has reached, starting at the one it was created
    /// with.
    ///
    /// Both a host signal and a *submission's* signal move it. A submission
    /// moves it the instant it is recorded, because work that does not execute
    /// takes no time to complete — see this backend's `submit`, which is where
    /// that choice is argued.
    pub(super) fn semaphore_value_impl(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        self.check(ObjectKind::Semaphore, semaphore.to_bits(), "semaphore")?;
        let state = self.recorder.lock();
        let Some(Detail::Semaphore { timeline, value }) = state
            .get(ObjectKind::Semaphore, semaphore.to_bits())
            .map(|object| &object.detail)
        else {
            // `check` above released the lock, so another thread could have
            // destroyed it in between. That is the same outcome as passing a
            // dead handle, and it is reported as one.
            return Err(HalError::invalid_handle("semaphore", semaphore));
        };
        if !*timeline {
            return Err(self.unsupported("a binary semaphore has no value to read"));
        }
        Ok(*value)
    }

    /// Signals the timeline from the host, and refuses a value that does not
    /// move it forwards.
    ///
    /// The one call on this backend whose *rule* is executed rather than
    /// recorded, and it has to be: the seam's guarantee is that a caller which
    /// signals backwards is told so on every backend, and a recorder that
    /// accepted it would be the one place the mistake is invisible.
    pub(super) fn signal_semaphore_impl(
        &self,
        semaphore: SemaphoreHandle,
        value: u64,
    ) -> Result<(), HalError> {
        self.check(ObjectKind::Semaphore, semaphore.to_bits(), "semaphore")?;
        let mut state = self.recorder.lock();
        let Some(Detail::Semaphore {
            timeline,
            value: held,
        }) = state
            .get_mut(ObjectKind::Semaphore, semaphore.to_bits())
            .map(|object| &mut object.detail)
        else {
            return Err(HalError::invalid_handle("semaphore", semaphore));
        };
        if !*timeline {
            return Err(self.unsupported("a binary semaphore has no value to signal"));
        }
        if value <= *held {
            return Err(timeline_goes_backwards(value, *held));
        }
        *held = value;
        Ok(())
    }

    /// Answers against the values the timelines have actually reached, and
    /// never blocks.
    ///
    /// `timeout_ns` is ignored because there is nothing to wait *for*: a
    /// submission's signals land the moment it is recorded, so every value that
    /// is ever going to arrive has already arrived by the time this is called.
    /// The answer is therefore immediate in both directions — `Ok(true)` once
    /// every wait's value has been reached, and `Ok(false)` — the seam's
    /// spelling of `vkWaitSemaphores`' `VK_TIMEOUT` — for a value nothing has
    /// signalled.
    ///
    /// It used to answer `Ok(true)` unconditionally, on the grounds that
    /// nothing is ever outstanding here. That is the one answer a caller cannot
    /// check its own sequencing against: a wait on a value no signal will ever
    /// produce — the mistake that deadlocks a real device — read as satisfied.
    pub(super) fn wait_semaphores_impl(&self, waits: &[SemaphoreWait]) -> Result<bool, HalError> {
        // Every `check` before the lock, never under it: `check` takes the
        // recorder itself, and this mutex is not reentrant. `signal_semaphore`
        // one method up is written in this order for the same reason.
        for wait in waits {
            self.check(ObjectKind::Semaphore, wait.semaphore.to_bits(), "semaphore")?;
        }
        let mut state = self.recorder.lock();
        let mut reached = true;
        for wait in waits {
            let Some(Detail::Semaphore { timeline, value }) = state
                .get(ObjectKind::Semaphore, wait.semaphore.to_bits())
                .map(|object| &object.detail)
            else {
                return Err(HalError::invalid_handle("semaphore", wait.semaphore));
            };
            // The refusal every real backend makes, and the one this backend
            // already makes in `signal_semaphore`: a binary semaphore carries no
            // value, so a CPU wait has nothing to compare against. Answering
            // `Ok(true)` said a wait no device will accept had been satisfied.
            if !*timeline {
                return Err(self.unsupported("a binary semaphore cannot be waited on from the CPU"));
            }
            // Not an early `return`: a wait list holding both an unreached
            // timeline and a binary semaphore has to report the refusal, and
            // returning the verdict here would decide the call on whichever
            // came first in the slice.
            if wait.value > *value {
                reached = false;
            }
        }
        state.events.push(Event::SemaphoresWaited {
            waits: waits.to_vec(),
            reached,
        });
        Ok(reached)
    }
}
