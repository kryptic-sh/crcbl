//! Command encoder creation, submission and device idling.

use super::*;

impl NullDevice {
    /// Records the wait and returns at once — nothing here is ever outstanding.
    ///
    /// The one method that names no handle and can still fail, which is why the
    /// device-loss gate is spelled out here rather than reached through
    /// [`NullDevice::check_lost`]'s two funnels. `vkDeviceWaitIdle` reports
    /// `VK_ERROR_DEVICE_LOST` for the same reason: waiting for a dead device to
    /// finish is not something that can succeed.
    pub(super) fn wait_idle_impl(&self) -> Result<(), HalError> {
        self.check_lost()?;
        self.recorder.lock().events.push(Event::WaitedIdle);
        Ok(())
    }

    pub(super) fn create_command_encoder_impl(
        &self,
        desc: &CommandEncoderDesc<'_>,
    ) -> Box<dyn CommandEncoder> {
        let serial = {
            let mut state = self.recorder.lock();
            let serial = state.encoders_created;
            state.encoders_created += 1;
            state
                .newest_encoder
                .insert(self.device_id, (serial, desc.label.map(ToOwned::to_owned)));
            serial
        };
        Box::new(NullEncoder {
            serial,
            overtaken: false,
            recorder: self.recorder.clone(),
            device_id: self.device_id,
            limits: self.caps.limits,
            label: desc.label.map(ToOwned::to_owned),
            commands: Vec::new(),
            scope: Scope::Outside,
            // There is no error path out of `create_command_encoder`, so a
            // queue that is not this device's is remembered and reported by
            // `finish` — exactly what `crcbl-vk` does when its command pool
            // cannot be created.
            failed: self.check_queue(desc.queue).err(),
        })
    }

    /// Records the submission and applies its signals at once.
    ///
    /// **A device that runs no work completes it instantly**, so the timeline
    /// values `submit.signals` names are reached before this returns — the same
    /// place a real queue reaches them, compressed to zero. The alternative,
    /// recording the signal and leaving the counter behind, would make every
    /// value a submission produces one that never arrives, which is the
    /// `SilentlyIgnored` verdict
    /// [`Capability::TimelineSemaphore`] exists to catch and which this backend
    /// claims not to be.
    ///
    /// The queue-side [`SubmitInfo::waits`] are recorded and not evaluated:
    /// [`Capability::TimelineWaitBeforeSignal`] says a submission may wait on a
    /// value nothing has signalled yet, so a wait here is not a rule to check.
    ///
    /// # Errors
    ///
    /// The handle checks, and [`HalError::InvalidDescriptor`] for a signal that
    /// does not move a timeline forwards — the rule
    /// [`Device::signal_semaphore`] already enforces, applied to the other way a
    /// timeline can be driven so that `submit` is not the one path that can move
    /// one backwards. Every signal is validated before any is applied, so a
    /// refused submission records no event and leaves every counter where it
    /// was.
    pub(super) fn submit_impl(
        &self,
        queue: QueueHandle,
        submit: &SubmitInfo<'_>,
    ) -> Result<(), HalError> {
        self.check_queue(queue)?;
        for buffer in submit.command_buffers {
            self.check(
                ObjectKind::CommandBuffer,
                buffer.to_bits(),
                "command buffer",
            )?;
        }
        for wait in submit.waits {
            self.check(ObjectKind::Semaphore, wait.semaphore.to_bits(), "semaphore")?;
        }
        for signal in submit.signals {
            self.check(
                ObjectKind::Semaphore,
                signal.semaphore.to_bits(),
                "semaphore",
            )?;
        }
        if self.recorder.take_submit_failure() {
            return Err(HalError::OutOfDeviceMemory);
        }
        let mut state = self.recorder.lock();
        // Resolved and checked first, so a refused submission records nothing
        // and changes nothing — the order `reconfigure_swapchain` puts its own
        // failure in, for the same reason.
        let mut advanced: Vec<(u64, u64)> = Vec::new();
        for signal in submit.signals {
            let bits = signal.semaphore.to_bits();
            let Some(Detail::Semaphore {
                timeline: true,
                value: held,
            }) = state
                .get(ObjectKind::Semaphore, bits)
                .map(|object| &object.detail)
            else {
                // A binary semaphore — the swapchain's acquire/present pair is
                // where they come from — carries no value, so it is signalled
                // by being recorded and there is nothing to advance.
                continue;
            };
            // A second signal on the same semaphore in one batch measures
            // against the first, not against the counter both started from,
            // or an out-of-order pair would pass and land backwards anyway.
            let held = advanced
                .iter()
                .rev()
                .find(|(seen, _)| *seen == bits)
                .map_or(*held, |(_, pending)| *pending);
            if signal.value <= held {
                return Err(timeline_goes_backwards(signal.value, held));
            }
            advanced.push((bits, signal.value));
        }
        for (bits, value) in advanced {
            let Some(Detail::Semaphore { value: held, .. }) = state
                .get_mut(ObjectKind::Semaphore, bits)
                .map(|object| &mut object.detail)
            else {
                unreachable!("the pass above resolved these bits to a timeline semaphore");
            };
            *held = value;
        }
        state.events.push(Event::Submitted {
            queue,
            command_buffers: submit.command_buffers.to_vec(),
            waits: submit.waits.to_vec(),
            signals: submit.signals.to_vec(),
        });
        Ok(())
    }
}
