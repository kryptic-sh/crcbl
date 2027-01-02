//! Submission, the wait for idle and a command buffer's end.

use crcbl_hal::{
    CommandBufferHandle,
    HalError,
    QueueHandle,
    QueueKind,
    SemaphoreHandle,
    SubmitInfo,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLCommandBuffer,
    MTLCommandBufferStatus,
    MTLEvent,
};

#[cfg(doc)]
use crcbl_hal::Device;

use crate::handle::{
    handle_tag,
    local_handle,
    lookup,
    queue_handle,
    take_owned,
};

use super::{
    CommandBufferEntry,
    DeviceInner,
    DeviceState,
    MetalDevice,
    QuerySetRaw,
    ResolvedWait,
    SemaphoreEntry,
};

/// A submission's signal resolved for encoding: the semaphore handle whose
/// floor moves once committed, the event, and the value to encode.
type ResolvedSignal = (SemaphoreHandle, Retained<ProtocolObject<dyn MTLEvent>>, u64);

impl MetalDevice {
    pub(super) fn wait_idle_impl(&self) -> Result<(), HalError> {
        let command_buffer = self.new_command_buffer("crcbl wait_idle")?;
        command_buffer.commit();
        command_buffer.waitUntilCompleted();
        if command_buffer.status() == MTLCommandBufferStatus::Error {
            return Err(HalError::DeviceLost(format!(
                "the wait_idle command buffer failed: {}",
                crate::fault::describe(&command_buffer)
            )));
        }
        Ok(())
    }

    pub(super) fn destroy_command_buffer_impl(&self, buffer: CommandBufferHandle) {
        // Releasing the last reference is the whole of it, and it is safe even
        // mid-flight: an `MTLCommandBuffer` is retained by its queue until it
        // completes, and it retains every resource it references. The seam
        // requires the caller to have waited anyway.
        let mut state = self.state();
        take_owned(&mut state.command_buffers, buffer, &*self.inner);
    }

    pub(super) fn submit_impl(
        &self,
        queue: QueueHandle,
        submit: &SubmitInfo<'_>,
    ) -> Result<(), HalError> {
        // First, because it is the one thing here with its own contract: a
        // handle from another device is a caller bug that must be reported as
        // the crossing it is.
        self.inner.check_queue(queue)?;
        let mut state = self.state();

        // Everything is resolved and checked before anything is committed. A
        // submission that fails halfway would leave some of its command buffers
        // running and some not, with no way to tell a caller which.
        let mut commands = Vec::with_capacity(submit.command_buffers.len());
        // Every query set each command buffer names, with that command buffer,
        // so each live set's `last_submission` moves to the last naming buffer
        // of this submission once it is committed.
        let mut named_query_sets: Vec<(
            QuerySetRaw,
            Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        )> = Vec::new();
        for handle in submit.command_buffers {
            let entry = lookup(
                &state.command_buffers,
                "command buffer",
                *handle,
                &*self.inner,
            )?;
            if entry.committed {
                return Err(HalError::InvalidDescriptor(
                    "this command buffer was already submitted; Metal raises on a second commit"
                        .to_string(),
                ));
            }
            // The same handle twice in one `SubmitInfo` would pass the flag
            // check above — nothing has been committed yet — and then reach
            // `commit` twice inside this call.
            if submit
                .command_buffers
                .iter()
                .filter(|other| *other == handle)
                .count()
                > 1
            {
                return Err(HalError::InvalidDescriptor(
                    "the same command buffer appears twice in one submission; Metal raises on a \
                     second commit"
                        .to_string(),
                ));
            }
            commands.push(entry.raw.clone());
            for raw in &entry.query_sets {
                named_query_sets.push((raw.clone(), entry.raw.clone()));
            }
        }
        let waits = self.resolve_waits(&state, submit)?;
        let signals = self.resolve_signals(&state, submit)?;
        if signals.is_empty() && commands.is_empty() && waits.is_empty() {
            // Nothing to do, and nothing to record as the completion point.
            return Ok(());
        }

        // A submission with signals but no work still needs somewhere to encode
        // them, and one with waits needs a buffer in front. Both are empty
        // command buffers, which is the cheapest object Metal has.
        let mut committed: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>> = Vec::new();
        if !waits.is_empty() {
            let leading = self.new_command_buffer("crcbl submit waits")?;
            for (event, value) in &waits {
                leading.encodeWaitForEvent_value(event, *value);
            }
            committed.push(leading);
        }
        committed.extend(commands);
        if !signals.is_empty() {
            // Onto the last command buffer of the submission when there is one,
            // so the signal fires when *its* work is done rather than one
            // command buffer later.
            let last = match committed.last() {
                Some(last) => last.clone(),
                None => {
                    let trailing = self.new_command_buffer("crcbl submit signals")?;
                    committed.push(trailing.clone());
                    trailing
                }
            };
            for (_, event, value) in &signals {
                last.encodeSignalEvent_value(event, *value);
            }
        }
        let carrier = committed.last().cloned();

        for raw in &committed {
            raw.commit();
        }
        // Retained so that a failure is noticed even when nothing ever waits on
        // this submission — see `DeviceState::in_flight`. The sweep inside
        // `track` is what keeps that set bounded.
        for raw in &committed {
            state.track(raw.clone());
        }
        // Committed only now, for the same reason `crcbl-vk` bumps its
        // submission counter after `vkQueueSubmit2` rather than before: a value
        // recorded for a submission that never reached the driver would leave
        // every waiter on it stuck for the life of the process.
        for handle in submit.command_buffers {
            if let Ok(local) =
                local_handle::<CommandBufferEntry, _>("command buffer", *handle, &*self.inner)
                && let Some(entry) = state.command_buffers.get_mut(local)
            {
                entry.committed = true;
            }
        }
        for (named, command_buffer) in &named_query_sets {
            for (_, set) in state.query_sets.iter_mut() {
                if named.same_object(&set.raw) {
                    set.last_submission = Some(command_buffer.clone());
                }
            }
        }
        for (handle, _, value) in signals {
            if let Ok(local) = local_handle::<SemaphoreEntry, _>("semaphore", handle, &*self.inner)
                && let Some(entry) = state.semaphores.get_mut(local)
            {
                entry.encoded = value;
                if let (Some(shared), Some(carrier)) = (entry.shared.clone(), carrier.as_ref()) {
                    // Pruned here as well as on every read, so a timeline
                    // nobody reads holds only the buffers still running.
                    entry.reached(&shared);
                    entry.signalling.push_back((value, carrier.clone()));
                }
            }
        }
        state.last_submission = committed.pop();
        Ok(())
    }

    /// The event and value each of a submission's waits becomes.
    ///
    /// Resolved before any of them reaches the queue, for the reason
    /// [`Device::submit`] resolves its command buffers first: a submission that
    /// failed halfway would leave the queue holding some of the ordering the
    /// caller asked for and not the rest.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`].
    fn resolve_waits(
        &self,
        state: &DeviceState,
        submit: &SubmitInfo<'_>,
    ) -> Result<Vec<ResolvedWait>, HalError> {
        let mut out = Vec::with_capacity(submit.waits.len());
        for wait in submit.waits {
            let entry = lookup(&state.semaphores, "semaphore", wait.semaphore, &*self.inner)?;
            // A binary semaphore's value is the one most recently encoded onto
            // it; the seam says its `value` field is ignored.
            let value = if entry.shared.is_some() {
                // Taken as given, **including a value nothing has encoded a
                // signal past**. This used to be refused, because with one queue
                // and no host-side signal the only thing that could move a
                // timeline was a submission on this queue, and a queue cannot
                // reach a later submission's signal while an earlier one waits
                // for it. [`Device::signal_semaphore`] is the way out of that:
                // the value can now arrive from outside the queue, which is what
                // `encodeWaitForEvent:value:` is for and what
                // `Capability::TimelineWaitBeforeSignal` claims.
                //
                // A caller that submits such a wait and then never signals it
                // would leave this queue stopped at the gate. On Metal the
                // driver kills the leading wait command buffer after about 5 s,
                // logs a GPU timeout and runs the work anyway; see
                // `docs/backlog/gpu-metal-semaphore-waits-time-out.md`. Vulkan
                // stops its queue instead, and the seam does not pretend
                // otherwise on either: ordering is the caller's, and that is
                // what `SemaphoreWait` has always meant.
                wait.value
            } else {
                entry.encoded
            };
            out.push((entry.raw.clone(), value));
        }
        Ok(out)
    }

    /// The semaphore handle, event and value each of a submission's signals
    /// becomes, with the handle so the entry's floor can be moved once the queue
    /// has taken it.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`], and
    /// [`HalError::InvalidDescriptor`] for a timeline signal that does not
    /// exceed everything already encoded onto that semaphore.
    fn resolve_signals(
        &self,
        state: &DeviceState,
        submit: &SubmitInfo<'_>,
    ) -> Result<Vec<ResolvedSignal>, HalError> {
        let mut out: Vec<ResolvedSignal> = Vec::with_capacity(submit.signals.len());
        for signal in submit.signals {
            let entry = lookup(
                &state.semaphores,
                "semaphore",
                signal.semaphore,
                &*self.inner,
            )?;
            // The floor is the highest value encoded onto this semaphore so
            // far, *including* by an earlier signal in this same submission —
            // otherwise two signals on one semaphore in one `SubmitInfo` would
            // both be checked against the stale value and could encode the same
            // number twice, which is the silent version of the hang below.
            let floor = out
                .iter()
                .filter(|(handle, _, _)| *handle == signal.semaphore)
                .map(|(_, _, value)| *value)
                .max()
                .unwrap_or(entry.encoded);
            let value = if entry.shared.is_some() {
                if signal.value <= floor {
                    return Err(HalError::InvalidDescriptor(format!(
                        "a timeline semaphore signalled with {} has already been signalled with \
                         {floor}; MTLSharedEvent values are monotonic and a waiter on the higher \
                         value would never wake",
                        signal.value
                    )));
                }
                signal.value
            } else {
                floor + 1
            };
            out.push((signal.semaphore, entry.raw.clone(), value));
        }
        Ok(out)
    }

    /// An empty command buffer: for the waits and signals that have nowhere
    /// else to go (see [`Device::submit`]), and for the one
    /// [`Device::wait_idle`] commits to have something to wait on.
    ///
    /// It goes through `crcbl_mtl::fault` rather than calling
    /// `MTLCommandQueue::commandBuffer` itself, so that this one is as able to
    /// report which of its encoders faulted as any other — a command buffer
    /// created the short way is one whose fault arrives unattributed.
    fn new_command_buffer(
        &self,
        label: &str,
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>, HalError> {
        crate::fault::command_buffer(&self.inner.queue, label).ok_or_else(|| {
            HalError::DeviceLost(
                "MTLCommandQueue::commandBufferWithDescriptor: returned nil".to_string(),
            )
        })
    }
}

impl DeviceInner {
    /// Resolves a queue handle against *this* device.
    ///
    /// Obligation 3 covers queues too, and the three outcomes are kept apart
    /// for the same reason they are everywhere else: a handle carrying another
    /// device's tag is [`HalError::ForeignObject`] — the caller crossed two
    /// objects that never met — while one carrying no tag at all was never
    /// issued by any device and is [`HalError::InvalidHandle`].
    pub(crate) fn check_queue(&self, queue: QueueHandle) -> Result<(), HalError> {
        if queue == queue_handle(self.tag, QueueKind::Graphics) {
            return Ok(());
        }
        Err(if handle_tag(queue) == 0 {
            HalError::invalid_handle("queue", queue)
        } else {
            HalError::ForeignObject {
                kind: "queue",
                bits: queue.to_bits(),
            }
        })
    }
}
