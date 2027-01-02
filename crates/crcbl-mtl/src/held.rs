//! Submissions held back until the host opens their timeline gates.
//!
//! Metal kills a command buffer that has waited about five seconds on an
//! `MTLEvent`, and then runs what follows it with the gate still shut. So a
//! submission waiting on a value that only the host can still produce is not
//! committed at all: `crcbl_mtl::device` enqueues its command buffers, which
//! keeps their place in the queue, and commits them from
//! [`Device::signal_semaphore`](crcbl_hal::Device::signal_semaphore).
//!
//! This is the bookkeeping only, generic over what is held and free of any
//! Metal type, so that every host's `cargo test` runs it.

use std::collections::VecDeque;

use crcbl_hal::SemaphoreHandle;

/// A timeline value a held submission is still waiting for the host to signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gate {
    pub(crate) semaphore: SemaphoreHandle,
    pub(crate) value: u64,
}

/// One held submission.
#[derive(Debug)]
struct Held<T> {
    ticket: u64,
    /// The gates still shut.
    gates: Vec<Gate>,
    work: T,
}

/// The held submissions in queue order, and the counter that gives every
/// submission, held or not, its place in that order.
#[derive(Debug, Default)]
pub(crate) struct HeldQueue<T> {
    issued: u64,
    held: VecDeque<Held<T>>,
}

impl<T> HeldQueue<T> {
    /// The next submission's place in the queue. Never zero.
    pub(crate) fn ticket(&mut self) -> u64 {
        self.issued += 1;
        self.issued
    }

    /// Holds `work` until every one of `gates` has been opened. `ticket` is the
    /// one just taken for it, so the queue stays in order.
    pub(crate) fn hold(&mut self, ticket: u64, gates: Vec<Gate>, work: T) {
        self.held.push_back(Held {
            ticket,
            gates,
            work,
        });
    }

    /// Opens every gate on `semaphore` up to `value`, and takes out the work
    /// with no gate left, in queue order.
    ///
    /// Only the host's signal opens a gate. A value a later submission is
    /// going to signal does not, as that submission runs behind the held one.
    pub(crate) fn open(&mut self, semaphore: SemaphoreHandle, value: u64) -> Vec<T> {
        let mut released = Vec::new();
        let mut kept = VecDeque::with_capacity(self.held.len());
        for mut held in self.held.drain(..) {
            held.gates
                .retain(|gate| gate.semaphore != semaphore || gate.value > value);
            if held.gates.is_empty() {
                released.push(held.work);
            } else {
                kept.push_back(held);
            }
        }
        self.held = kept;
        released
    }

    /// Whether the submission with `ticket` is held, or queued behind one that
    /// is, and so cannot complete until the host signals.
    pub(crate) fn blocks(&self, ticket: u64) -> bool {
        self.held.front().is_some_and(|held| held.ticket <= ticket)
    }

    /// Whether the host may move a timeline to `value`.
    ///
    /// `floor` is the highest value the timeline has been signalled with or
    /// submitted to be, `current` is what it holds, and `first_pending` is the
    /// value and ticket of the lowest signal not yet complete.
    ///
    /// Above `floor` is always forwards. At or below it, `value` must lie
    /// between `current` and a pending signal that held work keeps from firing:
    /// that one cannot move the timeline while this is decided, nor can a later
    /// one, and it still moves it forwards afterwards. Without this, a
    /// submission that waits for a value and signals a higher one on the same
    /// timeline could not be released by signalling the value it waits for.
    pub(crate) fn host_may_signal(
        &self,
        value: u64,
        floor: u64,
        current: u64,
        first_pending: Option<(u64, u64)>,
    ) -> bool {
        value > floor
            || first_pending.is_some_and(|(pending, ticket)| {
                value > current && value < pending && self.blocks(ticket)
            })
    }

    /// Whether any held work matches `wanted`.
    pub(crate) fn any(&self, wanted: impl Fn(&T) -> bool) -> bool {
        self.held.iter().any(|held| wanted(&held.work))
    }

    /// Whether any held work still waits for a value of `semaphore`.
    pub(crate) fn waits_on(&self, semaphore: SemaphoreHandle) -> bool {
        self.held
            .iter()
            .flat_map(|held| &held.gates)
            .any(|gate| gate.semaphore == semaphore)
    }

    /// Whether nothing is held.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Takes everything out, gates shut or not, for teardown.
    pub(crate) fn take_all(&mut self) -> Vec<T> {
        self.held.drain(..).map(|held| held.work).collect()
    }
}

#[cfg(test)]
mod tests;
