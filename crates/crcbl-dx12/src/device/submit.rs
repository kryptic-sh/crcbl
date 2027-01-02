//! Command lists from their opening to their release, and submission.

use crcbl_hal::{
    CommandBufferHandle,
    HalError,
    QueueHandle,
    QueueKind,
    SemaphoreHandle,
    SubmitInfo,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT,
    ID3D12CommandAllocator,
    ID3D12CommandList,
    ID3D12Fence,
    ID3D12GraphicsCommandList,
};
use windows::core::Interface;

use super::{
    CommandBufferEntry,
    DeviceInner,
    DeviceState,
    Dx12Device,
    FIRST_NODE,
    Retired,
    creation_error,
    label_object,
};
use crate::{
    debug,
    handle,
    sync,
};

#[cfg(doc)]
use crcbl_hal::Device;

impl DeviceInner {
    /// Resolves a queue handle against *this* device.
    ///
    /// Obligation 3 covers queues too, and the three outcomes are kept apart for
    /// the same reason they are everywhere else: a handle carrying another
    /// device's tag is [`HalError::ForeignObject`] — the caller crossed two
    /// objects that never met — while one carrying no tag at all was never
    /// issued by any device and is [`HalError::InvalidHandle`].
    pub(crate) fn check_queue(&self, queue: QueueHandle) -> Result<(), HalError> {
        if queue == handle::queue(self.owner, QueueKind::Graphics) {
            return Ok(());
        }
        Err(if handle::tag_of(queue) == 0 {
            HalError::invalid_handle("queue", queue)
        } else {
            HalError::ForeignObject {
                kind: "queue",
                bits: queue.to_bits(),
            }
        })
    }

    /// Opens an allocator and a command list recording into it.
    ///
    /// Both are `D3D12_COMMAND_LIST_TYPE_DIRECT`, the one type this device's
    /// queue accepts: an allocator's type must match the list's, and the list's
    /// must match the queue's.
    pub(crate) fn open_list(
        &self,
        label: Option<&str>,
    ) -> Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList), HalError> {
        // SAFETY: `raw` is a live `ID3D12Device` this crate owns a reference to,
        // the call takes one scalar, and `ID3D12CommandAllocator` is the IID
        // asked for.
        let allocator: ID3D12CommandAllocator = unsafe {
            self.raw
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
        }
        .map_err(|error| creation_error(&self.raw, "CreateCommandAllocator", &error))?;
        // SAFETY: `allocator` is the allocator just created, of the same type as
        // the list being asked for, and no list has been created from it yet —
        // D3D12 permits one recording list per allocator at a time. The initial
        // pipeline state is `None`, which is legal and means "no PSO bound";
        // nothing here draws, and a draw is what would need one.
        let list: ID3D12GraphicsCommandList = unsafe {
            self.raw
                .CreateCommandList(FIRST_NODE, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
        }
        .map_err(|error| creation_error(&self.raw, "CreateCommandList", &error))?;
        if let Some(label) = label {
            label_object(&list, label);
        }
        Ok((allocator, list))
    }

    /// Files a finished command buffer and stamps its handle.
    pub(crate) fn register_command_buffer(&self, entry: CommandBufferEntry) -> CommandBufferHandle {
        let handle = self.state().command_buffers.insert(entry);
        handle::stamp(self.owner, handle)
    }
}

impl Dx12Device {
    /// The fence and value each of a submission's waits becomes.
    ///
    /// Resolved before any of them reaches the queue, for the reason
    /// [`Device::submit`] resolves its command buffers first: a submission that
    /// failed halfway would leave the queue holding some of the ordering the
    /// caller asked for and not the rest.
    ///
    /// Which value each wait carries is [`sync::wait_value`]'s decision, taken
    /// away from D3D12 so it can be checked on any host.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`].
    fn resolve_waits(
        &self,
        state: &DeviceState,
        submit: &SubmitInfo<'_>,
    ) -> Result<Vec<(ID3D12Fence, u64)>, HalError> {
        let mut out = Vec::with_capacity(submit.waits.len());
        for wait in submit.waits {
            let entry = handle::lookup(
                &state.semaphores,
                "semaphore",
                wait.semaphore,
                self.inner.owner,
            )?;
            let value = sync::wait_value(entry.is_timeline(), entry.submitted, wait.value);
            out.push((entry.raw.clone(), value));
        }
        Ok(out)
    }

    /// The fence and value each of a submission's signals becomes, with the
    /// handle so the entry's floor can be moved once the queue has taken it.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`], and
    /// [`HalError::InvalidDescriptor`] for a timeline signal that does not
    /// exceed everything already submitted onto that semaphore.
    fn resolve_signals(
        &self,
        state: &DeviceState,
        submit: &SubmitInfo<'_>,
    ) -> Result<Vec<(SemaphoreHandle, ID3D12Fence, u64)>, HalError> {
        let mut out: Vec<(SemaphoreHandle, ID3D12Fence, u64)> =
            Vec::with_capacity(submit.signals.len());
        for signal in submit.signals {
            let entry = handle::lookup(
                &state.semaphores,
                "semaphore",
                signal.semaphore,
                self.inner.owner,
            )?;
            // The floor is the highest value submitted onto this semaphore so
            // far, *including* by an earlier signal in this same `SubmitInfo` —
            // otherwise two signals on one semaphore in one submission would
            // both be checked against the stale value and could take the same
            // number twice. [`sync`] owns the rule and says what that costs.
            let floor = out
                .iter()
                .filter(|(handle, _, _)| *handle == signal.semaphore)
                .map(|(_, _, value)| *value)
                .max()
                .unwrap_or(entry.submitted);
            let value = sync::signal_value(entry.is_timeline(), floor, signal.value)?;
            out.push((signal.semaphore, entry.raw.clone(), value));
        }
        Ok(out)
    }

    pub(super) fn wait_idle_impl(&self) -> Result<(), HalError> {
        let value = {
            let mut state = self.state();
            self.inner.signal(&mut state)?
        };
        self.inner.wait_for(value)?;
        // An idle device is the cheapest possible moment to release what the GPU
        // has finished with, and at shutdown it is the only one left.
        let mut state = self.state();
        self.inner.poll_retire(&mut state);
        Ok(())
    }

    pub(super) fn destroy_command_buffer_impl(&self, buffer: CommandBufferHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.command_buffers, buffer, self.inner.owner)
        else {
            return;
        };
        let at = state.next_fence_value;
        for resource in entry.retained {
            state.retire.park(at, Retired::Resource { _raw: resource });
        }
        for heap in entry.query_heaps {
            state.retire.park(at, Retired::QueryHeap { _raw: heap });
        }
        state.retire.park(
            at,
            Retired::Recording {
                _list: entry.list,
                _allocator: entry.allocator,
            },
        );
        self.inner.poll_retire(&mut state);
    }

    pub(super) fn submit_impl(
        &self,
        queue: QueueHandle,
        submit: &SubmitInfo<'_>,
    ) -> Result<(), HalError> {
        // The queue check comes first: a handle from another device is a caller
        // bug with its own contract, and reporting it after a resolution failure
        // further down would lose it.
        self.inner.check_queue(queue)?;

        let mut state = self.state();
        // Everything is resolved before anything executes: a submission that
        // failed halfway would leave some of its command buffers running and
        // some not, which no caller can recover from.
        let mut lists: Vec<Option<ID3D12CommandList>> =
            Vec::with_capacity(submit.command_buffers.len());
        let mut held: Vec<Retired> = Vec::new();
        // The query heaps these lists name, so each set's `last_submission`
        // can be moved to this submission's value below. Matched by interface
        // address, which cannot be reused while `held` keeps the heap alive.
        let mut named_heaps: Vec<*mut core::ffi::c_void> = Vec::new();
        let mut counted: Vec<crate::command::CountedQuery> = Vec::new();
        for &buffer in submit.command_buffers {
            let entry = handle::lookup(
                &state.command_buffers,
                "command buffer",
                buffer,
                self.inner.owner,
            )?;
            lists.push(Some(ID3D12CommandList::from(entry.list.clone())));
            held.extend(
                entry
                    .retained
                    .iter()
                    .cloned()
                    .map(|raw| Retired::Resource { _raw: raw }),
            );
            named_heaps.extend(entry.query_heaps.iter().map(Interface::as_raw));
            counted.extend(entry.counted.iter().cloned());
            held.extend(
                entry
                    .query_heaps
                    .iter()
                    .cloned()
                    .map(|raw| Retired::QueryHeap { _raw: raw }),
            );
            held.push(Retired::Recording {
                _list: entry.list.clone(),
                _allocator: entry.allocator.clone(),
            });
        }
        let waits = self.resolve_waits(&state, submit)?;
        let signals = self.resolve_signals(&state, submit)?;

        // Every wait is issued before any list executes, which is the seam's
        // ordering rule expressed in the only place D3D12 has to express it.
        for (fence, value) in &waits {
            // SAFETY: `fence` is a live interface this device created and holds
            // a reference to for the duration of the call, and the queue is
            // externally synchronised by the state lock held here.
            unsafe { self.inner.queue.Wait(fence, *value) }.map_err(|error| {
                HalError::DeviceLost(format!(
                    "ID3D12CommandQueue::Wait failed: {error}{}",
                    debug::diagnosis(&self.inner.raw)
                ))
            })?;
        }

        if !lists.is_empty() {
            // SAFETY: every entry is a live, closed command list this device
            // created, held by the `CommandBufferEntry` it came from for the
            // duration of this call and by the retire queue below for the
            // duration of its execution. The array is a live local borrowed for
            // the call. The queue is externally synchronised by the state lock
            // held here, which is the rule `ExecuteCommandLists` imposes.
            unsafe { self.inner.queue.ExecuteCommandLists(&lists) };
        }

        // The semaphore signals go on after the lists and before the device
        // fence's own, so a caller waiting on a signalled value is waiting for
        // this submission's work and not for the next one's.
        for (semaphore, fence, value) in &signals {
            // SAFETY: as the wait above.
            unsafe { self.inner.queue.Signal(fence, *value) }.map_err(|error| {
                HalError::DeviceLost(format!(
                    "ID3D12CommandQueue::Signal failed for a semaphore: {error}{}",
                    debug::diagnosis(&self.inner.raw)
                ))
            })?;
            // Recorded only once the queue has taken it, so a failed signal
            // leaves the semaphore's floor where it was rather than blocking
            // the value a retry would use.
            handle::lookup_mut(
                &mut state.semaphores,
                "semaphore",
                *semaphore,
                self.inner.owner,
            )?
            .submitted = *value;
        }

        // Reserve and signal, then park **whatever the signal answered**: a
        // fence that will never reach the value leaks what is parked at it,
        // which is the right side to err on against releasing memory a running
        // list still names.
        let signalled = self.inner.signal(&mut state);
        let at = state.next_fence_value;
        for item in held {
            state.retire.park(at, item);
        }
        // Only once the signal is on the queue: a read waiting for a value
        // nothing will signal would block rather than report the failure,
        // which the `?` below already returns to the caller that submitted.
        if signalled.is_ok() && !named_heaps.is_empty() {
            for (_, set) in state.query_sets.iter_mut() {
                if named_heaps.contains(&set.raw.as_raw()) {
                    set.last_submission = at;
                }
            }
            // In submission order, so a later buffer's count of a query
            // replaces an earlier one's, as its resolve does.
            for mark in &counted {
                let heap = mark.heap.as_raw();
                if let Some((_, set)) = state
                    .query_sets
                    .iter_mut()
                    .find(|(_, set)| set.raw.as_raw() == heap)
                    && let Some(void) = set.void.get_mut(mark.query as usize)
                {
                    *void = mark.void;
                }
            }
        }
        signalled?;
        self.inner.poll_retire(&mut state);
        Ok(())
    }
}
