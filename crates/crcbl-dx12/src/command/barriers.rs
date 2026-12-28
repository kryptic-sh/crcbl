//! Barriers: resource-state transitions and UAV ordering.

use core::mem::ManuallyDrop;

use crcbl_hal::{
    Barriers,
    HalError,
    MemoryLocation,
    QueueTransfer,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_BARRIER,
    D3D12_RESOURCE_BARRIER_0,
    D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
    D3D12_RESOURCE_BARRIER_FLAG_NONE,
    D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
    D3D12_RESOURCE_BARRIER_TYPE_UAV,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    D3D12_RESOURCE_STATES,
    D3D12_RESOURCE_TRANSITION_BARRIER,
    D3D12_RESOURCE_UAV_BARRIER,
    ID3D12Resource,
};

use crate::conv;

use super::Dx12CommandEncoder;

/// A batch of resource-state transitions, and the references they borrowed.
///
/// # This type exists because the binding hands over a refcount and never takes
/// it back
///
/// `D3D12_RESOURCE_TRANSITION_BARRIER::pResource` is a
/// `ManuallyDrop<Option<ID3D12Resource>>`, so a barrier built with a cloned
/// interface owns a reference that nothing will release. Making this the *only*
/// way one is built, and releasing in `Drop`, is what turns "remember to
/// release each barrier's resource" from a rule into something the type
/// enforces — including on the path where a later barrier fails to resolve and
/// the batch is abandoned half-built.
///
/// `TRANSITION` barriers and per-resource `UAV` barriers live here, and `Drop`
/// reads each entry's `Type` to name the union member holding its reference.
/// The global barrier [`Barriers::global`] asks for is a `UAV` barrier with a
/// null resource, built inline where there is no reference to release.
pub(super) struct Transitions(Vec<D3D12_RESOURCE_BARRIER>);

impl Transitions {
    pub(super) const fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds one transition, taking a reference to `resource` for the call.
    pub(super) fn push(
        &mut self,
        resource: &ID3D12Resource,
        subresource: u32,
        before: D3D12_RESOURCE_STATES,
        after: D3D12_RESOURCE_STATES,
    ) {
        self.0.push(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            // `BEGIN_ONLY`/`END_ONLY` split a transition across a gap the driver
            // may overlap work in. Nothing here has a gap to split.
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: ManuallyDrop::new(Some(resource.clone())),
                    Subresource: subresource,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        });
    }

    /// Adds one `UAV` barrier on `resource`, taking a reference to it for the
    /// call: every unordered access to it recorded before the barrier finishes
    /// before any recorded after it starts.
    ///
    /// **This is the barrier a storage-to-storage transition needs, and a
    /// `TRANSITION` cannot be it.** The seam's `ShaderWrite` and
    /// `ShaderReadWrite` are both `UNORDERED_ACCESS`, so a graph's barrier
    /// between two passes writing one storage resource collapses to a
    /// transition whose two states are equal — which the debug layer rejects
    /// and which orders nothing. D3D12 does not order unordered accesses
    /// across dispatches or draws on its own: WARP runs them one after another
    /// and hides the gap, while a hardware queue overlaps them and the second
    /// pass reads what the first has not finished writing.
    fn push_uav(&mut self, resource: &ID3D12Resource) {
        self.0.push(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                    pResource: ManuallyDrop::new(Some(resource.clone())),
                }),
            },
        });
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn as_slice(&self) -> &[D3D12_RESOURCE_BARRIER] {
        &self.0
    }
}

impl Drop for Transitions {
    fn drop(&mut self) {
        for barrier in &mut self.0 {
            if barrier.Type == D3D12_RESOURCE_BARRIER_TYPE_UAV {
                // SAFETY: `push_uav` is the only constructor of a `UAV` entry
                // and always writes the `UAV` member, so that is the live one.
                let uav = unsafe { &mut barrier.Anonymous.UAV };
                // SAFETY: `pResource` holds the reference `push_uav` cloned, and
                // this is its matching release. The entry is not read again.
                unsafe { ManuallyDrop::drop(&mut uav.pResource) };
                continue;
            }
            // SAFETY: `push` above is the only constructor of every other entry
            // and always writes the `Transition` member, so that is the live
            // one here. Reading the union field is the whole of what needs the
            // block; the deref through `ManuallyDrop` below is ordinary safe
            // code.
            let transition = unsafe { &mut barrier.Anonymous.Transition };
            // SAFETY: `pResource` is the `ManuallyDrop<Option<ID3D12Resource>>`
            // holding the reference `push` cloned, and this is its matching
            // release. The entry is not read again: the loop visits each once
            // and the `Vec` is dropped immediately afterwards.
            unsafe { ManuallyDrop::drop(&mut transition.pResource) };
        }
    }
}

impl Dx12CommandEncoder {
    pub(super) fn pipeline_barrier_impl(&mut self, barriers: &Barriers<'_>) {
        if self.list().is_none() || !self.outside_a_pass("a barrier") {
            return;
        }
        let Some(transitions) = self.plan_barriers(barriers) else {
            return;
        };
        self.barrier(&transitions);
        if barriers.global {
            let Some(list) = self.list() else { return };
            // A UAV barrier with a null resource is D3D12's "every unordered
            // access finishes before any starts", which is the whole of what a
            // global barrier can mean on an API with no execution barrier of its
            // own. No reference is taken, so there is none to release.
            let global = [D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                        pResource: ManuallyDrop::new(None),
                    }),
                },
            }];
            // SAFETY: `list` is a live command list in the recording state and
            // `global` is a live, fully initialised barrier array borrowed for
            // the call. Its one entry is a `UAV` barrier whose resource is
            // `None`, which is the legal spelling of "all resources".
            unsafe { list.ResourceBarrier(&global) };
        }
    }

    /// Records one batch of transitions, if there is anything to record.
    pub(super) fn barrier(&mut self, transitions: &Transitions) {
        if transitions.is_empty() {
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is a live command list in the recording state, and the
        // slice is a live, fully initialised barrier array borrowed for the
        // duration of the call. Every entry is a `TRANSITION` or a `UAV` barrier
        // naming a resource `Transitions` holds a reference to until after this
        // returns.
        unsafe { list.ResourceBarrier(transitions.as_slice()) };
    }

    /// Expands one [`Barriers`] batch into D3D12 transitions.
    ///
    /// Split out so the rules read as one list: what is skipped, what is
    /// refused, and what becomes a transition.
    fn plan_barriers(&mut self, barriers: &Barriers<'_>) -> Option<Transitions> {
        let mut transitions = Transitions::new();
        for barrier in barriers.buffers {
            if let Err(error) = check_queue_transfer(barrier.queue_transfer) {
                self.fail(error);
                return None;
            }
            let buffer = self.buffer(barrier.buffer)?;
            // **A host-visible buffer has no transitions to make.** D3D12 pins a
            // resource on the upload heap to `GENERIC_READ` and one on the
            // readback heap to `COPY_DEST` for its whole lifetime — see
            // `conv::initial_state`, which is where creation gets the same rule
            // — so a barrier on one is not merely redundant, it is illegal. One
            // on the GPU upload heap starts in `COMMON` and promotes into each
            // read implicitly, so it needs none either. The seam has no
            // vocabulary for that, so the backend absorbs it.
            if !matches!(buffer.location, MemoryLocation::DeviceLocal) {
                continue;
            }
            let before = conv::resource_state(barrier.from);
            let after = conv::resource_state(barrier.to);
            if before == after {
                // Both storage states: a hazard with no state change, which is
                // what a `UAV` barrier is for — see `Transitions::push_uav`.
                if before == D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
                    transitions.push_uav(&buffer.raw);
                }
                continue;
            }
            transitions.push(
                &buffer.raw,
                D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                before,
                after,
            );
        }
        for barrier in barriers.images {
            if let Err(error) = check_queue_transfer(barrier.queue_transfer) {
                self.fail(error);
                return None;
            }
            let image = self.image(barrier.image)?;
            let before = conv::resource_state(barrier.from);
            let after = conv::resource_state(barrier.to);
            // A transition whose two states are the same D3D12 state is not a
            // no-op to the debug layer, it is an error — so the seam pairs that
            // collapse (`Undefined` to `Present`, both `COMMON`) are dropped
            // rather than recorded — except the two storage states, whose
            // hazard a `UAV` barrier orders (see `Transitions::push_uav`). It
            // names the whole resource, so the barrier's range cannot narrow it.
            if before == after {
                if before == D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
                    transitions.push_uav(&image.raw);
                }
                continue;
            }
            for subresource in image.subresources(barrier.range) {
                transitions.push(&image.raw, subresource, before, after);
            }
        }
        Some(transitions)
    }
}

/// The seam's one-queue answer to an ownership transfer.
///
/// This backend creates a single `DIRECT` queue — see `crate::device`'s `queue`
/// — so a transfer naming two different queues names one that does not exist.
/// Recording nothing would be the silent version: the graph believes it
/// released ownership and the acquire it pairs with never arrives.
fn check_queue_transfer(transfer: Option<QueueTransfer>) -> Result<(), HalError> {
    match transfer {
        None => Ok(()),
        Some(transfer) if transfer.from == transfer.to => Ok(()),
        Some(_) => Err(HalError::InvalidDescriptor(
            "a queue-family ownership transfer needs two queues, and this backend creates one \
             DIRECT queue (Features::ASYNC_COMPUTE_QUEUE and Features::TRANSFER_QUEUE are \
             unreported)"
                .to_string(),
        )),
    }
}
