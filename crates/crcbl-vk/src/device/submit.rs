//! Submission, the wait for idle and a command buffer's end.

use core::sync::atomic::Ordering;

use ash::vk;
use ash::vk::Handle as _;
use crcbl_hal::{
    CommandBufferHandle,
    HalError,
    QueueHandle,
    SemaphoreHandle,
    SubmitInfo,
};

use crate::conv;
use crate::handle::{
    lookup,
    lookup_mut,
    take_owned,
};

use super::reclaim::trash_raw;
use super::{
    DeviceState,
    KeptPool,
    VkDevice,
};

impl VkDevice {
    pub(super) fn wait_idle_impl(&self) -> Result<(), HalError> {
        // **Taken before the wait, not after it.** `vkDeviceWaitIdle` waits on
        // every queue of the device and the specification makes each of them
        // externally synchronised for the call, so a `submit` or `present` on
        // another thread meanwhile is one `VkQueue` used by two threads. The
        // state lock is what synchronises the queues everywhere else.
        let mut state = self.inner.state();
        // SAFETY: `raw` is a live device, and the state lock held above
        // externally synchronises every queue for the call.
        unsafe { self.inner.raw.device_wait_idle() }
            .map_err(|error| conv::hal_error("vkDeviceWaitIdle", error))?;
        // `vkDeviceWaitIdle` has answered `VK_SUCCESS` on a lost device; the
        // timeline is what can still say so.
        self.inner.retired(&state)?;
        self.inner.poll_retire(&mut state);
        Ok(())
    }

    pub(super) fn destroy_command_buffer_impl(&self, buffer: CommandBufferHandle) {
        let mut state = self.inner.state();
        let Some(entry) = take_owned(&mut state.command_buffers, buffer, &self.inner) else {
            return;
        };
        // Kept for the next encoder of its family rather than destroyed. The
        // seam says this "must not be called until the submission that used it
        // has completed", but the pool is keyed on that submission anyway, so
        // a caller that breaks the rule costs a fresh pool, not a reset under
        // running work.
        let ready_at = entry.submitted_at.unwrap_or(0);
        self.inner.keep_command_pool(
            &mut state,
            entry.family,
            ready_at,
            KeptPool {
                pool: entry.pool,
                buffer: entry.raw,
            },
        );
    }

    pub(super) fn submit_impl(
        &self,
        queue: QueueHandle,
        submit: &SubmitInfo<'_>,
    ) -> Result<(), HalError> {
        let slot = self.inner.queue_slot(queue)?;
        let mut state = self.inner.state();

        let mut commands = Vec::with_capacity(submit.command_buffers.len());
        for handle in submit.command_buffers {
            let entry = lookup(
                &state.command_buffers,
                "command buffer",
                *handle,
                &self.inner,
            )?;
            // **The pool's family must be the queue's.** Vulkan requires it
            // and does not define what a driver does otherwise, so this is the
            // one handle misuse here that would be undefined behaviour rather
            // than an error — and it is reachable, because `queue_of` really
            // does hand out distinct graphics, async-compute and transfer
            // families on a device that has them.
            if entry.family != slot.family {
                return Err(HalError::InvalidDescriptor(format!(
                    "command buffer {handle:?} was recorded on queue family {} and submitted to a \
                     queue of family {}; Vulkan requires the pool's family to match the queue's",
                    entry.family, slot.family
                )));
            }
            commands.push(
                vk::CommandBufferSubmitInfo::default()
                    .command_buffer(entry.raw)
                    .device_mask(0),
            );
        }

        let waits = self.resolve_semaphore_infos(
            &state,
            submit.waits.iter().map(|wait| (wait.semaphore, wait.value)),
            None,
        )?;

        // Read, not incremented. The counter must only move once the
        // submission that signals this value is *actually in flight*: the
        // lookups below `?`-return and `vkQueueSubmit2` can fail, and a counter
        // bumped past a value nothing will ever signal leaves `poll_retire`
        // stuck below every later-parked object forever — the deletion queue
        // never drains again, and every `request_readback` without an explicit
        // wait returns `Pending` for the rest of the process's life. The state
        // lock serialises `submit` against itself, so reading here and
        // committing after the driver call is safe.
        let value = self.inner.submissions() + 1;
        // A recorded command buffer may use driver objects that were destroyed
        // after recording (the seam's record → destroy → submit order). Each such
        // object parked in the deletion queue must stay parked until THIS
        // submission completes, or it is freed when an earlier submission finishes
        // while this one still runs. Matching is by raw handle, which is exact:
        // a parked object is still allocated in the driver, so its raw value has
        // not been reused by a new object.
        for handle in submit.command_buffers {
            let entry = lookup(
                &state.command_buffers,
                "command buffer",
                *handle,
                &self.inner,
            )?;
            // Cloned so the borrow of `entry` (through the state lock) ends
            // before the queue is mutated below — the two are disjoint fields
            // of the guarded state, which a `Deref` cannot see.
            let references = entry.references.clone();
            for raw in &references {
                state
                    .trash
                    .extend_matching(value, |item| trash_raw(item) == *raw);
            }
        }
        let signals = self.resolve_semaphore_infos(
            &state,
            submit
                .signals
                .iter()
                .map(|signal| (signal.semaphore, signal.value)),
            Some(value),
        )?;

        let info = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&waits)
            .command_buffer_infos(&commands)
            .signal_semaphore_infos(&signals);
        // SAFETY: `slot.raw` is a live queue of this device, externally
        // synchronised by the state lock held here, and every handle in `info`
        // was resolved against this device's tables above.
        unsafe {
            self.inner
                .raw
                .queue_submit2(slot.raw, &[info], vk::Fence::null())
        }
        .map_err(|error| conv::hal_error("vkQueueSubmit2", error))?;
        // Committed only now: the submission is in flight, so the retire
        // timeline *will* reach `value`.
        self.inner.submissions.store(value, Ordering::Release);

        // And only now do these recordings stop holding what they reference in
        // the deletion queue: the extend above pinned their objects to `value`,
        // which the timeline will reach. Marked after the driver call for the
        // same reason the counter is committed after it — a submission that was
        // refused never runs, so its command buffers go on holding.
        // Through a plain reborrow so the command buffer and the query sets can
        // be borrowed as the two separate fields they are.
        let tables = &mut *state;
        for handle in submit.command_buffers {
            let entry = lookup_mut(
                &mut tables.command_buffers,
                "command buffer",
                *handle,
                &self.inner,
            )
            .unwrap_or_else(|_| unreachable!("resolved twice above under this lock"));
            entry.submitted_at = Some(value);
            // The pools this submission resets and writes, for
            // `query_results` to order its read after. Matched by raw handle,
            // as the deletion queue's extension above is.
            for (_, set) in tables.query_sets.iter_mut() {
                let named = |pool: vk::QueryPool| entry.references.contains(&pool.as_raw());
                if named(set.raw) || set.mesh.is_some_and(|(pool, _)| named(pool)) {
                    set.last_submission = value;
                }
            }
        }

        self.inner.poll_retire(&mut state);
        Ok(())
    }

    fn resolve_semaphore_infos(
        &self,
        state: &DeviceState,
        ops: impl ExactSizeIterator<Item = (SemaphoreHandle, u64)>,
        retire_value: Option<u64>,
    ) -> Result<Vec<vk::SemaphoreSubmitInfo<'static>>, HalError> {
        let mut infos = Vec::with_capacity(ops.len() + usize::from(retire_value.is_some()));
        for (semaphore, value) in ops {
            let entry = lookup(&state.semaphores, "semaphore", semaphore, &self.inner)?;
            infos.push(
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(entry.raw)
                    // Ignored for a binary semaphore, and the seam says so.
                    .value(if entry.timeline { value } else { 0 })
                    // The seam deliberately does not expose per-stage wait
                    // masks (`crcbl-hal`'s sync module says why: Metal cannot
                    // express them and the graph splits submissions instead),
                    // so the conservative mask is the only correct one.
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
            );
        }
        if let Some(value) = retire_value {
            // Always last: the deletion queue's clock, and the completion point
            // a readback without an explicit wait watches. Appending it here
            // rather than asking callers for it is what makes `destroy_*`
            // mean "the handle is dead now" with no cooperation from above the
            // seam.
            infos.push(
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(self.inner.retire_timeline)
                    .value(value)
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
            );
        }
        Ok(infos)
    }
}
